"""Panel token geçiş süresi: `web.token.prev` (cops-auth `read_prev` ile AYNI kurallar).

Dosya: satır 1 eski token, satır 2 `pending` (süresiz) ya da bitiş anı (epoch sn). 0600 değilse (grup/diğer biti açık),
normal dosya değilse, bozuksa ya da süresi dolmuşsa YOK sayılır. Eski token yalnız `main` token'ı (yeni) doluyken
anlamlıdır: çağıran yeni token boşsa hiç sormaz (fail-closed). Token log'a/argv'ye girmez."""
import hmac
import os
import stat
import time
from typing import Optional

from .extensions import cookie_value

def _strip(s: str) -> str:
    return s.strip()


def prev_path(token_file: str) -> str:
    return token_file + ".prev"


def read_prev(token_file: str, now: Optional[float] = None) -> Optional[str]:
    """Geçerli eski token ya da None."""
    path = prev_path(token_file)
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOCTTY)
    except OSError:
        return None
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or (st.st_mode & 0o077) != 0:
            return None
        with os.fdopen(fd, "r", encoding="utf-8", errors="strict", closefd=False) as f:
            text = f.read()
    except (OSError, UnicodeDecodeError):
        return None
    finally:
        os.close(fd)
    lines = text.splitlines()
    if len(lines) < 2:
        return None
    raw = _strip(lines[0])
    if not raw:
        return None
    mark = _strip(lines[1])
    if mark != "pending":
        if not mark.isascii() or not mark.isdigit():
            return None
        if (time.time() if now is None else now) >= int(mark):
            return None
    return raw


def matches(given: str, token_file: str, token: str, now: Optional[float] = None) -> bool:
    """`given` geçişteki eski token mı? (yeni `token` boşsa her zaman False; sabit zamanlı)"""
    if not token or not given:
        return False
    prev = read_prev(token_file, now)
    if not prev:
        return False
    try:
        return hmac.compare_digest(given.encode("utf-8", "replace"), prev.encode("utf-8", "replace"))
    except TypeError:
        return False


def cookie_matches(cookie_header: str, token_file: str, token: str, name: str, now: Optional[float] = None) -> bool:
    """Eski token'dan türeyen `cops_ext` çerezi geçerli mi?"""
    if not token or not cookie_header:
        return False
    prev = read_prev(token_file, now)
    if not prev:
        return False
    want = cookie_value(prev).encode("ascii")
    for part in cookie_header.split(";"):
        k, _, v = part.strip().partition("=")
        if k == name and hmac.compare_digest(v.encode("utf-8", "replace"), want):
            return True
    return False
