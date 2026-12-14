#!/usr/bin/env python3
"""C8d dilim 35: `fixtures/ideaexport_golden.json` = Python `_remote_append_idea` / `_remote_raw_card` / `_remote_file_head` kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
`_check_outcomes`, bu sırayla) GERÇEK dosya sonucu: state/questions/log + bildirimler. Girdi: SessionView listesi, projelerin TOBEDECIDED.md
metinleri (gerçek dosya), `outcome_pending`. Rust `tests/tickprep_parity.rs` `run_pre_steps` ile aynı adımları koşar; her adımdan sonra üç
dosya BİREBİR eşit olmalı. Kullanım: `python3 -I parity/ideaexport_golden.py`."""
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

OUT = os.path.join(HERE, "../fixtures/ideaexport_golden.json")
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
FILES = ["ideas.json", "log.jsonl", "projects.json"]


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

for n in ("p2", "p4"):
    sw.upsert_project(n, phase="planned")
CWDS.update({"p1": os.path.join(ROOT, "p1"), "p2": os.path.join(ROOT, "p2_missing")})
ws._project_cwd = lambda n: ("" if n == "p3" else CWDS.get(n, ""))
CFGM = {"mode": "act"}
ws.steward_config = lambda sid="default": sw.Config(mode=CFGM["mode"], sid=sid, lang="tr", brain_name="degnekci", remote_actions=CFG["remote_actions"])
IDEAS = [sw.Idea(id="i1", text="bir  fikir\nmetni", created_at=1.0, project="p1"),
         sw.Idea(id="i2", text="uzak fikir", created_at=2.0, project="p320261214"),
         sw.Idea(id="i3", text="sonekli", created_at=3.0, source="p120261214_2"),
         sw.Idea(id="i4", text="projesiz", created_at=4.0, source="zzz"),
         sw.Idea(id="i5", text="eksik klasor", created_at=5.0, project="p2"),
         sw.Idea(id="i6", text="klasorsuz", created_at=6.0, project="p4"),
         sw.Idea(id="i7", text="uzak ikinci", created_at=7.0, project="p3"),
         sw.Idea(id="i8", text="tarihsiz ad", created_at=8.0, source="p12023"),
         sw.Idea(id="i9", text="yeni satir", created_at=9.0, source="p120261214\n")]
sw.save_ideas(IDEAS)
SEED = snap()
T = 1700000000.0
cases = []
LF = ("TODO.md", "TOBEDECIDED.md")


def row(name, cwd="/srv/p3", running=True):
    return {"name": name, "running": running, "cwd": cwd, "tmux": True, "cli": "claude"}


def rec(name, now, data, local=None, status="fresh", gets=None, post=None, remote_actions=True, mode="act", projects_json=None):
    NOW[0] = now
    del GET_LOG[:]; del POST_LOG[:]
    PGETS.clear(); PGETS.update({k: [tuple(x) for x in v] for k, v in (gets or {}).items()})
    POST[0] = post or {"ok": True}
    CFG["remote_actions"] = remote_actions
    CFGM["mode"] = mode
    ST["status"] = ({"ok": True, "last_ok_at": now if status == "fresh" else now - 600, "sessions": [row("p320261214")], "closed": []}
                    if status != "none" else None)
    if projects_json is not None:
        open(os.path.join(STEW, "projects.json"), "w", encoding="utf-8").write(projects_json)
    for d in ("p1",):
        for f in LF:
            pth = os.path.join(ROOT, d, f)
            if os.path.exists(pth):
                os.remove(pth)
            t = (local or {}).get(f)
            if t is not None:
                open(pth, "w", encoding="utf-8").write(t)
    res = ws.http_idea_export(dict(data))
    after = {f: (open(os.path.join(ROOT, "p1", f), encoding="utf-8").read() if os.path.exists(os.path.join(ROOT, "p1", f)) else None) for f in LF}
    cases.append({"name": name, "now": now, "data": data, "local": local or {}, "status": status, "gets": {k: [list(x) for x in v] for k, v in (gets or {}).items()},
                  "post": post or {"ok": True}, "remote_actions": remote_actions, "mode": mode, "projects_json": projects_json,
                  "res": res, "after": after, "state": snap(), "gets_log": [list(x) for x in GET_LOG], "posts_log": [list(x) for x in POST_LOG]})


_RAWP = json.load(open(os.path.join(STEW, "projects.json")))
PJ = lambda ks: json.dumps({k: _RAWP[k] for k in ks})
G = lambda text: ({"ok": True, "text": text}, 200)
P3 = "/srv/p3/TODO.md"
R = {P3: [G("# TODO\n"), G("# TODO\n")]}
rec("bad_kind", T, {"id": "i1", "kind": "x"})
rec("bad_target", T + 1, {"id": "i1", "kind": "todo", "target": "z"})
rec("unknown_id", T + 2, {"id": "nope", "kind": "todo"})
rec("local_todo_new_heading", T + 3, {"id": "i1", "kind": "todo"}, local={"TODO.md": "# TODO\n- [ ] eski\n"})
rec("local_todo_already", T + 4, {"id": "i1", "kind": "todo"}, local={"TODO.md": "# TODO\n- [ ] (değnekçi fikri i1) var\n"})
rec("local_tbd_missing_file_created", T + 5, {"id": "i3", "kind": "tbd"})
rec("local_existing_idea_heading", T + 6, {"id": "i3", "kind": "todo"}, local={"TODO.md": "# T\n\n## Değnekçi fikirleri (2023-11-01)\n- [ ] (değnekçi fikri old) eski\n"})
rec("local_empty_file", T + 7, {"id": "i9", "kind": "todo"}, local={"TODO.md": ""})
rec("no_cwd_skipped", T + 8, {"id": "i6", "kind": "todo"})
rec("missing_dir_skipped", T + 9, {"id": "i5", "kind": "todo"})
rec("no_project", T + 10, {"id": "i4", "kind": "todo"})
rec("underived_name_no_project", T + 11, {"id": "i8", "kind": "todo"})
rec("remote_written", T + 12, {"id": "i2", "kind": "todo"}, gets=R)
rec("remote_already", T + 13, {"id": "i7", "kind": "todo"}, gets={P3: [G("# TODO\n(değnekçi fikri i7)\n")]})
rec("remote_denied_problem", T + 14, {"id": "i2", "kind": "todo"}, remote_actions=False)
rec("remote_conflict_problem", T + 15, {"id": "i2", "kind": "todo"}, gets={P3: [G("# TODO\n"), G("# TODO\nbaska\n")]})
rec("remote_write_failed", T + 16, {"id": "i7", "kind": "todo"}, gets=R, post={"ok": False})
rec("brain_observe_would", T + 17, {"id": "i2", "kind": "todo", "actor": "brain"}, gets={P3: [G("# TODO\n")]}, mode="observe")
rec("human_observe_writes", T + 18, {"id": "i7", "kind": "todo", "actor": "human"}, gets=R, mode="observe")
rec("brain_act_writes", T + 19, {"id": "i2", "kind": "tbd", "actor": "brain"}, gets={P3.replace("TODO", "TOBEDECIDED"): [G(""), G("")]})
rec("all_both", T + 20, {"id": "i7", "kind": "todo", "target": "all"}, local={"TODO.md": "# TODO\n"}, gets=R)
rec("all_would_and_local_present", T + 21, {"id": "i1", "kind": "todo", "target": "all", "actor": "brain"},
    local={"TODO.md": "(değnekçi fikri i1)\n"}, gets={P3: [G("# TODO\n")]}, mode="observe")
rec("all_only_would", T + 22, {"id": "i4", "kind": "todo", "target": "all", "actor": "brain"}, gets={P3: [G("# TODO\n")]}, mode="observe",
    projects_json=PJ(["p3"]))
rec("single_project_fallback", T + 23, {"id": "i4", "kind": "todo"}, local={"TODO.md": "# TODO\n"},
    projects_json=PJ(["p1"]))
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"], c["res"]) for c in cases])
