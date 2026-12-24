"""`web_ws` — `/ws` broadcaster/registry (React rewrite, dynamic-crunching-
lemon.md Sequencing step 10). Handshake spike'ın (step 3) yerini alıyor:
artık sabit-kodlu tek mesaj yok, gerçek çoklu-client `_status_payload()`
push'u var.

**Neden `websockets.server.ServerProtocol` (Sans-I/O) ve neden
`websockets.sync.server.serve()` DEĞİL**: `--tunnel` cloudflared'e TEK
`http://127.0.0.1:{port}` forward eder — REST API'nin zaten kullandığı
8765. `websockets.sync.server.serve()` KENDİ dinleme soketini açardı
(ikinci port, tünelden erişilemez). Bunun yerine Sans-I/O `ServerProtocol`'ü
`_Handler.do_GET`'in KENDİ thread'i + KENDİ soketine (`ThreadingHTTPServer`
zaten connection-başına-thread) gömüyoruz — plan'ın kararı.

**Ham baytlar yok, ama parser'a isteği YİNE DE göstermek şart**:
`BaseHTTPRequestHandler` istek satırını ve header'ları `do_GET`'e gelmeden
ÖNCE kendi `parse_request()`'iyle zaten soketten okuyup tüketmiş oluyor —
o baytlar bir daha okunamaz. Bu yüzden zaten-parse-edilmiş `self.headers`'tan
bir `websockets.http11.Request` ELLE inşa edip `protocol.accept()`'e veriyoruz
(websockets.readthedocs.io/en/stable/howto/sansio.html, "framework isteği
kendisi parse ediyorsa"). AMA `ServerProtocol.parse()` (server.py) kurulurken
başlatılır ve İLK iş bir HTTP isteği bekler (`state is CONNECTING` dalı);
`accept()`/`send_response()` bu parser'ı İLERLETMEZ. Isteği parser'a hiç
göstermezsek parser sonsuza dek orada kalır: bağlantıdan gelen HİÇBİR frame
(Ping, Close, mesaj) çözülmez, `recv_frame()` hiç çalışmaz, yani otomatik
Pong/close-ack ÜRETİLMEZ. 2026-10-12'ye kadar bu fark edilmedi: tarayıcı WS
client'ı sunucuya ping atmaz, `_reader_loop` yalnız "bayt geldi" diye canlılık
sayar; ama `websockets` Python client'ı (`cops watch`, varsayılan
`ping_interval=20`) Pong alamayıp 40. sn'de "keepalive ping timeout" ile bağlantıyı
kopartıyordu (`web_hosts`'taki `ping_interval=None`, a017451, aynı belirtiyi
kapatmıştı; kök neden buydu). Çözüm (`_ws_accept`): isteği `Request.serialize()`
ile yeniden serileştirip `receive_data()`'ya besle, çıkan `Request` olayını at.

**Neden handshake sonrası `self.rfile.read1()`/`self.wfile.write()`,
`self.connection.recv()`/`.sendall()` DEĞİL**: `self.rfile` zaten soketi
saran bir `io.BufferedReader` (`socketserver.StreamRequestHandler.setup()`
— `rbufsize=-1` → buffered). Ham soketten `recv()` ile okumaya geçmek,
handshake sırasında `rfile`'ın iç buffer'ına ÇEKİLMİŞ ama henüz bize
teslim edilmemiş baytları (client'ın erken gönderdiği ilk WS frame'i gibi)
sessizce atlayabilirdi. `read1(n)` aynı "en fazla n bayt, buffer boşsa tek
syscall'la doldur" semantiğini verir (`recv()` gibi davranır) ama önce
buffer'ı doğru şekilde tüketir. `self.wfile` zaten unbuffered
(`wbufsize=0` → `_SocketWriter`, her `.write()` doğrudan `sock.sendall()`).

Doğrulanan gerçek API (bu ortama pip'le kurulu `websockets==16.0`
kaynağından okunarak, tahmin edilmeden — bkz. `protocol.py`):
  - `websockets.server.ServerProtocol()` — sıfır-argümanla geçerli.
  - `.accept(request) -> Response` — asla raise ETMEZ, geçersiz handshake'i
    uygun 4xx/426 `Response` olarak döner.
  - `.send_response(response)` / `.data_to_send()` / `.receive_data(bytes)`
    / `.receive_eof()` / `.events_received()` — spike'taki gibi.
  - `.send_text(bytes)` — **state `OPEN` değilse `InvalidState` RAISE EDER**
    (protocol.py:333) — sessizce yutmaz, çağıran taraf state'i ÖNCEDEN
    kontrol etmek ZORUNDA (aşağıdaki `_pump_locked` bunu yapıyor).
  - `data_to_send()`/`events_received()` içeride sadece `self.writes`/
    `self.events`'i `[]`'le swap'lıyor (protocol.py:497-513) — **kendi
    içinde HİÇBİR kilitleme yok**. Yani `ServerProtocol` instance'ı thread-
    safe DEĞİL: `receive_*()`/`send_*()`/`data_to_send()`'i iki thread'den
    senkronizasyonsuz çağırmak iç state'i (aynı `self.writes` listesi vb.)
    yarışa sokar. Bu yüzden connection başına TEK `client.lock` var ve
    protokolle etkileşen HER şey (reader'ın receive+flush'ı, writer'ın
    send+flush'ı) o kilit altında.

## Registry / broadcaster tasarımı

- `_WS_REGISTRY`: bağlı client'ların `set`'i (`_REGISTRY_LOCK` korur).
  Her `_WSClient`: sınırlı kuyruk (`maxsize=2`, doluysa en-eskiyi-at —
  `_push()`), bir `threading.Event` (`closed`) ve bir `threading.Lock`
  (`lock` — yukarıdaki protokol-thread-safety notu).
- Bağlantı başına: **isteğin kendi thread'i YAZAR** (`handle_ws()`'i
  çağıran thread — `queue.get()` → `_send()` → soket yazımı), ayrıca bir
  **READER thread** spawn edilir (client'ın kapanışını/EOF'unu tespit
  etmek + gelen ping/close frame'lerin protokolün OTOMATİK ürettiği
  pong/close-ack yanıtlarını akıtmak için — bu ikincisi olmadan bir
  tarayıcının close-handshake'i sunucu tarafında hiç yanıtlanmaz).
  Reader kendi başına REGISTRY'ye dokunmaz — sadece `client.closed`'ı set
  eder; hem writer (queue.get timeout'unda kontrol eder) hem de
  `handle_ws()`'in `finally`'i bunu görüp gerçek `_unregister()`'ı YAPAR
  (registry mutasyonu tek yerden, iki thread'in yarışmasına gerek yok).
- Tek bir **broadcaster daemon thread**'i, `run()`'da BİR KEZ başlar: her
  `event.wait(timeout=2.0)` tick'inde `_WS_REGISTRY` boşsa hiçbir şey
  yapmaz (sıfır dinleyici için `_status_payload()` hesaplamaz); doluysa
  hesaplar, son gönderilen server-side snapshot'a göre diff'ler (eski
  client-side `comparableKey`/`LAST_JSON`'ın sunucu tarafı eşdeğeri — TÜM
  client'lar arasında PAYLAŞILAN tek snapshot, eskiden her sekmenin kendi
  kopyası vardı), değiştiyse push eder. ~30s'de bir hiçbir şey
  değişmemiş olsa bile yine de push eder (heartbeat/resync — bkz.
  `_HEARTBEAT_SECONDS`). Yeni bağlantılar `handle_ws()` içinde ayrıca
  kendi anlık push'unu alır (broadcaster'ın son-snapshot'ından bağımsız).
- `notify_status_changed()`: `web.py`'nin `do_POST`'undan (aksiyon
  fonksiyonlarının İÇİNDEN DEĞİL) mutasyon `ok: True` dönünce çağrılır.
  Sadece `_WAKE` event'ini set eder — broadcaster'ı UYANDIRIR, kendisi
  `_status_payload()` HESAPLAMAZ (bu iş hep broadcaster thread'inde,
  registry-boş kontrolünden SONRA olur).
"""
from __future__ import annotations

import json
import math
import queue
import socket
import threading
import time
from dataclasses import dataclass, field
from typing import Any, Callable, Optional

from websockets.datastructures import Headers as WSHeaders
from websockets.http11 import Request as WSRequest
from websockets.protocol import CLOSING, OPEN
from websockets.server import ServerProtocol

# Broadcaster tick — plan'ın önerdiği değer, değiştirmek için somut bir
# sebep bulunmadı. `event.wait(timeout=...)`: `notify_status_changed()`
# bir aksiyondan hemen sonra ANINDA uyandırır, bu sadece "hiç notify
# gelmese bile en geç ne kadar sonra tekrar bakarım" üst sınırı (ör. dıştan
# başlatılmış bir proc'un CPU/pid'i gibi POST'tan bağımsız değişimler).
_BROADCAST_TICK_SECONDS = 2.0

# Değişiklik olmasa bile bu kadar sürede bir yine de push et — bağlantıyı
# (özellikle cloudflared tüneli/mobil NAT üzerinden) sıcak tutan heartbeat +
# client'ın kaçırdığı bir diff varsa (olmaması gerekir, ama bedava) resync.
_HEARTBEAT_SECONDS = 30.0

# Bir connection'ın WRITER'ı (`_writer_loop`) kuyruktan en az bu sıklıkta
# uyanıp `client.closed`'a bakar — broadcaster tick'iyle aynı değer
# tesadüfen aynı ama kavramsal olarak ayrı (biri "ne zaman yeniden
# hesaplarım", öbürü "kendi reader'ım kapandı mı diye ne zaman bakarım").
_WRITER_POLL_SECONDS = 2.0

# Reader'ın bloklayan okumaları bu kadar sürede bir timeout'la geri döner
# (client sessizce hiçbir şey göndermiyorsa NORMAL — tarayıcı WS client'ı
# pratikte kendiliğinden bir şey yollamaz). Salt bir timeout tek başına
# KAPANIŞ SAYILMAZ (aksi halde tamamen sağlıklı ama sessiz bağlantıları
# gereksiz yere reconnect'e zorlardık) — TODO.md'nin 2026-09-21 maddesi:
# artık ilk timeout'ta bir Ping gönderilir, bir SONRAKİ timeout'a kadar
# (Pong dahil) hiçbir bayt gelmezse "sessiz yarı-açık TCP" sayılıp bağlantı
# kapatılır/registry'den temizlenir (en kötü tespit süresi ~2×bu değer).
# Tam mekanizma VE ayrıca bulunan `io.BufferedReader` zehirlenme bug'ı için
# aşağıdaki `_reader_loop`'un docstring'ine bkz.
_READER_IDLE_TIMEOUT_SECONDS = 30.0

_QUEUE_MAXSIZE = 2


@dataclass(eq=False)  # kimlik-bazlı eşitlik/hash ŞART: bir `set`'e girecek,
# alan-bazlı (queue/Lock/Event karşılaştırılamaz) varsayılan dataclass
# eq/hash'i burada YANLIŞ olurdu.
class _WSClient:
    protocol: ServerProtocol
    handler: Any  # `web.py._Handler` instance'ı — döngüsel import'tan kaçınmak için Any
    queue: "queue.Queue[bytes]" = field(default_factory=lambda: queue.Queue(maxsize=_QUEUE_MAXSIZE))
    closed: threading.Event = field(default_factory=threading.Event)
    lock: threading.Lock = field(default_factory=threading.Lock)
    # `/ws/term` poll döngüsünün bekleme olayı: kapanış (reader / handle_ws_term) da, oturuma yazılan girdi
    # (`notify_term_activity`) de döngüyü uyandırır. Fleet-status `/ws` bağlantıları kullanmaz.
    wake: threading.Event = field(default_factory=threading.Event)


_REGISTRY_LOCK = threading.Lock()
_WS_REGISTRY: "set[_WSClient]" = set()

_WAKE = threading.Event()


def notify_status_changed() -> None:
    """`web.py`'nin `do_POST`'u bir mutasyon `ok: True` dönünce çağırır.
    Sadece broadcaster'ı uyandırır — `_status_payload()` burada DEĞİL,
    broadcaster thread'inde (registry boşsa hiç) hesaplanır."""
    _WAKE.set()


def _register(client: _WSClient) -> None:
    with _REGISTRY_LOCK:
        _WS_REGISTRY.add(client)


def _unregister(client: _WSClient) -> None:
    with _REGISTRY_LOCK:
        _WS_REGISTRY.discard(client)


def _push(client: _WSClient, data: bytes) -> None:
    """`client.queue`'ya `data` koy; doluysa (maxsize=2) en eskiyi at, yeniyi
    koy — "her zaman en taze durumu göster" (ara adımları biriktirmenin
    hiçbir faydası yok, status her zaman TAM anlık görüntü)."""
    try:
        client.queue.put_nowait(data)
    except queue.Full:
        try:
            client.queue.get_nowait()
        except queue.Empty:
            pass
        try:
            client.queue.put_nowait(data)
        except queue.Full:
            pass  # son derece nadir yarış (aynı anda başka biri de doldurdu) — bir sonraki tick telafi eder


def _pump_locked(client: _WSClient, text_payload: Optional[bytes]) -> bool:
    """`client.lock` TUTULUYORKEN çağrılmalı. `text_payload` verilmişse yeni
    bir text frame kuyruğa alır (state OPEN değilse `InvalidState` yerine
    sessizce False döner — bkz. modül docstring'i), sonra `ServerProtocol`'ün
    biriktirdiği HER ŞEYİ (yeni frame VE/VEYA reader'ın işlediği bir
    ping/close'a otomatik üretilmiş pong/close-ack) soket'e yazar. Soket
    yazımı başarısız olursa False döner (çağıran bağlantıyı ölü saysın)."""
    try:
        if text_payload is not None:
            if client.protocol.state is not OPEN:
                return False
            client.protocol.send_text(text_payload)
        for chunk in client.protocol.data_to_send():
            if chunk == b"":  # SEND_EOF sentineli
                try:
                    client.handler.connection.shutdown(socket.SHUT_WR)
                except OSError:
                    pass
            else:
                client.handler.wfile.write(chunk)
    except (BrokenPipeError, ConnectionResetError, OSError):
        return False
    return True


def _send(client: _WSClient, text_payload: bytes) -> bool:
    with client.lock:
        return _pump_locked(client, text_payload)


def _writer_loop(client: _WSClient) -> None:
    """`handle_ws()`'i çağıran thread'in KENDİSİ — bu bağlantının WRITER'ı.
    Kuyruktan al → `_send()` → soket. `client.closed` set edilene (reader
    kapanış tespit etti) ya da bir `_send()` başarısız olana kadar döner."""
    while not client.closed.is_set():
        try:
            item = client.queue.get(timeout=_WRITER_POLL_SECONDS)
        except queue.Empty:
            continue
        if not _send(client, item):
            return


def _reader_loop(client: _WSClient) -> None:
    """Bağımsız thread — TEK görevi client kapanışını/EOF'unu (VEYA artık:
    sessiz yarı-açık bir TCP'yi, aşağıdaki `pinged` mantığıyla) tespit edip
    `client.closed`'ı set etmek (registry temizliği `handle_ws()`'in
    `finally`'inde, tek yerden). Yol boyunca gelen frame'leri protokole
    besleyip (`receive_data`/`receive_eof`) otomatik üretilen pong/close-ack
    yanıtlarını da akıtır (`_pump_locked`) — ki bir tarayıcının close-
    handshake'i sunucu tarafında hiç yanıtsız kalmasın.

    **2026-09-21 (TODO.md), İKİ ayrı düzeltme, ikincisi birincisi olmadan
    hiç işlemezdi:**

    1. **Asıl kök neden, bu turda ayrıca bulundu:** `handler.rfile` bir
       `io.BufferedReader`. CPython'da bir kez `read1()` `socket.timeout`
       attıktan SONRA, AYNI `rfile` üzerindeki HER SONRAKİ çağrı temiz bir
       `socket.timeout` DEĞİL, kalıcı `OSError("cannot read from timed out
       object")` fırlatır (ham `socket.recv()` ile yan yana izole test
       edilip doğrulandı — `recv()` aynı senaryoda HER SEFERİNDE temiz
       timeout veriyor, hiç "zehirlenmiyor"). Sonuç: ESKİ kod (`except
       OSError: break`) bu zehirlenmiş hatayı yakalayıp SESSİZCE ÖLÜ
       sayıyordu — yani sağlıklı ama sessiz HER `/ws` bağlantısı bile
       ~1×`_READER_IDLE_TIMEOUT_SECONDS` sonra sunucu tarafından kapatılıyor,
       modülün kendi "sağlıklı sessiz bağlantıyı gereksiz reconnect'e
       zorlamayalım" niyetiyle DOĞRUDAN çelişiyordu — fark edilmemiş, ayrı
       bir bug. Fix: SADECE İLK okuma `rfile.read1()` (yukarıdaki "Neden ham
       recv() DEĞİL" notundaki gerekçe — handshake sırasında buffer'a erken
       çekilmiş bir WS frame'i kaçırmamak — SADECE ilk okuma için geçerli;
       `read1()` iç buffer'ı önce boşalttığı için ilk çağrıdan sonra iç
       buffer garanti boş kalır), SONRAKİ TÜM okumalar ham
       `handler.connection.recv()` (zehirlenmeye bağışık, izole test edildi).
    2. **Asıl istenen düzeltme:** artık zehirlenmeyen döngüde, ilk
       idle-timeout'ta bir WS Ping gönderilir (`pinged=True`); bir SONRAKİ
       idle-timeout'a kadar (Pong dahil, HERHANGİ bir bayt) hiçbir şey
       gelmezse bağlantı GERÇEKTEN ölü sayılıp döngüden çıkılır. Bir şey
       gelirse `pinged` sıfırlanır. Sağlıklı-sessiz vs. gerçekten-yarı-açık
       ayrımı böylece ~2×`_READER_IDLE_TIMEOUT_SECONDS` içinde netleşir.
       `/ws/term` aynı fonksiyonu paylaştığı için (`handle_ws_term`) o
       yoldaki sessiz-ölü bağlantıların arka-plan poll thread'i de artık
       kendiliğinden sonlanıyor."""
    handler = client.handler
    pinged = False  # bir önceki idle-timeout'ta ping attık mı — henüz cevap (Pong ya da başka bir şey) gelmedi
    first_read = True  # SADECE bu çağrı için rfile.read1() (handshake buffer'ı boşalt); sonrası ham recv()
    try:
        handler.connection.settimeout(_READER_IDLE_TIMEOUT_SECONDS)
        while client.protocol.state in (OPEN, CLOSING) and not client.closed.is_set():
            try:
                data = handler.rfile.read1(65536) if first_read else handler.connection.recv(65536)
            except socket.timeout:
                first_read = False  # rfile zehirlenmiş olabilir — bundan sonra hep ham recv() kullan
                if pinged:
                    break  # bir tam idle-timeout önce ping attık, hâlâ (Pong dahil) hiçbir şey yok — sessiz yarı-açık
                with client.lock:
                    if client.protocol.state in (OPEN, CLOSING):
                        client.protocol.send_ping(b"")
                        ok = _pump_locked(client, None)
                    else:
                        ok = False
                if not ok:
                    break
                pinged = True
                continue
            except OSError:
                break
            first_read = False
            pinged = False  # gerçek bayt geldi (data VEYA EOF) — bağlantı kanıtlı canlı, prob'u unut
            with client.lock:
                if data:
                    client.protocol.receive_data(data)
                else:
                    client.protocol.receive_eof()
                client.protocol.events_received()  # içerik işlenmiyor, sadece tüket (leak önleme) — Pong dahil
                ok = _pump_locked(client, None)
            if not ok or not data:
                break
    except (BrokenPipeError, ConnectionResetError, OSError):
        pass
    finally:
        client.closed.set()
        client.wake.set()  # `/ws/term` poll döngüsü bekleme süresini doldurmadan kapanışı görsün


# websockets'in `Request.parse`i satır başına 8 KiB sınırı koyar (stdlib `http.server` 64 KiB'a izin verir);
# dev bir Cookie/Authorization başlığı yüzünden parser isteği çözemezse el sıkışmaya yetecek bu başlıklarla denenir.
_HANDSHAKE_HEADERS = frozenset({"host", "upgrade", "connection", "sec-websocket-key", "sec-websocket-version", "origin"})


def _protocol_fed_with(request: WSRequest) -> tuple[ServerProtocol, bool]:
    """Yeni bir `ServerProtocol` + `request`'i parser'ına gösterdik mi (`Request` olayı çıktı mı).
    Gösterilmeden parser ilk HTTP isteğini beklemeyi bırakmaz ve hiçbir frame çözmez (modül
    docstring'indeki "Ham baytlar yok, ama parser'a isteği YİNE DE göstermek şart")."""
    protocol = ServerProtocol()
    protocol.receive_data(request.serialize())
    fed = any(isinstance(event, WSRequest) for event in protocol.events_received())
    return protocol, fed


def _ws_accept(handler: Any) -> Optional[ServerProtocol]:
    """`/ws`/`/ws/term` ORTAK sans-I/O handshake preamble'ı (modül
    docstring'indeki "Ham baytlar yok, ama parser'a isteği YİNE DE göstermek
    şart" bölümünün uyguladığı yer). Response'u `handler.wfile`'a doğrudan
    yazar; kabul edildiyse (`state is OPEN`) `protocol`'ü döner, reddedildiyse
    (red yanıtı zaten yazıldı) `None` döner — çağıran ek bir şey yapmadan
    dönmeli.

    Bilerek TEK bir yerde: iki çağıranın da (`handle_ws`/`handle_ws_term`)
    aynı ~14 satırı bağımsız birer kopya olarak tutması, bu oturumda ayrı
    bir yerde (`close.py`'nin `kill.py`'den bağımsızlaşıp drift eden kill
    mekanizması) gerçek bir bug'a çıkan sınıfın aynısı — mekanik/tekrar
    kullanılan bir doğrulama adımı iki kopyaya bölünmemeli."""
    request = WSRequest(path=handler.path, headers=WSHeaders(handler.headers.items()))
    protocol, fed = _protocol_fed_with(request)
    if not fed:
        slim = WSRequest(path=request.path, headers=WSHeaders(
            [(k, v) for k, v in handler.headers.items() if k.lower() in _HANDSHAKE_HEADERS]))
        slim_protocol, slim_fed = _protocol_fed_with(slim)
        if slim_fed:  # o da olmazsa eski davranışla (frame çözmeyen parser) devam: bağlantı yine de kurulur
            protocol, request = slim_protocol, slim
    response = protocol.accept(request)
    protocol.send_response(response)
    for chunk in protocol.data_to_send():
        if chunk:
            handler.wfile.write(chunk)

    # Bu soket artık ya WS-framed ya da reddedildi (kapatıldı) — iki
    # durumda da BaseHTTPRequestHandler'ın aynı bağlantıda bir sonraki HTTP
    # isteğini beklememesi gerekiyor (protocol_version artık HTTP/1.1 —
    # keep-alive varsayılan AÇIK, burada AÇIKÇA kapatmazsak framework bu
    # soketi bir sonraki "normal" HTTP isteği için tutmaya çalışırdı).
    handler.close_connection = True

    if protocol.state is not OPEN:
        # accept() reddetti (ör. tarayıcıdan doğrudan GET /ws — Upgrade
        # header'ı yok). Red yanıtı yukarıda zaten yazıldı, çıkıyoruz.
        return None
    return protocol


def handle_ws(handler: Any, status_payload_fn: Callable[[], dict]) -> None:
    """`/ws` isteğini WebSocket'e yükselt. `handler` bir `_Handler`
    (`http.server.BaseHTTPRequestHandler`) instance'ı — `do_GET` bunu
    `_authorized()` kontrolünden GEÇMİŞ bir `/ws` isteği için çağırır
    (döngüsel import'tan kaçınmak için tip burada elle yazılmadı).
    `status_payload_fn` — genelde `web.py._status_payload` — connect anında
    tek seferlik anlık push için (aynı fonksiyon `run()`'dan
    `start_broadcaster()`'a da geçiriliyor, modül burada state TUTMUYOR).

    Handshake'i kurar, registry'ye kaydolur, bağlantı canlıyken bir reader
    thread + bu thread'in kendisi writer olarak çalışır; bağlantı kapanınca
    (registry temizliği dahil) döner.
    """
    protocol = _ws_accept(handler)
    if protocol is None:
        return

    client = _WSClient(protocol=protocol, handler=handler)
    _register(client)
    reader = threading.Thread(
        target=_reader_loop, args=(client,), daemon=True, name=f"ws-reader-{id(client):x}"
    )
    reader.start()
    try:
        try:
            _send(client, _encode(_client_view(client, status_payload_fn())))
        except Exception:
            pass  # best-effort — bir sonraki broadcaster tick'i (≤2s) zaten telafi eder
        _writer_loop(client)
    finally:
        client.closed.set()
        _unregister(client)


def _client_view(client: "_WSClient", payload: dict) -> dict:
    """K3: durum süzgeci kayıtlıysa payload bu bağlantının principal'ına göre süzülür; yoksa AYNI nesne (davranış değişmez)."""
    from .. import authz
    if not authz.has_status_filter():
        return payload
    return authz.filter_status(getattr(client.handler, "_cur_principal", None), payload)


def _encode(payload: dict) -> bytes:
    return json.dumps({"type": "status", "data": payload}).encode("utf-8")


def _comparable(payload: dict) -> str:
    """Eski client-side `comparableKey()`'in (PAGE_HTML JS, artık silindi)
    sunucu tarafı eşdeğeri: `cpu` sürekli kıpırdar (round(1) olsa da), onu
    hariç tutmazsak "değişmedi" hiç tetiklenmez ve heartbeat'ten farksız
    hale gelirdi. `sort_keys=True`: `_status_payload()`'ın dict/list
    sırası tesadüfen değişse bile (bugün değişmiyor, ama garanti değil)
    yanlış-pozitif "değişti" üretmesin diye kanonik JSON.

    **Gerçek bug, bu aşamada bulundu+düzeltildi** (Playwright'la gerçek
    fleet'e karşı canlı test sırasında: bağlı TEK bir client, 2s'de bir
    yeni frame alıyordu — 30s heartbeat DEĞİL, sanki hiç diff yokmuş gibi):
    `payload["diag"]["web_uptime_seconds"]` (ve varsa `diag"]["gt"]
    ["uptime_seconds"]`) saniye-çözünürlüklü sayaçlar — `cpu` ile AYNI
    kategoriden bir alan (sürekli/kesintisiz değişen, "gerçekten bir şey
    değişti mi" anlamında anlamsız). Bunları da hariç tutmazsak diff HER
    tick'te "değişti" der — pratikte "her 2s'de bir zorunlu push"a
    indirgenir, ki tam olarak bu fonksiyonun var olma sebebini (ve mobil/
    kısıtlı bağlantılarda gereksiz trafiği önleme amacını) boşa çıkarır."""
    sessions = payload.get("sessions") or []
    stripped_sessions = [{k: v for k, v in s.items() if k != "cpu"} for s in sessions]
    diag = payload.get("diag") or {}
    stripped_diag = {k: v for k, v in diag.items() if k != "web_uptime_seconds"}
    gt = stripped_diag.get("gt")
    if isinstance(gt, dict):
        stripped_diag["gt"] = {k: v for k, v in gt.items() if k != "uptime_seconds"}
    comparable_payload = {**payload, "sessions": stripped_sessions, "diag": stripped_diag}
    return json.dumps(comparable_payload, sort_keys=True)


def _broadcaster_loop(status_payload_fn: Callable[[], dict]) -> None:
    last_snapshot: Optional[str] = None
    last_sent_mono = 0.0
    while True:
        _WAKE.wait(timeout=_BROADCAST_TICK_SECONDS)
        _WAKE.clear()
        with _REGISTRY_LOCK:
            clients = list(_WS_REGISTRY)
        if not clients:
            continue  # sıfır dinleyici — _status_payload() hesaplama, plan'ın kararı
        try:
            payload = status_payload_fn()
        except Exception:
            # Bir sonraki tick tekrar dener — daemon thread'i tek bir kötü
            # hesaplama (ör. TSV eşzamanlı yazımla yarışır) yüzünden
            # SONSUZA kadar öldürmeyelim (öldüyse bir daha broadcast YOK).
            continue
        try:
            snapshot = _comparable(payload)
            now = time.monotonic()
            if snapshot == last_snapshot and (now - last_sent_mono) < _HEARTBEAT_SECONDS:
                continue
            last_snapshot = snapshot
            last_sent_mono = now
            data = _encode(payload)
            from .. import authz
            for client in clients:
                _push(client, _encode(_client_view(client, payload)) if authz.has_status_filter() else data)
        except Exception:
            # `_comparable`/`_encode`/`_client_view` dict olmayan satır ya da JSON'a çevrilemeyen değerde fırlatırsa daemon
            # thread ölürdü ve `_broadcaster_started` yüzünden bir daha başlamazdı: bağlı `/ws` istemcileri yeniden başlatmaya
            # dek güncelleme almazdı. Bir sonraki tick yeniden dener (anlık görüntü kaydedilmedi: bozuk payload gönderilmiş sayılmaz).
            last_snapshot = None
            continue


_broadcaster_lock = threading.Lock()
_broadcaster_started = False


def start_broadcaster(status_payload_fn: Callable[[], dict]) -> None:
    """`run()`'dan BİR KEZ çağrılır. İkinci çağrı no-op (savunmacı — `run()`
    zaten süreç ömründe bir kez çalışır, ama ucuz bir garanti)."""
    global _broadcaster_started
    with _broadcaster_lock:
        if _broadcaster_started:
            return
        _broadcaster_started = True
    threading.Thread(
        target=_broadcaster_loop, args=(status_payload_fn,), daemon=True, name="ws-broadcaster"
    ).start()


## ── `/ws/term` — tek-pane push, `/ws`'in broadcaster/registry'sinden AYRI ──
#
# Fleet-status'ün aksine burada "değişti" diye haber veren bir mutasyon-event
# YOK (tmux pane'i `notify_status_changed()`'i hiç tetiklemiyor) — tek yol
# tekrar tekrar `tmux capture-pane`. Yani buradaki "push" da içeride hâlâ bir
# poll döngüsü — kazanç poll SIKLIĞINI azaltmak değil (bugünkü 200ms client
# cadence'i AYNEN korunuyor), client'ın HER tick'te ödediği ağ round-trip'ini
# (özellikle tünel/mobil üzerinden) ortadan kaldırmak. Bu yüzden `/ws`'in
# paylaşılan tek-broadcaster'ı/registry'si BİLEREK yok — her `/ws/term`
# bağlantısı kendi başına bağımsız bir poll+push thread'i (bugün de N açık
# tab zaten N bağımsız server-side `_term_output()` çağrısı demek, REST
# poll'la; burada da aynı maliyet, sadece taşıyıcı WS).
#
# Salt-izleyen mirror pencereleri (`cops watch`) 0,2 sn'lik sıklığa ihtiyaç duymaz ve her
# yoklama uzak host'ta gerçek CPU demektir: `?interval=` ile seyrek yoklarlar
# (`parse_term_interval`), oturuma girdi yazılınca `notify_term_activity` döngüyü uyandırır.
#
# local/remote ayrımı bu modülün KONUSU DEĞİL: `web.py`'nin `/ws/term` dalı
# `host`'a bakıp `fetch_fn`'i ya `_term_output`'a ya da
# `web_hosts.proxy_get()`'i saran bir closure'a bağlıyor — `web_ws.py` ikisi
# arasındaki farkı hiç bilmiyor (modülün "business logic'e geri-import
# ETMEME" ilkesiyle aynı, `handle_ws`'in `status_payload_fn` enjeksiyonuyla
# birebir aynı desen).

_TERM_POLL_SECONDS = 0.2  # bugünkü client POLL_INTERVAL_MS'le AYNI — bkz. yukarıdaki not

# `/ws/term?interval=<sn>`: bu bağlantının YOKLAMA aralığı. Her yoklama gerçek iş (3 tmux alt süreci + 2000
# satırlık capture + regex) olduğundan, ekran değişmese bile 0,2 sn'de bir koşmak salt-izleyen pencerelere (`cops watch`)
# fazla: 2026-10-13'te 17 mirror node_a panelini %148, 7 mirror node_b panelini %211 CPU'ya çıkardı (TODO.md
# 2026-10-13 (2)). 0,2'ye eşit/altı ya da geçersiz değer "parametre yok" sayılır (röle anahtarı/URL'si değişmesin, eski
# davranış AYNEN kalsın); üst sınır bağlantıyı unutulmuş sayıp bayat kare göstermeyi önler.
_TERM_MAX_INTERVAL_SECONDS = 5.0
# Oturuma girdi yazılınca (`notify_term_activity`) döngü HEMEN uyanır ve bu süre boyunca varsayılan sıklıkta (0,2 sn)
# yoklar: yazılanın yankısı/yanıtı seyrek aralığı beklemeden görünsün.
_TERM_WAKE_BURST_SECONDS = 3.0


def parse_term_interval(raw: Optional[str]) -> Optional[float]:
    """`interval` sorgu değeri → saniye (0,1'e yuvarlanır ki röle anahtarı sayısı patlamasın) ya da None
    (parametre yok / geçersiz / varsayılandan hızlı değil)."""
    try:
        value = float(str(raw).strip())
    except (TypeError, ValueError):
        return None
    if not math.isfinite(value):
        return None
    value = min(round(value * 10) / 10, _TERM_MAX_INTERVAL_SECONDS)
    return value if value > _TERM_POLL_SECONDS else None


# Oturum adı → o oturumu izleyen `/ws/term` döngülerinin bekleme olayları. Aynı ad iki hostta da bulunabilir; fazladan
# uyanma zararsız (bir yoklama daha), kaçan uyanma ise yazılanın yankısını bir aralık geciktirir, o yüzden ad bazlı.
_TERM_WAKERS_LOCK = threading.Lock()
_TERM_WAKERS: "dict[str, set[threading.Event]]" = {}


def _register_term_waker(name: Optional[str], event: threading.Event) -> None:
    if name:
        with _TERM_WAKERS_LOCK:
            _TERM_WAKERS.setdefault(name, set()).add(event)


def _unregister_term_waker(name: Optional[str], event: threading.Event) -> None:
    if name:
        with _TERM_WAKERS_LOCK:
            events = _TERM_WAKERS.get(name)
            if events is not None:
                events.discard(event)
                if not events:
                    del _TERM_WAKERS[name]


def notify_term_activity(name: str) -> None:
    """`web.py`'nin `/api/term/input|key|raw` işleyicileri girdi pane'e GİDİNCE çağırır: bu oturumu izleyen
    `/ws/term` döngülerini bekleme süresini doldurmadan uyandırır (hemen bir yoklama, sonra
    `_TERM_WAKE_BURST_SECONDS` boyunca hızlı yoklama). Hiçbir izleyici yoksa bedava."""
    with _TERM_WAKERS_LOCK:
        events = list(_TERM_WAKERS.get(name) or ())
    for event in events:
        event.set()


def _encode_term(payload: dict) -> bytes:
    return json.dumps({"type": "term", "data": payload}).encode("utf-8")


def _term_poll_loop(client: _WSClient, fetch_fn: Callable[[], dict], poll_seconds: Optional[float] = None) -> None:
    """Bu bağlantının HEM poll'cusu HEM writer'ı (ayrı bir producer thread'i
    yok — broadcaster'ın `queue`/`_push()`'ü burada YOK, tek thread hem
    `fetch_fn()`'i çağırıp hem `_send()` ediyor, `_send()`'in kendi
    `client.lock`'ı reader'a karşı senkronizasyon için yeterli).

    `fetch_fn` (`_term_output` veya `proxy_get`'i saran closure) HİÇBİR
    beklenen hata için raise ETMEZ — "session gitti" de "uzak host'a bu
    tick'te ulaşılamadı" da AYNI `{"ok": False, "error": ...}` şeklinde
    döner (bkz. `web_hosts.py`'nin `proxy_get`'i, network hatasını bile
    dict'e çeviriyor). Bu ikisi arasında BİLEREK ayrım YAPMIYORUZ — bir isim
    "gitti" kalıcı değil (rc/handover aynı isimle respawn edebilir), o
    yüzden loop kendiliğinden asla durmuyor, sadece bağlantı kapanınca
    biter. `TerminalView.tsx`'in halihazırdaki `consecutiveFailures`
    toleransı bu ayrımı zaten CLIENT tarafında (kaç ardışık `ok:false`
    tick'inden sonra gerçekten hata gösterilir) yapıyor, burada
    TEKRARLANMIYOR.

    `poll_seconds`: None = `_TERM_POLL_SECONDS` (çağrı anında okunur). Daha büyükse (mirror'ın `interval`'ı) döngü
    o kadar seyrek yoklar; `client.wake` (girdi yazılınca `notify_term_activity`) bekleyişi böler ve
    `_TERM_WAKE_BURST_SECONDS` boyunca varsayılan sıklığa döner. `wake`i olmayan sade bir istemcide yalnız
    kapanış bekleyişi böler (eski davranış)."""
    last_key: Any = None
    last_sent = 0.0
    burst_until = 0.0
    wake = getattr(client, "wake", None) or client.closed
    while not client.closed.is_set():
        fetch_started = time.monotonic()
        try:
            payload = fetch_fn()
        except Exception:
            payload = None  # beklenmeyen bug — bu tick'i atla, thread'i öldürme (_broadcaster_loop'un aynı toleransı)
        if payload is not None:
            # Lite karede (`web_term_lite`) `text` yalnız görünür satırlar: scrollback'e
            # düşen/URL'si değişen ama ekranı aynı kalan bir tick'i yutmamak için metne
            # bağlı yan alanlar da anahtarda (tam karede bunlar metinle birlikte değişirdi).
            key = (payload.get("ok"), payload.get("text"), payload.get("cols"),
                   payload.get("rows"), payload.get("error"), payload.get("history_size"),
                   payload.get("alternate_screen"), payload.get("masked"), payload.get("mode"),
                   tuple(payload.get("urls") or ()), tuple(payload.get("paths") or ()))
            now = time.monotonic()
            if key != last_key or (now - last_sent) >= _HEARTBEAT_SECONDS:
                if not _send(client, _encode_term(payload)):
                    return
                last_key = key
                last_sent = now
        # `fetch_fn()` lokal için ~0ms ama uzak host proxy'sinde yüzlerce ms
        # sürebilir (node_b'de ölçüldü: ~450-600ms) — sabit `_TERM_POLL_SECONDS`
        # bekleme bunun ÜSTÜNE eklenirse döngü fetch-süresi+200ms'ye çıkar,
        # eski client-side `setInterval` (önceki fetch'i beklemeden yenisini
        # atan, bu yüzden örtüşen isteklerle daha sık güncelleyen) davranışından
        # daha yavaş olur (2026-09-16, kullanıcı canlı fark etti — DONE.md).
        # Sadece KALAN süreyi bekleyerek yavaş fetch'lerde ekstra gecikme
        # eklenmez; hızlı (lokal) fetch'lerde davranış değişmez.
        now = time.monotonic()
        period = _TERM_POLL_SECONDS if poll_seconds is None or now < burst_until else poll_seconds
        remaining = max(0.0, period - (now - fetch_started))
        if wake.wait(timeout=remaining):
            if client.closed.is_set():
                return
            wake.clear()  # girdi yazıldı: beklemeden yokla, sonra kısa süre hızlı yokla
            burst_until = time.monotonic() + _TERM_WAKE_BURST_SECONDS


def handle_ws_term(handler: Any, fetch_fn: Callable[[], dict], poll_seconds: Optional[float] = None,
                   name: Optional[str] = None) -> None:
    """`/ws/term` isteğini WebSocket'e yükselt. `handler` — `do_GET`'in
    `_authorized()`'dan GEÇMİŞ, `name`/`host`'u çözüp `fetch_fn`'e
    kapattığı bir `/ws/term` isteği için çağırdığı `_Handler` instance'ı
    (bkz. `web.py`'nin `/ws/term` dalı). `handle_ws`'in aksine registry'ye
    KAYDOLMAZ — `_WS_REGISTRY`/broadcaster fleet-status'e özel, bu bağlantı
    ondan tamamen bağımsız (yukarıdaki modül-bölümü notuna bkz.).

    `poll_seconds`: bkz. `_term_poll_loop`. `name`: bu bağlantının izlediği oturum adı; verilirse
    `notify_term_activity(name)` döngüyü uyandırır."""
    protocol = _ws_accept(handler)
    if protocol is None:
        return

    client = _WSClient(protocol=protocol, handler=handler)
    reader = threading.Thread(
        target=_reader_loop, args=(client,), daemon=True, name=f"ws-term-reader-{id(client):x}"
    )
    reader.start()
    _register_term_waker(name, client.wake)
    try:
        _term_poll_loop(client, fetch_fn, poll_seconds)
    finally:
        client.closed.set()
        client.wake.set()
        _unregister_term_waker(name, client.wake)
