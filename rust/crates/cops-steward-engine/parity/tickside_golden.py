#!/usr/bin/env python3
"""C8d dilim 40 (G1): `fixtures/tickside_golden.json` = Python `web_steward._shell_command` / `bg_shells` / `bg_shell_running` /
`long_bg_shells` (psutil yerine SAHTE süreç listesi), `_passive_scan_inner` (gerçek `_apply`) ve `_shutdown_tick_inner`
(+ gerçek `_shutdown_blockers`; `_apply` betikli) GERÇEK sonuçları: dönüş değeri, ntfy metinleri, durum dosyaları
(state/questions/ideas/log/projects), eylem çağrı günlüğü. Rust `tests/tickside_parity.rs` aynı sırayla koşar; dosya içeriği BİREBİR
eşit olmalı (`_FAIL_LOGGED` süreç belleği tek akışta taşınır). Ağ yok, saat ve rastgelelik sabit.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/tickside_golden.py`."""
import dataclasses, json, os, site, sys, types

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
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/tickside_golden.json")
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
ws._auto_detail = lambda q, paths=None: None
CHANGED = [0]
ws.web_ws.notify_status_changed = lambda: CHANGED.__setitem__(0, CHANGED[0] + 1)


class PErr(Exception):
    pass


class FakeChild:
    def __init__(self, d):
        self.d = d

    def cmdline(self):
        if self.d.get("err") == "cmdline":
            raise PErr()
        return list(self.d["argv"])

    def name(self):
        if self.d.get("err") == "name":
            raise PErr()
        return self.d["name"]

    def create_time(self):
        if self.d.get("err") == "create_time":
            raise PErr()
        return self.d["ct"]


TREE = {}


class FakeProc:
    def __init__(self, pid):
        self.pid = pid

    def children(self):
        t = TREE.get(self.pid)
        if t is None:
            raise PErr()
        return [FakeChild(d) for d in t]


ws.psutil = types.SimpleNamespace(Process=FakeProc, Error=PErr)
PIDS = {"v": {}, "err": False}


def fake_find_sessions(*a, **k):
    if PIDS["err"]:
        raise RuntimeError("scan failed")
    return [types.SimpleNamespace(name=n, pid=p) for n, p in PIDS["v"].items()]


ws.find_sessions = fake_find_sessions
CFG = {"enabled": False, "lang": "tr"}
ws.steward_config = lambda sid="default": sw.Config(mode="act", sid=sid, lang=CFG["lang"], brain_name="degnekci", enabled=CFG["enabled"])
FILES = ["state.json", "questions.json", "ideas.json", "log.jsonl", "projects.json", "jobs.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out


LAST = {}


def delta():
    """Yalnız son görüntüden DEĞİŞEN dosyalar (Rust sınaması değişmeyenleri de önceki beklenenle karşılaştırır)."""
    now = snap()
    out = {f: t for f, t in now.items() if LAST.get(f) != t}
    LAST.update(now)
    return out


for p in ("p1", "p2", "p3", "p4"):
    sw.upsert_project(p, phase="planned")
SEED = snap()
LAST.update(SEED)
SEED_N = N[0]
T = 1700000000.0

# ---- A) shell_command / bg_shells / long_bg_shells ------------------------------------------------------------------
SC_ARGV = [
    ["bash", "-c", "source /h/.claude/shell-snapshots/s.sh && eval 'sleep 10'"],
    ["bash", "-c", "source x && eval \"python3 run.py --a 'b'\" "],
    ["sh", "-c", "no eval here"],
    ["bash", "-c", "a eval b eval c d"],
    ["bash", "-c", "x && eval '" + "z" * 200 + "'"],
    ["bash", "-c", "  '''quoted'''  "],
    ["bash", "-c", "ünï && eval 'çalış öğle'"],
    [],
    ["eval", "x"],
]
shell_cmd = [{"argv": a, "out": ws._shell_command(a)} for a in SC_ARGV]


def kid(name, argv, ct, err=None):
    d = {"name": name, "argv": argv, "ct": ct}
    if err:
        d["err"] = err
    return d


SNAP = "source /h/.claude/shell-snapshots/snap-1.sh && eval "
TREE.clear()
TREE.update({
    100: [kid("bash", ["bash", "-c", SNAP + "'sleep 5000'"], T - 4000.5),
          kid("node", ["node", "mcp.js"], T - 10),
          kid("bash", ["bash", "-c", "plain"], T - 10),
          kid("zsh", ["zsh", "-c", SNAP + "'tail -f x'"], T + 50),            # ct gelecekte: yaş 0
          kid("dash", ["dash", "-c", SNAP + "'a'"], T - 100, err="create_time"),   # yaş okunamadı: 0
          kid("sh", ["sh", "-c", SNAP + "'b'"], T - 3000, err="cmdline"),          # atlanır
          kid("bash", ["bash", "-c", SNAP + "'c'"], T - 3000, err="name"),         # atlanır
          kid("sh", ["sh", "-c", SNAP + "'d'"], T - 1800.0)],
    200: [kid("node", ["node"], T - 5)],
    300: [],
})
BG_TREE = {str(k): v for k, v in TREE.items()}
bg_cases = []
for pid in (100, 200, 300, 999):
    NOW[0] = T
    bg_cases.append({"pid": pid, "now": T, "shells": [list(x) for x in ws.bg_shells(pid, T)],
                     "running": ws.bg_shell_running(pid)})
SESS = [("a", 100), ("b", 200), ("c", 0), ("d", -4), ("e", 999), ("f", 300), ("g", 100)]
long_cases = []
for min_age in (1800.0, 0.0, 4000.0, 99999.0):
    NOW[0] = T
    ss = [types.SimpleNamespace(name=n, pid=p) for n, p in SESS]
    # `long_bg_shells` yaşı `bg_shells(pid)` ile (now=time.time()) hesaplar
    long_cases.append({"min_age": min_age, "now": T, "sessions": SESS,
                       "out": [list(x) for x in ws.long_bg_shells(ss, min_age)]})

# ---- B) passive_scan --------------------------------------------------------------------------------------------------
ws._project_for_session  # noqa: B018  (gerçek)
pcases = []


def sv(name, running=True, **kw):
    return sw.SessionView(name=name, running=running, **kw)


REAL_APPLY = ws._apply


def locked_apply(*a, **k):
    raise sw.LockTimeout("x")


def passive(name, now, views, sid="default", lang="tr", locked=False):
    NOW[0] = now
    CFG["lang"] = lang
    del NOTES[:]
    CHANGED[0] = 0
    ws._apply = locked_apply if locked else REAL_APPLY
    res = ws._passive_scan_inner(sid, views=views, index=None)
    ws._apply = REAL_APPLY
    pcases.append({"name": name, "now": now, "sid": sid, "lang": lang, "locked": locked, "views": [dataclasses.asdict(v) for v in views], "res": res,
                   "notes": list(NOTES), "changed": CHANGED[0], "files": delta()})


ASK = "yapıldı.\nSTEWARD-ASK: Hangi dili seçelim?\n"
passive("ask_new", T + 10, [sv("p1", last_assistant=ASK)])
passive("ask_seen_again", T + 20, [sv("p1", last_assistant=ASK)])
passive("ask_same_text_other_digest", T + 30, [sv("p1", last_assistant=ASK + "ek satır\n")])
passive("multi_markers", T + 40, [sv("p2", last_assistant=(
    "özet\nSTEWARD-IDEA: yeni bir fikir olsun\nSTEWARD-ROUTINE: rutin mi bu?\nSTEWARD-BLOCKED: takıldım burada\n"
    "STEWARD-NEXT: sıradaki iş\nSTEWARD-ASK: ikinci soru?\nSTEWARD-DETAIL: ayrıntı metni\n"))])
passive("skipped_kinds", T + 50, [sv("p1", running=False, last_assistant="STEWARD-ASK: durmuş?\n"),
                                    sv("degnekci", last_assistant="STEWARD-ASK: beyin?\n"),
                                    sv("p3", last_assistant=""),
                                    sv("p3", last_assistant="STEWARD-ASK: boş cwd'den?\n", blueprint="p3")])
passive("adhoc_unknown_project", T + 60, [sv("zzz20261215", last_assistant="STEWARD-ASK: projesiz soru?\n")])
passive("status_line_ask_skipped", T + 70, [sv("p4", last_assistant="STEWARD-ASK: bir durum cümlesi\n")])
# STEWARD-JOB kapısı (`_job_marker_gate`) `apply` katmanında (job_gate_parity); burada kayıt eylemi yok
passive("noop_empty", T + 90, [])
passive("en_lang", T + 100, [sv("p1", last_assistant="STEWARD-ASK: Which one to pick?\n")], lang="en")
# P2-09: depo kilitliyken düşen kayıt eylemi günlükte kalır, sonraki tarama yeniden oynatır; beşinci denemede bırakılır
passive("locked_keeps_journal", T + 101, [sv("p2", last_assistant="STEWARD-ASK: kilitliyken soruldu?\nSTEWARD-IDEA: kilitliyken fikir\n")], locked=True)
passive("replayed_next_scan", T + 102, [])
passive("locked_again", T + 103, [sv("p2", last_assistant="STEWARD-ASK: hiç yazılamayan soru?\n")], locked=True)
for i in range(4):
    passive(f"locked_replay_{i}", T + 104 + i, [], locked=True)
passive("aux_no_projects", T + 110, [sv("p1", last_assistant="STEWARD-ASK: x?\n")], sid="aux")

# ---- C) shutdown_tick -------------------------------------------------------------------------------------------------
scases = []
APPLY_LOG = []
RESMAP = {}
CALL_N = {}


def fake_apply(a, cfg, projects, world=None, rt=None):
    APPLY_LOG.append([a.kind, a.name, a.reason])
    return dict(RESMAP.get(f"{a.kind}:{a.name}", {"ok": True}))


ws._apply = fake_apply


def set_state(shutdown, extra=None):
    st = {}
    if shutdown is not None:
        st["shutdown"] = shutdown
    st.update(extra or {})
    sw.save_state(st)


def sd_case(name, now, views, *, enabled=False, lang="tr", res=None, jobs=None, tree=None, pids=None, pids_err=False, reset_sd=None,
            phases=None, raw_state=None):
    """`reset_sd`: önce `state["shutdown"]`ı bu değere kur (None = önceki durumdan sürdür)."""
    NOW[0] = now
    CFG["enabled"] = enabled
    CFG["lang"] = lang
    for n, ph in (phases or {}).items():
        sw.upsert_project(n, phase=ph)
    if reset_sd is not None:
        set_state(reset_sd)
    if raw_state is not None:
        set_state(None, raw_state)
    if jobs is not None:
        sw._save_json(sw._pp(None).jobs, jobs)
    TREE.clear()
    TREE.update({int(k): v for k, v in (tree or {}).items()})
    PIDS["v"] = dict(pids or {})
    PIDS["err"] = pids_err
    RESMAP.clear()
    RESMAP.update(res or {})
    del APPLY_LOG[:]
    del NOTES[:]
    CHANGED[0] = 0
    pre = {"state.json": open(os.path.join(STEW, "state.json"), encoding="utf-8").read() if os.path.exists(os.path.join(STEW, "state.json")) else "",
           "projects.json": open(os.path.join(STEW, "projects.json"), encoding="utf-8").read()}
    if jobs is not None:
        pre["jobs.json"] = open(os.path.join(STEW, "jobs.json"), encoding="utf-8").read()
    out = ws._shutdown_tick_inner("default", views)
    scases.append({"name": name, "now": now, "enabled": enabled, "lang": lang, "views": [dataclasses.asdict(v) for v in views],
                   "res": res or {}, "tree": tree or {}, "pids": pids or {}, "pids_err": pids_err, "pre": pre, "out": out,
                   "applied": list(APPLY_LOG), "notes": list(NOTES), "changed": CHANGED[0], "files": delta()})


def quiet(name, **kw):
    d = dict(last_activity=T - 1000, busy=False)
    d.update(kw)
    return sv(name, **d)


OPEN_JOB = [{"id": 1, "service": "varaka", "project": "p2", "state": "running"},
            {"id": 2, "service": "varaka", "project": "p1", "state": "done"},
            {"id": 3, "service": "varaka", "project": "", "state": "queued"},
            {"id": 4, "service": "varaka", "project": "p3", "state": "awaiting_approval"}]
sd_case("no_shutdown_none", T, [quiet("p1")])
sd_case("done_already_none", T + 1, [quiet("p1")], reset_sd={"started": T, "items": {}, "done": T})
sd_case("cancelled_when_enabled", T + 2, [quiet("p1")], enabled=True, reset_sd={"started": T, "items": {}})
sd_case("init_waits_and_handover", T + 10, [quiet("p1"), quiet("p2"), quiet("p3"), quiet("p4"), sv("degnekci", last_activity=T - 1000, busy=False),
                                            sv("p3x", running=False)],
        reset_sd={"started": T, "items": {}}, jobs=OPEN_JOB, pids={"p4": 400, "p1": 100}, tree={400: [kid("bash", ["bash", "-c", SNAP + "'sleep 99'"], T - 5)], 100: []})
sd_case("blocked_p2_p3_p4_stay", T + 20, [quiet("p1", last_assistant="READY FOR HANDOVER"), quiet("p2"), quiet("p3"), quiet("p4")],
        jobs=OPEN_JOB, pids={"p4": 400}, tree={400: [kid("bash", ["bash", "-c", SNAP + "'sleep 99'"], T - 5)]})
sd_case("p1_ready_stop", T + 30, [quiet("p1", last_assistant="devir tamam\nREADY FOR HANDOVER\n", last_activity=T + 25), quiet("p2"), quiet("p3"), quiet("p4")],
        jobs=OPEN_JOB, pids={"p4": 400}, tree={400: [kid("bash", ["bash", "-c", SNAP + "'sleep 99'"], T - 5)]})
sd_case("jobs_closed_shell_gone_ho", T + 40, [sv("p2", last_activity=T - 1000, busy=False), quiet("p3"), quiet("p4")], jobs=[],
        pids={"p4": 400}, tree={})
sd_case("pids_error_still_ok", T + 50, [quiet("p2"), quiet("p3"), quiet("p4", last_assistant="READY FOR HANDOVER", last_activity=T + 45)],
        pids_err=True)
sd_case("remote_host_view_no_shell", T + 60, [quiet("p2", host="ulak_31"), quiet("p3")], pids={"p2": 100, "p3": 100},
        tree={100: [kid("bash", ["bash", "-c", SNAP + "'x'"], T)]}, jobs=[], reset_sd={"started": T + 60, "items": {}})
# başarısız eylemler: yeniden deneme + ho_failed + destructive_budget
sd_case("fail_retry_setup", T + 100, [quiet("p1")], reset_sd={"started": T + 100, "items": {}})
for i in range(1, 7):
    sd_case(f"fail_retry_{i}", T + 100 + i * 200, [quiet("p1", last_assistant="READY FOR HANDOVER", last_activity=T + 100 + i * 200 - 50)],
            res={"handover:p1": {"ok": False, "error": "boom"}, "stop:p1": {"ok": False, "error": "boom"}})
sd_case("budget_setup", T + 2000, [quiet("p1")], reset_sd={"started": T + 2000, "items": {}})
sd_case("budget_deferred", T + 2010, [quiet("p1")], res={"handover:p1": {"ok": False, "code": "destructive_budget", "error": "b"}})
sd_case("budget_recovers", T + 2020, [quiet("p1")])
# busy_left (zaman aşımı) ve tam kapatma bitişi
sd_case("timeout_setup", T + 3000, [sv("p1", busy=True, last_activity=T + 2999)], reset_sd={"started": T + 3000, "items": {}})
sd_case("timeout_busy_left_done", T + 3000 + sw.SHUTDOWN_WAIT_MAX_SECONDS + 5, [sv("p1", busy=True, last_activity=T + 3000 + sw.SHUTDOWN_WAIT_MAX_SECONDS)])
# kısmi kapatma (only): döngü açık kalır, left_paused + AÇIK kalan bildirimi
sd_case("only_setup", T + 5000, [sv("p1", busy=True, last_activity=T + 4999), quiet("p2")], enabled=True, phases={"p1": "paused", "p2": "planned"},
        reset_sd={"started": T + 5000, "items": {}, "only": ["p1"], "prev_phase": {"p1": "planned"}})
sd_case("only_done_tr", T + 5000 + sw.SHUTDOWN_WAIT_MAX_SECONDS + 5, [sv("p1", busy=True, last_activity=T + 5000 + sw.SHUTDOWN_WAIT_MAX_SECONDS), quiet("p2")], enabled=True)
sd_case("only_setup_en", T + 9000, [sv("p1", busy=True, last_activity=T + 8999), sv("p2", busy=True, last_activity=T + 8999)], enabled=True,
        phases={"p1": "paused", "p2": "planned"}, lang="en",
        reset_sd={"started": T + 9000, "items": {}, "only": ["p1", "p2", "ghost"], "prev_phase": {}})
sd_case("only_done_en", T + 9000 + sw.SHUTDOWN_WAIT_MAX_SECONDS + 5, [sv("p1", busy=True, last_activity=T + 9000 + sw.SHUTDOWN_WAIT_MAX_SECONDS),
                                                                    sv("p2", busy=True, last_activity=T + 9000 + sw.SHUTDOWN_WAIT_MAX_SECONDS)], enabled=True, lang="en")
sd_case("keep_mode_kept", T + 12000, [quiet("p1")], reset_sd={"started": T + 12000, "items": {}, "modes": {"p1": "keep"}})
sd_case("keep_mode_ready", T + 12010, [quiet("p1", last_assistant="READY FOR HANDOVER", last_activity=T + 12009)])
sd_case("keep_mode_final", T + 12020, [quiet("p1")])
# oturum ortadan kalkınca: wait -> gone
sd_case("gone_setup", T + 15000, [quiet("p3", busy=True)], reset_sd={"started": T + 15000, "items": {}})
sd_case("gone_done", T + 15010, [])

# ---- D) _quota_skip_waiting -------------------------------------------------------------------------------------------
qcases = []
for i, v in enumerate([sv("p1", waiting_for="permission"), sv("p1x", waiting_for="input", host="ulak_31"), sv("p9", waiting_for="")]):
    NOW[0] = T + 20000 + i
    ws._quota_skip_waiting("default", v)
    qcases.append({"now": T + 20000 + i, "view": dataclasses.asdict(v), "files": delta()})

json.dump({"seed": SEED, "seed_n": SEED_N, "shell_command": shell_cmd, "bg_tree": BG_TREE, "bg": bg_cases, "long": long_cases, "passive": pcases,
           "shutdown": scases, "quota_skip": qcases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(shell_cmd), len(bg_cases), len(long_cases), len(pcases), len(scases), len(qcases))
print([(c["name"], c["out"]) for c in scases])
print([(c["name"], c["res"]) for c in pcases])
