"""Loopback yönlendirme portuna token göndermeden önce portu KİMİN dinlediğini denetler (güvenlik V1; Rust eşi
`copsd` `upstream_guard`). Uzak panel kaydı `http://127.0.0.1:<port>` ise port tünel düşünce boşalır ve makinedeki
başka bir hesap onu alabilir. Yalnız kendi uid'imiz ya da root kabul edilir; dinleyici bulunamaz ya da tablo
okunamazsa da reddedilir. Pencereyi daraltır, kapatmaz."""
from __future__ import annotations

import ipaddress
import os
import sys
from typing import Optional

from .commands.front_cmd import _accepts, _canon, _hex_addr

_PROC = "/proc"


def _listener_uid(ip, port: int) -> Optional[int]:
    """Çekirdeğin seçim sırasıyla: tam adres, aynı ailenin jokeri, `[::]`. Dinleyici yoksa None."""
    want = _canon(ip)
    wildcard = None
    for name in (("net/tcp", "net/tcp6") if want.version == 4 else ("net/tcp6",)):
        try:
            fh = open(os.path.join(_PROC, name), encoding="utf-8", errors="replace")
        except FileNotFoundError:
            if name == "net/tcp6":  # IPv6'sız çekirdek
                continue
            raise
        with fh:
            next(fh, None)
            for line in fh:
                c = line.split()
                # Çekirdek dinleyicileri tablonun başına yazar: ilk LISTEN olmayan satırda durulur.
                if len(c) < 8 or c[3] != "0A":
                    break
                la = _hex_addr(c[1])
                if la is None or la[1] != port or not _accepts(la[0], want) or not c[7].isdigit():
                    continue
                if _canon(la[0]) == want:
                    return int(c[7])
                if wildcard is None:
                    wildcard = int(c[7])
        if wildcard is not None:
            break
    return wildcard


def _ip(host: str):
    try:
        return ipaddress.ip_address(host.split("%")[0])
    except ValueError:
        return None


def is_loopback(host: str) -> bool:
    """`host` bir loopback IP literali mi."""
    ip = _ip(host)
    return ip is not None and _canon(ip).is_loopback


def refusal(host: str, port: int) -> Optional[str]:
    """`host:port`a veri gönderilemiyorsa nedeni, gönderilebiliyorsa None. Loopback olmayan hedefte denetim yok."""
    if not is_loopback(host) or not sys.platform.startswith("linux"):
        return None
    ip = _ip(host)
    try:
        uid = _listener_uid(ip, port)
    except OSError as e:
        return f"soket tablosu okunamadı: {e}"
    if uid is None:
        return "dinleyen soket doğrulanamadı"
    if uid not in (os.getuid(), 0):
        return f"portu başka kullanıcı dinliyor (uid {uid})"
    return None
