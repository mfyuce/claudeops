"""watch.register (argparse), history_warn_at, run_once ve run, GERÇEK Python. stdin: {"kind": ...}."""
import argparse, contextlib, io, json, os, sys
sys.dont_write_bytecode = True
spec = json.load(sys.stdin)
kind = spec["kind"]
if kind != "argparse":
    os.environ["CLAUDEOPS_DIR"] = spec["dir"]
from claudeops.commands import watch as w
if kind == "argparse":
    out = []
    for case in spec["cases"]:
        p = argparse.ArgumentParser(prog="cops")
        w.register(p.add_subparsers(dest="cmd"))
        err = io.StringIO()
        try:
            with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
                ns = p.parse_args(["watch", *case])
            out.append({"ok": True, "target": ns.target, "port": ns.port, "transport": ns.transport, "once": ns.once,
                        "plain": ns.plain, "no_resize": ns.no_resize, "no_follow_size": ns.no_follow_size,
                        "read_only": ns.read_only})
        except SystemExit:
            out.append({"ok": False})
    print(json.dumps(out, ensure_ascii=True))
elif kind == "warn":
    print(json.dumps(w.history_warn_at()))
elif kind == "once":
    o, e = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(o), contextlib.redirect_stderr(e):
        rc = w.run_once(spec["host"], spec["name"], spec["port"], spec["plain"])
    print(json.dumps({"rc": rc, "out": o.getvalue(), "err": e.getvalue()}, ensure_ascii=True))
