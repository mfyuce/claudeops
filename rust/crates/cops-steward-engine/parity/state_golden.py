#!/usr/bin/env python3
"""C8d dilim 5: `fixtures/state_golden.json` = Python `state.json`/`projects.json` yazımlarının GERÇEK dosya sonucu: tour_fail,
`steward_lessons.mark_sent/mark_failed/mark_done`, `upsert_project(phase=)` (+ `_drop_no_work_record`), `_no_work_reopen` durum bloğu
(web_steward.py ~4590, burada AYNEN kopya: fonksiyonun kendisi oturuma yazı gönderir). Rust `tests/state_parity.rs` `StoreWriter` ile
aynı adımları koşar, her adımdan sonra iki dosyanın metni BİREBİR eşit olmalı. Kullanım: `python3 -I parity/state_golden.py`."""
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

OUT = os.path.join(HERE, "../fixtures/state_golden.json")
STEW = sw.STEWARD_DIR
NOW = [1700000000.0]


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = Clock()
sl.time = Clock()


def read(name):
    try:
        return open(os.path.join(STEW, name), encoding="utf-8").read()
    except OSError:
        return ""


def read_labels():
    from claudeops import paths as _paths
    try:
        return open(os.path.join(_paths.CLAUDEOPS_DIR, "labels.json"), encoding="utf-8").read()
    except OSError:
        return ""


# başka kimlik "z" projesine sahip
os.makedirs(os.path.join(STEW, "stewards", "iso"), exist_ok=True)
iso = {"z": {"name": "z", "phase": "planned"}}
json.dump(iso, open(os.path.join(STEW, "stewards", "iso", "projects.json"), "w"))

ops = []


def step(op, now, **a):
    NOW[0] = now
    err = False
    ret = None
    try:
        if op == "set_phase":
            sw.upsert_project(a["project"], phase=a["phase"])
        elif op == "reopen":
            p = a["project"]
            with sw.steward_lock(None):        # `_no_work_reopen` durum bloğu
                st = sw.load_state(None)
                npz = dict(st.get("no_work_paused") or {})
                npz.pop(p, None)
                if npz:
                    st["no_work_paused"] = npz
                else:
                    st.pop("no_work_paused", None)
                fs = dict(st.get("fresh_start") or {})
                fs[p] = sw.time.time()
                st["fresh_start"] = fs
                sw.save_state(st, None)
            sw.upsert_project(p, phase="planned")
        elif op == "seed_state":
            sw.save_state(a["state"], None)
        elif op == "tour_fail":
            with sw.steward_lock(None):
                st = sw.load_state(None)
                st["tour_fail"] = a["n"]
                sw.save_state(st, None)
        elif op == "sent":
            sl.mark_sent(a["hashes"])
        elif op == "failed":
            sl.mark_failed(a["hashes"])
        elif op == "seed_jobs":
            from claudeops import steward_jobs as sj
            sj._save_jobs(a["jobs"])
        elif op == "seed_labels":
            from claudeops import paths as _paths
            open(os.path.join(_paths.CLAUDEOPS_DIR, "labels.json"), "w", encoding="utf-8").write(a["text"])
        elif op == "job_delivered":
            from claudeops import steward_jobs as sj
            ret = sj.mark_delivered(a["id"], a["service"], a["stage"], now)
        elif op == "advance_sent":
            from claudeops import steward_advance as sa
            sa.mark_sent(a["fids"], now)
        elif op == "attempt":
            from claudeops import steward_jobs as sj
            ret = sj.mark_attempt(a["id"], a["service"])
        elif op == "done":
            ret = sl.mark_done(a["id"], a["status"], a["note"], a["session"], now)
        else:
            raise SystemExit(op)
    except Exception as e:
        err = True
        ret = type(e).__name__
    ops.append({"op": op, "now": now, "args": a, "err": err, "ret": ret, "state": read("state.json"), "projects": read("projects.json"), "jobs": read("jobs.json"), "labels": read_labels(), "log": read("log.jsonl")})


step("set_phase", 1700000000.0, project="p", phase="planned")                  # yeni proje
step("set_phase", 1700000010.0, project="p", phase="paused")
step("seed_state", 1700000015.0, state={"no_work_paused": {"p": {"at": 1.0, "sha": "x"}, "q": {"at": 2.0, "sha": "y"}}, "tour_fail": 0})
step("set_phase", 1700000020.0, project="p", phase="bogus")                    # geçersiz faz: yok sayılır, kayıt yine düşer
step("reopen", 1700000030.0, project="p")
step("set_phase", 1700000040.0, project="z", phase="paused")                   # başka kimlikte: OwnedElsewhere
step("set_phase", 1700000050.0, project="Bad Name", phase="paused")           # geçersiz ad
step("tour_fail", 1700000060.0, n=2)
step("tour_fail", 1700000070.0, n=0)
step("sent", 1700000080.0, hashes=["h1", "h2"])
step("sent", 1700000090.0, hashes=["h2", "h3"])
step("failed", 1700000100.0, hashes=["h3", "h9"])
step("sent", 1700000105.0, hashes=["h9"])                                      # başarısızlık sayacı temizlenir
step("done", 1700000110.0, id="h1", status="ok", note="n", session="s")
step("done", 1700000120.0, id="yok", status="ok", note="n", session="s")
step("done", 1700000130.0, id="h1", status="x", note="n2", session="s")        # ikinci onay: yazılmaz
step("seed_jobs", 1700000140.0, jobs=[{"id": 7, "service": "varaka", "state": "done"}, {"id": "8", "service": "varaka", "attempts": 2}])
step("attempt", 1700000150.0, id=7, service="varaka")
step("attempt", 1700000160.0, id="8", service="varaka")
step("attempt", 1700000170.0, id=8, service="x")                              # servis uymuyor: 0
step("attempt", 1700000180.0, id=99, service="varaka")
step("seed_labels", 1700000200.0, text=json.dumps({"version": 1, "defs": {}, "assign": {"p": ["stuck", "x", "waiting-owner"], "q": ["stuck"], "r": ["periodic"]}}, indent=2))
step("set_phase", 1700000210.0, project="p", phase="paused")                    # planned -> paused: etiket kalmaz
step("set_phase", 1700000220.0, project="p", phase="planned")                   # paused -> planned: stuck+waiting-owner kalkar, x kalır
step("set_phase", 1700000230.0, project="q", phase="done")
step("set_phase", 1700000240.0, project="q", phase="planning")                  # q'nun tek etiketi: anahtar silinir
step("set_phase", 1700000250.0, project="r", phase="paused")
step("set_phase", 1700000260.0, project="r", phase="planned")                   # periodic kalır, dosyaya/loga dokunulmaz
step("seed_jobs", 1700000300.0, jobs=[{"id": 7, "service": "varaka", "state": "done", "attempts": 2}, {"id": "8", "service": "varaka", "notified": ["z_old", "awaiting_approval"], "attempts": 1}, {"id": 9, "service": "varaka"}])
step("job_delivered", 1700000310.0, id=7, service="varaka", stage="result")
step("job_delivered", 1700000320.0, id="8", service="varaka", stage="approval")
step("job_delivered", 1700000325.0, id=9, service="varaka", stage="approval")
step("job_delivered", 1700000330.0, id=99, service="varaka", stage="result")
step("job_delivered", 1700000340.0, id=9, service="x", stage="result")
step("advance_sent", 1700000400.0, fids=["f1", "f2"])
step("advance_sent", 1700000410.0, fids=["f1"])
step("advance_sent", 1700000420.0, fids=["g%04d" % i for i in range(1000)])      # 1002 > 1000: en eski 2 (f2 ve g0000'dan eskiler) atılır
step("advance_sent", 1700000430.0, fids=["f2"])
json.dump({"iso": iso, "ops": ops}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(ops))
