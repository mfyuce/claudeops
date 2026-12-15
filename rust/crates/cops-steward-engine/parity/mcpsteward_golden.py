#!/usr/bin/env python3
"""C8d G8c: `fixtures/mcpsteward_golden.json` = Python `mcp_steward` + `mcp_queue.run_server` GERÇEK davranışı (`tests/mcpsteward_parity.rs`):
stdin satırları -> stdout baytları, panele giden istekler (yöntem, yol+sorgu, `json.dumps(body)`), nabız çağrıları; `default_spec`;
`steward.touch_brain_mcp` dosya içeriği. Panel `mcp_queue._api` yerine konan sahte; ağ yok.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/mcpsteward_golden.py`."""
import contextlib, io, json, os, site, sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import mcp_queue, mcp_steward as ms  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/mcpsteward_golden.json")

CALLS, TOUCH, REPLY = [], [], [None]


def fake_api(port, method, path, body=None, timeout=15):
    CALLS.append([method, path, None if body is None else json.dumps(body)])
    r = REPLY[0]
    if r["kind"] == "err":
        raise mcp_queue.ApiError(r["text"])
    if r["kind"] == "raw":
        return r["value"]
    if r["kind"] == "dict":
        return r["value"]
    return {"ok": True, "path": path, "n": len(CALLS)}


mcp_queue._api = fake_api
sw.touch_brain_mcp = lambda sid, kind, now=None: TOUCH.append([sid, kind])


def run(case):
    CALLS.clear(), TOUCH.clear()
    REPLY[0] = case["reply"]
    if case["cops"] is None:
        os.environ.pop("COPS_NAME", None)
    else:
        os.environ["COPS_NAME"] = case["cops"]
    sys.stdin = io.StringIO(case["lines"], newline=None)
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        ms.run_server(8765, case["steward"])
    return {**case, "out": out.getvalue(), "calls": [list(c) for c in CALLS], "touch": [list(t) for t in TOUCH]}


def L(*msgs):
    return "".join(json.dumps(m) + "\n" for m in msgs)


def call(name, args, id=1):
    return {"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}}


OK = {"kind": "ok"}
cases = []


def add(name, lines, steward="default", cops=None, reply=OK):
    cases.append({"name": name, "lines": lines, "steward": steward, "cops": cops, "reply": reply})


# ── protokol ──
P = [("init", {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}}),
     ("init_noparams", {"id": "a", "method": "initialize"}),
     ("init_pv_empty", {"id": 2, "method": "initialize", "params": {"protocolVersion": ""}}),
     ("init_pv_int", {"id": 2, "method": "initialize", "params": {"protocolVersion": 5}}),
     ("init_params_list", {"id": 3, "method": "initialize", "params": [1]}),
     ("init_params_zero", {"id": 3, "method": "initialize", "params": 0}),
     ("init_params_str", {"id": 3, "method": "initialize", "params": "x"}),
     ("init_params_true", {"id": 3, "method": "initialize", "params": True}),
     ("init_params_float", {"id": 3, "method": "initialize", "params": 1.5}),
     ("initialized", {"method": "notifications/initialized"}),
     ("initialized_id", {"id": 4, "method": "notifications/initialized"}),
     ("ping", {"id": 5, "method": "ping"}), ("ping_params", {"id": 5, "method": "ping", "params": [1]}),
     ("tools_list", {"id": 6, "method": "tools/list"}), ("tools_list_params_str", {"id": 6, "method": "tools/list", "params": "q"}),
     ("unknown", {"id": 7, "method": "nope"}), ("unknown_noid", {"method": "nope"}), ("unknown_nullid", {"id": None, "method": "nope"}),
     ("unknown_strid_unicode", {"id": "çğ😀", "method": "nöpe"}),
     ("unknown_floatid", {"id": 1.5, "method": "x"}), ("unknown_listid", {"id": [1, {"a": 2}], "method": "x"}),
     ("method_int", {"id": 8, "method": 5}), ("method_none", {"id": 8}), ("method_list", {"id": 8, "method": [1]}),
     ("method_null", {"id": 8, "method": None}),
     ("call_unknown", call("zzz", {})), ("call_name_int", call(5, {})), ("call_name_none", call(None, {})),
     ("call_name_true", call(True, {})), ("call_name_list", call(["a"], {})), ("call_name_dict", call({"a": 1}, {})),
     ("call_name_unicode", call("çğ'\"", {})),
     ("call_noparams", {"id": 9, "method": "tools/call"}),
     ("call_params_list", {"id": 9, "method": "tools/call", "params": [1]}),
     ("call_params_str", {"id": 9, "method": "tools/call", "params": "x"}),
     ("call_params_zero", {"id": 9, "method": "tools/call", "params": 0}),
     ("call_args_list", call("steward_log", [1])), ("call_args_str", call("steward_note", "x")), ("call_args_int", call("steward_stop", 7)),
     ("call_args_float", call("steward_idea", 1.5)), ("call_args_true", call("steward_questions", True)),
     ("call_args_none", call("steward_questions", None)), ("call_args_empty_list", call("steward_log", [])),
     ("call_args_zero", call("steward_log", 0)), ("call_args_emptystr", call("steward_log", "")),
     ("overview_args_list", call("steward_overview", [1])), ("overview_args_str", call("steward_overview", "x")),
     ("unknown_tool_args_list", call("zzz", [1]))]
for n, m in P:
    for st in ("default", "ab"):
        add(f"proto:{n}:{st}", L(m), steward=st)
# satır işleme
add("lines:blank_and_ws", "\n   \n\t\n" + L({"id": 1, "method": "ping"}))
add("lines:bad_json", "{bad\n" + L({"id": 1, "method": "ping"}) + "[1,2]\n5\n\"x\"\nnull\ntrue\n")
add("lines:no_trailing_newline", json.dumps({"id": 1, "method": "ping"}))
add("lines:crlf", json.dumps({"id": 1, "method": "ping"}) + "\r\n" + json.dumps({"id": 2, "method": "tools/list"}) + "\r\n")
add("lines:lone_cr", json.dumps({"id": 1, "method": "ping"}) + "\r" + json.dumps({"id": 2, "method": "ping"}) + "\n")
add("lines:indent_ws", "  " + json.dumps({"id": 1, "method": "ping"}) + "  \n")
add("lines:unicode_raw", json.dumps({"id": "çğ😀", "method": "ping"}, ensure_ascii=False) + "\n")
add("lines:session", L({"id": 1, "method": "initialize", "params": {}}, {"method": "notifications/initialized"}, {"id": 2, "method": "tools/list"},
                      call("steward_log", {"n": 3}, id=3), {"id": 4, "method": "ping"}, call("steward_overview", {}, id=5)), cops="s1")
# ── araçlar ──
S = "çğıöşü 😀 a b&c=d/e?f"
V = {
    "steward_overview": [{}, {"x": 1}],
    "steward_project_context": [{}, {"name": ""}, {"name": "p"}, {"name": S}, {"name": "p", "docs": True}, {"name": "p", "docs": False},
                                {"name": "p", "docs": 0}, {"name": "p", "docs": "yes"}, {"name": 5}, {"name": ["a"]}, {"name": True}, {"name": 1.5},
                                {"name": 0}, {"name": None}],
    "steward_read_file": [{}, {"name": "p"}, {"path": "a"}, {"name": "p", "path": "docs/a b.md"}, {"name": "p", "path": S, "max_chars": 500},
                          {"name": "p", "path": "a", "max_chars": 0}, {"name": "p", "path": "a", "max_chars": None}, {"name": "p", "path": "a", "max_chars": ""},
                          {"name": "p", "path": "a", "max_chars": "12"}, {"name": "p", "path": "a", "max_chars": 1.5}, {"name": "p", "path": "a", "max_chars": True},
                          {"name": "p", "path": "a", "max_chars": [1, 2]}, {"name": "p", "path": "a", "max_chars": {"k": "v"}},
                          {"name": 5, "path": 6}, {"name": "p", "path": "a", "max_chars": -3}],
    "steward_directive": [{}, {"name": "p"}, {"text": "t"}, {"name": "p", "text": "t"}, {"name": "p", "text": S, "model": "m", "effort": "high", "reason": "r"},
                          {"name": "p", "text": "t", "start_if_stopped": False}, {"name": "p", "text": "t", "start_if_stopped": None},
                          {"name": "p", "text": "t", "start_if_stopped": 0}, {"name": "p", "text": "t", "start_if_stopped": "x"},
                          {"name": "p", "text": "t", "start_if_stopped": ""}, {"name": "p", "text": "t", "start_if_stopped": []},
                          {"name": "p", "text": "t", "model": "", "effort": None, "reason": 0}, {"name": "p", "text": "t", "extra": 1},
                          {"name": "p", "text": "t", "steward": "evil", "actor": "x", "source": "y"}, {"name": 1, "text": [1]}],
    "steward_restart": [{}, {"name": "p"}, {"directive": "d"}, {"name": "p", "directive": "d"}, {"name": "p", "directive": S, "reason": "r", "model": "m", "effort": "e"},
                        {"name": "p", "directive": [1, "x"]}, {"name": "p", "directive": 5, "reason": ""}, {"name": "p", "directive": "d", "text": "ezilir"}],
    "steward_stop": [{}, {"name": "p"}, {"name": "p", "reason": "r"}, {"name": "p", "reason": ""}, {"name": S, "reason": S}, {"name": "p", "reason": None}],
    "steward_handover": [{}, {"name": "p"}, {"name": "p", "reason": "x"}, {"name": S}],
    "steward_set_project": [{}, {"name": "p"}, {"name": "p", "phase": "paused", "reason": "r"},
                            {"name": "p", "phase": "planning", "kind": "software", "goal": S, "priority": 3, "cadence_minutes": 0, "notes": "n", "model": "m", "effort": "e", "reason": "r"},
                            {"name": "p", "priority": 0, "cadence_minutes": 0}, {"name": "p", "priority": None, "goal": ""}, {"name": "p", "priority": "3"},
                            {"name": "p", "priority": 1.5}, {"name": "p", "extra": 1}],
    "steward_register_project": [{}, {"name": "p"}, {"cwd": "/x"}, {"name": "p", "cwd": "/x"},
                                 {"name": "p", "cwd": "/x", "goal": S, "kind": "book", "phase": "planning", "cli": "claude", "model": "m", "priority": 2,
                                  "cadence_minutes": 30, "idea_id": "i1", "resources": ["a", "http://x/y z"]},
                                 {"name": "p", "cwd": "/x", "resources": []}, {"name": "p", "cwd": "/x", "resources": ""}, {"name": "p", "cwd": "/x", "resources": "tek"},
                                 {"name": "p", "cwd": "/x", "resources": None}, {"name": "p", "cwd": "/x", "resources": {"a": 1}}, {"name": "p", "cwd": "/x", "priority": 0}],
    "steward_ask_user": [{}, {"question": ""}, {"question": "q?"}, {"question": S, "project": "p", "options": ["a", "b"]}, {"question": "q", "options": []},
                         {"question": "q", "options": None}, {"question": "q", "options": "x"}, {"question": "q", "project": None}, {"question": "q", "project": 5},
                         {"question": 5}, {"question": ["a"]}, {"question": "q", "project": 0}],
    "steward_answer": [{}, {"id": "q1"}, {"answer": "a"}, {"id": "q1", "answer": "a"}, {"id": "q1", "answer": S}, {"id": 5, "answer": ["x"]}, {"id": "q1", "answer": 0}],
    "steward_note": [{}, {"project": "p"}, {"text": "t"}, {"project": "p", "text": S}, {"project": "p", "text": "t", "x": 1}, {"project": 1, "text": 2}],
    "steward_idea": [{}, {"text": ""}, {"text": "fikir"}, {"text": S}, {"text": ["a"]}, {"text": "t", "source": "y"}],
    "steward_idea_update": [{}, {"id": "i1"}, {"status": "later"}, {"id": "i1", "status": "later"}, {"id": "i1", "status": "project", "project": "p", "reason": "r"},
                            {"id": "i1", "status": "dropped", "reason": S}, {"id": "i1", "status": "x", "project": "", "reason": None}],
    "steward_questions": [{}, {"status": "all"}, {"status": ""}, {"status": None}, {"status": S}, {"status": 5}, {"status": ["a"]}, {"status": 0}, {"status": True}],
    "steward_log": [{}, {"n": 5}, {"n": 0}, {"n": None}, {"n": ""}, {"n": "7"}, {"n": 1.5}, {"n": True}, {"n": -1}, {"n": [1]}, {"n": 10 ** 18}],
    "steward_skip": [{}, {"name": "p"}, {"name": "p", "reason": "r"}, {"reason": "r"}, {"name": S, "reason": S}],
    "steward_job_submit": [{}, {"project": "p"}, {"kind": "k"}, {"project": "p", "kind": "embed"},
                           {"project": "p", "kind": "embed", "params": {"a": [1, 2], "ş": "ç"}, "spec_text": S, "files": ["a.txt", "b c.txt"], "priority": 2, "approval_ref": "ap1"},
                           {"project": "p", "kind": "k", "params": {}, "files": [], "priority": 0, "spec_text": ""}, {"project": "p", "kind": "k", "params": None},
                           {"project": 1, "kind": 2}, {"project": "p", "kind": "k", "extra": 1}],
    "steward_jobs": [{}, {"status": "all"}, {"status": ""}, {"project": "p"}, {"id": "j1"}, {"refresh": True}, {"kinds": True}, {"refresh": 1, "kinds": "x"},
                     {"refresh": False, "kinds": 0}, {"status": "done", "project": S, "id": "j 1", "refresh": True, "kinds": True},
                     {"project": None, "id": ""}, {"project": 5, "id": 6}, {"status": 0}, {"refresh": [], "kinds": {}}],
}
assert sorted(V) == sorted(t["name"] for t in ms.TOOLS)
for tool, vs in V.items():
    for i, a in enumerate(vs):
        add(f"tool:{tool}:{i}", L(call(tool, a)), steward="default", cops=None)
        add(f"tool:{tool}:{i}:ab", L(call(tool, a)), steward="ab", cops="sess1")
# panel yanıt çeşitleri (araç başına birkaç)
REPLIES = [("err", {"kind": "err", "text": "HTTP 500 from claudeops panel: {\"ok\": false}"}),
           ("err_unicode", {"kind": "err", "text": "bağlanamadı çğ 😀"}),
           ("notok", {"kind": "dict", "value": {"ok": False, "error": "x"}}),
           ("ok_false_str", {"kind": "dict", "value": {"ok": 0}}),
           ("ok_none", {"kind": "dict", "value": {"ok": None}}),
           ("no_ok", {"kind": "dict", "value": {"a": [1, 2.5, None, "ç😀"], "b": {"c": True}}}),
           ("ok_empty", {"kind": "dict", "value": {"ok": ""}}),
           ("ok_list", {"kind": "dict", "value": {"ok": [1]}}),
           ("float", {"kind": "dict", "value": {"ok": True, "t": 1700000000.5, "u": 1e22, "v": 1.0, "w": -0.0}}),
           ("empty_dict", {"kind": "dict", "value": {}}),
           ("raw_list", {"kind": "raw", "value": [1, 2]}), ("raw_str", {"kind": "raw", "value": "x"}), ("raw_none", {"kind": "raw", "value": None}),
           ("raw_int", {"kind": "raw", "value": 5}), ("raw_true", {"kind": "raw", "value": True}), ("raw_float", {"kind": "raw", "value": 1.5})]
for tool in ("steward_overview", "steward_log", "steward_stop", "steward_ask_user"):
    a = {"name": "p", "reason": "r", "question": "q"}
    for rn, rep in REPLIES:
        add(f"reply:{tool}:{rn}", L(call(tool, a)), reply=rep)

out = {"repo_dir": ms.REPO_DIR, "cases": [run(c) for c in cases]}
out["tools_names"] = [t["name"] for t in ms.TOOLS]
out["specs"] = []
for sid in ("default", "ab", "xy"):
    sp = ms.default_spec(sid)
    out["specs"].append({"sid": sid, "name": sp.name, "command": sp.command, "args": list(sp.args), "allowed": list(sp.allowed_tools)})

# ── nabız dosyası (steward.touch_brain_mcp GERÇEK) ──
import importlib
importlib.reload(sw)  # yamayı geri al
paths = sw.paths_for("iso")
mf = sw.brain_mcp_path(paths)
os.makedirs(os.path.dirname(mf), exist_ok=True)
T = []
for name, body in [("missing", None), ("empty_obj", b"{}"), ("conn_only", b'{"connected_at": 5.5}'), ("both", b'{"connected_at": 5.5, "call_at": 7}'),
                   ("bad", b"{bad"), ("list", b"[1]"), ("conn_zero", b'{"connected_at": 0, "call_at": 3}'), ("extra", b'{"connected_at": 1, "call_at": 2, "x": 9}'),
                   ("str_nums", b'{"connected_at": "2", "call_at": "3"}'), ("neg", b'{"connected_at": -1}')]:
    for kind in ("connect", "call", "other"):
        for now in (1700000000.25, 12.0):
            if os.path.exists(mf):
                os.remove(mf)
            if body is not None:
                open(mf, "wb").write(body)
            sw.touch_brain_mcp("iso", kind, now)
            T.append({"name": f"{name}:{kind}:{now}", "body": None if body is None else list(body), "kind": kind, "now": now,
                      "res": list(open(mf, "rb").read()) if os.path.exists(mf) else None})
out["touch"] = T
json.dump(out, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(out["cases"]), len(T))
