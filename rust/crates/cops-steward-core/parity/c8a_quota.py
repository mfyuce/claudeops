#!/usr/bin/env python3
"""C8a dilimi `quota`: `py/claudeops/steward_quota.py` saf işlevlerinin beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş girdi, eksik anahtar, yanlış tipli ayar/girdi, bozuk ve Unicode
metinler; eşikler: kademe sınırları, `now - 86400` yıl devri, gün sınırının tam anı ve ±1 µs, `REOPEN_MIN_*`, alarm
aralığı), Python testlerinin (`test_steward_quota*`, `test_quota_*`) sahneleri, yaz saati geçişi içeren haftalar
(atlanan/tekrar eden duvar saatine düşen gün sınırları), uç zamanlar (yıl 1/9999 sınırı, time_t taşması, mikro saniye
yuvarlaması) ve tohumlu rastgele sahneler. Saat dilimi iki yoldan sınanır: `ZoneInfo` (aware) ve `tz=None` (`TZ`
ortam değişkeni + `time.tzset`, glibc). Rust dilimi tablodan okur: kullanılan her dilimin UTC ofset geçişleri
(1960-2110, saniye hassasiyetinde) `fixtures/c8a/steward_quota.zones.json.gz`e yazılır (`zi:<ad>` ZoneInfo,
`tz:<ad>` glibc); sabit olmayan dilimde zamanlar bu pencerede tutulur (denetlenir). `_parse_reset`in `ZoneInfo(ad)`
çağrıları `callbacks.zone_of` altında `[[ad], ad ya da null]` olarak kaydedilir. Satır içi desenler (`_parse_reset`,
`usage_from_entries`) ve ay listesi kaynak koddan okunup `consts` vektörüne yazılır.
Çıktı `fixtures/c8a/steward_quota.<işlev>.jsonl.gz` (satır biçimi `harness::Case`; Python istisnası `{"__error__":
sınıf, "msg": ileti}`). Yalnız bu önekteki dosyalar silinip yeniden yazılır. Ağ ve `~/.claude` yok (`env.isolate`).
Kullanım: `python3 -I parity/c8a_quota.py`.
"""
import ast, collections, dataclasses, datetime, glob, gzip, inspect, json, os, random, re, sys, time

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
import zoneinfo  # noqa: E402
from claudeops import steward_quota as sq  # noqa: E402

PREFIX = "steward_quota."
LIMIT = {"decide": 9000, "day_cap": 6000, "day_label": 6000, "_week_day_index": 6000, "_parse_reset": 5000,
         "parse_usage": 3000, "usage_from_entries": 2000, "_num": 2000, "limits": 2000, "enable_needs_confirm": 1500,
         "reopen_ready": 800, "idle_capacity_alarm": 1500}
OUT, SEEN, STATS = {}, set(), collections.Counter()
REAL_ZI = zoneinfo.ZoneInfo
ZI_USED, TZ_USED = set(), set()
DAY, YEAR = 86400, 365 * 86400
LO, HI = -315_619_200, 4_417_977_600     # 1960-01-01 .. 2110-01-01 UTC: dilim tablosu penceresi
FIXED = {"UTC", "Etc/UTC", "Etc/GMT+12", "Etc/GMT-14"}     # sabit ofset: pencere dışında da tablo doğru
FAR = 2.6e11                             # |t| >= FAR: yıl 9999 ötesi, hata dilim ofsetinden bağımsız çıkar
LAST = {"log": [], "kept": True}


def enc(v):
    if dataclasses.is_dataclass(v) and not isinstance(v, type):
        return {k: enc(x) for k, x in dataclasses.asdict(v).items()}
    if isinstance(v, datetime.datetime):
        return [v.year, v.month, v.day, v.hour, v.minute, v.second, v.microsecond]
    if isinstance(v, dict):
        return {k: enc(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [enc(x) for x in v]
    return v


def err(r):
    return isinstance(r, dict) and "__error__" in r


def window(keys, *stamps):
    """Sabit olmayan dilimde zaman tablonun penceresinde olmalı (dışında Rust tablosu Python'dan ayrışır)."""
    for k in keys:
        if k in FIXED:
            continue
        for t in stamps:
            if t is not None:
                assert abs(t) >= FAR or LO + 2 * YEAR <= t <= HI - 2 * YEAR, f"dilim penceresi dışı: {k} {t}"


def add(name, args, fn, zone=False):
    """`args`: Python parametre adlarıyla kayıt; `fn()` gerçek çağrı. `zone=True`: `_parse_reset`in `ZoneInfo(ad)`
    çağrıları kaydedilir (`from zoneinfo import ZoneInfo` modül özniteliğini çağrı anında okur). İstisna da vektördür."""
    before = json.loads(json.dumps(enc(args), allow_nan=False))
    log = LAST["log"] = []
    if zone:
        def zone_info(key, *a, **kw):
            try:
                z = REAL_ZI(key, *a, **kw)
            except Exception:
                log.append([[key], None])
                raise
            log.append([[key], key])
            ZI_USED.add(key)
            return z
        zoneinfo.ZoneInfo = zone_info
    try:
        ret = fn()
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)}
    finally:
        zoneinfo.ZoneInfo = REAL_ZI
    if zone and not err(ret):
        window([k for _, k in log if k], args.get("now"))
    rec = {"args": before, "ret": enc(ret), "now": 0.0}
    if zone:
        rec["callbacks"] = {"zone_of": log}
    line = json.dumps(rec, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    LAST["kept"] = (name, line) in SEEN or len(rows) < LIMIT.get(name, 10 ** 9)
    if (name, line) not in SEEN and LAST["kept"]:
        SEEN.add((name, line))
        rows.append(line)
    return ret


def stat(key):
    """Dal sayımı yalnız vektörü dosyaya giren çağrı için (LIMIT'e takılan sayılmaz)."""
    if LAST["kept"]:
        STATS[key] += 1


# ── dilim ve sarmalar ──
def tzobj(spec):
    kind, name = spec
    if kind == "zi":
        ZI_USED.add(name)
        return REAL_ZI(name)
    if os.environ.get("TZ") != name:
        os.environ["TZ"] = name
        time.tzset()
    TZ_USED.add(name)
    return None


def targs(spec):
    return {"tz": spec[1]} if spec[0] == "zi" else {"tz": None, "local": spec[1]}


def U(pct=None, reset=None, fable=None, session=None):
    return sq.Usage(week_pct=pct, fable_pct=fable, session_pct=session, reset_ts=reset)


def wdi(u, now, spec):
    window([spec[1]], now, u.reset_ts)
    tz = tzobj(spec)
    r = add("_week_day_index", {"usage": u, "now": now, **targs(spec)}, lambda: sq._week_day_index(u, now, tz))
    stat("wdi:" + ("error" if err(r) else str(r[1])))


def label(u, now, spec):
    window([spec[1]], now, u.reset_ts)
    tz = tzobj(spec)
    r = add("day_label", {"usage": u, "now": now, **targs(spec)}, lambda: sq.day_label(u, now, tz))
    stat("label:" + ("error" if err(r) else "reset" if u.reset_ts else "calendar"))
    return r


def cap(cfg, u, now, spec):
    window([spec[1]], now, u.reset_ts)
    tz = tzobj(spec)
    r = add("day_cap", {"cfg": cfg, "usage": u, "now": now, **targs(spec)}, lambda: sq.day_cap(cfg, u, now, tz))
    if err(r):
        stat("cap:error")
    elif r is None:
        stat("cap:none")
    else:
        stat("cap:manual_day" if sq._num(cfg, "day_" + sq.day_label(u, now, tz), None) is not None else "cap:auto")


REASONS = (("unread", "okunamadı"), ("no_manual", "manual_limit verilmemiş"), ("unresolved", "çözülemedi"),
           ("cap", "bugünün tavanı"), ("limit", "yeni-iş-yok"))


def decide(cfg, u, now, spec, more=True):
    window([spec[1]], now, getattr(u, "reset_ts", None))
    tz = tzobj(spec)
    r = add("decide", {"cfg": cfg, "usage": u, "now": now, **targs(spec)}, lambda: sq.decide(cfg, u, now, tz))
    if err(r):
        stat("decide:error")
    else:
        stat("decide:" + r.action)
        for key, frag in REASONS:
            if frag in r.reason:
                stat("reason:" + key)
    if more and u is not None:
        label(u, now, spec)
        cap(cfg, u, now, spec)
        wdi(u, now, spec)
    return r


def preset(text, name, now):
    r = add("_parse_reset", {"text": text, "tz_name": name, "now": now}, lambda: sq._parse_reset(text, name, now),
            zone=True)
    log = LAST["log"]
    if err(r):
        stat("reset:error")
    elif r is None:
        stat("reset:zone_fail" if log and log[0][1] is None else "reset:none")
    else:
        stat("reset:ok")
        z = REAL_ZI(log[0][1])
        if local_year(r, z, log[0][1]) > datetime.datetime.fromtimestamp(now, z).year:
            stat("reset:rolled")
    return r


def local_year(t, z, name):
    """`t` anının `z`deki yerel yılı (yalnız dal sayımı için). Batı ofsetli sabit dilimde (ör. `Etc/GMT+12`) yerel
    9999-12-31 akşamı UTC'de 10000 yılına düşer: `_parse_reset` bu anı DÖNDÜRÜR (aware `timestamp()` aritmetiktir),
    ama `fromtimestamp` önce UTC takvimini kurduğu için `ValueError` verir. O zaman yıl sabit ofsetle hesaplanır."""
    try:
        return datetime.datetime.fromtimestamp(t, z).year
    except (ValueError, OverflowError):
        assert name in FIXED, f"sabit olmayan dilimde takvim dışı an: {name} {t}"
        off = z.utcoffset(datetime.datetime(2000, 1, 1)).total_seconds()
        return (datetime.datetime(1970, 1, 1) + datetime.timedelta(seconds=t + off)).year


def pusage(text, now):
    r = add("parse_usage", {"text": text, "now": now}, lambda: sq.parse_usage(text, now), zone=True)
    stat("parse:" + ("error" if err(r) else "none" if r is None else "full" if r.reset_ts else "no_reset"))


def entries(es, now):
    r = add("usage_from_entries", {"entries": es, "now": now}, lambda: sq.usage_from_entries(es, now), zone=True)
    stat("entries:" + ("error" if err(r) else "none" if r is None else "usage"))


def num(cfg, key, default):
    r = add("_num", {"cfg": cfg, "key": key, "default": default}, lambda: sq._num(cfg, key, default))
    stat("num:default" if r is default else "num:value")


def limits(cfg):
    add("limits", {"cfg": cfg}, lambda: sq.limits(cfg))


def confirm(cfg, mode):
    r = add("enable_needs_confirm", {"cfg": cfg, "new_mode": mode}, lambda: sq.enable_needs_confirm(cfg, mode))
    stat(f"confirm:{r}")


def reopen(closed_at, polls, now):
    r = add("reopen_ready", {"closed_at": closed_at, "ok_polls": polls, "now": now},
            lambda: sq.reopen_ready(closed_at, polls, now))
    stat(f"reopen:{r}")


def alarm(week, enabled, running, open_, last, now):
    args = {"week_pct": week, "enabled_stewards": enabled, "running_sessions": running, "open_projects": open_,
            "last_alarm_at": last, "now": now}
    r = add("idle_capacity_alarm", args, lambda: sq.idle_capacity_alarm(week, enabled, running, open_, last, now))
    stat(f"alarm:{r}")


def changes(z, y0, y1):
    """[(UTC anı, önceki ofset, sonraki ofset)]: saatlik tarama + ikiye bölme (ZoneInfo)."""
    def off(t):
        return int(datetime.datetime.fromtimestamp(t, z).utcoffset().total_seconds())
    t = int(datetime.datetime(y0, 1, 1, tzinfo=datetime.timezone.utc).timestamp())
    end = int(datetime.datetime(y1, 1, 1, tzinfo=datetime.timezone.utc).timestamp())
    out = []
    while t < end:
        n = t + 3600
        if off(n) != off(t):
            lo, hi = t, n
            while hi - lo > 1:
                mid = (lo + hi) // 2
                lo, hi = (mid, hi) if off(mid) == off(lo) else (lo, mid)
            out.append((hi, off(lo), off(hi)))
        t = n
    return out


MON = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]


def fmt(w):
    """Naif duvar saati -> `/usage` biçimi (`Mar 29, 2:30am`)."""
    return f"{MON[w.month - 1]} {w.day}, {w.hour % 12 or 12}:{w.minute:02d}{'pm' if w.hour >= 12 else 'am'}"


def utc_wall(t):
    return datetime.datetime.fromtimestamp(t, datetime.timezone.utc).replace(tzinfo=None)


# ── sabitler (satır içi desenler kaynak koddan) ──
def inline(fn, rx):
    m = re.search(rx, inspect.getsource(fn))
    assert m, fn.__name__
    return m.group(1)


add("consts", {}, lambda: {
    "MODES": list(sq.MODES), "DAYS": list(sq.DAYS), "DEFAULT_FINAL": sq.DEFAULT_FINAL,
    "DEFAULT_POLL_MINUTES": sq.DEFAULT_POLL_MINUTES, "ENABLE_CONFIRM_ABOVE": sq.ENABLE_CONFIRM_ABOVE,
    "REOPEN_MIN_OK_POLLS": sq.REOPEN_MIN_OK_POLLS, "REOPEN_MIN_SECONDS": sq.REOPEN_MIN_SECONDS,
    "IDLE_ALARM_WEEK_PCT": sq.IDLE_ALARM_WEEK_PCT, "IDLE_ALARM_EVERY_SECONDS": sq.IDLE_ALARM_EVERY_SECONDS,
    "_WEEK_RE": sq._WEEK_RE.pattern, "_FABLE_RE": sq._FABLE_RE.pattern, "_SESSION_RE": sq._SESSION_RE.pattern,
    "flags": [bool(r.flags & re.IGNORECASE) for r in (sq._WEEK_RE, sq._FABLE_RE, sq._SESSION_RE)],
    "reset_text": inline(sq._parse_reset, r're\.match\(r"(.+?)", text\.strip\(\), re\.I\)'),
    "resets_prefix": inline(sq.usage_from_entries, r're\.sub\(r"(.+?)", "", .*?flags=re\.I\)'),
    "months": ast.literal_eval(inline(sq._parse_reset, r"months = (\[.*?\])"))})

# ── Python testlerinin sahneleri (test_steward_quota*, test_quota_*) ──
TZI = REAL_ZI("Europe/Istanbul")
IST = ("zi", "Europe/Istanbul")


def its(y, mo, d, h, mi=0):
    return datetime.datetime(y, mo, d, h, mi, tzinfo=TZI).timestamp()


SAMPLE = """You are currently using your subscription to power your Claude Code usage

Current session: 0% used · resets Oct 25, 3:49pm (Europe/Istanbul)
Current week (all models): 79% used · resets Oct 26, 5:59pm (Europe/Istanbul)
Current week (Fable): 54% used · resets Oct 26, 5:59pm (Europe/Istanbul)
"""
pusage(SAMPLE, its(2026, 10, 25, 11))
for t in ("rate limited, try again", "", None):
    pusage(t, 0)
pusage("Current week (all models): 10% used · resets Jan 2, 6:00am (Europe/Istanbul)", its(2026, 12, 30, 10))

RESET = its(2026, 10, 26, 17, 59)
NOW = its(2026, 10, 25, 11)
decide({"mode": "off"}, U(99, RESET), NOW, IST)
decide({"mode": "manual", "manual_limit": "50"}, None, NOW, IST)
decide({"mode": "manual", "manual_limit": "50"}, U(), NOW, IST)
for used in (84.9, 85):
    decide({"mode": "manual", "manual_limit": "85"}, U(used, RESET), NOW, IST)
BUDGET = {"mode": "manual", "budget_pct": "60", "manual_limit": "93", "shutdown_limit": "94", "final_limit": "95"}
limits(BUDGET)
for used in (57.9, 58, 59, 60):
    decide(BUDGET, U(used, RESET), NOW, IST)
limits({"budget_pct": "0", "manual_limit": "63", "shutdown_limit": "64", "final_limit": "65"})
limits({})
for cfg, mode in (({"mode": "off", "final_limit": "97"}, "manual"), ({"budget_pct": "99"}, "auto"),
                  ({"final_limit": "95"}, "manual"), ({"mode": "manual", "final_limit": "99"}, "auto"),
                  ({"final_limit": "99"}, "off")):
    confirm(cfg, mode)
TIERS = {"mode": "manual", "manual_limit": "93", "shutdown_limit": "94", "final_limit": "95"}
for used in (92.9, 93, 93.9, 94, 94.9, 95):
    decide(TIERS, U(used, RESET), NOW, IST)
for used in (80, 99):
    decide({"mode": "manual"}, U(used, RESET), NOW, IST)
AUTO = {"mode": "auto", "final_limit": "95"}
WED = its(2026, 10, 21, 10)
for now, used in ((NOW, 79), (NOW, 82), (its(2026, 10, 25, 19), 90), (its(2026, 10, 25, 19), 95), (WED, 45)):
    decide(AUTO, U(used, RESET), now, IST)
for used in (55, 60):
    decide({"mode": "auto", "final_limit": "95", "day_wed": "60"}, U(used, RESET), WED, IST)
NEXT = its(2026, 11, 2, 17, 59)
for now in (its(2026, 10, 26, 20), its(2026, 10, 27, 20), its(2026, 11, 1, 20)):
    label(U(10, NEXT), now, IST)
decide({"mode": "auto", "final_limit": "95", "day_tue": "20"}, U(10, NEXT), its(2026, 10, 26, 20), IST)
label(U(1), its(2026, 10, 26, 20), IST)
decide({"mode": "auto"}, U(50), WED, IST)
# test_steward_quota_unresolved_reset (tz=None)
for local in ("UTC", "Europe/Istanbul", "America/New_York"):
    L = ("local", local)
    for used in (50.0, 96.0):
        decide({"mode": "auto"}, U(used), 1_000_000.0, L)
    decide({"mode": "manual", "manual_limit": "80"}, U(50.0), 1_000_000.0, L)
preset("Foo 26, 5pm", "UTC", 1_000_000.0)
preset("Oct 26, 5pm", "Yok/Zone", 1_000_000.0)
# test_quota_manual_and_month (tz=None)
N17 = 1_700_000_000
preset("Foo 26, 5:59pm", "UTC", N17)
preset("Nov 26, 5:59pm", "UTC", N17)
for local in ("UTC", "Europe/Istanbul", "Asia/Kathmandu"):
    L = ("local", local)
    tzobj(L)
    u = U(40.0, N17 + 3 * DAY)
    decide({"mode": "manual", "day_" + sq.day_label(u, N17): "30"}, u, N17, L)
    decide({"mode": "manual"}, u, N17, L)
# test_quota_from_usage_state
E = [{"label": "Current session", "percent": "2", "detail": "Resets 12am (Europe/Istanbul)"},
     {"label": "Current week (all models)", "percent": "92", "detail": "Resets Nov 25, 6pm (Europe/Istanbul)"},
     {"label": "Current week (Fable)", "percent": "75", "detail": "Resets Nov 25, 6pm (Europe/Istanbul)"}]
ENOW = its(2026, 11, 20, 12)
entries(E, ENOW)
entries([E[0]], ENOW)

# ── reopen_ready / idle_capacity_alarm eşikleri ──
RN = 1_800_000_000.0
for closed in (0, 0.0, RN - 1800, RN - 1799.5, RN - 1800.5, RN - 99999, RN + 5, -1.0, 1.0):
    for polls in (-1, 0, 1, 2, 3, 99):
        reopen(closed, polls, RN)
for week in (None, 0.0, 10, 49.99, 50, 50.01, 99, -5):
    for enabled in (0, 2):
        for running in (0, 3):
            for open_ in (-1, 0, 1, 4):
                for last in (0, 0.0, RN - 21600, RN - 21599.5, RN - 21600.5, RN - 3600, RN + 100):
                    alarm(week, enabled, running, open_, last, RN)

# ── _num / limits / enable_needs_confirm ──
VALS = ["", " ", "0", "-0", "0.0", "50", " 50 ", "50.5", "1_0", "1__0", "_1", "1_", "٥٠", "５０", "1e2", "1E400", "nan",
        "NaN", "-inf", "Infinity", "+inf", "abc", "+7", ".5", "5.", ".", "0x10", "\u00a093\u2003", "\x1c94\x1f", "9\u200b5",
        None, 0, 0.0, -0.0, 50, 93.5, True, False, [], [1], {}, {"a": 1}, -3, 1e16, 1, 1.5, 2, 2.5, 3, 95, 95.0001,
        94.99, "95", "96", "100", "101", "-5"]
for v in VALS:
    for key in ("budget_pct", "x"):
        for default in (None, 95.0, -1.5):
            num({key: v}, "budget_pct", default)
num({}, "a", 95.0)
LV = ["", "0", "-5", "1", "1.5", "2", "2.5", "50", "95", "96", "100", "abc", "nan", "inf", None, 0, 60, True, "٥٠", " 97 "]
for v in LV:
    for key in ("budget_pct", "final_limit", "shutdown_limit", "manual_limit"):
        limits({key: v})
MODEV = ["off", "manual", "auto", "", None, "AUTO", "Manual", 5, True, 0, [], "x", " auto"]
NEWMODES = ["manual", "auto", "off", "", "MANUAL", "x"]
for mode in MODEV:
    for new in NEWMODES:
        for fin in ("95", "95.5", "97", None, "abc", "nan"):
            cfg = {"mode": mode} if fin is None else {"mode": mode, "final_limit": fin}
            confirm(cfg, new)
rl = random.Random(31)
for _ in range(800):
    cfg = {k: rl.choice(LV) for k in ("budget_pct", "final_limit", "shutdown_limit", "manual_limit") if rl.random() < 0.5}
    limits(cfg)
    if rl.random() < 0.7:
        cfg["mode"] = rl.choice(MODEV)
    confirm(cfg, rl.choice(NEWMODES))

# ── _parse_reset ──
TEXTS = ["Oct 26, 5:59pm", "oct 26, 5:59PM", "October 26, 5:59pm", "OCTOBER 26, 5:59 pm", "Sept 3, 12am", "Sep 3, 12:00am",
         "Sep 3, 12:00pm", "Feb 29, 1pm", "Feb 28, 11:59pm", "Dec 31, 11:59pm", "Jan 1, 12am", "Jan 2, 6:00am",
         "Foo 26, 5pm", "Oct 32, 5pm", "Oct 0, 5pm", "Oct 26, 13pm", "Oct 26, 99am", "Oct 26, 0am", "Oct 26, 5:60pm",
         "Oct 26, 5:5pm", "Oct 26, 5:599pm", "Oct 26 5pm", "Oct 26,5pm", "Oct  26,   5 pm", "Oct 26, 5", "Oct 26, 5:59",
         " Oct 26, 5pm ", "Oct 26, 5pm (extra)", "Oct ２６, ５pm", "Oct ٢٦, ٥:٣٠pm", "Oct\u00a026, 5pm",
         "Oct\x1c26,\x1f5pm", "Oct\u200b26, 5pm", "İan 2, 5pm", "Mayıs 3, 5pm", "Mayİs 3, 5pm", "May\u212a 3, 5pm",
         "ſep 3, 5pm", "Seps 3, 5pm", "Sepſ 3, 5pm", "Ma 3, 5pm", "Mar 3, 5Am", "Mar 3, 5aM", "Mar 3, 5 a m",
         "Jun 7, 7:07am", "Jul 4, 4:4pm", "Aug 31, 11:30pm", "Nov 30, 12:30am", "Apr 31, 3pm", "", "   ", "5pm", "Oct",
         "Oct 123, 5pm", "Oct 1, 123pm", "Oct 1, 1:２３pm", "\nOct 1, 1pm", "Oct 1, 1pm\nx"]
TZN = ["Europe/Istanbul", " Europe/Istanbul ", "UTC", "Etc/GMT+12", "Etc/GMT-14", "America/New_York", "Europe/Berlin",
       "Australia/Lord_Howe", "America/Havana", "Yok/Zone", "", "   ", "europe/istanbul", "../etc/passwd",
       "/usr/share/zoneinfo/UTC", "Turkey", "Europe/Istanbul\x00", "\u00a0UTC\u2003", "Europe/Istanbul/", "zone.tab"]
NOWS = [1_000_000.0, N17, its(2026, 10, 25, 11), its(2026, 12, 30, 10), its(2028, 3, 2, 12), its(2027, 12, 31, 23),
        its(2028, 2, 28, 12)]
for text in TEXTS:
    for now in NOWS:
        preset(text, "Europe/Istanbul", now)
    preset(text, "UTC", NOWS[2])
    preset(text, "America/New_York", NOWS[3])
for name in TZN:
    for text in ("Oct 26, 5:59pm", "Feb 29, 1pm", "Jan 1, 12:30am", "Foo 1, 1pm"):
        for now in NOWS[1:4]:
            preset(text, name, now)
# yıl devri: `dt < now - 86400` eşiği
for name in ("Europe/Istanbul", "America/New_York", "UTC", "Australia/Lord_Howe"):
    dt = datetime.datetime(2026, 10, 26, 17, 59, tzinfo=REAL_ZI(name)).timestamp()
    for now in (dt + DAY, dt + DAY + 1e-6, dt + DAY + 0.5, dt + DAY - 1, dt - 1, dt + 2 * DAY):
        preset("Oct 26, 5:59pm", name, now)
# yaz saati: atlanan ve tekrar eden duvar saatleri (fold=0)
DST_ZONES = ["Europe/Berlin", "America/New_York", "Australia/Lord_Howe", "America/Havana", "Europe/Dublin"]
for name in DST_ZONES:
    z = REAL_ZI(name)
    for at, b4, af in changes(z, 2026, 2028):
        lo_w, hi_w = sorted((at + b4, at + af))
        for w in (lo_w - 60, lo_w, (lo_w + hi_w) // 2, hi_w - 60, hi_w):
            wall = utc_wall(w)
            t0 = wall.replace(tzinfo=z).timestamp()
            if wall.replace(tzinfo=z, fold=1).timestamp() != t0:
                STATS["reset:dst_edge"] += 1
            for now in (t0 - 3 * DAY, t0 + DAY, t0 + DAY + 1):
                preset(fmt(wall), name, now)
# uç zamanlar (sabit dilimler): yıl 1/9999, time_t taşması
EXT_NOW = [253402300799.0, 253402214400.0, 3e11, 1e20, -1e20, -62135596800.0, -62135596800.0 + 40000, 0.0]
for name in ("UTC", "Etc/GMT+12", "Etc/GMT-14"):
    for now in EXT_NOW:
        for text in ("Dec 31, 11:59pm", "Jan 1, 12am", "Feb 29, 1pm", "Oct 26, 5:59pm"):
            preset(text, name, now)

# ── parse_usage ──
W = "Current week (all models): "
PU = [SAMPLE, "", None, W + "79% used", W + "79.5% used · resets Oct 26, 5:59pm (Europe/Istanbul)", W + "079% used",
      W + "1e5% used", W + "79 % used", "Current week (all models):79%used", W + "٧٩% used", W + "７９.５% used",
      W + "79% used · resets Oct 26, 5:59pm Europe/Istanbul", W + "79% used · resets  (Europe/Istanbul)",
      W + "79% used · resets Oct 26, 5:59pm (Yok/Zone)", W + "79% used • resets Oct 26, 5:59pm (UTC)",
      W + "79% used · resets Oct 26,\n 5:59pm (UTC)", W + "79% used\u00a0·\u00a0resets\u00a0Oct 26, 5:59pm\u00a0(UTC)",
      W + "79% used · resets Oct 26, 5:59pm (Europe/Istanbul) extra\nCurrent week (Fable): 54.5% used",
      "Current week (Fable): 54% used\nCurrent session: 3% used\n" + W + "10% used",
      W + "10% used\n" + W + "20% used · resets Jan 2, 6:00am (UTC)", "current week (all models): 79% used",
      "Current week (all models): % used", W + "79% used · resets Foo 26, 5pm (UTC)",
      W + "79% used · resets Oct 26, 5:59pm ((UTC))", W + "79% used · resets Oct 26, 5:59pm (UTC)(Europe/Berlin)",
      W + "79% used · resets Feb 29, 1pm (UTC)", "Current session: 0% used · resets Oct 25, 3:49pm (Europe/Istanbul)",
      W + "79% used · resets Oct 26, 5:59pm (\u00a0Europe/Berlin )", W + "79% used ·resets Oct 26, 5:59pm (UTC)"]
for t in PU:
    for now in (its(2026, 10, 25, 11), its(2028, 2, 1, 0), N17):
        pusage(t, now)
pusage(SAMPLE, 1e20)                    # `_parse_reset`: `now` takvime çevrilemez -> istisna
pusage(W + "50% used · resets Dec 31, 11:59pm (UTC)", 253402300799.0)
pusage(W + "50% used · resets Dec 31, 11:59pm (Etc/GMT-14)", 253402300799.0)

# ── usage_from_entries ──
EV = [None, [], {}, "abc", 5, True, 0, 1.5, [None, 5, "x", [1]], {"a": E[1]}, E, [E[1]], [E[0]], E[::-1]]
EDETAILS = ["Resets Nov 25, 6pm (Europe/Istanbul)", "resets   Nov 25, 6pm (UTC)", "RESETS Nov 25, 6pm (UTC)",
            "reſets Nov 25, 6pm (UTC)", "  Resets\u00a0Nov 25, 6pm (UTC)", "Nov 25, 6pm (UTC)", "Resets", "Resets ", "",
            None, 0, 5, ["a"], {"a": 1}, "Resets 12am (Europe/Istanbul)", "Resets Nov 25,\n6pm (UTC)",
            "\x1cresets\x1fNov 25, 6pm (UTC)", "Resetsx Nov 25, 6pm (UTC)", "Resets Nov 25, 6pm (UTC) ", True, 2.5]
ELABELS = ["Current week (all models)", "current week (all models)", "Current week (Fable)", None, 5,
           "Current week (all models)\n"]
EPCTS = ["92", 92, 92.5, "92.5", None, True, "x", 0, "٩٢", [1], -3]
for es in EV:
    entries(es, ENOW)
for d in EDETAILS:
    entries([{"label": ELABELS[0], "percent": "50", "detail": d}], ENOW)
for lab in ELABELS:
    for p in EPCTS:
        entries([{"label": lab, "percent": p, "detail": EDETAILS[0]}], ENOW)
# P5-06: "resets day N of 7 ·" ekli yeni biçim: satırdaki SON `resets` okunur
for d in ("Resets day 2 of 7 · resets Nov 25, 6pm (Europe/Istanbul)", "Resets day 2 of 7 · RESETS Nov 25, 6pm (UTC)", "day 2 of 7 · resets Nov 25, 6pm (UTC)",
          "Resets day 2 of 7 (x) · resets Nov 25, 6pm (UTC)", "Resets day 2 of 7", "Resets day 2 of 7 · xresets Nov 25, 6pm (UTC)", "Resets a · resets b · resets Nov 25, 6pm (UTC)"):
    entries([{"label": ELABELS[0], "percent": "50", "detail": d}], ENOW)
    pusage(W + "50% used · " + d, ENOW)
    pusage(W + "50% used · x\nCurrent week (Fable): 1% used · " + d, ENOW)
entries([{"percent": "50", "detail": "x"}], ENOW)
entries([{"label": ELABELS[0], "detail": EDETAILS[0]}], ENOW)
entries([{"label": ELABELS[0], "percent": "50"}], ENOW)
entries(E + [{"label": ELABELS[0], "percent": "10", "detail": "Resets Jan 1, 1am (UTC)"}], ENOW)
entries(E, 1e20)

# ── yaz saatli haftalar: gün sınırının tam anı, ±1 µs (aware ve tz=None) ──
CFG_AUTO = {"mode": "auto", "final_limit": "95"}
PCTS = [0, 10, 13.6, 27.1, 40.7, 54.3, 67.9, 81.4, 94, 95, 99.9]
WEEK_ZONES = ["Europe/Istanbul", "Europe/Berlin", "America/New_York", "Australia/Lord_Howe", "America/Havana",
              "Europe/Dublin", "Asia/Kathmandu", "UTC", "Etc/GMT-14", "Etc/GMT+12"]
rw = random.Random(7)


def week_scene(spec, reset):
    tz = tzobj(spec)
    start = datetime.datetime.fromtimestamp(reset, tz) - datetime.timedelta(days=7)
    b = [(start + datetime.timedelta(days=k)).timestamp() for k in range(1, 7)]
    if any(abs(y - x - DAY) > 1e-3 for x, y in zip(b, b[1:])):
        STATS["week:dst"] += 1
    u = U(rw.choice(PCTS), reset)
    for bk in b:
        for now in (bk - 1e-6, bk, bk + 0.5):
            decide(CFG_AUTO, U(rw.choice(PCTS), reset), now, spec, more=False)
        for now in (bk - 1e-6, bk):
            wdi(u, now, spec)
            label(u, now, spec)
    cap(CFG_AUTO, u, b[2], spec)
    day = {"mode": "auto", "final_limit": "95", "day_" + rw.choice(sq.DAYS): "50"}
    decide(day, U(rw.choice(PCTS), reset), b[0] + 3600, spec)


for name in WEEK_ZONES:
    z = REAL_ZI(name)
    resets = []
    for at, b4, af in changes(z, 2026, 2028)[:2] or [(1_790_000_000, 0, 0)]:
        resets += [at - 2 * DAY, at + 0.3 * DAY, at + 5.9 * DAY]
        mid = utc_wall(at + (b4 + af) // 2)      # atlanan/tekrar eden aralığın ortası (duvar saati)
        resets += [(mid + datetime.timedelta(days=j)).replace(tzinfo=z).timestamp() for j in (1, 6)]
    r0 = resets[0]
    resets += [r0 + 0.4, r0 + 5e-7, r0 + 1.5e-6, r0 + 0.9999996]     # mikro saniye yuvarlaması
    for reset in resets:
        for spec in (("zi", name), ("local", name)):
            week_scene(spec, reset)

# takvim günü (sıfırlanma yok): yerel gece yarısı çevresi
DAYCFG = {"mode": "manual", **{f"day_{d}": str(10 * (i + 1)) for i, d in enumerate(sq.DAYS)}}
for name in ("Europe/Berlin", "America/Havana", "Australia/Lord_Howe", "UTC", "Etc/GMT-14", "Etc/GMT+12",
             "Asia/Kathmandu"):
    z = REAL_ZI(name)
    base = (changes(z, 2026, 2027)[:1] or [(1_790_000_000, 0, 0)])[0][0]
    day0 = datetime.datetime.fromtimestamp(base, z).replace(hour=0, minute=0, second=0, microsecond=0, tzinfo=None)
    for d in range(-3, 4):
        midnight = (day0 + datetime.timedelta(days=d)).replace(tzinfo=z).timestamp()
        for spec in (("zi", name), ("local", name)):
            for now in (midnight - 1, midnight - 1e-6, midnight, midnight + 0.5):
                label(U(50), now, spec)
                decide(DAYCFG, U(35), now, spec, more=False)

# uç zamanlar (sabit dilimler; aware ve tz=None): yıl 1/9999, time_t taşması, mikro saniye yuvarlaması
EXT = [253402300799.0, 253402300799.5, 253402214400.0, 253401696000.0, 253402300800.0, 3e11, 1e18, 1e20, -1e20,
       -62135596800.0, -62135596800.5, -62135596800.0 + 0.5, -62135596800.0 + DAY, -62135596800.0 + 8 * DAY,
       -62135596800.0 + 8 * DAY + 43200, -1.5, -5e-7, 0.0, 5e-7]
for name in ("UTC", "Etc/GMT-14", "Etc/GMT+12"):
    for spec in (("zi", name), ("local", name)):
        for r in EXT:
            for now in (r, r + 3 * DAY, 1_790_000_000.0):
                decide(CFG_AUTO, U(50, r), now, spec)
            label(U(50), r, spec)


# ── tohumlu rastgele sahneler ──
def rnd_cfg(r):
    cfg = {}
    if r.random() < 0.95:
        cfg["mode"] = r.choice(["auto"] * 5 + ["manual"] * 5 + ["off", "", None, "AUTO", 5, True])
    for k in ("budget_pct", "final_limit", "shutdown_limit", "manual_limit"):
        if r.random() < 0.3:
            cfg[k] = r.choice(["50", "60", "80", "90", "93", "94", "95", "97", "", "abc", "0", 70, 99.5, None])
    if r.random() < 0.3:
        cfg["day_" + r.choice(sq.DAYS)] = r.choice(["10", "30", "50", "80", "x", 40, None])
    return cfg


def rnd_text(r):
    lines = []
    if r.random() < 0.5:
        lines.append(f"Current session: {r.randint(0, 100)}% used")
    if r.random() < 0.9:
        wall = datetime.datetime(2026, 1, 1) + datetime.timedelta(minutes=r.randrange(0, 2 * 365 * 24 * 60))
        zone = r.choice(["Europe/Istanbul", "UTC", "America/New_York", "Australia/Lord_Howe", "Yok/Zone", "Europe/Berlin"])
        tail = r.choice(["", f" · resets {fmt(wall)} ({zone})"])
        lines.append(f"{W}{r.choice([r.randint(0, 100), round(r.uniform(0, 100), 1)])}% used{tail}")
    if r.random() < 0.5:
        lines.append(f"Current week (Fable): {r.randint(0, 100)}% used")
    r.shuffle(lines)
    return "\n".join(lines)


rr = random.Random(20261208)
for _ in range(2500):
    name = rr.choice(WEEK_ZONES)
    spec = (rr.choice(["zi", "local"]), name)
    base = rr.uniform(1_770_000_000, 1_830_000_000)
    reset = rr.choice([None, 0, base + rr.uniform(0, 7 * DAY), float(round(base + rr.uniform(0, 7 * DAY))),
                       base - rr.uniform(0, 3 * DAY)])
    u = None if rr.random() < 0.05 else U(rr.choice([None] + PCTS + [rr.uniform(0, 100)]), reset,
                                         rr.choice([None, 54.0]), rr.choice([None, 0.0]))
    decide(rnd_cfg(rr), u, base, spec, more=rr.random() < 0.2)
    if rr.random() < 0.15:
        pusage(rnd_text(rr), base)

need = ["decide:ok", "decide:drain", "decide:shutdown", "decide:stop", "decide:error", "reason:unread",
        "reason:no_manual", "reason:unresolved", "reason:cap", "reason:limit", "label:reset", "label:calendar",
        "label:error", "cap:manual_day", "cap:auto", "cap:none", "cap:error", "wdi:0", "wdi:3", "wdi:6", "wdi:error",
        "week:dst", "reset:ok", "reset:none", "reset:zone_fail", "reset:error", "reset:rolled", "reset:dst_edge",
        "parse:full", "parse:no_reset", "parse:none", "parse:error", "entries:usage", "entries:none", "entries:error",
        "num:default", "num:value", "confirm:True", "confirm:False", "reopen:True", "reopen:False", "alarm:True",
        "alarm:False"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")


# ── dilim tabloları: Rust `TableZone` (ilk ofset + geçişler) ──
def table(off):
    first = off(LO)
    trans, t, cur = [], LO, first
    while t < HI:
        n = min(t + 12 * 3600, HI)
        if off(n) == cur:
            t = n
            continue
        lo, hi = t, n
        while hi - lo > 1:
            mid = (lo + hi) // 2
            lo, hi = (mid, hi) if off(mid) == cur else (lo, mid)
        cur = off(hi)
        trans.append([hi, cur])
        t = hi
    return [first, trans]


zones = {}
for key in sorted(ZI_USED):
    zones["zi:" + key] = table(lambda t, z=REAL_ZI(key): int(datetime.datetime.fromtimestamp(t, z).utcoffset().total_seconds()))
for name in sorted(TZ_USED):
    os.environ["TZ"] = name
    time.tzset()
    zones["tz:" + name] = table(lambda t: time.localtime(t).tm_gmtoff)

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for old in glob.glob(os.path.join(dst, PREFIX + "*")):
    os.remove(old)


def write_gz(path, text):
    with open(path, "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write(text.encode())


for name, lines in sorted(OUT.items()):
    write_gz(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "".join(x + "\n" for x in lines))
write_gz(os.path.join(dst, PREFIX + "zones.json.gz"), json.dumps(zones, separators=(",", ":"), sort_keys=True))
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dilim:", len(zones), "geçiş:", sum(len(v[1]) for v in zones.values()))
print("dallar:", dict(sorted(STATS.items())))
