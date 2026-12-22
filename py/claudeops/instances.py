"""Instance kaydı: ~/.claude/claudeops/instances.json.

Blueprint = roster.tsv satırı. Instance = bir blueprint'ten (ya da diag'dan) açılan,
roster'a YAZILMAYAN session. "Çalışıyor mu" burada tutulmaz, hep canlı proc
taramasından türetilir. İsimler asla tekrar kullanılmaz (claude resume'u jsonl
customTitle'ına, remote-control bridge'i isme bağlı) — bu yüzden "Unut" kaydı
silmez, `forgotten` işaretiyle Geçmiş'ten gizler.
"""
from __future__ import annotations
import datetime
import hashlib
import json
import marshal
import os
import re
import threading
import time
from contextlib import contextmanager
from typing import Callable, Dict, Optional

from .atomic_json import LockError, atomic_write_json, flock_bounded, _open_lock_file, _write_corrupt_copy
from .diaglog import diag_log
from .paths import CLAUDEOPS_DIR

INSTANCES_JSON = os.path.join(CLAUDEOPS_DIR, "instances.json")
_LOCK_PATH = INSTANCES_JSON + ".lock"
_VERSION = 1

# `_generate_new_chat_name`'in ürettiği şekil: <blueprint><YYYYMMDD>[_N...]
AUTO_NAME_RE = re.compile(r"^([a-z][a-z0-9]*?)(\d{8})((?:_\d+)*)$")
# Tarihten sonra elle ek almış türevler de (mtsyn20260909fablereview) bu şekle uyar.
DERIVED_NAME_RE = re.compile(r"^([a-z][a-z0-9]*?)(\d{8})(?!\d)([a-z0-9_]*)$")      # (?!\d): rakamla biten taban (ysf2+20261105) tarihi kaydırmasın

DIAG_PREFIX = "diag"


class InstancesCorrupt(RuntimeError):
    pass


_cache_key: Optional[tuple] = None
_cache: Dict[str, dict] = {}
_cache_lock = threading.Lock()   # files kipi: anahtar ve veri birlikte güncellenir (yarışta bayat veri yeni anahtarla kalmasın)
_db_cache: Optional[tuple] = None      # db kipi: (DB damgası, kayıtlar); TEK atama (iş parçacıkları yarım çift görmesin)


def read_strict() -> dict:
    """Eksikse boş şekil; bozuksa InstancesCorrupt (yazıcılar üstüne yazmasın diye). db kipinde bozuk olan yalnız ayna
    ise DB satırı döner, aynanın ham hali `.corrupt-<sha8>` olarak saklanır."""
    from . import statedocs
    try:
        with open(INSTANCES_JSON, encoding="utf-8") as f:
            data = json.load(f)
    except FileNotFoundError:
        data = {"version": _VERSION, "instances": {}}     # dosya yoksa db kipinde DB'den okunur (aşağıda)
    except (ValueError, OSError) as e:      # UnicodeDecodeError dahil (bozuk kodlama): yazıcılar üstüne yazmasın
        data = statedocs.db_truth("instances", INSTANCES_JSON)
        if not _valid(data):
            raise InstancesCorrupt(f"{INSTANCES_JSON} okunamadı: {e}") from e
        _keep_corrupt_mirror()
        return data
    data = statedocs.read_json("instances", INSTANCES_JSON, data)   # db: DB tek kaynak (dosya ayna); files: dosya
    if not _valid(data):
        raise InstancesCorrupt(f"{INSTANCES_JSON} beklenen şekilde değil")
    return data


def _valid(data) -> bool:
    return isinstance(data, dict) and isinstance(data.get("instances"), dict)


def _keep_corrupt_mirror() -> None:
    """Sonraki yazım aynayı ezmeden ham halinin 0600 kopyası (aynı içerik bir kez, o zaman diag.log). Hata yutulur."""
    try:
        with open(INSTANCES_JSON, "rb") as f:
            raw = f.read()
        dest = f"{INSTANCES_JSON}.corrupt-{hashlib.sha256(raw).hexdigest()[:8]}"
        if not _write_corrupt_copy(dest, raw):
            return
    except OSError:
        return
    diag_log("instances_mirror_corrupt", backup=dest)


def _readable(records: dict) -> dict:
    """Salt okuyucular için: nesne olmayan kayıt (elle bozulmuş `"a": 5`) atılır, `/api/status` düşmesin (D2a-2). Yazıcılar
    `read_strict` ile ham veriyi görür ve bozuk kaydı olduğu gibi korur."""
    if all(isinstance(v, dict) for v in records.values()):
        return records
    return {k: v for k, v in records.items() if isinstance(v, dict)}


def _copy(value):
    """JSON verisinin derin kopyası; `deepcopy`den ~10 kat hızlı (1155 kayıtta ~3 ms)."""
    return marshal.loads(marshal.dumps(value))


def load_instances() -> Dict[str, dict]:
    """{isim: kayıt}. Okuyucular için toleranslı: bozuk dosyada boş döner. Dönen yapı çağıranındır."""
    return _copy(_shared())


def view_instances() -> Dict[str, dict]:
    """`load_instances` ile aynı veri, KOPYASIZ (sık çalışan salt okuyucular için): sözlüğü de kayıtları da
    DEĞİŞTİRME; dışarı verilecek kayıt `get_instance`/`load_instances` ile alınır."""
    return _shared()


def _shared() -> Dict[str, dict]:
    """Önbellekteki kayıtların KENDİSİ: DEĞİŞTİRME, dışarı vermeden önce `_copy`."""
    global _cache_key, _cache, _db_cache
    from . import statedocs
    if statedocs.backend() == "db":     # kayıt DB'de: ayna dosyanın imzası değil DB satır damgası anahtardır (TBD#374 S4)
        _cache_key = None
        stamp = statedocs._db_stamp("instances", INSTANCES_JSON)
        hit = _db_cache
        if stamp is not None and hit is not None and hit[0] == stamp:
            return hit[1]
        try:
            data = _readable(read_strict()["instances"])
        except InstancesCorrupt:
            return {}
        # damga okumadan ÖNCE alındı: arada yazım olursa sonraki çağrı yeniden okur; okuma dosyaya düştüyse saklanmaz
        if stamp is not None and statedocs._db_stamp("instances", INSTANCES_JSON) == stamp:
            _db_cache = (stamp, data)
        return data
    try:
        st = os.stat(INSTANCES_JSON)
    except FileNotFoundError:       # ayna dosya yok: db kipinde kayıtlar DB'de olabilir (önbelleksiz oku)
        _cache_key = None
        try:
            return _readable(read_strict()["instances"])
        except InstancesCorrupt:
            return {}
    key = (st.st_ino, st.st_mtime_ns, st.st_size)
    with _cache_lock:
        if key != _cache_key:
            try:
                _cache = _readable(read_strict()["instances"])
            except InstancesCorrupt:
                _cache = {}
            _cache_key = key
        return _cache


def get_instance(name: str) -> Optional[dict]:
    return _copy(_shared().get(name))     # yalnız istenen kayıt kopyalanır


@contextmanager
def _locked():
    os.makedirs(os.path.dirname(_LOCK_PATH), exist_ok=True)
    try:
        fd = _open_lock_file(_LOCK_PATH)     # sembolik bağ/yabancı dosya reddedilir (TBD#383)
    except LockError:
        diag_log("file_lock_refused", path=INSTANCES_JSON)     # çağıranda yutulsa da iz kalsın (`atomic_json.file_lock` gibi)
        raise
    try:
        try:
            flock_bounded(fd)               # süresiz bekleme yok: `LockError` (TBD#374 S6)
        except LockError:
            diag_log("file_lock_refused", path=INSTANCES_JSON)
            raise
        yield
    finally:
        os.close(fd)                    # kapatmak flock'u bırakır


def _mutate(fn: Callable[[Dict[str, dict]], object]) -> object:
    with _locked():
        data = read_strict()
        result = fn(data["instances"])
        data["version"] = _VERSION
        # mode=0o600: instances.json was the one registry file in this codebase
        # that never passed a mode to atomic_write_json (settings.json/hosts.json
        # already do) — under a normal umask it landed world-readable, and it
        # can carry per-instance blueprint/cwd paths (Antigravity SEC-11).
        from . import statedocs
        statedocs.write_json("instances", INSTANCES_JSON, data, mode=0o600, writer=atomic_write_json)
    return result


def record_instance(name: str, *, blueprint: Optional[str], cwd: str, cli: str, model: str,
                    permission_mode: str = "", effort: str = "", origin: str,
                    created_at: Optional[float] = None, cli_opts: Optional[dict] = None) -> None:
    """Upsert. Var olan kaydın created_at/origin'i korunur; launch parametreleri güncellenir.
    `cli_opts` (ucli hizmet/exec seçenekleri, temiz sözlük): doluysa kayda yazılır; değnekçi devir/yeniden açmada AYNI
    seçeneklerle açsın diye (TBD#156). Anahtar/parola taşımaz."""
    now = time.time()

    def _apply(items: Dict[str, dict]) -> None:
        old = items.get(name) or {}
        items[name] = {
            "blueprint": blueprint,
            "cwd": cwd,
            "cli": cli,
            "model": model,
            "permission_mode": permission_mode,
            "effort": effort,
            "created_at": old.get("created_at") or created_at or now,
            "last_started_at": old.get("last_started_at"),
            "origin": old.get("origin") or origin,
        }
        if cli_opts:
            items[name]["cli_opts"] = dict(cli_opts)

    _mutate(_apply)


def mark_started(name: str, *, cli: str, model: str, permission_mode: str, effort: str,
                 cli_opts: Optional[dict] = None) -> None:
    """Bir sonraki "Devam ettir"in varsayılanları, son başlatmanın gerçek parametreleri olsun (`cli_opts` dahil:
    son başlatmanın seçenekleri; seçeneksiz başlatma eskisini siler)."""

    def _apply(items: Dict[str, dict]) -> None:
        rec = items.get(name)
        if rec is None:
            return
        if cli_opts:
            rec["cli_opts"] = dict(cli_opts)
        elif rec.get("cli") != cli:
            rec.pop("cli_opts", None)       # cli değişti: eski cli'nin seçenekleri geçersiz
        rec.update(cli=cli, model=model, permission_mode=permission_mode, effort=effort,
                   last_started_at=time.time())
        rec.pop("forgotten", None)

    _mutate(_apply)


def add_missing(records: Dict[str, dict]) -> int:
    """Toplu içe aktarma (migrasyon): sadece OLMAYAN isimleri ekler, var olana dokunmaz."""

    def _apply(items: Dict[str, dict]) -> int:
        n = 0
        for name, rec in records.items():
            if name not in items:
                items[name] = dict(rec)
                n += 1
        return n

    return int(_mutate(_apply) or 0)


def mark_models_gone(live: Dict[str, "set"]) -> int:
    """Canlı model listesinde artık olmayan kayıtlara `model_gone: true` yazar (silmez); geri gelen modelde bayrak kalkar.
    `live`: {cli: {model,...}}; yalnız listesi BOŞ olmayan cli'lar değerlendirilir (boş = tarama başarısız, yanlış işaret yok)."""
    def fn(recs: Dict[str, dict]) -> int:
        n = 0
        for rec in recs.values():
            if not isinstance(rec, dict):      # elle bozulmuş kayıt (`"a": 5`) tüm taramayı düşürmesin (M8-1)
                continue
            models = live.get(rec.get("cli") or "")
            m = rec.get("model")
            if not models or not m or m in ("-", "auto") or m.startswith("claude-"):   # claude-* ucli'de Claude hizmeti, Evren listesinde olmaz
                if rec.pop("model_gone", None):      # değerlendirilmeyen kayıtta eski bayrak kalmasın
                    n += 1
                continue
            gone = m not in models
            if bool(rec.get("model_gone")) != gone:
                if gone:
                    rec["model_gone"] = True
                else:
                    rec.pop("model_gone", None)
                n += 1
        return n
    return int(_mutate(fn))


def forget_instance(name: str) -> bool:
    """Geçmiş'ten gizler ama kaydı SİLMEZ: isim rezerve kalmalı (bkz. modül docstring'i)."""

    def _apply(items: Dict[str, dict]) -> bool:
        rec = items.get(name)
        if rec is None or rec.get("forgotten"):
            return False
        rec["forgotten"] = True
        return True

    return bool(_mutate(_apply))


def rename_blueprint(old: str, new: str) -> int:
    def _apply(items: Dict[str, dict]) -> int:
        n = 0
        for rec in items.values():
            if isinstance(rec, dict) and rec.get("blueprint") == old:
                rec["blueprint"] = new
                n += 1
        return n

    return int(_mutate(_apply) or 0)


def _norm(path: str) -> str:
    return os.path.normpath(path) if path else ""


def infer_blueprint(name: str, cwd: str, blueprints: Dict[str, str]) -> Optional[str]:
    """`blueprints` = {ad: cwd}. Öncelik: önek+aynı cwd > aynı cwd'li TEK blueprint > önek."""
    m = DERIVED_NAME_RE.match(name)
    if not m:
        return None
    prefix = m.group(1)
    target = _norm(cwd)
    if prefix in blueprints and _norm(blueprints[prefix]) == target:
        return prefix
    same_cwd = [b for b, c in blueprints.items() if _norm(c) == target]
    if len(same_cwd) == 1:
        return same_cwd[0]
    if prefix in blueprints:
        return prefix
    return None


def created_at_from_name(name: str) -> Optional[float]:
    m = DERIVED_NAME_RE.match(name)
    if not m:
        return None
    try:
        return datetime.datetime.strptime(m.group(2), "%Y%m%d").timestamp()
    except ValueError:
        return None
