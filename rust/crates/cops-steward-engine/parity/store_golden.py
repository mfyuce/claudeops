#!/usr/bin/env python3
"""C8d dilim 4: `fixtures/store_golden.json` = Python `steward.py` depo yazımlarının (add_question_ex/answer_question/escalate_routine/
mark_delivered/mark_undeliverable/add_idea) GERÇEK dosya sonucu (yalıtılmış durum dizini, TZ=UTC, saat ve rastgelelik sabit).
Rust `tests/storewrite_parity.rs` aynı işlemleri `StoreWriter` ile koşar; her adımdan sonra questions.json/ideas.json metni BİREBİR eşit olmalı.
Kullanım: `python3 -I parity/store_golden.py`."""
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

OUT = os.path.join(HERE, "../fixtures/store_golden.json")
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


sw.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)


def read(name):
    try:
        return open(os.path.join(STEW, name), encoding="utf-8").read()
    except OSError:
        return ""


# öteki kimlik: ilk üretilecek anahtar (sayaç 2 -> "0000000000000002") orada ZATEN var: ikinci anahtar (3) çekilmeli
os.makedirs(os.path.join(STEW, "stewards", "iso"), exist_ok=True)
iso = [{"id": "qiso", "project": "x", "text": "iso", "key": "0000000000000002", "created_at": 1.0}]
with open(os.path.join(STEW, "stewards", "iso", "questions.json"), "w") as f:
    json.dump(iso, f, ensure_ascii=False)

ops = []
ids = {}


def step(op, now, **args):
    NOW[0] = now
    a = dict(args)
    for k, v in list(a.items()):
        if isinstance(v, str) and v.startswith("@"):
            a[k] = ids[v[1:]]
    lab = a.pop("as", None)
    if op == "add_q":
        q, kind = sw.add_question_ex(a["project"], a["text"], source=a.get("source", ""), options=a.get("options"),
                                     routine=a.get("routine", False), detail=a.get("detail", ""))
        ret = {"kind": kind, "id": q.id}
        if lab:
            ids[lab] = q.id
    elif op == "answer":
        q = sw.answer_question(a["id"], a["answer"], by=a.get("by", ""), only_open=a.get("only_open", False), prefix=a.get("prefix", ""))
        ret = {"id": q.id if q else None}
    elif op == "escalate":
        q = sw.escalate_routine(a["id"])
        ret = {"id": q.id if q else None}
    elif op == "delivered":
        sw.mark_delivered(a["id"])
        ret = {}
    elif op == "undeliverable":
        sw.mark_undeliverable(a["id"], a["reason"])
        ret = {}
    elif op == "idea":
        i = sw.add_idea(a["text"], a.get("source", ""), project=a.get("project", ""))
        ret = {"id": i.id}
    else:
        raise SystemExit(op)
    ops.append({"op": op, "now": now, "args": a, "ret": ret, "questions": read("questions.json"), "ideas": read("ideas.json")})


step("add_q", 1700000000.0, project="p", text="Hangi sürüm? A mı B mi", source="s1", options=["A", "B"], detail="ayrıntı", **{"as": "q1"})
step("add_q", 1700000010.0, project="p", text="Hangi sürüm? A mı B mi", source="s1")                        # same
step("add_q", 1700000020.0, project="p", text="parola: gizli123 ile bağlan", source="s2", **{"as": "q2"})  # maskeleme
step("add_q", 1700000030.0, project="r", text="rutin soru", routine=True, **{"as": "q3"})
step("add_q", 1700000040.0, project="r", text="rutin soru", routine=False)                                # promoted
step("answer", 1700000100.0, id="@q1", answer="A", by="cops")
step("add_q", 1700000110.0, project="p", text="Hangi sürüm? A mı B mi", source="s1")                      # reasked
step("answer", 1700000120.0, id="@q2", answer="bekle", by="owner_phone")                                   # ertele
step("answer", 1700000130.0, id="yok", answer="x")                                                         # eksik
step("answer", 1700000140.0, id="@q3", answer="tamam", by="brain", only_open=True, prefix="[ön] ")
step("escalate", 1700000150.0, id="@q3")
step("delivered", 1700000160.0, id="@q1")
step("undeliverable", 1700000170.0, id="@q2", reason="kapalı")
step("idea", 1700000180.0, text="  yeni fikir  ", source="api", project="p")
step("idea", 1700000190.0, text="ikinci")

json.dump({"iso": iso, "ops": ops}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(ops))
