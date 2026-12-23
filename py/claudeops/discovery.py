"""Çalışan CLI session'larını (claude, agy, ...) psutil ile keşfet.

İki kaynak:
1. Proc-scan: her provider'ın `matches_proc`+`extract_name`'iyle tanınan proc'lar (asıl kaynak).
2. sessions/*.json: TUI içinden isim verilen claude proc'ları (cmdline'da RC yok ama json'da name var).
   → Bash all_sessions_tsv'nin iki-kaynak mantığı. Dedup: proc-scan öncelikli (daha fazla bilgi).

Not: claude 2.1.169 fresh --new session'lar sessions/<pid>.json YAZMIYORDU (o sürümde proc-scan yeterliydi).
2.1.301 yazıyor ve oradaki `sessionId` CANLI konuşma id'si (CLI oturum değişince, `/clear` ya da TUI'den
resume'da, yeniden yazar); cmdline'daki `--resume` ise yalnız başlangıç değeri, taze `--new`de hiç yok.
Bu yüzden `find_sessions` sid'i önce json'dan alır, yoksa cmdline'dan (`Session.resumed` "taze mi"yi korur).
claude 2.1.183+ TUI içi /name komutuyla verilen isimler proc cmdline'a yansımaz → json lazım.

Provider-agnostik: hangi CLI'ın hangi flag'lerle tanınacağı burada DEĞİL, her
provider'ın kendi `matches_proc`/`extract_name`/`extract_info`'sunda (providers/).
"""
from __future__ import annotations
from typing import Any, Callable, Dict, List, Optional, Tuple
from collections import Counter
import glob
import json
import os
import time
import psutil

from .mirrors import note_mirror
from .paths import proc_ppid, proc_stat_fields
from .session import Session
from .providers import PROVIDERS

# Atlanan bozuk kayıtlar (TBD#365): tarama düşmez, burada sayılır. Süreç ömrü boyunca birikir; log'a yazılmaz
# (tarama her tick'te koşar, aynı bozuk dosya log'u taşırırdı).
_skipped: Counter = Counter()


def _create_time(pid: int) -> Optional[float]:
    """Sürecin `create_time`ı, okunamazsa None. Her çağrıda taze `Process`: `process_iter` nesneleri turlar arasında
    önbelleklidir, yeniden kullanılan PID'de eski değeri taşıyabilir."""
    try:
        return psutil.Process(pid).create_time()
    except psutil.Error:
        return None


def _sessions_from_json() -> Dict[Tuple[str, int], Session]:
    """~/.claude/sessions/*.json → canlı session'ları döndür. {(name, pid): Session}

    Bash all_sessions_tsv birinci döngüsünün karşılığı: pid liveness + procStart doğrulaması.

    2026-10-06: anahtar `name` yerine `(name, pid)` — sadece `name` ile aynı isimli
    İKİ ayrı canlı pid'in json dosyası varsa (gpt-6 R05'in `find_sessions()`'ın
    proc-scan katmanında bulduğu AYNI sınıf bug, burada da vardı) ikincisi
    sessizce ilkinin üzerine yazardı, `duplicates()` hiç göremezdi."""
    sess_dir = os.path.expanduser("~/.claude/sessions")
    result: Dict[Tuple[str, int], Session] = {}
    for f in glob.glob(os.path.join(sess_dir, "*.json")):
        try:
            with open(f) as fh:
                d = json.load(fh)
        except Exception:
            continue
        if not isinstance(d, dict):
            _skipped["session_file"] += 1       # nesne olmayan kök tüm taramayı düşürüyordu (TBD#365)
            continue
        pid = d.get("pid")
        name = d.get("name") or ""
        if name and not isinstance(name, str):
            _skipped["session_file"] += 1       # dizgi olmayan ad: (ad, pid) anahtarı/sıralama düşüyordu (TBD#365)
            continue
        if not pid or not name:
            continue
        try:
            pid = int(pid)
        except (ValueError, TypeError):
            continue
        except OverflowError:
            _skipped["session_file"] += 1       # `Infinity`/`1e400`: int(inf) tüm taramayı düşürüyordu (TBD#365)
            continue
        if pid <= 0:
            continue                            # os.kill(<=0, 0) süreç GRUBUNU yoklar, canlı sanılırdı (TBD#365)
        # Liveness: proc yaşıyor mu?
        try:
            os.kill(pid, 0)
        except OverflowError:
            _skipped["session_file"] += 1       # pid_t'ye sığmayan pid (2**32 vb.): tüm taramayı düşürüyordu (TBD#365)
            continue
        except OSError:
            continue  # ölü proc → atla
        # procStart doğrulaması: OOM sonrası pid-reuse koruması (bash mantığı)
        want = str(d.get("procStart", "")).strip()
        if want:
            try:
                if proc_stat_fields(pid)[19] != want:
                    continue  # procStart eşleşmiyor → stale json
            except Exception:
                pass  # /proc okuma başarısızsa geç (docker/container gibi)
        # cwd
        try:
            cwd = os.readlink(f"/proc/{pid}/cwd")
        except OSError:
            cwd = d.get("cwd") or ""
        if not cwd:
            continue
        # SID: sessionId alanından
        sid = d.get("sessionId") or None
        result[(name, pid)] = Session(
            name=name,
            pid=pid,
            cwd=cwd,
            sid=sid,
            model=None,      # json'da model bilgisi yok; cmdline merge'de doldurulur
            permission_mode=None,
            effort=None,
            cpu=0.0,
            cli="claude",     # bu kaynak (~/.claude/sessions/*.json) sadece claude'a özel
            kind=str(d.get("kind") or ""),
            job_id=str(d["jobId"]) if d.get("jobId") else None,
            parked_job_id=str(d["parkedJobId"]) if d.get("parkedJobId") else None,
            create_time=_create_time(pid),
        )
    return result


def fold_background(sessions: List[Session]) -> List[Session]:
    """Claude Code arka plan oturumunu (kind "bg", AYNI ad) ebeveyni olan canlı ön yüz oturumunun satırına katlar:
    ayrı satır/DUP (panel, `cops list`, `duplicates`, `ambiguous_sessions`) olmaz; ön yüzün `sid`i bg'nin sessionId'si olur
    (asıl konuşma bg'de: transkript/bağlam/usage ondan okunur) ve `bg_pid` Durdur için işaretlenir.
    Eşleşme: bg.jobId == ön.parkedJobId; yoksa AYNI ad+cwd'de TEK ön yüz (cli aynı). Ebeveyni bulunamayan (ya da belirsiz
    olan) bg kaydı KAYBOLMAZ, ayrı satır kalır. SAF (yerinde `sid`/`bg_pid` günceller, yeni liste döndürür)."""
    bgs = [s for s in sessions if s.kind == "bg"]
    if not bgs:
        return sessions
    drop = set()
    for b in bgs:
        fronts = [f for f in sessions if f is not b and f.kind != "bg" and f.name == b.name and f.cli == b.cli]
        link = [f for f in fronts if b.job_id and f.parked_job_id == b.job_id]
        if not link:
            same = [f for f in fronts if f.cwd == b.cwd]
            link = same if len(same) == 1 else []
        if len(link) != 1:
            continue
        f = link[0]
        if f.bg_pid is not None and f.bg_pid != b.pid:      # ön yüze zaten başka bg katlandı: bu ayrı kalsın (kaybolmasın)
            continue
        f.bg_pid = b.pid
        if b.sid:
            f.sid = b.sid
        drop.add(id(b))
    return [s for s in sessions if id(s) not in drop]


def _ancestors(pid: int) -> List[int]:
    """/proc'tan ata-pid zinciri (init hariç); okunamayan halkada durur."""
    out: List[int] = []
    for _ in range(64):
        try:
            pid = proc_ppid(pid)
        except (OSError, ValueError, IndexError):
            break
        if pid <= 1:
            break
        out.append(pid)
    return out


def fold_subshells(sessions: List[Session], ancestors: Callable[[int], List[int]] = _ancestors) -> List[Session]:
    """Düz shell oturumunun alt kabukları (`( ... ) &`, `$(...)`) argv[0]'ı ve `COPS_NAME`'i miras alır: aynı oturum
    ikinci satır/DUP olmasın. Atalarından biri AYNI adlı shell satırı olan satır düşer. Ebeveyni ölmüş (init'e bağlanmış)
    alt kabuk ve aynı adlı bağımsız ikinci shell KALIR (gerçek anomali görünür kalsın). Yalnız shell: öteki CLI'larda
    aynı adlı alt süreç ayrı bir konuşma olabilir. SAF (yeni liste)."""
    pids: Dict[str, set] = {}
    for s in sessions:
        if s.cli == "shell":
            pids.setdefault(s.name, set()).add(s.pid)
    return [s for s in sessions
            if not (s.cli == "shell" and len(pids[s.name]) > 1 and pids[s.name].intersection(ancestors(s.pid)))]


def fallback_name(cli: str, cwd: str, pid: int) -> str:
    """Adsız CLI süreci için yedek ad: `<cli>@<cwd dizin adı>#<pid>`."""
    base = os.path.basename((cwd or "").rstrip("/")) or "root"
    return f"{cli}@{base}#{pid}"


def terminal_lost(pid: int) -> bool:
    """Sürecin terminali yok mu: /proc/<pid>/fd/0 ' (deleted)' ya da pts/tty'ye değil. Okunamazsa False."""
    try:
        t = os.readlink(f"/proc/{pid}/fd/0")
    except OSError:
        return False
    return t.endswith(" (deleted)") or not (t.startswith("/dev/pts/") or t.startswith("/dev/tty"))


IDLE_SPIN_CPU = 50.0


def idle_spin(pid: int, cpu: float, tmux: bool) -> bool:
    """Terminali yok (tmux yok + pty gitmiş) VE CPU yüksek: boşa dönüyor olabilir."""
    return (not tmux) and cpu >= IDLE_SPIN_CPU and terminal_lost(pid)


_SPIN_SINCE: Dict[int, float] = {}
SPIN_SECONDS = 600.0


def orphan_report(sessions: List[Session], tmux_of: Callable[[int], bool], now: float,
                  since: Optional[Dict[int, float]] = None) -> List[Dict[str, Any]]:
    """Terminalsiz (tmux yok + pty gitmiş) süreçler. `spinning` = CPU >= IDLE_SPIN_CPU kesintisiz SPIN_SECONDS (10 dk) sürdü.
    `since` pid -> yüksek CPU'nun ilk görüldüğü an (çağıran tutar; yüksek CPU düşünce silinir)."""
    since = _SPIN_SINCE if since is None else since
    out: List[Dict[str, Any]] = []
    live = {s.pid for s in sessions}
    for pid in [p for p in since if p not in live]:
        since.pop(pid, None)
    for s in sessions:
        if tmux_of(s.pid) or not terminal_lost(s.pid):
            since.pop(s.pid, None)
            continue
        if s.cpu >= IDLE_SPIN_CPU:
            since.setdefault(s.pid, now)
        else:
            since.pop(s.pid, None)
        t0 = since.get(s.pid)
        out.append({"name": s.name, "pid": s.pid, "cli": s.cli, "cpu": round(s.cpu, 1),
                    "spinning": t0 is not None and now - t0 >= SPIN_SECONDS})
    return out


def find_sessions(measure_cpu: bool = True, mirrors_out: Optional[Dict[str, List[int]]] = None) -> List[Session]:
    """Tüm çalışan session'ları döndür (her isim için tek Session — AMA aynı isimde
    birden fazla CANLI pid varsa hepsi, bkz. 2026-10-06 notu).

    `mirrors_out` (opt-in, varsayılan None = davranış değişmez): verilirse AYNI süreç turunda açık
    `cops watch host:ad` görüntüleyicileri de `{"host:ad": [pid, ...]}` olarak buraya doldurulur
    (`mirrors.running_mirrors` ile aynı kural, ek tarama YOK). Panelin "masaüstünde açık mı" işaretçisi
    bunu kullanır; fleet'in kendisiyle ilgisi yok, yalnız taramayı paylaşır.

    Kaynak 1: sessions/*.json (TUI-named + spawn-named, claude-only)
    Kaynak 2: proc-scan — her provider kendi `matches_proc`/`extract_name`'iyle
    tanır (bilgi zengini; json'u override eder). Dedup: proc-scan override →
    merge sonucunda her (isim, pid) çifti bir kez.

    2026-10-06 (gpt-6 R05, K-03'le BİRLİKTE ele alınan bulgu): anahtar `name`
    İKEN iki ayrı canlı pid aynı `name`'i çıkarırsa (guard-race/dup-spawn gibi
    anomali durumlarında olabilir) ikincisi sessizce ilkinin üzerine yazardı —
    `duplicates()` bunu hiç göremezdi, VE `_find_running_for_action`'ın
    "unique_base" kararı (web.py) gerçekte 2 proc varken 1 sanabilirdi. Anahtar
    artık `(name, pid)` — AYNI pid'in proc-scan'da json-source'u REFINE etmesi
    (asıl amaçlanan override) hâlâ çalışıyor (aynı anahtar = aynı dict girdisi),
    ama FARKLI bir pid aynı `name`'i çıkarırsa artık KAYBOLMUYOR, ayrı bir girdi
    olarak kalıyor — `list(by_key.values())` ikisini de döndürür, çağıranların
    HİÇBİRİ değişmedi (hepsi zaten `s.name == X` ile filtreleyip liste
    döndürüyordu, kardinalite varsayımı hiçbir yerde `by_key`'in kendisine
    bağlı değildi)."""
    # Kaynak 1: sessions json (başlangıç seti)
    by_key: Dict[Tuple[str, int], Session] = _sessions_from_json()
    # json'daki CANLI sid'ler: proc-scan aşağıda aynı (isim, pid) anahtarını ezmeden ÖNCE alınır.
    json_by_pid = {s.pid: s for s in by_key.values()}

    # Kaynak 2: proc-scan → hangi provider'ın olduğunu ilk eşleşen belirler
    # UID filtresi (gemini SEC-07, 2026-10-03 review): çok-kullanıcılı makinede
    # process_iter TÜM kullanıcıların süreçlerini görür — PROC-15'in "üç yerde
    # yok" dediği aynı disiplinin (find_outer_bash_pids/_gnome_terminal_server_pid/
    # guard.lock) DÖRDÜNCÜ eksik yeriydi burası. Başka kullanıcının `claude`/
    # `codex`/`agy` süreci artık fleet'e hiç girmiyor (AccessDenied gürültüsü de
    # düşer: cwd()/cmdline gibi sonraki çağrılar zaten başka kullanıcıda patlardı).
    my_uid = os.getuid()
    raw = []  # (proc, cmdline, provider)
    for p in psutil.process_iter(["pid", "uids"]):   # cmdline yalnız kendi süreçlerimizde okunur (TBD#365)
        try:
            uids = p.info["uids"]
            if uids is None or uids.real != my_uid:
                continue
            cmd = p.cmdline() or []
            if mirrors_out is not None:
                note_mirror(mirrors_out, p.pid, cmd)
            provider = next((pr for pr in PROVIDERS.values() if pr.matches_proc(cmd)), None)
            if provider is None:
                continue
            raw.append((p, cmd, provider))
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            continue

    # CPU'yu toplu ölç: önce hepsini "prime" et, kısa bekle, sonra oku
    # (per-proc interval=0.1 yerine tek 0.3s → 27 proc için ~0.3s, 2.7s değil)
    cpu_primed: Dict[int, psutil.Process] = {}
    if measure_cpu:
        for p, _, _ in raw:
            try:
                p.cpu_percent(None)
                cpu_primed[p.pid] = p
            except psutil.Error:
                pass
        # json-kaynaklı proc'ları da prime et
        for s in by_key.values():
            if s.pid not in cpu_primed:
                try:
                    pr = psutil.Process(s.pid)
                    pr.cpu_percent(None)
                    cpu_primed[s.pid] = pr
                except psutil.Error:
                    pass
        time.sleep(0.3)

    cpu_read: Dict[int, float] = {}
    for p, cmd, provider in raw:
        try:
            cpu = 0.0
            if measure_cpu:
                try:
                    cpu = cpu_read[p.pid] = p.cpu_percent(None)
                except psutil.Error:
                    cpu = 0.0
            try:
                cwd = p.cwd()
            except (psutil.Error, FileNotFoundError):
                cwd = ""
            name = provider.extract_name(p, cmd)
            if not name and provider.name != "claude":
                # Adsız (ör. `--session`sız ucli) süreç panelde HİÇ görünmüyordu: yedek ad. claude hariç: orada adsız
                # süreçler (yardımcı/arka plan) çok; ad `--remote-control` ile gelir.
                name = fallback_name(provider.name, cwd, p.pid) if cwd else None
            if not name:
                continue
            if not cwd:
                continue
            extra = {"started_at": p.create_time()} if getattr(provider, "needs_process_start", False) else {}
            info = provider.extract_info(cmd, cwd=cwd, session_name=name, **extra)
            cmd_sid = info.get("sid")
            # sid = konuşmanın id'si: CLI'nin kendi pid dosyasındaki CANLI sessionId (taze `--new`de
            # cmdline'da sid YOK; `--resume`li oturumda da /clear'dan sonra bayatlar), yoksa cmdline.
            # Eskiden bu girdi json girdisinin sid'ini None ile eziyordu: taze oturumlarda canlı
            # model/effort, kapanış anlık görüntüsü ve transkript seçimi cwd'deki "en yeni dosya"
            # tahminine düşüyordu (TODO.md 2026-10-16 (6)). Yalnız AYNI provider'ın json girdisi sayılır
            # (pid yeniden kullanımı başka bir CLI'nin sürecine claude sid'i yapıştırmasın).
            prior = json_by_pid.get(p.pid)
            live_sid = prior.sid if prior is not None and prior.cli == provider.name else None
            if prior is not None and prior.cli == provider.name and prior.name != name:
                # TUI `/name` ile yeniden adlandırılmış oturum: json yeni adı, cmdline (`-n`/`--remote-control`) spawn adını taşır; anahtar
                # (ad, pid) olduğu için AYNI süreç iki satır görünürdü (21 Kas review uzops R-6). Fleet kimliği spawn adıdır (roster, tmux,
                # close/rc onunla çalışır): tek satır, proc-scan adı; json'un bayat adlı girdisi düşer.
                by_key.pop((prior.name, p.pid), None)
            by_key[(name, p.pid)] = Session(
                kind=prior.kind if prior is not None and prior.cli == provider.name else "",
                job_id=prior.job_id if prior is not None and prior.cli == provider.name else None,
                parked_job_id=prior.parked_job_id if prior is not None and prior.cli == provider.name else None,
                name=name,
                pid=p.pid,
                cwd=cwd,
                sid=live_sid or cmd_sid,
                model=info.get("model"),
                permission_mode=info.get("permission_mode"),
                effort=info.get("effort"),
                cpu=cpu,
                cli=provider.name,
                resumed=bool(cmd_sid),
                create_time=_create_time(p.pid),
            )
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            continue

    # JSON-only session'lar için CPU ölç
    if measure_cpu:
        for _key, s in by_key.items():
            if s.pid in cpu_read:
                s.cpu = cpu_read[s.pid]     # ikinci okuma milisaniyelik aralık ölçerdi
            elif s.pid in cpu_primed:
                try:
                    s.cpu = cpu_primed[s.pid].cpu_percent(None)
                except psutil.Error:
                    pass

    return fold_subshells(fold_background(list(by_key.values())))


def find_by_name(name: str, measure_cpu: bool = False) -> List[Session]:
    """Belirli isimdeki session'lar (dup tespiti için liste döner)."""
    return [s for s in find_sessions(measure_cpu=measure_cpu) if s.name == name]


def duplicates(sessions: List[Session]) -> List[str]:
    """Birden fazla proc'u olan isimler (guard yarışı / dup felaketi tespiti)."""
    from collections import Counter
    counts = Counter(s.name for s in sessions)
    return sorted(n for n, c in counts.items() if c > 1)
