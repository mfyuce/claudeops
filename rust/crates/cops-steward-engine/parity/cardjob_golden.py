#!/usr/bin/env python3
"""C8d dilim 43 (G2): `fixtures/cardjob_golden.json` = Python `web_steward` kart işi GERÇEK sonuçları: `summarize_card`, `refresh_card`
(yerel + uzak kol), `refresh_due_cards` (+ `_refresh_remote_cards`, `_REMOTE_CARD_CHECKED`), `_run_cards_job` / `card_tick` / `cards_round`,
`_running_names_for` / `_remote_running_listing` / `_running_project_names`, `http_cards`, `http_cards_refresh`. Dönüş değeri, tek seferlik model
çağrı günlüğü (cli/model/prompt/cwd/timeout), tanı olayları, uzak okuma günlüğü, `cards/*.json` + `log.jsonl` dosyaları BAYT eşit
karşılaştırılır (`tests/cardjob_parity.rs`). Ağ ve gerçek model yok (`get_provider` sahte), saat sabit, `git` yamalı.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/cardjob_golden.py`."""
import dataclasses, json, os, shutil, site, sys, tempfile, threading, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import hosts as hosts_mod  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
from claudeops.providers.base import OneshotError  # noqa: E402
from claudeops.session import Session  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/cardjob_golden.json")
STEW = sw.STEWARD_DIR
NOW = [1700000000.0]
MONO = [1000.0, 0.0]          # [değer, adım]
T = 1700000000.0


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def monotonic(self):
        MONO[0] += MONO[1]
        return MONO[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


class StepClock(Clock):
    """Yalnız `ws.time` (kronometre) için: her `time()` çağrısı 2.34 sn ilerler."""
    def time(self):
        NOW[0] += 2.34
        return NOW[0] - 2.34


sw.time = ws.time = Clock()
DIAG = []
ws.diag_log = lambda ev, **kw: DIAG.append([ev, str(kw.get("name", kw.get("sid", "")))])
ROOT = os.path.realpath(tempfile.mkdtemp(prefix="cardjob-"))
LOCAL = ("a1", "a2", "a3", "a5", "a7", "a8", "x1", "a9")
CWDS = {}
for p in LOCAL:
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
CWDS["a5"] = os.path.join(ROOT, "a5-missing")           # klasör YOK
NAMEHOST = {}


def norm(s):
    return s.replace(ROOT, "<R>").replace(STEW, "<S>") if isinstance(s, str) else s


ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
ws._project_cwd = lambda n: CWDS.get(n, "")
ws._name_host = lambda n: NAMEHOST.get(n, "")
GITS = {}
sw._git_recent = lambda cwd, n=5: tuple(GITS.get(os.path.basename(cwd), ([], 0.0))) if cwd else ([], 0.0)

# ---- model: sahte sağlayıcı ----------------------------------------------------------------------------------------------
MODEL_LOG = []
SCRIPT = []
CHOICES = {"claude": ["claude-haiku-4-5", "claude-sonnet-5-5", "claude-haiku-3-5"], "agy": ["gemini-3-flash", "gemini-3-pro"],
           "codex": [], "copilot": [], "shell": [], "ucli": ["x-haiku-1"]}
DEFMODEL = {"claude": "claude-sonnet-5-5", "agy": "gemini-3-flash", "codex": "gpt-9", "copilot": "cp", "shell": "", "ucli": "u1"}


class FakeProv:
    def __init__(self, cli):
        self.cli = cli

    def model_choices(self):
        MODEL_LOG.append(["choices", self.cli])
        return list(CHOICES[self.cli])

    def oneshot(self, prompt, model, cwd, timeout=None):
        MODEL_LOG.append(["oneshot", self.cli, model, prompt, norm(cwd), timeout])
        r = SCRIPT.pop(0) if len(SCRIPT) > 1 else SCRIPT[0]
        if r[0] == "err":
            raise OneshotError(r[1])
        if r[0] == "boom":
            raise RuntimeError(r[1])
        return None if r[0] == "none" else r[1]


ws.get_provider = lambda cli: FakeProv(cli if cli in ws.PROVIDERS else ws.DEFAULT_CLI)


def fake_default(prov):
    MODEL_LOG.append(["default", prov.cli])
    return DEFMODEL[prov.cli]


ws.default_model_for = fake_default

# ---- uzak host ------------------------------------------------------------------------------------------------------
KNOWN = {"ulak_31", "yuhem", "ghost"}
hosts_mod.get_host = lambda h: {"name": h} if h in KNOWN else None
ws.hosts_mod.get_host = hosts_mod.get_host
STATUS = {}      # host -> status | None
GET_LOG = []
PGETS = {}
ws._backing_off = lambda host, now: False


def pget(path, host, params, timeout=None):
    GET_LOG.append([host, path, dict(params), timeout])
    q = PGETS.get(params.get("path", ""), [])
    if len(q) > 1:
        return q.pop(0)
    return q[0] if q else ({}, 0)


ws._remote = types.SimpleNamespace(status=lambda h: STATUS.get(h), get=pget, post=lambda *a, **k: ({"ok": False}, 0))
CFG = {"sid": "default", "lang": "tr", "actions": True, "cli": "claude", "model": "", "per_tick": 1, "max_age": 24, "refresh": True}


def mkcfg(sid=None):
    c = dict(CFG)
    if sid:
        c["sid"] = sid
    return sw.Config(mode="act", sid=c["sid"], lang=c["lang"], brain_name="degnekci", remote_actions=c["actions"], card_cli=c["cli"],
                     card_model=c["model"], cards_per_tick=c["per_tick"], card_max_age_hours=c["max_age"], card_refresh=c["refresh"])


ws.steward_config = lambda sid="default": mkcfg(sid)
INST = {}
ws.inst_mod.get_instance = lambda n: INST.get(n)
LIVE = []
ws.find_sessions = lambda measure_cpu=False: [Session(name=n, pid=100 + i) for i, n in enumerate(LIVE)]
RUNNING = {"default": set(), "aux": set()}
ws._running_project_names = lambda sid="default": set(RUNNING[sid])

KNOWN_ALL = KNOWN | {"ghost"}
for name, kw in (("a1", {"priority": 5}), ("a2", {"phase": "planning", "priority": 1}), ("a3", {}), ("a4", {"phase": "paused"}),
                 ("a5", {}), ("a6", {}), ("a7", {}), ("a8", {"priority": 2}), ("a9", {"priority": 5}),
                 ("r1", {"host": "ulak_31", "priority": 3}), ("r2", {"host": "ulak_31", "priority": 1}),
                 ("r3", {"host": "ulak_31", "priority": 2}), ("r4", {"host": "yuhem"}), ("r5", {"host": "ghost"})):
    sw.upsert_project(name, **({"phase": "planned"} | kw))
sw.upsert_project("d1", phase="done")
KNOWN.discard("ghost")
sw.upsert_project("x1", phase="planned", paths="aux", priority=1)
sw.upsert_project("x2", phase="planned", paths="aux")
sw.upsert_project("zed", phase="planned", paths="aux")
aux_projects = sw.load_projects("aux")
aux_projects["a1"] = sw.Project(name="a1", phase="planned")       # çakışma: default'ta da var
sw.save_projects(aux_projects, "aux")
SEED_FILES = ["projects.json", "stewards/aux/projects.json", "state.json", "stewards/aux/state.json", "log.jsonl", "stewards/aux/log.jsonl"]
FILES = ["log.jsonl", "stewards/aux/log.jsonl"]


def read(p):
    try:
        return open(os.path.join(STEW, p), encoding="utf-8").read()
    except OSError:
        return ""


def snap():
    out = {f: read(f) for f in FILES}
    cdir = os.path.join(STEW, "cards")
    for fn in sorted(os.listdir(cdir)) if os.path.isdir(cdir) else []:
        out["cards/" + fn] = read("cards/" + fn)
    return out


LAST = {}


def delta():
    now = snap()
    out = {f: t for f, t in now.items() if LAST.get(f) != t}
    for f in LAST:
        if f not in now and LAST[f] != "":
            out[f] = ""
    LAST.clear()
    LAST.update(now)
    return out


def apply_docs(ops):
    for d, v in ops.items():
        p = os.path.join(ROOT, d)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        if v is None:
            if os.path.exists(p):
                os.remove(p)
        else:
            with open(p, "w", encoding="utf-8", newline="") as f:
                f.write(v)


def put_cards(ops):
    for n, c in ops.items():
        p = os.path.join(STEW, "cards", n + ".json")
        if c is None:
            if os.path.exists(p):
                os.remove(p)
        else:
            sw.save_card(n, c)


def G(text):
    return ({"ok": True, "text": text}, 200)


NF = ({"ok": False, "code": "files_not_found"}, 404)


def rdocs(cwd, docs):
    """Uzak klasörün belgeleri: verilenler okunur, kalanlar bulunamaz."""
    return {cwd.rstrip("/") + "/" + d: [G(docs[d]) if d in docs else NF] for d in sw.CARD_DOCS}


def row(name, cwd, running=True):
    return {"name": name, "running": running, "cwd": cwd, "tmux": True, "cli": "claude"}


def fresh(sessions, now=T):
    return {"ok": True, "last_ok_at": now, "sessions": sessions, "closed": []}


cases = []
SEED = {}
CARDOK = json.dumps({"goal": "Kısa amaç", "phase_guess": "planned", "next_step": "sıradaki iş", "open_tbds": ["TBD#1 x"],
                     "blockers": [], "recent_done": ["bir"]}, ensure_ascii=False)
LASTSEEN = {}


def run(name, kind, fn, *, now=T, cfg=None, cards=None, docs=None, gits=None, script=None, running=None, status=None, gets=None,
        checked=None, mono=(1000.0, 0.0), lock=False, nhost=None, live=None, inst=None, args=None):
    NOW[0] = now
    MONO[:] = list(mono)
    CFG.update({"sid": "default", "lang": "tr", "actions": True, "cli": "claude", "model": "", "per_tick": 1, "max_age": 24, "refresh": True})
    CFG.update(cfg or {})
    if docs:
        apply_docs(docs)
    if cards:
        put_cards(cards)
    GITS.clear()
    GITS.update(gits or {})
    SCRIPT[:] = list(script or [("ok", CARDOK)])
    RUNNING["default"] = set((running or {}).get("default", ()))
    RUNNING["aux"] = set((running or {}).get("aux", ()))
    STATUS.clear()
    STATUS.update(status or {})
    PGETS.clear()
    PGETS.update({k: [tuple(x) for x in v] for k, v in (gets or {}).items()})
    ws._REMOTE_CARD_CHECKED.clear()
    ws._REMOTE_CARD_CHECKED.update(checked or {})
    NAMEHOST.clear()
    NAMEHOST.update(nhost or {})
    LIVE[:] = list(live or [])
    INST.clear()
    INST.update(inst or {})
    pre = delta()
    del DIAG[:]; del MODEL_LOG[:]; del GET_LOG[:]
    if lock:
        ws._CARD_LOCK.acquire()
    try:
        try:
            res = fn()
        except Exception as e:      # noqa: BLE001
            res = {"raised": repr(e)}
    finally:
        if lock:
            ws._CARD_LOCK.release()
    cases.append({"name": name, "kind": kind, "now": now, "cfg": dict(CFG), "mono": list(mono), "lock": lock,
                  "cards": cards or {}, "docs": docs or {}, "gits": gits or {}, "script": script or [("ok", CARDOK)],
                  "running": {k: sorted(v) for k, v in RUNNING.items()}, "status": status or {},
                  "gets": {k: [list(x) for x in v] for k, v in (gets or {}).items()}, "checked": checked or {},
                  "nhost": nhost or {}, "live": live or [], "inst": inst or {}, "args": args or {}, "pre": pre,
                  "res": res, "diag": list(DIAG), "model_log": list(MODEL_LOG), "gets_log": [list(x) for x in GET_LOG],
                  "files": delta(), "checked_after": dict(ws._REMOTE_CARD_CHECKED)})


DOCS = {"a1/TODO.md": "# TODO\n- [ ] bir\n", "a1/GOAL.md": "# Hedef\nA1 amaç\n", "a2/TODO.md": "- [ ] iki\r\n- [ ] üç\r\n",
        "a2/TOBEDECIDED.md": "### 1) Karar\nTBD#1 dil?\n", "a7/PLAN.md": "plan\n", "a8/TODO.md": "eski\n", "a9/DONE.md": "bitti\n",
        "x1/TODO.md": "- [ ] aux\n", "a3/TODO.md": "- [ ] çalışan\n"}
apply_docs(DOCS)
SEED_DOCS = dict(DOCS)
SEED = {f: read(f) for f in SEED_FILES}
delta()


def proj(n, sid="default"):
    return sw.load_projects(sid).get(n)


def raw_of(cwd_name):
    return sw.build_raw_card(CWDS[cwd_name])


# ---- A) summarize_card -----------------------------------------------------------------------------------------------------
RAW1 = {"docs": {"TODO.md": "- [ ] bir"}, "git_log": ["abc1234 2026-01-02 ilk"], "last_commit": 1700000000.0, "source_hash": "h1"}
RAW2 = {"docs": {}, "git_log": [], "last_commit": 0.0, "source_hash": "h0", "git_unknown": True}


def summ(name, raw, pname="a1", cfg=None, **kw):
    cf = cfg or {}
    run(name, "summarize", lambda: list(ws.summarize_card(raw, pname, proj(pname) if pname else None, mkcfg())), cfg=cf,
        args={"raw": raw, "pname": pname}, **kw)


summ("sum_ok", RAW1)
summ("sum_ok_fenced", RAW1, script=[("ok", "işte:\n```json\n" + CARDOK + "\n```\nbitti")])
summ("sum_model_configured", RAW1, cfg={"model": "  özel-model "})
summ("sum_cli_unknown_falls_back_claude", RAW1, cfg={"cli": "nonesuch"})
summ("sum_agy_default_model", RAW1, cfg={"cli": "agy"})
summ("sum_ucli_haiku", RAW1, cfg={"cli": "ucli"})
summ("sum_oneshot_error", RAW1, script=[("err", "claude: exit=1: kota")])
summ("sum_unsupported_none", RAW1, cfg={"cli": "shell"}, script=[("none", None)])
summ("sum_not_json", RAW1, script=[("ok", "özür dilerim, yapamam")])
summ("sum_empty_text", RAW1, script=[("ok", "")])
summ("sum_unknown_fields_only", RAW1, script=[("ok", '{"x": 1}')])
summ("sum_no_project_en_remote_raw", RAW2, pname="", cfg={"lang": "en"})
summ("sum_project_with_goal", RAW1, pname="a2")
summ("sum_other_exception_propagates", RAW1, script=[("boom", "boom")])
NOW_BEFORE = T
run("sum_stopwatch_secs", "summarize", lambda: (setattr(ws, "time", StepClock()), list(ws.summarize_card(RAW1, "a1", proj("a1"), mkcfg())))[1],
    args={"raw": RAW1, "pname": "a1", "step": True})
ws.time = sw.time

# ---- B) refresh_card yerel kol ---------------------------------------------------------------------------------------------
CA1 = {"goal": "eski amaç", "phase_guess": "planned", "next_step": "eski", "open_tbds": [], "blockers": [], "recent_done": [],
       "last_activity": 0.0, "source_hash": "OLD", "updated_at": T - 100000.0, "summarized": True}


def rc(name, pname, kw=None, **k):
    kw = dict(kw or {})
    sname = pname

    def call():
        a = dict(kw)
        if "cwd" in a:
            a["cwd"] = CWDS[a["cwd"]]
        if a.pop("rawof", None):
            a["raw"] = raw_of(a.pop("rawname"))
        return ws.refresh_card(sname, mkcfg(), **a)
    run(name, "refresh", call, args={"name": pname, "kw": kw}, **k)


rc("ref_local_new_card_ok", "a1", {"cwd": "a1"})
rc("ref_local_reason_manual_second_write", "a1", {"cwd": "a1", "reason": "manual"}, now=T + 10)
rc("ref_local_failure_keeps_existing_card", "a1", {"cwd": "a1", "reason": "changed"}, now=T + 20,
   script=[("err", "claude: 120s içinde yanıt vermedi")])
rc("ref_local_failure_no_card_writes_raw", "a2", {"cwd": "a2", "reason": "missing"}, now=T + 30,
   script=[("ok", "json değil")], gits={"a2": (["d34db33 2026-02-03 fix bir", "c0ffee1 2026-02-02 feat iki"], 1699990000.0)})
rc("ref_local_unsupported_cli_no_card", "a9", {"cwd": "a9"}, now=T + 40, cfg={"cli": "shell"}, script=[("none", None)])
rc("ref_local_cwd_from_project_cwd", "a7", {}, now=T + 50)
rc("ref_local_cwd_unknown", "a6", {}, now=T + 60)
rc("ref_local_cwd_not_dir", "a5", {}, now=T + 70)
rc("ref_local_raw_given", "a8", {"rawof": True, "rawname": "a8", "reason": "stale"}, now=T + 80)
rc("ref_local_other_exception", "a1", {"cwd": "a1"}, now=T + 90, script=[("boom", "ağ koptu")])
rc("ref_local_failure_existing_card_old_attempt", "a1", {"cwd": "a1"}, now=T + 100,
   cards={"a1": dict(CA1, attempt_hash="Z", attempt_at=T - 5.0, last_error="eski")}, script=[("err", "x" * 400)])
rc("ref_local_project_not_registered", "zz9", {"cwd": "a1"}, now=T + 110)
rc("ref_local_en_lang", "a2", {"cwd": "a2"}, now=T + 120, cfg={"lang": "en"})

# ---- C) refresh_card uzak kol -----------------------------------------------------------------------------------------------
R1CWD = "/srv/r1"
RDOC = {"TODO.md": "- [ ] uzak iş", "GOAL.md": "# G\nuzak amaç"}
OKST = lambda now: {"ulak_31": fresh([row("r1", R1CWD), row("r2", "/srv/r2"), row("r3", "/srv/r3")], now)}
rc("ref_remote_ok", "r1", {"reason": "missing"}, now=T + 200, status=OKST(T + 200), gets=rdocs(R1CWD, RDOC))
rc("ref_remote_gate_actions_off", "r1", {}, now=T + 210, status=OKST(T + 210), cfg={"actions": False}, gets=rdocs(R1CWD, RDOC))
rc("ref_remote_host_stale", "r1", {}, now=T + 220, status={"ulak_31": fresh([row("r1", R1CWD)], now=T + 220 - 600)})
rc("ref_remote_host_no_status", "r1", {}, now=T + 230)
rc("ref_remote_unknown_host", "r5", {}, now=T + 240, status={"ghost": fresh([row("r5", "/srv/r5")])})
rc("ref_remote_documents_unreadable", "r1", {}, now=T + 250, status=OKST(T + 250), gets=rdocs(R1CWD, {}) | {R1CWD + "/TODO.md": [({"ok": False}, 500)]})
rc("ref_remote_no_folder_in_status", "r2", {}, now=T + 260, status={"ulak_31": fresh([], T + 260)})
rc("ref_remote_failure_writes_raw", "r3", {"reason": "missing"}, now=T + 270, status=OKST(T + 270), gets=rdocs("/srv/r3", {"PLAN.md": "plan"}),
   script=[("err", "kota")])
rc("ref_remote_raw_given_skips_gate", "r1", {"raw": {"docs": {}, "git_log": [], "last_commit": 0.0, "git_unknown": True, "source_hash": "R"}},
   now=T + 280, cfg={"actions": False})
rc("ref_remote_via_name_host_unregistered", "rz", {}, now=T + 290, nhost={"rz": "ulak_31"},
   status={"ulak_31": fresh([row("rz", "/srv/rz")], T + 290)}, gets=rdocs("/srv/rz", {"TODO.md": "- [ ] z"}))

# ---- D) refresh_due_cards yerel kol ------------------------------------------------------------------------------------------
FRESHCARD = lambda n: dict(CA1, source_hash=raw_of(n)["source_hash"], updated_at=T + 1000.0 - 50.0)
ALLCARDS_CLEAR = {n: None for n in ("a1", "a2", "a7", "a8", "a9", "r1", "r2", "r3", "x1")}
GIT1 = {"a1": (["aaa1111 2026-03-01 bir"], 1699999000.0)}


def due(name, args=None, cfg=None, sid="default", **k):
    a = dict(args or {})

    def call():
        c = mkcfg(sid)
        return ws.refresh_due_cards(c, **a)
    run(name, "due", call, args={"a": a, "sid": sid}, cfg=cfg, **k)


due("due_missing_cards_first_limit1", cards=ALLCARDS_CLEAR, now=T + 1000, running={"default": ["a3"]})
due("due_second_tick_next_project", now=T + 1010, running={"default": ["a3"]})
due("due_limit_arg_3", {"limit": 3}, cards=ALLCARDS_CLEAR, now=T + 1020, running={"default": ["a3"]})
due("due_limit10_rest_missing_cards", {"limit": 10}, now=T + 1030, running={"default": ["a3"]})
due("due_cards_per_tick_zero", None, cfg={"per_tick": 0}, cards=ALLCARDS_CLEAR, now=T + 1040)
due("due_limit_zero_arg", {"limit": 0}, cards=ALLCARDS_CLEAR, now=T + 1050)
due("due_running_project_skipped", {"limit": 10}, cards=ALLCARDS_CLEAR, now=T + 1060, running={"default": ["a1", "a2", "a3", "a7"]})
due("due_existing_old_card_reason_changed_order", {"limit": 10}, now=T + 1070, running={"default": ["a3"]},
   cards={**{n: None for n in ("a2", "a7", "a9", "x1")}, "a1": dict(CA1, updated_at=T + 900.0), "a8": dict(CA1, updated_at=T + 500.0)})
due("due_missing_before_existing_priority_tiebreak", {"limit": 1}, now=T + 1080, running={"default": ["a3"]},
   cards={"a1": dict(CA1), "a2": None, "a7": None, "a8": None, "a9": None})
due("due_fresh_card_not_refreshed", {"limit": 10}, now=T + 1090, running={"default": ["a3"]},
   cards={"a1": FRESHCARD("a1"), "a2": FRESHCARD("a2"), "a7": FRESHCARD("a7"), "a8": FRESHCARD("a8"), "a9": FRESHCARD("a9")})
due("due_attempt_backoff_same_hash", {"limit": 10}, now=T + 1100, running={"default": ["a3"]},
   cards={"a1": dict(CA1, attempt_hash=raw_of("a1")["source_hash"], attempt_at=T + 1100 - 60.0)})
due("due_old_by_max_age", {"limit": 10}, now=T + 1110 + 90000, running={"default": ["a3"]},
   cards={"a1": dict(FRESHCARD("a1"), updated_at=T + 1000.0)})
due("due_max_age_zero_never_old", {"limit": 10}, now=T + 1120 + 90000, cfg={"max_age": 0}, running={"default": ["a3"]},
   cards={"a1": dict(FRESHCARD("a1"), updated_at=T + 1000.0)})
due("due_stale_flag", {"limit": 10}, now=T + 1130, running={"default": ["a3"]},
   cards={"a1": dict(FRESHCARD("a1"), stale=True)})
due("due_git_changes_hash", {"limit": 10}, now=T + 1140, running={"default": ["a3"]}, gits=GIT1,
   cards={"a1": FRESHCARD("a1")})
due("due_failure_per_project_independent", {"limit": 10}, now=T + 1150, running={"default": ["a3"]},
   cards={n: None for n in ("a1", "a2", "a7", "a8", "a9")}, script=[("err", "kota"), ("ok", CARDOK), ("boom", "kırıldı"), ("ok", CARDOK)])
due("due_one_crash_does_not_stop_loop", {"limit": 10}, now=T + 1160, running={"default": ["a3"]},
   cards={n: None for n in ("a1", "a2", "a7", "a8", "a9")}, script=[("boom", "bir"), ("ok", CARDOK)])
due("due_model_not_called_when_nothing_due", {"limit": 10}, now=T + 1170, running={"default": ["a3"]},
   cards={n: FRESHCARD(n) for n in ("a1", "a2", "a7", "a8", "a9")})
due("due_docs_changed_marks_changed", {"limit": 10}, now=T + 1180, running={"default": ["a3"]}, docs={"a1/TODO.md": "# TODO\n- [ ] bir\n- [ ] yeni\n"})
due("due_docs_restored", {"limit": 10}, now=T + 1185, running={"default": ["a3"]}, docs={"a1/TODO.md": DOCS["a1/TODO.md"]}, cards={n: None for n in ("a2", "a7", "a8", "a9")})

# ---- E) refresh_due_cards default dışı kimlik -------------------------------------------------------------------------------------
due("due_aux_own_projects_only", {"limit": 10}, sid="aux", cfg={"sid": "aux"}, now=T + 1300, cards={n: None for n in ("a1", "x1")},
    running={"aux": []})
due("due_aux_running_skipped", {"limit": 10}, sid="aux", cfg={"sid": "aux"}, now=T + 1310, cards={"x1": None}, running={"aux": ["x1"]})
due("due_aux_budget_per_tick", None, sid="aux", cfg={"sid": "aux", "per_tick": 2}, now=T + 1320, cards={"x1": None})

# ---- F) refresh_due_cards uzak kol ------------------------------------------------------------------------------------------------
RST = lambda now=T: {"ulak_31": fresh([row("r1", "/srv/r1"), row("r2", "/srv/r2"), row("r3", "/srv/r3")], now),
                    "yuhem": fresh([row("r4", "/srv/r4")], now - 900)}
RGETS = {**rdocs("/srv/r1", {"TODO.md": "- [ ] bir"}), **rdocs("/srv/r2", {"TODO.md": "- [ ] iki"}), **rdocs("/srv/r3", {"GOAL.md": "# Hedef\nüç"})}
LOCALCLEAR = {n: FRESHCARD(n) for n in ("a1", "a2", "a7", "a8", "a9")}
REMCLR = {"r1": None, "r2": None, "r3": None}
due("rdue_limit_one_oldest_checked_first", {"limit": 5}, now=T + 2000, cards={**LOCALCLEAR, **REMCLR}, status=RST(T + 2000), gets=RGETS,
    running={"default": ["a3"]}, checked={"r1": 100.0, "r2": 50.0})
due("rdue_remote_limit_two", {"limit": 5, "remote_limit": 2}, now=T + 2010, cards={**LOCALCLEAR, **REMCLR}, status=RST(T + 2010), gets=RGETS,
    running={"default": ["a3"]}, checked={})
due("rdue_priority_tiebreak_when_unchecked", {"limit": 5, "remote_limit": 3}, now=T + 2020, cards={**LOCALCLEAR, **REMCLR},
    status=RST(T + 2020), gets=RGETS, running={"default": ["a3"]})
due("rdue_remote_limit_zero", {"limit": 5, "remote_limit": 0}, now=T + 2030, cards={**LOCALCLEAR, **REMCLR}, status=RST(T + 2030), gets=RGETS,
    running={"default": ["a3"]})
due("rdue_local_fill_limit_blocks_remote", {"limit": 1}, now=T + 2040, cards={**{n: None for n in ("a1", "a2")}, **REMCLR},
    status=RST(T + 2040), gets=RGETS, running={"default": ["a3"]})
due("rdue_actions_off_nothing_remote", {"limit": 5, "remote_limit": 3}, now=T + 2050, cfg={"actions": False}, cards={**LOCALCLEAR, **REMCLR},
    status=RST(T + 2050), gets=RGETS, running={"default": ["a3"]})
due("rdue_stale_host_skipped_unknown_host_skipped", {"limit": 5, "remote_limit": 5}, now=T + 2060, cards={**LOCALCLEAR, **REMCLR, "r4": None, "r5": None},
    status=RST(T + 2060), gets={**RGETS, **rdocs("/srv/r4", {"TODO.md": "x"})}, running={"default": ["a3"]})
due("rdue_unreadable_skipped_marks_checked", {"limit": 5, "remote_limit": 3}, now=T + 2070, cards={**LOCALCLEAR, **REMCLR},
    status=RST(T + 2070), gets={**rdocs("/srv/r1", {}), **rdocs("/srv/r2", {"TODO.md": "- [ ] iki"}), **rdocs("/srv/r3", {})},
    running={"default": ["a3"]})
due("rdue_fresh_remote_card_not_refreshed", {"limit": 5, "remote_limit": 3}, now=T + 2080,
    cards={**LOCALCLEAR, "r1": None, "r2": None, "r3": None}, status=RST(T + 2080), gets=RGETS, running={"default": ["a3"]})
RAWR1 = {"docs": {"TODO.md": "- [ ] bir"}, "git_log": [], "last_commit": 0.0, "git_unknown": True,
         "source_hash": sw.raw_card_from_docs({"TODO.md": "- [ ] bir"})["source_hash"]}
due("rdue_remote_card_up_to_date", {"limit": 5, "remote_limit": 3}, now=T + 2090,
    cards={**LOCALCLEAR, "r1": dict(CA1, source_hash=RAWR1["source_hash"], updated_at=T + 2089.0), "r2": None, "r3": None},
    status=RST(T + 2090), gets=RGETS, running={"default": ["a3"]}, checked={"r2": 1.0, "r3": 2.0})
due("rdue_budget_exhausted_by_clock", {"limit": 5, "remote_limit": 3, "remote_budget": 3.0}, now=T + 2100, cards={**LOCALCLEAR, **REMCLR},
    status=RST(T + 2100), gets=RGETS, running={"default": ["a3"]}, mono=(1000.0, 1.7))
due("rdue_budget_partial_second_unreadable", {"limit": 5, "remote_limit": 3, "remote_budget": 1.5}, now=T + 2105, cards={**LOCALCLEAR, **REMCLR},
    status=RST(T + 2105), gets=RGETS, running={"default": ["a3"]}, mono=(1000.0, 0.1))
due("rdue_budget_tiny", {"limit": 5, "remote_limit": 3, "remote_budget": 0.1}, now=T + 2110, cards={**LOCALCLEAR, **REMCLR},
    status=RST(T + 2110), gets=RGETS, running={"default": ["a3"]})
due("rdue_remote_crash_in_summary", {"limit": 5, "remote_limit": 2}, now=T + 2120, cards={**LOCALCLEAR, **REMCLR}, status=RST(T + 2120),
    gets=RGETS, running={"default": ["a3"]}, script=[("boom", "uzak patladı"), ("ok", CARDOK)], checked={"r1": 1.0, "r2": 2.0, "r3": 3.0})
due("rdue_remote_failure_writes_raw_card", {"limit": 5, "remote_limit": 1}, now=T + 2130, cards={**LOCALCLEAR, **REMCLR}, status=RST(T + 2130),
    gets=RGETS, running={"default": ["a3"]}, script=[("err", "kota")])
due("rdue_http_style_huge_limits", {"limit": 10 ** 6, "remote_limit": 10 ** 6, "remote_budget": 600.0}, now=T + 2140,
    cards={**LOCALCLEAR, **REMCLR}, status=RST(T + 2140), gets=RGETS, running={"default": ["a3"]})

# ---- G) kilit / card_tick / cards_round ----------------------------------------------------------------------------------------------
ws._CARD_BACKGROUND = False
JOBLOG = []


def job_ok():
    JOBLOG.append("ran")
    return True


def lockrun(name, call, **k):
    del JOBLOG[:]
    run(name, "lock", lambda: [call(), list(JOBLOG)], **k)


lockrun("lock_free_runs_job", lambda: ws._run_cards_job(job_ok))
lockrun("lock_busy_returns_false", lambda: ws._run_cards_job(job_ok), lock=True)


def job_boom():
    JOBLOG.append("ran")
    raise RuntimeError("iş patladı")


lockrun("lock_job_crash_logged_and_released", lambda: [ws._run_cards_job(job_boom), ws._CARD_LOCK.locked()])
RD = []
ws.refresh_due_cards_real = ws.refresh_due_cards


def rec_due(cfg, limit=None, **kw):
    RD.append([cfg.sid, limit])
    if cfg.sid == "bad":
        raise RuntimeError("kimlik kırıldı")
    return [{"ok": True}] * (RECUSE.get(cfg.sid, 1) if limit is None else min(limit, RECUSE.get(cfg.sid, 1)))


RECUSE = {}


def tickrun(name, fn, recuse=None, sids=("default",), **k):
    RECUSE.clear()
    RECUSE.update(recuse or {})
    del RD[:]
    ws.refresh_due_cards = rec_due
    try:
        run(name, "tick", lambda: [fn(), list(RD)], args={"recuse": recuse or {}, "sids": list(sids), "round": name.startswith("round_")}, **k)
    finally:
        ws.refresh_due_cards = ws.refresh_due_cards_real


C = lambda sid="default", **kw: mkcfg(sid)
tickrun("tick_enabled_runs_due", lambda: ws.card_tick(mkcfg()))
tickrun("tick_card_refresh_off", lambda: ws.card_tick(mkcfg()), cfg={"refresh": False})
tickrun("tick_per_tick_zero", lambda: ws.card_tick(mkcfg()), cfg={"per_tick": 0})
tickrun("tick_busy", lambda: ws.card_tick(mkcfg()), lock=True)
tickrun("round_empty", lambda: ws.cards_round([]), sids=())
tickrun("round_single_is_card_tick", lambda: ws.cards_round([mkcfg()]))
tickrun("round_first_cfg_refresh_off", lambda: ws.cards_round([mkcfg()]), cfg={"refresh": False})
tickrun("round_multi_shares_budget", lambda: ws.cards_round([mkcfg("default"), mkcfg("aux"), mkcfg("zeta")]), cfg={"per_tick": 3}, sids=("default", "aux", "zeta"),
        recuse={"default": 2, "aux": 1, "zeta": 5})
tickrun("round_multi_budget_exhausted_early", lambda: ws.cards_round([mkcfg("default"), mkcfg("aux"), mkcfg("zeta")]), cfg={"per_tick": 2}, sids=("default", "aux", "zeta"),
        recuse={"default": 2, "aux": 1})
tickrun("round_multi_one_sid_crashes", lambda: ws.cards_round([mkcfg("default"), mkcfg("bad"), mkcfg("zeta")]), cfg={"per_tick": 4}, sids=("default", "bad", "zeta"),
        recuse={"default": 1, "zeta": 1})
tickrun("round_multi_zero_per_tick", lambda: ws.cards_round([mkcfg("default"), mkcfg("aux")]), cfg={"per_tick": 0}, sids=("default", "aux"))
tickrun("round_multi_busy", lambda: ws.cards_round([mkcfg("default"), mkcfg("aux")]), cfg={"per_tick": 3}, sids=("default", "aux"), lock=True)

# ---- H) çalışan proje adları --------------------------------------------------------------------------------------------------
ws_real_rpn = None


def running_call(sid="default", live=None):
    world = ws._world(sid)
    return sorted(ws._running_names_for([Session(name=n, pid=1) for n in (live or [])], sw.load_projects(sid), world,
                                        remote=ws._remote_running_listing(world)))


def rn(name, live, status=None, sid="default", inst=None, **k):
    def call():
        world = ws._world(sid)
        prj = sw.load_projects(sid)
        rem = ws._remote_running_listing(world)
        return {"names": sorted(ws._running_names_for(list(ws.find_sessions(measure_cpu=False)), prj, world, remote=rem)),
                "listing": rem}
    run(name, "running", call, live=live, status=status, inst=inst, args={"sid": sid})


rn("run_no_sessions", [])
rn("run_exact_and_base", ["a1", "a3"])
rn("run_dated_suffix_resolves_project", ["a720261215", "a8_2"])
rn("run_unknown_session_adds_base_only", ["zzq3"])
rn("run_blueprint_instance_resolves", ["scratch1"], inst={"scratch1": {"blueprint": "a2"}})
rn("run_brain_session_not_a_project", ["degnekci"])
rn("run_remote_project_local_namesake_filtered", ["r1", "a1"])
rn("run_remote_running_rows_added", [], status={"ulak_31": fresh([row("r1", "/srv/r1"), row("r2", "/srv/r2", running=False)])})
rn("run_remote_stale_host_ignored", [], status={"ulak_31": fresh([row("r1", "/srv/r1")], T - 900)})
rn("run_remote_dated_row_resolves", [], status={"ulak_31": fresh([row("r320261201", "/srv/r3")])})
rn("run_remote_shell_and_local_namesake_rows", [], status={"ulak_31": fresh([dict(row("r1", "/srv/r1"), cli="shell"), row("a1", "/srv/a1")])})
rn("run_foreign_session_base_not_added", ["x1"], sid="default")
rn("run_foreign_base_is_known_project_not_added", ["zed20261201"])
rn("run_own_base_known_project_added", ["zed20261201"], sid="aux")
rn("run_aux_sid_own_and_foreign", ["x1", "a2"], sid="aux")

# ---- I) HTTP görünümleri ---------------------------------------------------------------------------------------------------------
run("http_cards_listing", "http_cards", lambda: ws.http_cards("default"), cards={"a1": dict(CA1), "a2": dict(CA1, name="eski-ad"), "zz": dict(CA1),
    "a7": None, "a8": None, "a9": None, "x1": None, "r1": None, "r2": None, "r3": None}, now=T + 3000, args={"sid": "default"})
run("http_cards_busy_flag", "http_cards", lambda: ws.http_cards("aux"), now=T + 3010, lock=True, args={"sid": "aux"})
run("http_cards_all_present", "http_cards", lambda: ws.http_cards("aux"), now=T + 3020, cards={"x1": dict(CA1), "x2": dict(CA1)}, args={"sid": "aux"})


def hr(name, data, sid="default", **k):
    run(name, "http_refresh", lambda: ws.http_cards_refresh(data, sid), args={"data": data, "sid": sid}, cfg={"sid": sid}, **k)


hr("hr_named_project", {"name": "a1"}, now=T + 3100, cards={"a1": None})
hr("hr_named_with_spaces", {"name": "  a2 "}, now=T + 3110)
hr("hr_invalid_name", {"name": "Bad Name!"}, now=T + 3120)
hr("hr_not_a_steward_project", {"name": "nonexistent"}, now=T + 3130)
hr("hr_name_of_other_sid", {"name": "x1"}, now=T + 3140)
hr("hr_busy", {"name": "a1"}, now=T + 3150, lock=True)
hr("hr_all_due", {}, now=T + 3160, cards={**{n: None for n in ("a1", "a2", "a7", "a8", "a9")}, **{n: None for n in ("r1", "r2", "r3")}},
   running={"default": ["a3"]}, status=RST(T + 3160), gets=RGETS)
hr("hr_all_due_busy", {"name": ""}, now=T + 3170, lock=True)
hr("hr_numeric_name_ignored", {"name": 0}, now=T + 3180, cards={n: FRESHCARD(n) for n in ("a1", "a2", "a7", "a8", "a9")}, running={"default": ["a3"]})
hr("hr_aux_named", {"name": "x1"}, sid="aux", now=T + 3190)

shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "seed_docs": SEED_DOCS, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
for c in cases:
    print(c["name"], json.dumps(c["res"], ensure_ascii=False)[:150], "diag", len(c["diag"]), "model", len(c["model_log"]), "files", len(c["files"]))
