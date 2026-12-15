#!/usr/bin/env python3
"""C8d dilim 6: `fixtures/real_apply_golden.json` = Python `web_steward._apply` GERÇEK depo yazımlarıyla (yalnız bildirim, `_auto_detail` ve
saat/rastgelelik sabit): dönüş değeri, ntfy metinleri ve her adımdan sonra 5 dosyanın metni. Rust `tests/realfx_parity.rs` aynı eylemleri
`apply()` + `RealEffects` ile koşar; hepsi BİREBİR eşit olmalı. Kullanım: `python3 -I parity/real_apply_golden.py`."""
import json, os, site, sys, types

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
from claudeops import steward_lessons as sl  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/real_apply_golden.json")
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


sw.time = sl.time = ws.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)
notes = []
ws._notify = lambda cfg, text, click="": (notes.append(text), True)[1]
ws._auto_detail = lambda q, paths=None: None
FILES = ["questions.json", "ideas.json", "projects.json", "state.json", "log.jsonl"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out


# tohum
sw.upsert_project("p", phase="planned")
r1, _ = sw.add_question_ex("p", "rutin sorusu", source="s", routine=True)
q1, _ = sw.add_question_ex("p", "açık soru", source="s")
q2, _ = sw.add_question_ex("p", "cevaplanacak", source="s")
q4, _ = sw.add_question_ex("p", "iletilecek", source="s")
sw.answer_question(q4.id, "tamam", by="owner_phone")
sw.mark_delivered(q4.id)
sl.mark_sent(["0123456789ab"])
seed = snap()
seed_n = N[0]
ids = {"r1": r1.id, "q1": q1.id, "q2": q2.id, "q4": q4.id}
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}
cfg = sw.Config(**cfgd)
cases = []


def case(name, now, _k, aname, reason="", **payload):
    kind = _k
    NOW[0] = now
    del notes[:]
    pl = {k: (ids[v[1:]] if isinstance(v, str) and v.startswith("@") else v) for k, v in payload.items()}
    act = sw.Action(kind, aname, reason, dict(pl))
    res = ws._apply(act, cfg, sw.load_projects())
    cases.append({"name": name, "now": now, "action": {"kind": kind, "name": aname, "reason": reason, "payload": pl}, "result": res,
                  "notes": list(notes), "files": snap()})


case("idea", 1700000100.0, "idea", "s", text="yeni fikir")
case("set_phase", 1700000110.0, "set_phase", "p", phase="paused")
case("auto_answer", 1700000120.0, "auto_answer", "p", question_id="@q2", answer="evet")
case("auto_answer gone", 1700000125.0, "auto_answer", "p", question_id="yok", answer="evet")
case("ask_user new", 1700000130.0, "ask_user", "s", text="ne yapalım?", project="p")
case("ask_user same", 1700000140.0, "ask_user", "s", text="ne yapalım?", project="p")
case("ask_user routine", 1700000150.0, "ask_user", "s", text="işleyiş sorusu", project="p", routine=True)
case("escalate_routine", 1700000160.0, "escalate_routine", "p", question_id="@r1")
case("escalate_routine missing", 1700000165.0, "escalate_routine", "p", question_id="@r1")
case("close_negative held", 1700000170.0, "close_negative_answer", "p", question_id="@q1", held="uzun yönerge bekle")
case("close_stale delivered", 1700000180.0, "close_stale_answer", "p", question_id="@q4", reason="")
case("close_stale missing why", 1700000190.0, "close_stale_answer", "p", question_id="yok", reason="bayat")
case("lesson_ack ok", 1700000200.0, "lesson_ack", "s", text="[0123456789ab] fixed düzeltildi")
case("lesson_ack unknown", 1700000210.0, "lesson_ack", "s", text="[ffffffffffff] fixed x")
case("lesson_ack bad", 1700000220.0, "lesson_ack", "s", text="zzz")
case("handover_deferred", 1700000230.0, "handover_deferred", "s", "busy", handover_reason="subagent")
case("wait_notice", 1700000240.0, "wait_notice", "s", "izin kutusu", minutes=42)
case("api_outage", 1700000250.0, "api_outage", "s", names=["a", "b"])
case("loop_break", 1700000260.0, "loop_break", "s", kind="keepwarm", n=3, pause_h=2, last_reason="r")
json.dump({"cfg": cfgd, "seed": seed, "seed_n": seed_n, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
