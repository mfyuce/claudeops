# rs-ep-agents: C6c "ajan uçları" (`/api/agents/*`) tasarım + envanter (bağ YOK)

Dal `rs/prov`, 12 Ara 2026. Salt kod okuması; bu belge kod yazmaz, bağlamayı BAŞLATMAZ. Plan: `docs/rust-wave3-plan.md` C6c
(plan dosyası ana checkout'ta: `claudeops/docs/rust-wave3-plan.md`; "Hepsi süreç belleği + alt süreç: iş parçacığı sahipliği Rust'a
geçmeden uç geçmez", bağımlılık C5b). Kalıp: `docs/rs-ep-session.md` (planlayıcı + uygulayıcı, `Host` enjeksiyonu, Y6 parite).
Kaynaklar: `py/claudeops/commands/web_agents.py` (412 satır), `py/claudeops/ucli_agents.py` (395), `commands/web.py` (`_AgentOps`
2544, `_agents_caller` 5243, GET 5754, POST 6293/6446, reaper 7177, `parent_closed` çağrıları 2339/3372/3415),
`authz.py` (92 `("/api/agents/", "agents.use")`, `emit_child` 376), `docs/rust-strangler-inventory.md` (W4-W6, W58-W60).
Bulunamayan: Rust'ta `/api/agents/*` işleyicisi/planlayıcısı YOK (yalnız aşağıdaki §2.3 parçaları).

## 1. Uç ve işlev tablosu

Genel: yalnız YEREL (`web_hosts.HOST_ROUTED_PATHS`'a eklenmez). Önce `ucli_agents` ayarı (`ag.enabled()`, varsayılan açık; `off|0|false|no|none|disabled|kapali|kapalı`)
kapalıysa her uç 403 `agents are disabled (settings ucli_agents=off)`. Hata gövdesi hep `{ok:false,error}`. Yetki iki katmanlı:
(a) kimlik `_agents_caller`: çok kullanıcıda çerezli insan -> `("human","")`; panel token'ı -> `("human","")`; `Authorization: Bearer <ajan token'ı>`
-> `("agent", <üst oturum>)` (YALNIZ Bearer, URL'de kabul yok; başka hiçbir uçta tanınmaz); yoksa 401 `missing or invalid token`.
(b) K2 eylem `agents.use` (`authz.py:92`): çerezli insan için GET'te ve POST'ta `_gate`; ajan token'ında principal yok, kapsam kuralı §1.2.

### 1.1 Uçlar

| Yol | Yöntem | Kimlik/yetki | Durum / kayıt yeri | Yan etki | Not |
|---|---|---|---|---|---|
| `/api/agents/models` | GET | human\|agent; K2 `agents.use` | `ucli_services` + `byok.ucli` anahtar ayarı (`settings.json`); Evren canlı model listesi (`ucli_provider._live_models`, ağ/önbellek) | yok (okuma; ikili `--help` yoklaması `session_cap_refusal`) | `[{id, service, efforts, startable?, reason?}]`; anahtarsız hizmet listelenmez; yinelenen model id ilki. Rust: `cops_providers::ucli::start_block` HAZIR (parite var), hizmet/anahtar/canlı model/effort kısmı YOK |
| `/api/agents/start` | POST | human (gövdede `parent` ZORUNLU) \| agent (üst = token sahibi); K2 | `ucli_agents.json` (0600, `file_lock` + `atomic_write_json`) `children[<üst>_aj<N>]`; `instances` (SQLite/`statedocs`: `record_instance origin=agent`); `roster`; ucli durum dosyası/geçmiş (okuma) | **ucli spawn** (`_start(fresh=True, hidden=True, cli_opts)` = kilit + `spawn_session` + `wait_stable` + `died_within`); `authz.emit_child` (sahiplik üst -> çocuk, kota/sağlayıcı dizini); görev metnini `_term_input(auto=True)` ile tmux'a yazar; başarıda `web_ws.notify_status_changed` | Doğrulama sırası §1.3. Hata: başlatma düşerse `_discard` (`mark_stopped start_failed` + `forget_instance`); görev gitmezse `ops.stop` + `task_not_delivered` 502 |
| `/api/agents/send` | POST | human \| agent (yalnız kendi çocuğu); K2 | `ucli_agents.json` `last_input_at` | tmux girdi (`_term_input(exact=True, auto=True)`: maskeli girdi/parola istemi reddi) | `stopped` ise 409; `ag.fold_text` boş ise 400 |
| `/api/agents/status?name=` | GET | aynı | `ucli_agents.json` (okuma) + `{cwd}/{name}.status.json` + `{name}.jsonl` geçmişi + `--usage-log` günlüğü (`ucli_cost.log_path`) + `ucli_ask.pending` (`question.json`) | yok (salt okuma) | `{state: busy\|idle\|waiting_input\|stopped, cost_usd, turns[, question{header<=200,question<=2000}]}` |
| `/api/agents/result?name=` | GET | aynı | aynı (jsonl) | yok | `{state, answer}`; `answer` = son kullanıcı turundan SONRAki son boş asistan metni, en çok 256 KiB |
| `/api/agents/stop` | POST | human \| agent (yalnız kendi çocuğu); K2 | `ucli_agents.json` `status=stopped, reason=stopped_by_request` | `ops.stop(name)` = `_stop(exact=True)` -> `kill_session_and_parent` (SIGTERM + 10 sn) YALNIZ tam ad; `not_running` hatası yutulur | çalışmıyorsa yalnız işaretler. `web_ws.notify_status_changed` |

### 1.2 Kapsam kuralları (çağıran = agent)

- `_child_for`: ad boş/tür dışı 400 `name required`; kayıt yok ya da `rec.parent != çağıran üst` 404 `unknown agent` (başkasının çocuğunun varlığı sızmaz).
- `human` (panel token'ı) kayıtlı HERHANGİ bir çocuğa dokunur; `start` için `parent` gövdede şart (`parent required ...`).
- `start`, ajan çocuğu (`_aj<N>` adı) üst olamaz: 403 `an agent cannot start agents (depth limit 1)`; üst oturum çalışmıyor ya da `cli != ucli` 409
  `parent session is not running`; `mode=edit` yalnız üst `permission_mode == allow-edit` ise (403); üst `cwd` boşsa 409.

### 1.3 `start` doğrulama sırası (parite için sabit)

1 `model` boş 400; 2 `mode` read|edit değilse 400; 3 `task` (fold) boş 400; 4 model katalogda yok 400 `unknown model: <m>`;
5 `effort`: boş = `medium`; katalog desteklemiyorsa HATA DEĞİL: `medium` (varsa) ya da `""`, yanıta `effort_ignored` + `warning`; 6 üst çözümü (§1.2);
7 `ag.reserve_child` (kilit altında üst başına canlı çocuk <= 2, `<üst>_aj<N>` adı, `name_taken` atlama, `seq` artışı, kayıt `starting`, `_prune` en çok 50 durmuş kayıt/üst; sınır 429);
8 `emit_child` + `register` + `start`; 9 görev gönderimi. `cli_opts`: `service`, `ask_dir` (`ucli_agents_ask`), `ask_edit` (yalnız edit + `ucli_agents_ask_edit`), `max_cost_usd` (cap>0).
`parent_caps` üst sürecin argv'sinden (`read_cmdline(pid)`) okunur ve çocuğa kayda yazılır (`limit_to_caps`: çocuk üstten fazla yetki alamaz).

### 1.4 Yaşam döngüsü işlevleri (HTTP DEĞİL, süreç içi)

| İşlev | Tetik | Etki | Durum |
|---|---|---|---|
| `parent_closed(name, ops)` | `web._stop` / `_close_project` / `_retire` SONUNDA her öldürülen süreç için (web.py 2339, 3372, 3415) | çocuk adıysa yalnız `mark_stopped("stopped")`; üstse `_stop_children(parent, "parent_closed")` (canlı çocuk için `ops.stop`; hata atlanır) + `revoke_parent` (token dosyası sil + özet düş) + `_MISSES.pop`. Asla fırlatmaz | Rust planlayıcıda `Call::ParentClosed` + `Host::parent_closed` VAR; `RealHost` kancası bağsız (§2.4) |
| `reap(ops)` / `start_reaper(ops, 30 sn)` | `ucli-agents-reaper` daemon iş parçacığı (web.py 7177), `ag.enabled()` iken | (1) üst çalışmıyor art arda `_REAP_MISSES=2` gözlem -> `parent_closed`; (2) `is_live` değil -> `mark_stopped("exited")`; (3) `cost_usd >= max_cost_usd` -> `ops.stop` + `cost_cap`. Keşif (`ops.sessions`) hata verirse HİÇBİR ÜST kapatılmaz | Rust'ta YOK. Bellek durumu: `_MISSES` (süreç belleği; restart'ta sıfırlanır) |
| `issue_token(parent)` | ucli spawn yolu (`ucli_provider._agent_setup`) | token üret, 0600 dosya (`ucli_agent_tokens/<ad>`), özet kayda | Rust: `AgentRegistry::issue_token` HAZIR |
| `parent_for_token` / `revoke_parent` | `_agents_caller` / `parent_closed` | sabit zamanlı özet karşılaştırması / dosya sil + özet düş | Rust: HAZIR (`real/agents.rs`) |

## 2. Durum, iş parçacığı sahipliği, Rust'a taşıma

### 2.1 Durum yerleri

- `ucli_agents.json` = TEK doğruluk kaynağı (`parents{ad:{sha256,issued,seq}}`, `children{ad:{parent,status,created,cwd,model,service,effort,mode,max_cost_usd,parent_caps,last_input_at,stopped_at,reason}}`).
  Python `_LOCK` (RLock) + `file_lock(STATE_FILE)`; Rust `AgentRegistry` aynı `ucli_agents.json.lock` `flock`unu kullanır (iki dilde oku-değiştir-yaz bir arada güvenli; fark: kilit alınamazsa Rust hata döner). Bozuk defter ezilmeden `.corrupt-<özet>` kopya.
  Bu dosya SQLite'a taşınmaz (yeni özellik değil, mevcut belge; karar §4-S2). Token dosyaları `ucli_agent_tokens/` 0600.
- Süreç belleği: yalnız `_MISSES` ve reaper iş parçacığı. Başka hiçbir bellek durumu yok (`ops` durumsuz, her çağrıda `find_sessions` yeniden tarar).
- İş parçacığı: `ucli-agents-reaper` (30 sn). HTTP işleyicileri `ThreadingHTTPServer` iş parçacıklarında koşar; `start` BLOKLAYANDIR (spawn + `wait_stable` 25 sn'ye dek + `died_within`).
  Rust'ta: reaper bir `tokio` ya da `std::thread` zamanlayıcısı; `start` bloklayan çağrı, `spawn_blocking` ya da ayrılmış iş parçacığında (copsd çalışma zamanı kararı, C0).

### 2.2 Sıra (öneri; her adım ayrı geri dönüş)

1. **A0 okuma uçları** `models`, `status`, `result` (yan etkisiz; `AgentRegistry` okuma + `read_status_file`/`read_chat_history`/`ucli_ask::pending`/`usage_cost_usd` Rust karşılıkları; `start_block` hazır). Kimlik: `AgentRegistry::parent_for_token` + panel token'ı + K2 `agents.use`. `force_proxy` öneki `/api/agents/models,/api/agents/status,/api/agents/result`.
2. **A1 yazan uçlar** `send` (tmux `send_text`, `MaskGuard::RefuseMasked`, `exact`), `stop` (`apply_stop` kalıbı, `exact=true`).
3. **A2 `start`** (planlayıcı + uygulayıcı; `apply_start` yeniden kullanımı, `Host` genişletmesi §2.4). `reserve_child` Rust portu (kilit altında seq/ad ayırma).
4. **A3 yaşam döngüsü**: `parent_closed` (planlayıcı çağrısı + `Hooks::parent_closed` bağı) ve `reap` zamanlayıcısı. SIRA ÖNEMLİ: `parent_closed` kancası bağlanmadan C5c `stop/close/retire` Rust'a geçerse çocuklar yetim kalır (§3 risk R1).
5. Önkoşul: C5b (spawn) + C5c (kapatma) canlı ve temiz, bu yüzden bu belge bağlamayı başlatmaz. Python'u kapatma: reaper iki dilde AYNI ANDA koşmaz (Y1 devir: Python reaper `ucli_agents=off` ya da Rust'ın açık bayrağı; bir tane).

### 2.3 Mevcut Rust parçaları (yeniden yazma, ortak kullan)

- `cops-providers::real::agents::AgentRegistry` (token yarısı; `issue_token`, `parent_for_token`, `revoke_parent`, `child_parent_caps`, `token_file`, `with_diag`). EKSİK: `get_child/children_of/all_children`, `reserve_child`, `update_child`, `mark_stopped`, `is_live`, `_prune` (kayıt yarısı).
- `cops-providers::ucli`: `start_block`, `is_child_name`, `limit_to_caps`, `_agent_setup` karşılığı (`--allow-agents`, `UCLI_AGENT_URL/TOKEN`), `ucli_agents_enabled()`.
- `cops-ep-session`: `Host` özelliği, `apply_start`/`apply_stop`/`apply_reopen`/`apply_adopt`, `plan_*`, `RealHost` (özel soketli tmux testleri), `kill_session_and_parent` (`kill.rs`, `LibcOs` sinyalden önce `ProcFs::verify`), `trust.rs`.
- `cops-ep-term::resolve::find_for_action_with` (tam ad çözümü; kopya YOK).
- Bulunamadı: Rust `ucli_cost` günlüğünden USD okuma işlevi (`usage_cost_usd`) için tam eşleniğin yeri; `cops-providers` `ledger.rs` (`CostLedger`) pay yönetimini taşır, `--usage-log` toplamı ayrı denetlenmeli. `ucli_ask::pending` Rust karşılığı bulunamadı (`real/approval.rs` olası, doğrulanmadı).

### 2.4 Planlayıcı / uygulayıcı ayrımı

- Yeni crate önerisi `cops-ep-agents` (yol: `rust/crates/cops-ep-agents/**`). **Planlayıcı** (saf): `plan_start(ctx, body, caller) -> Plan{reply|calls}`, `plan_send`, `plan_stop`, `plan_status/result` (okuma bağlamı `Ctx`ten: sessions, kayıt, status dosyası, geçmiş, maliyet, bekleyen soru, zaman). `Call` yerine yeni enum `AgentCall::{Reserve, EmitChild, Register, Start{..cli_opts}, SendTask, Stop{name}, MarkStopped{name,reason}, UpdateChild, Forget}` (yan etki günlüğü, Y6 bayt bayt).
- **Uygulayıcı** `AgentHost` özelliği; gerçek uygulama `RealHost`un ÜSTÜNE kurulur (kopya yok): `start` = `cops-ep-session::exec::apply_start(fresh=true, hidden=true, cli_opts)`; `stop` = `apply_stop(exact=true)`; `send` = `RealHost::send_keys` (+`submit_pending`); `register/forget` = `Instances::record(origin=agent)`/`forget_instance`; `emit_child` = authz kancası (`cops-auth`; çok kullanıcıda sahiplik; kimliksiz spawn sahiplik doğrulanamazsa REDDEDİLİR, TBD#349).
- **`parent_closed` bağı:** `RealHost.hooks.parent_closed: Option<NameHook>` (`Fn(&str)`) `AgentHost::parent_closed(name)` ile bağlanır: çocuk adıysa `mark_stopped("stopped")`; üstse `stop_children` (HER çocuk için `apply_stop(exact=true)`, hata atlanır, çağıran düşmez) + `revoke_parent` + `MISSES.remove`. Kanca asla panik/hata döndürmez (Python "asla fırlatmaz"). `cops-ep-session::Hooks::with_ledger` bu kancayı bilerek boş bırakıyor (kod notu); bağ `Hooks { parent_closed: Some(..), ..with_ledger(l) }` ile yapılır. Döngü riski: `parent_closed` içinden `apply_stop` yeniden `Call::ParentClosed` üretir (çocuk adı kolu yalnız işaretler, üst kolu çocuğa inmez: sonlanır; vektörle sabitlenir).
- Kilitler: `reserve_child` kilidi (`ucli_agents.json.lock`) spawn kilidinden (`GuardLock`) AYRI ve ÖNCE alınıp bırakılır (Python: `reserve_child` kendi kilidini bırakır, sonra `_start` kilidi); iç içe tutma YOK (kilit sırası ihlali = kilitlenme).
- Zaman/saat: `Clock` sahte; `STARTING_GRACE_SECONDS=120`, `_RECENT_INPUT_SECONDS=4`, `_REAP_MISSES=2`, 30 sn reaper, 10 sn kill grace sahte saatle sınanır.

## 3. Python-parite vektörleri ve riskler

Test kaynağı: mevcut `py/tests/test_ucli_agents.py` (15 test) + yeni kehanet `tests/probe.py` (gerçek `web_agents.handle_*` + sahte `ops`; `spawn_session`, `kill_session_and_parent`, `uc.read_*`, `ucli_cost`, saat yamalı; yan etki günlüğü). Özel soket + sahte CLI betiği dışında gerçek oturuma ASLA dokunulmaz.

| # | Durum | Beklenen |
|---|---|---|
| V1 | `ucli_agents=off`, her uç | 403 `agents are disabled ...` (GET + POST) |
| V2 | token yok/yanlış | 401 `missing or invalid token` (kimlik katmanı) |
| V3 | models: anahtarlı hizmet + Evren canlı; anahtarsız hizmet; yinelenen id; `session_cap_refusal` -> `startable:false,reason` | listede sıra/alanlar bayt bayt; `efforts` yalnız low\|medium\|high, boşsa `_EFFORT_LEVELS` |
| V4 | status: yok olan ad / başka üstün çocuğu (agent) | 404 `unknown agent` (iki durum AYNI gövde) |
| V5 | status durumları: kayıt stopped; durum dosyası yok + tur yok; son tur user; son girdiden <4 sn sonra "idle"; `waiting_for_stdin`; bekleyen soru | `stopped`/`busy`/`busy`/`busy`/`idle`/`waiting_input` + `question` (200/2000 kırpma) |
| V6 | status `turns`: dosyada int/bool/yok | int ise o; bool/yok ise kullanıcı turu sayısı |
| V7 | result: asistan metni; ardından yeni kullanıcı turu (cevapsız) | `answer=""` (eski cevap sızmaz); 256 KiB kırpma |
| V8 | send: boş `text`; stopped; `ops.send` hatası; başarı | 400 / 409 `agent is stopped` / 502 / `{ok}` + `last_input_at` |
| V9 | stop: çalışıyor / çalışmıyor / `not_running` / başka hata | `ok` + `mark_stopped stopped_by_request`; hata = 502, kayıt DEĞİŞMEZ |
| V10 | start doğrulama sırası §1.3 (her kırmızı çıkış ayrı vektör: model/mode/task/unknown model) | sıra ve hata metinleri bayt bayt |
| V11 | start effort: desteklenmeyen / boş / desteklenen | `effort_ignored`+`warning` / `medium` / aynen; `medium` yoksa `""` |
| V12 | start üst: panel token'ında `parent` yok; çocuk adı üst; üst çalışmıyor; üst `cli != ucli`; edit + üst allow-edit değil; `cwd` boş | 400 / 403 / 409 / 409 / 403 / 409 |
| V13 | start sınır: 2 canlı çocuk + 3.; `name_taken` çakışması `_aj1`'i atlar; `seq` kalıcı; 51. durmuş kayıt `_prune` | 429 `live agent limit ...`; ad `_aj3`; en yeni 50 durmuş kalır |
| V14 | start başarı: çağrı günlüğü | `reserve` -> `emit_child` -> `register` -> `start(fresh,hidden,cli_opts)` -> `update_child(running,last_input_at)` -> `send(task)`; `notify_status_changed` |
| V15 | start spawn hatası / fırlatma / görev gönderilemedi | 502 + `_discard` (`start_failed`+`forget`) / aynı / 502 `task_not_delivered` + `ops.stop` + `mark_stopped` |
| V16 | `cli_opts` birleşimi: ask on/off, ask_edit (yalnız edit), cap 0/>0 | `service` her zaman; diğerleri koşullu; `parent_caps` kayda |
| V17 | `parent_closed`: üst (2 çocuk, biri canlı, biri durmuş) | yalnız canlı için `stop`; ikisi `mark_stopped`/`parent_closed`; token dosyası silinir; kayıt KALIR |
| V18 | `parent_closed`: çocuk adı; `ops.stop` fırlatır | yalnız işaret; hata atlanır, o çocuk işaretlenmez, döner |
| V19 | reap: üst 1 kez kayıp (1. gözlem) / 2 kez | kapatılmaz / `parent_closed`; `ops.sessions` hata verirse HİÇ kapatma |
| V20 | reap: `is_live` değil; `starting` <120 sn; cap aşıldı; `ops.stop` hatası | `exited`; canlı sayılır; `cost_cap` + `closed` listesi; hata atlanır, işaretlenmez |
| V21 | token: `parent_for_token` uzun (>256) / boş / geçerli; `revoke_parent` güvensiz ad (`../x`) | None / None / ad; dosya silinmez |
| V22 | `_state` bozuk defter/kayıt nesne değil | kapalı yön: `BAD_PARENT_RECORD` (spawn) ve `.corrupt-` kopya; çocuk kaydı bozuksa 404 (nesne değil sayılır) |

Riskler:
- **R1 yetim çocuklar:** C5c `stop/close/retire` Rust'a geçip `Hooks::parent_closed` bağsız kalırsa çocuk ajanlar üst kapanınca yaşar (Python sürekliliği reaper ile bile 2 gözlem/60 sn gecikir). Kanca bağlanmadan önce C5c bağı yapılmaz ya da reaper A3'ten önce Rust'a geçer.
- **R2 yanlış oturumu öldürme:** çocuk ajanlar HER ZAMAN tam adla (`exact=true`) durdurulur; taban eşleşmesi/`_recheck_targets` belirsizleşmesi = HİÇBİR kill. `pkill`, süreç ağacı, `/proc` ağacı ile "alt süreç bul" YOK; hedef yalnız `apply_stop` + `kill_session_and_parent`. `stop_children` yalnız kayıttaki `children_of(parent)` adlarını durdurur (ad `<üst>_aj<N>`; başka oturum adı asla). Pid yeniden kullanımı: pid yalnız kilit içi yeniden çözümden.
- **R3 token sızıntısı:** ajan token'ı hiçbir yanıta/günlüğe/hata metnine/`Debug`a girmez; yalnız Bearer başlığı; argv'ye girmez (env `$(cat dosya)`). Rust `Debug` türevi token alanı taşıyan türlerde olmamalı.
- **R4 kapsam sızıntısı:** ajan kendi çocuğu dışına dokunamaz; 404 aynı gövde (varlık sızdırmaz). Panel token'ı = insan: tüm çocuklar. Çok kullanıcı kipinde ajan token'ı `_principal()` yoksa da geçer (web.py 6295 notu), K2 yalnız çerezli insanda; Rust copsd-ent aynı davranışı vektörle sabitlemeli.
- **R5 çift reaper / çift yazan:** Python ve Rust aynı defteri `flock` ile korur ama iki reaper çocukları iki kez durdurabilir ve `_MISSES` bellek durumu paylaşılmaz; devir birimi tek (§2.2).
- **R6 blokaj:** `start` 25 sn+ bloklar; Rust çalışma zamanında async işleyici engellenmemeli (`spawn_blocking`).
- **R7 maliyet tavanı:** `cost_usd` yalnız Claude/Anthropic `--usage-log`undan; diğer hizmetlerde 0, yani cap uygulanmaz (Python ile aynı, kodda "alt sınır"); farkı gizleme.
- **R8 ayar yarışı:** `ucli_agents` kapalıyken çalışan reaper iş yapmaz ama `parent_closed` YİNE çağrılır (ayardan bağımsız çalışır); bu davranışı koru.

## 4. Açık sorular

Kod/tasarım (rsprov kendi karar verir, öneri):
- Q1 `ucli_agents.json` Rust'ta aynı JSON olarak mı (iki dilli `flock`, öneri) kalır? Python tamamen emekli olunca SQLite (`claudeops.db`) göçü; yeni DB kuralı yeni özellik içindir, bu mevcut belge.
- Q2 `cops-ep-agents` yeni crate mi, `cops-ep-session` içinde modül mü (öneri: yeni crate; `AgentHost` `RealHost`u kullanır, bağımlılık tek yön)?
- Q3 `parent_closed` kancası `Hooks` (kapanış) mi, ana işlev özellik nesnesi mi (öneri: `NameHook` bağı yeterli, A3'te)?
- Q4 `models_catalog` Evren canlı model listesi (ağ çağrısı) Rust'ta hangi önbellek süresiyle? Python `ucli_provider._live_models` TTL'i incelenmeli (BULUNAMADI bu belgede okunmadı).
- Q5 Reaper aralığı sabit 30 sn; Rust zamanlayıcısı `cops-periodic` ile birleşmeli mi, ayrı iş parçacığı mı (C7 kalıbıyla hizalanır)?

Sahip kararı gereken (TOBEDECIDED'a gider, cevaplı onay satırını AJAN YAZMAZ):
- S1 `/api/agents/*` dışa açık sözleşme (ucli istemcisiyle birebir); plan C6c "toplu onay S1": A0/A1/A2/A3 geçişleri ne zaman görünür kabul edilir (öneri: A0 sessiz, A2 sahibe görünür çünkü gerçek ucli spawn)?
- S2 `parent_closed` bağsızken C5c açılışı bloklansın mı (R1)? Öneri: evet, A3 (kanca) C5c'den ÖNCE ya da AYNI sürümde.
- S3 Python reaper'ın kapatılma yolu: `ucli_agents=off` mu (ajan özelliğini kapatır, yan etkisi büyük) yoksa yeni bir iç bayrak mı (Python'a yalnız hata düzeltmesi kuralı gereği Python'a bayrak eklenmez; TBD#?)? Öneri: Rust reaper "gölge" kipi önce, sonra devir penceresi.
- S4 Ajan token'ı için süre/yenileme (TBD#510 "token yenileme" cevapsız) bu iz kapsamına girer mi? Öneri: hayır, davranışı aynen taşı.
- S5 Çok kullanıcı kipinde ajan çağrısının sahiplik zinciri (`emit_child`, kimliksiz spawn REDDİ TBD#349) Rust'ta `ent_auth_rust_write` kapalıyken canlıya alınmasın; onay sahip kararı.
