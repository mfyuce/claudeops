"""Altın vektörler: aynı girdiler Python'dan (`py/claudeops`, salt okunur) geçirilir, çıktılar
`tests/golden/` altına yazılır; Rust `tests/golden.rs` aynı dosyaları okuyup kendi çıktısıyla karşılaştırır.

Koşum (repo kökünden):  python3 -I rust/crates/cops-procscan/parity/gen_golden.py
Yazdığı tek yer `rust/crates/cops-procscan/tests/golden/` (+ geçici dizin). Canlı süreç/transkript OKUMAZ.
Python sürümüne bağlıdır (`fromisoformat` 3.11'de genişledi): dosyaya sürüm yazılır, test yalnız bilgi verir.
"""
from __future__ import annotations

import json
import os
import socket
import subprocess
import sys
import types

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pyenv  # noqa: E402

OUT = pyenv.HERE.parent / "tests" / "golden"
TMP = pyenv.setup(extra_allowed=[str(OUT)])

import psutil  # noqa: E402
from claudeops import discovery, mirrors, needs_ho, orphan_watch as ow, session_usage as su  # noqa: E402
from claudeops.providers import PROVIDERS  # noqa: E402
from claudeops.providers.claude_provider import _encode_cwd  # noqa: E402
from claudeops.session import Session  # noqa: E402

RFH = "READY FOR HANDOVER"
BTIME = 1_000_000


def rfh_cases():
    texts = [
        "", RFH, f"  {RFH}", f"\t{RFH}", f"## {RFH} (x)", f"**{RFH}**", f"#*# * {RFH}", f"> {RFH}", f"`{RFH}`",
        f"x {RFH}", f"{RFH}X", RFH.lower(), f"- {RFH}", f"1. {RFH}", f"\u00a0{RFH}", f"\u3000{RFH}", f"\u200b{RFH}",
        f"\x1f{RFH}", f"\x1c{RFH}", f"a\x85{RFH}", f"a\u2028{RFH}", f"a\r{RFH}", f"a\r\n{RFH}", f"a\v{RFH}",
        f"```\n{RFH}\n```", f"   ```py\n{RFH}\n```", f"```\n```\n{RFH}", f"````\n{RFH}", f"~~~\n{RFH}\n~~~",
        f"```\nx\n````\n{RFH}", f"``` ```\n{RFH}", f"özet\n\n## {RFH} (26 Kas)\n- devam", f"#\n#{RFH}",
        f"\ufeff{RFH}", f"*\t#  {RFH}", f"```\n{RFH}", f"a\n```b\n{RFH}\n```\n{RFH}", f"**\u00a0{RFH}", f"_{RFH}_",
    ]
    return [[t, needs_ho.rfh_marker_in(t)] for t in texts]


def name_cases():
    names = ["hc", "hc58", "cops20260824_1", "mo_1_2", "a_", "a1b", "a\u0661", "hc1\n", "a\u00b2", "Hc1", "claude@x#1",
             "", "a_1_", "a__1", "ğ1", "a1_2_3", "a\u0660_\u0661", "abc\n\n", "x1\r"]
    base = [[n, Session(name=n, pid=1).base] for n in names]
    fb = [[c, w, p, discovery.fallback_name(c, w, p)] for c, w, p in [
        ("ucli", "/a/b/", 5), ("shell", "/", 5), ("codex", "/a/b/revdev/", 7), ("agy", "//", 1), ("x", "rel", 2),
        ("x", "/a b/ç d", 3), ("x", "/a//", 4)]]
    cwds = ["/a_b/veri_madenciliği.x", "/", "", "/tmp/a.b-c_d", "/ev/Ünite 3/İ", "/x/\u0661\u0662", "/x/😀"]
    enc = [[c, _encode_cwd(c)] for c in cwds]
    toks = [0, 5, 999, 1000, 1049, 1050, 1051, 9999, 99949, 99950, 999949, 999950, 999999, 1_000_000, 1_004_999,
            1_005_000, 1_234_567, 12345, 10**12, 2**53 + 1, 2**63 - 1]
    fmt = [[n, su.fmt_tokens(n)] for n in toks]
    return {"base": base, "fallback_name": fb, "encode_cwd": enc, "fmt_tokens": fmt}


def committed_after_cases():
    isos = ["", "2026-11-04", "2026-11-04T10", "2026-11-04T10:00", "2026-11-04T10:00:00", "2026-11-04T10:00:00.123",
            "2026-11-04T10:00:00.123456", "2026-11-04T10:00:00.1234", "2026-11-04T10:00:00Z", "2026-11-04T10:00:00+03:00",
            "2026-11-04T10:00:00-01:30", "2026-11-04T10:00:00+0300", "2026-11-04T10:00:00+03",
            "2026-11-04T10:00:00+03:00:30", "2026-11-04T10:00:00+03:00:30.123456", "2026-11-04 07:00:00+00:00",
            "2026-11-04x07:00:00", "2026-11-04ğ07:00", "2026-W45", "20261104", "2026-11-4", "2024-02-29", "2100-02-29",
            "2026-11-04T24:00", "2026-11-04T10:60", "2026-11-04T10:00:60", "2026-11-04T10:00:00+24:00",
            "2026-11-04T10:00:00+23:59", "0001-01-01", "9999-12-31T23:59:59.999999", "bozuk", "2026-11-04T",
            "\u0662\u0660\u0662\u0666-11-04"]
    bases = isos + [" 2026-11-04T09:00:00+03:00\n", "2026-11-04T10:00:00+03:00 "]
    needs_ho._is_git_repo = lambda cwd: True
    needs_ho._repo_baseline_get = lambda cwd: ""
    ts = needs_ho._STATE_DIR / "last-handover.ts"
    out = []
    for ci in isos:
        needs_ho._git = lambda cwd, *a, _ci=ci: _ci
        for b in bases:
            ts.write_text(b)
            out.append([ci, b, needs_ho.repo_committed_since("/x")])
    ts.unlink()
    return out


def provider_cases():
    argvs = [
        "/usr/bin/claude --x", "bash -c claude", "codex", "codex resume u", "codex app-server", "codex exec x",
        "copilot --server --stdio", "copilot --stdio", "ucli chat x", "ucli chat --repl", "claudeops-shell -", "claude/",
        "claude/.", "claude --remote-control a --resume S --model m --permission-mode auto --effort max", "claude --model",
        "claude --resume", "claude --resume --model x",
        "codex resume U --sandbox read-only --ask-for-approval on-request -c model_reasoning_effort=high",
        "codex --sandbox read-only", "codex --sandbox workspace-write --ask-for-approval never",
        "codex --sandbox workspace-write --ask-for-approval on-request --dangerously-bypass-approvals-and-sandbox",
        "codex --sandbox read-only --ask-for-approval never", "codex --config model_reasoning_effort=low -c x=1",
        "codex -c model_reasoning_effort= -c model_reasoning_effort=high", "codex -c", "codex resume",
        "copilot", "copilot --yolo", "copilot --mode plan --yolo", "copilot --reasoning-effort low",
        "copilot --effort  --reasoning-effort low", "copilot --mode autopilot", "copilot --autopilot --mode plan",
        "copilot --allow-all", "copilot --resume r --model m",
        "ucli chat --repl --session s --max-steps 200 --max-tool-calls 256 --max-output-tokens 16000",
        "ucli chat --repl --session s --max-steps 200 --max-tool-calls 256 --max-output-tokens 16000 --max-context-kib 16384",
        "ucli chat --repl --session s --max-steps 200 --max-tool-calls 256 --max-output-tokens 16000 --max-context-kib 1",
        "ucli chat --repl --max-steps 25 --max-context-kib 256 --max-tool-calls 64 --max-output-tokens 4096",
        "ucli chat --repl --max-steps 25 --max-steps 200 --max-tool-calls 256 --max-output-tokens 16000",
        "ucli --repl --allow-edit", "ucli --repl --allow-create --model a --model b", "ucli --repl --model",
        "ucli --repl --session", "agy --conversation c1 --model m --mode plan", "agy --mode accept-edits --effort high",
        "agy --dangerously-skip-permissions --mode plan", "agy --conversation", "claudeops-shell --model x",
    ]
    out = []
    for a in argvs:
        cmd = a.split(" ")
        prov = next((p for p in PROVIDERS.values() if p.matches_proc(cmd)), None)
        info = prov.extract_info(cmd, cwd="", session_name="") if prov else None
        out.append([cmd, prov.name if prov else None, info])
    out.append([[], None, None])
    specs = []
    for a in ["python3 -m claudeops watch node_b:a", "python3 -m claudeops watch a", "python3 -m claudeops watch --port 1 a",
              "python3 -m claudeops watch h:a --transport ws --follow", "python3 -m claudeops watch a --once",
              "python3 -m claudeops watch :a", "python3 -m claudeops watch h:", "python3 -m claudeops watch",
              "python3 -m claudeops watch --port 1", "python3 -m claudeops list x", "watch claudeops x",
              "claudeops list x", "x claudeops watch  a", "x claudeops watch h: a", "x claudeops watch a:b:c",
              "x claudeops watch  h :  a ", "x claudeops watch --port --once a", "x claudeops watch -v a",
              "x claudeops watch --transport", "claudeops watch a"]:
        cmd = a.split(" ")
        specs.append([cmd, mirrors.spec_from_cmdline(cmd)])
    return {"detect_info": out, "mirror_spec": specs}


def row(t, content, **kw):
    return json.dumps({"type": t, "message": {"content": content}, **kw}, ensure_ascii=False).encode() + b"\n"


def transcript_cases():
    m = f"## {RFH}"
    txt = lambda s: [{"type": "text", "text": s}]  # noqa: E731
    cases = {
        "empty": b"",
        "user_then_rfh": row("user", "iş") + row("assistant", txt(m)),
        "rfh_then_user": row("assistant", txt(m)) + row("user", "bir iş daha"),
        "rfh_then_tool_result": row("assistant", txt(m)) + row("user", [{"type": "tool_result"}, {"type": "text", "text": "x"}]),
        "user_mentions_rfh": row("user", txt(f"bitince '{RFH}' de")) + row("assistant", txt("tamam")),
        "system_rfh": row("system", txt(m)) + row("api-request-blob", m) + row("attachment", m),
        "meta_and_sidechain": row("user", "x", isMeta=True) + row("user", "y", isSidechain=True) + row("user", "  "),
        "string_content": row("user", "x") + row("assistant", m),
        "rfh_in_code": row("user", "x") + row("assistant", txt(f"```\n{RFH}\n```")),
        "broken_lines": b"\n{bozuk\n\xff\xfe\r" + row("user", "x").rstrip(b"\n") + b"\r"
                        + b'{"type":"assistant","message":{"content":"READY FOR HANDOVER \\ud800"}}',
        "crlf": row("user", "x").replace(b"\n", b"\r\n") + row("assistant", m).replace(b"\n", b"\r\n"),
        "non_object_line": row("user", "x") + b"123\n",
        "array_line": b"[]\n" + row("user", "x"),
        "message_null": b'{"type":"user","message":null}\n',
        "message_string": b'{"type":"user","message":"x"}\n' + row("assistant", m),
        "text_not_string": row("user", [{"type": "text", "text": 1}]),
        "text_missing": row("user", [{"type": "text"}]) + row("assistant", m),
        "blocks_not_dicts": row("user", ["x", 1, None, {"type": "text", "text": "y"}]) + row("assistant", m),
        "content_number": row("user", 5) + row("assistant", m),
        "no_type": b'{"message":{"content":"x"}}\n',
        "rfh_text_list_joined": row("user", "x") + row("assistant", [{"type": "text", "text": "a"},
                                                                     {"type": "text", "text": f"\n{RFH}"}]),
        "assistant_text_not_string": row("user", "x") + row("assistant", [{"type": "text", "text": None}]),
        "nan_line": row("user", "x") + b'{"type":"assistant","message":{"content":"' + RFH.encode() + b'"},"n":NaN}\n',
        "dup_keys": row("user", "x") + b'{"type":"user","type":"assistant","message":{"content":"' + RFH.encode() + b'"}}\n',
        "meta_falsy": row("user", "x", isMeta=0),
        "lone_surrogate_user": b'{"type":"user","message":{"content":"\\udc00"}}\n',
        "user_whitespace_unicode": row("user", "\u00a0\u3000"),
        "user_sep_chars": row("user", "\x1c\x1f"),
    }
    d = OUT / "transcripts"
    pyenv.rmtree(d)
    d.mkdir(parents=True)
    out = {}
    for name, data in cases.items():
        p = d / f"{name}.jsonl"
        p.write_bytes(data)
        res = {}
        for fn in ("has_real_user_turn", "handover_done"):
            try:
                res[fn] = getattr(needs_ho, fn)(str(p))
            except Exception as e:  # Python'un istisnası: Rust'ta BadTranscript
                res[fn] = {"error": type(e).__name__}
        out[name] = res
    return out


def urow(mid, rid="r", model="claude-sonnet-5-5", out=5, typ="assistant", **extra):
    msg = {"id": mid, "model": model, "usage": {"input_tokens": 10, "output_tokens": out,
                                                 "cache_creation_input_tokens": 2, "cache_read_input_tokens": 3}}
    r = {"type": typ, "requestId": rid, "message": msg}
    r.update(extra)
    return json.dumps(r).encode() + b"\n"


def usage_cases():
    raw = lambda s: s.encode() + b"\n"  # noqa: E731
    cases = {
        "basic": {"main": urow("m1") + urow("m1", out=9) + urow("m1", rid="r2", model="claude-opus-5-5", out=1)},
        "synthetic": {"main": urow("m1") + urow("s", model="<synthetic>")},
        "bad_model_middle": {"main": urow("m1") + urow("m2", model=5) + urow("m3")},
        "bad_model_last": {"main": urow("m1") + urow("m2", model=5)},
        "falsy_model": {"main": urow("m1", model=0) + urow("m2", model=None) + urow("m3", model="")},
        "list_id": {"main": urow("m1") + urow([1])},
        "list_request_id": {"main": urow("m1", rid=[1])},
        "dict_uuid": {"main": urow(None, uuid={"a": 1})},
        "num_ids_equal": {"main": urow(1, rid=1) + urow(1.0, rid=True, out=7) + urow(True, rid=1.0, out=3)},
        "row_vs_pair_key": {"main": urow("row", rid="u1", out=4) + urow(None, uuid="u1", out=8)},
        "no_ids": {"main": urow(None) + urow(None) + urow("", uuid="")},
        "null_vs_missing_rid": {"main": urow("m", rid=None) + raw(json.dumps(
            {"type": "assistant", "message": {"id": "m", "model": "x", "usage": {"output_tokens": 9}}}))},
        "counts_types": {"main": raw(json.dumps({"type": "assistant", "message": {"id": "a", "model": "x", "usage": {
            "input_tokens": "12", "output_tokens": 2.7, "cache_creation_input_tokens": -4, "cache_read_input_tokens": True}}}))
            + raw(json.dumps({"type": "assistant", "message": {"id": "b", "model": "x", "usage": {
                "input_tokens": " 1_0 ", "output_tokens": "1.5", "cache_creation_input_tokens": None,
                "cache_read_input_tokens": [1]}}}))},
        "usage_not_dict": {"main": raw(json.dumps({"type": "assistant", "message": {"id": "x", "usage": "s"}})) + urow("m1")},
        "message_not_dict": {"main": raw(json.dumps({"type": "assistant", "message": "usage"})) + urow("m1")},
        "surrogate_id": {"main": b'{"type":"assistant","requestId":"r","message":{"id":"\\ud800","model":"x","usage":'
                                 b'{"output_tokens":3}}}\n' + urow("m1")},
        "partial_last": {"main": urow("m1") + urow("m2")[:20]},
        "dup_keys": {"main": b'{"type":"user","type":"assistant","message":{"id":"d","model":"x","usage":{"output_tokens":1},'
                             b'"usage":{"output_tokens":6}}}\n' + urow("m1")},
        "invalid_utf8": {"main": b'{"type":"assistant","message":{"id":"z","model":"\xff","usage":{}}}\n' + urow("m1")},
        "families": {"main": urow("a", model="Claude-FABLE-x") + urow("b", model="sonnet-opus") + urow("c", model="HAIKU")},
        "subagents": {"main": urow("m1"), "agent-1.jsonl": urow("m1", model="claude-haiku-5"),
                      "agent-2.jsonl": urow("s2", out=40) + urow("s2", out=2), "other.jsonl": urow("o"),
                      ".agent-h.jsonl": urow("h"), "agent-x.json": urow("j")},
        "subagent_bad": {"main": urow("m1"), "agent-1.jsonl": urow("q", model=[1])},
        "missing": {},
        # --- kapsam denetimi (15 Ara): satır biçimi kenarları ---
        "garbage_with_usage": {"main": raw(b'not json "usage" {'.decode()) + urow("m1")},
        "array_toplevel": {"main": raw('["usage", 1]') + raw('{"usage": 1}') + urow("m1")},
        "crlf": {"main": urow("c1")[:-1] + b"\r\n" + urow("c2")[:-1] + b"\r\n"},
        "blank_lines": {"main": b"\n\n" + urow("b1") + b"\n   \n"},
        "no_usage_substring": {"main": raw(json.dumps({"type": "assistant", "message": {"id": "q", "model": "x"}})) + urow("m1")},
        "usage_empty_dict": {"main": raw(json.dumps({"type": "assistant", "message": {"id": "e", "model": "x", "usage": {}}}))},
        "model_missing": {"main": raw(json.dumps({"type": "assistant", "message": {"id": "e", "usage": {"output_tokens": 4}}}))},
        "type_not_assistant": {"main": urow("u", typ="user") + urow("s", typ="system") + raw(json.dumps(
            {"message": {"id": "n", "model": "x", "usage": {"output_tokens": 1}}})) + urow("m1")},
        # u64 sınırı içinde büyük sayılar (Python ile birebir eşit olmalı); negatif/çok küçük -> 0
        "big_numbers_u64": {"main": raw('{"type":"assistant","message":{"id":"b","model":"x","usage":{"input_tokens":9223372036854775807,'
                                        '"output_tokens":18446744073709551600,"cache_creation_input_tokens":1.8e19,"cache_read_input_tokens":-1e30}}}')
                            + urow("m1")},
        # BİLİNEN sapma (KNOWN_USAGE): toplam u64'ü aşar; Rust u64::MAX'ta doyar, Python sınırsız tam sayı
        "overflow_u64": {"main": raw('{"type":"assistant","message":{"id":"a","model":"x","usage":{"input_tokens":10000000000000000000,'
                                     '"output_tokens":1000000000000000000000}}}')
                         + raw('{"type":"assistant","message":{"id":"b","model":"x","usage":{"input_tokens":10000000000000000000,'
                               '"output_tokens":3}}}') + urow("m1")},
        # BİLİNEN sapma (KNOWN_USAGE): serde `NaN`/`Infinity`/aralık dışı `1e400` belirtecini reddeder, satır atlanır; Python kabul eder (alan 0)
        "json_nonfinite": {"main": raw('{"type":"assistant","message":{"id":"a","model":"x","usage":{"output_tokens":1e400}}}')
                           + raw('{"type":"assistant","message":{"id":"c","model":"x","usage":{"cache_creation_input_tokens":Infinity}}}')
                           + raw('{"type":"assistant","message":{"id":"d","model":"x","usage":{"cache_read_input_tokens":NaN}}}') + urow("m1")},
        "deep_nesting": {"main": b"[" * 100000 + b'"usage"' + b"]" * 100000 + b"\n" + urow("m1")},
        "unicode_models": {"main": urow("a", model="SONNET-\u0130") + urow("b", model="\u212aelvin-OPUS") + urow("c", model="fa\u1e9eble")},
        "no_trailing_newline_only": {"main": urow("m1")[:-1]},
        "empty_file": {"main": b""},
        "subagents_dir_named_agent": {"main": urow("m1"), "agent-1.jsonl": urow("s1"), "_dirs": ["agent-d.jsonl"]},
        "subagents_empty_star": {"main": urow("m1"), "agent-.jsonl": urow("s1"), "agent-jsonl": urow("s2")},
        "main_without_ext": {"_main": "s.log", "main": urow("m1")},
        "glob_brackets[1]": {"main": urow("m1"), "agent-1.jsonl": urow("s1")},
    }
    d = OUT / "usage"
    pyenv.rmtree(d)
    d.mkdir(parents=True)
    out = {}
    mains = {}
    for name, files in cases.items():
        cd = d / name
        cd.mkdir()
        mains[name] = files.get("_main", "s.jsonl")
        main = cd / mains[name]
        for fname, data in files.items():
            if fname == "_main":
                continue
            if fname == "_dirs":
                for dn in data:
                    (cd / "s" / "subagents" / dn).mkdir(parents=True, exist_ok=True)
            elif fname == "main":
                main.write_bytes(data)
            else:
                (cd / "s" / "subagents").mkdir(parents=True, exist_ok=True)
                (cd / "s" / "subagents" / fname).write_bytes(data)
        su._files.clear()
        su._summaries.clear()
        base = _usage_skips()
        out[name] = [_with_skips(su.usage_for_path(str(main)), base), _with_skips(su.usage_for_path(str(main)), base)]
    return out, mains


def _usage_skips() -> int:
    return su._skipped["usage_row"] + su._skipped["usage_line_too_long"]


def _with_skips(u, base):
    """Rust `Usage.skipped_rows` dosya durumu başına birikir (dosya baştan okununca sıfırlanır); Python karşılığı süreç
    geneli sayaçların, önbellek temizlendiğinden beri artışı."""
    return None if u is None else {**u, "skipped_rows": _usage_skips() - base}


import base64 as _b64


def _b(data: bytes) -> str:
    return _b64.b64encode(data).decode()


def _run_steps(steps, patch=None):
    """Adım listesi (dosya işlemleri + çağrı) Python `usage_for_path` ile koşturulur; Rust aynı işlemleri geçici dizinde yeniden uygular.
    İşlem: {"w": dosya, "b": b64} (yaz/değiştir), {"a": dosya, "b": b64} (ekle), {"t": dosya, "n": boyut} (kısalt), {"rm": dosya}, {"call": true}.
    `dosya`: "main" ya da alt ajan adı. Sonuç: her çağrının çıktısı (`skipped_rows` ÇIKARILMAZ yalnız `with_skips` istenirse)."""
    import tempfile as _tf
    from pathlib import Path
    base_dir = Path(_tf.mkdtemp(prefix="usage-incr-", dir=TMP))
    main = base_dir / "s.jsonl"
    sub = base_dir / "s" / "subagents"

    def path(f):
        return main if f == "main" else sub / f

    su._files.clear()
    su._summaries.clear()
    results = []
    saved = (su._MAX_LINE_BYTES, su._SKIP_CHUNK)
    if patch:
        su._MAX_LINE_BYTES, su._SKIP_CHUNK = patch
    try:
        base = _usage_skips()
        for st in steps:
            if "w" in st:
                p = path(st["w"])
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(_b64.b64decode(st["b"]))
            elif "a" in st:
                p = path(st["a"])
                p.parent.mkdir(parents=True, exist_ok=True)
                with open(p, "ab") as f:
                    f.write(_b64.b64decode(st["b"]))
            elif "t" in st:
                os.truncate(path(st["t"]), st["n"])
            elif "rm" in st:
                os.remove(path(st["rm"]))
            elif st.get("call"):
                u = su.usage_for_path(str(main))
                results.append(None if u is None else ({**u, "skipped_rows": _usage_skips() - base} if patch else u))
    finally:
        su._MAX_LINE_BYTES, su._SKIP_CHUNK = saved
    pyenv.rmtree(base_dir)
    return results


def usage_incremental():
    raw = lambda s: s.encode() + b"\n"  # noqa: E731
    a, b, c = urow("a", out=1), urow("b", out=2), urow("c", out=3)
    call = {"call": True}
    sc = {
        "append": [{"w": "main", "b": _b(a + b)}, call, {"a": "main", "b": _b(c + urow("a", out=9))}, call],
        "append_smaller_dup": [{"w": "main", "b": _b(urow("a", out=9))}, call, {"a": "main", "b": _b(urow("a", out=1))}, call],
        "partial_then_complete": [{"w": "main", "b": _b(a + b[:40])}, call, {"a": "main", "b": _b(b[40:])}, call],
        "partial_stays_partial": [{"w": "main", "b": _b(a + b[:40])}, call, call, {"a": "main", "b": _b(b[40:60])}, call],
        "truncate_restart": [{"w": "main", "b": _b(a + b + c)}, call, {"t": "main", "n": len(a)}, call, {"a": "main", "b": _b(b)}, call],
        "truncate_mid_line": [{"w": "main", "b": _b(a + b + c)}, call, {"t": "main", "n": len(a) + 10}, call, {"a": "main", "b": _b(b[10:])}, call],
        "truncate_to_zero": [{"w": "main", "b": _b(a + b)}, call, {"t": "main", "n": 0}, call, {"a": "main", "b": _b(c)}, call],
        "replace_same_size": [{"w": "main", "b": _b(urow("a", out=1))}, call, {"w": "main", "b": _b(urow("a", out=2))}, call],
        "replace_larger_other": [{"w": "main", "b": _b(a + b)}, call, {"w": "main", "b": _b(urow("z1") + urow("z2") + urow("z3") + urow("z4"))}, call],
        "replace_smaller": [{"w": "main", "b": _b(a + b + c)}, call, {"w": "main", "b": _b(urow("z1"))}, call],
        "remove_main": [{"w": "main", "b": _b(a)}, call, {"rm": "main"}, call, {"w": "main", "b": _b(b)}, call],
        "sub_added": [{"w": "main", "b": _b(a)}, call, {"w": "agent-1.jsonl", "b": _b(b)}, call, {"a": "agent-1.jsonl", "b": _b(c)}, call],
        "sub_removed": [{"w": "main", "b": _b(a)}, {"w": "agent-1.jsonl", "b": _b(b)}, call, {"rm": "agent-1.jsonl"}, call],
        "sub_truncated": [{"w": "main", "b": _b(a)}, {"w": "agent-1.jsonl", "b": _b(b + c)}, call, {"t": "agent-1.jsonl", "n": len(b)}, call],
        "sub_partial_then_complete": [{"w": "main", "b": _b(a)}, {"w": "agent-1.jsonl", "b": _b(b[:30])}, call, {"a": "agent-1.jsonl", "b": _b(b[30:])}, call],
        "bad_line_then_good": [{"w": "main", "b": _b(raw("garbage \"usage\"") + a)}, call, {"a": "main", "b": _b(raw("more garbage \"usage\"") + b)}, call],
        "family_change_same_turn": [{"w": "main", "b": _b(urow("a", model="claude-sonnet-5-5", out=1))}, call,
                                    {"a": "main", "b": _b(urow("a", model="claude-opus-5-5", out=0))}, call],
        "main_missing_then_appears": [call, {"w": "main", "b": _b(a)}, call],
    }
    return {name: {"steps": steps, "results": _run_steps(steps)} for name, steps in sc.items()}


def usage_bounds():
    """Küçük satır sınırı (Python `_MAX_LINE_BYTES`/`_SKIP_CHUNK` yaması; Rust `set_test_max_line`): aşan satır atlanır + sayılır."""
    call = {"call": True}
    short, big = urow("s1", out=1), urow("big", out=2)
    pad = lambda n: b'{"type":"assistant","message":{"id":"p","usage":{"output_tokens":1}},"pad":"' + b"x" * n + b'"}\n'  # noqa: E731
    lim = len(big) + 20
    sc = {
        "long_line_between": [{"w": "main", "b": _b(short + pad(400) + urow("s2", out=3))}, call],
        "long_line_last_partial": [{"w": "main", "b": _b(short + pad(400)[:-1])}, call, {"a": "main", "b": _b(b"\n" + urow("s2", out=3))}, call],
        "long_line_last_open_long": [{"w": "main", "b": _b(short + pad(300)[:150])}, call, {"a": "main", "b": _b(pad(300)[150:] + urow("s2"))}, call],
        "exact_limit": [{"w": "main", "b": _b(pad(lim - len(pad(0)) - 1 + 0)) + _b(b"") if False else _b(urow("e", out=1)[: lim - 1] + b"\n")}, call],
        "just_over": [{"w": "main", "b": _b(urow("o1", out=1) + b" " * lim + b"\n" + urow("o2", out=2))}, call],
        "sub_long": [{"w": "main", "b": _b(short)}, {"w": "agent-1.jsonl", "b": _b(pad(400) + urow("t", out=5))}, call],
        "many_long": [{"w": "main", "b": _b(pad(500) * 5 + short)}, call],
    }
    out = {}
    for name, steps in sc.items():
        out[name] = {"limit": lim, "chunk": 16, "steps": steps, "results": _run_steps(steps, patch=(lim, 16))}
    return out


class _Fake:
    """`psutil.Process` benzeri; `name()` GERÇEK psutil kuralıyla (15 karakter tamamlama), `parent()` psutil kuralıyla."""

    def __init__(self, table, spec):
        self.table, self.spec, self.pid, self._name = table, spec, spec["pid"], None
        self._proc = types.SimpleNamespace(name=lambda: spec["comm"])
        uid = os.getuid() if spec["own"] else os.getuid() + 1
        self.info = {"pid": self.pid, "uids": types.SimpleNamespace(real=uid)}

    def uids(self):
        return self.info["uids"]

    def _content(self):
        assert self.spec["own"], "başka kullanıcının içeriği okundu"

    def cmdline(self):
        self._content()
        return list(self.spec["cmd"])

    def cwd(self):
        self._content()
        return self.spec["cwd"]

    def name(self):
        return psutil.Process.name(self)

    def create_time(self):
        return self.spec["start"] / 100 + BTIME

    def cpu_times(self):
        return types.SimpleNamespace(user=self.spec["utime"] / 100, system=self.spec["stime"] / 100)

    def parent(self):
        q = self.table.get(self.spec["ppid"])
        return _Fake(self.table, q) if q and q["start"] <= self.spec["start"] else None


def _p(pid, comm, ppid=1, own=True, cmd=None, start=100, utime=0, stime=0, cwd="/tmp/x"):
    return {"pid": pid, "comm": comm, "ppid": ppid, "own": own, "cmd": [comm] if cmd is None else cmd, "start": start,
            "utime": utime, "stime": stime, "cwd": cwd}


def leftover_cases():
    """`orphan_watch.scan_procs`: [girdi, Python çıktısı]."""
    init = _p(1, "systemd", ppid=0, own=False, start=1)
    old = 100 * 100                     # açılıştan 100 sn sonra başlamış
    now = BTIME + 100 + 7200
    def case(name, procs, known=(), panes=(), me=999_999, now=now, deviation=False):
        return {"name": name, "procs": [init, *procs], "known": list(known), "panes": list(panes), "me": me, "now": now,
                "deviation": deviation}

    sh = lambda pid, ppid=1, cmd=("bash",), **k: _p(pid, "bash", ppid=ppid, cmd=list(cmd), **k)  # noqa: E731
    cli = lambda pid, name="claude", **k: _p(pid, name, start=old, **k)  # noqa: E731
    cases = [
        case("names_and_age", [cli(10), _p(11, "claude", start=(100 + 7200 - 60) * 100), cli(12, "codex"),
                               cli(13, "bash"), cli(14, "copilot"), cli(15, "agy"), cli(16, "ucli"), cli(17, "Claude"),
                               cli(18, "node", cmd=["/usr/bin/claude"])], known=[12]),
        case("age_boundary", [cli(10)], now=BTIME + 100 + 3600),
        case("age_just_over", [cli(10)], now=BTIME + 100 + 3600.75),
        case("long_comm", [cli(10, "claude-code-exte", cmd=["/x/claude-code-extension"])]),
        case("skipped_cmdlines", [cli(10, cmd=["claude", "--chrome-native-host"]), cli(11, cmd=["claude", "--chrome"]),
                                  cli(12, cmd=["x/native-host"]), cli(13, "codex", cmd=["codex", "app-server"]),
                                  cli(14, cmd=["claude", "-p", "a app-server b"]), cli(15, cmd=["claude", "app-serverx"]),
                                  cli(16, cmd=[])]),
        case("app_server_descendants", [sh(9, cmd=["codex", "app-server"]), sh(8, ppid=9), cli(10, ppid=8),
                                        cli(11, ppid=9), sh(7), cli(12, ppid=7)]),
        case("pane_and_known_ancestors", [sh(100), sh(101, ppid=100), cli(20, ppid=101)], panes=[100]),
        case("known_ancestor", [sh(100), cli(21, ppid=100)], known=[100]),
        case("unrelated_ancestor", [sh(100), cli(22, ppid=100)], panes=[5], known=[6]),
        case("self_pane_not_ancestor", [cli(23)], panes=[23], me=23),
        case("under_panel", [sh(50), cli(24, ppid=50)], me=50),
        case("reused_parent_pid", [sh(100, start=old + 1), cli(25, ppid=100)], panes=[100]),
        case("same_start_parent", [sh(100, start=old), cli(26, ppid=100)], panes=[100]),
        case("vanished_parent", [cli(27, ppid=4242)], panes=[4242]),
        case("foreign_process_and_parent", [cli(30, own=False), _p(31, "sshd", own=False), cli(32, ppid=31)]),
        case("foreign_app_server_not_read", [_p(31, "codex", own=False, cmd=["codex", "app-server"]), cli(32, ppid=31)]),
        # Python yabancı atanın üstüne yürür, Rust orada durur (sapma 15)
        case("pane_above_foreign", [sh(100), _p(101, "su", ppid=100, own=False), cli(33, ppid=101)], panes=[100],
             deviation=True),
    ]
    for steps in (40, 41):              # 40 adımlık zincir sınırı: bilinen ata 40. ve 41. adımda
        chain = [sh(1000 + i, ppid=1000 + i + 1 if i < steps - 1 else 1) for i in range(steps)]
        cases.append(case(f"chain_{steps}", [*chain, cli(40, ppid=1000)], known=[1000 + steps - 1]))
    out = []
    for c in cases:
        table = {s["pid"]: s for s in c["procs"]}
        ow.os = types.SimpleNamespace(getpid=lambda: c["me"], getuid=os.getuid)
        got = ow.scan_procs(c["known"], now=c["now"], procs=[_Fake(table, s) for s in c["procs"]], pane_pids=set(c["panes"]))
        ow.os = os
        out.append([c, got])
    return out


def hog_cases():
    """`orphan_watch.scan_cpu_hogs`: [girdi, [uyarılar, yeni tablo]]."""
    created = lambda start: start / 100 + BTIME  # noqa: E731
    t0 = BTIME + 10_000.0

    def case(name, procs, prev, now, threshold=ow.HOG_PCT, me=999_999):
        return {"name": name, "procs": procs, "prev": prev, "now": now, "threshold": threshold, "me": me}

    def run_one(pid, ticks, prev_cpu=0.0, **k):
        return _p(pid, k.pop("comm", "bench"), utime=ticks, **k), [prev_cpu, t0, created(k.get("start", 100))]

    def many(name, rows, now=t0 + 600, **k):
        return case(name, [p for p, _ in rows], {str(p["pid"]): s for p, s in rows}, now, **k)

    cases = [
        case("first_sample", [_p(10, "moss", utime=10_000), _p(11, "idle", utime=100), _p(12, "idle2", utime=60, stime=41),
                              _p(13, "x", own=False, utime=10_000)], {}, t0),
        # 600 sn pencerede 1 tık = 1/600 yüzde: .5 yuvarlamaları ve eşik
        many("rounding_and_order", [run_one(10, 180_300), run_one(11, 180_900), run_one(12, 180_300),
                                    run_one(13, 300_000), run_one(14, 180_000), run_one(15, 180_001)]),
        many("threshold", [run_one(10, 6_000)], threshold=9.5),
        many("min_span_exact", [run_one(10, 180_000)], now=t0 + 300),
        many("short_window", [run_one(10, 48_000), run_one(11, 50, prev_cpu=0.5), run_one(12, 50_000, prev_cpu=7.0)],
             now=t0 + 299.5),
        case("pid_reuse", [_p(10, "b", start=150_000, utime=900_000)], {"10": [100.0, t0, created(90_000)]}, t0 + 1000),
        case("created_tolerance", [_p(10, "b", utime=900_000)], {"10": [0.0, t0, created(100) + 0.99]}, t0 + 600),
        case("gone_and_self", [_p(10, "me", utime=900_000)], {"10": [0.0, t0, created(100)], "77": [5.0, t0, 1.0]},
             t0 + 600, me=10),
        many("long_cmd_and_name", [run_one(10, 900_000, comm="very-long-proce",
                                           cmd=["/opt/very-long-process-name", "ş" * 200])]),
    ]
    out = []
    for c in cases:
        table = {s["pid"]: s for s in c["procs"]}
        ow.os = types.SimpleNamespace(getpid=lambda: c["me"], getuid=os.getuid)
        hogs, tab = ow.scan_cpu_hogs(c["prev"], now=c["now"], procs=[_Fake(table, s) for s in c["procs"]],
                                     threshold=c["threshold"])
        ow.os = os
        out.append([c, [hogs, tab]])
    return out


def socket_cases():
    """`orphan_watch.scan_sockets`: [girdi, Python çıktısı]. Yalnız geçici dizinde; `run` ve `pid_alive` sahte."""
    now = 1_000_000.0

    def f(name, server="alive", age=7200.0, kind="sock", kill_rc=0):
        return {"name": name, "server": server, "age": age, "kind": kind, "kill_rc": kill_rc}

    def case(name, files, alive=()):
        return {"name": name, "files": files, "alive": list(alive)}

    cases = [
        case("dead_deleted_any_age", [f("cops_e2e_x", "dead", 0), f("cops-usage-a-1", "dead"), f("ctxprobe", "dead")], [1]),
        case("unknown_untouched", [f("cops-usage-copilot-424242", "unknown"), f("cxtest", "unknown", 0)]),
        case("live_old_owner_dead", [f("cops_e2e_y123"), f("cops-usage-copilot-424242"), f("copusage"),
                                     f("cops-cpusage-probe"), f("ctxprobe7")]),
        case("young_or_owner_alive", [f("cops_e2e_a1", age=60), f("cops_e2e_b2")], [2]),
        case("age_boundary", [f("cops-usage-a-9", age=3600.0), f("cops-usage-b-9", age=3600.75)]),
        case("owner_zero_and_no_digits", [f("cops-usage-0"), f("cops-usage-00"), f("cops-usage-"), f("cxtest12x")], [12]),
        case("main_and_foreign", [f("cops", age=99999), f("default", age=99999), f("cops-usagex"), f("xctxprobe"),
                                  f("cops_e2e", "dead")]),
        case("kinds", [f("cops_e2e_file", "dead", kind="file"), f("cops_e2e_dir", "dead", kind="dir"),
                       f("cops_e2e_dangling", "dead", kind="dangling"), f("cops-usage-f-8", kind="file")]),
        case("sorted_by_code_point", [f(n, "dead") for n in ("cxtest_b", "cxtest_B", "cxtest_10", "cxtest_9", "copusage")]),
    ]
    out = []
    for i, c in enumerate(cases):
        d = os.path.join(TMP, f"s{i}")
        os.mkdir(d)
        spec = {x["name"]: x for x in c["files"]}
        socks = []
        for x in c["files"]:
            path = os.path.join(d, x["name"])
            if x["kind"] == "dir":
                os.mkdir(path)
                continue
            if x["kind"] == "dangling":
                os.symlink(os.path.join(d, "gone"), path)
                continue
            if x["kind"] == "sock":
                s = socket.socket(socket.AF_UNIX)
                s.bind(path)
                socks.append(s)
            else:
                open(path, "w").close()
            os.utime(path, (now - x["age"], now - x["age"]))

        def run(argv, **_k):
            assert argv[:2] == ["tmux", "-L"], argv
            x = spec[argv[2]]
            if argv[3] == "kill-server":
                return types.SimpleNamespace(returncode=x["kill_rc"], stdout="", stderr="")
            if x["server"] == "unknown":
                raise subprocess.TimeoutExpired("tmux", 10)
            dead = x["server"] == "dead"
            return types.SimpleNamespace(returncode=int(dead), stdout="", stderr=f"no server running on {d}\n" if dead else "")

        # unlink yalnız geçici dizine ulaşabilir (pyenv audit hook'u dışını engeller)
        assert d.startswith(TMP + os.sep)
        got = ow.scan_sockets(now=now, sock_dir=d, run=run, pid_alive=lambda p, c=c: p in c["alive"])
        for s in socks:
            s.close()
        out.append([c, got])
    return out


def server_probe_cases():
    """`orphan_watch._server_alive`: [ad, çıkış kodu (null: istisna), stderr, sonuç]."""
    rows = [("alive", 0, ""), ("alive_with_noise", 0, "no server running on /x\n"), ("dead", 1, "no server running on /x\n"),
            ("signal", -9, ""), ("empty", 1, ""), ("lost", 1, "lost server\n"),
            ("perm", 1, "error connecting to /x (Permission denied)\n"), ("leading_space", 1, " no server running on /x"),
            ("second_line", 1, "x\nno server running on /x"), ("no_trailing_space", 1, "no server running on"),
            ("timeout", None, ""), ("oserror", None, "oserror")]
    out = []
    for name, rc, err in rows:
        def run(argv, **_k):
            if rc is None:
                raise OSError("x") if err else subprocess.TimeoutExpired("tmux", 10)
            return types.SimpleNamespace(returncode=rc, stdout="", stderr=err)
        out.append([name, rc, err, ow._server_alive("cxtest", run)])
    return out


def main():
    usage_main = usage_cases()
    data = {
        "sockets": socket_cases(),
        "server_probe": server_probe_cases(),
        "leftovers": leftover_cases(),
        "cpu_hogs": hog_cases(),
        "python": sys.version.split()[0],
        "rfh": rfh_cases(),
        "names": name_cases(),
        "committed_after": committed_after_cases(),
        "providers": provider_cases(),
        "transcripts": transcript_cases(),
        "usage": usage_main[0],
        "usage_main": usage_main[1],
        "usage_incr": usage_incremental(),
        "usage_bounds": usage_bounds(),
    }
    (OUT / "python.json").write_text(json.dumps(data, ensure_ascii=False) + "\n", encoding="utf-8")
    assert not pyenv.blocked(), pyenv.blocked()
    pyenv.rmtree(TMP)
    print(f"yazıldı: {OUT} (Python {data['python']})")


if __name__ == "__main__":
    main()
