"""Sahipsiz kaynak denetimi (sahip 20 Kas: "böyle anomalileri kaçırma"; copilot usage tmux artıkları 1 gün fark edilmedi).

Tanılama'nın orphans'ı yalnız >=%50 CPU yakanı sayar, Dalgıç transkript tabanlıdır: %0 CPU'luk sızıntıyı kimse görmüyordu. Bu modül iki şeye bakar:
  (a) `/tmp/tmux-<uid>/` altında claudeops'un açtığı yardımcı soketler (`cops-usage-*`, `cops_e2e_*`, `ctxprobe*`, `cxtest`, `copusage`,
      `cops-cpusage-probe`): canlı sunucu yoksa soket dosyası silinir; sunucu canlı ama sahibi (addaki pid) ölü ve yaşı > 1 sa ise RAPOR
      edilir; yalnız KENDİ usage soketlerimiz (`cops-usage-*`) için kill-server serbest.
  (b) roster/keşifte tanınmayan (find_sessions'ta olmayan), cops tmux soketinde de olmayan, yaşı > 1 sa CLI süreçleri (CPU'dan bağımsız)
      = "sahipsiz" rozeti. Hiçbir süreç ÖLDÜRÜLMEZ.
Saf/enjekte edilebilir parçalar test için ayrıdır; hiçbir fonksiyon fırlatmaz."""
from __future__ import annotations

import os
import re
import stat
import subprocess
import time
from typing import Any, Callable, Dict, Iterable, List, Optional, Set

MIN_AGE_S = 3600.0
SOCKET_PREFIXES = ("cops-usage-", "cops_e2e_", "ctxprobe", "cxtest", "copusage", "cops-cpusage-probe")
KILLABLE_PREFIXES = ("cops-usage-",)          # yalnız kendi usage soketlerimiz otomatik kapatılır
CLI_NAMES = frozenset({"claude", "copilot", "codex", "agy", "ucli"})


def _sock_dir() -> str:
    return f"/tmp/tmux-{os.getuid()}"


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except (PermissionError, OverflowError):      # pid_t'ye sığmayan sayı: bilinmiyor, "ölü" sayılmaz
        return True
    except OSError:
        return False


def _server_alive(name: str, run: Callable[..., Any] = subprocess.run,
                  env: Optional[Dict[str, str]] = None) -> Optional[bool]:
    """True = canlı; False = YALNIZ tmux'un kesin "no server running" yanıtı; None = bilinmiyor (zaman aşımı, tmux
    çalıştırılamadı, başka hata): takılmış ama canlı sunucunun soketine dokunulmaz."""
    try:
        r = run(["tmux", "-L", name, "list-sessions"], capture_output=True, text=True, timeout=10, env=env)
    except (OSError, subprocess.SubprocessError):
        return None
    if getattr(r, "returncode", None) == 0:
        return True
    return False if str(getattr(r, "stderr", "") or "").startswith("no server running on ") else None


def scan_sockets(now: Optional[float] = None, sock_dir: Optional[str] = None, run: Callable[..., Any] = subprocess.run,
                 pid_alive: Callable[[int], bool] = _pid_alive) -> Dict[str, List[Any]]:
    """{deleted: [ad], killed: [ad], orphans: [{name, age_s, owner_pid}]}. Sunucusu kesin olmayan soket dosyası silinir; durumu
    bilinmeyene dokunulmaz."""
    t = time.time() if now is None else now
    d = sock_dir or _sock_dir()
    out: Dict[str, List[Any]] = {"deleted": [], "killed": [], "orphans": []}
    try:
        names = sorted(x for x in os.listdir(d) if x.startswith(SOCKET_PREFIXES))
    except OSError:
        return out
    # `tmux -L` $TMUX_TMPDIR altına bakar: yoklama ve kapatma, listelenen kökü hedeflemeli.
    env = dict(os.environ, TMUX_TMPDIR=os.path.dirname(d))
    for name in names:
        path = os.path.join(d, name)
        try:
            st = os.stat(path)
        except OSError:
            continue
        if not stat.S_ISSOCK(st.st_mode) and not os.path.isfile(path):
            continue
        age = t - st.st_mtime
        alive = _server_alive(name, run, env)
        if alive is None:
            continue
        if not alive:
            try:
                os.unlink(path)
                out["deleted"].append(name)
            except OSError:
                pass
            continue
        m = re.search(r"(\d+)$", name)
        owner = int(m.group(1)) if m else 0
        owner_dead = not owner or not pid_alive(owner)
        if not owner_dead or age <= MIN_AGE_S:
            continue
        if name.startswith(KILLABLE_PREFIXES):
            try:
                r = run(["tmux", "-L", name, "kill-server"], capture_output=True, timeout=10, env=env)
                if getattr(r, "returncode", None) == 0:       # başarısız kapatmada soket kalır, aşağıda raporlanır
                    os.unlink(path)
                    out["killed"].append(name)
                    continue
            except (OSError, subprocess.SubprocessError):
                pass
        out["orphans"].append({"name": name, "age_s": int(age), "owner_pid": owner})
    return out


def _pane_pids(run: Callable[..., Any] = subprocess.run) -> Set[int]:
    """cops tmux soketindeki tüm pane süreçleri (ağaçları meşrudur)."""
    try:
        from .tmux_backend import TMUX_SOCKET
        r = run(["tmux", "-L", TMUX_SOCKET, "list-panes", "-a", "-F", "#{pane_pid}"], capture_output=True, text=True, timeout=10)
        return {int(x) for x in (getattr(r, "stdout", "") or "").split() if x.isdigit()}
    except Exception:  # noqa: BLE001
        return set()


def _is_app_server(cmd: str) -> bool:
    return "app-server" in cmd.split()


def _own(p: Any, info: Dict[str, Any]) -> bool:
    """Süreç bu kullanıcının mı (gerçek uid). İÇERİK (cmdline/cwd/ad) YALNIZ bunu geçen süreçte okunur (TBD#365 birleştirme
    kapısı: başka kullanıcının eski claude süreci yetim listesine pid+cmdline ile düşebiliyordu). Bilinmiyorsa False."""
    try:
        uids = info.get("uids") if info.get("uids") is not None else p.uids()
        return uids.real == os.getuid()
    except Exception:  # noqa: BLE001 — erişim yok / süreç öldü
        return False


def _attr(p: Any, info: Dict[str, Any], key: str) -> Any:
    """`.info`te varsa oradan, yoksa yöntemden (`process_iter` yalnız pid/uids ister; içerik uid süzgecinden SONRA)."""
    return info[key] if key in info else getattr(p, key)()


def _ancestor_cmd(q: Any) -> str:
    """Ata sürecin komut satırı. `process_iter` yalnız döngüdeki nesnelere `.info` ekler; `parent()` düz `psutil.Process` döner.
    Başka kullanıcının atası (ör. root sshd) okunmaz: boş döner."""
    try:
        info = getattr(q, "info", None) or {}
        if not _own(q, info):
            return ""
        return " ".join(_attr(q, info, "cmdline") or [])
    except Exception:  # noqa: BLE001 — erişim yok / süreç öldü: bilinmiyor
        return ""


def scan_procs(known_pids: Iterable[int], now: Optional[float] = None, procs: Optional[Iterable[Any]] = None,
               pane_pids: Optional[Set[int]] = None) -> List[Dict[str, Any]]:
    """Tanınmayan (known_pids ve cops pane ağaçları dışı), yaşı > 1 sa CLI süreçleri. `procs` testte psutil.Process benzeri enjekte edilir."""
    t = time.time() if now is None else now
    known = set(known_pids)
    try:
        import psutil
        it = procs if procs is not None else psutil.process_iter(["pid", "uids"])     # içerik uid süzgecinden SONRA
    except Exception:  # noqa: BLE001
        return []
    panes = pane_pids if pane_pids is not None else _pane_pids()
    me = os.getpid()
    out: List[Dict[str, Any]] = []
    for p in it:
        try:
            info = p.info if hasattr(p, "info") else {}
            pid = int(info.get("pid") or 0)
            if not pid or pid in known or not _own(p, info):
                continue
            name = str(_attr(p, info, "name") or "")
            if name not in CLI_NAMES:
                continue
            age = t - float(_attr(p, info, "create_time") or t)
            if age <= MIN_AGE_S:
                continue
            cmd = " ".join(_attr(p, info, "cmdline") or [])
            if "native-host" in cmd or "--chrome" in cmd:       # Chrome eklentisinin köprü süreci, CLI oturumu değil
                continue
            if _is_app_server(cmd):                             # codex app-server: systemd altında kalıcı yardımcı daemon
                continue
            chain: List[int] = []
            q = p
            helper_child = False
            for _ in range(40):         # ata zinciri: tanınan oturum / cops pane / panelin kendisi altında mı?
                q = q.parent()
                if q is None:
                    break
                chain.append(q.pid)
                if _is_app_server(_ancestor_cmd(q)):
                    helper_child = True
            if helper_child:            # app-server yardımcısının çocuğu ayrı sahipsiz sayılmaz
                continue
            if me in chain or any(c in known or c in panes for c in chain):
                continue
            out.append({"pid": pid, "name": name, "age_s": int(age), "cwd": str(_attr(p, info, "cwd") or "")})
        except Exception:  # noqa: BLE001 — süreç taramada ölebilir
            continue
    return out


def check(known_pids: Optional[Iterable[int]] = None, now: Optional[float] = None) -> Dict[str, Any]:
    """Tek tarama: {sockets: {...}, procs: [...], keys: [kararlı anomali anahtarları]} (anahtar = bildirimde tekrarı önler)."""
    try:
        if known_pids is None:
            from . import discovery
            known_pids = [s.pid for s in discovery.find_sessions(measure_cpu=False) if getattr(s, "pid", None)]
        socks = scan_sockets(now=now)
        procs = scan_procs(known_pids, now=now)
    except Exception as e:  # noqa: BLE001
        return {"ok": False, "error": f"{type(e).__name__}", "sockets": {}, "procs": [], "keys": []}
    keys = [f"sock:{o['name']}" for o in socks["orphans"]] + [f"proc:{p['pid']}" for p in procs]
    return {"ok": True, "sockets": socks, "procs": procs, "keys": keys}


HOG_PCT = 300.0          # tek süreç ortalama CPU (1 çekirdek = 100): iki tarama arası (≈12 dk) ortalaması bu eşiği aşarsa uyarı (21 Kas, sahip: benchmark panel'i yavaşlattı)
HOG_MIN_SPAN_S = 300     # en az 5 dk'lık ölçüm penceresi (daha kısa aralıkta örnek eskisi korunur)


def scan_cpu_hogs(prev: Optional[Dict[str, Any]], now: Optional[float] = None, procs: Optional[Iterable[Any]] = None,
                  threshold: float = HOG_PCT) -> "tuple[List[Dict[str, Any]], Dict[str, Any]]":
    """Kümülatif CPU süresi (user+system) farkından ortalama CPU yüzdesi: önceki örnek (`prev` {pid: [cpu_s, ts, create_time]}) ile bu örnek
    arasında ≥ HOG_MIN_SPAN_S ve ortalama > threshold olan süreçler. Dönen: (hogs [{pid, name, cmd, pct, span_s}], yeni örnek tablosu).
    Süreç öldürülmez; yalnız uyarı. `procs` testte psutil.Process benzeri (cpu_times()/info) enjekte edilir."""
    t = time.time() if now is None else now
    prev = prev or {}
    cur: Dict[str, Any] = {}
    hogs: List[Dict[str, Any]] = []
    try:
        import psutil
        it = procs if procs is not None else psutil.process_iter(["pid", "uids"])     # içerik uid süzgecinden SONRA
    except Exception:  # noqa: BLE001
        return [], {}
    me = os.getpid()
    for p in it:
        try:
            info = p.info if hasattr(p, "info") else {}
            pid = int(info.get("pid") or 0)
            if not pid or pid == me or not _own(p, info):
                continue
            ct = _attr(p, info, "cpu_times")
            if ct is None:
                continue
            cpu_s = float(getattr(ct, "user", 0.0)) + float(getattr(ct, "system", 0.0))
            created = float(_attr(p, info, "create_time") or 0.0)
            old = prev.get(str(pid))
            if old and abs(float(old[2]) - created) < 1.0 and t - float(old[1]) < HOG_MIN_SPAN_S:
                cur[str(pid)] = old               # pencere henüz kısa: eski örneği koru
                continue
            cur[str(pid)] = [cpu_s, t, created]
            if old and abs(float(old[2]) - created) < 1.0:       # aynı süreç (pid yeniden kullanımı değil)
                span = t - float(old[1])
                pct = (cpu_s - float(old[0])) / span * 100.0 if span > 0 else 0.0
                if pct > threshold:
                    cmd = " ".join(_attr(p, info, "cmdline") or [])[:160]
                    hogs.append({"pid": pid, "name": str(_attr(p, info, "name") or ""), "cmd": cmd, "pct": round(pct), "span_s": int(span)})
        except Exception:  # noqa: BLE001
            continue
    hogs.sort(key=lambda h: -h["pct"])
    return hogs, {k: v for k, v in cur.items() if v[0] > 1.0}      # önemsiz süreçleri tabloda tutma (boyut)
