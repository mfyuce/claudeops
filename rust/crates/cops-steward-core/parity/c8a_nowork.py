#!/usr/bin/env python3
"""C8a dilimi `nowork`: `py/claudeops/steward_nowork.py` işlevlerinin beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş girdi, kip kapısı, eksik ve bozuk tipli state alanları, boşta/soru/bayat
bulgu eşikleri), Python testlerinin (`test_steward_nowork`) sahneleri, tohumlu rastgele sahneler ve state'i tick'ten tick'e
taşıyan zincirler. Çıktı `fixtures/c8a/steward_nowork.<işlev>.jsonl.gz` (satır biçimi `harness::Case`: args, ret, now,
callbacks; geri çağrı tablosu `{proje: sonuç}`, `"raise"` = istisna, vektörde null). Yalnız bu önekteki dosyalar silinip
yeniden yazılır. Ağ ve `~/.claude` yok (`env.isolate`); çıktı belirlenimli. Kullanım: `python3 -I parity/c8a_nowork.py`.
"""
import collections, dataclasses, glob, gzip, json, os, random, sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
from claudeops import steward as sw, steward_nowork as snw  # noqa: E402

PREFIX = "steward_nowork."
NOW = 1_800_000_000.0
DEF_CFG = dataclasses.asdict(sw.Config())
LIMIT = {"check_session": 6000, "verified_is_stale": 400, "verified_stuck_reason": 600}
OUT, SEEN, STATS = {}, set(), collections.Counter()


class Unregistered(BaseException):
    """Tabloda olmayan geri çağrı: üretici HATASI (vektöre girmez; `except Exception` onu yakalamaz)."""


def enc(v):
    if dataclasses.is_dataclass(v):
        return {k: enc(x) for k, x in dataclasses.asdict(v).items()}
    if isinstance(v, dict):
        return {k: enc(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [enc(x) for x in v]
    if isinstance(v, (set, frozenset)):
        return sorted(enc(x) for x in v)
    return v


def cfg_enc(c):
    """Config yalnız varsayılandan farklı alanlarıyla (Rust `#[serde(default)]`; varsayılanları `gen.py` eşitler)."""
    return {k: enc(x) for k, x in dataclasses.asdict(c).items() if x != DEF_CFG[k]}


def add(name, args, fn, callbacks=None):
    """`args`: Python parametre adlarıyla kayıt; `fn(live)` gerçek çağrı. Python istisnası da vektördür (Rust `Err`)."""
    before = json.loads(json.dumps(enc(args), allow_nan=False))
    live, logs = {}, {}
    for p, table in (callbacks or {}).items():
        def call(key, table=table, p=p):
            if key not in table:
                raise Unregistered(f"{p}({key!r})")
            if table[key] == "raise":
                raise RuntimeError("geri çağrı")
            return table[key]
        live[p] = call
        logs[p] = [[[k], None if v == "raise" else v] for k, v in table.items()]
    try:
        ret = fn(live)
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)}
    rec = {"args": before, "ret": enc(ret), "now": NOW}
    if logs:
        rec["callbacks"] = logs
    line = json.dumps(rec, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


# ── sarmalar: çağrı + vektör + dal sayımı ──
def tally_plan(ret, c):
    if isinstance(ret, dict):
        STATS["plan:error"] += 1
        return
    acts, st = ret
    if not acts:
        STATS["plan:none"] += 1
    queued = c.no_work_close == "act" and c.mode != "observe"
    for a in acts:
        STATS["plan:" + ("inactive" if a.payload["inactive"] else "active") + (":ho" if queued else ":dry")] += 1
    if c.no_work_close in ("dry", "act") and not c.drain:
        names = {a.name for a in acts}
        STATS["plan:decided"] += sum(1 for n, r in (st.get("no_work_report") or {}).items() if r.get("close") and n not in names)


def tally_check(ret, v, proj, ctx):
    if "__error__" in ret:
        STATS["check:error"] += 1
        return
    STATS["why:" + (ret["why"].split(":")[0] or "close")] += 1
    if ret["why"].startswith("no_review_item:"):
        STATS["why:review_reason"] += 1
    if ret["close"] and v.project in (ctx.get("open_q") or ()):
        STATS["check:aged_close"] += 1
    if ret["close"] and ret["inactive"]:
        STATS["check:inactive_close"] += 1
    if (ret["close"] and sw.owner_wait(v.last_assistant) and not (proj is not None and proj.only_task)
            and v.project not in (ctx.get("open_q") or ())):
        STATS["check:nudge_silenced"] += 1


def tally_reopen(ret):
    if isinstance(ret, dict):
        STATS["reopen:error"] += 1
        return
    if not ret:
        STATS["reopen:none"] += 1
    for a in ret:
        STATS["reopen:" + a.payload["trigger"].split(":")[0]] += 1


def plan(views, projects=None, state=None, c=None, ctx=None, now=NOW, planned=(), world=None, open_work=None, default_ctx=True):
    """`ctx=None` + `default_ctx` = testlerdeki boş CTX; `default_ctx=False` gerçekten `None` geçer."""
    projects = PROJ if projects is None else projects
    state = {} if state is None else state
    c = c or cfg()
    ctx = dict(CTX) if ctx is None and default_ctx else ctx
    open_work = ZERO if open_work is None else open_work
    if open_work == "none":
        open_work = None
    args = {"views": views, "projects": projects, "state": state, "cfg": cfg_enc(c), "now": now, "planned": list(planned),
            "world": world, "ctx": ctx}
    ret = add("plan_no_work_close", args,
              lambda live: snw.plan_no_work_close(views, projects, state, c, now, list(planned), world,
                                                  open_work=live.get("open_work"), ctx=ctx),
              {"open_work": open_work} if open_work is not None else None)
    tally_plan(ret, c)
    return ret


def check(v, proj="p", state=None, c=None, ctx=None, now=NOW, open_work=None, inactive=False):
    proj = PROJ["p"] if proj == "p" else proj
    state = {} if state is None else state
    c = c or cfg()
    ctx = dict(CTX) if ctx is None else ctx
    open_work = ZERO if open_work is None else open_work
    if open_work == "none":
        open_work = None
    args = {"v": v, "proj": proj, "state": state, "cfg": cfg_enc(c), "now": now, "ctx": ctx, "inactive": inactive}
    ret = add("check_session", args,
              lambda live: snw.check_session(v, proj, state, c, now, live.get("open_work"), ctx, inactive=inactive),
              {"open_work": open_work} if open_work is not None else None)
    tally_check(ret, v, proj, ctx)
    return ret


def reopen(projects, state, ctx=None, todo_sha=None, now=NOW):
    ctx = dict(CTX) if ctx is None else ctx
    args = {"projects": projects, "state": state, "now": now, "ctx": ctx}
    ret = add("plan_no_work_reopen", args, lambda live: snw.plan_no_work_reopen(projects, state, now, ctx, live.get("todo_sha")),
              {"todo_sha": todo_sha} if todo_sha is not None else None)
    tally_reopen(ret)
    return ret


def reopen_limited(projects, state, ctx, c, views=(), actions=(), world=None, now=NOW):
    """`cfg` verilen çağrı: yeniden açma `plan_tick`in başlatma sınırlarına uyar (P2-04)."""
    args = {"projects": projects, "state": state, "now": now, "ctx": ctx, "cfg": cfg_enc(c), "views": list(views),
            "actions": list(actions), "world": world}
    ret = add("plan_no_work_reopen", args, lambda live: snw.plan_no_work_reopen(
        projects, state, now, ctx, None, cfg=c, views=list(views), actions=list(actions), world=world))
    tally_reopen(ret)
    return ret


def stale(rec, now=NOW):
    add("verified_is_stale", {"rec": rec, "now": now}, lambda _: snw.verified_is_stale(rec, now))


def stuck(level, rec, sensitive):
    add("verified_stuck_reason", {"level": level, "rec": rec, "sensitive": sensitive},
        lambda _: snw.verified_stuck_reason(level, rec, sensitive))


P = sw.Project
NONE_TXT = "Hepsi bitti.\nSTEWARD-NEXT: yok"
OWNER_TXT = "Sahipte, bekliyorum.\nSTEWARD-NEXT: yok"
GATE_TXT = "Commit hazır, kapı onayı bekleniyor.\nSTEWARD-NEXT: yok"
ALL = ["p", "p2", "cli", "line", "copsdev", "degnekci", "p-2", "x"]
ZERO = {n: 0 for n in ALL}
PROJ = {"p": P(name="p", phase="planned", cadence_minutes=0)}
CTX = {"open_q": set(), "answer_pending": {}, "review": {}, "jobs": set(), "errors": []}


def view(name="p", txt=NONE_TXT, idle_min=45, **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0,
                last_activity=0.0 if idle_min is None else NOW - idle_min * 60, last_assistant=txt)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def cfg(nw="dry", **kw):
    """`no_work_close = nw`; öteki alanlar ada göre (`mode` = değnekçi kipi)."""
    c = sw.Config(enabled=True, mode="act")
    c.no_work_close = nw
    for k, v in kw.items():
        setattr(c, k, v)
    return c


def ctx_with(**kw):
    return dict(CTX, **kw)


add("consts", {}, lambda _: {"NO_WORK_REASON": snw.NO_WORK_REASON, "EXEMPT_NAMES": list(snw.EXEMPT_NAMES),
                             "SESSION_ASK_MARKERS": list(snw.SESSION_ASK_MARKERS), "RUNNING_REVIEW": snw.RUNNING_REVIEW,
                             "VERIFIED_STALE_SECS": snw.VERIFIED_STALE_SECS})

# ── check_session: test_steward_nowork.Check sahneleri ──
check(view())
check(view(txt="STEWARD-ASK: soru? öneri: a\nSTEWARD-NEXT: yok", idle_min=180), ctx=ctx_with(open_q={"p"}, open_q_since={"p": NOW - 3 * 3600}))
check(view(idle_min=180), ctx=ctx_with(open_q={"p"}, open_q_since={"p": NOW - 1800}))
check(view(idle_min=180), ctx=ctx_with(open_q={"p"}, open_q_since={"p": NOW - 3 * 3600}, answer_pending={"p": "q1"}))
check(view(idle_min=180), ctx=ctx_with(open_q={"p"}))
check(view(idle_min=180), c=cfg(no_work_open_q_hours=0), ctx=ctx_with(open_q={"p"}, open_q_since={"p": NOW - 3 * 3600}))
for kw in (dict(v=view(txt="Çalışıyorum.\nSTEWARD-NEXT: PE2 ölçüm betiği")), dict(v=view(idle_min=10)), dict(v=view(subagent_active=True)),
           dict(v=view(), ctx=ctx_with(open_q={"p"})), dict(v=view(), ctx=ctx_with(answer_pending={"p": "q1"})),
           dict(v=view(txt="STEWARD-ASK: soru? öneri: a\nSTEWARD-NEXT: yok")), dict(v=view(txt=OWNER_TXT)), dict(v=view(busy=True)),
           dict(v=view(subagent_unknown=True)), dict(v=view(), ctx=ctx_with(review={"p": "bulgu:approved"})),
           dict(v=view(), ctx=ctx_with(jobs={"p"})), dict(v=view(txt="Devam ediyorum."), open_work={n: 3 for n in ALL}),
           dict(v=view(), open_work={n: 3 for n in ALL})):
    check(**kw)

# ── check_session: kenarlar ──
check(view(), proj=None)
check(view(), proj=None, inactive=True)
check(view(), ctx={})
check(view(name="p-2", blueprint="p"))
check(view(name="p-2", blueprint=""))
check(view(txt=""), open_work="none")
for ow in (0, 1, 3, -1, None, "raise"):
    for txt in (NONE_TXT, "", "Devam ediyorum.", "STEWARD-NEXT: rapor yaz", "Yapacak iş yok."):
        for notes in ("", "sıradaki: testleri yaz", "sıradaki: yok", "sıradaki: B4-B18 nesir cilası (Fable)", "sıradaki işler var"):
            check(view(txt=txt), proj=P(name="p", phase="planned", notes=notes), open_work={n: ow for n in ALL})
for minutes in (0, 1, 30, 45, -5):
    for idle in (None, -5, 0.001, 0.5, 29.999, 30, 30.0001, 30.05, 33.3333, 45, 59.99, 600):
        check(view(idle_min=idle), c=cfg(no_work_close_minutes=minutes))
for busy in (False, True, None):
    for sa, su in ((False, False), (True, False), (False, True)):
        check(view(busy=busy, subagent_active=sa, subagent_unknown=su))
for kw in (dict(question_open=True), dict(waiting_for="izin"), dict(txt=GATE_TXT), dict(txt="waiting for the gate"),
           dict(txt="API Error: 500\nSTEWARD-NEXT: yok"), dict(txt="HTTP 503 error"), dict(txt="HTTP 404 geldi, eski OUT korundu"),
           dict(txt="STEWARD-BLOCKED: x"), dict(txt="STEWARD-ROUTINE: rutin?"), dict(txt="STEWARD-JOB: embed a.pdf"),
           dict(txt="steward-ask: küçük harf"), dict(txt="Kalan iş sahipte, bekliyorum")):
    for ctx in (CTX, ctx_with(open_q={"p"}, open_q_since={"p": NOW - 3 * 3600})):
        for inactive in (False, True):
            check(view(**kw), ctx=ctx, inactive=inactive)
# yaşlı soru eşikleri
for hours in (2.0, 0, 0.5, -1.0, 3):
    for since in (0, NOW - 7200, NOW - 7199, NOW - 7201, NOW - 1800, NOW - 3 * 3600, NOW + 60):
        for pending in ({}, {"p": "q1"}, {"p": ""}, {"baska": "q"}):
            ctx = ctx_with(open_q={"p"}, open_q_since={"p": since}, answer_pending=pending)
            check(view(txt="STEWARD-ASK: soru?\nSTEWARD-NEXT: yok", idle_min=180), c=cfg(no_work_open_q_hours=hours), ctx=ctx)
            check(view(txt=GATE_TXT, idle_min=180), c=cfg(no_work_open_q_hours=hours), ctx=ctx)
check(view(idle_min=180), ctx=ctx_with(open_q={"baska"}, open_q_since={"baska": NOW - 9 * 3600}))
check(view(idle_min=180), ctx=ctx_with(open_q_since={"p": NOW - 9 * 3600}))
# review / iş
for rv in ("bulgu:approved", "bulgu:verified", snw.RUNNING_REVIEW, "ders:bekliyor", "", "bulgu:ilerletme"):
    for jobs in (set(), {"p"}, {"baska"}):
        for only in (False, True):
            check(view(), proj=P(name="p", phase="planned", only_task=only), ctx=ctx_with(review={"p": rv}, jobs=jobs))
            check(view(), proj=P(name="p", phase="paused", only_task=only), ctx=ctx_with(review={"p": rv}, jobs=jobs), inactive=True)
# yalnız görev: STEWARD-NEXT ve açık TODO iş sayılmaz; 'sahipte' engeli yok
for txt in ("STEWARD-NEXT: rapor yaz", OWNER_TXT, NONE_TXT):
    check(view(txt=txt), proj=P(name="p", phase="planned", only_task=True, notes="sıradaki: x"), open_work={n: 5 for n in ALL})
# owner_claim_nudge: tek seferlik dürtme sonrası 'sahipte' engeli kalkar; bozuk kayıt yalnız okunursa hata
SINCE = NOW - 45 * 60
for rec in (5, "x", [1], True, 0, "", None, {}, {"session": "p", "at": SINCE - 60}, {"session": "p", "at": SINCE + 60},
            {"session": "p", "at": SINCE}, {"session": "p", "at": "abc"}, {"session": "p", "at": [1]}, {"session": "p", "at": "12"},
            {"session": "p", "at": True}, {"session": "p", "at": " 1_0 "}, {"session": "p", "at": None}, {"session": "p", "at": "nan"},
            {"session": "p", "at": "1e3"}, {"session": "baska", "at": "abc"}, {"at": SINCE - 60}, {"session": 5, "at": SINCE - 60}):
    for txt in (OWNER_TXT, NONE_TXT):
        for only in (False, True):
            check(view(txt=txt), proj=P(name="p", phase="planned", only_task=only), state={"owner_claim_nudge": {"p": rec}})
    check(view(txt=OWNER_TXT, idle_min=180), state={"owner_claim_nudge": {"p": rec}},
          ctx=ctx_with(open_q={"p"}, open_q_since={"p": NOW - 3 * 3600}))
for bad in (5, "ab", [1, 2], True, 1.5, 0, "", [], None, {}):
    for txt in (OWNER_TXT, NONE_TXT):
        check(view(txt=txt), state={"owner_claim_nudge": bad})
check(view(txt=OWNER_TXT), state={"owner_claim_nudge": {"baska": 5}})

# ── verified_is_stale / verified_stuck_reason ──
stale({})
for va in (None, 0, NOW - 7200, NOW - 7199, NOW - 7199.5, NOW - 7201, NOW - 3600, NOW + 10, -5, "abc", str(NOW - 8000), " 12 ",
           [1], {"a": 1}, True, False, "", "1e3", "nan", "inf", "-inf", "1_000", "1__0", [], {}):
    stale({"verdict_at": va})
    stale({"verdict_at": va, "severity": "P2"}, NOW + 3600)
for level in (-1, 0, 1, 2, 3, 4, 10):
    for sev in (None, "", "P1", "P2", "P3", "P0", "p3", "P3 ", 3, 0, 1.5, 1e20, True, False, [1, 2], {"a": 1}, "ç"):
        for sens in (False, True):
            stuck(level, {} if sev is None else {"severity": sev}, sens)

# ── plan_no_work_close: test_steward_nowork.Plan / PausedOpen / FablePolish sahneleri ──
plan([view()])
plan([view()], c=cfg("act"))
plan([view(idle_min=5)])
plan([view()], c=cfg("off"))
plan([view()], c=cfg(drain=True))
plan([view("line")], projects={"line": P(name="line", phase="planned")})
plan([view("copsdev")], projects={"copsdev": P(name="copsdev", phase="planned")})
plan([view()], c=cfg(brain_name="p"))
for kw in (dict(cli="codex"), dict(tmux=False), dict(host="node_b"), dict(host=""), dict(running=False)):
    plan([view(**kw)])
_, st = plan([view()])
plan([view()], state=st)
plan([view()], world=sw.World(owners={"p": "baska"}))
for ph in ("paused", "done"):
    plan([view()], projects={"p": P(name="p", phase=ph)}, c=cfg("act"))
    plan([view(txt="STEWARD-NEXT: bir iş")], projects={"p": P(name="p", phase=ph)}, ctx=ctx_with(review={"p": "bulgu:verified"}))
    plan([view()], projects={"p": P(name="p", phase=ph)}, ctx=ctx_with(open_q={"p"}))
    for kw in (dict(subagent_active=True), dict(idle_min=5), dict(busy=True)):
        plan([view(**kw)], projects={"p": P(name="p", phase=ph)})
plan([view()], projects={"p": P(name="p", phase="planned", notes="sıradaki: B4-B18 nesir cilası")})
plan([view()], ctx=ctx_with(review={"p": "ders:bekliyor"}))

# ── plan_no_work_close: boş girdi, kip kapısı, bağlam ──
plan([])
plan([], ctx=None, default_ctx=False)
plan([view()], ctx=None, default_ctx=False)
plan([view()], ctx={})
plan([], state={"no_work_report": {"eski": {"close": True}}, "k": 1})
plan([], state={"review_stuck": {"eski": ["x"]}})
plan([], ctx=ctx_with(review_stuck={"p": ["P2: x"]}))
plan([], ctx=ctx_with(review_stuck={}), state={"review_stuck": {"eski": ["x"]}})
plan([view()], ctx=ctx_with(review_stuck={"p": ["P2: x"]}), state={"review_stuck": {"eski": ["x"]}})
plan([view()], projects={})
plan([view()], open_work="none")
for mode in ("dry", "act", "off", "", "ACT", "Dry"):
    for drain in (False, True):
        for obs in ("act", "observe"):
            for state in ({}, {"no_work_close": 5}, {"no_work_report": {"x": 1}}):
                plan([view()], state=state, c=cfg(mode, drain=drain, mode=obs))

# ── bozuk ya da eksik state alanları ──
for key in ("no_work_close", "ho_pending", "ho_close", "ho_pause", "owner_claim_nudge"):
    for bad in (5, "ab", [1, 2], True, 1.5, 0, "", [], None, {}):
        for m in ("dry", "act"):
            plan([view()], state={key: bad}, c=cfg(m))
            plan([], state={key: bad}, c=cfg(m))
            plan([view(txt=OWNER_TXT)], state={key: bad}, c=cfg(m))
        plan([view()], state={key: bad}, c=cfg("off"))
# önceki karar kaydı: aynı kipte ve son etkinlikten sonra verilmişse tekrar yok; bozuk kayıt yalnız kapanacak oturumda okunur
for rec in (5, "x", [1], True, 0, "", None, {}, {"at": NOW - 60, "mode": "dry"}, {"at": NOW - 60, "mode": "act"},
            {"at": "abc", "mode": "dry"}, {"at": "abc", "mode": "act"}, {"at": [1], "mode": "dry"}, {"mode": "dry"}, {"mode": "act"},
            {"at": SINCE, "mode": "dry"}, {"at": SINCE - 1, "mode": "dry"}, {"at": "12", "mode": "dry"}, {"at": True, "mode": "act"},
            {"mode": 5}, {"at": NOW - 60}, {"at": NOW - 60, "mode": "DRY"}, {"at": None, "mode": "dry"}):
    for m in ("dry", "act"):
        plan([view()], state={"no_work_close": {"p": rec}}, c=cfg(m))
        plan([view(idle_min=5)], state={"no_work_close": {"p": rec}}, c=cfg(m))
        plan([view(idle_min=None)], state={"no_work_close": {"p": rec}}, c=cfg(m))
# devir kuyruğu: başka oturumun ho_pending'i engellemez; önceki ho_* korunur/eklenir
for st in ({"ho_pending": {"p": NOW - 60}}, {"ho_pending": {"baska": 1.0}}, {"ho_pause": {"z": "eski"}, "x": 1},
           {"ho_pause": {"z": "eski"}, "ho_close": {"z": "z"}, "ho_pending": {"z": 2.0}}, {"ho_close": {"p": "eski"}}):
    for m, obs in (("act", "act"), ("act", "observe"), ("dry", "act")):
        for ph in ("planned", "paused"):
            plan([view()], projects={"p": P(name="p", phase=ph)}, state=st, c=cfg(m, mode=obs))
# planlanan eylem, aynı adlı iki görünüm, çok oturum, blueprint/muaf adlar
plan([view()], planned=[sw.Action("directive", "p")])
plan([view()], planned=[sw.Action("directive", "baska")])
for m in ("dry", "act"):
    plan([view(), view()], c=cfg(m))
    plan([view("p-2", blueprint="p"), view(), view("p2", idle_min=50)], projects={"p": P(name="p"), "p2": P(name="p2", phase="done")}, c=cfg(m))
    plan([view("x", blueprint="copsdev")], projects={"copsdev": P(name="copsdev")}, c=cfg(m))
    plan([view("line-2", blueprint="line")], projects={"line": P(name="line")}, c=cfg(m))
    plan([view("copsdev", blueprint="p")], c=cfg(m))
    plan([view("degnekci", blueprint="p")], c=cfg(m))
# eşikler ve yuvarlama (idle_secs = int(round(dk, 1) * 60))
for minutes in (0, 1, 30, 45, -5):
    for idle in (None, -5, 0.5, 29.999, 30, 30.0001, 30.05, 33.3333, 45.04, 45.05, 45.06, 59.99, 600, 1e6):
        plan([view(idle_min=idle)], c=cfg("act", no_work_close_minutes=minutes))
        plan([view(idle_min=idle)], projects={"p": P(name="p", phase="paused")}, c=cfg(no_work_close_minutes=minutes))
# dünya: kimliğin projeleri ve oturum sınıfı
for world in (sw.World(), sw.World(owners={"p": "default"}), sw.World(sid="iso", owners={"p": "default"}),
              sw.World(owners={"p": "default"}, conflicts=frozenset({"p"})), sw.World(owners={"p": "default"}, owned={"p": "p-2"}),
              sw.World(owners={"p": "default"}, owned={"p": "p"}), sw.World(owners={"p": "default"}, brains={"p": "default"}),
              sw.World(owners={"p": "default", "p2": "default"}, services={"p": {"match": "exact"}})):
    for v in (view(), view("p-2", blueprint="p"), view("p-2")):
        for m in ("dry", "act"):
            plan([v], projects={"p": P(name="p"), "p2": P(name="p2")}, c=cfg(m), world=world)
# geri çağrı: açık TODO var, bilinmiyor, hata
for ow in (0, 1, -1, None, "raise"):
    for txt in (NONE_TXT, "Devam ediyorum.", ""):
        plan([view(txt=txt)], open_work={n: ow for n in ALL})

# ── plan_no_work_reopen: test_steward_nowork.Reopen sahneleri ──
PAUSED = {"p": P(name="p", phase="paused")}


def paused_state(sha="a"):
    return {"no_work_paused": {"p": {"at": NOW - 100, "sha": sha}}}


def sha_all(val, names=ALL):
    return {n: val for n in names}


reopen(PAUSED, paused_state(), ctx_with(answer_pending={"p": "q9"}))
reopen(PAUSED, paused_state(), ctx_with(review={"p": "bulgu:approved"}))
reopen(PAUSED, paused_state("a"), CTX, sha_all("b"))
reopen(PAUSED, paused_state("a"), CTX, sha_all("a"))
reopen(PAUSED, paused_state("a"), CTX, sha_all(""))
reopen(PAUSED, paused_state("a"), ctx_with(review={"p": snw.RUNNING_REVIEW}), sha_all("a"))
reopen(PROJ, paused_state(), ctx_with(answer_pending={"p": "q"}))
reopen(PAUSED, {}, ctx_with(answer_pending={"p": "q"}))
reopen(PAUSED, {"no_work_paused": {"p": {"at": NOW, "sha": ""}}}, ctx_with(review={"p": "ders:bekliyor"}))

# ── plan_no_work_reopen: kenarlar ──
reopen({}, {})
reopen(PAUSED, {"no_work_paused": {}}, ctx_with(answer_pending={"p": "q"}))
reopen(PAUSED, paused_state(), {})
for bad in (5, "ab", [1, 2], True, 1.5, 0, "", [], None):
    reopen(PAUSED, {"no_work_paused": bad}, ctx_with(answer_pending={"p": "q"}))
for rec in (5, "x", [1], True, 0, "", None, [], {}, {"sha": 5}, {"sha": None}, {"sha": ""}, {"sha": "b"}, {"sha": "a"}, {"sha": ["a"]}):
    for sha in ("b", "", None, "raise"):
        reopen(PAUSED, {"no_work_paused": {"p": rec}}, CTX, sha_all(sha))
    reopen(PAUSED, {"no_work_paused": {"p": rec}}, CTX)
    reopen(PAUSED, {"no_work_paused": {"p": rec}}, ctx_with(answer_pending={"p": "q"}), sha_all("b"))
for ph in ("paused", "done", "planned", "PAUSED"):
    for only in (False, True):
        proj = {"p": P(name="p", phase=ph, only_task=only)}
        for ctx in (ctx_with(answer_pending={"p": "q1"}), ctx_with(answer_pending={"p": ""}), ctx_with(review={"p": "bulgu:verified"}),
                    ctx_with(review={"p": ""}), ctx_with(review={"p": snw.RUNNING_REVIEW}), CTX,
                    ctx_with(review={"p": "bulgu:approved"}, answer_pending={"p": "q2"}), ctx_with(review={"baska": "bulgu:x"})):
            reopen(proj, paused_state("a"), ctx, sha_all("b"))
            reopen(proj, paused_state("a"), ctx)
# ad sırası (Python `sorted`: kod noktası) ve birden çok proje
NAMES = ["b", "a", "ç", "Z", "z", "a-2", "İ", "p"]
reopen({n: P(name=n, phase="paused") for n in NAMES}, {"no_work_paused": {n: {"sha": "a"} for n in NAMES}}, CTX, sha_all("b", NAMES))
reopen({n: P(name=n, phase="paused") for n in NAMES}, {"no_work_paused": {n: {"sha": "a"} for n in NAMES}},
       ctx_with(answer_pending={"z": "q1", "a": "q2"}, review={"ç": "bulgu:approved"}), sha_all("a", NAMES))

# ── plan_no_work_reopen: başlatma sınırları (drain, tick başına, etkin/makine geneli slot, kota, kapalı) ──
SIX = [f"p{c}" for c in "abcdef"]
SIXP = dict({n: P(name=n, phase="paused") for n in SIX}, run=P(name="run", phase="planned"), run2=P(name="run2", phase="planned"))
SIXS = {"no_work_paused": {n: {"sha": "x"} for n in SIX}}
SIXC = ctx_with(review={n: "bulgu:approved" for n in SIX})


def run_view(name, busy=True, **kw):
    return sw.SessionView(name=name, **dict(dict(running=True, cwd="/w", cli="claude", busy=busy, tmux=True, started_at=1.0,
                                                 last_activity=1.0), **kw))


def lim_world(**kw):
    return sw.World(**dict(dict(owners=dict({n: "default" for n in [*SIX, "run", "run2"]}, dis="iso")), **kw))


LIM = [dict(), dict(drain=True), dict(max_starts_per_tick=3), dict(max_starts_per_tick=9, max_active=2),
       dict(max_starts_per_tick=9, max_active=9, max_active_total=3), dict(max_starts_per_tick=9, max_active=1),
       dict(max_starts_per_tick=9, max_active=9, max_active_total=0), dict(max_starts_per_tick=0)]
VIEWS_L = [(), (run_view("run"),), (run_view("run", busy=False),), (run_view("run"), run_view("dis"), run_view("run2", busy=False)),
           (run_view("run20261222"), run_view("x", blueprint="dis"), run_view("run", running=False))]
WORLDS = [None, lim_world(), lim_world(starts_left=0), lim_world(starts_left=2), lim_world(closed=frozenset({"pa", "pc"})),
          lim_world(quota_held=frozenset({"pb"}), unavailable=frozenset({"pd"})), lim_world(owned={"run": "run20261110"}),
          lim_world(sid="iso")]
for kw in LIM:
    for vs in VIEWS_L:
        for w in WORLDS:
            reopen_limited(SIXP, SIXS, SIXC, dataclasses.replace(cfg(), **kw), vs, world=w)
WIDE = dataclasses.replace(cfg(), max_starts_per_tick=4, max_active=9, max_active_total=4)
for st in ({"last_directive_at": {"run": NOW - 5}}, {"ho_pending": {"run": 1.0}}, {"last_directive_at": {"run": "abc"}},
           {"last_directive_at": 5}, {"last_directive_at": {"run": None}}):
    reopen_limited(SIXP, dict(SIXS, **st), SIXC, WIDE, (run_view("run", busy=False),), world=lim_world())
for n in (1, 2, 5):
    reopen_limited(SIXP, SIXS, SIXC, WIDE, actions=[sw.Action("start", f"s{i}", "due") for i in range(n)] + [sw.Action("stop", "z", "x")])

# ── tohumlu rastgele sahneler ──
LAST = [NONE_TXT, NONE_TXT, NONE_TXT, "", "Devam ediyorum.", "Çalışıyorum.\nSTEWARD-NEXT: PE2 ölçüm betiği", OWNER_TXT,
        "STEWARD-ASK: soru? öneri: a\nSTEWARD-NEXT: yok", "STEWARD-BLOCKED: x", "STEWARD-ROUTINE: rutin?", "STEWARD-JOB: embed a.pdf",
        GATE_TXT, "API Error: 500\nSTEWARD-NEXT: yok", "Yapacak iş yok.", "waiting for the gate", "HTTP 503 error"]
NOTES = ["", "", "sıradaki: testleri yaz", "sıradaki: yok", "sıradaki: B4-B18 nesir cilası (Fable)", "sıradaki: sahip onaylarsa deploy",
         "sıradaki işler var"]
REVIEW_V = ["bulgu:approved", "bulgu:verified", snw.RUNNING_REVIEW, "ders:bekliyor", ""]
IDLES = [None, -5, 0.5, 10, 29.999, 30, 30.0001, 45, 45, 45, 45.05, 180, 600]


def rnd_view(r):
    idle = r.choice(IDLES)
    return sw.SessionView(
        name=r.choice(ALL), running=r.random() < 0.94, cwd="/w", cli=r.choice(["claude"] * 12 + ["codex", "ucli"]),
        tmux=r.random() < 0.94, host=r.choice(["local"] * 12 + ["", "node_b"]), busy=r.choice([False] * 10 + [True, None]),
        subagent_active=r.random() < 0.05, subagent_unknown=r.random() < 0.05, question_open=r.random() < 0.05,
        waiting_for="izin" if r.random() < 0.05 else "", blueprint=r.choice([None] * 6 + ["", r.choice(ALL)]), started_at=1.0,
        last_assistant=r.choice(LAST), last_activity=0.0 if idle is None else NOW - idle * 60)


def rnd_ctx(r):
    if r.random() < 0.08:
        return r.choice([None, {}])
    oq = {n for n in ALL if r.random() < 0.15}
    ctx = {"open_q": oq, "open_q_since": {n: r.choice([NOW - 3 * 3600, NOW - 1800, NOW - 7200, NOW - 7199, 0]) for n in oq if r.random() < 0.8},
           "answer_pending": {n: r.choice(["q1", "q9", ""]) for n in ALL if r.random() < 0.08},
           "review": {n: r.choice(REVIEW_V) for n in ALL if r.random() < 0.12},
           "jobs": {n for n in ALL if r.random() < 0.06}, "errors": []}
    if r.random() < 0.1:
        ctx["review_stuck"] = r.choice([{"p": ["P2: x"]}, {}])
    return ctx


def rnd_state(r, names):
    st = {}
    if r.random() < 0.15:
        st["other"] = 1
    if r.random() < 0.4:
        st["no_work_close"] = {n: r.choice([{"at": NOW - 60, "mode": "dry"}, {"at": NOW - 60, "mode": "act"}, {"at": 0, "mode": "dry"},
                                            {"mode": "dry"}, {"at": NOW + 5000, "mode": "dry"}, {}, 0, "", None])
                               for n in names if r.random() < 0.6}
        if names and r.random() < 0.05:
            st["no_work_close"][r.choice(names)] = r.choice([5, "x", [1], True, {"at": "abc", "mode": "dry"}, {"at": [1], "mode": "act"},
                                                              {"at": "abc", "mode": "off"}])
    if r.random() < 0.15:
        st["ho_pending"] = {r.choice(ALL): NOW - 60}
    if r.random() < 0.1:
        st["ho_close"] = {"z": "z"}
    if r.random() < 0.1:
        st["ho_pause"] = {"z": "eski"}
    if r.random() < 0.1:
        st["no_work_report"] = {"eski": {"close": False}}
    if r.random() < 0.1:
        st["review_stuck"] = {"eski": ["x"]}
    if r.random() < 0.15:
        st["owner_claim_nudge"] = {n: r.choice([{"session": n, "at": NOW - 3 * 3600}, {"session": n, "at": NOW}, {"session": "baska"}, {}, 0,
                                                None, {"session": n, "at": "abc"}])
                                   for n in ALL if r.random() < 0.5}
    if r.random() < 0.03:
        st[r.choice(["no_work_close", "ho_pending", "ho_close", "ho_pause", "owner_claim_nudge"])] = r.choice([5, "ab", [1, 2], True, 1.5])
    return st


def rnd_cfg(r):
    return cfg(r.choice(["dry"] * 4 + ["act"] * 4 + ["off", "", "ACT"]), drain=r.random() < 0.05,
               no_work_close_minutes=r.choice([30] * 6 + [0, 1, 45, -5]), no_work_open_q_hours=r.choice([2.0] * 5 + [0, 0.5, -1.0, 3]),
               mode=r.choice(["act", "act", "observe"]), brain_name=r.choice(["degnekci"] * 5 + ["p"]))


def rnd_projects(r):
    return {n: P(name=n, phase=r.choice(["planned"] * 5 + ["planning", "done", "paused", "idea"]), cadence_minutes=r.choice([0, 0, 720]),
                 notes=r.choice(NOTES), only_task=r.random() < 0.07) for n in ALL if r.random() < 0.85}


def rnd_world(r):
    if r.random() < 0.6:
        return None
    sid = r.choice(["default", "iso"])
    other = "iso" if sid == "default" else "default"
    return sw.World(sid=sid, owners={n: r.choice([sid, sid, sid, other, ""]) for n in ALL if r.random() < 0.85},
                    conflicts=frozenset(n for n in ALL if r.random() < 0.08), brains={"degnekci": sid},
                    owned={n: r.choice(["", n, n + "-2"]) for n in ALL if r.random() < 0.2})


def rnd_open_work(r):
    return "none" if r.random() < 0.2 else {n: r.choice([0, 0, 0, 1, 3, -1, None, "raise"]) for n in ALL}


r = random.Random(131_123)
for _ in range(2500):
    views = [rnd_view(r) for _ in range(r.choice([0, 1, 1, 1, 2, 2, 3, 4]))]
    projects, c, ctx, ow = rnd_projects(r), rnd_cfg(r), rnd_ctx(r), rnd_open_work(r)
    planned = [] if r.random() < 0.85 else [sw.Action("directive", r.choice(ALL))]
    state = rnd_state(r, [v.name for v in views])
    plan(views, projects, state, c, ctx, planned=planned, world=rnd_world(r), open_work=ow, default_ctx=False)
    for v in views:
        proj = projects.get(v.project)
        check(v, proj, state, c, ctx or {}, open_work=ow, inactive=proj is not None and proj.phase in ("done", "paused"))

for _ in range(1500):
    projects = rnd_projects(r)
    paused = {n: r.choice([{"at": NOW - 100, "sha": "a"}, {"at": NOW - 100, "sha": ""}, {"sha": "b"}, {}, {"sha": 5}, {"sha": None}])
              for n in ALL if r.random() < 0.5}
    if r.random() < 0.05:
        paused[r.choice(ALL)] = r.choice([5, "x", [1], None, 0, ""])
    state = {"no_work_paused": paused}
    if r.random() < 0.03:
        state = {"no_work_paused": r.choice([5, "ab", [1, 2], True])}
    elif r.random() < 0.05:
        state = {}
    sha = None if r.random() < 0.2 else {n: r.choice(["a", "b", "", None, "raise"]) for n in ALL}
    reopen(projects, state, rnd_ctx(r) or {}, sha)


# ── zincirler: state tick'ten tick'e taşınır (10 dk'lık tick) ──
def chain(nw_mode, obs, phase, ctx, ticks=9):
    state, last = {}, NOW - 45 * 60
    c = cfg(nw_mode, mode=obs)
    projects = {"p": P(name="p", phase=phase, cadence_minutes=0)}
    for i in range(ticks):
        now = NOW + i * 600
        if i == 3 and "ho_pending" in state:       # devir bitti, kuyruk boşaldı (oturum hâlâ açık sayılır)
            state = {k: v for k, v in state.items() if k != "ho_pending"}
        if i == 5:
            last = NOW + 60                         # yeni etkinlik: yeni boşta dönemi
        ret = plan([view(last_activity=last)], projects, state, c, ctx, now=now)
        if isinstance(ret, dict):
            return
        _, state = ret


for nw_mode in ("dry", "act"):
    for obs in ("act", "observe"):
        for phase in ("planned", "paused"):
            for ctx in (CTX, ctx_with(open_q={"p"}, open_q_since={"p": NOW - 3600}), ctx_with(review={"p": snw.RUNNING_REVIEW})):
                chain(nw_mode, obs, phase, ctx)

need = ["why:close", "why:no_work", "why:idle", "why:no_subagent", "why:no_question", "why:no_review_item", "why:review_reason",
        "check:aged_close", "check:inactive_close", "check:nudge_silenced", "check:error",
        "plan:active:dry", "plan:active:ho", "plan:inactive:dry", "plan:inactive:ho", "plan:decided", "plan:none", "plan:error",
        "reopen:answer", "reopen:review", "reopen:todo_changed", "reopen:none", "reopen:error"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for old in glob.glob(os.path.join(dst, PREFIX + "*.jsonl.gz")):
    os.remove(old)
for name, lines in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in lines).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
