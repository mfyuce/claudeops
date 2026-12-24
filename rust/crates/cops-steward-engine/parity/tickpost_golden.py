#!/usr/bin/env python3
"""C8d dilim 15: `fixtures/tickpost_golden.json` = Python `_tick_once_inner` planlama-SONRASI adımlarının (`_maintain_owned`, `_sync_tbd_questions`,
`_check_outcomes`, bu sırayla) GERÇEK dosya sonucu: state/questions/log + bildirimler. Girdi: SessionView listesi, projelerin TOBEDECIDED.md
metinleri (gerçek dosya), `outcome_pending`. Rust `tests/tickprep_parity.rs` `run_pre_steps` ile aynı adımları koşar; her adımdan sonra üç
dosya BİREBİR eşit olmalı. Kullanım: `python3 -I parity/tickprep_golden.py`."""
import dataclasses, json, os, shutil, site, sys, tempfile, types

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
from claudeops import tbd_questions as tq  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/tickpost_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="tickpost-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out



def sv(name, running=True, **kw):
    return sw.SessionView(name=name, running=running, **kw)


SEED = snap()
SEED_N = N[0]
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}
cases = []
A = lambda kind, name="p1", reason="r", **payload: sw.Action(kind, name, reason, payload)


def case(name, now, actions, results, dry=(), logs=(), patch=None, views=(), mode="act", prime=None):
    NOW[0] = now
    del NOTES[:]
    if prime:
        st = sw.load_state(None)
        st.update(prime)
        sw.save_state(st, None)
    before = sw.load_state(None)
    after = dict(before)
    after.update(patch or {})
    jr = ws._journal_entries(list(actions), now)
    if jr:
        after["act_journal"] = list(after.get("act_journal") or []) + jr
    # Python planlama-sonrasi dongu (`_tick_once_inner`): kayit, günlükler, dry, eylem+sonuc, dogrulama kuyrugu, tick olayi
    sw.save_state(after, None)
    for ev, f in logs:
        sw.log_event(ev, paths=None, **f)
    ctx = ws._ctx()
    world = ws._world("default", sw.Config(mode=mode, **cfgd), None, ws._ownership_index())
    for a in dry:
        ws._remember_dry(a, ctx)
    verify = []
    for a, res in zip(actions, results):
        if a.kind in ws._JOURNAL_KINDS:
            # `store_failed` = Python'da `_apply`ın attığı `LockTimeout` (Rust `apply::STORE_FAILED`)
            ws._journal_settle(None, a, ws._journal_id(a), sw.LockTimeout("x") if res.get("code") == "store_failed" else None)
        if isinstance(res, dict) and res.get("code") == "destructive_budget":
            ws._defer_destructive(a, None, world, before)
        if a.kind == "tour" and isinstance(res, dict) and not res.get("ok"):
            ws._undo_failed_tour(a, before, None)
        if isinstance(res, dict) and res.get("code") == "waiting_for":
            ws._requeue_waiting(a, before, world, None)
        ws._remember(a, res, ctx)
        if a.kind in sw.VERIFY_KINDS and isinstance(res, dict) and res.get("ok") and res.get("started") is not False:
            verify.append(sw.outcome_baseline(a.kind, a.name, list(views), now))
    if verify:
        ws._register_outcomes(verify, None)
    sw.log_event("tick", paths=None, trigger="engine", mode=mode, n=len(actions), dry=len(dry), error="")
    cases.append({"name": name, "now": now, "mode": mode, "state_after": after, "logs": [[e, f] for e, f in logs],
                  "actions": [dataclasses.asdict(a) for a in actions], "results": list(results),
                  "dry": [dataclasses.asdict(a) for a in dry], "views": [dataclasses.asdict(v) for v in views],
                  "pre_state": snap()["state.json"] if prime else None, "files": snap(),
                  "recent": json.loads(json.dumps(ctx.recent))})


T = 1700000000.0
V = [sv("p1", started_at=T - 500, last_activity=T - 400, blueprint="p1"), sv("p2", started_at=T - 900)]
case("journal_and_ok_action", T,
     [A("ask_user", "p1", "q", project="p1", text="soru?"), A("idea", "p1", "i", text="fikir"), A("set_phase", "p1", "ph", phase="paused")],
     [{"ok": True}, {"ok": True, "skipped": "duplicate"}, {"ok": True}], patch={"foo": 1}, views=V)
case("start_ok_verified_and_failures", T + 60,
     [A("start", "p1", "baslat"), A("directive", "p2", "yonerge", text="x"), A("nudge", "p1", "durt", text="y"),
      A("start", "p2", "var olan"), A("deliver_answer", "p1", "ans", question_id="q1")],
     [{"ok": True, "name": "p1"}, {"ok": False, "error": "no tmux"}, {"ok": True, "host": "ulak_31"}, {"ok": True, "started": False},
      {"ok": False, "detail": "ambiguous"}], logs=[("start_blocked", {"project": "p1", "why": "x"})], views=V)
case("fail_repeat_suppressed", T + 120, [A("directive", "p2", "yonerge", text="x"), A("deliver_answer", "p1", "ans")],
     [{"ok": False, "error": "no tmux"}, {"ok": False, "detail": "ambiguous"}], views=V)
case("fail_repeat_after_30min", T + 120 + 1900, [A("directive", "p2", "yonerge", text="x")], [{"ok": False, "error": "no tmux"}], views=V)
case("success_clears_fail_key", T + 4000, [A("directive", "p2", "yonerge", text="x"), A("directive", "p2", "yonerge", text="x")],
     [{"ok": True}, {"ok": False, "error": "no tmux"}], views=V)
case("dry_kinds", T + 4100, [],
     [], dry=[A("tour", "p1", "t", items=[1, 2, 3]), A("deliver_job", "p1", "j", service="varaka", job_id=7, stage="done"),
              A("deliver_findings", "p1", "f", rows=[1, 2], project="p1"), A("deliver_lesson", "p1", "l", hashes=["a"], project="p1"),
              A("directive", "p2", "d", text="uzun " * 80, question_id="qq")], views=V)
case("journal_left_when_state_has_prior", T + 4200, [A("idea", "p2", "i2", text="baska")], [{"ok": True}],
     prime={"act_journal": [{"id": "zzz", "kind": "idea", "name": "p9", "reason": "", "payload": {}, "at": 1.0}]}, views=V)
case("defer_destructive_and_waiting", T + 5000,
     [A("respawn", "p1", "devir", ), A("stop", "p120261214", "STEWARD-DONE: bitti"), A("stop", "p2", "bosta"), A("start", "p2", "x"),
      A("respawn", "p2", "devir2"), A("stop", "p120261215", "bosta2")],
     [{"ok": False, "code": "destructive_budget", "error": "bütçe"}, {"ok": False, "code": "destructive_budget"},
      {"ok": False, "code": "destructive_budget"}, {"ok": False, "code": "waiting_for"},
      {"ok": False, "code": "waiting_for"}, {"ok": False, "code": "waiting_for"}], views=V,
     prime={"ho_pending": {"p2": 1.0, "p1": 5.0}, "ho_close": {"p2": "x"}, "ho_pause": {"p2": "y"}})
# P2-03: devri bitmiş kapanış bütçeye takıldı; faz izine (`done_pending`) değil devir izine döner
case("defer_finished_handover_close", T + 5100,
     [A("stop", "p1", "STEWARD-DONE: devir bitti → kapat"), A("stop", "p2", "keepwarm zinciri: devir bitti → kapat + paused")],
     [{"ok": False, "code": "destructive_budget"}, {"ok": False, "code": "destructive_budget"}], views=V,
     prime={"ho_pending": {"p1": 1.0, "p2": 2.0}, "ho_close": {"p1": "p1", "p2": "p2"}, "ho_pause": {"p2": "iş yok"}, "done_pending": {}},
     patch={"ho_pending": {}, "ho_close": {}, "ho_pause": {}})
# P2-09: geçici depo hatası girdiyi tutar (sayaç), beşincide bırakır
FAILED = {"ok": False, "code": "store_failed", "error": "LockTimeout('x')"}
case("journal_kept_on_store_failure", T + 5200, [A("ask_user", "p1", "q", project="p1", text="kilitli?"), A("idea", "p1", "i", text="olur")],
     [FAILED, {"ok": True}], prime={"act_journal": []}, views=V)
LAST = A("ask_user", "p1", "q", project="p1", text="son deneme?")
case("journal_dropped_after_max_tries", T + 5300, [A("ask_user", "p2", "q", text="x?")], [{"ok": True}],
     prime={"act_journal": []}, views=V)
_je = ws._journal_entries
ws._journal_entries = lambda acts, now: [dict(e, tries=4) for e in _je(acts, now)]
case("journal_dropped_after_max_tries_2", T + 5400, [LAST], [FAILED], prime={"act_journal": []}, views=V)
ws._journal_entries = _je
# P2-10: beyne gitmeyen turun sayaçları geri alınır
ITEMS = [{"kind": "blocked", "id": "q1", "name": "-"}, {"kind": "blocked", "id": "q2", "name": "-"}, {"kind": "ask", "id": "q3", "name": "p1"},
         {"kind": "ask", "id": "q4", "name": "p1"}, {"kind": "review", "name": "p1"}, {"kind": "review", "name": "p2"}, {"kind": "idle", "name": "p2"}]
case("failed_tour_gives_counters_back", T + 5500, [A("tour", "degnekci", "7 madde", items=ITEMS)], [{"ok": False, "error": "send failed"}], views=V,
     prime={"blocked_tours": {"q1": 1, "q9": 1}, "ask_seen": {"q3": {"n": 2, "at": 5.0}}, "reviewed_at": {"p1": 7.0}},
     patch={"blocked_tours": {"q1": 2, "q2": 1, "q9": 1}, "ask_seen": {"q3": {"n": 3, "at": 9.0}, "q4": {"n": 1, "at": 9.0}}, "reviewed_at": {"p1": 9.0, "p2": 9.0}})
case("failed_tour_empty_counters", T + 5600, [A("tour", "degnekci", "1 madde", items=[ITEMS[2], ITEMS[4]])], [{"ok": False, "code": "waiting_for"}], views=V,
     prime={"blocked_tours": {}, "ask_seen": {}, "reviewed_at": {}}, patch={"ask_seen": {"q3": {"n": 1, "at": 9.0}}, "reviewed_at": {"p1": 9.0}})
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cfg": cfgd, "seed": SEED, "seed_n": SEED_N, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
