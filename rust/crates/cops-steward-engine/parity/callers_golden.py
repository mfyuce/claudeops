#!/usr/bin/env python3
"""C8 B5: `fixtures/callers_golden.json` = Python'un GERÇEK çağıran girdileri (`src/callers.rs` eşleri):
  * `cwd`   : `web_steward._cwd_resolver()` (gerçek `web._fleet_status` + gerçek `_ownership_index` + gerçek instances) ve
              `web_steward._project_cwd` (canlı tarama = boş), her dünya ayrı süreçte (önbellek sızmaz);
  * `mode`  : `settings.steward_config(sid).mode == "observe"` (gerçek `settings.json`, PANIC dosyası dahil);
  * `tz`    : `time.strftime("%Y-%m-%d", time.localtime(now))` (= parametresiz `time.strftime("%Y-%m-%d")`in `now` ile hesabı) çeşitli
              `TZ` altında, DST/yerel gece yarısı sınırları taranarak bulunur (saniye hassasiyetinde);
  * `qa`    : `qa_log.append_qa(now=None)` (saat sabitlenmiş: `qa_log.time`) ve `now` verilmiş kolları.
Oracle: `ORACLE_PY` ile gösterilen `py/` (main'in `py/`sini çıkarmak için:
  mkdir -p $SCR/oracle && git archive main py | tar -x -C $SCR/oracle   ->   ORACLE_PY=$SCR/oracle/py).
Kullanım: `ORACLE_PY=... PYTHONHASHSEED=0 python3 -I parity/callers_golden.py` (ağ yok; durum dizini `env.isolate` ile geçici)."""
import json, os, site, subprocess, sys, tempfile, shutil, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
OUT = os.path.join(HERE, "../fixtures/callers_golden.json")

# ---- dünya verisi (projdir testiyle aynı kökler; çözücüye özgü eklemelerle) -------------------------------------------------------
SETTINGS = {"stewards": {"iso": {}}}
ROSTER = ("name\tcwd\tmodel\tcli\nrem\t/r/rem/\tm\tagy\nloc\t/l//loc\tm\nfleetp\t/f/p\tm\tagy\nfleetempty\t\tm\tcodex\n"
          "fleetbad\t/fb\tm\tbogus\nortak\t/o\tm\nclosedp\t/c\tm\tshell\n#retiredp\t/rt\tm\tucli\nrem20261001\t/r2\tm\nvaraka\t/va\tm\n"
          "cokluad\t/c1\tm\tagy\ncokluad\t/c2\tm\tcodex\nuzakinst\t/u/inst/\tm\nfleetrel\trel/dir\tm\nfleetdots\t/a/./b/../c//d\tm\n")
MODELS = ("name\tmodel\nrem\tm\nloc\tm\nfleetp\tm\nfleetempty\tm\nfleetbad\tm\nortak\tm\n#closedp\tm\n#retiredp\tm\nrem20261001\tm\n"
          "varaka\tm\ncokluad\tm\nsadecemodel\tm\nuzakinst\tm\nfleetrel\tm\nfleetdots\tm\n")
INST = {"version": 1, "instances": {
    "fleetp": {"cwd": "/i/fleetp", "cli": "codex"}, "fleetempty": {"cwd": "/i/fe", "cli": "agy"},
    "instonly": {"cwd": "/i/io", "cli": "codex"}, "instbadcli": {"cwd": "/i/b", "cli": "bogus"},
    "instnullcwd": {"cwd": None, "cli": "shell"}, "instzerocwd": {"cwd": 0}, "instlistcwd": {"cwd": []},
    "instintcwd": {"cwd": 5}, "instintcwd2": {"cwd": 7}, "instlistfull": {"cwd": ["/x"]}, "instdictcwd": {"cwd": {"a": 1}}, "insttruecwd": {"cwd": True},
    "instemptycwd": {"cwd": ""}, "instempty": {}, "notdict": 5, "projé": {"cwd": "/i/é", "cli": "ucli"}, "проект": {"cwd": "/i/ru"},
    "instrel": {"cwd": "bagil/yol"}, "inslash": {"cwd": "/i/slash/"},
    "rem": {"cwd": "/i/rem"}, "ortak": {"cwd": "/i/ortak"}, "uzakinst": {"cwd": "/i/uzakinst"}, "fleetbad": {"cli": "copilot"},
    "liveonly": {"cli": "claude"}, "loc": {"cwd": "/i/loc"}}}
PROJECTS = {"rem": {"host": "node_b"}, "loc": {"host": "local"}, "ortak": {"host": "node_b"}, "fleetp": {}, "instonly": {},
            "liveonly": {}, "uzakinst": {"host": "acme"}, "instintcwd": {"host": "node_b"}, "hostspace": {"host": "  node_b  "},
            "hostempty": {"host": ""}, "instrel": {}}
ISO = {"ortak": {}, "isoproj": {"host": "acme"}}
J = lambda o: json.dumps(o)
FULL = {"settings.json": J(SETTINGS), "steward/projects.json": J(PROJECTS), "steward/stewards/iso/projects.json": J(ISO),
        "steward/services.json": J({"varaka": {}}), "roster.tsv": ROSTER, "models.tsv": MODELS, "instances.json": J(INST)}
NAMES = ["rem", "rem20261001", "uzakinst", "ortak", "loc", "fleetp", "fleetempty", "fleetbad", "closedp", "retiredp", "cokluad",
         "sadecemodel", "varaka", "instonly", "instbadcli", "instnullcwd", "instzerocwd", "instlistcwd", "instintcwd", "instintcwd2", "instlistfull",
         "instdictcwd", "insttruecwd", "instemptycwd", "instempty", "notdict", "projé", "проект", "instrel", "inslash", "fleetrel",
         "fleetdots", "liveonly", "bilinmeyen", "", "isoproj", "hostspace", "hostempty", "degnekci", "fleetp\n", "中文", "rem ", " rem"]


def sub(d, **kw):
    r = dict(d)
    r.update(kw)
    return r


CWD_WORLDS = [
    {"name": "dolu", "files": FULL, "dirs": [], "queries": NAMES},
    {"name": "bozuk instances", "files": sub(FULL, **{"instances.json": "{bozuk"}), "dirs": [], "queries": NAMES[:20]},
    {"name": "instances sekli yanlis", "files": sub(FULL, **{"instances.json": J({"version": 1, "instances": [1, 2]})}), "dirs": [],
     "queries": ["fleetp", "instonly", "rem"]},
    {"name": "bos durum", "files": {}, "dirs": [], "queries": ["rem", "fleetp", "", "instonly"]},
    {"name": "bozuk ayar", "files": sub(FULL, **{"settings.json": "{bozuk"}), "dirs": [], "queries": NAMES[:20]},
    {"name": "bozuk projects", "files": sub(FULL, **{"steward/projects.json": "[1, 2"}), "dirs": [], "queries": NAMES[:20]},
    {"name": "fleet hata", "files": {k: v for k, v in FULL.items() if k != "roster.tsv"}, "dirs": ["roster.tsv"], "queries": ["rem", "fleetp", "instonly"]},
    {"name": "yalniz instance", "files": {"instances.json": J(INST), "steward/projects.json": J(PROJECTS)}, "dirs": [],
     "queries": ["instonly", "rem", "fleetp", "instrel"]},
    {"name": "reviewer kimlik", "files": sub(FULL, **{"settings.json": J({"stewards": {"iso": {}, "rvw": {"role": "reviewer"}}}),
                                                       "steward/stewards/rvw/projects.json": J({"rem": {"host": "acme"}, "rvonly": {"host": "acme"}})}),
     "dirs": [], "queries": ["rem", "rvonly", "fleetp"]},
]

MODE_BASE = {"settings.json": "{}"}
MODE_WORLDS = [
    ("no settings", None, False),
    ("empty", {}, False),
    ("default observe", {"steward": {"mode": "observe"}}, False),
    ("default act", {"steward": {"mode": "act"}}, False),
    ("default Observe upper", {"steward": {"mode": "OBSERVE"}}, False),
    ("default padded", {"steward": {"mode": "  observe  "}}, False),
    ("default bogus", {"steward": {"mode": "bogus"}}, False),
    ("default null", {"steward": {"mode": None}}, False),
    ("default int", {"steward": {"mode": 1}}, False),
    ("default list", {"steward": {"mode": ["observe"]}}, False),
    ("default empty str", {"steward": {"mode": ""}}, False),
    ("steward not dict", {"steward": [1]}, False),
    ("iso own observe", {"steward": {"mode": "act"}, "stewards": {"iso": {"mode": "observe"}}}, False),
    ("iso own act default observe", {"steward": {"mode": "observe"}, "stewards": {"iso": {"mode": "act"}}}, False),
    ("iso inherits nothing", {"steward": {"mode": "observe"}, "stewards": {"iso": {}}}, False),
    ("iso block not dict", {"steward": {"mode": "observe"}, "stewards": {"iso": 3}}, False),
    ("iso bogus", {"stewards": {"iso": {"mode": "zzz"}}}, False),
    ("panic act", {"steward": {"mode": "act"}}, True),
    ("panic observe", {"steward": {"mode": "observe"}}, True),
]
MODE_SIDS = ["default", "iso", "zzz", "BAD sid", "Iso", "", "all", "rvw", "ab", "a"]
MODE_BROKEN = [("broken json", "{bozuk"), ("settings is list", "[1,2]"), ("settings is str", '"x"')]

TZS = ["UTC", "", "Europe/Istanbul", "America/New_York", "Europe/Berlin", "Asia/Kolkata", "Pacific/Kiritimati", "Etc/GMT+12",
       "Pacific/Auckland", "Australia/Lord_Howe", "Asia/Kathmandu", "America/St_Johns", "America/Sao_Paulo", "Africa/Casablanca",
       "EST5EDT", "UTC-3", "EST5EDT,M3.2.0,M11.1.0", "<+0330>-3:30", "Pacific/Apia", "Nowhere/Invalid"]
GENERIC = [0, 1700000000.0, -1, -0.5, -86400.0, 86399.9, 951782400, 1709251199, 1709251200, 4102444799, 4102444800, 253402300799,
           253402300800, -62135596800, -62167219200, -62198755200, 1e18, "nan", "inf", "-inf", 1e300, 32503680000, -2208988800]

QA_CLOCK = [1700000000.0, 1700000039.9, 1700000040.0, 86399.0, 1700003599.5]


def isolate_and_import(core):
    os.environ.pop("PYTHONHASHSEED", None)
    sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
    import env  # noqa: E402
    if os.environ.get("ORACLE_PY"):
        env.PY = os.path.abspath(os.environ["ORACLE_PY"])
    d = env.isolate()
    if sys.flags.isolated:
        at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
        sys.path.insert(at, site.getusersitepackages())
    return d


def write_world(files, dirs):
    root = os.environ["CLAUDEOPS_DIR"]
    for rel, data in files.items():
        p = os.path.join(root, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        open(p, "w", encoding="utf-8").write(data)
    for rel in dirs:
        os.makedirs(os.path.join(root, rel), exist_ok=True)


def err(e):
    return {"err": type(e).__name__}


def child_cwd(idx):
    isolate_and_import(None)
    from claudeops.commands import web_steward as ws, web
    w = CWD_WORLDS[idx]
    write_world(w["files"], w["dirs"])
    ws._ACTIONS["fleet_status"] = web._fleet_status
    ws.find_sessions = lambda **kw: []
    out = {"resolver": [], "project_cwd": []}
    try:
        r = ws._cwd_resolver()
    except BaseException as e:
        r = None
        out["resolver_err"] = err(e)
    for n in w["queries"]:
        if r is None:
            out["resolver"].append(None)
        else:
            try:
                v = r(n)
                out["resolver"].append({"v": v} if isinstance(v, str) else {"nonstr": v})
            except BaseException as e:
                out["resolver"].append(err(e))
        try:
            v = ws._project_cwd(n)
            out["project_cwd"].append({"v": v} if isinstance(v, str) else {"nonstr": v})
        except BaseException as e:
            out["project_cwd"].append(err(e))
    print(json.dumps(out))


def child_mode(idx):
    isolate_and_import(None)
    from claudeops import settings
    root = os.environ["CLAUDEOPS_DIR"]
    if idx < len(MODE_WORLDS):
        name, doc, panic = MODE_WORLDS[idx]
        files = {} if doc is None else {"settings.json": json.dumps(doc)}
    else:
        name, text = MODE_BROKEN[idx - len(MODE_WORLDS)]
        files, panic = {"settings.json": text}, False
    write_world(files, [])
    if panic:
        write_world({"steward/PANIC": "x"}, [])
    out = []
    for sid in MODE_SIDS:
        try:
            cfg = settings.steward_config(sid)
            out.append({"mode": cfg.mode, "observe": cfg.mode == "observe"})
        except BaseException as e:
            out.append(err(e))
    print(json.dumps(out))


def child_tz(arg):
    tz, nows = json.loads(arg)
    if tz is None:
        os.environ.pop("TZ", None)
    else:
        os.environ["TZ"] = tz
    time.tzset()

    def at(now):
        try:
            return time.strftime("%Y-%m-%d", time.localtime(now))
        except BaseException:
            return None

    def num(x):
        return float(x) if isinstance(x, str) else x

    if nows == "scan":      # DST ve yerel gece yarısı sınırlarını saniye hassasiyetinde bul
        pts = set()
        t0 = 1767225600 - 86400 * 2     # 2025-12-30
        step = 900
        prev = time.localtime(t0)
        t = t0
        while t < t0 + 86400 * 372:
            n = time.localtime(t + step)
            if n.tm_gmtoff != prev.tm_gmtoff or (n.tm_year, n.tm_yday) != (prev.tm_year, prev.tm_yday):
                lo, hi = t, t + step
                key = (lambda x: (x.tm_gmtoff, x.tm_year, x.tm_yday))
                while hi - lo > 1:
                    mid = (lo + hi) // 2
                    if key(time.localtime(mid)) == key(prev):
                        lo = mid
                    else:
                        hi = mid
                pts.update([hi - 2, hi - 1, hi, hi + 1])
                n = time.localtime(hi)
            prev = n
            t += step
            if len(pts) > 400:
                break
        # her tür sınırdan en çok 60 örnek: dağıtık seç
        pts = sorted(pts)
        keep = pts if len(pts) <= 60 else [pts[int(i * (len(pts) - 1) / 59)] for i in range(60)]
        nows = [float(x) for x in keep]
    print(json.dumps({"nows": nows, "res": [at(num(x)) for x in nows]}))


def child_qa():
    isolate_and_import(None)
    from claudeops import qa_log
    box = [0.0]

    class Clock:
        def time(self):
            return box[0]

        def __getattr__(self, n):
            return getattr(time, n)

    qa_log.time = Clock()
    root = tempfile.mkdtemp(prefix="callers-qa-")
    cases = []

    def rec(name, clock, now, text="metin", ref=""):
        box[0] = clock
        base = os.path.join(root, name.replace(" ", "_"))
        os.makedirs(base + "-prv", exist_ok=True)
        f = os.path.join(base + "-prv", "SORU-CEVAP.md")
        open(f, "w", encoding="utf-8").write("# QA\n")
        res = qa_log.append_qa(base, "answer", "cli", text, ref=ref) if now == "none" else qa_log.append_qa(base, "answer", "cli", text, ref=ref, now=now)
        cases.append({"name": name, "clock": clock, "now": now, "text": text, "ref": ref, "res": res, "after": open(f, encoding="utf-8").read()})

    for i, c in enumerate(QA_CLOCK):
        rec(f"none_{i}", c, "none")
    rec("none_with_ref", 1700000000.0, "none", ref="q1")
    rec("zero_not_none", 1700000000.0, 0.0)          # Python `is None`: 0.0 gerçek saati OKUMAZ
    rec("explicit_wins", 1700000000.0, 1000000000.0)
    rec("explicit_frac", 5.0, 1700000000.75)
    shutil.rmtree(root, ignore_errors=True)
    print(json.dumps(cases))


def run_child(*args, env_extra=None):
    e = dict(os.environ)
    e.update(env_extra or {})
    p = subprocess.run([sys.executable, "-I", os.path.abspath(__file__), "child", *map(str, args)], capture_output=True, text=True, env=e)
    if p.returncode != 0:
        sys.stderr.write(p.stderr)
        raise SystemExit(f"child {args} failed")
    return json.loads(p.stdout.strip().splitlines()[-1])


def main():
    g = {"cwd": [], "mode": [], "tz": [], "qa": None}
    for i, w in enumerate(CWD_WORLDS):
        r = run_child("cwd", i)
        g["cwd"].append({"name": w["name"], "files": w["files"], "dirs": w["dirs"], "queries": w["queries"], **r})
    for i in range(len(MODE_WORLDS) + len(MODE_BROKEN)):
        r = run_child("mode", i)
        if i < len(MODE_WORLDS):
            name, doc, panic = MODE_WORLDS[i]
            files = {} if doc is None else {"settings.json": json.dumps(doc)}
        else:
            name, text = MODE_BROKEN[i - len(MODE_WORLDS)]
            files, panic = {"settings.json": text}, False
        g["mode"].append({"name": name, "files": files, "panic": panic, "sids": MODE_SIDS, "res": r})
    for tz in TZS:
        scan = run_child("tz", json.dumps([tz, "scan"]))
        gen = run_child("tz", json.dumps([tz, GENERIC]))
        g["tz"].append({"tz": tz, "nows": gen["nows"] + scan["nows"], "res": gen["res"] + scan["res"]})
    g["qa"] = run_child("qa")
    json.dump(g, open(OUT, "w"), ensure_ascii=False, indent=1)
    print("ok", len(g["cwd"]), len(g["mode"]), sum(len(t["nows"]) for t in g["tz"]), len(g["qa"]))


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "child":
        kind = sys.argv[2]
        if kind == "cwd":
            child_cwd(int(sys.argv[3]))
        elif kind == "mode":
            child_mode(int(sys.argv[3]))
        elif kind == "tz":
            child_tz(sys.argv[3])
        elif kind == "qa":
            child_qa()
    else:
        main()
