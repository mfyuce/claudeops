"""Claude/Anthropic hizmetiyle açılan ucli oturumlarının dolar sayacı ve GÜNLÜK tavan (sahip, 2026-11-01: takım Claude Code
yerine ucli kullanacak, 200 USD API kredisi; tavan settings'ten: `ucli_cost.daily_cap_usd`). Saf-ish yaprak modül: yalnız
oturum başına `--usage-log` dosyalarını okur (`~/.claude/claudeops/ucli_usage/<oturum>.jsonl`). Tavan aşılınca YENİ Claude
oturumu açılmaz (`cap_exceeded`); çalışan oturumlara DOKUNULMAZ (sahibin elindeki karar). Maliyet bir ALT SINIRDIR: fiyat
tablosu `review.ANTHROPIC_PRICES`, 1h yazma çarpanı 1,6 (= 2x / 1,25x), >100K istem kademesi ayrılmaz."""
from __future__ import annotations

import contextlib
import math
import os
import sqlite3
import stat
import threading
import time
from typing import Any, Dict, List, Optional, Tuple

from . import paths
from . import review as rv
from .settings import _ucli_cap_problem, ucli_cost_config

USAGE_DIR = os.path.expanduser("~/.claude/claudeops/ucli_usage")
_CACHE: Dict[str, Any] = {"at": 0.0, "usd": 0.0, "day": ""}
_TTL = 30.0
CAP_CODE = "ucli_daily_cap"   # başlatma sonucunda `code` alanı: arayüz "tavanı yükselt ve tekrar dene" sunar


class DailyCapExceeded(ValueError):
    """Günlük USD tavanı aşıldı: yeni Claude oturumu REDDEDİLİR. ValueError alt sınıfıdır (eski yakalayıcılar çalışır)."""

    def __init__(self, today_usd: float, cap_usd: float):
        self.today_usd = float(today_usd)
        self.cap_usd = float(cap_usd)
        super().__init__(f"claude: günlük USD tavanı aşıldı ({self.today_usd:.2f} / {self.cap_usd:.2f}); "
                         "Ayarlar'dan ucli_cost.daily_cap_usd yükselt ya da yarın dene")


def refusal(exc: BaseException) -> Dict[str, Any]:
    """Başlatma reddi -> web sonucu. Tavan reddiyse `code` + tutarlar eklenir (arayüz bunu yakalar)."""
    out: Dict[str, Any] = {"ok": False, "error": str(exc)}
    if getattr(exc, "reason", None) and type(exc).__name__ == "SpawnRefused":     # authz.SpawnRefused (çok kullanıcı: kimliksiz sağlayıcı)
        out.update(code="spawn_refused", reason=exc.reason)
    if isinstance(exc, DailyCapExceeded):
        out.update(code=CAP_CODE, today_usd=round(exc.today_usd, 2), cap_usd=round(exc.cap_usd, 2))
    return out


def write_dir(base: Optional[str] = None) -> str:
    """Günlüğün YAZILACAĞI dizin: ortak dizin salt okunursa (TBD#412 b, ikinci örnek) `<CLAUDEOPS_DIR>` altındaki eşi."""
    base = USAGE_DIR if base is None else base
    if paths.shared_write_allowed(base):
        return base
    return os.path.join(paths.CLAUDEOPS_DIR, os.path.relpath(base, os.path.dirname(USAGE_DIR)))


def read_dirs(base: str) -> List[str]:
    """Okunacak dizinler: ortak dizin, yazma başka yere gidiyorsa o da (ikinci örnekte tavan ikisinin toplamını görür)."""
    own = write_dir(base)
    return [base] if own == base else [base, own]


def _logs(base: str):
    """`(oturum adı, yol)`: `read_dirs(base)` altındaki tüm `.jsonl` günlükleri."""
    for d in read_dirs(base):
        try:
            names = os.listdir(d)
        except OSError:
            continue
        for n in names:
            if n.endswith(".jsonl"):
                yield n[:-len(".jsonl")], os.path.join(d, n)


def log_path(session_name: str, base: Optional[str] = None) -> str:
    base = write_dir() if base is None else base
    safe = "".join(c if (c.isalnum() or c in "-_.") else "_" for c in str(session_name))[:100] or "session"
    return os.path.join(base, f"{safe}.jsonl")


OTHER_DIR = os.path.join(USAGE_DIR, "other")


def other_log_path(session_name: str) -> str:
    """Claude DIŞI hizmetlerin (Evren glm/gemma/qwen, öteki BYOK) oturum günlüğü. `USAGE_DIR` DIŞINDA tutulur: dolar tavanı
    (`per_session_usd`/`today_usd`) yalnız Claude günlüklerini okur, bilinmeyen modeli opus fiyatıyla saymasın (18 Kas Evren dersi:
    etkileşimli REPL oturumları günlük yazmıyordu, kendi sayımımızdan düşüyordu)."""
    return log_path(session_name, write_dir(OTHER_DIR))


CACHE_1H_WRITE_MULT = 1.6   # 1 saatlik önbellek yazması 5 dk'lıktan pahalı (log'daki maliyet alt sınır); TEK yer


def write_mult(cfg: Optional[Dict[str, Any]] = None) -> float:
    """Ayardaki `cache_ttl`e göre önbellek yazma çarpanı (1h -> `CACHE_1H_WRITE_MULT`, aksi 1.0)."""
    cfg = ucli_cost_config() if cfg is None else cfg
    return CACHE_1H_WRITE_MULT if cfg.get("cache_ttl") == "1h" else 1.0


def _day_start_ms(now: float) -> float:
    lt = time.localtime(now)
    return time.mktime((lt.tm_year, lt.tm_mon, lt.tm_mday, 0, 0, 0, 0, 0, -1)) * 1000.0


class _ReadPass:
    """Tek bir açılış denetimi boyunca okunan günlükler: her dosya bir kez açılır, bütün pencereler o geçişte toplanır."""

    def __init__(self) -> None:
        self.at: Optional[float] = None          # pencerelerin saati: denetimin ilk taraması
        self.windows: Tuple[float, ...] = ()
        self.files: Dict[Tuple[str, float], Dict[float, Tuple[float, str, List[str]]]] = {}


_PASS = threading.local()      # `.cur`: bu iş parçacığında süren açılış denetimi


@contextlib.contextmanager
def _one_read():
    """İçindeki `cap_exceeded`/`state`/`reserve` çağrıları harcama dosyalarını bir kez okur. Blok bitince hiçbir şey
    saklanmaz; başka iş parçacığını etkilemez."""
    prev = getattr(_PASS, "cur", None)
    _PASS.cur = _ReadPass()
    try:
        yield
    finally:
        _PASS.cur = prev


def _rate_since(now: float, window_min: float) -> float:
    return now * 1000.0 - window_min * 60_000.0


def _window_clock(now: float, credit_since: str) -> float:
    """`state`in taramada kullanacağı saat. Açılış denetiminde ilk taramanın saatidir (gün değişmedikçe): sonraki çağrılar
    aynı pencereleri ister ve dosya yeniden okunmaz. Denetim dışında `now`."""
    cur = getattr(_PASS, "cur", None)
    if cur is None:
        return now
    if cur.at is None or _day_start_ms(cur.at) != _day_start_ms(now):
        cur.at = now
    cur.windows = (_day_start_ms(cur.at), _date_ms(credit_since), _rate_since(cur.at, 60.0), _rate_since(cur.at, 15.0))
    return cur.at


def _scan(path: str, since_ms: float, write_mult: float) -> Tuple[float, str]:
    """`rv._scan_usage(path, "", ..)`; açılış denetiminde dosyanın tek okumasından (günlük olayları her çağrıda aynen)."""
    cur = getattr(_PASS, "cur", None)
    if cur is None:
        return rv._scan_usage(path, "", since_ms, write_mult)
    got = cur.files.get((path, write_mult))
    if got is None or since_ms not in got:
        got = cur.files[(path, write_mult)] = rv._scan_usage_windows(path, "", (since_ms, *cur.windows), write_mult)
    usd, problem, skipped = got[since_ms]
    for what in skipped:
        rv._log_bad(what, path)
    return usd, problem


def _usd(path: str, since_ms: float, write_mult: float) -> float:
    if getattr(_PASS, "cur", None) is None:
        return rv.usage_cost_usd(path, "", since_ms=since_ms, write_mult=write_mult)
    return _scan(path, since_ms, write_mult)[0]


def per_session_usd(now: Optional[float] = None, base: str = USAGE_DIR, write_mult: float = CACHE_1H_WRITE_MULT) -> Dict[str, float]:
    """Bugünkü (yerel gün) $ — OTURUM (kodcu) başına: {oturum günlük adı (.jsonl'siz): usd}. Dizin yoksa {}."""
    t = time.time() if now is None else now
    since = _day_start_ms(t)
    out: Dict[str, float] = {}
    for name, p in _logs(base):
        try:
            if os.path.getmtime(p) * 1000.0 < since:
                continue
        except OSError:
            continue
        out[name] = out.get(name, 0.0) + _usd(p, since, write_mult)
    return out


def rate_by_session(now: Optional[float] = None, window_min: float = 60.0, base: str = USAGE_DIR,
                    write_mult: float = CACHE_1H_WRITE_MULT) -> Dict[str, float]:
    """Son `window_min` dakikadaki harcama HIZI, OTURUM başına: {oturum: USD/saat}. Fiyat mantığı `per_session_usd` ile
    aynı (`rv.usage_cost_usd`, `since_ms` penceresi); dizin yok/pencere <= 0 -> {}. Yalnız hızı > 0 olanlar döner."""
    t = time.time() if now is None else now
    try:
        win = float(window_min)
    except (TypeError, ValueError):
        return {}
    if win <= 0:
        return {}
    since = _rate_since(t, win)
    out: Dict[str, float] = {}
    for name, p in _logs(base):
        try:
            if os.path.getmtime(p) * 1000.0 < since:
                continue
        except OSError:
            continue
        usd = _usd(p, since, write_mult)
        if usd > 0:
            out[name] = out.get(name, 0.0) + usd * 60.0 / win
    return out


def rate_usd_per_hour(now: Optional[float] = None, window_min: float = 60.0, base: str = USAGE_DIR,
                      write_mult: float = CACHE_1H_WRITE_MULT) -> float:
    """Son `window_min` dakikadaki toplam maliyet / window_min * 60 (USD/saat)."""
    return sum(rate_by_session(now, window_min, base, write_mult).values())


def total_usd(base: str = USAGE_DIR, write_mult: float = CACHE_1H_WRITE_MULT, since_ms: float = 0.0) -> float:
    """BİRİKMİŞ toplam $: tüm oturum günlükleri; `since_ms` > 0 ise yalnız o andan sonrası (kredi dönemi). Dizin yoksa 0."""
    out = 0.0
    for _, p in _logs(base):
        try:
            if since_ms > 0 and os.path.getmtime(p) * 1000.0 < since_ms:
                continue        # dönem başlamadan önce son yazılmış günlük: o döneme harcama yazamaz
        except OSError:
            continue
        out += _usd(p, since_ms, write_mult)
    return out


def _date_ms(day: str, end: bool = False) -> float:
    """YYYY-MM-DD -> yerel gün başı (ya da `end`: ertesi gün başı) epoch ms; bozuksa 0."""
    try:
        y, m, d = (int(x) for x in day.split("-"))
        t = time.mktime((y, m, d, 0, 0, 0, 0, 0, -1))
    except (ValueError, OverflowError):
        return 0.0
    return (t + (86400 if end else 0)) * 1000.0


def credit_window(cfg: Dict[str, Any], spent: float, now: float) -> Dict[str, Any]:
    """Kredi dönemi özeti (saf): {credit_since, credit_until, days_left, daily_budget_usd}. Bitiş yoksa yalnız since."""
    out: Dict[str, Any] = {}
    if cfg.get("credit_since"):
        out["credit_since"] = cfg["credit_since"]
    until = str(cfg.get("credit_until") or "")
    if until:
        end_ms = _date_ms(until, end=True)
        if end_ms > 0:
            days = max(0.0, (end_ms / 1000.0 - now) / 86400.0)
            out.update(credit_until=until, days_left=round(days, 1))
            credit = float(cfg.get("credit_total_usd") or 0.0)
            if credit > 0 and days > 0:
                out["daily_budget_usd"] = round(max(0.0, credit - spent) / max(days, 1.0), 2)
    return out


def today_usd(now: Optional[float] = None, base: str = USAGE_DIR, write_mult: float = CACHE_1H_WRITE_MULT) -> float:
    """Bugünkü (yerel gün) toplam $ (tüm oturum günlükleri). Dizin yoksa 0."""
    return sum(per_session_usd(now, base, write_mult).values())


BY_SESSION_TOP = 10   # durum yanıtında en çok harcayan N oturum (panel kısa kalsın)


def state(now: Optional[float] = None, base: str = USAGE_DIR, use_cache: bool = True) -> Dict[str, Any]:
    """{today_usd, cap_usd (0 = yok), pct (tavan yoksa None), cache_ttl}. 30 sn önbellekli (her /api/status'ta disk taraması yok)."""
    t = time.time() if now is None else now
    cfg = ucli_cost_config()
    snap = dict(_CACHE)     # yanıt YALNIZ bu kopyadan okunur: arada gelen invalidate() tavan denetimine 0 USD göstermesin
    if not use_cache or t - snap["at"] > _TTL or snap["day"] != time.strftime("%Y-%m-%d", time.localtime(t)):
        mult = write_mult(cfg)
        st = _window_clock(t, cfg.get("credit_since") or "")
        by = per_session_usd(st, base, mult)
        snap = dict(at=t, total=total_usd(base, mult, _date_ms(cfg.get("credit_since") or "")), usd=sum(by.values()), by=by, day=time.strftime("%Y-%m-%d", time.localtime(t)),
                      rate_1h=rate_by_session(st, 60.0, base, mult), rate_15m=rate_by_session(st, 15.0, base, mult))
        _CACHE.update(snap)
    cap = float(cfg["daily_cap_usd"])
    usd = float(snap["usd"])
    by_all = snap.get("by") or {}
    top = sorted(by_all.items(), key=lambda kv: (-kv[1], kv[0]))[:BY_SESSION_TOP]
    out = {"today_usd": round(usd, 4), "cap_usd": cap, "pct": (round(100.0 * usd / cap, 1) if cap > 0 else None),
           "cache_ttl": cfg["cache_ttl"], "by_session": [{"session": n, "usd": round(v, 4)} for n, v in top if v > 0],
           "rate_1h_usd": round(sum((snap.get("rate_1h") or {}).values()), 4),
           "rate_15m_usd": round(sum((snap.get("rate_15m") or {}).values()), 4)}
    credit = float(cfg.get("credit_total_usd") or 0.0)
    if credit > 0:      # kalan = toplam - birikmiş harcama (alt sınır tahmini; negatife düşmez)
        spent = float(snap.get("total") or 0.0)
        out.update(credit_total_usd=credit, spent_total_usd=round(spent, 4), credit_left_usd=round(max(0.0, credit - spent), 4))
        out.update(credit_window(cfg, spent, t))
    for k in ("credit_since", "credit_until"):      # tarih alanları kredi girilmemişken de panelde görünsün
        if cfg.get(k):
            out[k] = cfg[k]
    return out


def invalidate() -> None:
    """Önbelleği düşür (ayar kaydedilince: cache_ttl çarpanı değişir, panel yeni değeri hemen görsün)."""
    _CACHE.update(at=0.0, usd=0.0, total=0.0, by={}, day="", rate_1h={}, rate_15m={})


def cap_exceeded(now: Optional[float] = None, base: str = USAGE_DIR) -> bool:
    s = state(now, base, use_cache=False)
    return s["cap_usd"] > 0 and s["today_usd"] >= s["cap_usd"]


# Eşanlı başlatma rezervasyonu (P4-VERDICT #34): N oturum aynı anda açılırken hiçbiri henüz günlüğe harcama yazmadığından
# hepsi tavan denetiminden geçerdi. Her başlatma kısa süreli (RESERVE_TTL) bir tahmini pay ayırır; sonraki başlatma
# `bugün + başkalarının ayrılmış payı` ile denetlenir. Paylar SÜREÇLER ARASI ortaktır (TBD#397 madde 4: panel, CLI ve Rust
# `copsd` aynı tavanı paylaşır): yazma dizinindeki küçük SQLite deposu (`RESERVE_DB`, WAL, 0600; claudeops.db'ye DOKUNMAZ).
# Payın ömrü süreçten bağımsızdır (başlatan CLI çıksa da oturum henüz harcama yazmamış olabilir): ölü sürecin payı da
# yalnız TTL ile düşer. Tavan açıkken depo okunamaz/yazılamazsa başlatma REDDEDİLİR.
RESERVE_USD = 1.0
RESERVE_TTL = 120.0
RESERVE_DB = ".reservations.db"      # `write_dir(base)` altında; `.jsonl` olmadığı için harcama taramasına girmez
RESERVE_DB_VERSION = 1
RESERVE_BUSY_S = 5.0                  # başka sürecin yazım kilidi en çok bu kadar beklenir (sonra ret)
SHARE_STORE_PROBLEM = f"başlatma payı deposu kullanılamıyor: {RESERVE_DB}"
SHARES_SCHEMA = ("CREATE TABLE IF NOT EXISTS shares (session TEXT PRIMARY KEY NOT NULL, usd REAL NOT NULL, "
                 "until REAL NOT NULL, pid INTEGER NOT NULL)")      # Rust `real/ledger.rs::SHARES_SCHEMA` ile AYNI
_RESERVE_LOCK = threading.Lock()
_HELD_IN: Dict[str, str] = {}      # bu sürecin ayırdığı oturum -> deponun yolu (`release` doğru depoya gitsin)


class _ShareStoreError(Exception):
    """Pay deposu açılamadı, okunamadı ya da içeriği güvenilmez."""


def _retry_locked(fn):
    """`fn()`; SQLite meşgul/kilitli derse `RESERVE_BUSY_S` dolana dek kısa aralıkla yeniden dener. Gerekçe: yeni depoyu
    aynı anda açan iki süreç WAL'a geçerken biri meşgul bekleyicisi çağrılmadan "database is locked" alabiliyor
    (kilitlenme önleme; 16 eşzamanlı süreçte 640 açılışta 1)."""
    deadline = time.monotonic() + RESERVE_BUSY_S
    while True:
        try:
            return fn()
        except sqlite3.OperationalError as e:
            text = str(e).lower()
            if ("locked" not in text and "busy" not in text) or time.monotonic() >= deadline:
                raise
            time.sleep(0.02)


def reserve_db_path(base: str = USAGE_DIR) -> str:
    return os.path.join(write_dir(base), RESERVE_DB)


def _install_schema(con: sqlite3.Connection) -> None:
    """İlk kurulum, tek yazım işleminde (iki süreç aynı anda kurmasın). Kilit alınınca sürüm yeniden okunur: bu arada
    başkası kurduysa hiçbir şey YAZILMAZ, işlem geri alınır. Gerekçe: yeni depoyu aynı anda açan N süreç sürümü 0 görüp
    sıraya girer; her biri kurulumu yeniden yazsaydı her biri `fsync`li bir COMMIT yapar, en sondaki N COMMIT boyunca
    bekler ve disk yükünde `RESERVE_BUSY_S`i aşıp reddedilirdi (16 süreçte 11-16 kurulum yazımı ölçüldü; Rust eşinde 16
    açılışın 15'i reddedildi)."""
    con.execute("BEGIN IMMEDIATE")
    try:
        version = con.execute("PRAGMA user_version").fetchone()[0]
        if version == RESERVE_DB_VERSION:
            con.execute("ROLLBACK")      # başkası kurdu
            return
        if version != 0:
            raise _ShareStoreError(f"bilinmeyen şema sürümü {version}")
        con.execute(SHARES_SCHEMA)
        con.execute(f"PRAGMA user_version = {RESERVE_DB_VERSION}")
        con.execute("COMMIT")
    except BaseException:
        if con.in_transaction:
            con.execute("ROLLBACK")
        raise


def _connect_shares(path: str, create: bool) -> Optional[sqlite3.Connection]:
    """Depoya bağlanır (yoksa `create` ile 0600 kurulur, aksi None). Bağlantı (sembolik bağ), başkasına ait ya da normal
    olmayan dosya, bilinmeyen şema sürümü `_ShareStoreError`."""
    try:
        if create:
            os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
        flags = os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_NOCTTY | (os.O_CREAT if create else 0)
        try:
            fd = os.open(path, flags, 0o600)
        except FileNotFoundError:
            if create:
                raise
            return None
        try:
            st = os.fstat(fd)
            if not stat.S_ISREG(st.st_mode) or st.st_uid != os.getuid():
                raise _ShareStoreError("normal dosya değil ya da sahibi başka")
            if st.st_mode & 0o077:
                os.fchmod(fd, 0o600)
        finally:
            os.close(fd)
        con = sqlite3.connect(path, timeout=RESERVE_BUSY_S, isolation_level=None)
    except (OSError, sqlite3.Error) as e:
        raise _ShareStoreError(str(e)) from e
    try:
        if str(_retry_locked(lambda: con.execute("PRAGMA journal_mode=WAL").fetchone()[0])).lower() != "wal":
            raise _ShareStoreError("WAL açılamadı")
        if con.execute("PRAGMA user_version").fetchone()[0] != RESERVE_DB_VERSION:
            _install_schema(con)
        return con
    except BaseException as e:
        con.close()
        if isinstance(e, sqlite3.Error):
            raise _ShareStoreError(str(e)) from e
        raise


def _live_shares(con: sqlite3.Connection, now: float) -> Dict[str, Tuple[float, float]]:
    """Açık işlem içinde: süresi dolanı siler, saati geri gitmiş (ya da bozuk) uzak bitişi `now + RESERVE_TTL`e çeker,
    kalanları döndürür. Sayı olmayan, sonlu olmayan ya da eksi pay `_ShareStoreError` (sayılamayan pay "0" DEĞİLDİR)."""
    con.execute("DELETE FROM shares WHERE until <= ?", (now,))
    con.execute("UPDATE shares SET until = ? WHERE until > ?", (now + RESERVE_TTL, now + RESERVE_TTL))
    out: Dict[str, Tuple[float, float]] = {}
    for name, usd, until in con.execute("SELECT session, usd, until FROM shares"):
        if (not isinstance(name, str) or isinstance(usd, bool) or not isinstance(usd, (int, float))
                or not isinstance(until, (int, float)) or not math.isfinite(usd) or usd < 0):
            raise _ShareStoreError("bozuk pay kaydı")
        out[name] = (float(usd), float(until))
    return out


def reserved_shares(base: str = USAGE_DIR, now: Optional[float] = None) -> Dict[str, Tuple[float, float]]:
    """Ortak depodaki geçerli paylar {oturum: (usd, bitiş)} (yalnız okur: süresi dolanı göstermez). Depo yoksa {}."""
    t = time.time() if now is None else now
    con = _connect_shares(reserve_db_path(base), create=False)
    if con is None:
        return {}
    try:
        rows = con.execute("SELECT session, usd, until FROM shares WHERE until > ?", (t,)).fetchall()
    finally:
        con.close()
    return {n: (float(u), float(e)) for n, u, e in rows}


def _drop_share(path: str, session_name: str) -> None:
    """En iyi çaba: payı depodan siler (yoksa ya da silinemezse TTL ile düşer)."""
    try:
        con = _connect_shares(path, create=False)
    except _ShareStoreError:
        return
    if con is None:
        return
    try:
        con.execute("DELETE FROM shares WHERE session = ?", (session_name,))
    except sqlite3.Error:
        pass
    finally:
        con.close()


def _take_share(base: str, session_name: str, today: float, cap: float, t: float) -> None:
    """Tek yazım işleminde (süreçler arası kilit): başkalarının payını say, sığıyorsa bu payı yaz."""
    path = reserve_db_path(base)
    con = _connect_shares(path, create=True)
    try:
        con.execute("BEGIN IMMEDIATE")
        try:
            others = sum(u for n, (u, _) in _live_shares(con, t).items() if n != session_name)
            if today + others >= cap:
                con.execute("COMMIT")      # süresi dolanların silinmesi kalsın
                raise DailyCapExceeded(today + others, cap)
            con.execute("INSERT OR REPLACE INTO shares (session, usd, until, pid) VALUES (?, ?, ?, ?)",
                        (session_name, RESERVE_USD, t + RESERVE_TTL, os.getpid()))
            con.execute("COMMIT")
        except BaseException:
            if con.in_transaction:
                con.execute("ROLLBACK")
            raise
    except sqlite3.Error as e:
        raise _ShareStoreError(str(e)) from e
    finally:
        con.close()
    _HELD_IN[session_name] = path


def _ledger_problem(now: float, base: str, write_mult: float) -> str:
    """Bugünün harcaması güvenilir biçimde sayılamıyorsa nedeni (dosya adıyla), aksi "". Okunamayan dizin/dosya ve geçersiz
    sayaç 0 harcama gibi görünür; açık tavan buna güvenip geçirmesin. Dizin ya da dosyanın OLMAMASI sorun değildir.
    Toplamın okuduğu BÜTÜN dizinler denetlenir (`read_dirs`: ikinci örnekte kendi dizini de)."""
    since = _day_start_ms(now)
    for d in read_dirs(base):
        try:
            names = os.listdir(d)
        except FileNotFoundError:
            continue
        except OSError:
            return "günlük dizini okunamadı"
        for n in names:
            p = os.path.join(d, n)
            if not n.endswith(".jsonl"):
                continue
            try:
                if os.path.getmtime(p) * 1000.0 < since:
                    continue
            except FileNotFoundError:
                continue
            except OSError:
                return f"{n}: okunamadı"
            why = _scan(p, since, write_mult)[1]
            if why:
                return f"{n}: {why}"
    return ""


def reserve(session_name: str, now: Optional[float] = None, base: str = USAGE_DIR) -> None:
    """Başlatma için RESERVE_USD ayır; tavan (bugün + başkalarının payı + bu pay) aşılıyorsa DailyCapExceeded; tavan
    açıkken günlükler okunamıyor/bozuksa, pay deposu kullanılamıyorsa, ya da `settings.json`/tavan değeri bozuksa
    ValueError. Tavan yoksa (0) pay tutulmaz. Aynı ad yeniden ayırırsa öncekinin yerine geçer. Paylar süreçler arası
    ortaktır (`RESERVE_DB`)."""
    t = time.time() if now is None else now
    with _RESERVE_LOCK:
        s = state(t, base, use_cache=False)
        why = _ucli_cap_problem()
        if why:      # bilinemeyen tavan "tavan yok" DEĞİLDİR: kapalı yön
            raise ValueError(f"claude: günlük USD tavanı denetlenemiyor ({why}); settings.json'ı düzelt "
                             "(ucli_cost.daily_cap_usd: 0 = tavan yok ya da pozitif sayı)")
        cap = float(s["cap_usd"])
        if cap <= 0:
            _drop_share(_HELD_IN.pop(session_name, reserve_db_path(base)), session_name)
            return
        why = _ledger_problem(t, base, write_mult(ucli_cost_config()))
        if not why:
            try:
                _take_share(base, session_name, s["today_usd"], cap, t)
                return
            except _ShareStoreError:
                why = SHARE_STORE_PROBLEM
        # sayılamayan harcama ya da pay "tavanın altında" DEĞİLDİR: kapalı yön
        raise ValueError(f"claude: günlük USD tavanı denetlenemiyor ({why}); ucli_usage günlüklerini düzelt ya da "
                         "Ayarlar'dan ucli_cost.daily_cap_usd'yi kapat")


def release(session_name: str) -> None:
    """Başlatma başarısız olduysa payı hemen geri ver (yoksa TTL ile düşer). Pay bu süreçte ayrıldıysa onun deposundan,
    değilse varsayılan depodan silinir."""
    path = _HELD_IN.pop(session_name, None) or reserve_db_path()
    _drop_share(path, session_name)
