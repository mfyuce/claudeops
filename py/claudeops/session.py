"""Session veri modeli — bir çalışan claude CLI session'ı."""
from __future__ import annotations
from dataclasses import dataclass
from typing import Optional
import re

# İsimler base-name (suffix YOK): hc, anomaly, co... Geçiş savunması: eski
# suffix'li adlar (hc58) da base'e (hc) indirgensin diye sondaki rakamlar opsiyonel.
# 2026-08-25: tarih+çakışma suffix'leri de (cops20260824_1, mo20260813_1) base'e
# indirgenir — aksi halde `_1`li adlar roster'daki base kaydına eşleşmiyor,
# panel onları "kayıtsız" sanıyordu.
_NAME_RE = re.compile(r"^([a-z]+)\d*(?:_\d+)*$")


@dataclass
class Session:
    name: str                              # --remote-control değeri (ör. "hc54")
    pid: int
    cwd: str = ""
    sid: Optional[str] = None              # konuşmanın id'si (canlı sessionId, yoksa --resume; bkz. discovery.find_sessions)
    model: Optional[str] = None            # --model değeri
    permission_mode: Optional[str] = None
    effort: Optional[str] = None
    cpu: float = 0.0                       # anlık %CPU (güvenilir aktiflik sinyali)
    cli: str = "claude"                    # hangi provider açtı (claude|agy)
    resumed: Optional[bool] = None         # cmdline'da --resume VARDI mı; None = bilinmiyor (sid'den çıkarılır)
    # Claude Code arka plan oturumu (sessions/<pid>.json `kind:"bg"`): ön yüz kaydı `parkedJobId`, bg kaydı `jobId` taşır.
    # `discovery.fold_background` bg kaydını ön yüz satırına katlar (ayrı satır/DUP olmaz); asıl konuşma bg'dedir.
    kind: str = ""                         # json `kind` ("interactive" | "bg" | ""); yalnız claude json kaynağından
    job_id: Optional[str] = None           # bg kaydının jobId'si
    parked_job_id: Optional[str] = None    # ön yüz kaydının park ettiği işin jobId'si
    create_time: Optional[float] = None    # taramada okunan psutil create_time: öldürmede PID yeniden kullanımına karşı kimlik
    bg_pid: Optional[int] = None           # ön yüze katlanmış bg sürecinin pid'i (Durdur bunu da kapatır)
    host_pane: Optional[object] = None     # `tmux_backend.HostPane`: başka oturumun pane'inde (terminal çözümü doldurur)

    @property
    def is_fresh(self) -> bool:
        """Fresh session = --resume YOK (Faz 2 --new ile açılan). (claude'a --new geçmiyor; ayırt edici
        tek şey --resume'un olmaması.) `sid` taze oturumda da dolu olabildiği için (discovery, CLI'nin
        sessions/<pid>.json'ı) ayrım `resumed` bayrağından okunur; bayrak yoksa (sentetik ya da yalnız
        json'dan gelen girdi) eskisi gibi sid'den."""
        return self.sid is None if self.resumed is None else not self.resumed

    @property
    def base(self) -> str:
        """Taban isim. Normalde isim = base (hc). Geçiş savunması: suffix'li eski
        ad gelirse (hc58) sondaki rakamlar atılır → hc. Böylece guard/handover
        karışık dönemde (hc58 + hc) ikisini de aynı base görür, DUP açmaz."""
        if not self.name:
            return ""
        m = _NAME_RE.match(self.name)
        return m.group(1) if m else self.name

    @property
    def model_short(self) -> str:
        m = self.model or ""
        if self.cli != "claude":
            # agy model id'leri ("claude-sonnet-4-6" gibi) claude anahtar-kelimeleriyle
            # yanlış eşleşip claude session'ıymış gibi görünmesin — id'yi olduğu gibi göster.
            return m or "?"
        for k in ("sonnet", "opus", "haiku", "fable"):
            if k in m:
                return k
        return m or "?"

    @property
    def active(self) -> bool:
        """CPU > 2% = işliyor. (session.json status'u GECİKMELİ — ona güvenme.)"""
        return self.cpu > 2.0
