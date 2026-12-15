#!/usr/bin/env python3
"""C8d dilim 16: `fixtures/qdetail_golden.json` = Python `question_detail` (anahtar, istem, `generate_detail` önbellek/tavan/hata,
`set_question_detail`) GERÇEK dosya sonucu. Rust `tests/qdetail_parity.rs` aynı adımları koşar. Kullanım: `python3 -I parity/qdetail_golden.py`."""
import json, os, shutil, site, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import question_detail as qd  # noqa: E402
from claudeops import steward as sw  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/qdetail_golden.json")
TMP = tempfile.mkdtemp(prefix="qdetail-")
CACHE = os.path.join(TMP, "question_detail_cache.json")
Q = lambda text, options=(), project="p1": types.SimpleNamespace(text=text, options=list(options), project=project)
keys = [{"text": t, "options": o, "project": p, "key": qd._key(Q(t, o, p)),
         "prompt": qd._PROMPT.format(project=p or "degnekci", text=t, options="; ".join(o) or "(yok, serbest metin)")}
        for t, o, p in [("Devam edelim mi?", [], "p1"), ("Hangisi?", ["a", "b"], ""), ("Üçüncü ğüşiöç?", ["x"], "p2")]]
steps = []
DAY = 86400 * 19000


class Boom(Exception):
    pass


def run(name, text, options, project, out, now, cap=qd.DAILY_CAP):
    def runner(prompt):
        if out is None:
            raise Boom("x")
        return out
    calls = []
    got = qd.generate_detail(Q(text, options, project), runner=lambda p: (calls.append(p), runner(p))[1], cache_path=CACHE,
                             daily_cap=cap, now=now)
    steps.append({"name": name, "text": text, "options": options, "project": project, "out": out, "now": now, "cap": cap,
                  "result": got, "calls": len(calls), "cache": json.load(open(CACHE)) if os.path.exists(CACHE) else None})


run("fresh_strips", "S1", [], "p1", "  **Durum** x\n\n", DAY + 10)
run("cached_no_call", "S1", [], "p1", "baska", DAY + 20)
run("runner_error_cached_empty", "S2", ["a"], "p1", None, DAY + 30)
run("error_cached_again_no_call", "S2", ["a"], "p1", "gec", DAY + 40)
run("truncates", "S3", [], "", "ş" * 3500, DAY + 50)
run("cap_blocks", "S4", [], "p1", "yok", DAY + 60, cap=3)
run("next_day_resets_counter", "S4", [], "p1", "yeni gun", DAY + 86400 + 5, cap=3)
shutil.rmtree(TMP, ignore_errors=True)

# set_question_detail: dolu detay ezilmez, boş/kimlik bilgisi maskeli
qs_root = tempfile.mkdtemp(prefix="qdetail-q-")
env.isolate()
q1, _ = sw.add_question_ex("p1", "Soru bir?", source="x", paths=None)
q2, _ = sw.add_question_ex("p1", "Soru iki?", source="x", paths=None)
sets = []
for which, det in [(0, "  detay bir  "), (0, "ezmez"), (1, "   "), (1, "anahtar sk-ant-api03-ABCDEFGHIJKLMNOP1234567890 bitti"),
                   (1, "ezilmez"), (2, "yok"), (0, "")]:
    qid = [q1.id, q2.id, "q-yok"][which]
    sets.append({"which": which, "detail": det, "ok": sw.set_question_detail(qid, det, None)})
big = sw.add_question_ex("p1", "Soru uc?", source="x", paths=None)[0]
sets.append({"which": 3, "detail": "x" * 7000, "ok": sw.set_question_detail(big.id, "x" * 7000, None)})
final = {q.text: q.detail for q in sw.load_questions(None)}
shutil.rmtree(qs_root, ignore_errors=True)
json.dump({"keys": keys, "steps": steps, "sets": sets, "texts": ["Soru bir?", "Soru iki?", "Soru uc?"], "final": final},
          open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(steps))
