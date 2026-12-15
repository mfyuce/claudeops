#!/usr/bin/env python3
"""D3 kehaneti (docs/rs-c9.md): `web_review.IoLog` olay dizileri -> `.io.jsonl` bayt + `learned()`/`streamed_*` + yol yardımcıları
(`io_path_for`, `stream_paths`) + `_report_tail`. Python DEĞİŞMEZ; çıktı `fixtures/iolog.json`. Saat sabit adımlı (her `now()` çağrısı
`t0 + n*step`), geçici dizin, ağ yok. Kullanım: `PYTHONHASHSEED=0 python3 -I parity/iolog_golden.py [--check]` (TZ=UTC)."""
import json, os, site, sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
from claudeops.commands import web_review as wr  # noqa: E402

WORK = os.path.join(TMP, "io")
os.makedirs(WORK)
VEC = []
N = [0]
SECRET_SK = "sk-" + "A1b2C3d4E5f6G7h8I9j0"          # sahte, gerçek anahtar değil
DSN = "postgres://app:Sup3rS3cretPw@db.local:5432/x"
DSN_PW = "Sup3rS3cretPw"


def run(name, ops, *, err_as_delta=True, append=False, pre=None, max_bytes=None, head=None, tail=None, t0=1700000000.1234567,
        step=0.0171, hold_max=None, delta_keep=None, bad_dir=False, ambiguous=False):
    """Bir olay dizisini Python IoLog'a uygular; ops: [{op, ...}]; her op'un `out`u kaydedilir."""
    N[0] += 1
    d = os.path.join(WORK, f"v{N[0]}")
    os.makedirs(d)
    path = os.path.join(d, "r.io.jsonl")
    if bad_dir:
        blocker = os.path.join(d, "blocker")
        open(blocker, "w").close()
        path = os.path.join(blocker, "sub", "r.io.jsonl")
    if pre is not None:
        with open(path, "w", encoding="utf-8") as f:
            f.write(pre)
    cnt = [0]

    def now():
        cnt[0] += 1
        return t0 + (cnt[0] - 1) * step
    kw = {}
    if max_bytes is not None:
        kw.update(max_bytes=max_bytes)
    if head is not None:
        kw.update(head=head)
    if tail is not None:
        kw.update(tail=tail)
    old = (wr.OUT_HOLD_MAX, wr.DELTA_KEEP_CHARS)
    if hold_max is not None:
        wr.OUT_HOLD_MAX = hold_max
    if delta_keep is not None:
        wr.DELTA_KEEP_CHARS = delta_keep
    try:
        io = wr.IoLog(path, now, err_as_delta=err_as_delta, append=append, **kw)
        outs = []
        for o in ops:
            op = o["op"]
            if op == "event":
                io.event(o["role"], o["text"], o.get("kind", ""))
                r = None
            elif op == "system":
                io.system(o["text"])
                r = None
            elif op == "out":
                io.out(o["text"], o.get("stream", False))
                r = None
            elif op == "out_flush":
                io.out_flush()
                r = None
            elif op == "feed_err":
                io.feed_err(o["text"])
                r = None
            elif op == "close":
                io.close()
                r = None
            elif op == "streamed_text":
                r = io.streamed_text()
            elif op == "streamed_report":
                r = io.streamed_report()
            elif op == "learned":
                r = io.learned()
            else:
                raise SystemExit("bilinmeyen op " + op)
            outs.append(r)
    finally:
        wr.OUT_HOLD_MAX, wr.DELTA_KEEP_CHARS = old
    try:
        data = open(path, "rb").read().decode("utf-8")
    except OSError:
        data = None
    v = {"fn": "iolog", "name": name, "opts": {"err_as_delta": err_as_delta, "append": append, "pre": pre, "max_bytes": max_bytes,
                                                "head": head, "tail": tail, "t0": t0, "step": step, "hold_max": hold_max,
                                                "delta_keep": delta_keep, "bad_dir": bad_dir},
         "ops": ops, "outs": outs, "file": data, "ok": io.ok, "learned": io.learned(), "calls": cnt[0]}
    if ambiguous:
        v["ambiguous"] = True
    VEC.append(v)


E = lambda role, text, kind="": {"op": "event", "role": role, "text": text, "kind": kind}  # noqa: E731
ERR = lambda t: {"op": "feed_err", "text": t}  # noqa: E731
OUT = lambda t, s=False: {"op": "out", "text": t, "stream": s}  # noqa: E731
CLOSE = {"op": "close"}

# ── temel olaylar ────────────────────────────────────────────────────────────
run("rol ve tür", [E("user", "incele", "prompt"), E("assistant", "tamam", "result"), E("tool", "grep x", "call"),
                   E("system", "bitti"), {"op": "system", "text": "sistem iletisi"}])
run("boş metin yok sayılır", [E("user", ""), E("assistant", "a"), {"op": "system", "text": ""}])
run("türkçe ve emoji", [E("assistant", "ğüşiöçİı çok satır\nikinci \t sekme \"tırnak\" \\ ters bölü 😀", "delta")])
run("denetim karakterleri", [E("assistant", "a\x01b\x1fc\u007fd\r\ne")])
run("sk anahtarı maskelenir", [E("assistant", f"anahtar {SECRET_SK} bitti", "result")])
run("bearer ve parola atamaları", [E("assistant", "Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789"),
                                   E("assistant", "password=hunter2hunter2 token: abcdefgh12345678"),
                                   E("assistant", "ucli --api-key abcdefghijkl --password abcdef")])
run("dsn parolası öğrenilir sonra düz metinde maskelenir",
    [E("tool", f"connect {DSN}"), E("assistant", f"parola {DSN_PW} sızdı, tekrar {DSN_PW}."), {"op": "learned"}])
run("kısa öğrenilmiş parola sözcük sınırı", [E("tool", "x://u:abcd@h/"), E("assistant", "abcd abcdx xabcd abcd."),
                                              {"op": "learned"}])
run("sekiz karakter ve üstü düz maske", [E("tool", "x://u:abcdefgh@h/"), E("assistant", "xxabcdefghxx"), {"op": "learned"}])
run("saat adımı yuvarlama", [E("system", "a"), E("system", "b"), E("system", "c"), E("system", "d")], t0=100.0005, step=0.0005)
run("saat tam sayı değerli", [E("system", "a"), E("system", "b")], t0=1700000000.0, step=1.0)
run("saat yarım nokta yuvarlama", [E("system", "a"), E("system", "b"), E("system", "c")], t0=0.0625, step=0.125)
run("append var olan kaydı korur", [E("system", "yeni")], append=True,
    pre='{"ts": 1.0, "role": "user", "text": "eski"}\n')
run("append yok keser", [E("system", "yeni")], append=False, pre='{"ts": 1.0, "role": "user", "text": "eski"}\n')
run("dizin açılamaz günlük kapanır", [E("system", "a"), E("system", "b"), {"op": "streamed_text"}], bad_dir=True)

# ── out (stdout) ─────────────────────────────────────────────────────────────
run("out tek sonuç", [OUT('{"answer": "x"}'), OUT("")])
run("out akış sözcük tutma", [OUT("merhaba dün", True), OUT("ya bugün ", True), OUT("son", True), {"op": "out_flush"}])
run("out akış sonda satır sonu", [OUT("abc def\n", True), OUT("ghi\n", True), {"op": "out_flush"}])
run("out akış çift satır sonu", [OUT("abc def\n\n", True), OUT("x", True), {"op": "out_flush"}])
run("out akış yalnız boşluk", [OUT("   ", True), OUT("\n", True), {"op": "out_flush"}])
run("out akış sır bölünür", [OUT("anahtar " + SECRET_SK[:12], True), OUT(SECRET_SK[12:] + " bitti", True), {"op": "out_flush"}])
run("out akış tutma sınırı aşılır", [OUT("a" * 30, True), OUT("b" * 30, True), OUT(" c", True), {"op": "out_flush"}], hold_max=40)
run("out akış sınırda tutulur", [OUT("x " + "y" * 40, True), OUT(" z", True), {"op": "out_flush"}], hold_max=40)
run("out akış unicode bölme", [OUT("çok güzel şeyler ğ", True), OUT("üşiöç", True), {"op": "out_flush"}])
run("out akış yeni satır ve boşluk karışık", [OUT("a b\tc\x1fd\u00a0e", True), OUT("f", True), {"op": "out_flush"}])

# ── stderr: ucli (err_as_delta=True) ─────────────────────────────────────────
run("ucli önekli satırlar", [ERR("UnifiedCLI tool: grep -n x\nUnifiedCLI model: düşünüyor\nUnifiedCLI reasoning:  adım 1 \n"
                                 "UnifiedCLI: model endpoint returned HTTP 429\nUnifiedCLI başka\n"), CLOSE])
run("ucli önek parça sınırında", [ERR("Unified"), ERR("CLI tool: a"), ERR("b\nUni"), ERR("fiedCLI model: m\n"), CLOSE])
run("ucli önek yarım kalır kapanışta", [ERR("UnifiedCLI tool: yarım satır"), CLOSE])
run("ucli kısa önek öneki değil", [ERR("Unif"), ERR("ormat hatası\n"), CLOSE])
run("ucli düz delta akışı", [ERR("Selam "), ERR("dünya, bugün "), ERR("nasılsın\n"), ERR("ikinci satır sonu"), CLOSE,
                             {"op": "streamed_text"}])
run("ucli delta sözcük tutma sırrı korur", [ERR("anahtar " + SECRET_SK[:10]), ERR(SECRET_SK[10:] + " son\n"), CLOSE,
                                            {"op": "streamed_text"}])
run("ucli delta ve önek karışık", [ERR("cevap bir\nUnifiedCLI tool: x\ncevap iki\n"), CLOSE, {"op": "streamed_text"}])
run("ucli rapor akışı", [ERR("giriş\n## R-1 | P2 | a.py:3 | başlık\ngövde\n## R-2 | P3 | b.py | ikinci\nson\n"), CLOSE,
                         {"op": "streamed_report"}, {"op": "streamed_text"}])
run("ucli rapor akışı eski başlık sonuncu kazanır", [ERR("## R-1 | P1 | x | a\nbir\n"), ERR("### R-1 |P2| y | b\niki\n"), CLOSE,
                                                   {"op": "streamed_report"}])
run("ucli rapor yok bulgu yok", [ERR("analiz\nBULGU YOK\n"), CLOSE, {"op": "streamed_report"}])
run("ucli rapor bulgu yok noktalı", [ERR("analiz\nNo findings.\n"), CLOSE, {"op": "streamed_report"}])
run("ucli rapor bulgu yok cümle içinde", [ERR("bulgu yok gibi\n"), CLOSE, {"op": "streamed_report"}])
run("ucli rapor büyük küçük harf ve İ", [ERR("x\nNO FİNDİNGS\n"), CLOSE, {"op": "streamed_report"}])
run("ucli delta bellek sınırı en eskiler atılır", [ERR("aaaa bbbb cccc dddd eeee ffff gggg hhhh\n"), ERR("iiii jjjj\n"), CLOSE,
                                                   {"op": "streamed_text"}], delta_keep=12)
run("ucli delta tek büyük parça", [ERR("x" * 50 + "\n"), CLOSE, {"op": "streamed_text"}], delta_keep=10)
run("ucli streamed_text iki kez", [ERR("bir iki"), {"op": "streamed_text"}, ERR(" üç\n"), {"op": "streamed_text"}, CLOSE])
run("ucli dsn deltada öğrenilir", [ERR(f"bağlan {DSN} dene\n"), CLOSE, {"op": "learned"}, {"op": "streamed_text"}])

# ── stderr: claude/codex/agy/copilot (err_as_delta=False) ───────────────────
run("düz stderr system satırı", [ERR("uyarı bir\n\nuyarı iki\n   \nson satır sonsuz"), CLOSE], err_as_delta=False)
run("düz stderr parçalı", [ERR("par"), ERR("ça\nlı"), ERR(" satır\n"), CLOSE], err_as_delta=False)
run("düz stderr önekli satır da system", [ERR("UnifiedCLI tool: x\nhata\n"), CLOSE], err_as_delta=False)
run("düz stderr gürültüsüz kapanış", [ERR("\n\n"), CLOSE], err_as_delta=False)
run("düz stderr sır maskelenir", [ERR(f"hata {SECRET_SK} oldu\n"), CLOSE], err_as_delta=False)
run("düz stderr boş yalnız boşluk son", [ERR("a\n   "), CLOSE], err_as_delta=False)

# ── kırpma ───────────────────────────────────────────────────────────────────
LINES = [E("assistant", f"satır {i} " + "x" * 20, "delta") for i in range(30)]
run("kırpma baş ve son korunur", LINES, max_bytes=900, head=300, tail=400)
run("kırpma baş satırdan kısa", [E("assistant", "u" * 200, "delta") for _ in range(12)], max_bytes=700, head=50, tail=300)
run("kırpma son ilk satır atılır", LINES, max_bytes=700, head=200, tail=250)
run("kırpma dosya kuyruktan küçük günlük kapanır", [E("assistant", "q" * 100), E("assistant", "r" * 100), E("assistant", "s")],
    max_bytes=150, head=50, tail=5000)
run("kırpma sonrası olaylar sürer", LINES + [E("system", "kırpma sonrası")], max_bytes=1000, head=250, tail=350)
run("kırpma ts değeri trim saatinden", LINES[:12], max_bytes=500, head=150, tail=250, t0=500.5, step=1.5)
run("kırpma önceden büyük dosya", [E("system", "yeni olay")], max_bytes=300, head=100, tail=150, append=True,
    pre="".join(json.dumps({"ts": float(i), "role": "user", "text": "eski %d" % i}) + "\n" for i in range(20)))

# ── belirsiz Unicode (Rust yalnız korumayı denetler, bayt karşılaştırmaz) ───
run("birleşik işaret yanında sır", [E("assistant", "pa\u0301ss=abcdefgh12345678\u0301")], ambiguous=True)
run("sembol alfabetik", [E("assistant", "ⓐⓑ sk-" + "A" * 20)], ambiguous=True)

# ── doğrudan yardımcılar ─────────────────────────────────────────────────────
DIRECT = []
for p in ("/a/b/c.md", "/a/b/c", "x.md", "/a/b.md/c.md", "c.mdx", ".md", "/tmp/r/20261215101010.md"):
    DIRECT.append({"fn": "io_path_for", "in": p, "out": wr.io_path_for(p)})
    DIRECT.append({"fn": "stream_paths", "in": p, "out": list(wr.stream_paths(p))})
for t in ("", "düz", "## R-1 | P1 | a | b\nx", "a\n## R-1 | P2 | a | b\nx\n## R-1 | P3 | c | d\ny\n", "#### R-1 |P1| a\nz",
          "# R-1 | P1 | a", "##R-1|P3| x", "bulgu yok", "Bulgu yok.", "a\n\nBULGU YOK\n\n", "No findings", "x\nno findings.\nson",
          "## R-2 | P1 | a | b", "## R-1 | P4 | a", "çok\n## R-1 | P1 | ğ | ü\ngövde\n\n", "bulgu  yok", "NO FINDINGS!!"):
    DIRECT.append({"fn": "report_tail", "in": t, "out": wr._report_tail(t)})


# ── metin yardımcıları (doğrudan) ────────────────────────────────────────────
def _try(fn, *a):
    try:
        return {"ok": fn(*a)}
    except Exception as e:      # noqa: BLE001
        return {"exc": type(e).__name__}


CL = lambda **k: json.dumps({"type": "result", "result": "x", **k})  # noqa: E731
for t in (CL(usage={"input_tokens": 10, "output_tokens": 5}),
          CL(usage={"input_tokens": 10, "cache_read_input_tokens": 4, "cache_creation_input_tokens": 1, "output_tokens": 5}, duration_ms=2500,
             total_cost_usd=0.5),
          CL(usage={"input_tokens": -3, "output_tokens": 2.7, "cache_read_input_tokens": True}, duration_ms=1.25, total_cost_usd=False),
          CL(usage={}), CL(usage=None), CL(usage=[1]), CL(), "{}", "[]", "düz metin", "",
          json.dumps([{"type": "result", "result": "a", "usage": {"input_tokens": 1}}, {"type": "system"}]),
          json.dumps([{"type": "result", "result": "a", "usage": {"input_tokens": 1}}, {"type": "result", "result": "b", "usage": {"input_tokens": 2}}]),
          json.dumps({"result": "r", "usage": {"input_tokens": 5}, "duration_ms": 999, "total_cost_usd": 3}),
          CL(usage={"input_tokens": 1}, duration_ms="3000"), CL(usage={"input_tokens": 1}, duration_ms="abc"),
          CL(usage={"input_tokens": 1}, duration_ms=[2]), CL(usage={"input_tokens": 1}, duration_ms=None),
          CL(usage={"input_tokens": 12345678901234567890}), CL(usage={"input_tokens": 1}, duration_ms=0.0004),
          CL(usage={"input_tokens": 1}, total_cost_usd=1e-7)):
    DIRECT.append({"fn": "claude_usage_event", "in": t, "out": _try(wr.claude_usage_event, t)})
for t in ("tokens used\n12,345", "tokens used: 1.234.567", "x tokens used 7", "TOKENS USED\n  42 sonra", "tokens used 1\ntokens used 2",
          "tokens used: ,", "tokens used: 000", "tokens used 99999999999999999999", "yok", "", "tokens used\t5"):
    DIRECT.append({"fn": "codex_usage_event", "in": t, "out": _try(wr.codex_usage_event, t)})
OKR = json.dumps({"answer": "## R-1 | P1 | a | b\nx"})
for mode in ("claude", "evren", "anthropic", "codex", "agy", "copilot"):
    for t in (CL(), CL(result="## R-1 | P1 | a | b\nx"), CL(is_error=True, result="## R-1 | P1 | a | b"), CL(is_error=True, result="hata"),
              CL(is_error=True, result=""), CL(is_error=True, result=5), CL(result=5), CL(is_error=1, result="\n  BULGU YOK"),
              CL(is_error=True, result="BULGU YOKTUR"), "düz", OKR, json.dumps({"error": "e1"}), json.dumps({"error": {"a": [1, "b"]}}),
              json.dumps({"error": ""}), json.dumps({"answer": None}), json.dumps({"answer": 5}), json.dumps({"x": 1}), "[1]", '"s"', "5", "{bozuk"):
        DIRECT.append({"fn": "extract_text", "in": [mode, t], "out": list(wr._extract_text(mode, t))})
for t in ('{"partial_turn": {"assistant_text": "a"}}', '{"partial_turn": {"answer": "b"}}', '{"partial_turn": {"text": "c"}}',
          '{"partial_turn": {"assistant_text": "", "answer": "", "text": "d"}}', '{"partial_turn": {"assistant_text": "", "answer": "y"}}',
          '{"partial_turn": "düz"}', '{"partial_turn": 5}', '{"partial_turn": {}}', '{"partial_turn": {"assistant_text": 5}}',
          '{"x": 1}', "[1]", "düz", "", '{"partial_turn": {"assistant_text": "", "answer": "", "text": 7}}'):
    DIRECT.append({"fn": "partial_turn_text", "in": t, "out": wr._partial_turn_text(t)})
LRN = ["SuperSecretPw", "abcd"]
for t, l in (("  merhaba sk-" + "A" * 20 + "  ", []), ("x" * 400, []), ("yaz " + "ğ" * 400, []), ("", []), ("pw SuperSecretPw ok abcd abcde", LRN),
             ("   \n  ", []), ("son\n", [])):
    DIRECT.append({"fn": "tail", "in": [t, l], "out": wr._tail(t, l)})
for j, e in (("", ""), ("jerr", "err"), ("", "kısa hata"), ("", "x" * 700), ("", "## R-1 | uzun değil"), ("", "   "), ("", "\n429\n")):
    DIRECT.append({"fn": "error_text", "in": [j, e], "out": wr._error_text(j, e)})
    DIRECT.append({"fn": "provider_failure", "in": [j, e], "out": wr._provider_failure(j, e)})
for t in ("429 Too Many Requests", "got 503 Service Unavailable now", "HTTP 429 Too Many Requests.", "a502 Bad Gateway", "502 Bad Gateways",
          "504 Gateway Timeout", "504 Gateway Time-out", "returned HTTP 429", "returned HTTP 502 x", "returned HTTP 4290", "(HTTP 429)",
          "MODEL_CAPACITY_EXHAUSTED", "rate_limit_error", "Overloaded_Error", "fair_share_limit_exceeded", "concurrency_limit_exceeded",
          "before any request reached the server", "503 SERVİCE UNAVAİLABLE", "503 Servıce Unavaılable", "hiçbiri", "500 Internal Server Error"):
    DIRECT.append({"fn": "provider_failure", "in": ["", t], "out": wr._provider_failure(t, "")})
    DIRECT.append({"fn": "provider_failure", "in": [t, ""], "out": wr._provider_failure(t, "")})
for t in ("UnifiedCLI: model endpoint returned HTTP 429 x\nUnifiedCLI: model endpoint returned HTTP 503\nzz\n",
          "UnifiedCLI: model endpoint rate-limited (HTTP 429) wait\nx UnifiedCLI: model endpoint returned HTTP 429\n",
          "UnifiedCLI: model endpoint returned HTTP 4290\n", "UnifiedCLI: model endpoint returned HTTP 500\n", "", "UnifiedCLI reasoning: 429\n",
          "a\r\nUnifiedCLI: model endpoint returned HTTP 429 sonra\r\nb"):
    DIRECT.append({"fn": "ucli_capacity_notices", "in": t, "out": wr._UCLI_CAPACITY_NOTICE_RE.findall(t)})
for t in ("## R-1 | P1 | a", "x\n## R-12 | y", "## R-x | y", "## R-1| y", "## R- 1 |", "BULGU YOK", "  BULGU YOK", "\n\n   BULGU YOK",
          "bulgu yok", "BULGU YOKTUR", "BULGU YOK.", "BULGU YOK_", "BULGU YOKé", "BULGU YOK\u0301", "BULGU YOK\u00a0x", "cümle içi BULGU YOK",
          "a\nBULGU  YOK", "## R-\u0661 |", "", "x\n\n## R-3 |", " ## R-1 |", "\x1c\x1dBULGU YOK", "çok\nBULGU YOK\n"):
    DIRECT.append({"fn": "report_head", "in": t, "out": bool(wr._REPORT_HEAD_RE.search(t))})

out = {"vectors": VEC, "direct": DIRECT}
path = os.path.join(env.CRATE, "fixtures", "iolog.json")
text = json.dumps(out, ensure_ascii=False, indent=0) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        print("fixtures/iolog.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
print(len(VEC) + len(DIRECT), "vektör", sum(1 for v in VEC if v.get("ambiguous")), "belirsiz")
