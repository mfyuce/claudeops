"""codex (OpenAI Codex CLI) provider.

Farklar (claude/agy'ye göre):
- `--remote-control`/isimlendirme bayrağı YOK → agy gibi COPS_NAME env'iyle çözülüyor
  (spawn'da set edilir, discovery'de `psutil.Process.environ()` ile okunur).
- Resume kaynağı `~/.codex/sessions/YYYY/MM/DD/rollout-<ts>-<uuid>.jsonl` — claude'un
  jsonl'ına benzer ama CWD-bazlı klasörleme YOK, hepsi tarih altında GLOBAL bir arşiv.
  Resume id'yi bulmak için dosyaları mtime'a göre en yeniden geriye tarayıp ilk satırın
  (session_meta) cwd'sini eşleştiriyoruz — sid dosya adının SONUNDAKİ uuid'den okunur
  (2025-09 ve 2026-09 örneklerinde filename deseni sabit kaldı, iç JSON şeması
  değişmiş olsa bile — canlı doğrulandı, bkz. DONE.md).
- Model listesi CANLI `~/.codex/models_cache.json`'dan okunur (agy'nin `agy models`
  subprocess'inin dosya-okuma muadili, aynı TTL'li cache deseni) — `priority` alanına
  göre sıralanır, `visibility != "list"` olan (iç/gizli) modeller elenir. Boşsa/okunamazsa
  sabit bir fallback listesine düşer (shell_provider'daki IndexError uyarısı burada da
  geçerli: BOŞ liste asla dönmemeli).
- effort için ayrı bir CLI bayrağı YOK — `-c model_reasoning_effort=<seviye>` config
  override'ıyla veriliyor (canlı doğrulandı: rollout dosyasının turn_context'inde
  `"effort"` alanına yansıyor). EFFORT_LEVELS bu makinedeki TÜM seçilebilir modellerin
  ORTAK desteklediği alt küme (low/medium/high/xhigh) — bazı modeller max/ultra'ya kadar
  çıkıyor ama hepsi değil, seçilen modelden bağımsız her zaman geçerli kalsın diye.
- permission_mode iki bağımsız eksenin (`--sandbox` + `--ask-for-approval`) birleşimi
  → agy'nin `_PERMISSION_FLAGS` desenindeki gibi dört isme (auto/acceptEdits/manual/plan)
  eşleniyor; `--dangerously-bypass-approvals-and-sandbox` tek başına "auto".
- COPS_NAME yoksa (elle başlatılmış bare `codex`) isim `codex-<pid>` placeholder'ı olur
  — agy'nin bare-session davranışıyla paralel, ASLA None dönmez (codex'in claude'daki
  gibi bir sessions/*.json self-registration'ı yok).
"""
from __future__ import annotations
import glob
import json
import os
import re
import shlex
import time
from typing import Dict, FrozenSet, List, Optional, Sequence, Tuple

from .base import (CliProvider, McpServerSpec, cmd_arg as _arg, _cwd_shared, _live_pids_in, _only_session, _path_part_ok,
                   _sent_key)
from .claude_provider import _lines_newest_first, _parse_row
from ..effort import sort_levels
from ..settings import resolved_binary
from .. import jsonbound as _jsonbound

CODEX_HOME =os.path.expanduser("~/.codex")
SESSIONS_DIR = os.path.join(CODEX_HOME, "sessions")
MODELS_CACHE = os.path.join(CODEX_HOME, "models_cache.json")

PERMISSION_MODES = ["auto", "acceptEdits", "manual", "plan"]
EFFORT_LEVELS = ["low", "medium", "high", "xhigh"]
# claude_provider.py'nin AYNI sabiti (`r"esc to interrupt"`) — 2026-09-15, kullanıcı
# canlı bir codex session'ın "çalışıyor ama boşta görünüyor" şikayeti üzerine capture
# edilen gerçek pane çıktısıyla doğrulandı: codex'in kendi durum çubuğu da BİREBİR
# "Working (14m 34s • esc to interrupt)" yazıyor — `busy_status_pattern()` hiç
# override edilmemişti (base.py'nin `None` varsayılanına düşüyordu), bu yüzden HER
# codex session'ı busy alanı hep None (bilinmiyor) kalıyor, UI'da idle'la ayırt
# edilemiyordu (SessionRow.tsx'in dot'u null/false ikisinde de aynı "on" sınıfını
# kullanıyor). İdle'da bu metnin gerçekten kaybolduğu ayrıca doğrulanmadı ama UI
# mantığı (bir işi "interrupt" edebilmek sadece o iş sürerken anlamlı) claude'daki
# AYNI garantiyi taşıyor.
BUSY_STATUS_PATTERN = r"esc to interrupt"
# models_cache.json okunamazsa/boşsa son çare (2026-09-01 bu makinede canlı doğrulandı:
# gpt-5.6-terra + gpt-5.5 gerçek bir turn tamamladı; config.toml'ın kendi varsayılanı
# "gpt-5-codex" ise bu ChatGPT hesabında 400 ile reddedildi — o yüzden BURADA tekrarlanmıyor).
FALLBACK_MODELS = ["gpt-5.6-terra", "gpt-5.6-luna", "gpt-5.5", "gpt-5.4-mini"]
# `codex --help`'in KENDİ subcommand listesi (2026-09-23'te canlı çekildi) EKSİ
# `resume` — claudeops'un `build_inner_command()`'ı sadece bayraksız (yeni) ya da
# `codex resume <id> ...` (devam) üretir, ikisi de gerçek interaktif bir session.
# Bunların HEPSİ, `matches_proc()`'un neden onları ELEMESİ gerektiği: canlı bir
# "hc" session'ının (COPS_NAME=hc20260922_4, PID 1883904) kendi İÇ süreç ağacı
# `node_repl` → `codex app-server --listen stdio://` (PID 1901513) şeklinde bir
# yardımcı alt-süreç spawn ediyor — SADECE `os.path.basename(cmd[0]) == "codex"`
# kontrolü bunu da "ayrı, bağımsız bir codex session'ı" sanıp `codex-1901513`
# diye hayalet/kayıtsız bir fleet satırı olarak gösteriyordu (gerçek tmux pane'i
# olmadığı için Terminal'i açınca "tmux session artık yok" hatası veriyordu).
# Denylist (allowlist değil) BİLEREK: gelecekte codex'e eklenecek TANIMADIĞIMIZ
# bir subcommand'ı yanlışlıkla GİZLEMEK, bilinen-kötü birini göstermekten daha
# kötü bir hata modu — bu liste eksik kalsa bile en kötü ihtimalle birkaç
# zararsız fazladan satır görünür, gerçek bir session asla kaybolmaz.
_NON_SESSION_SUBCOMMANDS: FrozenSet[str] = frozenset({
    "agents", "exec", "review", "login", "logout", "mcp", "plugin", "app-server",
    "remote-control", "completion", "update", "doctor", "sandbox", "debug", "apply",
    "queue", "archive", "delete", "migrate-rollouts", "unarchive", "fork", "cloud",
    "exec-server", "features", "help",
})

_PERMISSION_FLAGS = {
    "auto": ["--dangerously-bypass-approvals-and-sandbox"],
    "acceptEdits": ["--sandbox", "workspace-write", "--ask-for-approval", "never"],
    "manual": ["--sandbox", "workspace-write", "--ask-for-approval", "on-request"],
    "plan": ["--sandbox", "read-only", "--ask-for-approval", "on-request"],
}

_MODELS_TTL = 300.0  # agy_provider'daki aynı TTL — dosya küçük/lokal ama her 4s status poll'unda yeniden parse etmeye gerek yok
_ROLLOUT_UUID_RE = re.compile(r"-([0-9a-fA-F]{8}-[0-9a-fA-F-]{27})\.jsonl$")
_MAX_ROLLOUT_SCAN = 500  # global arşiv (cwd-bazlı klasörleme yok) büyürse sınırsız taramayı engelle


def _config_value(cmd: List[str], key: str) -> Optional[str]:
    prefix = f"{key}="
    for i, tok in enumerate(cmd):
        if tok in ("-c", "--config") and i + 1 < len(cmd) and cmd[i + 1].startswith(prefix):
            return cmd[i + 1][len(prefix):]
    return None


def _safe_mtime(p: str) -> float:
    try:
        return os.stat(p).st_mtime
    except OSError:
        return 0.0


def _rollout_sizes() -> Dict[str, int]:
    out: Dict[str, int] = {}
    for path in glob.glob(os.path.join(SESSIONS_DIR, "*", "*", "*", "*.jsonl")):
        try:
            out[path] = os.path.getsize(path)
        except OSError:
            continue
    return out


def _answered_since(path: str, offset: int) -> bool:
    """Rollout'un `offset`ten sonra eklenen kısmında asistan mesajı var mı (dosya yalnız sona eklenerek büyür)."""
    try:
        with open(path, "rb") as f:
            f.seek(offset)
            for raw in f:
                p = _codex_item(_parse_row(raw) or {})
                if p.get("type") == "message" and p.get("role") == "assistant":
                    return True
    except OSError:
        pass
    return False


def _asked_since(path: str, offset: int, key: str) -> Tuple[bool, bool]:
    """`offset`ten sonra eklenen kısımda (metni `key` olan kullanıcı mesajı var mı, ondan SONRA asistan mesajı var mı)."""
    asked = answered = False
    try:
        with open(path, "rb") as f:
            f.seek(offset)
            for raw in f:
                p = _codex_item(_parse_row(raw) or {})
                if p.get("type") != "message":
                    continue
                if p.get("role") == "user" and _sent_key(_codex_text(p.get("content"))) == key:
                    asked, answered = True, False
                elif p.get("role") == "assistant" and asked:
                    answered = True
    except OSError:
        return False, False
    return asked, answered


def _session_meta(path: str) -> Optional[dict]:
    """Rollout dosyasının İLK satırı (session_meta) — cwd eşleşmesi için tek satır
    okumak yeterli, tüm dosyayı (görüşme geçmişi dahil) parse etmeye gerek yok."""
    try:
        # `surrogateescape`: okuma tamponundaki SONRAKİ satırın bozuk baytı ilk satırı düşürmesin; ilk satırın kendisi
        # bozuksa `encode` `UnicodeEncodeError` (ValueError) verir.
        with open(path, encoding="utf-8", errors="surrogateescape") as f:
            first = f.readline()
        first.encode("utf-8")
        d = _jsonbound.loads(first)
    except (OSError, ValueError, RecursionError):      # ValueError: bozuk JSON VE UTF-8 olmayan satır (tek bozuk dosya aramayı düşürmesin)
        return None
    if isinstance(d, dict) and d.get("type") == "session_meta":
        payload = d.get("payload")
        return payload if isinstance(payload, dict) and payload else None    # nesne olmayan payload aday değil
    return None


def _resumable(meta: dict) -> bool:
    """Rollout bir oturumun kendi (etkileşimli) konuşması olabilir mi: `codex exec`, MCP ve alt ajan / iç koşular olamaz.
    Tanınmayan ve kaynaksız kayıt elenmez (`cli`, `vscode`, `custom`, eski sürümler)."""
    source = meta.get("source")
    if isinstance(source, dict):
        return "subagent" not in source and "internal" not in source
    return source not in ("exec", "mcp") and meta.get("thread_source") != "subagent"


def _rollout_sid_matches(path: str, sid: str) -> bool:
    """Dosya adının sonundaki konuşma kimliği TAM `sid` mi (kimliksiz adda `{sid}.jsonl` ya da `-{sid}.jsonl`). Eskiden
    `*{sid}.jsonl` glob'uydu: kısmi kimlik ya da joker başka konuşmanın dosyasını veriyordu."""
    name = os.path.basename(path)
    m = _ROLLOUT_UUID_RE.search(name)
    if m:
        return m.group(1) == sid
    stem = name[:-len(".jsonl")]
    return stem == sid or stem.endswith("-" + sid)


def _codex_text(content) -> str:
    """response_item/message'ın content listesinden okunabilir metni çıkar —
    `input_text` (user/developer turn'leri) VE `output_text` (assistant çıktısı)
    bloklarını sırayla birleştirir; reasoning/tool-call gibi diğer blok tipleri
    YOK sayılır (claude_provider.py'nin `_extract_text`'iyle AYNI amaç, farklı
    şema — codex'in content bloğu da `{'type':..., 'text':...}` ama tip adları
    farklı: düz "text" değil input_text/output_text)."""
    if not isinstance(content, list):
        return ""
    parts = [b.get("text", "") for b in content
             if isinstance(b, dict) and b.get("type") in ("input_text", "output_text")]
    return "\n\n".join(p for p in parts if isinstance(p, str) and p)


def _codex_item(row: dict) -> dict:
    """`response_item` satırının `payload` nesnesi; başka satırda ya da nesne olmayan `payload`da boş sözlük."""
    payload = row.get("payload") if row.get("type") == "response_item" else None
    return payload if isinstance(payload, dict) else {}


def _is_real_codex_user_text(text: str) -> bool:
    """Codex her turn dizisinin başına (session_meta'dan hemen sonraki İLK user
    mesajına) sentetik bir `<environment_context>` sarmalayıcı (cwd/shell/tarih/
    workspace) enjekte ediyor — insan yazmadı, canlı bir rollout dosyasında
    doğrulandı (2026-09-04). claude_provider.py'nin tool_result/isMeta filtresiyle
    AYNI amaç, codex'e özgü tek/bilinen sentetik-mesaj deseni."""
    return bool(text.strip()) and not text.lstrip().startswith("<environment_context>")


class CodexProvider(CliProvider):
    name = "codex"

    def wants_stuck_recovery(self) -> bool:
        """TBD#441 (= a, 28 Kas): komut satırındaki konuşma kimliği CLI içinde `/new` ile bayatlayabilir ve canlı
        konuşmayı gösteren yerel kanıt yok: otomatik takılma kurtarması kapalı, takılan oturumu sahip elle açar."""
        return False

    def __init__(self) -> None:
        self._cache_ts: Optional[float] = None      # hiç okunmadı (0.0 açılıştan sonraki ilk TTL'de okumayı engelliyordu)
        self._cache_models: List[str] = []

    def resolve_resume_id(self, cwd: str, in_use: FrozenSet[str] = frozenset(),
                          session_name: str = "") -> Optional[str]:
        """cwd eşleştirmesi zaten vardı (rollout dosyasının kendi `cwd`'si) —
        eklenen tek şey `in_use`: başka bir canlı session'ın tuttuğu bir
        konuşmaya rastlanırsa atlanıp taramaya devam edilir. codex rollout'ları
        session adını taşımıyor, o yüzden `session_name` burada kullanılmıyor."""
        target = os.path.normpath(os.path.abspath(cwd))
        files = glob.glob(os.path.join(SESSIONS_DIR, "*", "*", "*", "*.jsonl"))
        files.sort(key=_safe_mtime, reverse=True)
        for path in files[:_MAX_ROLLOUT_SCAN]:
            payload = _session_meta(path)
            if not payload or not _resumable(payload):
                continue
            raw_cwd = payload.get("cwd")
            if not raw_cwd or os.path.normpath(os.path.abspath(str(raw_cwd))) != target:
                continue
            m = _ROLLOUT_UUID_RE.search(os.path.basename(path))
            sid = m.group(1) if m else (payload.get("id") or payload.get("session_id"))
            if not isinstance(sid, str) or not sid:
                return None     # en yeni uyan dosyada metin kimlik yok: taze konuşma, eskiye bakılmaz
            if sid in in_use:
                continue
            return sid
        return None

    def build_inner_command(self, cwd, model, permission_mode, effort,
                             resume_id, prompt, session_name, extra_args: Sequence[str] = ()) -> str:
        # Mutlak yol — bkz. claude_provider.py'deki aynı fix'in yorumu (pane'in kendi
        # PATH'i tmux server'ın miras kaldığından farklı/eksik olabilir).
        binary = resolved_binary("codex")
        parts = [shlex.quote(binary)]
        if resume_id:
            parts += ["resume", shlex.quote(resume_id)]
        parts += ["--model", shlex.quote(model)]
        parts += ["--config", shlex.quote(f"model_reasoning_effort={effort or 'medium'}")]
        # Fallback is "plan" (most restrictive), not "auto" (full bypass) —
        # see agy_provider.py's identical fix for why (2026-10-03 review PROC-04).
        parts += _PERMISSION_FLAGS.get(permission_mode or "auto", _PERMISSION_FLAGS["plan"])
        parts += [shlex.quote(a) for a in extra_args]
        if prompt:
            parts += [shlex.quote(prompt)]
        return " ".join(parts)

    def mcp_launch_args(self, spec: McpServerSpec) -> List[str]:
        # codex'in dotted-path TOML override'ı (`-c key=value`, kalıcı `codex mcp
        # add`'in çağrı-başına muadili) — claude'un aksine dosyaya gerek yok.
        # `json.dumps` TOML basic-string kaçışıyla (çoğunlukla) örtüşüyor, `spec.command`/
        # `spec.args`'ın normal dosya-yolu/argv token'ları için yeterli.
        toml_args = "[" + ", ".join(json.dumps(a) for a in spec.args) + "]"
        return [
            "-c", f"mcp_servers.{spec.name}.command={json.dumps(spec.command)}",
            "-c", f"mcp_servers.{spec.name}.args={toml_args}",
        ]

    def env_overrides(self, session_name: str) -> Dict[str, str]:
        return {"COPS_NAME": session_name}

    def matches_proc(self, cmd: List[str]) -> bool:
        if not cmd or os.path.basename(cmd[0]) != "codex":
            return False
        # bkz. `_NON_SESSION_SUBCOMMANDS` yorumu — `cmd[1]` bir subcommand'sa
        # (ör. "app-server") ve bilinen listede varsa bu bağımsız bir session
        # DEĞİL, başka bir codex session'ının kendi iç yardımcı süreci.
        return len(cmd) < 2 or cmd[1] not in _NON_SESSION_SUBCOMMANDS

    def extract_name(self, proc, cmd: List[str]) -> Optional[str]:
        try:
            name = proc.environ().get("COPS_NAME")
        except Exception:
            name = None
        return name or f"codex-{proc.pid}"

    def extract_info(self, cmd: List[str], cwd: str = "", session_name: str = "") -> Dict[str, Optional[str]]:
        sid = cmd[2] if len(cmd) >= 3 and cmd[1] == "resume" else None
        permission_mode = None
        if "--dangerously-bypass-approvals-and-sandbox" in cmd:
            permission_mode = "auto"
        else:
            sandbox = _arg(cmd, "--sandbox")
            approval = _arg(cmd, "--ask-for-approval")
            if sandbox and approval:
                wanted = ["--sandbox", sandbox, "--ask-for-approval", approval]
                for mode_name, flags in _PERMISSION_FLAGS.items():
                    if flags == wanted:
                        permission_mode = mode_name
                        break
        return {
            "sid": sid,
            "model": _arg(cmd, "--model"),
            "permission_mode": permission_mode,
            "effort": _config_value(cmd, "model_reasoning_effort"),
        }

    def model_choices(self) -> List[str]:
        now = time.monotonic()
        if self._cache_ts is None or now - self._cache_ts > _MODELS_TTL:
            # Denemeyi başarısız/boş olsa BİLE damgala — agy_provider'daki aynı gerekçe:
            # yoksa TTL asla dolmaz, panel her 4s status poll'unda yeniden dosya okur.
            self._cache_ts = now
            try:
                with open(MODELS_CACHE, encoding="utf-8") as f:
                    data = _jsonbound.load(f)
                listed = [m for m in data.get("models", [])
                          if m.get("visibility") == "list" and m.get("slug")]
                listed.sort(key=lambda m: m.get("priority", 999))
                slugs = [m["slug"] for m in listed]
                if slugs:
                    self._cache_models = slugs
            except (OSError, ValueError, RecursionError, TypeError, AttributeError):    # ValueError: UTF-8 olmayan belge de
                pass  # eski (belki boş) cache kalır — status endpoint'i asla patlamasın
        return self._cache_models or FALLBACK_MODELS

    def permission_modes(self) -> List[str]:
        return PERMISSION_MODES

    def effort_levels(self) -> List[str]:
        return EFFORT_LEVELS

    def model_effort_levels(self, model: Optional[str]) -> Optional[List[str]]:
        """codex model başına desteklenen seviyeleri kendi `models_cache.json`'ında
        tutuyor (`supported_reasoning_levels[].effort`, 2026-10-14 canlı: `gpt-5.5`
        low..xhigh, `gpt-5.6-terra` low..max + ultra). Dosya yok/bozuksa ya da model
        listede yoksa None (bilgi yok, istenen aynen geçer). Her çağrıda okunur: yalnız
        spawn'da çağrılıyor, sıcak yol değil."""
        if not isinstance(model, str) or not model:
            return None
        try:
            with open(MODELS_CACHE, encoding="utf-8") as f:
                data = _jsonbound.load(f)
            for m in data.get("models", []):
                if m.get("slug") != model:
                    continue
                raw = [x.get("effort") if isinstance(x, dict) else x
                       for x in (m.get("supported_reasoning_levels") or [])]
                return sort_levels(lv for lv in raw if isinstance(lv, str)) or None
        except (OSError, ValueError, RecursionError, TypeError, AttributeError):    # ValueError: UTF-8 olmayan belge de
            return None
        return None

    def busy_status_pattern(self) -> Optional[str]:
        return BUSY_STATUS_PATTERN

    def input_settle_delay(self) -> float:
        # Canlı bulundu (2026-09-05, kullanıcı: "codex de terminalde send'deyince
        # ayrıca enter'a basmak gerekiyor"): `tmux_send_keys`'in literal-metin +
        # ANINDA ayrı bir Enter kombinasyonu codex'te mesajı input kutusunda
        # gönderilmemiş BIRAKIYOR (izole tmux-only bir test session'ında, hem
        # tek-satır "2+2" hem çok-satırlı/Türkçe-karakterli bir mesajla canlı
        # tekrarlandı) — kullanıcının elle bastığı "ikinci Enter" işte bu eksik
        # gecikmeyi telafi ediyordu. 150ms AYNI izole session'da her iki mesaj
        # tipinde de güvenilir şekilde tek-Enter'la gönderimi düzeltti.
        return 0.15

    def background_work(self, pane_text: str, cwd: str, sid: Optional[str]) -> Optional[int]:
        """Canlı ölçüm (23 Kas, docs/bg-work-measurement.md): `task_complete` arka plan kabuğu bitmeden yazılır, bu yüzden boşta sayılmaz.
        Arka plan kabuk = ekran `N background terminal(s) running`; alt ajan = rollout'ta `SubAgentActivity started` + `completed` gelmemiş."""
        from .. import bg_work
        n = bg_work.codex_screen_count(pane_text or "")
        try:
            n += bg_work.codex_subagents_pending(bg_work.tail_lines(self._rollout_path(cwd, sid)))
        except Exception:
            pass
        return n

    def snapshot_for_live_sid(self, cwd: str) -> object:
        return _live_pids_in(self.name, cwd), _rollout_sizes()

    @staticmethod
    def _grown_rollouts(cwd: str, sizes: Dict[str, int]) -> List[Tuple[str, int]]:
        """Anlık görüntüden sonra büyüyen, bu cwd'deki etkileşimli (`source: cli`) rollout'lar ve eski boyları."""
        target = os.path.normpath(os.path.abspath(cwd))
        out = []
        for path, size in _rollout_sizes().items():
            if size <= sizes.get(path, 0):
                continue
            meta = _session_meta(path) or {}
            raw_cwd = meta.get("cwd")
            if raw_cwd and os.path.normpath(os.path.abspath(str(raw_cwd))) == target and meta.get("source", "cli") == "cli":
                out.append((path, sizes.get(path, 0)))
        return out

    def live_sid_by_message(self, cwd: str, snapshot: object, sent: str) -> Tuple[Optional[str], bool]:
        _pids, sizes = snapshot      # type: ignore[misc]
        key = _sent_key(sent)
        if not key:
            return None, False
        found = [(path, answered) for path, offset in self._grown_rollouts(cwd, sizes)
                 for asked, answered in (_asked_since(path, offset, key),) if asked]
        m = _ROLLOUT_UUID_RE.search(os.path.basename(found[0][0])) if len(found) == 1 else None
        return (m.group(1), found[0][1]) if m else (None, False)

    def live_sid_shared(self, cwd: str, snapshot: object) -> bool:
        return _cwd_shared(self.name, cwd, snapshot[0])      # type: ignore[index]

    def discover_live_sid(self, cwd: str, snapshot: object) -> Optional[str]:
        """Anlık görüntüden sonra cevap yazılmış TEK etkileşimli (`source: cli`) rollout. Dosyayı ortak app-server tuttuğu
        için hangi sürecin olduğu görülemez: aynı cwd'de başka codex oturumu varsa ya da aday tek değilse None."""
        pids, sizes = snapshot      # type: ignore[misc]
        found = [path for path, offset in self._grown_rollouts(cwd, sizes) if _answered_since(path, offset)]
        if len(found) != 1 or not _only_session(self.name, cwd, pids):
            return None
        m = _ROLLOUT_UUID_RE.search(os.path.basename(found[0]))
        return m.group(1) if m else None

    def _exact_rollout(self, sid: Optional[str]) -> Optional[str]:
        """Konuşma kimliği TAM `sid` olan rollout dosyası; yoksa None (cwd'ye ve mtime'a bakmaz)."""
        if _path_part_ok(sid):
            for path in glob.glob(os.path.join(SESSIONS_DIR, "*", "*", "*", "*.jsonl")):
                if _rollout_sid_matches(path, sid):
                    return path
        return None

    def _rollout_path(self, cwd: str, sid: Optional[str]) -> Optional[str]:
        """`resolve_resume_id`'nin bulduğu sid'e karşılık gelen TAM dosyayı (ya da
        sid yoksa/hiç eşleşmezse aynı cwd-taramalı mtime-fallback'i) döndürür — o
        metod id'yi (dosya adının SONUNDAKİ uuid) döndürüyordu, bu ise dosyanın
        KENDİSİNİ (chat parse için gerçek yol gerekiyor)."""
        exact = self._exact_rollout(sid)
        if exact is not None:
            return exact
        target = os.path.normpath(os.path.abspath(cwd))
        files = glob.glob(os.path.join(SESSIONS_DIR, "*", "*", "*", "*.jsonl"))
        files.sort(key=_safe_mtime, reverse=True)
        for path in files[:_MAX_ROLLOUT_SCAN]:
            payload = _session_meta(path)
            raw_cwd = payload.get("cwd") if payload and _resumable(payload) else None
            if raw_cwd and os.path.normpath(os.path.abspath(str(raw_cwd))) == target:
                return path
        return None

    def _transcript_lines(self, cwd: str, sid: Optional[str]) -> List[dict]:
        """claude_provider.py'nin aynı-isimli metoduyla AYNI sözleşme: bulunamazsa/
        okunamazsa boş liste — 'desteklenmiyor' ile 'henüz mesaj yok' ayrımı
        ÇAĞIRAN tarafın işi, burada değil."""
        path = self._rollout_path(cwd, sid)
        if path is None:
            return []
        out: List[dict] = []
        try:
            # claude_provider ile AYNI kural: bozuk bayt yalnız kendi satırını okunamaz kılar.
            with open(path, encoding="utf-8", errors="surrogateescape") as f:
                for raw in f:
                    raw = raw.strip()
                    if not raw:
                        continue
                    try:
                        raw.encode("utf-8")
                    except UnicodeEncodeError:
                        out.append({})          # okunamayan satır: içeriği yok, yeri belli (bkz. `last_message_role`)
                        continue
                    try:
                        row = _jsonbound.loads(raw)
                    except (ValueError, RecursionError):
                        continue
                    out.append(row if isinstance(row, dict) else {})
        except OSError:
            return []
        return out

    def live_context(self, cwd: str, sid: Optional[str]) -> Optional[int]:
        """Rollout dosyasının SONUNDAKİ (~256 KB) son `token_count` olayının `last_token_usage.input_tokens`ı: codex'te
        `input_tokens` cache'lenen kısmı ZATEN içerir (`cached_input_tokens` alt kümesi), ayrıca eklenmez. Yok = None."""
        path = self._rollout_path(cwd, sid)
        if not path:
            return None
        try:
            size = os.path.getsize(path)
            with open(path, "rb") as f:
                f.seek(max(0, size - 262144))
                tail = f.read().decode("utf-8", "replace")
        except OSError:
            return None
        for raw in reversed(tail.splitlines()):
            if '"token_count"' not in raw:
                continue
            try:
                o = _jsonbound.loads(raw)
            except (ValueError, RecursionError):
                continue
            p = o.get("payload") if isinstance(o, dict) else None
            info = p.get("info") if isinstance(p, dict) and p.get("type") == "token_count" else None
            last = info.get("last_token_usage") if isinstance(info, dict) else None
            tokens = last.get("input_tokens") if isinstance(last, dict) else None
            # `true` ve negatif sayaç değildir: olay atlanır (ucli okuyucularıyla aynı kural)
            if isinstance(tokens, int) and not isinstance(tokens, bool) and tokens >= 0:
                return tokens or None
        return None

    def last_message_role(self, cwd: str, sid: Optional[str]) -> Optional[str]:
        # Takılma kararı (TBD#425): yalnız TAM eşleşen rollout; cwd'nin en yenisi kardeş oturumunki olabilir.
        if self._exact_rollout(sid) is None:
            return None
        # Son satır okunamıyorsa rol BİLİNMİYOR (claude_provider ile aynı kural).
        rows = self._transcript_lines(cwd, sid)
        if rows and rows[-1] == {}:
            return None
        return super().last_message_role(cwd, sid)

    def last_exchange(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, str]]:
        # claude_provider.py'nin last_exchange'iyle AYNI "her zaman dict, None değil"
        # sözleşmesi — None base.py'nin "desteklenmiyor" varsayılanında kalsın diye.
        empty = {"user": "", "assistant": ""}
        lines = self._transcript_lines(cwd, sid)
        ai_text = ""
        ai_idx: Optional[int] = None
        for i in range(len(lines) - 1, -1, -1):
            p = _codex_item(lines[i])
            if p.get("type") == "message" and p.get("role") == "assistant":
                ai_text = _codex_text(p.get("content"))
                ai_idx = i
                break
        if ai_idx is None:
            return empty
        user_text = ""
        for i in range(ai_idx - 1, -1, -1):
            p = _codex_item(lines[i])
            if p.get("type") == "message" and p.get("role") == "user":
                text = _codex_text(p.get("content"))
                if _is_real_codex_user_text(text):
                    user_text = text
                    break
        return {"user": user_text, "assistant": ai_text}

    def reply_marker(self, cwd: str, sid: Optional[str]) -> Optional[object]:
        # Rollout mesajlarında kimlik her zaman yok: satırın `timestamp`i (+ varsa `id`) ve dosyası. Sondan okunur.
        path = self._rollout_path(cwd, sid)
        if path is None:
            return None
        try:
            for raw in _lines_newest_first(path):
                row = _parse_row(raw)
                p = _codex_item(row) if row else {}
                if p.get("type") == "message" and p.get("role") == "assistant":
                    ts, mid = row.get("timestamp"), p.get("id")
                    return (path, ts, mid) if ts or mid else None
        except OSError:
            return None
        return None

    def full_history(self, cwd: str, sid: Optional[str]) -> Optional[List[Dict[str, str]]]:
        # last_exchange'in tek-son-çift filtreleriyle AYNI kurallar (environment_context/
        # boş-metin hariç) — SADECE SONUNCUYU almak yerine sırayla HEPSİNİ biriktirir.
        out: List[Dict[str, str]] = []
        for d in self._transcript_lines(cwd, sid):
            p = _codex_item(d)
            if p.get("type") != "message":
                continue
            role = p.get("role")
            if role == "assistant":
                text = _codex_text(p.get("content"))
                if text:
                    out.append({"role": "assistant", "text": text})
            elif role == "user":
                text = _codex_text(p.get("content"))
                if _is_real_codex_user_text(text):
                    out.append({"role": "user", "text": text})
        return out
