#!/usr/bin/env python3
"""C8d dilim 4b: `fixtures/ntfy_golden.json` = Python `web_steward._notify` (-> `notify_phone`) için kimlik/topic/başlık çözümü ve
gönderilen istek (URL, Title, Click, gövde). Ağ YOK: `urlopen` yakalanır, iş parçacığı eşzamanlı koşar.
Kullanım: `ORACLE_PY=<main py/> python3 -I parity/ntfy_golden.py` (main `4f4d0ca4`: `/q/` içeren Click başlığı ntfy'ye GİTMEZ; oracle = main).
`ORACLE_PY` yoksa bu çalışma ağacının py/si."""
import json, os, site, sys, types
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
if os.environ.get("ORACLE_PY"):
    env.PY = os.path.abspath(os.environ["ORACLE_PY"])
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/ntfy_golden.json")
CASES = [
    ("default no file", "default", "", None, "merhaba", ""),
    ("default file", "default", "", "ortak-topic\n", "merhaba", ""),
    ("default file click", "default", "", " ortak \n", "soru ç?", "https://x.example/q/1?k=abc"),
    ("default ignores cfg topic title", "default", "kendi", "ortak", "t", ""),
    ("iso own topic", "iso", " ozel ", "ortak", "ü\nsatır2", ""),
    ("iso falls back to file", "iso", "", "ortak", "t", "https://x/y"),
    ("iso no topic at all", "iso", "", None, "t", ""),
    ("empty file", "default", "", "  \n", "t", ""),
]


def main():
    out = []
    for name, sid, cfg_topic, fil, text, click in CASES:
        if os.path.exists(ws.NTFY_TOPIC_FILE):
            os.remove(ws.NTFY_TOPIC_FILE)
        if fil is not None:
            os.makedirs(os.path.dirname(ws.NTFY_TOPIC_FILE), exist_ok=True)
            open(ws.NTFY_TOPIC_FILE, "w", encoding="utf-8").write(fil)
        posted = []

        def urlopen(req, timeout=0):
            posted.append({"url": req.full_url, "title": req.get_header("Title"), "click": req.get_header("Click"),
                           "body": req.data.decode("utf-8")})
            return types.SimpleNamespace(read=lambda: b"")

        class Sync:
            def __init__(self, target=None, daemon=None, name=None):
                self.t = target

            def start(self):
                self.t()

        cfg = types.SimpleNamespace(sid=sid, ntfy_topic=cfg_topic)
        with mock.patch.object(ws.urllib.request, "urlopen", urlopen), mock.patch.object(ws.threading, "Thread", Sync):
            ret = ws._notify(cfg, text, click)
        out.append({"name": name, "sid": sid, "cfg_topic": cfg_topic, "file": fil, "text": text, "click": click,
                    "ret": ret, "posted": posted[0] if posted else None})
    json.dump(out, open(OUT, "w"), ensure_ascii=False, indent=1)
    print("ok", len(out))


main()
