"""Ortak atomik JSON yazım yardımcısı.

`hosts.py`/`settings.py`/`orch_store.py` üçü de bağımsız olarak AYNI
"tmp + os.replace" desenini taşıyordu — ve üçünde de AYNI bug vardı: tmp
dosyasının adı sabitti (`<path>.tmp`). `ThreadingHTTPServer`'ın istek-başına-
thread modelinde AYNI path'e eşzamanlı iki yazım (ör. Ekip/Team tab'ının
lineup editörü her checkbox değişiminde `/api/orch/draft`'a otomatik-kaydediyor
— hızlı ardışık iki toggle iki thread'i aynı anda tetikleyebiliyor) birbirinin
tmp dosyasını YEDİ: thread A `tmp`'ı açıp yazarken thread B AYNI `tmp`'ı
O_TRUNC ile yeniden açıp kendi içeriğini yazdı, sonra B önce `os.replace`
çağırıp tmp'ı tüketti — A'nın `os.replace`'i artık var olmayan bir dosyayı
rename etmeye çalışıp `FileNotFoundError` fırlattı (2026-09-10, canlı serviste
`orch_store.save_draft` üzerinden 4 kez tekrarlandı).

Fix: tmp adına çağıranın pid+thread-id'sini ekle — aynı thread HER ZAMAN
kendi tmp dosyasını kullanır (gerçek eşzamanlılık aynı thread içinde zaten
imkansız), `os.replace`'in atomikliği aynen korunur. Leaf modül — stdlib
dışında hiçbir şeye bağımlı değil, `paths.py`'nin bile ALTINDA (üç çağıranın
hepsi zaten "sadece paths'e bağımlı" leaf disiplinini takip ediyor).
"""
from __future__ import annotations
import contextlib
import fcntl
import json
import os
import stat
import threading
import time
from typing import Any, Iterator, Optional


def _existing_mode(path: str, mode: Optional[int]) -> Optional[int]:
    """`mode=None` iken hedef zaten varsa (normal dosya) onun izni korunur (0600'lük dosya 0644'e açılmasın)."""
    if mode is not None:
        return mode
    try:
        st = os.stat(path)
    except OSError:
        return None
    import stat as _stat
    return _stat.S_IMODE(st.st_mode) if _stat.S_ISREG(st.st_mode) else None


def _fsync_dir(path: str) -> None:
    """`os.replace` sonrası dizin girdisini kalıcılaştır (best-effort)."""
    try:
        dfd = os.open(os.path.dirname(os.path.abspath(path)), os.O_RDONLY)
    except OSError:
        return
    try:
        os.fsync(dfd)
    except OSError:
        pass
    finally:
        os.close(dfd)


def _open_tmp(tmp: str, mode: Optional[int], errors: Optional[str] = None):
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o666 if mode is None else mode)   # None: umask uygular
    try:
        f = os.fdopen(fd, "w", encoding="utf-8", errors=errors)
    except BaseException:
        os.close(fd)            # fdopen düşerse tanıtıcı sızmasın
        raise
    if mode is not None:
        with contextlib.suppress(OSError):
            os.fchmod(fd, mode)  # umask'ı aşarak istenen/korunan izin
    return f


def atomic_write_json(path: str, obj: Any, *, mode: Optional[int] = None) -> None:
    """`mode=None` → düz `open()` (umask varsayılanı, ör. `settings.json`).
    `mode=0o600` gibi verilirse → `os.open()` ile İLK OLUŞTURMADAN itibaren o
    izinle (ör. `hosts.json`/`orchestration/*.json` — `os.replace` hedefi
    KAYNAĞIN izinleriyle değiştirir, sonradan chmod'lamak yerine baştan doğru
    açmak gerekir). Veri `fsync`lenir (güç kesintisinde boş/yarım dosya kalmasın);
    yazım düşerse geçici dosya silinir (sızmaz). Dizinsiz ad (`x.json`) çalışır."""
    d = os.path.dirname(path)
    if d:
        os.makedirs(d, exist_ok=True)
    mode = _existing_mode(path, mode)
    tmp = f"{path}.{os.getpid()}-{threading.get_ident()}.tmp"
    try:
        with contextlib.suppress(OSError):
            os.remove(tmp)      # önceki çöküşten kalan aynı adlı tmp (ya da yerleştirilmiş symlink) takip edilmesin
        f = _open_tmp(tmp, mode)
        with f:
            json.dump(obj, f, ensure_ascii=False, indent=2)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)  # atomik — eşzamanlı okuyan yarım dosya görmez
        _fsync_dir(path)
    except BaseException:
        try:
            os.remove(tmp)
        except OSError:
            pass
        raise


def atomic_write_text(path: str, text: str, *, mode: Optional[int] = None, errors: Optional[str] = None) -> None:
    """`atomic_write_json`'un düz-metin karşılığı: pid+thread'e özel tmp (sabit `<path>.tmp` yarışı yok), O_EXCL|O_NOFOLLOW,
    `fsync`, `os.replace`. Yazım düşerse tmp silinir. `mode=None` → umask varsayılanı. `errors="surrogateescape"`: aynı
    kipte okunmuş metnin UTF-8 olmayan baytları olduğu gibi geri yazılır."""
    d = os.path.dirname(path)
    if d:
        os.makedirs(d, exist_ok=True)
    mode = _existing_mode(path, mode)
    tmp = f"{path}.{os.getpid()}-{threading.get_ident()}.tmp"
    try:
        with contextlib.suppress(OSError):
            os.remove(tmp)
        with _open_tmp(tmp, mode, errors) as f:
            f.write(text)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
        _fsync_dir(path)
    except BaseException:
        with contextlib.suppress(OSError):
            os.remove(tmp)
        raise


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except OSError:          # EPERM: başka kullanıcının canlı süreci
        return True
    return True


def _sweep_dead_corrupt_tmps(dest: str) -> None:
    """Aynı belgenin (`<belge>.corrupt-<8>.<pid>-<x>.tmp`, Python `<pid>-<tid>`, Rust `<pid>-rs<n>`) ÖLÜ süreçten kalan
    geçici yedeklerini sil: `_write_corrupt_copy` arada öldürülürse (SIGKILL, güç) başka hiçbir yol onları silmez. Canlı
    süreç (yazım sürüyor olabilir), ayrıştırılamayan ad ve normal dosya olmayan girdi kalır. Hata yutulur."""
    d, base = os.path.split(dest)
    d = d or "."
    doc, sep, sha = base.rpartition(".corrupt-")
    hashed = bool(sep) and len(sha) == 8 and "." not in sha       # `<belge>.corrupt-<sha8>`: belgenin TÜM yedekleri
    pre = doc + ".corrupt-" if hashed else base + "."            # diğer ad (orch_store `.corrupt`): yalnız aynı hedef
    try:
        names = os.listdir(d)
    except OSError:
        return
    for n in names:
        if not (n.startswith(pre) and n.endswith(".tmp")):
            continue
        rest = n[len(pre):-len(".tmp")]           # hashed: "<sha8>.<pid>-<x>", değilse "<pid>-<x>"
        if hashed:
            h, dot, rest = rest.partition(".")
            if len(h) != 8 or not dot:
                continue
        pid_s = rest.partition("-")[0]
        if not (pid_s.isascii() and pid_s.isdigit()) or int(pid_s) <= 0 or int(pid_s) == os.getpid():
            continue
        p = os.path.join(d, n)
        try:
            if stat.S_ISREG(os.lstat(p).st_mode) and not _pid_alive(int(pid_s)):
                os.remove(p)
        except OSError:
            pass


def _write_corrupt_copy(dest: str, raw: bytes) -> bool:
    """Bozuk belgenin 0600 kanıt kopyası; geçici ad + `os.replace`: yarım yedek kalmaz. `dest` aynı içerikli normal
    dosyaysa dokunulmaz (False), eksik/farklıysa değiştirilir (True). Hata `OSError`."""
    try:
        if stat.S_ISREG(os.lstat(dest).st_mode):
            with open(dest, "rb") as f:
                if f.read() == raw:
                    return False
    except FileNotFoundError:
        pass
    tmp = f"{dest}.{os.getpid()}-{threading.get_ident()}.tmp"
    _sweep_dead_corrupt_tmps(dest)
    try:
        with contextlib.suppress(OSError):
            os.remove(tmp)
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "wb") as out:
            out.write(raw)
            out.flush()
            os.fsync(out.fileno())
        os.replace(tmp, dest)
        _fsync_dir(dest)
    except BaseException:
        with contextlib.suppress(OSError):
            os.remove(tmp)
        raise
    return True


LOCK_TIMEOUT_SECONDS = 30.0     # süreçler-arası flock bekleme sınırı
_LOCKS_GUARD = threading.Lock()
_THREAD_LOCKS: dict = {}
_HELD = threading.local()       # iş parçacığı başına {path: iç içe derinlik}


class LockError(OSError):
    """Süreçler arası kilit alınamadı: oku-değiştir-yaz YAPILMAZ (TBD#374 S1/S5/S6)."""


def flock_bounded(fd: int) -> None:
    """`LOCK_EX`, en çok `LOCK_TIMEOUT_SECONDS` beklenir (sahip süreç asılırsa web isteği süresiz bloklanmasın);
    süre dolarsa `LockError`."""
    deadline = time.monotonic() + LOCK_TIMEOUT_SECONDS
    while True:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return
        except BlockingIOError:
            if time.monotonic() >= deadline:
                raise LockError("flock zaman aşımı") from None
            time.sleep(0.02)


def _open_lock_file(lock_path: str) -> int:
    """Kilit dosyasını açar (yoksa 0600 yaratır): sembolik bağ izlenmez, içerik boşaltılmaz; bize ait normal dosya
    değilse ya da açılamazsa `LockError`. Dönen fd'yi çağıran kapatır."""
    try:
        fd = os.open(lock_path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    except OSError as e:
        raise LockError(f"{lock_path} alınamadı: {e}") from e
    st = os.fstat(fd)
    if not stat.S_ISREG(st.st_mode) or st.st_uid != os.getuid():
        os.close(fd)
        raise LockError(f"{lock_path}: kilit dosyası bize ait değil")
    return fd


@contextlib.contextmanager
def file_lock(path: str) -> Iterator[None]:
    """`path + ".lock"` üzerinde oku-değiştir-yaz döngüsü için kilit: süreç içi (path başına `RLock`) + süreçler arası
    `flock`. Kilit dosyası `O_NOFOLLOW` ile açılır ve çağıranın kendisine ait normal dosya olmalı; symlink, başkasının
    dosyası ya da `LOCK_TIMEOUT_SECONDS` içinde alınamayan kilit `LockError` fırlatır, gövde ÇALIŞMAZ (bir hedefi sessizce
    yaratmaz/kilitlemez; korumasız yazım yok).
    Yol mutlak+normalize edilir: aynı dosyanın farklı yazımları (`a/../b`, göreli/mutlak) AYNI kilidi alır (review 4 Kas R-9)."""
    path = os.path.normpath(os.path.abspath(path))
    with _LOCKS_GUARD:
        ent = _THREAD_LOCKS.get(path)
        if ent is None:
            ent = _THREAD_LOCKS[path] = [threading.RLock(), 0]
        ent[1] += 1             # kullanıcı/bekleyen sayısı: 0 olunca girdi silinir (tablo path sayısıyla büyümez)
    tl = ent[0]
    try:
        with tl:
            held = getattr(_HELD, "paths", None)
            if held is None:
                held = _HELD.paths = {}
            if held.get(path, 0) > 0:       # aynı iş parçacığı zaten tutuyor: ikinci flock (başka fd) kendini kilitlerdi
                held[path] += 1
                try:
                    yield
                finally:
                    held[path] -= 1
                return
            held[path] = 1
            try:
                with _file_lock_outer(path):
                    yield
            finally:
                held.pop(path, None)
    finally:
        with _LOCKS_GUARD:
            ent[1] -= 1
            if ent[1] <= 0 and _THREAD_LOCKS.get(path) is ent:
                del _THREAD_LOCKS[path]


def roster_lock(tsv_path: str):
    """roster.tsv + models.tsv (aynı dizin) için TEK kilit: `<dizin>/roster.lock` (`file_lock`). Panel (`web`),
    `cops close` ve `migrate-instances` aynı kilidi alır (eskiden web `roster.lock`, close `models.tsv.lock` alıyordu,
    birbirini dışlamıyordu; review 3-5 Kas R-1/R-4). Aynı iş parçacığında yeniden girilebilir."""
    return file_lock(os.path.join(os.path.dirname(os.path.abspath(tsv_path)), "roster"))


def _log_lock_refused(path: str) -> None:
    """Reddedilen yazım çağıranda yutulsa da iz kalsın (TBD#397)."""
    from .diaglog import diag_log      # geç import: günlük aynası (statedocs) bu modülü import eder
    diag_log("file_lock_refused", path=path)


@contextlib.contextmanager
def _file_lock_outer(path: str) -> Iterator[None]:
    fd = None
    try:
        try:
            d = os.path.dirname(path)
            if d:
                os.makedirs(d, exist_ok=True)
            fd = _open_lock_file(path + ".lock")
            flock_bounded(fd)
        except LockError:
            _log_lock_refused(path)
            raise
        except OSError as e:
            _log_lock_refused(path)
            raise LockError(f"{path}.lock alınamadı: {e}") from e
        yield                   # gövdenin hatası LockError'a çevrilmez (yukarıdaki try'ın dışında)
    finally:
        if fd is not None:
            os.close(fd)        # kapatmak flock'u bırakır
