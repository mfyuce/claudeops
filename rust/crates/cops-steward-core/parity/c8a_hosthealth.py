#!/usr/bin/env python3
"""C8a dilimi `hosthealth`: `py/claudeops/commands/web_steward.py`nin uzak host devre kesicisi, tick anlık görüntüsü, bayat host
yoklaması, kullanılabilirlik, taşıma hatası eşlemesi ve disk bekçisi, GERÇEK Python'dan.

Gerçek işlevler çağrılır: `_host_fresh`, `_backing_off`/`_clear_backoff`/`_remote_tick_done` (`_HOST_HEALTH` her zincirde tohumlanır,
`sw.log_event` sahte), `_remote_snapshot`, `_RemoteTick.refresh`, `_probe_stale_hosts` (`ws._remote` sahtesi: `status`/`probe`, `time.time`
sahte; `_HOST_HEALTH` ve `_RECOVERED_DOWN` tohumlu; ÇAĞRI GÜNLÜĞÜ kaydedilir), `_with_availability`, `_is_transport_error`,
`_remote_post` (`_remote.post` ve `diag_log` sahte), `disk_watch` (`shutil.disk_usage`, `time.strftime`, `ws.disk_top_dirs`, `notify_phone`,
`diag_log` sahte; `threading.Thread` senkron), `_disk_notify` (`disk_top_dirs` sahte), `disk_top_dirs` (`subprocess.run` sahte,
`os.path.expanduser("~")` = `/home/x`). `py/tests` sahneleri (`test_host_liveness`, `test_steward_remote_actions`, `test_disk_watch`) elle
girdilere çevrilir; kenar girdiler elle; ayrıca tohumlu rastgele zincirler.
Vektör biçimleri (hepsi `{args, ret}`):
- `_host_fresh`: args `{st, now}`, ret bool | "raise".
- `_HOST_HEALTH` (`_backing_off`, `_clear_backoff`, `_remote_tick_done`): args `{seed:{host:{streak,until,down}}, ops}`; op `["backing_off", host, now]`,
  `["clear", host]`, `["done", failed, succeeded, now, read_ok?]`; ret op başına `{ret, health}` (`done`: `remote_unreachable` olay alanları listesi).
- `_remote_snapshot`: args `{hosts, now, cache:{host:st}, health}`, ret `{ok, log, statuses, fresh}` (günlük `["status", h]`).
- `_RemoteTick.refresh`: args `{rt:{now,statuses,fresh}, host, cache, health, times}`, ret `{ok, log, statuses, fresh}` (`["status", h]`, `["time"]`).
- `_probe_stale_hosts`: args `{statuses, fresh, cache, health, recovered_down, probes:{host: true|false|"skip"|"raise"}, times}`,
  ret `{ret, log, statuses, fresh, health, recovered_down}`; günlük `["probe", h]`, `["status", h]`, `["time"]`.
- `_with_availability`: args `{hosts, unavailable, fresh, mode, remote_actions}`, ret sıralı `unavailable`.
- `_is_transport_error`: args `{host, parsed, status}`, ret bool.
- `_remote_post`: args `{use_rt, failed, succeeded, ops:[{host, path, body, timeout, io:{reply:[parsed,status]}|{raise:repr}}]}`,
  ret op başına `{ret|"ValueError", log, failed, succeeded}`; günlük `["post", path, host, body, timeout]`, `["diag", ad, kw]`.
- `disk_watch`: args `{init, threshold, ops:[{day, used, total, free, top:[[b,p]]|"raise", path}]}`, ret op başına `{ret, log, state}`.
- `_disk_notify`: args `{head, top}`, ret `{body, title}`. `disk_top_dirs`: args `{n, stdouts}` ret `{roots, top|"raise"}`.
Taşınmayan: `_fresh_hosts` ve `rt=None` yolu (küme yinelemesi sırası tanımsız), gerçek ağ/`du`/`shutil`, Python `except Exception` dalları
(`_disk_notify`te `disk_top_dirs` istisnası vektörde `"raise"`), `_tick_once`taki `_RECOVERED_DOWN` boşaltma/olay.
Kullanım: `python3 parity/c8a_hosthealth.py` (`-I` değil: `web_steward` içe aktarımı kullanıcı site-paketindeki `websockets`i ister).
"""
import collections, gzip, json, os, random, subprocess, sys, time, types
from collections import namedtuple
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
ENVDIR = env.isolate()
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

PREFIX = "web_steward."
OWN = ["hosthealth_consts", "_host_fresh", "_HOST_HEALTH", "_remote_snapshot", "_RemoteTick.refresh", "_probe_stale_hosts",
       "_with_availability", "_is_transport_error", "_remote_post", "disk_watch", "_disk_notify", "disk_top_dirs"]
LIMIT = {"_host_fresh": 2500, "_HOST_HEALTH": 1500, "_remote_snapshot": 900, "_RemoteTick.refresh": 700, "_probe_stale_hosts": 1500,
         "_with_availability": 900, "_is_transport_error": 2600, "_remote_post": 1800, "disk_watch": 1400, "_disk_notify": 500,
         "disk_top_dirs": 1000}
OUT, SEEN, STATS = {}, set(), collections.Counter()
r = random.Random(20261213)
HOME = "/home/x"
U = namedtuple("U", "total used free")
GB = 2 ** 30
REAL_STRFTIME = time.strftime


def add(name, args, ret):
    assert name in OWN, name
    line = json.dumps({"args": args, "ret": ret, "now": 0}, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)


def jcopy(x):
    return json.loads(json.dumps(x))


# ── ortak sahteler ──
LOG = []


class FakeRemote:
    """`ws._remote`: `status` = `cache`ten (kopya), `probe` = `probes` belirtimi, `post` = sıradaki yanıt. Her çağrı günlüğe yazılır."""

    def __init__(self, cache=None, probes=None, replies=None):
        self.cache, self.probes, self.replies = cache or {}, probes or {}, replies

    def status(self, h):
        LOG.append(["status", h])
        return jcopy(self.cache.get(h))

    def probe(self, h):
        LOG.append(["probe", h])
        spec = self.probes.get(h, "skip")
        if spec == "raise":
            raise RuntimeError("probe")
        return None if spec == "skip" else spec

    def post(self, path, host, body, timeout=None):
        LOG.append(["post", path, host, jcopy(body), timeout])
        kind, val = self.replies
        if kind == "raise":
            raise val
        return jcopy(val[0]), val[1]


class Patched:
    """`ws._remote`, `time.time`, `sw.log_event`, `ws.diag_log` sahteleri; hepsi `LOG`a yazar."""

    def __init__(self, remote=None, times=()):
        self.remote, self.times = remote or FakeRemote(), list(times)
        self.ps = []

    def __enter__(self):
        LOG.clear()

        def tm():
            LOG.append(["time"])
            return self.times.pop(0)

        def event(ev, /, **kw):
            LOG.append(["event", ev, kw])

        def diag(name, **kw):
            LOG.append(["diag", name, kw])
        for p in (mock.patch.object(ws, "_remote", self.remote), mock.patch.object(time, "time", tm),
                  mock.patch.object(ws.sw, "log_event", event), mock.patch.object(ws, "diag_log", diag)):
            p.start()
            self.ps.append(p)
        return self

    def __exit__(self, *a):
        for p in reversed(self.ps):
            p.stop()
        ws._HOST_HEALTH.clear()
        ws._RECOVERED_DOWN.clear()


def set_health(seed):
    ws._HOST_HEALTH.clear()
    for h, e in seed.items():
        ws._HOST_HEALTH[h] = dict(e)


def get_health():
    return {h: {"streak": e["streak"], "until": e["until"], "down": e["down"]} for h, e in ws._HOST_HEALTH.items()}


def rt_view(rt):
    return {"statuses": {h: st for h, st in sorted(rt.statuses.items())}, "fresh": sorted(rt.fresh)}


# ── sabitler ──
add("hosthealth_consts", {}, {k: (list(getattr(ws, k)) if isinstance(getattr(ws, k), tuple) else getattr(ws, k)) for k in [
    "REMOTE_STALE_SECONDS", "REMOTE_READ_BUDGET_SECONDS", "MAX_REMOTE_CARDS_PER_TICK", "REMOTE_CARD_BUDGET_SECONDS",
    "READY_REMOTE_TIMEOUT_SECONDS", "REMOTE_DESTRUCTIVE_KINDS", "MAX_DESTRUCTIVE_PER_HOST", "REMOTE_STOP_TIMEOUT_SECONDS",
    "REMOTE_INPUT_TIMEOUT_SECONDS", "REMOTE_HANDOVER_TIMEOUT_SECONDS", "REMOTE_START_TIMEOUT_SECONDS", "REMOTE_READY_UNKNOWN_POLLS",
    "REMOTE_READY_POLL_SECONDS", "REMOTE_BORN_TOLERANCE_SECONDS", "REMOTE_BACKOFF_TICKS", "REMOTE_BACKOFF_SECONDS",
    "REMOTE_DENIED_DEDUP_SECONDS", "REMOTE_PROBES_PER_TICK", "DISK_WARN_PCT", "DISK_REARM_PCT"]})
STATS["consts"] += 1

# ═════════════════ _host_fresh ═════════════════
LASTS = [None, 0, 0.0, 1, -1, 100, 100.5, 1e300, -1e300, True, False, "100", " 100 ", "1e2", "abc", "", "nan", "inf", "-inf", "+inf", "Infinity",
         "-nan", "1_0", "1__0", "_1", "１２", "0x1", "0", "0.0", "-0", [], [1], {}, {"a": 1}, "  ", "1 0", 99.99999, 940.0, 939.999, 940.0001]
OKS = [True, 1, "x", "0", [0], {"a": 1}, 0.5, False, 0, None, "", [], {}, 0.0]
STS = [None, {}, [], "", 0, 0.0, False, [1], "str", 5, True, {"ok": True}]


def hf(st, now):
    try:
        ret = ws._host_fresh(jcopy(st), now)
    except Exception:
        ret = "raise"
    add("_host_fresh", {"st": st, "now": now}, ret)
    STATS["hf:" + ("raise" if ret == "raise" else str(ret))] += 1


for now in (1000.0, 1000.5, 0.0, -5.0, 1e9):
    for ok in OKS:
        for last in LASTS:
            hf({"ok": ok, "last_ok_at": last}, now)
    for st in STS:
        hf(st, now)
for now in (1000.0, 1060.0, 1060.000001, 1059.999999, 1100.0):
    for last in (1000, 1000.0, 940, 940.0, 939.9999999, 1060, 1100.5):
        hf({"ok": True, "last_ok_at": last}, now)
hf({"ok": True}, 5.0)
hf({"last_ok_at": 5}, 5.0)
hf({"ok": True, "last_ok_at": 5, "extra": [1]}, 5.0)
for _ in range(500):
    hf(r.choice([{"ok": r.choice(OKS), "last_ok_at": r.choice(LASTS + [r.uniform(0, 2000), r.randint(0, 2000)])}, r.choice(STS)]),
       r.choice([1000.0, r.uniform(0, 2000), 1000 + r.choice([59.0, 60.0, 61.0])]))

# ═════════════════ _HOST_HEALTH: _backing_off / _clear_backoff / _remote_tick_done ═════════════════
HOSTS = ["a", "b", "ulak31", "Z", "ü-host", "host-1", "10.0.0.1", ""]


def health_chain(seed, ops):
    args = {"seed": seed, "ops": ops}
    outs = []
    with Patched():
        set_health(seed)
        for op in ops:
            LOG.clear()
            if op[0] == "backing_off":
                ret = ws._backing_off(op[1], op[2])
                STATS["hh:backing_off_" + str(ret)] += 1
            elif op[0] == "clear":
                ret = ws._clear_backoff(op[1])
                STATS["hh:clear_" + ("hit_down" if ret else ("hit" if op[1] in ws._HOST_HEALTH else "miss"))] += 1
            else:
                rt = ws._RemoteTick(now=op[3], failed=set(op[1]), succeeded=set(op[2]), read_ok=set(op[4]) if len(op) > 4 else set())
                ws._remote_tick_done(rt, "P")
                ret = []
                for x in LOG:
                    assert x[0] == "event" and x[1] == "remote_unreachable" and x[2].pop("paths") == "P"
                    ret.append(x[2])
                    STATS["hh:event_" + x[2]["state"]] += 1
                STATS["hh:done_noevent"] += not ret
                STATS["hh:done_both"] += bool(set(op[1]) & set(op[2]))
            outs.append({"ret": ret, "health": get_health()})
    add("_HOST_HEALTH", args, outs)


def he(streak=0, until=0.0, down=False):
    return {"streak": streak, "until": until, "down": down}


# test_host_liveness/test_steward_remote_actions sahneleri
health_chain({"ulak31": he(3, 1600.0, True)}, [["backing_off", "ulak31", 1000.0], ["clear", "ulak31"], ["backing_off", "ulak31", 1000.0],
                                                ["clear", "ulak31"], ["clear", "hic-yok"]])
health_chain({}, [["done", ["h"], [], 100.0]] * 3 + [["backing_off", "h", 100.0], ["backing_off", "h", 700.0], ["backing_off", "h", 699.999999]])
health_chain({}, [["done", ["h"], [], 100.0], ["done", ["h"], [], 110.0], ["done", [], ["h"], 120.0], ["done", ["h"], [], 130.0]])
health_chain({}, [["done", ["h"], [], 100.0]] * 4 + [["done", [], ["h"], 200.0], ["done", [], ["h"], 210.0], ["done", ["h"], [], 220.0]])
health_chain({}, [["done", ["h"], [], 100.0], ["done", [], [], 110.0, ["h"]], ["done", ["h"], [], 120.0], ["done", ["h"], ["g"], 130.0, ["h", "k"]]])
health_chain({"h": he(5, 50.0, True)}, [["done", [], [], 60.0, ["h", "a"]], ["done", ["h"], [], 70.0, []]])
health_chain({"h": he(2, 0.0, False)}, [["done", ["h"], ["h"], 5.0], ["done", ["h", "g"], ["g", "k"], 6.0]])
health_chain({"h": he(5, 50.0, True)}, [["done", ["h"], [], 60.0], ["done", [], ["h"], 70.0], ["backing_off", "h", 0.0]])
health_chain({"a": he(0, 10.0, False)}, [["backing_off", "a", 10.0], ["backing_off", "a", 9.999], ["backing_off", "a", 10.001], ["clear", "a"]])
health_chain({}, [["done", ["b", "a", "ü-host", "Z"], ["c", "A"], 1.0]] * 4)
health_chain({}, [["done", [], [], 1.0], ["backing_off", "x", 0.0], ["backing_off", "x", -1.0]])
for _ in range(500):
    seed = {h: he(r.choice([0, 1, 2, 3, 5]), r.choice([0.0, 50.0, 500.0, 1000.0]), r.random() < 0.4)
            for h in r.sample(HOSTS, r.randint(0, 3)) if h}
    ops, now = [], r.choice([0.0, 100.0, 1000.0])
    for _ in range(r.randint(1, 10)):
        k = r.random()
        h = r.choice(HOSTS[:7])
        if k < 0.25:
            ops.append(["backing_off", h, now + r.choice([-1, 0, 1, 599, 600, 601, 1200])])
        elif k < 0.4:
            ops.append(["clear", h])
        else:
            now += r.choice([1.0, 30.0, 120.0, 700.0])
            ops.append(["done", sorted(r.sample(HOSTS[:6], r.randint(0, 3))), sorted(r.sample(HOSTS[:6], r.randint(0, 3))), now])
    health_chain(seed, ops)

# ═════════════════ _remote_snapshot ═════════════════
NOW = 1000.0


def fresh_st(age=1.0):
    return {"ok": True, "last_ok_at": NOW - age}


def snap(hosts, now, cache, health):
    args = {"hosts": hosts, "now": now, "cache": cache, "health": health}
    with Patched(FakeRemote(cache)):
        set_health(health)
        try:
            rt = ws._remote_snapshot(list(hosts), now)
            ret = {"ok": True, "log": [list(x) for x in LOG], **rt_view(rt)}
            STATS["snap:ok"] += 1
            STATS["snap:fresh_some"] += bool(rt.fresh)
            STATS["snap:stale_some"] += bool(set(rt.statuses) - rt.fresh)
            STATS["snap:backoff_excluded"] += any(h in health and ws._backing_off(h, now) and ws._host_fresh(rt.statuses[h], now)
                                                  for h in rt.statuses)
        except Exception:
            ret = {"ok": False, "log": [list(x) for x in LOG], "statuses": None, "fresh": None}
            STATS["snap:raise"] += 1
    add("_remote_snapshot", args, ret)


snap(["ulak31"], NOW, {"ulak31": fresh_st()}, {})
snap(["ulak31", "ulak31", "", "a"], NOW, {"ulak31": fresh_st(), "a": None}, {})
snap(["b", "a"], NOW, {"a": fresh_st(59.0), "b": fresh_st(61.0)}, {})
snap(["a"], NOW, {"a": fresh_st()}, {"a": he(3, NOW + 1, True)})
snap(["a"], NOW, {"a": fresh_st()}, {"a": he(3, NOW, True)})
snap(["a"], NOW, {"a": fresh_st()}, {"a": he(0, 0.0, False)})
snap([], NOW, {}, {})
snap(["", ""], NOW, {}, {})
snap(["a"], NOW, {"a": {"ok": True, "last_ok_at": "abc"}}, {})
snap(["a", "b"], NOW, {"a": fresh_st(), "b": {"ok": True, "last_ok_at": [1]}}, {})
snap(["ü", "Z", "a"], NOW, {"ü": fresh_st(), "Z": fresh_st(), "a": fresh_st()}, {})
for _ in range(300):
    hs = r.sample(HOSTS, r.randint(0, 5)) + ([""] if r.random() < 0.2 else [])
    cache = {h: r.choice([None, fresh_st(r.choice([0.0, 1.0, 59.9, 60.0, 60.1, 200.0])), {"ok": False, "last_ok_at": NOW - 1},
                          {"ok": True}, {"ok": True, "last_ok_at": r.choice(["999", "x", 5])}]) for h in HOSTS}
    health = {h: he(3, NOW + r.choice([-5.0, 0.0, 5.0]), True) for h in r.sample(HOSTS[:6], r.randint(0, 2))}
    snap(hs, NOW, cache, health)

# ═════════════════ _RemoteTick.refresh ═════════════════


def refresh(rt0, host, cache, health, times):
    args = {"rt": rt0, "host": host, "cache": cache, "health": health, "times": times}
    with Patched(FakeRemote(cache), times):
        set_health(health)
        rt = ws._RemoteTick(now=rt0["now"], statuses=jcopy(rt0["statuses"]), fresh=frozenset(rt0["fresh"]))
        try:
            rt.refresh(host)
            ok = True
        except Exception:
            ok = False
        ret = {"ok": ok, "log": [list(x) for x in LOG], **rt_view(rt)}
    STATS["rf:ok" if ok else "rf:raise"] += 1
    STATS["rf:fresh_after"] += host in rt.fresh
    STATS["rf:fresh_removed"] += ok and host in rt0["fresh"] and host not in rt.fresh
    add("_RemoteTick.refresh", args, ret)


for fresh0 in ([], ["a"]):
    for cache_st in (None, fresh_st(), fresh_st(61.0), {"ok": False}, {"ok": True, "last_ok_at": "x"}):
        for health in ({}, {"a": he(3, NOW + 10, True)}, {"a": he(3, NOW, True)}):
            refresh({"now": NOW, "statuses": {"a": None}, "fresh": fresh0}, "a", {"a": cache_st}, health, [NOW])
refresh({"now": NOW, "statuses": {}, "fresh": []}, "new", {"new": fresh_st()}, {}, [NOW])
refresh({"now": NOW, "statuses": {"a": fresh_st()}, "fresh": ["a", "b"]}, "b", {"b": None}, {}, [NOW + 100])
for _ in range(150):
    t = NOW + r.choice([0.0, 30.0, 59.0, 60.0, 61.0])
    refresh({"now": NOW, "statuses": {h: None for h in r.sample(HOSTS[:5], 3)}, "fresh": sorted(r.sample(HOSTS[:5], r.randint(0, 3)))},
            r.choice(HOSTS[:5]), {h: r.choice([None, fresh_st(r.choice([0.0, 30.0, 100.0])), {"ok": True, "last_ok_at": "bad"}]) for h in HOSTS},
            {h: he(3, NOW + r.choice([-1.0, 1.0, 100.0]), True) for h in r.sample(HOSTS[:5], r.randint(0, 2))}, [t])

# ═════════════════ _probe_stale_hosts ═════════════════


def probe_case(statuses, fresh, cache, health, recovered, probes, times):
    args = {"statuses": statuses, "fresh": fresh, "cache": cache, "health": health, "recovered_down": recovered, "probes": probes,
            "times": times}
    with Patched(FakeRemote(cache, probes), times):
        set_health(health)
        ws._RECOVERED_DOWN.clear()
        ws._RECOVERED_DOWN.update(recovered)
        rt = ws._RemoteTick(now=NOW, statuses=jcopy(statuses), fresh=frozenset(fresh))
        try:
            got = ws._probe_stale_hosts(rt)
        except Exception:
            got = "raise"
        ret = {"ret": got, "log": [list(x) for x in LOG], **rt_view(rt), "health": get_health(), "recovered_down": sorted(ws._RECOVERED_DOWN)}
    probes_made = [x[1] for x in ret["log"] if x[0] == "probe"]
    STATS["pr:raise" if got == "raise" else "pr:ok"] += 1
    STATS["pr:recovered"] += bool(got) and got != "raise"
    STATS["pr:budget_stop"] += len(probes_made) >= 2 and len(set(statuses) - set(fresh)) > 2
    STATS["pr:skip_none"] += any(probes.get(h) == "skip" and h in probes_made for h in probes_made)
    STATS["pr:probe_raise"] += any(probes.get(h) == "raise" for h in probes_made)
    STATS["pr:false"] += any(probes.get(h) is False for h in probes_made)
    STATS["pr:recovered_down_added"] += bool(set(ret["recovered_down"]) - set(recovered))
    STATS["pr:fresh_skipped"] += bool(set(fresh) & set(statuses))
    add("_probe_stale_hosts", args, ret)


T = [NOW] * 8
probe_case({"a": None, "b": None, "c": None, "d": None}, ["d"], {"a": fresh_st(), "b": fresh_st(), "c": None, "d": fresh_st()}, {}, [],
           {"a": True, "b": False, "c": None}, T)
probe_case({"a": None}, [], {"a": None}, {}, [], {"a": "raise"}, T)
probe_case({"ulak31": fresh_st()}, [], {"ulak31": fresh_st()}, {"ulak31": he(3, NOW + 600, True)}, [], {"ulak31": True}, T)
probe_case({"ulak31": None}, [], {"ulak31": None}, {"ulak31": he(3, NOW + 600, True)}, [], {"ulak31": False}, T)
probe_case({"ulak31": None}, [], {"ulak31": fresh_st()}, {"ulak31": he(1, 0.0, False)}, [], {"ulak31": True}, T)
probe_case({"ulak31": None}, [], {"ulak31": fresh_st()}, {"ulak31": he(3, NOW + 600, True)}, ["ulak31"], {"ulak31": True}, T)
probe_case({"a": None, "b": None, "c": None}, [], {h: fresh_st() for h in "abc"}, {}, [], {"a": "skip", "b": "skip", "c": True}, T)
probe_case({"a": None, "b": None, "c": None}, [], {h: fresh_st() for h in "abc"}, {}, [], {"a": True, "b": True, "c": True}, T)
probe_case({"a": None, "b": None, "c": None}, [], {h: fresh_st() for h in "abc"}, {}, [], {"a": "raise", "b": False, "c": True}, T)
probe_case({"a": None, "b": None}, ["a", "b"], {}, {}, [], {"a": True}, T)
probe_case({}, [], {}, {}, [], {}, T)
probe_case({"a": None, "b": None}, [], {"a": {"ok": True, "last_ok_at": "bad"}, "b": fresh_st()}, {}, [], {"a": True, "b": True}, T)
probe_case({"b": None, "a": None, "ü": None, "Z": None}, [], {h: fresh_st() for h in ["a", "b", "Z", "ü"]}, {}, [], {h: True for h in "abZü"}, T)
for _ in range(400):
    hs = r.sample(HOSTS[:7], r.randint(0, 6))
    st = {h: r.choice([None, fresh_st(), {"ok": False}]) for h in hs}
    fresh = sorted(h for h in hs if r.random() < 0.3)
    cache = {h: r.choice([None, fresh_st(r.choice([1.0, 30.0, 100.0])), {"ok": True, "last_ok_at": "bad"}]) for h in HOSTS}
    health = {h: he(r.choice([0, 3]), NOW + r.choice([-1.0, 0.0, 100.0]), r.random() < 0.6) for h in r.sample(HOSTS[:7], r.randint(0, 3))}
    probes = {h: r.choice([True, True, False, "skip", "raise"]) for h in hs}
    probe_case(st, fresh, cache, health, sorted(r.sample(HOSTS[:7], r.randint(0, 2))), probes, [NOW + r.choice([0.0, 20.0, 70.0]) for _ in range(6)])

# ═════════════════ _with_availability ═════════════════


def avail(hosts, unavailable, fresh, mode, remote_actions):
    args = {"hosts": hosts, "unavailable": unavailable, "fresh": fresh, "mode": mode, "remote_actions": remote_actions}
    world = sw.World(hosts=dict(hosts), unavailable=frozenset(unavailable))
    cfg = sw.Config(mode=mode, remote_actions=remote_actions)
    rt = ws._RemoteTick(now=0.0, fresh=frozenset(fresh))
    got = ws._with_availability(world, cfg, rt=rt)
    assert (got is world) == (not hosts)
    add("_with_availability", args, sorted(got.unavailable))
    STATS["av:nohosts"] += not hosts
    STATS["av:all_down_remote_off"] += bool(hosts) and mode != "observe" and not remote_actions
    STATS["av:observe_remote_off"] += bool(hosts) and mode == "observe" and not remote_actions
    STATS["av:overwrites"] += bool(hosts) and bool(unavailable) and not (set(unavailable) <= set(got.unavailable))
    STATS["av:some_fresh"] += bool(set(hosts.values()) & set(fresh))


for mode in ("observe", "act", "", "ACT", "dry"):
    for ra in (False, True):
        for fresh in ([], ["H"], ["H", "G"], ["X"]):
            avail({"oiso": "H", "oiso2": "H"}, [], fresh, mode, ra)
            avail({"p": "H", "q": "G", "r": "K"}, ["zz"], fresh, mode, ra)
            avail({}, ["keep"], fresh, mode, ra)
for _ in range(400):
    ps = r.sample(["p1", "p2", "ü", "Z", "a"], r.randint(0, 5))
    avail({p: r.choice(["H", "G", "K", "ü-host"]) for p in ps}, sorted(r.sample(["p1", "zz", "Z"], r.randint(0, 2))),
          sorted(r.sample(["H", "G", "K", "ü-host", "none"], r.randint(0, 4))), r.choice(["observe", "act", "observe", "act", "x"]), r.random() < 0.5)

# ═════════════════ _is_transport_error ═════════════════
PARSED = [{"ok": False, "error": "H unreachable: timed out"}, {"ok": False, "error": "H unreachable:"}, {"ok": False, "error": " H unreachable: x"},
          {"ok": False, "error": "G unreachable: x"}, {"ok": False, "error": "h unreachable: x"}, {"ok": False, "error": "H  unreachable: x"},
          {"ok": False, "error": "H unreachable"}, {"ok": False, "error": ""}, {"ok": False, "error": None}, {"ok": False}, {"ok": False, "error": 5},
          {"ok": False, "error": ["H unreachable:"]}, {"ok": False, "error": True}, {"ok": 0, "error": "H unreachable: x"},
          {"ok": None, "error": "H unreachable: x"}, {"ok": True, "error": "H unreachable: x"}, {"error": "H unreachable: x"}, {},
          {"ok": "False", "error": "H unreachable: x"}, {"ok": False, "error": "not_running"}, None, [], "H unreachable: x", 5, True,
          [{"ok": False}], {"ok": False, "error": "ü unreachable: ç"}]


def ite(host, parsed, status):
    ret = ws._is_transport_error(host, jcopy(parsed), status)
    add("_is_transport_error", {"host": host, "parsed": parsed, "status": status}, ret)
    STATS["te:" + str(ret)] += 1
    STATS["te:status_%s_%s" % (status if status in (0, 200, 404, 502, 503, 504) else "other", ret)] += 1


for host in ("H", "ü", "", "G"):
    for parsed in PARSED:
        for status in (0, 200, 404, 400, 401, 500, 502, 503, 504, 501, 505, -1, 201, 199):
            ite(host, parsed, status)

# ═════════════════ _remote_post ═════════════════
EXC = [RuntimeError("boom"), TimeoutError("timed out"), ConnectionRefusedError(111, "Connection refused"), ValueError("ü 'q' \"d\""),
       OSError("x"), KeyError("k"), RuntimeError()]
BODIES = [{"name": "x"}, {}, {"name": "ü", "text": "a\nb"}, {"host": "H"}, {"name": "x", "host": ""}, {"host": None}, {"exact": True, "name": "y"}]
REPLIES = [({"ok": True}, 200), ({"ok": False, "error": "H unreachable: timed out"}, 0), ({"ok": False, "error": "H unreachable: x"}, 200),
           ({"ok": False, "error": "not_running"}, 200), ({"error": "not found"}, 404), ({"ok": False, "error": "x"}, 404),
           ({"ok": False, "error": "gw"}, 502), ({"error": "gw"}, 503), ({}, 504), (None, 504), ("raw text", 503), ([1, 2], 502), (5, 502), (None, 200),
           (None, 0), ("x", 200), ([], 0), ({"ok": False, "error": "G unreachable: x"}, 0), ({"ok": True, "extra": [1, {"a": 2}]}, 200),
           ({"ok": False, "error": "H unreachable: " + "x" * 300}, 0), ({"ok": False, "error": "ü" * 250}, 502), ({"ok": False, "error": ["a", "b"]}, 503),
           ({"ok": False, "error": None}, 502), ({"ok": False, "error": 1.5}, 504), ({"ok": False, "error": {"a": True}}, 503), (True, 503),
           ({"ok": False, "code": "x"}, 504), ({"ok": True}, 201), ({"ok": True}, 500), ({"ok": True, "code": "c", "host": "other"}, 502)]


def post_chain(use_rt, failed0, succeeded0, ops):
    args = {"use_rt": use_rt, "failed": failed0, "succeeded": succeeded0, "ops": ops}
    outs = []
    rt = ws._RemoteTick(now=0.0, failed=set(failed0), succeeded=set(succeeded0)) if use_rt else None
    for op in ops:
        io = op["io"]
        replies = ("raise", eval_exc(io["raise"])) if "raise" in io else ("reply", tuple(jcopy(io["reply"])))
        with Patched(FakeRemote(replies=replies)):
            try:
                ret = ws._remote_post(op["host"], op["path"], jcopy(op["body"]), op["timeout"], rt)
            except ValueError:
                ret = "ValueError"
            log = [list(x) for x in LOG]
        outs.append({"ret": ret, "log": log, "failed": sorted(rt.failed) if rt else [], "succeeded": sorted(rt.succeeded) if rt else []})
        STATS["po:" + ("valueerror" if ret == "ValueError" else "host_down_blocked" if (not log and rt) else "sent")] += 1
        if ret != "ValueError" and log:
            STATS["po:diag"] += any(x[0] == "diag" for x in log)
            STATS["po:raise_io"] += "raise" in io
            STATS["po:404"] += ret.get("code") == "remote_not_found"
            STATS["po:bad_response"] += isinstance(ret.get("error"), str) and ret["error"].startswith("bad response")
            STATS["po:transport_ok_dict"] += ret.get("code") == "host_down"
            STATS["po:plain"] += isinstance(ret, dict) and "code" not in ret
            STATS["po:long_error"] += any(x[0] == "diag" and len(x[2]["error"]) == 200 for x in log)
            STATS["po:rt_none"] += not use_rt
    add("_remote_post", args, outs)


_EXC_BY_REPR = {}


def eval_exc(rep):
    return _EXC_BY_REPR[rep]


def mkio(spec):
    if spec[0] == "raise":
        e = spec[1]
        _EXC_BY_REPR[repr(e)] = e
        return {"raise": repr(e)}
    return {"reply": [spec[1][0], spec[1][1]]}


def mkop(host, path, body, timeout, spec):
    return {"host": host, "path": path, "body": body, "timeout": timeout, "io": mkio(spec)}


for use_rt in (True, False):
    for body in BODIES:
        for rep in REPLIES:
            post_chain(use_rt, [], [], [mkop("H", "/api/term/input", body, 60.0, ("reply", rep))])
    for e in EXC:
        post_chain(use_rt, [], [], [mkop("H", "/api/start", {"name": "x"}, 120.0, ("raise", e))])
for rep in REPLIES:
    post_chain(True, ["H"], [], [mkop("H", "/api/stop", {"name": "x"}, 60.0, ("reply", rep)), mkop("G", "/api/stop", {"name": "x"}, 60.0, ("reply", rep))])
    post_chain(True, [], ["H"], [mkop("H", "/api/stop", {"name": "x"}, 5.0, ("reply", rep))])
for _ in range(500):
    ops = []
    for _ in range(r.randint(1, 5)):
        h = r.choice(["H", "G", "ü", ""])
        if r.random() < 0.25:
            io = ("raise", r.choice(EXC))
        else:
            io = ("reply", r.choice(REPLIES))
        ops.append(mkop(h, r.choice(["/api/term/input", "/api/start", "/api/stop", "/p/ü"]), r.choice(BODIES), r.choice([5.0, 60.0, 120.0, 200.0]), io))
    post_chain(r.random() < 0.8, sorted(r.sample(["H", "G"], r.randint(0, 1))), sorted(r.sample(["H", "G"], r.randint(0, 1))), ops)

# ═════════════════ disk_watch ═════════════════
DAY1, DAY2, DAY3 = "2026-12-01", "2026-12-02", "2026-12-03"


def disk_chain(init, threshold, ops):
    args = {"init": init, "threshold": threshold, "ops": ops}
    ws._DISK_WATCH.clear()
    ws._DISK_WATCH.update(init)
    outs, log, cur = [], [], {}
    strf = lambda fmt, *a: cur["day"] if fmt == "%Y-%m-%d" else REAL_STRFTIME(fmt, *a)

    def top(n=3, timeout=90.0):
        if cur["top"] == "raise":
            raise RuntimeError("du")
        return [tuple(x) for x in cur["top"]]

    class SyncThread:
        def __init__(self, target=None, args=(), daemon=None, name=None):
            assert daemon is True and name == "disk-notify"
            self.target, self.args = target, args

        def start(self):
            self.target(*self.args)

    def notify(text, *a, **k):
        log.append(["notify", text, k.get("title")])

    def diag(name, **kw):
        log.append(["diag", name, kw])
    with mock.patch.object(ws.time, "strftime", strf), mock.patch.object(ws, "disk_top_dirs", top), mock.patch.object(ws.threading, "Thread", SyncThread), \
            mock.patch.object(ws, "notify_phone", notify), mock.patch.object(ws, "diag_log", diag):
        for op in ops:
            cur.update(day=op["day"], top=op["top"])
            log.clear()
            with mock.patch("shutil.disk_usage", return_value=U(op["total"], op["used"], op["free"])):
                ret = ws.disk_watch(op["path"]) if threshold is None else ws.disk_watch(op["path"], threshold)
            outs.append({"ret": ret, "log": [list(x) for x in log], "state": {"day": ws._DISK_WATCH["day"], "notified": ws._DISK_WATCH["notified"]}})
            pct = ret["pct"]
            STATS["dw:warned"] += ret["warned"]
            STATS["dw:quiet_below"] += (not ret["warned"]) and pct < (95.0 if threshold is None else threshold)
            STATS["dw:quiet_dedup"] += (not ret["warned"]) and pct >= (95.0 if threshold is None else threshold)
            STATS["dw:total0"] += op["total"] == 0
            STATS["dw:top_listed"] += ret["warned"] and op["top"] not in ([], "raise")
            STATS["dw:top_raise"] += ret["warned"] and op["top"] == "raise"
            STATS["dw:top_empty"] += ret["warned"] and op["top"] == []
            STATS["dw:threshold_arg"] += threshold is not None
    ws._DISK_WATCH.clear()
    ws._DISK_WATCH.update(day="", notified=False)
    add("disk_watch", args, outs)


def dop(day, used, total=100 * GB, free=None, top=None, path="/"):
    return {"day": day, "used": used, "total": total, "free": total - used if free is None else free, "top": [] if top is None else top, "path": path}


INIT0 = {"day": "", "notified": False}
# test_disk_watch sahneleri
disk_chain(INIT0, None, [dop(DAY1, 99 * GB), dop(DAY1, 99 * GB)])
disk_chain(INIT0, None, [dop(DAY1, 50 * GB), dop(DAY1, 99 * GB), dop(DAY1, 50 * GB), dop(DAY1, 99 * GB)])
disk_chain(INIT0, None, [dop(DAY1, 99 * GB, top=[[3 * GB, "/a/big"]])])
# sınırlar
disk_chain(INIT0, None, [dop(DAY1, 95 * GB), dop(DAY1, 95 * GB - 1), dop(DAY1, 95 * GB), dop(DAY2, 95 * GB)])
disk_chain(INIT0, None, [dop(DAY1, 99 * GB), dop(DAY2, 99 * GB), dop(DAY2, 99 * GB), dop(DAY3, 99 * GB), dop(DAY1, 99 * GB)])
disk_chain({"day": DAY1, "notified": True}, None, [dop(DAY1, 99 * GB), dop(DAY1, 10 * GB), dop(DAY1, 99 * GB)])
disk_chain({"day": DAY1, "notified": True}, None, [dop(DAY2, 99 * GB)])
disk_chain(INIT0, None, [dop(DAY1, 0, total=0, free=0), dop(DAY1, 5, total=0, free=0)])
disk_chain(INIT0, 0.0, [dop(DAY1, 0, total=0, free=0), dop(DAY1, 0, total=0, free=0)])
disk_chain(INIT0, 50.0, [dop(DAY1, 50 * GB), dop(DAY1, 49 * GB)])
# root'a ayrılmış bloklar (`used + free < total`) ve eşik çevresinde salınım (P2-07)
disk_chain(INIT0, None, [dop(DAY1, 91 * GB, free=4 * GB), dop(DAY1, 90 * GB, free=5 * GB)])
disk_chain(INIT0, None, [dop(DAY1, 96 * GB), dop(DAY1, 94 * GB), dop(DAY1, 96 * GB), dop(DAY1, 93 * GB), dop(DAY1, 96 * GB), dop(DAY1, 93 * GB - 1), dop(DAY1, 96 * GB)])
disk_chain(INIT0, 100.0, [dop(DAY1, 100 * GB, free=0), dop(DAY2, 100 * GB, free=0)])
disk_chain(INIT0, None, [dop(DAY1, 99 * GB, top=[[3 * GB, "/a/big"], [GB // 2, "/b"], [GB // 20, "ü/ç"], [0, "/z"]], path="/data")])
disk_chain(INIT0, None, [dop(DAY1, 99 * GB, top="raise", path="/ü")])
# yarım değer biçimleri: pct 94.5/95.5/96.5 .0f, free_gb x.5, round(x,1) yarımlar
for used_gb, total_gb in ((95.5, 100), (96.5, 100), (97.5, 100), (98.5, 100), (95.05, 100), (95.25, 100), (95.35, 100), (99.95, 100), (950, 1000)):
    for free_gb in (0.5, 1.5, 2.5, 3.5, 0.25, 0.05, 0.15, 0.35, 12.45, 99.5, 1.25, 4.75):
        used = int(used_gb * GB)
        disk_chain(INIT0, None, [dop(DAY1, used, int(total_gb * GB), int(free_gb * GB), top=[[int(free_gb * GB), "/p"], [int(free_gb * GB) + 53687091, "/q"]])])
for used, total, free in ((19, 20, 1), (95, 100, 5), (96, 100, 4), (191, 200, 9), (1, 3, 2), (2, 3, 1), (2 ** 60, 2 ** 60 + 2 ** 55, 1), (10 ** 15, 10 ** 15 + 1, 7), (190, 200, 10)):
    disk_chain(INIT0, None, [dop(DAY1, used, total, free)])
for _ in range(300):
    ops, day = [], r.choice([DAY1, DAY2])
    for _ in range(r.randint(1, 8)):
        if r.random() < 0.2:
            day = r.choice([DAY1, DAY2, DAY3])
        total = r.choice([100 * GB, 7 * GB, 2 ** 40, 1000, 3, 0])
        used = int(total * r.choice([0.0, 0.5, 0.9, 0.94, 0.95, 0.9500001, 0.96, 0.99, 1.0, r.random()]))
        free = r.choice([total - used, r.randint(0, max(total, 1)), r.randint(0, 20 * GB)])
        tp = r.choice([[], [], "raise", [[r.randint(0, 50 * GB), r.choice(["/a", "/ü", "x y", ""])] for _ in range(r.randint(1, 3))]])
        ops.append(dop(day, used, total, free, tp, r.choice(["/", "/ü", "/data"])))
    disk_chain(r.choice([INIT0, INIT0, {"day": DAY1, "notified": True}, {"day": DAY1, "notified": False}]), r.choice([None, None, None, 50.0, 95.0, 99.9, 0.0]), ops)

# ═════════════════ _disk_notify ═════════════════


def disk_notify(head, top):
    log = []

    def topf(n=3, timeout=90.0):
        if top == "raise":
            raise RuntimeError("du")
        return [tuple(x) for x in top]
    with mock.patch.object(ws, "disk_top_dirs", topf), mock.patch.object(ws, "notify_phone", lambda text, *a, **k: log.append([text, k.get("title")])):
        ws._disk_notify(head)
    (body, title), = log
    add("_disk_notify", {"head": head, "top": top}, {"body": body, "title": title})
    STATS["dn:raise"] += top == "raise"
    STATS["dn:listed"] += top not in ("raise", [])
    STATS["dn:empty"] += top == []


disk_notify("head", [[3 * GB, "/a/big"]])
disk_notify("head", [])
disk_notify("head", "raise")
disk_notify("", [[0, "/z"], [GB // 20, "/y"], [3 * GB // 2, "/x"], [GB // 40, "/w"], [GB * 5 // 2, "/v"], [GB * 7 // 2, "/u"]])
for _ in range(120):
    disk_notify(r.choice(["h", "Yerel disk %96 dolu (4 GB boş). Silme yapılmadı.", "ü\nç", ""]),
                r.choice(["raise", [], [[r.choice([r.randint(0, 2 ** 45), r.randint(0, 300) * GB // 20, r.randint(0, 100) * GB // 8]), r.choice(["/a", "ü/p", "a b"])]
                                       for _ in range(r.randint(1, 4))]]))

# ═════════════════ disk_top_dirs ═════════════════
ROOTS = ["/tmp/claude-1000", HOME + "/.claude", HOME + "/work", HOME + "/Downloads", HOME + "/backups", HOME + "/Android"]


def top_dirs(n, stdouts):
    args = {"n": n, "stdouts": stdouts}
    called = []

    def run(cmd, capture_output=False, text=False, timeout=None):
        assert cmd[:3] == ["du", "-xk", "--max-depth=1"] and capture_output and text
        root = cmd[3]
        called.append(root)
        spec = stdouts[ROOTS.index(root)]
        if spec is None:
            raise OSError("no du")
        if spec == "timeout":
            raise subprocess.TimeoutExpired(cmd, timeout)
        return types.SimpleNamespace(stdout=spec)
    with mock.patch.object(ws.os.path, "expanduser", lambda p: HOME if p == "~" else p), mock.patch.object(ws.os, "getuid", lambda: 1000), \
            mock.patch.object(subprocess, "run", run):
        try:
            got = [list(x) for x in ws.disk_top_dirs(n)]
        except ValueError:
            got = "raise"
    add("disk_top_dirs", args, {"roots": called if got != "raise" else None, "top": got})
    assert got == "raise" or called == ROOTS
    STATS["dt:raise"] += got == "raise"
    STATS["dt:ok"] += got != "raise"
    STATS["dt:nonempty"] += got not in ("raise", [])
    STATS["dt:skipped_root"] += any(s in (None, "timeout") for s in stdouts)


R0 = ROOTS[0]
LINES = ["100\t/a", "7\t/b", "12\t" + R0, "x\t/c", "\t/d", "5\t", "5", "²\t/sup", "٣\t/arabic", "１２\t/fullwidth", "007\t/z", "1\t2\t3", " 5\t/sp",
         "5 \t/sp", "10\t/ü/ç", "10\t/ü/a", "10\t/a", "10\t/a", "0\t/zero", "-1\t/neg", "+1\t/plus", "1_0\t/under", "99999999999\t/big", "²", "①\t/circ",
         "3\t" + HOME + "/work", "3\t" + HOME + "/work/x"]
SAFE = [x for x in LINES if "²" not in x and "①" not in x]
SEPS = ["\n", "\r\n", "\r", "\x0b", "\x0c", "\x1c", "\x85", " ", "\n\n", ""]
top_dirs(3, [None] * 6)
top_dirs(3, ["" for _ in ROOTS])
top_dirs(3, ["100\t/a\n7\t/b\n", "50\t/c\n", None, "timeout", "8\t/d\n9\t/e\n", "1\t/f"])
top_dirs(0, ["100\t/a\n"] * 6)
top_dirs(10, ["100\t/a\n7\t/b\n", "7\t/b\n", "7\t/b\n"] + ["1\t/x"] * 3)
top_dirs(2, ["12\t" + R0 + "\n", "5\t/p\n", "5\t/p\n", "5\t/q\n", "5\t/p\n", "5\t/r\n"])
for ln in LINES:
    for sep in SEPS[:6]:
        top_dirs(3, ["1\t/pre" + sep + ln + sep + "2\t/post"] + ["9\t/n%d\n" % i for i in range(5)])
        top_dirs(5, [None, ln, "4\t/k" + sep] + [None] * 3)
for _ in range(500):
    outs = []
    for _ in range(6):
        k = r.random()
        if k < 0.1:
            outs.append(None)
        elif k < 0.15:
            outs.append("timeout")
        else:
            outs.append("".join(r.choice((SAFE if r.random() < 0.97 else LINES) + ["%d\t/%s\n" % (r.randint(0, 10 ** 7), r.choice(["a", "b", "ü", "c d"]))]) + r.choice(SEPS)
                                for _ in range(r.randint(0, 6))))
    top_dirs(r.choice([0, 1, 3, 3, 3, 5, 100]), outs)

# ── kapsam ──
need = ["consts", "hf:True", "hf:False", "hf:raise", "hh:backing_off_True", "hh:backing_off_False", "hh:clear_hit_down", "hh:clear_hit", "hh:clear_miss",
        "hh:event_down", "hh:event_up", "hh:done_noevent", "hh:done_both", "snap:ok", "snap:raise", "snap:fresh_some", "snap:stale_some",
        "snap:backoff_excluded", "rf:ok", "rf:raise", "rf:fresh_after", "rf:fresh_removed", "pr:raise", "pr:ok", "pr:recovered", "pr:budget_stop",
        "pr:skip_none", "pr:probe_raise", "pr:false", "pr:recovered_down_added", "pr:fresh_skipped", "av:nohosts", "av:all_down_remote_off",
        "av:observe_remote_off", "av:overwrites", "av:some_fresh", "te:True", "te:False", "te:status_0_True", "te:status_200_True", "te:status_404_False",
        "te:status_502_True", "te:status_503_True", "te:status_504_True", "te:status_other_False", "po:valueerror", "po:host_down_blocked", "po:sent",
        "po:diag", "po:raise_io", "po:404", "po:bad_response", "po:transport_ok_dict", "po:plain", "po:long_error", "po:rt_none", "dw:warned",
        "dw:quiet_below", "dw:quiet_dedup", "dw:total0", "dw:top_listed", "dw:top_raise", "dw:top_empty", "dw:threshold_arg", "dn:raise", "dn:listed",
        "dn:empty", "dt:raise", "dt:ok", "dt:nonempty", "dt:skipped_root"]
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
