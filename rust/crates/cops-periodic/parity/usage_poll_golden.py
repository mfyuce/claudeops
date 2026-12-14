#!/usr/bin/env python3
"""C7 kalanı: `fixtures/usage_poll.json` = Python `usage_poll` (normalize_mode, due, tick, last, reset) gerçek işlevi.
Thread yerine `spawn` kancası işi kuyruğa alır (`run` işlemi çalıştırır), saat sanal (`time.time` = 5000.0), `collect` sahte ve çağrıları günlüğe yazar.
Kullanım: `PYTHONHASHSEED=0 python3 -B parity/usage_poll_golden.py`."""
import os, sys
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import env  # noqa: E402
env.isolate()
from claudeops import usage_poll as up  # noqa: E402

CLOCK = 5000.0
up.time.time = lambda: CLOCK  # modülün `time`ı yalnız `time.time()` için kullanılır

NORM = ["tick", "TICK", " tick ", "Tick\n", "\ttek\t", "tek", "", "x", "tik", None, 5, 0, True, False, [], ["tick"], {}, {"a": 1},
        "ＴＩＣＫ", "İ", "tıck", "TİCK", "tick ", " tick", "TEK", "t e k", 1.5]


def run_case(case):
    up.reset()
    pending, calls, out = [], [], []

    def mk_collect(spec):
        def collect(only):
            calls.append(sorted(only))
            if spec.get("raise"):
                raise RuntimeError("boom")
            return env.dec(spec.get("ret"))
        return collect

    for op in case["ops"]:
        k = op["op"]
        rec = {"op": k}
        if k == "tick":
            kinds = op["kinds"]
            col = mk_collect(op.get("collect", {}))
            rec["ret"] = up.tick(env.dec(op["mode"]), col, kinds, op.get("now"),
                                 spawn=lambda fn: pending.append(fn))
        elif k == "run":
            if pending:
                pending.pop(0)()
                rec["ret"] = True
            else:
                rec["ret"] = False
        elif k == "reset":
            up.reset()
            rec["ret"] = None
        elif k == "last":
            rec["ret"] = None
        rec["last"] = up.last()
        rec["pending"] = len(pending)
        rec["busy"] = up._STATE["busy"]
        rec["calls"] = list(calls)
        out.append(rec)
    return out


def main():
    cases = []
    K = {"claude": False, "api:Anthropic": False, "agy": True, "copilot": True}

    def case(name, ops):
        c = {"name": name, "ops": ops}
        c["want"] = run_case(c)
        cases.append(c)

    tk = lambda mode="tick", kinds=K, now=1000.0, **col: {"op": "tick", "mode": mode, "kinds": kinds, "now": now, "collect": col}
    ok = lambda **provs: {"ret": {"providers": provs}}
    case("tek mode is no-op", [tk("tek"), {"op": "run"}])
    case("default mode", [tk(None), tk(5), tk(""), tk("TICK"), {"op": "run"}])
    case("first tick starts all due", [tk(**ok(claude={"available": True}, agy={"entries": []})), {"op": "last"}, {"op": "run"}])
    case("busy blocks second tick", [tk(now=1000.0, **ok(a=1)), tk(now=9999.0, **ok(b=2)), {"op": "run"}, tk(now=9999.0, **ok(b=3)), {"op": "run"}])
    case("session gap 1800 boundary", [
        tk(now=1000.0, **ok(x=1)), {"op": "run"},
        tk(now=2799.999, **ok(x=2)), {"op": "run"},    # claude/api oturumsuz: hep; agy/copilot henuz degil
        tk(now=2800.0, **ok(x=3)), {"op": "run"},      # tam 1800: due
        tk(now=2800.0, kinds={"agy": True}, **ok(x=4)), {"op": "run"},
    ])
    case("only session kinds not due", [
        tk(now=100.0, kinds={"agy": True}, **ok(agy=1)), {"op": "run"},
        tk(now=200.0, kinds={"agy": True}, **ok(agy=2)), {"op": "run"},
        tk(now=1900.0, kinds={"agy": True}, **ok(agy=3)), {"op": "run"},
        tk(now=1901.0, kinds={"agy": True}, **ok(agy=4)), {"op": "run"},
    ])
    case("empty kinds", [tk(kinds={}), {"op": "run"}])
    case("collect raises: busy cleared, at unchanged, per_at stamped", [
        tk(now=1000.0, raise_=None, **{"raise": True}), {"op": "run"}, {"op": "last"},
        tk(now=1001.0, **ok(c=1)), {"op": "run"},
    ])
    case("collect returns None / empty / list / str", [
        tk(now=1000.0, kinds={"a": False}, ret=None), {"op": "run"},
        tk(now=1001.0, kinds={"a": False}, ret={}), {"op": "run"},
        tk(now=1002.0, kinds={"a": False}, ret=[]), {"op": "run"},
        tk(now=1003.0, kinds={"a": False}, ret=[1]), {"op": "run"},
        tk(now=1004.0, kinds={"a": False}, ret="abc"), {"op": "run"},
        tk(now=1005.0, kinds={"a": False}, ret={"providers": None}), {"op": "run"},
        tk(now=1006.0, kinds={"a": False}, ret={"providers": {}}), {"op": "run"},
        tk(now=1007.0, kinds={"a": False}, ret={"providers": 0}), {"op": "run"},
        tk(now=1008.0, kinds={"a": False}, ret={"other": 1}), {"op": "run"},
        tk(now=1009.0, kinds={"a": False}, ret={"providers": {"p": 1}}), {"op": "run"},
    ])
    case("providers merged by key, order kept", [
        tk(now=10.0, kinds={"a": False}, **ok(z=1, a=2)), {"op": "run"},
        tk(now=20.0, kinds={"a": False}, **ok(m=3, z=9)), {"op": "run"},
        tk(now=30.0, kinds={"a": False}, **ok(a={"nested": [1, 2.5, None, "ü"]})), {"op": "run"},
    ])
    case("clock default now", [tk(now=None, kinds={"a": False}, **ok(a=1)), {"op": "run"}, {"op": "last"}])
    case("reset clears everything incl. busy", [
        tk(now=1.0, **ok(a=1)), {"op": "reset"}, tk(now=2.0, **ok(b=1)), {"op": "run"}, {"op": "run"},
    ])
    case("per_at stamped before run (future per_at blocks)", [
        tk(now=5000.0, kinds={"agy": True}, **ok(a=1)), {"op": "run"},
        tk(now=100.0, kinds={"agy": True}, **ok(a=2)), {"op": "run"},   # now - per_at negatif: due degil
        tk(now=100.0, kinds={"agy": True, "claude": False}, **ok(a=3)), {"op": "run"},
    ])
    case("floats and ints in at", [tk(now=1234.5, kinds={"a": False}, **ok(a=1)), {"op": "run"}, tk(now=0.0, kinds={"a": False}, **ok(a=2)), {"op": "run"}])
    case("collect only is the due set", [
        tk(now=0.0, kinds={"b": False, "a": True, "c": True}, **ok(a=1)), {"op": "run"},
        tk(now=1799.0, kinds={"b": False, "a": True, "c": True, "d": True}, **ok(a=1)), {"op": "run"},
        tk(now=1800.0, kinds={"b": False, "a": True, "c": True, "d": True}, **ok(a=1)), {"op": "run"},
    ])
    case("inf and nan now", [
        tk(now=float("inf"), kinds={"a": True}, **ok(a=1)), {"op": "run"},
        tk(now=float("inf"), kinds={"a": True}, **ok(a=2)), {"op": "run"},
        tk(now=float("nan"), kinds={"a": True}, **ok(a=3)), {"op": "run"},
        tk(now=float("nan"), kinds={"a": True, "b": False}, **ok(a=4)), {"op": "run"},
    ])
    case("ret values with special floats", [tk(now=1.0, kinds={"a": False}, ret={"providers": {"x": {"v": float("nan"), "w": float("inf"), "n": -0.0, "big": 2 ** 70}}}), {"op": "run"}])

    norm = []
    for v in NORM:
        norm.append({"in": v, "want": up.normalize_mode(v)})

    # due() doğrudan
    dues = []
    for kinds, now, per in [
        ({"a": True, "b": False, "c": True}, 3600.0, {"a": 1800.0, "c": 1800.1}),
        ({"a": True}, 1800.0, {"a": 0.0}), ({"a": True}, 1799.9999999, {"a": 0.0}),
        ({"a": True}, 0.0, {"a": 1800.0}), ({"a": True}, 5.0, {"a": 1000, "b": 1}),
        ({}, 5.0, {}), ({"a": False}, 5.0, {"a": 9e9}), ({"a": True}, -1.0, {"a": -2000.0}), ({"a": True}, -1.0, {"a": -1801.0}),
        ({"a": True}, 1e300, {"a": 1e299}), ({"a": True}, float("nan"), {"a": 0.0}), ({"a": True}, float("inf"), {"a": float("inf")}),
        ({"a": True}, 1800.5, {"a": 0.5}),
    ]:
        dues.append({"kinds": kinds, "now": now, "per_at": per, "want": sorted(up.due(kinds, now, per))})

    env.dump(os.path.join(HERE, "../fixtures/usage_poll.json"), {"clock": CLOCK, "cases": cases, "norm": norm, "due": dues})
    print("ok", len(cases), "cases", len(norm), "norm", len(dues), "due")


main()
