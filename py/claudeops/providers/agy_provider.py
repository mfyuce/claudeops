"""agy (Google Antigravity CLI) provider.

Farklar (claude'a göre):
- `--remote-control NAME` muadili YOK → isimlendirme `COPS_NAME` env değişkeniyle
  (spawn'da set edilir, discovery'de `psutil.Process.environ()` ile okunur).
- Resume kaynağı `~/.gemini/antigravity-cli/cache/last_conversations.json`
  (cwd → conversation-id sözlüğü), claude'un jsonl-tabanlı `find_latest_jsonl`'ının
  muadili.
- Model listesi CANLI çekilir (`agy models`, TTL'li cache) — sabit kodlanmaz,
  liste zaten 2 günde bir kez değişti.
- effort için ayrı bir `--effort low|medium|high|xhigh|max` flag'i var, AMA model
  id'sinden BAĞIMSIZ DEĞİL (2026-10-14): `gemini-3.8-flash-high` gibi id'lerin sonundaki
  kademe zaten effort — `--effort` onunla çatışırsa agy modeli sessizce kendi
  varsayılanına düşürüyor. Bu yüzden effort `model_effort_levels()`/`resolve_effort()`
  ile id'nin kademesine eşitlenir. Permission ise TEK bir `--permission-mode`-benzeri
  flag değil, ya `--dangerously-skip-permissions` ya da `--mode accept-edits|plan`.
- COPS_NAME yoksa (elle başlatılmış bare `agy`) isim `agy-<pid>` placeholder'ı
  olur — claude'daki bare-session/"kayıtsız" davranışıyla paralel; ASLA None
  dönmez (agy'nin claude'un sessions/*.json'ı gibi kendi self-registration'ı yok).
- `last_exchange`/`full_history` (2026-09-05): gerçek konuşma verisi
  `~/.gemini/antigravity-cli/conversations/<conversation-id>.db` (SQLite,
  `resolve_resume_id`'nin okuduğu AYNI id) içindeki `steps` tablosunun
  `step_payload` BLOB kolonunda — protobuf, ŞEMASI YOK/public değil (binary
  string taraması `jetski_cortex_go_proto`/`gemini_coder.Step` gibi Google-içi
  paket adları buldu ama gerçek bir `.proto` dosyası yok). Resmi şema
  OLMADAN, GERÇEK konuşmalara karşı ampirik olarak reverse-engineer edildi —
  aşağıdaki `_iter_fields`/`_get_field` bkz. Bulunan (kod DEĞİL, sadece VERİ
  gözlemiyle doğrulanmış) alan haritası:
    - `steps.step_type` SQLite kolonu == blob'un kendi üst-seviye alan `1`'i
      (aynı değer iki yerde de duruyor, çapraz doğrulandı).
    - `step_type==14` (user): üst-seviye alan `19`, onun alt-alanı `2` = KULLANICININ
      YAZDIĞI DÜZ METİN. Enjekte edilen sistem/tool/skill bağlamı (codex'in
      `<environment_context>` sarmalayıcısının muadili) AYRI bir alanda
      (`19.12`) — yani metnin KENDİSİ zaten temiz, codex'teki gibi bir prefix
      filtresi GEREKMİYOR.
    - `step_type==15` (assistant): üst-seviye alan `20`, alt-alan `1` =
      KULLANICIYA GÖSTERİLEN gerçek yanıt metni (alan `8` bunun birebir
      kopyası — hangisi kullanılsa fark etmez, `1` seçildi). Alt-alan `3` =
      İÇSEL düşünce/reasoning özeti (ör. "**Analyzing Tool Utilization**...") —
      BİLEREK KULLANILMIYOR, claude'un `thinking` bloklarını/`tool_use`'u
      dışladığı ilkeyle AYNI (sadece görünür sohbet metni). Sadece tool-call
      yapıp henüz görünür metin üretmemiş bir adımda `20.1` YOK — bu adımlar
      `full_history`'de haklı olarak atlanıyor (claude/codex'in "boş metin
      hariç" kuralıyla aynı).
    - `step_type==132` (tool RESULT) ve `step_type==101` (`agent_message` —
      subagent'tan parent'a mesaj, claude'un `isSidechain` ile dışladığı
      Task-subagent transkriptinin doğrudan muadili) BİLEREK OKUNMUYOR bile
      (SQL sorgusu `step_type IN (14,15)` ile filtreliyor) — ne asıl
      kullanıcı+görünür-asistan sohbetinin bir parçası.
    - `google.protobuf`/`protoc` bağımlılığı EKLENMEDİ — sadece yukarıdaki 2
      alan-yolunu (üst-seviye N → onun alt-alanı M) okumak için minimal, saf
      Python bir varint/wire-format okuyucu yeterli (`_iter_fields`), tam
      şema/deserializer gerekmiyor. İki BAĞIMSIZ gerçek conversation'a karşı
      (biri ağır tool-kullanımlı bir "research subagent" görevi, diğeri
      sıradan çok-turlu bir Türkçe sohbet) ayrı ayrı doğrulandı — ikisinde de
      TÜM user/assistant turn'leri doğru sırada, doğru metinle, doğru
      filtrelenmiş (iç düşünce/tool-noise YOK) çıktı verdi.
    - **Kırılganlık:** bu ŞEMASIZ/resmi-olmayan bir formatın alan NUMARASI
      seviyesinde reverse-engineer edilmiş hâli — agy'nin bir güncellemesi
      alan numaralarını (protobuf'ta nadir ama İMKANSIZ değil) ya da genel
      mesaj yapısını değiştirirse bu sessizce YANLIŞ/boş sonuç dönebilir
      (crash değil — `_iter_fields`/`get_str` her adımda best-effort, hata
      yutup "" döner). TODO.md'nin "CLI'lar sabit durmuyor" ilkesiyle aynı
      risk sınıfı; bir sonraki agy güncellemesinde `last_exchange`/
      `full_history`'nin çıktısı BOŞ/saçma görünürse önce burası şüphelenilmeli.
"""
from __future__ import annotations
import glob
import json
import os
import shlex
import sqlite3
import subprocess
import threading
import time
from typing import Dict, FrozenSet, List, Optional, Sequence, Tuple

from ..sqlite_uri import ro_sqlite_uri
from .base import CliProvider, McpServerSpec, cmd_arg as _arg, _path_part_ok
from ..atomic_json import LockError, atomic_write_json, file_lock
from ..childgroup import _run_grouped
from ..diaglog import diag_log
from .. import preview
from ..effort import sort_levels, split_tier
from ..paths import CLAUDEOPS_DIR
from ..settings import resolved_binary
from .. import jsonbound as _jsonbound

CONVERSATIONS_CACHE =os.path.expanduser("~/.gemini/antigravity-cli/cache/last_conversations.json")
CONVERSATIONS_DIR = os.path.expanduser("~/.gemini/antigravity-cli/conversations")
# 2026-09-29 canlı bulgu: CONVERSATIONS_CACHE cwd BAŞINA TEK bir id tutuyor —
# aynı cwd'de birden fazla agy session'ı (kullanıcının model-bake-off deseni,
# bkz. wg_zk_pqs20260928_1/_2/_3) varsa, reboot sonrası resume'da sadece EN SON
# o cwd'ye dokunan kazanır, diğerleri fresh başlar (canlı yaşandı: 3 session'ın
# ÜÇÜ DE `--conversation` alamadan boş açıldı, tek ortak neden buydu). Bu dosya
# agy'nin cache'inden BAĞIMSIZ, session ADI başına kendi id'imizi tutar —
# `resolve_resume_id()` önce buna bakar, agy'nin paylaşımlı cache'ine sadece hiç
# öğrenilmemiş (session'ın kendi ilk turu hiç gözlemlenmemiş) durumda düşer.
AGY_SIDS_JSON = os.path.join(CLAUDEOPS_DIR, "agy_sids.json")

# step_type'ın bilinen anlamları (yukarıdaki modül docstring'inin veri kaynağı) —
# sadece bu ikisi kullanıcı-görünür user/assistant turn'lerini taşıyor.
_STEP_TYPE_USER = 14
_STEP_TYPE_ASSISTANT = 15
# `/compact` kontrol noktası: type 23 + `<summary>` (yalnız 23 kanıt DEĞİL, başka type-23 adımları var; TBD#89).
_STEP_TYPE_CHECKPOINT = 23


def _read_varint(data: bytes, i: int) -> Tuple[int, int]:
    result = 0
    shift = 0
    while True:
        b = data[i]
        i += 1
        result |= (b & 0x7F) << shift
        if not (b & 0x80):
            return result, i
        shift += 7


def _iter_fields(data: bytes):
    """Şemasız minimal protobuf wire-format okuyucu — sadece TOP-LEVEL alanları
    (field_no, wire_type, value) olarak sırayla üretir; length-delimited (wire
    type 2) alanlar ham `bytes` olarak döner (string mi yoksa iç içe bir mesaj
    mı — çağıran zaten hangi alan numarasını aradığını bildiği için karar
    verir, burada şema YOK). `google.protobuf` paketine bağımlılık YOK —
    modül docstring'indeki bulguya göre sadece 2 sabit alan-yolu okunuyor,
    tam bir deserializer'a gerek yok."""
    i = 0
    n = len(data)
    while i < n:
        tag, i = _read_varint(data, i)
        wire_type = tag & 0x7
        field_no = tag >> 3
        if wire_type == 0:
            val, i = _read_varint(data, i)
        elif wire_type == 1:
            val, i = data[i:i + 8], i + 8
        elif wire_type == 2:
            length, i = _read_varint(data, i)
            val, i = data[i:i + length], i + length
        elif wire_type == 5:
            val, i = data[i:i + 4], i + 4
        else:
            return  # bilinmeyen/desteklenmeyen wire type — geri kalanı güvenilir parse edilemez, sessizce dur
        yield field_no, wire_type, val


def _get_bytes_field(data: bytes, field_no: int) -> Optional[bytes]:
    """Belirtilen alan numarasının SON (protobuf'un "tekil alanda son yazan
    kazanır" birleştirme kuralı) length-delimited değerini döndürür — bulunamazsa
    None. Hatalı/bozuk bayt dizisi ASLA fırlatmaz (best-effort, claude_provider.py/
    codex_provider.py'nin `except (OSError, json.JSONDecodeError): pass` deseniyle
    AYNI tolerans), sadece None döner."""
    found: Optional[bytes] = None
    try:
        for field_no_i, wire_type, val in _iter_fields(data):
            if field_no_i == field_no and wire_type == 2:
                found = val
    except (IndexError, ValueError):
        return found
    return found


def _get_text_field(data: bytes, field_no: int) -> str:
    v = _get_bytes_field(data, field_no)
    return v.decode("utf-8", errors="replace") if v is not None else ""


def _step_user_text(payload: bytes) -> str:
    """`step_type==14` adımının alan `19` alt-mesajının alan `2`'si — bkz.
    modül docstring'i."""
    f19 = _get_bytes_field(payload, 19)
    return _get_text_field(f19, 2) if f19 is not None else ""


def _step_assistant_text(payload: bytes) -> str:
    """`step_type==15` adımının alan `20` alt-mesajının alan `1`'i (görünür
    yanıt) — alan `3` (iç düşünce) BİLEREK atlanıyor, bkz. modül docstring'i."""
    f20 = _get_bytes_field(payload, 20)
    return _get_text_field(f20, 1) if f20 is not None else ""


def _conversation_ids():
    """Şu an `CONVERSATIONS_DIR` altındaki her konuşmanın base id'si (`.db`/
    `.db-wal`/`.db-shm`/`.db-journal` uzantıları hariç) — `snapshot_for_live_sid`/
    `discover_live_sid`'in PAYLAŞTIĞI tek liste-alma adımı."""
    for path in glob.glob(os.path.join(CONVERSATIONS_DIR, "*.db*")):
        yield os.path.basename(path).split(".db")[0]


PERMISSION_MODES = ["auto", "acceptEdits", "plan"]
EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"]
# claude/codex'in "esc to interrupt"iyle AYNI amaç, FARKLI metin — 2026-09-15,
# %23 CPU'da gerçekten çalışan canlı bir agy session'ının pane'i capture edildi:
# durum çubuğu "esc to cancel" yazıyor ("Running command..." + spinner'la birlikte).
# AYNI anda idle olan 2 başka agy session'ında (ikisi de "? for shortcuts" gösteriyor)
# bu metin YOKTU — busy/idle ayrımı canlı doğrulandı, copilot_provider.py'nin
# "Esc to cancel"ıyla (büyük E) KARIŞTIRMA, `re.search` case-sensitive.
BUSY_STATUS_PATTERN = r"esc to cancel"

# Oturum olmayan agy süreçleri (`agy --help`, 1.5.x): tek seferlik `--print` koşusu ve alt komutlar.
_NON_SESSION_SUBCOMMANDS = frozenset({
    "acp", "agent", "agents", "changelog", "conversations", "help", "install", "login", "logout", "mcp", "mic-serve",
    "models", "plugin", "plugins", "remote-control", "server", "update", "usage",
})
_PRINT_FLAGS = frozenset({"-p", "--print", "--prompt"})
# Değeri ayrı argüman olan bayraklar: değer (`-i "-p"`) print bayrağı sanılmasın.
_VALUE_FLAGS = frozenset({"-i", "--prompt-interactive", "--conversation", "--resume", "-r", "--model", "--effort", "--mode",
                          "--add-dir", "--agent", "--project", "--settings", "--log-file"})

_PERMISSION_FLAGS = {
    "auto": ["--dangerously-skip-permissions"],
    "acceptEdits": ["--mode", "accept-edits"],
    "plan": ["--mode", "plan"],
}

_MODELS_FETCH_TIMEOUT = 30  # `agy models` alt süreç sınırı (agy 1.5.30: ~11 sn)
_MODELS_TTL = 300.0  # agy models sabit değil (2 günde bir kez değişti) — canlı çek, ama her 4s status poll'unda değil


def _load_agy_sids() -> Dict[str, str]:
    try:
        from .. import statedocs
        data = statedocs.read_json("agy_sids", AGY_SIDS_JSON, {})
        return data if isinstance(data, dict) else {}
    except (FileNotFoundError, json.JSONDecodeError, OSError):
        return {}


_ABSENT = object()


def _load_agy_sids_for_write() -> Optional[Dict[str, str]]:
    """Yazımdan önce (kilit altında) okuma: belge yoksa `{}`; var ama okunamıyor, UTF-8/JSON değil, nesne değil ya da
    geri yazılamıyorsa (eşlenmemiş vekil) None. `_load_agy_sids` bozuk belgeyi `{}` sayar: yazım ona dayanırsa öğrenilen bütün eşleşmeler yedeksiz ezilirdi."""
    from .. import statedocs
    bad: List[str] = []
    data = statedocs.read_json("agy_sids", AGY_SIDS_JSON, _ABSENT, on_corrupt=bad.append)
    if bad:
        return None
    if data is _ABSENT:
        return None if os.path.lexists(AGY_SIDS_JSON) else {}      # var ama açılamıyor (izin, dizin)
    if not isinstance(data, dict):
        return None
    try:
        json.dumps(data, ensure_ascii=False).encode("utf-8")
    except UnicodeEncodeError:
        return None
    return data


def _remember_agy_sid(session_name: str, sid: str) -> None:
    """`extract_info()`'nun her discovery tick'inde çağırdığı öğrenme adımı —
    zaten aynı değer kayıtlıysa diske hiç yazmaz (4s'lik poll döngüsünde
    gereksiz I/O yapmamak için). Var olan belge okunamıyorsa ya da nesne değilse HİÇ yazılmaz (`agy_sids_unreadable`
    günlüğü): bozuk belge boş sayılıp ezilmez."""
    if preview.active():            # kuru çalıştırmanın süreç taraması öğrenilen sid'i yazmaz
        return
    if _load_agy_sids().get(session_name) == sid:
        return                      # ucuz yol: kilitsiz
    from .. import statedocs
    try:
        with file_lock(AGY_SIDS_JSON):  # oku-değiştir-yaz bütün kilit altında: eşzamanlı iki agy açılışı birbirinin kaydını silmez (SQL göçü Adım C)
            known = _load_agy_sids_for_write()
            if known is None:
                diag_log("agy_sids_unreadable", name=session_name)
                return
            if known.get(session_name) == sid:
                return
            known[session_name] = sid
            statedocs.write_json("agy_sids", AGY_SIDS_JSON, known, writer=atomic_write_json)
    except LockError as e:          # keşif turu düşmesin: sonraki turda yeniden öğrenilir
        diag_log("agy_sids_lock_busy", error=str(e)[:200])


def _conversation_db_exists(sid: str) -> bool:
    """Konuşmanın veritabanı dosyası duruyor mu (kimlik tek yol parçası olmalı: mutlak/`../` kimlik dizinin dışını açmaz)."""
    return _path_part_ok(sid) and os.path.isfile(os.path.join(CONVERSATIONS_DIR, f"{sid}.db"))


def _sid_claimed_by_other(known: Dict[str, str], sid: str, session_name: str) -> bool:
    """`sid`, `session_name`'İN KENDİSİ DIŞINDA bir isme zaten kayıtlıysa True —
    aynı cwd'deki bir kardeş session'ın id'sini yanlışlıkla "öğrenmeyi" önler
    (bkz. AGY_SIDS_JSON'ın yukarıdaki yorumu)."""
    return any(other_sid == sid and other_name != session_name for other_name, other_sid in known.items())


def _written_since(sid: str, since: float) -> bool:
    """Konuşma `since` anından (süreç açılışı) sonra yazıldı mı: yeni süreç eski bir konuşmayı yazmış olamaz."""
    if not _path_part_ok(sid):
        return False
    for suffix in (".db", ".db-wal"):
        try:
            if os.stat(os.path.join(CONVERSATIONS_DIR, sid + suffix)).st_mtime >= since:
                return True
        except OSError:
            continue
    return False


class AgyProvider(CliProvider):
    name = "agy"
    needs_process_start = True      # `extract_info`ya `started_at` verilir (discovery)

    def remember_live_sid(self, session_name: str, sid: str) -> None:
        if session_name and sid and not _sid_claimed_by_other(_load_agy_sids(), sid, session_name):
            _remember_agy_sid(session_name, sid)

    def wants_stuck_recovery(self) -> bool:
        """TBD#441 (= a, 28 Kas): komut satırındaki konuşma kimliği CLI içinde `/new` ile bayatlayabilir ve canlı
        konuşmayı gösteren yerel kanıt yok: otomatik takılma kurtarması kapalı, takılan oturumu sahip elle açar."""
        return False

    def __init__(self) -> None:
        self._cache_ts: Optional[float] = None      # hiç denenmedi (0.0 açılıştan sonraki ilk TTL'de çekimi engelliyordu)
        self._cache_models: List[str] = []
        self._state_lock = threading.Lock()
        self._fetch_lock = threading.Lock()         # soğuk çekim: ikinci çağıran boş liste almaz, bekler

    def resolve_resume_id(self, cwd: str, in_use: FrozenSet[str] = frozenset(),
                          session_name: str = "") -> Optional[str]:
        """ÖNCE `AGY_SIDS_JSON`'daki KENDİ öğrendiğimiz session-adı→id eşlemesine
        bakar (2026-09-29 fix — bkz. AGY_SIDS_JSON'ın tanım yorumu) — aynı cwd'de
        birden fazla agy session'ı olsa bile HER BİRİ kendi id'sini bulur. Bu
        session için hiç öğrenilmiş bir şey yoksa (ör. henüz hiç turu gözlemlenmemiş
        gerçekten yeni bir session), agy'nin KENDİ cwd-keyed cache'ine düşer —
        o cache cwd başına TEK bir id tutuyor (claude'un aynı klasörde onlarca
        jsonl'ı gibi bir liste yok), o tek id başka bir canlı session'ın elindeyse
        alternatif YOK, fresh başlanır (None)."""
        known = _load_agy_sids()
        own = known.get(session_name) if session_name else None
        # Öğrenilen kimlik yalnız metinse ve konuşmanın veritabanı hâlâ duruyorsa (silinmiş konuşma devralınmaz).
        if isinstance(own, str) and own not in in_use and _conversation_db_exists(own):
            return own
        try:
            with open(CONVERSATIONS_CACHE, encoding="utf-8") as f:
                data = _jsonbound.load(f)
        except (OSError, ValueError, RecursionError):      # ValueError: bozuk JSON ve UTF-8 olmayan dosya
            return None
        if not isinstance(data, dict):
            return None
        val = data.get(cwd) or data.get(os.path.normpath(os.path.abspath(cwd)))
        if not (isinstance(val, str) and val.strip()):
            return None
        sid = val.strip()
        # Önbellekteki kimlik BAŞKA ada öğrenilmişse alınmaz: o oturum kapalıyken konuşmasını yeni ad devralmasın.
        if sid in in_use or _sid_claimed_by_other(known, sid, session_name):
            return None
        return sid

    def build_inner_command(self, cwd, model, permission_mode, effort,
                             resume_id, prompt, session_name, extra_args: Sequence[str] = ()) -> str:
        # Mutlak yol — bkz. claude_provider.py'deki aynı fix'in yorumu (pane'in kendi
        # PATH'i tmux server'ın miras kaldığından farklı/eksik olabilir).
        parts = [shlex.quote(resolved_binary("agy"))]      # shell dizgesi: boşluklu/özel karakterli override yolu bölünmesin
        if resume_id:
            parts += ["--conversation", shlex.quote(resume_id)]
        parts += ["--model", shlex.quote(model)]
        # 2026-09-28 canlı bulgu: `--effort` artık HER model için geçerli değil —
        # `agy models`'ın kendi çıktısı bunu zaten ele veriyor: gemini-*
        # id'lerinin İÇİNDE zaten bir effort suffix'i var (gemini-3.8-flash-high/
        # -medium/-low — yani Gemini'de effort MODEL SEÇİMİYLE yapılıyor), ama
        # claude-opus-4-6-thinking/claude-sonnet-4-6/gpt-oss-120b-medium gibi
        # tek-varyantlı non-Gemini modellerde YOK. `--effort` bu ikincisine
        # geçilince agy sessizce HATA VERMİYOR, "--effort is not supported for
        # model X" uyarısıyla İSTENEN MODELİ TERK EDİP kendi ilk listelenen
        # varsayılanına (bir Gemini modeli) düşüyor — kullanıcı opus/gpt istedi,
        # sessizce gemini aldı (canlı yaşandı, iki ayrı model ailesinde de).
        # `gemini` ÖNEKİ dışındaki hiçbir model için bayrağı hiç göndermemek
        # bu düşüşü baştan engelliyor; agy'nin kendi model listesinde bu bilgiyi
        # taşıyan yapılandırılmış bir alan yok (sadece `id\tLabel`), o yüzden
        # isim deseni dışında güvenilir bir sinyal yok.
        #
        # 2026-10-14 (kullanıcı: "effort'ları modele göre ayarlayalım"): gemini id'sinin
        # sonundaki kademe (`-high`) ZATEN effort'tur; `--effort` onunla ÇATIŞIRSA
        # ("--model gemini-3.1-pro-high conflicts with --effort=max") agy modeli yine
        # sessizce kendi varsayılanına düşürüyordu — panelin varsayılanı `max` olduğu
        # için canlı filoda 13 kayıtta (`gemini-*-high` + `max`) tetiklendi. Artık
        # `resolve_effort()` istenen effort'u id'nin kendi kademesine eşitliyor, çatışma
        # yapısal olarak yok. Kademesiz taban ad için canlı `agy models` kardeşlerine
        # bakar. Not: id hesabın planında HİÇ yoksa (ör. AI Pro'da `gemini-3.1-pro-high`)
        # agy yine "--effort is not supported for model" diyerek düşer; o ayrı sorun,
        # bkz. TODO.md 2026-10-14.
        if model.startswith("gemini"):
            parts += ["--effort", shlex.quote(self.resolve_effort(model, effort) or "medium")]
        # Fallback is "plan" (most restrictive), not "auto" (full bypass) —
        # an unrecognized mode used to silently escalate to --dangerously-
        # skip-permissions instead of failing safe (2026-10-03 review PROC-04,
        # same fix mirrored in codex_provider.py/copilot_provider.py).
        parts += _PERMISSION_FLAGS.get(permission_mode or "auto", _PERMISSION_FLAGS["plan"])
        # `mcp_launch_args()` bugün hep [] döner (agy'de çağrı-başına MCP yolu
        # yok, bkz. `mcp_setup_command`) — splice yine de burada, diğer 3
        # provider'la simetrik/mekanik kalsın, ileride bir yol bulunursa TEK
        # satır (bu splice zaten var) yeter.
        parts += [shlex.quote(a) for a in extra_args]
        if prompt:
            parts += ["-i", shlex.quote(prompt)]
        return " ".join(parts)

    def env_overrides(self, session_name: str) -> Dict[str, str]:
        return {"COPS_NAME": session_name}

    def mcp_setup_command(self, spec: McpServerSpec) -> Optional[str]:
        # agy'de çağrı-başına bir MCP yolu YOK (Phase 3 doğrulaması, gerçek
        # binary'ye karşı) — sadece `agy mcp add` ile KALICI/global kayıt var.
        # Bu string SADECE panelin göstereceği bir İPUCU, hiçbir çağıran bunu
        # ÇALIŞTIRMAZ (agy'nin global config'ine dokunmak kullanıcı onayı
        # ister, bkz. onaylanmış plan'ın build-order'ı — bu pass'te hiç
        # tetiklenmiyor).
        args_str = " ".join(shlex.quote(a) for a in spec.args)
        return f"agy mcp add {shlex.quote(spec.name)} {shlex.quote(spec.command)} {args_str}".strip()

    def matches_proc(self, cmd: List[str]) -> bool:
        if not cmd or os.path.basename(cmd[0]) != "agy":
            return False
        if len(cmd) > 1 and cmd[1] in _NON_SESSION_SUBCOMMANDS:
            return False
        args = iter(cmd[1:])
        for arg in args:
            if arg.split("=", 1)[0] in _PRINT_FLAGS:
                return False
            if arg in _VALUE_FLAGS:
                next(args, None)
        return True

    def extract_name(self, proc, cmd: List[str]) -> Optional[str]:
        try:
            name = proc.environ().get("COPS_NAME")
        except Exception:
            name = None
        return name or f"agy-{proc.pid}"

    def extract_info(self, cmd: List[str], cwd: str = "", session_name: str = "",
                     started_at: Optional[float] = None) -> Dict[str, Optional[str]]:
        if "--dangerously-skip-permissions" in cmd:
            permission_mode = "auto"
        else:
            mode = _arg(cmd, "--mode")
            permission_mode = {"accept-edits": "acceptEdits", "plan": "plan"}.get(mode)
        sid = _arg(cmd, "--conversation") or _arg(cmd, "--resume") or _arg(cmd, "-r")
        if sid and session_name:
            # Argv zaten kesin — her discovery tick'inde ucuzca tazele/doğrula
            # (self-healing: elle --conversation ile başlatılmış bir session'ı da kapsar).
            _remember_agy_sid(session_name, sid)
        elif not sid and cwd and session_name and started_at is not None:
            # Fresh başlamıştı (argv'de --conversation yok). cwd-cache'i agy yalnız oturum KAPANIRKEN yazar: oturum
            # çalışırken orada duran kimlik çoğunlukla ÖNCEKİ bir konuşmadır. Yalnız bu süreç açıldıktan sonra
            # yazılmış konuşma kabul edilir; önce adın kendi kaydı (tur sırasında `remember_live_sid`), sonra cache.
            known = _load_agy_sids()
            own = known.get(session_name)
            if isinstance(own, str) and _written_since(own, started_at):
                sid = own
            else:
                try:
                    with open(CONVERSATIONS_CACHE, encoding="utf-8") as f:
                        cache = _jsonbound.load(f)
                except (OSError, ValueError, RecursionError):      # ValueError: UTF-8 olmayan önbellek de keşif turunu düşürmesin
                    cache = {}
                cached = cache.get(cwd) if isinstance(cache, dict) else None
                if isinstance(cached, str) and cached.strip():
                    cached = cached.strip()
                    if not _sid_claimed_by_other(known, cached, session_name) and _written_since(cached, started_at):
                        _remember_agy_sid(session_name, cached)
                        sid = cached
        return {
            "sid": sid,
            "model": _arg(cmd, "--model"),
            "permission_mode": permission_mode,
            "effort": _arg(cmd, "--effort"),
        }

    def _fetch_models(self) -> None:
        try:
            # 14 Ara: agy 1.5.x `models` ~11 sn sürüyor; 5 sn sınır her seferinde zaman aşımına düşüp listeyi hep boş bırakıyordu
            done = _run_grouped([resolved_binary("agy"), "models"], capture_output=True, text=True,
                                timeout=_MODELS_FETCH_TIMEOUT)
            if done.returncode != 0:        # başarısız komutun çıktısı liste sayılmaz: eski liste kalır
                diag_log("models_fetch_failed", source="agy")
                return
            out = done.stdout
            # "agy models" gerçek satırlardan ÖNCE bir durum satırı basıyor
            # ("Fetching available models..." — tab YOK) — sadece gerçek
            # `id\tLabel` satırlarını al, yoksa bu satır ilk "model" gibi görünüp
            # panelde "Fetching available models..." diye anlamsız bir seçenek çıkıyordu.
            models = [ln.split("\t", 1)[0].strip() for ln in out.splitlines() if "\t" in ln]
            if models:
                self._cache_models = models
        except Exception:
            # eski (belki boş) cache kalır — status endpoint'i asla patlamasın; hata yutulmaz, günlüğe (sırsız) yazılır
            diag_log("models_fetch_failed", source="agy")

    def model_choices(self) -> List[str]:
        now = time.monotonic()
        with self._state_lock:
            due = self._cache_ts is None or now - self._cache_ts > _MODELS_TTL
            if not due:
                return list(self._cache_models)     # soğuk çekim sürüyorsa/başarısızsa boş: ASLA beklemez
            # Denemeyi başarısız/boş olsa BİLE damgala — yoksa (agy sign-out/hata durumunda) TTL asla dolmaz ve panel her
            # 4s status poll'unda yeniden subprocess çalıştırırdı (canlı yaşandı).
            self._cache_ts = now
            if not self._fetch_lock.acquire(blocking=False):
                return list(self._cache_models)     # bir çekim zaten sürüyor
            stale = list(self._cache_models)
        # Çekim HER ZAMAN arka planda (14 Ara): `agy models` ~11 sn sürebilir, /api/status istek iş parçacığını bloklamaz.
        # Soğukta boş döner, sonraki poll dolu gelir; bayat ama doluysa eskiyi hemen döndürür.
        def _bg() -> None:
            try:
                self._fetch_models()
            finally:
                self._fetch_lock.release()
        threading.Thread(target=_bg, daemon=True, name="agy-models-refresh").start()
        return stale

    def permission_modes(self) -> List[str]:
        return PERMISSION_MODES

    def effort_levels(self) -> List[str]:
        return EFFORT_LEVELS

    def model_effort_levels(self, model: Optional[str]) -> Optional[List[str]]:
        """agy'de effort model KİMLİĞİNİN içine gömülü (`gemini-3.8-flash-high`):
        kimlik bir kademeyle bitiyorsa o model TEK seviyeli (o kademe). Kademesiz bir
        taban ad için canlı `agy models` listesindeki kardeş kimliklerin kademeleri;
        hiçbiri yoksa None (bilgi yok, istenen aynen geçer)."""
        if not isinstance(model, str) or not model.strip():
            return None
        _base, tier = split_tier(model)
        if tier is not None:
            return [tier]
        siblings = [t for mid in self.model_choices() for b, t in [split_tier(mid)] if t and b == model]
        return sort_levels(siblings) or None

    def busy_status_pattern(self) -> Optional[str]:
        return BUSY_STATUS_PATTERN

    def usage_command(self) -> Optional[str]:
        # 2026-09-13'teki "agy'de usage kavramı yok" bulgusu YANLIŞ yere
        # bakıyordu — `agy usage`/`status`/`account`/`quota` CLI SEVİYESİNDE
        # (launch-argümanı olarak) denenmişti ("unexpected argument"), ama
        # claude/copilot'un `/usage`'ı gibi bunlar da bir CLI subcommand değil,
        # İÇERİDE (chat mesajı olarak) çalışan bir slash-command. 2026-09-16'da
        # kullanıcı işaret edince izole `agy --print='/usage'` ile (CANLI bir
        # session'a hiç dokunmadan) doğrulandı — gerçekten çalışıyor, bkz.
        # `parse_usage_text` docstring'i.
        return "/usage"

    def usage_fresh_argv(self) -> Optional[List[str]]:
        """Oturumsuz okuma (18 Kas, canlı doğrulandı): `agy --print=/usage` model turu yakmadan TSV basar (havuz başına haftalık +
        5 saatlik kalan ve ISO sıfırlanma). Reviewer engelleri AYNI komutu kullanır (`web_review.fetch_agy_usage`)."""
        return [resolved_binary("agy"), "--print=/usage"]

    def usage_auth_missing(self, output: str) -> bool:
        # 25 Kas node_b, girişsiz: "Waiting for authentication (timeout 60s)..." / "error: authentication failed or timed out"
        low = output.lower()
        return "waiting for authentication" in low or "authentication failed" in low

    def parse_fresh_usage(self, text: str) -> Optional[List[Dict[str, str]]]:
        return self.parse_usage_text(text)

    def usage_needs_dismiss(self) -> bool:
        # Kullanıcı canlı doğruladı (2026-09-16, "it opens"): interaktif modda
        # `/usage` claude'unki gibi bir overlay/ekran AÇIYOR — izole `--print`
        # çıktısının düz satır olması (yukarıdaki eski not) YANILTICI çıktı,
        # print-mode'un kendisi zaten hiçbir TUI overlay'i göstermez. Dismiss
        # mekanizması (`web.py:1843`) TÜM provider'lar için sabit "Escape" —
        # claude/copilot'la AYNI tuş, agy için ayrıca doğrulanmadı ama TUI
        # konvansiyonu ve mevcut tek mekanizma bu.
        return True

    def parse_usage_text(self, text: str) -> Optional[List[Dict[str, str]]]:
        """`/usage`'ın gerçek çıktısı (canlı doğrulandı, 2026-09-16, izole
        `agy --print='/usage'` — CANLI bir session'a dokunmadan):
        ```
        Gemini Models	Weekly Limit Remaining	99%	2026-09-23T08:47:27Z
        Gemini Models	Five Hour Limit Remaining	93%	2026-09-16T13:47:27Z
        Claude and GPT models	Weekly Limit Remaining	1%	2026-09-16T11:55:41Z
        Claude and GPT models	Five Hour Limit Remaining	100%	2026-09-16T15:50:44Z
        ```
        TAB-ayrılmış `<model-grubu>\\t<metrik-adı>\\t<NN%>\\t<ISO-reset-zamanı>`.
        Claude'un "% used"unun TERSİNE agy "% Remaining" veriyor — burada 100'e
        TAMAMLANMIYOR (`100 - remaining` gibi bir dönüşüm YAPILMIYOR): label
        ZATEN "Remaining" diyor, ve frontend (`SettingsTab.tsx`) percent'e
        hiçbir renk/eşik mantığı uygulamıyor ("provider-shaped free text...
        NOT a fixed set of fields") — dönüştürme okunabilirlik kazandırmadan
        sadece yanlış-hesaplama riski ekler."""
        rows: List[Dict[str, str]] = []
        for line in text.splitlines():
            parts = [p.strip() for p in line.split("\t")]
            if len(parts) != 4:
                continue
            group, metric, percent, reset_at = parts
            pct = percent.rstrip("%")
            if not (pct.isascii() and pct.isdigit()):     # yalnız ASCII rakam (`isdigit()` `²`, `①` da sayıyordu)
                continue
            rows.append({
                "label": f"{group} — {metric}",
                "percent": percent.rstrip("%"),
                "detail": f"Resets {reset_at}",
            })
        return rows or None

    def _transcript_steps(self, cwd: str, sid: Optional[str]) -> List[Tuple[int, bytes]]:
        """claude/codex provider'larının `_transcript_lines`'ıyla AYNI sözleşme:
        bulunamazsa/okunamazsa boş liste — 'desteklenmiyor' ile 'henüz mesaj yok'
        ayrımı ÇAĞIRAN tarafın işi, burada değil. `sid` yoksa (fresh/`--new`
        muadili) `resolve_resume_id` ile cwd'den çözülür (aynı `--conversation`
        argümanının spawn-zamanındaki çözümü)."""
        conv_id = sid or self.resolve_resume_id(cwd)
        if not _path_part_ok(conv_id):      # boş ya da `/` taşıyan kimlik: konuşma dizininin dışı açılmaz
            return []
        db_path = os.path.join(CONVERSATIONS_DIR, f"{conv_id}.db")
        if not os.path.isfile(db_path):
            return []
        try:
            # mode=ro: SADECE okuma — agy'nin kendi canlı DB'sine (WAL modunda,
            # aktif yazılıyor olabilir) yanlışlıkla dokunmak/var-olmayan bir
            # dosya yaratmak İSTENMİYOR (sqlite3.connect normal modda dosya
            # yoksa SESSİZCE boş bir dosya YARATIR — ro modu bunu da engeller).
            conn = sqlite3.connect(ro_sqlite_uri(db_path), uri=True, timeout=2.0)
            try:
                rows = conn.execute(
                    "SELECT step_type, step_payload FROM steps WHERE step_type IN (?, ?, ?) "
                    "AND typeof(step_payload) = 'blob' ORDER BY idx",
                    (_STEP_TYPE_USER, _STEP_TYPE_ASSISTANT, _STEP_TYPE_CHECKPOINT),
                ).fetchall()
            finally:
                conn.close()
        except sqlite3.Error:
            return []
        return [(t, p) for t, p in rows if isinstance(p, (bytes, bytearray))
                and (t != _STEP_TYPE_CHECKPOINT or b"<summary>" in p)]

    def _steps_desc(self, cwd: str, sid: Optional[str]):
        """`_transcript_steps` ile AYNI süzgeç/sözleşme, ama SONDAN BAŞA ve tembel: `last_exchange` yalnız son asistan+kullanıcı
        çiftini ister; bütün konuşmayı (büyük payload'lar) belleğe çekmek uzak hostta `mode=last`ı 13 sn'ye çıkarıyordu."""
        conv_id = sid or self.resolve_resume_id(cwd)
        if not _path_part_ok(conv_id):      # boş ya da `/` taşıyan kimlik: konuşma dizininin dışı açılmaz
            return
        db_path = os.path.join(CONVERSATIONS_DIR, f"{conv_id}.db")
        if not os.path.isfile(db_path):
            return
        try:
            conn = sqlite3.connect(ro_sqlite_uri(db_path), uri=True, timeout=2.0)
        except sqlite3.Error:
            return
        try:
            cur = conn.execute(
                # Yalnız BLOB yük çekilir: bozuk bir metin hücresi okunurken doğan hata, imleç bir satır önden okuduğu
                # için ondan önceki sağlam satırı da düşürüyordu.
                "SELECT step_type, step_payload FROM steps WHERE step_type IN (?, ?, ?) "
                "AND typeof(step_payload) = 'blob' ORDER BY idx DESC",
                (_STEP_TYPE_USER, _STEP_TYPE_ASSISTANT, _STEP_TYPE_CHECKPOINT),
            )
            for t, pl in cur:
                if isinstance(pl, (bytes, bytearray)) and (t != _STEP_TYPE_CHECKPOINT or b"<summary>" in pl):
                    yield t, pl
        except sqlite3.Error:
            return
        finally:
            conn.close()

    def last_exchange(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, str]]:
        # claude/codex provider'larıyla AYNI "her zaman dict, None değil" sözleşmesi
        # (None SADECE base.py'nin "desteklenmiyor" varsayılanında kalsın diye).
        ai_text = ""
        user_text = ""
        found_ai = False
        for step_type, payload in self._steps_desc(cwd, sid):
            if not found_ai:
                if step_type == _STEP_TYPE_ASSISTANT:
                    text = _step_assistant_text(payload)
                    if text:
                        ai_text, found_ai = text, True
            elif step_type == _STEP_TYPE_USER:
                user_text = _step_user_text(payload)
                break
        if not found_ai:
            return {"user": "", "assistant": ""}
        return {"user": user_text, "assistant": ai_text}

    def reply_marker(self, cwd: str, sid: Optional[str]) -> Optional[object]:
        # (konuşma, `idx`): `last_exchange` ile AYNI seçim (metni boş olmayan son asistan adımı).
        conv_id = sid or self.resolve_resume_id(cwd)
        if not _path_part_ok(conv_id):
            return None
        db_path = os.path.join(CONVERSATIONS_DIR, f"{conv_id}.db")
        if not os.path.isfile(db_path):
            return None
        try:
            conn = sqlite3.connect(ro_sqlite_uri(db_path), uri=True, timeout=2.0)
            try:
                for idx, payload in conn.execute(
                        "SELECT idx, step_payload FROM steps WHERE step_type = ? AND typeof(step_payload) = 'blob' "
                        "ORDER BY idx DESC", (_STEP_TYPE_ASSISTANT,)):
                    if _step_assistant_text(payload):
                        return (conv_id, idx)
            finally:
                conn.close()
        except sqlite3.Error:
            return None
        return None

    def full_history(self, cwd: str, sid: Optional[str]) -> Optional[List[Dict[str, str]]]:
        # last_exchange'in tek-son-çift filtreleriyle AYNI kurallar (boş metin
        # hariç) — SADECE SONUNCUYU almak yerine sırayla HEPSİNİ biriktirir.
        out: List[Dict[str, str]] = []
        for step_type, payload in self._transcript_steps(cwd, sid):
            if step_type == _STEP_TYPE_USER:
                text = _step_user_text(payload)
                if text:
                    out.append({"role": "user", "text": text})
            elif step_type == _STEP_TYPE_ASSISTANT:
                text = _step_assistant_text(payload)
                if text:
                    out.append({"role": "assistant", "text": text})
            elif step_type == _STEP_TYPE_CHECKPOINT:
                # Eski adımlar DB'de durur (TBD#89); yalnız sınır işareti, özet metni şemasız okunmaz.
                out.append({"role": "boundary", "text": ""})
        return out

    def sid_for_stopped_session(self, cwd: str, session_name: str) -> Optional[str]:
        """Yalnız `AGY_SIDS_JSON`'da bu ADA öğrenilmiş bir id varsa VE o konuşmanın dosyası hâlâ
        duruyorsa. `_transcript_steps`'in `sid` yokken başvurduğu cwd-keyed cache cwd başına TEK
        id tutuyor, yani aynı klasördeki durmuş instance'ların hepsine aynı (en yeni) konuşmayı
        gösterir; öğrenme 2026-09-29'da eklendi, öncesinin adı yok → None → eski davranış."""
        sid = _load_agy_sids().get(session_name) if session_name else None
        if isinstance(sid, str) and _conversation_db_exists(sid):
            return sid
        return None

    def snapshot_for_live_sid(self, cwd: str) -> object:
        # `cwd` bilerek KULLANILMIYOR — CONVERSATIONS_DIR'deki dosyalar kendi
        # cwd'sini taşımıyor (SADECE last_conversations.json cache'i, bu
        # metodun tam olarak atlamaya çalıştığı şey, cwd->id eşlemesini
        # tutuyor); imza sadece base.py'nin arayüz simetrisi için `cwd` alıyor.
        try:
            return frozenset(_conversation_ids())
        except OSError:
            return None

    def discover_live_sid(self, cwd: str, snapshot: object) -> Optional[str]:
        if snapshot is None:
            return None
        try:
            current = frozenset(_conversation_ids())
        except OSError:
            return None
        new_ids = current - snapshot
        if len(new_ids) != 1:
            # 0 = henüz yok (normal, çağıran tekrar poll'lar). 2+ = AYNI dar
            # pencerede BAŞKA bir agy session'ı da kendi YENİ konuşmasını
            # başlattı (nadir — ikisi de kendi İLK turunda olmalı) — hangisi
            # bizim olduğunu TAHMİN ETMEK yerine "henüz yok" gibi davran;
            # çağıran zaten poll'layıp timeout'a düşer (fix'in devreye
            # girmediği, ama YENİ bir regresyon da olmayan dar bir durum).
            return None
        return next(iter(new_ids))
