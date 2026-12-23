#!/usr/bin/env python3
"""C8d dilim 27: `fixtures/remotesess_golden.json` = Python `_remote_nudge` / `_remote_session` / `_remote_post` kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/remotesess_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="remsess-")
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





import types as _t  # noqa: E402
from claudeops import hosts as hosts_mod  # noqa: E402

KNOWN = {"ulak_31", "yuhem"}
hosts_mod.get_host = lambda h: {"name": h} if h in KNOWN else None
ws.hosts_mod.get_host = hosts_mod.get_host
ROWS = {}
POSTS = []
SCRIPT = {}
ws._remote_rows = lambda host, rt=None: ROWS.get(host)
ws._remote = _t.SimpleNamespace(post=lambda path, host, body, timeout=None: (POSTS.append((host, path, body, timeout)), SCRIPT["r"])[1],
                                status=lambda h: None)
sw.upsert_project("p1", phase="planned")
sw.upsert_project("p3", phase="planned", host="ulak_31")
SEED = snap()
T = 1700000000.0
cases = []
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}


def row(name, **kw):
    return dict({"name": name, "running": True, "tmux": True, "cli": "claude"}, **kw)


def case(name, now, tname, rows, post=({"ok": True}, 200), payload=None, owned=None, blocked=False, host="ulak_31", reason="r"):
    NOW[0] = now
    del POSTS[:]
    ROWS.clear()
    if rows is not None:
        ROWS[host] = rows
    SCRIPT["r"] = post
    st = sw.load_state(None)
    st["owned"] = owned or {}
    sw.save_state(st, None)
    cfg = sw.Config(mode="act", **cfgd)
    world = ws._world("default", cfg)
    rt = ws._RemoteTick(now=now)
    if blocked:
        rt.failed.add(host)
    action = sw.Action("nudge", tname, reason, dict(payload or {"n": 1}))
    res = ws._remote_nudge(tname, host, action, cfg, None, world, rt)
    cases.append({"name": name, "now": now, "tname": tname, "rows": rows, "post": [post[0], post[1]], "payload": action.payload,
                  "owned": owned or {}, "blocked": blocked, "host": host, "reason": reason, "res": res,
                  "posts": [list(p) for p in POSTS], "pre_state": snap()["state.json"], "log": snap()["log.jsonl"]})


case("stale_host", T, "p3", None)
case("single_session_ok", T + 1, "p3", [row("p320261214")])
case("full_name_ok_custom_text", T + 2, "p320261214", [row("p320261214")], payload={"n": 2, "text": "lutfen devam"})
case("confirm_event", T + 3, "p3", [row("p320261214")], payload={"n": 1, "confirm": True})
case("old_name_other_session", T + 4, "p320261201", [row("p320261214")])
case("two_sessions_ambiguous_logged", T + 5, "p3", [row("p320261214"), row("p320261215")])
case("two_sessions_ambiguous_dedup", T + 6, "p3", [row("p320261214"), row("p320261215")])
case("not_running", T + 7, "p3", [row("p320261214", running=False)])
case("no_rows_no_session", T + 8, "p3", [])
case("not_tmux", T + 9, "p3", [row("p320261214", tmux=False)])
case("manual_owner_session", T + 10, "p3", [row("p320261299")], owned={"p3": "p3reg"})
case("unknown_name_exact_row", T + 11, "degnekci", [row("degnekci")])
case("unknown_name_two_same_rows", T + 12, "degnekci", [row("degnekci"), row("degnekci")])
case("post_transport_error", T + 20, "p3", [row("p320261214")], post=({"ok": False, "error": "ulak_31 unreachable: boom"}, 0))
case("post_gateway_502", T + 21, "p3", [row("p320261214")], post=({"ok": True}, 502))
case("post_404", T + 22, "p3", [row("p320261214")], post=({"ok": True}, 404))
case("post_app_error", T + 23, "p3", [row("p320261214")], post=({"ok": False, "error": "boom", "code": "x"}, 200))
case("post_app_error_no_text", T + 24, "p3", [row("p320261214")], post=({"ok": False}, 200))
case("post_bad_response", T + 25, "p3", [row("p320261214")], post=("junk", 200))
case("blocked_by_circuit_breaker", T + 26, "p3", [row("p320261214")], blocked=True)
case("registered_other_name", T + 30, "p3", [row("eski-ad20261118")], owned={"p3": "eski-ad20261118"})
case("registered_other_name_full", T + 31, "eski-ad20261118", [row("eski-ad20261118")], owned={"p3": "eski-ad20261118"})
case("unregistered_other_name", T + 32, "p3", [row("eski-ad20261118")])
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:18], (c["res"] or {}).get("code") or (c["res"] or {}).get("error") or "ok") for c in cases])
