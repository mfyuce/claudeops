"""Nazik kill — SIGTERM + grace + sadece canlıysa SIGKILL.

Kural ([[claude-2183-conversation-truncation]]):
  SIGTERM → ~8-10s bekle → sadece hâlâ canlıysa SIGKILL.
  Grace < 2s = lazy-checkpoint flushing bitmeden keser → jsonl TRUNCATE.
  0.3s'de SIGKILL = haftalarca veri kaybı (2026-06-21 kanıtlandı, adad34f).
"""
from __future__ import annotations
import os
import signal
from typing import Callable, Literal, Optional, Tuple

import psutil

from .diaglog import diag_log

KillResult = Literal["clean", "forced", "already_dead"]

# Minimum güvenli grace süresi — lazy-checkpoint flush için gerekli
# ([[claude-2183-conversation-truncation]]: 0.3s = truncation, 8s = güvenli kanıtlandı)
KILL_GRACE_SECONDS: float = 10.0


def kill_session(pid: int, grace: float = KILL_GRACE_SECONDS, name: Optional[str] = None,
                 create_time: Optional[float] = None) -> KillResult:
    """SIGTERM → grace saniye bekle → hâlâ canlıysa SIGKILL.

    `create_time` verilirse (PID yeniden kullanımına karşı) sürecin create_time'ı eşleşmezse
    başka bir süreç olduğundan sinyal GÖNDERİLMEZ ve "already_dead" döner.

    `name` verilirse (TODO.md 2026-10-01 EK #3 — kill_step bracket'ı ölümü bu
    fonksiyonun İÇİNE indirdi ama satır belirleyemedi) `psutil.Process(pid)` ve
    `send_signal(SIGTERM)`'den HEMEN SONRA birer diag_log("kill_step", ...)
    checkpoint'i bırakılır — best-effort/davranış-değiştirmez, diag_log zaten
    tüm exception'ları yutuyor. `name` verilmezse (legacy/non-tmux çağıran)
    davranış birebir eskisiyle aynı.

    Returns:
        "clean"       — SIGTERM yeterliydi, process temiz kapandı
        "forced"      — grace doldu, SIGKILL gerekti
        "already_dead" — process zaten çalışmıyordu
    """
    try:
        proc = psutil.Process(pid)
    except psutil.NoSuchProcess:
        return "already_dead"
    if create_time is not None:
        try:
            if proc.create_time() != create_time:
                return "already_dead"
        except (psutil.NoSuchProcess, psutil.AccessDenied):      # AccessDenied: PID başka kullanıcıya geçmiş (bizim süreç değil)
            return "already_dead"
    if name:
        diag_log("kill_step", name=name, pid=pid, step="got_proc")

    try:
        proc.send_signal(signal.SIGTERM)
    except (psutil.NoSuchProcess, psutil.AccessDenied):      # AccessDenied: yeniden kullanılmış PID başka kullanıcının; dokunma
        return "already_dead"
    if name:
        diag_log("kill_step", name=name, pid=pid, step="sigterm_sent")

    try:
        proc.wait(timeout=grace)
        return "clean"
    except psutil.TimeoutExpired:
        pass

    # Grace doldu — hâlâ canlı, SIGKILL
    try:
        proc.kill()
        proc.wait(timeout=2.0)
    except (psutil.NoSuchProcess, psutil.AccessDenied):
        pass
    except psutil.TimeoutExpired:
        pass  # zombie — kernel reap'i bekliyor, kill tamamlandı
    return "forced"


def _folded_background(pid: int, name: Optional[str]) -> Tuple[Optional[int], Optional[float]]:
    """`pid` ön yüzüne katlanmış bg sürecinin (pid, create_time)'ı; kimliği doğrulanamıyorsa (None, None).
    Kimlik okunduktan SONRA tarama yinelenir: tarama bg'nin `procStart`ını denetler, ikinci taramada da aynı bg görünüyorsa okunan
    kimlik onundur. `pid` bu arada başka adlı bir oturuma geçmişse onun bg'sine dokunulmaz."""
    from .discovery import find_sessions

    def scan() -> Optional[int]:
        return next((s.bg_pid for s in find_sessions(measure_cpu=False)
                     if s.pid == pid and s.bg_pid and (not name or s.name == name)), None)
    try:
        bg = scan()
        if not bg:
            return None, None
        ct = psutil.Process(bg).create_time()
        return (bg, ct) if scan() == bg else (None, None)
    except Exception:
        return None, None


def scanned_at(session) -> Optional[float]:
    """Taramadaki kimlik (`Session.create_time`), `create_time=` olarak öldürmeye taşınır; bilinmiyorsa None (denetimsiz)."""
    return getattr(session, "create_time", None)


def kill_session_and_parent(pid: int, grace: float = KILL_GRACE_SECONDS,
                             name: Optional[str] = None, create_time: Optional[float] = None) -> KillResult:
    """Ön yüz oturumunu kapatır (`_kill_front_and_parent`); ona KATLANMIŞ Claude Code arka plan süreci (`Session.bg_pid`,
    bkz. `discovery.fold_background`) varsa onu da kapatır: Durdur asıl konuşmayı yetim bırakmasın.
    `create_time` (`scanned_at`): PID taramadan sonra başka bir sürece geçtiyse ona, üstüne, tmux'una DOKUNULMAZ."""
    return _with_background(pid, grace, name, create_time,
                            lambda: _kill_front_and_parent(pid, grace=grace, name=name, create_time=create_time))


def kill_session_and_background(pid: int, grace: float = KILL_GRACE_SECONDS, name: Optional[str] = None,
                                create_time: Optional[float] = None) -> KillResult:
    """`kill_session` + katlanmış arka plan süreci; terminal/üst süreç kalır (`cops close --keep-terminal`)."""
    return _with_background(pid, grace, name, create_time,
                            lambda: kill_session(pid, grace=grace, create_time=create_time))


def _with_background(pid: int, grace: float, name: Optional[str], create_time: Optional[float],
                     kill_front: Callable[[], KillResult]) -> KillResult:
    """`pid`e katlanmış bg sürecini öldürmeden ÖNCE bulur (kimliği doğrulanamayan bg atlanır), ön yüzden sonra onu da kapatır.
    `create_time` verilmişse ve `pid` artık o süreç değilse (PID yeniden kullanılmış) ne ona ne bg'ye dokunulur."""
    if create_time is not None:
        try:
            if psutil.Process(pid).create_time() != create_time:
                return "already_dead"
        except psutil.NoSuchProcess:
            pass                              # ön yüz kendi kapanmış: aşağısı zararsız
        except psutil.Error:
            return "already_dead"
    bg, bg_ct = _folded_background(pid, name)
    result = kill_front()
    if bg:
        try:
            kill_session(bg, grace=grace, name=name, create_time=bg_ct)
        except psutil.Error:
            pass
    return result


def is_window_wrapper(argv) -> bool:
    """`argv`, tmux'suz açılışta `spawn_session`ın pencereye verdiği kabuk mu: tam `bash -c <betik>`, betik `cd ... && ` ile
    başlar ve pencere kuyruğuyla (`spawn.WINDOW_TAIL`, eski pencerelerde `; exec bash`) biter. Yalnız `-c` yetmez: sahibin
    kendi `bash -c '...'` betiği ya da başka bir aracın kabuğu da öyle görünür. Emin değilse False (öldürülmez).
    Rust eşi `cops_ep_session::kill::is_window_wrapper`."""
    from .spawn import WINDOW_TAIL
    if len(argv) != 3 or os.path.basename(argv[0]) != "bash" or argv[1] != "-c":
        return False
    script = argv[2]
    return script.startswith("cd ") and " && " in script and script.endswith((WINDOW_TAIL, "; exec bash"))


def _kill_front_and_parent(pid: int, grace: float = KILL_GRACE_SECONDS,
                           name: Optional[str] = None, create_time: Optional[float] = None) -> KillResult:
    """kill_session + parent bash'i de öldür (terminal penceresi kapansın).

    TODO-b kök sebep fix: spawn.py terminali `bash -c "...; exec bash"` ile açıyor,
    yani claude proc'u öldürmek terminali kapatmaz — parent bash `exec bash`'e düşüp
    boş prompt'ta orphan kalır. Parent, kill'den ÖNCE resolve edilmeli (sonrasında
    pid kaybolur/reuse riski) ([[review: parent-bash race]]).

    tmux-backed session'larda bu "parent'ı da öldür" tetiği YASAK: pane'in parent'ı
    paylaşılan tmux SERVER'ı olabilir (bash'in `-c` son-komut exec-optimizasyonuna
    göre değişken, garantili değil) — parent'ı köre kılıç öldürmek TÜM tmux-backed
    filoyu tek seferde silebilir. tmux-backed ise ad-bazlı (`tmux kill-session -t
    NAME`) temizlik yapılır, PID ancestry'sine hiç dokunulmaz.

    O ad-bazlı temizlik pane'i öldürür ama TODO'da bulunan ayrı bir hasar bırakır:
    spawn.py'nin penceresi `bash -c "tmux ... new-session -A -s NAME ...; exec
    bash"`dır (NO `-d` — pencerenin kendisi attached client'tır); session ölünce
    (pane'in komutu çıkınca zaten `remain-on-exit` kapalıyken session kendiliğinden
    kapanır, `tmux_kill_session` çağrısını bile beklemez) o client döner, `exec
    bash` devreye girip pencereyi boş bir prompt'ta ORPHAN bırakır — kapatmaz. O
    pencerenin gerçek PID'i `kill_session`'dan ÖNCE (session/pane hâlâ NAME'i
    cmdline'da taşırken) yakalanmalı — sonra `exec bash` argv'yi silip
    tanınmaz hale getirir.
    """
    from .tmux_backend import find_outer_bash_pids, is_tmux_backed, tmux_host_pane, tmux_kill_session

    try:
        pid_ct: Optional[float] = psutil.Process(pid).create_time()    # PID yeniden kullanımına karşı kimlik
    except psutil.Error:
        pid_ct = None
    if create_time is not None and pid_ct != create_time:      # taranan süreç gitmiş, PID başkasının olabilir
        return "already_dead"

    # Kabukta elle açılmış CLI: YALNIZ süreci kapat. `tmux kill-session NAME` / dış pencere taraması adı başlık olan satırda
    # ilgisiz bir oturumu ya da kabuğun kendisini öldürürdü (28 Ara; elle açılmış oturumla aynı ad: 30 Ara). tmux'a
    # sorulamadıysa oturumun kimin olduğu bilinmiyor: tmux içindeki süreçte yine yalnız süreç.
    nested = False
    if name:
        try:
            nested = tmux_host_pane(pid, name, strict=True) is not None
        except Exception:
            nested = is_tmux_backed(pid)
    if nested:
        diag_log("kill_step", name=name, pid=pid, step="nested_process_only")
        return kill_session(pid, grace=grace, name=name, create_time=pid_ct)

    tmux_backed = False
    try:
        tmux_backed = is_tmux_backed(pid)
    except Exception:
        tmux_backed = False  # tespit başarısızsa davranışı DEĞİŞTİRME, legacy yol

    if tmux_backed:
        # TODO.md 2026-09-30 crash izleme — 2026-09-30 21:01 olayı web servisinin
        # kendisini TAM _stop()/kill_session_and_parent() sırasında (10s grace
        # dolmadan, ~2s içinde) kaybettiğini gösterdi ama HANGİ alt-adımda
        # olduğunu ayırt edemedi. Her alt-adımdan ÖNCE bir işaret bırakılıyor
        # (best-effort/davranış-değiştirmez, diag_log zaten tüm exception'ları
        # yutuyor) — bir dahaki sefere diag.log'daki SON "kill_step" hangi step'se
        # ölüm o adımla bir sonraki arasında olmuş demektir.
        diag_log("kill_step", name=name, pid=pid, step="find_outer_bash_pids")
        outer_windows = find_outer_bash_pids(name) if name else []
        diag_log("kill_step", name=name, pid=pid, step="kill_session")
        denied: Optional[psutil.AccessDenied] = None
        try:
            result = kill_session(pid, grace=grace, name=name, create_time=pid_ct)
        except psutil.AccessDenied as e:      # temizlik (tmux kill-session, dış pencere) yarıda kalmasın
            denied, result = e, "already_dead"
        diag_log("kill_step", name=name, pid=pid, step="kill_session_done", result=result)
        if name:
            diag_log("kill_step", name=name, pid=pid, step="tmux_kill_session")
            tmux_kill_session(name)  # best-effort, idempotent (zaten ölmüşse sorun yok)
        diag_log("kill_step", name=name, pid=pid, step="outer_windows_loop", count=len(outer_windows))
        for outer_pid, outer_create_time in outer_windows:
            try:
                p = psutil.Process(outer_pid)
                if p.create_time() == outer_create_time:
                    p.kill()
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                pass
        diag_log("kill_step", name=name, pid=pid, step="done", result=result)
        if denied is not None:
            raise denied                      # temizlik bitti; yetki hatası yine de çağırana görünür
        return result

    parent_pid: Optional[int] = None
    parent_create_time: Optional[float] = None
    try:
        proc = psutil.Process(pid)
        parent = proc.parent()
        # Yalnız spawn.py'nin pencere sarmalayıcısı: elle açılmış bash'e (adopt) ya da başka bir betiğe dokunulmaz.
        if parent and parent.name() == "bash" and is_window_wrapper(parent.cmdline()):
            parent_pid = parent.pid
            parent_create_time = parent.create_time()
    except (psutil.NoSuchProcess, psutil.AccessDenied):
        pass                                  # üst süreç okunamazsa yalnız parent temizliği atlanır, durdurma yine başlar (review R-3)

    denied2: Optional[psutil.AccessDenied] = None
    try:
        result = kill_session(pid, grace=grace, create_time=pid_ct)
    except psutil.AccessDenied as e:
        denied2, result = e, "already_dead"

    if parent_pid is not None:
        try:
            p = psutil.Process(parent_pid)
            if p.create_time() == parent_create_time:
                p.kill()
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            pass

    if denied2 is not None:
        raise denied2
    return result
