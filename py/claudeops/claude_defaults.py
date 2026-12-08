"""Claude CLI'nin genel varsayılan model/effort'unu bir canlı geçişin etrafında korur.

Canlı `/model` ve `/effort` oturumla sınırlı DEĞİL: claude ikisini de `~/.claude/settings.json`a "new sessions"
varsayılanı olarak yazar (2.1.339, yalıtılmış TUI ile ölçüldü). Devir düşürmesi yalnız o oturum içindir."""
from __future__ import annotations

import contextlib
import fcntl
import json
import os
from typing import Any, Iterator, Optional

from . import paths
from .diaglog import diag_log

SETTINGS_PATH = os.path.join(paths.CLAUDE_DIR, "settings.json")
LOCK_PATH = os.path.join(paths.CLAUDEOPS_DIR, "claude_defaults.lock")


def _load() -> Optional[dict]:
    try:
        with open(SETTINGS_PATH, encoding="utf-8") as f:
            data = json.load(f)
    except (OSError, ValueError):
        return None
    return data if isinstance(data, dict) else None


def _put_back(now: dict, before: dict, key: str) -> bool:
    if now.get(key) == before.get(key):
        return False
    if key in before:
        now[key] = before[key]
    else:
        now.pop(key, None)
    return True


def _restore(before: dict) -> None:
    now = _load()
    if now is None:
        return
    changed = [k for k in ("model", "effortLevel") if _put_back(now, before, k)]
    old = before.get("modelSettings") or {}
    cur = now.get("modelSettings") or {}
    for model in list(cur):
        if _put_back(cur[model], old.get(model) or {}, "effortLevel"):
            changed.append(f"modelSettings.{model}.effortLevel")
            if not cur[model] and model not in old:
                del cur[model]
    if not changed:
        return
    if not cur and "modelSettings" not in before:
        now.pop("modelSettings", None)
    target = os.path.realpath(SETTINGS_PATH)
    tmp = f"{target}.cops-{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(now, f, indent=2, ensure_ascii=False)
        f.write("\n")
    os.chmod(tmp, os.stat(target).st_mode & 0o777)
    os.replace(tmp, target)
    diag_log("claude_defaults_restored", keys=",".join(changed))


@contextlib.contextmanager
def preserved() -> Iterator[Any]:
    """Blok boyunca kilit tutulur (iki eşzamanlı devir birbirinin düşürülmüş değerini "önceki" sanmasın); çıkışta
    `model`/`effortLevel` eski hâline döner. Kilit/okuma/yazma hatası devri ENGELLEMEZ, günlüğe yazılır."""
    fd, before = None, None
    try:
        os.makedirs(os.path.dirname(LOCK_PATH), exist_ok=True)
        fd = os.open(LOCK_PATH, os.O_RDWR | os.O_CREAT, 0o600)
        fcntl.flock(fd, fcntl.LOCK_EX)
        before = _load()
    except OSError as e:
        diag_log("claude_defaults_snapshot_failed", error=str(e)[:200])
    try:
        yield
    finally:
        try:
            if before is not None:
                _restore(before)
        except (OSError, TypeError, AttributeError, LookupError, ValueError) as e:
            diag_log("claude_defaults_restore_failed", error=str(e)[:200])
        finally:
            if fd is not None:
                os.close(fd)
