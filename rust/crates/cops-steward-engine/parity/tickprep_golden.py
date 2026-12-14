#!/usr/bin/env python3
"""C8d dilim 12: `fixtures/tickprep_golden.json` = Python `_tick_once_inner` ÖN adımlarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/tickprep_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="tickprep-")
CWDS = {}
for p in ("p1", "p2", "p3", "p4", "p5", "p6"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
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


def tbd(*items):
    return "# TOBEDECIDED\n\n" + "\n".join(items) + "\n"


def item(n, extra=""):
    return f"## #{n} Soru {n}?\nÖneri: evet {extra}\n"


def sv(name, running=True, **kw):
    return sw.SessionView(name=name, running=running, **kw)


SEED = snap()
SEED_N = N[0]
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}
cases = []


def case(name, now, views, docs=None, pending=None, lang="tr", owned=None, answer=None):
    NOW[0] = now
    del NOTES[:]
    for p, text in (docs or {}).items():
        with open(os.path.join(CWDS[p], "TOBEDECIDED.md"), "w", encoding="utf-8") as f:
            f.write(text)
    if pending is not None:
        st = sw.load_state(None)
        st["outcome_pending"] = pending
        sw.save_state(st, None)
    if owned is not None:
        st = sw.load_state(None)
        st["owned"] = dict(st.get("owned") or {}, **owned)
        sw.save_state(st, None)
    pre = {}
    if answer is not None:
        qs = [q for q in sw.load_questions(None) if q.project == answer[0] and q.status == "open"]
        sw.answer_question(qs[0].id, answer[1], None)
        pre["questions.json"] = snap()["questions.json"]
    if owned is not None or pending is not None:
        pre["state.json"] = snap()["state.json"]
    state_pre = snap()["state.json"] if pending is not None else None
    cfg = sw.Config(mode="act", **dict(cfgd, lang=lang))
    projects = sw.load_projects(None)
    world = ws._world("default", cfg, None, ws._ownership_index())
    world = ws._maintain_owned(views, projects, world, None, "default", now)
    world = ws._maintain_manual_hold(views, projects, world, None, "default", now, cfg)
    ws._sync_tbd_questions(projects, None)
    ws._check_outcomes(cfg, views, None, now)
    cases.append({"name": name, "now": now, "lang": lang, "docs": docs or {}, "state_pre": state_pre, "pre": pre,
                  "views": [dataclasses.asdict(v) for v in views], "notes": list(NOTES), "files": snap()})


case("owned_adopt_and_questions", 1700000100.0,
     [sv("p1", started_at=1699999000.0), sv("p2", started_at=1.0), sv("p2b", blueprint="p2", started_at=2.0)],
     docs={"p1": tbd(item(1), item(2), "## #3 Eksik\nöneri yok\n"), "p2": tbd(item(9))})
case("owned_again_noop_questions_close", 1700000200.0, [sv("p1", started_at=1699999000.0)],
     docs={"p1": tbd(item(2), item(5)), "p2": tbd(item(9, "~~kapandı~~"))})
case("shared_file_dedup", 1700000300.0, [sv("p1"), sv("p4", running=False)],
     docs={"p3": tbd(item(7)), "p4": tbd(item(7))})
case("outcome_changed", 1700000400.0, [sv("p1", started_at=1700000390.0)],
     pending={"start|p1|1700000380": {"kind": "start", "name": "p1", "project": "p1", "at": 1700000380.0, "sigs": {}}})
case("outcome_none_notifies_tr", 1700001400.0, [],
     pending={"start|p3|1700000100": {"kind": "start", "name": "p3", "project": "p3", "at": 1700000100.0, "sigs": {}},
              "directive|p1|1700001390": {"kind": "directive", "name": "p1", "at": 1700001390.0, "sigs": {"p1": "x"}}})
case("outcome_none_notifies_en", 1700002900.0, [],
     pending={"respawn|p4|1700001000": {"kind": "respawn", "name": "p4", "project": "p4", "at": 1700001000.0, "sigs": {}}}, lang="en")
H = sw.MANUAL_HOLD_ASK_SECONDS
T = 1700010000.0
mv = lambda n, bp: sv(n, blueprint=bp, started_at=T - 100)
case("hold_clock_start", T, [mv("p5x", "p5"), mv("p6x", "p6")], owned={"p5": "p5", "p6": "p6"})
case("hold_before_6h_noop", T + H - 1, [mv("p5x", "p5"), mv("p6x", "p6")])
case("hold_asks_after_6h", T + H, [mv("p5x", "p5"), mv("p6x", "p6")])
case("hold_asks_once", T + H + 600, [mv("p5x", "p5"), mv("p6x", "p6")])
case("hold_answer_adopt_p5", T + H + 700, [mv("p5x", "p5"), mv("p6x", "p6")], answer=("p5", "evet"))
case("hold_answer_refuse_p6", T + H + 800, [mv("p5x", "p5"), mv("p6x", "p6")], answer=("p6", "hayır"))
case("hold_en_registered_runs_clears", T + H + 900, [sv("p6", started_at=1.0), mv("p6x", "p6")], lang="en")
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cfg": cfgd, "seed": SEED, "seed_n": SEED_N, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
