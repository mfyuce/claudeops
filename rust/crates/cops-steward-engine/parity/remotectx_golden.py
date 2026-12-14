#!/usr/bin/env python3
"""C8d dilim 35: `fixtures/remotectx_golden.json` = Python `_remote_append_idea` / `_remote_raw_card` / `_remote_file_head` kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
`_check_outcomes`, bu sırayla) GERÇEK dosya sonucu: state/questions/log + bildirimler. Girdi: SessionView listesi, projelerin TOBEDECIDED.md
metinleri (gerçek dosya), `outcome_pending`. Rust `tests/tickprep_parity.rs` `run_pre_steps` ile aynı adımları koşar; her adımdan sonra üç
dosya BİREBİR eşit olmalı. Kullanım: `python3 -I parity/remotectx_golden.py`."""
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

OUT = os.path.join(HERE, "../fixtures/remotectx_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="remdoc-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out





import types as _t, tempfile  # noqa: E402
from claudeops import hosts as hosts_mod  # noqa: E402

KNOWN = {"ulak_31", "yuhem"}
hosts_mod.get_host = lambda h: {"name": h} if h in KNOWN else None
ws.hosts_mod.get_host = hosts_mod.get_host
ST = {"status": None}
GETS = []
GET_LOG = []
POST_LOG = []
POST = [{"ok": True}]
ws._backing_off = lambda host, now: False
ws._remote = _t.SimpleNamespace(
    status=lambda h: ST["status"],
    get=lambda path, host, params, timeout=None: (GET_LOG.append([host, path, dict(params)]), GETS.pop(0) if GETS else ({}, 0))[1],
    post=lambda path, host, body, timeout=None: (POST_LOG.append([host, path, dict(body)]), (POST[0], 200))[1])
CFG = {"remote_actions": True}
ws.steward_config = lambda sid="default": sw.Config(mode="act", sid=sid, lang="tr", brain_name="degnekci", remote_actions=CFG["remote_actions"])
sw.upsert_project("p1", phase="planned")
sw.upsert_project("p3", phase="planned", host="ulak_31")
LDIR = os.path.join(ROOT, "p1")
os.makedirs(LDIR, exist_ok=True)
CWDS = {"p1": LDIR}
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
MONO = [0.0]
MLOG = []


def mono():
    MLOG.append(MONO[0])
    v = MONO[0]
    MONO[0] += STEP[0]
    return v


STEP = [0.0]
ws.time.monotonic = mono
PGETS = {}


def pget(path, host, params, timeout=None):
    GET_LOG.append([host, path, dict(params), timeout])
    q = PGETS.get(params.get("path", ""), [])
    if len(q) > 1:
        return q.pop(0)
    return q[0] if q else ({}, 0)


ws._remote = _t.SimpleNamespace(status=lambda h: ST["status"], get=pget,
                                post=lambda path, host, body, timeout=None: (POST_LOG.append([host, path, dict(body)]), (POST[0], 200))[1])
SEED = snap()
T = 1700000000.0
cases = []


def row(name, cwd="/srv/p3", running=True):
    return {"name": name, "running": running, "cwd": cwd, "tmux": True, "cli": "claude"}


def setup(now, status, sessions, closed, remote_actions, gets, post, step=0.0):
    NOW[0] = now
    del GET_LOG[:]; del POST_LOG[:]; del MLOG[:]
    MONO[0] = 100.0; STEP[0] = step
    PGETS.clear(); PGETS.update({k: [tuple(x) for x in v] for k, v in gets.items()})
    POST[0] = post or {"ok": True}
    CFG["remote_actions"] = remote_actions
    ST["status"] = ({"ok": True, "last_ok_at": now if status == "fresh" else now - 600, "sessions": sessions, "closed": closed}
                    if status != "none" else None)


def rec(kind, name, now, args, gets=None, post=None, status="fresh", sessions=None, closed=None, remote_actions=True, step=0.0):
    sessions = [row("p320261214")] if sessions is None else sessions
    setup(now, status, sessions, closed or [], remote_actions, gets or {}, post, step)
    if kind == "last":
        res = ws._remote_last_exchange("ulak_31", name, args["budget"])
    else:
        res = ws._remote_read_context("ulak_31", name, args["want_docs"])
    cases.append({"name": name + ":" + kind + ":" + args.get("label", ""), "kind": kind, "tname": name, "now": now, "args": args,
                  "gets": {k: [list(x) for x in v] for k, v in (gets or {}).items()}, "post": {"ok": True}, "status": status,
                  "sessions": sessions, "closed": closed or [], "remote_actions": remote_actions, "step": step,
                  "res": res, "gets_log": [list(x) for x in GET_LOG], "posts_log": [], "mono": list(MLOG)})


G = lambda text: ({"ok": True, "text": text}, 200)
CH = "/api/term/chat"
def C(label, budget=5.0, want_docs=True): return {"label": label, "budget": budget, "want_docs": want_docs}
CHAT = ({"ok": True, "supported": True, "user": "u", "assistant": "a"}, 200)
rec("last", "p320261214", T, C("ok"), {"": [CHAT]})
rec("last", "p320261214", T + 1, C("unsupported"), {"": [({"ok": True, "supported": False}, 200)]})
rec("last", "p320261214", T + 2, C("not_ok"), {"": [({"ok": False, "supported": True}, 500)]})
rec("last", "p320261214", T + 3, C("budget_low", budget=0.1), {"": [CHAT]})
rec("last", "p320261214", T + 4, C("non_dict"), {"": [("junk", 200)]})
rec("last", "p320261214", T + 5, C("null_fields"), {"": [({"ok": True, "supported": True, "user": None, "assistant": 7}, 200)]})
BASE = "/srv/p3/"
def DG(**k): return {BASE + d: [G(t)] for d, t in k.items()}
DD = {BASE + "PLAN.md": [G("plan metni")], BASE + "TODO.md": [G("")], BASE + "TOBEDECIDED.md": [({"ok": False}, 404)], BASE + "GOAL.md": [G("x" * 2000)]}
DD[""] = [CHAT]
rec("ctx", "p320261214", T + 10, C("docs_mixed"), DD, sessions=[row("p320261214")], step=1.0)
rec("ctx", "p320261214", T + 11, C("no_docs", want_docs=False), DD, step=1.0)
rec("ctx", "p3", T + 12, C("project_name_resolves"), DD, sessions=[row("p320261214")], step=1.0)
rec("ctx", "p320261214", T + 13, C("budget_exhausts"), DD, step=4.0)
rec("ctx", "p320261214", T + 14, C("dup_running_ambiguous"), DD, sessions=[row("p320261214"), row("p320261214", cwd="/srv/other")])
rec("ctx", "p3", T + 15, C("two_live_project_sessions"), DD, sessions=[row("p320261214"), row("p320261215")])
rec("ctx", "zzz", T + 16, C("unknown_no_folder"), {"": [CHAT]}, sessions=[])
rec("ctx", "zzz", T + 17, C("same_name_two_folders_closed"), {"": [CHAT]}, sessions=[], closed=[row("zzz", "/a", False), row("zzz", "/b", False)])
rec("ctx", "p320261214", T + 18, C("stale_host"), DD, status="stale")
rec("ctx", "p320261214", T + 19, C("no_status"), {"": [CHAT]}, status="none")
rec("ctx", "p3", T + 20, C("closed_only_project"), DD, sessions=[], closed=[row("p320261214", "/srv/p3", False)], step=1.0)
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][-28:], c["res"]) for c in cases][:40])
