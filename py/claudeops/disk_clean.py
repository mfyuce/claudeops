"""Periyodik GÜVENLİ disk temizliği (çekirdek/OSS; enterprise import YOK). Sahip kararı 20 Kas: yalnız şunlar otomatik:
  1. cargo target: ~/.cargo-target* ve proje `target/` dizinleri, >N gün (14) hiçbir dosyası değişmemiş VE cargo/rustc çalışmıyorken;
  2. `docker builder prune` (paylaşımlı hostta varsayılan KAPALI: ortak daemon, başkasının önbelleğini siler);
  3. /tmp/claude-<kendi uid> altında eski scratchpad: >N gün (3) dokunulmamış, hiçbir süreç içinde çalışmıyor/dosya tutmuyor
     ve canlı bir claude oturumuna ait değil.
Süreç/derleyici/oturum denetimi silmeden hemen önce YİNELENİR; belirsizlikte (okunamayan süreç, bilinmeyen oturum) SİLİNMEZ.
Yalnız KENDİ uid'inin dosyaları, sembolik bağlar izlenmez/silinmez; korunan yollar (`_protected`) hiç silinmez.
`mode=dry`: yalnız hesapla ve günlüğe yaz. Her koşu
`disk_cleanup.jsonl`'e bir satır (aday, bayt, silinen) bırakır; sonuç periodic durumunda ve /api/status'ta görünür."""
import functools
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import time
from typing import Any, Dict, List, Optional, Set, Tuple

from .paths import CLAUDEOPS_DIR
from .periodic import _switch, _used_pct

LOG = os.path.join(CLAUDEOPS_DIR, "disk_cleanup.jsonl")
_COMPILERS = ("cargo", "rustc")
_SKIP_DIRS = {".git", "node_modules", "target", ".venv", "venv", "__pycache__", ".cache"}
_PROTECTED_NAMES = {"ulaksec", "huggingface"}      # Rust `disk_clean.rs` PROTECTED_NAMES ile aynı
# Kendi uid'imizde olup /proc bağları bilerek okunamayan (non-dumpable) sistem süreçleri: target/scratch tutmazlar. Bunların
# DIŞINDA okunamayan bir süreç "ne tuttuğu bilinmiyor" demektir ve silmeyi durdurur.
_OPAQUE_OK = {"(sd-pam)", "ssh-agent", "gpg-agent"}
_SID_RE = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", re.I)
_TAG_RE = re.compile(r"[0-9]{12}")


def uid() -> int:
    return os.getuid()


def compilers_running(proc: str = "/proc") -> bool:
    """cargo/rustc (kendi uid'imizin değil, HERHANGİ bir kullanıcının) çalışıyor mu: ortak target'ı kullanıyor olabilir."""
    try:
        pids = [p for p in os.listdir(proc) if p.isdigit()]
    except OSError:
        return True            # okunamıyorsa güvenli taraf: çalışıyor say
    for p in pids:
        try:
            with open(f"{proc}/{p}/comm", encoding="utf-8", errors="replace") as f:
                if f.read().strip() in _COMPILERS:
                    return True
        except OSError:
            continue
    return False


def _stamp(st: os.stat_result) -> float:
    """Dosyanın buraya geldiği ya da son değiştiği an. mtime tek başına yetmez: `cp -p`, `tar x`, `rsync -a` eski mtime'ı korur."""
    return max(st.st_mtime, st.st_ctime)


def tree_info(path: str, newer_than: Optional[float] = None) -> Tuple[int, float, bool]:
    """(toplam bayt, en yeni `_stamp`, sahip_hepsi_bizim). `newer_than` verilirse o zamandan yeni dosya görülür görülmez erken çıkar
    (boyut kısmi olur; çağıran zaten reddedecek). Sembolik bağlar izlenmez."""
    total, newest, ours = 0, 0.0, True
    me = uid()
    stack = [path]
    while stack:
        d = stack.pop()
        try:
            with os.scandir(d) as it:
                for e in it:
                    try:
                        st = e.stat(follow_symlinks=False)
                    except OSError:
                        continue
                    if st.st_uid != me:
                        ours = False
                    total += st.st_size
                    if e.is_dir(follow_symlinks=False):
                        stack.append(e.path)       # dizin mtime'ı yaş ölçüsü DEĞİL (içerik değişince/oluşunca güncellenir): yalnız dosyalar
                        continue
                    newest = max(newest, _stamp(st))
                    if newer_than is not None and newest > newer_than:
                        return total, newest, ours
        except OSError:
            continue
    if newest == 0.0:                  # hiç dosya yok: kökün kendisi
        try:
            newest = _stamp(os.lstat(path))
        except OSError:
            pass
    return total, newest, ours


def _protected(path: str) -> bool:
    """Hiç silinmeyecek yol: `~/.cache` altı ya da adında korunan bir bileşen olan (bağ üzerinden gelinse de)."""
    cache = os.path.join(os.path.expanduser("~"), ".cache")
    return any(_PROTECTED_NAMES & set(p.split(os.sep)) or _inside(p, c)
               for p, c in ((os.path.abspath(path), cache), (os.path.realpath(path), os.path.realpath(cache))))


def _inside(path: str, root: str) -> bool:
    """`path`, `root`un kendisi ya da altında mı (metin olarak; bağ çözülmez)."""
    return (path + os.sep).startswith(root.rstrip(os.sep) + os.sep)


def _held_paths(proc: str = "/proc") -> Optional[Set[str]]:
    """Kendi uid'imizin süreçlerinin tuttuğu yollar: cwd, exe, açık dosyalar ve mmap'li dosyalar (`maps`: fd'si kapalı `.so`).
    None = belirsiz (/proc ya da bir sürecimiz okunamadı): çağıran silmemeli. Bu sırada ölen süreç atlanır."""
    me = uid()
    out: Set[str] = set()
    try:
        pids = [p for p in os.listdir(proc) if p.isdigit()]
    except OSError:
        return None
    for p in pids:
        d = f"{proc}/{p}"
        try:
            if os.stat(d).st_uid != me:
                continue
        except OSError:
            continue
        try:
            for name in ("cwd", "exe"):
                _add_link(out, f"{d}/{name}")
            try:
                fds = os.listdir(f"{d}/fd")
            except (FileNotFoundError, ProcessLookupError):
                fds = []
            for fd in fds:
                _add_link(out, f"{d}/fd/{fd}")
            try:
                with open(f"{d}/maps", encoding="utf-8", errors="surrogateescape") as f:
                    for line in f:
                        parts = line.rstrip("\n").split(None, 5)
                        if len(parts) == 6 and parts[5].startswith("/"):
                            _add_path(out, parts[5])
            except (FileNotFoundError, ProcessLookupError):
                pass
        except OSError:
            try:
                with open(f"{d}/comm", encoding="utf-8", errors="replace") as f:
                    if f.read().strip() in _OPAQUE_OK:
                        continue
            except (FileNotFoundError, ProcessLookupError):
                continue                       # bu arada öldü
            except OSError:
                pass
            return None
    return out


def _add_link(out: Set[str], link: str) -> None:
    try:
        _add_path(out, os.readlink(link))
    except (FileNotFoundError, ProcessLookupError):
        pass


def _add_path(out: Set[str], path: str) -> None:
    """Silinmiş/yeniden derlenmiş ikiliye çekirdek " (deleted)" ekler: ekli ve eksiz hali birlikte tutulur, yol yine kullanımdadır."""
    out.add(path)
    if path.endswith(" (deleted)"):
        out.add(path[:-len(" (deleted)")])


def _under(path: str, refs: Set[str]) -> bool:
    real = os.path.realpath(path)
    return any(_inside(t, real) for t in refs)


def _held_by_process(path: str, proc: str = "/proc") -> bool:
    """Kendi uid'imizin bir süreci cwd/exe/açık dosya/mmap ile `path` altında mı. Belirsizse True."""
    refs = _held_paths(proc)
    return refs is None or _under(path, refs)


def live_session_ids(sess_dir: Optional[str] = None, proc: str = "/proc") -> Optional[Set[str]]:
    """Canlı claude oturumlarının kimlikleri; None = belirsiz (tarama düştü, kayıt okunamadı ya da oturumun kimliği bilinmiyor).
    `find_sessions` bg oturumunu ön yüze katlarken ön yüzün kendi sid'ini bırakır ve adsız kaydı atlar: pid kayıtları da okunur."""
    try:
        from . import discovery
        found = [s.sid for s in discovery.find_sessions(measure_cpu=False) if s.cli == "claude"]
    except Exception:
        return None
    d = sess_dir or os.path.expanduser("~/.claude/sessions")
    try:
        names = os.listdir(d)
    except FileNotFoundError:
        names = []
    except OSError:
        return None
    for n in names:
        if not n.endswith(".json"):
            continue
        try:
            with open(os.path.join(d, n), encoding="utf-8") as f:
                rec = json.load(f)
            if os.path.exists(f"{proc}/{int(rec['pid'])}"):
                found.append(rec.get("sessionId"))
        except FileNotFoundError:
            continue                           # oturum bu arada kapandı
        except (OSError, ValueError, TypeError, KeyError, AttributeError, OverflowError):
            return None
    if not all(isinstance(x, str) and x for x in found):
        return None
    return {str(x).lower() for x in found}


def scratch_tag(sid: str) -> str:
    """Claude Code'un `/tmp/claude-<uid>/s/<12 hane>` dizin adı: sha256(oturum kimliği)'nin ilk 8 baytı (big-endian) mod 10^12.
    Belgelenmemiş; 2.1.355'te transkriptlerin `scratchpadDirectory` alanıyla doğrulandı (2933 kayıt, uymayan yok)."""
    return f"{int.from_bytes(hashlib.sha256(sid.lower().encode()).digest()[:8], 'big') % 10**12:012d}"


def known_scratch_tags(projects: Optional[str] = None) -> Set[str]:
    """Transkripti olan (`~/.claude/projects/<proje>/<oturum>.jsonl`) oturumların dizin adları. Okunamayan proje atlanır: eksik ad
    "sahibi bilinmiyor" demektir, silinmez."""
    root = projects or os.path.expanduser("~/.claude/projects")
    out: Set[str] = set()
    try:
        projs = os.listdir(root)
    except OSError:
        return out
    for proj in projs:
        try:
            names = os.listdir(os.path.join(root, proj))
        except OSError:
            continue
        out.update(scratch_tag(n[:-6]) for n in names if n.endswith(".jsonl") and _SID_RE.fullmatch(n[:-6]))
    return out


def _session_block(path: str, live: Optional[Set[str]], known=known_scratch_tags) -> str:
    """Scratch dizini `path` canlı bir oturumun olabilir mi: engel nedeni ya da "". Adı oturum kimliği olmayan dizin canlı claude
    varken silinmez; tek istisna, adı canlı OLMAYAN bilinen bir oturuma (`known()`) bağlanan `s/<12 hane>`."""
    if live is None:
        return "canlı oturumlar belirlenemedi"
    name = os.path.basename(path)
    if name.lower() in live or name in {scratch_tag(x) for x in live}:
        return "canlı claude oturumunun dizini"
    if not live or _SID_RE.fullmatch(name):
        return ""
    if os.path.basename(os.path.dirname(path)) == "s" and _TAG_RE.fullmatch(name) and name in known():
        return ""
    return "sahibi olan oturum bilinmiyor, canlı claude var"


def _verdict(path: str, newest: float, cutoff: float, ours: bool, idle_days: float, held,
             block: str = "") -> Tuple[bool, str]:
    """(silinebilir mi, değilse neden). `block`: çağıranın kendi engel nedeni."""
    if not ours:
        return False, "başkasının dosyası var"
    if not newest <= cutoff:            # NaN eşik de "eski" saymaz
        return False, f"son {idle_days:g} günde değişmiş"
    if _protected(path):
        return False, "korunan yol"
    if block:
        return False, block
    if held(path):
        return False, "bir süreç kullanıyor"
    return True, ""


def cargo_candidates(roots: List[str], idle_days: float, now: float, held=None) -> List[Dict[str, Any]]:
    """`~/.cargo-target*` (kök listesinde glob önceden açılmış) + kök altında (derinlik<=5) `target/` (yanında Cargo.toml ya da
    CACHEDIR.TAG). Yaş: dizindeki EN YENİ dosya (`_stamp`)."""
    held = held or _held_by_process
    cutoff = now - idle_days * 86400
    found = _find_targets(roots)
    out = []
    for d in found:
        size, newest, ours = tree_info(d, newer_than=cutoff)
        elig, why = _verdict(d, newest, cutoff, ours, idle_days, held)
        out.append({"kind": "cargo", "path": d, "bytes": size, "newest": newest, "idle_days": round((now - newest) / 86400, 1),
                    "eligible": elig, "why": why})
    return out


def _find_targets(roots: List[str]) -> List[str]:
    found: List[str] = []
    for r in roots:
        r = os.path.expanduser(r)
        if not os.path.isdir(r) or os.path.islink(r):
            continue
        base = os.path.basename(r.rstrip(os.sep))
        if base.startswith(".cargo-target"):
            found.append(r)
            continue
        depth0 = r.rstrip(os.sep).count(os.sep)
        for d, dirs, _files in os.walk(r, followlinks=False):
            if d.count(os.sep) - depth0 > 5:
                dirs[:] = []
                continue
            if "target" in dirs:
                td = os.path.join(d, "target")
                if not os.path.islink(td) and (os.path.isfile(os.path.join(td, "CACHEDIR.TAG")) or os.path.isfile(os.path.join(d, "Cargo.toml"))):
                    found.append(td)
            dirs[:] = [x for x in dirs if x not in _SKIP_DIRS and not os.path.islink(os.path.join(d, x))]
    return sorted(set(found))


def _norm(x: str) -> str:
    return x.replace("-", "_")


def _unit_age(fp_dir: str) -> float:
    """Birimin son KULLANIM zamanı: cargo her çağrıda `invoked.timestamp`i dokunur (değişmeyen bağımlılığın artifact mtime'ı
    eski kalır, yaş ölçüsü o OLAMAZ); yoksa parmak izi dizinindeki en yeni dosya."""
    ts = os.path.join(fp_dir, "invoked.timestamp")
    try:
        return os.lstat(ts).st_mtime
    except OSError:
        pass
    newest = 0.0
    try:
        for e in os.scandir(fp_dir):
            try:
                newest = max(newest, e.stat(follow_symlinks=False).st_mtime)
            except OSError:
                continue
    except OSError:
        pass
    return newest or os.lstat(fp_dir).st_mtime


def _path_bytes(p: str) -> int:
    try:
        if os.path.isdir(p) and not os.path.islink(p):
            return tree_info(p)[0]
        return os.lstat(p).st_size
    except OSError:
        return 0


def _profile_dirs(target: str) -> List[str]:
    """`target/<profil>` ve `target/<üçlü>/<profil>`: içinde `.fingerprint` olan dizinler (derinlik <= 2)."""
    out = []
    try:
        for e in os.scandir(target):
            if not e.is_dir(follow_symlinks=False):
                continue
            if os.path.isdir(os.path.join(e.path, ".fingerprint")):
                out.append(e.path)
                continue
            try:
                for e2 in os.scandir(e.path):
                    if e2.is_dir(follow_symlinks=False) and os.path.isdir(os.path.join(e2.path, ".fingerprint")):
                        out.append(e2.path)
            except OSError:
                continue
    except OSError:
        pass
    return sorted(out)


def _unit_keys(path: str) -> Set[str]:
    base = os.path.basename(path).split(".")[0]
    return {_norm(base), _norm(base[3:])} if base.startswith("lib") else {_norm(base)}


def _drop_held(paths: List[str], refs: Optional[Set[str]]) -> List[str]:
    """Bir sürecin tuttuğu yolu, aynı birimin öteki çıktıları ve parmak iziyle birlikte listeden çıkarır. refs None: hiçbiri silinmez."""
    if refs is None:
        return []
    parents = {os.path.realpath(os.path.dirname(p)) for p in paths}      # binlerce yol: önce ilgisiz başvurular elenir
    refs = {t for t in refs if any(_inside(t, d) for d in parents)}
    busy: Set[str] = set()
    for p in paths:
        if _under(p, refs):
            busy |= _unit_keys(p)
    return [p for p in paths if not (_unit_keys(p) & busy)] if busy else paths


def cargo_sweep_candidates(roots: List[str], idle_days: float, now: float) -> List[Dict[str, Any]]:
    """ARTIFACT düzeyi (cargo-sweep benzeri): aktif target'larda her profil için `.fingerprint/<birim>` yaşı `idle_days`ten büyük
    birimlerin parmak izi + deps/build/examples çıktıları. Hedef dizinin tamamı yaşlanmasa da çalışır (her gün kullanılan
    `~/.cargo-target`te biriken eski sürümler). Profil başına TEK aday (`paths` listesi); yalnız kendi uid'imizin dosyaları.
    Bir süreç birimin çıktısını kullanıyorsa yalnız o birim kalır; korunan hedefe hiç bakılmaz."""
    cutoff = now - idle_days * 86400
    me = uid()
    out: List[Dict[str, Any]] = []
    refs = _held_paths()                           # binlerce dosya için süreçler bir kez taranır
    for t in _find_targets(roots):
        if _protected(t):
            continue
        for prof in _profile_dirs(t):
            fp = os.path.join(prof, ".fingerprint")
            stale: List[str] = []
            try:
                entries = [e for e in os.scandir(fp) if e.is_dir(follow_symlinks=False)]
            except OSError:
                continue
            for e in entries:
                try:
                    if e.stat(follow_symlinks=False).st_uid != me:
                        continue
                except OSError:
                    continue
                if _unit_age(e.path) <= cutoff:
                    stale.append(e.name)
            if not stale:
                continue
            want = {_norm(u) for u in stale}
            paths = [os.path.join(fp, u) for u in stale]
            for sub in ("deps", "build", "examples"):
                d = os.path.join(prof, sub)
                try:
                    it = list(os.scandir(d))
                except OSError:
                    continue
                for e in it:
                    base = e.name.split(".")[0]
                    cand = base[3:] if base.startswith("lib") and _norm(base[3:]) in want else base
                    if _norm(cand) in want and not e.is_symlink():
                        paths.append(e.path)
            paths = _drop_held(paths, refs)
            if not paths:
                continue
            out.append({"kind": "cargo_sweep", "path": prof, "paths": paths,
                        "units": sum(os.path.dirname(p) == fp for p in paths),
                        "bytes": sum(_path_bytes(p) for p in paths), "eligible": True, "why": ""})
    return out


def scratch_candidates(idle_days: float, now: float, tmp_root: str = "/tmp", held=None) -> List[Dict[str, Any]]:
    """/tmp/claude-<uid>/<proje>/<oturum> dizinleri: >N gün dokunulmamış, süreç tutmuyor, canlı claude oturumunun değil."""
    held = held or _held_by_process
    live = live_session_ids()
    known = functools.lru_cache(None)(known_scratch_tags)      # tarama başına bir kez, yalnız gerekirse
    root = os.path.join(tmp_root, f"claude-{uid()}")
    cutoff = now - idle_days * 86400
    out: List[Dict[str, Any]] = []
    try:
        st = os.lstat(root)
    except OSError:
        return out
    if os.path.islink(root) or st.st_uid != uid():
        return out
    for proj in sorted(os.listdir(root)):
        pdir = os.path.join(root, proj)
        if os.path.islink(pdir) or not os.path.isdir(pdir):
            continue
        for sess in sorted(os.listdir(pdir)):
            sdir = os.path.join(pdir, sess)
            if os.path.islink(sdir) or not os.path.isdir(sdir):
                continue
            size, newest, ours = tree_info(sdir, newer_than=cutoff)
            elig, why = _verdict(sdir, newest, cutoff, ours, idle_days, held, _session_block(sdir, live, known))
            out.append({"kind": "scratch", "path": sdir, "bytes": size, "newest": newest,
                        "idle_days": round((now - newest) / 86400, 1), "eligible": elig, "why": why})
    return out


def scratch_cargo_candidates(idle_days: float, now: float, tmp_root: str = "/tmp", held=None) -> List[Dict[str, Any]]:
    """/tmp/claude-<uid>/<proje>/<oturum>/scratchpad/<dizin> içinde CACHEDIR.TAG'li cargo derleme dizinleri (oturumların ortak
    target-dir'i DELEN çapraz derleme/profil dizinleri: tgt-*, tprof, bench). Yeniden üretilebilir önbellek: 3 günlük scratch kuralını
    BEKLEMEZ, `idle_days` (varsayılan 1) boşta + süreç tutmuyorsa aday. Oturum dizininin geri kalanına dokunulmaz."""
    held = held or _held_by_process
    root = os.path.join(tmp_root, f"claude-{uid()}")
    cutoff = now - idle_days * 86400
    out: List[Dict[str, Any]] = []
    try:
        st = os.lstat(root)
    except OSError:
        return out
    if os.path.islink(root) or st.st_uid != uid():
        return out
    for proj in sorted(os.listdir(root)):
        pdir = os.path.join(root, proj)
        if os.path.islink(pdir) or not os.path.isdir(pdir):
            continue
        for sess in sorted(os.listdir(pdir)):
            sp = os.path.join(pdir, sess, "scratchpad")
            if os.path.islink(sp) or not os.path.isdir(sp):
                continue
            tagged: List[str] = []
            base_depth = sp.rstrip(os.sep).count(os.sep)
            for dp, dirs, files in os.walk(sp, followlinks=False):
                if "CACHEDIR.TAG" in files and dp != sp:
                    tagged.append(dp)
                    dirs[:] = []                 # etiketli dizinin içine inme
                    continue
                if dp.count(os.sep) - base_depth >= 3:
                    dirs[:] = []
                dirs[:] = [x for x in dirs if not os.path.islink(os.path.join(dp, x))]
            for d in sorted(tagged):
                size, newest, ours = tree_info(d, newer_than=cutoff)
                elig, why = _verdict(d, newest, cutoff, ours, idle_days, held)
                out.append({"kind": "scratch_cargo", "path": d, "bytes": size, "newest": newest,
                            "idle_days": round((now - newest) / 86400, 1), "eligible": elig, "why": why})
    return out


def _remove(path: str) -> Tuple[bool, str]:
    if os.path.islink(path):
        return False, "sembolik bağ"
    if _protected(path):
        return False, "korunan yol"
    try:
        shutil.rmtree(path)
        return True, ""
    except OSError as e:
        return False, f"{e.__class__.__name__}: {e.strerror or e}"[:120]


def _remove_file(path: str) -> Tuple[bool, str]:
    if os.path.islink(path):
        return False, "sembolik bağ"
    if _protected(path):
        return False, "korunan yol"
    try:
        os.unlink(path)
        return True, ""
    except OSError as e:
        return False, f"{e.__class__.__name__}: {e.strerror or e}"[:120]


def docker_prune(apply: bool, until: str = "72h", runner=subprocess.run) -> Dict[str, Any]:
    if not shutil.which("docker"):
        return {"kind": "docker", "ran": False, "why": "docker yok", "bytes": 0}
    if not apply:
        return {"kind": "docker", "ran": False, "why": "kuru çalıştırma", "bytes": 0}
    try:
        r = runner(["docker", "builder", "prune", "-f", "--filter", f"until={until}"], capture_output=True, text=True, timeout=300)
    except (OSError, subprocess.SubprocessError) as e:
        return {"kind": "docker", "ran": False, "why": e.__class__.__name__, "bytes": 0}
    freed = 0
    for line in (r.stdout or "").splitlines():
        if line.lower().startswith("total reclaimed space:"):
            freed = _parse_size(line.split(":", 1)[1].strip())
    return {"kind": "docker", "ran": r.returncode == 0, "why": "" if r.returncode == 0 else (r.stderr or "").strip()[:120], "bytes": freed}


def _parse_size(s: str) -> int:
    units = {"B": 1, "KB": 1e3, "MB": 1e6, "GB": 1e9, "TB": 1e12, "KIB": 1024, "MIB": 1024 ** 2, "GIB": 1024 ** 3}
    parts = s.replace(",", ".").split()
    try:
        num = float(parts[0].rstrip("BKMGTiIb") or 0) if len(parts) == 1 else float(parts[0])
        unit = parts[1].upper() if len(parts) > 1 else "".join(c for c in parts[0] if c.isalpha()).upper() or "B"
        return int(num * units.get(unit, 1))
    except (ValueError, IndexError):
        return 0


def disk_pct(path: str = "/") -> int:
    return int(round(_used_pct(shutil.disk_usage(path)) or 0))


def _dry(switch: str, items: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    """Tür anahtarı "dry" ise adaylar yalnız ölçülür: günlüğe ve toplama girer, silinmez."""
    return [{**it, "dry_only": True} for it in items] if switch == "dry" else items


def _late_block(it: Dict[str, Any], compilers) -> str:
    """Silmeden HEMEN önceki son denetim (tarama uzun sürer; arada derleme/süreç/oturum başlamış olabilir). Engel nedeni ya da ""."""
    if it["kind"] != "scratch" and compilers():
        return "cargo/rustc tarama sırasında başladı"
    if it["kind"] == "cargo_sweep":
        left = _drop_held(it["paths"], _held_paths())
        if len(left) != len(it["paths"]):
            it["paths"], it["bytes"] = left, sum(_path_bytes(p) for p in left)
        return "" if left else "bir süreç kullanıyor"
    if it["kind"] == "scratch":
        why = _session_block(it["path"], live_session_ids())
        if why:
            return why
    return "bir süreç kullanıyor" if _held_by_process(it["path"]) else ""


def _idle_days(cfg: Dict[str, Any], key: str, default: float, notes: List[str]) -> Optional[float]:
    """Boşta gün eşiği. Yok/boş = varsayılan; sonlu ve > 0 olmayan ya da sayı olmayan değer None (o tür taranmaz, silinmez) + not:
    negatif ya da NaN eşikte her dosya "eski" görünür."""
    v = cfg.get(key)
    if v is None or v == "":
        return default
    try:
        days = float("nan") if isinstance(v, bool) else float(v)
    except (TypeError, ValueError, OverflowError):
        days = float("nan")
    if math.isfinite(days) and days > 0:
        return days
    notes.append(f"{key} geçersiz ({str(v)[:40]!r}): bu eşiği kullanan türler silinmedi")
    return None


def run(cfg: Dict[str, Any], apply: bool, now: Optional[float] = None, *, tmp_root: str = "/tmp",
        compilers=compilers_running) -> Dict[str, Any]:
    """Bir temizlik koşusu. `apply` yanlışsa ya da cfg.mode açıkça "on" değilse hiçbir şey silinmez; tür anahtarı (cargo, cargo_sweep,
    scratch, docker) "dry" ise o tür yalnız ölçülür, tanınmayan değer "off" sayılır. Sonuç özeti + günlük satırı."""
    now = now or time.time()
    sw = {k: _switch(cfg.get(k, d)) for k, d in (("mode", "on"), ("cargo", "on"), ("cargo_sweep", "dry"), ("scratch", "on"), ("docker", "off"))}
    do = bool(apply) and sw["mode"] == "on"
    items: List[Dict[str, Any]] = []
    notes = [f"{k} değeri tanınmadı ({cfg.get(k)!r}): silinmedi" for k, v in sw.items() if not v]
    sweep = sw["cargo_sweep"]      # artifact düzeyi süpürme: ÖNCE dry (ölçüm günlüğe), sonra on
    cargo_days = _idle_days(cfg, "cargo_idle_days", 14, notes) if {sw["cargo"], sweep} & {"on", "dry"} else None
    if sw["cargo"] in ("on", "dry") and cargo_days is not None:
        if compilers():
            notes.append("cargo/rustc çalışıyor: cargo target atlandı")
        else:
            roots = [p for r in (cfg.get("cargo_roots") or []) for p in _glob(r)]
            items += _dry(sw["cargo"], cargo_candidates(roots, cargo_days, now))
    if sweep in ("on", "dry") and cargo_days is not None and not compilers():
        roots = [p for r in (cfg.get("cargo_roots") or []) for p in _glob(r)]
        for it in cargo_sweep_candidates(roots, cargo_days, now):
            if sweep == "dry":
                it["eligible_dry"] = True      # ölçüm: silinmez, ama aday baytı günlüğe/özete girer
                it["dry_only"] = True
            items.append(it)
    scargo_days = _idle_days(cfg, "scratch_cargo_idle_days", 1, notes) if sweep in ("on", "dry") else None
    if scargo_days is not None and not compilers():
        for it in scratch_cargo_candidates(scargo_days, now, tmp_root):
            if sweep == "dry":
                it["dry_only"] = True      # ölçüm: silinmez, aday baytı günlüğe girer
            items.append(it)
    scratch_days = _idle_days(cfg, "scratch_idle_days", 3, notes) if sw["scratch"] in ("on", "dry") else None
    if scratch_days is not None:
        items += _dry(sw["scratch"], scratch_candidates(scratch_days, now, tmp_root))
    freed, removed = 0, 0
    for it in items:
        it["removed"] = False
        if it.get("dry_only"):
            continue
        if it["eligible"] and do:
            why = _late_block(it, compilers)
            if why:
                it["eligible"], it["why"] = False, why
                notes.append(f"{it['kind']} silinmedi: {why}")
                continue
        if it["eligible"] and do and it["kind"] == "cargo_sweep":
            n_ok = 0
            for pth in it["paths"]:
                ok, _w = _remove(pth) if os.path.isdir(pth) else _remove_file(pth)
                n_ok += 1 if ok else 0
            it["removed"] = n_ok > 0
            if n_ok:
                freed += it["bytes"]
                removed += 1
            continue
        if it["eligible"] and do:
            ok, why = _remove(it["path"])
            it["removed"] = ok
            if ok:
                freed += it["bytes"]
                removed += 1
            else:
                it["why"] = why
    if sw["docker"] in ("on", "dry"):
        d = docker_prune(do and sw["docker"] == "on")
        items.append(d)
        freed += d["bytes"]
    notes = list(dict.fromkeys(notes))
    elig = [i for i in items if i.get("eligible")]
    res = {"ok": True, "applied": do, "mode": "on" if do else "dry", "disk_pct": disk_pct(), "candidates": len(elig),
           "candidate_bytes": sum(i["bytes"] for i in elig), "removed": removed, "freed_bytes": freed, "notes": notes, "at": now}
    _log({**res, "items": [{k: v for k, v in i.items() if k not in ("newest", "paths")} for i in items
                           if i.get("eligible") or i.get("dry_only") or i["kind"] == "docker"]})
    return res


def _glob(pattern: str) -> List[str]:
    import glob
    p = os.path.expanduser(pattern)
    return sorted(glob.glob(p)) if any(c in p for c in "*?[") else [p]


def _log(rec: Dict[str, Any]) -> None:
    try:
        os.makedirs(os.path.dirname(LOG), exist_ok=True)
        with open(LOG, "a", encoding="utf-8") as f:
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")
    except OSError:
        pass


def fmt_bytes(n: int) -> str:
    for u in ("B", "KB", "MB", "GB", "TB"):
        if n < 1024 or u == "TB":
            return f"{n:.1f} {u}" if u != "B" else f"{n} B"
        n /= 1024.0
    return f"{n} B"
