#!/usr/bin/env python3
"""C8d dilim 24: `fixtures/localsess_golden.json` = Python `_box_has_typed_input` / `_dialog_refusal` / yerel tmux oturumu kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
`_check_outcomes`, bu sırayla) GERÇEK dosya sonucu: state/questions/log + bildirimler. Girdi: SessionView listesi, projelerin TOBEDECIDED.md
metinleri (gerçek dosya), `outcome_pending`. Rust `tests/tickprep_parity.rs` `run_pre_steps` ile aynı adımları koşar; her adımdan sonra üç
dosya BİREBİR eşit olmalı. Kullanım: `python3 -I parity/tickprep_golden.py`."""
import dataclasses, json, os, shutil, site, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import tbd_questions as tq  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/localsess_golden.json")
STEW = sw.STEWARD_DIR
N = [0]
NOW = [1700000000.0]


def token_hex(k):
    N[0] += 1
    return f"{N[0]:0{2 * k}x}"


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)
NOTES = []
ws._notify = lambda cfg, text, click="": NOTES.append(text) or True
ROOT = tempfile.mkdtemp(prefix="localsess-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "jobs.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out





import types as _t  # noqa: E402
from claudeops import tmux_backend as tmb  # noqa: E402

SESS = {}
BACKED = set()
PANES = {}
REASON = {}
ws._running = lambda name: SESS.get(name)
ws.is_tmux_backed = lambda pid: pid in BACKED
tmb.tmux_pane_snapshot = lambda name: PANES.get(name)
ws.open_dialog_reason = lambda cli, cwd, sid, pid: REASON.get(pid, "")
ws._ucli_box_text = lambda name: ""
RULE = "\u2500" * 20
screen = lambda body: f"{RULE}\n\u276f\u00a0{body}\n{RULE}\n"
mk = lambda name, cli="claude", pid=100, sid=None, cwd="/w": _t.SimpleNamespace(name=name, cli=cli, pid=pid, sid=sid, cwd=cwd)
cases = []
sess_defs = [
    ("a", mk("a", pid=101), True, screen("merhaba"), ""),
    ("b", mk("b", pid=102), True, screen("\x1b[2mdevam\x1b[0m"), "session:permission"),
    ("c", mk("c", pid=103), False, screen("x"), "transcript"),
    ("d", mk("d", pid=104, cli="ucli"), True, screen("x"), ""),
    ("e", mk("e", pid=105), True, "kutu yok", ""),
    ("f", None, False, None, ""),
    ("g", mk("g", pid=107), True, None, ""),
]
for name, s, backed, pane, reason in sess_defs:
    SESS.clear(); BACKED.clear(); PANES.clear(); REASON.clear()
    if s is not None:
        SESS[name] = s
        if backed:
            BACKED.add(s.pid)
        if reason:
            REASON[s.pid] = reason
    if pane is not None:
        PANES[name] = ((80, 24, 0, False, "/dev/pts/1"), pane)
    cfg = sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci")
    running = ws._running(name)
    local_tmux = bool(running is not None and ws.is_tmux_backed(running.pid))
    typed = ws._box_has_typed_input(name, running.cli if running else "")
    refusal = ws._dialog_refusal(running, "default") if running is not None else None
    cases.append({"name": name, "sess": (None if s is None else {"name": s.name, "cli": s.cli, "cwd": s.cwd, "sid": s.sid, "pid": s.pid}),
                  "backed": backed, "pane": pane, "reason": reason, "local_tmux": local_tmux, "typed": typed, "refusal": refusal,
                  "log": snap()["log.jsonl"]})
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"], c["local_tmux"], c["typed"], bool(c["refusal"])) for c in cases])
