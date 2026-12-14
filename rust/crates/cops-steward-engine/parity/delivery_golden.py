#!/usr/bin/env python3
"""C8d dilim 32: `fixtures/delivery_golden.json` = Python `_send_verified` teslim doğrulama döngüsünün (`_maintain_owned`, `_sync_tbd_questions`,
`_check_outcomes`, bu sırayla) GERÇEK dosya sonucu: state/questions/log + bildirimler. Girdi: SessionView listesi, projelerin TOBEDECIDED.md
metinleri (gerçek dosya), `outcome_pending`. Rust `tests/tickprep_parity.rs` `run_pre_steps` ile aynı adımları koşar; her adımdan sonra üç
dosya BİREBİR eşit olmalı. Kullanım: `python3 -I parity/tickprep_golden.py`."""
import dataclasses, json, os, shutil, site, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import tbd_questions as tq  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/delivery_golden.json")
STEW = sw.STEWARD_DIR
N = [0]
NOW = [1700000000.0]


def token_hex(k):
    N[0] += 1
    return f"{N[0]:0{2 * k}x}"


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)
NOTES = []
ws._notify = lambda cfg, text, click="": NOTES.append(text) or True
ROOT = tempfile.mkdtemp(prefix="deliv-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "jobs.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out





import types as _t  # noqa: E402

CAPS = []
RAW = []
SENDS = []
SLEEPS = []
SEND_OKS = []
idx = [0]


def fake_capture(name, *a, **k):
    i = min(idx[0], len(CAPS) - 1)
    idx[0] += 1
    return CAPS[i] if CAPS else ""


ws.tmux_capture = fake_capture
ws.tmux_send_raw = lambda name, data, guard=False: (RAW.append(data), True)[1]
ws._send = lambda name, cli, text, sid="default": (SENDS.append(text), SEND_OKS.pop(0) if SEND_OKS else True)[1]
RULE = "\u2500" * 20
MSG = "[claudeops degnekci - p1] Amac: hedef. Simdi su isi yap lutfen cok onemli bir mesaj uzun uzun"
MSG_PAD = MSG
screen = lambda outside, box: f"{outside}\n{RULE}\n\u276f\u00a0{box}\n{RULE}\n  ? for shortcuts\n"
EMPTY = screen("onceki konusma", "")
cases = []


def case(name, caps, cli="claude", send_oks=None, message=MSG):
    CAPS[:] = list(caps); del RAW[:]; del SENDS[:]; del SLEEPS[:]
    SEND_OKS[:] = list(send_oks or []); idx[0] = 0
    res = ws._send_verified("s", cli, message, sleep=lambda s: SLEEPS.append(s))
    cases.append({"name": name, "caps": list(caps), "cli": cli, "send_oks": list(send_oks or []), "message": message, "res": res,
                  "raw": list(RAW), "sends": list(SENDS), "sleeps": list(SLEEPS), "captures": idx[0]})


case("delivered_when_message_appears", [EMPTY, EMPTY, screen("onceki konusma\n" + MSG, "")])
case("old_identical_header_does_not_fake_delivery", [screen(MSG, ""), screen(MSG, "")] + [screen(MSG, "")] * 14)
case("pasted_text_in_box_gets_enter", [EMPTY, screen("x", "[Pasted text #1 +12 lines]"), screen("x\n" + MSG, "")])
case("pasted_text_ignoring_enter_gets_space_then_enter", [EMPTY, screen("x", "[Pasted text #1]"), screen("x", "[Pasted text #1]"), screen("x\n" + MSG, "")])
case("permanently_stuck_paste_fails_without_resend", [EMPTY] + [screen("x", "[Pasted text #1]")] * 8)
case("text_unsent_in_input_box_is_not_delivered", [EMPTY, screen("x", MSG[:60]), screen("x\n" + MSG, "")])
case("text_stuck_in_box_forever_fails", [EMPTY] + [screen("x", MSG[:60])] * 8)
case("placeholder_in_transcript_does_not_trigger_enter", [EMPTY, screen("[Pasted text #1] eski kayit\n" + MSG, "")])
case("grey_suggestion_in_box_is_not_unsent", [EMPTY, screen("x\n" + MSG, "\x1b[2m" + MSG[:50] + "\x1b[0m")])
case("colored_typed_text_in_box_counts_as_unsent", [EMPTY, screen("x", "\x1b[32m" + MSG[:50] + "\x1b[0m")] + [screen("x", "\x1b[32m" + MSG[:50] + "\x1b[0m")] * 6)
case("resend_when_nothing_arrived", [EMPTY] + [EMPTY] * 5 + [screen("x\n" + MSG, "")])
case("resend_exhausted_fails", [EMPTY] + [EMPTY] * 14)
case("ucli_unverified_skip", [EMPTY], cli="ucli")
case("first_send_fails", [EMPTY], send_oks=[False])
case("resend_fails", [EMPTY] + [EMPTY] * 8, send_oks=[True, False])
case("no_box_placeholder_in_tail_enters", ["konusma\n[Pasted text #1]", "konusma\n" + MSG], )
case("empty_message_unverified", [EMPTY], message="   ")
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:20], c["res"], len(c["raw"]), len(c["sends"])) for c in cases])
