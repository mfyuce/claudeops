#!/usr/bin/env python3
"""C8d dilim 18: `fixtures/ticktail_golden.json` = Python `maybe_daily_summary` + `maybe_pending_digest` (günlük bakım) adımlarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/ticktail_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="ticktail-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "ideas.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out




from claudeops import periodic as per  # noqa: E402

DAILY = os.path.join(STEW, "daily")
ORPH = [None]


def _orphans():
    if ORPH[0] is None:
        raise RuntimeError("okunamadi")
    return ORPH[0]


per.orphan_summary = _orphans


def snap2():
    out = snap()
    out["log.jsonl"] = out["log.jsonl"].replace(STEW, "<STEW>")
    out["log.jsonl.1"] = open(os.path.join(STEW, "log.jsonl.1"), encoding="utf-8").read().replace(STEW, "<STEW>") if os.path.exists(os.path.join(STEW, "log.jsonl.1")) else ""
    out["daily"] = {n: open(os.path.join(DAILY, n), encoding="utf-8").read() for n in sorted(os.listdir(DAILY))} if os.path.isdir(DAILY) else {}
    return out


def at(t):
    NOW[0] = t
    return t


D = 1700006400.0 - (1700006400 % 86400) + 86400 * 3     # bir gun 00:00 UTC (TZ=UTC)
H = 3600
# gecmis kayitlar: D-3 (tick+action), D-2 (yalniz tick)
for dt, evs in [(D - 3 * 86400 + 10 * H, [("tick", dict(trigger="timer", mode="act", n=1, dry=0, error="")),
                                          ("action", dict(kind="directive", name="p1", reason="r", ok=True, detail="")),
                                          ("action", dict(kind="start", name="p2", reason="r", ok=False, detail="no tmux"))]),
                (D - 3 * 86400 + 10 * H + 120, [("tick", dict(trigger="timer", mode="act", n=0, dry=0, error=""))]),
                (D - 2 * 86400 + 11 * H, [("tick", dict(trigger="manual", mode="act", n=0, dry=0, error="boom"))]),
                (D - 1 * 86400 + 9 * H, [("tick", dict(trigger="timer", mode="act", n=0, dry=0, error="")),
                                         ("owned", dict(project="p1", name="p1x", how="adopt", prev=""))])]:
    at(dt)
    for ev, f in evs:
        sw.log_event(ev, paths=None, **f)
for dt, evs in [(D - 4 * 86400 + 5 * H, [("would:idle_big_handover", dict(name="p1", reason="r", detail="x")), ("would:wake_repeat", dict(name="p2", reason="r", detail="y"))]),
                (D - 1 * 86400 + 5 * H, [("would:keepwarm", dict(name="p1", reason="r", detail="z")), ("would:tour", dict(name="p1", reason="r", detail="3 madde"))])]:
    at(dt)
    for ev, f in evs:
        sw.log_event(ev, paths=None, **f)
at(D - 1000)
qa, _ = sw.add_question_ex("p1", "Acik soru bir?", source="x", paths=None)
qb, _ = sw.add_question_ex("p2", "Acik soru iki?", source="x", paths=None)
sw.add_idea("fikir", source="x", project="p1", paths=None) if hasattr(sw, "add_idea") else None
SEED = snap2()
SEED_N = N[0]
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci", "summary_hour": 21, "wake_gate": "dry", "keepwarm": "dry"}
cases = []


def case(name, now, lang="tr", orphans=None, log_max=None, digest=True):
    pre = {"questions.json": snap()["questions.json"]}
    hex_n = N[0]
    at(now)
    del NOTES[:]
    ORPH[0] = orphans
    if log_max is not None:
        sw.rotate_log.__defaults__ = (log_max, None)
    cfg = sw.Config(mode="act", **dict(cfgd, lang=lang))
    ret = ws.maybe_daily_summary(cfg, now)
    asked = ws.maybe_dry_ask(cfg, now)
    sent = ws.maybe_pending_digest(cfg, now) if digest else None
    sw.rotate_log.__defaults__ = (sw.LOG_MAX_BYTES, None)
    cases.append({"name": name, "now": now, "lang": lang, "orphans": orphans, "log_max": log_max, "digest": digest, "pre": pre, "hex_n": hex_n,
                  "ret": (os.path.basename(ret) if ret else None), "sent": sent, "asked": asked, "notes": list(NOTES), "files": snap2()})


case("before_hour_missed_days_only", D + 9 * H + 30 * 60, orphans={"servers": 2, "procs": 3, "hogs": 0})
case("same_slot_again_noop", D + 9 * H + 40 * 60, orphans={"servers": 2, "procs": 3})
case("evening_summary_and_second_slot", D + 21 * H + 5 * 60, orphans=None)
case("evening_again_noop", D + 21 * H + 10 * 60)
for q in sw.load_questions(None):
    sw.answer_question(q.id, "evet", None)
case("next_day_en_no_questions_slot_marked", D + 86400 + 9 * H + 5, lang="en", orphans={"servers": 0, "procs": 0})
case("keepwarm_dry_ask_after_72h", D + 3 * 86400 + 6 * H, orphans={"servers": 0, "procs": 0})
case("rotation_after_summary", D + 86400 + 22 * H, orphans={"servers": 1, "procs": 1}, log_max=500)
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cfg": cfgd, "seed": SEED, "seed_n": SEED_N, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
