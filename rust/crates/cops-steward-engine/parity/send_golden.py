#!/usr/bin/env python3
"""C8d dilim 25: `fixtures/send_golden.json` = Python `_send` / `_send_fail_result` / `trust_dialog.classify` kararlarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/send_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="send-")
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
from claudeops import trust_dialog as td  # noqa: E402

SENT = []
OKS = []
PANES = {}
ws.tmux_capture = lambda name, *a, **k: PANES.get(name)
ws.tmux_send_keys = lambda name, text, settle_delay=0.0, guard=True: (SENT.append((name, text, settle_delay)), OKS.pop(0) if OKS else True)[1]
ws._ucli_box_recheck = lambda name, sid: False
ws._cwd_resolver = lambda: (lambda n: "")
cfg0 = sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci")
ws.steward_config = lambda sid="default": cfg0
RULE = "\u2500" * 20
READY = f"{RULE}\n\u276f\u00a0\n{RULE}\n  ? for shortcuts\n"
PERM = "Bash command\n  rm -rf x\nDo you want to proceed?\n\u276f 1. Yes\n  2. No\nEsc to cancel\n"
TRUST = "Is this a project you created or one you trust?\n\u276f 1. Yes, I trust this folder\n  2. No, exit\nEnter to confirm\n"
RESUME = "Resume a conversation\n> 1. foo\n  2. bar\nEnter to confirm\n"
LOGIN = "Select login method:\n 1. A\n 2. B\n"
UNKNOWN = "Pick one\n> 1. alpha\n  2. beta\nEnter to confirm\n"
cases = []
panes_pure = [("ready", READY), ("perm", PERM), ("trust", TRUST), ("resume", RESUME), ("login", LOGIN), ("unknown", UNKNOWN),
              ("history_mentions_trust", "trust this folder\n" + READY), ("empty", ""), ("plain", "merhaba\nnasilsin\n"),
              ("menu_no_marker", "1. a\n2. b\nto select\n")]
classify = [{"name": n, "text": t, "want": (list(td.classify(t)) if td.classify(t) else None)} for n, t in panes_pure]


def case(name, now, cli, text, pane, oks, notify_expect=None):
    NOW[0] = now
    del NOTES[:]
    del SENT[:]
    OKS[:] = list(oks)
    PANES.clear()
    if pane is not None:
        PANES["s"] = pane
    ret = ws._send("s", cli, text)
    fr = ws._send_fail_result("s")
    cases.append({"name": name, "now": now, "cli": cli, "text": text, "pane": pane, "oks": oks, "ret": ret, "fail_result": fr,
                  "sent": [list(x) for x in SENT], "notes": list(NOTES), "log": snap()["log.jsonl"]})


T = 1700000000.0
case("claude_ok", T, "claude", "merhaba", READY, [True])
case("shell_no_conversation", T + 1, "shell", "x", None, [])
case("codex_settle", T + 2, "codex", "x", None, [True])
case("ucli_folds_lines", T + 3, "ucli", "a\n b\tc", None, [True])
case("claude_send_fail_1", T + 10, "claude", "x", READY, [False])
case("claude_send_fail_2", T + 20, "claude", "x", READY, [False])
case("claude_send_fail_3_streak_notifies", T + 30, "claude", "x", READY, [False])
case("claude_send_fail_4_within_6h_silent", T + 40, "claude", "x", READY, [False])
case("claude_ok_clears", T + 50, "claude", "x", READY, [True])
case("permission_dialog_blocks_and_notifies", T + 100, "claude", "x", PERM, [])
case("permission_dialog_again_silent", T + 110, "claude", "x", PERM, [])
case("trust_dialog_unregistered_blocks", T + 120, "claude", "x", TRUST, [])
case("dialog_gone_clears_stuck_then_ok", T + 130, "claude", "x", READY, [True])
case("dialog_after_6h_notifies_again", T + 100 + 7 * 3600, "claude", "x", RESUME, [])
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"classify": classify, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"], c["ret"], len(c["notes"])) for c in cases])
