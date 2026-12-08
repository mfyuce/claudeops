"""Son N dakikanın model bazlı token kullanımı (claude transkriptlerinden; YALNIZ izleme, hiçbir karara bağlanmaz).

Ana oturumlar ve alt ajanlar (`<oturum>/subagents/agent-*.jsonl`) dahil `~/.claude/projects/**.jsonl` taranır; dosyalar
sondan okunur (pencere dışına çıkınca durur), bu yüzden dev transkriptler de ucuz. Sonuç 60 sn önbellekli ve ARKA PLAN
iş parçacığında yenilenir: `/api/status` hiç beklemez, ilk çağrıda `None` döner (UI gizler). Asla fırlatmaz."""

import glob
import json
import os
import re
import threading
import time
from datetime import datetime
from typing import Any, Dict, Optional

from . import paths

# Test koşucusu altında canlı transkriptler taranmaz (durum dizini gibi geçici yere döner).
PROJECTS_DIR = (os.path.join(paths.CLAUDEOPS_DIR, "projects") if paths._under_test_runner()
                else os.path.expanduser("~/.claude/projects"))


def label_noise(projects_dir: str) -> str:
    """Proje dizin adındaki ev dizini öneki (`-home-<kullanıcı>-work-`): `~/.claude/projects`in ev dizininden türer (sabit değil)."""
    home = os.path.dirname(os.path.dirname(projects_dir.rstrip("/")))
    return re.sub(r"[^A-Za-z0-9]", "-", home) + "-work-"
WINDOW_MINUTES = 60
CACHE_SECONDS = 60
_BLOCK = 1 << 20          # 1 MiB'lık bloklarla sondan oku
_FAMILIES = ("fable", "opus", "sonnet", "haiku")

_lock = threading.Lock()
_state: Dict[str, Any] = {"at": 0.0, "value": None, "running": False}


def _family(model: str) -> str:
    m = (model or "").lower()
    for f in _FAMILIES:
        if f in m:
            return f
    return "other"


def _iter_recent_lines(path: str, cutoff: float):
    """Dosyayı sondan blok blok okur; satırları (yeniden eskiye) verir. Bir satırın zaman damgası `cutoff`ten eskiyse durur.

    Bloklar biriktirilmez: yalnız satır sınırları (konum) izlenir, bloğu aşan satır bir kez okunur. `session_usage`
    sınırını aşan satır hiç okunmaz: atlanır ve oradaki sayaca girer."""
    from . import session_usage as su       # geç içe aktarma: `session_usage` bu modülden `_family` alır
    with open(path, "rb") as f:
        f.seek(0, os.SEEK_END)
        pos = end = f.tell()                # end: henüz başı bulunmamış satırın bitişi
        while pos > 0:
            step = min(_BLOCK, pos)
            pos -= step
            f.seek(pos)
            block = f.read(step)
            cut = len(block)
            oldest = None
            while True:
                nl = block.rfind(b"\n", 0, cut)
                if nl < 0 and pos > 0:
                    break                   # satırın başı daha önceki blokta
                start = pos + nl + 1        # nl == -1 yalnız dosya başında: start 0
                if end - start > su._MAX_LINE_BYTES:
                    su._skipped["usage_line_too_long"] += 1
                else:
                    if end <= pos + len(block):
                        raw = block[start - pos:end - pos]
                    else:
                        f.seek(start)
                        raw = f.read(end - start)
                    oldest = raw
                    if raw.strip():
                        yield raw
                if nl < 0:
                    break
                end, cut = pos + nl, nl
            # En eski satırın zaman damgası pencere dışındaysa dur (bir sonraki blok daha da eski).
            if oldest is not None:
                try:
                    ts = json.loads(oldest).get("timestamp")
                    if ts and datetime.fromisoformat(ts.replace("Z", "+00:00")).timestamp() < cutoff:
                        return
                except (ValueError, TypeError, AttributeError):    # nesne olmayan satır / dizgi olmayan damga: karar yok
                    pass


def _sub_effort(path: str) -> str:
    """Alt ajan transkriptinin yanındaki `.meta.json`dan effort ("" = kayıtlı değil). Ana oturumda effort transkriptte YOK."""
    try:
        with open(path[:-len(".jsonl")] + ".meta.json", encoding="utf-8") as f:
            return str((json.load(f) or {}).get("effort") or "").lower()
    except (OSError, ValueError, AttributeError):
        return ""


def _row_turn(raw: bytes, cutoff: float):
    """(id, requestId, aile, taze, okuma, çıktı); sayılmayan satır None. Bozuk kayıtta istisna (çağıran sayar)."""
    r = json.loads(raw)
    if not isinstance(r, dict):
        raise TypeError("satır nesne değil")
    m = r.get("message") or {}
    u = m.get("usage")
    if r.get("type") != "assistant" or not isinstance(u, dict):
        return None
    try:
        ts = datetime.fromisoformat(str(r.get("timestamp", "")).replace("Z", "+00:00")).timestamp()
    except ValueError:
        return None
    if ts < cutoff:
        return None
    f = _family(m.get("model", ""))
    if f == "other" and not m.get("model"):
        return None
    fresh = int(u.get("input_tokens", 0)) + int(u.get("cache_creation_input_tokens", 0))
    read = int(u.get("cache_read_input_tokens", 0))
    out = int(u.get("output_tokens", 0))
    mid, rid = m.get("id"), r.get("requestId")
    hash((mid, rid))                        # liste/sözlük kimlik: TypeError
    return mid, rid, f, fresh, read, out


def scan(minutes: int = WINDOW_MINUTES, now: Optional[float] = None) -> Dict[str, Any]:
    """{window_minutes, families: {fam: {calls, fresh, read, out}}, fable_top: [{label, calls, fresh, read}], efforts: {"fam/effort": {...}}, fable_agents: N} (token sayıları)."""
    from . import session_usage as su       # geç içe aktarma (döngü)
    now = now or time.time()
    cutoff = now - minutes * 60
    fam: Dict[str, Dict[str, int]] = {}
    fable: Dict[str, Dict[str, Any]] = {}
    efforts: Dict[str, Dict[str, int]] = {}      # "<aile>/<effort>" → sayaçlar (yalnız effort'u bilinen alt ajanlar)
    noise = label_noise(PROJECTS_DIR)
    fable_agents: set = set()                    # penceredeki Fable alt ajan transkriptleri ("en çok 1 Fable ajanı" denetimi)
    for path in glob.glob(os.path.join(PROJECTS_DIR, "**", "*.jsonl"), recursive=True):
        try:
            if os.path.getmtime(path) < cutoff:
                continue
            is_sub = "/subagents/" in path
            proj = os.path.relpath(path, PROJECTS_DIR).split(os.sep)[0]
            effort = _sub_effort(path) if is_sub else ""
            turns: Dict[Any, list] = {}
            for raw in _iter_recent_lines(path, cutoff):
                if b'"usage"' not in raw:
                    continue
                try:
                    row = _row_turn(raw, cutoff)
                except (ValueError, TypeError, AttributeError, OverflowError):
                    su._skipped["usage_row"] += 1       # beklenmeyen tipte kayıt tek satır düşürür, özeti değil
                    continue
                if row is None:
                    continue
                mid, rid, f, fresh, read, out = row
                # Aynı API cevabı içerik bloğu başına birden çok satıra bölünür (aynı message.id + requestId): tur başına bir kez say,
                # tekrarlarda alan başına en büyük değer (session_usage ile aynı kural). Kimliksiz satır tek başına sayılır.
                key = (mid, rid) if mid else ("row", len(turns))
                prev = turns.get(key)
                if prev:
                    prev[1], prev[2], prev[3] = max(prev[1], fresh), max(prev[2], read), max(prev[3], out)
                else:
                    turns[key] = [f, fresh, read, out]
            for f, fresh, read, out in turns.values():
                a = fam.setdefault(f, {"calls": 0, "fresh": 0, "read": 0, "out": 0})
                a["calls"] += 1
                a["fresh"] += fresh
                a["read"] += read
                a["out"] += out
                if effort:
                    e = efforts.setdefault(f"{f}/{effort}", {"calls": 0, "fresh": 0, "read": 0})
                    e["calls"] += 1
                    e["fresh"] += fresh
                    e["read"] += read
                if f == "fable" and is_sub:
                    fable_agents.add(path)
                if f == "fable":
                    label = proj.replace(noise, "")[-34:]
                    label += " (alt ajan)" if is_sub else ""
                    b = fable.setdefault(label, {"label": label, "calls": 0, "fresh": 0, "read": 0})
                    b["calls"] += 1
                    b["fresh"] += fresh
                    b["read"] += read
        except OSError:
            continue
    top = sorted(fable.values(), key=lambda x: -(x["read"] + 12 * x["fresh"]))[:5]
    return {"window_minutes": minutes, "at": now, "families": fam, "fable_top": top,
            "efforts": efforts, "fable_agents": len(fable_agents)}


def _refresh() -> None:
    try:
        value = scan()
    except Exception:
        value = None
    with _lock:
        _state["value"], _state["at"], _state["running"] = value, time.time(), False


def summary() -> Optional[Dict[str, Any]]:
    """Önbellekteki özet; bayatsa arka planda yenilemeyi başlatır ve eskiyi (ya da ilk seferde None) hemen döner."""
    with _lock:
        stale = time.time() - _state["at"] >= CACHE_SECONDS
        if stale and not _state["running"]:
            _state["running"] = True
            threading.Thread(target=_refresh, name="model-usage", daemon=True).start()
        return _state["value"]
