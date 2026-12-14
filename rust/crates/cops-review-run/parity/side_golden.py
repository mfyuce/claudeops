#!/usr/bin/env python3
"""D6 kehaneti (docs/rs-c9.md): tick yan işleri (yazanlar). GERÇEK `web_review.process_verdicts/auto_approve/before_tbd/auto_export/
manual_export_needed/export_sensitive/store_reports/store_commit` ve `review_store.py` işlevleri; okuyucu/bildirici/sahiplik/yerel
`export_findings` YAMALI (çağrı günlüğüne), `sw.log_event` yakalanır. Git: GERÇEK geçici depolar + BARE yerel uzaklar (file://), `gh`/`glab`
SAHTE ikili (PATH yalnız geçici `bin/`); ağ yok (`GIT_ALLOW_PROTOCOL=file`), gerçek uzağa push YOK, proje deposuna git yazımı YOK.
Python DEĞİŞMEZ. Çıktı `fixtures/side.json`.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/side_golden.py [--check]`."""
import hashlib, json, os, shutil, site, stat, subprocess, sys, time
from types import SimpleNamespace
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
D = TMP
BIN = os.path.join(D, "bin")
KEEP = {"CLAUDEOPS_DIR", "HOME", "CLAUDEOPS_EXTENSIONS", "CLAUDEOPS_DIAG_LOG", "TMUX_TMPDIR", "TZ"}
GIT_ENV = {
    "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0", "GIT_ALLOW_PROTOCOL": "file",
    "GIT_AUTHOR_NAME": "Parite", "GIT_AUTHOR_EMAIL": "parite@example.invalid", "GIT_COMMITTER_NAME": "Parite",
    "GIT_COMMITTER_EMAIL": "parite@example.invalid", "GIT_AUTHOR_DATE": "2026-12-14T12:00:00 +0000",
    "GIT_COMMITTER_DATE": "2026-12-14T12:00:00 +0000", "GIT_CEILING_DIRECTORIES": os.path.dirname(D),
}
for k in list(os.environ):
    if k not in KEEP:
        del os.environ[k]
os.environ.update(PATH=BIN, LANG="C.UTF-8", **GIT_ENV)
REAL_GIT = shutil.which("git", path="/usr/bin:/bin:/usr/local/bin")
assert REAL_GIT, "git yok"
import socket  # noqa: E402


class _NoNet(socket.socket):
    """Ağ ENGELLİ: bu süreçten soket bağlantısı kurulamaz (alt süreçler `GIT_ALLOW_PROTOCOL=file` ile kısıtlı)."""
    def connect(self, *a, **k):
        raise OSError("ağ engelli (parite)")

    connect_ex = connect


socket.socket = _NoNet
from claudeops import review as rv  # noqa: E402
from claudeops import review_store as rs  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import steward_advance as sa  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402
from claudeops.commands import web_steward as wst  # noqa: E402

NOW = 1797000000.5
DAY = 86400.0
# Sahte sırlar fixture'a GİRMEZ: senaryolarda yer tutucu (`@SK@` ...), çalışma anında `sub()` açar, çıktılar `norm()` ile geri daraltır.
TOKENS = {"@SK@": "sk-ant-api03-" + "Zq7Wv9Rt3Yp5Lm8Kd2" + "Nb4Xc6", "@PW@": "Hunter2" * 3 + "xx", "@PWL@": "hunter2" * 3, "@TK@": "Zq7Wv9Rt3Yp5" + "Lm8Kd2"}
SECRET = "@SK@"
TS1, TS2, TS3 = "20261201120000", "20261202130000", "20261203140000"
REP = "## R-1 | P2 | a.py:3 | Bir\nGövde\n\n## R-2 | P3 | b.py | İki\nGövde\n"
FREP = "## R-1 | P1 | a.py:3 | Bir\ngövde\n## R-2 | P1 | a.py:9 | Bir bis\ngövde\n## R-3 | P3 | b.py | Üç\n"
V = []                  # vektörler
NCHECK = [0]            # doğrulanan tek tek sonuç sayısı


# ───────────────────────── yardımcılar ─────────────────────────────────────────────────────────────────────────

import re  # noqa: E402
RX_ROOT = re.compile(r"[A-Za-z0-9_/.\-]*cops-parity-[A-Za-z0-9_]{8}")     # `out[-200:]` ile ortadan kesilmiş kök yolları da (Rust testi aynı uzunlukta kök kurar)


def sub(x):
    if isinstance(x, str):
        x = x.replace("@ROOT@", D)
        for k, v in TOKENS.items():
            x = x.replace(k, v)
        return x
    if isinstance(x, list):
        return [sub(i) for i in x]
    if isinstance(x, dict):
        return {sub(k): sub(v) for k, v in x.items()}
    return x


def norm(x):
    if isinstance(x, str):
        x = RX_ROOT.sub("@ROOT@", x.replace(D, "@ROOT@"))
        for k, v in TOKENS.items():
            x = x.replace(v, k)
        return x
    if isinstance(x, list):
        return [norm(i) for i in x]
    if isinstance(x, dict):
        return {k: (sorted(norm(v)) if k in ("would", "held") and isinstance(v, list) else norm(v)) for k, v in x.items()}
    return x


def wipe():
    for sub_ in os.listdir(D):
        p = os.path.join(D, sub_)
        if sub_ in ("tmux",):
            continue
        shutil.rmtree(p) if os.path.isdir(p) and not os.path.islink(p) else os.remove(p)
    os.makedirs(os.path.join(D, "home"))
    os.makedirs(BIN)


def wfile(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(text.encode("utf-8") if isinstance(text, str) else text)
        f.flush()
        os.fsync(f.fileno())
    if mode is not None:
        os.chmod(path, mode)


def exe(path, body):
    wfile(path, body, 0o755)


def _tpl():
    t = {"git": '#!/bin/sh\nprintf "git" >> "@BIN@/calls.log"\nfor a in "$@"; do printf "\\037%s" "$a" >> "@BIN@/calls.log"; done\n'
                'echo >> "@BIN@/calls.log"\nexec @GIT@ "$@"\n'}
    for tool in ("gh", "glab"):
        slug = '"$3"' if tool == "gh" else '"${2#projects/}"'
        t[tool] = (f'#!/bin/sh\nprintf "{tool}" >> "@BIN@/calls.log"\nfor a in "$@"; do printf "\\037%s" "$a" >> "@BIN@/calls.log"; done\n'
                   f'echo >> "@BIN@/calls.log"\ns={slug}\nf="@BIN@/vis/{tool}_$(printf %s "$s" | /usr/bin/sed "s#%2F#_#g; s#/#_#g")"\n'
                   f'[ -f "$f.out" ] && /bin/cat "$f.out"\n[ -f "$f.err" ] && /bin/cat "$f.err" >&2\n'
                   f'if [ -f "$f.rc" ]; then exit "$(/bin/cat "$f.rc")"; fi\nif [ -f "$f.out" ]; then exit 0; fi\necho "no such repo" >&2\nexit 1\n')
    return t


BIN_SCRIPTS = _tpl()


def install_bin(vis):
    for tool, body in BIN_SCRIPTS.items():
        exe(os.path.join(BIN, tool), body.replace("@BIN@", BIN).replace("@GIT@", REAL_GIT))
    for key, v in (vis or {}).items():
        tool, slug = key.split(":", 1)
        base = os.path.join(BIN, "vis", f"{tool}_{slug.replace('/', '_')}")
        if "out" in v:
            wfile(base + ".out", v["out"])
        if "err" in v:
            wfile(base + ".err", v["err"])
        if "rc" in v:
            wfile(base + ".rc", str(v["rc"]))


def sh(argv):
    r = subprocess.run(sub(argv), capture_output=True, text=True, env=dict(os.environ), cwd=D)
    return [r.returncode, norm((r.stdout + r.stderr).strip())]


def calls_log():
    try:
        lines = open(os.path.join(BIN, "calls.log"), encoding="utf-8").read().splitlines()
    except OSError:
        return []
    out = []
    for ln in lines:
        parts = ln.split("\x1f")
        argv = parts[:1] + parts[1:]
        if parts[0] == "git":
            # pathspec kuyruğu (add/commit/reset: `--` sonrası) sırası os.walk'a bağlı: sıralanır
            if "--" in parts:
                i = len(parts) - 1 - parts[::-1].index("--")
                if parts[i - 1] in ("-f", "-q", "--only", "--") or any(p in parts for p in ("add", "commit", "reset")):
                    argv = parts[:i + 1] + sorted(parts[i + 1:])
        out.append(norm(" ".join(argv)))
    return sorted(out)


def tree_snapshot():
    out = {}
    for base in ("state/steward", "store", "tbd", "proj"):
        root = os.path.join(D, base)
        for dp, dns, fns in os.walk(root):
            dns[:] = sorted(d for d in dns if d != ".git")
            for n in sorted(fns):
                if n in (".lock", "log.jsonl") or n.endswith((".corrupt",)):
                    continue
                p = os.path.join(dp, n)
                rel = os.path.relpath(p, D)
                if os.path.islink(p):
                    out[rel] = "-> " + norm(os.readlink(p))
                else:
                    out[rel] = open(p, "rb").read().decode("utf-8", "replace")
    return out


def F(proj, state, sev="P2", title="Başlık", **kw):
    d = dict(project=proj, ref="R-1", severity=sev, where="a.py:3", title=title, body="gövde", state=state,
             review_file=f"@ROOT@/state/steward/reviews/{proj}/claude/m/{TS1}/{TS1}.md")
    d.update(kw)
    return d


def jsonable(x):
    return json.loads(json.dumps(x, ensure_ascii=False, default=lambda o: list(o) if isinstance(o, (set, tuple)) else str(o)))


# ───────────────────────── 1. doğrudan işlevler (review_store + gizli değer yardımcıları) ─────────────────────────

def direct(name, calls):
    """calls: [[fn, *args], ...]; her çağrının sonucu `py` listesine."""
    res = []
    for c in calls:
        fn, args = c[0], sub(c[1:])
        if fn == "parse_remote":
            r = list(rs.parse_remote(args[0]))
        elif fn == "scan_text":
            r = rs.scan_text(args[0], args[1], lambda t: rv.redact_secrets(t))
        elif fn == "is_fable_path":
            r = rs.is_fable_path(args[0])
        elif fn == "severity_counts":
            r = rs.severity_counts(args[0])
        elif fn == "is_sensitive":
            r = bool(sa.is_sensitive(args[0]))
        elif fn == "body_sensitive":
            r = bool(sa.body_sensitive(args[0]))
        elif fn == "export_sensitive":
            r = bool(wr.export_sensitive(args[0]))
        elif fn == "redacted_row":
            r = wr._redacted_row(args[0], args[1])
        else:
            raise SystemExit("bilinmeyen doğrudan işlev " + fn)
        res.append(jsonable(r))
        NCHECK[0] += 1
    V.append({"name": name, "kind": "direct", "in": {"calls": calls}, "py": {"res": res}})


URLS = [
    "https://github.com/acme/priv.git", "https://github.com/acme/priv", "https://github.com/acme/priv/", "git@github.com:acme/priv.git",
    "ssh://git@github.com/acme/priv.git", "ssh://git@github.com:22/acme/priv.git", "ssh://git@ssh.github.com:443/acme/priv.git",
    "https://user:tok@github.com/acme/priv.git", "https://oauth2@gitlab.com/g/sub/p.git", "git@altssh.gitlab.com:g/p.git",
    "https://gitlab.com/g/p", "  https://github.com/acme/x.git \n", "https://bitbucket.org/a/b.git", "/srv/git/x.git", "file:///srv/x.git",
    "", "github.com/acme/y", "git@github.com:acme/a/b/c.git", "https://github.com/acme/with.git.git",
]
direct("parse_remote url biçimleri", [["parse_remote", u] for u in URLS])
direct("scan_text usage sayaç nötrleme", [
    ["scan_text", "reviews/p/x.usage.jsonl", '{"cached_tokens": 1022713, "prompt_tokens": 12, "request_count": 3}\n'],
    ["scan_text", "reviews/p/x.usage.jsonl", '{"cached_tokens": 1022713, "k": "' + SECRET + '"}\n'],
    ["scan_text", "reviews/p/x.usage.jsonl", '{"api_key": "' + SECRET + '", "total_tokens": 5}\n'],
    ["scan_text", "reviews/p/x.md", "düz metin\n"],
    ["scan_text", "reviews/p/x.md", "token: " + SECRET + "\n"],
    ["scan_text", "reviews/p/x.io.jsonl", '{"cached_tokens": 1022713}\n'],
    ["scan_text", "reviews/p/x.usage.jsonl", ""],
])
direct("is_fable_path ve severity_counts", [
    ["is_fable_path", "proj/claude/claude-fable-5/high/20261201120000/20261201120000.md"], ["is_fable_path", "claude-fable-x/a"],
    ["is_fable_path", "proj/claude/claude-sonnet-5-5/a.md"], ["is_fable_path", "proj/anthropic/claude-fable/high/x"], ["is_fable_path", "xclaude-fable/a"],
    ["severity_counts", "## R-1 | P1 | a\n## R-2 | P1 | b\n## R-3 | P3 | c\n"], ["severity_counts", "## R-1 | P5 | a\n## R-2|P0|b\n##  R-10  |  P4 x\n"],
    ["severity_counts", "metin\n## R-1 | P1x | a\n## R-2 | P2_ | b\n## R-3 | P2. | c\n"], ["severity_counts", ""],
    ["severity_counts", "  ## R-1 | P1 | girintili\n## R-4 | P3 | son satır"],
])
SENS = [
    {"title": "Şifre sızıntısı", "where": "a.py"}, {"title": "ŞİFRE", "where": ""}, {"title": "x", "where": "gizli DEĞER var"},
    {"title": "GİZLİ ANAHTAR", "where": ""}, {"title": "normal", "where": "db.py", "body": "password=abc"}, {"title": "DSN kullanımı"},
    {"title": "xdsn", "where": "dsn_x"}, {"title": "(dsn)"}, {"title": "API KEY burada"}, {"title": "apikey"}, {"title": None, "where": None},
    {"title": 5, "where": ["secret"]}, {"title": "ſecret", "where": ""}, {"title": "PARAmetre"}, {"title": "paroLA", "where": ""},
]
direct("is_sensitive başlık+yer", [["is_sensitive", r] for r in SENS])
direct("body_sensitive", [["body_sensitive", r] for r in (
    {"body": "password: x"}, {"body": "normal gövde"}, {"body": None}, {}, {"body": "ŞİFRE=1"}, {"body": "dsn=postgres://u:p@h/db"}, {"body": "kdsn"})])
direct("export_sensitive gerçek değer ve yalnız sözcük", [["export_sensitive", r] for r in (
    {"title": "Parola düz yazılı", "where": "a.py"},
    {"title": "password: @PWL@", "where": "a.py"},
    {"title": "tamam", "where": "a.py", "note": "api_key=" + SECRET},
    {"title": "yalnız sözcük api key geçiyor", "where": "x"},
    {"title": "normal", "where": "x", "note": SECRET},
    {"title": "secret", "where": "", "note": "token " + SECRET},
    {"title": "Şifre", "where": "", "note": "şifre: @TK@"},
)])
direct("redacted_row maskeleme ve auto gövde çıkarma", [
    ["redacted_row", {"id": "f1", "title": "t", "body": "b " + SECRET, "where": "w", "note": "n"}, ""],
    ["redacted_row", {"id": "f1", "title": "t", "body": "password: @PWL@", "where": "w", "note": ""}, "auto"],
    ["redacted_row", {"id": "f1", "title": "Parola " + SECRET, "body": "temiz", "where": "w", "note": None}, "auto"],
    ["redacted_row", {"id": "f2", "title": "t", "body": "secret=@TK@", "where": "w"}, ""],
    ["redacted_row", {"id": "f3", "title": 5, "body": 7, "where": None}, "auto"],
])


# ───────────────────────── 2. betikli `run` ile görünürlük / dest_guard ──────────────────────────────────────────

def vis_vec(name, script, dirs, steps):
    """script: {" ".join(argv): {rc,out,err} | {timeout} | {oserror}}; steps: [{fn,args,now}]."""
    wipe()
    for d in dirs:
        os.makedirs(sub(d), exist_ok=True)
    rs._CACHE.clear()
    calls = []

    def run(argv, capture_output=True, text=True, timeout=None, **kw):
        calls.append([list(argv), timeout])
        s = sub(script).get(" ".join(argv), {"rc": 128, "err": "unscripted"})
        if s.get("timeout"):
            raise subprocess.TimeoutExpired(argv, timeout)
        if s.get("oserror"):
            raise FileNotFoundError(2, "yok")
        return SimpleNamespace(returncode=s.get("rc", 0), stdout=s.get("out", ""), stderr=s.get("err", ""))
    res = []
    for st in steps:
        fn, args, now = st["fn"], sub(st.get("args", [])), st.get("now", NOW)
        before = len(calls)
        with mock.patch.object(rs.time, "time", lambda: now):
            if fn == "remote_visibility":
                r = rs.remote_visibility(args[0], args[1], run=run)
            elif fn == "repo_visibility":
                r = rs.repo_visibility(args[0], run=run, now=now)
            elif fn == "gitdir_visibility":
                r = rs.gitdir_visibility(args[0], run=run)
            elif fn == "dest_guard":
                r = list(rs.dest_guard(args[0], run=run))
            elif fn == "cache_len":
                r = len(rs._CACHE)
            elif fn == "cache_clear":
                rs._CACHE.clear()
                r = None
            else:
                raise SystemExit("bilinmeyen " + fn)
        res.append({"ret": norm(jsonable(r)), "calls": norm(jsonable(calls[before:]))})
        NCHECK[0] += 1
    V.append({"name": name, "kind": "vis", "in": {"script": script, "dirs": dirs, "steps": steps}, "py": {"steps": res}})


G = "github.com"
GH_VIEW = lambda s: f"gh repo view {s} --json isPrivate -q .isPrivate"            # noqa: E731
GL_API = lambda s: "glab api projects/" + s.replace("/", "%2F")                       # noqa: E731
REMV = lambda p: f"git -C {p} remote -v"                                              # noqa: E731
vis_vec("remote_visibility github ve gitlab", {
    GH_VIEW("a/priv"): {"out": "true\n"}, GH_VIEW("a/pub"): {"out": "false"}, GH_VIEW("a/err"): {"rc": 1, "err": "HTTP 404"},
    GH_VIEW("a/odd"): {"out": "belki"}, GL_API("g/sub/priv"): {"out": '{"visibility": "private"}'},
    GL_API("g/pub"): {"out": '{"visibility":"public"}'}, GL_API("g/int"): {"out": '{"visibility": "internal"}'},
    GL_API("g/bad"): {"out": "<html>"}, GL_API("g/rc"): {"rc": 2}, GL_API("g/none"): {"out": "{}"}, GH_VIEW("a/to"): {"timeout": True},
    GH_VIEW("a/os"): {"oserror": True}}, [],
    [{"fn": "remote_visibility", "args": [h, s]} for h, s in (
        (G, "a/priv"), (G, "a/pub"), (G, "a/err"), (G, "a/odd"), ("gitlab.com", "g/sub/priv"), ("gitlab.com", "g/pub"), ("gitlab.com", "g/int"),
        ("gitlab.com", "g/bad"), ("gitlab.com", "g/rc"), ("gitlab.com", "g/none"), (G, "a/to"), (G, "a/os"), ("bitbucket.org", "a/b"), (G, "a/yok"))])
vis_vec("repo_visibility önbellek ve karışım", {
    REMV("@ROOT@/r1"): {"out": "origin\thttps://github.com/a/priv.git (fetch)\norigin\thttps://github.com/a/priv.git (push)"},
    REMV("@ROOT@/r2"): {"out": "origin\thttps://github.com/a/priv.git (fetch)\nfork\thttps://github.com/a/pub.git (push)"},
    REMV("@ROOT@/r3"): {"out": "origin\thttps://example.org/x.git (fetch)\norigin\thttps://github.com/a/priv.git (push)"},
    REMV("@ROOT@/r4"): {"out": ""}, REMV("@ROOT@/r5"): {"out": "origin\t/srv/x.git (fetch)"}, REMV("@ROOT@/r6"): {"rc": 128, "err": "fatal: not a git repository"},
    REMV("@ROOT@/r7"): {"out": "origin\thttps://github.com/a/unk.git (fetch)"},
    GH_VIEW("a/priv"): {"out": "true"}, GH_VIEW("a/pub"): {"out": "false"}, GH_VIEW("a/unk"): {"rc": 1}},
    [], [{"fn": "repo_visibility", "args": ["@ROOT@/r1"], "now": 1000.0}, {"fn": "repo_visibility", "args": ["@ROOT@/r1"], "now": 1000.0 + 3599.0},
         {"fn": "repo_visibility", "args": ["@ROOT@/r1"], "now": 1000.0 + 3600.0}, {"fn": "repo_visibility", "args": ["@ROOT@/r2"], "now": 5000.0},
         {"fn": "repo_visibility", "args": ["@ROOT@/r3"], "now": 5000.0}, {"fn": "repo_visibility", "args": ["@ROOT@/r4"], "now": 5000.0},
         {"fn": "repo_visibility", "args": ["@ROOT@/r5"], "now": 5000.0}, {"fn": "repo_visibility", "args": ["@ROOT@/r6"], "now": 5000.0},
         {"fn": "repo_visibility", "args": ["@ROOT@/r7"], "now": 5000.0}, {"fn": "repo_visibility", "args": ["@ROOT@/r7"], "now": 5001.0},
         {"fn": "cache_len"}, {"fn": "cache_clear"}, {"fn": "cache_len"}])
vis_vec("repo_visibility önbellek 257 yol en eskiyi atar", {
    **{REMV(f"@ROOT@/c{i:03d}"): {"out": "origin\thttps://github.com/a/priv.git (fetch)"} for i in range(260)}, GH_VIEW("a/priv"): {"out": "true"}},
    [], [{"fn": "repo_visibility", "args": [f"@ROOT@/c{i:03d}"], "now": 1000.0 + i} for i in range(258)] + [
        {"fn": "cache_len"}, {"fn": "repo_visibility", "args": ["@ROOT@/c000"], "now": 1500.0}, {"fn": "repo_visibility", "args": ["@ROOT@/c001"], "now": 1500.0},
        {"fn": "cache_len"}, {"fn": "repo_visibility", "args": ["@ROOT@/c259"], "now": 1500.0}, {"fn": "cache_len"}])
GDV = lambda g: f"git --git-dir={g} remote -v"                                          # noqa: E731
vis_vec("gitdir_visibility", {
    GDV("@ROOT@/g1"): {"out": "origin\t@ROOT@/rem.git (fetch)\norigin\t@ROOT@/rem.git (push)"},
    GDV("@ROOT@/g2"): {"out": "origin\thttps://github.com/a/priv.git (fetch)\norigin\t/srv/x (push)"},
    GDV("@ROOT@/g3"): {"out": "origin\thttps://github.com/a/pub.git (fetch)"}, GDV("@ROOT@/g4"): {"out": "origin\thttps://example.org/x (fetch)"},
    GDV("@ROOT@/g5"): {"rc": 128, "err": "fatal"}, GDV("@ROOT@/g6"): {"out": ""}, GDV("@ROOT@/g7"): {"out": "o\tfile:///x.git (fetch)\no\t~/x (push)"},
    GDV("@ROOT@/g8"): {"out": "o\thttps://gitlab.com/g/p.git (fetch)"}, GDV("@ROOT@/g9"): {"timeout": True},
    GH_VIEW("a/priv"): {"out": "true"}, GH_VIEW("a/pub"): {"out": "false"}, GL_API("g/p"): {"out": '{"visibility": "internal"}'}}, [],
    [{"fn": "gitdir_visibility", "args": [f"@ROOT@/g{i}"]} for i in range(1, 10)] + [{"fn": "gitdir_visibility", "args": ["@ROOT@/g1"]}])
DG_TOP = lambda d: f"git -C {d} rev-parse --show-toplevel"                              # noqa: E731
DG_IGN = "git -C @ROOT@/top check-ignore -q @ROOT@/top/reviews/x/x.md"
vis_vec("dest_guard kollar", {
    DG_TOP("@ROOT@/n1"): {"rc": 128, "err": "fatal: not a git repository (or any of the parent directories): .git"},
    DG_TOP("@ROOT@/n2"): {"rc": 128, "err": "fatal: Not a Git Repository"}, DG_TOP("@ROOT@/n3"): {"rc": 128, "err": "fatal: unsafe repository"},
    DG_TOP("@ROOT@/n4"): {"timeout": True}, DG_TOP("@ROOT@/n5"): {"out": ""}, DG_TOP("@ROOT@/top"): {"out": "@ROOT@/top"},
    DG_IGN: {"rc": 0}, DG_TOP("@ROOT@/top2"): {"out": "@ROOT@/top2"}, "git -C @ROOT@/top2 check-ignore -q @ROOT@/top2/reviews/x/x.md": {"rc": 1},
    REMV("@ROOT@/top2"): {"out": "o\thttps://github.com/a/priv.git (fetch)"}, GH_VIEW("a/priv"): {"out": "true"},
    DG_TOP("@ROOT@/top3"): {"out": "@ROOT@/top3"}, "git -C @ROOT@/top3 check-ignore -q @ROOT@/top3/reviews/x/x.md": {"rc": 1},
    REMV("@ROOT@/top3"): {"out": "o\thttps://github.com/a/pub.git (fetch)"}, GH_VIEW("a/pub"): {"out": "false"},
    DG_TOP("@ROOT@/top4"): {"out": "@ROOT@/top4"}, "git -C @ROOT@/top4 check-ignore -q @ROOT@/top4/reviews/x/x.md": {"rc": 128, "err": "boom"},
    DG_TOP("@ROOT@/top5"): {"out": "@ROOT@/top5"}, "git -C @ROOT@/top5 check-ignore -q @ROOT@/top5/reviews/x/x.md": {"rc": 1}, REMV("@ROOT@/top5"): {"out": ""},
    DG_TOP("/"): {"rc": 128, "err": "fatal: not a git repository"}},
    ["@ROOT@/n1", "@ROOT@/n2", "@ROOT@/n3", "@ROOT@/n4", "@ROOT@/n5", "@ROOT@/top", "@ROOT@/top2", "@ROOT@/top3", "@ROOT@/top4", "@ROOT@/top5"],
    [{"fn": "dest_guard", "args": ["@ROOT@/n1/reviews"]}, {"fn": "dest_guard", "args": ["@ROOT@/n2/reviews"]}, {"fn": "dest_guard", "args": ["@ROOT@/n3/reviews"]},
     {"fn": "dest_guard", "args": ["@ROOT@/n4/reviews"]}, {"fn": "dest_guard", "args": ["@ROOT@/n5/reviews"]}, {"fn": "dest_guard", "args": ["@ROOT@/top/reviews"]},
     {"fn": "dest_guard", "args": ["@ROOT@/top2/reviews"]}, {"fn": "dest_guard", "args": ["@ROOT@/top2/reviews"], "now": NOW + 10}, {"fn": "dest_guard", "args": ["@ROOT@/top3/reviews"]},
     {"fn": "dest_guard", "args": ["@ROOT@/top4/reviews"]}, {"fn": "dest_guard", "args": ["@ROOT@/top5/reviews"]},
     {"fn": "dest_guard", "args": ["@ROOT@/n1/reviews/a/b"]}, {"fn": "dest_guard", "args": ["@ROOT@/yok/yok/reviews"]}])


# ───────────────────────── 3. Fable dizini ──────────────────────────────────────────────────────────────────

def fable_vec(name, files, steps):
    wipe()
    root = os.path.join(D, "store", "reviews")
    os.makedirs(root)
    for rel, txt in files.items():
        wfile(os.path.join(root, rel), txt)
    res = []
    for st in steps:
        fn = st["fn"]
        if fn == "fable_reports":
            r = rs.fable_reports(root)
        elif fn == "build_fable_index":
            r = rs.build_fable_index(root, st.get("previous", ""))
        elif fn == "write_fable_index":
            r = rs.write_fable_index(root)
        elif fn == "read_index":
            p = os.path.join(root, rs.FABLE_INDEX)
            r = open(p, encoding="utf-8").read() if os.path.exists(p) else None
        elif fn == "write":
            wfile(os.path.join(root, st["path"]), st["text"])
            r = None
        elif fn == "mark_read":
            p = os.path.join(root, rs.FABLE_INDEX)
            txt = open(p, encoding="utf-8").read()
            wfile(p, txt.replace("- [ ] ", "- [x] ", 1))
            r = None
        else:
            raise SystemExit(fn)
        res.append(jsonable(r))
        NCHECK[0] += 1
    V.append({"name": name, "kind": "fable", "in": {"files": files, "steps": steps}, "py": {"res": res}})


FP1 = f"projA/claude/claude-fable-5/high/{TS1}/{TS1}.md"
FP2 = f"projA/claude/claude-fable-5/high/{TS2}/{TS2}.md"
FP3 = f"projB/anthropic/claude-fable-5/{TS3}/{TS3}.md"
FP4 = f"projB/claude/claude-sonnet-5-5/{TS1}/{TS1}.md"
fable_vec("fable dizini üretimi ve okundu işareti korunur", {FP1: FREP, FP2: "temiz rapor\n", FP3: "## R-1 | P2 | x\n", FP4: FREP,
                                                              f"projA/claude/claude-fable-5/high/{TS1}/{TS1}.io.jsonl": "{}\n",
                                                              f"projA/claude/claude-fable-5/high/{TS1}/other.md": "x", "projC/claude-fable-1/20261201/20261201.md": "x"},
         [{"fn": "fable_reports"}, {"fn": "build_fable_index"}, {"fn": "write_fable_index"}, {"fn": "read_index"}, {"fn": "write_fable_index"}, {"fn": "mark_read"},
          {"fn": "write", "path": f"projA/claude/claude-fable-5/high/{TS3}/{TS3}.md", "text": "## R-9 | P4 | z\n"}, {"fn": "write_fable_index"}, {"fn": "read_index"},
          {"fn": "build_fable_index", "previous": "- [x] a · b · c · [t.md](projA/claude/claude-fable-5/high/%s/%s.md)\n" % (TS1, TS1)}])
fable_vec("fable raporu yok: dizin yazılmaz", {FP4: FREP, "projA/x.md": "y"}, [{"fn": "fable_reports"}, {"fn": "write_fable_index"}, {"fn": "read_index"}])
fable_vec("fable raporu CRLF ve büyük ts", {FP1: "## R-1 | P1 | a\r\n## R-2 | P1 | b\r\n", f"projA/claude/claude-fable-5/{TS2}/{TS2}.md": "## R-1 | P3 | a\n"},
          [{"fn": "write_fable_index"}, {"fn": "read_index"}])


# ───────────────────────── 4. yan işler: gerçek yazan işlevler + git ─────────────────────────────────────────────

CFG0 = dict(review_auto_approve=0, review_before_tbd_dir="", review_store_dir="", review_store_commit=False, review_store_git_dir="",
            review_auto_export=False)
# git kurulumu: her komut `sh()` ile iki tarafta AYNEN çalışır
G_PRV = ["git", "init", "-q", "--bare", "-b", "main", "@ROOT@/prv.git"]
G_PRV2 = ["git", "--git-dir=@ROOT@/prv.git", "config", "core.bare", "false"]
G_REM = lambda n: ["git", "init", "-q", "--bare", "-b", "main", f"@ROOT@/{n}.git"]       # noqa: E731
G_ADD = lambda n, url: ["git", "--git-dir=@ROOT@/prv.git", "remote", "add", n, url]      # noqa: E731
G_PUSHURL = lambda n, url: ["git", "--git-dir=@ROOT@/prv.git", "remote", "set-url", "--push", n, url]  # noqa: E731
PRV_SETUP = [G_PRV, G_PRV2, G_REM("rem_a"), G_ADD("origin", "@ROOT@/rem_a.git")]
PRV_SNAP = [["git", "--git-dir=@ROOT@/prv.git", "ls-files", "-s"], ["git", "--git-dir=@ROOT@/prv.git", "log", "--format=%H|%an|%ae|%ad|%s", "--date=iso-strict"],
            ["git", "--git-dir=@ROOT@/rem_a.git", "for-each-ref", "--format=%(refname) %(objectname)"],
            ["git", "--git-dir=@ROOT@/prv.git", "status", "--porcelain"]]
STORE = "@ROOT@/store"
CFG_STORE = dict(review_store_dir=STORE, review_store_commit=True, review_store_git_dir="@ROOT@/prv.git")


def rep_path(proj, ts, name=None, mode="claude", model="claude-sonnet-5-5"):
    return f"state/steward/reviews/{proj}/{mode}/{model}/{ts}/{name or ts + '.md'}"


def store_rel(proj, ts, name, mode="claude", model="claude-sonnet-5-5"):
    return f"store/reviews/{proj}/{mode}/{model}/{ts}/{name}"


def world(name, steps, cfg=None, findings=None, state=None, files=None, setup=None, vis=None, hooks=None, snap=None):
    spec = dict(cfg=dict(CFG0, **(cfg or {})), findings=findings, state=state, files=files or {}, setup=setup or [], vis=vis or {},
                hooks=hooks or {}, steps=steps, snap=snap or [])
    wipe()
    install_bin(spec["vis"])
    sw_cfg = sw.Config()
    for k, v in sub(spec["cfg"]).items():
        setattr(sw_cfg, k, v)
    paths = sw.paths_for(sw_cfg.sid)
    os.makedirs(os.path.join(D, "state", "steward"), exist_ok=True)
    if findings is not None:
        rv.save_findings(paths, sub(findings))
    if state is not None:
        wfile(os.path.join(D, "state", "steward", "state.json"), json.dumps(state))
    for rel, txt in spec["files"].items():
        wfile(os.path.join(D, rel), sub(txt) if isinstance(txt, str) else txt)
    for cmd in spec["setup"]:
        r = sh(cmd)
        assert r[0] == 0, (name, cmd, r)
    open(os.path.join(BIN, "calls.log"), "w").close()
    rs._CACHE.clear()
    wr._HELD_SENSITIVE_NOTIFIED.clear()
    wr._STORE_DENIED.clear()
    H = spec["hooks"]
    events, notes, exports, reads, own_calls = [], [], [], [], []
    notify_q = list(H.get("notify", []))

    def logev(event, *, paths=None, **data):
        events.append([event, norm(jsonable(data))])

    def own():
        own_calls.append(1)
        if H.get("remote") == "raise":
            raise RuntimeError("own boom")
        return {"hosts": {p: "h1" for p in (H.get("remote") or [])}}

    def fake_notify(text, *a, **kw):
        notes.append([text, kw.get("title")])
        r = notify_q.pop(0) if notify_q else True
        if r == "raise":
            raise RuntimeError("ntfy boom")
        return r

    def fake_export(cfg, project, fname, now=None, by="", states=("approved",), only=None, note=""):
        exports.append([project, fname, now, by, list(states)])
        r = (H.get("export") or {}).get(f"{project}|{fname}", {"ok": False})
        if "raise" in r:
            raise RuntimeError(r["raise"])
        return r
    readers = H.get("reader")

    def reader(proj):
        reads.append(proj)
        r = (readers or {}).get(proj)
        return tuple(r) if r else None
    steps_out = []
    for st in steps:
        fn, now = st["fn"], st.get("now", NOW)
        ev0, nt0, ex0, rd0 = len(events), len(notes), len(exports), len(reads)
        ret = None
        with mock.patch.object(sw, "log_event", logev), mock.patch.object(wr, "ownership", own), mock.patch.object(wr, "export_findings", fake_export), \
                mock.patch.object(wst, "notify_phone", fake_notify), mock.patch.object(rs.time, "time", lambda: now):
            wr.set_verdict_reader(reader if readers is not None else None)
            try:
                if fn == "process_verdicts":
                    ret = wr.process_verdicts(sw_cfg, now)
                elif fn == "auto_approve":
                    ret = wr.auto_approve(sw_cfg, now)
                elif fn == "before_tbd":
                    ret = wr.before_tbd(sw_cfg, now)
                elif fn == "auto_export":
                    ret = wr.auto_export(sw_cfg, now)
                elif fn == "manual_export_needed":
                    ret = wr.manual_export_needed(sw_cfg)
                elif fn == "store_reports":
                    ret = sorted(wr.store_reports(sw_cfg))
                elif fn == "store_commit":
                    ret = wr.store_commit(sw_cfg, now, force=bool(st.get("force")))
                elif fn == "write":
                    wfile(os.path.join(D, st["path"]), sub(st["text"]))
                elif fn == "replace":
                    pp = os.path.join(D, st["path"])
                    wfile(pp, open(pp, encoding="utf-8").read().replace(st["old"], st["new"], 1))
                elif fn == "rm":
                    os.remove(os.path.join(D, st["path"]))
                elif fn == "symlink":
                    os.symlink(sub(st["target"]), os.path.join(D, st["path"]))
                elif fn == "cmd":
                    ret = sh(st["argv"])
                elif fn == "set_findings":
                    rv.save_findings(paths, sub(st["data"]))
                elif fn == "set_cfg":
                    for k, v in st["values"].items():
                        setattr(sw_cfg, k, sub(v))
                elif fn == "restart":
                    wr._HELD_SENSITIVE_NOTIFIED.clear()
                    wr._STORE_DENIED.clear()
                    rs._CACHE.clear()
                else:
                    raise SystemExit("bilinmeyen adım " + fn)
            except (RuntimeError, OSError, ValueError) as e:       # Python istisnası: Rust `Err`
                ret = {"raised": True}
                if not st.get("expect_raise"):
                    raise SystemExit(f"{name}: beklenmeyen istisna {e!r}")
            finally:
                wr.set_verdict_reader(None)
        steps_out.append({"ret": norm(jsonable(ret)), "events": events[ev0:], "notify": notes[nt0:], "export": exports[ev0 * 0 + ex0:], "reader": reads[rd0:]})
        NCHECK[0] += 1
    fnd = rv.load_findings(paths)
    stp = os.path.join(D, "state", "steward", "state.json")
    st_final = json.load(open(stp, encoding="utf-8")) if os.path.exists(stp) else None
    tree = {k: v for k, v in tree_snapshot().items() if os.path.basename(k) not in ("findings.json", "state.json")}
    py = {"steps": norm(steps_out), "findings": norm(jsonable(fnd)), "state": norm(jsonable(st_final)), "tree": norm(tree),
          "snap": [sh(c) for c in spec["snap"]], "calls": calls_log()}
    V.append({"name": name, "kind": "world", "in": spec, "py": py})


def ids(prefix, n):
    return [f"f_{prefix}{i:03d}" for i in range(n)]


# ---- process_verdicts
VS = "STEWARD-REVIEW-VERDICT: "
TXT_V = f"Düşündüm.\n{VS}f_pv001 verified kodda var\n{VS}f_pv002 refuted koda aykırı\n{VS}f_pv003 unclear emin değilim\n{VS}f_yok verified x\n"


def pvf(**kw):
    base = {"f_pv001": F("p1", "verify_sent", verify_session="owner1", verify_sent_at=NOW - 100, verify_baseline="", verify_tries=0),
            "f_pv002": F("p1", "verify_sent", sev="P3", verify_session="owner1", verify_sent_at=NOW - 100, verify_baseline="", verify_tries=0),
            "f_pv003": F("p1", "verify_sent", sev="P1", verify_session="owner1", verify_sent_at=NOW - 100, verify_baseline="", verify_tries=0),
            "f_pv004": F("p2", "verify_sent", verify_session="self", verify_sent_at=NOW - 100, verify_tries=0),
            "f_pv005": F("p3", "verify_sent", verify_session="remote", verify_sent_at=NOW - 100, verify_tries=0),
            "f_pv006": F("p4", "new"), "f_pv007": F("", "verify_sent", verify_session="x", verify_sent_at=NOW - 1, verify_tries=0)}
    base.update(kw)
    return base


world("process_verdicts okuyucu yok: hiçbir şey yapmaz", [{"fn": "process_verdicts"}], findings=pvf())
world("process_verdicts üç karar uygulanır, bilinmeyen kimlik atlanır", [{"fn": "process_verdicts"}, {"fn": "process_verdicts"}],
      findings=pvf(), hooks={"reader": {"p1": ["owner1", TXT_V], "p2": ["x", TXT_V], "p3": ["x", TXT_V]}})
world("process_verdicts aynı metin tabanı (baseline) yeniden uygulanmaz", [{"fn": "process_verdicts"}],
      findings=pvf(f_pv001=F("p1", "verify_sent", verify_session="owner1", verify_sent_at=NOW - 5, verify_baseline=wr.rv.text_hash(TXT_V), verify_tries=0)),
      hooks={"reader": {"p1": ["owner1", TXT_V]}})
world("process_verdicts kodda yok, karar yok, okuyucu None", [{"fn": "process_verdicts"}], findings=pvf(),
      hooks={"reader": {"p1": ["owner1", "karar satırı yok\n"]}})
world("process_verdicts bayat oturum doğrulaması yeniden sıraya", [{"fn": "process_verdicts", "now": NOW + 7 * 3600}],
      findings=pvf(f_pv002=F("p1", "verify_sent", verify_session="owner1", verify_sent_at=NOW - 100, verify_tries=2),
                   f_pv003=F("p1", "verify_sent", verify_session="owner1", verify_sent_at=NOW + 7 * 3600 - 60, verify_tries=0)),
      hooks={"reader": {}})
world("process_verdicts bayat yeniden sıra + karar aynı turda", [{"fn": "process_verdicts", "now": NOW + 7 * 3600}],
      findings=pvf(), hooks={"reader": {"p1": ["owner9", TXT_V]}})
world("process_verdicts kod çiti/alıntı karar sayılmaz, son satır geçerli", [{"fn": "process_verdicts"}], findings=pvf(),
      hooks={"reader": {"p1": ["o", f"```\n{VS}f_pv001 verified blok\n```\n> {VS}f_pv002 verified alıntı\n{VS}f_pv003 verified ilk\n{VS}f_pv003 refuted son\n"]}})
world("process_verdicts bozuk kayıtlar atlanır", [{"fn": "process_verdicts"}], findings={"f_x": "dize", "f_pv001": pvf()["f_pv001"], "f_n": None},
      hooks={"reader": {"p1": ["o", TXT_V]}})

# ---- auto_approve
def aaf():
    return {"f_a001": F("p1", "verified", sev="P1"), "f_a002": F("p1", "verified", sev="P2"), "f_a003": F("p1", "verified", sev="P3"),
            "f_a004": F("p2", "unclear", sev="P3"), "f_a005": F("p2", "verified", sev="P3", title="Parola düz yazılı", where="x.py"),
            "f_a006": F("p2", "verified", sev="P2", title="normal", body="password: x"), "f_a007": F("p3", "new", sev="P3"),
            "f_a008": F("p3", "verified", sev="P9"), "f_a009": F("p3", "verified", sev="P2", title="DSN ayarı", project=""),
            "f_a010": F("p3", "verified", sev="P3", title="Şifre " + "u" * 80), "f_a011": F("p3", "verified", sev="P3", title="GİZLİ ANAHTAR"),
            "f_a012": F("p4", "verified", sev="P3", title="x4"), "f_a013": F("p5", "verified", sev="P3", title="x5", project="p5")}


for lvl in (0, 1, 2, 3, 99):
    world(f"auto_approve düzey {lvl}", [{"fn": "auto_approve"}, {"fn": "auto_approve", "now": NOW + 5}], cfg={"review_auto_approve": lvl}, findings=aaf())
world("auto_approve bildirim hatası yutulur, bir kez bildirilir, restart sonrası yeniden", [
    {"fn": "auto_approve"}, {"fn": "auto_approve"}, {"fn": "restart"}, {"fn": "auto_approve"}],
    cfg={"review_auto_approve": 3}, findings=aaf(), hooks={"notify": ["raise", True]})
world("auto_approve karar uygulanamaz bulgu atlanır (decide ok değil)", [{"fn": "auto_approve"}], cfg={"review_auto_approve": 3},
      findings={"f_b001": F("p1", "verified", sev="P3"), "f_b002": F("p1", "approved", sev="P3"), "f_b003": F("p1", "verified", sev=None)})

# ---- before_tbd
def btf():
    return {"f_t001": F("p1", "unclear", sev="P2", title="  Belirsiz   bulgu ", body="uzun\n gövde\t metni  var", verdict="emin  değilim\nçünkü", where="a.py:4"),
            "f_t002": F("p1", "refuted", sev="P3", title="Çürütüldü", body="b" * 1700, verdict=""),
            "f_t003": F("p2", "unclear", sev="P1", title="Parola geçiyor", body="gövde", verdict="v"),
            "f_t004": F("p2", "refuted", sev=None, title="Normal", body="password: @PWL@", verdict="x", where=""),
            "f_t005": F("p3", "approved"), "f_t006": F("p3", "verified"), "f_t007": F("p3", "unclear", title=None, body=None, verdict=None, where=None)}


world("before_tbd klasör yok/boş ayar", [{"fn": "before_tbd"}], cfg={"review_before_tbd_dir": ""}, findings=btf())
world("before_tbd klasör mevcut değil", [{"fn": "before_tbd"}], cfg={"review_before_tbd_dir": "@ROOT@/yok"}, findings=btf())
world("before_tbd yazar, tekrar yazmaz, yeni bulgu eklenir", [{"fn": "before_tbd"}, {"fn": "before_tbd"},
      {"fn": "set_findings", "data": dict(btf(), f_t099=F("p9", "unclear", title="Sonradan"))}, {"fn": "before_tbd", "now": NOW + 10}, {"fn": "before_tbd", "now": NOW + 2 * DAY}],
      cfg={"review_before_tbd_dir": "@ROOT@/tbd"}, findings=btf(), files={"tbd/placeholder.txt": "x"})
world("before_tbd önceki BEFORETBD dosyaları görülür", [{"fn": "before_tbd"}], cfg={"review_before_tbd_dir": "@ROOT@/tbd"}, findings=btf(),
      files={"tbd/BEFORETBD-2026-01-01.md": "## f_t001 | P2 | unclear\n", "tbd/BEFORETBD-notes.md": "## f_t003 |\n", "tbd/BEFORETBD.txt": "## f_t002 |",
             "tbd/other.md": "## f_t004 |"})
world("before_tbd bulgu yok", [{"fn": "before_tbd"}], cfg={"review_before_tbd_dir": "@ROOT@/tbd"}, findings={"f1": F("p", "new")}, files={"tbd/x": ""})
world("before_tbd tüm bulgular zaten yazılı", [{"fn": "before_tbd"}], cfg={"review_before_tbd_dir": "@ROOT@/tbd"},
      findings={"f_t001": F("p", "unclear")}, files={"tbd/BEFORETBD-a.md": "## f_t001 | x"})

# ---- manual_export_needed + auto_export
def aef():
    return {"f_e001": F("p1", "approved", sev="P2", title="Normal onaylı"), "f_e002": F("p1", "approved", sev="P3", title="Parola: @PWL@"),
            "f_e003": F("p2", "unclear", sev="P2", title="Belirsiz", note="api_key=" + SECRET), "f_e004": F("p2", "unclear", sev="P1", title="Normal belirsiz"),
            "f_e005": F("pr", "approved", sev="P1", title="Uzak proje", note="api_key=" + SECRET), "f_e006": F("p3", "exported", sev="P2", title="Dışa aktarıldı"),
            "f_e007": F("p3", "approved", sev="P2", title="şifre = " + SECRET + " " + "z" * 200), "f_e008": F("", "approved", title="Projesiz")}


world("manual_export_needed", [{"fn": "manual_export_needed"}], findings=aef(), hooks={"remote": ["pr"]})
world("manual_export_needed sahiplik hatası boş döner", [{"fn": "manual_export_needed"}], findings=aef(), hooks={"remote": "raise"})
world("auto_export kapalı", [{"fn": "auto_export"}], findings=aef(), cfg={"review_auto_export": False}, hooks={"remote": []})
world("auto_export ilk başarılı proje döner, atlanan gizliler bir kez bildirilir", [
    {"fn": "auto_export"}, {"fn": "auto_export", "now": NOW + 60}],
    cfg={"review_auto_export": True}, findings=aef(), hooks={"remote": ["pr"], "export": {"p1|TODO.md": {"ok": True, "written": ["f_e001"], "already": []},
                                                                                       "p3|TODO.md": {"ok": True, "written": [], "already": ["f_e007"]}}})
world("auto_export TODO başarısız, TBD'ye geçer", [{"fn": "auto_export"}], cfg={"review_auto_export": True}, findings=aef(),
      hooks={"remote": ["pr"], "export": {"p2|TOBEDECIDED.md": {"ok": True, "written": ["f_e004"], "already": None}}})
world("auto_export istisna günlüğe, sonrakine geçilir", [{"fn": "auto_export"}], cfg={"review_auto_export": True}, findings=aef(),
      hooks={"remote": [], "export": {"p1|TODO.md": {"raise": "boom"}, "p3|TODO.md": {"ok": False, "error": "x"}, "p2|TOBEDECIDED.md": {"ok": True}}})
world("auto_export hiçbir proje yazılamaz", [{"fn": "auto_export"}], cfg={"review_auto_export": True}, findings=aef(), hooks={"remote": []})
world("auto_export sahiplik hatası yükselir", [{"fn": "auto_export", "expect_raise": True}], cfg={"review_auto_export": True}, findings=aef(), hooks={"remote": "raise"})
world("auto_export state.json kayıtlı gizli not korunur", [{"fn": "auto_export"}, {"fn": "auto_export"}], cfg={"review_auto_export": True}, findings=aef(),
      state={"other": 1, "export_secret_noted": {"f_e003": 5.0}}, hooks={"remote": ["pr"]})

# ---- store_reports
CLEAN_MD = "## R-1 | P2 | a.py:3 | Bir\ngövde\n"
USAGE = '{"prompt_tokens": 12, "cached_tokens": 1022713, "request_count": 3}\n'
IO_SECRET = '{"ev": "out", "text": "password=@TK@ ve token"}\r\n{"ev": "x"}\n'
SR_FILES = {
    rep_path("p1", TS1): CLEAN_MD, rep_path("p1", TS1, f"{TS1}.usage.jsonl"): USAGE, rep_path("p1", TS1, f"{TS1}.io.jsonl"): IO_SECRET,
    rep_path("p1", TS1, f"{TS1}.model.md"): "x", rep_path("p1", TS1, f"{TS1}.err.txt"): "x", rep_path("p1", TS1, f"{TS1}.f01.md"): "bulgu",
    rep_path("p1", TS1, "notes.md"): "x", rep_path("p1", TS1, f"{TS1}.error.txt"): "hata", rep_path("p1", TS1, f"{TS1}.stdout"): "x",
    rep_path("p2", TS2, f"{TS2}.md", model="gemma"): "başka\n", "state/steward/reviews/p2/claude/m/not_ts/x.md": "ts değil",
}
world("store_reports ayar boş / klasör yok", [{"fn": "store_reports"}], cfg={"review_store_dir": ""}, files=SR_FILES)
world("store_reports klasör mevcut değil", [{"fn": "store_reports"}], cfg={"review_store_dir": "@ROOT@/yok"}, files=SR_FILES)
world("store_reports git dışı klasöre kopyalar, süzgeçler, tekrar kopyalamaz", [
    {"fn": "store_reports"}, {"fn": "store_reports"}, {"fn": "write", "path": rep_path("p3", TS3), "text": "yeni\n"}, {"fn": "store_reports"}],
    cfg={"review_store_dir": STORE}, files=dict(SR_FILES, **{"store/placeholder": "x"}))
world("store_reports sembolik bağ ve var olan hedef atlanır", [
    {"fn": "symlink", "path": rep_path("p4", TS1), "target": "@ROOT@/store/placeholder"}, {"fn": "store_reports"}],
    cfg={"review_store_dir": STORE}, files={"store/placeholder": "x", rep_path("p4", TS1, f"{TS1}.usage.jsonl"): USAGE,
                                           store_rel("p4", TS1, f"{TS1}.usage.jsonl"): "ESKİ HEDEF\n"})
world("store_reports hedef kaynağın içinde: özyineleme yok", [{"fn": "store_reports"}], cfg={"review_store_dir": "@ROOT@/state/steward/reviews/x"},
      files=SR_FILES)
FABLE_SRC = {rep_path("pf", TS1, mode="claude", model="claude-fable-5") .replace("claude-fable-5/", "claude-fable-5/high/"): FREP}
world("store_reports Fable raporu dizin üretir ve okundu işaretini korur", [
    {"fn": "store_reports"}, {"fn": "replace", "path": "store/reviews/FABLE-INDEX.md", "old": "- [ ] ", "new": "- [x] "},
    {"fn": "write", "path": f"state/steward/reviews/pf/claude/claude-fable-5/high/{TS2}/{TS2}.md", "text": "## R-1 | P2 | k\n"}, {"fn": "store_reports"}],
    cfg={"review_store_dir": STORE}, files={**{f"state/steward/reviews/pf/claude/claude-fable-5/high/{TS1}/{TS1}.md": FREP}, "store/placeholder": "x"})
REPO_STORE = [["git", "init", "-q", "-b", "main", "@ROOT@/store"]]
STORE_SNAP = [["git", "-C", "@ROOT@/store", "status", "--porcelain", "--ignored"]]
world("store_reports git deposu özel github: izin", [{"fn": "store_reports"}], cfg={"review_store_dir": STORE},
      files=SR_FILES, setup=REPO_STORE + [["git", "-C", "@ROOT@/store", "remote", "add", "origin", "https://github.com/acme/priv.git"]],
      vis={"gh:acme/priv": {"out": "true"}}, snap=STORE_SNAP)
world("store_reports git deposu public github: reddedilir, olay bir kez", [{"fn": "store_reports"}, {"fn": "store_reports", "now": NOW + 5}, {"fn": "restart"},
      {"fn": "store_reports", "now": NOW + 9}], cfg={"review_store_dir": STORE}, files=SR_FILES,
      setup=REPO_STORE + [["git", "-C", "@ROOT@/store", "remote", "add", "origin", "git@github.com:acme/pub.git"]], vis={"gh:acme/pub": {"out": "false"}})
world("store_reports git deposu remote yok: unknown reddedilir", [{"fn": "store_reports"}], cfg={"review_store_dir": STORE}, files=SR_FILES, setup=REPO_STORE)
world("store_reports git deposu gh hata: unknown reddedilir", [{"fn": "store_reports"}], cfg={"review_store_dir": STORE}, files=SR_FILES,
      setup=REPO_STORE + [["git", "-C", "@ROOT@/store", "remote", "add", "origin", "https://github.com/acme/err.git"]], vis={"gh:acme/err": {"rc": 4, "err": "auth"}})
world("store_reports .gitignore ile yok sayılan hedef: izin (public olsa da)", [{"fn": "store_reports"}], cfg={"review_store_dir": STORE},
      files=dict(SR_FILES, **{"store/.gitignore": "reviews/\n"}), setup=REPO_STORE + [["git", "-C", "@ROOT@/store", "remote", "add", "origin", "https://github.com/acme/pub.git"]],
      vis={"gh:acme/pub": {"out": "false"}})
world("store_reports gitlab internal: reddedilir; yerel uzak: unknown", [{"fn": "store_reports"}], cfg={"review_store_dir": STORE}, files=SR_FILES,
      setup=REPO_STORE + [["git", "-C", "@ROOT@/store", "remote", "add", "origin", "https://gitlab.com/g/p.git"], ["git", "-C", "@ROOT@/store", "remote", "add", "loc", "/srv/x.git"]],
      vis={"glab:g/p": {"out": '{"visibility": "internal"}'}})

# ---- store_commit (GERÇEK git, bare yerel uzak)
MD_FILES = {store_rel("p1", TS1, f"{TS1}.md"): CLEAN_MD, store_rel("p1", TS1, f"{TS1}.usage.jsonl"): USAGE,
            store_rel("p2", TS2, f"{TS2}.md", model="m2"): "## R-1 | P3 | z\n"}
T0 = NOW
world("store_commit ilk koşu kuru, sonra 24 saat kuralı, force, ertesi gün yalnız push", [
    {"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 600}, {"fn": "store_commit", "now": T0 + 700, "force": True},
    {"fn": "store_commit", "now": T0 + 2 * DAY},
    {"fn": "write", "path": store_rel("p3", TS3, f"{TS3}.md"), "text": "yeni rapor\n"}, {"fn": "store_commit", "now": T0 + 4 * DAY}],
    cfg=CFG_STORE, files=MD_FILES, setup=PRV_SETUP, snap=PRV_SNAP)
world("store_commit ayar kapalı / dizin yok", [{"fn": "store_commit", "now": T0, "force": True}, {"fn": "set_cfg", "values": {"review_store_commit": True, "review_store_dir": "@ROOT@/yok"}},
      {"fn": "store_commit", "now": T0, "force": True}], cfg=dict(CFG_STORE, review_store_commit=False), files=MD_FILES, setup=PRV_SETUP, snap=PRV_SNAP)
world("store_commit gizli değer içeren dosya dışarıda kalır, bildirim tek, kaybolunca temizlenir", [
    {"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + DAY * 2, "force": True}, {"fn": "store_commit", "now": T0 + DAY * 3, "force": True},
    {"fn": "write", "path": store_rel("p5", TS3, f"{TS3}.md"), "text": "başka sır: password=@PW@\n"},
    {"fn": "store_commit", "now": T0 + DAY * 4, "force": True}, {"fn": "rm", "path": store_rel("p1", TS1, f"{TS1}.md")},
    {"fn": "rm", "path": store_rel("p5", TS3, f"{TS3}.md")}, {"fn": "store_commit", "now": T0 + DAY * 5, "force": True}],
    cfg=CFG_STORE, files=dict(MD_FILES, **{store_rel("p1", TS1, f"{TS1}.md"): "api_key = " + SECRET + "\n"}), setup=PRV_SETUP, snap=PRV_SNAP,
    hooks={"notify": [True, True, False, True]})
world("store_commit bildirim başarısız: held_notified yazılmaz, sonra yazılır", [
    {"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + DAY * 2}, {"fn": "store_commit", "now": T0 + DAY * 4}],
    cfg=CFG_STORE, files={store_rel("p1", TS1, f"{TS1}.md"): "token: " + SECRET + "\n", store_rel("p1", TS2, f"{TS2}.md"): "ok\n"}, setup=PRV_SETUP, snap=PRV_SNAP,
    hooks={"notify": ["raise", False, True]})
world("store_commit usage sayaçları gizli sayılmaz, usage içinde gerçek sır dışarıda", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}],
      cfg=CFG_STORE, files={store_rel("p1", TS1, f"{TS1}.usage.jsonl"): '{"cached_tokens": 1022713, "total_tokens": 5, "input_count": 7}\n',
                            store_rel("p1", TS2, f"{TS2}.usage.jsonl"): '{"cached_tokens": 1, "key": "' + SECRET + '"}\n',
                            store_rel("p1", TS3, f"{TS3}.md"): CLEAN_MD}, setup=PRV_SETUP, snap=PRV_SNAP)
world("store_commit süzgeçler: gizli/geçici/_files/sembolik bağ/izlenen", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY},
      {"fn": "symlink", "path": store_rel("p1", TS1, "link.md"), "target": "@ROOT@/store/reviews/p1/claude/claude-sonnet-5-5/" + TS1 + "/" + TS1 + ".md"},
      {"fn": "store_commit", "now": T0 + 4 * DAY}],
      cfg=CFG_STORE, files={store_rel("p1", TS1, f"{TS1}.md"): CLEAN_MD, store_rel("p1", TS1, ".gizli.md"): "x", store_rel("p1", TS1, "a.md.tmp"): "x",
                            store_rel("p1", TS1, "b.lock"): "x", store_rel("p1", TS1, "c.md~"): "x", store_rel("p1", TS1, "d.swp"): "x", store_rel("p1", TS1, "e.swo"): "x",
                            "store/reviews/p1/sayfa_files/res.css": "x", "store/reviews/p1/sayfa.html": "<html>", "store/reviews/[1]*.md": "glob adı",
                            "store/dışarı.md": "reviews dışı"}, setup=PRV_SETUP, snap=PRV_SNAP)
world("store_commit git_dir yok/boş/ana repo .git'i", [
    {"fn": "store_commit", "now": T0, "force": True}, {"fn": "set_cfg", "values": {"review_store_git_dir": ""}}, {"fn": "store_commit", "now": T0, "force": True},
    {"fn": "set_cfg", "values": {"review_store_git_dir": "@ROOT@/store/.git"}}, {"fn": "store_commit", "now": T0 + 1, "force": True}],
    cfg=dict(CFG_STORE, review_store_git_dir="@ROOT@/yok.git"), files=MD_FILES, setup=REPO_STORE, snap=[["git", "-C", "@ROOT@/store", "status", "--porcelain"]])
world("store_commit prv remote public: reddedilir", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}], cfg=CFG_STORE, files=MD_FILES,
      setup=[G_PRV, G_PRV2, G_REM("rem_a"), G_ADD("origin", "https://github.com/acme/pub.git"), G_PUSHURL("origin", "@ROOT@/rem_a.git")], snap=PRV_SNAP,
      vis={"gh:acme/pub": {"out": "false"}})
world("store_commit prv remote private github (pushurl yerel): commit+push", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}],
      cfg=CFG_STORE, files=MD_FILES,
      setup=[G_PRV, G_PRV2, G_REM("rem_a"), G_ADD("origin", "git@github.com:acme/priv.git"), G_PUSHURL("origin", "file://@ROOT@/rem_a.git")], snap=PRV_SNAP,
      vis={"gh:acme/priv": {"out": "true"}})
world("store_commit prv remote gh hata/bilinmeyen: reddedilir", [{"fn": "store_commit", "now": T0}], cfg=CFG_STORE, files=MD_FILES,
      setup=[G_PRV, G_PRV2, G_ADD("origin", "https://github.com/acme/err.git"), G_ADD("o2", "https://example.org/x.git")], snap=PRV_SNAP, vis={"gh:acme/err": {"rc": 1}})
world("store_commit prv gitlab private + yerel uzak", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}], cfg=CFG_STORE, files=MD_FILES,
      setup=[G_PRV, G_PRV2, G_REM("rem_a"), G_REM("rem_b"), G_ADD("lab", "https://gitlab.com/g/priv.git"), G_PUSHURL("lab", "@ROOT@/rem_b.git"),
             G_ADD("origin", "@ROOT@/rem_a.git")], snap=PRV_SNAP + [["git", "--git-dir=@ROOT@/rem_b.git", "for-each-ref", "--format=%(refname) %(objectname)"]],
      vis={"glab:g/priv": {"out": '{"visibility": "private", "name": "x"}'}})
world("store_commit iki uzak, biri yok: kısmi push, ok=false, hata metni", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}],
      cfg=CFG_STORE, files=MD_FILES, setup=[G_PRV, G_PRV2, G_REM("rem_a"), G_ADD("origin", "@ROOT@/rem_a.git"), G_ADD("zeta", "@ROOT@/yok_zeta.git")], snap=PRV_SNAP)
world("store_commit uzak yok: commit var, push yok; sonra uzak gelir, bekleyen push", [
    {"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}, {"fn": "cmd", "argv": G_REM("rem_a")}, {"fn": "store_commit", "now": T0 + 4 * DAY}],
    cfg=CFG_STORE, files=MD_FILES, setup=[G_PRV, G_PRV2, G_ADD("origin", "@ROOT@/rem_a.git")], snap=PRV_SNAP)
world("store_commit remote tanımsız: push edilecek yer yok", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}], cfg=CFG_STORE, files=MD_FILES,
      setup=[G_PRV, G_PRV2], snap=PRV_SNAP)
world("store_commit yalnız held dosya: ilk koşu HEAD yok, itme yok", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}],
      cfg=CFG_STORE, files={store_rel("p1", TS1, f"{TS1}.md"): "secret = " + SECRET}, setup=PRV_SETUP, snap=PRV_SNAP, hooks={"notify": [True]})
world("store_commit FABLE-INDEX izlenen ve değişince yeniden eklenir", [
    {"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}, {"fn": "store_commit", "now": T0 + 3 * DAY, "force": True},
    {"fn": "write", "path": "store/reviews/FABLE-INDEX.md", "text": "# değişti\n"}, {"fn": "store_commit", "now": T0 + 5 * DAY},
    {"fn": "write", "path": "store/reviews/FABLE-INDEX.md", "text": "# bir daha, sır: " + SECRET + "\n"}, {"fn": "store_commit", "now": T0 + 7 * DAY}],
    cfg=CFG_STORE, files={"store/reviews/FABLE-INDEX.md": "# ilk\n", store_rel("p1", TS1, f"{TS1}.md"): CLEAN_MD}, setup=PRV_SETUP, snap=PRV_SNAP)
world("store_commit bozuk durum dosyası yok sayılır, ASCII olmayan ad", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}],
      cfg=CFG_STORE, files={"state/steward/review_store_commit.json": "{bozuk", store_rel("çş", TS1, f"{TS1}.md"): CLEAN_MD}, setup=PRV_SETUP, snap=PRV_SNAP)
world("store_commit eski durum last_at yeni: 24 saat dolmadı", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 90000}],
      cfg=CFG_STORE, files={"state/steward/review_store_commit.json": json.dumps({"last_at": T0 - 100, "dry_done": True, "x": "ş"}), **MD_FILES}, setup=PRV_SETUP, snap=PRV_SNAP)
world("store_commit boş reviews dizini ve ilk koşuda ok", [{"fn": "store_commit", "now": T0}, {"fn": "store_commit", "now": T0 + 2 * DAY}],
      cfg=CFG_STORE, files={"store/placeholder": "x"}, setup=PRV_SETUP, snap=PRV_SNAP)

# ───────────────────────── çıktı ─────────────────────────────────────────────────────────────────────────────────

assert len({v["name"] for v in V}) == len(V), "yinelenen ad"
assert not [p for p in os.environ if p.startswith("GIT_") and p not in GIT_ENV]
out = {"bin_scripts": BIN_SCRIPTS, "root_len": len(D), "now": NOW, "git_env": {k: v for k, v in GIT_ENV.items() if k != "GIT_CEILING_DIRECTORIES"}, "secret": SECRET, "vectors": V}
path = os.path.join(env.CRATE, "fixtures", "side.json")
text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        for a in sys.argv:
            if a.startswith("--dump="):
                open(a[7:], "w", encoding="utf-8").write(text)
        print("fixtures/side.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
from collections import Counter  # noqa: E402
print(len(V), "senaryo,", NCHECK[0], "tek tek denetlenen sonuç", dict(Counter(v["kind"] for v in V)))
