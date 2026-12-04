"""ucli kalıcı onay (`--approval-dir` / `--resume-approval`) dosya kanalı ve kayıt defteri. Yaprak modül (web/provider içe aktarmaz).
Tasarım: docs/ucli-approval-design.md. ucli sözleşmesi (unified-cli `approval.rs`): `DIR/pending/<id>.json` (arayüzün göstereceği özet),
`DIR/suspended/<id>.json` (görev durumu: claudeops OKUMAZ), `DIR/answers/<id>.json` (cevap: `{id, decision, edited_arguments?, note?}`).

Güvenlik duruşu:
- Dizin `<CLAUDEOPS_DIR>/ucli_approval/<run_key>` (0700), çalışma kökünün DIŞINDA.
- Sürdürme argv'si KAYIT DEFTERİNDEN gelir, istekten değil: cevap yazan kökü/izni değiştiremez.
- Cevap yalnız bekleyen kaydın `id`'siyle eşleşirse, `decision` listede ve süre dolmamışsa yazılır; `edited_arguments` en çok 64 KiB.
"""
from __future__ import annotations

import errno
import hashlib
import json
import os
import re
import shutil
import stat
import time
from typing import Any, Dict, List, Optional, Tuple

from .atomic_json import atomic_write_json, file_lock
from .paths import CLAUDEOPS_DIR
from . import jsonbound as _jsonbound

ROOT = os.path.join(CLAUDEOPS_DIR, "ucli_approval")
MAX_EDITED_BYTES = 64 * 1024
MAX_NOTE_BYTES = 4 * 1024
DECISIONS = ("approve", "approve_session", "reject", "edit")
STATES = ("running", "suspended", "resuming", "done", "expired")
_KEY = re.compile(r"^[a-z][a-z0-9_-]{0,63}\Z")          # `\Z`: `$` sondaki satır sonunu da kabul ediyordu
_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,99}\Z")


def _index_path() -> str:
    return os.path.join(ROOT, "index.json")


def dir_for(run_key: str, create: bool = False) -> str:
    if not _KEY.match(run_key or ""):
        raise ValueError("geçersiz run_key")
    d = os.path.join(ROOT, run_key)
    if create:
        os.makedirs(ROOT, mode=0o700, exist_ok=True)
        for sub in ("", "pending", "suspended", "answers"):
            p = os.path.join(d, sub) if sub else d
            if os.path.islink(p):       # bağlantının hedefine yazma/chmod yok
                raise OSError(errno.ELOOP, "onay dizini sembolik bağ", p)
            os.makedirs(p, mode=0o700, exist_ok=True)
            os.chmod(p, 0o700)
    return d


def _read_regular(path: str) -> bytes:
    """Normal dosyanın baytları; okunamıyorsa ya da normal dosya değilse (FIFO bloklamaz) `OSError`."""
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise OSError(errno.EINVAL, "normal dosya değil", path)
        with open(fd, "rb", closefd=False) as f:
            return f.read()
    finally:
        os.close(fd)


def _read_index() -> Optional[bytes]:
    """Defterin ham baytları; yoksa None. Okunamıyorsa ya da normal dosya değilse `OSError`."""
    try:
        return _read_regular(_index_path())
    except FileNotFoundError:
        return None


def _parse_index(raw: bytes) -> Optional[Dict[str, Any]]:
    try:
        d = _jsonbound.loads(raw.decode("utf-8"))
    except (ValueError, RecursionError):
        return None
    return d if isinstance(d, dict) else None


def _load_index() -> Dict[str, Dict[str, Any]]:
    """Okuyucular için: yok/okunamaz/bozuk defter boştur (koşu yok = sürdürme yok)."""
    try:
        raw = _read_index()
    except OSError:
        return {}
    return (None if raw is None else _parse_index(raw)) or {}


def _load_index_for_overwrite() -> Dict[str, Any]:
    """Defteri BAŞTAN yazacak olan için: okunamayan defter `OSError` (ezilmez); bozuk defterin önce
    `index.json.corrupt-<özet>` kopyası (0600) bırakılır, kopya yazılamazsa yine `OSError`."""
    raw = _read_index()
    if raw is None:
        return {}
    d = _parse_index(raw)
    if d is not None:
        return d
    copy = f"{_index_path()}.corrupt-{hashlib.sha256(raw).hexdigest()[:12]}"
    try:
        fd = os.open(copy, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    except FileExistsError:
        return {}
    with os.fdopen(fd, "wb") as f:
        f.write(raw)
    return {}


def _slot_free(idx: Dict[str, Any], run_key: str) -> bool:
    """`run_key` yeni koşuya verilebilir mi: kayıt yok ya da bitmiş. Canlı/tanınmayan kayıt EZİLMEZ (bekleyen onay başka
    argv ile sürdürülmesin)."""
    if run_key not in idx:
        return True
    rec = idx[run_key]
    return isinstance(rec, dict) and rec.get("state") in ("done", "expired")


def _clear_run_artifacts(d: str) -> None:
    """Anahtar yeni koşuya verilirken önceki koşunun `consumed` işareti ve kartları silinir: eski işaret yeni koşuyu
    sürdürülemez kılar, eski onay kimliği yeni `argv_resume`ye bağlanırdı. Silinemezse `OSError` (kayıt yapılmaz)."""
    try:
        os.unlink(os.path.join(d, "consumed"))
    except FileNotFoundError:
        pass
    for sub in ("pending", "suspended", "answers"):
        p = os.path.join(d, sub)
        with os.scandir(p) as entries:
            found = list(entries)
        for e in found:      # bağlantı İZLENMEZ: bağın kendisi silinir
            if e.is_dir(follow_symlinks=False):
                shutil.rmtree(e.path)
            else:
                os.unlink(e.path)


def prepare_run(run_key: str) -> str:
    """Yeni koşu ucli BAŞLAMADAN: yuva boşsa (kayıt yok ya da bitmiş) önceki koşunun artıklarını siler, dizini açar ve
    döner. Yuva doluysa `FileExistsError` (dosyalara dokunulmaz). Silme `register`da olsaydı askıya alınan ucli'nin az önce
    yazdığı kart ve görev durumu da silinirdi (onay cevaplanamaz, sürdürülemezdi)."""
    d = dir_for(run_key, create=True)
    with file_lock(_index_path()):
        if not _slot_free(_load_index_for_overwrite(), run_key):
            raise FileExistsError(errno.EEXIST, "run_key kullanımda", run_key)
        _clear_run_artifacts(d)
    return d


def register(run_key: str, cwd: str, session: str, argv_resume: List[str], owner: str = "") -> str:
    """Koşuyu kayda alır (`running`) ve dizinini açar. Döner: dizin. Koşu dizinindeki dosyalara DOKUNMAZ (`prepare_run`)."""
    d = dir_for(run_key, create=True)
    with file_lock(_index_path()):
        idx = _load_index_for_overwrite()
        if not _slot_free(idx, run_key):
            raise FileExistsError(errno.EEXIST, "run_key kullanımda", run_key)
        idx[run_key] = {"cwd": cwd, "session": session, "argv_resume": [str(a) for a in argv_resume],
                        "owner": owner, "created_at": time.time(), "state": "running"}
        atomic_write_json(_index_path(), idx, mode=0o600)
    return d


def get(run_key: str) -> Optional[Dict[str, Any]]:
    rec = _load_index().get(run_key)
    return rec if isinstance(rec, dict) else None


def set_state(run_key: str, state: str) -> bool:
    if state not in STATES:
        raise ValueError("geçersiz durum")
    with file_lock(_index_path()):
        idx = _load_index()
        if run_key not in idx:
            return False
        idx[run_key]["state"] = state
        atomic_write_json(_index_path(), idx, mode=0o600)
    return True


def set_result(run_key: str, state: str, result: Dict[str, Any]) -> bool:
    """Durum + kısa sonuç (`answer` 4 KiB'a kesilir, `error`); sürdürme bitince yazılır."""
    if state not in STATES:
        raise ValueError("geçersiz durum")
    res = {k: (v[:4096] if isinstance(v, str) else v) for k, v in (result or {}).items() if k in ("answer", "error", "approval_id", "status")}
    with file_lock(_index_path()):
        idx = _load_index()
        if run_key not in idx:
            return False
        idx[run_key].update(state=state, result=res, finished_at=time.time())
        atomic_write_json(_index_path(), idx, mode=0o600)
    return True


def list_runs(uid: str = "", all_users: bool = True) -> List[Dict[str, Any]]:
    """Kayıttaki koşular (argv_resume SUNULMAZ). `all_users` False ise yalnız `owner == uid`. `suspended` olanlara `pending` eklenir."""
    out: List[Dict[str, Any]] = []
    for k, rec in sorted(_load_index().items()):
        if not isinstance(rec, dict) or (not all_users and rec.get("owner") != uid):
            continue
        row = {"run_key": k, "cwd": rec.get("cwd"), "session": rec.get("session"), "owner": rec.get("owner"),
               "state": rec.get("state"), "created_at": rec.get("created_at"), "result": rec.get("result")}
        if rec.get("state") == "suspended":
            row["pending"] = pending(k)
        out.append(row)
    return out


def _consumed_path(run_key: str) -> str:
    return os.path.join(dir_for(run_key), "consumed")


def _consumed(run_key: str) -> bool:
    """Onay kullanıldı ama sonucu kayda yazılamadı mı (kilitsiz işaret dosyası)."""
    try:
        return os.path.lexists(_consumed_path(run_key))
    except ValueError:
        return False


def _mark_consumed(run_key: str) -> None:
    """Kayıt kilitlenemediğinde bile yazılabilen işaret; yazılamazsa yalnız günlüğe düşer."""
    try:
        os.makedirs(dir_for(run_key), mode=0o700, exist_ok=True)
        os.close(os.open(_consumed_path(run_key), os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW, 0o600))
    except (OSError, ValueError) as e:
        from .diaglog import diag_log
        diag_log("ucli_approval_mark_failed", run_key=run_key, error=f"{type(e).__name__}: {e}"[:200])


def begin_resume(run_key: str) -> Optional[List[str]]:
    """`suspended` -> `resuming` ATOMİK (çift sürdürme yok); döner: kayıtlı argv. Başka durumdaysa None."""
    with file_lock(_index_path()):
        idx = _load_index()
        rec = idx.get(run_key)
        if not isinstance(rec, dict) or rec.get("state") != "suspended" or _consumed(run_key):
            return None
        rec["state"] = "resuming"
        atomic_write_json(_index_path(), idx, mode=0o600)
        return [str(a) for a in rec.get("argv_resume") or []]


def recover_resuming(now: Optional[float] = None, max_age: float = 7 * 86400) -> int:
    """Yeniden başlatma: `resuming` kayıtları (sürdürme süreci öldü) `suspended`a döner; `max_age`'i aşan `suspended` -> `expired`."""
    now = time.time() if now is None else now
    n = 0
    with file_lock(_index_path()):
        idx = _load_index()
        for key, rec in idx.items():
            if not isinstance(rec, dict):
                continue
            if rec.get("state") in ("resuming", "suspended") and (_consumed(key) or _resume_started(key)):    # onaylı eylem ikinci kez sürmesin
                rec.update(state="done", result={"error": "resume ran but its result was not recorded"}, finished_at=now)
                n += 1
            if rec.get("state") == "resuming":
                rec["state"] = "suspended"
                n += 1
            if rec.get("state") == "suspended" and now - float(rec.get("created_at") or now) > max_age:
                rec["state"] = "expired"
                n += 1
        if n:
            atomic_write_json(_index_path(), idx, mode=0o600)
    return n


def _live_resumes(proc_root: str, uid: int) -> List[int]:
    """`uid`e ait, argv'sinde `--resume-approval` (ya da `--resume-approval=...`) taşıyan süreçler. Okunurken biten süreç
    atlanır; liste ya da bu kullanıcının bir sürecinin argv'si okunamazsa `OSError` (çağıran kapalı yöne düşer)."""
    gone = (errno.ENOENT, errno.ESRCH)
    found: List[int] = []
    for name in os.listdir(proc_root):
        if not (name.isascii() and name.isdigit()):
            continue
        path = os.path.join(proc_root, name)
        try:
            if os.lstat(path).st_uid != uid:
                continue
            with open(os.path.join(path, "cmdline"), "rb") as f:
                raw = f.read(1 << 20)
        except OSError as e:
            if e.errno in gone:
                continue
            raise
        if any(a == b"--resume-approval" or a.startswith(b"--resume-approval=") for a in raw.split(b"\0")):
            found.append(int(name))
    return sorted(found)


def _recover_at_boot(proc_root: str = "/proc", uid: Optional[int] = None) -> int:
    """Panel açılışı: `recover_resuming`, ama canlı sürdürme varsa (`KillMode=process` ile restart'tan sağ çıkar; aynı onay
    ikinci kez sürmesin) ya da süreç listesi okunamıyorsa HİÇ koşmaz. Rust eşi: `real/boot.rs::recover_at_boot`."""
    from .diaglog import diag_log
    try:
        pids = _live_resumes(proc_root, os.getuid() if uid is None else uid)
    except OSError as e:
        diag_log("ucli_approval_recover_skipped", reason="proc_unreadable", error=type(e).__name__)
        return 0
    if pids:
        diag_log("ucli_approval_recover_skipped", reason="live_resume", pids=pids)
        return 0
    return recover_resuming()


def parse_suspended(stdout: str) -> Optional[Dict[str, Any]]:
    """ucli stdout'unda `{"suspended":{id,state,resume}}` satırı (sondan arar); yoksa None."""
    for line in reversed((stdout or "").splitlines()):
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            d = _jsonbound.loads(line)
        except (ValueError, RecursionError):
            continue
        s = d.get("suspended") if isinstance(d, dict) else None
        if isinstance(s, dict) and isinstance(s.get("id"), str) and _ID.fullmatch(s["id"]):
            return {"id": s["id"]}
    return None


def _pending_files(run_key: str) -> List[Dict[str, Any]]:
    """`pending/*.json` kayıtları (ad sırasıyla). `suspended/` (transkript) ASLA okunmaz. Bozuk dosya atlanır."""
    out: List[Dict[str, Any]] = []
    try:
        pdir = os.path.join(dir_for(run_key), "pending")
        names = sorted(os.listdir(pdir))
    except (OSError, ValueError):
        return out
    for fn in names:
        if not fn.endswith(".json"):
            continue
        try:
            q = _jsonbound.loads(_read_regular(os.path.join(pdir, fn)).decode("utf-8"))
        except (OSError, ValueError, RecursionError):
            continue
        if isinstance(q, dict) and isinstance(q.get("id"), str) and _ID.fullmatch(q["id"]):
            out.append(q)
    return out


def _resume_started(run_key: str) -> bool:
    """ucli sürdürmeye başlarken kartı `resumed` yapar; yerine yeni bekleyen kart yoksa onay kullanılmış, sonuç kayıp."""
    states = [q.get("status") for q in _pending_files(run_key)]
    return bool(states) and "pending" not in states


def pending(run_key: str, now: Optional[float] = None) -> List[Dict[str, Any]]:
    """Bekleyen onaylar (yalnız `status: "pending"`): yalnız arayüzde gösterilecek alanlar; `expired` süre dolduysa true."""
    now = time.time() if now is None else now
    out: List[Dict[str, Any]] = []
    for q in _pending_files(run_key):
        if q.get("status") != "pending":
            continue
        exp = q.get("expires_at")
        out.append({"id": q["id"], "kind": str(q.get("kind") or ""), "tool": str(q.get("tool") or ""),
                    "summary": str(q.get("summary") or ""), "created_at": q.get("created_at"),
                    "expires_at": exp, "expired": isinstance(exp, (int, float)) and exp <= now})
    return out


def answer(run_key: str, approval_id: str, decision: str, edited_arguments: Any = None, note: str = "",
           now: Optional[float] = None) -> Tuple[bool, str]:
    """Cevabı yazar. (ok, hata). Bekleyen kayıt yoksa, kimlik uyuşmazsa, süre dolduysa ya da girdi geçersizse reddeder."""
    if decision not in DECISIONS:
        return False, "invalid decision"
    if (decision == "edit") != (edited_arguments is not None):
        return False, "edited_arguments only with decision edit"
    if edited_arguments is not None:
        if not isinstance(edited_arguments, dict):
            return False, "edited_arguments must be an object"
        if len(json.dumps(edited_arguments).encode("utf-8")) > MAX_EDITED_BYTES:
            return False, "edited_arguments too large"
    if len((note or "").encode("utf-8")) > MAX_NOTE_BYTES:
        return False, "note too large"
    if not _ID.fullmatch(approval_id or ""):
        return False, "invalid id"
    match = [p for p in pending(run_key, now) if p["id"] == approval_id]
    if not match:
        return False, "no such pending approval"
    if match[0]["expired"]:
        return False, "approval expired"
    body: Dict[str, Any] = {"id": approval_id, "decision": decision}
    if edited_arguments is not None:
        body["edited_arguments"] = edited_arguments
    if note:
        body["note"] = note
    atomic_write_json(os.path.join(dir_for(run_key), "answers", approval_id + ".json"), body, mode=0o600)
    return True, ""
