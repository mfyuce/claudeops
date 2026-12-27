"""`memory-backup` — Claude hafıza dizinlerini (`~/.claude/projects/*/memory`) PROJE REPOSUNA yedekle.

Kullanım:
  py/cops memory-backup                       # varsayılan --dry-run: plan tablosu, hiçbir şey yazılmaz
  py/cops memory-backup --apply               # yazar: kopyala, README, commit, push, ls-remote doğrulaması
  py/cops memory-backup --only wifi5g_ppr,cli # yalnız bu repo/dizin adları (repo kök adı ya da kodlanmış proje adı)

Kurallar: cwd KODLANMIŞ addan tahmin edilmez, transkriptlerin (*.jsonl) ilk satırlarındaki "cwd" alanından okunur. cwd bir git
reposunun KÖKÜ olmalı. Her remote github.com/gitlab.com olmalı ve HEPSİ private olmalı (gh/glab ile sorulur); şirket içi remote
ya da private olmayan = ATLA ("sahibe sor"). Sır taraması eşleşirse repo atlanır. `git add` yalnız memory/ altındaki açık dosya
yolları (asla -A); commit yalnız o yollarla.
"""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import time

from typing import Any, Callable, Dict, List, Optional, Tuple

from ..atomic_json import atomic_write_text

PROJECTS_ROOT = os.path.join(os.path.expanduser("~"), ".claude", "projects")
MIRROR_ROOT = os.path.join(os.path.expanduser("~"), ".claude", "claudeops", "backups", "chat-mirror", "claude-projects")
SECRET_PATTERNS = [
    ("BEGIN PRIVATE KEY", re.compile(r"BEGIN [A-Z ]*PRIVATE KEY")),
    ("sk-ant-", re.compile(r"sk-ant-[A-Za-z0-9_\-]{8,}")),
    ("ghp_", re.compile(r"ghp_[A-Za-z0-9]{20,}")),
    ("glpat-", re.compile(r"glpat-[A-Za-z0-9_\-]{10,}")),
    ("AKIA", re.compile(r"AKIA[0-9A-Z]{16}")),
    ("sk-or-", re.compile(r"sk-or-[A-Za-z0-9_\-]{20,}")),
    ("evren_llm_", re.compile(r"evren_llm_[A-Za-z0-9_\-]{20,}")),
    ("gsk_", re.compile(r"gsk_[A-Za-z0-9]{20,}")),
    ("xai-", re.compile(r"xai-[A-Za-z0-9]{20,}")),
    ("AIza", re.compile(r"AIza[0-9A-Za-z_\-]{35}")),
    ("password=", re.compile(r"(?i)(?:password|passwd|pwd)\s*[=:]\s*['\"]?[^\s'\"<>$*]{4,}")),
]
README_TEXT = """# Claude hafıza yedeği

Bu dizin, Claude'un bu projeye ait hafıza dosyalarının (`*.md`) YEDEĞİDİR; `py/cops memory-backup --apply` yazar.
Asıl yol (kaynak): `{src}`

Geri yükleme: bu dizindeki `*.md` dosyalarını (README.md hariç) asıl yola kopyala:

    mkdir -p "{src}" && cp memory/*.md "{src}/"

Elle düzenleme sonraki yedekte ezilir. Sır içermez (yedekleme öncesi taranır).
"""


def _run(argv: List[str], cwd: Optional[str] = None, timeout: int = 60) -> Tuple[int, str]:
    """Tek çıkış kapısı (testlerde yamalanır). Asla fırlatmaz: (rc, stdout); başlatılamazsa (127, "")."""
    try:
        p = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, timeout=timeout)
        return p.returncode, p.stdout or ""
    except (OSError, subprocess.SubprocessError):
        return 127, ""


def read_cwd(projdir: str) -> str:
    """Proje dizinindeki *.jsonl transkriptlerin ilk satırlarından `cwd` (en yeni dosya önce). Yoksa sohbet aynasındaki
    (`MIRROR_ROOT/<aynı kodlanmış ad>`) transkriptlerden; o da yoksa ""."""
    c = _cwd_from_dir(projdir)
    if c:
        return c
    mirror = os.path.join(MIRROR_ROOT, os.path.basename(projdir.rstrip(os.sep)))
    if os.path.isdir(mirror):       # ayna yolu dizin olarak doğrulanır; yoksa denenmez
        return _cwd_from_dir(mirror)
    return ""


def _cwd_from_dir(projdir: str) -> str:
    try:
        files = sorted((os.path.join(projdir, f) for f in os.listdir(projdir) if f.endswith(".jsonl")),
                       key=lambda p: os.path.getmtime(p), reverse=True)
    except OSError:
        return ""
    for fp in files:
        try:
            with open(fp, encoding="utf-8", errors="replace") as f:
                for _ in range(30):
                    line = f.readline()
                    if not line:
                        break
                    try:
                        obj = json.loads(line)
                    except ValueError:
                        continue
                    c = obj.get("cwd") if isinstance(obj, dict) else None
                    if isinstance(c, str) and c.strip():
                        return c.strip()
        except OSError:
            continue
    return ""


def parse_remote(url: str) -> Optional[Tuple[str, str]]:
    """(`github`|`gitlab`, `sahip/ad`) ya da None (başka host = şirket içi/bilinmeyen)."""
    m = re.match(r"^(?:https?://(?:[^@/]+@)?|ssh://git@|git@)(github\.com|gitlab\.com)[:/]+(.+?)(?:\.git)?/?$", url.strip())
    if not m:
        return None
    return ("github" if m.group(1) == "github.com" else "gitlab"), m.group(2)


def remotes_of(repo: str) -> Dict[str, str]:
    rc, out = _run(["git", "remote", "-v"], cwd=repo)
    res: Dict[str, str] = {}
    if rc == 0:
        for ln in out.splitlines():
            parts = ln.split()
            if len(parts) >= 2 and ln.rstrip().endswith("(push)"):
                res[parts[0]] = parts[1]
    return res


def is_private(kind: str, path: str, why: Optional[List[str]] = None) -> bool:
    """True YALNIZ görünürlük "private" okunduysa. False ise `why`ye neden eklenir (yalnız ileti için, kararı değiştirmez)."""
    why = [] if why is None else why
    if kind == "github":
        rc, out = _run(["gh", "repo", "view", path, "--json", "visibility"])
    else:
        rc, out = _run(["glab", "repo", "view", path, "-F", "json"])
    if rc != 0:
        why.append(f"sorgu başarısız rc={rc}: ağ/DNS ya da giriş olabilir")
        return False
    try:
        v = json.loads(out).get("visibility")
    except (ValueError, AttributeError):
        v = None
    if not isinstance(v, str) or not v.strip():
        why.append("yanıt okunamadı")
        return False
    if v.strip().lower() != "private":
        why.append(f"görünürlük {v.strip().lower()[:20]}")
        return False
    return True


def _push_block(git: Callable[..., Tuple[int, str]], rn: str) -> str:
    """`rn`ye itmenin engeli ya da "": git'in GERÇEKTEN iteceği her adres (get-url --push) tanınmalı ve şu an "private" okunmalı.
    Doğrulanamayan hedef engeldir: hafıza herkese açık bir repoya gitmesin."""
    rc, out = git("remote", "get-url", "--push", "--all", rn)
    urls = out.split() if rc == 0 else []
    if not urls:
        return "itme adresi okunamadı"
    for url in urls:
        pr = parse_remote(url)
        why: List[str] = []
        if pr is None:
            return "bilinmeyen host, private doğrulanamadı"
        if not is_private(*pr, why=why):
            return f"{pr[0]} {pr[1]} private doğrulanamadı ({why[0] if why else '?'})"
    return ""


def visibility_of(kind: str, path: str) -> Optional[str]:
    """"private" | "public" | None (sorgu başarısız/belirsiz: sahibe bildir)."""
    if kind == "github":
        rc, out = _run(["gh", "repo", "view", path, "--json", "visibility"])
    else:
        rc, out = _run(["glab", "repo", "view", path, "-F", "json"])
    if rc != 0:
        return None
    try:
        v = json.loads(out).get("visibility")
    except (ValueError, AttributeError):
        return None
    v = str(v or "").strip().lower()
    if v == "internal":             # GitLab internal = kuruluş içi, public DEĞİL
        return "private"
    return v if v in ("private", "public") else None


def public_marks() -> Dict[str, str]:
    """Ayardan: roster adı -> "on" | özel -prv adı ("ileride public olacak" işareti)."""
    try:
        from ..settings import load_settings
        raw = load_settings().get("memory_prv_public") or {}
    except Exception:
        return {}
    return {str(k): str(v) for k, v in raw.items()} if isinstance(raw, dict) else {}


def scan_secrets(texts: Dict[str, str]) -> List[str]:
    hits = []
    for name, text in sorted(texts.items()):
        for label, rx in SECRET_PATTERNS:
            if rx.search(text):
                hits.append(f"{name}: {label}")
    return hits


def changed_files(memdir: str, dest: str) -> Tuple[Dict[str, str], List[str]]:
    """(kaynak *.md -> metin, değişen/yeni dosya adları). README.md kaynaktan alınmaz (hedefte bizimki)."""
    texts: Dict[str, str] = {}
    changed: List[str] = []
    for f in sorted(os.listdir(memdir)):
        if not f.endswith(".md") or f == "README.md" or not os.path.isfile(os.path.join(memdir, f)):
            continue
        with open(os.path.join(memdir, f), encoding="utf-8", errors="replace") as fh:
            texts[f] = fh.read()
        try:
            with open(os.path.join(dest, f), "rb") as fh, open(os.path.join(memdir, f), "rb") as src:
                same = fh.read() == src.read()
        except OSError:
            same = False
        if not same:
            changed.append(f)
    return texts, changed


def plan_one(memdir: str) -> Dict[str, Any]:
    """Salt-okunur planlama. `status`: ok | skip; `reason` atlama nedeni."""
    projdir = os.path.dirname(memdir)
    ent: Dict[str, Any] = {"proj": os.path.basename(projdir), "memdir": memdir, "status": "skip", "reason": "", "remotes": {}}
    cwd = read_cwd(projdir)
    if not cwd:
        ent["reason"] = "cwd bulunamadı"
        return ent
    ent["cwd"] = cwd
    if not os.path.isdir(cwd):
        ent["reason"] = "cwd dizini yok"
        return ent
    rc, top = _run(["git", "rev-parse", "--show-toplevel"], cwd=cwd)
    if rc != 0 or not top.strip():
        ent["reason"] = "git repo yok"
        return ent
    if os.path.realpath(top.strip()) != os.path.realpath(cwd):
        ent["reason"] = "cwd repo kökü değil"
        return ent
    repo = os.path.realpath(cwd)
    ent["repo"], ent["name"] = repo, os.path.basename(repo)
    rems = remotes_of(repo)
    ent["remotes"] = rems
    if not rems:
        ent["reason"] = "remote yok"
        return ent
    for rn, url in rems.items():
        pr = parse_remote(url)
        if pr is None:
            ent["reason"] = f"sahibe sor: şirket içi/bilinmeyen remote ({rn})"
            return ent
        if not is_private(*pr):
            ent["reason"] = f"sahibe sor: {rn} private değil/doğrulanamadı"
            return ent
    rc, br = _run(["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd=repo)
    if rc != 0 or br.strip() in ("", "HEAD"):
        ent["reason"] = "detached HEAD"
        return ent
    ent["branch"] = br.strip()
    dest = os.path.join(repo, "memory")
    texts, changed = changed_files(memdir, dest)
    if not texts:                   # yedeklenecek *.md yok (README hariç): README-only commit açma
        ent["reason"] = "kaynak boş"
        return ent
    hits = scan_secrets(texts)
    if hits:
        ent["reason"] = "sır taraması: " + "; ".join(hits)
        return ent
    ent["changed"] = changed
    readme = README_TEXT.format(src=memdir)
    try:
        with open(os.path.join(dest, "README.md"), encoding="utf-8") as fh:
            ent["readme_changed"] = fh.read() != readme
    except OSError:
        ent["readme_changed"] = True
    ent["status"] = "ok"
    return ent


def apply_one(ent: Dict[str, Any]) -> str:
    """Kopyala + README + add (açık yollar) + commit + push + ls-remote doğrula. Sonuç metni."""
    repo, dest = ent["repo"], os.path.join(ent["repo"], "memory")
    files = list(ent.get("changed") or [])
    if not files and not ent.get("readme_changed"):
        # önceki turda bir remote'a push düşmüş olabilir: commit yerelde, uzak geride. Yerel uzak-izleme ref'iyle (ağsız) bak.
        br0 = ent["branch"]
        behind = []
        for rn in ent["remotes"]:
            rc, out = _run(["git", "rev-list", "--count", f"{rn}/{br0}..HEAD"], cwd=repo)
            if rc == 0 and out.strip().isdigit() and int(out.strip()) > 0:
                behind.append(rn)
        if not behind:
            return "değişiklik yok"
        return _push_remotes(ent, repo, behind, 0)
    os.makedirs(dest, exist_ok=True)
    for f in files:
        shutil.copyfile(os.path.join(ent["memdir"], f), os.path.join(dest, f))
    paths = [f"memory/{f}" for f in files]
    if ent.get("readme_changed"):
        atomic_write_text(os.path.join(dest, "README.md"), README_TEXT.format(src=ent["memdir"]))
        paths.append("memory/README.md")
    rc, _ = _run(["git", "add", "--"] + paths, cwd=repo)
    if rc != 0:
        _rollback_copies(lambda a: _run(["git", *a], cwd=repo), repo, paths)
        return "HATA: git add"
    rc, _ = _run(["git", "commit", "-m", BACKUP_MSG, "--"] + paths, cwd=repo)
    if rc != 0:
        _run(["git", "reset", "-q", "--", *paths], cwd=repo)
        _rollback_copies(lambda a: _run(["git", *a], cwd=repo), repo, paths)
        return "HATA: git commit"
    return _push_remotes(ent, repo, list(ent["remotes"]), len(paths))


def _push_remotes(ent: Dict[str, Any], repo: str, remotes: List[str], npaths: int) -> str:
    br = ent["branch"]
    bad = []
    pushable = []
    for rn in remotes:             # 1) fetch + gerekirse merge (rebase YOK: başka remote'a giden hash değişmesin)
        rc, _ = _run(["git", "fetch", rn, br], cwd=repo, timeout=120)
        if rc != 0:                 # uzak dal yok/erişilemiyor: push kendi başına sonucu söyler
            pushable.append(rn)
            continue
        rc, _ = _run(["git", "merge-base", "--is-ancestor", f"{rn}/{br}", "HEAD"], cwd=repo)
        if rc != 1:                 # 0 = zaten atası, başka = uzak ref çözülemedi: birleştirmeye gerek yok
            pushable.append(rn)
            continue
        rc, dirty = _run(["git", "status", "--porcelain", "--untracked-files=no"], cwd=repo)
        if rc != 0 or dirty.strip():
            bad.append(f"{rn}: uzak ileride, elle birleştir (çalışma ağacı kirli)")
            continue
        rc, _ = _run(["git", "merge", "--no-edit", f"{rn}/{br}"], cwd=repo, timeout=120)
        if rc != 0:
            _run(["git", "merge", "--abort"], cwd=repo)
            bad.append(f"{rn}: uzak ileride, elle birleştir (merge çakıştı)")
            continue
        pushable.append(rn)
    rc, head = _run(["git", "rev-parse", "HEAD"], cwd=repo)
    head = head.strip()
    for rn in pushable:
        block = _push_block(lambda *a: _run(["git", *a], cwd=repo), rn)
        if block:
            bad.append(f"{rn}: itilmedi, {block}")
            continue
        rc, _ = _run(["git", "push", rn, f"HEAD:refs/heads/{ent['branch']}"], cwd=repo, timeout=120)
        if rc != 0:
            bad.append(f"{rn}: push")
            continue
        rc, out = _run(["git", "ls-remote", rn, f"refs/heads/{ent['branch']}"], cwd=repo, timeout=60)
        if rc != 0 or not out.split() or out.split()[0] != head:
            bad.append(f"{rn}: ls-remote uyuşmadı")
    return "HATA: " + ", ".join(bad) if bad else f"yedeklendi ({npaths} dosya), {len(remotes)} remote doğrulandı"


def run_backup(root: str, apply: bool, only: List[str]) -> Tuple[List[Dict[str, Any]], int]:
    ents: List[Dict[str, Any]] = []
    try:
        names = sorted(os.listdir(root))
    except OSError:
        names = []
    for n in names:
        memdir = os.path.join(root, n, "memory")
        if not os.path.isdir(memdir):
            continue
        ent = plan_one(memdir)
        if only and not ({ent.get("name", ""), ent["proj"]} & set(only)):
            continue
        if apply and ent["status"] == "ok":
            ent["result"] = apply_one(ent)
        ents.append(ent)
    failed = sum(1 for e in ents if str(e.get("result", "")).startswith("HATA"))
    return ents, failed


def render(ents: List[Dict[str, Any]], apply: bool) -> str:
    out = [f"memory-backup ({'APPLY' if apply else 'DRY-RUN: hiçbir şey yazılmadı'})", ""]
    for e in ents:
        label = e.get("name") or e["proj"]
        if e["status"] == "ok":
            n = len(e.get("changed") or [])
            note = e.get("result") or f"{n} dosya değişecek" + (", README" if e.get("readme_changed") else "")
            out.append(f"  OK    {label:30s} {note}")
        else:
            out.append(f"  ATLA  {label:30s} {e['reason']}")
    if not ents:
        out.append("  (hafıza dizini bulunamadı)")
    ask = [e for e in ents if e["reason"].startswith("sahibe sor")]
    if ask:
        out += ["", "Sahibe sor: " + ", ".join(e.get("name") or e["proj"] for e in ask)]
    return "\n".join(out)


def register(sub):
    p = sub.add_parser("memory-backup", help="Claude hafızasını (~/.claude/projects/*/memory) private proje reposuna yedekle (varsayılan dry-run)")
    p.add_argument("--apply", action="store_true", help="gerçekten yaz/commit/push (yoksa yalnız plan)")
    p.add_argument("--dry-run", action="store_true", help="varsayılan; plan tablosu (--apply ile birlikte verilirse --apply kazanmaz)")
    p.add_argument("--only", default="", metavar="AD,AD", help="yalnız bu repo/proje adları")
    p.add_argument("--mark-public", default="", metavar="AD[=PRV_AD]", dest="mark_public",
                   help="projeyi 'ileride public olacak' işaretle (hafızası -prv'ye gider); roster adı, isteğe bağlı özel -prv adı")
    p.add_argument("--unmark-public", default="", metavar="AD", dest="unmark_public", help="işareti kaldır")
    p.add_argument("--legacy-repo", action="store_true", dest="legacy_repo",
                   help="ESKİ kip: hafızayı projenin ANA reposuna commit'ler (13 Kas kararıyla artık varsayılan DEĞİL, -prv kipi varsayılan)")
    p.set_defaults(func=run)


def run(args) -> int:
    mk, um = getattr(args, "mark_public", ""), getattr(args, "unmark_public", "")
    if mk or um:
        from ..settings import save_settings
        if mk:
            nm, _, prv = mk.partition("=")
            save_settings({"memory_prv_public": {nm.strip(): (prv.strip() or "on")}})
            print(f"işaretlendi: {nm.strip()} (public olacak" + (f", -prv adı {prv.strip()}" if prv.strip() else "") + ")")
        if um:
            save_settings({"memory_prv_public": {um.strip(): ""}})
            print(f"işaret kaldırıldı: {um.strip()}")
        return 0
    apply = bool(getattr(args, "apply", False)) and not getattr(args, "dry_run", False)
    only = [x.strip() for x in (getattr(args, "only", "") or "").split(",") if x.strip()]
    if getattr(args, "legacy_repo", False):
        ents, failed = run_backup(PROJECTS_ROOT, apply, only)
        print(render(ents, apply))
        return 1 if failed else 0
    ents, failed = run_prv(PROJECTS_ROOT, apply, only)
    print(render_prv(ents, apply))
    return 1 if failed else 0


# ───────────────────────── -prv kipi (13 Kas 2026, sahip kararı: HAFIZA -> -prv GENEL KURALI) ─────────────────────────
# Kayıtlı (roster) HER projenin Claude hafızası, repo public/private fark etmeksizin KİŞİSEL private `<ad>-prv` reposuna gider
# (claudeops düzeni: `~/.<ad>-docs.git` + paylaşımlı work-tree = proje dizini, yalnız açık yolla add, iki remote). Ana repoya
# GİRMEZ (`.git/info/exclude` `/memory/`); eski araç ana repoya commit'lediyse `git rm --cached` (geçmiş kalır). Şirket remote'lu
# projelerde şirket reposuna ASLA yazılmaz (yalnız kişisel -prv). `-prv` yoksa oluşturulur (private, GitHub+GitLab).
OWNER = "mfyuce"
ROSTER_TSV = os.path.join(os.path.expanduser("~"), ".claude", "claudeops", "roster.tsv")
CREATED_LOG = os.path.join(os.path.expanduser("~"), ".claude", "claudeops", "memory-prv-created.log")
PRV_README = """# Claude hafıza yedeği ({name})

Bu dizin Claude'un bu projeye ait hafıza dosyalarının (`*.md`) YEDEĞİDİR; `py/cops memory-backup --apply` yazar.
Asıl yol (kaynak): `{src}`

Geri yükleme: `mkdir -p "{src}" && cp memory/*.md "{src}/"` (README.md hariç). Sır içermez (yedekleme öncesi taranır).
"""


def roster_cwds(path: Optional[str] = None) -> Dict[str, str]:
    """roster.tsv: realpath(cwd) -> ad. Bozuk/eksik dosya = boş."""
    res: Dict[str, str] = {}
    try:
        with open(path or ROSTER_TSV, encoding="utf-8") as f:
            for ln in f:
                if ln.startswith("#") or not ln.strip():
                    continue
                parts = ln.rstrip("\n").split("\t")
                if len(parts) >= 2 and parts[1].strip():
                    res[os.path.realpath(os.path.expanduser(parts[1].strip()))] = parts[0].strip()
    except OSError:
        pass
    return res


GITLAB_ONLY = {"iggy"}      # sahip kuralı (hafıza feedback-prv-repos-push-free): iggy -prv YALNIZ GitLab, GitHub'a asla


def slug(name: str) -> str:
    """Repo/gitdir adı için güvenli ad: boşluk ve alışılmadık karakterler `-`."""
    return re.sub(r"[^A-Za-z0-9._-]+", "-", name).strip("-") or "proje"


def targets_for(name: str) -> Tuple[str, ...]:
    return ("gitlab",) if name in GITLAB_ONLY else ("origin", "gitlab")


def gitdir_of(name: str) -> str:
    return os.path.join(os.path.expanduser("~"), f".{name}-docs.git")


def _rollback_copies(run: Any, repo: str, paths: List[str]) -> None:
    """add/commit düştüyse kopyalanan dosyaları geri al: yoksa sonraki koşu hedefi kaynakla aynı görüp "değişiklik yok" der ve
    o sürüm hiç commit'lenmezdi (R4-3). Takipli dosya HEAD'e döner, takipsiz olan silinir."""
    for rel in paths:
        rc, _ = run(["checkout", "--", rel])
        if rc != 0:
            try:
                os.remove(os.path.join(repo, rel))
            except OSError:
                pass


def _g(gitdir: str, *args: str, cwd: Optional[str] = None, timeout: int = 120) -> Tuple[int, str]:
    return _run(["git", f"--git-dir={gitdir}", *args], cwd=cwd, timeout=timeout)


def _prv_dirty(gitdir: str, repo: str, names) -> List[str]:
    """-prv'nin HEAD'inde çalışma ağacındaki haliyle bulunmayan hafıza yolları (yeni/değişmiş, önceki koşuda commit'lenememiş dahil).
    Yalnız hafıza dizinindeki adlar ve bizim README."""
    dest = os.path.join(repo, "memory")
    paths = [f"memory/{f}" for f in sorted(names) if os.path.isfile(os.path.join(dest, f))]
    try:
        with open(os.path.join(dest, "README.md"), encoding="utf-8", errors="replace") as fh:
            if _is_our_readme(fh.read()):
                paths.append("memory/README.md")
    except OSError:
        pass
    if not paths:
        return []
    rc, out = _g(gitdir, "ls-tree", "-r", "-z", "--name-only", "HEAD", "--", "memory", cwd=repo)
    if rc != 0:                     # henüz hiç commit yok
        return paths
    have = set(out.split("\0"))
    rc, out = _g(gitdir, "diff", "--name-only", "-z", "HEAD", "--", *paths, cwd=repo)
    diff = set(out.split("\0")) if rc == 0 else set(paths)
    return [x for x in paths if x not in have or x in diff]


def _prv_behind(gitdir: str, repo: str, remotes, head: str) -> List[str]:
    """HEAD'i içermeyen (ya da okunamayan) -prv uzakları: gerçek uzak ref'e bakılır, yerel izleme ref'ine değil."""
    out: List[str] = []
    for rn in remotes:
        rc, ls = _g(gitdir, "ls-remote", rn, "refs/heads/main", cwd=repo, timeout=60)
        sha = ls.split()[0] if rc == 0 and ls.split() else ""
        if sha == head:
            continue
        # uzak ileride olabilir (başka makine itmiş): HEAD onun atasıysa itilecek bir şey yok
        if sha and _g(gitdir, "fetch", "-q", rn, "refs/heads/main", cwd=repo)[0] == 0 \
                and _g(gitdir, "merge-base", "--is-ancestor", head, sha, cwd=repo)[0] == 0:
            continue
        out.append(rn)
    return out


def _merge_prv_remote(gd: str, rn: str, repo: str) -> str:
    """Uzak main ileride/ayrıksa HEAD'e birleştirir (rebase/force YOK). "" = push edilebilir, dolu = neden elle gerekiyor.
    -prv deposu TODO.md gibi canlı notları da tutar: uzaktaki değişiklik `memory/` dışına taşıyorsa çalışma ağacına dokunulmaz."""
    rc, _ = _g(gd, "fetch", "-q", rn, "main", cwd=repo, timeout=120)
    if rc != 0:                     # uzak dal yok/erişilemiyor: push kendi başına sonucu söyler
        return ""
    rc, out = _g(gd, "rev-parse", "-q", "--verify", "FETCH_HEAD", cwd=repo)
    tip = out.strip()
    if rc != 0 or not tip:
        return ""
    rc, _ = _g(gd, "merge-base", "--is-ancestor", tip, "HEAD", cwd=repo)
    if rc != 1:
        return ""
    rc, base = _g(gd, "merge-base", "HEAD", tip, cwd=repo)
    if rc != 0 or not base.strip():
        return "uzak ileride, elle birleştir (ortak geçmiş yok)"
    rc, names = _g(gd, "diff", "--name-only", "--no-renames", "-z", base.strip(), tip, cwd=repo)
    if rc != 0 or any(n and not n.startswith("memory/") for n in names.split("\0")):
        return "uzak ileride, elle birleştir (memory/ dışında değişiklik var)"
    rc, _ = _g(gd, "merge", "-q", "--no-edit", tip, cwd=repo)
    if rc != 0:
        if _g(gd, "rev-parse", "-q", "--verify", "MERGE_HEAD", cwd=repo)[0] == 0:
            _g(gd, "merge", "--abort", cwd=repo)
        return "uzak ileride, elle birleştir (merge yapılamadı)"
    return ""


UNTRACK_MSG = "chore: Claude hafızası artık -prv reposunda (git rm --cached; geçmiş kalır)"


def _untrack_commit(repo: str, rng: str) -> str:
    """`rng` içindeki en yeni "hafıza repodan çıkarıldı" commit'i; yoksa ya da aralık çözülemezse ""."""
    rc, out = _run(["git", "log", "-1", "--format=%H", "--fixed-strings", f"--grep={UNTRACK_MSG}", rng, "--"], cwd=repo)
    return out.strip() if rc == 0 else ""


def _untrack_unpushed(repo: str, remotes) -> bool:
    """Çıkarma commit'i yerelde olup bir uzağın (yerel izleme ref'ine göre) almadığı durum var mı. Ağsız; kesin karar itmeden önce."""
    rc, br = _run(["git", "symbolic-ref", "--short", "-q", "HEAD"], cwd=repo)
    if rc != 0 or not _untrack_commit(repo, "HEAD"):
        return False
    return any(_run(["git", "rev-parse", "-q", "--verify", f"refs/remotes/{rn}/{br.strip()}"], cwd=repo)[0] != 0
               or _untrack_commit(repo, f"refs/remotes/{rn}/{br.strip()}..HEAD") for rn in remotes)


def _push_untrack(repo: str, remotes) -> List[str]:
    """Çıkarma commit'ini (daha sonraki yerel commit'leri DEĞİL) almamış uzaklara iter. Dönüş: hâlâ hafızayı gösteren uzaklar."""
    rc, br = _run(["git", "symbolic-ref", "--short", "-q", "HEAD"], cwd=repo)
    if rc != 0:
        return ["detached HEAD"]
    ref = f"refs/heads/{br.strip()}"
    bad: List[str] = []
    for rn in remotes:
        rc, ls = _run(["git", "ls-remote", rn, ref], cwd=repo, timeout=60)
        if rc == 0 and not ls.split():                  # dal uzakta hiç yok: orada hafıza da yok, yerel dalı yayımlama
            continue
        if rc != 0 or _run(["git", "fetch", "-q", rn, ref], cwd=repo, timeout=120)[0] != 0:
            bad.append(f"{rn}: okunamadı")
            continue
        sha = _untrack_commit(repo, "FETCH_HEAD..HEAD")
        if sha and _run(["git", "push", rn, f"{sha}:{ref}"], cwd=repo, timeout=120)[0] != 0:
            bad.append(f"{rn}: push")
    return bad


def _remote_repo_exists(kind: str, name: str) -> Optional[bool]:
    """True/False; sorgu başarısızsa None (belirsiz: oluşturma denemez, rapor edilir)."""
    if kind == "github":
        rc, out = _run(["gh", "repo", "view", f"{OWNER}/{name}", "--json", "name"])
    else:
        rc, out = _run(["glab", "repo", "view", f"{OWNER}/{name}", "-F", "json"])
    if rc == 0 and out.strip():
        return True
    rc2, out2 = _run(["gh", "api", "user", "-q", ".login"]) if kind == "github" else _run(["glab", "api", "user"])
    return False if rc2 == 0 and out2.strip() else None


def _is_our_readme(text: str) -> bool:
    """`memory/README.md` bu aracın yazdığı mı (`README_TEXT` / `PRV_README` başlığı)."""
    return text.lstrip().startswith("# Claude hafıza yedeği")


BACKUP_MSG = "chore(memory): Claude hafıza yedeği"


def _is_deleted_copy(repo: str, path: str) -> bool:
    """Hafıza dizininden silinmiş bir dosyanın eski kopyası mı: üst düzey `.md` ve ona dokunan HER commit bu aracın yedek commit'i."""
    if not path.endswith(".md") or "/" in path[len("memory/"):]:
        return False
    rc, out = _run(["git", "log", "--format=%s", "HEAD", "--", f":(literal){path}"], cwd=repo)
    subjects = out.splitlines() if rc == 0 else []
    return bool(subjects) and all(s == BACKUP_MSG for s in subjects)


def _foreign_tracked(repo: str, tracked: List[str], names) -> List[str]:
    """Ana repoda izlenen `memory/` yollarından hafıza kopyası OLMAYANLAR: hafıza dizininde adı geçen `.md`ler, kaynağı sonradan
    silinmiş yedek kopyaları (`_is_deleted_copy`) ve bizim README kopyadır. Biri bile yabancıysa klasör projenin kendi kaynağıdır."""
    out: List[str] = []
    for path in tracked:
        rel = path[len("memory/"):]
        if rel in names:
            continue
        if rel == "README.md":
            rc, txt = _run(["git", "show", ":memory/README.md"], cwd=repo)
            if rc == 0 and _is_our_readme(txt):
                continue
        if _is_deleted_copy(repo, path):
            continue
        out.append(path)
    return out


def plan_prv(memdir: str, roster: Dict[str, str], marks: Optional[Dict[str, str]] = None) -> Dict[str, Any]:
    """Salt-okunur planlama. `status`: ok | skip | remote; `actions`: yapılacaklar (sıralı, insan okunur)."""
    projdir = os.path.dirname(memdir)
    ent: Dict[str, Any] = {"proj": os.path.basename(projdir), "memdir": memdir, "status": "skip", "reason": "", "actions": []}
    cwd = read_cwd(projdir)
    if not cwd:
        ent["reason"] = "cwd bulunamadı"
        return ent
    ent["cwd"] = cwd
    rcwd = os.path.realpath(cwd)
    if rcwd not in roster:
        ent["reason"] = "roster dışı"
        return ent
    ent["roster_name"] = roster[rcwd]
    if not os.path.isdir(cwd):
        ent["status"], ent["reason"] = "remote", "uzak proje (dizin bu makinede yok): hafıza oradaki ~/.claude/projects altında"
        return ent
    texts, _ = changed_files(memdir, os.path.join(cwd, "memory"))
    if not texts:
        ent["reason"] = "kaynak boş"
        return ent
    rc, top = _run(["git", "rev-parse", "--show-toplevel"], cwd=cwd)
    has_repo = rc == 0 and bool(top.strip())
    marks = public_marks() if marks is None else marks
    mark = marks.get(ent["roster_name"])
    flagged = mark is not None
    ent["flagged"] = flagged
    if not flagged:
        # Sahip kuralı (13 Kas revizyonu): -prv YALNIZ public repolar ve "public olacak" işaretliler için; private repoda hafıza
        # o repoda kalabilir, DOKUNULMAZ (ne kopya, ne untrack, ne repo oluşturma).
        vis: List[str] = []
        if has_repo:
            for rn, url in remotes_of(rcwd).items():
                pr = parse_remote(url)
                if pr is None:
                    vis.append("private")           # şirket içi/bilinmeyen host: şirket reposu, hafıza ona yazılmaz, dokunulmaz
                else:
                    vis.append(visibility_of(*pr) or "belirsiz")
        if "belirsiz" in vis:
            ent["reason"] = "görünürlük doğrulanamadı (gh/glab): sahibe bildir"
            return ent
        if "public" not in vis:
            ent["status"], ent["reason"] = "private", "private/yerel repo: -prv gerekmez, hafıza repoda kalır (dokunulmaz)"
            return ent
        ent["why"] = "public repo"
    else:
        ent["why"] = "public olacak işareti"
    hits = scan_secrets(texts)
    if hits:
        ent["reason"] = "sır taraması: " + "; ".join(hits) + " (sahibe bildir)"
        return ent
    name = slug(os.path.basename(rcwd))
    if flagged and mark not in ("", "on"):
        name = slug(mark[:-4] if mark.endswith("-prv") else mark)       # özel -prv adı (ad çakışmasını önler, ör. mecdtfl)
    elif flagged and name in ("v1", "v2"):
        name = slug(ent["roster_name"])
    if has_repo and os.path.realpath(top.strip()) != rcwd:
        ent["reason"] = "cwd repo kökü değil (üst repo var): sahibe bildir"
        return ent
    ent.update(name=name, repo=rcwd, has_repo=has_repo, prv=f"{name}-prv", gitdir=gitdir_of(name), targets=targets_for(name))
    acts: List[str] = []
    company = False
    if has_repo:
        rems = remotes_of(rcwd)
        ent["remotes"] = rems
        company = any(parse_remote(u) is None for u in rems.values())
        ent["company"] = company
        exc = os.path.join(rcwd, ".git", "info", "exclude")
        try:
            excluded = any(ln.strip() in ("/memory/", "/memory", "memory/") for ln in open(exc, encoding="utf-8"))
        except OSError:
            excluded = False
        if not excluded:
            acts.append("exclude /memory/")
        rc, tracked = _run(["git", "ls-files", "-z", "--", "memory"], cwd=rcwd)
        ent["tracked"] = [x for x in tracked.split("\0") if x] if rc == 0 else []
        foreign = _foreign_tracked(rcwd, ent["tracked"], texts)
        if foreign:         # repodan çıkarma, exclude ve kopyalama projenin kendi dosyalarına zarar verir: hiçbirini yapma
            ent["reason"] = (f"ana repodaki memory/ hafıza kopyası değil ({len(foreign)} yabancı dosya: {', '.join(foreign[:3])}): "
                             "dokunulmadı, sahibe bildir")
            ent["foreign"] = foreign
            return ent
        if ent["tracked"]:
            acts.append(f"git rm --cached memory ({len(ent['tracked'])} dosya; geçmiş kalır" + (", ŞİRKET repo: itme YOK" if company else ", push") + ")")
        elif not company and _untrack_unpushed(rcwd, rems):
            ent["untrack_unpushed"] = True
            acts.append("önceki koşuda itilememiş untrack commit'i -> push")
    gd = ent["gitdir"]
    if os.path.isdir(gd):
        rc, wt = _g(gd, "config", "core.worktree")
        if rc != 0 or os.path.realpath(wt.strip()) != rcwd:
            ent["reason"] = f"{gd} başka bir work-tree'ye bağlı: sahibe bildir"
            return ent
        rc, rem = _g(gd, "remote")
        if not set(ent["targets"]) <= set(rem.split()):
            ent["reason"] = f"{gd} gerekli remote'lara ({'+'.join(ent['targets'])}) sahip değil: sahibe bildir"
            return ent
        ent["prv_state"] = "var"
    else:
        ent["prv_state"] = "yeni"
        acts.append(f"gitdir {gd}")
        for kind in [k for k in ("github", "gitlab") if not (k == "github" and "origin" not in ent["targets"])]:
            ex = _remote_repo_exists(kind, ent["prv"])
            if ex is None:
                ent["reason"] = f"{kind} oturumu/durumu doğrulanamadı (oluşturma denenmez)"
                return ent
            acts.append(f"{kind} {OWNER}/{ent['prv']} " + ("mevcut: remote ekle" if ex else "OLUŞTUR (private)"))
            ent.setdefault("creates", []).append((kind, ent["prv"], ex))
    dest = os.path.join(rcwd, "memory")
    texts, changed = changed_files(memdir, dest)
    ent["changed"], ent["names"] = changed, sorted(texts)
    ent["readme_changed"] = not os.path.isfile(os.path.join(dest, "README.md"))
    if changed or ent["readme_changed"]:
        acts.append(f"{len(changed)} dosya" + (" + README" if ent["readme_changed"] else "") + " -> commit + push (iki remote)")
    if ent["prv_state"] == "var":
        left = [x for x in _prv_dirty(gd, rcwd, texts) if x[len("memory/"):] not in changed]
        if left:
            acts.append(f"önceki koşudan commit'lenmemiş {len(left)} dosya -> commit + push")
        if any(_g(gd, "rev-list", "--count", f"{rn}/main..HEAD", cwd=rcwd)[1].strip() not in ("0", "") for rn in ent["targets"]):
            acts.append("önceki koşudan itilmemiş commit -> push")
    ent["actions"] = acts
    ent["status"] = "ok"
    return ent


def apply_prv(ent: Dict[str, Any]) -> str:
    """Planı uygular. Sonuç metni; hata `HATA:` ile başlar. Yalnız açık yollar `add` edilir (asla -A)."""
    repo = ent["repo"]
    msgs: List[str] = []
    main_bad: List[str] = []        # hafızayı hâlâ gösteren ana repo uzakları: yedek yine alınır, sonuç HATA olur
    if ent.get("has_repo"):
        exc_dir = os.path.join(repo, ".git", "info")
        if "exclude /memory/" in ent["actions"]:
            os.makedirs(exc_dir, exist_ok=True)
            with open(os.path.join(exc_dir, "exclude"), "a", encoding="utf-8") as f:
                f.write("\n/memory/\n")
        if ent.get("tracked"):
            if not ent.get("company") and _run(["git", "symbolic-ref", "-q", "HEAD"], cwd=repo)[0] != 0:
                return "HATA: ana repo dal üzerinde değil (detached HEAD), untrack yapılmadı (sahibe bildir)"
            rc, staged = _run(["git", "diff", "--cached", "--name-only"], cwd=repo)
            if rc != 0 or staged.strip():       # başkasının hazırladığı değişiklik bu commit'e karışmasın
                return "HATA: ana repoda hazırlanmış (staged) değişiklik var, untrack yapılmadı (sahibe bildir)"
            rc, _ = _run(["git", "rm", "-r", "--cached", "-q", "--", "memory"], cwd=repo)
            if rc != 0:
                return "HATA: git rm --cached"
            rc, _ = _run(["git", "commit", "-m", UNTRACK_MSG], cwd=repo)
            if rc != 0:             # indekste bırakma: sonraki koşu "izlenmiyor" sanıp vazgeçer
                _run(["git", "reset", "-q", "--", "memory"], cwd=repo)
                return "HATA: untrack commit"
            if ent.get("company"):
                msgs.append("şirket repo: untrack commit YEREL, itilmedi (sahibe bildir)")
        if (ent.get("tracked") or ent.get("untrack_unpushed")) and not ent.get("company"):
            main_bad = _push_untrack(repo, ent.get("remotes", {}))
    res = _apply_prv_repo(ent, msgs)
    if main_bad:
        return f"HATA: hafıza ana repodan kaldırıldı ama itilemedi, uzakta hâlâ görünüyor ({', '.join(main_bad)}); -prv: {res}"
    return res


def _apply_prv_repo(ent: Dict[str, Any], msgs: List[str]) -> str:
    """`apply_prv`nin -prv ayağı: gerekirse repo/gitdir oluştur, kopyala, commit, it, doğrula."""
    repo, gd, name = ent["repo"], ent["gitdir"], ent["name"]
    if ent["prv_state"] == "yeni":
        for kind, rname, exists in ent.get("creates", []):
            if not exists:
                argv = (["gh", "repo", "create", f"{OWNER}/{rname}", "--private"] if kind == "github"
                        else ["glab", "repo", "create", rname, "--private"])
                rc, _ = _run(argv, timeout=120)
                if rc != 0:
                    return f"HATA: {kind} repo oluşturulamadı"
                try:
                    os.makedirs(os.path.dirname(CREATED_LOG), exist_ok=True)
                    with open(CREATED_LOG, "a", encoding="utf-8") as f:
                        f.write(f"{time.strftime('%Y-%m-%d %H:%M:%S')} {kind} {OWNER}/{rname}\n")
                except OSError:
                    pass
        rc, _ = _run(["git", "init", "-q", "--bare", "-b", "main", gd])
        if rc != 0:
            return "HATA: git init"
        _g(gd, "config", "core.bare", "false")
        _g(gd, "config", "core.worktree", repo)
        _g(gd, "config", "status.showUntrackedFiles", "no")
        if "origin" in ent["targets"]:
            _g(gd, "remote", "add", "origin", f"git@github.com:{OWNER}/{ent['prv']}.git")
        _g(gd, "remote", "add", "gitlab", f"git@gitlab.com:{OWNER}/{ent['prv']}.git")
        first = ent["targets"][0]
        rc, _ = _g(gd, "fetch", "-q", first, "main", cwd=repo, timeout=120)
        if rc == 0:         # repo zaten vardı ve main'i var: geçmişini koru (mixed reset: çalışma ağacına dokunmaz)
            _g(gd, "reset", "-q", f"{first}/main", cwd=repo)
    dest = os.path.join(repo, "memory")
    os.makedirs(dest, exist_ok=True)
    files = list(ent.get("changed") or [])
    for f in files:
        shutil.copyfile(os.path.join(ent["memdir"], f), os.path.join(dest, f))
    if ent.get("readme_changed"):
        with open(os.path.join(dest, "README.md"), "w", encoding="utf-8") as fh:
            fh.write(PRV_README.format(name=name, src=ent["memdir"]))
    # Neyin gideceğine bu koşuda kopyalanana değil -prv'nin gerçek durumuna bakılır: önceki koşuda add/commit/push düştüyse
    # dosyalar kaynakla aynı görünür ama yedekte yoktur.
    paths = _prv_dirty(gd, repo, ent["names"])
    if paths:
        rc, _ = _g(gd, "add", "--", *paths, cwd=repo)
        if rc != 0:
            return "HATA: git add"
        rc, _ = _g(gd, "commit", "-m", BACKUP_MSG, "--", *paths, cwd=repo)
        if rc != 0:
            return "HATA: git commit"
    rc, head = _g(gd, "rev-parse", "HEAD", cwd=repo)
    head = head.strip()
    if rc != 0 or not head:
        return "HATA: -prv HEAD okunamadı"
    behind = list(ent["targets"]) if paths else _prv_behind(gd, repo, ent["targets"], head)
    if not behind:
        return "değişiklik yok" + ("; " + "; ".join(msgs) if msgs else "")
    if _g(gd, "rev-parse", "-q", "--verify", "MERGE_HEAD", cwd=repo)[0] == 0:
        return "HATA: -prv deposunda yarım kalmış birleştirme var (sahibe bildir)"
    bad, pushable = [], []
    for rn in behind:               # önce hepsi birleştirilir, sonra aynı HEAD hepsine gider
        block = _push_block(lambda *a: _g(gd, *a, cwd=repo), rn)      # yeni ya da var olan -prv: her itmeden önce
        if block:
            bad.append(f"{rn}: itilmedi, {block} (sahibe bildir)")
            continue
        why = _merge_prv_remote(gd, rn, repo)
        if why:
            bad.append(f"{rn}: {why}")
        else:
            pushable.append(rn)
    head = _g(gd, "rev-parse", "HEAD", cwd=repo)[1].strip()
    for rn in pushable:
        rc, _ = _g(gd, "push", rn, "HEAD:refs/heads/main", cwd=repo, timeout=180)
        if rc != 0:
            bad.append(f"{rn}: push")
            continue
        rc, out = _g(gd, "ls-remote", rn, "refs/heads/main", cwd=repo, timeout=60)
        if rc != 0 or not out.split() or out.split()[0] != head:
            bad.append(f"{rn}: ls-remote uyuşmadı")
    if bad:
        return "HATA: " + ", ".join(bad)
    return f"yedeklendi ({len(paths)} dosya, {len(behind)} remote doğrulandı)" + ("; " + "; ".join(msgs) if msgs else "")


def run_prv(root: str, apply: bool, only: List[str], roster: Optional[Dict[str, str]] = None, marks: Optional[Dict[str, str]] = None) -> Tuple[List[Dict[str, Any]], int]:
    roster = roster_cwds() if roster is None else roster
    ents: List[Dict[str, Any]] = []
    try:
        names = sorted(os.listdir(root))
    except OSError:
        names = []
    seen: set = set()
    names_seen: Dict[str, str] = {}
    for n in names:
        memdir = os.path.join(root, n, "memory")
        if not os.path.isdir(memdir):
            continue
        ent = plan_prv(memdir, roster, marks)
        if ent.get("repo") in seen:         # aynı cwd'ye giden birden çok proje dizini: ilki
            continue
        if ent["status"] == "ok" and ent["name"] in names_seen:
            ent["status"], ent["reason"], ent["actions"] = "skip", f"ad çakışması: '{ent['name']}' başka bir projede de var ({names_seen[ent['name']]}); sahibe bildir", []
        elif ent["status"] == "ok":
            names_seen[ent["name"]] = ent["repo"]
        if only and not ({ent.get("name", ""), ent["proj"], ent.get("roster_name", "")} & set(only)):
            continue
        if ent.get("repo"):
            seen.add(ent["repo"])
        if apply and ent["status"] == "ok":
            ent["result"] = apply_prv(ent)
        ents.append(ent)
    failed = sum(1 for e in ents if str(e.get("result", "")).startswith("HATA"))
    return ents, failed


def render_prv(ents: List[Dict[str, Any]], apply: bool) -> str:
    out = [f"memory-backup -prv kipi ({'APPLY' if apply else 'DRY-RUN: hiçbir şey yazılmadı, hiçbir repo oluşturulmadı'})", ""]
    ok = [e for e in ents if e["status"] == "ok"]
    priv = [e for e in ents if e["status"] == "private"]
    out.append(f"{'PROJE':28s} {'PRV':10s} {'NEDEN':18s} {'REMOTE':8s} PLAN")
    for e in ok:
        plan = e.get("result") or ("; ".join(e["actions"]) or "değişiklik yok")
        out.append(f"{e['name']:28s} {e['prv_state']:10s} {e.get('why',''):18s} {'ŞİRKET' if e.get('company') else 'kişisel':8s} {plan}")
    if priv:
        out += ["", f"DOKUNULMAYAN private/yerel repolar ({len(priv)}): " + ", ".join(sorted((e.get('roster_name') or e['proj']) for e in priv))]
    rest = [e for e in ents if e["status"] not in ("ok", "private")]
    if rest:
        out += ["", "ATLANAN / BİLDİRİLECEK:"]
        for e in rest:
            out.append(f"  {(e.get('roster_name') or e['proj'])[:60]:60s} {e['reason']}")
    created = [(k, n) for e in ok for (k, n, ex) in e.get("creates", []) if not ex]
    if created:
        out += ["", f"OLUŞTURULACAK repo sayısı: {len(created)} (" + ", ".join(sorted({n for _, n in created})) + ")"]
    return "\n".join(out)
