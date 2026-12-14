#!/usr/bin/env python3
"""C8d dilim 34: `fixtures/advance_remote_golden.json` = Python `_advance_candidates` uzak TODO okumalı adayların (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/advance_remote_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="advrem-")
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
from claudeops import review as rv  # noqa: E402

FIND = {}
rv.load_findings = lambda paths=None: dict(FIND)
sw.reviewer_ids = lambda: ["rv"]
sw.upsert_project("p4", phase="planned", host="yuhem")
LOCAL_TODO = os.path.join(LDIR, "TODO.md")
open(LOCAL_TODO, "w", encoding="utf-8").write("# TODO\n- [ ] (review f1) [P1] yer: baslik\n")
SEED = snap()
T = 1700000000.0
cases = []
cfg = sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci", advance_findings=True)


def rec(project, state="approved", **kw):
    return dict({"project": project, "state": state, "severity": "P1", "where": "yer", "title": "baslik", "body": "govde metni", "exported_to": ""}, **kw)


def row(name, cwd="/srv/p3", running=True):
    return {"name": name, "running": running, "cwd": cwd, "tmux": True, "cli": "claude"}


def case(name, now, findings, sessions_by_host, gets_by_proj, remote_actions=True):
    NOW[0] = now
    del GET_LOG[:]
    FIND.clear(); FIND.update(findings)
    CFG["remote_actions"] = remote_actions
    cfg2 = sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci", advance_findings=True, remote_actions=remote_actions)
    ws.steward_config = lambda sid="default": cfg2
    ST["status_by_host"] = {h: {"ok": True, "last_ok_at": now, "sessions": v, "closed": []} for h, v in sessions_by_host.items()}
    ws._remote = _t.SimpleNamespace(status=lambda h: ST["status_by_host"].get(h),
                                    get=lambda path, host, params, timeout=None: (GET_LOG.append([host, path, dict(params)]),
                                                                                   gets_by_proj.get(params["name"], ({}, 0)))[1])
    res = ws._advance_candidates(cfg2)
    cases.append({"name": name, "now": now, "findings": json.loads(json.dumps(findings).replace(ROOT, "<ROOT>")), "sessions_by_host": sessions_by_host,
                  "gets": {k: [v[0], v[1]] for k, v in gets_by_proj.items()}, "remote_actions": remote_actions,
                  "res": json.loads(json.dumps(res).replace(ROOT, "<ROOT>")), "gets_log": [list(x) for x in GET_LOG]})


G = lambda text: ({"ok": True, "text": text}, 200)
f_local = {"f1": rec("p1", "exported", exported_to=LOCAL_TODO)}
case("local_only", T, f_local, {}, {})
case("remote_open_tracked_missing_done", T + 1,
     {"r1": rec("p3"), "r2": rec("p3"), "r3": rec("p3", "exported"), "r4": rec("p4"), "r5": rec("p3", state="new")},
     {"ulak_31": [row("p320261214")], "yuhem": [row("p420261214", cwd="/srv/p4")]},
     {"p320261214": G("# TODO\n- [ ] (review r1) a\n- [x] (review r2) b\n"), "p420261214": G("# TODO\n")})
case("remote_unreadable_gives_empty_state", T + 2, {"r1": rec("p3")}, {"ulak_31": [row("p320261214")]}, {"p320261214": ({"ok": False}, 500)})
case("remote_actions_off_no_read", T + 3, {"r1": rec("p3")}, {"ulak_31": [row("p320261214")]}, {}, remote_actions=False)
case("remote_no_folder_no_read", T + 4, {"r1": rec("p3")}, {"ulak_31": []}, {})
case("remote_sensitive_skipped_body_omitted", T + 5, {"r1": rec("p3", title="parola rotasyonu"), "r2": rec("p3", body="api_key=abc")},
     {"ulak_31": [row("p320261214")]}, {"p320261214": G("# TODO\n")})
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:22], [(r["id"], r.get("todo"), r.get("remote_state")) for r in c["res"]]) for c in cases])
