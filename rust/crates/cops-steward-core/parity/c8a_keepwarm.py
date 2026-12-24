#!/usr/bin/env python3
"""C8a dilimi `keepwarm`: `py/claudeops/steward_keepwarm.py` işlevlerinin beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş girdi, eksik ve bozuk tipli state alanları, zaman eşikleri), Python
testlerinin (`test_steward_keepwarm`) sahneleri, tohumlu rastgele sahneler ve state'i tick'ten tick'e taşıyan zincirler.
Çıktı `fixtures/c8a/steward_keepwarm.<işlev>.jsonl.gz` (satır biçimi `harness::Case`: args, ret, now, callbacks; geri
çağrı tablosu `{proje: sonuç}`, `"raise"` = istisna, vektörde null). Yalnız bu önekteki dosyalar silinip yeniden yazılır.
Ağ ve `~/.claude` yok (`env.isolate`); çıktı belirlenimli. Kullanım: `python3 -I parity/c8a_keepwarm.py`."""
import collections, dataclasses, glob, gzip, json, os, random, sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
from claudeops import steward as sw, steward_keepwarm as skw  # noqa: E402

PREFIX = "steward_keepwarm."
NOW = 1_800_000_000.0
DEF_CFG = dataclasses.asdict(sw.Config())
LIMIT = {"_skip_reason": 1500, "_waits_on_owner": 600, "keepwarm_text": 1500, "has_work": 1500, "chain_exempt": 600}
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


def tally(ret):
    if isinstance(ret, dict):
        STATS["error"] += 1
        return
    acts, st = ret
    if not acts:
        STATS["unchanged"] += 1
    for a in acts:
        if a.kind == "keepwarm":
            STATS["keepwarm:" + ("ok" if a.payload["text"] == skw.KEEPWARM_TEXT else "devam")] += 1
        else:
            STATS[a.kind + (":ho" if a.name in (st.get("ho_pause") or {}) else ":dry")] += 1


def plan(views, projects, state, c, now=NOW, planned=(), world=None, open_work=None, owner_projects=None, answer_pending=None):
    args = {"views": views, "projects": projects, "state": state, "cfg": cfg_enc(c), "now": now, "planned": list(planned),
            "world": world, "owner_projects": owner_projects, "answer_pending": answer_pending}
    ret = add("plan_keepwarm", args,
              lambda live: skw.plan_keepwarm(views, projects, state, c, now, list(planned), world=world, open_work=live.get("open_work"),
                                             owner_projects=owner_projects, answer_pending=answer_pending),
              {"open_work": open_work} if open_work is not None else None)
    tally(ret)
    return ret


def parts(v, projects, c, now=NOW, open_work=None, owner_projects=None, answer_pending=None):
    """Planlayıcının parçaları ayrı ayrı (proje varsa bir de `None` projeyle)."""
    STATS["skip:" + (skw._skip_reason(v, projects, c, now) or "ok")] += 1
    add("_skip_reason", {"v": v, "projects": projects, "cfg": cfg_enc(c), "now": now}, lambda _: skw._skip_reason(v, projects, c, now))
    add("_waits_on_owner", {"v": v, "owner_projects": owner_projects}, lambda _: skw._waits_on_owner(v, owner_projects))
    cbs = {"open_work": open_work} if open_work is not None else None
    proj = projects.get(v.project)
    for p in ([proj, None] if proj is not None else [None]):
        add("keepwarm_text", {"proj": p, "v": v}, lambda live: skw.keepwarm_text(p, v, live.get("open_work")), cbs)
        add("has_work", {"proj": p, "v": v, "answer_pending": answer_pending},
            lambda live: skw.has_work(p, v, live.get("open_work"), answer_pending), cbs)
        if p is not None:
            add("chain_exempt", {"proj": p, "cfg": cfg_enc(c)}, lambda _: skw.chain_exempt(p, c))


P = sw.Project
ALL = ["cli", "p2", "copsdev", "baska", "degnekci", "cli-2", "x"]
WORK = {n: 2 for n in ALL}
PROJ = {"cli": P("cli")}
OWNER_TXT = "Kalan iş sahipte, bekliyorum"


def view(name="cli", age_min=54, **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0, context_tokens=300_000,
                last_activity=0.0 if age_min is None else NOW - age_min * 60)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def cfg(**kw):
    c = sw.Config(enabled=True)
    c.keepwarm = "act"
    for k, v in kw.items():
        setattr(c, k, v)
    return c


add("consts", {}, lambda _: {"TTL_SECONDS": skw.TTL_SECONDS, "DEADLINE_SECONDS": skw.DEADLINE_SECONDS,
                             "RENOTICE_SECONDS": skw.RENOTICE_SECONDS, "REAL_ACTIVITY_SLACK": skw.REAL_ACTIVITY_SLACK,
                             "KEEPWARM_TEXT": skw.KEEPWARM_TEXT, "SKIP_PHASES": list(skw.SKIP_PHASES),
                             "CHAIN_PAUSE_REASON": skw.CHAIN_PAUSE_REASON})

# ── boş girdi ve kip kapısı ──
plan([], {}, {}, cfg())
plan([], PROJ, {"keepwarm": {"cli": {"at": 1, "n": 1}}, "k": 1}, cfg())
plan([view()], {}, {}, cfg(), open_work=WORK)
for mode in ("act", "dry", "off", "", "ACT", "Dry"):
    for drain in (False, True):
        for state in ({}, {"keepwarm": 5}):
            plan([view()], PROJ, state, cfg(keepwarm=mode, drain=drain), open_work=WORK)

# ── bozuk ya da eksik state alanları ──
for key in ("keepwarm", "ho_pending", "ho_close", "ho_pause"):
    for bad in (5, "ab", [1, 2], True, 1.5, 0, "", [], None, {}):
        plan([view()], PROJ, {key: bad}, cfg(), open_work=WORK)
        plan([], PROJ, {key: bad}, cfg())
for rec in (5, "x", [1], True, 0, "", [], None, {}, {"at": "abc"}, {"at": [1]}, {"at": "12"}, {"at": " 1_0 "}, {"at": True},
            {"at": "1e3"}, {"n": "2"}, {"n": 2.9}, {"n": "2.5"}, {"n": True}, {"n": None}, {"n": [3]}, {"at": None, "n": 0},
            {"at": NOW - 3300, "n": "3"}, {"at": str(NOW - 3300), "n": 3.7}):
    for c in (cfg(), cfg(keepwarm_chain_close="act", mode="act")):
        plan([view(last_assistant=OWNER_TXT)], PROJ, {"keepwarm": {"cli": rec}}, c, open_work=WORK)
    # bozuk kayıt ilk süzgeçte elenen oturumun ise OKUNMAZ (Python da istisna atmaz)
    plan([view()], PROJ, {"keepwarm": {"cli": rec}, "ho_pending": {"cli": 1}}, cfg(), open_work=WORK)
    plan([view(question_open=True)], PROJ, {"keepwarm": {"cli": rec}}, cfg(), open_work=WORK)

# ── zaman eşikleri ──
for after in (0, 1, 52, 58, 59, -1):
    for age in (None, -5, 0.001, 0.5, 51.999, 52, 52.0001, 54, 54.25, 55.75, 57.99, 57.999999, 58, 58.0001, 90):
        plan([view(age_min=age)], PROJ, {}, cfg(keepwarm_after_minutes=after), open_work=WORK)
        parts(view(age_min=age), PROJ, cfg(keepwarm_after_minutes=after), open_work=WORK)
for tok in (None, 0, 1, 99_999, 100_000, 100_001):
    for min_tok in (0, 100_000):
        plan([view(context_tokens=tok)], PROJ, {}, cfg(keepwarm_min_tokens=min_tok), open_work=WORK)
for at in (0, NOW - 599, NOW - 599.5, NOW - 600, NOW - 601, NOW + 5, NOW - 3300, NOW - 7200):
    for n in (0, 2, 3):
        plan([view()], PROJ, {"keepwarm": {"cli": {"at": at, "n": n}}}, cfg(), open_work=WORK)
AT = NOW - 3300
for delta in (0, 40, 299, 300, 300.5, 301, 600):
    for n in (2, 3, 4):
        for close in ("dry", "act", "off", ""):
            plan([view(last_activity=AT + delta, last_assistant=OWNER_TXT)], PROJ, {"keepwarm": {"cli": {"at": AT, "n": n}}},
                 cfg(keepwarm_chain_close=close, mode="act"), open_work=WORK)

# ── test_steward_keepwarm sahneleri (testin modül sarmalı gibi open_work = WORK) ──
plan([view()], PROJ, {}, cfg(), open_work=WORK)
plan([view()], PROJ, {"ho_pending": {"cli": NOW - 60}}, cfg(), open_work=WORK)
for v in (view(busy=True), view(busy=None), view(subagent_active=True), view(subagent_unknown=True), view(context_tokens=50_000),
          view(context_tokens=None), view(last_activity=0.0), view(running=False), view(cli="codex"), view(tmux=False),
          view(host="node_b"), view(host=""), view("baska"), view(waiting_for="izin"), view(question_open=True)):
    plan([v], PROJ, {}, cfg(), open_work=WORK)
    parts(v, PROJ, cfg(), open_work=WORK)
for ph in ("done", "paused", "planning", "idea"):
    plan([view()], {"cli": P("cli", phase=ph)}, {}, cfg(), open_work=WORK)
    parts(view(), {"cli": P("cli", phase=ph)}, cfg(), open_work=WORK)
plan([view()], {"cli": P("cli", only_task=True)}, {}, cfg(), open_work=WORK)
parts(view(), {"cli": P("cli", only_task=True)}, cfg(), open_work=WORK)
plan([view()], PROJ, {}, cfg(), planned=[sw.Action("directive", "cli")], open_work=WORK)
plan([view()], PROJ, {}, cfg(), planned=[sw.Action("directive", "baska")], open_work=WORK)
_, st = plan([view()], PROJ, {}, cfg(), open_work=WORK)
plan([view()], PROJ, st, cfg(), open_work=WORK)
t1 = NOW + 3300
_, st2 = plan([view(last_activity=NOW + 30)], PROJ, {"keepwarm": {"cli": {"at": NOW, "n": 1}}}, cfg(), now=t1, open_work=WORK)
_, st3 = plan([view(last_activity=t1 + 30)], PROJ, st2, cfg(keepwarm_chain_close="off"), now=t1 + 3300, open_work=WORK)
plan([view(last_activity=t1 + 3330)], PROJ, st3, cfg(keepwarm_chain_close="off"), now=t1 + 6600, open_work=WORK)
plan([view(last_activity=t1 + 1800)], PROJ, st2, cfg(), now=t1 + 1800 + 54 * 60, open_work=WORK)
for notes, last, ow in (("x\nsıradaki: testleri\nyaz", "", WORK), ("", "", WORK), ("sıradaki işler var", "", WORK),
                        ("sıradaki: a", "READY FOR HANDOVER", WORK), ("sıradaki: a", "STEWARD-DONE", WORK), ("sıradaki: a", "Yapacak iş yok.", WORK),
                        ("sıradaki: a", "", WORK), ("sıradaki: yok", "", WORK), ("sıradaki: sahip onaylarsa A'yı deploy et", "", WORK),
                        ("", "", None), ("", "Bitti.\nSTEWARD-NEXT: yok", WORK), ("", "Kalan sahipte, bekliyorum", WORK), ("sıradaki: yok", "", None),
                        ("sıradaki: testleri yaz", "", None), ("", "Sahip cevabı bekleniyor.\nSTEWARD-NEXT: ölçüm betiği", None)):
    for c in (cfg(), cfg(keepwarm="dry")):
        plan([view(last_assistant=last)], {"cli": P("cli", notes=notes)}, {}, c, open_work=ow)
    parts(view(last_assistant=last), {"cli": P("cli", notes=notes)}, cfg(), open_work=ow)
for pending in ({"cli"}, {"baska"}, [], None):
    plan([view(last_assistant="Sahipte, bekliyorum")], PROJ, {}, cfg(), answer_pending=pending)
    plan([view()], PROJ, {}, cfg(), answer_pending=pending)
FULL = {"keepwarm": {"cli": {"at": NOW - 3300, "n": 3}}}
for close in ("act", "dry", "off"):
    for mode in ("act", "observe"):
        for proj in (P("cli"), P("cli", phase="paused"), P("cli", notes="Devam Etmeli: sürekli"), P("cli", notes="DEVAM ETMELİ")):
            plan([view(last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], {"cli": proj}, dict(FULL), cfg(keepwarm_chain_close=close, mode=mode))
_, st = plan([view(last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], PROJ, dict(FULL), cfg(keepwarm_chain_close="act", mode="act"))
plan([view(last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], PROJ, st, cfg(keepwarm_chain_close="act"), now=NOW + 120)
_, st = plan([view(last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], PROJ, dict(FULL), cfg(keepwarm_chain_close="dry", mode="act"))
plan([view(last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], PROJ, st, cfg(keepwarm_chain_close="act"), now=NOW + 60)
plan([view(last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], PROJ, st, cfg(keepwarm_chain_close="dry"), now=NOW + 60)
for exempt in ("copsdev", "", " cli , p2 ,", ",,", "CLI", "cli"):
    for name in ("copsdev", "cli"):
        v = view(name, last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)
        plan([v], {name: P(name)}, {"keepwarm": {name: {"at": NOW - 3300, "n": 3}}}, cfg(keepwarm_chain_close="act", keepwarm_pause_exempt=exempt))
plan([view("baska", last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], PROJ, FULL, cfg(keepwarm_chain_close="act"))
plan([view(last_activity=NOW - 54 * 60, last_assistant=OWNER_TXT)], PROJ, {"keepwarm": {"cli": {"at": NOW - 7200, "n": 3}}}, cfg(keepwarm_chain_close="act"))
W_AT = NOW - 20 * 60
for n, delta, close in ((3, 40, "dry"), (3, 40, "act"), (3, 600, "dry"), (2, 40, "dry"), (4, 40, "act"), (3, 300, "act"), (3, 301, "act")):
    plan([view(last_activity=W_AT + delta, last_assistant=OWNER_TXT)], PROJ, {"keepwarm": {"cli": {"at": W_AT, "n": n}}},
         cfg(keepwarm_chain_close=close, mode="act"))
for txt, owners in (("tunnel GetUsage çıktısını bekliyorum", None), ("tunnel bekliyorum", {"cli"}), ("Kalan iş sahipte", None),
                    ("bekliyorum", {"baska"}), ("Waiting on the owner", []), ("waiting for the OWNER", None), ("SAHİBİN KARARI", None)):
    v = view(last_activity=W_AT + 40, last_assistant=txt)
    plan([v], PROJ, {"keepwarm": {"cli": {"at": W_AT, "n": 3}}}, cfg(keepwarm_chain_close="dry", mode="act"), owner_projects=owners)
    parts(v, PROJ, cfg(), owner_projects=owners)
# kapanış kaydı: aynı kipte kapanmış kayıt tekrar kapanmaz, başka kipte kapanır
for closed_at, rec_mode in ((NOW - 100, "dry"), (NOW - 100, "act"), (0, "act"), ("x", 5), ("", "act"), (None, None)):
    for close in ("dry", "act"):
        rec = {"at": W_AT, "n": 3, "closed_at": closed_at, "mode": rec_mode}
        plan([view(last_activity=W_AT + 40, last_assistant=OWNER_TXT)], PROJ, {"keepwarm": {"cli": rec}}, cfg(keepwarm_chain_close=close, mode="act"))
# devir kaydı: başka oturumun ho_pending'i engellemez; önceki ho_pause varsa üçü birlikte yeniden yazılır
plan([view(last_activity=W_AT + 40, last_assistant=OWNER_TXT)], PROJ, {"keepwarm": {"cli": {"at": W_AT, "n": 3}}, "ho_pending": {"baska": 1.0}},
     cfg(keepwarm_chain_close="act", mode="act"))
plan([view()], PROJ, {"ho_pause": {"z": "eski"}, "x": 1}, cfg(), open_work=WORK)
plan([view()], PROJ, {"ho_pause": {"z": "eski"}, "ho_close": {"z": "z"}, "ho_pending": {"z": 2.0}}, cfg(), open_work=WORK)
# aynı adlı iki görünüm ve çoklu oturum sırası
for close in ("act", "dry"):
    plan([view(last_activity=W_AT + 40, last_assistant=OWNER_TXT)] * 2, PROJ, {"keepwarm": {"cli": {"at": W_AT, "n": 3}}},
         cfg(keepwarm_chain_close=close, mode="act"))
plan([view(), view()], PROJ, {}, cfg(), open_work=WORK)
plan([view("p2", age_min=55), view(), view("cli-2", blueprint="cli")], {"cli": P("cli"), "p2": P("p2", notes="sıradaki: rapor")}, {}, cfg(), open_work=WORK)
for mx in (0, 1, -1):
    plan([view(last_assistant=OWNER_TXT)], PROJ, {}, cfg(keepwarm_max_consecutive=mx, keepwarm_chain_close="act", mode="act"), open_work=WORK)
    plan([view()], PROJ, {"keepwarm": {"cli": {"at": NOW - 3300, "n": 1}}}, cfg(keepwarm_max_consecutive=mx), open_work=WORK)
# dünya: kimliğin projeleri ve oturum sınıfı
for world in (sw.World(), sw.World(owners={"cli": "default"}), sw.World(sid="iso", owners={"cli": "default"}),
              sw.World(owners={"cli": "default"}, conflicts=frozenset({"cli"})), sw.World(owners={"cli": "default"}, owned={"cli": "cli-2"}),
              sw.World(owners={"cli": "default"}, owned={"cli": "cli"}), sw.World(owners={"cli": "default"}, brains={"cli": "default"}),
              sw.World(owners={"cli": "default", "p2": "default"}, services={"cli": {"match": "exact"}})):
    for v in (view(), view("cli-2", blueprint="cli"), view("cli-2")):
        plan([v], {"cli": P("cli"), "p2": P("p2")}, {}, cfg(), world=world, open_work=WORK)
        v2 = view(v.name, blueprint=v.blueprint, last_activity=W_AT + 40, last_assistant=OWNER_TXT)
        plan([v2], {"cli": P("cli")}, {"keepwarm": {v.name: {"at": W_AT, "n": 3}}}, cfg(keepwarm_chain_close="act", mode="act"), world=world)
# metin: STEWARD-NEXT + başarısız tur, uzun iş, açık TODO geri çağrısı (gerçek `sıradaki:` yoksa iş emri gitmez)
for last in ("STEWARD-NEXT: raporu yaz", "API Error: 500\nSTEWARD-NEXT: tekrar dene", "This turn failed\nSTEWARD-NEXT: x",
             "HTTP 503 error\nSTEWARD-NEXT: y", "STEWARD-NEXT: " + "çok uzun iş 😀 " * 60, "STEWARD-NEXT: yok", "rate-limited"):
    for notes in ("", "sıradaki: not işi", "sıradaki: fable cilası"):
        for ow in (None, {n: 0 for n in ALL}, {n: "raise" for n in ALL}, {n: None for n in ALL}, {n: -1 for n in ALL}, WORK):
            plan([view(last_assistant=last)], {"cli": P("cli", notes=notes)}, {}, cfg(), open_work=ow)
        parts(view(last_assistant=last), {"cli": P("cli", notes=notes)}, cfg(), open_work=WORK)

# ── tohumlu rastgele sahneler ──
LAST = ["", "", "Testleri yazdım.", OWNER_TXT, "Sahip cevabı bekleniyor.\nSTEWARD-NEXT: ölçüm betiği", "Bitti.\nSTEWARD-NEXT: yok",
        "STEWARD-NEXT: raporu yaz", "READY FOR HANDOVER", "STEWARD-DONE", "Yapacak iş yok.", "tunnel GetUsage çıktısını bekliyorum",
        "Waiting on the owner", "sıradaki: testleri yaz", "API Error: 500\nSTEWARD-NEXT: tekrar dene", "sıradaki: yok",
        "STEWARD-NEXT: sahip onaylarsa deploy", "STEWARD-ASK: hangisi?"]
NOTES = ["", "", "sıradaki: testleri yaz", "sıradaki: yok", "x\nsıradaki: testleri\nyaz", "sıradaki: sahip onaylarsa A'yı deploy et",
         "Devam Etmeli: sürekli", "DEVAM ETMELİ", "sıradaki işler var", "next: fable cilası", "sıradaki: " + "çok uzun iş " * 40]
AGES = [None, -5, 1, 30, 51.999, 52, 53, 54, 54, 54.25, 55.75, 57.999, 58, 58.5, 90]


def rnd_view(r, at):
    kw = dict(running=r.random() < 0.93, cwd="/w", cli=r.choice(["claude"] * 12 + ["codex", "ucli"]), tmux=r.random() < 0.93,
              host=r.choice(["local"] * 12 + ["", "node_b"]), busy=r.choice([False] * 12 + [True, None]),
              subagent_active=r.random() < 0.04, subagent_unknown=r.random() < 0.04,
              context_tokens=r.choice([300_000] * 6 + [None, 0, 99_999, 100_000]), last_assistant=r.choice(LAST),
              question_open=r.random() < 0.04, waiting_for="onay" if r.random() < 0.04 else "",
              blueprint=r.choice([None] * 6 + ["", r.choice(ALL)]), started_at=1.0)
    if r.random() < 0.4:
        kw["last_activity"] = at + r.choice([0, 40, 299, 300, 301, 600, 3000])
    else:
        age = r.choice(AGES)
        kw["last_activity"] = 0.0 if age is None else NOW - age * 60
    return sw.SessionView(name=r.choice(ALL), **kw)


def rnd_rec(r, at):
    rec = {}
    if r.random() < 0.85:
        rec["at"] = r.choice([at] * 6 + [0, NOW - 599, NOW - 600, NOW + 5, "12", True, None])
    if r.random() < 0.85:
        rec["n"] = r.choice([0, 1, 2, 3, 3, 3, 4, 10, "2", 2.9, True, None])
    if r.random() < 0.2:
        rec["closed_at"] = r.choice([NOW - 100, 0, ""])
    if r.random() < 0.3:
        rec["mode"] = r.choice(["dry", "act", "off", 5])
    return rec


def rnd_state(r, at, names):
    st = {}
    if r.random() < 0.15:
        st["other"] = {"k": 1}
    if r.random() < 0.7:
        st["keepwarm"] = {n: rnd_rec(r, at) for n in names if r.random() < 0.7}
        if names and r.random() < 0.03:
            st["keepwarm"][r.choice(names)] = r.choice(["x", [1], 5, {"at": "abc"}, {"n": "2.5"}, {"at": [1]}])
    if r.random() < 0.2:
        st["ho_pending"] = {r.choice(ALL): NOW - 60}
    if r.random() < 0.1:
        st["ho_close"] = {"z": "z"}
    if r.random() < 0.1:
        st["ho_pause"] = {"z": "eski"}
    if r.random() < 0.03:
        st[r.choice(["keepwarm", "ho_pending", "ho_close", "ho_pause"])] = r.choice([5, "ab", [1, 2], True])
    return st


def rnd_cfg(r):
    return cfg(keepwarm=r.choice(["act"] * 5 + ["dry"] * 3 + ["off", "", "ACT"]), drain=r.random() < 0.06,
               keepwarm_min_tokens=r.choice([100_000] * 6 + [0, 300_001]), keepwarm_after_minutes=r.choice([52] * 6 + [0, 1, 58, 59]),
               keepwarm_max_consecutive=r.choice([3] * 5 + [0, 1, 2, -1]), keepwarm_chain_close=r.choice(["dry", "act", "act", "off", ""]),
               keepwarm_pause_exempt=r.choice(["copsdev"] * 4 + ["", " cli , p2 ,", ",,", "CLI", "x,baska"]),
               mode=r.choice(["act", "act", "observe"]))


def rnd_projects(r):
    return {n: P(n if r.random() < 0.95 else n + "_kayıt", phase=r.choice(["planned"] * 5 + ["planning", "done", "paused", "idea"]),
                 notes=r.choice(NOTES), only_task=r.random() < 0.06) for n in ALL if r.random() < 0.8}


def rnd_world(r):
    if r.random() < 0.6:
        return None
    sid = r.choice(["default", "iso"])
    other = "iso" if sid == "default" else "default"
    return sw.World(sid=sid, owners={n: r.choice([sid, sid, sid, other, ""]) for n in ALL if r.random() < 0.85},
                    conflicts=frozenset(n for n in ALL if r.random() < 0.08), brains={"degnekci": sid},
                    owned={n: r.choice(["", n, n + "-2"]) for n in ALL if r.random() < 0.2})


r = random.Random(80_808)
for _ in range(2500):
    at = r.choice([NOW - 1200, NOW - 3300, NOW - 7200])
    views = [rnd_view(r, at) for _ in range(r.choice([0, 1, 1, 1, 2, 2, 3, 4]))]
    projects, c = rnd_projects(r), rnd_cfg(r)
    owners = r.choice([None, None, [], ["cli"], ["baska", "p2"], ALL[:3]])
    pending = r.choice([None, None, [], ["cli"], ["baska", "p2"], ALL[:3]])
    ow = None if r.random() < 0.25 else {n: r.choice([0, 0, 1, 2, -1, None, "raise"]) for n in ALL}
    planned = [] if r.random() < 0.8 else [sw.Action(r.choice(["directive", "keepwarm"]), r.choice(ALL))]
    plan(views, projects, rnd_state(r, at, [v.name for v in views]), c, planned=planned, world=rnd_world(r), open_work=ow,
         owner_projects=owners, answer_pending=pending)
    for v in views:
        parts(v, projects, c, open_work=ow, owner_projects=owners, answer_pending=pending)

# ── zincirler: state tick'ten tick'e taşınır (7 dk'lık tick, ~2,8 sa) ──
def respond_dry(i, now, acts, last):
    return last                                                   # dry: dürtme gitmez, son etkinlik değişmez


def respond_silent(i, now, acts, last):
    return now + 30 if any(a.kind == "keepwarm" for a in acts) else last      # yalnız dürtmenin kendi turu


def respond_real(i, now, acts, last):
    if i % 9 == 8:
        return now - 5                                            # sahip/oturum gerçekten konuştu
    return respond_silent(i, now, acts, last)


for kw_mode in ("dry", "act"):
    for close in ("dry", "act", "off"):
        for mode in ("act", "observe"):
            for owner in (True, False):
                for respond in (respond_dry, respond_silent, respond_real):
                    state, last = {}, NOW - 54 * 60
                    c = cfg(keepwarm=kw_mode, keepwarm_chain_close=close, mode=mode)
                    for i in range(24):
                        now = NOW + i * 420
                        ret = plan([view(last_activity=last, last_assistant=OWNER_TXT if owner else "STEWARD-NEXT: testler")],
                                   {"cli": P("cli")}, state, c, now=now, open_work=WORK)
                        acts, state = ret
                        last = respond(i, now, acts, last)

need = ["keepwarm:ok", "keepwarm:devam", "idle_close:ho", "idle_close:dry", "error", "unchanged"]
need += ["skip:" + s for s in ("ok", "not_local_claude", "busy", "not_project", "phase", "only_task", "small_context", "unknown_age", "not_due")]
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
