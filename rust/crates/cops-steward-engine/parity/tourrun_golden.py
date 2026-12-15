#!/usr/bin/env python3
"""C8d dilim 28: `fixtures/tourrun_golden.json` = Python `run_tour(items)` ve `brain_restart_for_stuck_input` kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/tourrun_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="tour-")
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

BRAIN = {"start": {"ok": True, "started": True}, "recover": None, "session": True, "backed": True, "reason": "", "send_ok": True,
         "stop": {"ok": True}, "waiting": None}
SENT = []
CALLS = []
mk = lambda: _t.SimpleNamespace(name="degnekci", cli="claude", pid=900, sid=None, cwd="/w")
ws.brain_start = lambda cfg, **kw: (CALLS.append("brain_start"), dict(BRAIN["start"]))[1]
ws._brain_notools_recover = lambda cfg, now=None: (CALLS.append("recover"), BRAIN["recover"])[1]
ws._running = lambda name: mk() if BRAIN["session"] and name == "degnekci" else None
ws.is_tmux_backed = lambda pid: BRAIN["backed"]
ws.open_dialog_reason = lambda cli, cwd, sid, pid: BRAIN["reason"]
ws._enrich_item = lambda it, projects, world=None: dict(it, phase="planned") if it.get("kind") != "idea" else it
ws._attach_backlog = lambda it, projects: None
ws._send = lambda name, cli, text, sid="default": (SENT.append((name, text)), BRAIN["send_ok"])[1]
ws._waiting_refusal = lambda sessions, sid, kind: BRAIN["waiting"]
ws._act = lambda verb, name, **kw: (CALLS.append("stop"), dict(BRAIN["stop"]))[1]
ws.time.sleep = lambda s: CALLS.append(("sleep", s)) if False else None
import time as _tm  # noqa: E402
cfg0 = sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci")
# cevaplanmis sorular (benzer cevaplar icin)
for t, a in [("Hangi dosya silinsin mi?", "evet sil"), ("Baska bir konu tamamen", "hayir")]:
    q, _ = sw.add_question_ex("p1", t, source="x", paths=None)
    sw.answer_question(q.id, a, None)
SEED = snap()
T = 1700000000.0
ITEMS = [{"kind": "ask", "id": "q9", "name": "p1", "text": "Hangi dosya silinsin mi acaba?"},
         {"kind": "routine", "id": "q8", "name": "-", "text": "Baska bir konu simdi"},
         {"kind": "idea", "id": "i1", "name": "p1", "text": "bir fikir"},
         {"kind": "plain", "name": "p2", "reason": "uzun sessizlik"}]
LONG = [{"kind": "plain", "name": f"p{i}", "reason": "x" * 700} for i in range(12)]
WS = os.path.join(STEW, "workspace")
cases = []


def case(name, now, items, start=None, recover=None, session=True, backed=True, reason="", send_ok=True, tours_pre=()):
    NOW[0] = now
    del SENT[:]; del CALLS[:]
    BRAIN.update(start=start or {"ok": True, "started": True}, recover=recover, session=session, backed=backed, reason=reason, send_ok=send_ok)
    d = os.path.join(WS, "tours")
    for n in tours_pre:
        os.makedirs(d, exist_ok=True)
        open(os.path.join(d, n), "w").write("old")
    ret = ws.run_tour(items)
    tours = {n: open(os.path.join(d, n), encoding="utf-8").read().replace(STEW, "<STEW>") for n in sorted(os.listdir(d))} if os.path.isdir(d) else {}
    cases.append({"name": name, "now": now, "items": items, "start": BRAIN["start"], "recover": recover, "session": session, "backed": backed,
                  "reason": reason, "send_ok": send_ok, "tours_pre": list(tours_pre), "ret": ret,
                  "sent": [[n, t.replace(STEW, "<STEW>")] for n, t in SENT], "calls": list(CALLS), "tours": tours,
                  "files": {k: v.replace(STEW, "<STEW>") for k, v in snap().items()}})


case("short_tour_ok_with_similar", T, ITEMS)
case("brain_start_fails", T + 1, ITEMS, start={"ok": False, "error": "no spawn"})
case("already_running_notools_restart_failed", T + 2, ITEMS, start={"ok": True, "started": False}, recover={"ok": False, "error": "x", "notools_restart": True})
case("already_running_recover_ok_continues", T + 3, ITEMS, start={"ok": True, "started": False}, recover={"ok": True})
case("already_running_no_intervention", T + 4, ITEMS, start={"ok": True, "started": False}, recover=None)
case("brain_not_running", T + 5, ITEMS, session=False)
case("brain_not_tmux", T + 6, ITEMS, backed=False)
case("dialog_refusal", T + 7, ITEMS, reason="session:permission")
case("send_fails_no_state", T + 8, ITEMS, send_ok=False)
case("long_tour_file_and_prune", T + 9, LONG, tours_pre=[f"tour-{i:04d}.md" for i in range(1, 9)])
case("long_tour_again_prunes_more", T + 10, LONG)
# brain_restart
restarts = []
for nm, waiting, stop in [("refused", {"ok": False, "error": "waiting_for", "code": "waiting_for"}, {"ok": True}),
                          ("stop_fails", None, {"ok": False, "error": "cannot stop"}), ("ok", None, {"ok": True})]:
    del CALLS[:]
    BRAIN.update(waiting=waiting, stop=stop, start={"ok": True, "started": True})
    ws.time.sleep = lambda s: None
    r = ws.brain_restart_for_stuck_input(cfg0)
    restarts.append({"name": nm, "waiting": waiting, "stop": stop, "ret": r, "calls": [c if isinstance(c, str) else list(c) for c in CALLS]})
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases, "restarts": restarts}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:20], c["ret"].get("error") or ("ok" if c["ret"].get("ok") else c["ret"])) for c in cases])
