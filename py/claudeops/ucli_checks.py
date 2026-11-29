"""ucli `run_checks` kayıt dosyası: yol ve biçim/boyut ÖN denetimi (docs/ucli-run-checks-design.md 4.1-4.3). Yaprak modül.

Doğrulamanın tek kaynağı ucli'nin `checks validate` alt komutudur (C2); burası yalnız yol çözümü ve ucuz biçim denetimi yapar.
Kayıt `<CLAUDEOPS_DIR>/ucli_checks/<sahip>.json` (0600, dizin 0700, çalışma kökü DIŞINDA); tek kullanıcıda sahip `owner`."""
from __future__ import annotations

import json
import os
import re
import stat
import subprocess
import tempfile
from typing import Any, Dict, List, Optional, Tuple

from .atomic_json import atomic_write_text, file_lock
from .paths import CLAUDEOPS_DIR
from . import jsonbound as _jsonbound
from .childgroup import _run_grouped

ROOT = os.path.join(CLAUDEOPS_DIR, "ucli_checks")
MODES = ("restricted", "full")
MAX_BYTES = 256 * 1024
MAX_CHECKS = 200
_OWNER = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$")
_NAME = re.compile(r"^[a-z][a-z0-9_-]{0,47}$")


def registry_path(owner: str = "") -> str:
    owner = owner or "owner"
    if not _OWNER.fullmatch(owner):
        raise ValueError("geçersiz kayıt sahibi")
    return os.path.join(ROOT, owner + ".json")


def check_shape(data: Any) -> Tuple[bool, str]:
    """Ucuz biçim denetimi: `{"check": [ {name, argv[...]} ... ]}`, ad benzersiz ve güvenli, argv boş değil/dize listesi."""
    if not isinstance(data, dict) or not isinstance(data.get("check"), list):
        return False, "kayıt {\"check\": [...]} olmalı"
    items = data["check"]
    if len(items) > MAX_CHECKS:
        return False, f"en çok {MAX_CHECKS} kontrol"
    seen = set()
    for c in items:
        if not isinstance(c, dict) or not isinstance(c.get("name"), str) or not _NAME.fullmatch(c["name"]):
            return False, "her kontrolün adı [a-z][a-z0-9_-]{0,47} olmalı"
        if c["name"] in seen:
            return False, f"kontrol adı yinelendi: {c['name']}"
        seen.add(c["name"])
        argv = c.get("argv")
        if not isinstance(argv, list) or not argv or not all(isinstance(a, str) and a for a in argv):
            return False, f"{c['name']}: argv boş olmayan dize listesi olmalı"
    return True, ""


def load_registry(owner: str = "") -> Tuple[Dict[str, Any], str]:
    """Kayıt (ayrıştırılmış, biçim denetimli) ya da ({}, hata). Dosya: düz, symlink değil, 0600, boyut sınırlı."""
    try:
        path = registry_path(owner)
    except ValueError as e:
        return {}, str(e)
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return {}, "kontrol kaydı yok (Ayarlar > Ucli > Kontroller'den kayıt ekle)"
    except OSError as e:
        return {}, f"kayıt okunamadı: {e.__class__.__name__}"
    if not stat.S_ISREG(st.st_mode):
        return {}, "kayıt düz dosya olmalı (symlink/özel dosya reddedilir)"
    if st.st_mode & 0o077:
        return {}, "kayıt dosyası 0600 olmalı"
    if st.st_size > MAX_BYTES:
        return {}, "kayıt çok büyük"
    try:
        # denetim ile okuma arasında dosya değişebilir: bağlantı izlenmez, tür/izin açılan tanıtıcıdan yeniden denetlenir
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as f:
            st = os.fstat(f.fileno())
            if not stat.S_ISREG(st.st_mode):
                return {}, "kayıt düz dosya olmalı (symlink/özel dosya reddedilir)"
            if st.st_mode & 0o077:
                return {}, "kayıt dosyası 0600 olmalı"
            raw = f.read(MAX_BYTES + 1)
        if len(raw) > MAX_BYTES:
            return {}, "kayıt çok büyük"
        data = _jsonbound.loads(raw.decode("utf-8"))
    except (OSError, ValueError, RecursionError):
        return {}, "kayıt geçerli JSON değil"
    ok, why = check_shape(data)
    return (data, "") if ok else ({}, why)


# ---- C2: kayıt yazımı, mod dosyası, denetim kaydı ----

AUDIT = os.path.join(ROOT, "audit.jsonl")
_RANK = {"off": 0, "restricted": 1, "full": 2}


# Hazır şablonlar (panel bunları GET /api/ucli/checks ile alır: tek kaynak; hepsi gerçek `ucli checks validate`ten geçer).
TEMPLATES: Dict[str, Dict[str, Any]] = {
    "claudeops unittest": {"name": "unittest", "description": "py/tests unittest (tümü)", "argv": ["python3", "-m", "unittest", "discover", "-s", "tests"]},
    "claudeops tsc": {"name": "tsc", "description": "webui tsc --noEmit", "argv": ["npx", "tsc", "--noEmit"], "cwd": "py/webui"},
    "git status": {"name": "git-status", "description": "git status (salt okunur)", "argv": ["git", "status", "--short"]},
    "git diff": {"name": "git-diff", "description": "git diff (salt okunur)", "argv": ["git", "diff", "--stat"]},
    "git log": {"name": "git-log", "description": "git log (salt okunur)", "argv": ["git", "log", "--oneline", "-20"]},
    "k8s get (ağ: host)": {"name": "k8s-get", "description": "kubectl get (salt okunur; dar ServiceAccount kubeconfig kullanın)",
                           "argv": ["kubectl", "-n", "{ns}", "get", "{kind}", "-o", "wide"], "network": "host",
                           "params": {"ns": {"kind": "enum", "values": ["default"]},
                                      "kind": {"kind": "enum", "values": ["pods", "deployments", "services", "events"]}}},
}


_PROBE_TIMEOUT = 10.0       # `checks validate --help`
_VALIDATE_TIMEOUT = 20.0    # `checks validate --json`


def probe_checks(binary: str) -> Tuple[Optional[bool], str]:
    """`checks validate` yoklaması: True = alt komut var, False = yok (eski ikili: kullanım hatası, çıkış 2), None =
    yoklanamadı (ikinci değer neden; çağıran doğrulanmış saymaz)."""
    try:
        # yalnız çıkış kodu: çıktı çözülmez (UTF-8 olmayan yardım metni "alt komut yok" sayılırsa doğrulama atlanırdı)
        # kendi süreç grubunda: zaman aşımında torunlar da sonlanır (TBD#397, `childgroup`)
        r = _run_grouped([binary, "checks", "validate", "--help"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, timeout=_PROBE_TIMEOUT)
    except (OSError, subprocess.SubprocessError) as e:
        return None, e.__class__.__name__
    if r.returncode in (0, 2):
        return r.returncode == 0, ""
    return None, f"sinyal {-r.returncode}" if r.returncode < 0 else f"çıkış kodu {r.returncode}"


def binary_supports_checks(binary: str) -> bool:
    return probe_checks(binary)[0] is True


def ucli_validate(data: Dict[str, Any], binary: str) -> Tuple[bool, str]:
    """Doğrulamanın TEK kaynağı ucli: kaydı geçici 0600 dosyaya yazıp `ucli checks validate --json` çalıştırır. (ok, hata özeti)."""
    os.makedirs(ROOT, mode=0o700, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=".validate-", suffix=".json", dir=ROOT)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(data, f)
        os.chmod(tmp, 0o600)
        r = _run_grouped([binary, "checks", "validate", "--checks-file", tmp, "--json", "--not-under", ROOT.replace("ucli_checks", "__none__")],
                         stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=_VALIDATE_TIMEOUT)
        try:
            doc = _jsonbound.loads(r.stdout or "{}")
        except ValueError:
            return False, (r.stderr or r.stdout or "doğrulama çıktısı okunamadı").strip()[:300]
        if not isinstance(doc, dict):
            return False, "doğrulama çıktısı okunamadı (JSON nesnesi değil)"
        if doc.get("ok") is True and r.returncode == 0:
            return True, ""
        errs = doc.get("errors")
        errs = errs if isinstance(errs, list) else []
        return False, "; ".join(f"{e.get('check') or '-'}.{e.get('field') or '-'}: {e.get('message')}" if isinstance(e, dict)
                                else str(e) for e in errs)[:500] or "kayıt geçersiz"
    except (OSError, subprocess.SubprocessError, UnicodeDecodeError) as e:
        return False, f"ucli çalıştırılamadı: {e.__class__.__name__}"
    finally:
        try:
            os.unlink(tmp)
        except OSError:
            pass


def save_registry(data: Any, owner: str = "", binary: str = "", warn: Optional[List[str]] = None) -> Tuple[bool, str]:
    """Biçim denetiminden geçen kaydı atomik yazar (0600, dizin 0700, O_NOFOLLOW). `binary` verilirse (ve `checks` alt komutunu
    tanıyorsa) ucli'nin kendi doğrulaması YAZMADAN ÖNCE koşar; yoklanamayan ikilide hiçbir şey yazılmaz. `version: 1` yoksa
    eklenir (ucli kaydı ister). Kayıt ucli doğrulaması KOŞMADAN yazıldıysa nedeni `warn` listesine eklenir."""
    ok, why = check_shape(data)
    if not ok:
        return False, why
    data = {"version": 1, **data}
    unverified = "ucli ikilisi bulunamadı"
    if binary:
        supported, why = probe_checks(binary)
        if supported is None:
            return False, f"ucli yoklanamadı ({why}): kayıt doğrulanamadığı için yazılmadı"
        unverified = "" if supported else "ucli `checks validate` tanımıyor (eski ikili)"
        if supported:
            ok, why = ucli_validate(data, binary)
            if not ok:
                return False, why
    try:
        path = registry_path(owner)
    except ValueError as e:
        return False, str(e)
    raw = json.dumps(data, ensure_ascii=False, indent=1).encode("utf-8")
    if len(raw) > MAX_BYTES:
        return False, "kayıt çok büyük"
    os.makedirs(ROOT, mode=0o700, exist_ok=True)
    os.chmod(ROOT, 0o700)
    atomic_write_text(path, raw.decode("utf-8"), mode=0o600)    # benzersiz tmp (pid+iş parçacığı), O_EXCL|O_NOFOLLOW, fsync (review R-2/R-3: sabit .tmp<pid> yarışı)
    if unverified and warn is not None:
        warn.append(f"kayıt ucli ile doğrulanmadı ({unverified}): yalnız biçim denetiminden geçti")
    return True, ""


def _registry_lock(owner: str):
    """Kayıt için oku-değiştir-yaz kilidi (geçersiz sahip `ValueError`)."""
    path = registry_path(owner)
    os.makedirs(ROOT, mode=0o700, exist_ok=True)
    return file_lock(path)


def replace_checks(checks: Any, owner: str = "", binary: str = "", warn: Optional[List[str]] = None) -> Tuple[bool, str]:
    """`check` listesini değiştirir; kaydın diğer üst düzey anahtarları ([full] bölümü vb.) korunur (kayıt bütün belge)."""
    try:
        lock = _registry_lock(owner)
    except ValueError as e:
        return False, str(e)
    with lock:
        cur, err = load_registry(owner)
        base = dict(cur) if (not err and isinstance(cur, dict)) else {}
        return save_registry({**base, "check": checks}, owner, binary=binary, warn=warn)


def delete_check(name: str, owner: str = "", binary: str = "", warn: Optional[List[str]] = None) -> Tuple[bool, str]:
    try:
        lock = _registry_lock(owner)
    except ValueError as e:
        return False, str(e)
    with lock:
        data, err = load_registry(owner)
        if err:
            return False, err
        items = [c for c in data["check"] if c.get("name") != name]
        if len(items) == len(data["check"]):
            return False, "kontrol bulunamadı"
        broken = ""
        if binary:
            supported, why = probe_checks(binary)
            if supported is None:
                binary, broken = "", why     # silme daraltmadır: bozuk ucli bir kontrolü kayıtta tutmasın
        ok, err = save_registry({**data, "check": items}, owner, binary=binary, warn=None if broken else warn)
        if ok and broken and warn is not None:
            warn.append(f"kayıt ucli ile doğrulanmadı (ucli yoklanamadı: {broken}): yalnız biçim denetiminden geçti")
        return ok, err


def mode_file(state_dir: str, session: str) -> str:
    if not _OWNER.fullmatch(session or ""):
        raise ValueError("geçersiz oturum adı")
    return os.path.join(state_dir, session + ".checks.json")


def set_mode(state_dir: str, session: str, mode: str, cap: str, *, confirm: bool = False, user: str = "", ip: str = "") -> Tuple[int, Dict[str, Any]]:
    """Mod dosyasını yazar (`seq+1`). Daraltma onaysız; genişletme `confirm` ister; tavanı aşan = 409. (HTTP kodu, yanıt) döner."""
    import time
    if mode not in _RANK or cap not in MODES:
        return 400, {"ok": False, "error": "mode off|restricted|full, max restricted|full olmalı"}
    try:
        path = mode_file(state_dir, session)
    except ValueError as e:
        return 400, {"ok": False, "error": str(e)}
    os.makedirs(state_dir, mode=0o700, exist_ok=True)
    with file_lock(path):       # `seq` oku-artır-yaz
        cur, seq = "off", 0
        try:
            with open(path, encoding="utf-8") as f:
                d = _jsonbound.load(f)
            cur, seq = str(d.get("mode") or "off"), int(d.get("seq") or 0)
        except (OSError, ValueError, TypeError):
            pass
        if _RANK[mode] > _RANK[cap]:
            return 409, {"ok": False, "error": "tavanı aşıyor: oturumu yeni tavanla yeniden aç", "max": cap}
        if _RANK[mode] > _RANK.get(cur, 0) and not confirm:
            return 400, {"ok": False, "error": "genişletme confirm:true ister", "need_confirm": True}
        at = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        atomic_write_text(path, json.dumps({"v": 1, "mode": mode, "seq": seq + 1, "set_by": user or "panel", "at": at}), mode=0o600)
        audit({"at": at, "user": user, "session": session, "from": cur, "to": mode, "max": cap, "ip": ip})
        return 200, {"ok": True, "mode": mode, "seq": seq + 1}


def audit(rec: Dict[str, Any]) -> None:
    os.makedirs(ROOT, mode=0o700, exist_ok=True)
    fd = os.open(AUDIT, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, "a", encoding="utf-8") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")


def get_mode(state_dir: str, session: str) -> Dict[str, Any]:
    """Mod dosyasının içeriği (`mode`, `seq`); dosya yok/bozuk/geçersiz ad = kapalı. Salt okur."""
    try:
        with open(mode_file(state_dir, session), encoding="utf-8") as f:
            d = _jsonbound.load(f)
        mode = str(d.get("mode") or "off")
        return {"mode": mode if mode in _RANK else "off", "seq": int(d.get("seq") or 0)}
    except (OSError, ValueError, TypeError):
        return {"mode": "off", "seq": 0}
