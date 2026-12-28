"""files — web panelinin dosya-gezgini/indirme özelliği: bir session'ın izin
verilen kök dizinleri içindeki dosyaları listele/indir.

2026-09-05, kullanıcı: "...folderları browse ve dosya indirme ve dosyaları
terminalde listeleme ve indirme ... şimdilik en buyuk eksikliğim bu" —
(o dönemin "folder browser" maddesinin implementasyonu; madde kaydı repoda tutulmuyor). Kapsam kullanıcı
tarafından netleştirildi: SADECE session'ın proje klasörü (cwd) + varsa
provider'ın kendi per-proje meta-dizini (bkz. `CliProvider.extra_file_roots()`)
— makinedeki HERHANGİ bir yol DEĞİL. `/tmp` (scratchpad) kasıtlı olarak dahil
EDİLMEDİ (kullanıcı onayı bekleniyordu,
netleşmeden eklenmedi — istenirse ayrı bir turda eklenebilir).

Path-traversal/arbitrary-file-read'e karşı TEK kapı noktası:
`_resolve_within_roots` (realpath + prefix kontrolü, symlink'ler dahil) — her
`list_dir`/`resolve_download` çağrısında zorunlu, caller'ın kendisi
atlayamaz/unutamaz (fonksiyonların KENDİSİ doğruluyor)."""
from __future__ import annotations
import errno
from contextlib import contextmanager
import io
import os
import stat
import shutil
import threading
import uuid
from typing import BinaryIO, Iterator, List, Optional, Tuple

from .paths import CLAUDEOPS_DIR
from .providers import get_provider
from .session import Session

MAX_DOWNLOAD_BYTES = 200 * 1024 * 1024  # kişisel/tek-kullanıcı araç ama kazara dev bir dosyayı tam belleğe yüklemeden önce reddet — indirme parça parça akar (`web._handle_files_download`)
MAX_VIEW_BYTES = 5 * 1024 * 1024  # inline "görüntüle" indirmeden çok daha küçük bir sınır olmalı — md/txt/html kaynak dosyaları, büyük veri dökümü değil
MAX_UPLOAD_BYTES = 200 * 1024 * 1024  # MAX_DOWNLOAD_BYTES ile simetrik — yükleme TARAFI (web.py'nin _handle_files_upload'ı) chunk'lar halinde diske yazıyor, streaming var; sınır yine de kazara dev bir dosyayı reddetmek için


def roots_for_session(s: Session) -> List[Tuple[str, str]]:
    """(key, absolute-path) listesi — bu session için izin verilen kök
    dizinler. Her zaman en az "project" (cwd, hâlâ diskte varsa); provider
    kendi ekstra kök(ler)ini `extra_file_roots()` ile ekleyebilir (şu an
    sadece claude — kendi transcript meta-dizini)."""
    out: List[Tuple[str, str]] = []
    cwd = os.path.normpath(os.path.abspath(s.cwd))
    if os.path.isdir(cwd):
        out.append(("project", cwd))
    provider = get_provider(s.cli)
    for key, root in provider.extra_file_roots(s.cwd):
        if os.path.isdir(root):
            out.append((key, root))
    return out


_SECRET_BASENAMES = frozenset({"web.token", "hosts.json", "settings.json"})


def _under(path: str, root: str) -> bool:
    return path == root or path.startswith(root.rstrip(os.sep) + os.sep)


def _is_secret(path: str) -> bool:
    """Durum dizinindeki sır dosyası mı: ya adı ve yeri öyle, ya da o dosyalardan birinin (symlink ise) gerçek hedefi."""
    state = os.path.realpath(CLAUDEOPS_DIR)
    if os.path.basename(path) in _SECRET_BASENAMES and _under(path, state):
        return True
    return any(path == os.path.realpath(os.path.join(state, n)) for n in _SECRET_BASENAMES)


def _closed_state_path(real: str, roots: List[Tuple[str, str]]) -> bool:
    """Durum dizininin altındaki her şey (anahtarlar, DB ve -wal/-shm, günlükler) dosya uçlarına kapalı; tek istisna kökü
    durum dizininin İÇİNDE olan oturumun (ör. değnekçi beyni `steward/.../workspace`) kendi kökü."""
    state = os.path.realpath(CLAUDEOPS_DIR)
    if not _under(real, state):
        return False
    for _key, root in roots:
        inner = os.path.realpath(root)
        if inner != state and _under(inner, state) and _under(real, inner):
            return False
    return True


def _holds_state_dir(path: str) -> bool:
    """Durum dizini bu klasör ya da içinde mi: silmek/taşımak sırları yok eder ya da korumanın dışına çıkarır."""
    return not os.path.islink(path) and os.path.isdir(path) and _under(os.path.realpath(CLAUDEOPS_DIR), path)


def _absolute(path: str, roots: List[Tuple[str, str]]) -> str:
    """Göreli yol sunucu sürecinin cwd'sine değil ilk köke (oturumun proje klasörü) göre çözülür."""
    return path if os.path.isabs(path) or not roots else os.path.join(roots[0][1], path)


def _resolve_within_roots(path: str, roots: List[Tuple[str, str]]) -> Optional[str]:
    """`path`'in GERÇEKTEN (symlink çözülmüş) izin verilen köklerden birinin
    altında (ya da tam kendisi) olduğunu doğrular. Uymuyorsa None — caller
    403/404 kararını kendi verir. Göreli yol ilk köke (proje) göredir."""
    try:
        real = os.path.realpath(_absolute(path, roots))
    except (OSError, ValueError):       # ValueError: yolda NUL (Python 3.10) -> yanıtsız bağlantı kopması yerine reddet
        return None
    if _is_secret(real) or _closed_state_path(real, roots):
        return None          # durum dizini ve sır dosyaları: dosya gezgininden asla okunmaz/yazılmaz
    for _key, root in roots:
        real_root = os.path.realpath(root)
        prefix = real_root if real_root.endswith(os.sep) else real_root + os.sep      # kök "/" ise "//" olmasın
        if real == real_root or real.startswith(prefix):
            return real
    return None


def _writable_roots(s: Session) -> List[Tuple[str, str]]:
    """Yıkıcı/yazan işlemler (sil, yeniden adlandır, düzenle, klasör aç) için kökler: YALNIZ proje kökü. Sağlayıcının meta
    kökleri (ör. claude transkript dizini) okunur/indirilir ama değiştirilmez."""
    return [(k, r) for k, r in roots_for_session(s) if k == "project"]


def _resolve_entry(path: str, roots: List[Tuple[str, str]]) -> Optional[str]:
    """`_resolve_within_roots` gibi ama SON bileşen symlink ise ÇÖZMEZ: dizin çözülür ve kök-içi doğrulanır, bağlantının
    kendisi döner (sil/yeniden adlandır bağlantıyı etkilesin, hedefini DEĞİL). Symlink değilse `_resolve_within_roots`."""
    try:
        lex = os.path.abspath(_absolute(path, roots))
        if os.path.islink(lex):
            parent = _resolve_within_roots(os.path.dirname(lex), roots)
            if parent is None:
                return None
            entry = os.path.join(parent, os.path.basename(lex))
            return None if _is_secret(entry) else entry
    except OSError:
        return None
    return _resolve_within_roots(path, roots)


def list_dir(s: Session, path: Optional[str]) -> dict:
    """`path` verilmezse session'ın İLK kökü (proje cwd'si) listelenir.
    Hata kodları ("no_roots"/"forbidden"/"not_found") `web.py`'de
    `files_<kod>` ERR anahtarına eşlenir."""
    roots = roots_for_session(s)
    if not roots:
        return {"ok": False, "error": "no_roots"}
    target = path or roots[0][1]
    real = _resolve_within_roots(target, roots)
    if real is None:
        return {"ok": False, "error": "forbidden"}
    if not os.path.isdir(real):
        return {"ok": False, "error": "not_found"}
    entries: List[dict] = []
    try:
        with os.scandir(real) as it:
            for entry in it:
                try:
                    is_dir = entry.is_dir(follow_symlinks=True)
                    st = entry.stat(follow_symlinks=True)
                except OSError:
                    continue  # kırık symlink/izin sorunu — sessizce atla, listenin geri kalanını bozma
                entries.append({"name": entry.name, "is_dir": is_dir, "symlink": entry.is_symlink(),
                                 "size": st.st_size, "mtime": st.st_mtime})
    except OSError:
        return {"ok": False, "error": "not_found"}
    entries.sort(key=lambda e: (not e["is_dir"], e["name"].lower()))
    return {"ok": True, "roots": [{"key": k, "path": p} for k, p in roots],
            "path": real, "entries": entries}


def _resolve_file(s: Session, path: str, max_bytes: int) -> Tuple[Optional[str], Optional[str]]:
    """`resolve_download`/`read_text`'in PAYLAŞTIĞI adım: kök-içi mi + gerçekten
    bir dosya mı + boyut sınırı içinde mi. (gerçek-yol, None) başarılı;
    (None, hata-kodu) başarısız — kodlar forbidden/not_found/too_large,
    `web.py`'de `files_<kod>` ERR anahtarına eşlenir."""
    roots = roots_for_session(s)
    real = _resolve_within_roots(path, roots)
    if real is None:
        return None, "forbidden"
    if not os.path.isfile(real):
        return None, "not_found"
    try:
        size = os.path.getsize(real)
    except OSError:
        return None, "not_found"
    if size > max_bytes:
        return None, "too_large"
    return real, None


def resolve_download(s: Session, path: str) -> Tuple[Optional[str], Optional[str]]:
    """(gerçek-yol, None) başarılı; (None, hata-kodu) başarısız."""
    return _resolve_file(s, path, MAX_DOWNLOAD_BYTES)


def _fd_path(fd: int) -> Optional[str]:
    """Açık tanıtıcının gerçek yolu (`/proc/self/fd`); /proc yoksa None."""
    try:
        return os.readlink(f"/proc/self/fd/{fd}")
    except OSError:
        return None


def open_resolved(real: str) -> Tuple[Optional[BinaryIO], Optional[str]]:
    """`_resolve_file`in döndürdüğü GERÇEK yolu okumak için açar: (dosya, None) ya da (None, not_found/forbidden); dosyayı
    çağıran kapatır. Doğrulama ile açma arasında bir ara dizin symlink'e çevrilmişse açılan dosya başka yerdedir: açıldıktan
    SONRA tanıtıcının yolu `real` ile karşılaştırılır (F4). `real` symlink'siz olduğundan fark = değişmiş yol."""
    for attempt in range(3):
        try:
            fd = os.open(real, os.O_RDONLY | os.O_CLOEXEC | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))
        except OSError:
            return None, "not_found"
        err: Optional[str] = "not_found"
        try:
            opened = _fd_path(fd)
            if opened is None:
                opened = os.path.realpath(real)
            if opened != real:
                if opened == real + " (deleted)" and attempt < 2:      # arada atomik yazımla (`os.replace`) yenilendi
                    err = None
                else:
                    err = "forbidden"
            elif stat.S_ISREG(os.fstat(fd).st_mode):
                f = os.fdopen(fd, "rb")
                fd = -1
                return f, None
        except OSError:
            pass
        finally:
            if fd >= 0:
                os.close(fd)
        if err:
            return None, err
    return None, "not_found"


def read_resolved(real: str, max_bytes: int) -> Tuple[Optional[bytes], Optional[str]]:
    """`open_resolved` + tüm içerik: (baytlar, None) ya da (None, not_found/forbidden/too_large)."""
    f, err = open_resolved(real)
    if f is None:
        return None, err
    with f:
        try:
            data = f.read(max_bytes + 1)
        except OSError:
            return None, "not_found"
    return (None, "too_large") if len(data) > max_bytes else (data, None)


def resolve_upload_target(s: Session, dir_path: Optional[str], filename: str,
                           overwrite: bool = False) -> Tuple[Optional[str], Optional[str]]:
    """`list_dir`'in YAZMA kardeşi — yükleme hedefini çözer. `dir_path`
    (verilmezse ilk kök) önce `_resolve_within_roots`'tan geçer (aynı tek
    kapı), SONRA `filename` `os.path.basename()`'le soyulur — `/`/`..`
    hiçbir şekilde hayatta kalamaz, bu yüzden birleşik hedefin AYRICA kök-içi
    doğrulamaya ihtiyacı yok (real_dir zaten kök-içi, safe_name'in kendisi
    dizin değiştiremez). (gerçek-yol, None) başarılı; (None, hata-kodu)
    başarısız — kodlar no_roots/forbidden/not_found (hedef dizin yok)/
    bad_filename/exists (overwrite=False iken zaten var)."""
    roots = _writable_roots(s)
    if not roots:
        return None, "no_roots"
    target_dir = dir_path or roots[0][1]
    real_dir = _resolve_within_roots(target_dir, roots)
    if real_dir is None:
        return None, "forbidden"
    if not os.path.isdir(real_dir):
        return None, "not_found"
    safe_name = os.path.basename((filename or "").strip())
    if not safe_name or safe_name in (".", "..") or "\x00" in safe_name:    # NUL: os.stat ValueError verip geçici dosyayı diskte bırakırdı
        return None, "bad_filename"
    dest = os.path.join(real_dir, safe_name)
    if _is_secret(dest):
        return None, "forbidden"
    if os.path.islink(dest):
        # Son bileşen symlink olabilir (dizin zaten çözüldü, dosya adı değil): hedefi köklerin DIŞINA çıkıyorsa reddet;
        # kök içindeyse gerçek yola çevir (asılı/dangling symlink dahil: realpath hedef var olmasa da çözer).
        real = _resolve_within_roots(dest, roots)
        if real is None:
            return None, "forbidden"
        dest = real
    if not overwrite and os.path.exists(dest):
        return None, "exists"
    return dest, None


def _tmp_name(dest: str, kind: str) -> str:
    """Hedefle AYNI dizinde, hedef adını İÇERMEYEN kısa geçici ad (NAME_MAX: 255 baytlık hedef adına ek soneki sığmazdı,
    ENAMETOOLONG; review cliops 2 Kas). Rastgele ek: eski yarım kalmış tmp (pid/thread yeniden kullanımı) O_EXCL'i bozmaz."""
    return os.path.join(os.path.dirname(dest), f".claudeops-{kind}-{os.getpid()}-{threading.get_ident()}-{uuid.uuid4().hex[:8]}.tmp")


def _rename_noreplace(src: str, dst: str) -> None:
    """`rename` ama hedef VARSA FileExistsError (boş dizin dahil sessizce ezmez). Linux `renameat2(RENAME_NOREPLACE)`;
    çekirdek/libc/FS desteklemiyorsa son-an `lexists` denetimli `os.rename` (kalan pencere dar; review cliops 2 Kas)."""
    try:
        import ctypes
        libc = ctypes.CDLL(None, use_errno=True)
        fn = libc.renameat2
        AT_FDCWD = -100
        if fn(AT_FDCWD, os.fsencode(src), AT_FDCWD, os.fsencode(dst), 1) == 0:      # 1 = RENAME_NOREPLACE
            return
        e = ctypes.get_errno()
        if e == errno.EEXIST or e == errno.ENOTEMPTY:
            raise FileExistsError(e, os.strerror(e), dst)
        if e not in (errno.ENOSYS, errno.EINVAL, errno.EPERM, errno.ENOTSUP, errno.EOPNOTSUPP):
            raise OSError(e, os.strerror(e), src)
    except (AttributeError, OSError) as ex:
        if isinstance(ex, FileExistsError) or (isinstance(ex, OSError) and getattr(ex, "filename", None) == src):
            raise
    if os.path.lexists(dst):
        raise FileExistsError(errno.EEXIST, os.strerror(errno.EEXIST), dst)
    os.rename(src, dst)


def _fsync_dir(path: str) -> None:
    """rename/link'in kendisi de kalıcı olsun (güç kesilirse dizin girdisi kaybolmasın); başarısızlık önemsiz."""
    try:
        dfd = os.open(path, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
    except OSError:
        return
    try:
        os.fsync(dfd)
    except OSError:
        pass
    finally:
        os.close(dfd)


@contextmanager
def _pinned_parent(real: str) -> Iterator[Optional[str]]:
    """Yazma yollarında doğrula-sonra-aç yarışı (F4): `real`in üst dizini BİR KEZ açılır, yolu denetlenir ve yazımın
    tamamı `/proc/self/fd/<n>/<ad>` üzerinden yapılır; sonradan symlink'e çevrilen ara dizin yazımı kök dışına
    götüremez. Dizin artık doğrulanan yerde değilse None. /proc yoksa `real` (eski davranış)."""
    parent = os.path.dirname(real)
    try:
        dfd = os.open(parent, getattr(os, "O_PATH", os.O_RDONLY) | getattr(os, "O_DIRECTORY", 0)
                      | getattr(os, "O_NOFOLLOW", 0) | os.O_CLOEXEC)
    except OSError:
        yield None
        return
    try:
        opened = _fd_path(dfd)
        if (opened if opened is not None else os.path.realpath(parent)) != parent:
            yield None
        else:
            yield real if opened is None else f"/proc/self/fd/{dfd}/{os.path.basename(real)}"
    finally:
        os.close(dfd)


def write_upload(dest: str, rfile, length: int, chunk_size: int, overwrite: bool = True) -> Optional[str]:
    """Gövdeyi `dest`e yazar: aynı dizinde O_EXCL|O_NOFOLLOW geçici dosyaya, TAM `length` bayt geldiyse `os.replace`.
    Hata kodu ya da None. Yarım gövde (istemci koptu) `incomplete`: geçici dosya silinir, mevcut hedef bozulmaz;
    `os.replace` symlink'i izlemez (hedef symlink ise bağın kendisi değişir, kök dışına yazılmaz).
    `overwrite=False`: hedef `os.link` ile ATOMİK oluşturulur; arada biri aynı adla dosya yazdıysa ezmez, `exists` döner
    (`resolve_upload_target`in varlık denetimi ile yazım arası yarış, review 2026-11-04 E13)."""
    if length <= 0:
        return "empty_body"         # sıfır baytlı gövde mevcut dosyayı boşaltmasın (uç zaten 400 verir; savunma derinliği, review cliops 2 Kas)
    with _pinned_parent(dest) as at:
        if at is None:
            return "forbidden"
        return _write_upload_at(at, rfile, length, chunk_size, overwrite)


def _write_upload_at(dest: str, rfile, length: int, chunk_size: int, overwrite: bool) -> Optional[str]:
    tmp = _tmp_name(dest, "upload")
    try:
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o644)
        try:
            fobj = os.fdopen(fd, "wb")
        except BaseException:
            os.close(fd)            # fdopen düşerse tanıtıcı sızmasın (review cops)
            raise
        with fobj as f:
            remaining = length
            while remaining > 0:
                chunk = rfile.read(min(chunk_size, remaining))
                if not chunk:
                    break
                f.write(chunk)
                remaining -= len(chunk)
            if remaining <= 0:
                f.flush()
                os.fsync(f.fileno())        # replace'ten ÖNCE kalıcı: güç kesilirse boş/yarım hedef kalmasın
        if remaining > 0:
            os.unlink(tmp)
            return "incomplete"
        try:    # üzerine yazılan dosyanın izinleri (ör. +x) korunur
            if not os.path.islink(dest):
                os.chmod(tmp, os.stat(dest).st_mode & 0o777)      # setuid/setgid/sticky TAŞINMAZ (yalnız rwx)
        except OSError:
            pass
        if overwrite:
            os.replace(tmp, dest)
        else:
            try:
                os.link(tmp, dest)
                os.unlink(tmp)
            except FileExistsError:
                os.unlink(tmp)
                return "exists"
            except OSError as le:
                if le.errno not in (errno.EPERM, errno.ENOTSUP, errno.EOPNOTSUPP, errno.EXDEV, errno.EMLINK):
                    raise
                # hard link'siz dosya sistemi: eski yol (son anda yeniden denetle, kalan yarış penceresi dar)
                if os.path.lexists(dest):
                    os.unlink(tmp)
                    return "exists"
                os.replace(tmp, dest)
    except OSError as e:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        return f"io_error: {e}"
    except ValueError as e:         # beklenmeyen biçim hatası (NUL vb.): 200 MiB'a kadar geçici dosya diskte kalmasın
        try:
            os.unlink(tmp)
        except OSError:
            pass
        return f"io_error: {e}"
    _fsync_dir(os.path.dirname(dest))
    return None


def _is_a_root(real: str, roots: List[Tuple[str, str]]) -> bool:
    """Silme/yeniden-adlandırma bir KÖKÜN KENDİSİNİ hedef alıyor mu? — bu
    ikisi (upload/mkdir'in aksine) kökün İÇİNDEKİ bir şeyi değil, kökün
    kendisini de hedef alabilir (`path` bir root'un tam kendisiyse), o
    durumda izin verilmez: `roots_for_session()`'ın ürettiği "project"/
    "claude-transcripts" gibi bir kök silinir/adı değişirse o session'ın
    dosya gezicisi kalıcı olarak kırılır."""
    return any(real == os.path.realpath(r) for _key, r in roots)


def delete_path(s: Session, path: str) -> dict:
    """Dosya YA DA dizin sil (dizin ise `resolve_download`/`_resolve_file`'ın
    aksine İÇERİĞE/boyuta bakmadan, `shutil.rmtree` ile içindekilerle
    birlikte — bir upload/mkdir'le oluşturulmuş bir klasörü geri almanın
    doğal yolu). Geri dönüşü YOK (çöp kutusu/trash yok, kişisel/tek-kullanıcı
    araç) — çağıran taraf (web.py) onayı ZATEN almış olmalı."""
    roots = _writable_roots(s)
    real = _resolve_entry(path, roots)      # symlink ise bağlantının KENDİSİ (hedefi rmtree'lenmez)
    if real is None:
        return {"ok": False, "error": "forbidden"}
    if _is_a_root(real, roots):
        return {"ok": False, "error": "is_root"}
    if not os.path.lexists(real):
        return {"ok": False, "error": "not_found"}
    if _holds_state_dir(real):
        return {"ok": False, "error": "forbidden"}
    with _pinned_parent(real) as at:        # S26: doğrulama ile silme arasında ara dizin bağa çevrilirse kök dışı silinmesin
        if at is None:
            return {"ok": False, "error": "forbidden"}
        try:
            if os.path.isdir(at) and not os.path.islink(at):
                shutil.rmtree(at)
            else:
                os.remove(at)
        except OSError as e:
            return {"ok": False, "error": "io_error", "detail": str(e)}
    return {"ok": True}


def rename_path(s: Session, path: str, new_name: str) -> dict:
    """Aynı dizin İÇİNDE yeniden adlandırma — bir `mv` (dizinler-arası
    taşıma) DEĞİL, `new_name` yine `os.path.basename()`'le soyulur (upload'un
    `filename`'iyle AYNI disiplin). Hedef zaten aynı isimse no-op başarı
    (hata değil — kullanıcı ismi hiç değiştirmeden 'kaydet'e basmış gibi)."""
    roots = _writable_roots(s)
    real = _resolve_entry(path, roots)
    if real is None:
        return {"ok": False, "error": "forbidden"}
    if _is_a_root(real, roots):
        return {"ok": False, "error": "is_root"}
    if not os.path.lexists(real):
        return {"ok": False, "error": "not_found"}
    if _holds_state_dir(real):
        return {"ok": False, "error": "forbidden"}
    safe_name = os.path.basename((new_name or "").strip())
    if not safe_name or safe_name in (".", ".."):
        return {"ok": False, "error": "bad_filename"}
    new_real = os.path.join(os.path.dirname(real), safe_name)
    if _is_secret(new_real):
        return {"ok": False, "error": "forbidden"}
    if new_real == real:
        return {"ok": True, "path": real}
    with _pinned_parent(real) as at:        # S26: eski ve yeni ad aynı dizinde, tek sabitleme ikisine yeter
        if at is None:
            return {"ok": False, "error": "forbidden"}
        err = _rename_at(at, os.path.join(os.path.dirname(at), safe_name))
    return err or {"ok": True, "path": new_real}


def _rename_at(real: str, new_real: str) -> Optional[dict]:
    """None = yapıldı; yoksa hata yanıtı."""
    if os.path.lexists(new_real):      # dangling symlink de "var" sayılır (exists onu yok görüp sessizce ezerdi)
        return {"ok": False, "error": "exists"}
    try:
        if os.path.isdir(real) and not os.path.islink(real):
            _rename_noreplace(real, new_real)   # dizinler hard-link'lenemez; RENAME_NOREPLACE: araya giren (boş) dizini ezmez
        else:
            # link() hedef VARSA FileExistsError verir (kontrol+yazma atomik): os.rename lexists'ten sonra araya giren
            # bir dosyayı sessizce EZERDİ.
            try:
                os.link(real, new_real, follow_symlinks=False)
                try:
                    os.unlink(real)
                except OSError:
                    try:        # eski ad silinemedi: iki adda birden kalmasın, yeni bağı geri al
                        os.unlink(new_real)
                    except OSError:
                        pass
                    raise
            except FileExistsError:
                raise
            except OSError as le:
                if le.errno not in (errno.EPERM, errno.ENOTSUP, errno.EOPNOTSUPP, errno.EXDEV, errno.EMLINK):
                    raise
                # hard link'siz/yasaklı FS (review R-2): eski yol, son anda yeniden denetle
                _rename_noreplace(real, new_real)
    except FileExistsError:
        return {"ok": False, "error": "exists"}
    except OSError as e:
        return {"ok": False, "error": "io_error", "detail": str(e)}
    return None


def make_folder(s: Session, dir_path: Optional[str], folder_name: str) -> dict:
    """`resolve_upload_target`'ın AYNI deseni ama dosya değil dizin
    oluşturuyor — TEK seviye (`os.mkdir`, `os.makedirs` DEĞİL: "burada bir
    klasör" niyeti, ara dizinleri kendiliğinden icat eden derin bir yol
    değil)."""
    roots = _writable_roots(s)
    if not roots:
        return {"ok": False, "error": "no_roots"}
    target_dir = dir_path or roots[0][1]
    real_dir = _resolve_within_roots(target_dir, roots)
    if real_dir is None:
        return {"ok": False, "error": "forbidden"}
    if not os.path.isdir(real_dir):
        return {"ok": False, "error": "not_found"}
    safe_name = os.path.basename((folder_name or "").strip())
    if not safe_name or safe_name in (".", ".."):
        return {"ok": False, "error": "bad_filename"}
    dest = os.path.join(real_dir, safe_name)
    if _is_secret(dest):
        return {"ok": False, "error": "forbidden"}
    if os.path.exists(dest):
        return {"ok": False, "error": "exists"}
    with _pinned_parent(dest) as at:        # S26
        if at is None:
            return {"ok": False, "error": "forbidden"}
        try:
            os.mkdir(at)
        except FileExistsError:             # exists denetimi ile mkdir arası yarış: yanıltıcı io_error değil
            return {"ok": False, "error": "exists"}
        except OSError as e:
            return {"ok": False, "error": "io_error", "detail": str(e)}
    return {"ok": True, "path": dest}


def read_text(s: Session, path: str) -> Tuple[Optional[str], Optional[str]]:
    """İnline "görüntüle" için: (metin, None) başarılı; (None, hata-kodu)
    başarısız. `MAX_VIEW_BYTES` (indirmeden çok daha küçük) sınırını kullanır.
    Binary bir dosya yanlışlıkla istenirse `errors="replace"` sayesinde
    ÇÖKMEZ (okunabilir olmayan baytlar U+FFFD olur) — frontend hangi
    uzantılar için "görüntüle" göstereceğine kendi karar verir, burası
    savunmacı bir son kapı."""
    real, err = _resolve_file(s, path, MAX_VIEW_BYTES)
    if err:
        return None, err
    data, err = read_resolved(real, MAX_VIEW_BYTES)
    if err:
        return None, err
    return io.TextIOWrapper(io.BytesIO(data), encoding="utf-8", errors="replace").read(), None      # satır sonları açık dosyadaki gibi


CREATABLE_DOCS = ("TODO.md", "TOBEDECIDED.md", "DONE.md")     # `create` yalnız bu proje not dosyaları için (uzak fikir aktarımı, 21 Kas)


def write_text(s: Session, path: str, content: str, create: bool = False) -> dict:
    """İnline "düzenle"nin KAYDETME tarafı — `read_text`'in yazma karşılığı,
    VAR OLAN bir dosyanın içeriğini değiştirir. Yeni dosya oluşturmak upload'un
    işi; tek istisna `create=True` ile `CREATABLE_DOCS` (TODO/TOBEDECIDED/DONE.md),
    o da atomik (tam dosya ya da hiç) ve var olanın üzerine yazmaz. `MAX_VIEW_BYTES` ile aynı sınır (görüntüleyemediğin
    kadar büyük bir şeyi düzenleyemezsin de).

    `atomic_json.py`'nin dersini burada da uyguluyor (bkz. o dosyanın
    docstring'i, 2026-09-10 canlı race): tmp dosya adına pid+thread-id
    eklenmezse aynı dosyaya eşzamanlı iki kaydetme isteği birbirinin tmp'ını
    yiyip `os.replace`'i `FileNotFoundError`'a düşürebilir. Hedef zaten
    realpath ile çözüldüğü (`_resolve_within_roots`) için `real` üzerinde
    doğrudan yazmak WEB-02'nin upload/son-bileşen symlink riskini taşımıyor
    (delete_path/rename_path'in `real` üzerinde çalışmasıyla aynı gerekçe).
    `real` zaten son bileşeni de çözülmüş GERÇEK yoldur: kullanıcı bir symlink
    adı verdiyse yazılan şey symlink'in kendisi değil, kök içinde kalan HEDEF
    dosyadır (`os.replace` o gerçek yolu yeniler). Güvenlik `realpath`'in
    köklerin içinde kalmasından gelir; `os.replace`'in symlink'e özel bir
    koruması yoktur (`write_upload`'ın aksine orada ad çözülmeden replace edilir)."""
    roots = _writable_roots(s)
    real = _resolve_within_roots(path, roots)
    if real is None:
        return {"ok": False, "error": "forbidden"}
    if not os.path.isdir(os.path.dirname(real)):
        return {"ok": False, "error": "not_found"}
    with _pinned_parent(real) as at:
        if at is None:
            return {"ok": False, "error": "forbidden"}
        return _write_text_at(at, content, create)


def _write_text_at(real: str, content: str, create: bool) -> dict:
    if not os.path.isfile(real):
        if not (create and os.path.basename(real) in CREATABLE_DOCS and os.path.isdir(os.path.dirname(real))
                and not os.path.lexists(real)):
            return {"ok": False, "error": "not_found"}
        try:
            n_new = len(content.encode("utf-8"))
        except UnicodeError as e:
            return {"ok": False, "error": "bad_encoding", "detail": str(e)}
        if n_new > MAX_VIEW_BYTES:
            return {"ok": False, "error": "too_large"}
        tmp = _tmp_name(real, "create")
        try:
            fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                f.write(content)
                f.flush()
                os.fsync(f.fileno())
            _rename_noreplace(tmp, real)      # yarışta var olan dosyayı ezmez; yarım hedef hiç görünmez
            _fsync_dir(os.path.dirname(real))
        except OSError as e:
            try:
                os.remove(tmp)
            except OSError:
                pass
            return {"ok": False, "error": "io_error", "detail": str(e)}
        return {"ok": True, "created": True}
    try:
        with open(real, "rb") as _rf:
            old = _rf.read(MAX_VIEW_BYTES + 1)
    except OSError:
        old = b""
    try:
        old.decode("utf-8")
    except UnicodeDecodeError:
        # UTF-8 olmayan dosya `read_text` (errors="replace") ile U+FFFD'li görünür; geri yazmak özgün baytları SESSİZCE bozardı
        return {"ok": False, "error": "bad_encoding", "detail": "dosya UTF-8 değil: düzenle/kaydet veri kaybettirirdi"}
    if b"\r\n" in old and b"\n" not in old.replace(b"\r\n", b""):
        content = content.replace("\r\n", "\n").replace("\n", "\r\n")      # tutarlı CRLF dosya CRLF kalır
    try:
        n_bytes = len(content.encode("utf-8"))
    except UnicodeError as e:      # eşleşmemiş vekil karakter vb.: çökme / çöp tmp yok (review cliops 2 Kas)
        return {"ok": False, "error": "bad_encoding", "detail": str(e)}
    if n_bytes > MAX_VIEW_BYTES:
        return {"ok": False, "error": "too_large"}
    tmp = _tmp_name(real, "save")
    try:
        mode = stat.S_IMODE(os.stat(real).st_mode) & 0o777      # os.replace izinleri KAYNAKTAN alır: 0600/+x korunsun; setuid/setgid/sticky TAŞINMAZ (yükleme ile aynı)
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, mode)
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(content)
            f.flush()
            os.fsync(f.fileno())                         # replace'ten ÖNCE kalıcı: güç kesilirse boş/yarım dosya kalmasın
        os.chmod(tmp, mode)                              # umask açılışta biti kırpmış olabilir
        os.replace(tmp, real)
        _fsync_dir(os.path.dirname(real))                # rename de kalıcı olsun (4B R-6)
    except OSError as e:
        try:
            os.remove(tmp)
        except OSError:
            pass
        return {"ok": False, "error": "io_error", "detail": str(e)}
    return {"ok": True}


def resolve_path(s: Session, path: Optional[str]) -> Tuple[Optional[str], Optional[str]]:
    """`path` verilmezse session'ın İLK kökü (proje cwd'si) kullanılır — ör.
    "VS Code'da aç": tek bir dosya adı verilmemişse tüm projeyi aç. `resolve_
    download`/`read_text`'ten farkı: dosya YA DA dizin olabilir, boyut sınırı
    yok (içerik OKUNMUYOR, sadece var olan bir yola işaret etmesi yeterli).
    (gerçek-yol, None) başarılı; (None, hata-kodu) başarısız."""
    roots = roots_for_session(s)
    if not roots:
        return None, "no_roots"
    target = path or roots[0][1]
    real = _resolve_within_roots(target, roots)
    if real is None:
        return None, "forbidden"
    if not os.path.exists(real):
        return None, "not_found"
    return real, None


def validate_candidates(s: Session, candidates: List[str]) -> List[str]:
    """Terminal çıktısında regex'le yakalanan dosya-yolu ADAYLARINDAN
    GERÇEKTEN var olan + izin verilen dosyalara karşılık gelenleri (sırayı
    koruyarak, dedup'lanmış) döndürür — regex kendi başına güvenilir değil
    (2026-09-05, dönemin kendi notu: "salt regex güvenilir olmayabilir"),
    bu fonksiyon o filtrenin KENDİSİ. Dizinler/uzak-kök-dışı/var-olmayan
    yollar sessizce elenir, hata döndürmez (caller için 'aday listesi' — bir
    tanesinin geçersiz olması diğerlerini etkilemez)."""
    roots = roots_for_session(s)
    if not roots:
        return []
    seen = set()
    out: List[str] = []
    for c in candidates:
        real = _resolve_within_roots(c, roots)
        if real and real not in seen and os.path.isfile(real):
            seen.add(real)
            out.append(real)
    return out
