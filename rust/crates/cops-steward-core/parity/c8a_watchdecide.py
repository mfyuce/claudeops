#!/usr/bin/env python3
"""C8a dilimi `watchdecide`: `py/claudeops/commands/web_steward.py`nin maliyet bekçisi, kota tutma/yeniden açma ve direktif
TODO kaydı, GERÇEK Python'dan.

Gerçek işlevler çağrılır: `ucli_cost_watch` (`ucli_cost.state`, `time.strftime`, `_ucli_brains`, `brain_stop`, `notify_phone`,
`sw.log_event` sahte; `_COST_WATCH` her zincirde tohumlanır), `quota_blocking`, `quota_scoped`, `quota_held_projects`,
`quota_blocks_target` (`_QUOTA["decision"]` ve `_project_cli` sahte; ÇAĞRILIP ÇAĞRILMADIĞI kaydedilir), `_quota_reopen_check`
(`steward_config`, `claudeops.settings.save_settings`, `notify_phone`, `sw.log_event`, `diag_log`, `_quota_save` sahte; `_QUOTA`
tohumlanır), `_directive_is_nudge`, `_todo_record_directive` (GERÇEK geçici dizin, GERÇEK `_cwd_resolver`/`_doc_path` zinciri
çözümü; `_remote_edit_doc` ve `time.strftime` sahte) ve `_todo_directive_state` (geçici dizin; `sw.load_projects` sahte).
Vektör biçimleri (hepsi `{args, ret}`):
- `ucli_cost_watch`: args `{init, ops:[{day, cap, usd, brains:[spec]}]}`; spec = true/false (`brain_stop` `{"ok": ..}`), "raise" (istisna),
  "none" (`None` döner), "ok0" (`{"ok": 0}`), "okstr" (`{"ok": "evet"}`); ret = op başına `{ret, log, state}`; günlük satırları
  `["brains"]` (`_ucli_brains` çağrısı), `["brain_stop", i]`, `["event", "ucli_cost_cap", kw]`, `["notify", metin, başlık]`.
- `_quota_reopen_check`: args `{init:{ok_polls, closed, closed_at}, ops:[{action, week_pct?, now, enabled:{sid: true|false|"raise"},
  save:{sid:"raise"}}]}` (`action` null = karar nesnesinde öznitelik yok; `week_pct` yok = `u`da öznitelik yok); ret = op başına
  `{ret, log, state}`; günlük `["save", yama]`, `["event", "quota_reopen", kw]`, `["diag", ad, sid, hata]`, `["notify", metin]`, `["quota_save"]`.
- `quota_blocks_target`: args `{action, brain_cli, cli}` ret `{ret, pcli_called}`. `quota_held_projects`: args `{names, clis}` ret sıralı liste.
- `_todo_record_directive`: args `{project:{known,host,name}, name, text, did, actor, reason, date, sid, todo, remote}`, ret `{res, log, after}`.
- `_todo_directive_state`: args `{todo: null | metin, did}`.
Taşınmayan: `_COST_WATCH` dışı `ucli_cost.state` okuması, `_remote_edit_doc` iç adımları (kapı, okuma, çakışma denetimi), Python `except Exception`
dalları (G/Ç hatası; `diag_log` metni), dosyanın geçersiz UTF-8 baytları (`errors="replace"` çağıranın kod çözümü).
Kullanım: `python3 parity/c8a_watchdecide.py` (`-I` değil: `web_steward` içe aktarımı kullanıcı site-paketindeki `websockets`i ister).
"""
import collections, gzip, json, os, random, stat, sys, tempfile, time, types
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
ENVDIR = env.isolate()
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

PREFIX = "web_steward."
OWN = ["watchdecide_consts", "ucli_cost_watch", "quota_blocking", "quota_scoped", "quota_held_projects", "quota_blocks_target",
       "_quota_reopen_check", "_directive_is_nudge", "_todo_record_directive", "_todo_directive_state"]
LIMIT = {"ucli_cost_watch": 3000, "_quota_reopen_check": 3000, "quota_held_projects": 900, "_todo_record_directive": 2600,
         "_directive_is_nudge": 1500, "_todo_directive_state": 1500}
OUT, SEEN, STATS = {}, set(), collections.Counter()
r = random.Random(20261213)
REAL_STRFTIME = time.strftime
NOW0 = 1.7e9


def add(name, args, ret):
    assert name in OWN, name
    line = json.dumps({"args": args, "ret": ret, "now": 0}, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)


# ── sabitler ──
add("watchdecide_consts", {}, {"QUOTA_COLD_REOPEN_SECONDS": ws.QUOTA_COLD_REOPEN_SECONDS, "QUOTA_METERED_CLIS": sorted(ws.QUOTA_METERED_CLIS),
                               "SKIP": list(ws._TODO_DIRECTIVE_SKIP_REASONS), "DEFAULT_CLI": ws.DEFAULT_CLI})
STATS["consts"] += 1

# ═════════════════ ucli_cost_watch ═════════════════
COST_INIT = {"day": "", "warned": False, "stopped": False}


def cost_state():
    w = ws._COST_WATCH
    return {"day": w.get("day"), "cap": w.get("cap"), "warned": bool(w.get("warned")), "stopped": bool(w.get("stopped")),
            "notified": bool(w.get("notified")), "warn_stage": int(w.get("warn_stage") or 0)}


def cost_chain(ops, init=None):
    args = {"init": init, "ops": ops}
    ws._COST_WATCH.clear()
    ws._COST_WATCH.update(init if init is not None else COST_INIT)
    outs = []
    cur = {}
    log = []

    def stop(c):
        log.append(["brain_stop", c.i])
        spec = cur["brains"][c.i]
        if spec == "raise":
            raise RuntimeError("boom")
        if spec == "none":
            return None
        if spec == "ok0":
            return {"ok": 0}
        if spec == "okstr":
            return {"ok": "evet"}
        return {"ok": spec}

    def brains(base=None):
        log.append(["brains"])
        return [types.SimpleNamespace(i=i) for i in range(len(cur["brains"]))]

    def notify(text, *a, **k):
        log.append(["notify", text, k.get("title")])
        return True

    def event(ev, /, **kw):
        log.append(["event", ev, kw])

    strf = lambda fmt, *a: cur["day"] if fmt == "%Y-%m-%d" else REAL_STRFTIME(fmt, *a)
    with mock.patch.object(ws, "notify_phone", notify), mock.patch.object(ws, "brain_stop", stop), \
            mock.patch.object(ws, "_ucli_brains", brains), mock.patch.object(ws.sw, "log_event", event), \
            mock.patch.object(time, "strftime", strf):
        for op in ops:
            cur.update(day=op["day"], brains=op.get("brains", []))
            log.clear()
            st = {"today_usd": op["usd"], "cap_usd": op["cap"], "pct": None, "cache_ttl": "1h"}
            with mock.patch("claudeops.ucli_cost.state", lambda **k: st):
                ret = ws.ucli_cost_watch(types.SimpleNamespace(brain_cli="ucli"))
            outs.append({"ret": ret, "log": [list(x) for x in log], "state": cost_state()})
    ws._COST_WATCH.clear()
    ws._COST_WATCH.update(COST_INIT)
    add("ucli_cost_watch", args, outs)
    for op, o in zip(ops, outs):
        for x in o["log"]:
            if x[0] == "event":
                STATS["cost:event"] += 1
            if x[0] == "notify":
                STATS["cost:notify_cap" if "TAVANA" in x[1] else "cost:notify_warn%s" % (90 if "%90" in x[1] else 80)] += 1
                STATS["cost:brains_warn" if "beyin durur" in x[1] else "cost:nobrains_warn" if "etkilenmez" in x[1] else "cost:x"] += 1
                STATS["cost:alt" if "brain_cli claude" in x[1] else "cost:noalt"] += 1
                STATS["cost:failed_note" if "durdurulamadı" in x[1] else "cost:ok_note"] += 1
        STATS["cost:nocap"] += o["ret"]["cap"] == 0
        STATS["cost:stopped_cleared"] += o["state"]["stopped"] is False and any(x[0] == "brain_stop" for x in o["log"])
        STATS["cost:brain_stop_ok"] += any(x[0] == "brain_stop" for x in o["log"])
    return outs


def op(day, cap, usd, brains=None):
    return {"day": day, "cap": cap, "usd": usd, "brains": [True] if brains is None else brains}


D1, D2 = "2026-12-01", "2026-12-02"
# py/tests/test_ucli_cost_watch.py sahneleri
cost_chain([op(D1, 0, 50)])
cost_chain([op(D1, 10.0, 8.5), op(D1, 10.0, 8.5)])
cost_chain([op(D1, 10.0, 8.2), op(D1, 10.0, 9.3), op(D1, 10.0, 9.3)])
cost_chain([op(D1, 10.0, 10.2), op(D1, 10.0, 10.2)])
cost_chain([op(D1, 10.0, 11, [])])
cost_chain([op(D1, 10.0, 11, [True, "raise", False])])
cost_chain([op(D1, 10.0, 8.5, [])])
cost_chain([op(D1, 10.0, 10.5), op(D1, 20.0, 10.5), op(D1, 20.0, 16.5), op(D1, 20.0, 20.5)])
cost_chain([op(D1, 10.0, 11, [False]), op(D1, 10.0, 11, [True]), op(D1, 10.0, 11, [True])])
cost_chain([op(D1, 10.0, 8.5), op(D1, 10.0, 8.6)])
# kenarlar: tam kademe sınırları, tavan sınırı, ucu ucuna
for cap in [10.0, 3.0, 2.5, 0.4, 100.0, 7, 0.1, 1e-3, 12.5, 33.3]:
    for k in [0.0, 0.5, 0.79, 0.7999999999, 0.8, 0.8000000001, 0.85, 0.89, 0.9, 0.9000000001, 0.95, 0.999999999, 1.0, 1.0000000001, 1.5, 3]:
        usd = cap * k
        cost_chain([op(D1, cap, usd, [True]), op(D1, cap, usd, [True])])
    cost_chain([op(D1, cap, cap * 0.8), op(D1, cap, cap * 0.9), op(D1, cap, cap), op(D1, cap, cap * 0.5), op(D1, cap, cap * 0.95)])
# gün değişimi / tavan değişimi / tavan <= 0 / seed durumları
cost_chain([op(D1, 10.0, 10.2), op(D2, 10.0, 10.2), op(D2, 10.0, 10.2)])
cost_chain([op(D1, 10.0, 9.5), op(D2, 10.0, 9.5), op(D2, 10.0, 9.5), op(D1, 10.0, 9.5)])
cost_chain([op(D1, 10.0, 9.5), op(D1, 0, 9.5), op(D1, 10.0, 9.5)])
cost_chain([op(D1, 10.0, 9.5), op(D1, -5, 9.5), op(D1, 10.0, 9.5), op(D1, 20.0, 19.0)])
cost_chain([op(D1, 10.0, 9.5), op(D1, 10, 9.5), op(D1, 10.0, 9.5)])
cost_chain([op("", 10.0, 9.5), op("", 10.0, 9.5)])
for init in [{"day": D1, "cap": 10.0, "warned": False, "stopped": True, "notified": False, "warn_stage": 0},
             {"day": D1, "cap": 10.0, "warned": True, "stopped": False, "notified": True, "warn_stage": 90},
             {"day": D1, "cap": 10.0, "warned": True, "stopped": False, "notified": True, "warn_stage": 80},
             {"day": D1, "cap": 10.0, "warned": False, "stopped": True, "notified": True, "warn_stage": 0},
             {"day": D1, "cap": None, "warned": False, "stopped": False, "warn_stage": None},
             {"day": D1, "cap": 10.0, "warned": False, "stopped": False, "notified": True, "warn_stage": 0},
             {"day": D2, "warned": False, "stopped": True}]:
    for u in [8.1, 9.5, 10.5]:
        cost_chain([op(D1, 10.0, u), op(D1, 10.0, u)], init)
        cost_chain([op(D2, 10.0, u, [False, True])], init)
# bildirim metin biçimi: Python `{usd:.2f}` / `{cap:.0f}` yarım değerlerde (Rust format! ile aynı olmalı)
for usd in [2.5, 0.125, 10.005, 9.995, 0.375, 99.999, 0.005, 1.005, 2.675, 12345678.125, 1e7 + 0.5, 0.0, 1e-9]:
    for cap in [0.5, 1.5, 2.5, 3.5, 10.0, 0.4, 100.4, 1e9 + 0.5]:
        cost_chain([op(D1, cap, usd, [True, False]), op(D2, cap, usd * 1.0000001, [])])
        cost_chain([op(D1, cap, cap * 0.85 if usd < cap else usd), op(D1, cap, cap * 0.95)])
for usd in [2.5, 0.125, 10.005, 1.005, 2.675, 0.0449999]:
    cost_chain([op(D1, usd - 0.001 if usd > 0.001 else 1e-3, usd, [True])])
# rastgele zincirler (tohumlu)
CAPS = [0, -1, 10.0, 10, 20.0, 2.5, 0.4, 100.0, 1e-3, 5.0, 50]
SPECS = [True, True, True, False, "raise", "none", "ok0", "okstr"]
for i in range(1700):
    ops = []
    cap = r.choice(CAPS)
    day = r.choice([D1, D2, ""])
    for _ in range(r.randint(1, 9)):
        if r.random() < 0.15:
            cap = r.choice(CAPS)
        if r.random() < 0.12:
            day = r.choice([D1, D2, "2026-12-03"])
        k = r.choice([0, 0.3, 0.79, 0.8, 0.84, 0.9, 0.93, 0.99, 1.0, 1.2, 2.0, r.random() * 1.4])
        usd = round(abs(cap) * k, r.choice([1, 2, 3, 9])) if r.random() < 0.7 else abs(cap) * k
        brains = [r.choice(SPECS) for _ in range(r.choice([0, 1, 1, 1, 2, 3]))]
        ops.append(op(day, cap, usd, brains))
    cost_chain(ops, r.choice([None, None, None, {"day": D1, "cap": r.choice(CAPS), "warned": r.random() < 0.5, "stopped": r.random() < 0.5,
                                                 "notified": r.random() < 0.5, "warn_stage": r.choice([0, 80, 90])}]))

# ═════════════════ quota_blocking / quota_scoped / held / blocks_target ═════════════════
ACTIONS = [None, "ok", "drain", "shutdown", "stop", "", "DRAIN", "stop "]
BRAIN_CLIS = ["claude", "ucli", None, "", "UCLI", "codex", "ucli "]
CLIS = ["claude", "ucli", "codex", "agy", "copilot", None, "raise", "", "Claude"]
for a in ACTIONS:
    ws._QUOTA["decision"] = types.SimpleNamespace(action=a) if a is not None else None
    add("quota_blocking", {"action": a}, ws.quota_blocking())
    STATS["qb:true" if ws.quota_blocking() else "qb:false"] += 1
ws._QUOTA["decision"] = None
for b in BRAIN_CLIS:
    c = sw.Config()
    c.brain_cli = b
    add("quota_scoped", {"brain_cli": b}, ws.quota_scoped(c))
    STATS["qs:true" if ws.quota_scoped(c) else "qs:false"] += 1
del c

CUR = {"cli": None, "calls": 0}


def pcli(name):
    CUR["calls"] += 1
    if CUR["cli"] == "raise":
        raise RuntimeError("fleet")
    return CUR["cli"]


with mock.patch.object(ws, "_project_cli", pcli):
    for a in ACTIONS:
        ws._QUOTA["decision"] = types.SimpleNamespace(action=a) if a is not None else None
        for b in BRAIN_CLIS:
            for cl in CLIS:
                CUR.update(cli=cl, calls=0)
                cfg = sw.Config()
                cfg.brain_cli = b
                ret = ws.quota_blocks_target("proje", cfg)
                add("quota_blocks_target", {"action": a, "brain_cli": b, "cli": cl}, {"ret": ret, "pcli_called": CUR["calls"] > 0})
                STATS["bt:pcli_called"] += CUR["calls"] > 0
                STATS["bt:raise_true"] += cl == "raise" and CUR["calls"] > 0 and ret
                STATS["bt:true"] += ret
                STATS["bt:false"] += not ret
    ws._QUOTA["decision"] = None

    NAMES = ["a", "b", "c", "ç", "d", "e", ""]

    def held(names, clis, explicit=True):
        def cli_of(n):
            s = clis[n]
            if s == "raise":
                raise RuntimeError("x")
            return s
        res = ws.quota_held_projects(names, cli_of=cli_of)
        assert isinstance(res, frozenset)
        add("quota_held_projects", {"names": names, "clis": clis}, sorted(res))
        STATS["held:nonempty"] += bool(res)
        STATS["held:empty"] += not res
        STATS["held:raise_in"] += any(clis[n] == "raise" and n in res for n in names)

    held(["a", "b", "c"], {"a": "claude", "b": "ucli", "c": "codex"})        # py/tests/test_quota_scoped_api_credit
    held([], {})
    held(["a", "a", "b"], {"a": "claude", "b": None})
    held(["a", "b"], {"a": "raise", "b": "raise"})
    held(["a", "b", "ç"], {"a": "Claude", "b": "", "ç": "claude"})
    for _ in range(700):
        names = [r.choice(NAMES) for _ in range(r.randint(0, 6))]
        held(names, {n: r.choice(CLIS) for n in NAMES})
ws._QUOTA["decision"] = None

# ═════════════════ _quota_reopen_check ═════════════════
Q_INIT = {"ok_polls": 0, "closed": [], "closed_at": 0.0}


def q_state():
    q = ws._QUOTA
    return {"ok_polls": q.get("ok_polls"), "closed": list(q.get("closed") or []), "closed_at": float(q.get("closed_at") or 0.0)}


def reopen_chain(init, ops):
    args = {"init": init, "ops": ops}
    saved = {k: ws._QUOTA.get(k) for k in ("ok_polls", "closed", "closed_at")}
    ws._QUOTA.update(ok_polls=init["ok_polls"], closed=list(init["closed"]), closed_at=init["closed_at"])
    log, outs, cur = [], [], {}

    def cfg_for(sid="default"):
        spec = cur["enabled"].get(sid, False)
        if spec == "raise":
            raise RuntimeError("cfg")
        return types.SimpleNamespace(enabled=spec)

    def save(patch):
        sid = "default" if "steward" in patch else next(iter(patch["stewards"]))
        if cur["save"].get(sid) == "raise":
            raise RuntimeError("boom")
        log.append(["save", patch])

    def notify(text, *a, **k):
        assert not a and not k
        log.append(["notify", text])
        return True

    def event(ev, /, **kw):
        kw = dict(kw)
        assert kw.pop("paths") == "default"
        log.append(["event", ev, kw])

    def diag(msg, **kw):
        log.append(["diag", msg, kw["sid"], kw["error"]])

    with mock.patch.object(ws, "steward_config", cfg_for), mock.patch("claudeops.settings.save_settings", save), \
            mock.patch.object(ws.sw, "load_state", lambda sid=None: {"human_off": 5.0} if sid in cur["human_off"] else {}), \
            mock.patch.object(ws, "notify_phone", notify), mock.patch.object(ws.sw, "log_event", event), \
            mock.patch.object(ws, "diag_log", diag), mock.patch.object(ws, "_quota_save", lambda: log.append(["quota_save"])):
        for o in ops:
            cur.update(enabled=o.get("enabled", {}), save=o.get("save", {}), human_off=o.get("human_off", []))
            d = types.SimpleNamespace(action=o["action"]) if o.get("action") is not None else types.SimpleNamespace()
            u = types.SimpleNamespace(week_pct=o["week_pct"]) if "week_pct" in o else types.SimpleNamespace()
            log.clear()
            ret = ws._quota_reopen_check(d, u, now=o["now"])
            outs.append({"ret": ret, "log": [list(x) for x in log], "state": q_state()})
    ws._QUOTA.update(saved)
    add("_quota_reopen_check", args, outs)
    for o, x in zip(ops, outs):
        L = x["log"]
        STATS["rq:reopened"] += bool(x["ret"])
        STATS["rq:empty_ret"] += not x["ret"]
        STATS["rq:not_ok"] += o.get("action") != "ok"
        STATS["rq:no_action_attr"] += o.get("action") is None
        STATS["rq:cold"] += any(y[0] == "notify" and "soğuk" in y[1] for y in L)
        STATS["rq:notify_back"] += any(y[0] == "notify" and "kullanım düştü" in y[1] for y in L)
        STATS["rq:diag"] += any(y[0] == "diag" for y in L)
        STATS["rq:already"] += bool(x["ret"]) and not any(y[0] == "event" for y in L) and any(y[0] == "quota_save" for y in L)
        STATS["rq:event_cold"] += any(y[0] == "event" and y[2].get("cold") is True for y in L)
        STATS["rq:event_warm"] += any(y[0] == "event" and y[2].get("cold") is False for y in L)
        STATS["rq:human_off"] += any(y[1] == "quota_reopen_skipped" for y in L if y[0] == "event")
        STATS["rq:default_patch"] += any(y[0] == "save" and "steward" in y[1] for y in L)
        STATS["rq:sid_patch"] += any(y[0] == "save" and "stewards" in y[1] for y in L)
        STATS["rq:closed_cleared"] += x["state"]["closed"] == [] and x["state"]["closed_at"] == 0.0 and any(y[0] == "quota_save" for y in L)
        STATS["rq:closed_partial"] += bool(x["state"]["closed"]) and any(y[0] == "quota_save" for y in L)
        STATS["rq:wait_ready"] += o.get("action") == "ok" and not L and bool(x["state"]["closed"])
        STATS["rq:no_week"] += "week_pct" not in o and any(y[0] == "notify" and "%?" in y[1] for y in L)
    return outs


NOW = NOW0
ok = lambda now, **k: {"action": "ok", "now": now, **k}
# py/tests/test_empty_fleet_p0.py sahneleri
reopen_chain({"ok_polls": 0, "closed": ["default", "reviewer"], "closed_at": NOW - 7200}, [ok(NOW, week_pct=9.0), ok(NOW, week_pct=9.0)])
for gap in (3600, 7200):
    reopen_chain({"ok_polls": 0, "closed": ["default", "reviewer"], "closed_at": NOW - gap}, [ok(NOW, week_pct=9.0), ok(NOW, week_pct=9.0)])
reopen_chain({"ok_polls": 0, "closed": ["default", "reviewer"], "closed_at": NOW - 7200},
             [ok(NOW, week_pct=96.0), {"action": "drain", "now": NOW, "week_pct": 96.0}])
# insanın kapattığı kimlik açılmaz, listeden düşer (P2-08)
for off, en in ((["default"], {}), (["b", "default"], {}), (["b"], {"b": True}), (["b"], {"default": "raise"})):
    reopen_chain({"ok_polls": 1, "closed": ["default", "b"], "closed_at": NOW - 9000}, [ok(NOW, week_pct=9.0, human_off=off, enabled=en), ok(NOW + 60, week_pct=9.0)])
# kenarlar
for gap in [0, 1, 1799, 1799.9999, 1800, 1800.5, 3599.9, 3600, 7199, 7199.999999999999, 7200, 7200.000001, 7260, 7319.99, 7320, 86400, 1e6]:
    reopen_chain({"ok_polls": 1, "closed": ["a", "default", "b"], "closed_at": NOW - gap}, [ok(NOW, week_pct=12.5, enabled={"b": True})])
    reopen_chain({"ok_polls": 0, "closed": ["a"], "closed_at": NOW - gap}, [ok(NOW, week_pct=None), ok(NOW + 1, week_pct=None)])
for wp in [None, 0, 61, 61.5, 0.1, 100.0, "x", 1e-05, 1e22, True]:
    reopen_chain({"ok_polls": 1, "closed": ["default", "z"], "closed_at": NOW - 4000}, [ok(NOW, week_pct=wp)])
reopen_chain({"ok_polls": 1, "closed": ["default", "z"], "closed_at": NOW - 4000}, [ok(NOW)])
reopen_chain({"ok_polls": 1, "closed": ["default"], "closed_at": NOW - 4000}, [{"action": None, "now": NOW}, ok(NOW), ok(NOW)])
reopen_chain({"ok_polls": 5, "closed": [], "closed_at": 0.0}, [ok(NOW, week_pct=1), ok(NOW, week_pct=1)])
reopen_chain({"ok_polls": 5, "closed": [], "closed_at": NOW - 9999}, [ok(NOW, week_pct=1)])
reopen_chain({"ok_polls": 5, "closed": ["a"], "closed_at": 0.0}, [ok(NOW, week_pct=1), ok(NOW, week_pct=1)])
reopen_chain({"ok_polls": 5, "closed": ["a", "a", "b"], "closed_at": NOW - 5000}, [ok(NOW, week_pct=3, enabled={"a": True})])
# G/Ç hatası: steward_config, save_settings istisnası; sonraki yoklamada yeniden denenir
reopen_chain({"ok_polls": 1, "closed": ["default", "a", "b", "c"], "closed_at": NOW - 4000},
             [ok(NOW, week_pct=7, enabled={"a": "raise", "b": True}, save={"c": "raise"}), ok(NOW + 5, week_pct=7), ok(NOW + 10, week_pct=7)])
reopen_chain({"ok_polls": 1, "closed": ["a", "b"], "closed_at": NOW - 9000}, [ok(NOW, week_pct=7, enabled={"a": "raise", "b": "raise"})])
reopen_chain({"ok_polls": 1, "closed": ["a", "b"], "closed_at": NOW - 9000}, [ok(NOW, week_pct=7, save={"a": "raise", "b": "raise"})])
reopen_chain({"ok_polls": 1, "closed": ["a", "b"], "closed_at": NOW - 9000}, [ok(NOW, enabled={"a": True, "b": True})])
reopen_chain({"ok_polls": 1, "closed": ["çağrı", "default"], "closed_at": NOW - 100000}, [ok(NOW, week_pct=3)])
# rastgele zincirler
SIDS = ["default", "reviewer", "a", "b", "çağrı", "zz"]
ACT = ["ok", "ok", "ok", "ok", "drain", "stop", "shutdown", "", None]
WPS = [None, 0, 9.0, 61.5, 100, "x", 0.1]
for i in range(1700):
    t = r.choice([NOW0, 0.0, 5e6])
    closed = [r.choice(SIDS) for _ in range(r.choice([0, 1, 2, 2, 3, 4]))]
    closed = closed if r.random() < 0.2 else list(dict.fromkeys(closed))
    gap = r.choice([0, 30, 1799, 1800, 3000, 7199, 7200, 7201, 90000, r.random() * 20000])
    init = {"ok_polls": r.choice([0, 0, 1, 1, 2, 3]), "closed": closed, "closed_at": r.choice([0.0, t - gap, t - gap, t - gap])}
    ops = []
    for _ in range(r.randint(1, 7)):
        o = {"action": r.choice(ACT), "now": t}
        if r.random() < 0.85:
            o["week_pct"] = r.choice(WPS)
        en = {s: r.choice([False, False, True, "raise"]) for s in SIDS if r.random() < 0.5}
        sv = {s: "raise" for s in SIDS if r.random() < 0.12}
        if en:
            o["enabled"] = en
        if sv:
            o["save"] = sv
        ops.append(o)
        t += r.choice([0, 60, 300, 1800, 3600, 7200])
    reopen_chain(init, ops)

# ═════════════════ _directive_is_nudge ═════════════════
def nudge(text):
    ret = ws._directive_is_nudge(text)
    add("_directive_is_nudge", {"text": text}, ret)
    STATS["nu:true" if ret else "nu:false"] += 1


NUDGE_TEXTS = ["devam", "devam: X", "devam et", "DEVAM", "Devam: şunu yap", "  devam  \n et ", "devamı var", "dev am", "x devam", "",
               "devam" + "a" * 114, "devam" + "a" * 115, "devam" + "a" * 116, "devam " + "ç" * 113, "devam " + "ç" * 114, "devam " + "ç" * 115,
               "İdevam", "devam" + "İ" * 100, "devam" + "İ" * 60, "devam" + "İ" * 57, "devam" + "İ" * 58, "devam" + "İ" * 59, "devam" + "Σ" * 60,
               "devam\t  x", "devam x", "devam\x1cx", "devam\x85x", "devam " + "w " * 100, "devam " + "w  " * 40, "devam💥" * 20,
               "devam" + "\n" * 200, "\ndevam", "devam\r\nx", "ǅdevam", "dEvAm"]
for t in NUDGE_TEXTS:
    nudge(t)
WORDS = ["devam", "Devam:", "DEVAM", "iş", "bitir", "ç", "İ", "💥", "x" * 30, "a", " ", "\t", "\n", "  ", "Σ", "ǅ", " ", "\x1c", "\x85"]
for _ in range(1300):
    s = "".join(r.choice(WORDS) + r.choice(["", " ", "  ", "\n"]) for _ in range(r.randint(0, 40)))
    if r.random() < 0.5:
        s = "devam" + r.choice(["", " ", ": "]) + s
    nudge(s)
for n in range(100, 140):
    nudge("devam" + "a" * (n - 5))
    nudge("devam " + "i" * (n - 6))

# ═════════════════ _todo_record_directive ═════════════════
ws_remote = {"cur": None}


def summ(text):
    flat = " ".join(text.split())
    return flat if len(flat) <= 400 else flat[:397] + "..."


def mk_todo(spec, tmp):
    """`spec` -> (cwd, dosya yolu, sonradan okunacak yol). Dönen cwd '' = klasör çözülemedi."""
    mode = spec["mode"]
    if mode == "nocwd":
        return "", None
    cwd = tempfile.mkdtemp(dir=tmp)
    path = os.path.join(cwd, "TODO.md")
    if mode == "file" or mode == "unreadable":
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(spec["text"])
        if mode == "unreadable":
            os.chmod(path, 0)
    elif mode == "dir":
        os.mkdir(path)
    elif mode == "symlink_out":
        out = tempfile.mkdtemp(dir=tmp)
        with open(os.path.join(out, "x.md"), "w", encoding="utf-8") as f:
            f.write(spec.get("text", "# dış\n"))
        os.symlink(os.path.join(out, "x.md"), path)
    return cwd, path


def record(project, name, text, did, actor, reason, date, sid, todo, remote=None):
    """project: None | {"name","host"} (host '' = yerel)."""
    args = {"project": None if project is None else {"name": project["name"], "host": bool(project["host"])}, "name": name, "text": text,
            "did": did, "actor": actor, "reason": reason, "date": date, "sid": sid, "todo": todo, "remote": remote}
    tmp = tempfile.mkdtemp(dir=ENVDIR)
    cwd, path = mk_todo(todo, tmp)
    log = []

    def fake_remote(host, nm, fname, edit, s):
        row = ["remote", host, nm, fname, s]
        mode = remote["mode"]
        if mode == "raise":
            log.append(row + ["raise"])
            raise RuntimeError("uzak")
        if mode == "fixed":
            log.append(row + [None])
            return remote["res"]
        if remote["text"] is None:
            log.append(row + [None])
            return "remote_unreadable"
        new = edit(remote["text"])
        log.append(row + [new])
        return "already" if new is None else "written"

    p = None if project is None else sw.Project(name=project["name"], host="ulak_31" if project["host"] else "")
    data = {"actor": actor, "reason": reason}
    strf = lambda fmt, *a: date if fmt == "%Y-%m-%d" else REAL_STRFTIME(fmt, *a)
    with mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: cwd)), mock.patch.object(ws, "_remote_edit_doc", fake_remote), \
            mock.patch.object(ws, "diag_log", lambda *a, **k: None), mock.patch.object(time, "strftime", strf):
        res = ws._todo_record_directive(p, name, text, did, data, sid)
    after = None
    if path is not None and todo["mode"] in ("file", "unreadable"):
        os.chmod(path, 0o644)
        with open(path, "rb") as f:
            after = f.read().decode("utf-8")
    add("_todo_record_directive", args, {"res": res, "log": log, "after": after})
    S = STATS
    S["tr:" + res.split(":")[0] + (":" + res.split(":")[1] if ":" in res else "")] += 1
    S["tr:host"] += bool(project and project["host"]) and res != "skipped:no_local_project"
    S["tr:remote_" + (remote["mode"] if remote else "none")] += bool(remote) and bool(log)
    S["tr:mode_" + todo["mode"]] += 1
    S["tr:long_summary"] += res in ("added",) and len(" ".join(text.split())) > 400
    S["tr:crlf_file"] += todo["mode"] == "file" and "\r" in todo["text"] and res == "added"
    return res


def rec_local(text, did="aaaaaaaaaaaa", actor="", reason="", file="# TODO\n", date="2026-12-13", mode="file", project=None, name="okp"):
    project = project or {"name": "okp", "host": ""}
    todo = {"mode": mode, "text": file} if mode in ("file", "unreadable") else {"mode": mode}
    return record(project, name, text, did, actor, reason, date, "default", todo)


# py/tests/test_directive_auto_todo.py sahneleri (aynı dizi: dosya adımdan adıma taşınır)
body = "# TODO\n"
rec_local("şunu\nyap", "abc123def456")
rec_local("şunu yap", "aaaaaaaaaaaa", file=body)
rec_local("şunu  yap", "bbbbbbbbbbbb", file=body + "- [ ] (2026-12-13, direktif aaaaaaaaaaaa) şunu yap\n")
rec_local("başka iş", "aaaaaaaaaaaa", file=body + "- [ ] (2026-12-13, direktif aaaaaaaaaaaa) şunu yap\n")
rec_local("şunu yap", "bbbbbbbbbbbb", file=body + "- [x] (2026-12-13, direktif aaaaaaaaaaaa) şunu yap\n")
rec_local("x", "a1", actor="brain")
rec_local("devam: şu işi bitir ve test et", "a9", actor="brain")
rec_local("TODO 632 için testleri yaz ve push et", "b1", actor="brain")
rec_local("TODO 632 için testleri yaz ve push et", "b2", actor="brain", file=body + "- [ ] (2026-12-13, direktif b1) TODO 632 için testleri yaz ve push et\n")
rec_local("x", "a2", reason="restart: y")
rec_local("x", "a3", reason="review_verify")
record(None, "okp", "x", "a4", "", "", "2026-12-13", "default", {"mode": "file", "text": body})
for rm in [{"mode": "apply", "text": "# TODO\n"}, {"mode": "fixed", "res": "already"}, {"mode": "fixed", "res": "remote_denied"}, {"mode": "fixed", "res": "written"},
           {"mode": "fixed", "res": None}, {"mode": "fixed", "res": ""}, {"mode": "raise"}, {"mode": "apply", "text": None},
           {"mode": "apply", "text": "- [ ] (2026-01-01, direktif c1c1c1c1c1c1) şunu yap lütfen şimdi\n"},
           {"mode": "apply", "text": "- [ ] (2026-01-01, direktif zz) şunu  yap lütfen şimdi\n"}, {"mode": "apply", "text": "# TODO"}, {"mode": "apply", "text": ""}]:
    for txt in ["şunu yap lütfen şimdi", "x y z w", "  ", "uzak " * 90]:
        record({"name": "oiso", "host": "ulak_31"}, "oiso", txt, "c1c1c1c1c1c1", "", "", "2026-12-13", "default", {"mode": "nofile"}, rm)
        record({"name": "oiso", "host": "ulak_31"}, "oisoX", txt, "c1c1c1c1c1c1", "brain", "", "2026-12-13", "u1", {"mode": "nofile"}, rm)
    record({"name": "oiso", "host": "ulak_31"}, "oiso", "x y z w", "d", "", "restart", "2026-12-13", "default", {"mode": "nofile"}, rm)
# dosya durumları
for mode in ["nocwd", "nofile", "dir", "symlink_out"]:
    rec_local("şunu yap lütfen", mode=mode)
rec_local("şunu yap lütfen", mode="unreadable", file="# TODO\n")
rec_local("şunu yap lütfen", mode="unreadable", file="")
# skip nedenleri ve sırası
for reason in ["", "restart", "restart: y", "restartx", "xrestart", "review_verify", "review_verify:a", "review", "Restart", "rev", "restar"]:
    for text in ["x y z w", "", "   ", "\n\t "]:
        for actor in ["", "brain", "extension"]:
            rec_local(text, did="d" + str(len(reason)), actor=actor, reason=reason)
            record(None, "okp", text, "q", actor, reason, "2026-12-13", "default", {"mode": "nofile"})
# brain eylem süzgeci (4+ sözcük ya da 40+ karakter) ve dürtme eşikleri
for txt in ["a b c", "a b c d", "a  b   c    d", "x" * 39, "x" * 40, "x" * 41, "ç" * 39, "ç" * 40, "💥" * 40, "devam", "devam et", "devam: " + "x" * 112, "devam: " + "x" * 111,
            "devam: " + "x" * 113, "devam " + "a " * 57, "devam " + "a " * 56, "devam a b c d", "Devam: a b c d", "DEVAM ET LÜTFEN ŞU İŞİ", "devam" + "İ" * 58,
            "devam" + "İ" * 59, "devam" + "İ" * 57, "[sahip adına] şunu yap lütfen bir bak", "[sahip adına] a", "a b c d e",
            " a b c d", "a b c d", "a\x1cb\x1cc\x1cd"]:
    for actor in ["brain", "human", "", "cops"]:
        rec_local(txt, did="e" + str(len(txt)), actor=actor)
# özet: boşluk katlama, 400/401 kırpma (kod noktası), Unicode
for n in [380, 396, 397, 398, 399, 400, 401, 402, 403, 450, 800]:
    for ch in ["a", "ç", "💥", "é"]:
        rec_local(ch * n, did="f" + str(n))
    rec_local(("ab " * n)[: n + 5], did="g" + str(n))
    rec_local("a\n\n" + "b\t" * (n // 2), did="h" + str(n))
    rec_local("é" * n, did="i" + str(n))
    rec_local(" " + "x " * (n // 2), did="j" + str(n))
    rec_local("a  " * 130 + "z" * 20, did="k" + str(n))
rec_local("  baş ve son boşluk  \n", did="l1")
rec_local("satır1\r\nsatır2\rsatır3 satır4\x85satır5\x1csatır6", did="l2")
# dosya biçimleri: son satır sonu yok, CRLF, çiftleme (kimlik / özet / kapalı)
for fl in ["", "# TODO", "# TODO\n", "# TODO\r\n", "# TODO\r\nx\r\n", "a\rb\r", "a\rb", "\n\n", "x" * 5000,
           "- [ ] (2026-01-01, direktif aaaaaaaaaaaa) eski\n", "- [ ] (2026-01-01, direktif aaaaaaaaaaaa, x) eski\n", "- [ ] (2026-01-01, direktif bbbbbbbbbbbb) şunu yap lütfen şimdi\n",
           "- [x] (2026-01-01, direktif bbbbbbbbbbbb) şunu yap lütfen şimdi\n", "- [ ] (2026-01-01, direktif bbbbbbbbbbbb)  şunu   yap  lütfen  şimdi \n",
           "  - [ ] (2026-01-01, direktif bbbbbbbbbbbb) şunu yap lütfen şimdi\n", "- [ ] (2026-01-01, direktif bbbbbbbbbbbb) şunu yap lütfen şimdi\r\n",
           "- [ ] (2026-01-01, direktif bbbbbbbbbbbb) şunu yap lütfen şimdi", "- [ ] (2026-01-01, direktif bbbbbbbbbbbb) şunu yap lütfen şimdi\n",
           "x\r- [ ] (2026-01-01, direktif bbbbbbbbbbbb) şunu yap lütfen şimdi\r", "texte direktif aaaaaaaaaaaa) başka\n", "direktif aaaaaaaaaaaa,", "ç" * 10 + "\n"]:
    for did in ["aaaaaaaaaaaa", "cccccccccccc"]:
        rec_local("şunu yap lütfen şimdi", did=did, file=fl)
    rec_local("şunu yap lütfen şimdi", did="aaaaaaaaaaaa", actor="brain", file=fl)
# rastgele kayıtlar (tohumlu)
TW = ["şunu", "yap", "devam", "Devam:", "lütfen", "ç", "İ", "💥", "x" * 25, "a", " ", "\t", "\n", "  ", "TODO", "632", "[sahip adına]", " ", "\x1c", "é"]
ACTORS = ["", "", "brain", "brain", "cops", "human", "extension", "readlist"]
REASONS = ["", "", "", "", "restart", "review_verify:x", "restartx", "manual"]
FILES = ["# TODO\n", "", "# TODO", "a\r\nb\r\n", "- [ ] (2026-01-01, direktif aaaaaaaaaaaa) x\n"]
DIDS = ["aaaaaaaaaaaa", "bbbbbbbbbbbb", "abc", "çç", "", "x" * 12]
for i in range(1900):
    n = r.choice([0, 1, 2, 3, 4, 6, 12, 30, 80, 140])
    text = "".join(r.choice(TW) + r.choice(["", " ", "  ", "\n", "\t"]) for _ in range(n))
    if r.random() < 0.15:
        text = r.choice(["a", "ç", "💥", "x "]) * r.choice([39, 40, 41, 396, 397, 398, 399, 400, 401, 402, 405])
    fl = r.choice(FILES)
    did = r.choice(DIDS)
    if r.random() < 0.15:
        fl += "- [ ] (2026-01-01, direktif zzzzzzzzzzzz) " + summ(text) + "\n"
    if r.random() < 0.1:
        fl += "- [x] (2026-01-01, direktif zzzzzzzzzzzz) " + summ(text) + "\r\n"
    host = r.random() < 0.15
    proj = None if r.random() < 0.08 else {"name": r.choice(["okp", "oiso", "çağrı"]), "host": "h" if host else ""}
    todo = {"mode": r.choice(["file"] * 8 + ["nofile", "nocwd", "dir", "symlink_out"]), "text": fl}
    rem = {"mode": r.choice(["apply", "apply", "fixed", "raise"]), "text": r.choice([None, "# TODO\n", fl]), "res": r.choice(["written", "already", "x", None, "remote_denied"])}
    record(proj, r.choice(["okp", "oiso", "çağrı"]), text, did, r.choice(ACTORS), r.choice(REASONS), r.choice(["2026-12-13", "2027-01-01", "ç"]),
           r.choice(["default", "u1"]), todo, rem if host else None)

# ═════════════════ _todo_directive_state ═════════════════
def dstate(todo, did):
    tmp = tempfile.mkdtemp(dir=ENVDIR)
    cwd = tmp
    path = os.path.join(cwd, "TODO.md")
    if todo is not None:
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(todo)
    with mock.patch.object(ws.sw, "load_projects", lambda sid: {}), mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: cwd)):
        res = ws._todo_directive_state("okp", did, "default")
    add("_todo_directive_state", {"todo": todo, "did": did}, res)
    STATS["ds:" + res] += 1


dstate(None, "aaaaaaaaaaaa")
dstate("", "aaaaaaaaaaaa")
LN = ["- [ ] (2026-01-01, direktif aaaaaaaaaaaa) x", "- [x] (2026-01-01, direktif aaaaaaaaaaaa) x", "  - [ ] (2026-01-01, direktif aaaaaaaaaaaa) x",
      "- [ ] (2026-01-01, direktif aaaaaaaaaaaa, y) x", "- [ ]x direktif aaaaaaaaaaaa)", "- [ ] direktif  aaaaaaaaaaaa)", "- [X] direktif aaaaaaaaaaaa)",
      "-[ ] direktif aaaaaaaaaaaa)", "[ ] direktif aaaaaaaaaaaa)", "- [ ] (2026-01-01, direktif bbbbbbbbbbbb) y", "# TODO", "", "ç" * 5,
      "- [ ] direktif aaaaaaaaaaaa)   - [x] direktif zzzzzzzzzzzz)", "- [ ] a\x1c- [x] direktif zzzzzzzzzzzz)", "- [ ] direktif ) boş"]
SEP = ["\n", "\r\n", "\r", "\n\n", ""]
for did in ["aaaaaaaaaaaa", "zzzzzzzzzzzz", "bbbbbbbbbbbb", "", "x" * 12]:
    for ln in LN:
        for sep in SEP:
            dstate(ln + sep, did)
            dstate("# TODO" + sep + ln + sep + "- [x] (d, direktif aaaaaaaaaaaa) kapalı" + sep, did)
for _ in range(1300):
    txt = "".join(r.choice(LN) + r.choice(SEP) for _ in range(r.randint(0, 6)))
    dstate(r.choice([None, txt, txt]), r.choice(["aaaaaaaaaaaa", "zzzzzzzzzzzz", "bbbbbbbbbbbb", "", "ç"]))

# ── kapsam ──
need = ["consts", "cost:event", "cost:notify_cap", "cost:notify_warn80", "cost:notify_warn90", "cost:brains_warn", "cost:nobrains_warn", "cost:alt",
        "cost:noalt", "cost:failed_note", "cost:ok_note", "cost:nocap", "cost:stopped_cleared", "cost:brain_stop_ok", "qb:true", "qb:false", "qs:true",
        "qs:false", "bt:pcli_called", "bt:raise_true", "bt:true", "bt:false", "held:nonempty", "held:empty", "held:raise_in",
        "rq:reopened", "rq:empty_ret", "rq:not_ok", "rq:no_action_attr", "rq:cold", "rq:notify_back", "rq:diag", "rq:already", "rq:event_cold", "rq:event_warm",
        "rq:default_patch", "rq:sid_patch", "rq:closed_cleared", "rq:closed_partial", "rq:wait_ready", "rq:no_week", "nu:true", "nu:false",
        "tr:added", "tr:duplicate", "tr:error", "tr:skipped:system", "tr:skipped:no_local_project", "tr:skipped:nudge", "tr:skipped:no_todo", "tr:host",
        "tr:remote_apply", "tr:remote_fixed", "tr:remote_raise", "tr:mode_file", "tr:mode_nocwd", "tr:mode_nofile", "tr:mode_dir", "tr:mode_symlink_out",
        "tr:mode_unreadable", "tr:long_summary", "tr:crlf_file", "ds:open", "ds:closed", "ds:missing"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")
assert set(OUT) == set(OWN), sorted(set(OUT) ^ set(OWN))

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for name in OWN:
    old = os.path.join(dst, PREFIX + name + ".jsonl.gz")
    if os.path.exists(old):
        os.remove(old)
for name, rows in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw_f, \
            gzip.GzipFile(fileobj=raw_f, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in rows).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
