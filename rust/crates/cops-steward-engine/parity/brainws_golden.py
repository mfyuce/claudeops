#!/usr/bin/env python3
"""C8d G8a: `fixtures/brainws_golden.json` = Python `web_steward.ensure_workspace`, `_brain_close_note`, `_verify_brain_mcp` ve
`steward.read_brain_mcp` GERÇEK sonuçları (`tests/brainws_parity.rs`). Saat sabit/sahte, TZ=UTC; ağ yok.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/brainws_golden.py`."""
import json, os, shutil, site, sys, time as _time, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import steward as sw  # noqa: E402
from claudeops import steward_ask  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/brainws_golden.json")
NOW = [1700000000.0]


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


ws.time = Clock()
try:
    BUNDLED = open(sw.BUNDLED_PERSONA, encoding="utf-8").read()
except OSError:
    BUNDLED = None
DEC = steward_ask.decisions_path()
os.makedirs(os.path.dirname(DEC), exist_ok=True)


def cfg(sid="default", label="", lang="tr", role="", persona=""):
    return sw.Config(sid=sid, label=label, lang=lang, role=role, persona_text=persona)


def reset_dec(body):
    if os.path.isdir(DEC):
        shutil.rmtree(DEC)
    elif os.path.exists(DEC):
        os.remove(DEC)
    if body is not None:
        open(DEC, "wb").write(body)


REAL_READ = sw.read_brain_mcp
out = {"bundled": BUNDLED, "workspace": [], "close": [], "verify": [], "mcp": []}

# ── ensure_workspace ──────────────────────────────────────────────────────────
LONG = ("kararçğ_" * 3000).encode()
DECS = {"yok": None, "bos": b"", "bosluk": b"  \n\t ", "kisa": "- A kararı\n- B ş\n".encode(), "crlf": b"- a\r\n- b\r- c\n",
        "uzun": LONG, "uzun_satirli": "".join(f"- karar {i} çğ\r\n" for i in range(560)).encode(), "bozuk_utf8": b"- x \xff\xfe y\n", "dizin": "DIR"}
ws_cases = []
for dn, dbody in DECS.items():
    for sid, lang, role, label, shared, own, remote, pre in [
        ("default", "tr", "", "", "", "", False, None),
        ("default", "en", "", "", "", "", True, None),
        ("default", "tr", "generic", "", "ORTAK persona  \n", "kimlik persona yok sayilir", False, None),
        ("iso", "tr", "", "İzo", "ORTAK", "", False, None),
        ("iso", "en", "generic", "Iso", "ORTAK", "KENDI persona ş", True, None),
        ("iso", "tr", "reviewer", "R", "", " ", False, None),
        ("default", "tr", "", "", "  ", "", False, "AYNI"),
        ("default", "tr", "", "", "", "", False, "FARKLI"),
        ("default", "en", "", "", "", "", False, "CRLF"),
    ]:
        if dn == "dizin" and (sid, lang, pre) != ("default", "tr", None):
            continue
        if dn not in ("yok", "kisa", "dizin") and (sid, lang, pre) not in (("default", "tr", None), ("iso", "en", None)):
            continue
        reset_dec(None if dbody == "DIR" else dbody)
        if dbody == "DIR":
            os.makedirs(DEC)
        wsd = sw.paths_for(sid).workspace
        shutil.rmtree(wsd, ignore_errors=True)
        c = cfg(sid, label, lang, role, own)
        ws.load_settings = lambda shared=shared: {"steward_persona_text": shared}
        sw.load_projects = lambda s, remote=remote: ({"p": types.SimpleNamespace(host="h")} if remote else {"p": types.SimpleNamespace(host="")})
        cm = os.path.join(wsd, "CLAUDE.md")
        if pre:
            os.makedirs(wsd)
            ws.ensure_workspace(c)
            txt = open(cm, encoding="utf-8").read()
            body = {"AYNI": txt, "FARKLI": txt + "x", "CRLF": txt.replace("\n", "\r\n")}[pre]
            open(cm, "w", encoding="utf-8", newline="").write(body)
            os.utime(cm, (1000, 1000))
        err = None
        try:
            path = ws.ensure_workspace(c)
        except Exception as e:  # noqa: BLE001
            path, err = None, type(e).__name__
        rewritten = os.path.getmtime(cm) != 1000 if (pre and os.path.exists(cm)) else None
        after = open(cm, encoding="utf-8", newline="").read().replace(DEC, "<DEC>") if os.path.isfile(cm) else None
        out["workspace"].append({"name": f"{dn}/{sid}/{lang}/{role}/{pre}", "dec": None if dbody in (None, "DIR") else list(dbody),
                                 "dec_dir": dbody == "DIR", "sid": sid, "lang": lang, "role": role, "label": label,
                                 "shared": shared, "own": own, "remote": remote, "pre": pre,
                                 "err": err, "path_ok": bool(path) and path.endswith("/CLAUDE.md"), "rewritten": rewritten, "after": after})
reset_dec(None)

# ── _brain_close_note ─────────────────────────────────────────────────────────
for name, nopen, ho, setup in [
    ("basic", 0, [], "none"), ("open3", 3, [], "none"), ("ho_sorted", 1, ["zz", "b", "a1"], "none"),
    ("ho_quote", 0, ["it's", 'a"b', "ş"], "none"), ("existing_notes", 2, ["x"], "notes"), ("ws_is_file", 1, [], "wsfile"),
    ("notes_is_dir", 1, [], "notesdir"), ("minute", 0, [], "none")]:
    sid = "iso"
    wsd = sw.paths_for(sid).workspace
    shutil.rmtree(wsd, ignore_errors=True)
    if os.path.isfile(wsd):
        os.remove(wsd)
    if setup == "notes":
        os.makedirs(wsd)
        open(os.path.join(wsd, "NOTLAR.md"), "w", encoding="utf-8").write("# eski\n")
    if setup == "wsfile":
        os.makedirs(os.path.dirname(wsd), exist_ok=True)
        open(wsd, "w").write("dosya")
    if setup == "notesdir":
        os.makedirs(os.path.join(wsd, "NOTLAR.md"))
    NOW[0] = 1700000039.0 if name == "minute" else 1700000000.0
    sw.load_state = lambda p, ho=ho: {"ho_pending": {k: 1 for k in ho}}
    sw.load_questions = lambda p, n=nopen: [types.SimpleNamespace(status="open")] * n + [types.SimpleNamespace(status="done")]
    res = ws._brain_close_note(cfg(sid))
    nf = os.path.join(wsd, "NOTLAR.md")
    after = open(nf, encoding="utf-8").read() if os.path.isfile(nf) else None
    out["close"].append({"name": name, "nopen": nopen, "ho": ho, "setup": setup, "now": NOW[0], "res": res, "after": after})
    if os.path.isfile(wsd):
        os.remove(wsd)

# ── _verify_brain_mcp ─────────────────────────────────────────────────────────
for name, check, wait, since, reads, step in [
    ("off", False, 10, 5.0, [], 1.0), ("immediate", True, 10, 5.0, [9.0], 1.0), ("equal", True, 10, 5.0, [5.0], 1.0),
    ("after_two_sleeps", True, 10, 5.0, [0.0, 1.0, 6.0], 1.0), ("timeout", True, 3, 5.0, [0.0] * 20, 1.0),
    ("zero_wait", True, 0, 5.0, [0.0] * 5, 1.0), ("neg_wait", True, -4, 5.0, [0.0] * 5, 1.0),
    ("slow_clock", True, 3, 5.0, [0.0] * 20, 2.5), ("last_second", True, 2, 5.0, [0.0, 0.0, 7.0], 1.0)]:
    trace, state = [], {"t": 1000.0, "i": 0}

    class VC:
        def __getattr__(self, n):
            return getattr(_time, n)

        def time(self):
            trace.append("t")
            v = state["t"]
            state["t"] += step
            return v

        def sleep(self, s):
            trace.append("s")
            state["t"] += s

    def fake_read(paths, reads=reads):
        trace.append("r")
        i = min(state["i"], len(reads) - 1)
        state["i"] += 1
        return {"connected_at": reads[i], "call_at": 0.0}
    ws.time, sw.read_brain_mcp = VC(), fake_read
    c = types.SimpleNamespace(brain_mcp_check=check, brain_mcp_wait_seconds=wait, sid="default")
    res = ws._verify_brain_mcp(c, since)
    out["verify"].append({"name": name, "check": check, "wait": wait, "since": since, "reads": reads, "step": step, "res": res, "trace": "".join(trace)})
ws.time = Clock()

# ── read_brain_mcp ────────────────────────────────────────────────────────────

def fnum(x):
    return x if x == x and abs(x) != float("inf") else ("nan" if x != x else ("inf" if x > 0 else "-inf"))


MC = [("valid", b'{"connected_at": 12.5, "call_at": 30}'), ("ints", b'{"connected_at": 12, "call_at": 3}'),
      ("only_connected", b'{"connected_at": 7}'), ("empty_obj", b"{}"), ("str_num", b'{"connected_at": "12.5", "call_at": " 7 "}'),
      ("str_bad", b'{"connected_at": "abc", "call_at": 1}'), ("str_underscore", b'{"connected_at": "1_0", "call_at": 1}'),
      ("null", b'{"connected_at": null, "call_at": 2}'), ("false", b'{"connected_at": false, "call_at": 2}'),
      ("true", b'{"connected_at": true, "call_at": 2}'), ("list_nonempty", b'{"connected_at": [1], "call_at": 2}'),
      ("list_empty", b'{"connected_at": [], "call_at": 2}'), ("obj_empty", b'{"connected_at": {}, "call_at": 2}'),
      ("obj_nonempty", b'{"connected_at": {"a": 1}, "call_at": 2}'), ("nan", b'{"connected_at": NaN, "call_at": 2}'),
      ("inf", b'{"connected_at": Infinity, "call_at": -Infinity}'), ("big_float", b'{"connected_at": 1e400, "call_at": 2}'),
      ("big_int", b'{"connected_at": 100000000000000000000, "call_at": 2}'), ("bad_json", b'{"connected_at": '),
      ("list_doc", b"[1,2]"), ("str_doc", b'"x"'), ("int_doc", b"5"), ("null_doc", b"null"), ("bad_utf8", b'{"connected_at": 1, "x": "\xff"}'),
      ("bom", b'\xef\xbb\xbf{"connected_at": 1}'), ("zero", b'{"connected_at": 0, "call_at": 0.0}'), ("neg", b'{"connected_at": -5, "call_at": 1}'),
      ("missing", None), ("is_dir", "DIR")]
paths = sw.paths_for("iso")
mf = sw.brain_mcp_path(paths)
os.makedirs(os.path.dirname(mf), exist_ok=True)
for name, body in MC:
    if os.path.isdir(mf):
        shutil.rmtree(mf)
    elif os.path.exists(mf):
        os.remove(mf)
    if body == "DIR":
        os.makedirs(mf)
    elif body is not None:
        open(mf, "wb").write(body)
    try:
        r = REAL_READ(paths)
        res = [fnum(r["connected_at"]), fnum(r["call_at"])]
        err = None
    except Exception as e:  # noqa: BLE001
        res, err = None, type(e).__name__
    out["mcp"].append({"name": name, "body": None if body in (None, "DIR") else list(body), "dir": body == "DIR", "res": res, "err": err})

json.dump(out, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(out["workspace"]), len(out["close"]), len(out["verify"]), len(out["mcp"]))
print([ (c["name"], c["err"]) for c in out["mcp"] if c["err"]], [(c["name"], c["err"]) for c in out["workspace"] if c["err"]])
