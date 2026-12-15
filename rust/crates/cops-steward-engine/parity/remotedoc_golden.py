#!/usr/bin/env python3
"""C8d dilim 35: `fixtures/remotedoc_golden.json` = Python `_remote_append_idea` / `_remote_raw_card` / `_remote_file_head` kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/remotedoc_golden.json")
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
    q = PGETS.get(params["path"], [])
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
    if kind == "append":
        idea = sw.Idea(id=args["id"], text=args["text"], created_at=0.0)
        res = ws._remote_append_idea("ulak_31", name, args["fname"], idea, args["stamp"], args["dry"], "default")
    elif kind == "card":
        c = ws._remote_raw_card("ulak_31", name, args["budget"])
        res = c
    else:
        res = list(ws._remote_file_head("ulak_31", name, args["path"], args["max"], args["budget"]))
    cases.append({"name": name + ":" + kind + ":" + args.get("label", ""), "kind": kind, "tname": name, "now": now, "args": args,
                  "gets": {k: [list(x) for x in v] for k, v in (gets or {}).items()}, "post": post or {"ok": True}, "status": status,
                  "sessions": sessions, "closed": closed or [], "remote_actions": remote_actions, "step": step,
                  "res": res, "gets_log": [list(x) for x in GET_LOG], "posts_log": [list(x) for x in POST_LOG], "mono": list(MLOG)})


G = lambda text: ({"ok": True, "text": text}, 200)
NF = ({"ok": False, "code": "files_not_found"}, 404)
P = "/srv/p3/TODO.md"
A = lambda label, dry=False, fname="TODO.md", id="idea1", text="bir  fikir\nmetni": {"label": label, "fname": fname, "id": id, "text": text, "stamp": "2023-11-14", "dry": dry}
rec("append", "p3", T, A("written_new_heading"), {P: [G("# TODO\n"), G("# TODO\n")]})
rec("append", "p3", T + 1, A("written_existing_heading"), {P: [G("# TODO\n\n## Değnekçi fikirleri (2023-11-01)\n- [ ] (değnekçi fikri old1) eski\n")] * 2})
rec("append", "p3", T + 2, A("already_has_id"), {P: [G("# TODO\n- (değnekçi fikri idea1) var\n")]})
rec("append", "p3", T + 3, A("dry_would", dry=True), {P: [G("# TODO\n")]})
rec("append", "p3", T + 4, A("denied_actions_off"), {}, remote_actions=False)
rec("append", "p3", T + 5, A("denied_stale"), {}, status="stale")
rec("append", "p3", T + 6, A("no_folder"), {}, sessions=[])
rec("append", "p3", T + 7, A("unreadable"), {P: [({"ok": False}, 500)]})
rec("append", "p3", T + 8, A("bad_fname", fname="../x.md"), {})
rec("append", "p3", T + 9, A("creatable_missing"), {P: [NF, NF, NF]})
rec("append", "p3", T + 10, A("conflict"), {P: [G("# TODO\n"), G("# TODO\nbaska\n")]})
rec("append", "p3", T + 11, A("write_failed"), {P: [G("# TODO\n"), G("# TODO\n")]}, post={"ok": False})
rec("append", "p3", T + 12, A("empty_file_no_leading_blank"), {P: [G(""), G("")]})
H = lambda label, path=P, mx=10, budget=5.0: {"label": label, "path": path, "max": mx, "budget": budget}
rec("head", "p320261214", T + 20, H("ok_short"), {P: [G("kisa")]})
rec("head", "p320261214", T + 21, H("cut", mx=4), {P: [G("uzun metin burada")]})
rec("head", "p320261214", T + 22, H("error"), {P: [({"ok": False}, 500)]})
rec("head", "p320261214", T + 23, H("budget_too_low", budget=0.1), {P: [G("x")]})
rec("head", "p320261214", T + 24, H("non_dict"), {P: [("junk", 200)]})
DOCS = {f"/srv/p3/{d}": [G(f"{d} baslik\n  ")] for d in ["STEWARD_BRIEF.md", "GOAL.md", "PLAN.md", "TODO.md", "TOBEDECIDED.md", "DONE.md"]}
rec("card", "p3", T + 30, {"label": "all_docs", "budget": 20.0}, DOCS, step=1.0)
D2 = dict(DOCS); D2["/srv/p3/GOAL.md"] = [G("   ")]; D2["/srv/p3/PLAN.md"] = [({"ok": False}, 404)]
rec("card", "p3", T + 31, {"label": "blank_and_missing_docs", "budget": 20.0}, D2, step=1.0)
rec("card", "p3", T + 32, {"label": "none_readable", "budget": 20.0}, {k: [({"ok": False}, 404)] for k in DOCS}, step=1.0)
rec("card", "p3", T + 33, {"label": "budget_runs_out", "budget": 3.0}, DOCS, step=1.0)
rec("card", "p3", T + 34, {"label": "no_folder", "budget": 20.0}, DOCS, sessions=[])
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:30], c["res"] if c["kind"] != "card" else (None if c["res"] is None else list(c["res"]["docs"]))) for c in cases])
