#!/usr/bin/env python3
"""D2 kehaneti (docs/rs-c9.md): `web_review.py` yuva tablosu (`_take_slot`, `_release_slot`, `active_slots`, `busy_keys`, `_slots_for`,
`_key_mode`, `_evren_model_slug`, adopt yuva kaydı) + `evren_scale.py` olay dizileri. Python DEĞİŞMEZ; çıktı `fixtures/slots.json`.
Saat yamalı, ağ ENGELLİ (`fetch_quota` ve `urlopen` sahte). Kullanım: `PYTHONHASHSEED=0 python3 -I parity/slots_golden.py [--check]` (TZ=UTC).
BİLİNÇLİ FARK (plan Karar 1): Rust claude yuvasını açık `claude=N` (N>0) yoksa 0 sayar; bu vektörlerde `deliberate_diff.rust` Rust beklentisidir."""
import json, os, re, site, sys
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
from claudeops import evren_scale as es  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402

SEQS = []
NOW = [0.0]
FETCH = [None]
CALLED = [0]


def fake_fetch_quota(key, *a, **k):
    CALLED[0] += 1
    return FETCH[0]


def no_net(*a, **k):
    raise AssertionError("ağ engelli")


def claude_open(spec):
    """Kehanetin KENDİ tanımı: ayarda açık `claude=N`, N>0 (son yazım)."""
    r = False
    for part in str(spec or "").strip().lower().split(","):
        k, sep, v = part.partition("=")
        if sep and k.strip() == "claude" and v.strip().isdigit():
            r = int(v.strip()) > 0
    return r


def reset():
    wr._ACTIVE.clear()
    wr._SWEEPING.clear()
    es.reset_for_tests()


def run_seq(name, ops):
    reset()
    out_ops = []
    with mock.patch.object(wr, "_evren_key", lambda: "k"), mock.patch.object(es, "fetch_quota", fake_fetch_quota), \
            mock.patch("urllib.request.urlopen", no_net), mock.patch.object(es.time, "time", lambda: NOW[0]):
        for i, o in enumerate(ops):
            o = dict(o)
            op = o["op"]
            if "now" in o:
                NOW[0] = float(o["now"])
            if op == "take":
                slots = wr.rv.parse_slots(o["spec"])
                idx, why = wr._take_slot(o["key"], o["project"], o["mode"], slots)
                o["out"] = [idx, why]
                if o["mode"] == "claude" and not claude_open(o["spec"]) and (idx != -1 or why != "claude kapalı (0 yuva)"):
                    assert i == len(ops) - 1, "bilinçli fark vektörü dizinin SONUNDA olmalı"
                    o["deliberate_diff"] = {"rust": [-1, "claude kapalı (0 yuva)"]}
            elif op == "release":
                wr._release_slot(o["key"])
            elif op == "adopt":
                with wr._SLOT_LOCK:
                    used = {i2 for m, i2 in wr._ACTIVE.values() if m == o["mode"]}
                    wr._ACTIVE[o["key"]] = (o["mode"], min(set(range(len(used) + 1)) - used))
                o["out"] = wr._ACTIVE[o["key"]][1]
            elif op == "active":
                o["out"] = wr.active_slots()
            elif op == "busy":
                with mock.patch.object(wr, "running_keys", lambda r=o["running"]: list(r)):
                    o["out"] = wr.busy_keys()
            elif op == "sweep_begin":
                wr._SWEEPING.add(o["project"])
            elif op == "sweep_end":
                wr._SWEEPING.discard(o["project"])
            elif op == "slots_for":
                FETCH[0] = o["fetch"]
                CALLED[0] = 0
                cfg = type("C", (), {"review_slots": o["spec"], "review_evren_autoscale": o["autoscale"]})()
                o["out"] = wr._slots_for(cfg)
                o["called"] = CALLED[0]
            elif op == "snapshot":
                FETCH[0] = o["fetch"]
                CALLED[0] = 0
                o["out"] = es.snapshot(lambda: "k", NOW[0])
                o["called"] = CALLED[0]
            elif op == "note_error":
                es.note_capacity_error(NOW[0])
            elif op == "note_cap":
                o["out"] = es.note_if_capacity(o["text"], NOW[0])
            elif op == "compute":
                o["out"] = list(es.compute_slots(o["snap"], o["manual"], o["running"], o.get("cfg_max", es.MAX_DEFAULT), NOW[0]))
            elif op == "view":
                o["out"] = es.view(NOW[0])
            elif op == "reset":
                es.reset_for_tests()
            else:
                raise SystemExit("bilinmeyen op " + op)
            out_ops.append(o)
    SEQS.append({"name": name, "ops": out_ops})


def take(key, project, mode, spec, **k):
    return dict(op="take", key=key, project=project, mode=mode, spec=spec, **k)


# ── doğrudan işlevler ────────────────────────────────────────────────────────
DIRECT = []
for k in ("p|evren/glm-5@high~sec", "p|evren/gemma-4-31b", "p|evren/qwen3~x@y", "evren/glm", "p|claude/fable@low", "p|", "|agy/gemini-pro",
          "p|evren/@x", "a|b|evren/m@e", "p|evren/a/b@c", "p|evren/GLM-5", "", "noalan", "p|evren/qwen~lens@eff"):
    DIRECT.append({"fn": "evren_model_slug", "in": k, "out": wr._evren_model_slug(k)})
    DIRECT.append({"fn": "key_mode", "in": k, "out": wr._key_mode(k)})
for m in ("glm-5", "GLM-4.6", "gemma-4-31b", "Gemma", "qwen3", "", "xglmx", "llama", "gemm"):
    DIRECT.append({"fn": "model_cap", "in": m, "out": es.model_cap(m)})
for t in ("model_capacity_exhausted", "HTTP 429 too", "x429y", "429", "err 429.", "a_429", "429_", "Rate Limit hit", "rate-limit", "ratelimit",
          "rate  limit", "rate\nlimit", "rate limited", "TOO MANY REQUESTS", "ok", "", "status=429;", "4290", "1429"):
    DIRECT.append({"fn": "capacity_re", "in": t, "out": bool(es.CAPACITY_RE.search(t))})

# ── yuva dizileri ────────────────────────────────────────────────────────────
S = "agy=2,evren=2,claude=1,codex=1,copilot=0"
run_seq("basic_take_release", [
    take("a|agy/m1", "a", "agy", S), take("b|agy/m1", "b", "agy", S), take("c|agy/m1", "c", "agy", S),
    dict(op="active"), dict(op="release", key="a|agy/m1"), take("c|agy/m1", "c", "agy", S), dict(op="active"),
    dict(op="busy", running=[]), dict(op="busy", running=["z|codex/x", "a|agy/m1"]),
    dict(op="release", key="nope"), dict(op="release", key="b|agy/m1"), dict(op="release", key="c|agy/m1"), dict(op="active"),
])
run_seq("same_project_two_modes", [
    take("p|agy/m", "p", "agy", S), take("p|codex/m", "p", "codex", S), take("p|agy/m", "p", "agy", S),
    take("q|codex/m", "q", "codex", S), take("r|codex/m", "r", "codex", S), dict(op="active"),
])
run_seq("same_project_single_mode", [
    take("p|agy/m", "p", "agy", ""), take("p|codex/m", "p", "codex", ""), take("q|agy/m", "q", "agy", ""), dict(op="active"),
    dict(op="release", key="p|agy/m"), take("q|agy/m", "q", "agy", "off"), take("q|agy/m", "q", "agy", "off"),
])
run_seq("single_job_mode", [
    take("p|agy/m", "p", "agy", ""), take("q|evren/m", "q", "evren", ""), take("q|evren/m", "q", "evren", "off"),
    dict(op="release", key="p|agy/m"), take("q|evren/m", "q", "evren", ""), dict(op="busy", running=["x|y"]),
])
run_seq("mode_zero", [
    take("p|copilot/m", "p", "copilot", S), take("p|agy/m", "p", "agy", "agy=0"), take("p|evren/m", "p", "evren", "evren=0,agy=1"),
    take("p|codex/m", "p", "codex", "codex=0"), take("p|anthropic/m", "p", "anthropic", "anthropic=0"), dict(op="active"),
])
run_seq("unknown_mode_default", [
    take("p|zzz/m", "p", "zzz", S), take("q|zzz/m", "q", "zzz", S), take("r|anthropic/m", "r", "anthropic", S),
    take("s|anthropic/m", "s", "anthropic", S), dict(op="active"),
])
run_seq("bad_spec_falls_back_to_single", [
    take("p|agy/m", "p", "agy", "agy=x,foo=1"), take("q|agy/m", "q", "agy", "agy=x,foo=1"), take("r|agy/m", "r", "agy", "nonsense"),
])
run_seq("slot_numbering_gaps", [
    take("a|agy/1", "a", "agy", "agy=4"), take("b|agy/1", "b", "agy", "agy=4"), take("c|agy/1", "c", "agy", "agy=4"),
    dict(op="release", key="b|agy/1"), take("d|agy/1", "d", "agy", "agy=4"), take("e|agy/1", "e", "agy", "agy=4"),
    take("f|agy/1", "f", "agy", "agy=4"), dict(op="release", key="a|agy/1"), take("g|agy/1", "g", "agy", "agy=4"), dict(op="active"),
    take("h|codex/1", "h", "codex", "agy=4,codex=2"), take("i|codex/1", "i", "codex", "agy=4,codex=2"),
])
run_seq("sweeping", [
    dict(op="sweep_begin", project="p"), take("p|agy/m", "p", "agy", S), take("q|agy/m", "q", "agy", S), take("p|agy/m", "p", "agy", ""),
    dict(op="sweep_end", project="p"), take("p|agy/m", "p", "agy", S), dict(op="sweep_end", project="zz"),
])
run_seq("evren_fair_share", [
    take("a|evren/glm-5@high", "a", "evren", "evren=6"), take("b|evren/glm-5@low~x", "b", "evren", "evren=6"),
    take("c|evren/glm-5", "c", "evren", "evren=6"), take("d|evren/gemma-4-31b", "d", "evren", "evren=6"),
    take("e|evren/gemma-4-31b~lens", "e", "evren", "evren=6"), take("f|evren/gemma-4-31b", "f", "evren", "evren=6"),
    take("g|evren/qwen3", "g", "evren", "evren=6"), take("h|evren/qwen3@x", "h", "evren", "evren=6"), take("i|evren/qwen3", "i", "evren", "evren=6"),
    take("j|evren/qwen3", "j", "evren", "evren=6"), dict(op="active"), dict(op="release", key="a|evren/glm-5@high"),
    take("c|evren/glm-5", "c", "evren", "evren=6"), dict(op="active"),
])
run_seq("evren_slots_full", [
    take("a|evren/qwen", "a", "evren", "evren=1"), take("b|evren/qwen", "b", "evren", "evren=1"), take("c|agy/m", "c", "agy", "evren=1"),
])
run_seq("adopt_forced", [
    take("a|agy/m", "a", "agy", "agy=1"), dict(op="adopt", key="b|agy/m", mode="agy"), dict(op="adopt", key="c|agy/m", mode="agy"),
    dict(op="adopt", key="b|agy/m", mode="agy"), dict(op="adopt", key="d|codex/m", mode="codex"), dict(op="adopt", key="e|codex/m", mode="codex"),
    dict(op="active"), take("f|agy/m", "f", "agy", "agy=1"), dict(op="release", key="a|agy/m"), dict(op="release", key="b|agy/m"),
    dict(op="release", key="c|agy/m"), take("f|agy/m", "f", "agy", "agy=2"), dict(op="busy", running=["f|agy/m", "zz|x"]),
])
run_seq("adopt_then_release_numbering", [
    dict(op="adopt", key="a|evren/m", mode="evren"), dict(op="adopt", key="b|evren/m", mode="evren"), dict(op="release", key="a|evren/m"),
    dict(op="adopt", key="c|evren/m", mode="evren"), dict(op="active"),
])

# claude vakaları (BİLİNÇLİ FARK ya da parite): her biri taze durumda tek işlem (bilinçli fark dizinin sonunda)
CL = [("", "tek is kipi, belirtilmemis"), ("off", ""), ("agy=5", ""), ("evren=2", ""), ("codex=1,copilot=1", ""), ("agy=2,claude=0", ""),
      ("claude=0", ""), ("claude=1", ""), ("claude=2,agy=1", ""), ("CLAUDE=3", ""), (" claude = 1 ", ""), ("claude=0,claude=2", ""),
      ("claude=2,claude=0", ""), ("claude=x", ""), ("claude=00", ""), ("claude=01", ""), ("agy=1,claude=1,codex=0", "")]
for n, (spec, _) in enumerate(CL):
    run_seq(f"claude_fresh_{n}", [take("p|claude/fable@low", "p", "claude", spec)])
run_seq("claude_in_slot_mode_two_jobs", [
    take("a|claude/f", "a", "claude", "claude=2"), take("b|claude/f", "b", "claude", "claude=2"), take("c|claude/f", "c", "claude", "claude=2"),
    dict(op="active"), dict(op="release", key="a|claude/f"), take("c|claude/f", "c", "claude", "claude=2"),
])
run_seq("claude_busy_project_and_dup", [
    take("a|agy/m", "a", "agy", "agy=2,claude=1"), take("a|claude/f", "a", "claude", "agy=2,claude=1"), take("a|agy/m", "a", "agy", "agy=2,claude=1"),
    take("b|claude/f", "b", "claude", "agy=2,claude=1"), take("c|claude/f", "c", "claude", "agy=2,claude=1"),
])
run_seq("claude_single_mode_with_active", [
    take("a|agy/m", "a", "agy", ""), take("b|claude/f", "b", "claude", "claude=1"),
])
run_seq("claude_full_slot_message_python_same", [
    take("a|claude/f", "a", "claude", "claude=1"), take("b|claude/f", "b", "claude", "claude=1"),
])

# ── evren_scale dizileri ─────────────────────────────────────────────────────
Q = dict(concurrency_limit=8, concurrent_requests=0, daily_remaining_tokens=15_000_000, daily_limit_tokens=15_000_000)
def q(**k):
    d = dict(Q); d.update(k); return d

run_seq("snapshot_cache_and_failure", [
    dict(op="snapshot", now=1000, fetch=q()), dict(op="snapshot", now=1030, fetch=q(concurrent_requests=3)),
    dict(op="snapshot", now=1059.9, fetch=q(concurrent_requests=4)), dict(op="snapshot", now=1060, fetch=q(concurrent_requests=5)),
    dict(op="snapshot", now=1125, fetch=None), dict(op="snapshot", now=1140, fetch=q()), dict(op="snapshot", now=1156, fetch=q(concurrent_requests=7)),
    dict(op="snapshot", now=1300, fetch=None), dict(op="snapshot", now=1340, fetch=None), dict(op="snapshot", now=1800, fetch=None),
    dict(op="snapshot", now=1840, fetch=None), dict(op="snapshot", now=1900, fetch=q(concurrent_requests=1)), dict(op="view", now=1930),
])
run_seq("snapshot_first_failure_throttle", [
    dict(op="snapshot", now=5, fetch=None), dict(op="snapshot", now=20, fetch=q()), dict(op="snapshot", now=36, fetch=q()),
    dict(op="snapshot", now=40, fetch=q()), dict(op="view", now=40.5),
])
run_seq("backoff_levels", [
    dict(op="compute", now=100, snap=None, manual=4, running=0), dict(op="note_error", now=100), dict(op="compute", now=101, snap=None, manual=4, running=0),
    dict(op="note_error", now=102), dict(op="compute", now=103, snap=None, manual=8, running=0), dict(op="note_error", now=104),
    dict(op="compute", now=105, snap=None, manual=8, running=0), dict(op="note_error", now=106), dict(op="compute", now=107, snap=None, manual=8, running=0),
    dict(op="view", now=107), dict(op="compute", now=106 + 600, snap=None, manual=8, running=0), dict(op="compute", now=106 + 600.5, snap=None, manual=8, running=0),
    dict(op="view", now=706.5), dict(op="note_error", now=1000), dict(op="view", now=1000), dict(op="compute", now=1001, snap=q(), manual=1, running=0),
    dict(op="compute", now=1001, snap=q(concurrent_requests=7), manual=1, running=0), dict(op="compute", now=1001, snap=q(concurrent_requests=8), manual=1, running=0),
])
run_seq("note_if_capacity_texts", [
    dict(op="note_cap", now=10, text="503 model_capacity_exhausted"), dict(op="note_cap", now=11, text="all fine"), dict(op="note_cap", now=12, text=""),
    dict(op="note_cap", now=13, text="x" * 30000 + "429"), dict(op="note_cap", now=14, text="429" + "x" * 30000), dict(op="note_cap", now=15, text="Rate limit exceeded"),
    dict(op="note_cap", now=16, text="Too Many Requests"), dict(op="view", now=17),
    dict(op="note_cap", now=1000, text="HTTP 429"), dict(op="view", now=1000),
])
for n, (snap, manual, running) in enumerate([
    (q(), 1, 0), (q(concurrent_requests=5), 1, 0), (q(concurrent_requests=5), 1, 5), (q(concurrent_requests=8), 1, 2), (q(concurrent_requests=12), 1, 0),
    (q(concurrency_limit=4), 1, 0), (q(concurrency_limit=None), 1, 0), (q(concurrency_limit=0), 1, 0), (q(concurrent_requests=None), 1, 0),
    (q(daily_remaining_tokens=299_999), 1, 0), (q(daily_remaining_tokens=300_000), 1, 0), (q(daily_remaining_tokens=1_499_999), 1, 0),
    (q(daily_remaining_tokens=1_500_000), 1, 0), (q(daily_remaining_tokens=None), 1, 0), (q(daily_remaining_tokens=0), 1, 0),
    (q(daily_remaining_tokens=1_000_000.7), 1, 0), (q(concurrency_limit=3, concurrent_requests=1, daily_remaining_tokens=1_000_000), 1, 1),
    (q(concurrency_limit=20), 1, 0), (None, 1, 0), (None, 0, 0), (None, 3, 0), ({}, 1, 0)]):
    run_seq(f"compute_{n}", [dict(op="compute", now=50, snap=snap, manual=manual, running=running)])
run_seq("compute_with_backoff_levels", [
    dict(op="note_error", now=10), dict(op="compute", now=11, snap=q(), manual=1, running=0), dict(op="note_error", now=12),
    dict(op="compute", now=13, snap=q(), manual=1, running=0), dict(op="note_error", now=14), dict(op="compute", now=15, snap=q(), manual=1, running=0),
    dict(op="compute", now=15, snap=q(concurrent_requests=8), manual=1, running=0), dict(op="compute", now=15, snap=q(daily_remaining_tokens=1_000_000), manual=1, running=0),
    dict(op="compute", now=15, snap=q(daily_remaining_tokens=100), manual=1, running=0), dict(op="compute", now=15, snap=q(), manual=1, running=0, cfg_max=3),
    dict(op="compute", now=15, snap=q(concurrency_limit=2), manual=1, running=0, cfg_max=3), dict(op="reset", now=16), dict(op="view", now=16),
])

# slots_for (ölçekleyici + yuva tablosu)
def sf(spec, autoscale, now, fetch):
    return dict(op="slots_for", spec=spec, autoscale=autoscale, now=now, fetch=fetch)

run_seq("slots_for_modes", [
    sf("", "on", 100, q()), sf("off", "on", 100, q()), sf("agy=2,evren=3", "off", 100, q()), sf("agy=2,evren=3", "", 100, q()),
    sf("agy=2,evren=3", "OFF", 100, q()), sf("agy=2,evren=0", "on", 100, q()), sf("agy=2,evren=3", "on", 100, q()),
    sf("agy=2,evren=3", "on", 120, q(concurrent_requests=6)), sf("agy=2,evren=3", "on", 170, q(concurrent_requests=6)),
    sf("agy=2,evren=3", "on", 200, None), sf("agy=2,evren=3", "on", 230, q(daily_remaining_tokens=1_000_000)),
    sf("agy=2,evren=3", "on", 300, q(daily_remaining_tokens=10)), sf("agy=2", "on", 400, q(concurrent_requests=1)),
    sf("codex=1", " On ", 500, q(concurrent_requests=2)), sf("claude=1,evren=1", "on", 600, None),
])
run_seq("slots_for_running_evren_counts", [
    sf("evren=4", "on", 10, q(concurrent_requests=3)),
    take("a|evren/qwen", "a", "evren", "evren=4"), take("b|evren/qwen", "b", "evren", "evren=4"),
    sf("evren=4", "on", 100, q(concurrent_requests=3)), sf("evren=4", "on", 170, q(concurrent_requests=3)),
    take("c|agy/m", "c", "agy", "evren=4"), sf("evren=4", "on", 240, q(concurrent_requests=2)),
    dict(op="release", key="a|evren/qwen"), sf("evren=4", "on", 320, q(concurrent_requests=2)),
])
run_seq("slots_for_backoff_and_manual", [
    dict(op="note_error", now=10), sf("evren=4", "on", 11, None), sf("evren=4", "on", 12, None), dict(op="note_error", now=13), sf("evren=4", "on", 14, q()),
    sf("evren=4", "on", 700, None), sf("evren=1", "on", 800, None), sf("evren=1,agy=0", "on", 900, q(concurrent_requests=8)),
])

# sıralama: sabit (ekleme sırası)
V = DIRECT
nops = len(DIRECT) + sum(len(s["ops"]) for s in SEQS)
out = {"direct": DIRECT, "seqs": SEQS}
path = os.path.join(env.CRATE, "fixtures", "slots.json")
text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        print("fixtures/slots.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
print(nops, "vektör", sum(1 for s in SEQS for o in s["ops"] if "deliberate_diff" in o), "bilinçli fark")
