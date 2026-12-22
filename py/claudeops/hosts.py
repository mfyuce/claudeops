"""Uzak host registry — ~/.claude/claudeops/hosts.json (0600).

roster.tsv/models.tsv/web.token ile aynı "repo DIŞI, kaynak-of-truth" deseni.
Leaf modül (settings.py'yle aynı disiplin: sadece paths'e bağımlı, commands/
paketine bağımlı olmayan modüller de sorunsuz import edebilsin — web.py bunu
import eder, tersi asla olmaz).

settings.json'dan FARKI: her kayıt kendi bearer token'ını taşıyor —
settings.save_settings() dosyayı hiç chmod'lamıyor (varsayılan umask,
muhtemelen 644/world-readable), token'ları oraya koymak güvenlik regresyonu
olurdu. Bu modül web.py'nin _load_or_create_token()'ıyla AYNI 0600 pattern'ini
kullanır — ve settings.json'ın aksine HER yazımda (sadece ilk oluşturmada
değil) yeniden uygulanır, çünkü bu dosya (token rotasyonu/host ekleme-çıkarma
ile) sık sık yeniden yazılıyor.
"""
from __future__ import annotations
import contextlib
import functools
import hashlib
import ipaddress
import json
import os
import re
import socket
import threading
from typing import Any, Dict, List, Optional
from urllib.parse import urlparse

from .atomic_json import atomic_write_json, file_lock
from .paths import CLAUDEOPS_DIR

HOSTS_JSON = os.path.join(CLAUDEOPS_DIR, "hosts.json")

# Rezerve — local aggregator'ın kendi session'larını etiketlemek için kullanılan
# sentinel; kayıtlı bir uzak host adı olarak asla kabul edilmez.
LOCAL_HOST_NAME = "local"

_NAME_RE = re.compile(r"^[a-z][a-z0-9_-]*$")

ERR: Dict[str, Dict[str, str]] = {
    "invalid_name": {
        "tr": "geçersiz host adı — küçük harfle başlamalı, sadece harf/rakam/_/- içerebilir",
        "en": "invalid host name — must start with a lowercase letter, only letters/digits/_/- allowed",
    },
    "reserved_name": {
        "tr": f"'{LOCAL_HOST_NAME}' ayrılmış bir isim, host adı olarak kullanılamaz",
        "en": f"'{LOCAL_HOST_NAME}' is reserved, cannot be used as a host name",
    },
    "invalid_url": {
        "tr": "geçersiz base URL — http:// veya https:// ile başlamalı",
        "en": "invalid base URL — must start with http:// or https://",
    },
    "invalid_grpc_url": {
        "tr": "geçersiz gRPC URL — http:// veya https:// ile başlamalı (boş bırakılabilir)",
        "en": "invalid gRPC URL — must start with http:// or https:// (may be left empty)",
    },
    "invalid_extra_url": {
        "tr": "ek URL listesindeki bir adres http:// veya https:// ile başlamıyor",
        "en": "one of the extra URLs doesn't start with http:// or https://",
    },
    "invalid_token": {
        "tr": "geçersiz token — boşluk, satır sonu ya da ASCII dışı karakter içeremez",
        "en": "invalid token — must not contain spaces, line breaks or non-ASCII characters",
    },
    "corrupt": {
        "tr": "hosts.json bozuk/okunamıyor — kayıtların silinmemesi için yazma reddedildi (yedek: hosts.json.corrupt-*); dosyayı elle düzeltin",
        "en": "hosts.json is corrupt/unreadable — write refused so no records are lost (backup: hosts.json.corrupt-*); fix the file by hand",
    },
    "blocked_host": {
        "tr": "bu adres loopback veya link-local bir IP'ye işaret ediyor (ör. bulut metadata "
              "servisi) — uzak host olarak kaydedilemez",
        "en": "this address points at a loopback or link-local IP (e.g. a cloud metadata "
              "service) — it cannot be registered as a remote host",
    },
    "token_required": {
        "tr": "yeni bir host için token zorunlu",
        "en": "token is required for a new host",
    },
}


def _err(lang: str, key: str) -> Dict[str, Any]:
    return {"ok": False, "error": ERR[key]["en" if lang == "en" else "tr"]}


def _url_usable(url: str) -> bool:
    """Öneki doğru ama bağlanılamayacak adres (boşluk, denetim karakteri, host'suz, aralık dışı port, bozuk etiket) kayıt
    anında reddedilir; yoklama sırasında istek kurulurken patlar."""
    if any(c.isspace() or not c.isprintable() for c in url):
        return False
    try:
        parts = urlparse(url)
        parts.port                                  # aralık dışı/sayı olmayan port ValueError verir
        if not parts.hostname:
            return False
        parts.hostname.encode("idna")
    except (ValueError, UnicodeError):
        return False
    return True


def _host_is_blocked(url: str) -> bool:
    """True if `url`'s hostname resolves to an IP in a range that should never
    be a legitimate remote-host registration target: loopback (a "remote" host
    pointing at this same machine serves no documented use here) or link-local
    (169.254.0.0/16 — this is how AWS/GCP/Azure/DigitalOcean all expose their
    cloud-metadata endpoint at 169.254.169.254; registering it would make the
    background poller/prober fetch it automatically on save, an SSRF
    primitive). RFC1918 private ranges (10/8, 172.16/12, 192.168/16) are
    deliberately NOT blocked: this module's whole point is registering LAN
    hosts (see module docstring).

    Resolves via `socket.getaddrinfo()` rather than `ipaddress.ip_address()`
    alone (2026-09-28 code-review finding, confirmed live): the strict-parse
    version let `::ffff:169.254.169.254` (an IPv4-mapped IPv6 literal —
    `ipaddress.ip_address(...).is_link_local` is False for this form even
    though the plain-v4 form is True) and legacy IPv4 notations like
    `2130706433`/`0x7f000001`/`017700000001`/`127.1` (all of which
    `ipaddress.ip_address()` rejects as invalid, yet this machine's own
    `getaddrinfo()` resolves every one of them straight to `127.0.0.1`) slip
    through as "not a literal IP, must be a DNS name" — `getaddrinfo` resolves
    a literal IP purely locally (no network call), so this costs nothing for
    the common case; for an ACTUAL DNS hostname it now also performs the same
    resolution the real connection would anyway, at registration time (a
    resolution failure is treated as "can't tell, don't block" — the same
    fail-open posture as the rest of this codebase's validation helpers)."""
    host = urlparse(url).hostname or ""
    if not host:
        return False
    infos = _resolve_with_timeout(host, DNS_CHECK_TIMEOUT)
    if infos is None:
        return False          # çözülemedi / zaman aşımı: karar verilemez, engelleme (fail-open, yukarıdaki docstring)
    return any(ip_is_blocked(info[4][0]) for info in infos)


LOOPBACK_REACH_DEFAULT = (18765, 18766)         # `menzil reach` (docs/menzil.md); sahip 21 Kas (TBD#258 a): yalnız bu iki port, ayar `host_loopback_ports`


def reach_loopback_ports() -> "frozenset[int]":
    """`host_loopback_ports` ayarı (virgüllü); okunamaz/bozuksa varsayılan, "" = istisna yok. Geçersiz/aralık dışı parçalar atlanır."""
    try:
        from .settings import load_settings
        raw = load_settings().get("host_loopback_ports")
    except Exception:
        raw = None
    if raw is None:
        return frozenset(LOOPBACK_REACH_DEFAULT)
    out = set()
    for part in str(raw).replace(";", ",").split(","):
        part = part.strip()
        if part.isdigit() and 1 <= int(part) <= 65535:
            out.add(int(part))
    return frozenset(out)


def _is_reach_loopback(url: str) -> bool:
    """True: `url` literal 127.0.0.1/[::1] ve port `host_loopback_ports` içinde (menzil/tünel reach dinleyicisi). Yalnız `extra_urls` için
    kullanılır: başka yerel servislere (panelin kendisi, metadata benzeri) SSRF yüzeyi AÇMAZ; `localhost` gibi DNS adları istisna DEĞİL."""
    try:
        parts = urlparse(url)
        ip = ipaddress.ip_address(parts.hostname or "")
        return parts.scheme == "http" and ip.is_loopback and (parts.port or 0) in reach_loopback_ports()
    except ValueError:
        return False


DNS_CHECK_TIMEOUT = 5.0   # sn: `getaddrinfo`nun kendi zaman aşımı yok; asılı DNS kayıt isteğini (ve kaydeden thread'i) sonsuza dek bloklamasın


def _resolve_with_timeout(host: str, timeout: float):
    """`socket.getaddrinfo(host, None)` en çok `timeout` sn; hata ya da zaman aşımında None (asılı çözümleme arka plan thread'inde kendi kendine biter)."""
    box: list = []

    def run() -> None:
        try:
            box.append(socket.getaddrinfo(host, None))
        except (socket.gaierror, OSError, UnicodeError):
            box.append(None)

    t = threading.Thread(target=run, daemon=True, name="hosts-dns-check")
    t.start()
    t.join(timeout)
    return box[0] if box else None


def ip_is_blocked(raw_ip: str) -> bool:
    """Çözülmüş/bağlanılmış bir IP engelli aralıkta mı (loopback / link-local / unspecified; IPv4-mapped IPv6 açılır)."""
    try:
        ip = ipaddress.ip_address(str(raw_ip).split("%", 1)[0])
    except ValueError:
        return False
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped:
        ip = ip.ipv4_mapped
    return ip.is_loopback or ip.is_link_local or ip.is_unspecified      # 0.0.0.0 / :: Linux'ta yerel makineye bağlanır


def hostname_is_dns_name(host: str) -> bool:
    """True: `host` bir IP literali DEĞİL (DNS adı; kayıt anından sonra başka IP'ye çözülebilir = DNS rebinding).
    Literal IP'ler kayıt anında `_host_is_blocked` ile kesin denetlenir, değişemez."""
    if not host:
        return False
    try:
        ipaddress.ip_address(host)
        return False
    except ValueError:
        return True


def load_hosts() -> List[Dict[str, str]]:
    """Tüm kayıtlı host'lar — TAM kayıt (token dahil), sadece backend-içi
    kullanım için (asla doğrudan bir API yanıtına konmaz — bkz. list_hosts_public).
    Eksik/bozuk dosyaya karşı toleranslı (settings.load_settings ile aynı disiplin)."""
    try:
        from . import statedocs
        data = statedocs.read_json("hosts", HOSTS_JSON, None)
        if isinstance(data, list):
            return [h for h in data if isinstance(h, dict) and "name" in h]
    except (FileNotFoundError, ValueError, OSError):      # ValueError: JSONDecodeError + UnicodeDecodeError
        pass
    return []


def _read_checked() -> "tuple[List[Dict[str, str]], bool]":
    """(host listesi, bozuk_mu). Dosya YOK ya da yalnız boşluk = temiz boş liste; var ama JSON değil / liste değil /
    okunamıyorsa bozuk: `load_hosts` bunu `[]` gösterir, o listeyi yazan biri TÜM host+token kayıtlarını silerdi."""
    from . import statedocs
    if statedocs.backend() == "db" and statedocs._db_ok(HOSTS_JSON):   # db kipinde dosya güncel DEĞİL: DB tek kaynak
        data = statedocs.read_json("hosts", HOSTS_JSON, [])
        if not isinstance(data, list):
            return [], True                 # DB değeri liste değil = bozuk (dosya kipiyle aynı: temiz boş sayılmaz, yazan tüm kayıtları silerdi)
        return [h for h in data if isinstance(h, dict) and "name" in h], False
    try:
        with open(HOSTS_JSON, encoding="utf-8") as f:
            raw = f.read()
    except FileNotFoundError:
        return [], False
    except (OSError, UnicodeDecodeError):
        return [], True
    if not raw.strip():
        return [], False
    try:
        data = json.loads(raw)
    except ValueError:
        return [], True
    if not isinstance(data, list):
        return [], True
    return [h for h in data if isinstance(h, dict) and "name" in h], False


def _db_mode() -> bool:
    from . import statedocs
    return statedocs.backend() == "db" and statedocs._db_ok(HOSTS_JSON)


def _backup_corrupt() -> None:
    """Bozuk kaydın 0600 yedeği `hosts.json.corrupt-<sha8>` (aynı içerik tekrar yedeklenmez). Hata yutulur.
    db kipinde kaynak DB değeridir (dosya bayat), yedek onun JSON dökümü."""
    try:
        if _db_mode():
            from . import statedocs
            raw = json.dumps(statedocs.read_json("hosts", HOSTS_JSON, []), ensure_ascii=False).encode("utf-8")
        else:
            with open(HOSTS_JSON, "rb") as f:
                raw = f.read()
        dest = f"{HOSTS_JSON}.corrupt-{hashlib.sha256(raw).hexdigest()[:8]}"
        from .atomic_json import _write_corrupt_copy
        _write_corrupt_copy(dest, raw)
    except OSError:
        pass


def _has_irregular_entries() -> bool:
    try:
        if _db_mode():   # db kipinde dosya güncel DEĞİL: DB tek kaynak
            from . import statedocs
            data = statedocs.read_json("hosts", HOSTS_JSON, [])
        else:
            with open(HOSTS_JSON, encoding="utf-8") as f:
                data = json.load(f)
    except (OSError, ValueError):
        return False
    return isinstance(data, list) and any(not (isinstance(h, dict) and "name" in h) for h in data)


def _load_for_write() -> "tuple[List[Dict[str, str]], bool]":
    """Yazmadan önce okuma: bozuksa yedek alınır ve çağıran yazmayı REDDEDER."""
    hosts, corrupt = _read_checked()
    if corrupt or _has_irregular_entries():
        _backup_corrupt()       # düzensiz kayıtlar (dict değil / adsız) yazımda düşer: önce ham dosya yedeklenir
    return hosts, corrupt


def get_host(name: str) -> Optional[Dict[str, str]]:
    for h in load_hosts():
        if h.get("name") == name:
            return h
    return None


def _write_hosts(hosts: List[Dict[str, str]]) -> None:
    """Atomik + 0600 yazım (`atomic_json.atomic_write_json`) — tmp dosyası
    baştan 0600 açılır (token içerdiği için — web.py'nin
    _load_or_create_token()'ıyla aynı os.open pattern'i). os.replace (rename)
    hedefi KAYNAĞIN izinleriyle değiştirir, hedefte önceden var olan izinlerle
    değil — yani her yazımda 0600 korunur, tek-seferlik oluşturmaya bağlı değil."""
    from . import statedocs
    statedocs.write_json("hosts", HOSTS_JSON, hosts, mode=0o600, writer=atomic_write_json)


@contextlib.contextmanager
def _write_txn():
    """oku-değiştir-yaz döngüsünün TAMAMI tek kilit altında: iş parçacıkları arası kilit + süreçler arası `flock`
    (`hosts.json.lock`; `atomic_json.file_lock`: O_NOFOLLOW + sahiplik denetimi, olmazsa `LockError`, yazım yok)."""
    with file_lock(HOSTS_JSON):
        yield


def _txn(fn):
    @functools.wraps(fn)
    def wrapper(*a, **kw):
        with _write_txn():
            return fn(*a, **kw)
    return wrapper


def _clean_url(url: str) -> str:
    """Baştaki boşluk ve sondaki boşluk/`/` karışımının tamamı atılır."""
    url = url.strip()
    while url.endswith("/"):
        url = url[:-1].rstrip()
    return url


def save_host(
    name: str, base_url: str, token: str, grpc_url: str = "", extra_urls: str = "", lang: str = "tr"
) -> Dict[str, Any]:
    """Upsert. Var olan bir isimde token boş bırakılırsa mevcut token KORUNUR
    (sadece base_url/grpc_url/extra_urls güncellenir) — yeni bir isimde token
    zorunlu.

    `grpc_url` — opsiyonel, `token`'ın aksine SIR DEĞİL (gRPC endpoint'i,
    base_url gibi zaten aşikar bir adres) — bu yüzden `token`'ın "boş = mevcudu
    koru" upsert kuralı BİLEREK buraya taşınmadı: boş gönderilirse gRPC
    yapılandırması SİLİNİR (mevcut base_url/token gibi "dokunma" değil, "kaldır"
    anlamına gelir). Boş/eksik `grpc_url` = bu host için gRPC hiç DENENMEZ
    (network probe'u bile atlanır, bkz. web_hosts.py'nin capability prober'ı).

    `extra_urls` — opsiyonel, satır-veya-virgülle-ayrılmış EK aday adres listesi
    (ör. aynı makineye LAN IP + VS Code devtunnel port-forward + Cloudflare
    tunnel gibi birden fazla yoldan ulaşmak için). `grpc_url` ile AYNI
    "boş=kaldır" semantiği (sır değil). Sıra ÖNCELİK sırasıdır — web_hosts.py'nin
    poller'ı `base_url` başarısız olunca bunları bu sırayla dener; biri
    çalışırsa `promote_base_url()` onu `base_url` yapar (bkz. o fonksiyon)."""
    name = name.strip()
    base_url = _clean_url(base_url)
    token = token.strip()
    grpc_url = _clean_url(grpc_url)
    extra_list = [_clean_url(u) for u in re.split(r"[,\n]+", extra_urls) if u.strip()]

    if not _NAME_RE.match(name):
        return _err(lang, "invalid_name")
    if name == LOCAL_HOST_NAME:
        return _err(lang, "reserved_name")
    if not (base_url.startswith("http://") or base_url.startswith("https://")) or not _url_usable(base_url):
        return _err(lang, "invalid_url")
    if grpc_url and (not (grpc_url.startswith("http://") or grpc_url.startswith("https://")) or not _url_usable(grpc_url)):
        return _err(lang, "invalid_grpc_url")
    for u in extra_list:
        if not (u.startswith("http://") or u.startswith("https://")) or not _url_usable(u):
            return _err(lang, "invalid_extra_url")
    if any(not 33 <= ord(c) <= 126 for c in token):
        return _err(lang, "invalid_token")
    # poller bir reach adresini `base_url` yapabilir (`promote_base_url`): o kayıt aynı adresle yeniden kaydedilebilmeli
    reach_kept = _is_reach_loopback(base_url) and any(
        h.get("name") == name and h.get("base_url") == base_url for h in load_hosts())
    if (not reach_kept and _host_is_blocked(base_url)) or (grpc_url and _host_is_blocked(grpc_url)) \
            or any(_host_is_blocked(u) for u in extra_list if not _is_reach_loopback(u)):
        return _err(lang, "blocked_host")

    # DNS çözümleme (yukarıdaki `_host_is_blocked`) kilit DIŞINDA kalır: yavaş çözümleme hosts.json'u kilitlemesin (review cops)
    with _write_txn():
        hosts, corrupt = _load_for_write()
        if corrupt:
            return _err(lang, "corrupt")
        existing = next((h for h in hosts if h.get("name") == name), None)
        if reach_kept and (existing is None or existing.get("base_url") != base_url):
            return _err(lang, "blocked_host")
        if not token:
            if existing is None:
                return _err(lang, "token_required")
            token = existing.get("token", "")

        record = dict(existing) if existing is not None else {}      # kayıtta tanınmayan alanlar (örn. ileri sürüm) SİLİNMEZ
        record.update({"name": name, "base_url": base_url, "token": token})
        for key, val in (("grpc_url", grpc_url), ("extra_urls", extra_list)):
            if val:
                record[key] = val
            else:
                record.pop(key, None)                                 # boş = kaldır (belgelenmiş semantik)
        if existing is None:
            hosts.append(record)
        else:
            hosts = [record if h.get("name") == name else h for h in hosts]
        _write_hosts(hosts)
        return {"ok": True}


@_txn
def promote_base_url(name: str, new_base_url: str) -> None:
    """web_hosts.py'nin poller'ı, `base_url` başarısız olduğunda `extra_urls`
    listesindeki bir adayın ÇALIŞTIĞINI bulunca çağırır: o adayı `base_url`
    yapar, eskisini `extra_urls`'in BAŞINA geri koyar (bir dahaki sefere yine
    önce onu dener, kullanıcının girdiği önceliği bozmadan basit bir "son
    çalışan öne" kaydırması). `token`/`grpc_url`'e DOKUNMAZ — `save_host()`'un
    genel upsert semantiğinden BİLEREK ayrı, dar bir iç-kullanım fonksiyonu.
    Host artık kayıtlı değilse (silinmiş/yeniden adlandırılmış) sessizce no-op."""
    hosts, corrupt = _load_for_write()
    if corrupt:
        return                                       # bozuk dosyanın üstüne yazılmaz (sessiz no-op)
    changed = False
    for h in hosts:
        if h.get("name") != name:
            continue
        old_base = h.get("base_url", "")
        if old_base == new_base_url or new_base_url not in h.get("extra_urls", []):     # aday bu arada silinmiş olabilir
            break
        extras = [u for u in h.get("extra_urls", []) if u != new_base_url]
        if old_base:
            extras.insert(0, old_base)
        h["base_url"] = new_base_url
        if extras:
            h["extra_urls"] = extras
        elif "extra_urls" in h:
            del h["extra_urls"]
        changed = True
        break
    if changed:
        _write_hosts(hosts)


@_txn
def remove_host(name: str, lang: str = "tr") -> Dict[str, Any]:
    """Idempotent — kayıtlı değilse bile {"ok": True} (settings.py'nin toleranslı
    stiliyle aynı ruh; frontend'in çift-tıklama/stale state için özel hata
    yönetimi yapmasına gerek kalmaz)."""
    hosts, corrupt = _load_for_write()
    if corrupt:
        return _err(lang, "corrupt")
    _write_hosts([h for h in hosts if h.get("name") != name])
    return {"ok": True}


def list_hosts_public() -> List[Dict[str, Any]]:
    """Token ASLA dönmez — browser'a giden TEK yol budur. `has_token` sadece bir
    kayıtlı token OLUP OLMADIĞINI belirtir, değerini asla açığa çıkarmaz.
    `grpc_url`/`extra_urls` (token'ın aksine sır değil) olduğu gibi döner."""
    return [
        {
            "name": h.get("name", ""),
            "base_url": h.get("base_url", ""),
            "grpc_url": h.get("grpc_url") or None,
            "extra_urls": h.get("extra_urls") or [],
            "has_token": bool(h.get("token")),
        }
        for h in load_hosts()
    ]
