"""Canlı pane'e komut/mesaj yazan `compact` ve `handover` için ortak kapı: oturum başına dosya kilidi + ekran denetimi.

Rust ikizi `cops-ep-session::send_gate`: kilit yolu (`<CLAUDEOPS_DIR>/send-locks/<ad>.lock`) ve ret kodları AYNI."""
from __future__ import annotations

import contextlib
import fcntl
import os
from typing import Iterator

from . import paths, tmux_backend, trust_dialog
from .atomic_json import LockError, _open_lock_file
from .providers import get_provider
from .providers.claude_provider import _SWITCH_GUIDE_RE, _open_switch_dialog, _screen_rows

_LOCK_NAME_MAX = 200


def lock_path(name: str) -> str:
    safe = "".join(chr(b) if (chr(b).isascii() and (chr(b).isalnum() or chr(b) in "_.-")) else "%%%02X" % b
                   for b in name.encode("utf-8", "surrogateescape"))
    return os.path.join(str(paths.CLAUDEOPS_DIR), "send-locks", safe[:_LOCK_NAME_MAX] + ".lock")


@contextlib.contextmanager
def send_lock(name: str) -> Iterator[bool]:
    """BEKLEMEYEN özel `flock` (süreçler ve iş parçacıkları arası; Python web ile Rust front aynı dosya). False = başka
    bir compact/handover bu oturuma yazıyor ya da kilit alınamadı: çağıran HİÇBİR ŞEY yazmadan reddeder."""
    path = lock_path(name)
    fd = None
    try:
        try:
            os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
            fd = _open_lock_file(path)
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            got = True
        except (LockError, OSError):
            got = False
        yield got
    finally:
        if fd is not None:
            os.close(fd)


def screen_refusal(raw: str) -> str:
    """`capture-pane -e` claude ekranı: "question_open" (diyalog), "input_draft" (gönderilmemiş metin) ya da "".
    Soluk/gri öneri taslak sayılmaz (`input_box`). Tanınmayan ekran "" (eski davranış)."""
    text = tmux_backend.strip_ansi(raw)
    if _open_switch_dialog(text):
        return "question_open"
    box = tmux_backend.input_box(raw)
    if box is None:
        return "question_open" if trust_dialog.classify(text) else ""
    lines = text.split("\n")
    last_rule = max(i for i, line in enumerate(lines) if "\u2500" * 4 in line)
    # "kutu"nun altında menü yardım satırı: o `❯` bir giriş istemi değil, diyaloğun seçili seçeneği
    if any(_SWITCH_GUIDE_RE.search(r) for r in _screen_rows("\n".join(lines[last_rule + 1:]))):
        return "question_open"
    if box[1].replace("\u276f", "").replace("\u2502", "").strip():
        return "input_draft"
    return ""


def pane_refusal(name: str, cli: str) -> str:
    """Pane'e yazmadan hemen önce: "secret_prompt" | "question_open" | "input_draft" | "". Ekran ayrıştırması yalnız
    claude TUI'si için; okunamayan pane "" (gönderim kendi maske korumasıyla kapalı düşer)."""
    if tmux_backend.pane_is_masked_input(name) is True:
        return "secret_prompt"
    if get_provider(cli).name != "claude":      # tanınmayan ad claude sayılır (Rust `Cli::parse`)
        return ""
    snap = tmux_backend.tmux_pane_snapshot(name)
    return "" if snap is None else screen_refusal(snap[1])
