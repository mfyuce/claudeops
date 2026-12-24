#!/usr/bin/env python3
"""C8a dilimi `jobs2`: `py/claudeops/steward_jobs.py` saf kısmının İKİNCİ yarısının (hızlı yol ayrıştırıcısı, `.sql`
dosyası, iş türü kataloğu, servis adresi doğrulaması, çok parçalı dosya adı, yanıt gövdesi, tekilleştirme anahtarı)
beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş/None girdi, eksik anahtar, yanlış tip; eşikler: `.sql` boyut sınırı
65536 bayt ve çok baytlı sınır, 2000 karakterlik spec, 255 karakterlik dosya adı, 22/6 sütun genişliği, autojunk'un 200
öğe sınırı, JSON tam sayı basamak sınırı 4300 ve iç içe derinlik; JSON C tarayıcısının kenarları; `urlsplit` güvenlik
denetimleri: C0 ve `\\t\\r\\n`, köşeli parantezli host, IPv6/IPvFuture, NFKC), Python testlerinin
(`test_steward_jobs.TestParseAutoRequest`, servis adresi sahneleri, `test_steward_job_gate_and_qcap.KindsCatalogue`)
sahneleri ve tohumlu rastgele sahneler. Çıktı `fixtures/c8a/steward_jobs.<işlev>.jsonl.gz` (satır biçimi
`harness::Case`; Python istisnası `{"__error__": sınıf, "msg": ileti}`). `jobs1` aynı öneki kullandığından YALNIZ bu
üreticinin dosyaları (`OWN`) silinip yeniden yazılır; sabitler `consts2`de. `_seq_ratio` modül işlevi değil:
`difflib.SequenceMatcher(None, a, b).ratio()` yardımcısının paritesi. `_parse_json` baytları onaltılık yazılır.

Python'un geçerli saydığı ama vektöre yazılamayan ya da `serde_json`un tutamadığı sonuçlar (NaN/sonsuz, i64/u64 dışı
tam sayı, eşi olmayan vekil) yazılmaz, `skip:<işlev>` sayılır (Rust `BadValue`; taşınmadı). Python'un `RecursionError`
sınırı (~1000) ile Rust'ın `JSON_MAX_DEPTH` (512) arası derinlik kullanılmaz. Ağ ve `~/.claude` yok (`env.isolate`).
Kullanım: `python3 -I parity/c8a_jobs2.py`.
"""
import collections, contextlib, difflib, gzip, inspect, json, os, random, re, sys, unicodedata, urllib.parse

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
from claudeops import steward_jobs as sj  # noqa: E402

PREFIX = "steward_jobs."
NOW = 1_800_000_000.0
OWN = ["consts2", "validate_url", "_safe_filename", "_parse_json", "make_idempotency_key", "parse_auto_request",
       "sql_from_file_text", "parse_kinds", "closest_kinds", "file_rule_text", "format_kinds", "_seq_ratio", "_urlsplit"]
LIMIT = {"validate_url": 4000, "_safe_filename": 1500, "_parse_json": 2500, "make_idempotency_key": 1500,
         "parse_auto_request": 5000, "sql_from_file_text": 2000, "parse_kinds": 1500, "closest_kinds": 3000,
         "format_kinds": 3000, "_seq_ratio": 3000, "_urlsplit": 4000}
OUT, SEEN, STATS = {}, set(), collections.Counter()
I64, U64 = -(2 ** 63), 2 ** 64


def enc(v):
    if isinstance(v, dict):
        return {k: enc(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [enc(x) for x in v]
    if isinstance(v, (set, frozenset)):
        return sorted(enc(x) for x in v)
    return v


def representable(v):
    """`serde_json::Value`nun tuttuğu ve vektöre yazılabilen değer mi."""
    if v is None or isinstance(v, bool):
        return True
    if isinstance(v, int):
        return I64 <= v < U64
    if isinstance(v, float):
        return v == v and v not in (float("inf"), float("-inf"))
    if isinstance(v, str):
        try:
            v.encode("utf-8")
        except UnicodeEncodeError:
            return False
        return True
    if isinstance(v, dict):
        return all(representable(k) and representable(x) for k, x in v.items())
    if isinstance(v, (list, tuple)):
        return all(representable(x) for x in v)
    return True


@contextlib.contextmanager
def deep_ok():
    """Üreticinin KENDİ özyinelemeli yardımcıları (`enc`, `representable`, `json.dumps`) derin sonuçta (ör. 500 kat iç
    içe liste) Python'un ~1000 çerçevelik sınırına takılmasın: sınır YALNIZ bunlar için yükseltilir; sınanan işlev
    (`fn()`) her zaman yüklü Python'un varsayılan sınırıyla koşar (davranışı değişmez)."""
    old = sys.getrecursionlimit()
    sys.setrecursionlimit(max(old, 20_000))
    try:
        yield
    finally:
        sys.setrecursionlimit(old)


def nesting(v):
    """İç içe kap derinliği (yinelemesiz): `[]` 1, `[[]]` 2, skaler 0."""
    best, stack = 0, [(v, 1)]
    while stack:
        x, d = stack.pop()
        if isinstance(x, dict):
            best = max(best, d)
            stack.extend((y, d + 1) for y in x.values())
        elif isinstance(x, list):
            best = max(best, d)
            stack.extend((y, d + 1) for y in x)
    return best


# `serde_json::from_str` (harness satır okuması) 128 kat iç içelikte durur (`unbounded_depth` özelliği yok, Cargo.toml
# değişmez): daha derin sonuç `{"__deep__": json.dumps(ret, ensure_ascii=False)}` olarak yazılır; Rust testi kendi
# sonucunu `pyc::json_dumps` ile aynı metne çevirip karşılaştırır (sıra, sayı biçimi ve içerik birebir).
DEEP_RET = 64


def add(name, args, fn):
    """`args`: Python parametre adlarıyla kayıt; `fn()` gerçek çağrı. Python istisnası da vektördür (Rust `Err`)."""
    assert name in OWN, name
    assert representable(args), (name, args)
    before = json.loads(json.dumps(enc(args), allow_nan=False))
    try:
        ret = fn()
    except Exception as e:  # noqa: BLE001  (RecursionError dahil)
        ret = {"__error__": type(e).__name__, "msg": str(e)[:300]}
    with deep_ok():
        ret = enc(ret)
        if not representable(ret):
            STATS["skip:" + name] += 1
            return ret
        if nesting(ret) > DEEP_RET:
            STATS["deep:" + name] += 1
            out = {"__deep__": json.dumps(ret, ensure_ascii=False, allow_nan=False)}
        else:
            out = ret
    line = json.dumps({"args": before, "ret": out, "now": NOW}, ensure_ascii=False, separators=(",", ":"),
                      allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


def err(r):
    return isinstance(r, dict) and "__error__" in r


# ── sarmalar: çağrı + vektör + dal sayımı ──
def url(u):
    if isinstance(u, str):
        # `validate_url` şemayı yalnız http/https diye süzdüğünden `urlsplit` farkı (ör. rakamla başlayan şema) orada
        # görünmeyebilir: ayrıştırıcının kendisi de doğrudan vektör (`_urlsplit`, modül işlevi değil)
        s = add("_urlsplit", {"url": u}, lambda: list(urllib.parse.urlsplit(u)))
        if err(s):
            STATS["split:error"] += 1
        else:
            STATS["split:" + ("no_scheme" if not s[0] else "alpha" if s[0][0].isalpha() else "nonalpha")] += 1
    r = add("validate_url", {"url": u}, lambda: sj.validate_url(u))
    if not err(r):
        STATS["url:ok"] += 1
        return r
    m = r["msg"]
    STATS["url:" + ("nfkc" if "NFKC" in m else "bracket" if "Invalid IPv6 URL" in m else
                    "ip" if ("IPv" in m or "appear" in m) else "userinfo" if "kullanıcı" in m else
                    "scheme_host" if "host içermeli" in m else "other")] += 1
    return r


UNSAFE = re.compile(r'[\x00-\x1f\x7f"\\]')


def fname(n):
    r = add("_safe_filename", {"name": n}, lambda: sj._safe_filename(n))
    STATS["fname:" + ("default" if r == "file" else "cut" if len(r) == 255 else "plain")] += 1
    STATS["fname:sub"] += bool(n and UNSAFE.search(os.path.basename(n)))


def pjson(raw):
    r = add("_parse_json", {"raw": raw.hex()}, lambda: sj._parse_json(raw))
    STATS["json:" + ("error" if err(r) else "empty" if r == {} else "ok")] += 1


def idem(sid, project, kind, params, spec, shas):
    add("make_idempotency_key", {"sid": sid, "project": project, "kind": kind, "params": params, "spec_text": spec,
                                 "file_shas": list(shas)},
        lambda: sj.make_idempotency_key(sid, project, kind, params, spec, shas))
    STATS["idem"] += 1


def auto(body, kinds=None):
    args = {"body": body}
    if kinds is not None:
        args["auto_kinds"] = sorted(kinds)
    r = add("parse_auto_request", args,
            lambda: sj.parse_auto_request(body) if kinds is None else sj.parse_auto_request(body, kinds))
    if err(r):
        STATS["auto:error"] += 1
    elif r is None:
        STATS["auto:none"] += 1
    elif "sql_file" in r:
        STATS["auto:sql_file"] += 1
    else:
        STATS["auto:ok"] += 1
        STATS["auto:files"] += bool(r["files"])
        STATS["auto:spec"] += bool(r["spec_text"])
        STATS["auto:sql_text"] += r["kind"] == "sql_readonly" and "{" not in (body or "")
    return r


def sqlf(text, limit=None):
    args = {"text": text}
    if limit is not None:
        args["limit"] = limit
    r = add("sql_from_file_text", args,
            lambda: sj.sql_from_file_text(text) if limit is None else sj.sql_from_file_text(text, limit))
    STATS["sqlfile:" + ("ok" if r else "none")] += 1


def kinds(body):
    r = add("parse_kinds", {"body": body}, lambda: sj.parse_kinds(body))
    items = body.get("kinds", body) if isinstance(body, dict) else body
    STATS["kinds:" + ("dict" if isinstance(items, dict) else "list" if isinstance(items, list) else "other")] += 1
    return r


def closest(kind, names, n=None):
    args = {"kind": kind, "names": list(names)}
    if n is not None:
        args["n"] = n
    add("closest_kinds", args, lambda: sj.closest_kinds(kind, names) if n is None else sj.closest_kinds(kind, names, n))
    low = (kind or "").lower().strip("`")
    STATS["closest:call"] += 1
    STATS["closest:sub"] += any(low and (low in str(x).lower() or str(x).lower() in low) for x in names if x)
    STATS["closest:autojunk"] += any(len(str(x).lower()) >= 200 for x in names if x)


def rule(m=None):
    add("file_rule_text", {} if m is None else {"max_files": m},
        lambda: sj.file_rule_text() if m is None else sj.file_rule_text(m))
    STATS["rule"] += 1


def fmt(service, rows, kind=None):
    args = {"service": service, "rows": rows}
    if kind is not None:
        args["kind"] = kind
    r = add("format_kinds", args,
            lambda: sj.format_kinds(service, rows) if kind is None else sj.format_kinds(service, rows, kind))
    if err(r):
        STATS["fmt:error"] += 1
        return
    STATS["fmt:" + ("table" if not kind else "missing" if "tür yok" in r else "detail")] += 1
    STATS["fmt:unavailable"] += "KULLANILAMAZ" in r or " hayır " in r.split("\n", 2)[-1][22:36]


def ratio(a, b):
    add("_seq_ratio", {"a": a, "b": b}, lambda: difflib.SequenceMatcher(None, a, b).ratio())
    STATS["ratio"] += 1
    STATS["ratio:autojunk"] += len(b) >= 200


# ── sabitler (satır içi desenler kaynak koddan, urlsplit biçimi yüklü Python'dan) ──
def inline(fn, rx):
    m = re.search(rx, inspect.getsource(fn))
    assert m, fn.__name__
    return m.group(1)


UP_SRC = inspect.getsource(urllib.parse)
VARIANT = ("bracketed_netloc" if hasattr(urllib.parse, "_check_bracketed_netloc") else
           "bracketed_host" if hasattr(urllib.parse, "_check_bracketed_host") else "none")
DELIMS = "/?#@:"
add("consts2", {}, lambda: {
    "JOB_AUTO_KINDS": sorted(sj.JOB_AUTO_KINDS), "KINDS_HINT": sj.KINDS_HINT,
    "_SQL_FENCE_RE": sj._SQL_FENCE_RE.pattern, "_SQL_START_RE": sj._SQL_START_RE.pattern,
    "flags": [[bool(r.flags & re.I), bool(r.flags & re.S)] for r in (sj._SQL_FENCE_RE, sj._SQL_START_RE)],
    "sql_file": inline(sj.parse_auto_request, r're\.search\(r"(.+?)", first\[0\]'),
    "file_token": inline(sj.parse_auto_request, r're\.search\(r"(.+?)", t2\)'),
    "unsafe_filename": inline(sj._safe_filename, r"re\.sub\(r'(.+?)', \"_\", base\)"),
    "nfkc_delims": [c for c in range(0x110000) if not 0xD800 <= c <= 0xDFFF and chr(c) not in DELIMS
                    and any(x in unicodedata.normalize("NFKC", chr(c)) for x in DELIMS)],
    "urlsplit": {"variant": VARIANT, "c0_strip": hasattr(urllib.parse, "_WHATWG_C0_CONTROL_OR_SPACE"),
                 "scheme_first_alpha": "url[0].isascii() and url[0].isalpha()" in UP_SRC},
    "int_max_str_digits": sys.get_int_max_str_digits()})
print("python:", sys.version.split()[0], "urlsplit:", VARIANT)

# ── validate_url: test_steward_jobs servis adresi sahneleri + kenarlar ──
URLS = [
    "http://h", "https://h/", "http://h/x/", "http://h/x//", "http://127.0.0.1:8080", "http://127.0.0.1:8080/api/",
    "HTTP://H/Path", "Https://Example.COM:443/a/b/", "ftp://h", "http://u:p@h", "http://h/?q=1", "http://u@h",
    "http://:p@h", "http://@h", "http://:@h", "http://h/?", "http://h/#", "http://h#f", "http://h?q", "http://h?",
    "", None, "   ", " http://h ", "\thttp://h", "http://h\n", "ht\ttp://h", "http://h\r\n/x", "\x00http://h",
    "\x01\x02http://h", "\x7fhttp://h", "\u00a0http://h", "\u2003http://h\u3000", "\x1chttp://h", "http:h", "http:/h",
    "http:///h", "http://", "//h", "h", "localhost:8080", "1http://h", "+http://h", "a+b-c.d://h", "-x://h",
    "http://[::1]", "http://[::1]:80/x", "http://[fe80::1%eth0]/", "http://[fe80::1%]/", "http://[fe80::1%a%b]/",
    "http://[::1", "http://::1]", "http://[1.2.3.4]", "http://[v1.x]", "http://[vZ.x]", "http://[v1.]", "http://[V1.x]",
    "http://[v.x]", "http://[vab12.:]", "http://a[::1]", "http://[::1]x", "http://[::1]:x", "http://u@[::1]:8",
    "http://[x]@h", "http://[::1]@h", "http://u:p@[::1]", "http://[::ffff:1.2.3.4]", "http://[::ffff:1.2.3.04]",
    "http://[::ffff:256.1.1.1]", "http://[::1.2.3]", "http://[1:2:3:4:5:6:7:8]", "http://[1:2:3:4:5:6:7:8:9]",
    "http://[1::2::3]", "http://[:1::2]", "http://[1::2:]", "http://[::]", "http://[:::]", "http://[12345::1]",
    "http://[g::1]", "http://[1:2:3:4:5:6:7::]", "http://[::1:2:3:4:5:6:7]", "http://[1:2:3:4:5:6:7]",
    "http://[::\uff11]", "http://[1:2:3:4:5:6:1.2.3.4]", "http://[1:2:3:4:5:6:7:1.2.3.4]", "http://[::0:0000]",
    "http://[00000::]", "http://[1:]", "http://[:1]", "http://[]", "http://[]:80", "http://[::1][::2]",
    "http://[::1]]", "http://[[::1]", "http://h:port", "http://h:", "http://:80", "http://h%41", "http://ex\u2100ample",
    "http://h\uff0fx", "http://\uff1a80", "http://\u00e9x.com", "http://xn--x.com", "http://h\u2047", "http://u\uff20h",
    "http://h\u2024", "http://\ufb01le", "http://h/\u2100", "http://h?\u2100", "http://h#\u2100", "http://\u00e9@h",
    "http://h\ufe55", "http://h\u2a74", "javascript:alert(1)", "http:\\\\h", "http://h\\x", "http://h@", "http://u@",
    "http://h:80@x:90", "http://a@b@c", "http://a@b:c@d", "http://h/a?b#c", "http://h/a#b?c", "https://h//", "http://h///",
    "http://h/a b/", "http://h/%2F/", "HTTPS://[::1]/", "http://[FE80::A%Eth0]:1/x/", "hTtP://Ü.example/",
    # NP-6: http yalnız loopback/özel ağ literali
    "http://LocalHost:9/a/", "http://127.9.9.9", "http://10.1.2.3:8080", "http://172.16.0.1", "http://172.31.255.255",
    "http://172.32.0.1", "http://192.168.1.5", "http://192.169.0.1", "http://8.8.8.8", "http://169.254.1.1",
    "http://0.0.0.0", "http://010.0.0.1", "http://10.0.0.1.", "http://localhost.", "http://[fc00::1]",
    "http://[fdff::1]:80", "http://[fe00::1]", "http://[fe80::1]", "http://[::ffff:10.0.0.1]",
    "http://[::ffff:8.8.8.8]", "http://[::ffff:127.0.0.1]", "http://[fc00::1%Eth0]", "http://[::1%x]",
]
for u in URLS:
    url(u)
UWRAP = [("", ""), (" ", " "), ("\t", ""), ("", "\n"), ("\x00", ""), ("\u00a0", ""), ("\x1f", "\x1f")]
USCHEME = ["http", "https", "HTTP", "ftp", "", "h1+.-", "1h", "javascript", "hTTps"]
USEP = ["://", "://", "://", ":", ":/", ":///", "//", ""]
UUSER = ["", "", "", "u@", "u:p@", ":@", "@", "u:@", ":p@", "a@b@", "ü@"]
UHOST = ["h", "example.com", "127.0.0.1", "[::1]", "[fe80::1%eth0]", "[v7.abc]", "[1.2.3.4]", "[zz]", "", "ex\u2100.com",
         "é.com", "[::1", "::1]", "H.COM", "[::ffff:10.0.0.1]", "[1::2::3]", "x\uff1fy", "a[b]", "[::1]x"]
UPORT = ["", "", "", ":80", ":", ":x", ":65536"]
UPATH = ["", "/", "/a", "/a/", "/a//", "//", "/ç", "/a b", "a"]
UTAIL = ["", "", "", "?", "?q=1", "#", "#f", "?a#b"]
ru = random.Random(2_020)
for _ in range(3000):
    pre, post = ru.choice(UWRAP)
    u = pre + ru.choice(USCHEME) + ru.choice(USEP) + ru.choice(UUSER) + ru.choice(UHOST) + ru.choice(UPORT) + \
        ru.choice(UPATH) + ru.choice(UTAIL) + post
    if ru.random() < 0.05:
        k = ru.randrange(len(u) + 1)
        u = u[:k] + ru.choice("\t\r\n") + u[k:]
    url(u)

# ── _safe_filename ──
NAMES = ["", None, "a.txt", "/x/y/z.pdf", "dir/", "/", "a\x00b", 'a"b\\c', "\x7f", "x" * 300, "ç" * 300, "/" + "y" * 256,
         "..", "a/../b", "\t\n", "😀" * 260, "a\\b/c", "file", "\x1f", "x" * 255, "x" * 256, "\u2028a", "a\x80b", " ",
         "//", "a//", "\\", "y/" + "ğ" * 254 + "\x01", "rapor 1.csv"]
for n in NAMES:
    fname(n)
rf = random.Random(3_030)
for _ in range(600):
    n = "".join(rf.choice(["a", "/", "\\", '"', "\x00", "\x1f", "\x7f", "ç", "😀", " ", ".", "\n"])
                for _ in range(rf.choice([0, 1, 2, 5, 20, 254, 255, 256, 300])))
    fname(n)

# ── _parse_json ──
RAWS = [b"", b"{}", b"[]", b'{"a":1}', b' {"a": [1, 2.5, -0.0, 1e5, 1E-2, true, false, null]} ', b"5", b'"s"', b"null",
        b"\xef\xbb\xbf{}", b"\xff", b"{", b"{}x", b"{} ", b"{}\n", b"\n\t{}\r", b"{}\x0b", b"\x0b{}", b"[1,]", b'{"a":1,}',
        b"01", b"-", b"-0", b"-0.0", b"1.", b".5", b"1e", b"1e+", b"1.5e", b"1E5", b"1e-400", b"NaN", b"Infinity",
        b"-Infinity", b"[NaN, x]", b"[1e400, x]", b"[1e400]", b"nul", b"tru", b"fals", b'"\\ud83d\\ude00"',
        b'"\\ud83d"', b'"\\ud83dx"', b'"\\udc00"', b'"\\u00e9"', b'"\\u00E9"', b'"\\x"', b'"a\nb"', b'"a\x7fb"',
        b'"\\/\\b\\f\\n\\r\\t\\"\\\\"', b'{"a":1,"a":2}', b'{"b":1,"a":2,"b":3}', b'{"a":NaN,"a":1}',
        b'{"\\ud800":1}', b"9" * 4300, b"9" * 4301, b"-" + b"9" * 4301, b"18446744073709551615",
        b"18446744073709551616", b"-9223372036854775808", b"-9223372036854775809", b"[" * 100000,
        b"[" * 30 + b"]" * 30, b"[" * 500 + b"]" * 500, b'{"a":' * 40 + b"1" + b"}" * 40, b'"\xc3\xa9"',
        b'"\xed\xa0\x80"', b"  ", b"\x00", b'{"\\u0000": 1}', b"[1 2]", b'{"a" 1}', b"{1: 2}", b"'a'", b"[-]",
        b"[-Infinity]", b"[-Inf]", b"[--1]", b"[1.e5]", b"[1e5.5]", b"[0x10]", b"[00]", b"[-01]", b"[1.5E+3]",
        b'["\\u12"]', b'["\\uZZZZ"]', b'["\\ud800\\uZZZZ"]', b'["\\ud800\\u0041"]', b'["\\ud800\\udc00"]',
        b'"\\ud800\\udc00', b'"\\', b'"\\u004', b'"\\u0041', b'[1,\n2]', b'{"a":{"b":[{}]}}', b"[true,false,null]",
        b"[1e5, 1.0, 10, 0.1, 123456789012345678]", b'"\\u2028\xe2\x80\xa8"', b"\r\n", b"[\"\t\"]", b"{\"\":0}",
        "[\"ç😀\", 1.25e-7]".encode(), b"\xc3", b"[1]\x00", b"\xef\xbb\xbf"]
for raw in RAWS:
    pjson(raw)
JPIECES = [b"{", b"}", b"[", b"]", b",", b":", b'"a"', b'"b"', b"1", b"-2.5e3", b"true", b"null", b" ", b"\n", b"NaN",
           b'"\\u00e9"', b'"\\ud83d"', b"0", b"x", b"\x00", "ç".encode(), b"\\", b"e", b"."]
rj = random.Random(4_040)
for _ in range(2500):
    pjson(b"".join(rj.choice(JPIECES) for _ in range(rj.choice([1, 2, 3, 5, 8, 13]))))
for _ in range(500):  # geçerli iç içe değerler
    def val(depth):
        k = rj.random()
        if depth > 3 or k < 0.4:
            return rj.choice([0, 1, -1, 2.5, -0.0, 1e16, 1e-7, True, False, None, "", "a", "é\n\"\\", "😀", 2 ** 63 - 1])
        if k < 0.7:
            return [val(depth + 1) for _ in range(rj.randrange(4))]
        return {rj.choice(["a", "b", "ç", ""]): val(depth + 1) for _ in range(rj.randrange(4))}
    text = json.dumps(val(0), ensure_ascii=rj.random() < 0.5, indent=rj.choice([None, 1]))
    pjson(text.encode())

# ── make_idempotency_key ──
SHA = ["a" * 64, "0" * 64, "f" * 64, "b" * 64]
PARAMS = [{}, None, {"b": 1, "a": 2}, {"z": {"y": 1, "x": [3, {"d": 4, "c": 5}]}}, [1, 2], "s", 5, 1.5, -0.0, 1e16,
          0.1, True, {"ç": "é", "a": "😀", "\x01": "\t\"\\"}, {"sql": "SELECT 1"}, {"n": 2 ** 63 - 1, "m": -2 ** 63},
          {"": None}, {"B": 1, "a": 1, "_": 1, "1": 1, "Ä": 1, "ä": 1}, [{"b": 1, "a": 2}], 1e-7, 123.0]
for p in PARAMS:
    for spec in ("", None, "metin", "çok\nsatır \"tırnak\" \\"):
        for shas in ([], SHA[:1], SHA[::-1], ["Z", "a", "ç"]):
            idem("default", "mkt", "embed", p, spec, shas)
for sid, project, kind in (("", "", ""), ("iso", "kitap:2", "sql_readonly"), ("ç", "😀", "x y"), ("a:b", "c", "d")):
    idem(sid, project, kind, {"k": 1}, "s", SHA[:2])
ri = random.Random(5_050)
for _ in range(400):
    p = {ri.choice(["a", "b", "c", "ç", "A"]): ri.choice([1, "x", None, [1, 2], {"q": ri.random()}]) for _ in range(3)}
    idem(ri.choice(["default", "iso"]), ri.choice(["mkt", "kitap"]), ri.choice(sorted(sj.JOB_AUTO_KINDS)), p,
         ri.choice(["", None, "spec"]), ri.sample(SHA, ri.randrange(5)))

# ── parse_auto_request: test_steward_jobs.TestParseAutoRequest + kenarlar ──
BODIES = [
    "sql_readonly SELECT 1", "sql_readonly ```sql\nWITH a AS (SELECT 1) SELECT * FROM a;\n```",
    'sql_readonly {"sql": "SELECT 2", "max_rows": 5}', 'sql_readonly {"max_rows": 5}', "sql_readonly DROP TABLE x",
    "llm_script {}", "embed {bozuk json", "embed kitap.pdf", 'import_shamela {"tag": "t"} data/k.json lutfen sirala',
    "EMBED {}", "sql_readonly varaka_istek/b.sql Tirmizi pasajlari",
    "", None, "   ", "sql_readonly", "sql_readonly ", "`sql_readonly` SELECT 1", "SQL_READONLY select 1",
    "sql_readonly   select\t1;;", "sql_readonly SELECT 1 ;", "sql_readonly ```SELECT 1```", "sql_readonly ```sql SELECT 1 ```",
    "sql_readonly ```SQL\nselect 2\n```", "sql_readonly ``````", "sql_readonly ```sql```", "sql_readonly ```\nDELETE x\n```",
    "sql_readonly ```sql\nselect 1\n``` sonra", "sql_readonly ```ſql select 1```", "sql_readonly ```a``````",
    "sql_readonly WITHx AS", "sql_readonly selectx", "sql_readonly select_1", "sql_readonly select", "sql_readonly with",
    "sql_readonly ſelect 1", "sql_readonly wİth a AS (select 1) select 2", "sql_readonly wıth 1", "sql_readonly SELECTé",
    "sql_readonly select\u0301 x", "sql_readonly \u2003select 1", "sql_readonly \x1cselect 1", "sql_readonly select1",
    "sql_readonly a.SQL", "sql_readonly `a.sql`, not", "sql_readonly a.sql;", "sql_readonly select.sql",
    "sql_readonly with.sql x", "sql_readonly a.ſql", "sql_readonly a.sql\nb c", "sql_readonly " + "x" * 10 + ".sql " + "y" * 3000,
    "sql_readonly .sql", "sql_readonly a.sqlx", "sql_readonly a.sql", "sql_readonly a.sql select 1", "sql_readonly ;a.sql;",
    "sql_readonly SELECT '{'", 'sql_readonly x {"sql":"s"} y.csv z', 'sql_readonly {"sql": 5}', "sql_readonly {} SELECT 1",
    'sql_readonly {"sql": null}', 'sql_readonly {"a": NaN}', 'sql_readonly {"a": NaN, "sql": 1}',
    "embed {}", "embed {} ", "embed [1] {}", 'embed {} {"b":1}', 'embed {"a":1}trailing', 'embed x{"a":1}y',
    'embed {"a": NaN}', 'embed {"a": 1e999}', 'embed {"a": [1,}', 'embed {"a":"\\u00e9"}', 'embed {"a":"é"} é.md',
    'embed {"a":1,"a":2}', "embed {} a/b `c.txt`, d;", "embed {} a.toolongext a.1234567 a.123456 .x / x/ ` ` ;;",
    "embed {} çok güzel", "embed {} " + "w " * 1500, 'embed {"k": {"n": [1, {"m": null}]}} f.json',
    'import_registry {"x": 1}', "import_registry", "embed\u00a0{}", "embed\t{}\n", 'embed {"a":"\\ud800"}',
    'embed {"a":' + "[" * 100000, 'embed {"a":' + "[" * 30 + "]" * 30 + "}", 'embed {"a":' + "[" * 400 + "]" * 400 + "}",
    'embed {"a": 18446744073709551616}', 'embed {"a": ' + "9" * 4301 + "}", 'embed {"a": 123456789012345678}',
    "`embed`  {}", "em`bed {}", "embed{}", "İMPORT_REGISTRY {}", "Import_Shamela {} a.json", "embed {}x.json",
    "embed {\n} kitap.pdf\n", 'embed {"a": "}"} b', "embed {\"a\": 1} {", "embed { } a.b/c", "embed {}\u3000a.json",
    'embed {"\\ud800": 1, "\\ud800": 2}', 'embed {"a": NaN, "a": 1}', "embed {}  \x1cnot\x1c a",
]
for b in BODIES:
    auto(b)
for b in ("llm_script {}", "embed {}", "EMBED {}", "sql_readonly select 1", "x {}", "", "sql_readonly a.sql"):
    for ks in ([], ["llm_script"], ["EMBED"], ["sql_readonly"], ["embed", "x"], ["x", "sql_readonly", ""]):
        auto(b, ks)
KIND_T = ["sql_readonly", "SQL_READONLY", "embed", "import_registry", "import_shamela", "`embed`", "llm_script", "x"]
REST_T = ["SELECT 1", "select", "with", "a.sql", "`b.sql`,", "x/y", "z.json", "note", "{}", '{"sql": "s"}', '{"a": 1}',
          "{bozuk", "```sql", "```", ";", ",", "çık", "😀", "{", "}", "[1]", "  ", "\n", "DROP", "a.b", ".x", "--"]
ra = random.Random(6_060)
for _ in range(3000):
    body = ra.choice(KIND_T) + ra.choice([" ", "  ", "\t", "\n", ""]) + \
        " ".join(ra.choice(REST_T) for _ in range(ra.randrange(6)))
    auto(body)

# ── sql_from_file_text ──
SQLS = ["", None, "SELECT 1", "-- c\n\nWITH a AS (SELECT 1) SELECT * FROM a;\n", "DELETE FROM x",
        "SELECT 1 " + "x" * 70000, "SELECT " + "x" * (65536 - 7), "SELECT " + "x" * (65537 - 7),
        "SELECT " + "é" * 32764, "SELECT " + "é" * 32765, "  -- c\n  select 1;;; ", "--\n--\n", "\n\n\nselect 1",
        "select 1\r\n;", "-- a\r\nselect 1", "\x0bselect 1", "\u2028select 1", "with", "withx", "SeLeCt *",
        "/* c */ select 1", "select 1; -- trailing", "\x1c-- x\x1cselect 1", "--select 1", " --x\nwith a as (select 1)\n",
        "select 1\n;\n", "ſelect 1", "wİth 1", ";", "\n", "   \n\t\n", "-- yalnız yorum", "select\u0301", "-\n-select 1"]
for s in SQLS:
    sqlf(s)
for s in ("SELECT 1", "SELECT 12345", "é" * 3 + "select", ""):
    for limit in (0, -1, 8, 9, 10, 12, 65536):
        sqlf(s, limit)
LINES = ["-- yorum", "", "  ", "select 1", "WITH a AS (select 1)", "select * from a;", ";", "DELETE x", "\t-- x", "--"]
rs = random.Random(7_070)
for _ in range(1000):
    sqlf(rs.choice(["\n", "\r\n", "\r", "\x1c"]).join(rs.choice(LINES) for _ in range(rs.randrange(6))))

# ── parse_kinds: KindsCatalogue + kenarlar ──
ROWS = [{"name": "import_pdf", "writes": True, "params": {"kaynak": "x", "limits": {"value_max_chars": 200}}},
        {"name": "embed", "writes": True, "params": {"eser_list": "y"}},
        {"name": "noop", "writes": False, "params": {}}, {"name": "pdf_text", "writes": False, "params": {}}]
KBODIES = [{"kinds": ROWS}, {"a": {}, "b": {}}, ["x", {"kind": "y"}], {"kinds": None}, {"kinds": "x"}, {"kinds": []},
           {"kinds": {"a": 5, "b": {"name": "z", "w": 1}, "c": {"x": 1, "name": None}}}, {}, [], None, "abc", 5, True,
           [None, "", 0, {"kind": ""}, {"name": ""}, {"kind": 0, "name": "n"}, {"kind": 5}, {"kind": True},
            {"name": [1]}, {"name": {"a": 1}}, {"kind": "k", "name": "n", "x": 1}, {"x": 1, "name": "y", "kind": "k"},
            "s", 1.5, [1], {"kind": 1.0}, {"kind": None, "name": "m"}, {"name": "ç"}],
           {"a": {}, "kinds": [{"kind": "q"}]}, {"kinds": {"k": []}}, {"kinds": 5}, {"kinds": {"": {}}},
           {"kinds": [{"name": "a", "kind": "b"}]}, [{"kind": {"x": 1}}]]
for b in KBODIES:
    kinds(b)

# ── closest_kinds: KindsCatalogue + kenarlar ──
NAMES_K = [r["name"] for r in ROWS]
for k in ("varaka-import", "zzz", "pdf", "embd", "", None, "`", "`PDF`", "PDF", "İmport", "import_pdf", "noop", "e",
          "IMPORT_PDF_X", "pdf_text_extra", "ç", "x" * 250):
    for n in (None, 0, 1, 2, 5, -1, -10, 100):
        closest(k, NAMES_K, n)
for names in ([], [None, "", 0, False], ["b", "a", "b", "A"], [5, 1.5, True, "5", [1], {"a": 1}],
              ["Ä", "ä", "a", "İ", "i\u0307"], ["x" * 210, "x" * 199 + "y", "ab" * 120, "a" * 150 + "b" * 100],
              ["sql_readonly", "embed", "import_registry", "import_shamela"]):
    for k in ("a", "x", "xxxy", "aab", "embed", "İ", "", "ab" * 5):
        closest(k, names)
        closest(k, names, 1)
rc = random.Random(8_080)
ALPH = "abcxy_ç"
for _ in range(1500):
    names = ["".join(rc.choice(ALPH) for _ in range(rc.randrange(1, 12))) for _ in range(rc.randrange(1, 8))]
    closest("".join(rc.choice(ALPH) for _ in range(rc.randrange(0, 10))), names, rc.choice([None, 1, 3, 9]))
for _ in range(60):
    names = ["".join(rc.choice("ab") for _ in range(rc.choice([150, 199, 200, 201, 260]))) for _ in range(3)]
    closest("".join(rc.choice("ab") for _ in range(rc.randrange(1, 20))), names)

# ── SequenceMatcher.ratio (yardımcı) ──
for a, b in (("", ""), ("a", ""), ("", "a"), ("abcd", "bcde"), ("abc", "abc"), ("xxx", "x" * 250), ("x" * 250, "xxx"),
             ("a" * 3, "a" * 199), ("a" * 3, "a" * 200), ("a" * 3, "a" * 201), ("ab", "ba"), ("çğ", "ğç"),
             ("😀a", "a😀"), ("abxcd", "abcd"), ("qabxcd", "abycdf")):
    ratio(a, b)
rr = random.Random(9_090)
for _ in range(2500):
    al = rr.choice(["ab", "abc", "abcd_", "xç😀"])
    a = "".join(rr.choice(al) for _ in range(rr.randrange(0, 25)))
    b = "".join(rr.choice(al) for _ in range(rr.choice([0, 1, 5, 20, 40, 199, 200, 230, 300])))
    ratio(a, b)

# ── file_rule_text ──
for m in (None, 50, 0, -1, 7, 10 ** 15):
    rule(m)

# ── format_kinds: KindsCatalogue + kenarlar ──
fmt("varaka", ROWS)
fmt("varaka", ROWS, "import_pdf")
fmt("varaka", ROWS, "embd")
for k in (None, "", "noop", "zzz", "PDF", "pdf_text", "`embed`"):
    for svc in ("varaka", "", "ç"):
        fmt(svc, ROWS, k)
        fmt(svc, [], k)
ODD = [{"name": "a", "available": False}, {"name": "b", "available": None, "unavailable_reason": "bakım"},
       {"name": "c", "available": 0, "unavailable_reason": ""}, {"name": "d", "available": "", "unavailable_reason": 5},
       {"name": "e", "available": True, "idempotent": True, "writes": 1},
       {"name": "f", "requires": ["gpu", 2, None]}, {"name": "g", "requires": "abc"}, {"name": "h", "requires": {"x": 1}},
       {"name": "i", "requires": 5}, {"name": "j", "requires": True}, {"name": "k", "requires": []},
       {"name": "l", "params": None}, {"name": "m", "params": "abc"}, {"name": "n", "params": []},
       {"name": "o", "params": ["a", "limits"]}, {"name": "p", "params": [1]}, {"name": "q", "params": 5},
       {"name": "r", "params": {"limits": 5}}, {"name": "s", "params": {"limits": {"x": [1, "a"], "y": None}}},
       {"name": "t", "params": {"p": None, "q": 1.5, "r": True, "s": {"t": "u"}, "u": [1, "v"], "v": 1e16,
                                "limits": {"m": 3}, "w": "çok"}},
       {"name": "ç" * 30}, {"name": "a" * 22}, {"name": "a" * 21}, {"name": None}, {"x": 1}, {"name": 5},
       {"name": "a", "writes": True}, {"name": "u", "params": {"a": 1}, "available": [], "unavailable_reason": [1]}]
for r in ODD:
    for k in (None, r.get("name") if isinstance(r.get("name"), str) else "x"):
        fmt("varaka", [r], k)
    fmt("varaka", [r] + ROWS)
fmt("varaka", ODD[:5] + ODD[10:12])
for k in ("a", "z", "zz", "aa", "ç", "u", "t"):
    fmt("varaka", ODD, k)
rk = random.Random(10_100)
PVALS = [None, {}, {"a": 1}, {"a": 1, "limits": {"x": 2}}, {"limits": None}, "", [], ["k"], 0]
for _ in range(1500):
    rows = []
    for _ in range(rk.randrange(5)):
        row = {"name": rk.choice(["a", "b", "embed", "import_pdf", "ç", None, 3, "x" * 25])}
        for key, vals in (("writes", [True, False, None, 1]), ("available", [True, False, None, 0, "x"]),
                          ("idempotent", [True, False]), ("params", PVALS), ("requires", [None, [], ["a", 1], "ab"]),
                          ("unavailable_reason", [None, "", "neden"])):
            if rk.random() < 0.5:
                row[key] = rk.choice(vals)
        rows.append(row)
    fmt(rk.choice(["varaka", "svc"]), rows, rk.choice([None, "", "a", "b", "embd", "embed", "ç", "zzz"]))
    kinds(rk.choice([{"kinds": rows}, rows, {str(i): r for i, r in enumerate(rows)}]))

need = ["url:ok", "url:scheme_host", "url:userinfo", "url:bracket", "url:ip", "url:nfkc", "fname:default", "fname:cut",
        "fname:plain", "fname:sub", "json:ok", "json:empty", "json:error", "skip:_parse_json", "idem", "auto:none",
        "auto:ok", "auto:error", "auto:files", "auto:spec", "auto:sql_text", "auto:sql_file", "skip:parse_auto_request",
        "sqlfile:ok", "sqlfile:none", "kinds:dict", "kinds:list", "kinds:other", "closest:call", "closest:sub",
        "closest:autojunk", "rule", "fmt:table", "fmt:detail", "fmt:missing", "fmt:error", "fmt:unavailable", "ratio",
        "ratio:autojunk", "deep:_parse_json", "deep:parse_auto_request", "split:alpha", "split:nonalpha", "split:no_scheme",
        "split:error"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")
assert set(OUT) == set(OWN), sorted(set(OWN) ^ set(OUT))

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for name in OWN:
    old = os.path.join(dst, PREFIX + name + ".jsonl.gz")
    if os.path.exists(old):
        os.remove(old)
for name, lines in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw, \
            gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in lines).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
