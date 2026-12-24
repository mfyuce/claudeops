"""`web_hosts` — uzak host'ları arka planda poll'layıp cache'leyen daemon +
status-merge + aksiyon-proxy katmanı.

`web_ws.py`'nin `start_broadcaster()`'ıyla BİREBİR AYNI desen (start-once,
daemon, süreç ömrü boyunca tek thread) — ama BİLEREK `_status_payload()`'ın
İÇİNDE fan-out YAPMIYORUZ: `web_ws._broadcaster_loop()` herhangi bir WS
client'ı bağlıyken her 2 saniyede bir `_status_payload()`'ı ÇAĞIRIYOR (bkz. o
dosyanın docstring'i) — fan-out'u oraya gömseydik o thread N uzak host'a
network I/O'suyla SÜREKLİ bloklanırdı. Bunun yerine ayrı bir poller thread'i
host'ları kendi ~3sn periyodunda çeker ve cache'ler; `merge_status()` SADECE
bu cache'i okur, asla network'te beklemez.

Proxy zinciri TEK hop'la sınırlı (kasıtlı, güvenlik/doğruluk gereği):
`proxy_action()` giden body'deki `host` alanını hep "local"a ZORLAR — uzak
host'un KENDİ do_POST'u asla non-local bir host görmez, dolayısıyla kendi
hosts.json'ında ne olursa olsun ikinci bir proxy hop'u asla oluşamaz. BU
ZORLAMAYI KALDIRMA — 2. hop'u yapısal olarak imkansız kılan tek şey bu.

Bu repo'da requests/httpx YOK — buradaki proxy HTTP çağrıları (`_http_json`/
`_http_raw`) 2026-09-14'ten beri `http.client`'ı DOĞRUDAN kullanıyor (garantili
bağlantı-kapatma için, bkz. `_http_json` docstring'i) VE (aynı gün, ikinci bir
fix turu) host başına küçük bir keep-alive HAVUZU tutuyor (bkz. `_pool_checkout`/
`_pool_checkin`) — VS Code'un aynı devtunnel relay'ine açtığı TEK kalıcı
bağlantıyı sonsuza kadar yeniden kullanmasıyla AYNI ilke, "her poll/proxy
çağrısı kendi taze TCP+TLS handshake'ini açsın" yerine; `_ensure_cloudflared()`
ise ayrıca `urllib.request` kullanıyor (binary indirme) — aynı stdlib-only
disiplin, iki farklı stdlib HTTP arayüzü.
"""
from __future__ import annotations
import http.client
import json
import math
import select
import threading
import time
import urllib.parse
from collections import OrderedDict
from typing import Any, Callable, Collection, Dict, List, Optional, Sequence, Tuple

from websockets.sync.client import connect as ws_connect

from . import web_grpc
from ..atomic_json import LockError
from .. import hosts as hosts_mod
from .. import upstream_guard
from ..diaglog import diag_log
from ..hosts import LOCAL_HOST_NAME
from ..settings import load_settings

# 25 session/host-scoped POST route — do_POST'un geri kalan route'u (settings,
# diag/*, desktop/*, layout, files/validate, vscode/open, v1/*, orch/*,
# hosts/*, snapshot/*) aggregator-local-only, asla proxy'lenmez (o makinenin
# GUI/config'ine bağlı, "hangi host" sorusu anlamsız) — bu yüzden bu set
# do_POST'un KENDİ local-tuple'ıyla (satır ~3570 civarı) AYNI boyda olması
# beklenmemeli, sadece onun bir ALT-kümesi (TOBEDECIDED#65'in "iki allowlist
# elle senkron" sorununa işaret ettiği tam nokta).
#
# `/api/live-model` 2026-10-08'e kadar BURADA YOKTU — `NamePayload`'ın kendi
# client.ts yorumu "tüm tüketicileri HOST_ROUTED_PATHS'te" diyordu ama
# `apiLiveModel` da `NamePayload` kullanıyor, bu kuralı SESSİZCE ihlal
# ediyordu: uzak host'taki (node_b/node_a) bir session için Terminal→Bilgi
# sekmesi hep yerel fleet'e bakıp "not_running" alıyor, frontend bunu SESSİZCE
# yutup eski/donuk değeri göstermeye devam ediyordu (`_live_model`'in
# TerminalView.tsx tarafı "silently falls back" diyor — tam bu senaryo,
# `/api/context`'in 2026-10-06'daki aynı sınıf eksikliğiyle BİREBİR). `/api/
# live-effort` (aynı oturum, TODO.md 2026-10-07) bu hatayı TEKRARLAMADAN
# baştan buraya eklendi.
HOST_ROUTED_PATHS = {
    "/api/start", "/api/stop", "/api/retire", "/api/reactivate", "/api/close",
    "/api/handover", "/api/compact", "/api/adopt", "/api/new-chat", "/api/register", "/api/edit",
    "/api/term/input", "/api/term/key", "/api/term/raw", "/api/term/resize", "/api/term/open-window", "/api/term/set-mode",
    "/api/instances/forget", "/api/cli/install",
    "/api/files/delete", "/api/files/rename", "/api/files/mkdir", "/api/files/write", "/api/files/validate",
    "/api/context", "/api/live-model", "/api/live-effort", "/api/session/activate",
    "/api/ucli/checks", "/api/ucli/checks-mode",     # run_checks: kayıt ve mod uzak hostun KENDİ diskinde (TBD#264, 21 Kas)
    # Sahip kararı 22 Kas (TBD#69): kullanım TEK seçili hosttan okunur (toplam alınmaz: hostlar aynı hesabı paylaşabilir);
    # ayarlardan yalnız TEK BYOK alanı uzağa yazılır (`/api/settings` bütün blobuyla yerel KALIR).
    "/api/usage", "/api/settings/byok",
}

# Gövdesi sır taşıyan yollar: `value` alanı yalnız https ya da loopback (tünel) adresine gönderilir.
SECRET_BODY_PATHS = ("/api/settings/byok",)


def _secret_safe_url(url: str) -> bool:
    parts = urllib.parse.urlsplit(url)
    return parts.scheme == "https" or (parts.hostname or "") in ("127.0.0.1", "localhost", "::1")

# Terminal/Dosya GÖRÜNTÜLEME (GET, read-only) route'ları — POST'un aksiyon
# proxy'sinden AYRI çünkü query-string tabanlar (JSON body yok) + biri
# (files/download) JSON değil ham binary dönüyor. TODO.md'nin bilerek
# ERTELEDİĞİ parça buydu (TOBEDECIDED #16 kapanışı) — artık uygulandı.
GET_HOST_ROUTED_PATHS = {"/api/term/output", "/api/term/history", "/api/term/chat", "/api/files/list", "/api/files/read",
                         "/api/instances", "/api/cli/status", "/api/session/facts", "/api/session/graphical",
                         "/api/ucli/checks", "/api/ucli/checks-mode",
                         "/api/ucli/metrics", "/api/ucli/metrics/sessions", "/api/ucli/compare"}   # kaynak metrikleri uzak hostun KENDİ DB'sinde
FILE_DOWNLOAD_PATH = "/api/files/download"  # ayrı tutulmasının sebebi yukarıda
FILE_UPLOAD_PATH = "/api/files/upload"  # download'ın YAZMA kardeşi — POST + ham binary REQUEST body (ne JSON-body proxy_action'a ne query-only GET proxy'lerine uyar), kendi proxy_post_raw()'ı var

# Status polling sık (3sn'de bir) ve HAFİF olmalı — kısa timeout, poller
# thread'inin bir sonraki host'a hızlı geçebilmesi için de önemli.
#
# 2026-09-14 güncelleme: 4.0 → 8.0. Canlı bulgu — TAM OLARAK
# TERM_READ_TIMEOUT_SECONDS'ın altındaki 2026-09-07 notuyla AYNI sınıf sorun,
# ama BU sabit o zaman atlanmış: node_b "gitti" göründüğü anda kullanıcının
# AYNI makineye VS Code'un KENDİ remote tunnel'ı (kalıcı/zaten-kurulu bir
# kanal, her istekte yeniden TLS handshake YAPMIYOR) üzerinden kesintisiz
# eriştiği doğrulandı — buna karşılık bu poll'un `_http_json` çağrısı HER
# 3 saniyede bir TAZE bir bağlantı/TLS handshake açıyor. Sonuç: devtunnel
# relay'inin SÜRDÜRÜLEN/zaten-açık bağlantılarda sorunu yok, YENİ bağlantı
# kurma gecikmesi ARA SIRA 4sn'yi aşıyor — servisin kendisi (claudeops-web)
# sağlıklı, sadece bu poll'un penceresi dar. Aynı anda elle yapılan bir
# `curl` (8sn'lik varsayılan timeout'la) BAŞARILI oldu, gerçek 401 + gerçek
# Microsoft devtunnel header'larıyla (`x-served-by: tunnels-prod-...`) —
# bağlantı çöktü değil, sadece bu poll'un 4sn'si bazen yetmiyordu.
# 12.0 (TERM_READ_TIMEOUT_SECONDS) kadar cömert YAPILMADI — bu poll sürekli/
# sonsuz döngüde ve (şimdilik) tek host'lu bile olsa "tek thread/sıralı"
# tasarımı gereği gerçekten ÇÖKMÜŞ bir host'ta HER turda tam timeout kadar
# beklenmesi demek; 8.0 iki ucu da dengelemeye çalışan bir orta nokta.
STATUS_TIMEOUT_SECONDS = 8.0
# Terminal/Dosya GET'leri (yukarıdaki proxy_get/proxy_get_raw) — frontend'in
# kendisi zaten 200ms'de bir dener, bu yüzden burada 4sn'lik dar pencereden
# çok daha CÖMERT olmak ucuz: bir devtunnel/VPN'in tipik geçici gecikmesini
# gereksiz "unreachable"a çevirmez, frontend'in kendi ardışık-hata sayacıyla
# (CONSECUTIVE_FAILURES_BEFORE_ERROR, TerminalView.tsx) birlikte çalışır —
# canlı rapor 2026-09-07: node_b'in devtunnel'ı isolated blip'ler yaşıyor,
# 4sn bunları gereksiz yere "okunamadı" hatasına çeviriyordu.
TERM_READ_TIMEOUT_SECONDS = 12.0
# web.py'nin COMPACT_TIMEOUT_SECONDS=180.0 — proxy edilen bir compact isteği
# uzak tarafta TAM olarak o kadar sürebilir (busy bir session'da kuyruğa
# girip mevcut turn bitene kadar bekler); güvenli marjla üstünde.
ACTION_TIMEOUT_SECONDS = 200.0
POLL_INTERVAL_SECONDS = 3.0

_EMPTY_REMOTE: Dict[str, Any] = {
    "sessions": [], "closed": [], "retired": [], "cli_list": [], "cli_options": {}, "dups": [],
}


# Host başına küçük bir keep-alive HAVUZU — VS Code'un aynı devtunnel relay'ine
# AÇTIĞI TEK kalıcı bağlantıyı sonsuza kadar yeniden kullanmasıyla AYNI ilke.
# Yukarıdaki (2026-09-14) fix SADECE "bazen hiç kapanmıyor" bug'ını düzeltti —
# "her çağrı (poller'ın HER 3sn'lik turu + panel açıkken her terminal/action
# proxy'si) kendi taze TCP+TLS handshake'ini açıp TEK istekte kullanıp atıyor"
# hiç ele alınmamıştı (pooling YOK: requests/httpx kullanılmıyor, stdlib
# http.client'ın kendi persistent-connection desteği de kullanılmamıştı — bu
# BİLİNÇLİ bir tercih değildi, sadece hiç düşünülmemişti). Canlı kanıt
# (2026-09-14): node_b'in "yavaş handshake"le bilinen devtunnel relay'ine karşı
# her 3 saniyede taze bir handshake açmak muhtemelen "node_b koptu" döngüsünü
# besliyordu — VS Code aynı relay'e TEK bağlantıyla (asla yeniden handshake
# yapmadan) kesintisiz çalışabiliyorken.
#
# Havuz host+port+scheme bazlı (registry adı DEĞİL) — bir host'un base_url'i
# değişirse/host silinirse eski bucket sadece kullanılmaz kalır, temizlik
# YAPILMIYOR (birkaç idle soket, bounded by `_CONN_POOL_MAX_IDLE`, önemsiz).
_CONN_POOL_MAX_IDLE = 4
_conn_pool_lock = threading.Lock()
_conn_pool: Dict[str, List[http.client.HTTPConnection]] = {}

# Tek-uçuş (single-flight) dedup — havuzun KAPSAMADIĞI ayrı bir sorun için:
# host YAVAŞ/ÇÖKMÜŞken her deneme BAŞARISIZ olur, başarısız bir bağlantı asla
# havuza dönmez (`reusable=False`), yani her retry/poll kendi taze bağlantısını
# açmak ZORUNDA kalır — pooling bu durumda hiç yardım etmez. Canlı kanıt
# (2026-09-14, aynı gün üçüncü tur): node_b'in devtunnel'ı gerçekten yavaşken
# (status poll "The read operation timed out" aldı) fd sayısı yine 69'a çıktı
# + `/api/term/output`'ta ~14 saniyede ~30 "Broken pipe" (frontend'in kendi
# ~200ms'lik poll'u, ÖNCEKİ istek hâlâ node_b'den yanıt beklerken YENİ bir istek
# daha açıyor — üst üste binen onlarca eşzamanlı deneme).
#
# Bu YÜZDEN scope'u DAR tutulmalı: SADECE poll/okuma çağrıları (`fetch_remote_
# status`, `proxy_get`/`proxy_get_raw`) dedup'lanır — `proxy_action` KESİNLİKLE
# DEDUP'LANMAZ, çünkü her aksiyon çağrısı (özellikle `/api/term/input` —
# kullanıcının bastığı HER tuş) kendi başına anlamlı/tekrar-edilemez bir
# yan etki taşır; "zaten aynı URL'e bir istek uçuşta" diye onu sessizce
# atlamak bir tuş vuruşunu SESSİZCE KAYBETMEK olurdu. Poll/okuma çağrıları
# ise ZATEN idempotent (aynı endpoint'i bir sonraki tick'te tekrar soracağız)
# — bouncing hiçbir bilgi kaybettirmez, sadece gereksiz eşzamanlı denemeyi
# önler. Dedup key = TAM url (host+path+query) — `proxy_get`'in query'sinde
# `name` (session) zaten var, yani farklı session'lar birbirini ASLA
# bloklamaz, sadece AYNI endpoint'e üst üste binen tekrarlar bloklanır.
#
# `_dedup_last_good` — bounce'un KENDİSİ kullanıcıya HİÇ görünmemesi için: canlı
# ekran görüntüsüyle yakalandı (2026-09-14, aynı gün DÖRDÜNCÜ tur) —
# `TerminalView.tsx` bir `ok:false` aldığında pane'in İÇERİĞİNİ o hata
# metniyle EZİYOR ("✗ node_b unreachable: busy: ..." pane'de gerçek terminal
# çıktısı gibi göründü). Bounce olunca hata DEĞİL, o URL'in son BAŞARILI
# sonucu döner — frontend hiçbir şeyin olmadığını, sadece bir tick'in
# atlandığını hiç fark etmez. `_http_raw`'a (files/download, tek-seferlik
# kullanıcı aksiyonu, sürekli poll'lanmıyor) BİLEREK eklenmedi — büyük
# binary body'leri belleğe süresiz cachelemek gereksiz risk.
_inflight_lock = threading.Lock()
# url -> `time.monotonic()` değeri, o URL'in in-flight olarak işaretlendiği an.
_inflight_starts: Dict[str, float] = {}
# İsim BİLEREK `_last_good` DEĞİL `_dedup_last_good` — aşağıdaki host-adı
# anahtarlı `_last_good` (poll-cache, ~500. satır) ile aynı ada sahip iki
# AYRI modül değişkeniydi (biri URL->tuple, biri host->dict); anahtar
# uzayları çakışmıyordu ama tür-karışıklığı tuzağıydı (TODO.md 2026-10-07).
_dedup_last_good: "OrderedDict[str, Tuple[int, dict]]" = OrderedDict()
_DEDUP_LAST_GOOD_MAX = 256     # LRU sınırı: benzersiz URL'li (dosya yolu, sayfa) çağrılar önbelleği sınırsız şişirmesin


def _remember_good(url: str, status: int, parsed: dict) -> None:
    """`_inflight_lock` altında çağrılır. En son kullanılan en sonda; sınırı aşan en eskiler atılır."""
    _dedup_last_good[url] = (status, parsed)
    _dedup_last_good.move_to_end(url)
    while len(_dedup_last_good) > _DEDUP_LAST_GOOD_MAX:
        _dedup_last_good.popitem(last=False)

# 2026-10-07 fix (canlı rapor: hiç `_dedup_last_good`'u olmayan taze bir URL —
# yeni spawn edilmiş bir session'ın modalı — "busy: an earlier request..."
# hatasını SÜREKLİ gösterdi, kendi kendine hiç düzelmedi). Kök sebep: eski
# `_inflight_urls` bir `set()`'ti, bookkeeping'in KENDİSİ hiç zaman aşımına
# uğramıyordu — orijinal isteği taşıyan thread GERÇEKTEN takılırsa (ör. bir
# tünelin "slow-drip" davranışı: `socket.settimeout()` HER TEK `recv()`
# çağrısını sınırlar, parça parça gelen ama TOPLAMDA dakikalarca süren bir
# yanıtı değil — `timeout` parametresi bunu yakalamaz), altındaki `finally`
# hiç ÇALIŞMAZ ve bu URL o thread kurtulana (belki hiç) kadar sonsuza dek
# "in flight" kalır. İlk istek olduğu için düşecek bir `_dedup_last_good`'u da YOK,
# yani her sonraki poll çıplak busy hatasını görür. En büyük meşru dedup'lı
# çağrı `ACTION_TIMEOUT_SECONDS` (200s, dosya indirme) + retry-once payı —
# bu yüzden cömert bir tavan (10dk) yeterli: gerçekten takılı bir isteği
# sonsuza dek değil, sonlu bir sürede "bayatlamış" sayıp YENİ bir denemeye
# izin verir; sağlıklı hiçbir çağrıyı asla etkilemez.
_INFLIGHT_MAX_SECONDS = 600.0


def _split_url(url: str) -> Tuple[Any, str]:
    """`_http_json()`/`_http_raw()` ortak URL ayrıştırma: `conn.request()`'in
    beklediği path(+query)'i üretir, `urlsplit` sonucunu (host/port/scheme)
    olduğu gibi döner."""
    parsed = urllib.parse.urlsplit(url)
    path = parsed.path or "/"
    if parsed.query:
        path += "?" + parsed.query
    return parsed, path


def _err_text(e: BaseException) -> str:
    """Hata metni panele, günlüğe ve yoklama deposuna gider; `InvalidURL`/`ValueError` metni istek yolunu (yani token'ı)
    aynen taşır, o yüzden yalnız ağ ve protokol hatalarının metni geçer."""
    if isinstance(e, OSError) or (isinstance(e, http.client.HTTPException) and not isinstance(e, http.client.InvalidURL)):
        return str(e)
    return "invalid address or token"


def _bearer(target: str) -> Tuple[str, Dict[str, str]]:
    """`?token=`ı hedeften ayırıp `Authorization: Bearer` başlığına taşır: sorgu dizesi uzak tarafın tünel/vekil erişim
    kayıtlarına düşer. Uzak panel (`_authorized`, Rust ön yüzü) ikisini de kabul eder."""
    head, sep, query = target.partition("?")
    if not sep:
        return target, {}
    token, keep = "", []
    for part in query.split("&"):
        if part.startswith("token="):
            token = urllib.parse.unquote_plus(part[len("token="):])
        else:
            keep.append(part)
    if not token:
        return target, {}
    return head + ("?" + "&".join(keep) if keep else ""), {"Authorization": f"Bearer {token}"}


def _pool_key(parsed: Any) -> str:
    port = parsed.port or (443 if parsed.scheme == "https" else 80)
    return f"{parsed.scheme}://{parsed.hostname}:{port}"


class _BlockedPeer(OSError):
    """Bağlanılan gerçek IP engelli aralıkta (DNS rebinding / kayıt sonrası değişen çözümleme)."""


def _check_peer(conn: http.client.HTTPConnection) -> None:
    """Bağlantı KURULDUKTAN sonra gerçek karşı IP'yi denetler (kayıt-anı denetimi DNS adlarında yetmez: ad sonradan
    loopback/link-local'a çözülebilir; çözümleme hatasında da fail-open yok, çünkü denetim bağlanılan IP'dedir).
    IP literalleri kayıt anında denetlendi ve değişemez, bu yüzden DNS denetimi yalnız adlara uygulanır; loopback
    literalinde ise portu kimin dinlediğine bakılır (`upstream_guard`)."""
    if not hosts_mod.hostname_is_dns_name(conn.host):
        try:
            _check_listener(conn.sock)
        except _BlockedPeer:
            conn.close()
            raise
        return
    try:
        peer = conn.sock.getpeername()[0]
    except (AttributeError, OSError):
        peer = None
    if peer is None or hosts_mod.ip_is_blocked(peer):
        try:
            conn.close()
        finally:
            raise _BlockedPeer(f"blocked: {conn.host} resolved to a loopback/link-local/unspecified address ({peer})")


def _check_listener(sock: Any) -> None:
    """Loopback bağlantısında tek bayt göndermeden önce dinleyicinin hesabını doğrular."""
    try:
        host, port = sock.getpeername()[:2]
    except (AttributeError, OSError) as e:
        raise _BlockedPeer(f"blocked: peer address unavailable ({e})")
    why = upstream_guard.refusal(host, port)
    if why:
        raise _BlockedPeer(f"blocked: {host}:{port} {why}")


class _GuardedHTTPConnection(http.client.HTTPConnection):
    def connect(self) -> None:
        super().connect()
        _check_peer(self)


class _GuardedHTTPSConnection(http.client.HTTPSConnection):
    def connect(self) -> None:
        super().connect()
        _check_peer(self)


def _conn_cls_for(scheme: str) -> type:
    return _GuardedHTTPSConnection if scheme == "https" else _GuardedHTTPConnection


def _guarded_ws_connect(url: str, open_timeout: float = 10.0, **kw: Any) -> Any:
    """`ws_connect` + bağlantı ANI peer denetimi (#36): DNS adı için soket önce burada açılır, karşı IP engelliyse
    (loopback/link-local/unspecified) el sıkışmadan reddedilir; sonra hazır soket `sock=` ile verilir. IP literalleri
    kayıt anında denetlendi; loopback literalinde dinleyicinin hesabı doğrulanır."""
    import socket as _socket
    # Varsayılan close_timeout 10 sn: web_ws kapanışta istemci EOF'unu beklediği için her stop() 10 sn takılıyordu.
    kw.setdefault("close_timeout", 1.5)
    url, auth = _bearer(url)
    if auth:
        kw["additional_headers"] = {**(kw.get("additional_headers") or {}), **auth}
    parts = urllib.parse.urlsplit(url)
    host = parts.hostname or ""
    dns = bool(host) and hosts_mod.hostname_is_dns_name(host)
    if not dns and not upstream_guard.is_loopback(host):
        return ws_connect(url, open_timeout=open_timeout, **kw)
    port = parts.port or (443 if parts.scheme == "wss" else 80)
    sock = _socket.create_connection((host, port), timeout=open_timeout)
    try:
        if dns:
            peer = sock.getpeername()[0]
            if hosts_mod.ip_is_blocked(peer):
                raise _BlockedPeer(f"blocked: {host} resolved to a loopback/link-local/unspecified address ({peer})")
        else:
            _check_listener(sock)
        return ws_connect(url, sock=sock, open_timeout=open_timeout, **kw)
    except BaseException:
        sock.close()
        raise


def _conn_is_alive(conn: http.client.HTTPConnection) -> bool:
    """Idle havuzdaki bir bağlantının peer tarafından (restart/idle-timeout ile)
    sessizce kapatılmış olup olmadığını, ONU KULLANMADAN ÖNCE tespit eder —
    TODO.md'nin kaydettiği boşluk: eskiden bu HİÇ kontrol edilmiyordu, bir ölü
    bağlantı sadece gerçek bir istek onu kullanmaya çalışıp patlayınca (ve
    LIFO havuzda yığının dibinde kalırsa bu HİÇ olmadan) fark ediliyordu — az
    eşzamanlılıklı trafikte (ör. sıralı tek-thread poller) süresiz gömülü
    kalıp rastgele bir anda "node_b gitti" gibi görünebiliyordu.

    `MSG_PEEK` KULLANILMAZ: `ssl.SSLSocket.recv()` (buradaki TÜM bağlantılar
    https) `flags != 0` ile `ValueError` fırlatır, peek desteklemez. Bunun
    yerine `urllib3.util.connection.is_connection_dropped`'ın AYNI deseni:
    SADECE `select()`'in okunabilirlik sinyaline bakılır, hiç veri OKUNMAZ.
    İdle bir HTTP/1.1 keep-alive bağlantı için (sunucu isteksiz asla veri
    itmez) "okunabilir" olmanın TEK meşru açıklaması peer'in FIN göndermiş
    olmasıdır — bu yüzden okunabilirse ÖLÜ, değilse CANLI sayılır."""
    sock = conn.sock
    if sock is None:
        return False
    try:
        return not select.select([sock], [], [], 0)[0]
    except Exception:
        return False


def _pool_checkout(key: str, conn_cls: type, hostname: Optional[str], port: Optional[int],
                    timeout: float) -> Tuple[http.client.HTTPConnection, bool]:
    """Havuzda boşta bir bağlantı varsa onu (soket zaten açıksa timeout'unu BU
    çağrıya göre güncelleyerek — her çağrı STATUS/TERM_READ/ACTION'ın farklı
    bir timeout'unu taşıyabilir) döner, yoksa taze açar. Havuzdaki bağlantılar
    `_conn_is_alive()` ile SIRAYLA elenir (bkz. o fonksiyonun docstring'i) —
    ölü olanlar burada kapatılıp atılır, ilk canlı bulunan döner. İkinci dönüş
    değeri `from_pool` — bu kontrol SADECE "peer sessizce kapattı" durumunu
    yakalar, taze bir bağlantı GERÇEKTEN sorunluysa (host çökmüş) hâlâ
    `conn.request()`/`getresponse()` patlar; çağıran taraf bunu `from_pool=True`
    iken tek sefer taze bağlantıyla retry eder (bkz. `_http_json` docstring'i)
    — taze açılmış bir bağlantının patlaması gerçek bir sorun demektir, onu
    tekrar denemek sadece zaten-dolmuş bir timeout'u ikiye katlar."""
    with _conn_pool_lock:
        bucket = _conn_pool.get(key)
        while bucket:
            conn = bucket.pop()
            if _conn_is_alive(conn):
                conn.timeout = timeout
                if conn.sock is not None:
                    conn.sock.settimeout(timeout)
                return conn, True
            try:
                conn.close()
            except Exception:
                pass
    return conn_cls(hostname, port, timeout=timeout), False


def _pool_checkin(key: str, conn: http.client.HTTPConnection, reusable: bool) -> None:
    """`reusable=False` (istek/yanıt sırasında hata oldu) ise bağlantı ASLA
    havuza dönmez, direkt kapanır — bozuk bir soketi bir sonraki çağırana
    miras bırakmamak için. Havuz zaten `_CONN_POOL_MAX_IDLE` kadar doluysa
    fazlası da kapatılır (sınırsız idle-soket birikmesin)."""
    if reusable:
        with _conn_pool_lock:
            bucket = _conn_pool.setdefault(key, [])
            if len(bucket) < _CONN_POOL_MAX_IDLE:
                bucket.append(conn)
                return
    try:
        conn.close()
    except Exception:
        pass


from ..authz import OutboundRefused as _OutboundRefused  # noqa: E402


REFUSED_PREFIX = "outbound refused:"


def _refused(host_name: str, err: Optional[str]) -> Optional[Dict[str, Any]]:
    """`_http_*` hata dizesi imza reddi ise (fwd_policy=strict: anahtar yok / uzak imzayı ilan etmiyor) 502 gövdesi, değilse None."""
    if err and err.startswith(REFUSED_PREFIX):
        reason = err[len(REFUSED_PREFIX):].strip()
        return {"ok": False, "error": f"{host_name}: signed identity required, request not sent ({reason})", "reason": reason}
    return None


def _ws_signed_kw(host_name: str, path: str) -> Dict[str, Any]:
    """WS el sıkışması için imza başlıkları (paylaşılan aktarıcılar panelin KENDİ kimliğiyle imzalanır). Kanca yoksa {} (davranış aynı).
    Her bağlanmada yeniden çağrılmalı (nonce). Reddedilirse (`OutboundRefused`) bağlantı kurulmaz."""
    from .. import authz
    if not authz.has_outbound_signer():
        return {}
    h = authz.outbound_service_headers(host_name, "GET", path)
    return {"additional_headers": h} if h else {}


def _signed_headers(url: str, method: str, body: Optional[bytes]) -> Dict[str, str]:
    """Uzak host'a giden istek için imza başlıkları (authz.outbound_headers). Kanca ya da bağlı kimlik yoksa {} ve host araması
    YAPILMAZ. `OutboundRefused` çağırana yükselir. Her deneme için ayrı çağrılır (nonce)."""
    from .. import authz
    if not authz.has_outbound_signer() or authz.current_principal() is None:
        return {}
    parts = urllib.parse.urlsplit(url)
    origin = f"{parts.scheme}://{parts.netloc}"
    name = next((h["name"] for h in hosts_mod.load_hosts() if str(h.get("base_url", "")).rstrip("/") == origin), "")
    return authz.outbound_headers(name, method, parts.path, body)


def _dedup_key(url: str) -> str:
    """Dedup/son-başarı anahtarı: imzalı (çok kullanıcılı) modda kimliğe göre ayrılır; yoksa A'nın imzayla aldığı yanıt B'ye servis edilirdi."""
    from .. import authz
    if authz.has_outbound_signer():
        p = authz.current_principal()
        if p is not None:
            return f"{url}\x00{p.uid}"
    return url


def _http_json(method: str, url: str, body: Optional[dict], timeout: float, dedup: bool = False) -> Tuple[int, Optional[dict], Optional[str]]:
    """Küçük stdlib-only HTTP+JSON yardımcısı — hiçbir zaman raise ETMEZ, her
    hata (status, None, kısa okunur mesaj) olarak döner; çağıranın exception
    yakalamasına gerek kalmaz.

    2026-09-14: `urllib.request.urlopen()` YERİNE `http.client` DOĞRUDAN
    kullanılıyor — CANLI BAĞLANTI SIZINTISI fix'i. Eski `with urlopen(...)
    as resp:` deseni SADECE `urlopen()` başarıyla dönüp `resp`'i bağladığında
    bağlantıyı kapatma garantisi verir; bağlantı KURULURKEN (TCP connect/TLS
    handshake) timeout olursa `resp` hiç var olmaz, `with`in `__exit__`'i hiç
    çalışmaz, ve altındaki `except` bloğu soketi kapatmadan sadece hata
    tuple'ı döner — temizlik tamamen GC'ye kalır. Canlı kanıt: node_b'in
    devtunnel relay IP'sine `ss -tanpo` ile 65 ESTABLISHED + 322 TIME-WAIT
    bağlantı bulundu, TÜMÜ claudeops-web'in kendi PID'inden (aynı hosta VS
    Code'un AÇIK kalan bağlantısı sadece 6) — STATUS_TIMEOUT_SECONDS'ı
    büyütmek (yukarıdaki not) belirtiyi seyreltti ama kaynağı düzeltmedi: her
    poll turunda tekrarlayan timeout'lar soket sızdırmaya devam ediyordu.
    Fix: bağlantıyı biz açıp `finally` içinde HANGİ aşama patlarsa patlasın
    (connect/send/read) `conn.close()` çağırıyoruz. Yan etki: `http.client`
    (urlopen'ın aksine) 4xx/5xx için exception FIRLATMAZ — `getresponse()`
    her zaman normal döner, bu da eski HTTPError-özel-durumunu gereksiz
    kılıyor (body zaten aynı şekilde okunuyor).

    2026-09-14 (aynı gün, ikinci tur): yukarıdaki fix bağlantıyı GÜVENLE
    kapatmayı garantiledi ama HER çağrı hâlâ kendi taze TCP+TLS handshake'ini
    açıyordu — VS Code'un AYNI relay'e TEK kalıcı bağlantıyla çalışmasının tam
    tersi. Artık `_pool_checkout`/`_pool_checkin` ile host başına küçük bir
    keep-alive havuzu kullanılıyor; havuzdaki bağlantı bayatlamışsa
    (`from_pool=True` iken patlarsa) TEK SEFER taze bir bağlantıyla retry
    edilir — taze açılmış bir bağlantının patlaması (`from_pool=False`)
    gerçek bir sorun demektir, onu tekrar denemek SADECE zaten-dolmuş bir
    timeout'u ikiye katlardı, o yüzden orada anında hata dönülür.

    `dedup=True` (bkz. `_inflight_starts` üstündeki not) — SADECE poll/okuma
    çağrıları (`fetch_remote_status`, `proxy_get`) verir, `proxy_action`
    HİÇBİR ZAMAN vermez: aynı URL'e zaten uçuşta bir istek varsa YENİ bağlantı
    hiç açılmadan anında dönülür — host yavaşken üst üste binen onlarca
    eşzamanlı deneme yerine TEK bir deneme bekleniyor olur. Bounce'ta hata
    DEĞİL o URL'in son BAŞARILI sonucu (`_dedup_last_good`) döner (varsa) — bkz.
    `_dedup_last_good` üstündeki not, çağıran/frontend bir tick'in atlandığını
    hiç fark etmemeli. Hiç önceki başarı yoksa (host'a eklendiği ANDA
    eşzamanlı ilk iki istek gibi) yine de busy hatası döner."""
    dk = _dedup_key(url) if dedup else url
    if dedup:
        with _inflight_lock:
            started = _inflight_starts.get(dk)
            if started is not None and (time.monotonic() - started) < _INFLIGHT_MAX_SECONDS:
                cached = _dedup_last_good.get(dk)
                if cached is not None:
                    return cached[0], cached[1], None
                return 0, None, "busy: an earlier request to this same endpoint is still in flight"
            _inflight_starts[dk] = time.monotonic()
    try:
        url_parts, path = _split_url(url)
        key = _pool_key(url_parts)
        conn_cls = _conn_cls_for(url_parts.scheme)
        data = json.dumps(body).encode("utf-8") if body is not None else None
        path, auth = _bearer(path)
        headers = {"Content-Type": "application/json", **auth} if data is not None else auth
        last_err = ""
        for _ in (1, 2):
            try:
                sig = _signed_headers(url, method, data)
            except _OutboundRefused as e:
                return 0, None, f"outbound refused: {e.reason}"
            conn, from_pool = _pool_checkout(key, conn_cls, url_parts.hostname, url_parts.port, timeout)
            sent = False
            try:
                conn.request(method, path, body=data, headers={**headers, **sig})
                sent = True
                resp = conn.getresponse()
                status = resp.status
                raw = resp.read()
            except (OSError, http.client.HTTPException) as e:
                _pool_checkin(key, conn, reusable=False)
                # FED-02: istek karşıya ULAŞMIŞ olabilir (sent) ve yöntem yan etkili (POST...) ise tekrar deneme —
                # aksiyon iki kez uygulanabilir. Okuma yöntemleri ve gönderim aşamasında patlayan istekler güvenle retry'lanır.
                if from_pool and (not sent or method.upper() in ("GET", "HEAD")):
                    last_err = _err_text(e)
                    continue
                return 0, None, _err_text(e)
            _pool_checkin(key, conn, reusable=True)
            try:
                parsed = json.loads(raw)
            except (json.JSONDecodeError, UnicodeDecodeError):
                return status, None, "bad response (not JSON)"
            if not isinstance(parsed, dict):
                return status, None, "bad response (not an object)"
            if dedup:
                with _inflight_lock:
                    _remember_good(dk, status, parsed)
            return status, parsed, None
        return 0, None, last_err
    except Exception as e:      # bozuk adres/token: çağıranlara asla fırlatılmaz
        return 0, None, _err_text(e)
    finally:
        if dedup:
            with _inflight_lock:
                _inflight_starts.pop(dk, None)


# Frontend'in `CliOptions` tipi (api/types.ts) bu 4 alanın HER cli girdisinde
# HEP var olduğunu varsayıyor — ör. `TerminalView.tsx`'in mod seçicisi hiç
# kontrolsüz `cliOpts.cyclable_modes.length` okur. Uzak host bizden eski bir
# claudeops sürümü çalıştırıyorsa (`cyclable_modes` eb5c258'de eklendi) kendi
# `/api/status`'unda bu alanı hiç döndürmez → normalize edilmeden geçirilirse
# frontend'de TypeError ile panel çöküyor (2026-09-08 canlı rapor, node_b).
_CLI_OPTIONS_FIELDS = ("models", "permission_modes", "effort_levels", "cyclable_modes")


def _normalize_cli_options(raw: Any) -> Dict[str, Dict[str, list]]:
    """Uzak host'un ham `cli_options`'ını frontend'in her zaman beklediği
    tam şekle tamamlar — eksik/bozuk alanlar sessizce `[]` olur."""
    if not isinstance(raw, dict):
        return {}
    out: Dict[str, Dict[str, list]] = {}
    for cli, opts in raw.items():
        opts = opts if isinstance(opts, dict) else {}
        out[cli] = {field: opts[field] if isinstance(opts.get(field), list) else [] for field in _CLI_OPTIONS_FIELDS}
    return out


def _orphan_brief(v: Any) -> Optional[Dict[str, Any]]:
    """Uzak host /api/status `orphan_watch` -> yalnız sayılar (ayrıntı host'ta kalır); eski host/bozuk biçim -> None."""
    if not isinstance(v, dict):
        return None
    try:
        return {"servers": int(v.get("servers") or 0), "procs": int(v.get("procs") or 0), "last_end": v.get("last_end")}
    except (TypeError, ValueError, OverflowError):     # sonsuz (`1e999`/`Infinity`): `int()` OverflowError verir
        return None


def _build_running(v: Any) -> Optional[str]:
    """Uzak host /api/status `build.running` (çalışan commit, kısa) ya da None (eski sürüm / bozuk)."""
    r = v.get("running") if isinstance(v, dict) else None
    return str(r)[:12] if r else None


def _fwd_brief(v: Any, local_now: float) -> Optional[Dict[str, Any]]:
    """Uzak host `fwd` ilanı (imzalı kimlik iletimi) -> {mode, kids, skew}: skew = uzak saat - yerel saat (sn, gecikme dahil). Ilan yok ya da
    bozuksa None (eski surum / ent_fwd_mode=off ve anahtarsiz)."""
    if not isinstance(v, dict):
        return None
    try:
        skew = round(float(v["now"]) - local_now, 1) if v.get("now") is not None else None
        if skew is not None and not math.isfinite(skew):      # NaN/Infinity JSON degil: tarayici tum yaniti reddeder
            return None
        raw_kids = v.get("kids") or []
        if not isinstance(raw_kids, list):
            return None
        kids = [str(k) for k in raw_kids][:4]
        return {"mode": str(v.get("mode") or ""), "kids": kids, "skew": skew}
    except (TypeError, ValueError):
        return None


def _tag_rows(rows: Any, host_name: str) -> list:
    """Uzak tarafın kendi "local" etiketini BİZİM bildiğimiz host adıyla EZ —
    hem REST (`fetch_remote_status`) hem WS/gRPC push-consumer'ları (aşağıda,
    capability-tier bölümü) kullanıyor, tek yerden. Uzak veri güvenilmez: dizi
    olmayan liste boş sayılır, nesne olmayan satır atlanır."""
    tagged = []
    for r in (rows if isinstance(rows, list) else []):
        if not isinstance(r, dict):
            continue
        r2 = dict(r)
        r2["host"] = host_name
        tagged.append(r2)
    return tagged


def _finalize_remote_result(host_name: str, result: Dict[str, Any]) -> Dict[str, Any]:
    """REST/WS/gRPC'nin ORTAK son adımı: host-etiketleme + cli_options
    normalizasyonu (uzak eski bir claudeops sürümü çalıştırıyor olabilir —
    bkz. `_normalize_cli_options`'ın kendi docstring'i, transport'tan
    BAĞIMSIZ bir endişe, sadece REST'e özel değil)."""
    if not result.get("ok"):
        return {"ok": False, "error": result.get("error"), **_EMPTY_REMOTE}
    return {
        "ok": True,
        "error": None,
        "sessions": _tag_rows(result.get("sessions"), host_name),
        "closed": _tag_rows(result.get("closed"), host_name),
        "retired": _tag_rows(result.get("retired"), host_name),
        "cli_list": result["cli_list"] if isinstance(result.get("cli_list"), list) else [],
        "cli_options": _normalize_cli_options(result.get("cli_options")),
        "dups": result["dups"] if isinstance(result.get("dups"), list) else [],
        "disk_clean": result.get("disk_clean") if isinstance(result.get("disk_clean"), dict) else None,
        "orphan_watch": _orphan_brief(result.get("orphan_watch")),
        "fwd": _fwd_brief(result.get("fwd"), time.time()),
        "build_running": _build_running(result.get("build")),
    }


def _fetch_status_from(base_url: str, token: str, timeout: float, dedup: bool = True) -> Tuple[Optional[dict], Optional[str]]:
    """Tek bir aday URL'e `/api/status` denemesi — `fetch_remote_status`/
    `_try_fallback_urls` arasında paylaşılan tek istek mantığı."""
    url = f"{base_url}/api/status?token={urllib.parse.quote(token, safe='')}"
    status, parsed, err = _http_json("GET", url, None, timeout, dedup=dedup)
    if err is not None or parsed is None:
        return None, err or f"http {status}"
    if not isinstance(parsed.get("sessions"), list):
        return None, "unexpected response shape"
    # Uzak `/api/status` yanıtında üst-düzey `ok` YOK (WS/gRPC çerçevelerinin
    # parse'ı `ok:True`'yu kendisi koyuyor, bkz. `_parse_ws_status_frame`), oysa
    # `_finalize_remote_result` `ok` bekliyor — `abc11e5`'ten (tier refactor'ü)
    # beri bu REST yolu sağlıklı bir host'u bile `ok:False, error:None` olarak
    # bitiriyordu: Ayarlar > Hosts "şimdi test et", REST poll yedeği ve
    # `_try_fallback_urls` (başarılı bir extra_url'i `base_url` olarak KALICI
    # promote edip yine de ok:False dönüyordu). Kopya: `_dedup_last_good` dedup
    # cache'i aynı dict'i tutuyor, yerinde değiştirilmemeli.
    return {**parsed, "ok": True}, None


def fetch_remote_status(host_record: Dict[str, str], dedup: bool = True) -> Dict[str, Any]:
    """Bir host'un `/api/status`'unu çek. Başarı/hata HER İKİ durumda da aynı
    anahtar setiyle döner (sadece `ok`/`error` farklılaşır) — çağıran
    (`merge_status`/poller) iki dalı ayrım yapmadan aynı şekilde işleyebilir.
    Sadece `base_url`'i dener — `extra_urls` fallback'i BİLEREK burada değil,
    `_try_fallback_urls`'te (poller'ın kendisinde, nadiren tetiklenir); bu
    fonksiyon her 3sn'lik tick'te çağrıldığı için sağlıklı yoldaki maliyeti
    ASLA artırmamalı."""
    name = host_record["name"]
    parsed, err = _fetch_status_from(host_record["base_url"], host_record["token"], STATUS_TIMEOUT_SECONDS, dedup=dedup)
    if err is not None:
        return {"ok": False, "error": err, **_EMPTY_REMOTE}
    return _finalize_remote_result(name, parsed)


# Fallback denemeleri nadiren (sadece sürdürülen bir arızada) tetiklendiği için
# STATUS_TIMEOUT_SECONDS'tan daha kısa tutuluyor -- bir aday ölüyse hızlı
# vazgeç, tek poll tick'ini (ve o tick'te AYNI thread'de sıradaki diğer
# host'ları) N aday × 8sn'lik bir zincirle bloklama.
FALLBACK_TIMEOUT_SECONDS = 3.0


def _is_private_lan_http(url: str) -> bool:
    """`http://<özel (RFC1918) IP literali>[:port]`: yerel ağ adresi (loopback/link-local/genel IP DEĞİL, DNS adı DEĞİL:
    DNS rebinding yok). Token şifresiz gider ama yalnız yerel ağda; sahibin `extra_urls`'e kendi yazdığı adres."""
    import ipaddress
    from urllib.parse import urlparse
    try:
        u = urlparse(url)
        if u.scheme != "http" or not u.hostname:
            return False
        ip = ipaddress.ip_address(u.hostname)
    except ValueError:
        return False
    if "%" in u.hostname:
        return False
    ip = getattr(ip, "ipv4_mapped", None) or ip
    # `is_private` genis (198.18/15, 192.0.2/24, 2001:db8::/32 de "ozel"): yalniz gercek yerel ag araliklari
    return any(ip in ipaddress.ip_network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"))


def _candidate_allowed(base_url: str, candidate: str, extras: Sequence[str] = ()) -> bool:
    """TBD#53 (b): kayıtlı `base_url` https:// ise http:// aday token'ı şifresiz göndereceği için DENENMEZ. İSTİSNA
    (19 Kas, sahip isteği: node_a LAN'dan hızlı erişim): aday özel-ağ IP literali ise (`_is_private_lan_http`) izinli.
    Kural `extra_urls`'teki https adresine de bakar: `base_url` LAN adresine geçince https adresi oraya taşınır."""
    secure = any(str(u).lower().startswith("https://") for u in (base_url, *extras))
    if secure and not candidate.lower().startswith("https://"):
        return _is_private_lan_http(candidate) or hosts_mod._is_reach_loopback(candidate)   # reach dinleyicisi: loopback, menzil kendisi şifreler
    return True


def _apply_probe_choice(host_record: Dict[str, Any]) -> None:
    """Poller turunda: `host_probe` periodic işinin depoya yazdığı en hızlı SAĞLIKLI adres `base_url`ten farklıysa ona geçer
    (`promote_base_url`: eski adres `extra_urls` başında yedek kalır). AĞA GİTMEZ, yalnız (mtime-önbellekli) dosya okur."""
    if not host_record.get("extra_urls"):
        return
    try:
        from .. import host_probe
        best = host_probe.choose_for(host_record)
        if best:
            hosts_mod.promote_base_url(host_record["name"], best)
            host_probe.note_switch(host_record["name"])             # histerezis: bir süre yeniden geçiş yok
            diag_log("host_url_picked", name=host_record["name"], old=host_record.get("base_url"), new=best)
    except Exception:
        pass


def _try_fallback_urls(host_record: Dict[str, Any]) -> Optional[Dict[str, Any]]:
    """`base_url` başarısız olduğunda `extra_urls`'i sırayla dener; biri
    çalışırsa `hosts_mod.promote_base_url()` ile onu kalıcı hale getirir ve
    başarılı sonucu döner. Hiçbiri çalışmazsa `None` (çağıran normal hata
    yoluna devam eder) -- extra_urls hiç yoksa hemen `None`, hiçbir istek
    atılmaz.

    TOBEDECIDED#53 (2026-09-27 güvenlik turu, Codex F13 + Antigravity SEC-12
    + deepseek Y3, üçü de bağımsız buldu) — 2026-09-30 karar (b) UYGULANDI:
    kayıtlı `base_url` https:// ise, http:// bir aday DENENMEZ BİLE (skip,
    `continue`) — deneme = `_fetch_status_from`'un token'ı o adaya GÖNDERMESİ
    demek, "önce dene sonra promote etme/etme" ayrımı token'ı şifresiz
    göndermeyi ZATEN engellemiyordu. Eskiden: HTTPS düşünce sessizce (kullanıcı
    hiç fark etmeden) bir http:// adaya geçilip KALICI hale getiriliyordu —
    artık böyle bir aday tamamen atlanıyor; TÜM adaylar bu şekilde elenirse
    fonksiyon `None` döner, host normal "bağlı değil" hata yoluna düşer (ARTIK
    otomatik toparlanma YOK — bilinçli trade-off, kullanıcı onayladı: HTTPS
    kalıcı arızalanırsa host'a erişim için base_url'i elle http:// yapmak ya
    da HTTPS'i onarmak gerekir). `base_url`'in KENDİSİ zaten http:// ise bu
    kısıtlama uygulanmaz — kullanıcı o host için şifresiz bağlantıyı ZATEN
    bilerek kaydetmiş, başka bir http:// adaya geçmek YENİ bir geriletme
    değil."""
    extras = host_record.get("extra_urls") or []
    if not extras:
        return None
    name = host_record["name"]
    token = host_record["token"]
    for candidate in extras:
        if not _candidate_allowed(host_record.get("base_url", ""), candidate, extras):
            diag_log("host_fallback_http_skipped", name=name, candidate=candidate)
            continue
        parsed, err = _fetch_status_from(candidate, token, FALLBACK_TIMEOUT_SECONDS)
        if err is None:
            try:
                hosts_mod.promote_base_url(name, candidate)
            except LockError as e:      # yoklama turu düşmesin: sonuç kullanılır, kalıcı geçiş sonraki turda
                diag_log("host_promote_lock_busy", name=name, error=str(e)[:200])
            return _finalize_remote_result(name, parsed)
    return None


_cache_lock = threading.Lock()
_cache: Dict[str, Dict[str, Any]] = {}  # host adı -> fetch_remote_status() sonucu
# host adı -> son GERÇEKTEN başarılı (ok:true) sonuç. `_cache`'in aksine hiçbir
# zaman ok:false'a düşmez — `_record_poll_result` stale-while-error'ı HER
# ardışık hatada BUNA karşı uygular (2026-09-14 fix, bkz. TODO.md "6. poll
# denemesinde siliyor" maddesi: eskiden `_cache.get(name)` kullanılıyordu, o
# da 5. hatada BİR KERE ok:false'a düşünce 6. hata artık "prev ok değildi"
# sayıp session listesini TAMAMEN siliyordu — CONSECUTIVE_FAILURES_BEFORE_ERROR
# toleransı sadece silinmeyi 5.'ten 6. hataya erteliyordu, önlemiyordu).
_last_good: Dict[str, Dict[str, Any]] = {}


def _apply_stale_while_error(prev: Optional[Dict[str, Any]], result: Dict[str, Any]) -> Dict[str, Any]:
    """Bir poll/test sonucunu cache'e yazmadan ÖNCE "stale-while-error" uygular:
    `result` başarısızsa VE öncesinde BAŞARILI bir `prev` varsa, sessions/
    closed/retired/cli_list/cli_options/dups eskisinden KORUNUR (sadece ok/
    error güncellenir) — node_b-tarzı "isolated blip" (TOBEDECIDED #19) tek
    kötü bir pollda o host'un TÜM session satırlarını/terminal effort-mode-
    model kutularını sessizce kaybetmesin diye (2026-09-09 canlı rapor:
    "ancient-script-pipeline-fd" (node_b) terminalinde effort/perm kutuları
    gitmişti — kök sebep TAM buydu: host'un normal blip'i sırasında
    `merge_status()`'un `data.sessions`'a eklediği satır TAMAMEN siliniyordu,
    sadece cli_options boş kalmıyordu — `TerminalView.tsx`'in `session =
    data?.sessions.find(...)` bulamayınca hem effort hem mode/perm kutusu
    BİRLİKTE kayboluyordu). Kalıcı/gerçek bir kopuşta `ok`/`error` yine de HER
    ZAMAN taze/doğru kalır (Hosts UI'ının bağlı/erişilemez rozeti hiç
    yanılmaz) — sadece session LİSTESİ bir sonraki başarılı poll'a kadar
    bayatlar. Hiç önceki başarılı cache yoksa (host hiç bağlanamadı/zaten
    başarısızdı) korunacak bir şey yok, `result` olduğu gibi kullanılır."""
    if not result["ok"] and prev is not None and prev.get("ok"):
        return {**prev, "ok": False, "error": result["error"]}
    return result


# `TerminalView.tsx`'in kendi `CONSECUTIVE_FAILURES_BEFORE_ERROR` sabiti/deseniyle
# AYNI eşik+gerekçe (node_b'in "isolated blip"leri — TOBEDECIDED #19): tek bir
# başarısız poll'u ANINDA "bağlı değil" saymak, VS Code'un kendi (uzun ömürlü,
# tekrar-handshake gerektirmeyen) bağlantısıyla hiç kopmayan kullanıcıya karşı
# panelin rozetini gereksiz/yanıltıcı biçimde kırmızıya çeviriyordu (2026-09-09
# canlı rapor: "vscode'da hiç kopmuyorum ama UI'de node_b hep kopmuş görünüyor").
# 3sn'lik poll periyoduyla 5 ardışık hata ~15sn'lik bir tolerans penceresi
# demek — gerçek/uzun süren bir kopuşu hâlâ doğru şekilde yakalar, sadece
# tek-seferlik blip'leri rozete hiç yansıtmaz.
CONSECUTIVE_FAILURES_BEFORE_ERROR = 5
# Push akışı bu kadar süre HİÇ çerçeve getirmezse ölü sayılır: sunucu kalp atışı 30 sn (`web_ws._HEARTBEAT_SECONDS`),
# değnekçi tazelik eşiği 60 sn (`REMOTE_STALE_SECONDS`); 45 sn = kalp atışı + pay, eşikten ÖNCE toparlanır.
STATUS_PUSH_SILENCE_SECONDS = 45.0
_last_try_at: Dict[str, float] = {}      # host adı -> son yoklama denemesi (başarılı ya da değil; `steward status` gösterir)
_fail_streak: Dict[str, int] = {}  # host adı -> ardışık başarısız poll sayısı
# host adı -> işlenen push karesi sayısı. REST yoklaması istek ÖNCESİ değeri saklar; arada kare geldiyse sonucu eskidir (H3).
_push_seq: Dict[str, int] = {}
# host adı -> son GERÇEKTEN başarılı sonucun zamanı (epoch). Değnekçinin "host kapalı" tazelik kuralı buna bakar
# (`last_ok_at`): `_apply_stale_while_error`'ın koruduğu bayat satırlarla karar vermesin (TODO 2026-10-20 (14)).
_last_ok_at: Dict[str, float] = {}


def _push_mark(name: str) -> int:
    with _cache_lock:
        return _push_seq.get(name, 0)


def _record_poll_result(name: str, result: Dict[str, Any], *, pushed: bool = False,
                        since: Optional[int] = None) -> None:
    """`_apply_stale_while_error`'ın ÜSTÜNE, ardışık-hata toleransı ekler:
    eşiğin ALTINDA bir başarısızlık (önceki cache zaten `ok:true` olduğu
    sürece) `_cache`'e HİÇ yazılmaz — o tick sanki hiç olmamış gibi, önceki
    başarılı durum aynen kalır (TerminalView.tsx'in aynı isimli deseninde
    olduğu gibi, aşağıya "return" ile atlama). Eşik aşılınca (ya da hiç
    önceki başarılı cache yoksa — YENİ eklenmiş/gerçekten bozuk bir host'un
    İLK hatası ANINDA görünsün diye, orada tolerans YOK) `_apply_stale_while_
    error`'a düşer. `test_now()` de BUNU çağırır ama kendi HTTP yanıtı için
    hep `result`'ın (bu fonksiyonun değil) taze/gerçek `ok`/`error`'ını
    kullanır — kullanıcının bilerek bastığı "şimdi test et" bir blip'in
    arkasına gizlenmemeli, sadece PAYLAŞILAN arka-plan sayacını besler."""
    with _cache_lock:
        _last_try_at[name] = time.time()
        if pushed:
            _push_seq[name] = _push_seq.get(name, 0) + 1
        elif since is not None and _push_seq.get(name, 0) != since:
            return      # istek sürerken push karesi geldi: bu REST sonucu (başarı ya da hata) ondan eski
        if result["ok"]:
            _fail_streak[name] = 0
            _cache[name] = result
            _last_good[name] = result
            _last_ok_at[name] = time.time()
            return
        streak = _fail_streak.get(name, 0) + 1
        _fail_streak[name] = streak
        prev_good = _last_good.get(name)
        if streak < CONSECUTIVE_FAILURES_BEFORE_ERROR and prev_good is not None:
            return
        _cache[name] = _apply_stale_while_error(prev_good, result)


def _poll_host(h: Dict[str, Any]) -> None:
    _apply_probe_choice(h)      # en hızlı SAĞLIKLI adres: `host_probe` deposundan okunur (ağa gitmez)
    # Tier "rest" değilse VE canlı bir push-consumer varsa/başlatılabildiyse
    # bu tick REST'e HİÇ gitmiyor (asıl kazanç) — consumer'ın kendisi her
    # mesajda `_record_poll_result`'ı zaten çağırıyor. Consumer yoksa/
    # başlatılamadıysa (ya da tier zaten "rest") bugünkü gibi REST fetch —
    # bir push tier'in bozulması SESSİZCE REST'e düşer, asla "gitti" gibi
    # görünmez (bkz. _ensure_status_consumer'ın kendi docstring'i).
    if _ensure_status_consumer(h):
        return
    mark = _push_mark(h["name"])
    result = fetch_remote_status(h)
    if not result["ok"] and h.get("extra_urls"):
        # Sağlıklı host bu bloğa hiç girmiyor (result["ok"] zaten True) --
        # tam CONSECUTIVE_FAILURES_BEFORE_ERROR eşiğini geçerken (node_b-tarzı
        # kısa blip'lerde ASLA, ilk kez "gerçek" arıza sayılan tick'te) bir
        # kez dene, sonra host gerçekten sürdürülen bir arızadaysa her 3sn'de
        # bir TÜM extra_urls'i yoklamak yerine ~20 tick'te (~60sn) bir.
        streak_next = _fail_streak.get(h["name"], 0) + 1
        if streak_next == CONSECUTIVE_FAILURES_BEFORE_ERROR or streak_next % 20 == 0:
            fallback = _try_fallback_urls(h)
            if fallback is not None:
                result = fallback
    _record_poll_result(h["name"], result, since=mark)


def _poll_once() -> None:
    current = hosts_mod.load_hosts()
    current_names = {h["name"] for h in current}
    for h in current:
        try:
            _poll_host(h)
        except Exception as e:      # bir host'un hatası turu kesmesin
            _record_poll_result(h["name"], {"ok": False, "error": _err_text(e), **_EMPTY_REMOTE})
    # Silinmiş host'ları cache'ten temizle (merge_status zaten load_hosts()'a
    # göre iterate ediyor, bu sadece belleğin büyümemesi için).
    with _cache_lock:
        for stale in list(_cache):
            if stale not in current_names:
                del _cache[stale]
                _fail_streak.pop(stale, None)
                _last_good.pop(stale, None)
                _last_ok_at.pop(stale, None)
                _last_try_at.pop(stale, None)
                _push_seq.pop(stale, None)
    _reap_status_consumers(current_names)


POLLER_STALL_SECONDS = 90.0        # poller bu kadar süredir tur bitirmediyse takılı/ölü sayılır (tur normalde saniyeler sürer)
WATCHDOG_INTERVAL_SECONDS = 15.0
_poller_lock = threading.Lock()
_poller_started = False
_poller_gen = 0                    # her yeniden başlatmada artar; eski (takılıp sonra uyanan) thread kendiliğinden çıkar
_poller_beat = 0.0                 # son tamamlanan turun monotonic zamanı
_poller_thread: Optional[threading.Thread] = None
_poller_restarts = 0


def _poller_loop(gen: int = 0) -> None:
    global _poller_beat
    while gen == _poller_gen:
        try:
            _poll_once()
        except Exception:
            # web_ws._broadcaster_loop ile AYNI disiplin: tek kötü bir tur
            # (ör. hosts.json eşzamanlı yazımla yarışır) daemon'ı sonsuza
            # kadar öldürmesin — bir sonraki tick tekrar dener.
            pass
        _poller_beat = time.monotonic()
        time.sleep(POLL_INTERVAL_SECONDS)


def _spawn_poller_locked() -> None:
    global _poller_gen, _poller_thread, _poller_beat
    _poller_gen += 1
    _poller_beat = time.monotonic()
    _poller_thread = threading.Thread(target=_poller_loop, args=(_poller_gen,), daemon=True, name="host-poller")
    _poller_thread.start()


def poller_health() -> Dict[str, Any]:
    """Poller'ın sağlığı: `alive` (thread canlı), `age` (son tamamlanan turdan beri sn), `restarts` (watchdog yeniden başlatma sayısı)."""
    with _poller_lock:
        th, beat, restarts = _poller_thread, _poller_beat, _poller_restarts
    return {"alive": bool(th is not None and th.is_alive()), "age": int(time.monotonic() - beat) if beat else None,
            "restarts": restarts}


def ensure_poller_alive() -> bool:
    """Watchdog: poller thread'i ölmüşse ya da `POLLER_STALL_SECONDS`tir tur bitirmemişse (ağ çağrısında takılı) YENİSİNİ
    başlatır (eskisi, uyanırsa, nesil uyuşmazlığıyla kendiliğinden çıkar). Yeniden başlatıldıysa True."""
    global _poller_restarts
    with _poller_lock:
        if not _poller_started:
            return False
        th = _poller_thread
        stalled = (time.monotonic() - _poller_beat) > POLLER_STALL_SECONDS
        if th is not None and th.is_alive() and not stalled:
            return False
        _poller_restarts += 1
        _spawn_poller_locked()
    diag_log("host_poller_restarted", dead=not (th is not None and th.is_alive()), stalled=stalled)
    return True


def _watchdog_loop() -> None:
    while True:
        time.sleep(WATCHDOG_INTERVAL_SECONDS)
        try:
            ensure_poller_alive()
        except Exception:
            pass


def start_remote_poller() -> None:
    """`run()`'dan BİR KEZ çağrılır (web_ws.start_broadcaster ile aynı yerden,
    aynı desen). İkinci çağrı no-op. Poller + onu izleyen watchdog thread'i."""
    global _poller_started
    from .. import front
    if front.poller_owned_by_rust():
        # B3b-2 (TBD#532): yoklamanın tek sahibi copsd (`front_poller_owner`); Python poller + watchdog + akış tüketicileri açılmaz.
        diag_log("host_poller_owned_by_rust")
        return
    with _poller_lock:
        if _poller_started:
            return
        _poller_started = True
        _spawn_poller_locked()
    threading.Thread(target=_watchdog_loop, daemon=True, name="host-poller-watchdog").start()


_PROBE_MIN_GAP_SECONDS = 15.0
_probe_at: Dict[str, float] = {}
_probe_lock = threading.Lock()


def probe_host(name: str, now: Optional[float] = None) -> Optional[bool]:
    """Hafif tek yoklama (`/api/status`) + sonucu poller ile AYNI yoldan kaydeder (`_record_poll_result`): başarıda host hemen
    taze olur. Host başına en çok `_PROBE_MIN_GAP_SECONDS`te bir; atlanırsa None, aksi halde başarı (True/False). Fırlatmaz.
    Değnekçi, host "kapalı" görünürken poller/akış sessiz kalsa bile her tick'te toparlanmayı yakalasın diye çağırır."""
    t = time.monotonic() if now is None else now
    with _probe_lock:
        if t - _probe_at.get(name, -1e9) < _PROBE_MIN_GAP_SECONDS:
            return None
        _probe_at[name] = t
    try:
        rec = next((h for h in hosts_mod.load_hosts() if h["name"] == name), None)
        if rec is None:
            return None
        mark = _push_mark(name)
        result = fetch_remote_status(rec, dedup=False)
        _record_poll_result(name, result, since=mark)
        return bool(result.get("ok"))
    except Exception:
        return False


def _rust_stamp(name: str, key: str) -> float:
    row = _rust_hosts().get(name)
    try:
        return float(row.get(key) or 0.0) if isinstance(row, dict) else 0.0
    except (TypeError, ValueError):
        return 0.0


def last_try_at(name: str) -> float:
    with _cache_lock:
        local = float(_last_try_at.get(name) or 0.0)
    return max(local, _rust_stamp(name, "last_try_at"))


_RUST_SNAP_TTL = 1.0
_rust_snap_lock = threading.Lock()
_rust_snap: Tuple[float, Optional[Dict[str, Any]]] = (-1e9, None)


def _rust_hosts() -> Dict[str, Any]:
    """B3b-2: poller sahibi copsd ise onun iç ucundan host satırları ({} = sahip Python ya da ulaşılamadı). Sonuç `_RUST_SNAP_TTL`
    sn paylaşılır (başarısızlık da: copsd kapalıyken her okuma bağlanmaya çalışmasın)."""
    global _rust_snap
    from .. import front
    if not front.poller_owned_by_rust():
        return {}
    now = time.monotonic()
    with _rust_snap_lock:
        t, snap = _rust_snap
    if now - t >= _RUST_SNAP_TTL:
        snap = front.hosts_cache()
        with _rust_snap_lock:
            _rust_snap = (now, snap)
    return (snap or {}).get("hosts") or {}


def get_cached(name: str) -> Optional[Dict[str, Any]]:
    rust = _rust_hosts().get(name)
    if isinstance(rust, dict) and isinstance(rust.get("status"), dict):
        return dict(rust["status"])
    with _cache_lock:
        c = _cache.get(name)
        return dict(c) if c is not None else None


def last_ok_at(name: str) -> float:
    """Host'un son başarılı poll/push zamanı (epoch; hiç olmadıysa 0.0). Salt okur, uzağa gitmez (poller sahibi copsd ise loopback iç uç, 1 sn paylaşımlı)."""
    with _cache_lock:
        local = float(_last_ok_at.get(name) or 0.0)
    return max(local, _rust_stamp(name, "last_ok_at"))


def test_now(name: str) -> Optional[Dict[str, Any]]:
    """Bir host'u arka plan poller'ının bir sonraki 3sn'lik tur'unu (ya da,
    az önce eklenmiş bir host için, HİÇ poll edilmemiş olma durumunu — `ok:
    false, "not polled yet"`) beklemeden HEMEN test eder — Settings/Hosts'un
    "şimdi test et" düğmesi + host ekleme akışı bunu çağırır. `fetch_remote_status`
    ile AYNI senkron/never-raise garantisini taşır (ağ çağrısı burada, çağıran
    thread'i STATUS_TIMEOUT_SECONDS'a kadar bloklar). Sonucu `_cache`'e de yazar
    ki (a) bu çağrıdan hemen sonraki bir `merge_status()`/`/api/hosts` GET taze
    veriyi görsün, (b) arka plan poller'ının BİR SONRAKİ tur'u bunun üstüne
    yazsa bile (aynı sonucu tekrar bulacağı için) kayıp/gerileme olmaz. Host
    kayıtlı değilse `None` (çağıran "unknown host" hatası üretir). Cache
    yazımı `_record_poll_result()`'a (stale-while-error + ardışık-hata
    toleransı, arka plan poller'ıyla PAYLAŞILAN aynı state) devredilir, AMA
    dönüş değeri HER ZAMAN bu çağrının kendi taze `result`'ı — kullanıcının
    bilerek bastığı "şimdi test et" düğmesi paylaşılan toleransın arkasına
    gizlenmemeli, gerçek/anlık sonucu görmeli (sadece arka plandaki PAYLAŞILAN
    sayacı besler, kendi yanıtını yumuşatmaz)."""
    host_record = hosts_mod.get_host(name)
    if host_record is None:
        return None
    mark = _push_mark(name)
    result = fetch_remote_status(host_record, dedup=False)
    _record_poll_result(name, result, since=mark)
    # Hysteresis'i BYPASS eden taze bir probe — paylaşılan tier state'i
    # besler (arka plan prober'ıyla AYNI ilke `ok`/`error` için zaten
    # uygulanıyordu) ama dönüş değeri HER ZAMAN bu çağrının kendi taze
    # sonucu, kullanıcının bilerek bastığı "şimdi test et" smoothing'in
    # arkasına gizlenmemeli.
    fresh_tier = _probe_tier(host_record)
    _update_tier(name, fresh_tier)
    return {**result, "tier": fresh_tier}


def merge_status(local_payload: Dict[str, Any], open_mirrors: Optional[Collection[str]] = None) -> Dict[str, Any]:
    """`local_payload` zaten `_status_payload()`'ın hesapladığı, her
    sessions/closed/retired girdisine `"host": LOCAL_HOST_NAME` etiketlenmiş
    dict — burada SADECE poller cache'i okunur, asla network'e gidilmez.
    Her zaman bir `"hosts"` anahtarı ekler (kayıtlı host yoksa bile boş liste
    — frontend tipinin hep-var-olan bir alan bekleyebilmesi için).

    `open_mirrors`: bu makinenin masaüstünde ŞU AN açık `cops watch` görüntüleyicilerinin `"host:ad"` kümesi
    (`discovery.find_sessions(mirrors_out=...)` fleet taramasıyla aynı turda toplar). Verilirse uzak `sessions`
    satırları `mirror_open: bool` ile işaretlenir (panelde "masaüstüne aç" düğmesindeki açık/kapalı noktası; kaynak
    `_open_mirror_window`un "zaten açık" denetimiyle AYNI, ikisi birbirine ters düşemez). Verilmezse alan HİÇ
    eklenmez: "bilinmiyor" ile `False` ("kapalı") karıştırılmasın. Satırlar KOPYALANIR: `get_cached` yüzeysel kopya
    verir, satır dict'leri poller önbelleğiyle paylaşımlı, yerinde değiştirmek onu bozardı."""
    registered = hosts_mod.load_hosts()
    hosts_status: List[Dict[str, Any]] = []
    for h in registered:
        name = h["name"]
        cached = get_cached(name)
        if cached is None:
            # Henüz hiç poll edilmedi (yeni eklendi) — sessizce yok sayma,
            # frontend'in "bu host var ama henüz durum bilinmiyor" göstermesi
            # için placeholder.
            hosts_status.append({
                "name": name, "ok": False, "error": "not polled yet",
                "cli_list": [], "cli_options": {}, "dups": [],
            })
            continue
        rows = cached["sessions"]
        if open_mirrors is not None:
            rows = [{**r, "mirror_open": f"{name}:{r.get('name')}" in open_mirrors} for r in rows]
        local_payload["sessions"].extend(rows)
        local_payload["closed"].extend(cached["closed"])
        local_payload["retired"].extend(cached["retired"])
        hosts_status.append({
            "name": name, "ok": cached["ok"], "error": cached.get("error"),
            "cli_list": cached["cli_list"], "cli_options": cached["cli_options"],
            "dups": cached["dups"], "disk_clean": cached.get("disk_clean"),
            "orphan_watch": cached.get("orphan_watch"), "fwd": cached.get("fwd"), "build_running": cached.get("build_running"),
        })
    local_payload["hosts"] = hosts_status
    # `local_payload["sessions"]/["closed"]/["retired"]` geldiğinde zaten
    # `settings.fleet_sort`'a göre sıralı (web.py._status_payload) — ama
    # yukarıdaki extend() her host'un kendi bloğunu SONA ekliyor, tek bir
    # global sıraya KARIŞTIRMIYOR. AYNI mod+key ile yeniden sort edince uzak
    # host'ların grupları doğru yere düşer (host farklı olsa bile groupByCwd
    # zaten host'u da anahtara katıyor, bkz. groupByCwd.ts groupKey — burada
    # tek host içeriden karışmaz, sadece host BLOKLARI birbirine düzgün
    # serpiştirilir). `_status_payload()`'la AYNI kural: sadece "cwd" cwd-
    # first, başka her değer (boş dahil) name-first varsayılanına düşer
    # (bkz. o fonksiyondaki 2026-09-23 notu).
    fleet_sort = load_settings().get("fleet_sort") or "name"

    def _text(v: Any) -> str:
        return v.lower() if isinstance(v, str) else ""      # uzak satır güvenilmez: alan yok/null/metin değil = boş

    def _row_key(r: Dict[str, Any]) -> Any:
        cwd, nm = _text(r.get("cwd")), _text(r.get("name"))
        return (cwd, nm) if fleet_sort == "cwd" else (nm, cwd)
    local_payload["sessions"].sort(key=_row_key)
    local_payload["closed"].sort(key=_row_key)
    local_payload["retired"].sort(key=_row_key)
    return local_payload


def proxy_action(path: str, host_name: str, body: Dict[str, Any],
                 timeout: Optional[float] = None) -> Tuple[Dict[str, Any], int]:
    """`path`'i `host_name`'e proxy'ler. Giden body'deki `host` hep "local"a
    zorlanır (bkz. modül docstring'i — 2. hop'u yapısal olarak imkansız kılan
    zorlama, KALDIRMA). Transport hatası → (200, ok:false) — bu codebase'in
    zaten kullandığı "aksiyon hatası = 200 + ok:false" konvansiyonuyla aynı
    (bkz. web.py'deki _err() kullanımları — sadece malformed-request'ler 400
    dönüyor, gerçek aksiyon hataları hep 200).

    `timeout`: verilmezse `ACTION_TIMEOUT_SECONDS` (panel yolu değişmez); uzak
    değnekçi eylemleri daha kısa verir (input/handover 60, start 120 sn)."""
    host = hosts_mod.get_host(host_name)
    if host is None:
        return {"ok": False, "error": f"unknown host: {host_name}", "code": "unknown_host"}, 200
    if path in SECRET_BODY_PATHS and "value" in body and not _secret_safe_url(host["base_url"]):
        return {"ok": False, "error": f"{host_name}: address is plain http, key not sent (use an https or loopback address)",
                "code": "insecure_host"}, 200
    outgoing = dict(body)
    outgoing["host"] = LOCAL_HOST_NAME
    url = f"{host['base_url']}{path}?token={urllib.parse.quote(host['token'], safe='')}"
    status, parsed, err = _http_json("POST", url, outgoing, ACTION_TIMEOUT_SECONDS if timeout is None else timeout)
    ref = _refused(host_name, err)
    if ref is not None:
        return ref, 502
    if err is not None or parsed is None:
        return {"ok": False, "error": f"{host_name} unreachable: {err or f'http {status}'}", "code": "host_unreachable"}, 200
    return parsed, status


TERM_RETRY_PATHS = ("/api/term/input", "/api/term/raw", "/api/term/key")
TERM_ATTEMPT_TIMEOUT = 12.0
TERM_MAX_ATTEMPTS = 3


def proxy_term_action(path: str, host_name: str, body: Dict[str, Any]) -> Tuple[Dict[str, Any], int]:
    """Terminal girdisi için güvenilir teslim: istemci `input_id` verdiyse deneme başına kısa zaman aşımı (12 sn) ve en çok 3
    deneme AYNI `input_id` ile (uzak taraf tekrarı yazmadan ok:true döner, bkz. `term_dedup`). Yalnız TAŞIMA hatası
    ("unreachable") yeniden denenir; uzağın kendi ok:false cevabı (oturum yok, masked) olduğu gibi döner. `input_id` yoksa
    eski davranış (tek deneme, `ACTION_TIMEOUT_SECONDS`)."""
    from .. import term_dedup
    if path not in TERM_RETRY_PATHS or term_dedup.valid_id(body.get("input_id")) is None:
        return proxy_action(path, host_name, body)
    res: Dict[str, Any] = {}
    status = 200
    for _ in range(TERM_MAX_ATTEMPTS):
        res, status = proxy_action(path, host_name, body, timeout=TERM_ATTEMPT_TIMEOUT)
        if res.get("ok") is not False or " unreachable" not in str(res.get("error", "")):
            return res, status
    return res, status


def _http_raw(url: str, timeout: float, dedup: bool = False) -> Tuple[int, Optional[bytes], Optional[Dict[str, str]], Optional[str]]:
    """`_http_json()`'ın binary-passthrough kardeşi — `/api/files/download`
    proxy'si için JSON parse ETMEDEN ham body + seçili header'ları
    (content-type, content-disposition) döner. Aynı 'hiçbir zaman raise
    etmez' disiplini + aynı garantili-kapatma fix'i + aynı keep-alive havuzu
    + aynı tek-uçuş dedup'ı (bkz. `_http_json` docstring'i, 2026-09-14
    bağlantı sızıntısı + pooling + dedup fix'leri)."""
    if dedup:
        with _inflight_lock:
            started = _inflight_starts.get(url)
            if started is not None and (time.monotonic() - started) < _INFLIGHT_MAX_SECONDS:
                return 0, None, None, "busy: an earlier request to this same endpoint is still in flight"
            _inflight_starts[url] = time.monotonic()
    try:
        url_parts, path = _split_url(url)
        path, auth = _bearer(path)
        key = _pool_key(url_parts)
        conn_cls = _conn_cls_for(url_parts.scheme)
        last_err = ""
        for _ in (1, 2):
            try:
                sig = _signed_headers(url, "GET", None)
            except _OutboundRefused as e:
                return 0, None, None, f"outbound refused: {e.reason}"
            conn, from_pool = _pool_checkout(key, conn_cls, url_parts.hostname, url_parts.port, timeout)
            try:
                conn.request("GET", path, headers={**auth, **sig})
                resp = conn.getresponse()
                status = resp.status
                body = resp.read()
                headers = {k: v for k, v in resp.getheaders() if k.lower() in ("content-type", "content-disposition")}
            except (OSError, http.client.HTTPException) as e:
                _pool_checkin(key, conn, reusable=False)
                if from_pool:
                    last_err = _err_text(e)
                    continue
                return 0, None, None, _err_text(e)
            _pool_checkin(key, conn, reusable=True)
            return status, body, headers, None
        return 0, None, None, last_err
    except Exception as e:      # bozuk adres/token: çağıranlara asla fırlatılmaz
        return 0, None, None, _err_text(e)
    finally:
        if dedup:
            with _inflight_lock:
                _inflight_starts.pop(url, None)


def proxy_get(path: str, host_name: str, query: Dict[str, str], dedup: bool = True,
              timeout: Optional[float] = None) -> Tuple[Dict[str, Any], int]:
    """4 JSON GET route (`GET_HOST_ROUTED_PATHS`) için — `proxy_action()`'ın
    query-string kardeşi, aynı hata/status konvansiyonu.

    `dedup=False`: üst üste binen aynı-URL isteğini "busy" ile geri çevirme ve sonucu `_dedup_last_good`'da SAKLAMA.
    Poll edilen az sayıda sabit URL için (terminal çıktısı, durum) yararlı olan bu önbellek URL başına bir kayıt tutar
    ve hiç temizlenmez; her sayfası ayrı URL olan tek-seferlik istekler (`/api/term/history`: oturum, başlangıç, bitiş)
    onu sınırsız şişirirdi (sayfa başına ~10-30 KB, panel haftalarca açık).

    `timeout`: verilmezse `TERM_READ_TIMEOUT_SECONDS` (değnekçinin tick başına okuma bütçesi daha kısa verir)."""
    host = hosts_mod.get_host(host_name)
    if host is None:
        return {"ok": False, "error": f"unknown host: {host_name}", "code": "unknown_host"}, 200
    q = {k: v for k, v in query.items() if k != "host"}
    q["token"] = host["token"]
    url = f"{host['base_url']}{path}?{urllib.parse.urlencode(q)}"
    status, parsed, err = _http_json("GET", url, None, TERM_READ_TIMEOUT_SECONDS if timeout is None else timeout,
                                     dedup=dedup)
    ref = _refused(host_name, err)
    if ref is not None:
        return ref, 502
    if err is not None or parsed is None:
        return {"ok": False, "error": f"{host_name} unreachable: {err or f'http {status}'}", "code": "host_unreachable"}, 200
    return parsed, status


def proxy_get_raw(path: str, host_name: str, query: Dict[str, str]) -> Tuple[Optional[bytes], int, Optional[Dict[str, str]], Optional[str]]:
    """`/api/files/download` için — `proxy_get()`'in binary kardeşi."""
    host = hosts_mod.get_host(host_name)
    if host is None:
        return None, 200, None, f"unknown host: {host_name}"
    q = {k: v for k, v in query.items() if k != "host"}
    q["token"] = host["token"]
    url = f"{host['base_url']}{path}?{urllib.parse.urlencode(q)}"
    status, body, headers, err = _http_raw(url, ACTION_TIMEOUT_SECONDS, dedup=True)
    if err is not None and err.startswith(REFUSED_PREFIX):
        return None, 502, None, f"{host_name}: signed identity required, request not sent ({err[len(REFUSED_PREFIX):].strip()})"
    if err is not None:
        return None, 200, None, f"{host_name} unreachable: {err}"
    return body, status, headers, None


class _BoundedReader:
    """`conn.request(body=...)`'a doğrudan geçirilebilir ince bir sarmalayıcı
    — bir soket-destekli `rfile`'ı (kalıcı bağlantı, doğal bir EOF'u yok)
    `content_length` baytıyla sınırlar. `http.client`'ın body=file-like
    desteği `.read(n)`'i KENDİSİ `blocksize` (8192) parçalar halinde çağırıp
    `sendall` eder — yani bu sarmalayıcı sayesinde bir upload'ın TAMAMI
    hiçbir noktada (ne burada ne karşı taraftaki soket buffer'ında) tek bir
    `bytes` nesnesi olarak belleğe alınmaz, uçtan uca stream'lenir."""
    __slots__ = ("_f", "_remaining")

    def __init__(self, f: Any, length: int) -> None:
        self._f = f
        self._remaining = length

    def read(self, n: int = -1) -> bytes:
        if self._remaining <= 0:
            return b""
        n = self._remaining if n is None or n < 0 else min(n, self._remaining)
        chunk = self._f.read(n)
        if not chunk and n > 0:     # istemci erken kapattı: yarım gövdeyle host yanıtını beklemek yerine hemen düş
            raise ConnectionAbortedError(f"upload body ended early, {self._remaining} bytes missing")
        self._remaining -= len(chunk)
        return chunk


def proxy_post_raw(path: str, host_name: str, query: Dict[str, str], body_stream: Any,
                    content_length: int, content_type: str) -> Tuple[Dict[str, Any], int]:
    """`/api/files/upload` için — `proxy_action()`'ın (JSON body) VE
    `proxy_get_raw()`'ın (binary YANIT) ikisinden de farklı: binary REQUEST
    body'yi `body_stream`'den (`web.py`'nin `self.rfile`'ı) `content_length`
    kadar `_BoundedReader` ile STREAM'leyerek host'a gönderir, JSON yanıt
    döner.

    BİLEREK havuzsuz (diğer proxy fonksiyonlarının `_pool_checkout`/`_pool_
    checkin`'inin AKSİNE): havuzdaki bir bağlantı ölü çıkarsa normal yol tek
    sefer taze bağlantıyla RETRY eder, ama `body_stream` bu noktada zaten
    kısmen tüketilmiş olabilir (bir HTTP request gövdesi geri sarılamaz) —
    güvenli bir retry'ı imkansız kılan bu durumu yaşamamak için her upload
    kendi taze bağlantısını açıp kapatır. Upload'lar zaten poll gibi sık
    tekrarlanan bir yol değil (kullanıcı eylemi), bir TCP+TLS handshake'in
    ek maliyeti gerçek dosya transferi yanında ihmal edilebilir."""
    host = hosts_mod.get_host(host_name)
    if host is None:
        return {"ok": False, "error": f"unknown host: {host_name}", "code": "unknown_host"}, 200
    q = {k: v for k, v in query.items() if k != "host"}
    q["token"] = host["token"]
    url = f"{host['base_url']}{path}?{urllib.parse.urlencode(q)}"
    url_parts, req_path = _split_url(url)
    req_path, auth = _bearer(req_path)
    conn_cls = _conn_cls_for(url_parts.scheme)
    try:
        sig = _signed_headers(url, "POST", None)
    except _OutboundRefused as e:
        return _refused(host_name, f"{REFUSED_PREFIX} {e.reason}"), 502
    conn = conn_cls(url_parts.hostname, url_parts.port, timeout=ACTION_TIMEOUT_SECONDS)
    try:
        conn.request("POST", req_path, body=_BoundedReader(body_stream, content_length),
                      headers={"Content-Type": content_type, "Content-Length": str(content_length), **auth, **sig})
        resp = conn.getresponse()
        status = resp.status
        raw = resp.read()
    except Exception as e:
        return {"ok": False, "error": f"{host_name} unreachable: {_err_text(e)}", "code": "host_unreachable"}, 200
    finally:
        conn.close()
    try:
        parsed = json.loads(raw.decode("utf-8"))
    except (ValueError, UnicodeDecodeError):
        return {"ok": False, "error": f"{host_name}: bad response"}, 200
    return parsed, status


# ═══════════════════════════════════════════════════════════════════════════
# Capability tier'leri: her host için REST'in yanına (üstüne) gRPC/WS denenir.
# TODO.md'nin gRPC maddesi + kullanıcı: "destekleyenlere grpc, desteklenmezse
# websocket, desteklenmezse poll seklinde gidelim" — sıra ÖNEM: grpc > ws >
# rest. `node_b` gibi HTTP/2 desteklemeyen bir devtunnel'ın arkasındaki bir
# host için gRPC probe'u BAŞARISIZ olması BEKLENEN bir durum (Microsoft'un
# kendisi devtunnels.ms'de HTTP/2'yi "not planned" diye kapattı,
# github.com/microsoft/dev-tunnels/issues/263) — WS'e düşmek bug değil,
# tasarımın ta kendisi.
#
# ÖNEMLİ: tier ile "host erişilebilir mi" (`ok`/`error`, yukarıdaki
# `_record_poll_result` state'i) ORTOGONAL iki eksen — REST her zaman "tier
# olarak" başarılı sınıflandırılır (koşulsuz zemin), host'un o an gerçekten
# ayakta olup olmaması AYRI bir soru.
# ═══════════════════════════════════════════════════════════════════════════

_TIER_RANK = {"rest": 0, "ws": 1, "grpc": 2}
CAPABILITY_PROBE_INTERVAL_SECONDS = 60.0  # 3sn'lik status poll'undan 20x yavaş — capability tick'ten tick'e neredeyse hiç değişmez
_GRPC_PROBE_TIMEOUT_SECONDS = 3.0
_WS_PROBE_TIMEOUT_SECONDS = 3.0

_tier_lock = threading.Lock()
_tier: Dict[str, str] = {}  # host adı -> hysteresis-yumuşatılmış EFEKTİF tier
_tier_downgrade_streak: Dict[str, int] = {}  # host adı -> ardışık DAHA-DÜŞÜK probe sayısı


def _ws_url(base_url: str, path: str, token: str, **extra_qs: str) -> str:
    parsed = urllib.parse.urlsplit(base_url)
    scheme = "wss" if parsed.scheme == "https" else "ws"
    qs = {"token": token, **extra_qs}
    return f"{scheme}://{parsed.netloc}{path}?{urllib.parse.urlencode(qs)}"


def _probe_ws(host: Dict[str, str]) -> bool:
    """`/ws`'e (host-to-host için AYNI, tarayıcının kullandığı endpoint —
    `host` param'ı hiç gönderilmiyor, bu remote'un kendi local session'larını
    serve etmesi anlamına gelir — bkz. modülün tepesindeki tek-hop notu)
    handshake dener, `101`'e ulaşırsa yeterli (içeriğe hiç bakmadan hemen
    kapatılır — bu SADECE bir probe)."""
    url = _ws_url(host["base_url"], "/ws", host["token"])
    try:
        with _guarded_ws_connect(url, open_timeout=_WS_PROBE_TIMEOUT_SECONDS, close_timeout=1.0):
            return True
    except Exception:
        return False


def _probe_tier(host: Dict[str, str]) -> str:
    """Hiçbir zaman raise etmez. `grpc_url` yoksa gRPC'nin network probe'u
    BİLE atlanır (bu, grpc_url'siz bir host için gRPC'nin "asla denenmeyecek"
    olmasının mekanizması — TODO.md'nin `hosts.json` şema notuna bkz.)."""
    grpc_url = host.get("grpc_url")
    if grpc_url and web_grpc.probe(grpc_url, host["token"], timeout=_GRPC_PROBE_TIMEOUT_SECONDS):
        return "grpc"
    if _probe_ws(host):
        return "ws"
    return "rest"


def _update_tier(name: str, probed: str) -> None:
    """`_record_poll_result()`'un AYNI asimetrisi (anında iyileşme, tolere
    edilen kötüleşme) — burada erişilebilirlik yerine tier'e uygulanıyor.
    Probed tier mevcut EFEKTİF tier'den aynı/yüksekse ANINDA benimsenir;
    düşükse `CONSECUTIVE_FAILURES_BEFORE_ERROR` (aynı sabit/gerekçe, sadece
    daha yavaş bir kadansta) ardışık düşük probe'dan SONRA düşürülür — bir
    çırpınan gRPC linki panelde görünür biçimde sallanmasın diye."""
    with _tier_lock:
        current = _tier.get(name, "rest")
        if _TIER_RANK[probed] >= _TIER_RANK[current]:
            _tier[name] = probed
            _tier_downgrade_streak[name] = 0
            return
        streak = _tier_downgrade_streak.get(name, 0) + 1
        _tier_downgrade_streak[name] = streak
        if streak >= CONSECUTIVE_FAILURES_BEFORE_ERROR:
            _tier[name] = probed


def get_tier(name: str) -> str:
    with _tier_lock:
        return _tier.get(name, "rest")


def _stream_tier(name: str, host: Dict[str, str]) -> str:
    """Akış kurulurken kullanılan kademe. Kayıtta `grpc_url` yoksa (kaldırılmış) `grpc` kademesi o anda `ws`e iner:
    yoklayıcının düşme toleransı beklenirse akışlar boş adrese gRPC dener."""
    tier = get_tier(name)
    if tier != "grpc" or host.get("grpc_url"):
        return tier
    with _tier_lock:
        if _tier.get(name) == "grpc":
            _tier[name] = "ws"
            _tier_downgrade_streak[name] = 0
    return "ws"


def _capability_prober_loop() -> None:
    while True:
        try:
            for h in hosts_mod.load_hosts():
                _update_tier(h["name"], _probe_tier(h))
            _reap_idle_term_relays()
        except Exception:
            # web_ws._broadcaster_loop/_poller_loop ile AYNI disiplin — tek
            # kötü bir tur daemon'ı sonsuza kadar öldürmesin.
            pass
        time.sleep(CAPABILITY_PROBE_INTERVAL_SECONDS)


_prober_lock = threading.Lock()
_prober_started = False


def start_capability_prober() -> None:
    """`run()`'dan BİR KEZ çağrılır (`start_broadcaster`/`start_remote_poller`
    ile AYNI desen). İkinci çağrı no-op."""
    global _prober_started
    with _prober_lock:
        if _prober_started:
            return
        _prober_started = True
    threading.Thread(target=_capability_prober_loop, daemon=True, name="host-capability-prober").start()


# ── Push-consumer: tier "rest" değilken status/term-output'u sürekli-açık bir
# bağlantı üzerinden dinleyip cache'i besleyen ortak thread makinesi ────────


_CONSUMER_DEATH_LOG_MIN_INTERVAL_SECONDS = 60.0
_consumer_death_log_last: Dict[str, float] = {}  # label -> son log'un monotonic zamanı


def _log_consumer_death(label: str, tier: str, reason: str) -> None:
    """`_PushConsumer` KENDİLİĞİNDEN öldüğünde (bağlantı kurulamadı/koptu/akış bitti)
    `diag.log`'a bir iz bırakır — `_run` bunu daha önce hiç loglamadan yutuyordu, bu
    yüzden `_TermRelay.is_alive` eksikliği (4c21cb5) bir gün boyunca görünmez kaldı.
    Aynı `label` için dakikada en fazla BİR satır: uzak host düştüğünde her yeniden
    kurulan consumer'ın ölümü diag.log'u doldurmasın."""
    now = time.monotonic()
    last = _consumer_death_log_last.get(label)
    if last is not None and now - last < _CONSUMER_DEATH_LOG_MIN_INTERVAL_SECONDS:
        return
    _consumer_death_log_last[label] = now
    diag_log("push_consumer_died", label=label, tier=tier, reason=reason)


class _PushConsumer:
    """Bir (host, tier) bağlantısını KENDİ thread'inde dinler, her ham
    mesajı `parse_item`'a verip `on_item`'a iletir; `parse_item` `None`
    dönerse (ilgisiz/bozuk frame) o mesaj sessizce atlanır. `stop()`
    BAŞKA bir thread'den çağrılabilir — ham çağrı/bağlantı nesnesini
    (`.cancel()`/`.close()`'u olan) SAKLAYIP onu kapatarak bloklu bir
    okumayı ANINDA keser (bir generator'ın `.close()`'unun YAPAMAYACAĞI
    şey — bkz. `web_grpc.open_status_stream`'in docstring'i)."""

    def __init__(self, tier: str, make_call: Callable[[], Any],
                 parse_item: Callable[[Any], Optional[dict]], on_item: Callable[[dict], None],
                 label: str = ""):
        self.tier = tier
        self.label = label  # sadece diag.log için ("term:host/ad", "status:host")
        self._stopped = False  # stop() ile KASITLI kapatıldı mı — ölüm log'unu bastırır
        self._parse_item = parse_item
        self._on_item = on_item
        self._alive = threading.Event()
        self._alive.set()
        self.last_msg_mono = time.monotonic()    # kuruluş = ilk "mesaj" (bağlanana dek haksız sessizlik sayılmasın)
        self.error: Optional[BaseException] = None    # akışı bitiren istisna (ölümden ÖNCE yazılır)
        self.has_data = False    # en az bir öğe `on_item`a ulaştı mı (FED-01: veri gelene kadar REST yoklaması sürer)
        self._call: Any = None
        self._call_lock = threading.Lock()
        self._thread = threading.Thread(
            target=self._run, args=(make_call,), daemon=True, name=f"push-consumer-{tier}-{id(self):x}"
        )
        self._thread.start()

    def _run(self, make_call: Callable[[], Any]) -> None:
        reason = "stream_ended"
        try:
            call = make_call()
            with self._call_lock:
                self._call = call
                stopped_early = self._stopped
            if stopped_early:   # review R-19: bağlantı kurulmadan stop() çağrıldı; tüketici hiç durmuyordu
                self._close_call(call)
                return
            for raw in call:
                self.last_msg_mono = time.monotonic()      # ham çerçeve (kalp atışı dahil) canlılık kanıtıdır
                item = self._parse_item(raw)
                if item is not None:
                    self._on_item(item)
                    self.has_data = True
        except Exception as e:
            # bağlantı koptu/hata verdi — çağıran bir sonraki tick'te REST'e düşer / yeniden kurar
            self.error = e
            reason = f"{type(e).__name__}: {e}"[:200]
        finally:
            self._alive.clear()
            if not self._stopped:
                _log_consumer_death(self.label, self.tier, reason)

    def is_alive(self) -> bool:
        return self._alive.is_set()

    def silent_seconds(self) -> float:
        """Son ham çerçeveden (yoksa kuruluştan) beri geçen süre. Yarı açık bağlantı (tünel/NAT) thread'i canlı tutar ama
        hiç mesaj getirmez; `is_alive` tek başına bunu yakalayamaz."""
        return time.monotonic() - self.last_msg_mono

    def stop(self) -> None:
        self._stopped = True
        with self._call_lock:
            call = self._call
        if call is not None:
            self._close_call(call)

    @staticmethod
    def _close_call(call: Any) -> None:
        try:
            if hasattr(call, "cancel"):
                call.cancel()  # grpc streaming-call
            else:
                call.close()  # websockets bağlantısı
        except Exception:
            pass


# ── Status push-consumer'ları (host adına göre) ─────────────────────────────

_status_consumer_lock = threading.Lock()
_status_consumers: Dict[str, _PushConsumer] = {}


_bad_frame_log_last: Dict[str, float] = {}  # kare türü -> son log'un monotonic zamanı


def _ws_envelope(raw: Any, kind: str) -> Optional[dict]:
    """Uzaktan gelen WS karesini nesne olarak çözer; okunamayan ya da nesne olmayan kare `None` (atlanır, akış sürer)
    ve dakikada en fazla bir kez loglanır."""
    try:
        parsed = json.loads(raw)
    except (ValueError, TypeError):
        parsed = None
    if isinstance(parsed, dict):
        return parsed
    now = time.monotonic()
    last = _bad_frame_log_last.get(kind)
    if last is None or now - last >= _CONSUMER_DEATH_LOG_MIN_INTERVAL_SECONDS:
        _bad_frame_log_last[kind] = now
        diag_log("push_frame_skipped", kind=kind)
    return None


def _parse_ws_status_frame(raw: Any) -> Optional[dict]:
    """`/ws`'in `{"type":"status","data":{...}}` zarfını (`web_ws._encode()`)
    `_finalize_remote_result()`'un beklediği ham şekle indirger — tag/
    normalize BURADA YAPILMIYOR, `_finalize_remote_result` (tüm tier'ler için
    ortak) yapıyor. `type != "status"`, bozuk JSON ya da `sessions` dizi değil →
    sessizce `None` (bu frame atlanır, `_PushConsumer` devam eder; boş oturum
    listesi gibi kaydedilmez)."""
    parsed = _ws_envelope(raw, "status")
    if parsed is None or parsed.get("type") != "status" or not isinstance(parsed.get("data"), dict):
        return None
    data = parsed["data"]
    if not isinstance(data.get("sessions"), list):
        return None
    return {
        "ok": True,
        "sessions": data.get("sessions"), "closed": data.get("closed"), "retired": data.get("retired"),
        "cli_list": data.get("cli_list"), "cli_options": data.get("cli_options"), "dups": data.get("dups"),
        # Hostlar rozetleri (REST yoklamasıyla aynı alanlar; WS tier'de eskiden düşüyordu, e2e'de görüldü)
        "disk_clean": data.get("disk_clean"), "orphan_watch": data.get("orphan_watch"), "fwd": data.get("fwd"),
        "build": data.get("build"),
    }


def _start_status_consumer(host: Dict[str, str], tier: str) -> _PushConsumer:
    name = host["name"]
    token = host["token"]
    if tier == "grpc":
        make_call: Callable[[], Any] = lambda: web_grpc.open_status_stream(host.get("grpc_url") or "", token)
        parse_item: Callable[[Any], Optional[dict]] = web_grpc._status_proto_to_dict
    else:  # "ws"
        url = _ws_url(host["base_url"], "/ws", token)
        make_call = lambda: _guarded_ws_connect(url, open_timeout=10.0, ping_interval=None, **_ws_signed_kw(name, "/ws"))
        parse_item = _parse_ws_status_frame

    def on_item(parsed: dict) -> None:
        _record_poll_result(name, _finalize_remote_result(name, parsed), pushed=True)

    return _PushConsumer(tier, make_call, parse_item, on_item, label=f"status:{name}")


def _ensure_status_consumer(host: Dict[str, str]) -> bool:
    """Bu host'un EFEKTİF tier'i "rest" değilse canlı bir push-consumer
    olduğundan emin olur (yoksa/koptuysa/tier değiştiyse yeniden başlatır) ve
    `True` döner — `_poll_once()` bu tick REST'e HİÇ gitmesin diye. Tier
    "rest"'se ya da consumer başlatmak BAŞARISIZ olursa `False` döner:
    çağıran bugünkü gibi `fetch_remote_status()`'a düşer — bir push tier'in
    bozulması SESSİZCE (bir sonraki poll tick'i REST'le) kendiliğinden
    iyileşir, host ASLA "gitti" gibi görünmez, sadece bir tick'lik ek
    gecikme olur."""
    name = host["name"]
    tier = _stream_tier(name, host)
    if tier == "rest":
        with _status_consumer_lock:
            old = _status_consumers.pop(name, None)
        if old is not None:
            old.stop()
        return False
    with _status_consumer_lock:
        existing = _status_consumers.get(name)
        endpoint = (host.get("grpc_url"), host.get("base_url"), host.get("token"))   # review R-18: adres/token düzenlendi mi
        if existing is not None and existing.is_alive() and existing.tier == tier \
                and getattr(existing, "endpoint", endpoint) == endpoint:
            if existing.silent_seconds() <= STATUS_PUSH_SILENCE_SECONDS:
                # FED-01: akış henüz hiç veri getirmediyse REST yoklaması sürer (bağlanıp susan/hemen ölen akış
                # `_record_poll_result`a hiçbir şey yazmaz; REST olmadan host süresiz "ok, bayat liste" görünürdü)
                return bool(getattr(existing, "has_data", True))
            # Canlı görünüp sessiz kalan akış (yarı açık bağlantı): yoklama HİÇ yapılmadığı için `last_ok_at` bayatlar,
            # host "kapalı" sanılırdı (2026-10-29, node_a 18+ dk). Eskisi atılır, yenisi kurulur, BU tick REST'e düşer.
            diag_log("status_consumer_silent", name=name, tier=tier, silent=int(existing.silent_seconds()))
            _status_consumers.pop(name, None)
            silent_old = existing
            existing = None
        else:
            silent_old = None
        start_failed = False
        try:
            consumer = _start_status_consumer(host, tier)
        except Exception:
            start_failed = True
        if not start_failed:
            consumer.endpoint = endpoint
            _status_consumers[name] = consumer
    if start_failed:
        # Yeni consumer başlatılamadı — eski girdiye (varsa) HİÇ dokunma,
        # olduğu gibi kalsın (hâlâ alive'sa eski tier'de servis etmeye
        # devam eder, ölüyse bir sonraki çağrı zaten yeniden dener).
        if silent_old is not None:
            silent_old.stop()      # kilidin DIŞINDA: stop() ağ I/O yapabilir (review R-11)
        return False
    if existing is not None:
        existing.stop()  # ESKİ (tier değişmiş/ölmüş) consumer'ı kilidin DIŞINDA durdur — stop() ağ I/O yapabilir
    if silent_old is not None:
        silent_old.stop()
    # FED-01: YENİ kurulan akışın tick'i (ilk kuruluş, ölüm sonrası, sessizlik ya da tier değişimi) REST'le yoklanır:
    # host gerçekten çöktüyse her tick ölen akış hiç hata yazmıyor, `extra_urls` hiç denenmiyordu (sağlık "ok:true,
    # bayat liste" kalırdı). REST sonucu ardışık-hata toleransıyla (`_record_poll_result`) kaydedilir.
    return False


def _reap_status_consumers(current_names: set) -> None:
    """`_poll_once()`'un HALİHAZIRDA yaptığı stale-cache temizliğiyle AYNI
    tetik (host `hosts.json`'dan silindi) — o temizliğin yanına eklendi,
    ayrı bir tick beklemesine gerek yok."""
    with _status_consumer_lock:
        stale = [name for name in _status_consumers if name not in current_names]
        consumers = [_status_consumers.pop(name) for name in stale]
    for c in consumers:
        c.stop()


# ── Term-output relay (host, name, lang) başına ─────────────────────────────

_TERM_RELAY_IDLE_TTL_SECONDS = 10.0  # local /ws/term'ün 200ms poll'undan çok daha büyük — sadece gerçekten terk edilmiş bir tab'ı reap eder
# Ölü bir relay, KURULUŞUNDAN bu kadar süre geçmeden yeniden kurulmaz: consumer anında ölürse
# (bağlantı reddedildi/DNS/handshake hatası) `_term_poll_loop`'un 200ms'lik tick'i her seferinde
# yeni bir thread + bağlantı denemesi başlatırdı. Uzun yaşayıp sonra ölen relay için (kuruluşundan
# beri bu süre çoktan geçti) etkisiz: hemen yeniden kurulur.
_TERM_RELAY_RESTART_MIN_INTERVAL_SECONDS = 2.0
# Uzak host `/ws/term`e en geç ~30 sn'de bir kare yollar (içerik değişmese de); bundan uzun süre çerçeve gelmeyen WS yarı açıktır
# (devtunnel/NAT: thread canlı, mesaj yok) ve `read()` donmuş karayı "canlı" diye verirdi (TBD#164, 6 Kas: node_a mirror saatlerce bayat).
_TERM_RELAY_SILENCE_SECONDS = 45.0


class _TermRelay:
    def __init__(self, tier: str, make_call: Callable[[], Any], parse_item: Callable[[Any], Optional[dict]],
                 label: str = ""):
        self.latest: Optional[dict] = None
        self.grpc_url = ""    # kurulduğu andaki gRPC adresi (red bu adrese yazılır)
        self.endpoint: Tuple[str, str] = ("", "")    # kurulduğu andaki (base_url, token): kayıt düzenlenirse yeniden kurulur
        self.created_mono = time.monotonic()
        self.last_read_mono = self.created_mono
        self._lock = threading.Lock()

        def on_item(item: dict) -> None:
            with self._lock:
                self.latest = item

        self._consumer = _PushConsumer(tier, make_call, parse_item, on_item, label=label)

    def is_alive(self) -> bool:
        """Altındaki push-consumer hâlâ çalışıyor mu — `term_output_relay.fetch_fn`
        ölü relay'i bununla ayırt eder (4c21cb5 bu çağrıyı eklemiş ama metodu
        eklememişti: her tick `AttributeError`, `_term_poll_loop` yutuyor, uzak host
        için `/ws/term` ilk karede ölüyordu)."""
        return self._consumer.is_alive()

    def grpc_refused(self) -> bool:
        """Akış, uzak host gRPC'de terminali reddettiği için mi bitti."""
        return self._consumer.tier == "grpc" and web_grpc.is_term_refused(self._consumer.error)

    def read(self) -> Optional[dict]:
        self.last_read_mono = time.monotonic()
        with self._lock:
            return self.latest

    def idle_seconds(self) -> float:
        return time.monotonic() - self.last_read_mono

    def silent_seconds(self) -> float:
        """Altındaki consumer'dan son çerçeveden beri geçen süre (yarı açık WS tespiti, TBD#164)."""
        return self._consumer.silent_seconds()

    def stop(self) -> None:
        self._consumer.stop()


_term_relay_lock = threading.Lock()
# Anahtar: (host, name, lang, lite) ya da, seyrek yoklama istenmişse, (host, name, lang, lite, interval).
# `lite` anahtarda, çünkü lite isteyen ile tam kare isteyen iki istemci AYNI uzak akışı paylaşamaz: biri
# uzaktan ~4 KB'lık, öteki ~200 KB'lık kare bekler. `interval` de aynı sebeple: 1 sn'de bir yoklayan mirror
# ile 0,2 sn'de bir yoklayan popup farklı uzak akışlar ister. `interval` yoksa anahtar eski 4'lü kalır.
_term_relays: Dict[Tuple[Any, ...], _TermRelay] = {}


# gRPC'de terminal akışını reddeden host (imza isteyen kip, TBD#392): bu süre boyunca term relay'i WS'ten kurulur, sonra
# gRPC yeniden denenir. Durum akışı ve kademe etkilenmez. `_term_relay_lock` altında okunur/yazılır.
_GRPC_TERM_REFUSED_TTL_SECONDS = 60.0
_grpc_term_refused: Dict[Tuple[str, str], float] = {}  # (host, grpc_url) -> monotonic bitiş


def _parse_ws_term_frame(raw: Any) -> Optional[dict]:
    """`/ws/term`'ün `{"type":"term","data":{...}}` zarfını çözer — `data`
    zaten `_term_output()`'un TAM şekli (tag/normalize gerekmiyor, term-output
    host-etiketleme kavramı taşımıyor status'un aksine)."""
    parsed = _ws_envelope(raw, "term")
    if parsed is None or parsed.get("type") != "term" or not isinstance(parsed.get("data"), dict):
        return None
    return parsed["data"]


def term_output_relay(host_name: str, name: str, lang: str, lite: bool = False,
                      interval: Optional[float] = None, viewport: bool = False) -> Callable[[], dict]:
    """`web.py`'nin `/ws/term` dalına geçirilecek `fetch_fn` closure'ını
    üretir — `_term_poll_loop`'un HER 200ms'de bir çağırdığı şey artık bir
    ağ isteği DEĞİL, bu ucuz in-process cache okuması (`_TermRelay.read()`).
    `proxy_get`/`proxy_action` ile AYNI desen: host adı alır, kaydı KENDİSİ
    çözer (host silinmiş/hiç yoksa `fetch_fn` her çağrıda "unknown host"
    hatası döner — `web.py`'nin bunu ayrıca kontrol etmesine gerek yok).
    Consumer ilk okumada TEMBEL başlar (bkz. `_term_relays`'in tepesindeki
    reap notu), henüz hiç veri gelmediyse `{"ok": False, "error": "..."}`
    döner (`_term_poll_loop`'un dedup'ı bunu normal bir tick gibi işler,
    ÖZEL bir durum değil).

    2026-10-07 fix (canlı rapor, node_a: "yazılar bir eskiye bir yeniye
    gidip geliyor... 30dk önceki text geliyor sonra yenisi"): bu fonksiyon
    `relay is None` dışında HİÇBİR şeye bakmıyordu — altındaki push-consumer
    (WS/gRPC bağlantısı) öldükten/sessizce takıldıktan SONRA bile AYNI
    `_TermRelay` sonsuza dek yeniden kullanılıyordu, `read()` donduğu andaki
    `.latest`'i hata DÖNDÜRMEDEN tekrar tekrar veriyordu. `_reap_idle_term_relays`
    bunu KURTARAMAZ: `read()` her çağrıda `last_read_mono`'yu tazeliyor, modal
    açık kaldığı (200ms'de bir okunduğu) sürece relay hiç "idle" sayılmıyor.
    Sonuç: WS her tick'te aynı donmuş kareyi "taze geldi" diye işaretliyordu
    (`useTermOutput.ts`'in `lastAppliedAtRef`'i), 3sn'lik REST backstop'un
    GERÇEKTEN taze cevabı neredeyse hep bu yüzden eleniyordu — tarayıcı↔yerel
    WS kendi kısa kopuşlarında ara sıra backstop'u kazandırınca kullanıcı tam
    "eski, yeni, yine eski" döngüsünü görüyordu. Artık `is_alive()` de
    kontrol ediliyor; ölüyse eskisi (kilit DIŞINDA, ağ I/O yapabileceği için
    `_ensure_status_consumer`'la aynı desen) durdurulup yerine taze bir
    relay kuruluyor.

    `lite` (2026-10-12, TODO.md "Uzak host'a `lite` iletilsin"): ws tier'inde uzak
    `/ws/term`'e `&lite=1` eklenir, yani host↔host hop da küçük kare taşır (node_a'de pane
    başına ~1,4 MB/sn → ~16 KB/sn). Uyumluluk iki yönlü: `lite`'ı bilmeyen eski bir uzak host
    parametreyi yok sayıp TAM kare yollar ve `web._term_fetch_fn`'in `to_lite` sarmalayıcısı
    onu yerelde kırpar; `lite:true` gelen kare ise `to_lite`'tan AYNEN geçer. gRPC tier'inde
    proto'da `lite` alanı yok (pb2 yeniden üretilmesi gerekir), uzak hop tam kare kalır.

    `interval` (2026-10-13, TODO.md 2026-10-13 (2)): ws tier'inde uzak `/ws/term`'e `&interval=<sn>`
    eklenir, yani uzak panel bu pane'i her 0,2 sn yerine o kadar seyrek yoklar (mirror başına uzak
    CPU ~5× düşer). `interval`'ı bilmeyen eski bir uzak host parametreyi yok sayar (davranış aynı,
    kazanç yok, zarar yok). Anahtara ve etikete girer; yoksa anahtar/URL/etiket eskisi gibi kalır.
    gRPC tier'inde proto'da alan yok, uzak hop varsayılan sıklıkta kalır.

    `viewport` (2026-10-13, TBD#80 A): ws tier'inde uzak `/ws/term`'e `&viewport=1` eklenir, yani uzak panel bu
    pane için 3 tmux süreci + 2000 satırlık capture yerine tek süreç + görünür ekran çalıştırır (`web.
    _term_output_viewport`). `viewport`ı bilmeyen eski bir uzak host parametreyi yok sayar (kare eskisi gibi
    gelir, kazanç yok, zarar yok). Anahtara ve etikete yalnız True iken girer; gRPC tier'inde proto'da alan yok."""
    lite = bool(lite)
    key = (host_name, name, lang, lite) if interval is None else (host_name, name, lang, lite, interval)
    if viewport:
        key = key + ("viewport",)

    def fetch_fn() -> dict:
        host = hosts_mod.get_host(host_name)
        if host is None:
            return {"ok": False, "error": f"unknown host: {host_name}", "code": "unknown_host"}
        dead = None
        refused_key = (host_name, host.get("grpc_url") or "")
        endpoint = (str(host.get("base_url") or ""), str(host.get("token") or ""))
        with _term_relay_lock:
            relay = _term_relays.get(key)
            if relay is not None and not relay.is_alive() and relay.grpc_refused():
                # reddeden, relay'in KENDİ adresi: kayıt o arada düzenlendiyse yeni adres engellenmez
                _grpc_term_refused[(host_name, relay.grpc_url)] = time.monotonic() + _GRPC_TERM_REFUSED_TTL_SECONDS
                dead = relay            # taşıma değişiyor: yeniden kurma arası beklenmez
                del _term_relays[key]
                relay = None
            if relay is not None and (relay.endpoint, relay.grpc_url) != (endpoint, host.get("grpc_url") or ""):
                dead = relay            # eski adrese/token'a akmayı sürdürme
                del _term_relays[key]
                relay = None
            if relay is not None and relay.is_alive() and relay.silent_seconds() > _TERM_RELAY_SILENCE_SECONDS:
                diag_log("term_relay_silent_restart", host=host_name, name=name, silent=int(relay.silent_seconds()))
                dead = relay            # yarı açık bağlantı: durdur + yeniden kur (donmuş kareyi VERME)
                del _term_relays[key]
                relay = None
            if relay is not None and not relay.is_alive():
                if time.monotonic() - relay.created_mono < _TERM_RELAY_RESTART_MIN_INTERVAL_SECONDS:
                    # Kurulduktan hemen sonra öldü — bu tick'te yeniden kurma (bkz. sabitin notu).
                    # Eski kareyi de DÖNDÜRME (4c21cb5'in kapattığı "donmuş kare" hatası).
                    return {"ok": False, "error": "relay: bağlantı koptu, yeniden deneniyor", "code": "relay_connecting"}
                dead = relay
                del _term_relays[key]
                relay = None
            if relay is None:
                tier = _stream_tier(host_name, host)
                if tier == "grpc" and time.monotonic() < _grpc_term_refused.get(refused_key, 0.0):
                    tier = "ws"
                token = host["token"]
                if tier == "grpc":
                    make_call: Callable[[], Any] = lambda: web_grpc.open_term_stream(host.get("grpc_url") or "", token, name, lang)
                    parse_item: Callable[[Any], Optional[dict]] = web_grpc._term_proto_to_dict
                else:
                    extra = {"lite": "1"} if lite else {}
                    if interval is not None:
                        extra["interval"] = f"{interval:g}"
                    if viewport:
                        extra["viewport"] = "1"
                    url = _ws_url(host["base_url"], "/ws/term", token, name=name, lang=lang, **extra)
                    make_call = lambda: _guarded_ws_connect(url, open_timeout=10.0, ping_interval=None,
                                                            **_ws_signed_kw(host_name, "/ws/term"))
                    parse_item = _parse_ws_term_frame
                relay = _TermRelay(tier, make_call, parse_item,
                                   label=f"term:{host_name}/{name}" + ("?lite" if lite else "")
                                   + (f"@{interval:g}s" if interval is not None else "")
                                   + ("+viewport" if viewport else ""))
                relay.grpc_url = host.get("grpc_url") or ""
                relay.endpoint = endpoint
                _term_relays[key] = relay
        if dead is not None:
            dead.stop()
        result = relay.read()
        return result if result is not None else {"ok": False, "error": "relay: henüz veri gelmedi", "code": "relay_connecting"}

    return fetch_fn


def _reap_idle_term_relays() -> None:
    """Capability prober'ın yavaş tick'ine BİNDİRİLMİŞ (ayrı bir 5. thread
    açmaya gerek yok) — `_TERM_RELAY_IDLE_TTL_SECONDS` boyunca hiç
    okunmamış (yani modal'ı kapatılmış/tab'ı terk edilmiş) relay'leri
    durdurup temizler."""
    with _term_relay_lock:
        stale_keys = [k for k, r in _term_relays.items() if r.idle_seconds() >= _TERM_RELAY_IDLE_TTL_SECONDS]
        relays = [_term_relays.pop(k) for k in stale_keys]
    for r in relays:
        r.stop()
