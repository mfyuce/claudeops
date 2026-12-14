#!/usr/bin/env python3
"""C7 kalanı: `fixtures/model_freshness.json` = Python `model_freshness` (gerçek işlevler): `_is_due`, `_fetch_live_models`, `_run_check_once`
ve `_loop`un bir turu. Ağ/claude YOK: `subprocess.run` ve `_fetch_live_models` taklit, saat sanal (`datetime.now`), her vaka kendi durum dizininde.
Kayıt: dönüş/istisna `repr`, alt süreç çağrıları, yazılan `claude_models.json` BAYTLARI, durum belgesi (db kipinde DB), `diag.log` (ts'siz).
Kullanım: `PYTHONHASHSEED=0 python3 -B parity/model_freshness_golden.py`."""
import datetime as real_dt, json, os, shutil, sys, types
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import env  # noqa: E402
ROOT = env.isolate()
from claudeops import model_freshness as mf, paths, statedocs  # noqa: E402
from claudeops.atomic_json import atomic_write_json  # noqa: E402

EPOCH = real_dt.datetime(1970, 1, 1)
BASE_NOW = "2026-03-05T10:00:00"
_n = [0]


def micros(dt):
    return (dt - EPOCH) // real_dt.timedelta(microseconds=1)


def set_clock(iso):
    now = real_dt.datetime.fromisoformat(iso)

    class FD(real_dt.datetime):
        @classmethod
        def now(cls, tz=None):
            return now
    mf.datetime = types.SimpleNamespace(datetime=FD, timedelta=real_dt.timedelta)
    return micros(now)


class Stop(BaseException):
    pass


def new_dir(backend):
    _n[0] += 1
    d = os.path.join(ROOT, f"case{_n[0]}")
    os.makedirs(d)
    paths.CLAUDEOPS_DIR = d
    mf.CLAUDE_MODELS_JSON = os.path.join(d, "claude_models.json")
    os.environ["CLAUDEOPS_DIAG_LOG"] = os.path.join(d, "diag.log")
    os.environ["CLAUDEOPS_STORE_BACKEND"] = backend
    statedocs._SYNCED.clear()
    statedocs._DIRTY.clear()
    return d


def setup_state(case):
    st = case.get("state")
    if "raw" in case:
        with open(mf.CLAUDE_MODELS_JSON, "w", encoding="utf-8") as f:
            f.write(case["raw"])
    elif st is not None:
        statedocs.write_json("claude_models", mf.CLAUDE_MODELS_JSON, st, writer=atomic_write_json)
    # kurulum günlüğü sonucu kirletmesin
    for p in (os.environ["CLAUDEOPS_DIAG_LOG"],):
        if os.path.exists(p):
            os.remove(p)


def observe(extra):
    out = dict(extra)
    p = mf.CLAUDE_MODELS_JSON
    out["file"] = open(p, encoding="utf-8").read() if os.path.exists(p) else None
    out["doc"] = statedocs.read_json("claude_models", p, None)
    lines = []
    dp = os.environ["CLAUDEOPS_DIAG_LOG"]
    if os.path.exists(dp):
        for ln in open(dp, encoding="utf-8").read().splitlines():
            e = json.loads(ln)
            e.pop("ts", None)
            lines.append(e)
    out["diag"] = lines
    return out


def run_is_due(case):
    new_dir("files")
    set_clock(case["now"])
    try:
        return {"ret": mf._is_due(env.dec(case["state"]))}
    except Exception as e:
        return {"exc": repr(e)}


def run_fetch(case):
    new_dir("files")
    set_clock(BASE_NOW)
    calls = []
    spec = case["runner"]

    def fake_run(argv, **kw):
        calls.append({"argv": argv, "capture_output": kw.get("capture_output"), "text": kw.get("text"),
                      "timeout": kw.get("timeout"), "cwd": kw.get("cwd")})
        if spec["kind"] == "exc":
            raise OSError("claude yok")
        return types.SimpleNamespace(returncode=spec["code"], stdout=spec["stdout"], stderr="")
    mf.subprocess = types.SimpleNamespace(run=fake_run)
    mf.resolved_binary = lambda name: "/opt/bin/" + name
    mf.REPO_DIR = "/srv/repo"
    ret = mf._fetch_live_models()
    return {"ret": ret, "calls": calls}


def run_check(case, via_loop):
    new_dir(case.get("backend", "files"))
    setup_state(case)
    nm = set_clock(case.get("now", BASE_NOW))
    live = case.get("live")
    fetches = []

    def fake_fetch():
        fetches.append(1)
        if live == "exc":
            raise OSError("x")
        return env.dec(live)
    mf._fetch_live_models = fake_fetch
    exc = None
    if via_loop:
        def sleep(_):
            raise Stop()
        mf.time = types.SimpleNamespace(sleep=sleep)
        try:
            mf._loop()
        except Stop:
            pass
    else:
        try:
            mf._run_check_once()
        except Exception as e:
            exc = repr(e)
    return observe({"exc": exc, "fetches": len(fetches)})


IDS = {"sonnet": "claude-sonnet-5-0", "opus": "claude-opus-5-0", "haiku": "claude-haiku-5-0", "fable": "claude-fable-5-0"}


def main():
    isos = [
        "2026-03-04T10:00:00", "2026-03-04T10:00:01", "2026-03-04T09:59:59", "2026-03-04T10:00:00.000001", "2026-03-04T09:59:59.999999",
        "2026-03-05T10:00:00", "2026-03-06T10:00:00", "2026-03-04 10:00:00", "2026-03-04", "2026-03-04T10", "2026-03-04T10:00", "2026-03-04T10:00:00.5",
        "2026-03-04T10:00:00.123", "2026-03-04T10:00:00.123456", "2026-03-04T10:00:00.12", "2026-03-04T10:00:00.1234", "2026-03-04T10.5", "2026-03-04T10.123456",
        "2026-03-04T10:00:00+03:00", "2026-03-04T10:00:00-05:00", "2026-03-04T10:00:00+00:00", "2026-03-04T10:00:00+03:00:30", "2026-03-04T10:00:00+03:00:30.123456",
        "2026-03-04T10:00:00+03", "2026-03-04T10:00:00+0300", "2026-03-04T10:00:00+99:00", "2026-03-04T10:00:00+24:00", "2026-03-04T10:00:00+23:59", "2026-03-04T10:00:00Z",
        "2026-03-04T10:00:00+03:00:30.12", "2026-03-04T10:00:00-00:00", "2026-03-04T10+03:00", "2026-03-04T10:00+03:00",
        "2026-3-4", "20260304", "2026-03-04T", "2026-03-04T10:00:00:", "2026-02-30T00:00:00", "2026-02-29", "2024-02-29T23:59:59", "0000-01-01", "0001-01-01", "9999-12-31T23:59:59",
        "2026-03-04T24:00:00", "2026-03-04T23:60", "2026-03-04T23:59:60", "2026-13-01", "2026-00-10", "2026-03-00",
        " 2026-03-04T10:00:00", "2026-03-04T10:00:00 ", "2026-03-04T10:00:00\n", "2026-03-04t10:00:00", "2026-03-04X10:00:00", "2026-03-04ç10:00:00", "2026-03-04€10:00:00",
        "2026-03-04\U0001f60010:00:00", "2026-03-04ب10:00:00", "2026-03-04ç", "2026-03-04€", "2026-03-04\U0001f600", "٢٠٢٦-03-04",
        "", "x", "garbage", "2026", "2026-03", "2026-03-04T10:00:00.", "2026-03-04T10:00:00.1234567", "2026-03-04T1:00:00", "2026-03-04T10:0:00", "2026-03-04T10:00:0",
        "2026-03-04T10;00;00", "2026-03-04T10:00:00,123", "2026-03-04T10:00:00.123+03:00", "2026-03-04T10:00:00.123456-03:00", "2026-03-04T10:00:00.123-03:00",
        "2026-03-04T10-03:00", "2026-03-04T10:00:00-0", "2026-03-04T-10:00", "2026-03-04T10:00:00++03:00", "2026-03-04T10:00:00+03:00 ", "2026W101", "2026-W10-1",
        "2026-03-04T10:00:00.000", "2026-03-04T10:00:00.999999",
    ]
    due_cases = []
    for s in isos:
        due_cases.append({"state": {"checked_at": s}, "now": BASE_NOW})
    odd = [None, 0, 0.0, "", [], {}, False, True, 5, 1.5, -1, ["2026-03-04T10:00:00"], {"a": 1}, 10 ** 30]
    for v in odd:
        due_cases.append({"state": {"checked_at": v}, "now": BASE_NOW})
    due_cases += [{"state": {}, "now": BASE_NOW}, {"state": {"models": {}}, "now": BASE_NOW}, {"state": {"checked_at": "2026-03-04T10:00:00"}, "now": "2026-03-05T09:59:59.999999"},
                  {"state": {"checked_at": "2026-03-04T10:00:00"}, "now": "2026-03-05T10:00:00"}, {"state": {"checked_at": "2026-03-04T10:00:00"}, "now": "2026-03-05T10:00:00.000001"},
                  {"state": {"checked_at": "2026-03-04T10:00:00.250000"}, "now": "2026-03-05T10:00:00.249999"}, {"state": {"checked_at": "2026-03-04T10:00:00.250000"}, "now": "2026-03-05T10:00:00.250000"},
                  {"state": {"checked_at": "1970-01-01T00:00:00"}, "now": "2026-03-05T10:00:00"}, {"state": {"checked_at": "0001-01-01T00:00:00"}, "now": "2026-03-05T10:00:00"},
                  {"state": {"checked_at": "2026-03-05T10:00:00"}, "now": "2026-03-01T00:00:00"}, {"state": {"checked_at": "2024-02-29T12:00:00"}, "now": "2024-03-01T12:00:00"}]
    for c in due_cases:
        c["want"] = run_is_due(c)
        c["now_micros"] = micros(real_dt.datetime.fromisoformat(c["now"]))

    outs = [
        '{"sonnet":"claude-sonnet-5-0","opus":"claude-opus-5-0"}', 'Here:\n```json\n{"a":"b"}\n```', 'prose {"a": 1} more {"b": 2} tail', "{}", "[]", '{"a":', "",
        "   \n", "} {", '{"a":"x"}}', "no braces", '{"a":NaN}', '{"a":1}\n\n', ' {"a":1} ', '{"a":{"b":1}}', '{\n"a":"b"\n}', '{"a":1,"a":2}', '{"a":123456789012345678901234567890}',
        '"{"a":1}"', '{"a":"\\u00fc"}', '[{"a":1}]', '{"sonnet":null}', '{"a":1e400}', "{'a':1}", '{"a":1} {', '{ {"a":1}', "x}{", '{"é":"ü"}', '{"a":-0.0}',
    ]
    fetch_cases = []
    for o in outs:
        fetch_cases.append({"runner": {"kind": "ok", "code": 0, "stdout": o}})
    fetch_cases += [{"runner": {"kind": "ok", "code": 1, "stdout": '{"a":1}'}}, {"runner": {"kind": "ok", "code": -9, "stdout": '{"a":1}'}}, {"runner": {"kind": "exc"}}]
    for c in fetch_cases:
        c["want"] = run_fetch(c)

    def prev(models, checked="2026-03-01T00:00:00", **extra):
        d = {"checked_at": checked, "models": models}
        d.update(extra)
        return d

    full = dict(IDS)
    cases = []

    def chk(name, **kw):
        c = {"name": name, **kw}
        c["want_check"] = run_check(c, False)
        c["want_loop"] = run_check(c, True)
        c["now_micros"] = micros(real_dt.datetime.fromisoformat(c.get("now", BASE_NOW)))
        cases.append(c)

    chk("fresh: no state", live=full)
    chk("fetch fails (None)", live=None)
    chk("fetch fails keeps old state", live=None, state=prev({"claude-sonnet-4": "enabled"}))
    chk("fetch empty dict", live={})
    chk("hallucinated prefixes only", live={"sonnet": "gpt-4", "opus": "claude-sonnet-5", "haiku": "", "fable": "claude-fable"}, state=prev({"claude-opus-4": "enabled"}))
    chk("one valid among invalid", live={"sonnet": "claude-sonnet-5-1", "opus": 5, "haiku": None, "fable": ["claude-fable-9"]}, state=prev({"claude-sonnet-4": "enabled"}))
    chk("non-str and extra keys", live={"x": "claude-sonnet-9", "sonnet": {"a": 1}, "opus": "claude-opus-7"})
    chk("only wrong keys", live={"sonnet-4": "claude-sonnet-4"})
    chk("no change", live=full, state=prev(dict.fromkeys(full.values(), "enabled")), now="2026-03-05T10:00:00")
    chk("newly enabled", live=full, state=prev({"claude-sonnet-4-0": "enabled", "claude-sonnet-5-0": "enabled"}))
    chk("newly disabled only", live={"sonnet": "claude-sonnet-5-0"}, state=prev({"claude-sonnet-5-0": "enabled", "claude-opus-4": "enabled"}))
    chk("disabled returns", live={"sonnet": "claude-sonnet-5-0"}, state=prev({"claude-sonnet-5-0": "disabled"}))
    chk("disabled stays disabled", live={"opus": "claude-opus-5-0"}, state=prev({"claude-sonnet-4": "disabled", "claude-opus-5-0": "enabled"}))
    chk("garbage state values", live={"sonnet": "claude-sonnet-5-0"}, state=prev({"a": None, "b": "weird", "c": 1, "d": True, "claude-sonnet-5-0": ["enabled"], "e": "ENABLED"}))
    chk("models null", live=full, state=prev(None))
    chk("models list", live=full, state=prev(["claude-sonnet-4"]))
    chk("models str", live=full, state=prev("x"))
    chk("models int", live=full, state=prev(5))
    chk("models float", live=full, state=prev(1.5))
    chk("models true", live=full, state=prev(True))
    chk("models empty dict", live=full, state=prev({}))
    chk("models missing", live=full, state={"checked_at": "2026-03-01T00:00:00"})
    chk("models missing bad checked", live=full, state={"x": 1})
    chk("extra keys dropped", live=full, state=prev({"claude-sonnet-4": "enabled"}, extra={"k": 1}, other=[1, 2]))
    chk("state is list", live=full, raw="[1,2]")
    chk("state corrupt", live=full, raw="{broken")
    chk("state empty file", live=full, raw="")
    chk("state null", live=full, raw="null")
    chk("sorted order mixed case unicode", live={"sonnet": "claude-sonnet-b", "opus": "claude-opus-é", "haiku": "claude-haiku-A", "fable": "claude-fable-中"},
        state=prev({"claude-sonnet-Z": "enabled", "claude-sonnet-a": "disabled", "claude-opus-1": "enabled", "z": "x", "é": "enabled", "\U0001f600": "enabled"}))
    chk("checked recent: loop skips", live=full, state=prev({"claude-sonnet-4": "enabled"}, checked="2026-03-05T09:00:00"))
    chk("checked exactly 24h: due", live=full, state=prev({"claude-sonnet-4": "enabled"}, checked="2026-03-04T10:00:00"))
    chk("checked 24h minus 1us: not due", live=full, state=prev({"claude-sonnet-4": "enabled"}, checked="2026-03-04T10:00:00.000001"))
    chk("checked bad: due", live=full, state=prev({"claude-sonnet-4": "enabled"}, checked="not a date"))
    chk("checked aware: loop crashes", live=full, state=prev({"claude-sonnet-4": "enabled"}, checked="2026-03-01T00:00:00+03:00"))
    chk("checked int: due", live=full, state={"checked_at": 5, "models": {}})
    chk("checked missing: due", live=full, state={"models": {"claude-sonnet-4": "enabled"}})
    chk("loop crash on models null", live=full, state=prev(None))
    chk("microsecond now truncated", live=full, now="2026-03-05T10:00:00.999999")
    chk("year 1000 formatting", live=full, now="1000-01-02T03:04:05")
    chk("db: fresh", live=full, backend="db")
    chk("db: prior state", live=full, backend="db", state=prev({"claude-sonnet-4": "enabled", "claude-opus-5-0": "enabled"}))
    chk("db: fetch fails", live=None, backend="db", state=prev({"claude-sonnet-4": "enabled"}))
    chk("db: models null crash", live=full, backend="db", state=prev(None))
    chk("db: corrupt file imports nothing", live=full, backend="db", raw="{broken")
    chk("dual: prior state", live=full, backend="dual", state=prev({"claude-sonnet-4": "enabled"}))
    chk("live with NaN in raw", live={"sonnet": "claude-sonnet-5-0", "weird": float("nan")})
    chk("live no valid with NaN raw", live={"weird": float("nan"), "big": 2 ** 70, "neg": -0.0})

    # Rust `Store::open` DB'yi OLUŞTURMAZ (şemayı Python kurar): boş Python deposunun dökümü, db/dual vakalarında Rust testi bunu yükler
    import sqlite3
    from claudeops import store as _store
    dbp = os.path.join(ROOT, "schema.db")
    st = _store.Store(dbp)
    st.close()
    conn = sqlite3.connect(dbp)
    schema = "\n".join(conn.iterdump())
    conn.close()
    env.dump(os.path.join(HERE, "../fixtures/model_freshness.json"), {"is_due": due_cases, "fetch": fetch_cases, "check": cases,
                                                                      "prompt": mf._CHECK_PROMPT, "db_schema": schema})
    print("ok", len(due_cases), "is_due", len(fetch_cases), "fetch", len(cases), "check")


main()
