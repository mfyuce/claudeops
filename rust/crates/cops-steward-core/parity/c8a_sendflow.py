#!/usr/bin/env python3
"""C8a dilimi `sendflow`: `py/claudeops/commands/web_steward.py`nin gönderim/teslim doğrulaması, GERÇEK Python'dan.

Gerçek işlevler çağrılır: `_send_verified` (`tmux_capture`/`_send`/`tmux_send_raw` ve `sleep` kaydeden sahteler; EYLEM GÜNLÜĞÜ
`["cap"] ["send"] ["sleep", sn] ["raw", tuş]` Python'dan kaydedilir, Rust makinesi aynı gözlem dizisinde aynı günlüğü üretmeli),
`_send` (ucli yolu: metin seçimi, `_note_send_result`, `_ucli_stuck_update`, "ask" bildirimi), `ucli_shorten_text`,
`_ucli_stuck_update`, `_ucli_box_text`, `_ucli_box_recheck`, `_box_has_typed_input`, `_note_send_result`, `_send_fail_result` ve
`_recover_dialog` (trust-kabul DIŞI dal: `_cwd_resolver` boş döner).

Çekirdek pane'i ayrıştırmaz: vektördeki gözlemler GERÇEK `input_box`/`strip_ansi` ile kurulur (`obs()`): kutu varsa
`{"k":"box","box_text","typed","outside"}` (üçü `strip_ansi`li), yoksa `{"k":"nobox","raw","tail12"}`; ucli için `strip_ansi`li capture.
Vektör biçimleri (hepsi `{args, ret}`):
- `_send_verified`: args `{cli, message_stripped, caps:[gözlem], send_oks:[bool]}` (Python'un TÜKETTİĞİ capture/`_send` sonuçları),
  ret `{result, log}`.
- `_ucli_box_text`: args `{capture}` (`strip_ansi`li), ret metin.
- `_ucli_box_recheck`: args `{caps:[strip_ansi'li capture]}`, ret `{stuck, log, event}`.
- `ucli_shorten_text`: args `{text}`; `_ucli_stuck_update`: args `{ops:[[ad, stuck, now]]}`, ret `{res, state}`.
- `_ucli_send`: args `{ops:[[ad, metin, ok, stuck, now]], lang}`, ret `{ops:[{sent, asked, events, texts}], ucli, fails}`.
- `_box_has_typed_input`: args `{cli, ucli_box_text, typed, raises}`, ret bool.
- `_send_state`: args `{ops, lang, sid}` (`["note", ad, ok, hata, now]`, `["dialog", ad, tür, baş, now]`, `["clear", ad]`,
  `["fail_result", ad]`), ret `{ops:[...], dialog, fails}`.
Taşınmayan: `_send`in claude/trust dalı (`trust_dialog.classify/handle`, T4 izi), `provider.prepare_input`, `tmux_send_keys`,
Python `except Exception` dalları (G/Ç hatası; `_box_has_typed_input` istisnası vektörde `raises` olarak kaydedilir).
Kullanım: `python3 parity/c8a_sendflow.py` (`-I` değil: `web_steward` içe aktarımı kullanıcı site-paketindeki `websockets`i ister).
"""
import collections, gzip, json, os, random, sys, time
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
ENVDIR = env.isolate()
from claudeops import steward as sw  # noqa: E402
from claudeops import tmux_backend as tmb  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

PREFIX = "web_steward."
OWN = ["sendflow_consts", "_send_verified", "_ucli_box_text", "_ucli_box_recheck", "ucli_shorten_text", "_ucli_stuck_update",
       "_ucli_send", "_box_has_typed_input", "_send_state"]
LIMIT = {"_send_verified": 4000, "_ucli_box_text": 2500, "_ucli_box_recheck": 2000, "ucli_shorten_text": 600, "_ucli_stuck_update": 700,
         "_ucli_send": 1500, "_box_has_typed_input": 800, "_send_state": 2500}
OUT, SEEN, STATS = {}, set(), collections.Counter()
strip = ws.strip_ansi
NOW = [0.0]


def add(name, args, ret):
    assert name in OWN, name
    line = json.dumps({"args": args, "ret": ret, "now": 0}, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)


def obs(raw):
    """Çağıranın gözlem kurulumu (docs/rs-stew.md): GERÇEK `input_box` + `strip_ansi`."""
    raw = raw or ""
    b = ws.input_box(raw)
    if b:
        return {"k": "box", "box_text": strip(b[0]), "typed": strip(b[1]), "outside": strip(b[2])}
    s = strip(raw)
    return {"k": "nobox", "raw": s, "tail12": strip("\n".join(s.splitlines()[-12:]))}


def pnorm(t):
    return ws._pane_norm(t)


# ── sabitler ──
add("sendflow_consts", {}, {k: getattr(ws, k) for k in [
    "DELIVERY_VERIFY_POLLS", "DELIVERY_VERIFY_DELAY", "DELIVERY_MAX_ENTERS", "DELIVERY_NUDGE_DELAY", "DELIVERY_MAX_RESENDS",
    "UCLI_BOX_CHECK_DELAY", "UCLI_BOX_POLLS", "UCLI_BOX_EMPTY_OK", "UCLI_BOX_MAX_ENTERS", "UCLI_SHORTEN_CHARS",
    "UCLI_STUCK_ASK_AFTER", "DIALOG_NOTIFY_SECONDS", "SEND_FAIL_ALERT"]})
STATS["consts"] += 1

# ── TUI yardımcıları (py/tests/test_directive_delivery.py ve test_input_box_typed.py kalıpları) ──
RULE = "\x1b[38;5;244m" + "─" * 40
GREYS = ["\x1b[38;5;246m", "\x1b[2m", "\x1b[38;2;128;128;128m"]


def box(inner, tail="\x1b[39m  ⏵⏵ auto mode on"):
    return RULE + "\n\x1b[39m❯\xa0" + inner.replace("\n", "\n  ") + "\n" + RULE + "\n" + tail


def wrap(msg, n=38):
    return "\n".join(msg[i:i + n] for i in range(0, len(msg), n)) or msg


class Pane:
    """Sahte pane: `on_send`/`on_raw` metni değiştirir; betikli pane `seq` ile (son eleman tekrarlanır)."""
    def __init__(self, text="", on_send=None, on_raw=None, seq=None):
        self.text, self.on_send, self.on_raw, self.seq, self.k = text, on_send, on_raw, seq, 0

    def capture(self):
        if self.seq is not None:
            t = self.seq[min(self.k, len(self.seq) - 1)]
            self.k += 1
            return t
        return self.text


def run_sv(cli, msg, pane, oks=None, label=""):
    log, caps, sent = [], [], []

    def cap(name, lines=2000, join=False):
        t = pane.capture()
        caps.append(t)
        log.append(["cap"])
        return t

    def send(name, c, m, sid="default"):
        log.append(["send"])
        k = len(sent)
        ok = oks[k] if oks is not None and k < len(oks) else True
        sent.append(ok)
        if ok and pane.on_send:
            pane.text = pane.on_send(pane, m)
        return ok

    def raw(name, data, guard=False):
        assert guard is True
        log.append(["raw", data])
        if pane.on_raw:
            pane.text = pane.on_raw(pane, data)
        return True

    def slp(d):
        log.append(["sleep", d])

    with mock.patch.object(ws, "tmux_capture", cap), mock.patch.object(ws, "_send", send), mock.patch.object(ws, "tmux_send_raw", raw):
        res = ws._send_verified("n", cli, msg, sleep=slp)
    cobs = [obs(c) for c in caps]
    add("_send_verified", {"cli": cli, "message_stripped": strip(msg), "caps": cobs, "send_oks": sent}, {"result": res, "log": log})
    head = pnorm(msg)[:40]
    first = cobs[0]
    before = pnorm(first["outside"] if first["k"] == "box" else first["raw"]).count(head) if head else 0
    S = STATS
    S["sv:" + res] += 1
    S["sv:first_" + first["k"]] += 1
    S["sv:before_pos"] += before > 0
    S["sv:head_empty"] += not head
    S["sv:ucli"] += cli == "ucli"
    S["sv:fail_first_send"] += res == "failed" and len(log) == 2 and log[1] == ["send"]
    S["sv:nudge"] += ["raw", " "] in log
    S["sv:enter"] += ["raw", "\r"] in log
    S["sv:resend"] += log.count(["send"]) >= 2
    S["sv:resend2"] += log.count(["send"]) >= 3
    S["sv:resend_fail"] += res == "failed" and len(log) >= 3 and log[-1] == ["send"] and sent and sent[-1] is False and len(sent) >= 2
    S["sv:enters3_fail"] += res == "failed" and log.count(["raw", "\r"]) == 3 and log[-1] != ["send"]
    S["sv:exhaust"] += res == "failed" and log.count(["cap"]) == 13
    S["sv:delivered_after_resend"] += res == "delivered" and log.count(["send"]) >= 2
    S["sv:delivered_after_enter"] += res == "delivered" and ["raw", "\r"] in log
    for o in cobs[1:]:
        if o["k"] == "box":
            S["sv:box_pasted"] += "[Pastedtext" in pnorm(o["box_text"])
            S["sv:box_typed"] += head != "" and head in pnorm(o["typed"])
            S["sv:box_grey_not_unsent"] += head != "" and head in pnorm(o["box_text"]) and head not in pnorm(o["typed"])
        else:
            S["sv:nobox_pasted"] += "[Pastedtext" in pnorm(o["tail12"])
            S["sv:nobox_pasted_old"] += "[Pastedtext" in pnorm(o["raw"]) and "[Pastedtext" not in pnorm(o["tail12"])
    return res, log


MSG = "BASLIK: lutfen su isi yap ve raporla"
LONG = "Direktif: " + "uzun açıklama satırı çağrı İstanbul ı İ 💥 " * 12
MSGS = [MSG, "devam", "ok", LONG, "çok satırlı\nikinci satır\n\nüçüncü", "  \t  ", "", "x" * 41, "x" * 40, "y" * 39 + " " + "z" * 5,
        "\x1b[1mKALIN\x1b[0m başlık: ANSI içeren mesaj", "\x1b]0;title\x07OSC başlıklı mesaj", "a b c　d metin yeterince uzun olsun diye",
        "ＵＮＩＣＯＤＥ tam genişlik mesaj", "[Pasted text #1 +3 lines]", "Pasted text", "soru?  \n\n  cevap!"]


# ── test_directive_delivery sahneleri (dinamik pane) ──
def scene(msg, pane, cli="claude", oks=None):
    return run_sv(cli, msg, pane, oks)


# 1. mesaj hemen görünür
scene(MSG, Pane("", on_send=lambda p, m: p.text + "\n" + m))
# 2. eski kopya, yeni görünmez: 3 yeniden gönderim sonu failed
scene(MSG, Pane(MSG, on_send=lambda p, m: p.text))
# 3. pasted text kutuda -> Enter -> delivered
scene(MSG, Pane("", on_send=lambda p, m: "x\n❯ [Pasted text #1 +3 lines]",
                on_raw=lambda p, d: p.text.replace("[Pasted text #1 +3 lines]", "") + "\n" + MSG))
# 4. yalın Enter yetmez: boşluk + Enter
keys = []


def stuck_raw(p, d):
    keys.append(d)
    return "\n" + MSG if d == "\r" and " " in keys else p.text


keys.clear()
scene(MSG, Pane("", on_send=lambda p, m: "x\n❯ [Pasted text #1 +3 lines]", on_raw=stuck_raw))
# 5. kalıcı takılı yapıştırma: 3 Enter sonra failed
scene(MSG, Pane("", on_send=lambda p, m: "x\n❯ [Pasted text #1 +3 lines]", on_raw=lambda p, d: p.text))
# 6. kutuda düz metin (Claude 2.1.332): Enter gönderir
scene(MSG, Pane("", on_send=lambda p, m: box(m), on_raw=lambda p, d: "❯ " + MSG + "\n" + box("")))
scene(MSG, Pane("", on_send=lambda p, m: box(m), on_raw=lambda p, d: p.text))
# 7. transkriptte yer tutucu
scene(MSG, Pane("", on_send=lambda p, m: "❯ " + MSG + " [Pasted text #1 +3 lines]\n" + box("")))
scene(MSG, Pane("", on_send=lambda p, m: "❯ " + MSG + "\n" + box("[Pasted text #1 +3 lines]"),
                on_raw=lambda p, d: "❯ " + MSG + "\n" + box("")))
# 8. gri öneri
for g in GREYS:
    scene(MSG, Pane("", on_send=lambda p, m, g=g: "❯ " + MSG + "\n" + box(g + MSG + "\x1b[0m")))
# 9. ucli, ilk gönderim başarısız, boş başlık
scene(MSG, Pane(""), cli="ucli")
scene(MSG, Pane(""), oks=[False])
scene("   ", Pane("x"))
scene("", Pane(""))
scene(MSG, Pane("", on_send=lambda p, m: p.text), oks=[True, False])         # yeniden gönderim başarısız
scene(MSG, Pane("", on_send=lambda p, m: p.text), oks=[True, True, False])
# 10. yeniden gönderimle teslim
scene(MSG, Pane("", on_send=lambda p, m: (p.text + "\n" + m) if p.k >= 5 else p.text))
n_sent = [0]


def late(p, m):
    n_sent[0] += 1
    return p.text + "\n" + m if n_sent[0] >= 2 else p.text


scene(MSG, Pane("", on_send=late))
# 11. uzun, sarılı yazı kutuda
scene(LONG, Pane("", on_send=lambda p, m: box(wrap(m)), on_raw=lambda p, d: "❯ " + LONG + "\n" + box("")))
scene(LONG, Pane("", on_send=lambda p, m: box(wrap(m)), on_raw=lambda p, d: box(wrap(LONG))))
# 12. kutu tanınmaz (diyalog) ve pasted yok
scene(MSG, Pane("Do you want to proceed?\n 1. Yes\n 2. No\n"))
scene(MSG, Pane("", on_send=lambda p, m: "log\n" * 20 + "[Pasted text #3 +9 lines]\n", on_raw=lambda p, d: "log\n" + MSG))
scene(MSG, Pane("", on_send=lambda p, m: "[Pasted text #3 +9 lines]\n" + "log\n" * 20))   # son 12 satır dışında: unsent değil

# ── elle / rastgele betikli zincirler ──
GREY_DIM = "\x1b[2m"


def kinds(msg):
    m1 = msg
    return {
        "idle": "log satırı\n" + box(""),
        "typed": box(m1), "typed_wrap": box(wrap(m1)),
        "paste": box("[Pasted text #1 +3 lines]"), "paste2": box("[Pasted\ntext #2 +12 lines]"),
        "out": "❯ " + m1 + "\n" + box(""), "out_wrap": "● " + wrap(m1, 30) + "\n" + box(""),
        "out_double": "❯ " + m1 + "\n● " + m1 + "\n" + box(""),
        "grey": "❯ " + m1 + "\n" + box(GREY_DIM + m1 + "\x1b[0m"),
        "nobox_plain": "log\n" + m1 + "\n", "nobox_empty": "", "none": None,
        "nobox_paste": "log\n[Pasted text #2 +10 lines]\n", "nobox_paste_far": "[Pasted text #2 +10 lines]\n" + "x\n" * 15,
        "dialog": "Do you want to proceed?\n 1. Yes\n 2. No\n",
        "ansi_out": "\x1b[1m❯ \x1b[0m" + "\x1b[32m" + m1 + "\x1b[0m\n" + box(""),
        "typed_old": box("eski yazı\n" + m1[:10]), "idle_old": "❯ " + m1 + "\n" + box(""),
    }


KIND_NAMES = list(kinds("x"))
r = random.Random(20261213)


def chain(msg, length, r, bias):
    k = kinds(msg)
    names = []
    for _ in range(length):
        names.append(r.choice(bias) if r.random() < 0.6 else r.choice(KIND_NAMES))
    return [k[n] for n in names]


BIASES = [["idle"], ["paste", "paste2"], ["typed", "typed_wrap"], ["nobox_paste"], ["out", "out_wrap", "idle"], ["idle", "typed"],
          ["nobox_plain"], ["grey", "idle"], ["dialog", "none"], ["paste", "out"], ["typed", "out"], ["nobox_paste_far", "nobox_plain"]]
for i in range(3200):
    msg = r.choice(MSGS)
    ln = r.choice([1, 2, 3, 5, 8, 13, 14, 15])
    seq = [r.choice([None, "", "log\n", "❯ " + msg + "\n" + box(""), "● x\n"]) if r.random() < 0.7 else "log\n" + box("")] + chain(msg, ln, r, r.choice(BIASES))
    oks = [r.random() > 0.08 for _ in range(4)] if r.random() < 0.3 else None
    run_sv(r.choice(["claude", "claude", "claude", "ucli", "agy", "codex"]), msg, Pane(seq=seq), oks)
for msg in MSGS:       # her mesajla bütün tek-tür zincirler
    for name in KIND_NAMES:
        for first in ["", "log\n" + box(""), "❯ " + msg + "\n" + box("")]:
            run_sv("claude", msg, Pane(seq=[first] + [kinds(msg)[name]] * 13))

# ── ucli_shorten_text ──
def shorten(t):
    res = ws.ucli_shorten_text(t)
    add("ucli_shorten_text", {"text": t}, res)
    STATS["sh:short"] += res == t
    STATS["sh:cut"] += res != t
    return res


for n in [0, 1, 999, 1000, 1001, 1499, 1500, 1501, 1502, 2000, 5000]:
    for ch in ["a", "ç", "💥", "İ"]:
        shorten(ch * n)
shorten("başlık\n" + "satır\n" * 400 + "son")
shorten("x" * 1499 + "\n")
shorten("a b" * 600)
for i in range(100):
    shorten("".join(r.choice(["a", "b", " ", "\n", "ğ", "😀", "é"]) for _ in range(r.randint(1400, 1600))))

# ── _ucli_stuck_update ──
def stuck_ops(ops):
    ws._UCLI_STUCK.clear()
    ws._UCLI_STUCK_NOTIFIED.clear()
    res = [ws._ucli_stuck_update(n, s, now=t) for n, s, t in ops]
    state = {"stuck": dict(ws._UCLI_STUCK), "notified": dict(ws._UCLI_STUCK_NOTIFIED)}
    ws._UCLI_STUCK.clear()
    ws._UCLI_STUCK_NOTIFIED.clear()
    add("_ucli_stuck_update", {"ops": ops}, {"res": res, "state": state})
    for x in res:
        STATS["us:" + (x or "empty")] += 1
    return res


H = 6 * 3600.0
for ops in [
    [["u", True, 0.0]] * 5,
    [["u", True, 0.0], ["u", True, 1.0], ["u", True, 2.0], ["u", True, 3.0], ["u", False, 4.0], ["u", True, 5.0]],
    [["u", True, 0.0], ["u", True, 1.0], ["u", True, 2.0], ["u", True, H + 1.9], ["u", True, H + 2.0], ["u", True, 2 * H + 2.0]],
    [["u", True, 0.0], ["u", True, 1.0], ["u", True, 100.0], ["u", False, 101.0], ["u", True, 102.0], ["u", True, 103.0], ["u", True, H + 100.0]],
    [["a", True, 0.0], ["b", True, 0.0], ["a", True, 1.0], ["b", True, 1.0], ["a", True, 2.0], ["b", True, 2.0], ["a", True, 3.0]],
    [["u", False, 0.0]], [["u", True, 1e9 + 0.5], ["u", True, 1e9 + 1], ["u", True, 1e9 + 2], ["u", True, 1e9 + 2 + H], ["u", True, 1e9 + 2 + H - 0.001]],
    [["çağrı", True, 5.0]] * 4,
]:
    stuck_ops(ops)
for i in range(1200):
    t = r.choice([0.0, 1000.0, 1.7e9])
    ops = []
    for _ in range(r.randint(1, 14)):
        ops.append([r.choice(["u", "v", ""]), r.random() < 0.8, t])
        t += r.choice([0, 1, 60.5, H - 1, H, H + 1, 2 * H, 3 * H])
    stuck_ops(ops)

# ── _ucli_box_text ──
def ucli_fake_cap(raw):
    def cap(name, lines=2000, join=False):
        return raw
    return cap


def box_text(raw):
    with mock.patch.object(ws, "tmux_capture", ucli_fake_cap(raw)):
        res = ws._ucli_box_text("u")
    add("_ucli_box_text", {"capture": strip(raw or "")}, res)
    STATS["bt:nonempty"] += bool(res)
    STATS["bt:empty"] += not res
    s = strip(raw or "")
    STATS["bt:noprompt"] += "ucli>" not in s
    STATS["bt:turn"] += bool(res == "" and "ucli>" in s and ws._UCLI_TURN_RE.search(s.split("ucli>")[-1] or ""))
    STATS["bt:multi"] += res != "" and len(s.splitlines()) > 1 and s.count("ucli>") >= 1 and res.count(" ") >= 1
    return res


PROMPTS = ["ucli> ", "ucli>", "[claude-sonnet-5-5 | turn 12 | $0.4123] ucli> ", "[glm | turn 3] ucli> merhaba dünya", "ucli> x ucli> y",
           "\x1b[32mucli>\x1b[0m \x1b[1mmetin\x1b[0m", "ucli> çağrı İ ı 💥", "  ucli>   boşluklu  ", "UCLI> büyük", "ucli> nbsp", "ucli>\ttab"]
AFTER = ["", "  ", "devam eden kaymış satır", "başka kayma", "waiting for response", "Waiting For Response...", "● tool call", "⏺ yanıt", "▸ adım",
         "→ sonuç", "• madde", "tool x", "Tool", "tooling", "toolbox", "[status line]", "  [x] ", "[a] b", "[model | turn 1]", "ıİ tool", "WAITING for responsE",
         "waiting  for response", "ucli>", "  \t", "satır sonu   bölünür", "düz", "x" * 90, "\x1b[2mwaiting for response\x1b[0m", "a\rb"]
for p in PROMPTS:
    for a in AFTER:
        box_text(p + "\n" + a + "\n")
        box_text("önceki çıktı\n" + p + "\n" + a + "\n\n")
        box_text("ilk\n" + p + "\n" + a + "\nikinci kayma\n")
for raw in [None, "", "\n", "log\nlog\n", "ucli", "ucli >", "ucli>\n\n\n", "a\nucli> x\nb\nucli> y\nc\n", "ucli> a\nucli> b\nwaiting for response",
            "ucli> a\n[x | turn 2]\n", "ucli> a\n  [x | turn 2] tail\n", "ucli> a\n \n \n z\n", "ucli> " + "w" * 200 + "\n" + "v" * 200,
            "ucli> \x1b]0;t\x07metin\n", "ucli> \r\nmetin\r\n", "ucli> a\x0bb\x0cc\x1cd\x85e\n"]:
    box_text(raw)
for i in range(2500):
    lines = [r.choice(["log", "", "x" * r.randint(1, 30), r.choice(PROMPTS), r.choice(AFTER), "\x1b[2mgri\x1b[0m"]) for _ in range(r.randint(0, 9))]
    box_text("\n".join(lines) + r.choice(["", "\n", "\n\n"]))

# ── _ucli_box_recheck ──
def recheck(caps_raw, sid="default"):
    log, ev, used = [], [], []

    def cap(name, lines=2000, join=False):
        k = len(used)
        used.append(caps_raw[min(k, len(caps_raw) - 1)])
        log.append(["cap"])
        return used[-1]

    def slp(d):
        log.append(["sleep", d])

    def raw(name, data, guard=False):
        assert guard is True
        log.append(["raw", data])
        return True

    def logev(evn, /, **kw):
        ev.append((evn, kw))

    with mock.patch.object(ws, "tmux_capture", cap), mock.patch.object(time, "sleep", slp), mock.patch.object(ws, "tmux_send_raw", raw), \
            mock.patch.object(ws.sw, "log_event", logev), mock.patch.object(ws.sw, "paths_for", lambda s: "P:" + s):
        res = ws._ucli_box_recheck("u", sid)
    assert len(ev) <= 1
    event = None
    if ev:
        evn, kw = ev[0]
        assert evn == "ucli_send_stuck" and kw["paths"] == "P:" + (sid or "default") and kw["name"] == "u", ev
        event = {"left": kw["left"], "enters": kw["enters"]}
    stripped = [strip(c or "") for c in used]
    add("_ucli_box_recheck", {"caps": stripped}, {"stuck": res, "log": log, "event": event})
    STATS["rc:stuck"] += res
    STATS["rc:ok"] += not res
    STATS["rc:event"] += event is not None
    STATS["rc:empties5"] += not res and log.count(["cap"]) >= 5 and log.count(["raw", "\r"]) <= 3
    STATS["rc:enters0"] += not res and ["raw", "\r"] not in log
    STATS["rc:enters3_break"] += res and log.count(["raw", "\r"]) == 3 and log.count(["cap"]) < 20
    STATS["rc:exhaust_stuck"] += res and log.count(["cap"]) == 20
    STATS["rc:exhaust_clean"] += not res and log.count(["cap"]) == 20
    STATS["rc:enter_then_empty"] += not res and ["raw", "\r"] in log
    STATS["rc:left120"] += bool(event) and len(event["left"]) == 120
    return res


E = "ucli> \n"
T = "ucli> kalan metin\n"
TURN = "ucli> x\nwaiting for response\n"
for caps in [[E], [T, E], [T] * 4, [T] * 6, [T, E, E, E, E, E], [T, E, E, E, T, E, E, E, E, E], [E, E, T, E, E, E, E, E], [T, T, T, E],
             [E] * 3 + [T] * 25, [T] + [E] * 19 + [T], [T, T, T, T, T], [TURN], [TURN, T, TURN], ["ucli> " + "q" * 300 + "\n"], [None], [""],
             ["ucli> ç" * 1 + "ğ" * 200 + "\n"], [E, E, E, E, T, T, T, T, T]]:
    recheck(caps)
    recheck(caps, sid="proj1")
recheck([T], sid="")
for i in range(2000):
    pool = r.choice([[E, T, TURN], [E, T], [E], [T], [E, E, E, T], [T, T, E], [None, E, T, TURN, "x\n"]])
    k = r.randint(1, 26)
    recheck([r.choice(pool) for _ in range(k)], sid=r.choice(["default", "p1", "çağrı"]))
for n in range(0, 22):                      # sınırlar: n boş yoklama, sonra metin
    recheck([E] * n + [T] * 26)
    recheck([T] * n + [E] * 26)
    recheck(([T] + [E] * 3) * n + [E])

# ── _box_has_typed_input ──
def typed_case(cli, raw_text=None, snap_none=False, raises=False, ucli_text=None):
    """`typed` = GERÇEK `typed_input_in_box` (çağıran hesaplar, çekirdek yalnız dağıtır); `ucli_box_text` = gerçek `_ucli_box_text`."""
    def snap(name):
        if raises:
            raise OSError("x")
        return None if snap_none else (("1",), raw_text)

    def cap(name, lines=2000, join=False):
        if raises:
            raise OSError("x")
        return ucli_text

    with mock.patch.object(tmb, "tmux_pane_snapshot", snap), mock.patch.object(ws, "tmux_capture", cap):
        res = ws._box_has_typed_input("s", cli)
    typed = None if (snap_none or raw_text is None) else tmb.typed_input_in_box(raw_text)
    box_text_ = ""
    if cli == "ucli" and not raises:
        with mock.patch.object(ws, "tmux_capture", cap):
            box_text_ = ws._ucli_box_text("s")
    add("_box_has_typed_input", {"cli": cli, "ucli_box_text": box_text_ or "", "typed": typed, "raises": raises}, res)
    STATS["bh:" + ("ucli" if cli == "ucli" else "other")] += 1
    STATS["bh:raises"] += raises
    STATS["bh:true"] += res
    STATS["bh:false"] += not res
    STATS["bh:typed_none"] += cli != "ucli" and typed is None and not raises
    STATS["bh:typed_false"] += cli != "ucli" and typed is False
    STATS["bh:typed_true"] += cli != "ucli" and typed is True
    return res


def screen(line):
    return "\x1b[38;5;246m  tip\x1b[39m\n\n" + RULE + "\n" + line + "\n" + RULE + "\n  auto mode on\n"


PG = "\x1b[38;5;246m❯ \x1b[39m"
for cli in ["claude", "", "agy", "codex", "ucli_x"]:
    for t in [screen(PG), screen(PG + "\x1b[38;5;246mdevam\x1b[39m"), screen("❯ \x1b[2mdevam\x1b[22m"), screen(PG + "merhaba"), screen("❯ hello"),
              screen("❯     "), "sadece log\nbaşka\n", "", None, screen("❯ eski") + screen(PG), screen("❯ yazılı")]:
        typed_case(cli, t)
    typed_case(cli, None, snap_none=True)
    typed_case(cli, "x", raises=True)
for t in ["ucli> yazılı metin\n", "ucli> \n", "", "log\n", "ucli> a\nwaiting for response\n", "ucli> \x1b[2mgri\x1b[0m x\n", None]:
    typed_case("ucli", ucli_text=t)
typed_case("ucli", raises=True)

# ── _send_state (gönderim hatası + diyalog) ──
def state_ops(ops, lang="tr", sid="default"):
    ws._SEND_FAILS.clear()
    ws._DIALOG_STUCK.clear()
    ev, txt, diag = [], [], []
    cfg = sw.Config()
    cfg.lang, cfg.sid = lang, sid
    outs = []
    cur = [0.0]

    def tm():
        return cur[0]

    def logev(evn, /, **kw):
        assert kw.pop("paths") == "P:" + sid
        ev.append(dict(ev=evn, **kw))

    def notify(c, text, click=""):
        assert c is cfg
        txt.append(text)
        return True

    with mock.patch.object(time, "time", tm), mock.patch.object(ws, "_dialog_notify_cfg", lambda: cfg), mock.patch.object(ws, "_notify", notify), \
            mock.patch.object(ws.sw, "log_event", logev), mock.patch.object(ws.sw, "paths_for", lambda s: "P:" + s), \
            mock.patch.object(ws, "diag_log", lambda *a, **k: diag.append([a, k])), mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: "")):
        for op in ops:
            ev.clear(), txt.clear(), diag.clear()
            if op[0] == "note":
                cur[0] = op[4]
                ws._note_send_result(op[1], op[2], op[3])
                out = {"events": list(ev), "texts": list(txt)}
            elif op[0] == "dialog":
                cur[0] = op[4]
                ret = ws._recover_dialog(op[1], (op[2], op[3]))
                assert ret is False
                assert len(diag) == 1 and diag[0][0] == ("send_blocked_dialog",) and diag[0][1]["name"] == op[1] and diag[0][1]["kind"] == op[2]
                out = {"diag": diag[0][1]["head"], "events": list(ev), "texts": list(txt)}
            elif op[0] == "clear":
                ws._DIALOG_STUCK.pop(op[1], None)
                out = {}
            else:
                out = ws._send_fail_result(op[1])
            outs.append(out)
    res = {"ops": outs, "dialog": json.loads(json.dumps(ws._DIALOG_STUCK)), "fails": json.loads(json.dumps(ws._SEND_FAILS))}
    ws._SEND_FAILS.clear()
    ws._DIALOG_STUCK.clear()
    add("_send_state", {"ops": ops, "lang": lang, "sid": sid}, res)
    S = STATS
    for op, out in zip(ops, outs):
        if op[0] == "note":
            S["ss:note_ok"] += bool(op[2])
            S["ss:note_alert"] += bool(out["events"])
            S["ss:note_en"] += bool(out["events"]) and lang == "en"
            S["ss:note_empty_error"] += bool(out["events"]) and op[3] == ""
            S["ss:note_long_error"] += bool(out["events"]) and len(op[3]) > 120
        elif op[0] == "dialog":
            S["ss:dialog"] += 1
            S["ss:dialog_alert"] += bool(out["events"])
            S["ss:dialog_no_alert"] += not out["events"]
            S["ss:dialog_long_head"] += len(op[3]) > 160
            S["ss:dialog_trust"] += op[2] == "trust"
        elif op[0] == "fail_result":
            S["ss:fr_dialog"] += out.get("code") == "dialog_blocked"
            S["ss:fr_plain"] += out.get("error") == "send failed"
            S["ss:fr_dialog_long"] += out.get("code") == "dialog_blocked" and len(out["dialog"]) == 160
    S["ss:suppressed_by_dialog"] += any(op[0] == "note" and not op[2] and name_in(ops, op) for op in ops)
    return res


def name_in(ops, op):
    """Bu `note` işleminden ÖNCE aynı adlı diyalog kaydı oluşmuş ve silinmemiş mi (koşul `name not in _DIALOG_STUCK`)."""
    live = set()
    for o in ops:
        if o is op:
            return op[1] in live
        if o[0] == "dialog":
            live.add(o[1])
        elif o[0] == "clear":
            live.discard(o[1])
    return False


HR = 6 * 3600.0
for lang in ["tr", "en", "de"]:
    state_ops([["note", "y", False, "send failed", 100.0 + i] for i in range(5)] + [["fail_result", "y"], ["note", "y", True, "", 200.0], ["fail_result", "y"]], lang)
    state_ops([["note", "y", False, "send failed", 100.0]] * 3 + [["note", "y", False, "send failed", 100.0 + HR - 0.5], ["note", "y", False, "send failed", 100.0 + HR]], lang)
    state_ops([["note", "y", False, "", 1.0]] * 3 + [["fail_result", "y"]], lang)
    state_ops([["note", "y", False, "çağrı " + "x" * 200, 1.0]] * 3, lang)
    state_ops([["dialog", "x", "trust", "Do you trust the files in this folder?", 10.0], ["dialog", "x", "trust", "baş", 11.0],
               ["dialog", "x", "perm", "Do you want to proceed?", 10.0 + HR - 1], ["dialog", "x", "perm", "Do you want to proceed?", 10.0 + HR],
               ["fail_result", "x"]], lang)
    state_ops([["dialog", "x", "perm", "d" * 300, 0.0], ["note", "x", False, "dialog:perm", 1.0], ["note", "x", False, "dialog:perm", 2.0],
               ["note", "x", False, "dialog:perm", 3.0], ["note", "x", False, "dialog:perm", 4.0], ["fail_result", "x"], ["clear", "x"],
               ["note", "x", False, "dialog:perm", 5.0], ["fail_result", "x"]], lang)
    state_ops([["note", "x", False, "dialog:trust", 1.0], ["fail_result", "x"], ["dialog", "x", "trust", "ç" * 200, 2.0], ["fail_result", "x"]], lang)
    state_ops([["fail_result", "yok"], ["clear", "yok"], ["note", "a", False, "e", 1.0], ["note", "b", False, "e", 1.0], ["note", "a", True, "", 2.0],
               ["note", "a", False, "e2", 3.0], ["fail_result", "a"], ["fail_result", "b"]], lang, "proj")
state_ops([["dialog", "x", "perm", "baş", 0.0], ["dialog", "x", "perm", "baş", 1e12]], "tr", "çağrı")
for i in range(1500):
    names = ["a", "b", "çağrı", ""]
    t = r.choice([0.0, 100.0, 1.7e9])
    ops = []
    for _ in range(r.randint(1, 14)):
        k = r.random()
        n = r.choice(names)
        if k < 0.5:
            ops.append(["note", n, r.random() < 0.2, r.choice(["send failed", "", "dialog:trust", "dialog:perm", "x" * 130, "hata ç"]), t])
        elif k < 0.7:
            ops.append(["dialog", n, r.choice(["trust", "perm", "x"]), r.choice(["baş", "h" * 200, "", "Do you trust?"]), t])
        elif k < 0.8:
            ops.append(["clear", n])
        else:
            ops.append(["fail_result", n])
        t += r.choice([0, 1, 30.5, HR - 1, HR, HR + 1, 2 * HR])
    state_ops(ops, r.choice(["tr", "en", "xx"]), r.choice(["default", "p1"]))

# ── _ucli_send: GERÇEK `_send` (ucli yolu) ──
class Prov:
    def has_conversation(self):
        return True

    def prepare_input(self, t):
        return t

    def input_settle_delay(self):
        return 0.0


def ucli_send(ops, lang="tr"):
    ws._SEND_FAILS.clear()
    ws._DIALOG_STUCK.clear()
    ws._UCLI_STUCK.clear()
    ws._UCLI_STUCK_NOTIFIED.clear()
    cfg = sw.Config()
    cfg.lang, cfg.sid = lang, "default"
    cur, outs = [0.0], []
    sent, asked, ev, txt = [], [], [], []
    cur_op = [None]

    def send_keys(name, text, settle_delay=0.0):
        sent.append(text)
        return cur_op[0][2]

    def recheck(name, sid="default"):
        return cur_op[0][3]

    with mock.patch.object(time, "time", lambda: cur[0]), mock.patch.object(ws, "get_provider", lambda cli: Prov()), \
            mock.patch.object(ws, "tmux_send_keys", send_keys), mock.patch.object(ws, "_ucli_box_recheck", recheck), \
            mock.patch.object(ws, "notify_phone", lambda text, *a, **k: asked.append(text)), mock.patch.object(ws, "_dialog_notify_cfg", lambda: cfg), \
            mock.patch.object(ws, "_notify", lambda c, text, click="": txt.append(text)), \
            mock.patch.object(ws.sw, "log_event", lambda evn, /, **kw: ev.append(dict(ev=evn, **{k: v for k, v in kw.items() if k != "paths"}))), \
            mock.patch.object(ws.sw, "paths_for", lambda s: s):
        for op in ops:
            name, text, ok, stuck, now = op
            sent.clear(), asked.clear(), ev.clear(), txt.clear()
            cur[0], cur_op[0] = now, op
            ret = ws._send(name, "ucli", text)
            assert ret is ok
            outs.append({"sent": sent[0], "asked": asked[0] if asked else None, "events": list(ev), "texts": list(txt)})
    res = {"ops": outs, "ucli": {"stuck": dict(ws._UCLI_STUCK), "notified": dict(ws._UCLI_STUCK_NOTIFIED)},
           "fails": json.loads(json.dumps(ws._SEND_FAILS))}
    ws._SEND_FAILS.clear(), ws._UCLI_STUCK.clear(), ws._UCLI_STUCK_NOTIFIED.clear()
    add("_ucli_send", {"ops": ops, "lang": lang}, res)
    for op, o in zip(ops, outs):
        STATS["se:shortened"] += o["sent"] != op[1] and len(op[1]) > 1500
        STATS["se:plain"] += o["sent"] == op[1]
        STATS["se:asked"] += o["asked"] is not None
        STATS["se:send_failed"] += not op[2]
        STATS["se:fail_alert"] += bool(o["events"]) and o["events"][0]["ev"] == "send_failed_streak"
    return res


BIG = "uzun " * 320
for lang in ["tr", "en"]:
    ucli_send([["u", BIG, True, True, 0.0 + i] for i in range(6)], lang)
    ucli_send([["u", BIG, True, True, 0.0], ["u", BIG, True, True, 1.0], ["u", "kısa", True, True, 2.0], ["u", BIG, True, False, 3.0], ["u", BIG, True, True, 4.0]], lang)
    ucli_send([["u", "x", False, False, 0.0 + i] for i in range(5)] + [["u", "x", True, False, 9.0]], lang)
    ucli_send([["u", BIG, True, True, 0.0], ["u", BIG, True, True, 1.0], ["u", BIG, True, True, 2.0], ["u", BIG, True, True, H + 2.0],
               ["u", BIG, True, True, H + 3.0], ["u", BIG, True, True, 2 * H + 3.0]], lang)
    ucli_send([["a", BIG, True, True, 0.0], ["b", BIG, True, True, 0.0], ["a", BIG, True, True, 1.0], ["a", BIG, True, True, 2.0], ["b", BIG, False, True, 3.0]], lang)
    ucli_send([["u", "x" * 1500, True, True, 0.0], ["u", "x" * 1501, True, True, 1.0], ["u", "x" * 1501, True, True, 2.0], ["u", "ç" * 1501, True, True, 3.0]], lang)
for i in range(450):
    t = r.choice([0.0, 1.7e9])
    ops = []
    for _ in range(r.randint(1, 7)):
        txt_ = r.choice(["x", "ç", "kısa metin", "x" * 1500, "y" * 1501, BIG, "".join(r.choice("ab çğ💥\n") for _ in range(r.randint(1400, 1700)))])
        ops.append([r.choice(["u", "v", "çağrı"]), txt_, r.random() > 0.15, r.random() < 0.7, t])
        t += r.choice([0, 1, 60.5, H, H + 1, 3 * H])
    ucli_send(ops, r.choice(["tr", "en"]))

# ── kapsam ──
need = ["consts", "sv:delivered", "sv:failed", "sv:unverified", "sv:first_box", "sv:first_nobox", "sv:before_pos", "sv:head_empty", "sv:ucli",
        "sv:fail_first_send", "sv:nudge", "sv:enter", "sv:resend", "sv:resend2", "sv:resend_fail", "sv:enters3_fail", "sv:exhaust",
        "sv:delivered_after_resend", "sv:delivered_after_enter", "sv:box_pasted", "sv:box_typed", "sv:box_grey_not_unsent", "sv:nobox_pasted",
        "sv:nobox_pasted_old", "sh:short", "sh:cut", "us:empty", "us:shorten", "us:ask", "bt:nonempty", "bt:empty", "bt:noprompt", "bt:turn",
        "bt:multi", "rc:stuck", "rc:ok", "rc:event", "rc:empties5", "rc:enters0", "rc:enters3_break",
        "rc:enter_then_empty", "rc:left120", "bh:ucli", "bh:other", "bh:raises", "bh:true", "bh:false", "bh:typed_none", "bh:typed_false",
        "bh:typed_true", "ss:note_ok", "ss:note_alert", "ss:note_en", "ss:note_empty_error", "ss:note_long_error", "ss:dialog", "ss:dialog_alert",
        "ss:dialog_no_alert", "ss:dialog_long_head", "ss:dialog_trust", "ss:fr_dialog", "ss:fr_plain", "ss:fr_dialog_long", "ss:suppressed_by_dialog",
        "se:shortened", "se:plain", "se:asked", "se:send_failed", "se:fail_alert"]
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
