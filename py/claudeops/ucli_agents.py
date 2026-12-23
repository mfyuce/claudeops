"""ucli alt ajanları (unified-cli `--allow-agents`): kayıt defteri, oturuma özel ajan token'ı, ad kuralları. Yaprak modül
(web/provider içe aktarmaz): `providers/ucli_provider.py` token üretimi için, `commands/web_agents.py` uç noktalar için
kullanır.

Güvenlik duruşu:
- Token oturum başına `secrets.token_hex(32)`; YALNIZ 0600 dosyada (`TOKEN_DIR/<oturum>`) ve ucli süreci env'inde
  (`UCLI_AGENT_TOKEN="$(cat dosya)"`) durur; argv'ye ve loga ASLA girmez. Kayıt defterinde yalnız SHA-256 özeti tutulur.
- Token yalnız `/api/agents/*` yollarında geçerlidir (web.py `_agents_caller`) ve yalnız o üst oturumun çocukları için.
- Derinlik 1: çocuk (`<üst>_aj<N>`) ajan token'ı ALMAZ (`is_child_name`), çocuğun çocuğu açılamaz.
"""
from __future__ import annotations

import contextlib
import hashlib
import json
import os
import re
import secrets
import threading
import time
from typing import Any, Dict, Iterator, List, Optional, Tuple

from .atomic_json import atomic_write_json, atomic_write_text, file_lock
from .paths import CLAUDEOPS_DIR
from . import preview
from .preview import preview_only  # noqa: F401  (eski yol: `ucli_agents.preview_only`)
from .settings import load_settings
from . import jsonbound as _jsonbound

STATE_FILE = os.path.join(CLAUDEOPS_DIR, "ucli_agents.json")
TOKEN_DIR = os.path.join(CLAUDEOPS_DIR, "ucli_agent_tokens")

MAX_LIVE_CHILDREN = 2           # üst başına en çok canlı çocuk
DEFAULT_MAX_COST_USD = 2.0      # çocuk başına USD tavanı (ayar: ucli_agents_max_cost_usd)
MAX_RECORDS_PER_PARENT = 50     # durmuş çocuk kayıtlarından en yeni N tanesi tutulur (status/result durduktan sonra da okunur)
STARTING_GRACE_SECONDS = 120.0  # "starting" kaydı oturum henüz görünmese de bu kadar süre canlı sayılır
MAX_TEXT_CHARS = 20000

_CHILD_RE = re.compile(r"^(?P<parent>.+)_aj(?P<n>[1-9][0-9]*)$")
_SAFE_NAME_RE = re.compile(r"\A[A-Za-z0-9][A-Za-z0-9_.-]{0,99}\Z")     # `$` sondaki satır sonunu da kabul ederdi

_LOCK = threading.RLock()
_PANEL_PORT: Optional[int] = None


# -- ayarlar ---------------------------------------------------------------------------------------------------------

_OFF_WORDS = ("off", "0", "false", "no", "none", "disabled", "kapali", "kapalı")


def enabled() -> bool:
    """`ucli_agents` ayarı: varsayılan AÇIK, `off` (ve eşanlamlıları) kapatır. Asla fırlatmaz."""
    v = load_settings().get("ucli_agents")
    return (("on" if v is None else str(v)).strip().lower() or "on") not in _OFF_WORDS


def ask_enabled() -> bool:
    """`ucli_agents_ask` ayarı (varsayılan KAPALI, `on`/`1`/`true` açar): çocuk ajanlar `--ask-dir` ile açılır; soruları terminalde
    kimsenin görmediği bir yerde takılmaz, panelde (UcliAskBox) sahibe düşer ve üst ajan `status`ta `waiting_input` görür
    (docs/ucli-approval-design.md S5). Asla fırlatmaz."""
    return str(load_settings().get("ucli_agents_ask") or "").strip().lower() in ("on", "1", "true", "yes") or ask_edit_enabled()


def ask_edit_enabled() -> bool:
    """`ucli_agents_ask_edit` (varsayılan KAPALI): `mode: edit` çocuğun HER dosya düzenlemesi sahibe sorulur (`--ask-edit`, soru kanalı `ask_dir`
    olduğundan `ucli_agents_ask` da açılır). Asla fırlatmaz."""
    return str(load_settings().get("ucli_agents_ask_edit") or "").strip().lower() in ("on", "1", "true", "yes")


def max_cost_usd() -> float:
    """`ucli_agents_max_cost_usd` (varsayılan 2): çocuk başına USD tavanı; 0 = tavan yok. Bozuk değer varsayılana düşer."""
    raw = load_settings().get("ucli_agents_max_cost_usd")
    if raw in (None, ""):
        return DEFAULT_MAX_COST_USD
    try:
        v = float(str(raw).strip().replace(",", "."))
    except ValueError:
        return DEFAULT_MAX_COST_USD
    if v != v or v < 0 or v == float("inf"):
        return DEFAULT_MAX_COST_USD
    return min(v, 100.0)


def set_panel_port(port: Optional[int]) -> None:
    """Panelin dinlediği port (web `run` çağırır). Bilinmiyorsa ajan özelliği açılmaz (yanlış porta yönlendirmeyelim)."""
    global _PANEL_PORT
    _PANEL_PORT = int(port) if port else None


def panel_url() -> Optional[str]:
    return f"http://127.0.0.1:{_PANEL_PORT}" if _PANEL_PORT else None


# -- adlar -----------------------------------------------------------------------------------------------------------

def is_child_name(name: str) -> bool:
    return bool(_CHILD_RE.match(name or ""))


def parent_of_name(name: str) -> Optional[str]:
    m = _CHILD_RE.match(name or "")
    return m.group("parent") if m else None


def fold_text(text: Any) -> str:
    """Çok satırlı metni TEK satıra katlar (ucli REPL'i her satırı ayrı tur sayar); boş satırlar atılır, kontrol karakterleri
    boşluğa döner, uzunluk `MAX_TEXT_CHARS` ile sınırlı. REPL komutu gibi okunmasın diye `/`, `!`, `@` ile başlayan metnin önüne
    düz bir önek konur."""
    s = str(text or "").replace("\r\n", "\n").replace("\r", "\n")
    s = re.sub(r"[\x00-\x08\x0b-\x1f\x7f]", " ", s)
    s = " ".join(p.strip() for p in s.split("\n") if p.strip())
    s = " ".join(s.split("\t")).strip()
    s = s[:MAX_TEXT_CHARS]
    if s[:1] in ("/", "!", "@"):
        s = "Message: " + s
    return s


# -- yetki sınırı ----------------------------------------------------------------------------------------------------
# Çocuğun argv'si güncel ayarlardan kurulur; üst oturum ise başlatıldığı andaki bayraklarla yaşar (ayar sonradan açılmış
# ya da SearXNG o an hazır olmayabilir). Alt küme kuralı (unified-cli K-3 R2): web/betik bayrakları üstün argv'siyle kesişir.
_SCRIPT_RANK = {"": 0, "read": 1, "full": 2}
_SEARCH_FLAGS = ("--search-url", "--search-flavor", "--search-token-env")


def read_cmdline(pid: Any) -> List[str]:
    """Çalışan sürecin argv'si; okunamazsa `[]` (hiçbir yetki sayılmaz)."""
    if not isinstance(pid, int) or pid <= 0:
        return []
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            raw = f.read()
    except OSError:
        return []
    return [a.decode("utf-8", "replace") for a in raw.split(b"\0") if a]


def parent_caps(argv: List[str]) -> Dict[str, Any]:
    """Üst oturumun argv'sindeki web/betik yetkileri. Değersiz `--allow-script` en dar kip (`read`) sayılır."""
    search = fetch = False
    domains: List[str] = []
    script = ""
    for i, tok in enumerate(argv):
        flag, eq, val = tok.partition("=")
        if not eq:
            val = argv[i + 1] if i + 1 < len(argv) else ""
        if flag == "--search-url":
            search = True
        elif flag == "--allow-fetch":
            fetch = True
        elif flag == "--allow-fetch-domain" and val:
            domains.append(val)
        elif flag == "--allow-script":
            script = tok.partition("=")[2] if eq else "read"
    return {"search": search, "fetch_domains": domains if fetch else [],
            "script": script if script in _SCRIPT_RANK else "read"}


def limit_to_caps(argv: List[str], caps: Any) -> List[str]:
    """Çocuk argv'sinden `caps`i aşan web/betik bayraklarını çıkarır. `caps` yoksa/bozuksa hiçbiri kalmaz."""
    caps = caps if isinstance(caps, dict) else {}
    search = caps.get("search") is True
    raw = caps.get("fetch_domains")
    allowed = {d for d in raw if isinstance(d, str)} if isinstance(raw, list) else set()
    script = caps.get("script") if caps.get("script") in ("read", "full") else ""
    keep_fetch = any(a == "--allow-fetch-domain" and i + 1 < len(argv) and argv[i + 1] in allowed
                     for i, a in enumerate(argv))
    out: List[str] = []
    i = 0
    while i < len(argv):
        tok = argv[i]
        if tok in _SEARCH_FLAGS and not search:
            i += 2
        elif tok == "--allow-fetch-domain":
            if i + 1 < len(argv) and argv[i + 1] in allowed:
                out += argv[i:i + 2]
            i += 2
        elif tok == "--allow-fetch" and not keep_fetch:
            i += 1
        elif tok.startswith("--allow-script="):
            mode = min(tok.partition("=")[2], script, key=lambda m: _SCRIPT_RANK.get(m, 0))
            if _SCRIPT_RANK.get(mode, 0):
                out.append(f"--allow-script={mode}")
            i += 1
        else:
            out.append(tok)
            i += 1
    return out


# -- kayıt defteri ---------------------------------------------------------------------------------------------------

def _empty() -> Dict[str, Any]:
    return {"parents": {}, "children": {}}


def _load() -> Dict[str, Any]:
    try:
        with open(STATE_FILE, encoding="utf-8") as f:
            data = _jsonbound.load(f)
    except (OSError, ValueError):
        return _empty()
    if not isinstance(data, dict):
        return _empty()
    for k in ("parents", "children"):
        if not isinstance(data.get(k), dict):
            data[k] = {}
    return data


def _keep_corrupt_copy() -> None:
    """Defter bozuksa (`_load` boş sayar) üzerine yazmadan ÖNCE `<defter>.corrupt-<özet>` kopyası (0600) bırak.
    Okunamayan defter ya da yazılamayan kopya `OSError`: üzerine yazılmaz."""
    try:
        with open(STATE_FILE, "rb") as f:
            raw = f.read()
    except FileNotFoundError:
        return
    try:
        data = _jsonbound.loads(raw.decode("utf-8"))
        if isinstance(data, dict) and all(isinstance(data.get(k, {}), dict) for k in ("parents", "children")):
            return
    except (ValueError, RecursionError):
        pass
    copy = f"{STATE_FILE}.corrupt-{hashlib.sha256(raw).hexdigest()[:12]}"
    try:
        fd = os.open(copy, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    except FileExistsError:
        return
    with os.fdopen(fd, "wb") as f:
        f.write(raw)


def _save(data: Dict[str, Any]) -> None:
    _keep_corrupt_copy()
    os.makedirs(os.path.dirname(STATE_FILE), mode=0o700, exist_ok=True)
    atomic_write_json(STATE_FILE, data, mode=0o600)      # benzersiz tmp + O_EXCL|O_NOFOLLOW + fsync + replace (review cliops R-8)


@contextlib.contextmanager
def _writing() -> Iterator[None]:
    """Oku-değiştir-yaz kilidi: süreç içi + süreçler arası (CLI ve panel aynı defteri yazar; kayıt kaybolmasın)."""
    with _LOCK, file_lock(STATE_FILE):
        yield


def _digest(token: str) -> str:
    return hashlib.sha256(token.encode("utf-8")).hexdigest()


def token_file(session_name: str) -> str:
    return os.path.join(TOKEN_DIR, session_name)


def _write_token_file(session_name: str, token: str) -> str:
    if not _SAFE_NAME_RE.match(session_name or ""):
        raise ValueError("unsafe session name")
    os.makedirs(TOKEN_DIR, mode=0o700, exist_ok=True)
    os.chmod(TOKEN_DIR, 0o700)
    path = token_file(session_name)
    atomic_write_text(path, token, mode=0o600)
    return path


def issue_token(session_name: str) -> str:
    """`session_name` (üst oturum) için YENİ token üretir (eskisi geçersizleşir), 0600 dosyaya yazar, özetini kaydeder;
    dönen değer DOSYA YOLU (token'ın kendisi hiçbir yerde dönmez). Çocuk adı ya da güvensiz ad için ValueError."""
    if is_child_name(session_name):
        raise ValueError("child sessions do not get an agent token (depth 1)")
    if preview.active():      # kuru kurulum token ÜRETMEZ/dosya yazmaz (çalışan oturumun token'ı bozulmasın)
        if not _SAFE_NAME_RE.match(session_name or ""):
            raise ValueError("unsafe session name")      # gerçek koşuyla aynı red
        return token_file(session_name)
    token = secrets.token_hex(32)
    with _writing():     # dosya + özet TEK kilitte: eşzamanlı iki çağrıda dosyadaki token ile kayıtlı özet ayrışmasın
        _keep_corrupt_copy()      # kopyalanamıyorsa token dosyasına da dokunma
        data = _load()
        if not isinstance(data["parents"].get(session_name, {}), dict):      # token yazılmadan ÖNCE reddet
            raise TypeError("ucli_agents: üst oturum kaydı nesne değil; defteri düzelt")
        path = _write_token_file(session_name, token)
        rec = data["parents"].setdefault(session_name, {})
        rec.update(sha256=_digest(token), issued=time.time())
        rec.setdefault("seq", 0)
        _save(data)
    return path


def parent_for_token(token: str) -> Optional[str]:
    """Bearer token -> üst oturum adı (geçerli değilse None). Tüm kayıtlar sabit zamanlı karşılaştırılır."""
    if not token or not isinstance(token, str) or len(token) > 256:
        return None
    h = _digest(token)
    found = None
    with _LOCK:
        parents = _load()["parents"]
    for name, rec in parents.items():
        d = rec.get("sha256") if isinstance(rec, dict) else None
        if isinstance(d, str) and secrets.compare_digest(h, d):
            found = name
    return found


def revoke_parent(session_name: str, issued_before: Optional[float] = None) -> bool:
    """Üst oturum kapandı: token dosyası silinir, özet düşer (çocuk kayıtları KALIR: status/result okunabilsin).
    `issued_before`: token bu andan SONRA verilmişse dokunulmaz; karşılaştırma kilit altında (tarama ile iptal arasında
    aynı adla yeniden açılan oturumun token'ı silinmesin). `issued`ı okunamayan kayıt eski sayılır. Dönüş: iptal edildi mi."""
    with _writing():
        data = _load()
        rec = data["parents"].get(session_name)
        if issued_before is not None:
            issued = rec.get("issued") if isinstance(rec, dict) else None
            if isinstance(issued, (int, float)) and issued > issued_before:
                return False
        if _SAFE_NAME_RE.match(session_name or ""):     # güvensiz ad (`../x`) dosya silmeye dönüşmesin
            try:
                os.remove(token_file(session_name))
            except OSError:
                pass
        if isinstance(rec, dict) and "sha256" in rec:
            rec.pop("sha256", None)
            _save(data)
    return True


def parents() -> List[str]:
    with _LOCK:
        return [n for n, r in _load()["parents"].items() if isinstance(r, dict) and r.get("sha256")]


def get_child(name: str) -> Optional[Dict[str, Any]]:
    with _LOCK:
        rec = _load()["children"].get(name)
    return dict(rec) if isinstance(rec, dict) else None


def children_of(parent: str) -> Dict[str, Dict[str, Any]]:
    with _LOCK:
        ch = _load()["children"]
    return {n: dict(r) for n, r in ch.items() if isinstance(r, dict) and r.get("parent") == parent}


def all_children() -> Dict[str, Dict[str, Any]]:
    with _LOCK:
        ch = _load()["children"]
    return {n: dict(r) for n, r in ch.items() if isinstance(r, dict)}


def is_live(rec: Dict[str, Any], running: "set[str]", name: str, now: Optional[float] = None) -> bool:
    """Çocuk kaydı canlı mı: durdurulmamış ve (oturum çalışıyor ya da başlatma tazesi)."""
    if rec.get("status") == "stopped":
        return False
    if name in running:
        return True
    t = time.time() if now is None else now
    return rec.get("status") == "starting" and t - float(rec.get("created") or 0) < STARTING_GRACE_SECONDS


def reserve_child(parent: str, running: "set[str]", exists, fields: Dict[str, Any]) -> Tuple[Optional[str], str]:
    """Kilit altında: üst başına canlı çocuk sınırını denetler ve `<üst>_aj<N>` adını "starting" olarak ayırır.
    `exists(name) -> bool`: ad başka yerde (instance kaydı vb.) kullanılıyorsa N atlanır. (ad, "") ya da (None, hata)."""
    if is_child_name(parent):
        return None, "an agent cannot start agents (depth limit 1)"
    with _writing():
        data = _load()
        mine = {n: r for n, r in data["children"].items() if isinstance(r, dict) and r.get("parent") == parent}
        live = [n for n, r in mine.items() if is_live(r, running, n)]
        if len(live) >= MAX_LIVE_CHILDREN:
            return None, f"live agent limit reached ({MAX_LIVE_CHILDREN} per parent): stop one first"
        prec = data["parents"].setdefault(parent, {"seq": 0})
        n = int(prec.get("seq") or 0)
        while True:
            n += 1
            name = f"{parent}_aj{n}"
            if name not in data["children"] and not exists(name):
                break
        prec["seq"] = n
        rec = {"parent": parent, "status": "starting", "created": time.time()}
        rec.update(fields)
        data["children"][name] = rec
        _prune(data, parent)
        _save(data)
    return name, ""


def _prune(data: Dict[str, Any], parent: str) -> None:
    stopped = sorted(((r.get("created") or 0, n) for n, r in data["children"].items()
                      if isinstance(r, dict) and r.get("parent") == parent and r.get("status") == "stopped"))
    for _t, n in stopped[:-MAX_RECORDS_PER_PARENT]:
        data["children"].pop(n, None)


def update_child(name: str, **fields: Any) -> None:
    with _writing():
        data = _load()
        rec = data["children"].get(name)
        if isinstance(rec, dict):
            rec.update(fields)
            _save(data)


def mark_stopped(name: str, reason: str = "") -> None:
    update_child(name, status="stopped", stopped_at=time.time(), **({"reason": reason} if reason else {}))
