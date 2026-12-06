#!/usr/bin/env python3
"""B3b-1: Rust gölge yoklayıcısı (`/api/front/poller-shadow?full=1`) ile Python `/api/status` uzak host satırlarını karşılaştırır.
Salt okuma; token dosyadan okunur (argv'ye girmez). Kullanım: poller-shadow-compare.py [panel_url] (varsayılan 127.0.0.1:8765).
`mirror_open` (Python birleştirme anı alanı), `cache`, `cpu`, `age` türü canlı alanlar ve disk/last_end sayaçları dışlanır."""
import json, os, sys, urllib.request

base = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8765").rstrip("/")
tok = open(os.path.expanduser("~/.claude/claudeops/web.token")).read().strip()


def get(path):
    req = urllib.request.Request(f"{base}{path}", headers={"Authorization": f"Bearer {tok}"})
    return json.load(urllib.request.urlopen(req, timeout=20))


NOISE = {"age", "cpu", "cpu_pct", "idle", "idle_secs", "cache", "mirror_open", "last_ts", "mtime", "ctx_age"}


def strip(x):
    if isinstance(x, dict):
        return {k: strip(v) for k, v in x.items() if k not in NOISE}
    if isinstance(x, list):
        return [strip(i) for i in x]
    return x


rust, py = get("/api/front/poller-shadow?full=1"), get("/api/status")
print("poller:", rust["poller"])
bad = 0
for h in rust["hosts"]:
    n = h["name"]
    print(f"{n}: ok={h['ok']} tier={h['tier']} fail_streak={h['fail_streak']} counts={h['counts']}")
    for key in ("sessions", "closed", "retired"):
        key_of = lambda r: (r.get("name"), r.get("cwd"))
        a = {key_of(r): strip(r) for r in py[key] if r.get("host") == n}
        b = {key_of(r): strip(r) for r in h[key]}
        diff = [k for k in a if k in b and a[k] != b[k]]
        only = [k for k in set(a) ^ set(b)]
        if diff or only:
            bad += 1
        print(f"  {key}: python={len(a)} rust={len(b)} different={len(diff)} only_one_side={len(only)}")
sys.exit(1 if bad else 0)
