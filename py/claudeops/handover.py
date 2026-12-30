"""Handover Faz 1 — CANLI session'a wrap-up mesajı gönder (kill/respawn YOK).

2026-09-04 REWRITE (kullanıcı: "ho için ama fazladan bir ekran açıyorsun.
kullanıcı karar versin ne zaman kapatması ne zaman açmasına. sadece ho gonder
yeter"). Eski akış (kill eski proc → gnome-terminal aç → `--resume SID ...
'MSG'` → proc-presence bekle) TAMAMEN KALDIRILDI. Yeni akış: `tmux_send_keys()`
ile mesaj CANLI session'a enjekte edilir — session hiç ölmüyor, pencere hiç
kapanmıyor/açılmıyor. Context'i ne zaman sıfırlayıp yeni bir session açacağı
(eski Faz 2/3'ün işi) artık kullanıcının KENDİ, ayrı, bilinçli kararı — Faz
1'in otomatik/örtük bir devamı değil.

Canlı doğrulandı (throwaway session'lar, gerçek fleet'e dokunulmadan):
`tmux_send_keys`'in `-l`+ayrı-`Enter` mekanizması `HANDOVER_MSG_DEFAULT`'ın
TAM içeriğiyle (1204 karakter, çok satırlı, Türkçe karakterli, madde
işaretli, box-drawing unicode satırlı) test edildi — TEK bir kullanıcı
turu olarak doğru şekilde iletildi, satır satır erken-gönderim YOK (bu, açık
"multiline paste" TODO'sunun endişe ettiği senaryonun AYNISI — meğer güncel
CLI sürümünde (v2.1.260) sorun değilmiş, o TODO da bu bulguyla güncellendi).

Throttle ([[mass-faz1-ratelimit-stuck]]): rate-limit önlemek için batch_size'lı gruplar +
batch_delay arası bekleme — HÂLÂ geçerli (mesaj canlıya da gitse, session'ın onu
işlemesi yine bir API turu = yine rate-limit riski taşır, mekanizma değişse de
sunucu tarafı aynı).

Self-koruma: handover kendi atası olan claude session'ını asla hedeflemez
(process-bazlı; isim-bazlı hariç-tutma 2026-08-25'te kaldırıldı — seçim artık
web panelindeki checkbox'larla).
"""
from __future__ import annotations
import contextlib
import os
import re
import time
from dataclasses import dataclass, field
from typing import List, Optional, Tuple

from . import bg_work, claude_defaults, owner_dialog, paths, trust_dialog
from .diaglog import diag_log
from .discovery import find_sessions
from .needs_ho import needs_ho
from .paths import proc_ppid
from .providers import CliProvider, get_provider
from .providers.base import _Switch
from .providers.claude_provider import jsonl_path_for, live_or_spawn_effort, live_or_spawn_model
from .settings import load_settings
from .send_gate import pane_refusal, send_lock
from .tmux_backend import (input_box, is_tmux_backed, strip_ansi, tmux_available, tmux_host_pane, tmux_pane_snapshot, tmux_send_keys,
                           tmux_submit_pending)

# 2026-08-25: isim-bazlı hariç-tutma (HO_EXCLUDE_BASES={co,cops,ulaksec}) KALDIRILDI
# (kullanıcı kararı: "hariç tutulma kısımlarını silelim, UI'ye checkbox ekleyelim") —
# artık neyin işlem göreceğini web panelindeki seçim belirliyor. Tek kalan koruma
# İSİM değil PROCESS bazlı: handover kendi atası olan claude session'ını (içinden
# çalıştırıldığı CLI'ı) asla öldürmez — self-kill komutu yarıda öldürür + transcript
# truncation riski ([[claude-2183-conversation-truncation]]).


def ancestor_pids() -> set:
    """Bu process'in /proc üzerinden ata-pid zinciri (parent, grandparent, ...)."""
    pids = set()
    pid = os.getpid()
    for _ in range(64):
        try:
            ppid = proc_ppid(pid)
        except (OSError, ValueError, IndexError):
            break
        if ppid <= 1:
            break
        pids.add(ppid)
        pid = ppid
    return pids


def runs_inside(session, protected: set) -> bool:
    """Bu komut `session`ın içinden mi çalışıyor (`protected` = `ancestor_pids()`). Katlanmış oturumda araçlar arka plan
    sürecinin (`bg_pid`) altında koşar, ön yüz pid'i ata zincirinde görünmez: ikisine de bakılır."""
    bg = getattr(session, "bg_pid", None)
    return session.pid in protected or (bg is not None and bg in protected)


def default_handover_effort(provider: CliProvider) -> str:
    """Faz 2'nin (`py/cops rc --new` — fresh bir session açan, hâlâ tek gerçek
    spawn noktası) respawn ettiği session için effort varsayımı.

    2026-09-04: Faz 1 (bu modülün `handover_faz1`'i) ve web'in tek-session
    "Handover" butonu (`web.py`'nin `_handover()`'ı) ARTIK bunu KULLANMIYOR —
    ikisi de canlı `tmux_send_keys` enjeksiyonuna geçti, hiçbir şey spawn
    etmiyor, dolayısıyla bir "yeni session'ın effort'u" seçilecek bir şey
    yok. Sadece Faz 2/`rc.py` (gerçekten fresh bir process açan tek yer)
    kullanıyor.

    Bilerek `provider.effort_levels()[-1]` (en tepe — claude'da 'max') DEĞİL:
    bu, o TEK handover turunun maliyeti değil, respawn edilen session'ın BİR
    SONRAKİ handover'a kadarki TÜM ömrü boyunca kalıcı varsayılan effort'u
    (2026-09-01, kullanıcı kararı — filodaki onlarca session'ın haftalarca
    biriken token maliyeti, tek bir turdaki uç-seviye kalite farkından daha
    ağır basıyor). 'high' yoksa (ör. ileride eklenecek bir provider'ın
    listesinde) en yükseğe düş — hiçbir provider boş liste dönmez (agy'nin
    kendi tepesi zaten 'high', bu yüzden onun için davranış değişmiyor).

    2026-09-02: kullanıcı Ayarlar'dan `handover_effort` override'ı ayarladıysa
    (settings.json) VE bu provider'ın listesinde varsa, o kullanılır — TODO L73
    ("default effort for ho... must be kept for the user, panelden kalıcı
    ayarlanabilir olmalı"). Boşsa ya da provider'ın listesinde yoksa (ör. bir
    sonraki provider'ın effort kelimeleri farklıysa) yukarıdaki sabit kural
    değişmeden devam eder — hiçbir zaman KeyError/geçersiz effort riski yok.
    """
    levels = provider.effort_levels()
    override = load_settings().get("handover_effort") or ""
    if override in levels:
        return override
    return "high" if "high" in levels else levels[-1]


# TBD#87 (2026-10-16): wrap-up turunun model/effort düşürmesi ÖNBELLEK durumuna bakar.
# 338 gerçek devir turunda ölçüldü: önbellek modele özgü ve 1 saatlik; canlı `/model`
# bütün bağlamı (medyan ~430K belirteç) yeniden yazdırıyor (1 saatlik yazma = 2x girdi
# fiyatı; sıcak okuma Opus 5.5'te 0,05x, Fable 5.1'de 0,025x, Sonnet 5.5'te 0,1x). SICAKKEN
# düşürmek PAHALIYA gelir (Opus 5.5: olay başı ~+$1), SOĞUKKEN zaten ödenecek yazmayı ucuz
# modele kaydırır (2-5 kat tasarruf). Kural: sıcaksa modeli bırak, soğuksa Sonnet'e düş;
# effort her zaman high (önbelleği bozmayan modellerde; bozanlarda yalnız soğukken).
# Karar bilinmiyorsa (claude değil, transkript eşleşmedi) ESKİ davranış: hep düşür.
CACHE_WARM_MARGIN_SECONDS = 300.0   # `/model` komutu + kuyruk gecikmesi için pay: ömrün son 5 dk'sı soğuk sayılır


def prompt_cache_is_warm(provider: CliProvider, cwd: str, sid: Optional[str],
                         *, pid: Optional[int] = None, now: Optional[float] = None) -> Optional[bool]:
    """True: son gerçek istek önbellek ömründen `CACHE_WARM_MARGIN_SECONDS` daha
    yakın (tazeleyecek kadar yeni); False: daha eski (soğuk); None: bilinmiyor
    (bu CLI için ömür/transkript yok). Saat geriye sapmışsa (gelecekteki damga)
    sıcak sayılır."""
    ttl = provider.prompt_cache_ttl_seconds()
    if not ttl:
        return None
    last = provider.last_request_epoch(cwd, sid, pid)
    if last is None:
        return None
    age = (time.time() if now is None else now) - last
    return age < ttl - CACHE_WARM_MARGIN_SECONDS


# TBD#399: canlı geçişin bu sonuçlarından sonra pane'e metin yazılabilir (None = sağlayıcı sonuç bildirmiyor).
_SWITCH_SAFE = (None, _Switch.DONE, _Switch.BUSY)


def _effort_step(provider: CliProvider, tmux_name: str, cli: str, cwd: str, sid: Optional[str],
                 spawn_effort: Optional[str], warm: Optional[bool], model: str,
                 pid: Optional[int]) -> Tuple[Optional[str], bool, str]:
    """Effort düşürmesini uygular: (uygulanan hedef ya da None, önbelleği bozacağı
    için VAZGEÇİLDİ mi, wrap-up mesajını ENGELLEYEN neden ya da ""). Asla fırlatmaz. Komut gönderilmeden önceki bir
    hata mesajı engellemez (maliyet optimizasyonu); geçiş sırasında güvenli bitmeyen her sonuç engeller (TBD#399)."""
    sending = False
    try:
        effective = live_or_spawn_effort(cli, cwd, sid, spawn_effort or "", pid=pid)
        target = provider.handover_effort_downgrade(effective, default_handover_effort(provider))
        if target and warm and not provider.effort_switch_keeps_cache(model):
            diag_log("handover_effort_downgrade_skipped", name=tmux_name, reason="cache_would_be_rewritten",
                     model=model, frm=effective, would_be=target)
            return None, True, ""
        if target:
            sending = True
            outcome = provider.apply_live_effort_switch(tmux_name, target)
            if outcome not in _SWITCH_SAFE:
                return None, False, f"effort:{outcome.value}"
            if outcome == _Switch.BUSY:
                diag_log("handover_effort_downgrade_skipped", name=tmux_name, reason="busy", would_be=target)
                return None, False, ""
            diag_log("handover_effort_downgrade", name=tmux_name, frm=effective, to=target)
        return target, False, ""
    except Exception as e:
        diag_log("handover_effort_downgrade_failed", name=tmux_name, error=str(e))
        return None, False, "effort:error" if sending else ""


def downgrade_effort_for_handover(provider: CliProvider, tmux_name: str, cli: str, cwd: str,
                                  sid: Optional[str], spawn_effort: Optional[str],
                                  *, warm: Optional[bool] = None, model: str = "",
                                  pid: Optional[int] = None) -> Optional[str]:
    """Handover'ın model-downgrade'inin effort karşılığı (2026-10-07, kullanıcı:
    "/model koştuğun gibi /effort high de koşamaz mısın? high değilse, daha
    düşükse karışma"). Canlı effort (jsonl) `default_handover_effort()`'ın ÜSTÜNDE
    ise (ör. xhigh/max → high) canlı `/effort` gönderir; eşit/düşükse ya da canlı
    değer bilinmiyorsa HİÇBİR ŞEY yapmaz. Restore YOK (model'deki gibi: wrap-up
    sonrası session o effort'ta kalır, gerçek değerine bir sonraki restart'ta
    `--effort` ile döner). Uygulanan hedefi ya da None döner. Çağıranlar bunu
    model-downgrade'den SONRA çağırmalı: `/model` effort'u yeni modele göre
    yeniden ayarlayabilir, effort en son set edilen değer olarak kalsın.

    TBD#87: `warm` True ve `model` effort değişiminde önbelleği yeniden yazdıran
    bir model ise (claude-sonnet-5) düşürme ATLANIR (yeniden yazma bedeli kazancı
    aşar). `warm` None/False ise eski davranış."""
    return _effort_step(provider, tmux_name, cli, cwd, sid, spawn_effort, warm, model, pid)[0]


@dataclass
class HandoverDowngrade:
    """`apply_handover_downgrades`in ne yaptığı (günlük + test için)."""
    model: str = ""                  # ho öncesi etkin (canlı) model
    warm: Optional[bool] = None      # None: bilinmiyor ya da politika kapalı
    model_to: Optional[str] = None   # gönderilen `/model` hedefi
    model_kept_warm: bool = False    # düşürülecekti, önbellek sıcak olduğu için bırakıldı
    effort_to: Optional[str] = None  # gönderilen `/effort` hedefi
    effort_kept_cache: bool = False  # düşürülecekti, önbelleği bozacağı için bırakıldı
    blocked: str = ""                # "model:<sonuç>" / "effort:<sonuç>": pane'e wrap-up mesajı YAZILMAZ (TBD#399)


def apply_handover_downgrades(provider: CliProvider, name: str, cli: str, cwd: str, sid: Optional[str],
                              spawn_model: Optional[str], spawn_effort: Optional[str],
                              *, pid: Optional[int] = None, now: Optional[float] = None) -> HandoverDowngrade:
    """`_downgrade_steps`; claude'da canlı geçişin genel varsayılana yazdığı model/effort geri konur (`claude_defaults`)."""
    with claude_defaults.preserved() if cli == "claude" else contextlib.nullcontext():
        return _downgrade_steps(provider, name, cli, cwd, sid, spawn_model, spawn_effort, pid=pid, now=now)


def _downgrade_steps(provider: CliProvider, name: str, cli: str, cwd: str, sid: Optional[str],
                              spawn_model: Optional[str], spawn_effort: Optional[str],
                              *, pid: Optional[int] = None, now: Optional[float] = None) -> HandoverDowngrade:
    """Wrap-up turu için model + effort düşürmesinin TEK noktası (`handover_faz1` ve
    web'in tek-session `_handover`ı ikisi de bunu çağırır; ESKİDEN iki kopyaydı).
    Sıra: model, sonra effort (`/model` effort'u yeniden ayarlayabilir). Ayarlar'daki
    `handover_cache_aware` False ise (kaçış kapağı) önbellek denetimi YOK, eski
    davranış. TBD#87 yukarıdaki blok.

    TBD#399: geçiş güvenli bitmezse `blocked` dolar (model adımında effort HİÇ denenmez); çağıran mesaj göndermez."""
    res = HandoverDowngrade()
    res.model = live_or_spawn_model(cli, cwd, sid, spawn_model or "", pid=pid)
    if load_settings().get("handover_cache_aware") is not False:
        try:
            res.warm = prompt_cache_is_warm(provider, cwd, sid, pid=pid, now=now)
        except Exception as e:
            diag_log("handover_cache_state_failed", name=name, error=str(e)[:200])
    target = provider.handover_model_downgrade(res.model)
    if target and res.warm:
        res.model_kept_warm = True
        diag_log("handover_model_downgrade_skipped", name=name, reason="cache_warm", model=res.model, would_be=target)
    elif target:
        outcome = provider.apply_live_model_switch(name, target)
        if outcome not in _SWITCH_SAFE:
            res.blocked = f"model:{outcome.value}"
            diag_log("handover_switch_blocked", name=name, reason=res.blocked)
            return res
        if outcome == _Switch.BUSY:
            diag_log("handover_model_downgrade_skipped", name=name, reason="busy", model=res.model, would_be=target)
        else:
            res.model_to = target
            diag_log("handover_model_downgrade", name=name, frm=res.model, to=target,
                     cache="cold" if res.warm is False else "unknown")
    res.effort_to, res.effort_kept_cache, res.blocked = _effort_step(
        provider, name, cli, cwd, sid, spawn_effort, res.warm, res.model, pid)
    if res.blocked:
        diag_log("handover_switch_blocked", name=name, reason=res.blocked)
    return res


HANDOVER_MSG_DEFAULT = (
    "ÖNCE: CLAUDE.md BÜYÜKLÜK KONTROLÜ. Dosya her session başında context e "
    "yüklendiği için 40 KB (40000 bayt) altında kalmalı.\n"
    "- Boyutu ölç (wc -c CLAUDE.md). 40000 baytın ALTINDAYSA küçültmeye çalışma; "
    "yalnız eskiyen veya yanlışlaşan bilgiyi güncelle.\n"
    "- ÜSTÜNDEYSE: eskimiş veya artık geçerli olmayan bilgileri ayıkla (gerekiyorsa DONE.md ye taşı), "
    "tekrar eden / kod-okunarak öğrenilebilir bilgileri çıkar, 40 KB altına in.\n"
    "- Hedef: 40 KB altı + güncel. Her handover da küçültmek hedef DEĞİL.\n"
    "SONRA aşağıdaki handover akışına devam et.\n\n"
    "═══════════════════════════════════════════════\n\n"
    "Bu konuşmayı bitiriyoruz, yeni session a geçeceğiz. KAYIT KRİTİK.\n\n"
    "Lütfen şunları kontrol et ve eksikse tamamla:\n"
    "- Konuşup da not almadığımız bir şey kaldı mı?\n"
    "- İşten işe geçtiysen eski iş TODO ya kaydedilmiş mi?\n"
    "- Her şey commit ve push lu mu? (tüm remote lara)\n"
    "- TODO.md, CLAUDE.md, DONE.md, TOBEDECIDED.md güncel mi?\n"
    "- Yeni session a hazır mıyız?\n\n"
    "DEĞİŞEN DOSYALARDAN + GIT HISTORY DEN GERÇEK İŞİ ÇIKAR:\n"
    "- Son ~1 günde değişen TÜM dosyalara bak. Ne yapılmış, ne eklenmiş, ne düzeltilmiş.\n"
    "- Çıkan her şeyi yerine yaz: biten iş → DONE.md; açık iş → TODO.md; "
    "mimari bilgi → CLAUDE.md.\n"
    "SONRA tüm güncellemeleri commit + push et (tüm remote lara).\n\n"
    "Sonunda CLAUDE.md nin sonuna "
    "\"## READY FOR HANDOVER ($(date))\" başlığıyla 5-10 satırlık özet ekle.\n"
    "Bitince \"READY FOR HANDOVER\" özetiyle dön.\n"
    "Yanıt dili: Türkçe (özet ve STEWARD-* satırları dahil)."
)

HANDOVER_MSG_DEFAULT_EN = (
    "FIRST: CLAUDE.md SIZE CHECK. This file gets loaded into context at the start of "
    "every session, so it should stay under 40 KB (40000 bytes).\n"
    "- Measure it (wc -c CLAUDE.md). If it is UNDER 40000 bytes, do not try to shrink it; "
    "just fix whatever has gone stale or wrong.\n"
    "- If it is OVER: prune stale or no-longer-relevant info (move it to DONE.md if it's still worth keeping), "
    "remove anything repetitive or easily re-derived by reading the code, and get back under 40 KB.\n"
    "- Goal: under 40 KB + up to date. Shrinking it at every handover is NOT the goal.\n"
    "THEN continue with the handover flow below.\n\n"
    "═══════════════════════════════════════════════\n\n"
    "We're wrapping up this conversation and moving to a new session. RECORDING THIS IS CRITICAL.\n\n"
    "Please check the following and fill in anything missing:\n"
    "- Is there anything we discussed but never wrote down?\n"
    "- If you switched between tasks, was the earlier one recorded in TODO?\n"
    "- Is everything committed and pushed? (to all remotes)\n"
    "- Are TODO.md, CLAUDE.md, DONE.md, TOBEDECIDED.md up to date?\n"
    "- Are we ready for a new session?\n\n"
    "DERIVE THE REAL WORK FROM CHANGED FILES + GIT HISTORY:\n"
    "- Look at every file changed in roughly the last day. What was done, added, fixed.\n"
    "- Write each finding to the right place: finished work → DONE.md; open work → TODO.md; "
    "architectural info → CLAUDE.md.\n"
    "THEN commit + push all updates (to all remotes).\n\n"
    "Finally, append a 5-10 line summary to the end of CLAUDE.md under the heading "
    "\"## READY FOR HANDOVER ($(date))\".\n"
    "When done, reply with the \"READY FOR HANDOVER\" summary.\n"
    "Reply language: English (including the summary and STEWARD-* lines)."
)


@dataclass
class Faz1Result:
    name: str
    status: str        # "sent" | "skipped-*" | "failed-send" | "failed-switch" | "failed-noproc" | "dry-run"
    detail: str = ""


@dataclass
class Faz1Summary:
    results: List[Faz1Result] = field(default_factory=list)

    @property
    def sent(self):
        return sum(1 for r in self.results if r.status == "sent")

    @property
    def failed(self):
        return sum(1 for r in self.results if r.status.startswith("failed"))

    @property
    def skipped(self):
        return sum(1 for r in self.results if r.status.startswith("skipped"))


def open_dialog_reason(cli: str, cwd: str, sid: Optional[str], pid: int, *, strict: bool = False) -> str:
    """Oturuma tuş basılırsa bir diyaloğa gidecekse nedeni (`session:<waitingFor>` ya da `transcript`), değilse "".
    İki bağımsız sinyal: sürecin kendi kaydı (her tür bekleme) ve transkriptteki cevapsız soru/plan onayı.
    `strict`: transkript okunamazsa "" yerine "unreadable" (tuş basacak çağıran kapalı tarafa düşsün)."""
    if cli != "claude":
        return ""
    waiting = owner_dialog.session_waiting_for(paths.SESSIONS_DIR, pid)
    if waiting:
        return f"session:{waiting}"
    try:
        path = str(jsonl_path_for(cwd, sid) or "")
        if strict and path and os.path.isfile(path):
            open(path, "rb").close()      # `tail_lines` okuma hatasını yutar: açılamayan dosya burada görünsün
        lines = bg_work.tail_lines(path)
        return "transcript" if owner_dialog.owner_dialog_state(lines)[0] else ""
    except Exception:
        return "unreadable" if strict else ""


# ── açılıştan sonra ilk mesaj (C5): metin argv'ye girmez, `/proc/<pid>/cmdline`ı başka hesaplar okuyabilir ─────────────
_FIRST_PROMPT_CALM = 3          # art arda bu kadar hazır ekran görülmeden yazılmaz


def _defers_first_prompt(cli: str) -> bool:
    """İlk mesaj argv yerine açılıştan sonra tmux'tan mı gider. Yalnız claude: giriş kutusu ve diyalog denetimi
    (`input_box`, `trust_dialog.classify`, süreç kaydı) onun ekranına göre yazılı; öteki CLI'larda ve tmux yokken eski yol."""
    return cli == "claude" and tmux_available()


def _first_prompt_screen(name: str, cli: str) -> str:
    """Görünür ekran ilk mesajı almaya hazırsa "", değilse nedeni. Hazır = tanınan BOŞ giriş kutusu (olumlu kanıt), diyalog
    ve süren tur yok; tanınmayan ekran hazır sayılmaz."""
    snap = tmux_pane_snapshot(name)
    if snap is None:
        return "no_pane"
    text = strip_ansi(snap[1])
    dialog = trust_dialog.classify(text)
    if dialog is not None:
        return "dialog:" + dialog[0]
    box = input_box(snap[1])
    if box is None:
        return "not_ready"
    if box[1].replace("❯", "").strip():
        return "input_not_empty"
    pattern = get_provider(cli).busy_status_pattern()
    return "busy" if pattern and re.search(pattern, text) else ""


def _first_prompt_blocker(name: str, cli: str) -> str:
    """Yazmadan hemen önceki son denetim: süreç kaydı/transkript, ardından ekran. Denetlenemiyorsa da dolu döner."""
    try:
        live = [s for s in find_sessions(measure_cpu=False) if s.name == name]
    except Exception:       # noqa: BLE001
        return "unverified"
    if not live:
        return "unverified"
    for s in live:
        if s.sid:
            why = open_dialog_reason(cli, s.cwd, s.sid, s.pid, strict=True)
        else:       # kimlik bilinmiyor: transkript tahmini aynı klasördeki BAŞKA oturumu okurdu, yalnız süreç kaydı
            waiting = owner_dialog.session_waiting_for(paths.SESSIONS_DIR, s.pid)
            why = f"session:{waiting}" if waiting else ""
        if why:
            return why
    return _first_prompt_screen(name, cli)


def _send_first_prompt(name: str, cli: str, text: str, timeout: float) -> str:
    """Promptsuz açılmış oturuma ilk mesajı yazar. "" = gönderildi, dolu = gitmedi (neden; metin hiçbir yere yazılmaz).
    Hazır ekran en çok `timeout` sn beklenir. Güven/onay kutusuna, parola istemine, taslağa ya da tanınmayan ekrana tuş
    basılmaz (parola: `tmux_send_keys` koruması); diyalog bu arada elle geçilirse gönderim sürer."""
    end = time.monotonic() + timeout
    calm, why = 0, "not_ready"
    while True:
        seen = _first_prompt_screen(name, cli)
        calm = 0 if seen else calm + 1
        if not seen and calm >= _FIRST_PROMPT_CALM:
            seen = _first_prompt_blocker(name, cli)
            if not seen:
                break
            calm = 0
        why = seen or why
        if time.monotonic() >= end:
            diag_log("first_prompt_not_sent", name=name, cli=cli, reason=why)
            return why
        time.sleep(1.0)
    provider = get_provider(cli)
    payload = provider.prepare_input(text)
    if not tmux_send_keys(name, payload, settle_delay=provider.input_settle_delay()):
        why = "send_failed"
    elif not tmux_submit_pending(name, payload):
        why = "left_in_input_box"
    else:
        return ""
    diag_log("first_prompt_not_sent", name=name, cli=cli, reason=why)
    return why


_PANE_SKIPS = {"question_open": ("skipped-dialog", "oturum bir diyalogda cevap bekliyor"),
               "secret_prompt": ("skipped-secret", "pane gizli girdi bekliyor"),
               "input_draft": ("skipped-draft", "giriş kutusunda gönderilmemiş metin var")}


def _faz1_refusal(session) -> Optional[Faz1Result]:
    """Yazmadan önceki kapılar: süreç kaydı/transkript (strict: okunamazsa KAPALI düş, F9-10), sonra ekran."""
    blocked = open_dialog_reason(session.cli, session.cwd, session.sid, session.pid, strict=True)
    if blocked:      # model/effort komutu da mesaj da diyaloğa yazılırdı
        diag_log("handover_refused_dialog", name=session.name, reason=blocked)
        code, detail = "question_open", blocked
    else:
        code = detail = pane_refusal(session.name, session.cli)
        if not code:
            return None
        diag_log("send_refused_pane", name=session.name, op="handover", reason=code)
    status, why = _PANE_SKIPS[code]
    print(f" skip ({why})")
    return Faz1Result(session.name, status, detail)


def _faz1_send(session, message: str) -> Faz1Result:
    """`handover_faz1`in tek oturum gönderimi (oturum kilidi çağıranda)."""
    provider = get_provider(session.cli)
    refused = _faz1_refusal(session)
    if refused:
        return refused
    downgrade = apply_handover_downgrades(provider, session.name, session.cli, session.cwd, session.sid,
                                          session.model, session.effort, pid=session.pid)
    if downgrade.blocked:      # TBD#399: diyalog/taslak varken mesaj YAZILMAZ; açık geçiş diyaloğu reddedilir
        provider.dismiss_stray_dialog(session.name)
        print(f" WARN: model/effort geçişi güvenli bitmedi ({downgrade.blocked}), mesaj gönderilmedi")
        return Faz1Result(session.name, "failed-switch", downgrade.blocked)
    refused = _faz1_refusal(session)      # geçiş sürerken diyalog açılmış ya da taslak yazılmış olabilir
    if refused:
        if downgrade.model_to or downgrade.effort_to:
            provider.dismiss_stray_dialog(session.name)
        return refused

    # ucli tek satır katlaması `provider.prepare_input`te (UcliProvider): burada ayrıca katlanmaz
    payload = provider.prepare_input(message)
    sent = tmux_send_keys(session.name, payload, settle_delay=provider.input_settle_delay())

    if sent and tmux_submit_pending(session.name, payload):
        print(" sent (live)")
        # 2026-09-14 canlı bulgu: wrap-up mesajı ("READY FOR HANDOVER"
        # görevi) gönderildikten SONRA beklenmeyen bir "Switch model?"
        # dialog'u açılıp session'ı TIKANDIRABILIYOR (`downgrade`'in geç
        # açılan bir yankısı, ya da claude'un kendi bağımsız önerisi —
        # bkz. `dismiss_stray_dialog()`'un docstring'i). Kısa/sınırlı bir
        # güvenlik-ağı taraması — varsayılan no-op, sadece claude override
        # eder, batch'i yavaşlatmaması için kasıtlı KISA (6sn).
        provider.dismiss_stray_dialog(session.name)
        return Faz1Result(session.name, "sent")
    print(" WARN: mesaj gönderilemedi")
    return Faz1Result(session.name, "failed-send")


def handover_faz1(
    message: str = HANDOVER_MSG_DEFAULT,
    dry_run: bool = False,
    batch_size: int = 5,
    batch_delay: float = 30.0,
    names: Optional[List[str]] = None,
) -> Faz1Summary:
    """Faz 1: wrap-up mesajını CANLI session'a gönder (kill/respawn YOK — bkz. modül docstring'i).

    `names` YOKSA (varsayılan, batch): tüm canlı session'lar hedef,
    needs_ho=False olanlar atlanır.
    `names` VARSA (tek/birkaç hedef, kullanıcı elle+bilerek seçmiş): needs_ho
    kontrolü bypass edilir (tek-hedef seçimi zaten "bunu şimdi yap" demektir).
    Her iki modda da self-koruma geçerli: bu komutun içinden çalıştığı claude
    session'ı (ata-proc) isimle bile hedeflense atlanır.
    Roster GEREKMEZ — hedef canlı proc-scan'den bulunur (kayıtlı olmayan ad-hoc
    session'lar da çalışır, ör. web panelin kendi ismi).

    batch_size + batch_delay: rate-limit önlemi ([[mass-faz1-ratelimit-stuck]]) — sadece
    batch modda anlamlı (tek/birkaç isimli çağrıda batch_size'a nadiren ulaşılır).
    """
    # Ho başında timestamp yaz — needs_ho baseline karşılaştırması için (bash _handover_stamp).
    # dry-run YAZMAZ (önizleme baseline'ı kaydırıp sonraki gerçek batch'te commit'leri "eski" gösteriyordu;
    # review 2026-11-04 E3/4A R-02) ve yazım atomik (yarım dosya `ci > ""` ile her commit'i yeni sayardı; 4B R-7).
    # Yalnız toplu kipte: tek hedefli ho, baz kaydı olmayan BAŞKA repoların "son ho" zamanını kaydırmasın.
    if not dry_run and not names:
        from .paths import STATE_DIR
        import datetime
        try:
            ts_file = STATE_DIR / "last-handover.ts"
            ts_file.parent.mkdir(parents=True, exist_ok=True)
            tmp = ts_file.with_name(f".last-handover.ts.{os.getpid()}.tmp")
            tmp.write_text(datetime.datetime.now().astimezone().isoformat())
            os.replace(tmp, ts_file)
        except Exception:
            pass

    sessions = find_sessions(measure_cpu=False)
    summary = Faz1Summary()

    if names:
        # Tek/birkaç isimli hedefleme: ÖNCE tam isim denenir, yoksa base'e düşülür
        # (trino20260823 gibi tarih-suffix'li ad-hoc isimleri de yakalar) — AMA birden
        # fazla canlı proc AYNI base'e düşüyorsa (coexistence-suffix) o isim için
        # HİÇBİRİNE mesaj enjekte edilmez. rc.py/web.py `_find_running_for_action`'ın
        # 2026-09-14 fix'iyle AYNI desen; buradaki eski flat `s.name in wanted or
        # s.base in wanted` union'ı ambiguous bir base'in TÜM eşleşmelerine (ör. hem
        # "cops" hem de tamamen ilgisiz canlı bir "cops20260914_1" konuşmasına)
        # wrap-up mesajını sessizce enjekte edebilirdi.
        wanted = set(names)
        targets = []
        seen_pids = set()
        for w in wanted:
            exact = [s for s in sessions if s.name == w]
            if exact:
                matched = exact
            else:
                base_matches = [s for s in sessions if s.base == w]
                if len(base_matches) > 1:
                    names_str = ", ".join(s.name for s in base_matches)
                    print(f"  {w}: birden fazla çalışan session bu base'e indirgeniyor ({names_str}) "
                          f"— hangisi hedeflenecek belirsiz, tam isim kullanın, ATLANDI")
                    summary.results.append(Faz1Result(w, "failed-ambiguous", names_str))
                    continue
                matched = base_matches
            if not matched:
                print(f"  {w}: proc bulunamadı (çalışmıyor mu?)")
                summary.results.append(Faz1Result(w, "failed-noproc", "proc bulunamadı"))
                continue
            for s in matched:
                if s.pid not in seen_pids:
                    seen_pids.add(s.pid)
                    targets.append(s)
    else:
        targets = list(sessions)

    # Self-koruma (isim-bazlı değil, process-bazlı): içinden çalıştığımız claude
    # session'ı (atamız) hedeflerdeyse atla — isimle bile hedeflense.
    protected = ancestor_pids()
    self_hits = [s for s in targets if runs_inside(s, protected)]
    if self_hits:
        for s in self_hits:
            print(f"  ⊘ self: {s.name} (pid={s.pid}) — bu komut onun içinden çalışıyor, atlandı")
            summary.results.append(Faz1Result(s.name, "skipped-self", "komutun atası"))
        targets = [s for s in targets if not runs_inside(s, protected)]

    # Konuşma sürmeyen provider'lar (ör. düz shell) Faz1'e katılmaz — isimle bile
    # hedeflense: burada "wrap-up" edilecek bir konuşma yok, sadece kullanıcının
    # canlı terminal'i var; onu kill+respawn etmek sürpriz veri/iş kaybı demek
    # (ör. sudo parola beklerken veya uzun bir komut çalışırken).
    no_conv = [s for s in targets if not get_provider(s.cli).wants_handover_wrapup()]
    if no_conv:
        for s in no_conv:
            print(f"  ⊘ konuşma yok: {s.name} ({s.cli}) — handover kapsamı dışı, atlandı")
            summary.results.append(Faz1Result(s.name, "skipped-no-conversation", s.cli))
        targets = [s for s in targets if get_provider(s.cli).wants_handover_wrapup()]
    targets.sort(key=lambda s: s.base)

    for i, session in enumerate(targets):
        # Batch delay
        if i > 0 and i % batch_size == 0 and not dry_run:
            print(f"  [{i}/{len(targets)}] batch tamamlandı, {batch_delay:.0f}s bekleniyor...")
            time.sleep(batch_delay)

        print(f"  {session.name} (pid={session.pid})...", end="", flush=True)

        # needs_ho kontrolü — SADECE batch modda (names verilmemişse). Tek-hedef seçimi
        # zaten "bunu şimdi yap" demektir.
        if not names:
            # sid yoksa `jsonl_path_for` cwd'nin EN YENİ transkriptine düşer; aynı cwd'de başka canlı oturum varsa
            # o komşunun RFH'si bu oturumu yanlışlıkla "ho gerekmez" diye atlatabilir (review 2026-11-04 E6):
            # belirsizse atlama, ho'yu yap.
            shared_cwd = not session.sid and sum(1 for s in sessions if s.cwd == session.cwd) > 1
            jsonl = None if (shared_cwd or session.cli != "claude") else jsonl_path_for(session.cwd, session.sid)   # claude dışı oturumun transkripti Claude jsonl'si değil: yalnız git sinyalleri
            jsonl_path = str(jsonl) if jsonl else None
            # needs_ho salt okur: dry-run da aynı kararı göstersin (eskiden önizleme atlanacakları da "gönderilecekti" diyordu, E11)
            if not shared_cwd and not needs_ho(session.pid_str if hasattr(session, 'pid_str') else str(session.pid), session.cwd, jsonl_path):
                print(" skip (needs_ho=False: RFH var, repo temiz, yeni commit yok)")
                summary.results.append(Faz1Result(session.name, "skipped-no-ho"))
                continue

        if dry_run:
            print(" [dry-run] mesaj CANLI session'a gönderilecekti (kill/respawn yok)")
            summary.results.append(Faz1Result(session.name, "dry-run", "would-send-live"))
            continue

        # tmux-backed olmayan (eski/bare) bir session'a canlı enjeksiyon mümkün değil —
        # handover kapsamı dışı bırak (kill/resume'a düşmüyoruz, [[stale-tui-title-cross-suffix-resume]]
        # sınıfı sürprizlere geri dönmemek için).
        host = tmux_host_pane(session.pid, session.name)
        if host is not None:      # shell içinde elle açılmış: ad-hedefli mesaj kabuğa/başka oturuma giderdi
            print(f" skip ({host.session} içinde elle açılmış)")
            summary.results.append(Faz1Result(session.name, "skipped-not-tmux"))
            continue

        if not is_tmux_backed(session.pid):
            print(" skip (tmux-backed değil, canlı mesaj gönderilemiyor)")
            summary.results.append(Faz1Result(session.name, "skipped-not-tmux"))
            continue

        # 2026-09-04, kullanıcı: "handover komutu öncesi model sonnet'e ve
        # sonrası eski modele" — wrap-up mekanik bir iş, pahalı bir modele
        # gerek yok; provider "gerek yok" derse (None) hiçbir model-komutu
        # gönderilmez (bkz. `handover_model_downgrade` — sadece opus/fable'ı
        # sonnet'e indirir).
        #
        # 2026-09-11 GÜNCELLEME: "sonrası eski modele" (restore) adımı
        # KALDIRILDI. Kök sebep: `/model <ad>` claude CLI'sinde session-scope
        # DEĞİL — CLI'nin kendi onay metni bile "saved as your default for
        # new sessions" diyor. Yani bir fable/opus session'ı restore etmek,
        # o session'ı doğru modele döndürürken AYNI ANDA fleet'in GLOBAL
        # varsayılanını (olması gereken claude-sonnet-5, bkz. CLAUDE.md) o
        # modele kaydırıyordu — canlı yakalandı (bir session'ın restore'u
        # sonrası `/model claude-fable-5` "saved as your default for new
        # sessions" dedi). Bir batch'teki SON fable/opus restore'u hangi
        # modelse, ondan sonraki HERHANGİ bir --model'siz yeni spawn o
        # modelle açılırdı. Bedel: session artık handover sonrası bir
        # sonraki gerçek restart'a (Faz2/manuel) kadar sonnet'te kalıyor —
        # o noktada zaten `--model` (spawn-time flag, /model'in aksine
        # global'i KİRLETMEZ) ile kendi gerçek modeline dönüyor.
        #
        # 2026-10-16 (TBD#87): düşürme artık ÖNBELLEK durumuna bakıyor, model +
        # effort kararı `apply_handover_downgrades`te (web'in `_handover`ıyla TEK
        # kopya): önbellek sıcaksa model bırakılır (sıcakken `/model` bağlamın
        # tamamını yeniden yazdırır), soğuksa Sonnet'e düşülür; effort hep high.
        with send_lock(session.name) as got:      # eşzamanlı ikinci compact/handover yazmaz
            if not got:
                diag_log("send_refused_busy", name=session.name, op="handover")
                print(" skip (bu oturuma başka bir compact/handover yazıyor)")
                summary.results.append(Faz1Result(session.name, "skipped-busy"))
                continue
            summary.results.append(_faz1_send(session, message))

    return summary
