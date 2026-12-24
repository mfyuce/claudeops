"""CLI provider arayüzü — her yönetilen CLI (claude, agy, ...) bu sınıfı doldurur.

Manager kod (spawn.py/discovery.py/commands/web.py) YALNIZCA bu arayüz
üzerinden çağırır; hiçbir yerde `if cli == "agy"` dallanması OLMAMALI —
yeni bir CLI eklemek yeni bir provider dosyası + registry'ye bir satır demek.
"""
from __future__ import annotations
import errno
import os
import stat
import subprocess
from abc import ABC, abstractmethod
from dataclasses import dataclass, field
from enum import Enum
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Tuple

import psutil

from ..childgroup import _run_grouped
from ..effort import nearest_effort



class _Switch(str, Enum):
    """Canlı model/effort geçişinin ve başıboş diyalog kapatmanın sonucu (TBD#399). `DRAFT`, `DIALOG`, `UNREADABLE`,
    `SEND_FAILED`, `UNCONFIRMED` sonrasında pane'e BAŞKA metin yazılmaz (`handover._SWITCH_SAFE`)."""
    DONE = "done"                  # claude sonucu yazdı (uyguladı ya da reddetti) ve ekran hazır; diyalog kapandı
    BUSY = "busy"                  # tur sürüyor: komut GÖNDERİLMEDİ (kuyruktaki komutun sonucu doğrulanamaz)
    DRAFT = "draft"                # giriş kutusunda yazılı metin: komut gönderilmedi
    DIALOG = "dialog"              # geçiş diyaloğu zaten açık: komut gönderilmedi
    UNREADABLE = "unreadable"      # ekran okunamadı ya da boş giriş kutusu görülmedi (başka diyalog): gönderilmedi
    SEND_FAILED = "send_failed"    # komut gönderilemedi (metin kutuda kalmış olabilir)
    UNCONFIRMED = "unconfirmed"    # gönderildi ama sonuç doğrulanamadı ya da diyalog açık kaldı


def cmd_arg(cmd: List[str], flag: str) -> Optional[str]:
    """cmdline listesinde `flag`'ten SONRAKİ değeri döndür (yoksa ya da son öğeyse None). Tüm sağlayıcılar paylaşır."""
    try:
        i = cmd.index(flag)
    except ValueError:
        return None
    return cmd[i + 1] if i + 1 < len(cmd) else None

def _path_part_ok(s: Any) -> bool:
    """Ek alacak (`{ad}.jsonl`, `{kimlik}.db`) dosya adının başı olarak yola eklenebilir mi (oturum adı, konuşma
    kimliği): boş olmayan metin, `/` ve NUL yok. Mutlak ya da `../` taşıyan değer dizinin dışını açmasın; bugünkü geçerli
    adların (harf, rakam, `.`, `-`, `_`) hiçbiri reddedilmez. Rust `pyfmt::is_path_part`."""
    return isinstance(s, str) and bool(s) and "/" not in s and "\0" not in s


def _live_pids_in(cli: str, cwd: str) -> Optional[FrozenSet[int]]:
    """Bu cwd'de çalışan `cli` oturumlarının süreçleri; tarama yapılamazsa None (bilinmiyor)."""
    from ..discovery import find_sessions
    try:
        return frozenset(s.pid for s in find_sessions(measure_cpu=False)
                         if s.cli == cli and os.path.normpath(s.cwd) == os.path.normpath(cwd))
    except Exception:
        return None


def _only_session(cli: str, cwd: str, before: Optional[FrozenSet[int]]) -> bool:
    """Tur boyunca cwd'deki tek `cli` oturumu aynı süreç miydi: değilse yeni yazılan konuşma kardeşinki olabilir."""
    return before is not None and len(before) == 1 and _live_pids_in(cli, cwd) == before


def _cwd_shared(cli: str, cwd: str, before: Optional[FrozenSet[int]]) -> bool:
    """Gönderim anında ya da şimdi cwd'de birden çok `cli` oturumu var mı (tarama yapılamadıysa bilinmiyor = False)."""
    return len(before or ()) > 1 or len(_live_pids_in(cli, cwd) or ()) > 1


def _sent_key(text: Any) -> str:
    """Gönderilen metin ile transkriptteki kullanıcı mesajının TAM karşılaştırma biçimi (yalnız boşluk farkı yok sayılır)."""
    return " ".join(text.split()) if isinstance(text, str) else ""


# Komut satırında kimlik yoksa konuşması "cwd'nin en yenisi" diye tahmin edilen CLI'lar.
_NEWEST_IN_CWD_CLIS = frozenset({"codex", "copilot"})


def conversation_ambiguous(s: Any, sessions: Sequence[Any]) -> bool:
    """`s`in kimliği bilinmiyor ve cwd'sinde aynı CLI'dan başka oturum var: cwd'nin en yeni konuşması kardeşinki olabilir."""
    if s.sid is not None or s.cli not in _NEWEST_IN_CWD_CLIS:
        return False
    cwd = os.path.normpath(s.cwd)
    return any(o.pid != s.pid and o.cli == s.cli and os.path.normpath(o.cwd) == cwd for o in sessions)


class OneshotError(RuntimeError):
    """`CliProvider.oneshot` çalıştırılamadı/başarısız (ikili yok, zaman aşımı, sıfır olmayan çıkış, boş yanıt)."""


def _open_private_target(path: str) -> int:
    """Sır/damga dosyasını kırpıp yazmak için açar (0600, bağlantı izlenmez). Normal dosya değilse (FIFO/aygıt) açılışta
    BLOKLAMADAN `OSError`: spawn asılmasın, sır bir boru okuyucusuna gitmesin."""
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    if not stat.S_ISREG(os.fstat(fd).st_mode):
        os.close(fd)
        raise OSError(errno.EINVAL, "normal dosya değil", path)
    return fd


@dataclass
class McpServerSpec:
    """Bir MCP server'ı bir CLI'a nasıl bağlayacağını tarif eden, provider-
    bağımsız istek — `mcp_launch_args`/`mcp_setup_command`'a verilir, HER
    provider kendi CLI'sının sözdizimine (claude: `--mcp-config` dosyası,
    codex: `-c mcp_servers...` dotted-TOML, agy: yok) kendisi çevirir.

    `command`/`args`: subprocess olarak nasıl başlatılacağı (ör. `py/cops`
    wrapper'ının mutlak yolu + `["mcp-queue"]`) — provider bunu KENDİ
    CLI'sının beklediği şekle (dosya İÇERİĞİ ya da satır-içi bayrak(lar))
    döker, kendisi hiçbir varsayım YAPMAZ (`command`'ın ne çalıştırdığı
    provider'ın umurunda değil)."""
    name: str
    command: str
    args: Sequence[str] = field(default_factory=tuple)
    # Modele açılacak araç adları (izin listesi). Yalnız açık izin listesi isteyen CLI (ucli `mcp add --allow-tool`,
    # `chat --with-mcp`) okur; claude/codex yok sayar (sunucunun TÜM araçları zaten görünür, argv/dosya içerikleri değişmez).
    allowed_tools: Sequence[str] = field(default_factory=tuple)


class CliProvider(ABC):
    name: str  # "claude" | "agy" | ...

    # Başlat penceresinden gelen `cli_opts` (hizmet, exec izinleri...) YALNIZ bunu True yapan provider'a iletilir;
    # diğerlerinin `build_inner_command` imzası ve argv'si DEĞİŞMEZ (spawn onlara `cli_opts` kwarg'ı hiç geçirmez).
    accepts_cli_opts = False

    # True ise spawn `mcp_launch_args(spec, cwd=<oturum kökü>)` çağırır (MCP kaydı çalışma alanına bağlı CLI: ucli
    # `ROOT/.ucli/mcp.json`). Diğerlerinin çağrısı birebir aynı kalır (`mcp_launch_args(spec)`).
    mcp_needs_cwd = False

    def validate_cli_opts(self, raw):
        """Ham `cli_opts` -> (temiz sözlük, hata). Varsayılan: hiçbir seçenek kabul edilmez."""
        return ({}, "") if not raw else ({}, f"{self.name}: başlatma seçeneği desteklenmiyor")

    # ── spawn tarafı ─────────────────────────────────────────────────────────

    @abstractmethod
    def resolve_resume_id(self, cwd: str, in_use: FrozenSet[str] = frozenset(),
                          session_name: str = "") -> Optional[str]:
        """cwd için devam edilecek konuşma/sid'i bul (yoksa None → fresh/new).

        `in_use`: ŞU AN başka canlı session'ları TANIMLAYAN dizeler — hem
        resume-id'leri hem ADLARI (ikisi bir arada: bir konuşmanın "sahibi"
        provider'a göre ya id'siyle ya adıyla belli oluyor — claude'un jsonl'ı
        `-n NAME`'i `customTitle` olarak yazıyor, bir `--new` session'ın sid'i ise
        komut satırında HİÇ görünmüyor). Bu kümedeki hiçbir şey ASLA
        döndürülmemeli. Aynı cwd'yi paylaşan iki session (farklı isim, aynı klasör
        ya da aynı proje kökü) yoksa bu küme boştur; varsa, ikisinin AYNI konuşmayı
        resume etmesi = tek bir jsonl'a iki process'in birden yazması = konuşma
        truncation riski (2026-09-07 canlı node_b vakası: `node_b-agent` ile
        `ancient-script-pipeline-fd` ikisi de `resume:e2692367` döndü).

        `session_name`: hedef session'ın adı — provider'ın transcript'inde bir isim/
        başlık varsa (claude'un jsonl'ındaki `customTitle`) AYNI isimli konuşma
        TERCİH edilir. Sadece tercih: isim eşleşmesi bulunamazsa (ör. session yeniden
        adlandırılmış) en yeni uygun konuşmaya düşülür — yeniden-adlandırma
        geçmişi koparmasın."""

    @abstractmethod
    def build_inner_command(
        self,
        cwd: str,
        model: str,
        permission_mode: str,
        effort: str,
        resume_id: Optional[str],
        prompt: Optional[str],
        session_name: str,
        extra_args: Sequence[str] = (),
    ) -> str:
        """SADECE `<binary> ...` çağrısı (ör. `agy --model ... --effort ...`) — `cd CWD &&`
        ÖNEKİNİ YAZMA, onu `spawn_session` ekler (env_overrides'ı doğru yere — cd'den
        SONRA, binary çağrısından HEMEN ÖNCE — enjekte edebilmek için, bkz. aşağı).

        `extra_args` (Phase 3, TOBEDECIDED#15): `mcp_launch_args()`'ın döndürdüğü HAM
        (quote'lanmamış) argv token'ları — HER provider kendi diğer parçalarıyla AYNI
        şekilde (`shlex.quote()` her token'a AYRI AYRI) promptTAN HEMEN ÖNCE ekler.
        Varsayılan boş tuple = bugünkü davranış birebir (mcp_server verilmeyen HER
        çağrıda `spawn_session` zaten boş liste geçirir)."""

    def has_conversation(self) -> bool:
        """True (varsayılan) = provider bir 'konuşma' sürdürüyor → handover Faz1
        (wrap-up mesajı + kill/resume) ve stuck-recovery bu session'ı hedefler.
        False → düz bir shell gibi konuşma kavramı olmayan provider'lar için: Faz1/
        stuck bu session'ı asla öldürmez/yeniden açmaz (isimle bile hedeflense),
        çünkü kill edecek "konuşma" yok, sadece kullanıcının canlı terminal'i var."""
        return True

    def wants_handover_wrapup(self) -> bool:
        """TBD#50: handover Faz1 (wrap-up mesajı + kill/resume) bu provider'a uygulansın mı? Varsayılan `has_conversation()`."""
        return self.has_conversation()

    def wants_stuck_recovery(self) -> bool:
        """TBD#50: stuck-recovery bu provider'ı yeniden açabilir mi? Varsayılan `has_conversation()`."""
        return self.has_conversation()

    def last_exchange(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, str]]:
        """Son user mesajı + son assistant yanıtını {'user':..., 'assistant':...} olarak
        döndür — panelin terminal-popup'ındaki 'Sohbet' sekmesi için (capture-pane/ANSI
        yerine STRUCTURED veri: xterm.js'in mobilde scroll/render sorunlarını [[terminal
        canlı yaşanan raporlar]] tamamen bypass eder). None = bu CLI için desteklenmiyor
        (panel "henüz yok" gösterir, hata değil) — varsayılan budur, sadece jsonl/DB gibi
        okunabilir bir transcript'i olan provider'lar (claude) override eder."""
        return None

    def reply_marker(self, cwd: str, sid: Optional[str]) -> Optional[object]:
        """`last_exchange`teki SON asistan mesajının kimliği (opak, yalnız `!=` ile karşılaştırılır). YALNIZ yeni asistan
        mesajı yazılınca ilerler (kullanıcı mesajı eklenince DEĞİL); aynı cevabın ikinci kez gelmesi böyle tanınır.
        Transkriptin tamamı ayrıştırılmaz. None = desteklenmiyor/henüz asistan mesajı yok."""
        return None

    def full_history(self, cwd: str, sid: Optional[str]) -> Optional[List[Dict[str, str]]]:
        """`last_exchange`'in TEK son çifti yerine TÜM gerçek user/assistant turlarını
        sırayla [{'role':'user'|'assistant','text':...}, ...] olarak döndür (2026-09-01,
        kullanıcı: Sohbet sekmesine "son mesaj"/"tüm session" iki seçenek). AYNI
        destekleniyor/desteklenmiyor sözleşmesi: None = bu CLI için yok, boş liste =
        destekleniyor ama henüz mesaj yok — sadece `last_exchange`'i override eden
        provider'ların override etmesi beklenir (varsayılan burada da None)."""
        return None

    def sid_for_stopped_session(self, cwd: str, session_name: str) -> Optional[str]:
        """DURMUŞ (canlı süreci olmayan) bir session'ın konuşma id'sini ADINDAN bul —
        `last_exchange`/`full_history`'ye verilecek `sid`. Canlı bir session'ın `sid`'i
        süreçten okunur; durmuşunki yok, ve `sid=None` "bu cwd'deki EN YENİ konuşma"
        demek: bir blueprint'in tarihli instance'ları AYNI cwd'yi paylaşır, o yüzden
        Geçmiş/Devre dışı/Emekli'nin "görüntüle"si başka bir konuşmayı (çoğu zaman
        yeni açılmış boş bir stub'ı) gösteriyordu (2026-10-14, kullanıcı: "history de
        goruntule de chat gorunmuyor").

        None (varsayılan) = ad bir konuşmaya bağlanamıyor (provider adı transcript'e
        yazmıyor, ya da eşleşen yok): çağıran eski davranışa (cwd'deki en yeni
        konuşma) düşer, yani bu metot YALNIZ kesin bilinen bir eşleşmeyi döndürmeli,
        tahmin yürütmemeli."""
        return None

    def last_message_role(self, cwd: str, sid: Optional[str]) -> Optional[str]:
        """Transkriptteki KRONOLOJİK olarak son mesajın rolü ('user'|'assistant') —
        stuck tespiti için: son mesaj cevapsız bir 'user'sa oturum muhtemelen takılı.
        None = bilinmiyor (transkript yok/desteklenmiyor) → çağıran stuck SAYMAMALI.
        Varsayılan: `full_history()`'nin son elemanı (onu override eden HER provider
        için ek iş olmadan çalışır). `last_exchange()` KULLANILMAZ — o en son
        assistant'ı bulup ONDAN ÖNCEKİ user'ı eşler, cevapsız bir son user mesajını
        (asıl stuck sinyali) sessizce atlar."""
        turns = self.full_history(cwd, sid)
        if not turns:
            return None
        return turns[-1].get("role")

    def handover_model_downgrade(self, current_model: str) -> Optional[str]:
        """Handover'ın wrap-up mesajı gibi 'mekanik' bir iş için `current_model`
        yerine GEÇİCİ kullanılacak daha ucuz bir model adı — `current_model`
        zaten yeterince ucuzsa, tanınmıyorsa, ya da bu CLI için kavram
        tanımsızsa None (çağıran hiçbir model-değiştirme komutu göndermez).
        None = varsayılan (last_exchange/full_history/compact_command ile
        AYNI "yok=None" sözleşmesi) — sadece destekleyen provider override
        eder (2026-09-04, sadece claude)."""
        return None

    def apply_live_model_switch(self, tmux_name: str, target_model: str) -> Optional[_Switch]:
        """`tmux_name` CANLI session'ına model'i `target_model`'e değiştiren
        komutu (varsa) güvenli şekilde uygular — bir onay diyaloğu açılırsa
        onu da halleder. Varsayılan no-op (bu CLI canlı model değişimini
        desteklemiyor/tanımsız, `handover_model_downgrade()` zaten None
        döndüğü için pratikte hiç çağrılmaz)."""
        return

    def handover_effort_downgrade(self, current_effort: str, target_effort: str) -> Optional[str]:
        """`handover_model_downgrade()`'in effort karşılığı: `current_effort`
        `target_effort`'un ÜSTÜNDEYSE `target_effort`, değilse/tanımsızsa None
        (çağıran hiçbir effort komutu göndermez). Varsayılan None — sadece
        canlı effort değiştirmeyi destekleyen provider override eder."""
        return None

    def apply_live_effort_switch(self, tmux_name: str, target_effort: str) -> Optional[_Switch]:
        """`tmux_name` CANLI session'ının effort'unu `target_effort`'a değiştirir.
        Varsayılan no-op (`handover_effort_downgrade()` None döndüğü için
        pratikte hiç çağrılmaz)."""
        return

    def prompt_cache_ttl_seconds(self) -> Optional[int]:
        """Bu CLI'nın sunucu tarafı istem önbelleğinin ömrü (saniye). Önbellek
        MODELE özgüdür: canlı bir model değişimi bütün bağlamı yeniden yazdırır
        (yazma fiyatı okumanın 8-80 katı), ömür dolunca da model değişmese bile
        soğur. Handover politikası (`handover.apply_handover_downgrades`, TBD#87)
        "ucuz modele düşme"nin ancak önbellek ZATEN soğukken kazandırdığını bu
        bilgiyle ayırır. None (varsayılan) = bilinmiyor/ilgisiz: çağıran
        önbellek-bilinçli politikayı UYGULAMAZ, eski davranışta kalır
        (`handover_model_downgrade`/`handover_effort_downgrade`'in 'yok=None'
        sözleşmesi; yalnız ölçülmüş provider override eder, şimdilik claude)."""
        return None

    def last_request_epoch(self, cwd: str, sid: Optional[str], pid: Optional[int] = None) -> Optional[float]:
        """Transkriptteki son GERÇEK model isteğinin zamanı (epoch saniye);
        `prompt_cache_ttl_seconds()` ile birlikte önbelleğin sıcak olup olmadığını
        belirler. `pid`: canlı sürecin pid'i (taze oturumların sid'i cmdline'da
        yok; provider sid'i süreçten çözebilir). None = bilinmiyor (transkript yok
        ya da bu oturumla eşleşmiyor): çağıran 'sıcak' SAYMAZ, eski davranışa düşer."""
        return None

    def effort_switch_keeps_cache(self, model: str) -> bool:
        """`model` oturumunda canlı bir effort değişimi sunucu tarafı önbelleği
        KORUR mu? Ölçüm (TBD#87): claude-sonnet-5-5'te evet (sıcakken 0/30
        yeniden yazma), claude-sonnet-5'te hayır (6/6). Varsayılan True: kapıya
        takılmaz, yani eski davranış."""
        return True

    def dismiss_stray_dialog(self, tmux_name: str) -> Optional[_Switch]:
        """2026-09-14 canlı bulgu: `apply_live_model_switch()`'in kendi
        docstring'i "dialog bu fonksiyon döndükten SONRA açılabilir, bu
        ZARARSIZ bir kalıntı" diyordu — canlı ekran görüntüsü bunun pratikte
        ZARARSIZ OLMADIĞINI gösterdi (node_b'deki `hittite20260909`, Faz 1
        wrap-up mesajı gönderildikten SONRA "Switch model?" (claude-opus-5'e)
        dialog'unda TAKILI kaldı — mesaj OKUNMUYOR, session yanıt vermiyor).
        Bu, `handover_faz1()`'in wrap-up mesajını gönderdikten HEMEN SONRA
        çağrılan, KISA/sınırlı bir "beklenmeyen bir dialog açıldı mı, açıldıysa
        REDDET" güvenlik ağı — `handover_model_downgrade()`'in GEÇ AÇILAN bir
        yankısı olabilir (turn 20s'lik bütçeden uzun sürdüyse) YA DA claude'un
        kendi (claudeops'tan bağımsız) "bu iş karmaşık görünüyor, daha güçlü
        bir modele geçmek ister misin" önerisi olabilir — ikisi de aynı
        şekilde ele alınır: ONAYLAMA (belirsiz bir model değişikliğini kabul
        etmek yerine reddetmek daha güvenli, ayrıca onay konuşma geçmişini
        yeniden okutuyor). Varsayılan no-op — sadece bilinen bir dialog şekli
        olan provider override eder (şimdilik sadece claude)."""
        return None

    def input_settle_delay(self) -> float:
        """`tmux_send_keys()`'in literal-metin gönderiminden SONRA, Enter
        göndermeden ÖNCE beklemesi gereken saniye. Varsayılan 0.0 (gerek yok) —
        `last_exchange`/`compact_command` ile AYNI "yok=no-op, sadece kanıtlanmış
        ihtiyacı olan provider override eder" sözleşmesi. claude zaten anlık
        Enter'ı doğru işliyor (1200+ karakterli çok-satırlı/Türkçe-karakterli
        handover wrap-up mesajıyla bile canlı doğrulanmıştı, bkz. handover.py'nin
        modül docstring'i) — yeni bir gecikme ona hiçbir fayda sağlamaz, sadece
        kanıtlanan ihtiyacı olana uygulanıyor (2026-09-05, codex — bkz.
        `CodexProvider.input_settle_delay`)."""
        return 0.0

    def prepare_input(self, text: str) -> str:
        """Pane'e gönderilmeden önce metni hazırla. Varsayılan: aynen (no-op).
        Yalnız satırı tur sayan CLI (ucli) override eder."""
        return text

    def compact_command(self) -> Optional[str]:
        """Bu CLI'nın konuşma-özetleme slash-command'ı (ör. `/compact`), varsa.
        None (varsayılan) = bu CLI için böyle bir kavram yok — panelin "compact"
        aksiyonu bu session'ı desteklenmiyor sayıp reddeder. `last_exchange`/
        `full_history` ile AYNI sözleşme (None = yok, sadece destekleyen provider
        override eder) — `_compact()`'in ESKİDEN yaptığı `if cli != "claude"`
        string-karşılaştırması (2026-09-04, provider-audit) bunun yerine geçti,
        çünkü o hardcode CliProvider'ın "yeni CLI = yeni provider dosyası,
        manager kodunda dallanma YOK" kuralını ihlal ediyordu. Sadece GATE'i
        polimorfik yapar — headless çağrının kendisi (`argv`/binary şekli) hâlâ
        claude'a özgü kalıyor (`_compact()`), başka bir provider gerçekten
        compact kazanırsa O ZAMAN genellenir; bugün var olmayan bir ikinci
        veri noktasına göre spekülatif olarak genellemek yok."""
        return None

    def usage_fresh_argv(self) -> Optional[List[str]]:
        """Açık oturum GEREKTİRMEYEN kullanım okuması: kısa ömürlü süreç argv'si (model turu yakmayan, yerel slash-command
        çalıştırıp çıkan komut). None (varsayılan) = böyle bir yol doğrulanmadı; `_usage_all` oturum yoluna düşer.
        Yalnız canlı doğrulanan provider override eder (claude: `claude -p /usage`; 13 Kas)."""
        return None

    def usage_fresh_tui_argv(self) -> Optional[List[str]]:
        """Oturumsuz okuma, TUI yolu (copilot: `-p /usage` modele gider ve kredi yakar, yok): argv ayrı bir tmux soketinde GEÇİCİ açılır,
        `usage_command()` yazılır, ekran `parse_fresh_usage` ile okunur, kapatılır (`web._usage_fresh_tui`). None = yok."""
        return None

    def usage_auth_missing(self, output: str) -> bool:
        """Başarısız `usage_fresh_argv()` çıktısı "bu makinede giriş yapılmamış" mı diyor. Yalnız canlı görülen metinle override."""
        return False

    def parse_fresh_usage(self, text: str) -> Optional[List[Dict[str, str]]]:
        """`usage_fresh_argv()` çıktısını girdilere çevirir; varsayılan TUI ayrıştırıcısı."""
        return self.parse_usage_text(text)

    def usage_command(self) -> Optional[str]:
        """Bu CLI'nın hesap kullanım/kota bilgisini gösteren slash-command'ı
        (ör. claude/copilot'un ikisinin de AYNI ada sahip `/usage`'ı), varsa.
        None (varsayılan) = bu CLI için böyle bir kavram YOK. 2026-09-13'te
        codex için gerçekten bulunamadı (`--help` + `codex login status` —
        sadece auth durumu, kota yok). agy için de o gün "yok" sanılmıştı
        (`agy usage`/`status`/`account`/`quota` CLI-argümanı olarak denenip
        "unexpected argument" alınmıştı) ama bu YANLIŞ yere bakıyordu — agy'nin
        `/usage`'ı claude'unki gibi bir İÇERİDEKİ slash-command, CLI-argümanı
        DEĞİL; 2026-09-16'da düzeltildi (bkz. `AgyProvider.usage_command`).
        `compact_command()` ile AYNI sözleşme (None=yok, sadece canlı
        doğrulayan provider override eder) — orkestrasyon (send+wait+
        capture) `commands/web.py`'de TEK yerde, `_compact()`'in deseniyle
        aynı, provider'lar sadece KOMUTU ve PARSE'ı sağlar."""
        return None

    def parse_usage_text(self, text: str) -> Optional[List[Dict[str, str]]]:
        """`usage_command()`'ın ANSI'siz (bkz. `strip_ansi`) pane çıktısını
        `[{"label": ..., "percent": "NN", "detail": ...}, ...]` listesine
        çevirir — hiçbir satır tanınmazsa `None` (`usage_command()` None
        DEĞİLKEN bu da None dönerse çağıran taraf "parse başarısız" sayar,
        "desteklenmiyor" ile karıştırmaz, bkz. `web.py`'nin `_usage()`'ı).
        Varsayılan None — `usage_command()`'ı override eden HER provider bunu
        da override ETMELİDİR (aksi halde komut gönderilir ama sonuç hiç
        okunamaz)."""
        return None

    def context_command(self) -> Optional[str]:
        """Bu CLI'nın TEK bir session'ın kendi context-window doluluğunu
        gösteren slash-command'ı (ör. claude'un `/context`'i), varsa. None
        (varsayılan) = bu CLI için böyle bir kavram YOK/canlı doğrulanmadı.
        `usage_command()` ile KARIŞTIRILMAMALI: `/usage` HESAP-seviyesinde
        kota/rate-limit gösterir (provider başına HERHANGİ bir çalışan
        session'dan sorulabilir, `_usage_all()`), `/context` ise SADECE
        SORULDUĞU o tek session'ın kendi konuşmasının token doluluğu —
        2026-09-22, kullanıcı: "terminal window info'ya context window
        ekleyelim" (Terminal penceresi zaten AÇIK olan o session'a özel).
        Aynı sözleşme: None = yok, sadece canlı doğrulayan provider override
        eder."""
        return None

    def parse_context_text(self, text: str) -> Optional[List[Dict[str, str]]]:
        """`context_command()`'ın ANSI'siz pane çıktısını `parse_usage_text()`
        ile AYNI `[{"label", "percent", "detail"}, ...]` şekline çevirir —
        ilk eleman TOPLAM doluluk (ör. `{"label": "Context", "percent": "4",
        "detail": "42.9k/1m tokens"}`), gerisi kategori kırılımı (System
        prompt/System tools/MCP tools/Memory files/Skills/Messages/Free
        space/Autocompact buffer gibi — claude'un gerçek `/context` çıktısı,
        2026-09-22 canlı doğrulandı, throwaway scratch session). Hiçbir satır
        tanınmazsa None. Varsayılan None — `context_command()`'ı override eden
        HER provider bunu da override ETMELİDİR."""
        return None

    def context_needs_dismiss(self) -> bool:
        """`context_command()`'ın açtığı görünüm bir MODAL/overlay mi (Escape
        gerekir) yoksa normal scrollback'e mi yazıyor (gerekmez) —
        `usage_needs_dismiss()` ile AYNI sözleşme, AYRI metod: claude'un
        `/context`'i `/usage`'ın aksine modal AÇMIYOR, doğrudan `❯` prompt'a
        dönüyor (2026-09-22 canlı doğrulandı) — ama bu genel bir kural
        değil, başka bir provider'ın kendi `/context`-muadili modal olabilir,
        o yüzden `/usage`'ınkiyle aynı metodu PAYLAŞMAK yerine ayrı tutuldu.
        Varsayılan False."""
        return False

    def usage_needs_dismiss(self) -> bool:
        """`usage_command()`'ın açtığı görünüm bir MODAL/overlay mi (kapatmak
        için `Escape` GEREKİR, claude'un `/usage`'ı böyle — canlı doğrulandı,
        Escape olmadan session "Ayarlar" ekranında TAKILI kalır) yoksa
        kalıcı/yan-panel mi (copilot'un `/usage`'ı böyle — Escape'in GÖZLE
        GÖRÜLÜR hiçbir etkisi yok, canlı doğrulandı, dismiss GEREKMİYOR).
        Varsayılan False (dismiss YOK) — gereksiz bir Escape'in olası yan
        etkisi (kullanıcının o an yarım yazdığı bir prompt'u silmesi, bkz.
        `_compact()`'in tmux_send_keys'in KENDİSİ için zaten kabul ettiği
        AYNI risk sınıfı) sadece GERÇEKTEN gerekliyse göze alınsın."""
        return False

    def extra_file_roots(self, cwd: str) -> List[Tuple[str, str]]:
        """Panelin dosya-gezgini için bu CLI'ya özgü EK kök dizin(ler) —
        [(key, absolute-path), ...]. Varsayılan (boş liste) = sadece proje
        klasörünün kendisi taranabilir (o zaten `files.py`'de ayrıca ekleniyor,
        burada YOK). Sadece kendi transkriptini per-cwd bir klasörde tutan
        provider'lar override eder (2026-09-05, sadece claude — `~/.claude/
        projects/<encoded-cwd>/`; agy/codex'in claude'unki gibi TEK
        başına-per-cwd bir meta-dizini yok — agy conversation-id'leri global bir
        cache'te, codex rollout'ları tarih-bazlı global bir arşivde, ikisi de
        BU cwd'ye özel bir KLASÖR değil). `last_exchange`/`full_history` ile
        AYNI "yok=boş/None" mimari deseni. Döndürülen yollar var olmayabilir
        (caller `os.path.isdir` ile filtreler) — burada dosya sistemine
        dokunmadan sadece ADAY yol(lar)ı hesapla."""
        return []

    def env_overrides(self, session_name: str) -> Dict[str, str]:
        """Bu CLI çağrısına ÖZEL env değişkenleri (varsayılan: yok).

        `spawn_session` bunları Popen'ın env dict'ine DEĞİL, komut satırının
        kendisine `env KEY=VAL ... <binary>` şeklinde gömer — çünkü tmux, ZATEN
        çalışan bir server'da yeni bir session açarken sadece kendi
        `update-environment` varsayılan listesindeki (DISPLAY, SSH_AUTH_SOCK, ...)
        değişkenleri yeni pane'e aktarır, Popen'a verilen env'in geri kalanını
        SESSİZCE YOK SAYAR — canlı doğrulandı (2026-08-27, agy COPS_NAME örneği).
        Komut satırına `env` ile gömmek tmux'un bu davranışını tamamen atlar.

        claude ismini zaten cmdline'a yazıyor (-n/--remote-control), env'e ihtiyacı
        yok. --remote-control muadili olmayan CLI'lar (agy) burada COPS_NAME döndürür.
        """
        return {}

    def mcp_launch_args(self, spec: McpServerSpec) -> List[str]:
        """Bu CLI'ya `spec`'teki MCP server'ı PER-INVOCATION bağlayacak ham
        (quote'lanmamış) argv token'ları — `build_inner_command`'ın `extra_args`'ına
        gider. Boş liste (VARSAYILAN) = bu CLI'da çağrı-başına bir MCP-bağlama yolu
        YOK (agy — sadece `mcp_setup_command()`'daki global/kalıcı ipucu var).
        `busy_status_pattern`/`mode_status_patterns` ile AYNI "yok=boş, sadece
        gerçekten destekleyen override eder" sözleşmesi (2026-09-10, Phase 3 —
        claude `--mcp-config <dosya>`, codex `-c mcp_servers...` dotted-TOML,
        gerçek binary'lere karşı doğrulandı, bkz. onaylanmış plan)."""
        return []

    def mcp_setup_command(self, spec: McpServerSpec) -> Optional[str]:
        """Bu CLI'nın MCP server'ı KALICI/global olarak kaydetmesi için
        (varsa) çalıştırılması gereken TEK SEFERLİK komut — panelin
        GÖSTEREBİLECEĞİ bir ipucu, OTOMATİK ÇALIŞTIRILMAZ (agy'nin global
        config'ine dokunmak kullanıcı onayı ister, bkz. onaylanmış plan'ın
        build-order'ı). None (VARSAYILAN) = ne çağrı-başına ne kalıcı bir
        MCP-bağlama kavramı var (claude/codex — ikisi de `mcp_launch_args()`
        ile ÇAĞRI-BAŞINA hallediyor, kalıcı kayda ihtiyaçları yok)."""
        return None

    # ── tek seferlik (headless) çağrı ────────────────────────────────────────

    def oneshot_argv(self, prompt: str, model: Optional[str]) -> Optional[List[str]]:
        """Tek bir prompt'u araçsız, etkileşimsiz çalıştırıp metin yanıtını stdout'a yazan ham argv (quote'lanmamış)
        ya da None = bu CLI'da böyle bir yol YOK (VARSAYILAN). Oturum açmaz, tmux kullanmaz; değnekçinin proje kartı
        özeti gibi ucuz mekanik işler içindir. `mcp_launch_args`/`busy_status_pattern` ile AYNI "yok=None, sadece
        destekleyen override eder" sözleşmesi."""
        return None

    def oneshot(self, prompt: str, model: Optional[str], cwd: str, timeout: float = 120.0) -> Optional[str]:
        """`oneshot_argv` ile tek seferlik çağrı -> yanıt metni. None = bu CLI desteklemiyor; başarısızlık
        `OneshotError`. stdin /dev/null (CLI girdi beklemesin), cwd çağıranın seçtiği NÖTR klasör (projenin kendi
        klasörü değil: CLAUDE.md/transkript karışmasın). ucli gibi argv ile ifade edilemeyen CLI'lar bunu override eder."""
        argv = self.oneshot_argv(prompt, model)
        if argv is None:
            return None
        if prompt.startswith("-") and prompt != "-":      # konumsal prompt CLI'da bayrak sayılır
            raise OneshotError(f"{self.name}: prompt '-' ile başlayamaz")
        try:
            os.makedirs(cwd, exist_ok=True)
            res = _run_grouped(argv, cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=timeout)
        except subprocess.TimeoutExpired as e:
            raise OneshotError(f"{self.name}: {timeout:.0f}s içinde yanıt vermedi") from e
        except OSError as e:
            raise OneshotError(f"{self.name}: çalıştırılamadı: {e}") from e
        except UnicodeDecodeError:
            raise OneshotError(f"{self.name}: çıktı UTF-8 değil") from None
        except ValueError:          # argv/cwd içinde NUL ya da kodlanamayan karakter
            raise OneshotError(f"{self.name}: çalıştırılamadı: geçersiz argüman") from None
        text = (res.stdout or "").strip()
        if res.returncode != 0:
            raise OneshotError(f"{self.name}: exit={res.returncode}: {(res.stderr or text)[:300].strip()}")
        if not text:
            raise OneshotError(f"{self.name}: boş yanıt")
        return text

    # ── discovery tarafı ─────────────────────────────────────────────────────

    @abstractmethod
    def matches_proc(self, cmd: List[str]) -> bool:
        """Ucuz ilk kapı: argv[0]'ın basename'i bu CLI'nın binary'si mi?"""

    @abstractmethod
    def extract_name(self, proc: "psutil.Process", cmd: List[str]) -> Optional[str]:
        """Bu proc'un session adı. None dönerse "bizim değil/isimlendirilemiyor"
        demektir — çağıran proc'u tamamen atlar (claude'da --remote-control yoksa)."""

    @abstractmethod
    def extract_info(self, cmd: List[str], cwd: str = "", session_name: str = "") -> Dict[str, Optional[str]]:
        """{"sid":..., "model":..., "permission_mode":..., "effort":...} döndür.

        `cwd`/`session_name` çoğu provider için gereksiz (sid zaten argv'den
        çıkıyor) — sadece argv'nin KENDİSİ sid taşımayan provider'lar (agy'nin
        cwd-keyed paylaşımlı resume cache'i, bkz. agy_provider.py) için var,
        onlar discovery.py'nin zaten elinde olan bu iki değeri kullanıp
        kendi başlarına ek bir öğrenme/kalıcılaştırma yapabilsin diye."""

    # ── panel seçenekleri ────────────────────────────────────────────────────

    @abstractmethod
    def model_choices(self) -> List[str]:
        ...

    def refresh_stored_model(self, stored: str) -> str:
        """Restart/respawn'da elde zaten KAYITLI bir model id'si (`stored`,
        boş değil) varken onun bayat kalmasını önleyen provider'a-özel kural.
        Varsayılan: dokunma, `stored` aynen döner — `last_exchange`/
        `compact_command` ile AYNI "yok = no-op, sadece destekleyen override
        eder" sözleşmesi. Bkz. `ClaudeProvider.refresh_stored_model`."""
        return stored

    @abstractmethod
    def permission_modes(self) -> List[str]:
        ...

    @abstractmethod
    def effort_levels(self) -> List[str]:
        ...

    def model_effort_levels(self, model: Optional[str]) -> Optional[List[str]]:
        """`model` için GERÇEKTEN desteklenen effort seviyeleri (düşükten yükseğe)
        ya da None = "bu model için KESİN bilgi yok". Varsayılan None: o zaman
        `resolve_effort()` istenen değeri AYNEN geçirir (bugünkü davranış birebir).
        Yalnız KANITLANMIŞ bilgisi olan provider override eder (agy: kimliğe gömülü
        kademe; codex: kendi `models_cache.json`'ı). `if cli == ...` dallanması YOK;
        claude (CLI uyumsuz seviyeyi kendisi sessizce düşürüyor), copilot ve ucli'de
        model bazlı kaynak yok, onlar bu varsayılanda kalır."""
        return None

    def effort_levels_for(self, model: Optional[str]) -> List[str]:
        """Seçici/panel için: model bazlı bilgi varsa o liste, yoksa provider'ın
        genel `effort_levels()`'i."""
        known = self.model_effort_levels(model)
        return list(known) if known else self.effort_levels()

    def default_permission_mode(self) -> str:
        """PANELİN yeni oturum/devralma formunda ön-seçili izin modu (sunucu içi yollar `permission_modes()[0]`'ı kullanmaya devam eder,
        bu yalnız panel varsayılanıdır). "auto" = eski davranış (seçici listede yoksa ilk seçenek görünür)."""
        return "auto"

    def preferred_default_model(self) -> Optional[str]:
        """Ayarlarda `default_model` kaydı YOKKEN yeni oturum için tercih edilen model (`model_choices()`te yoksa
        yok sayılır). None = listenin ilki (eski davranış). Bkz. `settings.default_model_for`."""
        return None

    def default_effort(self) -> str:
        """Ayarlarda `default_effort` kaydı YOKKEN yeni oturumun effort'u. Taban: listenin SON (en yüksek)
        seviyesi = eskiden her yerde sabit geçen davranış. Bkz. `settings.default_effort_for`."""
        levels = self.effort_levels()
        return levels[-1] if levels else ""

    def resolve_effort(self, model: Optional[str], requested: Optional[str]) -> Optional[str]:
        """spawn'da GERÇEKTEN gönderilecek effort (2026-10-14, kullanıcı: "modele göre
        ayarla; yoksa uygununu set et"). Model bazlı bilgi YOKSA `requested` aynen
        geçer. Varsa: `requested` modelin listesindeyse aynen, değilse ondan aşağıdaki
        en yakın desteklenen seviye (`effort.nearest_effort`). Böylece panelin
        varsayılanı `max` bir kademeli kimlikle (`gemini-3.1-pro-high`) çatışıp
        CLI'ın modeli sessizce değiştirmesine yol açamaz."""
        known = self.model_effort_levels(model)
        if not known:
            return requested
        return nearest_effort(requested, known)

    def mode_status_patterns(self) -> Dict[str, str]:
        """{mod: regex} — bu CLI'ın durum çubuğunda AKTİF izin modunu ele veren
        metinler. Boş dict (VARSAYILAN) = bu CLI'da canlı mod OKUMA yok; panel
        mod göstermez/seçtirmez. `last_exchange`/`compact_command` ile aynı
        "yok = boş/None" sözleşmesi — `if cli == ...` dallanması YOK."""
        return {}

    def busy_status_pattern(self) -> Optional[str]:
        """Durum çubuğunda session bir turu İŞLERKEN (thinking/tool-çalışırken)
        görünen, idle'da KAYBOLAN metin — panelin "gerçekten iş yapıyor mu"
        göstergesi (`web.py`'nin `_is_busy_cached`'i). None (VARSAYILAN) = bu
        CLI'da böyle bir sinyal yok/doğrulanmadı → panel busy alanını None
        (bilinmiyor) bırakır, False'la KARIŞTIRMAZ. Mod metinleri gibi ANSI'yi
        KORUYAN `-e` capture'a karşı eşleştirilir — çağıran taraf `strip_ansi`
        uygulamalı (bkz. `tmux_backend.strip_ansi`)."""
        return None

    def background_work(self, pane_text: str, cwd: str, sid: Optional[str]) -> Optional[int]:
        """Oturumun ARKA PLAN işi (kabuk işi, Monitor, alt ajan) sayısı; None (VARSAYILAN) = bu CLI'da ölçülemiyor/doğrulanmadı
        (bilinmiyor, 0 ile KARIŞTIRMA). Değnekçi boşta kararlarında (dürtme, STEWARD-DONE, devir, kapatma) YALNIZ bunu sorar;
        >0 ise oturum meşgul sayılır. `pane_text`: strip_ansi'li capture."""
        return None

    def live_busy(self, cwd: str, sid: Optional[str]) -> Optional[bool]:
        """CLI'nin KENDİ yapılandırılmış canlı-durum mekanizması varsa (pane
        metnine regex uygulamak YERİNE — ör. ucli'nin `--status-file`'ı) True/
        False döner; `_is_busy_cached` bunu `busy_status_pattern()`'ın
        pane-capture yolundan ÖNCE dener ve tmux-backed olmayan session'larda
        (ör. `io_providers`) bile çalışabilir. None (VARSAYILAN) = böyle bir
        mekanizma yok/okunamadı → panel her zamanki pane-capture yoluna düşer.
        `busy_status_pattern()`'dan AYRI tutuldu çünkü biri regex (pane
        metni), diğeri yapılandırılmış veri (dosya/IPC) — ikisini TEK bir
        sözleşmeye sıkıştırmak ileride üçüncü bir CLI'ın hangi yolu
        kullanacağını belirsizleştirirdi."""
        return None

    def live_tools(self, cwd: str, sid: Optional[str]) -> Optional[List[str]]:
        """Oturumda modele sunulan araç adları, CLI'nin KENDİ yapılandırılmış durum dosyasından (modele sormadan). None
        (VARSAYILAN) = bilinmiyor; boş listeyle KARIŞTIRMA."""
        return None

    def live_context(self, cwd: str, sid: Optional[str]) -> Optional[int]:
        """Oturumun GÜNCEL bağlam boyutu: son model isteğine giden toplam girdi token'ı (cache okuma/yazma DAHİL,
        ayrıca eklenmez). `web.py`nin `_context_info_cached`ı bunu `ctx NNNK` rozetine koyar. None (VARSAYILAN) =
        bilinmiyor/okunamadı (dosya yok, olay yok, sağlayıcı bu alanı yazmıyor): rozet gösterilmez, "0" ile KARIŞTIRMAZ.
        Claude'un kendi okuyucusu `web_steward.context_tokens_for`dur; bu kanca tmux-pane CLI'lar içindir."""
        return None

    def live_usage(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, int]]:
        """CLI'nin KENDİ yapılandırılmış sayacı varsa (ör. ucli'nin `--status-file`ındaki `usage`)
        süreç boyunca biriken token/istek toplamları; `web.py`nin `_live_usage`ı bunu satırın
        `usage` alanına koyar. Anahtarlar: requests, reported, prompt_tokens, cached_tokens,
        completion_tokens, reasoning_tokens, request_bytes, unmetered, unmetered_bytes (hepsi
        tam sayı, eksik olan 0). None (VARSAYILAN) = böyle bir sayaç yok/okunamadı → panel rozet
        göstermez, "0 token" ile KARIŞTIRMAZ. `live_busy`le AYNI "yapılandırılmış veri, pane
        metni değil" sözleşmesi."""
        return None

    def live_failed_turns(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, Any]]:
        """Hatayla ölen tur kayıtları (ucli `.ucli/chat/failed/`): `{count, last_unix, last_error}`. None (VARSAYILAN) =
        bu CLI'da böyle kayıt yok ya da HİÇ başarısız tur yok → panel rozet göstermez (0 rozeti çizilmez)."""
        return None

    def live_phase(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, Any]]:
        """CLI'nin KENDİ yapılandırılmış "şu an bir model çağrısının hangi AŞAMASINDAYIM" bilgisi varsa (ör. ucli'nin
        `--status-file`ındaki `phase`: yanıt bekliyor / düşünüyor / yazıyor / yeniden deneme / kota beklemesi) onu döner;
        `web.py`nin `_live_phase`i süre ve uyarı kademesini ekleyip satırın `phase` alanına koyar. Anahtarlar: `name`
        (str) + isteğe bağlı since_unix, attempt, max_attempts, wait_secs, streamed_bytes (tam sayı) ve detail (str).
        None (VARSAYILAN) = böyle bir bilgi yok, çağrı sürmüyor ya da okunamadı → panel rozet göstermez. `live_usage`le
        AYNI "yapılandırılmış veri, pane metni değil" sözleşmesi."""
        return None

    def cyclable_modes(self) -> List[str]:
        """Shift+Tab (BTab) döngüsüyle CANLIYKEN ulaşılabilen modlar, döngüde
        göründükleri sırayla; İLK eleman "durum çubuğunda hiçbir işaret yoksa
        geçerli olan" moddur. Boş liste (VARSAYILAN) = bu CLI'da canlı mod
        DEĞİŞTİRME yok → `_term_set_mode` kör kör BTab basmaz, panel de mod
        seçicisini hiç göstermez. `permission_modes()`'tan AYRI ve daha dar:
        o, session BAŞLATIRKEN verilebilecek tüm modlar."""
        return []

    def remember_live_sid(self, session_name: str, sid: str) -> None:
        """`discover_live_sid` ile bulunup yanıtı okunan konuşmayı ada kaydeder. Varsayılan: kayıt yok."""

    def live_sid_by_message(self, cwd: str, snapshot: object, sent: str) -> Tuple[Optional[str], bool]:
        """`discover_live_sid` bulamadığında: `snapshot`tan sonra kullanıcı mesajı TAM `sent` olan TEK konuşma ve o mesaja
        yanıt yazılmış mı. Aday yoksa ya da birden çoksa (None, False). Varsayılan: desteklenmiyor."""
        return None, False

    def live_sid_shared(self, cwd: str, snapshot: object) -> bool:
        """Kimliğin bulunamamasının nedeni aynı cwd'yi paylaşan başka oturum mu (yalnız hata iletisi için)."""
        return False

    def snapshot_for_live_sid(self, cwd: str) -> object:
        """`resolve_resume_id()`/`last_exchange(cwd, sid=None)` bir konuşmayı
        SADECE provider'ın kendi cache/index'i (varsa) onu zaten biliyorsa
        bulabilir. agy'de bu `~/.gemini/antigravity-cli/cache/
        last_conversations.json` — ve CANLI DOĞRULANDI (2026-09-09): bu dosya
        session HENÜZ ÇIKMADAN/ÖLDÜRÜLMEDEN asla güncellenmiyor. Yani ilk kez
        (hiç `--conversation`'la resume edilmemiş) çalışan bir agy session'ının
        konuşması, session öldürülene kadar bu yoldan HİÇBİR ZAMAN okunamıyor —
        `/v1/chat/completions`'ta (TOBEDECIDED#21) bu tam olarak fresh bir agy
        session'a gönderilen mesajın sessizce 504 timeout'a düşmesine yol açan
        şey.

        Bu metod, çağırana (o katman gibi) mesajı GÖNDERMEDEN ÖNCE ucuz bir
        "durum" yakalama imkanı verir — dönen değer OPAQUE, sadece aşağıdaki
        `discover_live_sid()`'e geri verilmek için. None (VARSAYILAN) = bu
        provider'da cache-BAĞIMSIZ bir canlı-keşif yolu yok/gerekmiyor
        (claude kendi sid'ini süreç kaydından okur). None dışı bir değer
        aynı zamanda "kimlik bulunana kadar cwd'nin en yenisini okuma" demektir
        (`turns.wait_for_reply`): o konuşma kardeş oturumunki olabilir."""
        return None

    def discover_live_sid(self, cwd: str, snapshot: object) -> Optional[str]:
        """`snapshot`'ın (yukarıdaki `snapshot_for_live_sid()`'in döndürdüğü)
        YAKALANDIĞI andan SONRA ortaya çıkan bir konuşma id'si var mı? Varsa
        onu döndür — çağıran bunu doğrudan `last_exchange`/`full_history`'ye
        `sid` olarak geçirebilir, `resolve_resume_id()`'e/cache'e HİÇ
        dokunmadan (2026-09-09 canlı doğrulandı: agy'nin gerçek `.db` dosyası
        gönderimden ~2s sonra oluşuyor ve `steps` tablosu turn ilerlerken
        GERÇEK ZAMANLI yazılıyor — assistant satırı ekrandaki yanıt
        tamamlanmadan ÖNCE bile okunabiliyordu).

        None = ya henüz yok (çağıran tekrar poll'lamalı, timeout'a kadar) ya
        da provider `snapshot_for_live_sid()`'de zaten None döndürdüğü için
        hiç desteklenmiyor — ikisi çağıran için AYNI davranışı gerektirir
        (bekle/timeout), o yüzden tek bir None sözleşmesi yeterli."""
        return None
