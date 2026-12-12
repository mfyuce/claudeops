# rs-ep-c6c-rest: C6c KALAN aileleri (`/api/ucli/*`, `/v1/chat/completions`, `/api/orch/*`, `/api/io/*` + `ucli-resume`) envanter + tasarım (bağ YOK)

Dal `rs/prov`, 12 Ara 2026. Salt kod okuması; bu belge kod yazmaz, bağlamayı BAŞLATMAZ. Plan: `docs/rust-wave3-plan.md` C6c
(plan dosyası ana checkout'ta: `claudeops/docs/rust-wave3-plan.md`; "Hepsi süreç belleği + alt süreç: iş parçacığı sahipliği Rust'a
geçmeden uç geçmez", bağımlılık C5b) ve §5 tablosu (satırlar: "orch koşucusu web_orch.py 710", "ajan uçları, ucli istemcisi, ucli onay
sürdürme: web_agents.py 410, ucli_client.py, web.py 6728"). `/api/agents/*` ailesi `docs/rs-ep-agents.md`te AYRI işlendi; bu belge onu
tekrarlamaz. Biçim örnekleri: `docs/rs-ep-agents.md`, `docs/rs-ep-session.md`.
Kaynaklar: `py/claudeops/commands/web.py` (GET 5860-6010, POST kapısı 6376-6480, `/api/io/ask` 6613, `/api/ucli/*` POST 6756-6830,
`_v1_*` 4568-4830, `_authorized` 5159, `_agents_caller` 5243, `_sse_chunks` 5263, `_unauthorized` 5383, `_io_*` 1385-1445),
`commands/web_orch.py` (835), `turns.py`, `orch_store.py`, `orchestration.py`, `ucli_client.py` (805), `ucli_approval.py`, `ucli_ask.py`,
`ucli_checks.py`, `ucli_metrics.py`, `ucli_compare.py`, `ucli_freshness.py`, `ucli_session_opts.py`, `io_providers/*`, `authz.py`
(`_ACTION_TABLE` 78-128, `action_for` 150, `resources_from` 385), `commands/web_hosts.py` (`HOST_ROUTED_PATHS` 70, `GET_HOST_ROUTED_PATHS` 95),
`docs/rust-strangler-inventory.md` (W18-W21, W26-W39, W57, W61-W64, W77, W94-W98).
Bulunamayan/okunmayan: aşağıda "BULUNAMADI" ya da "doğrulanmadı" diye işaretlendi; hiçbiri varsayımla doldurulmadı.

## 0. Öneri sırası (en az riskli / en bağımsız -> en çok)

| Sıra | Aile | Neden |
|---|---|---|
| 1 | **(A0 + D0) yalnız OKUYAN uçlar:** `/api/ucli/{service-models,approvals(GET),checks,checks-mode(GET),metrics,metrics/sessions,compare,freshness,instructions-check}` ve `/api/io/{providers,sessions,history}` | Süreç/tmux yan etkisi yok (tek istisna: `freshness` `git` alt süreci, `service-models` dış ağ). Çoğunun Rust parçası HAZIR (§A.3, §D.3). Kimlik yalnız token + K2. İş parçacığı sahipliği gerekmez. |
| 2 | **(A1) küçük yazan uçlar:** `/api/ucli/ask`, `/api/ucli/checks`, `/api/ucli/checks-mode` | Yalnız 0600 dosya yazımı (+ `ucli checks validate` kısa alt süreci); tmux yok; çift yazan riski dosya düzeyinde ve kilitli. |
| 3 | **(D1) `/api/io/ask`** ve **(A2) `/api/ucli/approvals` POST + `ucli-resume`** | Tek atımlık ucli alt süreci (90 sn / 1800 sn). `cops-providers::real::oneshot::OneShot` HAZIR. İş parçacığı sahipliği (resume) ve restart'ta ölen süreç sorunu var (§D.4). Yine tmux yok. |
| 4 | **Ortak `turns` portu (T)** | `wait_for_reply` Rust'ta YOK (B ve C ortak). Yalnız kütüphane; bağ yok. |
| 5 | **(B) `/v1/chat/completions` (+ `GET /v1/models`)** | Gerçek tmux'a yazar (BLOKLAYAN, 180 sn), dış istemcilere açık sözleşme (OpenAI şekli), `_v1_lock_for` bellek durumu. Tek tur, tek oturum: C'den çok daha basit. |
| 6 | **(C) `/api/orch/*` + koşucu iş parçacığı** | En ağır: süreç genelinde `_ACTIVE_RUN_ID`/`_CANCEL_EVENTS`/`_WAITING`/`_PUSHED` bellek durumu, 4 paralel işçi iş parçacığı, 900 sn tur, uzak host proxy'si, MCP `cops_result_push` ile yarış, `orchestration/` belgeleri (DB_READY, dosya ayna). Hem T hem `cops-hosts` proxy'sine ve C5b/C5c'ye dayanır. |

Gerekçe özeti: sıra (1) ve (2) ve (3) C5b/C5c'ye DAYANMAZ (oturum açmaz/kapatmaz); plan "C6c için C5b" koşulu fiilen yalnız `/api/agents/start`
ve ucli oturum açılışı içindir. (5) ve (6) tmux girdisi gönderir ama oturum açmaz/öldürmez: `cops-ep-term` yazma yolu yeterli olabilir (§B.3), C5b/C5c bağımlılığı
bu iki aile için ZORUNLU DEĞİL (plandaki bağımlılık satırı fazla geniş; doğrulanması sahibe S-C1).

Ortak tuzaklar (dört aile):
- Hepsi yalnız YEREL: `/v1/*`, `/api/orch/*`, `/api/agents/*` host-routing'den ÖNCE ve bağımsız çalışır. `/api/ucli/checks`, `/checks-mode` (GET+POST) ve
  `/api/ucli/metrics*`, `/compare` (GET) host-routed (`web_hosts.HOST_ROUTED_PATHS` 70/75, `GET_HOST_ROUTED_PATHS` 95-96): `host != local` ise uzak host'a
  imzalı proxy (`proxy_get(..., dedup=False)` / `proxy_action`); bu dal Rust `cops-hosts`/`cops-ep-hosts`te karşılanmalı, `route_hosts` kodu kopyalanmaz.
- POST kapısı (web.py 6376-6385): yol tuple'da yoksa sessiz 404. `/api/ucli/{ask,approvals,checks,checks-mode}`, `/api/orch/{start,cancel,draft,result}`,
  `/api/io/ask`, `/v1/chat/completions` listede. Rust tarafı da aynı kümeyi tanımalı.
- Gövde sınırı `MAX_JSON_BODY_BYTES = 2 MiB` (web.py 5001); aşım/geçersiz Content-Length: `/v1/*` için `_v1_error` gövdesi 400, diğerleri
  `{"ok": false, "error": "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body"}` 400; bağlantı kapatılır (keep-alive kuralı, CLAUDE.md).
- Başarılı (`ok:true`) POST'ta `_json_notify` -> `web_ws.notify_status_changed()` (Y4/C3). `/api/orch/result` ve `/api/ucli/*` ve `/api/io/ask` düz `_json` (notify YOK);
  `/api/orch/{start,cancel,draft}` `_json_notify`.

## A. `/api/ucli/*` (13 uç)

Not: 13 = 9 GET + 4 POST (envanter başlığı "GET 6 + POST 4": o sayım `/api/ucli/` GET'te service-models/approvals/checks-mode/checks/freshness/instructions-check = 6 ve
metrics, metrics/sessions, compare ayrı satır; bu belge web.py 5924-5994'ten 9 GET sayar). `/api/uzakgoz/freshness` (W35) ucli DEĞİL ama aynı modülü kullanır: A0'a eklenir.

### A.1 Uç tablosu

K2 eylemi: `authz.py` tablosu: `/api/ucli/ask` `session.chat`, `/api/ucli/metrics` `status.read`, `/api/ucli/checks-mode` `session.control` (kaynak = `name` oturumu),
`/api/ucli/checks` `admin.config`, `/api/ucli/approvals` `session.chat` (GET: `action_for` özel durumu `status.read`), geri kalanı `/api/ucli/` öneki = `admin.config`.
Tablo sırası ÖNEMLİ ("checks-mode" önce). Rust `cops-auth::authz` aynı tabloyu taşıyor (satırlar 158-165, 197 doğrulandı).

| Yol | Yöntem | Kimlik/yetki | Durum / kayıt yeri | Yan etki | Bloklama | Not |
|---|---|---|---|---|---|---|
| `/api/ucli/service-models?service=` | GET | token + K2 `admin.config` | `settings.json` `byok.ucli` (anahtar), süreç belleği `_MODELS_CACHE` (TTL 24 sa, hata 60 sn, `ucli_session_opts.py` 448) | DIŞ AĞ (hizmet `/models?limit=200`, zaman aşımı 8 sn, yönlendirme izlenmez) | <= 8 sn | Anahtar günlüğe girmez. `evren` ve anahtarsız hizmet `[]`. Rust: `ModelSources::service_models` + `ServiceModelsCache` HAZIR |
| `/api/ucli/approvals` | GET | K2 `status.read`; yanıt `principal.uid`'ye süzülür (admin/legacy hepsi) | `<durum>/ucli_approval/index.json` + koşu dizinleri | yok | ms | `argv_resume` SUNULMAZ; `suspended` satırlara `pending` eklenir. Rust: `ApprovalStore` indeks okuma + `pending` VAR, `list_runs` YOK |
| `/api/ucli/approvals` | POST | K2 `session.chat`; kaynak = koşunun oturumu (kayıttan, `resources_from` 394) | `ucli_approval/<run_key>/answers/<id>.json` (0600, atomik) + indeks | `answer` dosya yazar, SONRA ARKA PLAN iş parçacığı `ucli-resume-<run_key>` (`ucli_resume_approval`, §D.4) | yanıt hemen (`{"ok":true,"state":"resuming"}`); arka plan <= 1800 sn | 409 `run is not suspended` / `pending`,`expired` içeren hata; 400 diğer hatalar |
| `/api/ucli/checks` | GET | K2 `admin.config`; host-routed | `<durum>/ucli_checks/<sahip>.json` (0600, dizin 0700) | yok (uzak host: proxy) | ms | `{ok, checks, error, templates}`; "kaydı yok" hata sayılmaz. Rust: `real::checks::{registry_path,check_shape,load_registry}` HAZIR, `TEMPLATES` ve yazım YOK |
| `/api/ucli/checks` | POST | K2 `admin.config`; host-routed | aynı dosya, `file_lock` + atomik yazım | `ucli checks validate` ALT SÜRECİ (zaman aşımı `_VALIDATE_TIMEOUT`, `_PROBE_TIMEOUT`: değerleri bu belgede OKUNMADI) | alt süreç süresi | `{check:[...]}` değiştirir, `{delete: ad}` siler; 400 + `error`; başarıda `validated`, `warning` |
| `/api/ucli/checks-mode?name=` | GET | K2 `session.control` (kaynak = `name`); host-routed | `instances` (SQLite/statedocs) `cli_opts.ucli_checks` + oturum mod dosyası (`<state_dir>/...`) | yok | ms | `{"ok":true,"enabled":false}` ya da `{enabled:true,max,...get_mode}` |
| `/api/ucli/checks-mode` | POST | K2 `session.control`; host-routed | oturum mod dosyası + `audit.jsonl` (O_APPEND|O_NOFOLLOW 0600) | yok (dosya) | ms | `set_mode`: daraltma onaysız, genişletme `confirm`, tavan 409; denetime `uid`, `_client_ip()` (XFF kuralı) |
| `/api/ucli/ask` | POST | K2 `session.chat` | `<durum>/ucli_ask/<oturum>/{question.json,answer.json}` (dizin 0700, oturum çalışma kökü DIŞI) | yalnız `answer.json` yazar (ucli işçisi 100 ms yoklar) | ms | `{name}` -> `{ok, question}`; `{name,id,text}` -> cevap (409 bayat/yok; 64 KiB sınır). Rust: `cops_ep_agents::ask::pending` VAR (cevap yazımı YOK) |
| `/api/ucli/metrics?name=&since=&limit=` | GET | K2 `status.read`; host-routed | `ucli_metrics.db` (SQLite, AYRI dosya, salt okuma URI) | yok | <= 10 sn (`sqlite3.connect timeout`) | `name` yoksa `{ok:false,error:"name gerekli"}` (Türkçe, 200); sayı hatası 200 |
| `/api/ucli/metrics/sessions` | GET | aynı | aynı | yok | aynı | `{ok, sessions}` |
| `/api/ucli/compare?since=` | GET | K2 `admin.config`; host-routed | `ucli_usage/*.jsonl` + `OTHER_DIR` günlükleri + `ucli_metrics.db` | yok | günlük boyutuna bağlı (dosya taraması) | `since` sayı değilse `{ok:false,error:"since sayı olmalı"}` |
| `/api/ucli/freshness` | GET | `admin.config` | ikili `.info` + proje git | `git -C <src> ...` alt süreci (zaman aşımı 10 sn) | <= 10 sn x N | sürüm bayatlık özeti |
| `/api/uzakgoz/freshness` (ucli değil, aynı modül) | GET | K2 `status.read` | aynı | `git` alt süreci | aynı | W35 |
| `/api/ucli/instructions-check?cwd=` | GET | `admin.config` | proje yönerge dosyaları | yok | ms | Rust: `ucli::instructions_check` HAZIR |

Python'da kimlik: `_principal()`/`_authorized()` (token `?token=` ya da `Authorization: Bearer`), K2 `_gate`; `web.token` yoksa fail-closed.

### A.2 Durum yerleri ve iş parçacığı sahipliği

- Dosya: `ucli_approval/` (indeks `flock` + `atomic_write_json`), `ucli_checks/`, `ucli_ask/`, oturum durum/mod dosyaları; SQLite: `ucli_metrics.db` (ayrı dosya, yazan: `ucli_metrics.start_background` iş parçacığı, `web.py` başlatır; bu belge yazanı okumadı, yalnız `scan_procs`/`write_samples` imzalarını gördü).
- Süreç belleği: `service_models` önbelleği. Python restart'ta kaybolur; Rust'ta `ServiceModelsCache` süreç başına TEK nesne olmalı.
- İş parçacığı: yalnız `ucli-resume-<run_key>` (§D.4) ve `ucli_metrics` örnekleyicisi (kapsam dışı: periyodik/C7 hattı). Diğerleri istek iş parçacığında senkron.

### A.3 Mevcut Rust karşılıkları (yeniden yazma, ortak kullan)

- `cops-providers::approval` (saf: `valid_run_key`, `valid_approval_id`, `parse_suspended`, `parse_index`, `slot_free`, `insert_run`, `change_state`, `is_card`, `resume_started`, `pending_view`, `recover`) + `real::approval::ApprovalStore` (`dir_for`, `register`, `register_suspended`, `set_state`, `pending`, `recover_resuming`). EKSİK: `list_runs`, `begin_resume`, `answer`, `set_result`, `_mark_consumed`/`_consumed`, `_live_resumes` + `_recover_at_boot`.
- `cops-providers::real::checks` (`registry_path`, `check_shape`, `load_registry`; yazım "T7 ucu" diye bilerek bırakılmış). EKSİK: `replace_checks`, `delete_check`, `save_registry`, `ucli_validate`/`probe_checks`, `set_mode`/`get_mode`/`audit`, `TEMPLATES`.
- `cops-providers::{model_sources (ModelSources::service_models), ucli_opts::ServiceModelsCache, ucli::instructions_check, ucli_status::read_status_file}`.
- `cops-metrics` (SQLite yazan `Store::{open,insert,series,names,last_ts}`): bu `ucli_metrics.db`ye AYNI DEĞİL (çekirdek metrik deposu); `ucli_metrics.query`/`list_sessions` karşılığı BULUNAMADI. `ucli_compare.compare`, `ucli_freshness.freshness`: Rust karşılığı BULUNAMADI (grep: yalnız `cops-providers` fixtures ve `cops-state/settings` anıyor).
- `cops-ep-agents::ask::pending` (soru okuma).
- Yetki: `cops-auth::authz` tablosu VAR; `resources_from` `/api/ucli/approvals` özel kolu için `ucli_approval.get(run_key)` kaydı gerekir (yoksa `global` = yalnız admin): Rust'ta bu bağ doğrulanmadı.
- Uzak host kolu: `cops-hosts` proxy; `ucli` GET'lerinin `host` yönlendirmesi `cops-ep-hosts`te YOK/doğrulanmadı.

### A.4 Taşıma sırası ve planlayıcı/uygulayıcı

Yeni crate `cops-ep-ucli` (öneri; ya da `cops-ep-c6c` altında modül: S-C2). Planlayıcılar saf (girdi + bağlam -> `Reply{status, body}`), uygulayıcı özellik (`UcliEnv`) dosya/alt süreç/ağı sarar.

- **A0 okuma:** `service-models`, `approvals` GET, `checks` GET, `checks-mode` GET, `metrics`, `metrics/sessions`, `compare`, `freshness`, `uzakgoz/freshness`, `instructions-check`. `UcliEnv::{byok_key, now, service_models_cache, git(src,args), read_file, sqlite_ro}`. `force_proxy` öneki: `/api/ucli/` TÜMÜ değil, yol yol (yazan uçlar Python'da kalırken okuyanlar Rust'a gidebilir).
- **A1 yazan, alt süreçsiz:** `ask` cevap yazımı (`atomic_write_json` 0600; `pending` ile id eşleşmesi, 64 KiB sınır), `checks-mode` (`set_mode` + `audit`; iki dilli `flock` yok: dosya yarışı satır düzeyi; doğrulanmadı), `checks` (`save_registry` + `ucli checks validate` alt süreci `process::run` ile).
- **A2 `approvals` POST + sürdürme:** `answer` (saf doğrulama + dosya) + `ucli-resume` görevi (§D.4).
- `force_proxy` ve geri dönüş: yol başına.

### A.5 Parite vektörleri (A)

Kehanet: gerçek `web.py` işleyicileri yalıtılmış `CLAUDEOPS_DIR` + sahte alt süreç/ağ ile; mevcut testler: `test_ucli_web.py`, `test_ucli_checks_api.py`, `test_ucli_checks_host_routing.py`, `test_ucli_ask_dir.py`, `test_ucli_approval*.py`, `test_ucli_metrics.py`, `test_ucli_compare.py`, `test_ucli_freshness.py`, `test_ucli_models_payload.py`, `test_ucli_broad_glob_and_instr_check.py` (içerikleri bu belgede OKUNMADI, yalnız adları listelendi).

| # | Durum | Beklenen |
|---|---|---|
| UA1 | `service-models`: anahtarsız / `evren` / bilinmeyen hizmet | `{"ok":true,"service":s,"models":[]}` |
| UA2 | `service-models`: anahtar var, ağ hatası; önceden dolu liste var | eski DOLU liste döner, 60 sn sonra yeniden dene; liste yoksa `[]` 60 sn |
| UA3 | `approvals` GET: admin / legacy / kullanıcı (uid süzgeci); `suspended` satır | `pending` eklenir, `argv_resume` yok |
| UA4 | `approvals` POST: kayıt yok / state != suspended | 409 `run is not suspended` |
| UA5 | `approvals` POST: `decision` geçersiz / `edit` + `edited_arguments` yok / >64 KiB / `note` >4 KiB / id biçimi / süre dolmuş / bekleyen yok | 400 (hata metni bayt bayt); `pending`/`expired` geçen hata 409 |
| UA6 | `approvals` POST başarı | `{"ok":true,"state":"resuming"}`; `answers/<id>.json` 0600; arka plan görevi başlar (V: görev günlüğü) |
| UA7 | `checks` GET: kayıt yok / bozuk / non-UTF8 / symlink | `ok:true` + boş (yok), aksi `ok:false` + hata |
| UA8 | `checks` POST: `delete`, `check` biçim hatası, ucli ikilisi desteklemiyor (`validated:false` + `warning`) | 200/400 gövdeleri |
| UA9 | `checks-mode`: `ucli_checks` yok -> 409 Türkçe hata; daraltma / genişletme `confirm` yok / tavan aşımı | `set_mode` kod + gövde; `audit.jsonl` satırı (uid, ip) |
| UA10 | `ask`: `{name}`; `{name,id,text}` doğru/bayat/soru yok; geçersiz ad (`..`); `id` sayı değil | 200 / 409 / 409 / 400 `invalid name or id` |
| UA11 | `metrics`: `name` yok; `since` sayı değil; db yok; `limit` | bayt bayt gövde (Türkçe hata metinleri 200 döner) |
| UA12 | `compare`: `since` sayı değil; günlük yok | gövde |
| UA13 | `freshness`/`uzakgoz/freshness`: `git` yok/zaman aşımı | gövde (alt süreç sahte) |
| UA14 | Host yönlendirme: `host=yuhem` -> proxy, `host` yok -> yerel | aynı gövde/durum, imza başlıkları |
| UA15 | K2 vektörleri: `test_authz_vectors.py` ucli satırları | Rust `cops-auth::authz` eşit |

### A.6 Riskler (A)

- **Anahtar sızıntısı:** `service-models` BYOK anahtarı argv/günlük/hata metnine girmez; Rust `SecretValue` (Debug yok) kalıbı zorunlu. `checks` kaydı güvenlik izni: `admin.config` düşürülmez.
- **Çift yazan:** `ucli_approval` indeksi hem Python (`begin_resume`/`set_result`) hem Rust yazabilir; AYNI `flock` (`<indeks>.lock`) paylaşımı doğrulanmadı (Y2). `ucli-resume` çalışırken Python/Rust karışması = çift sürdürme (süreç iki kez koşar). Devir birimi "approvals POST + resume + `recover_resuming`" üçlüsü TEK anda.
- **Restart'ta ölen sürdürme:** `KillMode=process` ile sağ çıkabilir; `_recover_at_boot` canlı sürdürme varsa dokunmaz (`_live_resumes`, `/proc` taraması). Rust bu taramayı AYNI yapmazsa onay `resuming`de takılır ya da canlı süreç üstüne ikinci süreç açılır.
- **Yanlış kaynak:** `checks-mode` oturum adı `inst_mod.get_instance(name)`; ön ek eşleşmesi yok, tam ad. `resources_from` `approvals` için koşunun oturumu: bilinmeyen koşu = `global` (yalnız admin).
- **Blokaj:** `service-models` 8 sn, `freshness` 10 sn x N; async işleyiciyi bloke etmemeli (`spawn_blocking`).
- **Ayar yarışı:** `ucli_agents` kapalı durumu bu uçları ETKİLEMEZ (yalnız `/api/agents/*`).

## B. `/v1/chat/completions` (+ `GET /v1/models`)

### B.1 Uç tablosu

| Yol | Yöntem | Kimlik/yetki | Durum | Yan etki | Bloklama | Not |
|---|---|---|---|---|---|---|
| `/v1/models` | GET | token (`?token=` ya da `Authorization: Bearer`), K2 `session.chat` | yok (`find_sessions` + `/proc`) | yok | ms-s (tüm süreç taraması `find_sessions(measure_cpu=False)`) | `{"object":"list","data":[{id,object:"model",created:0,owned_by:"claudeops"}]}` ada göre sıralı. Uygunluk: çalışıyor + tmux-backed + `has_conversation()` |
| `/v1/chat/completions` | POST | aynı; K2 kaynak = gövde `model` (oturum adı, `resources_from` 412) | oturum içi: tmux pane + CLI transkripti; süreç belleği `_V1_SESSION_LOCKS` (ad -> Lock, hiç temizlenmez) | `tmux send-keys` (`prepare_input` + `settle_delay`), transkript okuma, `diag_log v1_chat_*` | EN FAZLA 180 sn (`turns.TIMEOUT_SECONDS`), 0,5 sn yoklama | Aynı oturuma eşzamanlı istek SERİLEŞİR; farklı oturumlar beklemez |

Hata zarfı `_v1_error(message, type)` = `{"error":{"message":..,"type":..,"code":null}}` (native `ok:false` DEĞİL). Durumlar: gövde nesne değil 400; `model` boş 400; `messages` boş/liste değil 400;
user mesajı yok 400; oturum çözülemez 404 (`"<err>. 'model' must name a running, tmux-backed claudeops session (see GET /v1/models)"`); konuşma yok (düz shell) 404; transkript okunamayan CLI 404
(mesaj GÖNDERİLMEDEN); gönderim başarısız 500 `server_error`; yanıt 180 sn içinde gelmedi 504 `timeout_error` ("mesaj TESLİM EDİLDİ"); 401 (`_unauthorized`) da `_v1_error` gövdesiyle:
`"missing or invalid token — send it as 'Authorization: Bearer <token>' (or ?token=...)"`. `stream:true`: TAM yanıt beklenir, sonra TEK delta + boş `finish_reason:"stop"` + `data: [DONE]` SSE
(`text/event-stream`, `Content-Length` tam, gerçek akış YOK); kimlikler `chatcmpl-<24 hex>`, `usage` hep 0. Yalnız SON user mesajı enjekte edilir (geçmiş yok sayılır, kasıtlı).

### B.2 Durum yerleri ve iş parçacığı sahipliği

- Süreç belleği: `_V1_SESSION_LOCKS` (oturum başına Lock). Başka kalıcı durum yok. İstek iş parçacığı (`ThreadingHTTPServer`) 180 sn'ye kadar bloke olur; özel iş parçacığı yok.
- Rust'ta: oturum başına `tokio::sync::Mutex`/anahtarlı kilit (anahtar kümesi sınırsız büyür: oturum adı sayısı kadar; Python ile aynı, bellek sızıntısı pratikte yok). Bekleme döngüsü `spawn_blocking` ya da `tokio::time::sleep` yoklama; HTTP bağlantısı kopsa bile mesaj zaten gitti (Python gibi: sonuç kaybolur).

### B.3 Mevcut Rust karşılıkları

- Oturum çözümü: `cops-ep-term::resolve::find_for_action_with` (tam ad, belirsizlik reddi), `_term_resolve` karşılığı (`ambiguous_name`, `not_tmux_backed`, `term_session_gone`, `not_running` metinleri: İngilizce `lang="en"` değişkeni) `cops-ep-term` içinde: doğrulandı mı BULUNAMADI (yalnız `resolve.rs` dosyası var; `/v1` için `lang=en` kolu doğrulanmadı).
- Sağlayıcı: `cops-providers::{Cli::has_conversation, prepare_input, input_settle_delay, Live::busy_status_pattern, Live::screen_busy, chat::last_exchange (Exchange), resume::snapshot_for_live_sid/discover_live_sid}` HAZIR.
- tmux: `cops-tmux` (send/capture, tam ad hedefi, `;` kuralı, stdin tamponu), `cops-ep-term::write` (maske reddi). `tmux_send_keys` Python eşleniği: hangi Rust işlevi (`pane.rs`/`RealHost::send_keys`) BULUNAMADI kesin eşleme; `cops-ep-session::real_host` gönderim yolu kullanılabilir (`rs-ep-agents.md` §2.3 aynı kalıp).
- `turns.wait_for_reply` / `is_busy_now`: Rust'ta YOK (grep: yalnız `cops-cli::stuck_cmd` yorum olarak anıyor). Ortak `turns` portu (T) gerekir.
- SSE yazımı, `_v1_error` zarfı, `Authorization: Bearer` + `?token=` kabulü: `cops-proxy` kimliği önceden `web.token`ı biliyor; `/v1` zarfının 401'i `cops-proxy`ta mı üretiliyor? DOĞRULANMADI (Python `_unauthorized` `/v1/*` için JSON döner; Rust ön kapı HTML/boş 401 verirse sözleşme kırılır).

### B.4 Ortak `turns` portu (T) ve planlayıcı/uygulayıcı

- `cops-turns` (öneri; ya da `cops-ep-term` içinde modül): `wait_for_reply(host_ops, s, provider, baseline, live_snapshot, WaitOpts{timeout, poll, stable_polls, require_marker, cancel, push_check})`. Saf karar: `decide(pattern: Option<&str>, busy_now: bool, exchange: Option<Exchange>, baseline, previous, stable_count, require_marker)` (Python gövdesi turns.py 118-150) + sahte saat/uyku/yoklayıcı özelliği (`TurnIo::{sleep, capture8, last_exchange, discover_live_sid, now}`). Çıkış: `Reply(String) | None`. Not: `exchange=None` art arda 5 kez -> None (`none_streak`), `cancel` her yoklamada iki yerde (uyku öncesi/sonrası), `push_check` yalnız orch.
- `/v1`: planlayıcı `plan_chat(body, ctx) -> Plan::{Reject(Reply) | Send{name, text, baseline, live_snapshot, want_stream}}`; uygulayıcı `V1Host::{send_keys, wait_reply, now, new_chat_id}`; yanıt kurucu `build_completion`/`build_stream_chunks` saf.
- Kimlik `chatcmpl-` + `secrets.token_hex(12)` rastgele: parite testinde maskelenir (sahte RNG).

### B.5 Taşıma sırası (B)

B0 `GET /v1/models` (okuma, yan etkisiz) + saf doğrulama/zarf kısımları; B1 `turns` (T) kuru koşu; B2 `chat/completions` (`stream:false`), B3 `stream:true` SSE. `force_proxy` öneki `/v1/` yol yol. Önkoşul: T. C5b/C5c ZORUNLU DEĞİL.

### B.6 Parite vektörleri (B)

Mevcut Python testi: `/v1` için özel test dosyası ADINDA bulunamadı (`py/tests` adlarında `v1` yok; `test_turns_transient_none.py` T için, `test_ucli_last_exchange_pairing.py` ilgili). Yeni kehanet `tests/probe.py` (gerçek `_v1_chat_completion` + sahte `tmux`/sağlayıcı/saat).

| # | Durum | Beklenen |
|---|---|---|
| V1 | gövde nesne değil / `model` boş / `messages` boş / user metni yok (içerik parça listesi, boş metin) | 400, `_v1_error` gövdeleri bayt bayt; son user mesajı seçimi |
| V2 | oturum yok / belirsiz / tmux değil / pane gitti | 404 gövde İngilizce, `err` metinleri |
| V3 | `has_conversation()` yok (shell) | 404 "plain shell" |
| V4 | `last_exchange` None (transkript okunamaz) | 404, mesaj GÖNDERİLMEZ (çağrı günlüğü boş) |
| V5 | gönderim başarısız | 500 `server_error` |
| V6 | busy-pattern'li CLI: desen kayboldu + exchange değişti | yanıt dönüş anı |
| V7 | desensiz CLI: `stable_polls=2` ardışık aynı | yanıt; `changed` false iken sayaç 0 |
| V8 | 180 sn dolar | 504 `timeout_error` metni (`TIMEOUT_SECONDS:.0f`) |
| V9 | `exchange` art arda 5 None | None -> 504 |
| V10 | `s.sid` None + agy/canlı sid keşfi (`live_snapshot`) | keşfedilen sid ile devam |
| V11 | aynı oturuma iki eşzamanlı istek | ikinci birincinin turu bitince başlar; farklı oturum beklemez |
| V12 | `stream:true` | SSE bayt dizisi (chunk 1: role+content, chunk 2: boş delta + stop, `[DONE]`); `Content-Length` |
| V13 | `Authorization: Bearer` / `?token=` / yok | 200 / 200 / 401 `_v1_error` JSON |
| V14 | gövde sınırı/JSON bozuk/nesne değil | 400 `_v1_error` (3 ayrı metin) |
| V15 | `usage` sıfırlar, `model` çağıranın yazdığı ad (ön ek eşleşmesi), `created` | gövde |
| V16 | K2: `resources_from` `model` -> oturum kaynağı; çok kullanıcıda başkasının oturumu | 403 `{"ok":false,"error":"forbidden"}` (NOT: `/v1` 403'ü native şekil, `_gate` böyle yazar: parite) |

### B.7 Riskler (B)

- **Dış sözleşme:** OpenAI istemcileri (`error.message`); tek bir yanıt alanı/durum kodu kayması dış kullanıcıyı kırar. Sahibe görünür (plan: "/v1 ayrı").
- **Yanlış oturuma yazma:** `model` adı `_term_resolve` ile çözülür (ön ek eşleşmesi tek canlıysa kabul, `ambiguous` reddi). Rust `find_for_action_with` AYNI politikayı uygulamalı; 'exact' DEĞİL (çağıranın `model`i taban ad olabilir).
- **Çift teslim/çift yazan:** gölge yok (Y6): mesaj iki kez gider; yalnız kuru koşu.
- **Blokaj:** 180 sn bağlantı; Rust işleyicisi çalışma zamanını bloke etmemeli; copsd restart'ı süren isteği keser (istemci timeout alır, mesaj teslim edilmiş olabilir).
- **Token:** `Authorization: Bearer <web.token>` günlüğe girmez; `/v1` herkese oturum sürme yetkisi verir (kod yorumu: ToS riski, TBD#23); Rust'ta başlık/sorgu günlüğü maskeleme.
- **Transkript okuma:** büyük dosya; `last_exchange` sondan okuma kuralı (CLAUDE.md "büyük transkript") Rust `chat.rs`te "Dosya okumasına boyut sınırı YOKTUR" uyarısı: `/v1` 0,5 sn'de bir okur, 254 MB dosya riski (doğrulanmadı).

## C. `/api/orch/*` + koşucu iş parçacığı

### C.1 Uç tablosu

K2: `("/api/orch/", "orch.run")` (hepsi); kaynak: gövde `participants[]` {host,name} (`resources_from`); GET'ler (`runs`, `run`) için `participants` yok -> `global`.

| Yol | Yöntem | Kimlik/yetki | Durum / kayıt yeri | Yan etki | Bloklama | Not |
|---|---|---|---|---|---|---|
| `/api/orch/runs` | GET | K2 `orch.run` | `<durum>/orchestration/runs/<id>.json` (statedocs `db_ready` ise DB doğruluk kaynağı, dosya ayna; `orch_store._load_json`) | yok | ms-s (en çok 20 dosya) | yeni -> eski son 20 özet |
| `/api/orch/run?id=` | GET | aynı | aynı | yok | ms | `{ok,run}` / `{ok:false,error:"no such run"}` (200) |
| `/api/orch/start` | POST | aynı | `runs/<id>.json` (ilk kayıt `save_run`), bellek `_ACTIVE_RUN_ID`, `_CANCEL_EVENTS` | koşu iş parçacığı `orch-<run_id>` (daemon) açar; `web_ws.notify_status_changed` | yanıt hemen (preflight `_eligible_index` = `find_sessions` + uzak host önbellek); iş parçacığı ömrü: dakikalar-saat | `{ok,run_id}` ya da `{ok:false,error}` (200 + ok:false; HTTP durumu hep 200) |
| `/api/orch/cancel` | POST | aynı | bellek `_CANCEL_EVENTS` | `Event.set()` (zaten gönderilmiş mesaj GERİ ALINMAZ) | ms | `no active run with that id ...` |
| `/api/orch/draft` | POST | aynı | `orchestration/draft.json` | yok | ms | `participants` dizi olmalı |
| `/api/orch/result` | POST | aynı; çağıran MCP `cops_result_push` (`mcp_queue.py` 163-176) | bellek `_WAITING`/`_PUSHED` (+ `_PUSH_LOCK`) | yok (düz `_json`, notify yok) | ms | yalnız BEKLEYEN turu varsa kabul; `host` yoksa tek eşleşme şartı |

Python'da bütün orch POST'ları `ok:false` dönse de HTTP 200 (`_json_notify(result)` durum vermez); GET `no such run` da 200. Rust AYNI kalmalı.

### C.2 Koşucu iş parçacığı (web_orch.py 551-724, "710" = `threading.Thread(...)` satırı)

Bellek durumu (süreç geneli): `_ACTIVE_RUN_ID` (aynı anda TEK koşu), `_CANCEL_EVENTS`, `_WAITING` (set), `_PUSHED` (dict). Restart'ta hepsi kaybolur; diskteki koşu `working` kalır ve bir daha ilerlemez (BULUNAMADI: açılışta bayat koşu toplama kodu; doğrulanmadı).
Faz akışı: `briefing` (controller varsa `_run_turn` kind="brief") -> `working` (`ThreadPoolExecutor(max_workers=min(4, len(workers)))`, her işçi `_one_worker` = `_run_turn`) -> `deciding` (decider varsa) -> handoff (controller varsa `_send_prompt(handoff_msg)`) -> `_save_final`. Her tur: baseline `last_exchange`, `_WAITING` ekle, `_send_prompt` (yerel `tmux_send_keys`, uzak `proxy_action /api/term/input`), `turns.wait_for_reply(timeout=worker_timeout [varsayılan 900], poll=1.0, stable_polls=3, require_marker, cancel, push_check)` ya da uzak karşılığı `_wait_for_reply_remote` (5 ardışık hata toleransı `REMOTE_FETCH_FAILURES_BEFORE_GIVEUP`, kalıcı 401/403/404 hemen vazgeç, `_remote_busy_now` hatada "meşgul"); iptal edilmişse yeni mesaj ENJEKTE edilmez; sonuç durumları `ok|unreachable|send_failed|timeout|cancelled`. `_save_progress` her sonuçta `notify_status_changed`. Genel `except Exception` -> `failed` (kasıtlı geniş yakalama) ve `finally` `_ACTIVE_RUN_ID`/`_CANCEL_EVENTS` temizler.
Uygunluk: yerel `find_sessions` + tmux + `has_conversation`; uzak: `web_hosts.get_cached(host)` önbelleği (`ok:true`, `tmux:true` satırları). Preflight kuralları: <=1 controller/decider, >=1 worker, her katılımcının (host, cli, cwd) üçlüsü benzersiz (`resolve_resume_id` çakışma olayı, 2026-09-07), uygun oturum. İstem gövdesi >4000 karakterse (`INLINE_LIMIT_CHARS`, codex ~4150'de çöküyor) dosyaya yazılır (`_write_private` 0600, O_EXCL|O_NOFOLLOW, atomik).
Karar: `orchestration.py` saf (`parse_verdict`, `parse_brief`, `resolve_outcome`, `format_worker_bundle`, `build_handoff_message`, `VERDICT_MARKER`, `END_MARKER`): okunmadı, Rust karşılığı BULUNAMADI (kopyalanacak saf çekirdek).

### C.3 Mevcut Rust karşılıkları

- `orchestration.py` saf çekirdek: YOK. `orch_store`: `cops-state` statedocs (`StateDocs`, db/dual kipleri) yazar; `orchestration/` belge adlarına özel işlev BULUNAMADI (doğrulanmadı).
- `turns`: YOK (T). Uzak: `cops-hosts` proxy (`proxy_action`, `proxy_get`) ve `cops-ep-hosts` var; önbellek `get_cached` karşılığı `cops-hosts` poller verisi: eşleme `docs/rs-hosts-mapping.md`ta aranmalı (BU BELGEDE OKUNMADI).
- Gönderim: `cops-ep-term::write`/`cops-ep-session::RealHost::send_keys`; `cops-ep-agents::real_ops` aynı gönderim kalıbını kullanıyor (yeniden kullan, kopya yok).
- MCP `mcp_queue.py` (`cops_result_push`) Python MCP sunucusu; `/api/orch/result` ucunu çağıran istemci aynı kalır (ağ sözleşmesi).

### C.4 Planlayıcı/uygulayıcı

- `cops-ep-orch` (öneri). Saf: `plan_start(body, ctx)` (doğrulama + preflight kararı), `plan_cancel`, `plan_draft`, `plan_result` (push kabulü: `PushTable` saf veri yapısı), `Orchestrator::step(state, event) -> Vec<Action>` (faz makinesi: briefing/working/deciding/handoff, `Action::{SendPrompt, WaitReply, SaveProgress, SaveFinal, Notify}`), `orch_core` (verdict/outcome ayrıştırıcıları Python parite).
- Uygulayıcı `OrchHost`: `send_prompt(host, name, cli, text)`, `fetch_exchange`, `busy_now`, `wait_reply` (T), `save_run`/`load_run`/`list_runs`/`save_draft`/`load_draft` (`cops-state`), `eligible_index`, `now`, `notify`. İş parçacığı sahipliği: koşucu bir `std::thread`/`tokio` görevi; `ThreadPoolExecutor(<=4)` -> sınırlı eşzamanlı görev (semafor 4). Kapanış: copsd restart'ı koşuyu öldürür (Python aynı); restart öncesi açık koşu denetimi (`/api/orch/runs` `working` var mı) uyarısı (`cops front` restart betiği).
- Kilit: `_LOCK` altında tek koşu rezervasyonu (yarış testi `test_orch_start_run_race.py` VAR), `_PUSH_LOCK` ayrı.

### C.5 Taşıma sırası (C)

C0 okuma (`runs`, `run`; `orch_store` Rust okuyucu, `orchestration/` db/dosya aynı bayt). C1 `draft` + `cancel` (yalnız bellek/dosya). C2 `result` + `PushTable` (koşucu Python'dayken `_WAITING` Python belleğinde: bir `result` çağrısı Rust'a gelirse koşu yoksa reddeder: devir birimi TEK anda). C3 `start` + koşucu (T, `cops-hosts` proxy, `cops-ep-term` gönderim bağımlı). `result`, `start`, `cancel` AYNI sürümde geçmeli (Y1: aynı bellek durumu).

### C.6 Parite vektörleri (C)

Mevcut testler: `test_orch_start_run_race.py`, `test_orch_store_db.py`, `test_orch_store_ids.py`, `test_orch_store_runid.py`, `test_orch_write_private.py`, `test_web_orch_cancel_before_send.py`, `test_web_orch_fixes.py`, `test_web_orch_push_key.py`, `test_web_orch_remote_busy.py`, `test_web_orch_remote_fatal.py`, `test_turns_transient_none.py` (içerikleri OKUNMADI).

| # | Durum | Beklenen |
|---|---|---|
| O1 | `start`: participants boş/dizi değil; task boş; `worker_timeout` sayı değil/<=0/inf | `{ok:false,error}` metinleri; varsayılan 900 |
| O2 | preflight: rol yok, 0 worker, 2 controller, 2 decider, adsız, uygun değil, (host,cli,cwd) çakışması | bayt bayt hata |
| O3 | başka koşu aktif (`working`/`briefing`/`deciding` ya da bellekte rezerve) | `a run is already active (<id>) ...` |
| O4 | iki eşzamanlı `start` | yalnız biri kabul (yarış) |
| O5 | controller yok/decider yok koşusu (Phase 1 ile BAYT AYNI yazım deseni: durum `working` başlangıç, ek `_set_status` yok) | `runs/<id>.json` bayt dizisi |
| O6 | controller brief ayrıştırılamadı/timeout | ham `task` ile devam |
| O7 | işçi durumları: ok / unreachable / send_failed / timeout / cancelled; decider kullanılabilir verdict vermedi | `resolve_outcome` düşüşü + not metni |
| O8 | iptal: gönderim öncesi (mesaj gitmez), tur sırasında (None), briefing sırasında | `cancelled` durumları, çağrı günlüğü |
| O9 | `result`: bekleyen / yok / yanlış `run_id` / `host` yok + belirsiz ad / `verdict` boş | `ok` / hata metinleri; zarf `COPS-VERDICT:`/`COPS-END` |
| O10 | uzak katılımcı: ağ hatası x5 vazgeç, 401/403/404 hemen vazgeç, `busy` hatada meşgul | `_wait_for_reply_remote` günlüğü |
| O11 | istem >4000 karakter | dosya 0600 + özet satırı; sembolik bağ üstüne yazma |
| O12 | genel istisna | `failed`, `_ACTIVE_RUN_ID` serbest |
| O13 | `runs` sırası/limit 20; bozuk dosya atlama; `run` bilinmeyen/güvensiz id (`_run_path` None) | gövde |
| O14 | statedocs kipleri files|dual|db: Rust yazdı Python okudu, tersi | bayt eşit (Y2) |
| O15 | K2: `participants[]` kaynakları, çok kullanıcı | 403 / ok |
| O16 | `notify_status_changed` çağrı noktaları (start/cancel/draft evet; result hayır; `_save_progress` evet) | olay günlüğü |

### C.7 Riskler (C)

- **Yanlış oturuma yazma:** katılımcı `name` tam ad (index anahtarı `(host, name)`); ön ek eşleşmesi YOK; ama `find_sessions` yeniden doğuş (ad aynı, farklı süreç) senaryosu: koşu sırasında oturum devir/yeniden açılırsa mesaj yeni sürece gider; Python aynı. Rust'ta tam ad + pid doğrulaması eklenmez (davranış değişmez), belgelenir.
- **Çift yazan / çift koşu:** Python ve Rust aynı anda koşucu çalıştırırsa iki koşu, bellek durumları paylaşılmaz: devir birimi (C3 start+cancel+result) TEK anda; Python koşucusu açıkken Rust `start` REDDEDİLMELİ (`/api/orch/runs` `working` varsa).
- **Blokaj:** koşu 900 sn x tur sayısı; copsd graceful kapanışı iş parçacığını bekleyip beklemeyeceği (Python daemon: bekler YOK, ölür).
- **Token sızıntısı:** uzak host çağrıları imzalı başlık/`SECRET_BODY_PATHS` kuralı (`/api/settings/byok` değil, orch bu listede değil); istem içeriği günlüğe YALNIZ `chars` sayısı olarak girer (`diag_log("orch_turn_dispatch", chars=...)`): Rust aynı (istem metni günlüğe girmez).
- **İstem gövdesi dosyaları:** `_inline_or_file` çalışma dizini/oturum kökü DIŞINDA mı? Yol okunmadı (`_write_private` yalnız mod/atomiklik biliniyor); katılımcı bu dosyaya erişir: okuma yolu sözleşmesi doğrulanmadı.
- **Bayat koşu:** restart sonrası `working` koşular (bellek yok) sonsuza dek `working`; `start` yine reddeder mi? `_ACTIVE_RUN_ID` None ise reddetmez; yalnız UI'da asılı görünür (Python aynı, "bulunamadı" toplama kodu).
- **MCP yarışı:** `result` `_WAITING`'e eklenmeden gelirse reddedilir (kasıtlı pencere kapatma: `_WAITING.add` send'den ÖNCE).

## D. `/api/io/*` + `ucli-resume` iş parçacığı

### D.1 Uç tablosu

K2: `("/api/io/", "admin.config")` (hepsi). Sağlayıcı kaydı `io_providers/__init__.py` (`IO_PROVIDERS`; bugün tek: `ucli`).

| Yol | Yöntem | Kimlik/yetki | Durum / kayıt yeri | Yan etki | Bloklama | Not |
|---|---|---|---|---|---|---|
| `/api/io/providers` | GET | K2 `admin.config` | bellek (`IO_PROVIDERS` kaydı) | yok | ms | `{ok,providers:{<ad>:{fields:[{key,label,type,placeholder,required}]}}}` (alan sırası ve metinler İngilizce sabit; `form_fields`) |
| `/api/io/sessions?provider=&cwd=` | GET | aynı | `<cwd>/.ucli/chat*/*.jsonl` (`chat_session_dirs`, mtime sıralı, aynı ad en yenisi) | yok | ms-s (glob+stat) | bilinmeyen provider / dizin değil: `{ok:false,error:"bilinmeyen provider: 'x'"}` / `"geçersiz dizin: '...'"` (200) |
| `/api/io/history?provider=&cwd=&session=` | GET | aynı | `<cwd>/.ucli/chat*/<session>.jsonl` | yok | dosya boyutuna bağlı (tam okuma, sınırsız) | `None` -> `{ok:false,error:"geçmiş okunamadı (bozuk dosya)"}` |
| `/api/io/ask` | POST | aynı | `.ucli/chat/<session>.jsonl` (ucli yazar), anahtar yalnız alt sürecin ORTAMINDA | ucli ALT SÜRECİ (`ucli chat --json ...`, stdin DEVNULL, `_run_grouped`: yeni süreç grubu, zaman aşımında grup SIGKILL), 90 sn | EN FAZLA 90 sn | `provider`,`cwd`,`session`,`prompt`,`fields{model,endpoint,api_key,api_key_env}`; canlı aynı adlı filo oturumu varsa reddedilir (PROC-07); `{ok:true,...answer}` |

`api_key` hiçbir yerde saklanmaz; hata metninden `_redact` ile silinir; `api_key_env` `[A-Z0-9_]+_API_KEY` dışı reddedilir (kod enjeksiyonu: `_key_env_refusal`).

### D.2 `/api/io/ask` durumu/iş parçacığı

Senkron, istek iş parçacığında 90 sn'ye kadar. Özel iş parçacığı yok. Alt süreç `ucli_chat_once` (`ucli_client.py` 530-626): `build_chat_argv`, yalnız `chat --help`in listelediği bayraklar (`binary_supports_flag`), `--api-key-env`.

### D.3 Mevcut Rust karşılıkları (D)

- `cops-providers::real::oneshot::OneShot::{chat_once, oneshot, run_argv}` + `oneshot::{build_chat_argv, check_key_env, check_prompt, redact, mark_budget_exhausted, chat_result, ucli_answer}` HAZIR (`ApiKey` Debug maskeli; çıktı sınırı Python'da yok, Rust'ta var: bilinçli fark, `real/oneshot.rs` başlığı).
- `ucli_status::chat_session_dirs`, `chat::read_chat_history`, `ucli::{resolve_binary, state_dir_for}` HAZIR. `IoProvider` kayıt/`form_fields`/`list_sessions` (glob + mtime sırası): Rust karşılığı BULUNAMADI (küçük, yazılacak; 3 alan listesi sabit).
- `find_sessions` canlı oturum çakışma denetimi (PROC-07): `cops-ep-term::resolve`/`cops-procscan`; eşleme doğrulanmadı.

### D.4 `ucli-resume` iş parçacığı (web.py 6770)

`threading.Thread(target=ucli_resume_approval, args=(run_key, approval_id), daemon=True, name=f"ucli-resume-{run_key}")` ve `answer` yazımı `/api/ucli/approvals` POST içinde (A.1). Akış: `begin_resume` (`flock` altında `suspended` -> `resuming` ATOMİK, `_consumed` işareti varsa None) -> kayıttaki `argv_resume` (istekten DEĞİL) + `--resume-approval <id>` ile `_run_grouped` (zaman aşımı 1800 sn, API anahtarı yalnız ortamda, `api_key` argümanı bu yolda hiç verilmez: web.py çağrısı `api_key=None`) ->
çıkış kodu 75 + `suspended` satırı: yeniden `suspended` (yeni kimlik, zincir); sıfır dışı: `done` + hata (`_redact`); JSON değil: `done` + "ucli output was not JSON"; başarı: `done` + `answer`. Sonuç yazımı `OSError` verirse `_mark_consumed` (aynı onay bir daha sürdürülmez). Hiçbir yolda istisna fırlatmaz.
Süreç ölümü: copsd/Python restart'ı bu iş parçacığını (ve `KillMode=process` olmayan ortamda alt süreci) keser; açılış `_recover_at_boot` canlı sürdürme yoksa `resuming` -> `suspended` geri alır (cevap diskte durur), 7 gün (`max_age`).
Rust: `ResumeRunner` görevi (`process::run`, yeni süreç grubu, zaman aşımında grup öldür); `Approvals::{begin_resume, set_result, mark_consumed}` + `recover` var olan saf `approval::recover`le (VAR) birleşir. Devir birimi: A2 uçları + resume + açılış kurtarma TEK anda (§A.6). Rust copsd restart'ında alt sürecin yaşaması için `KillMode=process` eşdeğeri (`claudeops-front.service`): ayar doğrulanmadı.

### D.5 Taşıma sırası (D)

D0 `providers`, `sessions`, `history` (okuma). D1 `ask` (`OneShot` bağı; kuru koşu sahte `ucli` betiği). `ucli-resume` = A2 ile birlikte (yukarıda). Önkoşul C5b/C5c YOK.

### D.6 Parite vektörleri (D)

Mevcut: `test_proc07_io_ucli_not_fleet.py`, `test_ucli_web.py`, `test_ucli_repl_stderr_drain.py`, `test_ucli_resolve_binary.py` ve `test_ucli_approval*.py` (içerik OKUNMADI).

| # | Durum | Beklenen |
|---|---|---|
| IO1 | `providers` | alan listesi/sırası/metni bayt bayt (4 alan: model required, endpoint, api_key password, api_key_env) |
| IO2 | `sessions`: bilinmeyen provider / dizin yok / iki dizinde aynı ad / mtime sırası | hata metinleri; ad listesi |
| IO3 | `history`: yok oturum (boş liste) / bozuk dosya (None -> hata) / tür ölçütleri | `turns` ya da hata |
| IO4 | `ask`: boş prompt / geçersiz dizin / bilinmeyen provider; `fields` nesne değil | hata metinleri |
| IO5 | `ask`: aynı adlı canlı filo oturumu | PROC-07 reddi |
| IO6 | `ask`: `api_key_env` güvenli değil / ikili `--api-key-env` bilmiyor | `_key_env_refusal` metni |
| IO7 | `ask`: 90 sn zaman aşımı / çıktı JSON değil / hata + anahtar redaksiyonu / `mark_budget_exhausted` | `UcliError` metinleri; anahtar HİÇBİR gövdede |
| IO8 | `ucli-resume`: 75 + suspended zinciri / sıfır dışı / JSON değil / zaman aşımı / sonuç yazım hatası | kayıt durumları (`suspended`/`done`/consumed) |
| IO9 | iki eşzamanlı `approvals` POST aynı koşu | yalnız biri `begin_resume` alır |
| IO10 | açılışta `resuming` + canlı `--resume-approval` süreci var / yok | dokunma / `suspended`a döndür |

### D.7 Riskler (D)

- **Anahtar sızıntısı:** `api_key` form gövdesinden gelir: Rust günlüğe/Debug'a/hata metnine ASLA; panel gövdesi önbelleklenmez; `fields.api_key` değeri `ApiKey` türüne hemen sarılır. TLS dışı uzak host (`proxy`) kullanılmaz (yerel uç).
- **Yetim süreç:** zaman aşımında yalnız `_run_grouped`'in kendi çocuk grubu öldürülür (yeni oturum, `pgid == pid` ve çağıran grubu değil); `pkill`/süreç ağacı YOK; Rust `process::run` aynı kuralı (VAR: `real::process`).
- **Çift sürdürme:** `begin_resume` + `_consumed` işareti; çift yazan (Python+Rust) iki ayrı iş parçacığı `begin_resume`yi aynı `flock` ile almazsa iki süreç koşar.
- **Bloklama:** 90/1800 sn; HTTP işleyici/çalışma zamanı bloke etmemeli.

## E. Ortak: durum yerleri özeti, bağımlılıklar, geri dönüş

| Durum yeri | Kim yazar (bugün) | Aile |
|---|---|---|
| `<durum>/ucli_approval/index.json` + koşu dizinleri | Python (spawn yolu `register`), Python resume iş parçacığı | A, D |
| `<durum>/ucli_checks/<sahip>.json` | `/api/ucli/checks` POST | A |
| `<durum>/ucli_ask/<oturum>/*` | ucli işçisi (soru) + `/api/ucli/ask` POST (cevap) | A |
| oturum mod dosyası, `audit.jsonl` | `/api/ucli/checks-mode` POST | A |
| `ucli_metrics.db` | `ucli_metrics` örnekleyici iş parçacığı (C7/periyodik hattı) | A |
| `.ucli/chat*/*.jsonl` | ucli CLI süreci | D |
| `<durum>/orchestration/{draft.json,runs/*.json}` (statedocs db_ready: DB doğruluk kaynağı) | koşucu iş parçacığı + orch uçları | C |
| bellek: `_V1_SESSION_LOCKS`; `_ACTIVE_RUN_ID/_CANCEL_EVENTS/_WAITING/_PUSHED`; `_MODELS_CACHE` | Python süreci | B, C, A |

Bağımlılıklar: T (turns) <- B, C. `cops-hosts` proxy <- C, A (host-routed). `cops-ep-term` gönderim <- B, C. C5b/C5c: yalnız `/api/agents/start` (ayrı belge). `ucli_agents` ayarı bu belgenin uçlarını etkilemez.
Geri dönüş: her uç için `front_force_proxy` yol listesi (tek SIGHUP); koşucu/resume gibi bellek durumu olan ailede geri dönüşten ÖNCE açık koşu/`resuming` kaydı yok denetimi; geri dönüşte Python diskteki durumu olduğu gibi okur (Y2).
Y6: gölge yok; kuru koşu (özel tmux soketi, sahte `ucli` betiği, sahte saat, geçici `CLAUDEOPS_DIR`); gerçek filoya ve `-L cops`a test isteği YOK.

## F. Açık sorular

Kod/tasarım (rsprov karar verir, öneri):
- Q1 Yeni crate yerleşimi: `cops-ep-ucli` + `cops-ep-orch` + `cops-turns` (öneri) mi, tek `cops-ep-c6c` mi?
- Q2 `turns::wait_for_reply` saf `decide` + `TurnIo` özelliği (öneri, parite sahte saatle) mi?
- Q3 `ucli_metrics.db` okuyucu (`query`, `list_sessions`) `cops-metrics`e mi, `cops-ep-ucli`ye mi? (Okuma URI `ro_sqlite_uri` kalıbı BULUNAMADI Rust'ta.)
- Q4 `orchestration.py` saf çekirdeği (verdict/outcome) hangi crate'te (`cops-review-core` ile ortak ayrıştırıcı var mı: BULUNAMADI, okunmadı)?
- Q5 `_V1_SESSION_LOCKS` sınırsız büyüme Rust'ta anahtarlı kilit tablosu (öneri: aynı davranış, `Weak` değil).
- Q6 `/api/ucli/checks*` ve metrics uçlarının uzak-host proxy kolu `cops-ep-hosts` mi, ayrı mı?
- Q7 `_TURNS` zaman değerleri (`TIMEOUT_SECONDS=180`, `POLL=0,5`, orch `poll=1.0, stable_polls=3, 900`) Rust'ta sabit mi, ayar mı (öneri: sabit, Python eşit)?

Sahip kararı gereken (TOBEDECIDED'a gider; onay satırını AJAN YAZMAZ):
- S-C1 Plandaki "C6c için C5b" bağımlılığı: bu belgedeki dört aile için kaldırılsın mı (yalnız `/api/agents/start` C5b'ye bağlı kalsın)? Öneri: evet; kanıt: dört ailenin hiçbiri oturum açmaz/kapatmaz.
- S-C2 `/v1/chat/completions` Rust'a geçişi sahibe GÖRÜNÜR sayılsın mı (dış istemciler; yanıt bayt bayt aynı kalacak)? Öneri: evet, `/v1` ayrı onay (plan zaten "ayrı" diyor).
- S-C3 `/v1` ve orch için canlıya alma penceresi: koşu/`resuming` kaydı açıkken copsd restart edilsin mi? Öneri: hayır, önce denetim (açık koşu yoksa).
- S-C4 `api_key` form gövdesi (`/api/io/ask`) için Rust'ta ek koruma (ör. gövde günlüğü tamamen kapalı) gerekli mi? Öneri: evet, kod düzeyinde (türe sarma), sahibe sorulacak yeni ayar yok.
- S-C5 Restart'ta bayat `working` orch koşusu kurtarması (Python'da YOK) Rust'ta eklensin mi (davranış değişikliği)? Öneri: HAYIR; aynı davranış, ayrı TBD.
- S-C6 `ucli-resume`/`approvals` POST geçişinde Python onay defterine yazan başka yol (spawn yolundaki `register`, `ucli_provider._agent_setup`) hâlâ Python'da iken yarış kabul edilsin mi (satır düzeyi `flock`)? Öneri: C5b'ye kadar yalnız OKUYAN uçlar (A0) geçsin, A2 C5b ile.
- S-C7 Python'a yeni kod eklemeden (Y3) `/api/orch/runs` `working` kaydı denetiminin restart betiğine konması: bu `scripts/` değişikliği (copsdev kapsamı) mı?

## G. Doğrulanmadı / BULUNAMADI listesi (özet)

- `_VALIDATE_TIMEOUT`, `_PROBE_TIMEOUT` değerleri (ucli_checks.py) okunmadı.
- `orchestration.py`, `mcp_queue.py` tam gövdeleri, `_inline_or_file` yol ayrıntısı, `web_hosts.proxy_*` imza ayrıntıları okunmadı.
- Rust'ta bulunamayan: `turns.wait_for_reply`; `ucli_metrics.query/list_sessions`; `ucli_compare`; `ucli_freshness`; `orchestration` saf çekirdeği; `ApprovalStore::{list_runs, answer, begin_resume, set_result}`; `checks` yazımı/`set_mode`; `IoProvider` kaydı; `/v1` JSON 401 zarfı (ön kapıda).
- Python/Rust aynı `ucli_approval` indeks kilidini paylaşıyor mu: doğrulanmadı (Y2 testi gerekir).
- `ucli_metrics.db` yazan iş parçacığının sahipliği (C7 mi): bu belgede yalnız imzalar görüldü.
- `/v1` için Python test dosyası adı bulunamadı; mevcut testlerin içerikleri okunmadı (yalnız adlar).
