"""Dosya-tabanlı JSON state'ten SQLite deposuna GEÇİŞ adaptörü (K5): `store_backend` = files | dual | db.

  files (varsayılan, bugünkü davranış): yalnız dosya. DB'ye dokunulmaz.
  dual : yaz = DB + dosya; oku = DOSYA (doğruluk kaynağı; DB gölge kopya, fark `drift` diye loglanıp DB dosyaya uydurulur);
         dosya yoksa DB'den okunur, DB'de yoksa dosyadan alınır (tembel içe aktarma).
  db   : (yalnız `DB_READY` belgeler) oku = DB (yoksa dosyadan tek seferlik içe aktarma); yaz = DB + dosya AYNASI
         (mtime/listdir tabanlı kod için; ayna hatası yalnız loglanır). Elle düzenleme okunmaz.
Kip seçimi: ortam `CLAUDEOPS_STORE_BACKEND`, yoksa settings.json `store_backend` (ham okunur: settings.py de ileride
bu modülü kullanabilsin diye döngüsel içe aktarma YOK), yoksa `files`. DB hatası (kilit/bozuk) dosya yoluna düşer ve
diag.log'a yazılır: geçiş hiçbir zaman okumayı/yazmayı kırmasın. Geri dönüş = kipi `files` yapmak.
"""
from __future__ import annotations
import json
import os
import threading
import time
from typing import Any, Optional

from . import atomic_json, jsonbound

MODES = ("files", "dual", "db")
_CACHE = {"at": 0.0, "mode": "files"}
_LOCK = threading.Lock()


def backend() -> str:
    env = (os.environ.get("CLAUDEOPS_STORE_BACKEND") or "").strip().lower()
    if env in MODES:
        return env
    now = time.time()
    with _LOCK:
        if now - _CACHE["at"] < 5.0:
            return _CACHE["mode"]
        mode = "files"
        path = None
        try:
            from .paths import CLAUDEOPS_DIR
            path = os.path.join(CLAUDEOPS_DIR, "settings.json")
            with open(path, encoding="utf-8") as f:
                v = str((jsonbound.load(f) or {}).get("store_backend") or "").strip().lower()      # derin belge: `ValueError`
            if v in MODES:
                mode = v
            _CACHE["good"] = (path, mode)
        except FileNotFoundError:
            pass
        except (OSError, ValueError, AttributeError):
            # bozuk/okunamayan ayar dosyası canlı `db` kipini sessizce `files`a çevirmesin (TBD#374 S2/S7)
            good = _CACHE.get("good")
            if good and good[0] == path:
                mode = good[1]
        _CACHE.update(at=now, mode=mode)
        return mode


# `db` kipinde YALNIZ okuyucuları tamamen DB'ye bağlanmış belgeler DB-tek-kaynak olur; diğerleri `db` istense bile `dual`
# (dosya doğruluk kaynağı, DB gölge) davranır. Yeni belgenin okuyucusu DB'ye bağlanınca buraya eklenir.
DB_READY = {"hosts", "steward/quota", "claude_models", "agy_sids", "snapshots", "instances"}   # claude_models: makine üretir (model_freshness), elle düzenlenmez; 12 Kas göç Adım B
# Önekle DB'ye geçen belgeler (2026-11-08 cutover): değnekçi/reviewer durumu (`steward/...`). Yalnız claudeops okur/yazar;
# dual kipte okuyucu-yazar yarışı (DB yazıldı, dosya henüz yazılmadı) sahte drift üretip DB'yi eski değere geri alıyordu.
DB_READY_PREFIXES = ("steward/", "orchestration/")   # orchestration/: 12 Kas göç Adım D (draft, runs/<id>; `list_runs` listdir AYNAYA bağlı kalır)


_EXT_PREFIXES: set = set()     # K8: eklentinin `register_doc_prefix` ile DB-doğruluk kaynağı yaptığı önekler


def register_doc_prefix(prefix: str) -> None:
    """K8: `prefix/` altındaki belgeler DB-tek-kaynak olur (çekirdek adı bilmez). Boş/`/`'sız önek reddedilir."""
    if not isinstance(prefix, str) or not prefix.endswith("/") or len(prefix) < 3 or prefix.startswith("/"):
        raise ValueError(f"invalid doc prefix: {prefix!r}")
    _EXT_PREFIXES.add(prefix)


def db_ready(name: str) -> bool:
    return name in DB_READY or name.startswith(DB_READY_PREFIXES) or (bool(_EXT_PREFIXES) and name.startswith(tuple(_EXT_PREFIXES)))


_DIRTY: set = set()   # `db` kipinde DB yazımı başarısız olan belgeler: dosya daha yeni, sonraki okuma dosyadan geri alır.
# Yalnız kalıcı iz (`<belge>.json.dirty`) da YAZILAMAZSA kullanılır; iz varken doğruluk izdedir (öteki süreçler de görür, F10-2)


def _mark_path(path: str) -> str:
    return path + ".dirty"


def _mark_dirty(name: str, path: str) -> None:
    """Dosya DB'den yeni: izi (yazım anı) bırak. Dosya yazıldıktan SONRA çağrılır (okuyan eski dosyayı almasın)."""
    try:
        atomic_json.atomic_write_text(_mark_path(path), repr(time.time()), mode=0o600)
    except OSError as e:
        _log(f"dirty mark {name}: {e!r}")
        _DIRTY.add(name)


def _dirty_since(path: str) -> Optional[float]:
    """İzin anı; iz yoksa None. Okunamayan/bozuk iz 'şimdi' sayılır (dosya yeni kabul edilir, veri kaybolmasın)."""
    try:
        with open(_mark_path(path), encoding="utf-8") as f:
            return float(f.read())
    except FileNotFoundError:
        return None
    except (OSError, ValueError):
        return time.time()


def is_dirty(name: str, path: str) -> bool:
    return name in _DIRTY or os.path.lexists(_mark_path(path))


def clear_dirty(name: str, path: str) -> None:
    _DIRTY.discard(name)
    try:
        os.unlink(_mark_path(path))
    except OSError:
        pass


def _recover(st: Any, name: str, path: str, on_corrupt: Any) -> Any:
    """Kirli belgeyi dosyadan DB'ye al; değer ya da `_MISSING` (dosya okunamadı ya da DB izden sonra yazılmış: DB geçerli).
    Karşılaştırma ve yazım tek DB işleminde: arada başka sürecin yazdığı yeni değer ezilmez."""
    since = _dirty_since(path)
    got = [_MISSING]
    stale = []

    def fn(_cur: Any) -> Any:
        row = st._doc_stamp(name)
        if since is not None and row is not None and row[1] > since:
            stale.append(True)
            return None
        got[0] = _file_read(path, _MISSING, on_corrupt)
        return None if got[0] is _MISSING else got[0]

    st.update_doc(name, fn)
    if got[0] is _MISSING and not stale and os.path.exists(path):
        return _MISSING                          # bozuk dosya: iz kalır
    if _dirty_since(path) == since:              # bu arada yeni bir başarısız yazım olduysa onun izi kalsın
        clear_dirty(name, path)
    if got[0] is not _MISSING:
        _log(f"recover {name}: DB dosyadan yeniden yazıldı")
    return got[0]


def name_for(path: str) -> str:
    """`CLAUDEOPS_DIR` altındaki yoldan belge adı: `steward/stewards/rev/questions.json` -> `steward/stewards/rev/questions`."""
    from .paths import CLAUDEOPS_DIR
    rel = os.path.relpath(os.path.realpath(path), os.path.realpath(CLAUDEOPS_DIR))
    return rel[:-5] if rel.endswith(".json") else rel


def _effective(name: str) -> str:
    m = backend()
    return "dual" if (m == "db" and not db_ready(name)) else m


def _db_ok(path: str) -> bool:
    """DB YALNIZ `CLAUDEOPS_DIR` altındaki yollar için kullanılır: testlerin geçici yolları (ya da başka dizin) gerçek
    DB'yi kirletmesin; dışarıdaki yol her zaman `files` gibi davranır."""
    try:
        from .paths import CLAUDEOPS_DIR
        root = os.path.realpath(CLAUDEOPS_DIR) + os.sep
        return (os.path.realpath(path) + os.sep).startswith(root)
    except Exception:
        return False


def _log(msg: str) -> None:
    try:
        from .diaglog import diag_log
        diag_log("statedocs " + msg)
    except Exception:
        pass


def _file_read(path: str, default: Any, on_corrupt: Any = None) -> Any:
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except ValueError:
        if on_corrupt is not None:          # bozuk dosya: çağıranın kanıt yedeği (ör. steward `.corrupt-<ts>`)
            try:
                on_corrupt(path)
            except Exception:
                pass
        return default
    except OSError:
        return default


_MISSING = object()


_SYNCED: dict = {}   # ad -> (mtime_ns, size) en son DB ile eşitlenmiş dosya imzası (büyük dosyada her okumada DB karşılaştırma YOK)


def _sig(path: str):
    try:
        st = os.stat(path)
        return (st.st_mtime_ns, st.st_size)
    except OSError:
        return None


_FALLBACKS: dict = {}   # ad -> db okuması hata verip dosyaya düşme sayısı (düşen okuma önbelleğe girmesin)


def _db_stamp(name: str, path: str) -> Optional[tuple]:
    """db kipinde okuyucu önbelleğinin damgası (DB satır sürümü + yazım anı). None = önbelleğe ALMA: kip db değil, yol
    durum dizini dışında, son DB yazımı başarısız (dosya daha yeni), satır yok ya da DB okunamıyor."""
    if _effective(name) != "db" or not _db_ok(path) or is_dirty(name, path):
        return None
    try:
        from .store import default_store
        st = default_store()
        row = st._doc_stamp(name)
    except Exception:
        return None
    return None if row is None else (str(st.path), row, _FALLBACKS.get(name, 0))


def db_truth(name: str, path: str) -> Any:
    """AYNA dosya bozukken kullanılacak DB değeri. None = DB doğruluğu kesin değil (kip db değil, yol durum dizini
    dışında, son DB yazımı başarısız, satır yok ya da DB okunamıyor): çağıran bozuk dosyayı reddetsin."""
    if _effective(name) != "db" or not _db_ok(path) or is_dirty(name, path):
        return None
    try:
        from .store import default_store
        return default_store().get_doc(name)
    except Exception as e:
        _log(f"read {name}: {e!r} (ayna bozuk)")
        return None


def read_json(name: str, path: str, default: Any = None, *, file_truth: bool = True, on_corrupt: Any = None) -> Any:
    """`dual`: DOSYA doğruluk kaynağı, DB gölge kopya (uzun yaşayan eski kodlu süreçler yalnız dosyaya yazabilir; elle düzenleme
    ezilmez). Dosya imzası (mtime,size) son eşitlemeden değiştiyse DB ile karşılaştırılır, fark loglanır ve DB uydurulur;
    dosya yoksa DB'den okunur. `db`: DB tek kaynak (dosya yoksa tek seferlik içe aktarma). `file_truth=False`: dual'de de DB önce."""
    mode = _effective(name)
    if mode == "files" or not _db_ok(path):
        return _file_read(path, default, on_corrupt)
    try:
        from .store import default_store
        st = default_store()
        if mode == "dual" and file_truth:
            sg0 = _sig(path)                       # imza OKUMADAN ÖNCE: okuma ile imza arasında başka yazar araya girerse eski değer v2 imzasıyla eşitlenmiş sayılmasın
            v = _file_read(path, _MISSING, on_corrupt)
            if v is not _MISSING:
                sg = sg0
                if _SYNCED.get(name) != sg:
                    have = st.get_doc(name, _MISSING)
                    if have != v:
                        # DB'de hiç yoksa bu drift DEĞİL, ilk içe aktarmadır (gölgeden önce yazılmış, sonra ilk kez okunan dosya);
                        # "drift" yalnız iki kopya ayrıştığında loglanır (cutover'ın 48 sa temiz-drift ölçütü bunu sayar)
                        _log(f"import {name}: DB'de yoktu, dosyadan alındı" if have is _MISSING else f"drift {name}: DB dosyaya uyduruldu")
                        st.set_doc(name, v)
                    if _sig(path) == sg0:          # okurken değişmediyse işaretle; değiştiyse sonraki okuma yeniden karşılaştırır
                        _SYNCED[name] = sg
                return v
            v = st.get_doc(name, _MISSING)
            return default if v is _MISSING else v
        if is_dirty(name, path):                            # son DB yazımı başarısızdı (bu ya da başka süreç): dosya daha yeni
            v = _recover(st, name, path, on_corrupt)
            if v is not _MISSING:
                return v
        v = st.get_doc(name, _MISSING)
        if v is not _MISSING:
            return v
        v = _file_read(path, _MISSING, on_corrupt)          # DB'de yok: dosyadan tembel içe aktarma
        if v is not _MISSING:
            st.set_doc(name, v)
            return v
        return default
    except Exception as e:                       # DB sorunu geçişi kırmasın
        _FALLBACKS[name] = _FALLBACKS.get(name, 0) + 1
        _log(f"read {name}: {e!r} -> dosya")
        return _file_read(path, default, on_corrupt)


def write_json(name: str, path: str, obj: Any, *, mode: Optional[int] = None, writer: Any = None) -> None:
    """`writer`: çağıran modülün KENDİ `atomic_write_json` sembolü. Testler o sembolü taklit eder (gerçek dosyaya yazmasın diye);
    taklit edilmişse (`atomic_json.atomic_write_json` ile aynı nesne DEĞİLSE) DB'ye HİÇ dokunulmaz ve yalnız o yazıcı çağrılır:
    taklit edilen yazımın gerçek DB'yi/ayarı ezmesi (2026-11-03 settings.json kazası) böylece imkânsız."""
    wr = writer if writer is not None else atomic_json.atomic_write_json
    be = _effective(name)
    if not _db_ok(path) or wr is not atomic_json.atomic_write_json:
        be = "files"
    db_failed = False
    if be != "files":
        try:
            from .store import default_store
            default_store().set_doc(name, obj)
        except Exception as e:
            db_failed = True
            _log(f"write {name}: {e!r}")
            if be == "db":
                wr(path, obj, mode=mode)   # DB yazılamadıysa veri kaybolmasın
                _mark_dirty(name, path)    # sonraki okuma (hangi süreçte olursa) dosyadan alır ve DB'ye yeniden yazar
                return
        else:
            clear_dirty(name, path)
    if be == "db":
        # Dosya AYNA olarak yazılmaya devam eder (doğruluk kaynağı DB): mtime/varlık tabanlı kod (sahiplik önbelleği,
        # kimlik/kart keşfi `listdir`) ve geri dönüş (`store_backend=dual`) için. Okuyucu dosyaya BAKMAZ.
        try:
            wr(path, obj, mode=mode)
        except Exception as e:
            _log(f"mirror {name}: {e!r}")
        return
    if be in ("files", "dual"):
        wr(path, obj, mode=mode)
        if be == "dual":
            if db_failed:                      # DB bayat: imzayı unut ki sonraki okuma karşılaştırıp DB'yi uydursun
                _SYNCED.pop(name, None)
            else:
                _SYNCED[name] = _sig(path)     # bu yazımla DB zaten eşit: ilk okumada gereksiz karşılaştırma yok


_MIRROR_N = {}
_MIRROR_KEEP = 200000
_MIRROR_EVERY = 2000


def mirror_log(stream: str, path: str, entry: Any) -> None:
    """Dosya günlüğüne yazılan satırı DB `log` akışına da ekle (dual/db). SESSİZ: hata yutulur (günlük best-effort;
    `_log` ÇAĞRILMAZ: diag_log -> mirror_log -> _log -> diag_log döngüsü olmasın). Akış `_MIRROR_EVERY` eklemede bir kırpılır."""
    try:
        if backend() == "files" or not _db_ok(path):
            return
        from .store import default_store
        st = default_store()
        st.append_log(stream, entry)
        n = _MIRROR_N.get(stream, 0) + 1
        _MIRROR_N[stream] = n
        if n % _MIRROR_EVERY == 0:
            st.trim_log(stream, _MIRROR_KEEP)
    except Exception:
        pass


_TSV_FILES = ("roster.tsv", "models.tsv")


def shadow_tsv(path: str, *, force: bool = False) -> None:
    """`roster.tsv`/`models.tsv` dosyasının GÜNCEL içeriğini DB `tsv_rows` tablosuna eşitle (gölge; dosya doğruluk kaynağı).
    Dosya imzası (mtime,size) son eşitlemeden değişmediyse atlanır (okuyucuda ucuz çağrı); `force` = yazımdan hemen sonra.
    Elle/bash/eski kodla yapılan düzenlemeler de bir sonraki okumada yakalanır. SESSİZ: hata yutulur (geçişi kırmasın)."""
    try:
        if backend() == "files" or os.path.basename(path) not in _TSV_FILES or not _db_ok(path):
            return
        sg = _sig(path)
        key = "tsv:" + name_for(path)
        if not force and key in _SYNCED and _SYNCED[key] == sg:
            return
        try:
            with open(path, encoding="utf-8") as f:
                text = f.read()
        except FileNotFoundError:
            from .store import default_store
            st = default_store()
            if st.tsv_text(name_for(path)) is not None:
                st.delete_tsv(name_for(path))      # silinen dosyanın gölgesi DB'de eski içerikle kalmasın (export yanıltmasın)
            _SYNCED[key] = sg
            return
        from .store import default_store
        st = default_store()
        if (st.tsv_text(name_for(path)) or "") != text:     # boş dosya: None == "" (gereksiz yeniden yazım yok)
            st.replace_tsv(name_for(path), text)
        _SYNCED[key] = sg
    except Exception as e:
        _log(f"shadow_tsv {path}: {e!r}")
