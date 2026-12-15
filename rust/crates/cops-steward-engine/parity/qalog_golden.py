#!/usr/bin/env python3
"""C8d dilim 38: `fixtures/qalog_golden.json` = Python `qa_log.append_qa` (dosya yoksa False, tek satır ekleme, kırpma, boşluk indirgeme).
TZ=UTC. Kullanım: `python3 -I parity/qalog_golden.py`."""
import json, os, shutil, site, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
os.environ["TZ"] = "UTC"
time.tzset()
from claudeops import qa_log  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/qalog_golden.json")
ROOT = tempfile.mkdtemp(prefix="qalog-")
T = 1700000000.0
cases = []


def rec(name, proj, kind="answer", actor="cli", text="metin", ref="", now=T, prv="file", pre="", post=""):
    """prv: file (dosya var) | nofile (dizin var dosya yok) | nodir | isdir (SORU-CEVAP.md bir dizin) | none (proj boş: yol verilmez)."""
    base = os.path.join(ROOT, proj) if proj else ""
    d = base + "-prv"
    shutil.rmtree(d, ignore_errors=True)
    if prv in ("file", "nofile", "isdir"):
        os.makedirs(d)
    if prv == "file":
        open(os.path.join(d, "SORU-CEVAP.md"), "w", encoding="utf-8").write("# QA\n- eski\n")
    if prv == "isdir":
        os.makedirs(os.path.join(d, "SORU-CEVAP.md"))
    lp = pre + base + post if proj else pre + post
    res = qa_log.append_qa(lp, kind, actor, text, ref=ref, now=now)
    f = os.path.join(d, "SORU-CEVAP.md")
    after = open(f, encoding="utf-8").read() if os.path.isfile(f) else None
    cases.append({"name": name, "proj": proj, "pre": pre, "post": post, "prv": prv, "kind": kind, "actor": actor, "text": text, "ref": ref,
                  "now": now, "res": res, "after": after})


rec("basic", "p1")
rec("with_ref", "p1", ref="q20261207_1", kind="directive", actor="brain")
rec("multiline_text", "p1", text="  bir\n iki\t\tuc\r\n  dort  ")
rec("long_text_truncated", "p1", text="a" * 700)
rec("exact_600", "p1", text="b" * 600)
rec("601", "p1", text="c" * 601)
rec("unicode_trunc", "p1", text="ç" * 650)
rec("empty_kind_actor", "p1", kind="  ", actor="")
rec("kind_actor_multiline", "p1", kind="a\nb", actor=" x  y ")
rec("ref_blank_ws", "p1", ref="   ")
rec("ref_multiline", "p1", ref="r\n1")
rec("empty_text", "p1", text="")
rec("trailing_slash", "p1", post="/")
rec("two_slashes", "p1", post="//")
rec("padded_path", "p1", pre="  ", post=" \n")
rec("empty_path", "", prv="none")
rec("whitespace_path", "", pre="   ", prv="none")
rec("no_file", "p1", prv="nofile")
rec("no_dir", "p1", prv="nodir")
rec("target_is_dir", "p1", prv="isdir")
rec("fractional_now", "p1", now=T + 0.9)
rec("minute_boundary", "p1", now=1700000039.0)
rec("old_epoch", "p1", now=86399.0)
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"], c["res"]) for c in cases])
