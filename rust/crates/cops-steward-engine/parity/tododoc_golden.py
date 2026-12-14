#!/usr/bin/env python3
"""C8d dilim 33: `fixtures/tododoc_golden.json` = Python `_todo_record_directive` (yerel + uzak `_remote_edit_doc`) kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/tododoc_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="tododoc-")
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
SEED = snap()
T = 1700000000.0
cases = []


def row(name, cwd="/srv/p3", running=True, **kw):
    return dict({"name": name, "running": running, "cwd": cwd, "tmux": True, "cli": "claude"}, **kw)


def case(name, now, pname, text, did="abcdef012345", actor="", reason="", todo=None, project=True, status="fresh", gets=(), post=None,
         remote_actions=True, sessions=None, closed=None, data_extra=None):
    NOW[0] = now
    del GET_LOG[:]; del POST_LOG[:]
    GETS[:] = [tuple(g) for g in gets]
    POST[0] = post or {"ok": True}
    CFG["remote_actions"] = remote_actions
    ST["status"] = ({"ok": True, "last_ok_at": now if status == "fresh" else now - 600, "sessions": sessions or [], "closed": closed or []}
                    if status != "none" else None)
    if todo is not None:
        open(os.path.join(LDIR, "TODO.md"), "w", encoding="utf-8").write(todo)
    elif os.path.exists(os.path.join(LDIR, "TODO.md")) and pname == "NOFILE":
        os.remove(os.path.join(LDIR, "TODO.md"))
    cwd_set = bool(CWDS.get("p1"))
    file_before = os.path.exists(os.path.join(LDIR, "TODO.md"))
    projs = sw.load_projects(None)
    p = projs.get(pname) if project else None
    data = {"actor": actor, "reason": reason}
    res = ws._todo_record_directive(p, pname, text, did, data, "default")
    body = open(os.path.join(LDIR, "TODO.md"), encoding="utf-8").read() if os.path.exists(os.path.join(LDIR, "TODO.md")) else None
    cases.append({"name": name, "now": now, "pname": pname, "text": text, "did": did, "actor": actor, "reason": reason, "todo": todo,
                  "project": project, "cwd_set": cwd_set, "file_before": file_before, "status": status, "gets": [list(g) for g in gets], "post": post or {"ok": True},
                  "remote_actions": remote_actions, "sessions": sessions or [], "closed": closed or [], "res": res,
                  "todo_after": body, "gets_log": [list(x) for x in GET_LOG], "posts_log": [list(x) for x in POST_LOG]})


G = lambda text, ok=True, **kw: (dict({"ok": ok, "text": text}, **kw), 200)
NF = ({"ok": False, "code": "files_not_found"}, 404)
case("local_added", T, "p1", "ilk is: lutfen sunu yap\nikinci satir", todo="# TODO\n- [ ] eski\n")
case("local_duplicate_same_did", T + 1, "p1", "ilk is: lutfen sunu yap\nikinci satir")
case("local_duplicate_open_same_summary", T + 2, "p1", "ilk is: lutfen sunu yap ikinci satir", did="111111111111")
case("skip_system_reason", T + 3, "p1", "x y z w", reason="restart abc")
case("skip_empty_text", T + 4, "p1", "   ")
case("skip_no_project", T + 5, "p1", "bir sey yap lutfen simdi", project=False)
case("skip_brain_nudge", T + 6, "p1", "devam: biraz daha", actor="brain")
case("skip_brain_short_no_action", T + 7, "p1", "tamam ok", actor="brain")
case("brain_real_action_added", T + 8, "p1", "dosyalari tek tek tara ve raporla lutfen", did="222222222222", actor="brain")
case("long_text_truncated", T + 9, "p1", "uzun " * 200, did="333333333333")
case("no_trailing_newline", T + 10, "p1", "yeni is bir iki uc dort", did="444444444444", todo="# TODO\n- [ ] eski")
CWDS.pop("p1")
case("skip_no_todo_cwd", T + 11, "p1", "bir sey yap lutfen simdi")
CWDS["p1"] = LDIR
os.remove(os.path.join(LDIR, "TODO.md"))
case("skip_no_todo_file", T + 12, "p1", "bir sey yap lutfen simdi")
S3 = [row("p320261214")]
case("remote_written", T + 20, "p3", "uzakta is yap lutfen simdi", did="555555555555", sessions=S3, gets=[G("# TODO\n"), G("# TODO\n")])
case("remote_already_by_did", T + 21, "p3", "uzakta is yap lutfen simdi", did="555555555555", sessions=S3,
     gets=[G("# TODO\n- [ ] (2023-11-14, direktif 555555555555) uzakta is yap lutfen simdi\n")])
case("remote_denied_actions_off", T + 22, "p3", "uzakta is yap lutfen simdi", sessions=S3, remote_actions=False)
case("remote_denied_stale_host", T + 23, "p3", "uzakta is yap lutfen simdi", sessions=S3, status="stale")
case("remote_no_folder", T + 24, "p3", "uzakta is yap lutfen simdi", sessions=[])
case("remote_unreadable", T + 25, "p3", "uzakta is yap lutfen simdi", sessions=S3, gets=[({"ok": False, "code": "boom"}, 500)] * 2)
case("remote_creatable_missing_file", T + 26, "p3", "uzakta is yap lutfen simdi", did="666666666666", sessions=S3,
     gets=[NF, NF, NF])
case("remote_conflict_second_read_differs", T + 27, "p3", "uzakta is yap lutfen simdi", did="777777777777", sessions=S3,
     gets=[G("# TODO\n"), G("# TODO\nbaska degisiklik\n")])
case("remote_write_fails", T + 28, "p3", "uzakta is yap lutfen simdi", did="888888888888", sessions=S3,
     gets=[G("# TODO\n"), G("# TODO\n")], post={"ok": False, "error": "kapali"})
case("remote_ambiguous_two_running", T + 29, "p3", "uzakta is yap lutfen simdi", sessions=[row("p320261214"), row("p320261215", cwd="/srv/p3b")],
     gets=[G("# TODO\n")])
case("remote_closed_row_resolves_folder", T + 30, "p3", "uzakta is yap lutfen simdi", did="999999999999", sessions=[],
     closed=[row("p320261201", running=False)], gets=[G("# TODO\n"), G("# TODO\n")])
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:24], c["res"]) for c in cases])
