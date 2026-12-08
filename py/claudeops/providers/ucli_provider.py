"""ucli (unified-cli) — tmux-backed `CliProvider` (TOBEDECIDED#44(b)'nin
"hâlâ açık" kısmı). `ucli chat --repl` hiçbir TTY-özel davranışa ihtiyaç
duymuyor (ucli_client.py'nin modül docstring'inde zaten doğrulanmıştı) —
bu yüzden `ShellProvider`'ın (düz bash) yaptığı gibi pane'e `ucli`'yi
DOĞRUDAN koyup mevcut generic spawn/discovery/capture-pane makinesini
olduğu gibi ödünç alıyoruz: fleet'te normal bir session gibi görünür,
Running/Registered'da satırı olur.

`--pretty` (2026-09-24, unified-cli'ye YENİ eklendi) argv'ye eklendi —
terminal-popup'ın ham "Terminal" sekmesi artık ham JSON DEĞİL, markdown-
render edilmiş cevap gösteriyor (ANSI sadece gerçek TTY'de, tmux pane'i
öyle olduğu için sorunsuz; `--session`/`--repl`'in KENDİSİ hâlâ düz metin
saklıyor, `.jsonl` formatı/full_history/last_exchange etkilenmedi — sadece
CANLI görünüm). Varsayılan sekme diğer TÜM provider'larla AYNI, "Terminal"
(`TerminalModal.tsx`, ucli'ye özel bir dal YOK) — "Sohbet" (`ChatView.tsx`,
`full_history` okur) DENENDİ ama .jsonl'ı sadece TUR BİTİNCE okuduğu için
`UnifiedCLI tool: X` canlı ilerleme satırları orada hiç görünmüyordu
(kullanıcı: "akış canlı değil sanki", 2026-09-24) — geri alındı. Sohbet
sekmesi hâlâ var, geçmişi tool-call-log'suz gözden geçirmek için kullanışlı,
sadece varsayılan DEĞİL.

Bu, `io_providers/ucli_provider.py`'nin tmux'suz `IoProvider`'ından
TAMAMEN AYRI bir yol — ikisi de bilerek var (2026-09-24, kullanıcı: eski
CLI'lar tmux'lu kalsın + ucli de "aynı muamele"yi görsün): biri
Diagnostics'ten hızlı/tek-seferlik soru (proje+session seçip sor, tmux
hiç açılmaz), biri fleet'in normal bir üyesi (bu dosya). İkisi de AYNI
`.ucli/chat/*.jsonl` dosyalarını okur/yazar (`ucli_client.chat_session_dir`/
`read_chat_history` — ortak yardımcılar), sadece süreç yönetimi farklı.

model: `RegisterForm.tsx`'in model `<select>`'i serbest metin KABUL ETMİYOR
(kontrol edildi, TBD#44(b)'nin açık kalan sorusuydu) — dropdown kalıyor, ama
İÇİNDEKİ liste artık hardcoded DEĞİL: EVREN'in kendi `GET /v1/models`'ı
canlı çekiliyor (`_fetch_live_models`, 2026-09-24 — kullanıcı EVREN'in API
dokümantasyonunu paylaşınca fark edildi: sabit "tek doğrulanmış model" bile
GÜVENİLMEZMİŞ, aynı gün EVREN'in listesi `deepseek-v4-flash` değil
`deepseek-v4.1-flash` diyordu). Süreç ömrü boyunca BİR KEZ çekilip
cache'lenir (`/api/status`'un her ~birkaç saniyede bir çağırdığı
`model_choices()`'ı ağ isteğiyle YAVAŞLATMAMAK için — key yoksa/istek
başarısız olursa `_MODEL_CHOICES`'daki sabit yedeğe sessizce düşülür, asla
fırlatmaz). Bir anahtar SONRADAN Ayarlar'dan girilirse liste bir SONRAKİ
servis restart'ında tazelenir (canlı invalidation yok, bilinçli basitlik).

permission_mode: ucli'nin GERÇEK bir analogu var — `chat --allow-edit`
(varsayılan KAPALI: model sadece salt-okunur araçlara erişir; açılırsa
edit_file/write_file/delete_file/move_file de sunulur, bkz. unified-cli
TOBEDECIDED.md'nin "Yetki ve dağıtım" satırı). `_SENTINEL` YERİNE bu iki
değer (`read-only`/`allow-edit`) kullanılıyor (2026-09-24, kullanıcı
"permission mode yok mu, ayarlanamaz mı?" diye sorunca düzeltildi — ilk
taslak yanlışlıkla ShellProvider'ın "kavram yok" desenini kopyalamıştı).

effort: ilk başta unified-cli'de "ne kadar düşünsün" karşılığı yoktu — PRATİKTE
`--max-steps` + `--max-context-kib`'e bağlandı, bkz. `_EFFORT_LIMITS`'in yorumu
(2026-09-24, "8-round limit" ve ardından "context exceeds 256 KiB" hataları
canlı yaşandı, aynı gün unified-cli'de ikisi de gevşetildi). `--effort`
(low/medium/high/max, 2026-10-05'ten beri ucli'de) 2026-10-17'de bağlandı: seçili
ön ayar aynı adla geçer, modelin alanı kabul ettiği Evren `capabilities`ından
doğrulanırsa; bkz. `_effort_args`.

2026-10-17/18'de ucli'nin yeni yüzeyleri bağlandı (hepsi ikilinin bayrağı tanımasına kapılı, eski ikili 'unexpected
argument' ile spawn anında ölmesin diye): `allow-create` izin kipi (`--allow-create`, yalnız YENİ dosya), `ucli_script`
ayarı (`--allow-script=read|full`, gömülü Lua katmanı, varsayılan KAPALI; bkz. `_script_args`), `ucli_limits.stream`
(`--stream`, bkz. `_stream_args`) ve durum dosyasının `phase` alanı (`live_phase`: yanıt bekliyor / düşünüyor /
yazıyor / yeniden deneme; panelde `web._live_phase` rozeti).

Resume kimliği: ayrı bir UUID/sid kavramı yok — `sid` alanına doğrudan
`--session`'ın kendi değerini (=session adı) koyuyoruz, çünkü
`full_history`/`last_exchange`'in aldığı `sid` zaten `.ucli/chat/{sid}.jsonl`
dosya adı olarak kullanılabiliyor; `resolve_resume_id` bu yüzden hep None
döner (ShellProvider'daki "hep fresh" ile AYNI görünür ama nedeni farklı:
burada "resume" zaten `--session NAME`'in kendisi, ayrı bir id'ye gerek
yok — claude'un jsonl-sid'i gibi konuşmadan BAĞIMSIZ bir kimlik değil).

API key: EVREN `UCLI_API_KEY`'i Ayarlar > model sekmesindeki BYOK alanından
(`settings.byok_env_for("ucli")`, chmod 600 settings.json) geliyor — ama
`CopilotProvider.env_overrides()`'ın yaptığı gibi KOMUT SATIRINA gömülmüyor
(bu makine çok-kullanıcılı, `ps aux` argv'yi HERKESE gösterir). Bunun yerine
her `build_inner_command` çağrısında `_API_KEY_FILE`'a (chmod 600, `web.token`
ile AYNI desen) tazelenir, pane'in komutu `sh -c 'UCLI_API_KEY="$(cat ...)"
exec ucli ...'` ile SARILIR — anahtar sadece ucli process'inin ortamında
kalır, argv'de hiç görünmez (uçtan uca test edildi, 2026-09-24). Settings'te
değer yoksa dosyaya dokunulmaz (elle oluşturulmuş bir dosya varsa korunur).
"""
from __future__ import annotations
import json
import os
import re
import shlex
import subprocess
import time
import urllib.error
import urllib.request
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Tuple

import psutil

from .. import preview
from .. import searxng
from .. import ucli_agents
from ..diaglog import diag_log
from .. import paths
from ..paths import shared_write_allowed, ucli_key_file
from .. import ucli_cost
from ..childgroup import _run_grouped
from ..settings import ucli_cost_config
from ..ucli_session_opts import _open_no_redirect
from ..ucli_session_opts import BROAD_GLOBS, services as _services, effort_levels_for, exec_flags, expand_exec_cmds, path_executables, validate_opts as validate_start_opts
from ..settings import (ucli_show_reasoning_enabled, byok_env_for, ucli_endpoint, ucli_limit_overrides, ucli_reasoning_mode, ucli_script_mode, ucli_state_dir_enabled, ucli_stream_enabled,
                        ucli_web_config)
from ..ucli_client import _read_turns
from ..ucli_client import (UcliError, binary_derives_context, binary_flag_values, chat_help_text, binary_supports_flag, legacy_chat_dir, read_chat_history, state_dir_for, read_status_file, status_is_busy, failed_turn_records, resolve_binary,
                           ucli_chat_once)
from .base import CliProvider, McpServerSpec, OneshotError, _open_private_target, _path_part_ok
from .. import jsonbound as _jsonbound

# effort: "ne kadar düşünsün" anlamında GERÇEK bir karşılığı yok (unified-cli
# TOBEDECIDED.md'sine bu boşluk ayrıca not edildi) — ama 2026-09-24'te
# kullanıcının "derin review yap" isteği ucli'nin `--max-steps` varsayılanında
# (8) `{"error":"Agent reached the 8-round limit..."}` ile yarım kaldı, sonra
# 60 denenince `(1..=32)` sert tavanına (o zamanki derleme-zamanı sabit)
# çarptı. 2026-09-24, AYNI GÜN unified-cli tarafında (henüz commit YOK, sadece
# yerel derlenmiş binary'de) İKİSİ DE değişti: `--max-steps`'in artık üst
# sınırı yok ("gerçek maliyet sınırı --max-steps değil --max-context-kib"),
# `--max-context-kib` (context KiB tavanı, varsayılan 256 — ucli'nin kendi
# --help'i "full-repo review için yükselt" diyor) yeni eklendi. Asıl kontrol
# artık İKİNCİSİ, ikisi birlikte effort'a bağlandı. [0]=varsayılan (diğer
# provider'ların ["low",...,"max"] listeleriyle aynı "ilk eleman=varsayılan").
#
# Üçüncü boyut, AYNI GÜN biraz sonra eklendi: `--max-tool-calls` (toplam
# tool-call bütçesi, varsayılan 64 — eski sabit değerin AYNISI). Tur-başına
# 16 tool-call tavanı bu bayraktan BAĞIMSIZ, hâlâ sabit (ucli'nin kendi
# --help'i: "A single model turn is separately capped at 16 calls regardless
# of this flag") — o yüzden burada YOK, sadece toplam bütçe ayarlanıyor.
#
# ⚠ Bu üç bayrak (`--max-steps` üst sınırsızlığı, `--max-context-kib`,
# `--max-tool-calls`) unified-cli'de HENÜZ COMMIT EDİLMEDİ — sadece o an
# derlenmiş `target/debug/ucli`'de var. Kaynak geri alınır/değişirse
# (`resolve_binary()` farklı bir build'e düşerse de aynı risk) claudeops'un
# ucli session'ları "unexpected argument" ile spawn anında patlar. Bilerek
# göze alındı (aktif, eşzamanlı geliştirilen iki proje) — commit'lenince bu
# not silinebilir.
# "high"in max_context_kib'i 2026-09-24'te 2048→16384'e yükseltildi:
# kullanıcı EVREN modellerinden birinin gerçek context'inin ~2.5M (muhtemelen
# token) olduğunu bildirdi — 2048 KiB bunun çok altında kalıyordu, bolca boşluk
# var. Yine de MODELE ÖZGÜ bir hesap DEĞİL (EVREN'in /v1/models'ı context-length
# hiç döndürmüyor, kontrol edildi) — düz, cömert bir sabit güvenlik tavanı,
# 2.5M token'a (kabaca 10 MB ham metin) hâlâ bilerek MESAFELİ.
#
# max_output_tokens (2026-09-28 eklendi) + "high"in max_steps'i 100→200:
# unified-cli'nin yeni --max-output-tokens'ı (agent.rs'in truncation-recovery
# fix'inden ÖNCE bu proje ChatCompletions'a hiçbir değer göndermiyordu, endpoint
# kendi bilinmeyen varsayılanını sessizce kullanıyordu) canlıda 9 paralel deep-
# review session'ından biri (cops20260927_11, qwen3.8-flash-next) 100/100 adımda
# hâlâ kesikken pes etti — "derin güvenlik review yaz" gibi uzun-final-cevap
# gerektiren görevler eski (4096 zımni) çıktı bütçesiyle çok fazla "kesildi,
# devam et" turu istiyor, 100 adım (aynı sayaç hem tool-call hem continuation
# için PAYLAŞIMLI) yetmiyordu. "medium" 4096'da (ucli'nin kendi varsayılanı,
# davranış DEĞİŞMİYOR, sadece açıkça yazıldı) bırakıldı, "high" 16000'e
# çıkarıldı + max_steps 200'e — ikisi birlikte gerçek canlı arızayı hedefliyor.
_EFFORT_LIMITS = {
    "medium": {"max_steps": 25, "max_context_kib": 256, "max_tool_calls": 64, "max_output_tokens": 4096},
    "high": {"max_steps": 200, "max_context_kib": 16384, "max_tool_calls": 256, "max_output_tokens": 16000},
}
_EFFORT_LEVELS = list(_EFFORT_LIMITS.keys())

# Bir model isteğinin ucli'de iptal edilmeden bekleyeceği süre (`--request-timeout-secs`; ucli'nin kendi
# varsayılanı 120 sn). Zaman aşımı filoda ölçülen EN PAHALI tek olay: sunucu iptal edilen isteği yine işleyip
# sayıyor ve yeniden deneme önbelleksiz dönüyor (unified-cli `bench/token-economy`: bir koşunun %28'i, bir
# diğerinde meşru işin 2,4 katı; `wifi5gppr20261016_4`te ~231 KB'lık bir istek 120 sn'yi aşıp ~80K token
# boşa yaktı). 600: unified-cli TOBEDECIDED.md "Token ekonomisi" seçenek (b)nin önerisi. Ayarlar'daki
# `ucli_limits.request_timeout_secs` bunun YERİNE geçer. `_EFFORT_LIMITS`e BİLEREK girmedi: effort adı çalışan
# komut satırından o dört sayıyla geri okunur (`extract_info`), beşincisi eski oturumların effort'unu
# "bilinmiyor"a düşürürdü.
_REQUEST_TIMEOUT_SECS = 600

# Oturum geçmişi bayt bütçesi (`--max-history-kib`, 2026-11-02). ucli'nin kendi sabiti 64 KiB: koderin uzun cevapları 3-4
# turda aşıp her seferinde ek bir model çağrısıyla sıkıştırma tetikliyordu (bağlam özetle değişir, önbellek soğur).
# 128 = iki katı; `--max-context-kib`in (medium 256) altında kalmalı. Ayarlar'daki `ucli_limits.max_history_kib`
# bunun YERİNE geçer. `_EFFORT_LIMITS`e BİLEREK girmedi (aynı sebep: effort adı dört sayıdan geri okunur).
_MAX_HISTORY_KIB = 128

# Durum dosyasının `usage` nesnesinin (unified-cli `status.rs`) alanları, `live_usage`in döndürdüğü anahtarlar.
# `reported < requests` ya da `unmetered > 0` ise token sayıları TABANDIR (uç nokta bazı isteklerde `usage`
# göndermedi / iptal edilen deneme sunucuda sayıldı ama tokeni bilinmiyor); bu karar arayüzde verilir.
_USAGE_FIELDS = ("requests", "reported", "prompt_tokens", "cached_tokens", "completion_tokens",
                 "reasoning_tokens", "request_bytes", "unmetered", "unmetered_bytes")

# Durum dosyasındaki `phase` (unified-cli 1778f34, 2026-10-18) tam sayı alanları. `name` ve `detail` metin.
_PHASE_INT_FIELDS = ("since_unix", "attempt", "max_attempts", "wait_secs", "streamed_bytes")

# permission_mode: `chat --allow-edit`'in iki hali (varsayılan KAPALI = salt-
# okunur araçlar). [0] varsayılan (RegisterForm.tsx effectiveModel deseniyle
# AYNI "ilk eleman = varsayılan" kuralı).
_READ_ONLY = "read-only"
_ALLOW_EDIT = "allow-edit"
# 2026-10-17: `chat --allow-create` (unified-cli 2026-09-28): YALNIZ yeni dosya yaratabilir, var olan hiçbir şeyi
# değiştiremez/silemez/taşıyamaz (--allow-edit ile karşılıklı dışlayıcı). Araştırma oturumları "yalnız reviews/…
# yaz" için bunu kullanır.
_ALLOW_CREATE = "allow-create"
_PERMISSION_MODES = [_READ_ONLY, _ALLOW_EDIT, _ALLOW_CREATE]

# `_fetch_live_models()` başarısız olursa (key yok/ağ hatası) düşülecek son
# çare — TOBEDECIDED#46'da canlı doğrulanmış TEK model. ucli'nin KENDİ
# --endpoint varsayılanı yerel Ollama'dır (`localhost:11434`) — bu model O
# ENDPOINT'TE YOK, EVREN'e özel; ikisi ayrılırsa 404 (canlı bulundu,
# 2026-09-24, kullanıcı "selam" deyip 404 aldı) — bu yüzden model VE endpoint
# burada birlikte, sabit bir çift olarak tutuluyor.
_MODEL_CHOICES = ["deepseek-v4-flash"]
DEFAULT_ENDPOINT = "https://evren-llmapi.ssyz.org.tr/v1"
_ENDPOINT = DEFAULT_ENDPOINT   # eski ad (yalnız geriye uyum); kullanım yeri `endpoint()`


def endpoint() -> str:
    """Etkin uç nokta: Ayarlar'daki `ucli_endpoint` (geçerliyse), değilse Evren varsayılanı."""
    return ucli_endpoint() or DEFAULT_ENDPOINT

# 2026-09-29 canlı bulgu: eskiden süreç ömrü boyunca EN FAZLA BİR ağ isteği
# vardı (TTL yok) — ilk çağrı reboot'tan hemen sonra ağ/Evren henüz hazır
# değilken başarısız olursa (canlı yaşandı: servis bu sabahki reboot'tan
# sonra ucli için sürekli tek elemanlı statik yedeği (`_MODEL_CHOICES`)
# sunmaya devam etti, oysa Evren o sırada zaten erişilebilirdi — servis
# yeniden başlamadan KENDİLİĞİNDEN düzelmiyordu) o başarısızlık BİR DAHA HİÇ
# denenmeden kalıcılaşıyordu. `agy_provider.py`'nin `_MODELS_TTL` deseniyle
# AYNI periyodik-yeniden-deneme'ye geçildi — `/api/status`'un her poll'unda
# HÂLÂ ağ isteği atılmıyor (`_LIVE_MODEL_CACHE_TS` bunu engelliyor), sadece
# artık süresiz değil, 5 dakikada bir tekrar denendiği için Evren/key
# durumu düzelince PANEL DE kendiliğinden düzeliyor.
_MODELS_TTL = 300.0
_LIVE_MODEL_CACHE: Optional[List[str]] = None
_LIVE_MODEL_CACHE_TS = 0.0
# model kimliği -> Evren'in o modeldeki `capabilities` nesnesi (son BAŞARILI çekimden; `reasoning_effort_for`
# okur). Boş = hiç çekilemedi (anahtarsız kurulum, ağ yok): `--effort` hiç geçmez.
_LIVE_CAPS: Dict[str, dict] = {}


def _fetch_live_models() -> Optional[List[str]]:
    """EVREN'in `GET /v1/models`'ı — stdlib-only (`web_hosts.py`'nin
    "requests/httpx YOK" disiplini). Key yoksa veya istek herhangi bir
    sebeple başarısız olursa None (çağıran sabit yedeğe düşer) — bu asla
    fırlatmaz, /api/status'un geri kalanını bir ağ/EVREN sorunu yüzünden
    kırmaz."""
    global _LIVE_CAPS
    key = byok_env_for("ucli").get("UCLI_API_KEY", "").strip()
    if not key:
        return None
    req = urllib.request.Request(
        endpoint().rstrip("/") + "/models",
        headers={"X-API-Key": key},
    )
    try:
        with _open_no_redirect(req, timeout=5.0) as resp:
            payload = _jsonbound.loads(resp.read())
    except (urllib.error.URLError, OSError, ValueError, RecursionError):     # RecursionError: aşırı derin gövde
        diag_log("models_fetch_failed", source="ucli")      # yutulan hata günlüğe (anahtar/adres yok)
        return None
    # `task` alanına göre filtrele — canlı yanıt (2026-09-24) chat DIŞI
    # modeller de içeriyordu (dots-ocr/qwen3-embedding-8b/qwen3-reranker-8b/
    # qwen3-asr-1.7b/deepseek-ocr-2 — OCR/embedding/reranking/konuşma-tanıma),
    # bunlar ucli chat'in agent döngüsünde anlamsız/işlevsiz olurdu. `task`
    # alanı yoksa/tanınmayan bir değerse (ileride yeni bir kategori eklenirse)
    # temkinli davranıp DIŞARIDA bırakılıyor — sessizce yanlış bir modeli
    # sunmaktansa listeden eksik kalması daha güvenli.
    data = payload.get("data", []) if isinstance(payload, dict) else None
    if not isinstance(data, list):
        return None
    # Kimlik dolu METİN olmalı: sayı listeye sayı olarak giriyordu, liste kimlik `capabilities` sözlüğünde `TypeError`
    # (asla fırlatmaz sözüne aykırı) veriyordu; model kimliği komut satırına metin olarak gider.
    chat = [
        m for m in data
        if isinstance(m, dict) and isinstance(m.get("id"), str) and m.get("id") and m.get("task") == "chat"
    ]
    if chat:
        # AYNI çekimden model yetenekleri de saklanır (`--effort` kapısı, bkz. `reasoning_effort_for`): ikinci bir
        # ağ isteği ve ikinci bir TTL yok. Boş/başarısız çekim önceki haritayı silmez (id listesiyle aynı kural).
        _LIVE_CAPS ={m["id"]: m["capabilities"] for m in chat if isinstance(m.get("capabilities"), dict)}
    return [m["id"] for m in chat] or None


def _live_models() -> List[str]:
    """TTL'li (`_MODELS_TTL`) canlı model listesi + yedek; `model_choices()` ve `reasoning_effort_for` ortak
    kullanır. Asla fırlatmaz."""
    global _LIVE_MODEL_CACHE, _LIVE_MODEL_CACHE_TS
    now = time.monotonic()
    if _LIVE_MODEL_CACHE is None or now - _LIVE_MODEL_CACHE_TS > _MODELS_TTL:
        _LIVE_MODEL_CACHE_TS = now
        fetched = _fetch_live_models()
        if fetched:
            _LIVE_MODEL_CACHE = fetched
        elif _LIVE_MODEL_CACHE is None:
            _LIVE_MODEL_CACHE = list(_MODEL_CHOICES)
        # fetched boşsa ama zaten bir cache VARSA (önceki başarılı liste ya
        # da statik yedek) dokunulmaz — geçici bir hata onu geriletmesin.
    return _LIVE_MODEL_CACHE


def reasoning_effort_for(model: str, level: str) -> Optional[str]:
    """`--effort`e verilecek seviye; modelin alanı KABUL ETTİĞİ kanıtlı değilse None. Kaynak Evren'in
    `GET /v1/models` `capabilities` alanı: `reasoning_effort` (true/false), `reasoning_effort_values` (izinli
    liste ya da null), `reasoning_effort_aliases` (ör. glm-5.3: medium -> high). Canlı bulgu (2026-10-17):
    gemma-4-31b alanı HTTP 400 ile reddediyor ("'reasoning_effort' parametresini desteklemiyor"); körlemesine
    geçirmek o modelin oturumlarını ilk istekte öldürürdü. Bilinmeyen model, çekilememiş katalog ya da
    anahtarsız kurulum = None (eski davranış: alan hiç gönderilmez)."""
    _live_models()   # TTL'li tazeleme; panelin /api/status poll'u listeyi zaten sıcak tutuyor
    caps = _LIVE_CAPS.get(model)
    if not isinstance(caps, dict) or caps.get("reasoning_effort") is not True:
        return None
    values, aliases = caps.get("reasoning_effort_values"), caps.get("reasoning_effort_aliases")
    if isinstance(values, list) and values and level not in values \
            and not (isinstance(aliases, dict) and level in aliases):
        return None
    return level

# EVREN `evren_llm_...` key'i — tmux SUNUCUSU yeni pane'lere `update-environment`
# LİSTESİNDEKİ (DISPLAY/SSH_AUTH_SOCK) dışında hiçbir env değişkeni AKTARMIYOR
# (canlı doğrulandı, 2026-09-24: `strings /proc/<pid>/environ` çalışan ucli
# process'inde ne UCLI_API_KEY ne UCLI_MODEL_URL buldu) — bu yüzden anahtar
# claudeops-web'in KENDİ ortamından miras kalamıyor, `web.token`'la AYNI
# desende (chmod 600, tek-kullanıcı) ayrı bir dosyadan okunuyor; asıl kaynak
# Ayarlar'daki BYOK alanı (`_sync_api_key_file()` her spawn'da tazeler).
_API_KEY_FILE = ucli_key_file()
# Yazıldığında `_API_KEY_FILE`'IN YANINA dokunulan boş bir "biz yazdık" damgası
# — Settings'ten anahtar SİLİNİNCE (aşağıdaki `_sync_api_key_file`) dosyayı
# silip silmeme kararı buna bakıyor: marker VARSA bu dosyayı BİZ yönetiyoruz
# demektir, güvenle silinebilir; YOKSA elle bırakılmış bir dosya olabilir,
# dokunulmaz (Codex F12'den ÖNCEKİ davranışla aynı temkin).
_API_KEY_MANAGED_MARKER = _API_KEY_FILE + ".managed"


def _sync_api_key_file() -> bool:
    """Settings'te (`byok.ucli.UCLI_API_KEY`) bir değer varsa `_API_KEY_FILE`'a
    (chmod 600, `O_NOFOLLOW` — bir symlink'i asla takip etmez) yazar/tazeler,
    `True` döner + `_API_KEY_MANAGED_MARKER`'ı damgalar.

    Settings'te değer YOKSA: marker VARSA (bu dosyayı daha önce BİZ yazdıysak)
    hem anahtar dosyasını hem marker'ı SİLER — aksi halde Settings'ten anahtarı
    kaldırmak hiçbir şeyi değiştirmiyordu, yeni ucli session'ları eski anahtarla
    kimlik doğrulamaya devam ediyordu (Codex F12, canlı doğrulandı). Marker
    YOKSA dosyaya DOKUNMAZ — elle (ör. eski `read -s` deneme sürecinden)
    oluşturulmuş bir dosya varsa onu KORUR, sessizce silmez.

    Ortak dosya salt okunursa (`paths.shared_write_allowed`) yazılmaz/silinmez; ayardaki anahtar dosyadakinden farklıysa
    `False` (başka bir anahtarla sessizce harcama yapılmaz)."""
    key = byok_env_for("ucli").get("UCLI_API_KEY", "").strip()
    if not shared_write_allowed(_API_KEY_FILE):
        if not key:
            return os.path.isfile(_API_KEY_FILE)
        try:
            with open(_API_KEY_FILE, encoding="utf-8") as f:
                same = f.read().strip() == key
        except (OSError, UnicodeDecodeError):
            same = False
        if not same:
            diag_log("shared_key_readonly", file=os.path.basename(_API_KEY_FILE))
        return same
    if preview.active():      # gerçek koşunun döneceği cevap; dosyaya dokunulmaz
        return bool(key) or (not os.path.isfile(_API_KEY_MANAGED_MARKER) and os.path.isfile(_API_KEY_FILE))
    if not key:
        if os.path.isfile(_API_KEY_MANAGED_MARKER):
            for p in (_API_KEY_FILE, _API_KEY_MANAGED_MARKER):
                try:
                    os.remove(p)
                except OSError:
                    pass
            return False
        return os.path.isfile(_API_KEY_FILE)
    fd = _open_private_target(_API_KEY_FILE)
    os.fchmod(fd, 0o600)  # retroactive: O_CREAT's mode arg only applies on FIRST creation
    with os.fdopen(fd, "w") as f:
        f.write(key)
    os.close(_open_private_target(_API_KEY_MANAGED_MARKER))
    return True


def _web_args(binary: str, session_name: str = "") -> List[str]:
    """Ayarlar'daki `ucli_web` (bkz. `settings.ucli_web_config`) → ucli'nin web bayrakları.
    ARAMA varsayılan AÇIK (kullanıcı kararı, 2026-10-16): `search_url` boşken claudeops'un yönettiği
    yerel SearXNG kapsayıcısı (`searxng.ensure_search_url`: kendiliğinden kurulur/başlar) kullanılır;
    hazır değilse o oturum aramasız açılır, spawn ASLA beklemez/kırılmaz. GEÇİCİ: ucli aramayı
    Docker'sız kendi içine alınca bu dal kalkar (TOBEDECIDED.md TBD#88). `fetch_url` ise yalnız
    `allow_fetch_domains` doluysa (unified-cli be4448a'nın kendi ilkesi: yetenek bayrakları kapalı gelir).
    Her yetenek AYRI ve YALNIZ ikili o bayrağı tanıyorsa eklenir: web bayrakları farklı commit'lerde
    geldi, eski bir ikili 'unexpected argument' ile spawn anında patlardı (yukarıdaki ⚠ notla AYNI
    risk); tanımıyorsa o yetenek atlanır ve günlüğe yazılır (eski ikiliyle docker'a da dokunulmaz).
    Anahtar GEREKMİYOR (SearXNG arka ucu operatörün kendi adresi); bu yüzden argv'ye sır girmez."""
    cfg = ucli_web_config()
    args: List[str] = []
    if cfg.get("search_url") or cfg.get("search_docker"):
        auto = not cfg.get("search_url")
        if not binary_supports_flag(binary, "--search-url"):
            diag_log("ucli_web_flag_unsupported", name=session_name, flag="--search-url", binary=binary, auto=auto)
        else:
            url = cfg.get("search_url")
            if auto:
                try:
                    url = searxng.ensure_search_url(session_name)
                except Exception as e:   # sözleşme: fırlatmaz; yine de web araması spawn'ı KIRMASIN
                    diag_log("ucli_web_searxng_error", name=session_name, error=repr(e)[:200])
                    url = None
            if url:
                args += ["--search-url", url, "--search-flavor", "searxng"]
    domains = cfg.get("allow_fetch_domains")
    if domains:
        if binary_supports_flag(binary, "--allow-fetch"):
            args.append("--allow-fetch")
            for d in domains:
                args += ["--allow-fetch-domain", d]
        else:
            diag_log("ucli_web_flag_unsupported", name=session_name, flag="--allow-fetch", binary=binary)
    return args


def _script_args(binary: str, session_name: str = "") -> List[str]:
    """`--allow-script=read|full` (bkz. `settings.ucli_script_mode`). VARSAYILAN KAPALI: ayar boşsa argv BİREBİR
    eskisi. Diğer bayraklarla AYNI sebepten YALNIZ ikili bayrağı tanıyorsa eklenir (eski ikili 'unexpected
    argument' ile spawn anında patlardı); atlanırsa günlüğe yazılır. `=` biçimi ŞART: ucli'nin bayrağı isteğe
    bağlı değer alır, ayrı argüman olarak yazılsa komut satırındaki bir sonraki sözcüğü yutabilirdi."""
    mode = ucli_script_mode()
    if not mode:
        return []
    if not binary_supports_flag(binary, "--allow-script"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--allow-script", binary=binary)
        return []
    return [f"--allow-script={mode}"]


def _stream_args(binary: str, session_name: str = "") -> List[str]:
    """`--stream` (bkz. `settings.ucli_stream_enabled`). Diğer bayraklarla AYNI sebepten YALNIZ ikili bayrağı tanıyorsa
    eklenir (eski ikili 'unexpected argument' ile spawn anında patlardı); atlanırsa günlüğe yazılır. Sağlayıcı filtresi
    YOK: claudeops `--provider` geçirmez, ucli'nin varsayılanı `chat-completions` (akışı yalnız o destekler)."""
    if not ucli_stream_enabled():
        return []
    if not binary_supports_flag(binary, "--stream"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--stream", binary=binary)
        return []
    return ["--stream"]


def _reasoning_display_args(binary: str, session_name: str = "") -> List[str]:
    """`--show-reasoning` (bkz. `settings.ucli_show_reasoning_enabled`, VARSAYILAN KAPALI): YALNIZ ayar açıkken ve ikili bayrağı
    tanıyorsa eklenir (eski ikili 'unexpected argument' ile spawn anında ölürdü); tanımıyorsa günlüğe yazılır."""
    if not ucli_show_reasoning_enabled():
        return []
    if not binary_supports_flag(binary, "--show-reasoning"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--show-reasoning", binary=binary)
        return []
    return ["--show-reasoning"]


def _metrics_file_args(binary: str, session_name: str = "") -> List[str]:
    """`--metrics-file <CLAUDEOPS_DIR>/ucli_metrics/<oturum>.jsonl` (ucli'nin kendi RSS/CPU/araç-bekleme örnekleri). YALNIZ
    `settings.ucli_metrics.enabled` açıkken (varsayılan açık), oturum adı varken ve ikili bayrağı tanıyorsa eklenir (eski ikili
    'unexpected argument' ile spawn anında ölürdü); tanımıyorsa günlüğe yazılır, argv değişmez."""
    if not session_name:
        return []
    try:
        from .. import ucli_metrics
        if not ucli_metrics.get_config().get("enabled"):
            return []
        if not binary_supports_flag(binary, "--metrics-file"):
            diag_log("ucli_flag_unsupported", name=session_name, flag="--metrics-file", binary=binary)
            return []
        from ..paths import CLAUDEOPS_DIR
        safe = "".join(c if (c.isalnum() or c in "-_.") else "_" for c in session_name)
        d = os.path.join(CLAUDEOPS_DIR, "ucli_metrics")
        if not preview.active():
            os.makedirs(d, mode=0o700, exist_ok=True)
        return ["--metrics-file", os.path.join(d, safe + ".jsonl")]
    except Exception:
        return []


def _interactive_args(binary: str, session_name: str = "") -> List[str]:
    """727: `--interactive` YALNIZ ikili bayrağı tanıyorsa eklenir (eski ikili 'unexpected argument' ile ölürdü);
    tanımıyorsa günlüğe yazılır, argv değişmez."""
    if not binary_supports_flag(binary, "--interactive"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--interactive", binary=binary)
        return []
    return ["--interactive"]


def _state_dir_args(binary: str, cwd: str, session_name: str = "", force: bool = False) -> List[str]:
    """`--state-dir <STATE_ROOT>/<kök>` (bkz. `settings.ucli_state_dir_enabled`, VARSAYILAN KAPALI): oturum jsonl/durum/kilit
    dosyaları depo dışına gider. Atlanır: ayar kapalı, ikili bayrağı tanımıyor (günlüğe yazılır) ya da GEÇMİŞİ eski dizinde olan
    oturum (`<kök>/.ucli/chat/NAME.jsonl` var: yeni dizinle açılırsa konuşma geçmişi görünmez olurdu; o oturum eskisi gibi sürer)."""
    sdir = state_dir_for(cwd)
    named = _path_part_ok(session_name)     # `/` ya da NUL taşıyan ad hiçbir dizinde aranmaz
    # Ayar sonradan kapatılsa bile geçmişi YENİ dizinde olan oturum onunla açılır (aksi halde konuşması kaybolurdu).
    in_new = named and os.path.exists(os.path.join(sdir, f"{session_name}.jsonl"))
    if not (ucli_state_dir_enabled() or in_new or force):      # force: ucli_checks mod dosyası state-dir ister
        return []
    if not binary_supports_flag(binary, "--state-dir"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--state-dir", binary=binary)
        return []
    if not in_new and named and os.path.exists(os.path.join(legacy_chat_dir(cwd), f"{session_name}.jsonl")):
        return []
    return ["--state-dir", sdir]


def _timeout_args(binary: str, limits: Dict[str, int], session_name: str = "") -> List[str]:
    """`--request-timeout-secs` (bkz. `_REQUEST_TIMEOUT_SECS`). `_web_args`le AYNI sebepten YALNIZ ikili bayrağı
    tanıyorsa eklenir: eski bir ikili 'unexpected argument' ile spawn anında patlardı; tanımıyorsa atlanır
    ve günlüğe yazılır (o oturum ucli'nin kendi 120 sn'siyle açılır)."""
    if not binary_supports_flag(binary, "--request-timeout-secs"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--request-timeout-secs", binary=binary)
        return []
    return ["--request-timeout-secs", str(limits.get("request_timeout_secs", _REQUEST_TIMEOUT_SECS))]


def _history_args(binary: str, limits: Dict[str, int], session_name: str = "") -> List[str]:
    """`--max-history-kib` (bkz. `_MAX_HISTORY_KIB`). `_timeout_args`le AYNI sebepten YALNIZ ikili bayrağı tanıyorsa
    eklenir; tanımıyorsa atlanır (o oturum ucli'nin kendi 64 KiB'siyle açılır) ve günlüğe yazılır."""
    if not binary_supports_flag(binary, "--max-history-kib"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--max-history-kib", binary=binary)
        return []
    return ["--max-history-kib", str(limits.get("max_history_kib", _MAX_HISTORY_KIB))]


# `--effort` ("ne kadar düşünsün"; Evren'e üst düzey `reasoning_effort` olarak gider). Filo bugüne dek bayrağı HİÇ
# geçirmedi ve ölçülen en pahalı seçenek tam da buydu (unified-cli `bench/token-economy/README.md`, 2026-10-17,
# kod incelemesi görevi, ayar başına TEK koşu, deepseek-v4-flash): bayraksız 205K kota / 91K akıl yürütme tokeni /
# 716 sn; low 87K / 25K / 118 sn; medium 74K / 34K / 196 sn; high 105K / 32K / 174 sn. Kalite karşılaştırması
# YAPILMADI (cevap boyutları 8,4K / 4,3K / 4,4K / 18K karakter), bu yüzden yeni ayar/arayüz yok: panelde seçili
# effort ön ayarı (medium/high) aynı adla geçer, `ucli_limits.reasoning_effort` = `off` bugünkü davranışa tek
# ayarla döndürür. `_EFFORT_LIMITS`e BİLEREK girmedi (`_REQUEST_TIMEOUT_SECS`le aynı sebep: effort adı çalışan komut
# satırından dört sayıyla geri okunur). Model başına destek ayrıca denetlenir, bkz. `reasoning_effort_for`.
def _effort_args(binary: str, model: Optional[str], preset: str, session_name: str = "") -> List[str]:
    """`--effort` (bkz. üstteki not). `_timeout_args`le AYNI sebepten YALNIZ ikili bayrağı tanıyorsa eklenir (eski
    ikili 'unexpected argument' ile patlardı) ve YALNIZ model alanı kabul ediyorsa (HTTP 400 riski); atlanan her
    durum günlüğe yazılır, o oturum bugünkü gibi bayraksız açılır. `off` ayarı sessiz atlar."""
    mode = ucli_reasoning_mode()
    if mode == "off" or not model:
        return []
    if not binary_supports_flag(binary, "--effort"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--effort", binary=binary)
        return []
    level = preset if mode == "auto" else mode
    value = reasoning_effort_for(model, level)
    if value is None:
        diag_log("ucli_effort_skipped", name=session_name, model=model, level=level)
        return []
    return ["--effort", value]


def _set_flag_value(argv: List[str], flag: str, value: str) -> List[str]:
    """`flag VALUE` çiftini DEĞİŞTİR (yoksa ekle): clap yinelenen bayrakta ölür (`--endpoint` argv'de zaten var)."""
    out = list(argv)
    if flag in out:
        i = out.index(flag)
        if i + 1 < len(out):
            out[i + 1] = value
            return out
        out.pop(i)
    return out + [flag, value]


def _service_key_file(service: str) -> str:
    """Hizmet anahtarının yazılıp okunduğu dosya. Ortak dosya salt okunursa (`paths.shared_write_allowed`: ikinci/deneme
    örnek) aynı adla `CLAUDEOPS_DIR` altında: deneme anahtarı canlınınkini ezmez (TBD#417 S6)."""
    path = ucli_key_file(service)
    if shared_write_allowed(path):
        return path
    return os.path.join(paths.CLAUDEOPS_DIR, os.path.basename(path))


_INSTRUCTIONS_MAX_BYTES = 40960   # ucli `--instructions` dosya başına sınırı (40 KiB)


def _instructions_too_big(cwd: str) -> bool:
    """cwd'deki AGENTS.md/CLAUDE.md'den biri ucli'nin 40 KiB sınırını aşıyorsa True (`--instructions-auto` atlanır)."""
    for name in ("AGENTS.md", "CLAUDE.md"):
        try:
            if cwd and os.path.getsize(os.path.join(cwd, name)) > _INSTRUCTIONS_MAX_BYTES:
                return True
        except OSError:
            continue
    return False


def instructions_check(cwd: str) -> Dict[str, Any]:
    """Salt-okur: cwd'deki AGENTS.md/CLAUDE.md boyutları (içerik OKUNMAZ). cwd mutlak, var olan dizin değilse boş liste.
    Dosya symlink ise çözülen yol cwd dışına çıkıyorsa atlanır."""
    res: Dict[str, Any] = {"limit": _INSTRUCTIONS_MAX_BYTES, "files": []}
    if not cwd or not os.path.isabs(cwd) or "\0" in cwd:
        return res
    try:
        root = os.path.realpath(cwd)
        if not os.path.isdir(root):
            return res
        for name in ("AGENTS.md", "CLAUDE.md"):
            real = os.path.realpath(os.path.join(root, name))
            if os.path.dirname(real) != root or not os.path.isfile(real):
                continue
            n = os.path.getsize(real)
            res["files"].append({"name": name, "bytes": n, "over": n > _INSTRUCTIONS_MAX_BYTES})
    except OSError:
        pass
    return res


def _claude_service_flags(argv: List[str], session_name: str, cwd: str = "") -> List[str]:
    """Claude (Anthropic API) hizmetiyle açılan oturum için takım kullanımı bayrakları (sahip, 2026-11-01): günlük USD tavanı
    aşıldıysa REDDET; `--cache-ttl` (ayar, varsayılan 1h: insan hızında turlar arası 5 dk önbelleği soğutur), `--max-output-tokens`
    ayar `ucli_limits.max_output_tokens`, yoksa 16000 (4096'da uzun bir write_file araç argümanının ortasında kesiliyordu), `--usage-log` (dolar sayacı: `ucli_cost`),
    `--instructions-auto` (AGENTS.md/CLAUDE.md). Her bayrak YALNIZ ikili tanıyorsa eklenir, yoksa günlüğe yazılır."""
    with ucli_cost._one_read():      # kapının bütün adımları harcama günlüklerini birlikte, dosya başına bir kez okur
        if ucli_cost.cap_exceeded():
            st = ucli_cost.state(use_cache=False)
            raise ucli_cost.DailyCapExceeded(st['today_usd'], st['cap_usd'])
        ucli_cost.reserve(session_name)      # eşanlı başlatmalar: her biri kısa süreli pay ayırır (tavan aşılırsa DailyCapExceeded)
    binary = argv[0]
    cfg = ucli_cost_config()
    argv = _set_flag_value(argv, "--max-output-tokens", str(ucli_limit_overrides().get("max_output_tokens", 16000)))
    for flag, val in (("--cache-ttl", cfg["cache_ttl"]), ("--usage-log", None), ("--instructions-auto", "")):
        if not binary_supports_flag(binary, flag):
            diag_log("ucli_flag_unsupported", name=session_name, flag=flag, binary=binary)
            continue
        if flag == "--instructions-auto" and _instructions_too_big(cwd):
            # ucli her talimat dosyasını 40 KiB ile sınırlar; büyükse oturum HEMEN ölür (claudeops AGENTS.md 30 KB'tı)
            diag_log("ucli_instructions_skipped", name=session_name, cwd=cwd, limit=_INSTRUCTIONS_MAX_BYTES)
            continue
        if flag == "--usage-log":
            usage_log = ucli_cost.log_path(session_name)
            if not preview.active():
                os.makedirs(os.path.dirname(usage_log), mode=0o700, exist_ok=True)
            argv = _set_flag_value(argv, flag, usage_log)
        elif val == "":
            if flag not in argv:
                argv = argv + [flag]
        else:
            argv = _set_flag_value(argv, flag, val)
    return argv


# ucli'de YERLEŞİK fiyatı olan modeller (unified-cli `usage.rs` `Price::builtin`). Fiyatı olmayan modelde (`--price` de yoksa)
# ucli USD tavanı bayraklarını HATA ile reddeder (oturum açılmaz).
_PRICED_MODELS = frozenset({"claude-opus-5-5", "claude-sonnet-5-5"})

def _claudeops_price(model: str) -> str:
    """ucli'nin bilmediği Claude modeli için `--price` (`IN,OUT,CACHE_READ,CACHE_WRITE`, USD/milyon token), claudeops tablosundan;
    fiyat bilinmiyorsa "". Dilimli modelde (Haiku 5.5) EN PAHALI dilim: ucli tek fiyat alır, USD tavanı eksik saymasın."""
    from ..review import ANTHROPIC_PRICES, HAIKU_LONG_PRICE
    key = model[len("claude-"):] if model.startswith("claude-") else ""
    row = HAIKU_LONG_PRICE if key == "haiku-5-5" else ANTHROPIC_PRICES.get(key)
    return ",".join(f"{v:g}" for v in row) if row else ""


def _argv_model(argv: List[str]) -> str:
    return argv[argv.index("--model") + 1] if "--model" in argv and argv.index("--model") + 1 < len(argv) else ""


def _has_price(argv: List[str]) -> bool:
    return "--price" in argv or _argv_model(argv) in _PRICED_MODELS


def _with_price(argv: List[str], price: str, service: str, session_name: str = "") -> List[str]:
    """Fiyat: açık `price` seçeneği, yoksa (yalnız claude hizmetinde) claudeops tablosu; ikili `--price` tanımıyorsa eklenmez."""
    if not price and service == "claude" and _argv_model(argv) not in _PRICED_MODELS:
        price = _claudeops_price(_argv_model(argv))
    if not price:
        return argv
    if not binary_supports_flag(argv[0], "--price"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--price", binary=argv[0])
        return argv
    return _set_flag_value(argv, "--price", price)


def _effective_session_cap(service: str, explicit: Any) -> float:
    """Evren (ücretsiz, fiyatsız) hizmette varsayılan tavan eklenmez; açıkça verilen tavan fiyat ister."""
    return float(explicit or 0) or (0.0 if service in ("", "evren") else _default_session_cap())


def _unpriced_cap_reason(argv: List[str]) -> str:
    """Oturum USD tavanı verilecek açılışın ret nedeni ("" = ret yok). ucli bu halde "needs a price for this model" ile hemen
    çıkar (panel yalnız "proc görünmedi" görürdü); tavanı sessizce düşürmek yerine nedeniyle reddedilir."""
    model = _argv_model(argv)
    if not binary_supports_flag(argv[0], "--max-session-usd") or not model or _has_price(argv):
        return ""
    return (f"{model}: ucli bu modelin fiyatını bilmiyor, oturum USD tavanı uygulanamaz. "
            "Başlatma seçeneğinde price (IN,OUT) verin, fiyatı bilinen bir model seçin ya da tavanı 0 yapın.")


def session_cap_refusal(service: str, model: str) -> str:
    """Seçeneğinde yalnız hizmet taşıyan açılış (alt ajan) oturum tavanı yüzünden reddedilir mi: neden, yoksa "". Salt okunur
    (anahtar dosyası, günlük pay ayırma yok); çok kullanıcı kancasının eklediği tavan hesaba katılmaz."""
    if not _effective_session_cap(service, None):
        return ""
    return _unpriced_cap_reason(_with_price([resolve_binary(), "chat", "--model", model], "", service))


def _default_session_cap() -> float:
    """Kayıtta `max_session_usd` yoksa ayardaki varsayılan oturum tavanı (`ucli_max_session_usd`, boş = 8, 0 = yok)."""
    try:
        from ..ucli_session_opts import default_max_session_usd
        return default_max_session_usd()
    except Exception:
        return 0.0


def _max_cost_args(argv: List[str], usd: float, session_name: str = "") -> List[str]:
    """`--max-cost-usd USD` (tur başına tahmini USD tavanı; aşılınca tur toparlanır). YALNIZ ikili bayrağı tanıyorsa ve
    modelin fiyatı (yerleşik ya da argv'de `--price`) varsa; aksi halde argv değişmez, günlüğe yazılır."""
    binary = argv[0]
    model = _argv_model(argv)
    if not binary_supports_flag(binary, "--max-cost-usd"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--max-cost-usd", binary=binary)
        return argv
    if not _has_price(argv):
        diag_log("ucli_max_cost_skipped", name=session_name, model=model, reason="no price")
        return argv
    return _set_flag_value(argv, "--max-cost-usd", f"{usd:g}")


# ucli `mcp add` sunucu adı kuralı: 1-24 ASCII harf/rakam/alt çizgi (`cops-steward` -> `cops_steward`).
_MCP_NAME_BAD = re.compile(r"[^A-Za-z0-9_]")
_MCP_TOOL_RE = re.compile(r"^[A-Za-z0-9_.-]{1,64}$")
_MCP_ADD_TIMEOUT = 20


def mcp_server_name(spec_name: str) -> str:
    return (_MCP_NAME_BAD.sub("_", spec_name or "") or "mcp")[:24]


def mcp_add_argv(binary: str, cwd: str, spec: McpServerSpec) -> List[str]:
    """`ucli --root CWD mcp add NAME --command CMD --allow-tool T... -- ARGS...` (kayıt `CWD/.ucli/mcp.json`'a yazılır;
    sunucuyu BAŞLATMAZ). Kimlik bilgisi YOK: sunucu (mcp-steward) panel token'ını kendi dosyasından okur."""
    argv = [binary, "--root", cwd, "mcp", "add", mcp_server_name(spec.name), "--command", spec.command]
    for t in spec.allowed_tools:
        argv += ["--allow-tool", t]
    return argv + ["--", *[str(a) for a in spec.args]]


def register_mcp(binary: str, cwd: str, spec: McpServerSpec, session_name: str = "") -> bool:
    """`spec`'i oturum kökünün `.ucli/mcp.json`'una kaydet. Dosya her açılışta YENİDEN yazılır: eskisi silinir, sonra
    `mcp add` (ucli, dosya YOKKEN eklenen kaydı kendisi onaylar: `trusted-mcp` özeti; onaylanmamış/başkasının yazdığı bir
    dosyayı biz `mcp trust` ile ONAYLAMAYIZ). Bu kök claudeops'a ait olmalı (beyin çalışma alanı): orada elle eklenmiş
    başka sunucu kaydı silinir. Başarı = True; her hata günlüğe yazılır, False döner (çağıran `--with-mcp` eklemez)."""
    path = os.path.join(cwd, ".ucli", "mcp.json")
    try:
        if os.path.islink(os.path.join(cwd, ".ucli")):
            diag_log("ucli_mcp_register_failed", name=session_name, cwd=cwd, error=".ucli is a symlink")
            return False
        if preview.active():      # kayıt silinmez/yazılmaz, `mcp add` koşmaz; komut satırı başarılı kayıttaki gibi
            return True
        if os.path.lexists(path):
            os.unlink(path)         # symlink'se hedefi değil bağlantının kendisi silinir
    except OSError as e:
        diag_log("ucli_mcp_register_failed", name=session_name, cwd=cwd, error=repr(e))
        return False
    try:
        r = _run_grouped(mcp_add_argv(binary, cwd, spec), stdin=subprocess.DEVNULL, capture_output=True, text=True,
                         errors="replace", timeout=_MCP_ADD_TIMEOUT, cwd=cwd)
    except (OSError, subprocess.SubprocessError) as e:
        diag_log("ucli_mcp_register_failed", name=session_name, cwd=cwd, error=repr(e))
        return False
    if "\ufffd" in (r.stdout or "") + (r.stderr or ""):     # sonucu çıkış kodu belirler; bozuk çıktı yalnız bildirilir
        diag_log("ucli_mcp_output_not_utf8", name=session_name, cwd=cwd)
    if r.returncode != 0:
        diag_log("ucli_mcp_register_failed", name=session_name, cwd=cwd, rc=r.returncode,
                 error=(r.stderr or r.stdout or "")[-300:])
        return False
    diag_log("ucli_mcp_registered", name=session_name, cwd=cwd, server=mcp_server_name(spec.name),
             tools=len(spec.allowed_tools))
    return True


def _apply_cli_opts(argv: List[str], opts: Dict[str, Any], session_name: str = "", cwd: str = "", effort: str = "") -> Tuple[List[str], str]:
    """Temiz `cli_opts` -> (yeni argv, anahtar env öneki). Hizmet seçilmiş ve anahtarı YOKSA `ValueError` (spawn REDDEDİLİR:
    yanlış hizmete/anahtarsız açmak sessizce başka modele düşmekten kötü). Her bayrak `binary_supports_flag` kapılı;
    `exec` bayrakları tanınmıyorsa ValueError (yarım güvenlik bayrağı uygulanmaz)."""
    binary = argv[0]
    env_prefix = ""
    service = opts.get("service") or ""
    if service and service != "evren":
        wire, ep, env_name = _services()[service]
        key = byok_env_for("ucli").get(env_name, "").strip()
        if not key:
            # Anahtar ayardan kaldırılmış: eski açılışın yazdığı dosya diskte kalmasın (sahip, TBD#451 (a)). Yalnız bu
            # tanımlı hizmetin bu örneğin yazdığı dosyası; bağlantının kendisi silinir, hata yutulur.
            if not preview.active():
                try:
                    os.remove(_service_key_file(service))
                except OSError:
                    pass
            raise ValueError(f"{service}: anahtar yok (Model anahtarları panelinden gir: {env_name})")
        if wire and not binary_supports_flag(binary, "--provider"):
            raise ValueError("ucli ikilisi --provider bayrağını tanımıyor")
        path = _service_key_file(service)
        if not preview.active():
            fd = _open_private_target(path)   # symlink'i izleyip başka yere yazmasın
            os.fchmod(fd, 0o600)
            with os.fdopen(fd, "w") as f:
                f.write(key)
        argv = _set_flag_value(argv, "--endpoint", ep)
        argv = _set_flag_value(argv, "--api-key-env", env_name)
        if wire:
            argv = _set_flag_value(argv, "--provider", wire)
        # Evren kataloğuna bağlı `--effort` başka hizmette anlamsız (HTTP 400 riski): o hizmette atla.
        if "--effort" in argv:
            i = argv.index("--effort")
            del argv[i:i + 2]
        # Hizmetin kendi modele-bağlı effort tablosu (Ayarlar): panelde seçilen effort o modelde GEÇERLİYSE geçer, değilse atlanır.
        if "--model" in argv and argv.index("--model") + 1 < len(argv):
            levels = effort_levels_for(service, argv[argv.index("--model") + 1])
            if levels and effort in levels and binary_supports_flag(binary, "--effort"):
                argv = argv + ["--effort", effort]
        env_prefix = f'{env_name}="$(cat {shlex.quote(path)})"'
        if service == "claude":
            argv = _claude_service_flags(argv, session_name, cwd)
    if "--usage-log" not in argv:       # Claude hizmeti kendi günlüğünü yukarıda ekledi; öteki TÜM açılışlar (Evren dahil) ayrı dizine yazar
        if binary_supports_flag(argv[0], "--usage-log"):
            try:
                usage_log = ucli_cost.other_log_path(session_name)
                if not preview.active():
                    os.makedirs(os.path.dirname(usage_log), mode=0o700, exist_ok=True)
                argv = _set_flag_value(argv, "--usage-log", usage_log)
            except OSError as e:
                diag_log("ucli_usage_log_dir_failed", name=session_name, error=str(e)[:120])
        else:
            diag_log("ucli_flag_unsupported", name=session_name, flag="--usage-log", binary=argv[0])
    # Fiyat, tavanlardan ÖNCE: açık `price` seçeneği, yoksa (yalnız claude hizmetinde) claudeops tablosu.
    argv = _with_price(argv, str(opts.get("price") or ""), service, session_name)
    if opts.get("max_cost_usd"):
        argv = _max_cost_args(argv, float(opts["max_cost_usd"]), session_name)
    sess_cap = _effective_session_cap(service, opts.get("max_session_usd"))
    if sess_cap:
        binary = argv[0]
        if binary_supports_flag(binary, "--max-session-usd"):
            reason = _unpriced_cap_reason(argv)
            if reason:
                raise ValueError(reason)
            argv = _set_flag_value(argv, "--max-session-usd", f"{sess_cap:g}")
        else:
            diag_log("ucli_flag_unsupported", name=session_name, flag="--max-session-usd", binary=binary)
    for key, flag in (("git_commit", "--allow-git-commit"), ("git_push", "--allow-git-push")):
        if opts.get(key):
            if not binary_supports_flag(binary, flag):
                diag_log("ucli_flag_unsupported", name=session_name, flag=flag, binary=binary)
                raise ValueError(f"ucli ikilisi {flag} bayrağını tanımıyor (git izni yarım uygulanmaz)")
            if flag not in argv:
                argv = argv + [flag]
    for key, flag in (("max_prompt_tokens", "--max-prompt-tokens"), ("max_repeated_calls", "--max-repeated-calls"),
                      ("max_consecutive_failures", "--max-consecutive-failures"),
                      ("max_continuation_steps", "--max-continuation-steps"), ("exec_per_script", "--exec-per-script"),
                      ("no_prompt_cache", "--no-prompt-cache"), ("show_usage", "--show-usage"), ("checkpoint", "--checkpoint"),
                      ("instructions_user", "--instructions-user"), ("instructions_max_kib", "--instructions-max-kib")):
        val = opts.get(key)
        if not val:
            continue
        if not binary_supports_flag(binary, flag):
            # Sınır/ayar bayrağı: sessizce düşer (yalnız not), oturum açılır; güvenlik izni değildir.
            diag_log("ucli_flag_unsupported", name=session_name, flag=flag, binary=binary)
            continue
        if isinstance(val, bool):
            if flag not in argv:
                argv = argv + [flag]
        else:
            argv = _set_flag_value(argv, flag, str(val))
    ste = opts.get("search_token_env")
    if ste:
        # Yalnız ad gider (değer ucli'nin kendi ortamından okunur). Arama arka ucu (--search-url) yoksa anlamsız: atla.
        if "--search-url" not in argv:
            diag_log("ucli_flag_skipped", name=session_name, flag="--search-token-env", reason="no --search-url")
        elif not binary_supports_flag(binary, "--search-token-env"):
            diag_log("ucli_flag_unsupported", name=session_name, flag="--search-token-env", binary=binary)
        else:
            argv = _set_flag_value(argv, "--search-token-env", str(ste))
    for key, flag in (("allow_image", "--allow-image"), ("allow_scholar", "--allow-scholar")):
        if opts.get(key):
            if not binary_supports_flag(binary, flag):
                diag_log("ucli_flag_unsupported", name=session_name, flag=flag, binary=binary)
                raise ValueError(f"ucli ikilisi {flag} bayrağını tanımıyor (yetenek izni yarım uygulanmaz)")
            if flag not in argv:
                argv = argv + [flag]
    if opts.get("approval_dir"):
        # approval_dir TEK ATIMLIK işe özgüdür (`ucli_client.ucli_chat_once(approval_run_key=...)`); REPL oturumunda anlamsız, sessizce yok sayılmaz.
        raise ValueError("approval_dir REPL oturumunda kullanılamaz (REPL için ask_dir)")
    if opts.get("ask_dir"):
        # Sorular/onaylar terminal yerine `<CLAUDEOPS_DIR>/ucli_ask/<oturum>` dosyalarına gider; panel cevaplar (varsayılan KAPALI).
        if not session_name:
            raise ValueError("ask_dir için oturum adı gerekli")
        if not binary_supports_flag(binary, "--ask-dir"):
            diag_log("ucli_flag_unsupported", name=session_name, flag="--ask-dir", binary=binary)
            raise ValueError("ucli ikilisi --ask-dir bayrağını tanımıyor (soru kanalı yarım uygulanmaz)")
        from .. import ucli_ask
        argv = _set_flag_value(argv, "--ask-dir", ucli_ask.dir_for(session_name, create=not preview.active()))
    if opts.get("exec_cmds"):
        names, err = expand_exec_cmds(opts["exec_cmds"], path_executables())
        if err:
            raise ValueError(err)
        opts = {**opts, "exec_cmds": names}
    ex = exec_flags(opts)
    if opts.get("accept_risk") and any(g in BROAD_GLOBS for g in opts.get("exec_own_glob") or []):
        diag_log("ucli_grant", name=session_name, globs=[g for g in opts["exec_own_glob"] if g in BROAD_GLOBS], accept_risk=True)
    if ex:
        for flag in ("--allow-exec", "--allow-exec-cmd") + (("--allow-exec-own-glob",) if opts.get("exec_own_glob") else ()) \
                + (("--exec-bind-ro",) if (opts.get("exec_bind_ro") or opts.get("exec_toolchain")) else ()) \
                + (("--exec-env", "--exec-memory-mib", "--exec-max-tasks") if opts.get("exec_toolchain") else ()) \
                + (("--exec-timeout-secs",) if opts.get("exec_timeout") else ()):
            if not binary_supports_flag(binary, flag):
                diag_log("ucli_flag_unsupported", name=session_name, flag=flag, binary=binary)
                raise ValueError(f"ucli ikilisi {flag} bayrağını tanımıyor (exec izni yarım uygulanmaz)")
        argv = argv + ex
        if opts.get("exec_write"):          # yazma izni (varsayılan KAPALI): ucli'nin dosya yazma katmanı; --allow-create ile birlikte olmaz
            if "--allow-edit" not in argv:
                if not binary_supports_flag(binary, "--allow-edit"):
                    raise ValueError("ucli ikilisi --allow-edit bayrağını tanımıyor (yazma izni yarım uygulanmaz)")
                argv = [a for a in argv if a != "--allow-create"] + ["--allow-edit"]
        for key, flag in (("ask_edit", "--ask-edit"),):
            if opts.get(key):
                if not binary_supports_flag(binary, flag):
                    diag_log("ucli_flag_unsupported", name=session_name, flag=flag, binary=binary)
                    raise ValueError(f"ucli ikilisi {flag} bayrağını tanımıyor (izin yarım uygulanmaz)")
                if flag not in argv:
                    argv = argv + [flag]
    uc = opts.get("ucli_checks")
    if uc:
        # run_checks (docs/ucli-run-checks-design.md 4.2): güvenlik izni, tanımayan ikilide RED (sessiz düşme yok).
        from .. import ucli_checks
        if not session_name:
            raise ValueError("ucli_checks için oturum adı gerekli")
        for flag in ("--allow-checks", "--checks-max", "--checks-file") + (("--checks-accept-risk",) if uc.get("accept_risk") else ()):
            if not binary_supports_flag(binary, flag):
                diag_log("ucli_flag_unsupported", name=session_name, flag=flag, binary=binary)
                raise ValueError(f"ucli ikilisi {flag} bayrağını tanımıyor (kontrol izni yarım uygulanmaz)")
        for flag, val in (("--allow-checks", uc["mode"]), ("--checks-max", uc["max"])):
            known = binary_flag_values(binary, flag)
            if known and val not in known:       # C4: gerçek ikili (U5 öncesi) yalnız restricted kabul ediyor; spawn anında 'invalid value' yerine net hata
                raise ValueError(f"ucli ikilisi {flag} için '{val}' değerini tanımıyor (bilinenler: {', '.join(known)})")
        if "--state-dir" not in argv:
            raise ValueError("ucli_checks için state-dir gerekli (ikili --state-dir'i tanımıyor ya da oturumun geçmişi eski dizinde)")
        reg, err = ucli_checks.load_registry("")
        if err:
            raise ValueError(err)
        argv = _set_flag_value(argv, "--allow-checks", uc["mode"])
        argv = _set_flag_value(argv, "--checks-max", uc["max"])
        argv = _set_flag_value(argv, "--checks-file", ucli_checks.registry_path(""))
        if uc.get("accept_risk") and "--checks-accept-risk" not in argv:
            argv = argv + ["--checks-accept-risk"]
        if "full" in (uc["mode"], uc["max"]):
            diag_log("ucli_grant", name=session_name, checks="full", accept_risk=True)
    if opts.get("ask_edit") and not ex:
        # exec katmanı yok (ör. alt ajan çocuğu): yazma izni permission_mode'dan gelen `--allow-edit`tir; yoksa onay anlamsız, atla.
        if "--allow-edit" not in argv:
            diag_log("ucli_flag_skipped", name=session_name, flag="--ask-edit", reason="no --allow-edit")
        elif not binary_supports_flag(binary, "--ask-edit"):
            diag_log("ucli_flag_unsupported", name=session_name, flag="--ask-edit", binary=binary)
            raise ValueError("ucli ikilisi --ask-edit bayrağını tanımıyor (izin yarım uygulanmaz)")
        elif "--ask-edit" not in argv:
            argv = argv + ["--ask-edit"]
    return argv, env_prefix


def _agent_setup(binary: str, session_name: str) -> Tuple[List[str], List[str]]:
    """Alt ajan desteği (unified-cli `--allow-agents`, sahip 2026-11-04): (ek argv, ek env atamaları). YALNIZ şu hâlde dolu:
    ayar `ucli_agents` kapalı değil, oturum adı var ve ÇOCUK değil (derinlik 1: `<üst>_aj<N>` ajan token'ı almaz), panelin
    portu biliniyor ve ikili `--allow-agents`'i tanıyor. Oturuma özel token `ucli_agents.issue_token` ile üretilir; env'e
    `UCLI_AGENT_TOKEN="$(cat <0600 dosya>)"` olarak girer (argv'ye ve loga GİRMEZ, `ps`/tmux komut satırında görünmez).
    Token dosyası yazılamazsa oturum ajansız açılır (günlüğe yazılır), spawn kırılmaz."""
    if not session_name or not ucli_agents.enabled() or ucli_agents.is_child_name(session_name):
        return [], []
    url = ucli_agents.panel_url()
    if not url:
        return [], []
    if not binary_supports_flag(binary, "--allow-agents"):
        diag_log("ucli_flag_unsupported", name=session_name, flag="--allow-agents", binary=binary)
        return [], []
    try:
        path = ucli_agents.issue_token(session_name)
    except (OSError, ValueError) as e:
        diag_log("ucli_agents_token_failed", name=session_name, error=e.__class__.__name__)
        return [], []
    return ["--allow-agents"], [f"UCLI_AGENT_URL={shlex.quote(url)}", f'UCLI_AGENT_TOKEN="$(cat {shlex.quote(path)})"']


class UcliProvider(CliProvider):
    name = "ucli"

    def prepare_input(self, text: str) -> str:
        """ucli çok satırlı girdide her satırı AYRI komut/tur sayar: tek satıra indir
        (satır sonları ve sekmeler boşluğa, boş satırlar atılır; tüm boşluklar tek boşluk, KESME YOK).
        Sekme tek satırda bile Tab tamamlamayı tetikleyebilir. Geriye hiçbir şey kalmıyorsa metin AYNEN döner (boş
        metne inerse yalın Enter olurdu; `tmux_send_keys` onu reddeder)."""
        if not isinstance(text, str) or ("\n" not in text and "\r" not in text and "\t" not in text):
            return text
        return " ".join(text.split()) or text

    def has_conversation(self) -> bool:
        return True  # gerçek bir sohbet: .ucli/chat/NAME.jsonl geçmişi tutuyor

    def wants_handover_wrapup(self) -> bool:
        return False  # TBD#50: ucli geçmişi kendi tutuyor; wrap-up + kill/resume gereksiz

    def resolve_resume_id(self, cwd: str, in_use: FrozenSet[str] = frozenset(),
                          session_name: str = "") -> Optional[str]:
        return None  # "resume" zaten --session NAME'in kendisi, ayrı id yok

    accepts_cli_opts = True
    mcp_needs_cwd = True

    def validate_cli_opts(self, raw):
        return validate_start_opts(raw)

    def mcp_launch_args(self, spec: McpServerSpec, cwd: str = "") -> List[str]:
        """ucli'nin çağrı-başına MCP yolu: sunucu oturum kökünün `.ucli/mcp.json`'una `mcp add` ile kaydedilir (izinli
        araçlar `spec.allowed_tools`), oturum `chat --with-mcp` ile açılır (yalnız izinli araçlar modele görünür; ad
        `<sunucu>__<araç>`). İkili `--with-mcp`i tanımıyorsa, izin listesi boşsa, kök yoksa ya da kayıt başarısızsa []
        (oturum MCP'siz açılır) ve günlüğe yazılır."""
        try:
            binary = resolve_binary()
        except Exception as e:      # ikili yoksa spawn zaten build_inner_command'da net hatayla düşer
            diag_log("ucli_mcp_skipped", server=spec.name, reason=repr(e))
            return []
        if not binary_supports_flag(binary, "--with-mcp"):
            diag_log("ucli_flag_unsupported", flag="--with-mcp", binary=binary)
            return []
        tools = [str(t) for t in spec.allowed_tools if _MCP_TOOL_RE.fullmatch(str(t))]
        if not tools:
            diag_log("ucli_mcp_skipped", server=spec.name, reason="no allowed tools")
            return []
        if not cwd or not os.path.isabs(cwd) or not os.path.isdir(cwd):
            diag_log("ucli_mcp_skipped", server=spec.name, reason="no workspace", cwd=cwd)
            return []
        clean = McpServerSpec(name=spec.name, command=spec.command, args=tuple(spec.args), allowed_tools=tuple(tools))
        return ["--with-mcp"] if register_mcp(binary, cwd, clean) else []

    def build_inner_command(self, cwd, model, permission_mode, effort,
                             resume_id, prompt, session_name, extra_args: Sequence[str] = (),
                             cli_opts: Optional[Dict[str, Any]] = None) -> str:
        # resume_id/prompt ucli'de anlamsız — yok sayılır; extra_args'tan
        # YALNIZ `--with-mcp` alınır (bkz. mcp_launch_args). effort → --max-steps + --max-context-kib +
        # --max-tool-calls, bkz. _EFFORT_LIMITS'in yorumu; tanınmayan/boş bir
        # değer sessizce "medium"a düşer. Ayarlar > model'deki `ucli_limits`
        # override'ı (settings.ucli_limit_overrides(), TODO.md'nin ucli effort
        # maddesi, 2026-09-24) dolu olduğu alanlarda preset'in sayısının
        # YERİNE geçer — artık kullanıcı Python'a dokunmadan/servis restart
        # etmeden bu 3 sayıyı kendi ayarlayabiliyor.
        preset = effort if effort in _EFFORT_LIMITS else "medium"
        overrides = ucli_limit_overrides()
        limits = {**_EFFORT_LIMITS[preset], **overrides}
        binary = resolve_binary()
        # Bağlam tavanı (2026-11-04): ucli modelin `/models` kaydından türetebiliyorsa `--max-context-kib` VERİLMEZ
        # (sabit 256 KiB 1M'lik modeli erken kırpıyor, 16384 KiB 32K'lık modeli taşırıyordu; reviewer'daki aynı
        # düzeltme `7230867`). Ayarlar'da `ucli_limits.max_context_kib` açıkça doluysa ya da ikili eskiyse eski davranış.
        ctx = ["--max-context-kib", str(limits["max_context_kib"])] \
            if "max_context_kib" in overrides or not binary_derives_context(binary) else []
        argv = [
            binary, "--root", cwd, "chat", "--repl", "--endpoint", endpoint(),
            "--max-steps", str(limits["max_steps"]),
            *ctx,
            "--max-tool-calls", str(limits["max_tool_calls"]),
            "--max-output-tokens", str(limits["max_output_tokens"]),
            "--pretty",
        ]
        if session_name:
            # --status-file: 2026-10-04'te ucli --help'te fark edildi, "e.g.
            # claudeops" diyen kendi docstring'i TAM BU okuma için eklenmiş
            # (.ucli/chat/{session}.status.json, bkz. live_busy()). --session
            # olmadan anlamsız (ucli kendi --help'i "meaningful only with
            # --repl and --session NAME" diyor) — bu yüzden onunla aynı dalda.
            argv += ["--session", session_name, "--status-file"]
        if model:
            argv += ["--model", model]
        if permission_mode == _ALLOW_EDIT:
            argv.append("--allow-edit")
        elif permission_mode == _ALLOW_CREATE:
            if binary_supports_flag(argv[0], "--allow-create"):
                argv.append("--allow-create")
            else:   # tanımayan eski ikili 'unexpected argument' ile patlardı: salt-okunur aç, günlüğe yaz
                diag_log("ucli_flag_unsupported", name=session_name, flag="--allow-create", binary=argv[0])
        argv += _web_args(argv[0], session_name)
        argv += _script_args(argv[0], session_name)
        argv += _timeout_args(argv[0], limits, session_name)
        argv += _history_args(argv[0], limits, session_name)
        argv += _effort_args(argv[0], model, preset, session_name)
        argv += _stream_args(argv[0], session_name)
        argv += _reasoning_display_args(argv[0], session_name)
        argv += _metrics_file_args(argv[0], session_name)
        argv += _interactive_args(argv[0], session_name)
        argv += _state_dir_args(argv[0], cwd, session_name, force=bool(cli_opts and cli_opts.get("ucli_checks")))
        if "--with-mcp" in extra_args:      # yalnız `mcp_launch_args`ın (kayıt başarılıysa) verdiği bayrak; başka extra_args yok sayılır
            argv.append("--with-mcp")
        service_env = ""
        if cli_opts:
            argv, service_env = _apply_cli_opts(argv, cli_opts, session_name, cwd, effort)
        if ucli_agents.is_child_name(session_name):     # alt ajan üstün web/betik yetkisini aşamaz (kayıt yoksa: hiçbiri)
            argv = ucli_agents.limit_to_caps(argv, (ucli_agents.get_child(session_name) or {}).get("parent_caps"))
        agent_args, agent_env = _agent_setup(argv[0], session_name)
        argv += agent_args
        inner =" ".join(shlex.quote(a) for a in argv)
        agent_prefix = (" ".join(agent_env) + " ") if agent_env else ""
        if service_env:
            # Hizmet anahtarı (Claude/Grok/OpenRouter): argv'ye GİRMEZ, 600'lük dosyadan env'e (Evren yoluyla aynı desen).
            wrapped = f'{service_env} {agent_prefix}exec {inner}'
            return "sh -c " + shlex.quote(wrapped)
        if _sync_api_key_file():
            # Anahtarı argv'ye GÖMMÜYORUZ — bu makine çok-kullanıcılı, `ps aux`
            # komut satırını HERKESE gösterir (CLAUDE.md'nin uyardığı sınıf).
            # `exec`'ten ÖNCE dosyayı okuyup env'e koyan bir `sh -c` sarmalıyor:
            # anahtar SADECE ucli process'inin (argv'de DEĞİL) ortamında kalır,
            # `exec` sh'yi ucli ile DEĞİŞTİRDİĞİ için (aynı PROC_TAG deseni,
            # bkz. shell_provider.py) discovery'nin gördüğü argv de temiz kalır.
            wrapped = f'UCLI_API_KEY="$(cat {shlex.quote(_API_KEY_FILE)})" {agent_prefix}exec {inner}'
            return "sh -c " + shlex.quote(wrapped)
        if agent_prefix:
            return "sh -c " + shlex.quote(f'{agent_prefix}exec {inner}')
        return inner

    def oneshot(self, prompt: str, model: Optional[str], cwd: str, timeout: float = 120.0) -> Optional[str]:
        # argv ile ifade edilemez (anahtar argv'ye girmez, `ucli_client` env'e koyar): `oneshot_argv` None kalır.
        # Evren uç noktası + BYOK anahtarı spawn ile AYNI kaynaktan (`byok.ucli.UCLI_API_KEY`, yoksa anahtar dosyası).
        key = byok_env_for("ucli").get("UCLI_API_KEY", "").strip() or None
        bad_key = ""
        if key is None:
            if os.path.exists(_API_KEY_FILE) and not (os.path.isfile(_API_KEY_FILE) or os.path.isdir(_API_KEY_FILE)):
                bad_key = "normal dosya değil"      # FIFO/aygıt: açmak bloklar
            else:
                try:
                    with open(_API_KEY_FILE, encoding="utf-8") as f:
                        key = f.read().strip() or None
                except (FileNotFoundError, NotADirectoryError, IsADirectoryError):
                    key = None
                except OSError:             # var ama açılamıyor (izin): "yok" sayılıp miras ortam anahtarıyla sürülmez
                    bad_key = "açılamadı"
                except UnicodeDecodeError:
                    bad_key = "UTF-8 değil"
        if bad_key:     # `except` dışında: istisna zinciri anahtar baytlarını taşımasın
            raise OneshotError(f"ucli: anahtar dosyası okunamadı ({bad_key})")
        try:
            os.makedirs(cwd, exist_ok=True)
        except OSError as e:
            raise OneshotError(f"ucli: çalışma dizini açılamadı: {e}") from e
        try:
            res = ucli_chat_once(cwd, prompt, model=(model or None), endpoint=endpoint(), api_key=key, timeout=timeout)
        except UcliError as e:
            raise OneshotError(f"ucli: {e}") from e
        text = str(res.get("answer") or "").strip()
        if not text:
            raise OneshotError("ucli: boş yanıt")
        return text

    def env_overrides(self, session_name: str) -> Dict[str, str]:
        # TBD 63 P-4 (sahip onayı): tokio işçi ipliği 1 (ölçüm: boşta 10 -> 3 iplik, PSS -0,11 MiB/örnek). Yalnız filo
        # oturumu (`chat --repl`); `serve http` bu sağlayıcıdan açılmaz. Komut satırı sözleşmesi (build_inner_command) değişmez.
        return {"TOKIO_WORKER_THREADS": "1"}

    def matches_proc(self, cmd: List[str]) -> bool:
        # PROC-07: filo oturumu HER ZAMAN `chat --repl` (`build_inner_command`); `--repl`siz ucli (io_providers tek atımlık
        # `chat --session X <prompt>`, reviewer koşuları) filo oturumu DEĞİL: keşfe girip `_stop`un hedefi olmasın
        return bool(cmd) and os.path.basename(cmd[0]) == "ucli" and "--repl" in cmd

    def _parse_session(self, cmd: List[str]) -> Optional[str]:
        for i, tok in enumerate(cmd):
            if tok == "--session" and i + 1 < len(cmd):
                return cmd[i + 1]
        return None

    def extract_name(self, proc: "psutil.Process", cmd: List[str]) -> Optional[str]:
        return self._parse_session(cmd)

    def extract_info(self, cmd: List[str], cwd: str = "", session_name: str = "") -> Dict[str, Optional[str]]:
        model = None
        parsed_limits: Dict[str, str] = {}
        flag_to_key = {
            "--max-steps": "max_steps",
            "--max-context-kib": "max_context_kib",
            "--max-tool-calls": "max_tool_calls",
            "--max-output-tokens": "max_output_tokens",
        }
        for i, tok in enumerate(cmd):
            if tok == "--model" and i + 1 < len(cmd):
                model = cmd[i + 1]
            elif tok in flag_to_key and i + 1 < len(cmd):
                parsed_limits[flag_to_key[tok]] = cmd[i + 1]
        permission_mode = (_ALLOW_EDIT if "--allow-edit" in cmd
                           else _ALLOW_CREATE if "--allow-create" in cmd else _READ_ONLY)
        # Ters eşleme: DÖRDÜNÜN BİRDEN eşleştiği preset'in adına dön — tek bir
        # bayrak artık yetmez (dört bağımsız bayrak var). Eşleşmezse (elle
        # değiştirilmiş/eski bir preset) None: bilinmeyen bir effort adı
        # UYDURMAKTANSA "bilinmiyor" göstermek daha doğru. 2026-10-16: dördüncü
        # alan (`--max-output-tokens`, 2026-09-28'de presetlere eklendi) burada
        # ayrıştırılmıyordu, bu yüzden hiçbir preset eşleşmiyor ve effort HEP None
        # çıkıyordu; `test_ucli_web.BuildInnerCommandTests.test_every_effort_preset_round_trips_
        # through_the_running_command` preset ile ayrıştırıcı birbirinden koparsa yakalar.
        # `--max-context-kib` 2026-11-04'ten beri İSTEĞE BAĞLI (ucli modelden türetiyorsa verilmez): yoksa öteki üç
        # sayı yeter; varsa (eski oturum / eski ikili) preset'in değeriyle eşleşmeli.
        effort = next(
            (name for name, lim in _EFFORT_LIMITS.items()
             if all(str(v) == parsed_limits.get(k) for k, v in lim.items()
                    if not (k == "max_context_kib" and k not in parsed_limits))),
            None,
        )
        # sid = session adının kendisi (yukarıdaki modül docstring'ine bkz.) —
        # full_history/last_exchange'in .ucli/chat/{sid}.jsonl'ı bulabilmesi için.
        return {"sid": self._parse_session(cmd), "model": model, "permission_mode": permission_mode, "effort": effort}

    def model_choices(self) -> List[str]:
        return _live_models()

    def default_permission_mode(self) -> str:
        # Sahip 25 Eyl + 22 Kas: panelden açılan ucli oturumları yazma izinli başlar; `read-only` seçilebilir kalır. Steward beyni,
        # diag ask ve stuck yeniden başlatma `permission_modes()[0]` (read-only) kullanır, bundan etkilenmez.
        return _ALLOW_EDIT

    def permission_modes(self) -> List[str]:
        return _PERMISSION_MODES

    def effort_levels(self) -> List[str]:
        return _EFFORT_LEVELS

    def full_history(self, cwd: str, sid: Optional[str]) -> Optional[List[Dict[str, str]]]:
        if not sid:
            return None
        return read_chat_history(cwd, sid)

    def last_message_role(self, cwd: str, sid: Optional[str]) -> Optional[str]:
        # Yarım yazılmış son satır varken rol BİLİNMİYOR: takılma tespiti öncekine bakıp oturumu yeniden açmasın.
        if sid and _read_turns(cwd, sid)[1]:
            return None
        return super().last_message_role(cwd, sid)

    def sid_for_stopped_session(self, cwd: str, session_name: str) -> Optional[str]:
        # sid = session adının kendisi (modül docstring'i, `extract_info`): durmuş bir ucli
        # session'ı sid'siz kalınca `full_history` None döner ve panel, ucli sohbeti
        # DESTEKLEDİĞİ halde "bu CLI için sohbet görünümü henüz yok" derdi.
        return session_name or None

    def live_busy(self, cwd: str, sid: Optional[str]) -> Optional[bool]:
        # waiting_for_stdin = idle (sıradaki prompt'u bekliyor); diğer üçü
        # (waiting_for_model/running_tool/waiting_for_user) "şu an bir turu
        # işliyor, yeni bir prompt enjekte etme" anlamında hepsi busy=True —
        # waiting_for_user (modelin kendi ask_user tool-call'ı, bkz. ucli'nin
        # status.rs'i) teknik olarak "insan girdisi bekliyor" olsa da
        # BEKLEDİĞİ şey sıradan bir chat mesajı değil o tool-call'ın cevabı,
        # panelin düz "mesaj gönder" kutusuyla karıştırılmamalı.
        if not sid:
            return None
        status = read_status_file(cwd, sid)
        if status is None:
            return None
        return status_is_busy(status)

    def background_work(self, pane_text: str, cwd: str, sid: Optional[str]) -> Optional[int]:
        """Durum dosyasındaki `background_tasks` (int >= 0): TAHMİN YOK. Alan yoksa/sayı değilse None (bilinmiyor). Bugünkü ucli
        arka plan yürütmesi taşımaz (araç çağrıları turu bloklar = `running_tool` = zaten meşgul); alan, ucli arka plan işi/alt ajan
        (unified-cli TODO K-3) kazanınca status.json'a eklenecek ve burası onu okur (ileriye uyumlu)."""
        if not sid:
            return None
        try:
            status = read_status_file(cwd, sid)
        except Exception:
            return None
        n = status.get("background_tasks") if status else None
        if not isinstance(n, int) or isinstance(n, bool) or n < 0:
            return None
        return n

    def live_tools(self, cwd: str, sid: Optional[str]) -> Optional[List[str]]:
        # Durum dosyasındaki `tools` (unified-cli): son görevde modele gönderilen adlar; ilk görevden önce null. Eski ikili,
        # null ya da bozuk şekil -> None.
        if not sid:
            return None
        try:
            status = read_status_file(cwd, sid)
        except Exception:
            return None
        names = status.get("tools") if status else None
        if not isinstance(names, list) or not all(isinstance(n, str) and n for n in names):
            return None
        return names

    def live_context(self, cwd: str, sid: Optional[str]) -> Optional[int]:
        # Durum dosyasındaki `context_bytes` (oturumun GÜNCEL bağlam boyutu, bayt) / 4 = kaba token tahmini. `usage.prompt_tokens`
        # süreç boyunca TOPLAM (her istekte bağlam yeniden sayılır) olduğundan güncel boyutu vermez: seçilmedi.
        # Alan yok/sayı değil/negatif -> None (bilinmiyor; satır yedeği devreye girer).
        if not sid:
            return None
        try:
            status = read_status_file(cwd, sid)
        except Exception:
            return None
        cb = status.get("context_bytes") if status else None
        if not isinstance(cb, int) or isinstance(cb, bool) or cb < 0:
            return None
        return cb // 4

    def live_usage(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, int]]:
        # Durum dosyasındaki `usage` (unified-cli 2026-10-16): SÜREÇ boyunca TÜM görevlerin toplamı,
        # başarısız görev dahil. `usage` hiç yoksa (eski ikili) None = bilinmiyor; `unmetered*`
        # (1d64d73) eski ikilide yok, yokluğu 0 sayılır. Sayı olmayan/negatif değer 0'a iner: rozet
        # bozuk bir dosya yüzünden hiç görünmez olmasın, ama uydurma bir sayı da göstermesin.
        if not sid:
            return None
        status = read_status_file(cwd, sid)
        raw = status.get("usage") if status else None
        if not isinstance(raw, dict):
            return None
        out: Dict[str, int] = {}
        for key in _USAGE_FIELDS:
            v = raw.get(key, 0)
            out[key] = v if isinstance(v, int) and not isinstance(v, bool) and v >= 0 else 0
        return out

    def live_failed_turns(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, Any]]:
        # ucli 259593e: model çağrısına varmış bir tur hatayla ölünce `failed/<oturum>-<unix>-<n>.json` yazılır (istem, hata,
        # sayaçlar, kısmi transkript). Panelde `turns: 0` bunu göstermiyordu. Yalnız YENİ oturumlar; kayıt yoksa None.
        if not sid:
            return None
        try:
            recs = failed_turn_records(cwd, sid)
        except Exception:
            return None
        if not recs:
            return None
        out: Dict[str, Any] = {"count": len(recs), "last_unix": recs[-1][0]}
        try:
            with open(recs[-1][1], encoding="utf-8") as f:
                err = _jsonbound.load(f).get("error")
            if isinstance(err, dict):
                err = err.get("message") or err.get("error") or json.dumps(err, ensure_ascii=False)
            if err:
                out["last_error"] = " ".join(str(err).split())[:160]
        except (OSError, ValueError, AttributeError, RecursionError):
            pass
        return out

    def live_phase(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, Any]]:
        # Durum dosyasındaki `phase` (unified-cli 1778f34, 2026-10-18): bir MODEL ÇAĞRISI sürerken o an ne yapıldığı
        # (`waiting_response`/`thinking`/`writing`/`retry_backoff`/`rate_limited`); çağrı dışında null, eski ikilide alan
        # yok → None (bilinmiyor, rozet yok). `thinking`/`writing` YALNIZ `--stream` ile ayırt edilir (akışsız yanıt tek
        # parça gelir). Bilinmeyen ad AYNEN geçer (ileri uyum: ucli yeni bir faz ekleyince rozet susmasın), sayı olmayan
        # ya da negatif değer atılır (uydurma bir sayı göstermemek için 0'a ÇEKİLMEZ: eksik alan "bilinmiyor" demek).
        if not sid:
            return None
        status = read_status_file(cwd, sid)
        raw = status.get("phase") if status else None
        if not isinstance(raw, dict):
            return None
        name = raw.get("name")
        if not isinstance(name, str) or not name.strip():
            return None
        out: Dict[str, Any] = {"name": name.strip()[:40]}
        for key in _PHASE_INT_FIELDS:
            v = raw.get(key)
            if isinstance(v, int) and not isinstance(v, bool) and v >= 0:
                out[key] = v
        detail = raw.get("detail")
        if isinstance(detail, str) and detail.strip():
            out["detail"] = detail.strip()[:160]
        # `last_activity_unix`: dosyanın EN SON yazıldığı an (ucli her yazımda yeniler; akışta en çok 2 sn'de bir yazar).
        # Akış donarsa bu durur, `since_unix` (aşamanın başı) durmaz: "son bayttan beri" süresi ancak bundan çıkar.
        last = status.get("last_activity_unix")
        if isinstance(last, int) and not isinstance(last, bool) and last >= 0:
            out["last_unix"] = last
        return out

    def last_exchange(self, cwd: str, sid: Optional[str]) -> Optional[Dict[str, str]]:
        turns = self.full_history(cwd, sid)
        # `full_history`: None = okunamaz/sid yok ("desteklenmiyor"), [] = henüz mesaj yok. claude provider ile AYNI sözleşme:
        # boş konuşma boş sözlük döner (None dönünce v1 API 404, sohbet sekmesi "desteklenmiyor", devir handover_unreadable olurdu).
        if turns is None:
            return None
        empty = {"user": "", "assistant": ""}
        if not turns:
            return dict(empty)
        last_user = next((t["text"] for t in reversed(turns) if t["role"] == "user"), None)
        # 859: assistant YALNIZ son user turundan SONRA gelmişse sayılır; yoksa eski cevap yeni turun cevabı sanılmasın
        last_assistant = None
        for t in reversed(turns):
            if t["role"] == "assistant":
                last_assistant = t["text"]
                break
            if t["role"] == "user":
                break
        if last_user is None and last_assistant is None:
            return dict(empty)
        return {"user": last_user or "", "assistant": last_assistant or ""}
