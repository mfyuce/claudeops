#!/usr/bin/env python3
"""C8a dilimi `compose`: `web_steward._tick_once_inner`in planlama zincirinin (`steward_lock` altındaki 4. adım:
`plan_tick` -> `start_decision_event` -> iş/ders iletimi -> keepwarm -> `iş yok` -> ilerletme -> boşta ucli/claude ->
`observe_filter` -> `loop_guard` -> `explain_idle_all` -> `act_journal`) beklenen çıktıları GERÇEK Python'dan.

Gerçek `tick_once` koşar (`test_steward_engine_multi.TestEngineGolden` düzeni: `_Tmp` yalıtımı, `steward_config`,
`_collect_views`, `_apply`, saat ve `_maintain_owned` değiştirilir); zincirin GİRDİLERİ ve ÇIKTILARI sarmalarla
yakalanır: `plan_tick` çağrısında görünümler, planlama kopyası, önceki state, etkin ayar, dünya, diskteki sorular/işler
ve `_DIALOG_STUCK`/`_SEND_FAILS`; üreticilerden (`_open_work_of` ...) geri çağrı tabloları (yalnız zincir penceresinde
yapılan çağrılar); `_lessons`, `_advance_candidates`, `_close_ctx` dönüşleri; pencere içindeki `log_event` çağrıları;
pencereyi kapatan ilk `save_state` (kaydedilen state); `_apply`a giden eylemler ve `_remember_dry`a giden kuru eylemler;
`ctx.idle_why`. Zincir istisna verirse state kaydedilmez (vektörde `error`). Zincirden ÖNCE düşen tick vektör olmaz.

Sahneler: (1) altın tick (`py/tests/steward_golden_tick.json`, 3 yapılandırma x 3 tick; Python çıktısının altın kayda
eşitliği burada da denetlenir, `golden_index` Rust testinin altın dosyayla doğrudan karşılaştırması içindir);
(2) tohumlu rastgele sahneler (3 tick'lik zincirler, state diskte tick'ten tick'e geçer): kip act/observe, keepwarm/
zincir kapatma/`iş yok`/boşta ucli/claude kipleri off/dry/act, drain, ders hedefi, varaka işleri, ilerletme adayları,
`_close_ctx` hatası, sorular (açık, cevaplı, dosya sorusu, rutin), diyalogda takılı oturum, bozuk tipli state alanları.
Ayrıca `_journal_entries` vektörleri (kaydedilen eylemler + elle Unicode/ondalık yüklü eylemler) ve sabitler.
Çıktı `fixtures/c8a/web_steward.<ad>.jsonl.gz`; yalnız `OWN` dosyaları silinip yazılır. Ağ ve `~/.claude` yok
(`env.isolate`; varaka yoklaması `jobs_tick` kapalı). Kullanım: `python3 -I parity/c8a_compose.py`.
"""
import collections, contextlib, copy, dataclasses, gzip, json, os, random, site, sys, unittest
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
sys.path.insert(0, os.path.join(env.PY, "tests"))
if sys.flags.isolated:     # `-I` kullanıcı paketlerini dışlar; test kitaplığının bağımlılıkları (websockets) oradadır
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
sys.argv = ["python3 -m unittest"]                          # claudeops'un test altı korumaları devrede olsun
from claudeops import steward as sw, steward_jobs as sj, steward_lessons as sl  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
import test_steward_multi as tm  # noqa: E402
from steward_testlib import _Tmp  # noqa: E402

PREFIX = "web_steward."
OWN = ["compose_golden", "compose_tick", "compose_consts", "_journal_entries"]
LIMIT = {"compose_tick": 450, "_journal_entries": 400}
OUT, SEEN, STATS = {}, set(), collections.Counter()
STRIP = ("loop_guard", "outcome_pending", "no_work_close", "no_work_report")   # TestEngineGolden'ın attığı anahtarlar


def enc(v):
    if dataclasses.is_dataclass(v) and not isinstance(v, type):
        return {f.name: enc(getattr(v, f.name)) for f in dataclasses.fields(v)}
    if isinstance(v, dict):
        return {str(k): enc(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [enc(x) for x in v]
    if isinstance(v, (set, frozenset)):
        return sorted(enc(x) for x in v)
    return v


def snap(v):
    """O anki değerin derin kopyası (JSON biçiminde)."""
    return json.loads(json.dumps(enc(v), ensure_ascii=False, allow_nan=False, default=str))


def act(a):
    return [a.kind, a.name, a.reason, snap(a.payload)]


def emit(name, rec):
    assert name in OWN, name
    line = json.dumps(rec, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)


# ── kayıt: zincir penceresi (plan_tick çağrısı -> ilk save_state) ──
class Rec:
    def __init__(self):
        self.armed = False
        self.reset()

    def reset(self):
        self.window = False
        self.args = None
        self.projects = None
        self.callbacks = {}
        self.logs = []
        self.saved = None
        self.applied, self.applied_objs, self.dry = [], [], []
        self.lessons = self.advance = self.close_ctx = None


R = Rec()
SCENE = {}          # sahnenin geri çağrı tabloları / girdileri; yoksa GERÇEK işlev
ORIG = {n: getattr(sw, n) for n in ("plan_tick", "log_event", "save_state")}
ORIG_WS = {n: getattr(ws, n) for n in ("_open_work_of", "_open_tbd_of", "_claim_check_of", "_todo_sha_of",
                                        "_ready_check_of", "_open_work_gated_of", "_open_work_close_of", "_owner_todo_of", "_oldest_open_of",
                                        "_lessons", "_advance_candidates", "_close_ctx", "_remember_dry")}
ORIG_LOAD_JOBS = sj.load_jobs


def note(kind, key, val):
    if not R.window:
        return
    tab = R.callbacks.setdefault(kind, {})
    k = json.dumps(key, ensure_ascii=False)
    v = snap(val)
    assert k not in tab or tab[k][1] == v, (kind, key, tab[k][1], v)      # tick içinde belirlenimli
    tab[k] = [key, v]


def factory(name):
    def make(*a, **kw):
        if name == "_open_work_of":
            kind = "open_work_real" if (kw.get("skip_cila") or (len(a) > 1 and a[1])) else "open_work"
            R.projects = a[0]
        else:
            kind = name[1:-3]          # `_open_tbd_of` -> `open_tbd`
        real = ORIG_WS[name](*a, **kw)
        table = SCENE.get(kind)

        def call(*args):
            if kind == "ready_check":
                key = [{"name": args[0].name}, list(args[1])]
            else:
                key = [args[0]]
            if table is not None and kind != "ready_check":
                val = table.get(args[0], table.get("*"))
            else:
                try:
                    val = real(*args)
                except Exception:
                    note(kind, key, None)      # istisna: vektörde null (Rust `None` = bilinmiyor)
                    raise
            note(kind, key, val)
            return val
        return call
    return make


def plan_tick_rec(views, projects, state, cfg, now, questions, ideas, **kw):
    if R.armed and R.args is None:
        paths = ws._ctx("default").paths
        R.args = snap({"views": views, "planning": projects, "state": state, "cfg": cfg, "now": now,
                       "questions": sw.load_questions(paths), "ideas": ideas, "world": kw.get("world"),
                       "jobs": sj.load_jobs(paths), "dialog_stuck": dict(ws._DIALOG_STUCK),
                       "send_fail": dict(ws._SEND_FAILS)})
        R.args["projects"] = snap(R.projects if R.projects is not None else projects)
        R.window = True
    return ORIG["plan_tick"](views, projects, state, cfg, now, questions, ideas, **kw)


def log_rec(event, *, paths=None, **data):
    if R.window:
        R.logs.append([event, snap(data)])
    return ORIG["log_event"](event, paths=paths, **data)


def save_rec(state, paths=None):
    if R.window:
        R.saved = snap(state)
        R.window = False
    return ORIG["save_state"](state, paths)


def lessons_rec(cfg, **kw):
    v = SCENE["lessons"] if "lessons" in SCENE else ORIG_WS["_lessons"](cfg, **kw)
    if R.window:
        R.lessons = snap(v)
    return copy.deepcopy(v)


def advance_rec(cfg, **kw):
    v = SCENE["advance"] if "advance" in SCENE else ORIG_WS["_advance_candidates"](cfg, **kw)
    if R.window:
        R.advance = snap(v)
    return copy.deepcopy(v)


def close_rec(cfg, paths):
    v = copy.deepcopy(SCENE["close_ctx"]) if "close_ctx" in SCENE else ORIG_WS["_close_ctx"](cfg, paths)
    if R.window:
        R.close_ctx = snap(v)
    return v


def load_jobs_rec(paths=None):
    return copy.deepcopy(SCENE["jobs"]) if "jobs" in SCENE else ORIG_LOAD_JOBS(paths)


def apply_rec(a, c, p, w=None, **kw):
    if R.armed:
        R.applied.append(act(a))
        R.applied_objs.append(a)
    return {"ok": True}


def dry_rec(a, ctx=None, host=""):
    if R.armed:
        R.dry.append(act(a))
    return ORIG_WS["_remember_dry"](a, ctx, host=host)


ORIG_DIAG = ws.diag_log


def diag_rec(event, *a, **kw):
    if event == "steward_tick_crashed":      # zincir istisnası: pencere kapanır (sonraki olaylar zincirin değil)
        R.window = False
    return ORIG_DIAG(event, *a, **kw)


def patches():
    es = contextlib.ExitStack()
    for n, f in (("plan_tick", plan_tick_rec), ("log_event", log_rec), ("save_state", save_rec)):
        es.enter_context(mock.patch.object(sw, n, f))
    for n in ("_open_work_of", "_open_tbd_of", "_claim_check_of", "_todo_sha_of", "_ready_check_of",
              "_open_work_gated_of", "_open_work_close_of", "_owner_todo_of", "_oldest_open_of"):
        es.enter_context(mock.patch.object(ws, n, factory(n)))
    for n, f in (("_lessons", lessons_rec), ("_advance_candidates", advance_rec), ("_close_ctx", close_rec),
                 ("_apply", apply_rec), ("_remember_dry", dry_rec), ("maybe_pending_digest", lambda c, n: False),
                 ("_maintain_owned", lambda v, p, w, *a: w), ("jobs_tick", lambda c: None), ("diag_log", diag_rec)):
        es.enter_context(mock.patch.object(ws, n, f))
    es.enter_context(mock.patch.object(sj, "load_jobs", load_jobs_rec))
    es.enter_context(mock.patch.object(ws.web_ws, "notify_status_changed", lambda: None))
    return es


def tick(cfg, views, now):
    """Gerçek `tick_once`; dönen: vektör (zincirden önce düştüyse None) ve tick sonucu."""
    R.reset()
    R.armed = True
    ws._ctx("default").idle_why = None
    try:
        with mock.patch.object(ws, "steward_config", lambda sid="default": cfg), \
                mock.patch.object(ws, "_collect_views", lambda c, **kw: copy.deepcopy(views)), \
                mock.patch.object(ws.time, "time", lambda: now):
            res = ws.tick_once("manual", cards=False)
    finally:
        R.armed = False
    if R.args is None:
        STATS["skip:prechain"] += 1
        return None, res
    args = dict(R.args, lessons=R.lessons if R.lessons is not None else [],
                advance=R.advance if R.advance is not None else [], close_ctx=R.close_ctx)
    cbs = {k: list(t.values()) for k, t in sorted(R.callbacks.items())}
    error = R.saved is None
    why = ws._ctx("default").idle_why
    ret = {"actions": [] if error else R.applied, "dry": [] if error else R.dry, "state": R.saved,
           "logs": R.logs, "idle_why": None if error or not why else snap(why.get("by")), "error": error}
    tally(ret, args)
    for_journal(R.applied_objs, now)
    return {"args": args, "callbacks": cbs, "ret": ret, "now": now}, res


def tally(ret, args):
    STATS["ticks"] += 1
    if ret["error"]:
        STATS["error"] += 1
        return
    if ret["dry"]:
        STATS["dry"] += 1
    if args["cfg"]["mode"] == "observe":
        STATS["mode:observe"] += 1
    for k in {a[0] for a in ret["actions"]}:
        STATS["act:" + k] += 1
    for e in {e[0] for e in ret["logs"]}:
        STATS["log:" + e] += 1
    if ret["state"].get("act_journal"):
        STATS["journal"] += 1
    if args["close_ctx"] is not None:
        STATS["close_ctx:called"] += 1
    if ret["idle_why"] is None:
        STATS["idle_why:none"] += 1


def for_journal(actions, now):
    if actions:
        emit("_journal_entries", {"args": {"actions": [act(a) for a in actions], "now": now},
                                  "ret": snap(ws._journal_entries(actions, now)), "now": now})


# ── sahneler ──
NAMES = ["p", "q", "cli", "z"]
TEXTS = ["", "çalışıyorum", "Hepsi bitti.\nSTEWARD-NEXT: yok", "Sahipte, bekliyorum.\nSTEWARD-NEXT: yok",
         "Bitti.\nSTEWARD-NEXT: testleri yaz", "STEWARD-ASK: Hangi sürüm?", "STEWARD-IDEA: yeni bir araç",
         "STEWARD-ROUTINE: Opus ne zaman açılsın?", "STEWARD-BLOCKED: PDF yok", "devir\nREADY FOR HANDOVER",
         "STEWARD-DONE-CONFIRMED: abc1234 kalan açık iş 0, kanıt", "STEWARD-PLAN-READY\nSTEWARD-ASK: onay?"]
BAD = [("done_confirm", {"p": "x"}), ("pause_close", "abc"), ("blocked_tours", {"q": "x"}), ("skip_seen", 5),
       ("keepwarm", 5), ("claude_idle", "x"), ("lessons_sent", 3), ("no_work_paused", [1]),
       ("last_directive_at", "ab"), ("project_next", 7), ("act_journal", 5)]


def rview(r, name, now):
    idle = r.choice([1, 20, 45, 54, 90, 400])
    return sw.SessionView(name=name, running=r.random() < 0.95, cwd="/w", cli=r.choice(["claude"] * 3 + ["ucli"]),
                          busy=r.choice([False, False, False, True, None]), tmux=r.random() < 0.9,
                          started_at=now - 6 * 3600, last_activity=now - idle * 60,
                          history_size=r.choice([50, 400, 1990]), last_assistant=r.choice(TEXTS),
                          context_tokens=r.choice([None, 40_000, 300_000, 900_000]))


def rcfg(r):
    c = tm._cfg(max_active=r.choice([2, 4, 6]), tour_minutes=1)
    c.mode = r.choice(["act", "act", "observe"])
    for k in ("keepwarm", "no_work_close", "ucli_idle", "claude_idle"):
        setattr(c, k, r.choice(["off", "dry", "act"]))
    c.keepwarm_chain_close = r.choice(["dry", "act"])
    c.lessons_project = r.choice(["", "off", "cli", "p"])
    c.drain = r.random() < 0.1
    return c


def rscene(r, t):
    P, Q = sw.Project, sw.Question
    projects = {"p": P(name="p", phase="planned", cadence_minutes=0),
                "q": P(name="q", phase="planned", priority=2, cadence_minutes=60, notes="sıradaki: testleri yaz"),
                "cli": P(name="cli", phase="planned", cadence_minutes=30, last_visit=t - 7200),
                "z": P(name="z", phase=r.choice(["paused", "planned", "done"]), cadence_minutes=0)}
    qs = []
    if r.random() < 0.4:
        qs.append(Q(id="s1", project="p", text="p?", created_at=t - 500, status="answered", answer="evet",
                    answered_at=t - 100, source="p"))
    if r.random() < 0.3:
        qs.append(Q(id="s2", project="q", text="q?", created_at=t - 900, source="q"))
    if r.random() < 0.2:
        qs.append(Q(id="s3", project="cli", text="dosya?", created_at=t - 900, source="tbd-file:Q1"))
    if r.random() < 0.2:
        qs.append(Q(id="s4", project="z", text="rutin?", created_at=t - 900, routine=True, source="z"))
    if r.random() < 0.15:
        qs.append(Q(id="s5", project="cli", text="iletilemedi", created_at=t - 900, status="answered", answer="A",
                    answered_at=t - 50, source="cli", undeliverable="closed"))
    ideas = [sw.Idea(id="i1", text="fikir", created_at=t - 100)] if r.random() < 0.3 else []
    state = {}
    if r.random() < 0.3:
        state["ho_pending"] = {"oldgone": t - 99999}
    if r.random() < 0.1:
        k, v = r.choice(BAD)
        state[k] = v
    scene = {}
    if r.random() < 0.5:
        scene["jobs"] = [{"id": 100 + i, "service": "varaka", "project": r.choice(["p", "q", "yok"]),
                          "requester": "p", "kind": "noop",
                          "state": r.choice(["done", "awaiting_approval", "running", "failed"]),
                          "created_at": t - 100 - i, "last_polled": 0.0, "delivered": False, "idempotency_key": "k",
                          "result_summary": "özet", "notified": [], "attempts": 0} for i in range(r.choice([1, 2]))]
    if r.random() < 0.5:
        scene["lessons"] = [(sl.line_hash(ln), ln) for ln in ("- ucli: önce testi koş", "- ucli: kısa yaz")]
    if r.random() < 0.35:
        scene["advance"] = [{"id": f"p:a:R-{i}", "project": r.choice(["p", "cli", "q"]), "severity": r.choice(["P1", "P2"]),
                             "where": "a.py:1", "title": "t", "todo": r.choice(["open", "open", "done"])}
                            for i in range(r.choice([1, 2]))]
    u = r.random()
    if u < 0.12:
        scene["close_ctx"] = {"open_q": set(), "open_q_since": {}, "answer_pending": {}, "review": {}, "jobs": set(),
                              "errors": ["questions:OSError()", "jobs:x", "a", "b"][:r.choice([1, 4])]}
    elif u < 0.5:
        scene["close_ctx"] = {"open_q": {"q"} if r.random() < 0.3 else set(), "open_q_since": {"q": t - 900},
                              "answer_pending": {"p": "s1"} if r.random() < 0.3 else {},
                              "review": {"cli": "bulgu:verified"} if r.random() < 0.3 else {},
                              "jobs": {"p"} if r.random() < 0.3 else set(), "errors": []}
    for kind, vals in (("open_work_gated", [0, 0, 2, None]), ("open_work_close", [0, 0, 2, None]), ("open_work", [0, 2, None]),
                       ("open_work_real", [0, 2, None]), ("open_tbd", [0, 1]), ("owner_todo", [0, 0, 1]),
                       ("oldest_open", ["", "en eski iş"]), ("claim_check", [[], [], ["not çelişkisi"]])):
        if r.random() < 0.8:
            scene[kind] = {n: r.choice(vals) for n in NAMES + ["*"]}
    dialog = {"p": {"kind": "permission", "head": "Allow?", "since": t - 600, "notified_at": 0.0}} \
        if r.random() < 0.15 else {}
    return projects, qs, ideas, state, scene, dialog


class Gen(_Tmp):
    def test_generate(self):
        with patches():
            self.golden()
            self.random_scenes()

    def golden(self):
        ws._reset_contexts()
        out, i = [], 0
        SCENE.clear()
        for ck in tm.GOLDEN_CFGS:
            cfg = dataclasses.replace(tm._cfg(**ck), mode="act")
            sw.save_projects(tm._golden_projects())
            sw.save_questions(tm._golden_questions())
            sw.save_ideas(tm._golden_ideas())
            ORIG["save_state"]({"ho_pending": {"oldgone": tm.T0 - 99999}})
            for step in range(3):
                now = tm.T0 + step * 1200
                vec, res = tick(cfg, tm._golden_views(step), now)
                self.assertTrue(res["ok"], res)
                self.assertIsNotNone(vec)
                vec["args"]["golden_index"] = i
                emit("compose_golden", vec)
                st = {k: v for k, v in sw.load_state().items() if k not in STRIP}
                out.append(tm._ser(R.applied_objs, st))
                i += 1
        self.assertEqual(out, tm._golden_world(), "Python tick'i altın kayda eşit değil")
        STATS["golden"] += i

    def random_scenes(self):
        r = random.Random(20261208)
        for n in range(150):
            ws._reset_contexts()
            ws._DIALOG_STUCK.clear()
            ws._SEND_FAILS.clear()
            t = 1_800_000_000.0 + n * 86400
            projects, qs, ideas, state, scene, dialog = rscene(r, t)
            SCENE.clear()
            SCENE.update(scene)
            ws._DIALOG_STUCK.update(dialog)
            if r.random() < 0.1:
                ws._SEND_FAILS["q"] = {"n": 3, "since": t - 300, "notified_at": 0.0, "error": "x"}
            cfg = rcfg(r)
            sw.save_projects(projects)
            sw.save_questions(qs)
            sw.save_ideas(ideas)
            ORIG["save_state"](state)
            names = NAMES + ["degnekci", "x"]
            for step in range(3):
                now = t + step * 1200 + r.choice([0, 7])
                views = [rview(r, nm, now) for nm in names if r.random() < 0.8]
                vec, _ = tick(cfg, views, now)
                if vec is not None:
                    emit("compose_tick", vec)
        SCENE.clear()
        ws._DIALOG_STUCK.clear()
        ws._SEND_FAILS.clear()


def journal_edges():
    A = sw.Action
    now = 1_800_000_000.25
    rows = [[], [A("start", "p", "due", {})],
            [A("idea", "a", "STEWARD-IDEA", {"text": "ç ğ ı 🙂", "f": 1.5, "n": [1, {"b": 2, "a": None}], "e": "\n\x01\"\\"})],
            [A("ask_user", "q", "STEWARD-ASK", {"project": "q", "text": "x?", "detail": "d", "z": -0.0, "big": 1e16})],
            [A("set_phase", "z", "", {"phase": "done"}), A("close_stale_answer", "z", "r", {"ids": ["q1", "q2"]}),
             A("close_negative_answer", "z", "r", {}), A("directive", "z", "r", {"text": "y"})]]
    for acts in rows:
        for_journal(acts, now)
        if not acts:
            emit("_journal_entries", {"args": {"actions": [], "now": now}, "ret": [], "now": now})


emit("compose_consts", {"args": {}, "ret": {"JOURNAL_KINDS": list(ws._JOURNAL_KINDS)}, "now": 0.0})
journal_edges()
result = unittest.TextTestRunner(verbosity=0).run(unittest.TestSuite([Gen("test_generate")]))
if not result.wasSuccessful():
    sys.exit("üretici testi başarısız")

need = ["golden", "ticks", "error", "dry", "mode:observe", "journal", "log:start_decision", "log:no_work_ctx_error",
        "close_ctx:called", "act:ask_user"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")
assert set(OUT) == set(OWN), sorted(set(OWN) ^ set(OUT))

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for name in OWN:
    old = os.path.join(dst, PREFIX + name + ".jsonl.gz")
    if os.path.exists(old):
        os.remove(old)
for name, lines in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw, \
            gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in lines).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
