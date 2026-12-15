#!/usr/bin/env python3
"""C7 kalanı: `fixtures/metrics_push.json` = Python `metrics_push` (gerçek işlevler): `build_points` (saf) ve `push_job` -> `_post`.
Ağ YOK: `http.client.HTTPConnection` taklit (kurucu argümanları + `request` + gövde BAYT BAYT kaydedilir), `threading.Thread` eşzamanlı, gizli geçici dizinde.
Kullanım: `PYTHONHASHSEED=0 python3 -B parity/metrics_push_golden.py`."""
import binascii, math, os, shutil, sys, types
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import env  # noqa: E402
ROOT = env.isolate()
from claudeops import metrics_push as mp, paths  # noqa: E402

_n = [0]
NAN, INF = float("nan"), float("inf")


def build(name, ms, res, ts):
    try:
        pts = mp.build_points(name, env.dec(ms), env.dec(res), env.dec(ts))
        return {"points": pts}
    except Exception as e:
        return {"exc": type(e).__name__}


class Sync:
    def __init__(self, target=None, args=(), daemon=None, name=None):
        self.t, self.a = target, args

    def start(self):
        self.t(*self.a)


def run_push(case):
    _n[0] += 1
    d = os.path.join(ROOT, f"p{_n[0]}")
    os.makedirs(d)
    paths.CLAUDEOPS_DIR = d
    for k in ("CLAUDEOPS_FRONT_SECRET",):
        os.environ.pop(k, None)
    if case.get("env_secret") is not None:
        os.environ["CLAUDEOPS_FRONT_SECRET"] = case["env_secret"]
    f = case.get("file")
    if f is not None:
        p = os.path.join(d, "front.secret")
        with open(p, "wb") as fh:
            fh.write(binascii.unhexlify(f["hex"]) if "hex" in f else f["text"].encode("utf-8"))
        os.chmod(p, f["mode"])
    mp.ADDR = case["addr"] if case.get("addr") is not None else "127.0.0.1:8765"
    calls = []

    class Conn:
        def __init__(self, host, port=None, timeout=None):
            self.rec = {"host": host, "port": port, "timeout": timeout}

        def request(self, method, url, body=None, headers=None):
            self.rec.update(method=method, url=url, body=body, headers=dict(headers or {}), header_order=list((headers or {}).keys()))
            calls.append(self.rec)

        def getresponse(self):
            return types.SimpleNamespace(read=lambda: b"")

        def close(self):
            pass
    real_conn, real_thread = mp.http.client.HTTPConnection, mp.threading.Thread
    mp.http.client.HTTPConnection = Conn
    mp.threading.Thread = Sync
    try:
        mp.push_job(case["name"], env.dec(case["ms"]), env.dec(case["res"]), env.dec(case["ts"]))
    finally:
        mp.http.client.HTTPConnection, mp.threading.Thread = real_conn, real_thread
    return {"calls": calls}


def main():
    ms_vals = [0.0, 1.0, 12.34, 0.05, 0.15, 0.25, 0.35, 0.45, 0.75, 1.25, 1.75, 2.5, 2.675, 0.04, -0.04, -0.05, -0.25, -0.0, 1e-9, 5e-324, 1e22, 1e23, 1e300, 1.7976931348623157e308,
               123456789.987654321, 4503599627370496.5, 9007199254740993.0, 0.1 + 0.2, 99.95, 99.94999999999999, 1234.5678, 1e16, 1e15 + 0.3, NAN, INF, -INF,
               5, 0, -3, 2 ** 40, 2 ** 70, True, False, None, "5", [1], {"a": 1}]
    res_cases = [
        {}, {"ok": True}, {"ok": False}, {"ok": 1}, {"ok": 0}, {"ok": "yes"}, {"ok": ""}, {"ok": None}, {"ok": []}, {"ok": [0]}, {"ok": 0.0}, {"ok": 0.5}, {"ok": "0"},
        {"n": 1}, {"n": 1, "f": 2.5, "neg": -7, "z": 0, "big": 2 ** 70, "nz": -0.0},
        {"b": True, "c": False, "s": "x", "l": [1], "d": {"a": 1}, "nul": None, "i": 3},
        {"nan": NAN, "inf": INF, "ninf": -INF, "ok_f": 1.5},
        {"k" * 100: 1, "ü" * 100: 2, "é" * 60: 3, "é" * 61: 4, "": 5, "a b": 6},
        {f"k{i:02d}": i for i in range(11)}, {f"k{i:02d}": i for i in range(12)}, {f"k{i:02d}": i for i in range(13)}, {f"k{i:02d}": i for i in range(30)},
        {"a": "x", "k0": 0, "ok": 1, "k1": 1, "b": None, **{f"m{i}": i for i in range(15)}},
        {**{f"s{i}": "x" for i in range(20)}, "n": 1}, {"ok": 1, **{f"k{i}": float(i) for i in range(13)}},
        {"a": 1e300, "b": 1e-300, "c": 1.0, "d": 1e16, "e": 123456789012345.0, "f": 0.1, "g": 1e22, "h": -1e-7},
        {"unicode": 1, "emoji😀": 2, "tab\t": 3, "quote\"": 4, "back\\": 5, "nl\n": 6, "del\x7f": 7, "nul\x00": 8, "\u2028": 9},
    ]
    ts_vals = [1700000000.5, 0.0, 1700000000, None, "t", NAN]
    names = ["x", "metrics_push", "ü", "a.b", "", "q\"r"]
    bp = []
    for ms in ms_vals:
        bp.append({"name": "j", "ms": ms, "res": {"ok": True, "n": 1}, "ts": 1700000000.5})
    for res in res_cases:
        bp.append({"name": "job", "ms": 12.34, "res": res, "ts": 1700000000.5})
    for ts in ts_vals:
        bp.append({"name": "job", "ms": 1.0, "res": {"ok": True, "v": 2}, "ts": ts})
    for nm in names:
        bp.append({"name": nm, "ms": 1.0, "res": {"ok": True, "v": 2}, "ts": 1.0})
    for c in bp:
        c["want"] = build(c["name"], c["ms"], c["res"], c["ts"])

    # push_job / _post: gizli ve adres çözümü, istek gövdesi/başlığı, hata yutma
    base = {"name": "disk_clean", "ms": 12.34, "res": {"ok": True, "n": 3, "label": "x"}, "ts": 1700000000.5}
    pc = []

    def add(label, **kw):
        c = {"label": label, **base, **kw}
        c["want"] = run_push(c)
        pc.append(c)

    add("no secret anywhere")
    add("env secret", env_secret="tok-1")
    add("env secret kept verbatim (no strip)", env_secret="  tok 2 \n")
    add("file secret 0600", file={"text": "filetok\n", "mode": 0o600})
    add("file secret 0400", file={"text": "filetok", "mode": 0o400})
    add("file secret 0700", file={"text": "x1", "mode": 0o700})
    add("file secret group readable refused", file={"text": "filetok", "mode": 0o640})
    add("file secret world readable refused", file={"text": "filetok", "mode": 0o644})
    add("file secret other 0604 refused", file={"text": "filetok", "mode": 0o604})
    add("env beats bad file", env_secret="e", file={"text": "f", "mode": 0o644})
    add("env empty falls to file", env_secret="", file={"text": " ftok \n", "mode": 0o600})
    add("file whitespace only", file={"text": " \n\t ", "mode": 0o600})
    add("file empty", file={"text": "", "mode": 0o600})
    add("file crlf inner", file={"text": "a\r\nb\rc\n", "mode": 0o600})
    add("file unicode", file={"text": "\ufeffs\u00e7ret\u00a0", "mode": 0o600})
    add("file nbsp strip", file={"text": "\u00a0\u2003tok\u2003", "mode": 0o600})
    add("file invalid utf8", file={"hex": "74fe6f6b", "mode": 0o600})
    add("file latin1", file={"hex": "e7", "mode": 0o600})
    for a in ["127.0.0.1:9000", "host", "host:", ":80", "", "a:b:c", "h:8_0", "h: 80 ", "h:+80", "h:0x10", "h:-5", "h:1.5", "h:\u0668\u0660", "[::1]:80", "h:  ", "h:0", "h:65536",
              "h:00080", "h:1__0", "h:_1", "h:1_", "localhost:8765", "h:80:90", "::1", "h:\u00b2", "h:\n80\n", "ü:81"]:
        add("addr " + repr(a), env_secret="s", addr=a)
    add("res not dict list", env_secret="s", res=[1, 2])
    add("res not dict none", env_secret="s", res=None)
    add("res not dict str", env_secret="s", res="abc")
    add("ms not number: no thread", env_secret="s", ms="x")
    add("ms None: no thread", env_secret="s", ms=None)
    add("ms bool", env_secret="s", ms=True)
    add("ms nan", env_secret="s", ms=NAN)
    add("nonascii body", env_secret="s", name="ü\u4e2d\U0001f600", res={"ok": True, "k\u00e9y": 1, "q\"\\": 2})
    add("many fields", env_secret="s", res={"ok": True, **{f"k{i}": i * 1.5 for i in range(20)}})
    add("int ts", env_secret="s", ts=1700000000)
    add("none ts", env_secret="s", ts=None)
    add("big ms and fields", env_secret="s", ms=1e300, res={"ok": 1, "a": 2 ** 70, "b": 1e300, "c": -0.0, "d": 1e16, "e": 1e-5, "f": 123456.789e3})
    add("empty res", env_secret="s", res={})

    env.dump(os.path.join(HERE, "../fixtures/metrics_push.json"), {"build": bp, "push": pc})
    print("ok", len(bp), "build", len(pc), "push")


main()
