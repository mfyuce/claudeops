#!/usr/bin/env python3
"""C8d dilim 51: `fixtures/remote_facts_golden.json` = Python'un GERÇEK uzak `session_facts` işlevleri (`src/remote_facts.rs` eşleri):
  * `seq`   : `_probe_facts` / `host_capabilities` / `_remote_born` dizileri (yetenek önbelleği `_CAPS` dizi boyunca taşınır);
  * `apply` : `_apply_facts(v, f, now, row_history)` (tam `SessionView` önce/sonra);
  * `wait`  : `_remote_waiting(row, facts)`;
  * `last`  : `_remote_last_assistant(targets, budget, failed)` (gerçek iş parçacıkları; bir "yavaş" durum gerçek saat);
  * `views` : `_remote_views(world, now, rt)` (gerçek dünya + gerçek `_RemoteTick`; yalnız uzak `_remote.get` sahte).
Ağ YOK (`ws._remote` sahte), saat sabit (`ws.time.time`), `PYTHONHASHSEED=0`.
Oracle: `ORACLE_PY` ile gösterilen `py/` (main'in `py/`sini çıkarmak için:
  mkdir -p $SCR/oracle && git archive main py | tar -x -C $SCR/oracle   ->   ORACLE_PY=$SCR/oracle/py).
Kullanım: `ORACLE_PY=... PYTHONHASHSEED=0 python3 parity/remote_facts_golden.py` (`-I` değil: kullanıcı site-packages'ı gerekir)."""
import dataclasses, json, os, shutil, sys, tempfile, threading, time as _time, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
if os.environ.get("ORACLE_PY"):
    env.PY = os.path.abspath(os.environ["ORACLE_PY"])
env.isolate()
from claudeops import steward as sw  # noqa: E402
from claudeops import hosts as hosts_mod  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/remote_facts_golden.json")
NOW = [1700000000.0]


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]


ws.time = Clock()
sw.time = ws.time
KNOWN = {"node_a", "node_b"}
hosts_mod.get_host = lambda h: {"name": h} if h in KNOWN else None
ws.hosts_mod.get_host = hosts_mod.get_host

# ── sahte uzak host ─────────────────────────────────────────────────────────────────────────────────────────────────────────
SCRIPT = {}       # anahtar -> {"r": gövde, "s": durum, "sleep": sn, "raise": bool}
GETS = []


def key_of(host, path, params):
    k = params.get("name") if path == "/api/term/chat" else params.get("names")
    return f"{host}|{path}|{k}"


def fget(path, host, params, timeout=None):
    GETS.append([host, path, dict(params), timeout])
    ent = SCRIPT.get(key_of(host, path, params)) or SCRIPT.get(f"{host}|{path}") or {"r": {}, "s": 0}
    if ent.get("sleep"):
        _time.sleep(ent["sleep"])
    if ent.get("raise"):
        raise ConnectionError("boom")
    return ent["r"], ent["s"]


ws._remote = types.SimpleNamespace(get=fget, post=lambda *a, **k: ({}, 0), status=lambda h: None)


def reset(script=None):
    ws._CAPS.clear()
    SCRIPT.clear()
    SCRIPT.update(script or {})
    del GETS[:]


def jsorted(items):
    return sorted(items, key=lambda x: json.dumps(x, sort_keys=True))


def facts_ok(sessions, api=2, caps=("session_facts",)):
    return {"r": {"ok": True, "api": api, "capabilities": list(caps), "sessions": sessions}, "s": 200}


def caps_json(c):
    return None if c is None else {"api": c["api"], "capabilities": list(c["capabilities"])}


# ── (1) seq: probe / host_capabilities / born ──────────────────────────────────────────────────────────────────────────────
SEQ = []


def seq_case(name, script, ops):
    reset(script)
    res = []
    for op in ops:
        NOW[0] = op["now"]
        del GETS[:]
        failed = set() if op.get("failed") else None
        if op["op"] == "probe":
            caps, facts = ws._probe_facts(op["host"], op["names"], op.get("budget", 5.0), op["now"], failed=failed)
            out = {"caps": caps_json(caps), "facts": facts}
        elif op["op"] == "caps":
            out = {"caps": caps_json(ws.host_capabilities(op["host"], op["now"], op.get("budget", 5.0)))}
        else:
            rt = ws._RemoteTick(now=op["now"])
            if op.get("blocked"):
                rt.failed.add(op["host"])
            out = {"born": ws._remote_born(op["host"], op["name"], rt if op.get("rt", True) else None)}
        out["failed"] = None if failed is None else sorted(failed)
        out["gets"] = [list(g) for g in GETS]
        res.append(out)
    SEQ.append({"name": name, "script": json.loads(json.dumps(SCRIPT)), "ops": ops, "res": res})


T = 1700000000.0
H = "node_b"
FP = f"{H}|/api/session/facts"
F1 = {"a": {"started_age_s": 100, "running": True}, "b": {"context_tokens": 5}}
P = lambda names=("a", "b"), now=T, **kw: dict({"op": "probe", "host": H, "names": list(names), "now": now}, **kw)
seq_case("ok_api2", {FP: facts_ok(F1, caps=("session_facts", "x", 5, None))}, [P(failed=True)])
seq_case("ok_sessions_not_dict", {FP: {"r": {"ok": True, "api": 1, "capabilities": ["session_facts"], "sessions": [1]}, "s": 200}}, [P(failed=True)])
seq_case("ok_sessions_missing", {FP: {"r": {"ok": True, "api": 1, "capabilities": ["session_facts"]}, "s": 200}}, [P(failed=True)])
seq_case("ok_false_200", {FP: {"r": {"ok": False, "api": 2, "capabilities": ["session_facts"]}, "s": 200}}, [P(failed=True)])
seq_case("ok_missing_but_api", {FP: {"r": {"api": 2, "capabilities": ["session_facts"], "sessions": {"a": {}}}, "s": 200}}, [P(failed=True)])
seq_case("ok_null_but_api", {FP: {"r": {"ok": None, "api": 2, "capabilities": ["session_facts"], "sessions": {"a": {}}}, "s": 200}}, [P(failed=True)])
seq_case("api_bool", {FP: {"r": {"ok": True, "api": True, "capabilities": ["session_facts"]}, "s": 200}}, [P(failed=True)])
seq_case("api_float", {FP: {"r": {"ok": True, "api": 2.0, "capabilities": ["session_facts"]}, "s": 200}}, [P(failed=True)])
seq_case("api_str", {FP: {"r": {"ok": True, "api": "2", "capabilities": ["session_facts"]}, "s": 200}}, [P(failed=True)])
seq_case("api_missing", {FP: {"r": {"ok": True, "capabilities": ["session_facts"]}, "s": 200}}, [P(failed=True)])
seq_case("api_zero_ok", {FP: {"r": {"ok": True, "api": 0, "capabilities": []}, "s": 200}}, [P(failed=True), P(now=T + 700, failed=True)])
seq_case("api_negative", {FP: {"r": {"ok": True, "api": -1, "capabilities": ["session_facts"]}, "s": 200}}, [P(failed=True), P(now=T + 1)])
seq_case("caps_string", {FP: {"r": {"ok": True, "api": 3, "capabilities": "session_facts"}, "s": 200}}, [P(failed=True)])
seq_case("caps_missing", {FP: {"r": {"ok": True, "api": 3}, "s": 200}}, [P(failed=True)])
seq_case("caps_mixed", {FP: {"r": {"ok": True, "api": 3, "capabilities": ["a", 1, None, ["b"], "session_facts"]}, "s": 200}}, [P()])
seq_case("body_not_dict", {FP: {"r": [1, 2], "s": 200}}, [P(failed=True)])
seq_case("body_null_200", {FP: {"r": None, "s": 200}}, [P(failed=True)])
seq_case("404_then_cached_no_request", {FP: {"r": {}, "s": 404}}, [P(failed=True), P(now=T + 1, failed=True), P(now=T + 599, failed=True),
                                                                   P(now=T + 600, failed=True), P(now=T + 601)])
seq_case("502", {FP: {"r": {}, "s": 502}}, [P(failed=True)])
seq_case("503_body_ok", {FP: {"r": {"ok": True, "api": 2, "capabilities": ["session_facts"]}, "s": 503}}, [P(failed=True)])
seq_case("status0_unreachable", {FP: {"r": {"ok": False, "error": "node_b unreachable: boom"}, "s": 0}}, [P(failed=True)])
seq_case("200_unreachable_text", {FP: {"r": {"ok": False, "error": "node_b unreachable: boom"}, "s": 200}}, [P(failed=True)])
seq_case("other_host_unreachable_text", {FP: {"r": {"ok": False, "error": "node_a unreachable: boom"}, "s": 200}}, [P(failed=True)])
seq_case("500", {FP: {"r": {"ok": False, "error": "x"}, "s": 500}}, [P(failed=True)])
seq_case("raises", {FP: {"raise": True, "r": {}, "s": 0}}, [P(failed=True)])
seq_case("raises_after_cached_api2", {FP: facts_ok({}, api=4)}, [P(failed=True)])
seq_case("error_keeps_cached", {FP: facts_ok(F1, api=4)}, [P(failed=True)])


def mixed_case(name, steps):
    """her adım kendi senaryosu ile (aynı önbellek)."""
    reset()
    res = []
    for st in steps:
        SCRIPT.clear()
        SCRIPT.update(st["script"])
        NOW[0] = st["op"]["now"]
        del GETS[:]
        op = st["op"]
        failed = set() if op.get("failed") else None
        if op["op"] == "probe":
            caps, facts = ws._probe_facts(op["host"], op["names"], op.get("budget", 5.0), op["now"], failed=failed)
            out = {"caps": caps_json(caps), "facts": facts}
        else:
            out = {"caps": caps_json(ws.host_capabilities(op["host"], op["now"], op.get("budget", 5.0)))}
        out["failed"] = None if failed is None else sorted(failed)
        out["gets"] = [list(g) for g in GETS]
        res.append(out)
    SEQ.append({"name": name, "steps": [{"script": st["script"], "op": st["op"]} for st in steps], "res": res})


mixed_case("api2_then_502_keeps_cache", [
    {"script": {FP: facts_ok(F1, api=4)}, "op": P(failed=True)},
    {"script": {FP: {"r": {}, "s": 502}}, "op": P(now=T + 5, failed=True)},
    {"script": {FP: {"r": {}, "s": 404}}, "op": P(now=T + 6, failed=True)},
    {"script": {FP: {"r": {}, "s": 502}}, "op": P(now=T + 7, failed=True)},
])
mixed_case("404_then_ok_after_expiry", [
    {"script": {FP: {"r": {}, "s": 404}}, "op": P(failed=True)},
    {"script": {FP: facts_ok(F1)}, "op": P(now=T + 100, failed=True)},
    {"script": {FP: facts_ok(F1)}, "op": P(now=T + 700, failed=True)},
    {"script": {FP: facts_ok(F1, api=0, caps=())}, "op": P(now=T + 701, failed=True)},
    {"script": {FP: facts_ok(F1)}, "op": P(now=T + 702, failed=True)},
])
mixed_case("caps_cached_and_probe", [
    {"script": {FP: facts_ok({}, api=5, caps=("session_facts",))}, "op": {"op": "caps", "host": H, "now": T}},
    {"script": {FP: {"r": {}, "s": 500}}, "op": {"op": "caps", "host": H, "now": T + 1}},
    {"script": {FP: {"r": {}, "s": 404}}, "op": {"op": "caps", "host": "node_a", "now": T + 2}},
    {"script": {FP: {"r": {}, "s": 500}}, "op": {"op": "caps", "host": "node_a", "now": T + 3}},
    {"script": {FP: {"r": {}, "s": 500}}, "op": {"op": "caps", "host": "node_a", "now": T + 700}},
    {"script": {FP: {"r": {}, "s": 502}}, "op": {"op": "caps", "host": "x", "now": T}},
])
B = lambda name="a", now=T, **kw: dict({"op": "born", "host": H, "name": name, "now": now}, **kw)
BF = lambda sess, **kw: {FP: facts_ok(sess), **kw}
seq_case("born_ok", BF({"a": {"started_age_s": 100}}), [B()])
seq_case("born_rounding_half_even", BF({"a": {"started_age_s": 0.0}}), [B(now=1700000000.125), B(now=1700000000.375), B(now=1700000000.625),
                                                                          B(now=1700000000.875), B(now=1700000000.135), B(now=1700000000.145)])
seq_case("born_float_age", BF({"a": {"started_age_s": 12.345}}), [B(), B(now=T + 0.005)])
seq_case("born_zero_age", BF({"a": {"started_age_s": 0}}), [B()])
seq_case("born_negative", BF({"a": {"started_age_s": -1}}), [B()])
seq_case("born_bool", BF({"a": {"started_age_s": True}}), [B()])
seq_case("born_str", BF({"a": {"started_age_s": "5"}}), [B()])
seq_case("born_null", BF({"a": {"started_age_s": None}}), [B()])
seq_case("born_missing_field", BF({"a": {}}), [B()])
seq_case("born_name_missing", BF({"b": {"started_age_s": 5}}), [B()])
seq_case("born_name_not_dict", BF({"a": 5}), [B()])
seq_case("born_404", {FP: {"r": {}, "s": 404}}, [B(), B(now=T + 1)])
seq_case("born_502", {FP: {"r": {}, "s": 502}}, [B()])
seq_case("born_raises", {FP: {"raise": True, "r": {}, "s": 0}}, [B()])
seq_case("born_blocked", BF({"a": {"started_age_s": 100}}), [B(blocked=True), B()])
seq_case("born_no_rt", BF({"a": {"started_age_s": 100}}), [B(rt=False)])
seq_case("born_unsupported_cap_still_reads", {FP: facts_ok({"a": {"started_age_s": 100}}, caps=())}, [B()])
seq_case("born_big_age", BF({"a": {"started_age_s": 1e9}}), [B()])
seq_case("born_big_int_age", BF({"a": {"started_age_s": 2000000000}}), [B()])
seq_case("born_names_arg", BF({"a b": {"started_age_s": 7}}), [B(name="a b")])

# ── (2) apply ──────────────────────────────────────────────────────────────────────────────────────────────────────────────
APPLY = []


def view(**kw):
    return sw.SessionView(**dict({"name": "a", "running": True, "host": "node_b", "subagent_unknown": True}, **kw))


def apply_case(name, f, now=T, hist=None, **vkw):
    v = view(**vkw)
    before = dataclasses.asdict(v)
    ws._apply_facts(v, f, now, hist)
    APPLY.append({"name": name, "before": before, "f": f, "now": now, "hist": hist, "after": dataclasses.asdict(v)})


apply_case("empty", {})
apply_case("started_age", {"started_age_s": 100})
apply_case("started_age_float", {"started_age_s": 100.5})
apply_case("started_age_zero", {"started_age_s": 0})
apply_case("started_age_neg", {"started_age_s": -1}, started_at=5.0)
apply_case("started_age_bool", {"started_age_s": True}, started_at=5.0)
apply_case("started_age_str", {"started_age_s": "5"}, started_at=5.0)
apply_case("started_age_null", {"started_age_s": None}, started_at=5.0)
apply_case("subagent_true", {"subagent_active": True})
apply_case("subagent_truthy_not_true", {"subagent_active": 1}, subagent_active=True)
apply_case("subagent_false", {"subagent_active": False}, subagent_active=True)
apply_case("subagent_str", {"subagent_active": "true"}, subagent_active=True)
apply_case("question_open_true", {"question_open": True})
apply_case("question_open_one", {"question_open": 1}, question_open=True)
apply_case("owner_input_age", {"owner_input_age_s": 30})
apply_case("owner_input_age_neg", {"owner_input_age_s": -3}, owner_input_at=9.0)
apply_case("owner_input_age_bool", {"owner_input_age_s": True}, owner_input_at=9.0)
apply_case("owner_input_age_zero", {"owner_input_age_s": 0})
apply_case("waiting_str", {"waiting_for": "permission", "waiting_age_s": 12})
apply_case("waiting_str_no_age", {"waiting_for": "permission"}, waiting_since=77.0)
apply_case("waiting_str_neg_age", {"waiting_for": "permission", "waiting_age_s": -1}, waiting_since=77.0)
apply_case("waiting_str_bool_age", {"waiting_for": "permission", "waiting_age_s": True}, waiting_since=77.0)
apply_case("waiting_empty_with_age", {"waiting_for": "", "waiting_age_s": 12}, waiting_for="old", waiting_since=77.0)
apply_case("waiting_empty", {"waiting_for": ""}, waiting_for="old", waiting_since=77.0)
apply_case("waiting_not_str_keeps_row", {"waiting_for": 5, "waiting_age_s": 12}, waiting_for="row", waiting_since=77.0)
apply_case("waiting_null_keeps_row", {"waiting_for": None}, waiting_for="row", waiting_since=77.0)
apply_case("waiting_absent_keeps_row", {"waiting_age_s": 12}, waiting_for="row", waiting_since=77.0)
apply_case("ctx_tokens", {"context_tokens": 5000})
apply_case("ctx_tokens_row_hist", {"context_tokens": 5000}, hist=42)
apply_case("ctx_tokens_view_hist_kept", {"context_tokens": 5000}, hist=42, history_size=7)
apply_case("ctx_tokens_float", {"context_tokens": 12.9}, hist=3)
apply_case("ctx_tokens_half", {"context_tokens": 0.5}, hist=3)
apply_case("ctx_tokens_zero", {"context_tokens": 0}, hist=3, context_tokens=9)
apply_case("ctx_tokens_neg", {"context_tokens": -5}, hist=3, context_tokens=9)
apply_case("ctx_tokens_bool", {"context_tokens": True}, hist=3, context_tokens=9)
apply_case("ctx_tokens_str", {"context_tokens": "5"}, hist=3, context_tokens=9)
apply_case("ctx_tokens_null", {"context_tokens": None}, hist=3, context_tokens=9)
apply_case("ctx_tokens_row_hist_none", {"context_tokens": 5}, hist=None)
apply_case("last_assistant", {"last_assistant": "bitti STEWARD-DONE"}, last_assistant="old")
apply_case("last_assistant_empty_clears", {"last_assistant": ""}, last_assistant="old")
apply_case("last_assistant_missing_clears", {}, last_assistant="old")
apply_case("last_assistant_null_clears", {"last_assistant": None}, last_assistant="old")
apply_case("last_assistant_number", {"last_assistant": 5})
apply_case("last_assistant_zero", {"last_assistant": 0}, last_assistant="old")
apply_case("last_assistant_list", {"last_assistant": [1, "a"]})
apply_case("last_assistant_dict", {"last_assistant": {"a": 1}})
apply_case("last_assistant_true", {"last_assistant": True})
apply_case("last_assistant_float", {"last_assistant": 1.5})
apply_case("unknown_cleared", {}, subagent_unknown=True, subagent_active=True)
apply_case("everything", {"started_age_s": 10, "subagent_active": True, "question_open": True, "owner_input_age_s": 4, "waiting_for": "plan",
                         "waiting_age_s": 2, "context_tokens": 777, "last_assistant": "x", "running": True}, hist=11)
apply_case("unicode", {"last_assistant": "Şğüİ çözüm ☃ \U0001f600", "waiting_for": "izin"})
apply_case("now_zero", {"started_age_s": 5}, now=0.0)
apply_case("running_false_in_f_is_ignored_here", {"running": False, "started_age_s": 5})

# ── (3) waiting ────────────────────────────────────────────────────────────────────────────────────────────────────────────
WAIT = []


def wait_case(row, facts):
    WAIT.append({"row": row, "facts": facts, "out": ws._remote_waiting(row, facts)})


for facts in (None, {}, {"waiting_for": "x"}, {"waiting_for": ""}, {"waiting_for": 5}, {"waiting_for": None}, {"waiting_for": ["a"]}, [1], "s", 5,
              {"other": 1}):
    for row in ({}, {"waiting_for": "row"}, {"waiting_for": ""}, {"waiting_for": 0}, {"waiting_for": 7}, {"waiting_for": None}, {"waiting_for": ["a"]},
                {"waiting_for": {"k": 1}}, {"waiting_for": True}):
        wait_case(row, facts)

# ── (4) last_assistant ─────────────────────────────────────────────────────────────────────────────────────────────────────
LAST = []
CHAT = lambda host, name: f"{host}|/api/term/chat|{name}"


def chat_ok(text="son", **kw):
    return {"r": dict({"ok": True, "supported": True, "assistant": text}, **kw), "s": 200}


def last_case(name, script, targets, budget=10.0, slow=False, failed_in=()):
    reset(script)
    failed = set(failed_in)
    ok = set()
    out = ws._remote_last_assistant([tuple(t) for t in targets], budget, failed, ok)
    _time.sleep(0.05)
    LAST.append({"name": name, "script": json.loads(json.dumps(SCRIPT)), "targets": targets, "budget": budget, "slow": slow, "failed_in": list(failed_in),
                 "out": [[h, n, t] for (h, n), t in sorted(out.items())], "failed": sorted(failed), "ok": sorted(ok), "gets": jsorted([list(g) for g in GETS])})


last_case("empty", {}, [])
last_case("one_ok", {CHAT(H, "a"): chat_ok("merhaba")}, [(H, "a")])
last_case("not_supported", {CHAT(H, "a"): {"r": {"ok": True, "supported": False, "assistant": "x"}, "s": 200}}, [(H, "a")])
last_case("not_ok", {CHAT(H, "a"): {"r": {"ok": False, "supported": True, "assistant": "x"}, "s": 200}}, [(H, "a")])
last_case("ok_truthy_ints", {CHAT(H, "a"): {"r": {"ok": 1, "supported": "yes", "assistant": "x"}, "s": 200}}, [(H, "a")])
last_case("assistant_missing", {CHAT(H, "a"): {"r": {"ok": True, "supported": True}, "s": 200}}, [(H, "a")])
last_case("assistant_null", {CHAT(H, "a"): {"r": {"ok": True, "supported": True, "assistant": None}, "s": 200}}, [(H, "a")])
last_case("assistant_number", {CHAT(H, "a"): {"r": {"ok": True, "supported": True, "assistant": 12}, "s": 200}}, [(H, "a")])
last_case("assistant_list", {CHAT(H, "a"): {"r": {"ok": True, "supported": True, "assistant": ["x"]}, "s": 200}}, [(H, "a")])
last_case("body_not_dict", {CHAT(H, "a"): {"r": "junk", "s": 200}}, [(H, "a")])
last_case("transport_502_clean_body", {CHAT(H, "a"): {"r": {"ok": True, "supported": True, "assistant": "t"}, "s": 502}}, [(H, "a")])
last_case("transport_unreachable", {CHAT(H, "a"): {"r": {"ok": False, "error": "node_b unreachable: x"}, "s": 0}}, [(H, "a")])
last_case("raises", {CHAT(H, "a"): {"raise": True, "r": {}, "s": 0}}, [(H, "a")])
last_case("404", {CHAT(H, "a"): {"r": {}, "s": 404}}, [(H, "a")])
last_case("one_bad_one_good_same_host_not_blamed", {CHAT(H, "a"): {"r": {}, "s": 502}, CHAT(H, "b"): chat_ok("b")}, [(H, "a"), (H, "b")])
last_case("all_bad_blamed", {CHAT(H, "a"): {"r": {}, "s": 502}, CHAT(H, "b"): {"raise": True, "r": {}, "s": 0}}, [(H, "a"), (H, "b")])
last_case("two_hosts_one_bad", {CHAT(H, "a"): {"r": {}, "s": 503}, CHAT("node_a", "c"): chat_ok("c")}, [(H, "a"), ("node_a", "c")])
last_case("failed_in_kept", {CHAT(H, "a"): chat_ok("a")}, [(H, "a")], failed_in=["node_a"])
last_case("duplicate_targets", {CHAT(H, "a"): chat_ok("a")}, [(H, "a"), (H, "a")])
last_case("custom_budget", {CHAT(H, "a"): chat_ok("a")}, [(H, "a")], budget=3.5)
last_case("unicode", {CHAT(H, "ş"): chat_ok("Şğü ☃")}, [(H, "ş")])
last_case("slow_one_alone_blamed", {CHAT(H, "a"): dict(chat_ok("a"), sleep=0.8)}, [(H, "a")], budget=0.3, slow=True)
last_case("slow_one_with_fast_same_host_not_blamed", {CHAT(H, "a"): dict(chat_ok("a"), sleep=0.8), CHAT(H, "b"): chat_ok("b")},
          [(H, "a"), (H, "b")], budget=0.3, slow=True)
last_case("slow_other_host_blamed", {CHAT(H, "a"): dict(chat_ok("a"), sleep=0.8), CHAT("node_a", "c"): chat_ok("c")},
          [(H, "a"), ("node_a", "c")], budget=0.3, slow=True)

# ── (5) views ──────────────────────────────────────────────────────────────────────────────────────────────────────────────
VIEWS = []
ROOT = tempfile.mkdtemp(prefix="remfacts-")
sw.upsert_project("lp", phase="planned")
sw.upsert_project("rp", phase="planned", host="node_b")
sw.upsert_project("rq", phase="planned", host="node_a")
sw.upsert_project("rz", phase="planned", host="node_b")
CFG = sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci")
SEED = {}
STATE = os.environ["CLAUDEOPS_DIR"]
for dp, _dn, fns in os.walk(STATE):
    for f in fns:
        p = os.path.join(dp, f)
        SEED[os.path.relpath(p, STATE)] = open(p, encoding="utf-8").read()


def srow(name, host=None, **kw):
    r = {"name": name, "running": True, "cwd": "/srv/x", "tmux": True, "cli": "claude", "history_size": 20}
    r.update(kw)
    return r


def view_case(name, rows_by_host, fresh, script, budget=10.0, slow=False, with_hosts=True, now=T):
    reset(script)
    NOW[0] = now
    old = ws.REMOTE_READ_BUDGET_SECONDS
    ws.REMOTE_READ_BUDGET_SECONDS = budget
    try:
        world = ws._world("default", CFG)
        if not with_hosts:
            world.hosts = {}
        statuses = {h: ({"ok": True, "sessions": rs} if rs is not None else None) for h, rs in rows_by_host.items()}
        rt = ws._RemoteTick(now=now, statuses=statuses, fresh=frozenset(fresh))
        views = ws._remote_views(world, now, rt)
    finally:
        ws.REMOTE_READ_BUDGET_SECONDS = old
    _time.sleep(0.05)
    rows = [dict(r, host=h) for h, rs in rows_by_host.items() for r in (rs or [])]
    VIEWS.append({"name": name, "rows": rows, "fresh": sorted(fresh), "script": json.loads(json.dumps(SCRIPT)), "budget": budget, "slow": slow,
                  "with_hosts": with_hosts, "now": now, "views": [dataclasses.asdict(v) for v in views], "read_failed": sorted(rt.failed), "read_ok": sorted(rt.read_ok),
                  "gets": jsorted([[g[0], g[1], g[2]] for g in GETS])})


FS = lambda sess, **kw: {f"node_b|/api/session/facts": facts_ok(sess, **kw)}
RR = [srow("rp"), srow("rp20261214_1", instance=True, blueprint="rp"), srow("rz", context={"tokens": 900}, cache={"age": 5.0}),
      srow("rp20261215", running=False), srow("rp_shell", cli="shell"), srow("zzz")]
view_case("facts_full", {"node_b": RR, "node_a": [srow("rq")]}, {"node_b", "node_a"}, {
    **FS({"rp": {"started_age_s": 100, "subagent_active": True, "context_tokens": 4000, "last_assistant": "a-son", "waiting_for": "izin", "waiting_age_s": 3},
          "rp20261214_1": {"started_age_s": 5.5, "last_assistant": "", "question_open": True, "owner_input_age_s": 8},
          "rz": {"running": False, "last_assistant": "ignored"}}),
    "node_b|/api/term/chat|rp20261214_1": chat_ok("sohbetten"), "node_b|/api/term/chat|rz": chat_ok("rz-sohbet"),
    "node_a|/api/session/facts": {"r": {}, "s": 404}, "node_a|/api/term/chat|rq": chat_ok("rq-sohbet")})
view_case("facts_names_order_and_params", {"node_b": [srow("rz"), srow("rp"), srow("rp20261214", running=False)]}, {"node_b"},
          FS({"rp": {"last_assistant": "x"}, "rz": {"last_assistant": "y"}}))
view_case("old_host_only_chat", {"node_b": [srow("rp"), srow("rz")]}, {"node_b"},
          {"node_b|/api/session/facts": {"r": {}, "s": 404}, "node_b|/api/term/chat|rp": chat_ok("p"), "node_b|/api/term/chat|rz": chat_ok("z")})
view_case("facts_without_capability", {"node_b": [srow("rp")]}, {"node_b"}, FS({"rp": {"last_assistant": "gizli"}}, caps=("other",)) | {
    "node_b|/api/term/chat|rp": chat_ok("sohbet")})
view_case("facts_502_blames_host", {"node_b": [srow("rp"), srow("rz")]}, {"node_b"},
          {"node_b|/api/session/facts": {"r": {}, "s": 502}, "node_b|/api/term/chat|rp": chat_ok("p"), "node_b|/api/term/chat|rz": chat_ok("z")})
view_case("facts_unreachable_raise", {"node_b": [srow("rp")]}, {"node_b"}, {"node_b|/api/session/facts": {"raise": True, "r": {}, "s": 0}})
view_case("chat_all_bad_blames_host", {"node_b": [srow("rp"), srow("rz")]}, {"node_b"},
          {"node_b|/api/session/facts": {"r": {}, "s": 404}, "node_b|/api/term/chat|rp": {"r": {}, "s": 502}, "node_b|/api/term/chat|rz": {"raise": True, "r": {}, "s": 0}})
view_case("chat_one_bad_not_blamed", {"node_b": [srow("rp"), srow("rz")]}, {"node_b"},
          {"node_b|/api/session/facts": {"r": {}, "s": 404}, "node_b|/api/term/chat|rp": {"r": {}, "s": 502}, "node_b|/api/term/chat|rz": chat_ok("z")})
view_case("stale_host_ignored", {"node_b": [srow("rp")], "node_a": [srow("rq")]}, {"node_b"},
          {**FS({"rp": {"last_assistant": "a"}}), "node_a|/api/session/facts": facts_ok({"rq": {"last_assistant": "never"}})})
view_case("status_none_host", {"node_b": [srow("rp")], "node_a": None}, {"node_b", "node_a"}, FS({"rp": {"last_assistant": "a"}}))
view_case("status_empty_dict_host", {"node_b": [srow("rp")], "node_a": []}, {"node_b", "node_a"}, FS({"rp": {"last_assistant": "a"}}))
view_case("no_running_no_requests", {"node_b": [srow("rp", running=False)]}, {"node_b"}, FS({}))
view_case("no_hosts_in_world", {"node_b": [srow("rp")]}, {"node_b"}, FS({}), with_hosts=False)
view_case("tokens_in_row_history_kept", {"node_b": [srow("rp", context={"tokens": 300}, history_size=77)]}, {"node_b"},
          FS({"rp": {"context_tokens": 5000, "last_assistant": "a"}}))
view_case("no_tokens_row_history_from_facts", {"node_b": [srow("rp", history_size=88)]}, {"node_b"},
          FS({"rp": {"context_tokens": 5000, "last_assistant": "a"}}))
view_case("row_waiting_kept_without_facts_field", {"node_b": [srow("rp", waiting_for="kutu")]}, {"node_b"},
          FS({"rp": {"last_assistant": "a"}}))
view_case("facts_waiting_overrides_row", {"node_b": [srow("rp", waiting_for="kutu")]}, {"node_b"},
          FS({"rp": {"last_assistant": "a", "waiting_for": "", "waiting_age_s": 4}}))
view_case("last_assistant_empty_chat_empty", {"node_b": [srow("rp")]}, {"node_b"},
          {**FS({"rp": {"last_assistant": ""}}), "node_b|/api/term/chat|rp": chat_ok("")})
view_case("last_assistant_empty_chat_not_supported", {"node_b": [srow("rp")]}, {"node_b"},
          {**FS({"rp": {"last_assistant": ""}}), "node_b|/api/term/chat|rp": {"r": {"ok": True, "supported": False}, "s": 200}})
view_case("duplicate_row_names", {"node_b": [srow("rp"), srow("rp", history_size=5)]}, {"node_b"},
          {**FS({"rp": {"last_assistant": ""}}), "node_b|/api/term/chat|rp": chat_ok("c")})
view_case("local_rows_ignored", {"node_b": [srow("lp"), srow("rp"), srow("nobody")]}, {"node_b"}, FS({"rp": {"last_assistant": "a"}, "lp": {"last_assistant": "no"}}))
view_case("slow_facts_host_blamed_no_fallback", {"node_b": [srow("rp")]}, {"node_b"},
          {"node_b|/api/session/facts": dict(facts_ok({"rp": {"last_assistant": "a"}}), sleep=0.8), "node_b|/api/term/chat|rp": chat_ok("c")}, budget=0.3, slow=True)
view_case("slow_chat_alone_blamed", {"node_b": [srow("rp")]}, {"node_b"},
          {"node_b|/api/session/facts": {"r": {}, "s": 404}, "node_b|/api/term/chat|rp": dict(chat_ok("c"), sleep=0.8)}, budget=0.3, slow=True)

view_case("clean_facts_slow_chat_not_blamed", {"node_b": [srow("rp"), srow("rz")]}, {"node_b"},
          {**FS({"rp": {"last_assistant": ""}, "rz": {"last_assistant": "z"}}), "node_b|/api/term/chat|rp": dict(chat_ok("c"), sleep=0.8)},
          budget=0.3, slow=True)
view_case("clean_facts_bad_chat_not_blamed", {"node_b": [srow("rp")]}, {"node_b"},
          {**FS({"rp": {"last_assistant": ""}}), "node_b|/api/term/chat|rp": {"r": {}, "s": 502}})

shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seq": SEQ, "apply": APPLY, "wait": WAIT, "last": LAST, "views": VIEWS, "seed": SEED}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok seq", len(SEQ), "apply", len(APPLY), "wait", len(WAIT), "last", len(LAST), "views", len(VIEWS))
