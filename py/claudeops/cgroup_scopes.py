"""tmux sunucusu ve her oturum kendi systemd kapsamında dursun (23 Ara 11:37: sunucu `gnome-terminal-server.service`
cgroup'undaydı; systemd-oomd o birimi öldürünce bütün oturumlar gitti). Kapsam = `cops-tmux.scope` (yalnız sunucu) ve
`cops-s-<ad>.scope` (pane ve torunları). Süreçler durdurulmadan taşınır; yinelemek zararsız. systemd yoksa hiçbir şey."""
from __future__ import annotations

import os
import re
import shutil
import subprocess
from typing import Callable, Dict, List, Optional

from . import tmux_backend as tb
from .diaglog import diag_log

_SERVER_UNIT = "cops-tmux.scope"
_BUS = ["busctl", "--user", "call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager"]


def _unit_for(session: str) -> str:
    return "cops-s-" + re.sub(r"[^A-Za-z0-9_]", "_", session)[:200] + ".scope"


def _cgroup(pid: int) -> str:
    try:
        with open(f"/proc/{pid}/cgroup", encoding="ascii", errors="replace") as f:
            return f.read().strip().rpartition("::")[2]
    except OSError:
        return ""


def _tree(pid: int) -> List[int]:
    out = [pid]
    try:
        tasks = os.listdir(f"/proc/{pid}/task")
    except OSError:
        return out
    for t in tasks:
        try:
            with open(f"/proc/{pid}/task/{t}/children", encoding="ascii") as f:
                kids = f.read().split()
        except OSError:
            continue
        for k in kids:
            out += _tree(int(k))
    return out


def _move(unit: str, pids: List[int], run: Callable) -> bool:
    ids = [str(p) for p in pids]
    r = run(_BUS + ["StartTransientUnit", "ssa(sv)a(sa(sv))", unit, "fail", "2", "PIDs", "au", str(len(ids)), *ids,
                    "CollectMode", "s", "inactive-or-failed", "0"], capture_output=True, text=True, timeout=10)
    if r.returncode == 0:
        return True
    # birim zaten var (aynı oturumun ikinci penceresi ya da yeniden açılan ad): süreçleri ona bağla
    r = run(_BUS + ["AttachProcessesToUnit", "ssau", unit, "", str(len(ids)), *ids], capture_output=True, text=True, timeout=10)
    return r.returncode == 0


def ensure(run: Callable = subprocess.run, cgroup: Callable[[int], str] = _cgroup,
           tree: Callable[[int], List[int]] = _tree) -> Dict[str, List[str]]:
    """Yerinde olmayanları taşır. Dönüş: {"moved": [birim], "failed": [birim]}."""
    res: Dict[str, List[str]] = {"moved": [], "failed": []}
    if not shutil.which("busctl"):
        return res
    try:
        r = run(tb._base_argv_utf8() + ["list-panes", "-a", "-F", "#{pid}\t#{pane_pid}\t#{session_name}"],
                capture_output=True, text=True, timeout=10)
        rows = [ln.split("\t", 2) for ln in (r.stdout or "").splitlines()] if r.returncode == 0 else []
        rows = [(int(a), int(b), c) for a, b, c in (x for x in rows if len(x) == 3) if a.isdigit() and b.isdigit()]
        if not rows:
            return res

        def put(unit: str, pid: int, whole: bool) -> None:
            cur = cgroup(pid)
            if not cur or cur.rpartition("/")[2] == unit:
                return
            # yalnız pane ile aynı cgroup'takiler: bilerek ayrı birime konmuş (systemd-run) torunlar yerinde kalır
            pids = [p for p in tree(pid) if cgroup(p) == cur] if whole else [pid]
            res["moved" if _move(unit, pids, run) else "failed"].append(unit)

        put(_SERVER_UNIT, rows[0][0], False)
        for _server, pane, name in rows:
            put(_unit_for(name), pane, True)
    except (OSError, subprocess.SubprocessError, ValueError) as e:
        diag_log("cgroup_scopes_error", error=type(e).__name__)
    if res["moved"] or res["failed"]:
        diag_log("cgroup_scopes", moved=res["moved"][:20], failed=res["failed"][:20])
    return res
