"""Uzak host (node_b, node_a) sohbet arşivini çekme adımları: saf mantık + enjekte edilebilir aktarım.

Bilinen uzak tuhaflıklar (canlı oturumda gözlendi, chats/CLAUDE.md):
  1. Shell oturumuna gönderilen komutun İLK KARAKTERİ kaybolabiliyor: komut BOŞLUK ile başlar (kaybolan boşluktur).
  2. files API kökü = shell oturumunun CANLI cwd'si ve başka biri aynı shell'i kullanırken cwd DEĞİŞEBİLİR (node_b'de gözlendi:
     iki okuma arasında e3 -> e3p): başta kök (`root()`) bir kez okunur, arşiv o MUTLAK dizine yazılır, listeleme/indirme `path=root` ile yapılır.
Yıkıcı komut yok: yalnız kendi geçici dosyalarını (`.chatpull-<etiket>-*`) siler; kullanıcı dosyalarına dokunmaz.
"""
from __future__ import annotations

import re
import shlex
import time
from typing import Any, Callable, Dict, List, Optional, Protocol

from .chat_sources import SECRET_EXCLUDES       # tek kaynak: yerel ayna ve uzak arşiv aynı kimlik listesini dışlar

_TAG = re.compile(r"^[a-z0-9_-]{1,24}$")
DEFAULT_PATHS = [".claude/projects", ".claude/history.jsonl", ".codex", ".gemini"]
PART_MB = 150           # uzak panelin /api/files/download sınırı 200 MB: arşiv bu boyutlu parçalara bölünür, yerelde birleştirilir
# CLI kimlik/oturum anahtarları arşive GİRMEZ (yerelde düz metin kalmasın, TBD#2 ile aynı ilke)
EXCLUDES = [*SECRET_EXCLUDES, "*.key", "*.pem"]


class Transport(Protocol):
    def send(self, cmd: str) -> None: ...                  # shell oturumuna tek satır yaz
    def idle(self) -> bool: ...                            # shell komut bekliyor mu (prompt satırı); başkası çalıştırıyorsa False
    def root(self) -> str: ...                             # files API kökü (shell'in o anki cwd'si, mutlak)
    def listing(self, root: str) -> List[str]: ...         # root dizinindeki dosya adları
    def download(self, root: str, name: str, dest: str) -> int: ...   # bayt sayısı


def names(tag: str, day: str) -> Dict[str, str]:
    if not _TAG.fullmatch(tag) or not re.fullmatch(r"\d{8}", day):
        raise ValueError("etiket/gün geçersiz")
    base = f".chatpull-{tag}-{day}"
    return {"tmp": base + ".tgz.part", "tgz": base + ".tgz", "done": base + ".done", "fail": base + ".fail",
            "parts": base + ".tgz.p"}        # parçalar: <parts>000, 001, ... (panel indirme sınırı 200 MB: PART_MB'lık dilimler)


def _o(outdir: str, name: str) -> str:
    return shlex.quote(outdir.rstrip("/") + "/" + name) if outdir else name


def pack_command(tag: str, day: str, paths: Optional[List[str]] = None, outdir: str = "") -> str:
    """BOŞLUK-önekli, düşük öncelikli tar -> `split` parçalar; bitince `.done` işareti. Kaynaklar `-C ~` ile (cwd DEĞİŞMEZ: files kökü bozulmaz);
    çıktı cwd'ye göreli. `umask 077`: paylaşımlı shell'de arşiv başkalarınca okunamaz. Kimlik dosyaları `--exclude` ile dışarıda."""
    n = names(tag, day)
    ps = " ".join(shlex.quote(p) for p in (paths or DEFAULT_PATHS))
    ex = " ".join(f"--exclude={shlex.quote(e)}" for e in EXCLUDES)
    inner = (f"umask 077; nice -n 19 ionice -c3 tar czf - {ex} --ignore-failed-read -C ~ {ps} 2>/dev/null"
             f" | split -b {PART_MB}M -d -a 3 - {_o(outdir, n['parts'])}; "
             'r=("${PIPESTATUS[@]}"); [ "${r[0]}" -le 1 ] && [ "${r[1]}" -eq 0 ]')       # tar çıkış 1 = uyarı (okunamayan dosya) kabul; >1 ya da split hatası = .fail
    return f" bash -c {shlex.quote(inner)} && touch {_o(outdir, n['done'])} || touch {_o(outdir, n['fail'])}"


def cleanup_command(tag: str, day: str, outdir: str = "") -> str:
    """Yalnız `.chatpull-<etiket>-*` (kendi geçici dosyaları; önceki günlerin artıkları dahil). Kullanıcı dosyalarına dokunmaz."""
    names(tag, day)                       # etiket/gün doğrulaması
    prefix = (outdir.rstrip("/") + "/" if outdir else "") + f".chatpull-{tag}-"
    return f" rm -f -- {shlex.quote(prefix)}*"


def pull(tx: Transport, tag: str, day: str, dest: str, paths: Optional[List[str]] = None,
         wait_s: float = 3600, poll_s: float = 15, sleep: Callable[[float], None] = time.sleep,
         clock: Callable[[], float] = time.monotonic) -> Dict[str, Any]:
    """pack -> `.done` bekle -> indir -> kendi geçici dosyalarını sil. Asla fırlatmaz; dönüş {ok, msg, bytes}."""
    root = ""                               # istisna yolu da BAŞTAKİ kökü temizler (shell cwd'si iş sırasında değişebilir)
    try:
        n = names(tag, day)
        if not tx.idle():                  # paylaşımlı shell: başkası bir iş çalıştırıyor/yazıyor -> TEMİZ vazgeç, hiçbir şey gönderme
            return {"ok": False, "skipped": True, "msg": "shell meşgul, vazgeçildi (sonraki koşuda denenir)", "bytes": 0}
        root = tx.root()
        tx.send(cleanup_command(tag, day, root))     # bayat .done/.tgz kalıntısı eski arşivi indirtmesin
        t_clean = clock()                              # R-2: temizlik gerçekten bitmeden pack gönderme (eski .done ile yarış)
        while n["done"] in (ls0 := tx.listing(root)) or n["fail"] in ls0:
            if clock() - t_clean > min(wait_s, 120):
                return {"ok": False, "msg": "uzak ön temizlik bitmedi (bayat .done/.fail), vazgeçildi", "bytes": 0}
            sleep(min(poll_s, 2))
        tx.send(pack_command(tag, day, paths, root))
        t0 = clock()
        while True:
            ls = tx.listing(root)
            if n["done"] in ls:
                break
            if n["fail"] in ls:              # tar/mv başarısız: 1 saat bekleme, hemen bırak
                tx.send(cleanup_command(tag, day, root))
                return {"ok": False, "msg": "uzak arşiv oluşturulamadı (.fail)", "bytes": 0}
            if clock() - t0 > wait_s:
                tx.send(cleanup_command(tag, day, root))     # zaman aşımında da kendi geçici dosyalarını sil
                return {"ok": False, "msg": "uzak arşiv zaman aşımı (.done yok)", "bytes": 0}
            sleep(poll_s)
        parts = sorted(x for x in ls if x.startswith(n["parts"]))
        if not parts:
            tx.send(cleanup_command(tag, day, root))
            return {"ok": False, "msg": "uzak arşiv parçası yok", "bytes": 0}
        size = _download_parts(tx, root, parts, dest)
        if size <= 0:
            tx.send(cleanup_command(tag, day, root))
            return {"ok": False, "msg": "indirilen arşiv boş", "bytes": 0}
        tx.send(cleanup_command(tag, day, root))
        return {"ok": True, "msg": f"{tag}: {size} bayt", "bytes": size}
    except Exception as e:  # noqa: BLE001
        try:                               # istisna yolunda da kendi uzak geçici dosyalarını sil (en iyi çaba)
            tx.send(cleanup_command(tag, day, root or tx.root()))
        except Exception:  # noqa: BLE001
            pass
        return {"ok": False, "msg": f"{type(e).__name__}: {e}"[:200], "bytes": 0}


def _download_parts(tx: "Transport", root: str, parts: List[str], dest: str) -> int:
    """Parçaları sırayla indirip `dest`'e birleştirir (atomik: .part -> replace). Bir parça boşsa 0 döner."""
    import os
    total = 0
    tmp = dest + ".part"
    os.makedirs(os.path.dirname(dest) or ".", exist_ok=True)
    try:
        with open(tmp, "wb") as out:
            for i, name in enumerate(parts):
                pdest = f"{dest}.p{i:03d}"
                try:
                    sz = tx.download(root, name, pdest)
                    if sz <= 0:
                        return 0
                    with open(pdest, "rb") as f:
                        while True:
                            b = f.read(1 << 20)
                            if not b:
                                break
                            out.write(b)
                    total += sz
                finally:
                    try:
                        os.remove(pdest)
                    except OSError:
                        pass
        os.replace(tmp, dest)
        return total
    finally:
        try:
            os.remove(tmp)
        except OSError:
            pass


# Devam/REPL istemi (bash PS2 `> `, zsh `heredoc> `, Python `>>> `/`... `): kabuk boşta DEĞİL, yazılan komut yarım işe karışır.
_CONTINUATION_PROMPT = re.compile(r"^(?:>|>>>|\.\.\.|(?:\w+ )*(?:quote|dquote|bquote|heredoc|cursh|cmdsubst|pipe|for|while|then)>)\s*$")


# Son sözcüğü yalnız sayı olan satır ("Total 5$", "50%") program çıktısıdır, istem değil ("sh-5.1$" etkilenmez).
_NUMBER_TAIL = re.compile(r"(?:^|\s)\d[\d.,]*\s?[$%#>]\s*$")


class PanelTransport:
    """Panel API üzerinden canlı uzak shell oturumu (`/api/term/input`, `/api/files/*`, host=<ad>); istek zaman aşımı 90 sn."""
    TO = 90.0

    def __init__(self, host: str, session: str):
        self.host, self.session = host, session

    def send(self, cmd: str) -> None:
        from .commands import web_hosts as H
        r, _s = H.proxy_action("/api/term/input", self.host, {"name": self.session, "text": cmd, "auto": True},
                               timeout=self.TO)
        if not r.get("ok"):
            raise RuntimeError(f"term/input: {r}"[:150])

    def idle(self) -> bool:
        from .commands import web_hosts as H
        r, _s = H.proxy_get("/api/term/output", self.host, {"name": self.session, "lang": "en"}, dedup=False, timeout=self.TO)
        from .tmux_backend import strip_ansi          # renkli prompt'ta kaçış dizileri `$ ` eşleşmesini bozmasın
        lines = [ln for ln in strip_ansi(str(r.get("text", ""))).rstrip().split("\n") if ln.strip()]
        if not r.get("ok") or not lines or _CONTINUATION_PROMPT.match(lines[-1]) or _NUMBER_TAIL.search(lines[-1]):
            return False
        return bool(re.search(r"[$#%>] ?$", lines[-1].rstrip() + " "))

    def _list(self, path: str = "") -> Dict[str, Any]:
        from .commands import web_hosts as H
        q = {"name": self.session, "lang": "en"}
        if path:
            q["path"] = path
        r, _s = H.proxy_get("/api/files/list", self.host, q, dedup=False, timeout=self.TO)
        if not r.get("ok"):
            raise RuntimeError(f"files/list: {r}"[:150])
        return r

    def root(self) -> str:
        return str(self._list()["path"])

    def listing(self, root: str) -> List[str]:
        return [e["name"] for e in self._list(root).get("entries", []) if not e.get("is_dir")]

    def download(self, root: str, name: str, dest: str) -> int:
        from .commands import web_hosts as H
        body, _st, _h, err = H.proxy_get_raw("/api/files/download", self.host,
                                             {"name": self.session, "path": root.rstrip("/") + "/" + name, "lang": "en"})
        if err or not body or int(_st or 0) != 200:       # hata JSON'u arşiv diye diske yazılmasın
            raise RuntimeError(f"files/download: {err or 'HTTP ' + str(_st)}"[:150])
        import os
        os.makedirs(os.path.dirname(dest) or ".", exist_ok=True)
        tmp = dest + ".part"
        with open(tmp, "wb") as f:
            f.write(body)
        os.replace(tmp, dest)
        return len(body)
