"""Paylaşımlı "tur bitene kadar bekle" primitifi.

`commands/web.py`'nin `/v1/chat/completions` (TOBEDECIDED#21, commit
`5d215ba`) için yazdığı `_v1_is_busy_now`/`_v1_wait_for_reply`'nin buraya
TAŞINMIŞ hali — TOBEDECIDED#15'in orkestrasyon motoru (`commands/
web_orch.py`) AYNI "canlı tmux session'ına metin enjekte et, sonra turun
bittiğini anla" mekanizmasına ihtiyaç duyunca ortaya çıkan paylaşım.

`/v1/*` çağıranı için davranış BİREBİR AYNI kaldı (aynı varsayılanlar:
`stable_polls=2`, marker yok, cancel yok) — sadece `stable_polls`/
`require_marker`/`cancel` YENİ, opsiyonel parametreler eklendi. `web.py`
artık bu modülün `wait_for_reply`/`is_busy_now`'ını doğrudan çağırıyor,
eski `_v1_*` fonksiyon gövdeleri silindi.

Hâlâ dürüst bir sınır: tmux-pane tabanlı bir sistemde "model turu bitirdi"
diye birinci-sınıf bir event YOK (bu proje bunu tekrar tekrar zor yoldan
öğrendi) — burası hâlâ bir sezgi, sadece biraz daha yapılandırılabilir bir
sezgi.
"""
from __future__ import annotations
import re
import threading
import time
from typing import Callable, Dict, List, Optional, Tuple

from .diaglog import diag_log
from .handover import open_dialog_reason
from .tmux_backend import strip_ansi, tmux_capture

# `timeout`/`poll`'un varsayılanları — bugün bunları OVERRIDE ETMEDEN
# çağıran TEK yer `/v1/chat/completions` (`commands/web.py`); orkestrasyon
# (`web_orch._run_turn`) kendi `worker_timeout`/`poll=1.0`'ını HER ZAMAN açıkça
# geçiyor. Önceden `web.py`'nin kendi `V1_CHAT_TIMEOUT_SECONDS`/
# `V1_CHAT_POLL_INTERVAL_SECONDS` sabitleri AYNI değerleri (180.0/0.5) ikinci
# bir yerde tutuyordu (biri sadece hata mesajı metni için, öbürü hiç
# kullanılmıyordu) — 2026-09-10'da TEK kaynağa (burası) indirgendi, `web.py`
# artık hata mesajında da doğrudan bu modülün `TIMEOUT_SECONDS`'ını okuyor.
#
# 180s cömert ama SINIRLI tutuldu: MEŞGUL bir session'a gönderilen input CLI
# tarafından KUYRUĞA alınır ve mevcut turn bitene kadar bekler (canlı
# doğrulanmıştı) — yani pencereye "bizim turumuz" kadar "önümüzdeki turun
# kalanı" da dahil olabilir. Yine de HTTP bağlantısı sonsuza kadar asılı
# kalmamalı, süre dolunca çağıran OpenAI-şekilli bir timeout hatası alır.
# 0.5s poll ucuz (bir `capture-pane` + bir transcript okuması) ve turn bittiği
# anda yanıtı döndürmek istediğimiz için kısa tutuldu.
TIMEOUT_SECONDS = 180.0
POLL_INTERVAL_SECONDS = 0.5


def is_busy_now(name: str, pattern: str) -> bool:
    """(Eski `_v1_is_busy_now`.) `capture-pane` son 8 satır → `strip_ansi` →
    desen ara. Cache'siz (çağıranın kendi sıkı bekleme döngüsü için — panelin
    2s TTL'li `_is_busy_cached`'i BURADA KULLANILMAZ, bkz. modülün eski
    docstring'i web.py commit geçmişinde). Capture başarısız olursa (session
    gitti) False = "meşgul değil"."""
    text = tmux_capture(name, lines=8)
    if text is None:
        return False
    return bool(re.search(pattern, strip_ansi(text)))


def _dialog_open(s, sid: Optional[str]) -> bool:
    """Oturum cevap bekleyen bir izin/soru kutusunda mı (tur bitmedi, yalnız durdu)."""
    return bool(open_dialog_reason(getattr(s, "cli", ""), s.cwd, sid, getattr(s, "pid", None)))


def _remember(provider, s, sid) -> None:
    """Tur sırasında keşfedilen (oturumun bilmediği) kimlik, yanıtı oradan okununca ada kaydedilir."""
    remember = getattr(provider, "remember_live_sid", None)
    if sid and s.sid is None and remember is not None:
        remember(s.name, sid)


# Metinle eşleme (`live_sid_by_message`) yalnız ayırt edici metinde: "devam et" gibi kısa bir ileti kardeş oturuma da yazılmış olabilir.
MATCH_MIN_CHARS = 24

SID_SHARED = {
    "tr": "konuşma kimliği belirlenemedi: aynı klasörde aynı CLI'dan başka bir oturum var, yanıtın hangisine ait olduğu bilinmiyor",
    "en": "its conversation id could not be determined because another session of the same CLI shares its folder, "
          "so a reply could not be attributed to it",
}

_MATCHING: List[dict] = []      # metinle eşlenen, süren beklemeler
_MATCHING_LOCK = threading.Lock()


def _match_begin(s, sent: Optional[str]) -> Optional[dict]:
    """Eşleme kaydı; metin yok/kısa ise None. Aynı cwd'de iki bekleme aynı metni taşıyorsa ikisi de kalıcı `dup`: biri henüz
    transkripte yazılmamışken ötekinin konuşması tek aday görünür."""
    key = " ".join(sent.split()) if isinstance(sent, str) else ""
    if len(key) < MATCH_MIN_CHARS:
        return None
    entry = {"at": (getattr(s, "cli", ""), s.cwd, key), "dup": False}
    with _MATCHING_LOCK:
        for other in _MATCHING:
            if other["at"] == entry["at"]:
                other["dup"] = entry["dup"] = True
        _MATCHING.append(entry)
    return entry


def _match_end(entry: Optional[dict]) -> None:
    if entry is not None:
        with _MATCHING_LOCK:
            _MATCHING[:] = [e for e in _MATCHING if e is not entry]


def _match(provider, s, live_snapshot, sent, entry: Optional[dict]) -> Tuple[Optional[str], bool]:
    find = getattr(provider, "live_sid_by_message", None)
    if entry is None or entry["dup"] or find is None:
        return None, False
    return find(s.cwd, live_snapshot, sent)


def reply_marker(provider, cwd: str, sid: Optional[str]) -> object:
    """Son asistan mesajının işareti (`CliProvider.reply_marker`); yöntemi olmayan provider'da None. Taban işareti mesaj
    GÖNDERİLMEDEN ÖNCE alınmalı."""
    get = getattr(provider, "reply_marker", None)
    return get(cwd, sid) if get is not None else None


def wait_for_reply(
    s, provider, baseline: dict, live_snapshot: object = None, *,
    timeout: float = TIMEOUT_SECONDS, poll: float = POLL_INTERVAL_SECONDS,
    stable_polls: int = 2, require_marker: Optional[str] = None,
    cancel: Optional[threading.Event] = None,
    push_check: Optional[Callable[[], Optional[str]]] = None,
    baseline_marker: object = None, sent: Optional[str] = None, report: Optional[Dict[str, bool]] = None,
) -> Optional[str]:
    """`_wait_for_reply` (aşağıda); `sent` metninin eşleme kaydını bekleme boyunca tutar."""
    entry = _match_begin(s, sent) if s.sid is None and live_snapshot is not None else None
    try:
        return _wait_for_reply(s, provider, baseline, live_snapshot, timeout=timeout, poll=poll, stable_polls=stable_polls,
                               require_marker=require_marker, cancel=cancel, push_check=push_check,
                               baseline_marker=baseline_marker, sent=sent, report=report, entry=entry)
    finally:
        _match_end(entry)


def _wait_for_reply(s, provider, baseline, live_snapshot, *, timeout, poll, stable_polls, require_marker, cancel, push_check,
                    baseline_marker, sent, report, entry) -> Optional[str]:
    """Enjekte edilen mesajın turu BİTENE kadar bekle, yeni asistan metnini
    döndür (timeout/cancel → None).

    İki strateji, ikisi de provider arayüzünden (dallanma YOK):
    1. `busy_status_pattern()` VARSA (claude): desen taze capture'da
       KAYBOLMUŞ olmalı VE `last_exchange()` baseline'dan FARKLI olmalı. Desen metin okumasının İKİ yanında aranır:
       yalnız sonra bakılırsa arada biten turun ARA mesajı, yalnız önce bakılırsa henüz başlamamış turunki yanıt sanılır.
    2. Yoksa (codex/agy): `last_exchange()` `stable_polls` ARDIŞIK poll
       boyunca AYNI kalmalı (debounce). `/v1/*` (varsayılan 2, ~1s'lik
       belirsizlik hızlı bir sohbet yanıtı için yeterli) İLE orkestrasyon
       worker'ları (çağıran genelde 3, ~3s — dakikalarca süren bir işin
       sonunda biraz daha kesinlik karşılığında birkaç saniye fazladan
       bekleyebilir) arasındaki fark BU parametre.

    İkisinde de açık izin/soru diyaloğu varken tur bitmiş sayılmaz (desen o sırada da kaybolur).

    `baseline_marker` — gönderimden önceki `reply_marker()`: aynı soruya aynı cevap gelince metin değişmez, işaretin
    ilerlemesi "değişti" sayılır. None = yalnız metin karşılaştırılır.

    `require_marker` — VARSA (ör. `orchestration.END_MARKER`), "bitti" kararı
    yeni metnin bu marker'ı İÇERMESİNİ de şart koşar: zamanlama sezgisini bir
    İÇERİK sinyaline çevirir — yarım yazılmış bir yanıt kendi sonlandırıcısını
    henüz taşımadığı için yanlışlıkla "bitti" sayılamaz. Marker hiç
    görünmeden timeout'a düşülürse dönüş YİNE `None`'dır (`/v1/*`'in timeout
    dönüşüyle AYNI) — çağıran bunu ayırt etmek isterse kendi tarafında
    "marker hiç görünmedi" ile "gerçekten zaman aşımı" arasında ayrım
    yapmalı, bu fonksiyon ikisini birbirinden ayırmaz (tek bir "bitmedi"
    sonucu yeterli, TIMEOUT_SECONDS'lık pencerenin nasıl tükendiği önemli
    değil).

    `cancel` — her poll'da kontrol edilir; set edilmişse HEMEN `None` döner.
    Zaten gönderilmiş mesajı GERİ ALAMAZ, sadece beklemeyi durdurur.

    `live_snapshot` — `s.sid` BİLİNMİYORSA (fresh/hiç resume edilmemiş bir
    session — agy, 2026-09-09 commit `1356edc`) her poll'da
    `discover_live_sid()`'e verilir; bulunduğu anda `last_exchange`'in KENDİ
    sid'i olarak benimsenir; bulunana kadar transkript OKUNMAZ (`live_sid_unknown`
    günlüğü + None). `live_snapshot=None` (varsayılan) = provider desteklemiyor.

    `sent` — gönderilen metin: keşif sonuç vermezse (cwd'yi paylaşan oturum) kullanıcı mesajı bu metin olan TEK konuşma
    benimsenir; dönüşten önce yeniden denetlenir. `report` — verilirse zaman aşımında `sid_shared` True yazılır: neden,
    aynı klasördeki başka oturum yüzünden belirlenemeyen kimlik.

    `push_check` (Phase 3, TOBEDECIDED#15 MCP server) — HER poll turunda,
    pane/transcript okumadan ÖNCE çağrılır; metin dönerse (bir katılımcının
    kendi `cops_result_push` MCP tool-call'ı, bkz. `commands/web_orch.py`'nin
    `_push_result`'ı) O METİN doğrudan döndürülür — normal pane-tail
    sezgisine hiç bakılmaz. None (VARSAYILAN) = bu yeteneği kullanmayan HER
    çağıran (`/v1/*` dahil) için no-op, davranış eskisiyle TAMAMEN AYNI."""
    pattern = provider.busy_status_pattern()
    previous: Optional[tuple] = None
    stable_count = 0
    none_streak = 0
    sid = s.sid
    by_message = asked = False
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if cancel is not None and cancel.is_set():
            return None
        time.sleep(poll)
        if cancel is not None and cancel.is_set():
            return None

        if push_check is not None:
            pushed = push_check()
            if pushed is not None:
                return pushed

        if sid is None and live_snapshot is not None:
            discovered = provider.discover_live_sid(s.cwd, live_snapshot)
            if discovered:
                sid = discovered
                diag_log("live_sid_discovered", name=s.name, sid=discovered)
            else:
                matched, answered = _match(provider, s, live_snapshot, sent, entry)
                asked = matched is not None
                if asked and answered:      # yanıtsızken okunan son çift ÖNCEKİ turun olurdu
                    sid, by_message = matched, True
                    diag_log("live_sid_matched", name=s.name, sid=matched)
            if sid is None:
                continue    # kimlik bilinmeden okunan "cwd'nin en yenisi" kardeş oturumun cevabı olabilir

        if by_message and _match(provider, s, live_snapshot, sent, entry) != (sid, True):
            sid, by_message, asked, previous, stable_count = None, False, False, None, 0      # ikinci aday çıktı: sahiplik belirsiz
            continue

        idle_before = bool(pattern) and not is_busy_now(s.name, pattern)
        # İşaret okumanın iki yanında alınır: arada ilerlediyse eldeki metin ona ait olmayabilir, bu yoklamada kullanılmaz.
        marker = None if baseline_marker is None else reply_marker(provider, s.cwd, sid)
        exchange = provider.last_exchange(s.cwd, sid)
        if marker is not None and reply_marker(provider, s.cwd, sid) != marker:
            marker = None
        if exchange is None:
            # Transkript bir an okunamayabilir (yarım yazım, dönen dosya): art arda 5 yoklama boşsa vazgeç, tek kayıp tur beklemeyi bitirmesin.
            none_streak += 1
            if none_streak >= 5:
                return None
            continue
        none_streak = 0
        changed = exchange != baseline or (marker is not None and marker != baseline_marker)
        assistant_text = exchange.get("assistant", "")
        marker_ok = (require_marker is None) or (require_marker in assistant_text)
        # Boş yanıt "bitti" sayılmaz: yeni oturumun satırı turundan önce görünür (`{"", ""}` taban çizgisinden farklıdır).
        changed = changed and bool(assistant_text)

        if pattern:
            # Diyalog son meşguliyet denetiminden ÖNCE: arada kapandıysa süren tur orada görünür.
            if idle_before and changed and marker_ok and not _dialog_open(s, sid) and not is_busy_now(s.name, pattern):
                _remember(provider, s, sid)
                return assistant_text
        else:
            if changed and (exchange, marker) == previous:
                stable_count += 1
            else:
                stable_count = 1 if changed else 0
            previous = (exchange, marker)
            if changed and marker_ok and stable_count >= stable_polls and not _dialog_open(s, sid):
                _remember(provider, s, sid)
                return assistant_text
    if sid is None and live_snapshot is not None:
        shared = getattr(provider, "live_sid_shared", None)
        is_shared = not asked and shared is not None and bool(shared(s.cwd, live_snapshot))
        diag_log("live_sid_unknown", name=s.name, cli=getattr(s, "cli", ""), shared=is_shared)
        if report is not None and is_shared:
            report["sid_shared"] = True
    return None
