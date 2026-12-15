#!/usr/bin/python3
# D4 kuru koşu sahte CLI'si (claude/codex/copilot/agy/ucli/bwrap adıyla kopyalanır). GERÇEK model/ağ çağrısı YOK.
# Davranış: bu dosyanın yanındaki `scn.json` (`<ikili adı>` ya da `default` anahtarı). Çağrı günlüğü: yanındaki `calls.jsonl`
# (argv + ortam ADLARI; anahtar DEĞERİ asla, yalnız uzunluk). `started` dosyası: çıktı basıldı, uyku başlıyor (iptal eşgüdümü).
import json, os, signal, sys, time

me = os.path.basename(sys.argv[0])
here = os.path.dirname(os.path.abspath(sys.argv[0]))
scn = json.load(open(os.path.join(here, "scn.json")))
beh = scn.get(me) or scn.get("default") or {}
WATCH = ("DISABLE_AUTOUPDATER", "HOME", "TMPDIR", "CLAUDE_CONFIG_DIR", "RUSTUP_HOME")
env = os.environ
entry = {
    "bin": me,
    "argv": sys.argv[1:],
    "env": sorted(env),
    "vals": {k: env[k] for k in WATCH if k in env},
    "keylen": {k: len(v) for k, v in sorted(env.items()) if "KEY" in k},
    "cwd": os.getcwd(),
    "pid": os.getpid(),
}
with open(os.path.join(here, "calls.jsonl"), "a", encoding="utf-8") as f:
    f.write(json.dumps(entry, ensure_ascii=False) + "\n")

if me == "bwrap":
    rest = sys.argv[1:]
    i = rest.index("--")
    os.execv(rest[i + 1], rest[i + 1:])

# agy: etiket günlüğü (HOME altında)
if beh.get("agy_label"):
    ld = os.path.join(env.get("HOME", ""), ".gemini", "antigravity-cli", "log")
    os.makedirs(ld, exist_ok=True)
    with open(os.path.join(ld, "cli-1.log"), "w", encoding="utf-8") as f:
        f.write('Propagating selected model override model=x label="%s"\n' % beh["agy_label"])

# ucli: taslak / partial / bulgu dosyaları (`--partial-file <stem>.partial.json`)
argv = sys.argv[1:]
if "--partial-file" in argv:
    pf = argv[argv.index("--partial-file") + 1]
    stem = pf[: -len(".partial.json")]
    if beh.get("draft") is not None:
        open(stem + ".model.md", "w", encoding="utf-8", newline="").write(beh["draft"])
    if beh.get("partial") is not None:
        open(pf, "w", encoding="utf-8", newline="").write(beh["partial"])
    for n, t in beh.get("findings", []):
        open("%s.f%02d.md" % (stem, n), "w", encoding="utf-8", newline="").write(t)

if beh.get("pre_stdout"):
    sys.stdout.write(beh["pre_stdout"])
    sys.stdout.flush()
if beh.get("pre_stderr"):
    sys.stderr.write(beh["pre_stderr"])
    sys.stderr.flush()
if beh.get("ignore_term"):
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
open(os.path.join(here, "started"), "w").close()
if beh.get("sleep"):
    time.sleep(beh["sleep"])
if beh.get("stdout"):
    sys.stdout.write(beh["stdout"])
    sys.stdout.flush()
if beh.get("stderr"):
    sys.stderr.write(beh["stderr"])
    sys.stderr.flush()
sys.exit(beh.get("rc", 0))
