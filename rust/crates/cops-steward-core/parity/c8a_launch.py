#!/usr/bin/env python3
"""C8a dilimi `launch`: `py/claudeops/commands/web_steward.py`nin başlatma kapıları ve geri çekilmesi, GERÇEK Python'dan.

Gerçek işlevler çağrılır: `_launch_kwargs`, `_model_endpoint_mismatch`, `_api_blocked`, `_start_backoff_remaining`,
`_start_backoff_note` (`_START_FAILS` her vektörde sıfırlanır). G/Ç sahteleri: `_last_launch` (kayıt sabit), `_project_cli`
(değer sabit, ÇAĞRILIP ÇAĞRILMADIĞI kaydedilir: `pcli_called`), `settings_mod.load_settings` (yalnız
`anthropic_api_block_until`). `py/tests` sahneleri (`test_steward_launch_cli`, `test_api_block_gate`,
`test_steward_start_backoff`) `inst._shared` sahtesiyle GERÇEK `_last_launch` zincirinden geçer; sonuç sabit-kayıt yoluyla
da aynı olmalı (üretici doğrular). `_launch_kwargs`ın `model`/`effort` parametreleri gövdede kullanılmaz: her vektörde iki
farklı değerle çağrılıp sonucun aynı olduğu doğrulanır.

Vektörler: `_launch_kwargs` args `{rec, project_cli}`, ret `{out, pcli_called}`; `_model_endpoint_mismatch` args `{name, rec}`;
`_api_blocked` args `{name, until, today, rec}` (`today` hep dolu: Python `today=""`ı saate çevirir, çağıranın işi);
`_start_backoff` args `{ops}` = `["note", ad, ok, now]` | `["rem", ad, now]` | `["seed", ad, n, at]` (doğrudan durum yazımı:
`n<=0` dalı), ret = `rem` sonuçları sırayla. Taşınmayan: `_last_launch` istisna dalı (`None` döner), `now=None` (`time.time()`),
`rec` dict olmayan `_launch_kwargs` (Python AttributeError; `_last_launch` dict garantiler). Dal kapsamı eksikse kırmızı çıkar.
Kullanım: `python3 parity/c8a_launch.py` (`-I` değil: `web_steward` içe aktarımı kullanıcı site-paketindeki `websockets`i ister).
"""
import collections, copy, gzip, json, os, random, sys
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
ENVDIR = env.isolate()
sys.path.insert(0, os.path.join(env.PY, "tests"))
from claudeops import instances as inst  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

PREFIX = "web_steward."
OWN = ["launch_consts", "_launch_kwargs", "_model_endpoint_mismatch", "_api_blocked", "_start_backoff"]
LIMIT = {"_launch_kwargs": 4000, "_model_endpoint_mismatch": 3000, "_api_blocked": 3000, "_start_backoff": 1500}
OUT, SEEN, STATS = {}, set(), collections.Counter()
REAL_LAST_LAUNCH = ws._last_launch      # sahtelenmeden ÖNCE (py/tests sahneleri gerçek zincirden geçer)
CUR = {"rec": None, "pcli": "claude", "until": None, "calls": 0}


def add(name, args, fn):
    assert name in OWN, name
    before = json.loads(json.dumps(args, allow_nan=False))
    try:
        ret = fn()
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)[:300]}
    assert args == before or name == "_start_backoff", "Python argümanı değiştirdi"
    line = json.dumps({"args": before, "ret": ret, "now": 0}, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


def _pcli(name):
    CUR["calls"] += 1
    return CUR["pcli"]


ws._last_launch = lambda name: copy.deepcopy(CUR["rec"])
ws._project_cli = _pcli
ws.settings_mod.load_settings = lambda: {"anthropic_api_block_until": CUR["until"]}


# ── sabitler ──
add("launch_consts", {}, lambda: {"DEFAULT_CLI": ws.DEFAULT_CLI, "STEPS": list(ws._START_BACKOFF_STEPS)})
STATS["consts"] += 1


# ── _launch_kwargs ──
def launch(rec, pcli="claude"):
    CUR.update(rec=rec, pcli=pcli, calls=0)

    def run():
        a = ws._launch_kwargs("kod", "sonnet", "medium")
        calls = CUR["calls"]
        CUR["calls"] = 0
        b = ws._launch_kwargs("kod2", "zzz", "max")
        assert a == b, ("model/effort gövdede kullanılıyor", rec, a, b)
        return {"out": a, "pcli_called": calls > 0}
    r = add("_launch_kwargs", {"rec": rec, "project_cli": pcli}, run)
    out = r["out"]
    c = (rec or {}).get("cli") if isinstance(rec, dict) else None
    STATS["l:none"] += rec is None
    STATS["l:empty"] += rec == {}
    STATS["l:nonmatch"] += rec is not None and out == {} and not r["pcli_called"]
    STATS["l:pcli_called"] += r["pcli_called"]
    STATS["l:pcli_not_called"] += not r["pcli_called"]
    STATS["l:claude_short"] += r["pcli_called"] and out == {}
    STATS["l:claude_pcli_differs"] += r["pcli_called"] and out == {"cli": "claude"}
    STATS["l:claude_opts"] += c == "claude" and "cli_opts" in out
    STATS["l:ucli"] += c == "ucli" and out.get("cli") == "ucli"
    STATS["l:ucli_model"] += "model" in out
    STATS["l:ucli_effort"] += "effort" in out
    STATS["l:perm"] += "permission_mode" in out
    STATS["l:perm_nonstr"] += isinstance(isinstance(rec, dict) and rec.get("permission_mode"), (int, float, list, dict)) and "permission_mode" in out
    STATS["l:model_nonstr"] += "model" in out and not isinstance(rec.get("model"), str)
    STATS["l:opts_empty_ucli"] += c == "ucli" and rec.get("cli_opts") == {} and "cli_opts" not in out
    STATS["l:opts_nondict_ucli"] += c == "ucli" and "cli_opts" in rec and not isinstance(rec["cli_opts"], dict) and "cli_opts" not in out
    return r


UOPTS = {"service": "claude", "max_cost_usd": 3}
UREC = {"cli": "ucli", "model": "claude-sonnet-5-5", "effort": "medium", "cli_opts": UOPTS, "blueprint": "kod",
        "created_at": 10, "last_started_at": 20}


def scene(recs, name, pcli="claude"):
    """`py/tests` sahnesi: `inst._shared` sahtesiyle GERÇEK `_last_launch` + `_launch_kwargs` zinciri; sabit-kayıt yoluyla eşleşmeli."""
    with mock.patch.object(inst, "_shared", lambda: dict(copy.deepcopy(recs))):
        rec = REAL_LAST_LAUNCH(name)
        with mock.patch.object(ws, "_last_launch", REAL_LAST_LAUNCH), mock.patch.object(ws, "_project_cli", lambda n: pcli):
            real = ws._launch_kwargs(name, "sonnet", "medium")
    r = launch(rec, pcli)
    assert r["out"] == real, (recs, name, real, r)
    return rec



for recs, name, pcli in [
    ({}, "kod", "claude"), ({"kod": UREC}, "kod", "claude"), ({"kod": dict(UREC, permission_mode="allow-edit")}, "kod", "claude"),
    ({"kod": {"cli": "claude", "model": "sonnet", "permission_mode": "auto"}}, "kod", "claude"),
    ({"p": {"cli": "claude", "model": "sonnet"}}, "p", "claude"), ({"p": {"cli": "claude"}}, "p", "ucli"),
    ({"p": {"cli": "claude"}}, "p", "agy"), ({"p": {"cli": "claude", "cli_opts": {}}}, "p", "claude"),
    ({"kod20261101": dict(UREC, cli="claude", cli_opts=None, last_started_at=5), "kod20261103": dict(UREC, last_started_at=99),
      "kod20261104": dict(UREC, last_started_at=500, forgotten=True, model="zzz")}, "kod", "claude"),
    ({"vc20260929_1": {"cli": "agy", "blueprint": "vc", "last_started_at": 9}, "vc": {"cli": "claude", "model": "x"}}, "vc", "claude"),
    ({"vc20260929_1": {"cli": "agy", "blueprint": "vc", "last_started_at": 9}}, "vc", "claude"),
    ({"kod": dict(UREC, forgotten=True)}, "kod", "claude"), ({"kod": {"cli": "zzz"}}, "kod", "claude"),
    ({"kod": {"cli": "codex", "model": "gpt", "cli_opts": {"a": 1}}}, "kod", "claude"),
]:
    scene(recs, name, pcli)

# ── elle kenarlar ──
launch(None)
launch(None, "ucli")
launch({})
for c in ["agy", "codex", "copilot", "zzz", "", None, 0, 1, True, False, 1.0, ["ucli"], {"a": 1}, "UCLI", "Claude", " ucli"]:
    launch({"cli": c, "model": "m", "cli_opts": {"service": "claude"}})
    launch({"cli": c})
launch({"model": "m"})
for pcli in ["claude", "ucli", "agy", "codex", "copilot", "", "Claude"]:
    launch({"cli": "claude"}, pcli)
    launch({"cli": "claude", "cli_opts": {}}, pcli)
    launch({"cli": "claude", "cli_opts": None, "model": "sonnet", "effort": "high", "permission_mode": "auto"}, pcli)
    launch({"cli": "claude", "cli_opts": {"service": "x"}, "model": "sonnet"}, pcli)
    launch({"cli": "claude", "cli_opts": [1], "permission_mode": "plan"}, pcli)
    launch({"cli": "claude", "cli_opts": "str"}, pcli)
    launch({"cli": "ucli"}, pcli)
launch({"cli": "ucli", "cli_opts": {}})
launch({"cli": "ucli", "cli_opts": []})
launch({"cli": "ucli", "cli_opts": "x", "model": "m"})
launch({"cli": "ucli", "cli_opts": {"a": {"b": [1, 2.5, None, True]}}, "model": "m", "effort": "high"})
for v in [None, "", 0, 0.0, -0.0, False, [], {}, "x", "it's", 'say "hi"', "çağrı ı İ", 1, -3, 2, 1.0, 2.5, 1e16, 1e-5, 123456789.123,
          0.1, True, ["a"], [1, "b'c", None], {"k": 1}, {"z": [1, {"a": "b"}], "a": 1.5}, "a\nb", "\t", "\\", "\x00", "💥"]:
    for key in ("permission_mode", "model", "effort"):
        launch({"cli": "ucli", "cli_opts": {"service": "claude"}, key: v})
        launch({"cli": "claude", "cli_opts": {"service": "claude"}, key: v})
        launch({"cli": "claude", key: v}, "ucli")

CLIS = ["ucli", "ucli", "claude", "claude", "agy", "codex", "copilot", None, 1, True, ["ucli"], "UCLI"]
OPTS = [None, None, {}, {"service": "claude"}, {"service": "evren"}, {"endpoint": "https://api.anthropic.com"}, {"url": "x"},
        {"a": 1}, {"max_cost_usd": 3.5}, "str", ["claude"], 5, True, {"service": None}, {"service": ""}, {"nested": {"x": [1, 2]}}]
VALS = [None, "", "x", "claude-sonnet-5-5", "Claude-X", "CLAUDE", "glm-5.3", "sonnet", 0, 1, 2.5, 1.0, True, False, ["a"], {"k": 1},
        "çağrı", "İ", "high", "allow-edit", "auto"]
PCLI = ["claude", "ucli", "agy", "", "codex"]


def rnd_rec(r):
    rec = {}
    if r.random() < 0.95:
        rec["cli"] = r.choice(CLIS)
    if r.random() < 0.6:
        rec["cli_opts"] = r.choice(OPTS)
    for k in ("permission_mode", "model", "effort"):
        if r.random() < 0.6:
            rec[k] = r.choice(VALS)
    for k in ("blueprint", "created_at", "forgotten", "last_started_at"):
        if r.random() < 0.2:
            rec[k] = r.choice(VALS)
    return rec


r = random.Random(20261213)
for i in range(3000):
    launch(r.choice([rnd_rec(r), rnd_rec(r), rnd_rec(r), None, {}]), r.choice(PCLI))


# ── _model_endpoint_mismatch ──
def mismatch(name, rec):
    CUR["rec"] = rec
    res = add("_model_endpoint_mismatch", {"name": name, "rec": rec}, lambda: ws._model_endpoint_mismatch(name))
    STATS["m:none"] += res is None and rec is None
    STATS["m:empty"] += res is None and rec == {}
    STATS["m:notucli"] += res is None and isinstance(rec, dict) and bool(rec) and rec.get("cli") != "ucli"
    STATS["m:nonclaude"] += res is None and isinstance(rec, dict) and rec.get("cli") == "ucli" and not str(rec.get("model") or "").lower().startswith("claude")
    STATS["m:hit"] += res is not None
    STATS["m:compat"] += res is None and isinstance(rec, dict) and rec.get("cli") == "ucli" and str(rec.get("model") or "").lower().startswith("claude")
    STATS["m:nondict"] += res is None and rec is not None and not isinstance(rec, dict) and bool(rec)
    return res


for name, rec in [("danisppr", {"cli": "ucli", "model": "claude-sonnet-5-5", "cli_opts": None}),
                  ("x", {"cli": "ucli", "model": "glm-5.3", "cli_opts": None}),
                  ("x", dict(UOPTS and {"cli": "ucli", "cli_opts": {"service": "claude"}}, model="claude-sonnet-5-5")),
                  ("p", None), ("p", {}), ("p", []), ("p", [1]), ("p", "x"), ("p", ""), ("p", 5), ("p", True),
                  ("p", {"cli": "claude", "model": "claude-x"}), ("çağrı", {"cli": "ucli", "model": "claude-ü", "cli_opts": {"a": "b"}}),
                  ("p", {"cli": "ucli", "model": "CLAUDE-sonnet", "cli_opts": {}}), ("p", {"cli": "ucli", "model": "Claude", "cli_opts": {"url": "ANTHROPIC"}}),
                  ("p", {"cli": "ucli", "model": " claude"}), ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"base_url": "https://x/claude"}}),
                  ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"endpoint": "http://anthropic.local"}}),
                  ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"service": "evren", "url": "claude"}}),
                  ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"other": "claude"}}),
                  ("p", {"cli": "ucli", "model": "claude", "cli_opts": ["claude"]}), ("p", {"cli": "ucli", "model": "claude", "cli_opts": "claude"}),
                  ("p", {"cli": "ucli", "model": ["claude"]}), ("p", {"cli": "ucli", "model": 5}), ("p", {"cli": "ucli", "model": {"claude": 1}}),
                  ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"service": 5, "endpoint": ["x"]}}),
                  ("p'q", {"cli": "ucli", "model": "claude-'x'"}), ("p", {"cli": "ucli", "model": "claudeİ"}),
                  ("p", {"cli": "ucli", "model": "ＣＬＡＵＤＥ"}), ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"service": "CLAUDE"}}),
                  ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"service": "İANTHROPİC"}}),
                  ("p", {"cli": "ucli", "model": "claude", "cli_opts": {"service": "ANTHROPİC"}})]:
    mismatch(name, rec)
for i in range(3000):
    mismatch(r.choice(["p", "çağrı", "danisppr", ""]), r.choice([rnd_rec(r), rnd_rec(r),
             {"cli": "ucli", "model": r.choice(["claude-a", "Claude-B", "x", "glm", None, "", 1, "claude"]),
              "cli_opts": r.choice(OPTS)}, None, {}]))


# ── _api_blocked ──
def blocked(name, until, today, rec):
    CUR.update(rec=rec, until=until)
    res = add("_api_blocked", {"name": name, "until": until, "today": today, "rec": rec},
              lambda: ws._api_blocked(name, today=today))
    STATS["b:until_empty"] += res is None and not until
    STATS["b:until_ws"] += res is None and isinstance(until, str) and until != "" and until.strip() == ""
    STATS["b:until_past"] += res is None and isinstance(until, str) and until.strip() != "" and today >= until.strip()
    STATS["b:until_equal"] += isinstance(until, str) and today == until.strip() and res is None
    STATS["b:rec_none"] += res is None and not rec and bool(until) and (not isinstance(until, str) or today < until.strip())
    STATS["b:notucli"] += res is None and isinstance(rec, dict) and bool(rec) and rec.get("cli") != "ucli" and today < str(until or "").strip()
    STATS["b:blocked"] += res is not None
    STATS["b:until_nonstr"] += res is not None and not isinstance(until, str)
    STATS["b:until_stripped"] += res is not None and until != until.strip() if isinstance(until, str) else False
    STATS["b:ucli_not_anthropic"] += res is None and isinstance(rec, dict) and rec.get("cli") == "ucli" and today < str(until or "").strip()
    STATS["b:nondict"] += res is None and rec is not None and not isinstance(rec, dict) and bool(rec) and bool(until) and today < str(until).strip()
    return res


A = {"cli": "ucli", "cli_opts": {"service": "claude"}}
for until in ["2026-11-09", " 2026-11-09 ", "\t2026-11-09\n", "", "  ", None, 0, 5, "5", ["2026-12-31"], 20261109, 2026.5, True, False,
              "2027-01-01", "2026-11-06", "2026-11-05", "9999-99-99", "abc", "çağrı", "2026-11-09 ", "　x　"]:
    for today in ["2026-11-06", "2026-11-09", "2026-11-10", "2026-12-13", "0000-00-00", "x"]:
        for rec in [A, None, {}, {"cli": "claude"}, {"cli": "ucli", "cli_opts": {"service": "evren"}}, {"cli": "ucli"},
                    {"cli": "ucli", "cli_opts": {"endpoint": "https://api.anthropic.com"}}, [1], "x",
                    {"cli": "ucli", "cli_opts": ["claude"]}, {"cli": "ucli", "cli_opts": {"service": ["claude"]}}]:
            blocked("cli", until, today, rec)
for i in range(2500):
    blocked(r.choice(["cli", "çağrı", "p'q"]),
            r.choice(["2026-11-09", " 2026-12-20 ", "2027-01-01", "", None, 5, "x", "2026-12-13"]),
            r.choice(["2026-12-12", "2026-12-13", "2026-12-14", "2026-11-06"]),
            r.choice([rnd_rec(r), rnd_rec(r), dict(A, cli_opts=r.choice(OPTS)), None, {}]))


# ── geri çekilme ──
def backoff(ops):
    def run():
        ws._START_FAILS.clear()
        out = []
        for op in ops:
            if op[0] == "note":
                ws._start_backoff_note(op[1], op[2], now=op[3])
            elif op[0] == "rem":
                out.append(ws._start_backoff_remaining(op[1], op[2]))
            else:
                ws._START_FAILS[op[1]] = (op[2], op[3])
        return out
    res = add("_start_backoff", {"ops": ops}, run)
    ws._START_FAILS.clear()
    return res


def hist(ops):
    """Her adımdan sonra kalan süreyi de ölçen izleme: başarısızlık sayısı ve zaman bu işlemlerden gelir."""
    return backoff(ops)


T0 = 1000.0
steps = (600.0, 3600.0, 21600.0)
for ops in [
    [["rem", "p", T0]],
    [["note", "p", False, T0], ["rem", "p", T0 + 100], ["note", "p", False, 2000.0], ["rem", "p", 2000.0],
     ["note", "p", False, 3000.0], ["note", "p", False, 4000.0], ["rem", "p", 4000.0], ["note", "p", True, 0.0], ["rem", "p", 4000.0]],
]:
    hist(ops)
STATS["k:test_scene"] += 1
for n in range(1, 7):
    ops = [["note", "p", False, T0 + i] for i in range(n)]
    last = T0 + n - 1
    step = steps[min(n, 3) - 1]
    for dt in [0, 1, 599, 600, 601, 3599, 3600, 3601, 21599, 21600, 21601, 99999, -5, 0.5]:
        hist(ops + [["rem", "p", last + dt], ["rem", "q", last + dt]])
    hist(ops + [["rem", "p", last + step], ["rem", "p", last + step - 0.25], ["rem", "p", last + step + 0.25]])
    STATS[f"k:n{n}"] += 1
hist([["note", "p", False, 0], ["rem", "p", 0], ["rem", "p", 600], ["rem", "p", 599.5]])
hist([["note", "p", False, 0.0], ["rem", "p", 0.0], ["rem", "p", 1e12]])
hist([["note", "p", False, -50.5], ["rem", "p", -50.5], ["rem", "p", 0]])
hist([["note", "p", False, 1e9 + 0.123], ["rem", "p", 1e9 + 0.123], ["rem", "p", 1e9 + 300.7]])
hist([["note", "p", False, 10], ["note", "p", True, 0], ["note", "p", True, 0], ["rem", "p", 10], ["note", "p", False, 20], ["rem", "p", 20]])
hist([["note", "a", False, 1], ["note", "b", False, 1], ["note", "b", False, 2], ["note", "a", True, 0], ["rem", "a", 3], ["rem", "b", 3]])
hist([["note", "çağrı", False, 5], ["rem", "çağrı", 5], ["rem", "Çağrı", 5], ["rem", "", 5], ["note", "", False, 5], ["rem", "", 5]])
for n in (0, -1, -5, 1, 2, 3, 4, 10):
    hist([["seed", "p", n, 100.0], ["rem", "p", 100.0], ["rem", "p", 5000.0]])
hist([["seed", "p", 0, 1e12], ["rem", "p", 0.0], ["seed", "p", 2, 1e12], ["rem", "p", 0.0], ["rem", "p", 1e12]])
STATS["k:seeded"] += 1
for i in range(1200):
    names = ["p", "q", "çağrı", ""]
    ops, now = [], r.choice([0.0, 100.0, 1.7e9, 1234.5678])
    for _ in range(r.randint(1, 14)):
        k = r.random()
        if k < 0.45:
            ops.append(["note", r.choice(names), r.random() < 0.15, now])
            now += r.choice([0, 1, 59.5, 300, 600, 3600, 7200.25])
        elif k < 0.95:
            ops.append(["rem", r.choice(names), now + r.choice([-10, 0, 1, 599, 600, 3000, 3600, 21600, 30000, 1e6]) + r.random() * r.choice([0, 1])])
        else:
            ops.append(["seed", r.choice(names), r.choice([0, 1, 2, 3, 4, 9, -2]), now])
    hist(ops)

# ── kapsam: her vektör dizisinden dal sayıları ──
for line in OUT["_start_backoff"]:
    pass
res_all = [json.loads(x) for x in OUT["_start_backoff"]]
STATS["k:rem_zero_unknown"] += any(0.0 in x["ret"] for x in res_all)
STATS["k:rem_positive"] += any(any(v > 0 for v in x["ret"]) for x in res_all)
STATS["k:rem_21600_cap"] += any(any(abs(v - 21600.0) < 1e-9 for v in x["ret"]) for x in res_all)
STATS["k:rem_3600"] += any(3600.0 in x["ret"] for x in res_all)
STATS["k:rem_600"] += any(any(abs(v - 600.0) < 1e-9 for v in x["ret"]) for x in res_all)

need = ["consts", "l:none", "l:empty", "l:nonmatch", "l:pcli_called", "l:pcli_not_called", "l:claude_short", "l:claude_pcli_differs",
        "l:claude_opts", "l:ucli", "l:ucli_model", "l:ucli_effort", "l:perm", "l:perm_nonstr", "l:model_nonstr", "l:opts_empty_ucli",
        "l:opts_nondict_ucli", "m:none", "m:empty", "m:notucli", "m:nonclaude", "m:hit", "m:compat", "m:nondict",
        "b:until_empty", "b:until_ws", "b:until_past", "b:until_equal", "b:rec_none", "b:notucli", "b:blocked", "b:until_nonstr",
        "b:until_stripped", "b:ucli_not_anthropic", "b:nondict", "k:test_scene", "k:n1", "k:n2", "k:n3", "k:n4", "k:n6", "k:seeded",
        "k:rem_zero_unknown", "k:rem_positive", "k:rem_21600_cap", "k:rem_3600", "k:rem_600"]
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
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw, \
            gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in rows).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
