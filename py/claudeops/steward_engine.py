"""K1 kapısı (TBD#488): değnekçi kimliğini Python mu Rust mı işler. İki parça (docs/rs-c8-steward-engine-design.md 3.1):
niyet bayrağı `settings.steward.engine` (default) / `settings.stewards.<sid>.engine` = `python|rust` ve canlılık kilidi
`<kimlik kökü>/.engine.lock` (flock). Rust motoru kimliğin kilidini `LOCK_EX` tutar; Python her motor girişinde bayrağa
bakar: `rust` ise HİÇBİR şey yapmaz (Rust çökse de Python devralmaz, K4), `python` ise iş boyunca `LOCK_SH|LOCK_NB` alır,
alamazsa atlar."""
import contextlib
import fcntl
import os
from typing import Iterator

from . import settings, steward as sw


def engine_of(sid: str = "default") -> str:
    """Bozuk/eksik ayar = `python` (bugünkü davranış)."""
    try:
        s = settings.load_settings()
        blk = s.get("steward") if sid == "default" else (s.get("stewards") or {}).get(sid)
        return "rust" if isinstance(blk, dict) and blk.get("engine") == "rust" else "python"
    except Exception:
        return "python"


@contextlib.contextmanager
def python_gate(sid: str = "default") -> Iterator[bool]:
    """`True`: Python bu kimlikte çalışabilir (süre boyunca paylaşımlı kilit tutulur); `False`: atla."""
    if engine_of(sid) == "rust":
        yield False
        return
    root = sw.paths_for(sid).root
    try:
        os.makedirs(root, exist_ok=True)
        fd = os.open(os.path.join(root, ".engine.lock"), os.O_RDWR | os.O_CREAT, 0o600)
    except OSError:
        yield False         # kilit dosyası açılamıyorsa dışlama kanıtlanamaz: çalışma
        return
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        except OSError:
            yield False
            return
        yield True
    finally:
        os.close(fd)
