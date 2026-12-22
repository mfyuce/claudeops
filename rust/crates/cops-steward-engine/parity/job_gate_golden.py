#!/usr/bin/env python3
"""C8d dilim 9: `fixtures/job_gate_golden.json` = Python `web_steward._apply` ile `STEWARD-JOB` kapısı (`_job_marker_gate`) ve hızlı yol
(`_job_fast_path`) SAHTE varaka ile (`sj.load_services`/`sj.request_json`/`http_job_submit` yamalı: gerçek servise istek YOK; `_running` yok =
oturuma not gitmez). Her adımda dönüş değeri, `submit` çağrıları ve questions/log dosyaları kaydedilir. Rust `tests/job_gate_parity.rs`
`apply()` + `RealEffects` + sahte `Varaka` ile aynı adımları koşar. Kullanım: `python3 -I parity/job_gate_golden.py`."""
import json, os, shutil, site, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
os.environ["TZ"] = "UTC"      # kapanmış eski işin tarihi yerel saatle yazılır (Rust testi de UTC)
_time.tzset()
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/job_gate_golden.json")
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
ws._notify = lambda cfg, text, click="": True
ws._auto_detail = lambda q, paths=None: None
ws._running = lambda name: None
CWD = tempfile.mkdtemp(prefix="jobgate-")
FILES = {"a.txt": "x", "q/one.sql": "-- yorum\nSELECT 1;\n", "q/bad.sql": "DELETE FROM t"}
for rel, txt in FILES.items():
    os.makedirs(os.path.dirname(os.path.join(CWD, rel)), exist_ok=True)
    open(os.path.join(CWD, rel), "w").write(txt)
ws._project_cwd = lambda p: CWD
SIM = {"services": ["varaka"], "kinds": ["embed", "import_registry", "import_shamela", "sql_readonly", "other"], "submit": {}, "down": []}
SUBMITS = []
ws.sj.load_services = lambda: {n: {"name": n} for n in SIM["services"]}


def request_json(svc, method, path):
    if SIM["kinds"] is None or svc["name"] in SIM["down"]:
        raise ws.sj.ServiceError("down")
    return 200, {"kinds": [{"name": k} for k in SIM["kinds"]]}


ws.sj.request_json = request_json


def submit(data, sid="default"):
    SUBMITS.append(data)
    return SIM["submit"]


ws.http_job_submit = submit
FILEN = ["questions.json", "log.jsonl"]


def snap():
    out = {}
    for f in FILEN:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out


sw.upsert_project("p", phase="planned")
seed = snap()
SEED_N = N[0]
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}
cfg = sw.Config(mode="act", **cfgd)
cases = []


def case(name, now, body, services=("varaka",), kinds=("embed", "import_registry", "import_shamela", "sql_readonly", "other"), submit=None, down=()):
    NOW[0] = now
    SIM["services"], SIM["submit"], SIM["down"] = list(services), submit or {}, list(down)
    SIM["kinds"] = None if kinds is None else list(kinds)
    del SUBMITS[:]
    pl = {"text": sw.JOB_REQUEST_PREFIX + body, "project": "p", "routine": True}
    act = sw.Action("ask_user", "s", "STEWARD-JOB", dict(pl))
    res = ws._apply(act, cfg, sw.load_projects())
    cases.append({"name": name, "now": now, "services": list(services), "down": list(down), "kinds": None if kinds is None else list(kinds),
                  "submit_res": submit or {}, "action": {"kind": "ask_user", "name": "s", "reason": "STEWARD-JOB", "payload": pl},
                  "result": res, "submits": list(SUBMITS), "files": snap()})


OK = {"ok": True, "id": 42, "state": "queued"}
case("no_service", 1700000100.0, "embed {} a.txt", services=())
case("status_note", 1700000110.0, "Tamamlandı bitti", services=("varaka",))
case("unknown_kind", 1700000120.0, "embd {} a.txt")
case("fast_embed", 1700000130.0, 'embed {"model": "x"} a.txt notum', submit=OK)
case("fast_failed", 1700000140.0, "import_registry {} a.txt", submit={"ok": False, "error": "nope " * 80})
case("fast_sql_file", 1700000150.0, "sql_readonly q/one.sql sonuç", submit={"ok": True, "id": "j-7", "state": "awaiting_approval"})
case("fast_sql_inline", 1700000160.0, "sql_readonly SELECT 2;", submit=OK)
case("sql_file_not_select", 1700000170.0, "sql_readonly q/bad.sql", submit=OK)
case("sql_file_missing", 1700000180.0, "sql_readonly q/yok.sql", submit=OK)
case("not_auto_kind", 1700000190.0, "other {} a.txt", submit=OK)
case("kinds_cached", 1700000200.0, "embed {} a.txt yine", kinds=None, submit=OK)       # önbellek taze: yeni katalog görülmez
case("kinds_unreachable", 1700001000.0, "embed {} a.txt bir daha", kinds=None, submit=OK)  # TTL doldu: ulaşılamadı
case("kinds_back", 1700002000.0, "embed {} a.txt son", kinds=["embed"], submit=OK)
# P3-15: bir servisin kataloğu okunamadıysa onun olabilecek tür "geçersiz" sayılmaz, hızlı yol da beyne bırakır
case("partial_unknown_kind_passes", 1700003000.0, "render {} a.txt", services=("varaka", "exa"), kinds=["embed"], down=["exa"])
case("partial_fast_kind_waits_for_brain", 1700004000.0, "embed {} a.txt kismi", services=("varaka", "exa"), kinds=["embed"], down=["exa"], submit=OK)
case("both_read_unknown_kind_rejected", 1700005000.0, "render {} a.txt yine", services=("varaka", "exa"), kinds=["embed"])
# P5-01: kapanmış eski kayıt döndü: "gönderildi, iletilecek" DENMEZ; açık/iletilecek kayıtta eski metin
OLD = {"ok": True, "id": 42, "deduplicated": True, "job": {"id": 42, "created_at": 1699999999.5}}
case("repeat_delivered", 1700006000.0, "sql_readonly SELECT 3;", submit=dict(OLD, state="done", will_deliver=False))
case("repeat_cancelled_no_date", 1700007000.0, "sql_readonly SELECT 4;", submit={"ok": True, "id": 43, "state": "cancelled", "deduplicated": True,
                                                                                  "will_deliver": False, "job": {}})
case("repeat_still_open", 1700008000.0, "sql_readonly SELECT 5;", submit=dict(OLD, state="running", will_deliver=True))
shutil.rmtree(CWD, ignore_errors=True)
json.dump({"cfg": cfgd, "seed": seed, "seed_n": SEED_N, "files": FILES, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
