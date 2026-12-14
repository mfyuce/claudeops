# rs-ep-session: C5b açılış + C5c kapatma (tasarım + kırmızı testler; bağ YOK)

Dal `rs/prov`, 6 Ara 2026. Plan: `docs/rust-wave3-plan.md` C5b/C5c (onay TBD#486 S5, S6). Salt kod okuması; Rust davranışı yok.
İskelet crate `rust/crates/cops-ep-session` (planlayıcı, her işlev `implemented=false`), testler `tests/parity_session.rs` + `tests/probe.py`.
Bağımlılık: C0 + C3 + C5a'nın 7 gün temiz çalışması (plan). Bu belge bağlamayı BAŞLATMAZ.

## 1. Yaklaşım: planlayıcı + uygulayıcı ayrımı

Python'daki uçlar karar ile yan etkiyi iç içe yapar (`_start`: çözüm, model/effort seçimi, spawn, güven diyaloğu, bekleme, `mark_started`).
Rust'ta iki katman: (a) **planlayıcı** (bu crate, saf; dosya yazımı hariç) kararı ve yapılacak çağrıların SIRALI listesini (`Call::{Spawn, Kill,
ParentClosed}`) üretir; (b) **uygulayıcı** (cops-providers + copsd; bu belgenin DIŞI) çağrıları yapar. Parite ölçüsü Y6: iki dilde aynı istek
dizisi için aynı çağrı günlüğü, bayt bayt. Python kehaneti (`probe.py`) gerçek `web._start/_stop/_close_project/_retire` işlevlerini koşar;
`spawn_session`, `kill_session_and_parent`, `guard_lock`, `_wait_stable`, `_died_within`, güven diyaloğu ve tarama yamalıdır; çağrılar günlüğe düşer.

## 2. Kapsam ve vektörler (25)

| Uç | Python | Vektörler |
|---|---|---|
| `/api/start` | `_start` | ok, `fresh`+`hidden`+model/mode/effort, cli değişince varsayılan model, kapalı/emekli/kayıtsız `not_active`, zaten çalışıyor, adaş çalışırken tam ad açılır, en |
| `/api/stop` (düz kol) | `_stop` | çalışmıyor, tam ad, tek taban adı, belirsiz (iki taban), tam ad + adaş (YALNIZ tam ad ölür), `exact` taban reddi, `exact` tam ad |
| `/api/close` | `_close_project` | çalışan (öldür + `models.tsv` yorumu), durmuş, zaten kapalı, emekli, tanımsız, belirsiz |
| `/api/retire` süreç kolu | `_retire` | çalışan, belirsiz, zaten emekli |

Test durumu (6 Ara 20:xx): `session_plans_match_python` YEŞİL (25/25 vektör, yanıt + ÇAĞRI SIRASI + roster/models bayt bayt Python ile eşit; `#[ignore]` kalktı),
`oracle_vectors_pin_python_behaviour` ve `oracle_kills_only_resolved_targets` YEŞİL. `plan_start/stop/close/retire` yazıldı; copsd'ye BAĞLI DEĞİL.
Hedef çözümü `cops-ep-term::resolve::find_for_action_with` (kopya yok; `ScanProbe` yalnız tarama + `instances.json` kaydı verir).
`Ctx` yeni alanlar: `display` (detect_display), `resolved_model` (resolved_model_for). Sınanmayan: kayıtlı instance kolu (`_stop_instance`, kodda var, vektörü yok),
`cli_opts`, çok kullanıcı kipi (`base_fallback=false` çağıranda ayrı bağlanmalı), çalışırken `_recheck_targets` yarışı (uygulayıcıda).

## 3. Hedef çözümü: yeniden yazma, ortak kullan

`web._find_running_for_action` (exact > unique_base > ambiguous > none; kayıtlı instance adı taban düşüşünden ÇIKAR; çok kullanıcıda yalnız tam ad)
Rust'ta zaten `cops-ep-term::resolve::find_for_action` olarak var (dalga 2, `Probe` kancalı). C5c yeni kopya YAZMAZ: ya o işlev bu crate'e
bağımlılıkla çağrılır ya da ortak crate'e çıkarılır (kopya = iki yerde ayrışan öldürme kuralı). `_recheck_targets` (kilit İÇİNDE yeniden çözüm,
`exact` ve belirsizleşme `None`) uygulayıcıda kilit altında çağrılır; planlayıcı iki çözümü (kilit öncesi/içi) ayrı girdi olarak alır. Bu belge
o çıkarmayı yapmaz.

## 4. Kapsam DIŞI (vektörlerde yok; bağlamadan önce eklenmeli)

- `/api/handover`, `/api/compact`, `/api/stop` `ho:true` kolu ve `human_stop_with_ho`, `ho-stop-<ad>` iş parçacığı (web.py 2509), `_stop_with_handover`: tmux
  yazımı, bekleme, 900 sn zaman aşımı, yeniden isteme. Python'da kalır ya da ayrı tasarım (Y6 kuru koşu: özel tmux soketi).
- `_new_chat`, `_adopt` (kill + yeniden açma), `_reactivate_and_start`, snapshot/resume (W99): C5b'nin kalanı; `_adopt` eski oturumu ÖLDÜRÜR, `_new_chat`
  ad üretir (`_NEW_CHAT_NAME_LOCK`). Vektörleri bu belgede yok.
- Güven diyaloğu (`trust_dialog.handle`), `ucli_cost` payı/`release`, `archive_session_files`, `inst_mod.mark_started`, `diag_log` çiftleri: uygulayıcı.
- Zaman: `_wait_stable` 5 sn kesintisiz, `EARLY_DEATH_SECONDS`, `GUARD_LOCK_ACQUIRE_TIMEOUT` 60 sn, `KILL_GRACE_SECONDS`: uygulayıcıda; sahte saatle sınanır.
- Enterprise: `SpawnRefused` 403 `spawn_refused`, kota (`QuotaGuard`), K5 olay sırası (`created/closed` yanıttan ÖNCE), uzak `host` dalları (Python'da, TBD#483/1).

## 5. Güvenlik ilkeleri (sahip kuralı, CLAUDE.md "Kill/Spawn")

- Öldürme YALNIZ `kill_session_and_parent` karşılığı (SIGTERM + 10 sn); `pkill` ve süreç ağacı yok; hedef tam ad ya da TEK taban eşleşmesi; belirsiz = HİÇBİR şey.
- `exact` (uzak değnekçi) tam ad değilse `no_exact_match`, taban düşüşü yok.
- Yarım kalan açılış yetim bırakmaz: uygulayıcı her adımı günlükler, hata yolunda Python'un temizlediğini temizler (`ucli_cost.release`, arşivlenen ucli dosyaları).

## 6. Geri dönüş ve onay

Alt adım başına `front_force_proxy` öneki + SIGHUP (C5b: `/api/start,/api/new-chat,/api/adopt`; C5c: `/api/stop,/api/close,/api/handover,/api/compact`).
Sahibe görünür: EVET (S5, S6). C5b ve C5c için C5a 7 gün temiz olmadan bağlanmaz.

## 7. İkinci kısım (6 Ara): handover, compact, new-chat, adopt planlayıcıları

`plan_handover(ctx, body, extra)`, `plan_compact`, `plan_new_chat`, `plan_adopt` (`src/ops.rs`); `session_plans_match_python` 25 + 29 = 54 vektör YEŞİL
(handover 10, compact 5, new-chat 5, adopt 7 + önceki 25 + 2). Yeni `Call::SendKeys{name,text}` (`text` = `provider.prepare_input(mesaj)`; ucli boşlukları tek aralığa indirir).
`Proc` + `sid`, `model`; `Ctx` + `today`, `tmux_backed`, `has_conversation`, `open_dialog`, `compact_command`, `has_jsonl`, `first_permission_mode`, `prepare_input`, `handover_message`
(hepsi sağlayıcı/ortam bilgisi çağırandan; planlayıcı saf). Kayıt yazımları planlayıcıda: new-chat `Instances::record(origin new_chat)`, adopt (açılış başarılı varsayımıyla)
instance `origin adopt` ya da iki TSV satırı. `created_at` karşılaştırmada sıfırlanır.
Uygulayıcıya kalan: `apply_handover_downgrades` (`downgrade.blocked`), `tmux_submit_pending`, `dismiss_stray_dialog`, compact bekleme (180 sn), adopt kuru-çalıştırma sonrası komut
kurulumu (`preview_only`), öldürme sonrası 6 sn bekleme + `_recheck_targets`, açılış doğrulaması; new-chat açılış başarısızsa `forget_instance`; adopt açılış başarısızsa kaydı YAZMA
(planlayıcı kaydı önden yazıyor: uygulayıcı planı çağrılardan SONRA kesinleştirecek şekilde bölmeli ya da kaydı geri almalı: bağlama öncesi karar).
Sınanmadı: kayıtlı-instance kaynaklı new-chat (`_new_chat_source` instance kolu, kodda var), türev adlı blueprint çıkarımı, `cli_opts`, `resolved_model` sağlayıcı yenilemesi, çok kullanıcı kipi.

## 8. Uygulayıcı (C5b açılış + C5c kapatma) tasarımı (6 Ara 21:xx; iskelet `src/exec.rs`, kırmızı `tests/executor.rs`)

**Mevcut parça (YENİDEN YAZMA):** `cops-providers::real::start::start_locked/start` Python `_start`ın kilitli çekirdeğini zaten taşır
(`spawn_session` + `wait_stable` 25 sn/5 sn kesintisiz + `died_within` `EARLY_DEATH_SECONDS` 10 sn + kota `release`, `Clock`/`SessionScan`
kancaları, kilit `GuardLock`). Eksik olanlar: (1) güven diyaloğu portu (Rust'ta yok; Python `trust_dialog.handle`), (2) `kill_session_and_parent`
(SIGTERM + 10 sn + SIGKILL, bg süreç, üst bash; Rust'ta yok), (3) `Call` günlüğünü yorumlayan katman, (4) kilit içi `_recheck_targets`,
(5) `mark_started`/`forget_instance`/adopt kaydı sırası. Bu belgenin `Host` özelliği (trait) (1)-(2)'yi ve cops-providers çağrılarını
tek kapıdan verir: gerçek uygulama copsd bağında `start_locked`'u `wait_open`a, `GuardLock`u `lock`a bağlar; kopya YOK.

**Sözleşme (`exec.rs`):** `apply_start(host, lang, plan, rec_is_instance)`, `apply_stop(host, lang, plan, name, exact)`,
`apply_reopen(host, lang, plan, adopt)`. Planlayıcı saf kalır; uygulayıcı `plan.calls`ı Python sırasıyla çalıştırır.

**Sıralar (testlerle sabit):**
- start: `lock(60)` -> `spawn` -> (yalnız claude) `trust(name, registered)` -> `wait_open` -> `unlock` -> (instance ise, başarıda) `mark_started`.
  `mark_started` kilit DIŞINDA, yalnız `Opened::Yes`. Python'da `trust == "unregistered"` `start_trust_unregistered` döner, kota DOKUNULMAZ
  (kodu sadık taşı; farkı TBD'ye yaz, düzeltme Python+Rust birlikte). `NoProc`/`DiedEarly` ayrı i18n anahtarı (`start_no_proc`, `start_died_early`) + `release`.
  `SpawnErr::Refused` = `diag start_refused` + `release` + `refusal` yanıtı; kilit HER çıkışta bırakılır. Kilit zaman aşımı = `{"ok":false,"error":msg}`, spawn YOK.
- stop: yan etkisiz ön çözüm (planlayıcıda) -> `lock(60)` -> `scan()` ile KİLİT İÇİ yeniden çözüm (`find_for_action_with`, kopya yok) ->
  yeniden çözümde belirsizleşme ya da (`exact` iken) tam ad yok = `ambiguous_name`, HİÇBİR kill -> yalnız YENİDEN çözülen pid'ler `kill`
  (planlayıcının eski pid'i ölmez: pid yeniden kullanımı, gpt-6 R06) -> `unlock` -> her hedef için `parent_closed`. Hedef gitmişse `ok` + boş sonuç.
- new-chat: açılış başarısızsa `forget_instance(name)` (kayıt yetim kalmaz). adopt: eski oturum kill (+6 sn bekleme + `_recheck_targets`) ->
  açılış -> kayıt YALNIZ açılış `Opened::Yes` ise `commit_record`. Karar (§7'deki açık soruya): planlayıcı kaydı önden yazmaya devam eder,
  ama dönüş değerine "geri alınabilir" kayıt tanıtıcısı eklenir; uygulayıcı başarısızlıkta geri alır. İlk sürümde `Host::commit_record`
  yalnız başarıda çağrılır, yani bağ öncesi planlayıcı kaydı ERTELEMELİ (ayrı iş: `plan_adopt` kaydı `Plan.record` alanına taşır).

**Güvenlik (sahip kuralı):** testler ve uygulayıcı gerçek oturuma ASLA dokunmaz. Gerçek `Host` (tmux/spawn) yalnız özel tmux soketiyle
(`tmux -L cops-test-<rastgele>`) ve sahte CLI betiğiyle kurulabilir; soket adı `cops-test-` ile başlamıyorsa kurucu REDDEDER (kırmızı test
bağda eklenir: `private_socket_required`). `kill` yalnız `kill_session_and_parent` karşılığı; `pkill`/süreç ağacı yok; `exact` ve belirsizlikte kill yok.
Saat: `Clock` sahte (5 sn kesintisiz, 10 sn erken ölüm, 25 sn bekleme, 60 sn kilit, 10 sn grace gerçek beklemeden sınanır).

**Sınırlar / sıra:** (a) trust diyaloğu + kill Rust portu (rs/proc ya da rs/tmux ile çakışmamak için cops'a danışılır); (b) `Plan.record`
bölünmesi; (c) copsd bağı: `front_force_proxy` önekleri §6, C5a 7 gün temiz olmadan YOK. Testler 15 (start 8, stop 5, reopen 2);
hepsi `#[ignore]` kırmızı, uygulayıcı yazılınca kalkar.

## 9. Kapanış parçaları (6 Ara 22:xx): trust, kill, adopt, geri alma

- `trust.rs` (Python `trust_dialog.handle` portu; `TrustIo` enjekte; Python ile aynı örnek metinlerde `is_trust_dialog/yes_option/yes_moves` aynı sonuç) ve `kill.rs` (`kill_session`, `kill_session_and_parent`; `Os` + `Env` arkasında). Gerçek `LibcOs` sinyalden HEMEN önce `ProcFs::verify` (starttime + uid) ister; clippy.toml yasağına tek gerekçeli `allow`. `Env` (tmux `kill-session -t =ad`, dış pencereler, `bg_pid`, `tmux_backed`) copsd bağında uygulanır: hedefler hep TAM ad.
- Python farkı: `AccessDenied` kaçışı (temizlik sonrası çağırana fırlatma) Rust'ta `already_dead`e çevrilir; çağıran bunu yutuyordu zaten.
- `Plan.undo` (`Undo::Instance|Roster`): `plan_adopt` kaydı önden yazmaya DEVAM eder (dosya parite testleri bayt bayt), açılış başarısızsa `apply_adopt` geri alır (`forget_instance` / `forget_roster_rows`), başarıda `commit_record`. Python kaydı açılıştan sonra yazar: gözlenen son durum aynı.
- `apply_adopt(host, lang, plan, old_name)`: kuru çalıştırma `Spawn` (eski oturum ölmeden, pay her durumda geri) -> `lock` -> kilit içi `_recheck_targets(old_name)` (belirsiz/boş = hiçbir şey ölmez) -> kill -> herhangi biri `already_dead` değilse 6 sn -> gerçek spawn -> `wait_stable` (adopt'ta erken-ölüm izleme YOK, Python gibi) -> `unlock`.
- TBD#490 (sahip: (a)): `start_trust_unregistered` yolunda Rust kotayı geri verir; Python düzeltmesi copsdev'de. Testler: `executor` 19, `kill_trust` 10, parity 3; clippy `-D warnings` + fmt temiz.

## 10. Y6 yürütücü paritesi (11 Ara gece): Python ile 3 fark düzeltildi
- `tests/parity_exec.rs` (25 vektör: start 8, stop 7, new-chat 4, adopt 6): Python `web._start/_stop/_new_chat/_adopt` yan etki günlüğü + yanıt + roster/models/instances bayt bayt = Rust `apply_*` sahte `Host`. Çeviri tablosu dosya başında.
- Düzeltilen Rust farkları: (1) start spawn reddinde sıra `lock, spawn, unlock, diag, release`; (2) adopt ön doğrulama reddinde önce log sonra release; (3) `apply_reopen` Python `_new_chat` gibi: `lock, spawn, wait_stable, unlock`, trust/`died_within`/`start_refused` YOK, açılmazsa `newchat_start_failed` ve instance kaydı KALIR ("Geçmiş'ten devam"); `forget_instance` yalnız kilit alınamazsa ya da spawn reddedilirse. §8'deki "açılış başarısızsa forget_instance" cümlesi bu kadarla daralır.
- Sınır: Python `_start` `OSError`ü yakalamaz (Rust `SpawnErr::Other` yanıt yapar), `_new_chat` `"TürAdı: mesaj"` döner; vektör yok. Python `start_begin/end/failed`, `stop_begin/end` tanılama olayları Host sözleşmesinde yok.

## 11. copsd bağı (13 Ara 2026, rs-prov): hazır, anahtar KAPALI
- Kanca `rust/crates/copsd/src/session_hook.rs`, kayıt `routes::register_session`. İki ayrı etkinleştirme dosyası (durum dizininde, copsd açılışında okunur):
  `front_session_open` = C5b (`/api/start`, `/api/new-chat`, `/api/adopt`), `front_session_close` = C5c (`/api/stop` yalnız `force:true`/`exact:true` kolu).
  Çok kullanıcı kipinde ya da `--dist`/`HOME` yokken kaydedilmez. Geri dönüş: `front_force_proxy` + SIGHUP (C5a gibi). `/api/close`, `/api/retire`,
  `/api/handover`, `/api/compact` BAĞLANMADI (uygulayıcısı yok ya da tmux gönderimi + bekleme gerekir), Python'da kalır.
- Gerçek yan etkiler: `SpawnRuntime` (süreç başına tek) + `RealHost` (`GuardLock`, `kill_session_and_parent`, `trust::handle`, `wait_stable`/`died_within`);
  açılış bağımlılıkları (`SpawnDeps`) istenen cli'nin kataloğuyla açılış anında kurulur. Oturumlar `RouteCtx::tmux` soketinde (canlı `-L cops`).
- Python'a BIRAKILAN (yan etkiden ÖNCE karar): uzak `host`; `/api/stop` `ho:true` ve düz kol (`human_stop_with_ho`, değnekçi devir kuralı);
  ucli açılışı (maliyet payı süreç başına, iki defter tavanı aşabilir; `fresh` arşivi, `_with_ucli_error`); dolu `cli_opts` (`validate_cli_opts` yok);
  ucli alt ajan ilişkisi olan oturumun durdurulması (`agent_related`: çocuk adı, token dosyası, `ucli_agents.json` üst/çocuk kaydı; belge bozuksa
  kapalı yön). İlişki yoksa Python `parent_closed` no-op'tur, Rust'ta no-op bağlandı.
- Gövde Python dispatch'i gibi süzülür: start `hidden` iletilmez (Python HTTP'de hep False); new-chat `base` -> planlayıcı `name`; adopt `name` -> `old_name`;
  ön denetimler `base_required`/`name_required` 400.
- Canlıya almadan ÖNCE (copsdev; C5a 7 gün temiz olduktan sonra): (1) copsd-ent enterprise K14 oturum MCP'sini (`attach_mcp_to_sessions("notes", ...)`,
  `is_migrated_cwd`) Rust spawn kancasına (`cops_providers::hooks::Hooks::session_mcp`) bağlamadan `front_session_open` AÇILMAZ: yoksa göç etmiş projede
  Rust'ın açtığı claude oturumu notes araçlarını almaz. (2) Python `start_begin/end`, `stop_begin/end` tanılama olayları Rust'ta yok. (3) new-chat ad kilidi
  süreç içi (Python `_NEW_CHAT_NAME_LOCK` de öyle): Python (değnekçi içeriden `_new_chat` çağırır) ve Rust aynı gün aynı önekle aynı anda üretirse ad yarışı.
  (4) `db` kipinde tanı günlüğü aynası (`StateDocStore::diag_mirror`) bağlanmadı; `DiagLog::from_env` kullanılır. (5) Yükte ölç: açılış isteği ~25-35 sn
  `spawn_blocking`te bekler (Python'da da aynı).
- Testler: `copsd` birim (`agent_related` kapalı yön, gövde yardımcıları), uçtan uca `tests/c5bc_e2e.rs` (gerçek ikili, özel tmux soketi `cops-test-*`,
  sahte terminal/CLI; gerçek oturuma dokunmaz).

## 12. Canlı ön koşulları kapandı (14 Ara 2026, rs-prov) — kodda, anahtar KAPALI
- (1) K14: `copsd::Hooks::session_mcp` (`cops_providers::hooks::SessionMcpFactory`, her açılışta taze `SessionMcpEntry` listesi) + `session_open_block` (`Some(neden)` = MCP Rust'ta kurulamıyor, C5b KAYDEDİLMEZ, istek Python'a gider; C5c etkilenmez). Çekirdek eklentiyi import ETMEZ; enterprise `copsd-ent` fabrikayı verir (notes: `projects.migrated=1` kökü/altı). `SessionHook` her açılışta `SpawnHooks.session_mcp`e koyar.
- (2) `Host::diag` (varsayılan no-op) + `RealHost`: `start_begin/start_end` (`run_spawn`), `stop_begin/stop_end` (`apply_stop`), Python `diag_log` alanlarıyla; spawn reddi/hatasında `start_end` YOK, belirsiz/`exact` yok'ta `stop_end` YOK (Python erken dönüşleri). Testler `cops-ep-session/tests/executor.rs`.
- (3) `SessionHook` tanı günlüğü `StateDocStore::diag_mirror` ile aynalanır (db/dual; files'ta no-op).
- Hâlâ açık: new-chat ad kilidi süreç içi (§11 madde 3), yükte 25-35 sn ölçümü (madde 5).

## 13. W99 `POST /api/snapshot/resume` (15 Ara 2026, rs-prov) — kodda, anahtar KAPALI, canlı yok
- **Ne:** Python `web._snapshot_resume` bire bir Rust'ta: `cops-ep-session::resume` (`snapshot_resume` orkestratörü, `ResumeEnv` kapısı, `start_session`, `parse_saved_at`). Sıra: `saved_at` seçimi (`get_snapshot` = `saved_at` eşitliği Python `==` gibi, `1 == 1.0 == True`, `nan` hiç eşleşmez; verilmezse son kayıt; kayıt yok/eşleşmiyor = `snapshot_not_found`, oturum yok = `no_snapshot`) -> satır başına: boş ad atla, canlıysa `already_running`, 863 `superseded` (aynı türev taban + aynı boş olmayan cwd'de snapshot'tan sonra açılmış canlı oturum), fleet'te yok + instance'ta yok: türev adlıysa `Instances::record(origin=snapshot, blueprint=infer_blueprint | diag ön ekinde None, cli geçersizse claude)`, değilse `_register_project` (`cops_ep_registry::register`, hata gövdesi satıra `failed` + `error`), fleet'te kapalı/emekli ise `Models` sonra `Roster` iki TSV TEK kilitte aktive, sonra snapshot'ın KENDİ model/permission_mode/effort/cli alanlarıyla `start_session` (= mevcut `plan_start` + `apply_start`; `copsd` `Kind::Start` kolu da artık aynı işlevi çağırır, kopya yok; `hidden` Python `/api/start`ın aksine BURADA iletilir) -> `started`/`failed`. Yanıt: `ok, results, started, already_running, failed, mirrors:[], mirrors_*:0` (anahtar sırası Python gibi).
- **Bayat durum (bilerek Python gibi):** `fleet` ve canlı tarama döngüden ÖNCE bir kez alınır (aynı adı iki kez içeren snapshot'ta ikinci blueprint kaydı `already_registered` olur; ikinci `acik` satırı `already_running` HATASIYLA `failed` olur); `_start`/`_register_project` her çağrıda taze tarar (`ResumeEnv::with_start/scan`).
- **Python'a BIRAKILANLAR (yan etkiden ÖNCE karar, `Resumed::Defer`; istek Python'a gider):** (1) boş olmayan `mirrors` (cops watch pencereleri, `_snapshot_resume_mirrors`; yalnız-mirror snapshot dahil); (2) uzak `host`: `snapshot/*` Python'da zaten host-routed DEĞİL (`web_hosts.HOST_ROUTED_PATHS` dışı), gövdedeki `host` yok sayılır, bırakılacak uzak kol yok; snapshot oturum satırları bu makinenindir; (3) ucli: açılacak (canlı/superseded olmayan) HERHANGİ bir satırın seçeceği cli ucli ise (satır cli'si ya da kayıtlı kaynak cli) TÜM istek Python'a (ucli maliyet payı süreç başına, `fresh` arşivi; yarım iş bırakmamak için ön denetim döngüden önce); (4) dolu `cli_opts`: resume gövdesi/satırı `cli_opts` taşımaz (Python `_start`a vermez), ayrı kural gerekmedi; (5) çok kullanıcı kipi: `SessionHook::new` bu kipte hiç kaydetmez (§11); (6) beklenmeyen şekilli kayıt: liste olmayan `sessions`/`mirrors`, sözlük olmayan oturum öğesi (Python `AttributeError`/500 verirdi), okunamayan roster, BigInt `saved_at` (Python `OverflowError`).
- **copsd bağı:** `session_hook::SnapshotResumeHook` (ayrı kanca, `SessionHook::resume_hook`); etkinleştirme dosyası `front_snapshot_resume` (durum dizini, açılışta okunur, varsayılan KAPALI; `front_session_open` ŞART DEĞİL ama K14 kuralı geçerli: `session_open_block` doluysa kaydedilmez, çok kullanıcıda kaydedilmez, `--dist`/`HOME` şart). Geri dönüş: `front_force_proxy` dosyasına `/api/snapshot/resume` + SIGHUP. **Rota süre sınırı 2 saat** (vekil varsayılanı 60 sn bir istekte 2+ oturum açılışını 503 ile keserdi, iş sürüp istemci yeniden denerdi; Python'da sınır yok). Snapshot geçmişi `cops_ep_status::snapshot_entries` (= `snapshot._load_all`: db-hazır belge ya da dosya, legacy göç yalnız dosya hiç yokken). 400 `saved_at must be a number` Python dağıtımı gibi (`float()` TypeError/ValueError). K5 olayı YOK (`/api/snapshot/resume` `EVENT_PATHS`te yok); yanıt `ok` ise durum yayını uyandırılır (`_json_notify`).
- **Bulunan farklar / notlar:** (a) Python `_snapshot_resume` kilit zaman aşımı/kayıt yazım hatalarını (`LockError`) yakalamaz (istek 500); Rust o satırı `failed` + `error: "io: ..."` yapar ve devam eder (sınanmadı: vektör yok). (b) Döngü içinde ön denetimden sonra seçilen cli ucli'ye dönerse (yarış) Python'a dönülemez: satır `failed` olur, oturum AÇILMAZ. (c) Kullanıcı notu "snapshot LIST ucu cops-ep-status/src/snaplist*" bu dalda YOK: `0289575d` yalnız `rs/state` dalında. Okuyucu `docs.rs::snapshots_all` çıkarımı o commit'in AYNI hunk'ıyla (özel `snapshots_all`) bu dala alındı + ayrı `snapshot_entries` (dosya sonu, birleşmede çakışmaz); `snaplist.rs`/`routes` kaydı alınmadı. (d) Python `_snapshot_resume_mirrors` ve `port` parametresi Rust'ta yok (mirror yok). (e) `rec_is_instance` (mark_started) kuralı `start_session`ta `/api/start` ile aynı.
- **Parite:** `tests/parity_resume.rs` + `tests/probe_resume.py`: gerçek `web._snapshot_resume` (+ gerçek `_start`, `_register_project`, `record_instance`, roster/models yazımı; `spawn_session`, `kill`, kilit, `_wait_stable`, `_died_within`, güven diyaloğu, `mark_started`, `diag_log`, `time.sleep` yamalı; spawn edilen oturum taramaya eklenir), Rust `snapshot_resume` + sahte `Host`; yanıt + yan etki günlüğü + `roster.tsv`/`models.tsv`/`instances.json` bayt bayt eşit. 39 vektör: kayıt yok / saved_at yok-var-eşleşmeyen / metin "100" / float / `true` / "nan" / "abc" / dizi (400), boş oturum, son kayıt seçimi, already_running, superseded (cwd aynı/farklı), türev instance (blueprint çıkarımı, `diag`, bilinmeyen cli), blueprint kaydı (yeni, geçersiz ad, klasör yok, boş cwd, model kötü karakter), kapalı/emekli aktivasyon, aktif blueprint, var olan instance (`mark_started`), start başarısızlıkları (no_proc, erken ölüm, spawn reddi, güven kayıtsız, kilit zaman aşımı), karışık liste + sayaçlar, aynı ad iki kez (bayat fleet), `hidden`, dizge olmayan alanlar, İngilizce, bozuk/sözlük olmayan `snapshots.json`. Ek birim testleri: 8 Python'a bırakma durumu (yan etkisiz), ucli olmayan satırın ucli metni taşıması.
- **Uçtan uca:** `copsd/tests/snapshot_resume_e2e.rs` (gerçek ikili, özel soket `cops-test-<pid>`, sahte CLI `cli=shell`, `c5bc_e2e` yalıtımı): dosya yokken 502; dosya varken 401, 400, `snapshot_not_found`, üç oturum (blueprint + türev instance + yeni blueprint) açılır ve `already_running`; mirrors/ucli 502 ve oturum açılmaz; `front_force_proxy` geri dönüşü.
- **Canlıya almadan önce (copsdev):** §11/§12'deki ön koşullar geçerli (K14 oturum MCP'si bağlı olmadan `front_snapshot_resume` AÇILMAZ: yoksa `session_open_block` zaten kaydı reddeder). Ölçülecek: N oturumlu snapshot'ta toplam süre (oturum başına ~25-35 sn, ardışık). `rs/state` birleşince `snapshots_all`/`snapshot_entries` çakışması beklenmez (aynı hunk).

## 14. W92 `POST /api/snapshot/save` (15 Ara 2026, rs-prov) — kodda, anahtar KAPALI, canlı yok
- **Ne:** Python `web._snapshot_save` + `_live_snapshot_entries` + `_live_mirror_entries` + `snapshot.save_snapshot(kind="manual")` bire bir Rust'ta: `cops-ep-session::save` (`snapshot_save` orkestratörü, `SaveEnv` kapısı, `transcript_model_effort`). Sıra: tarama (`find_sessions(measure_cpu=False)`) -> her satır `{name, cwd, model, permission_mode, effort, cli}` (alan sırası Python gibi; `None` -> `null`) -> claude'da `sid` doluysa model/effort `<sid>.jsonl` TAM eşleşirse transkriptin CANLI değeri (`Live::jsonl_path_for` + `last_assistant_model/_effort`, `since` yok; `... or argv`: boş/bulunamayan argv'ye düşer; sid `/` ya da NUL içerirse argv) -> aynalar (`running_mirrors()` anahtarları `host:ad`, `partition(":")`, `local` ve boş host/ad düşer, `(host, ad)` sıralı) -> `FileLock(snapshots.json)` (`<durum>/snapshots.json.lock`, 30 sn) -> `_backup_if_corrupt` (ham dosya var, boş değil, UTF-8 JSON listesi değilse `.corrupt-<sha8>` kopyası; kip ne olursa olsun) -> `_load_all` (`cops_ep_status::snapshot_entries`: db-hazır belge ya da dosya, legacy `last_snapshot.json` göçü yalnız ne dosya ne DB varken, bellekte) -> girdi `{saved_at, kind:"manual", sessions, mirrors}` eklenir, son 50 kalır -> `StateDocs::write("snapshots", ...)` (`files|dual|db`). Yanıt `{ok, saved_at, count, mirrors}` (`mirrors` = normalleştirme ÖNCESİ sayı, Python gibi). Hata gövdesi YOK (Python da yok: `ok` hep true).
- **Aynalar X araçsız:** Python aynalara `xwininfo`/`wmctrl` ile DEĞİL süreç taramasıyla (`mirrors.running_mirrors`: `python -m claudeops watch host:ad` cmdline'ı) bakar; Rust `cops_procscan::mirrors::running_mirrors` (aynı kural, parite testli). Bu uçta hiçbir X aracı çağrılmaz (e2e nöbetçileri `wmctrl/xdotool/xwininfo` doğrular). Bu yüzden "X araçları trait arkasında" gerekmedi: taramanın kendisi `SaveEnv::mirrors`.
- **Python'a BIRAKILANLAR (`Saved::Defer`; kalıcı yan etkiden ÖNCE ya da yazım düşünce, Python aynı işi yeniden yapar):** (1) tarama düştü (`proc_root_error`; Python `find_sessions` istisna atardı); (2) taramada YENİ öğrenilen agy eşlemesi (`agy_learned` boş değil: Python `agy_sids`e yazar, Rust yazmaz; ilk istek Python'a gider, eşleme kalıcılaşır, sonrakiler Rust'a döner); (3) kilit alınamadı (Python `LockError` 503 gövdesini kendisi üretir); (4) geçmiş okunamadı; (5) yazım hatası, KALICI DB hatası dahil (db kipinde DB dosyası yoksa Rust DB'yi YARATMAZ: Python yaratıp yazar; `dual`'da DB yoksa yalnız dosya yazılır, dosya doğruluk kaynağı olduğundan sonraki okuma DB'yi uydurur). Çok kullanıcı kipi `SessionHook::new`de kaydedilmez (§11). Yan etkisi önceden olan tek şey idempotent `.corrupt-<sha8>` kopyasıdır.
- **KAPSAM DIŞI:** `_save_closing_snapshot` (SIGTERM işleyicisi, Python süreç yaşam döngüsü: panel kapanırken `kind="closing"` kaydı, "son kayıtla aynıysa atla" karşılaştırması `_same_sessions/_same_mirrors`). Rust bunu YAPMAZ; canlıda Python süreci çalıştıkça işleyici onu yazar. Python süreci tamamen kalkarsa kapanış kaydı da kalkar (sahip kararı gerekir).
- **copsd bağı:** `session_hook::SnapshotSaveHook` (`SessionHook::save_hook`); etkinleştirme dosyası `front_snapshot_save` (durum dizini, açılışta okunur, varsayılan KAPALI; oturum AÇMAZ: K14 `session_open_block` geçerli değil, ama `--dist`/`HOME` şartı ve çok kullanıcı reddi `SessionHook::new` ortak). Gövde Python dispatch'i gibi ayrıştırılır (geçersiz JSON/nesne değil = 400; içerik kullanılmaz, gövdedeki `host` yok sayılır: `snapshot/*` host-routed DEĞİL). Yanıt `ok` ise durum yayını uyandırılır (`_json_notify`). K5 olayı YOK. Geri dönüş: `front_force_proxy` dosyasına `/api/snapshot/save` + SIGHUP. Yazım bloklayıcı iş `spawn_blocking`te (FileLock iş parçacığına bağlı).
- **Parite:** `tests/parity_save.rs` + `tests/probe_save.py`: gerçek `web._snapshot_save` (`find_sessions`, `mirrors.running_mirrors`, `snapshot.time.time` yamalı; jsonl'lar GERÇEK dosya, gerçek `claude_provider` okuyucuları) = Rust `snapshot_save` (sahte tarama + gerçek `Live`/`RealProbe` transkript okuyucusu + gerçek `snapshot_entries`). Yanıt + `snapshots.json*` dosyaları (bayt bayt, `.corrupt-*` kopyaları dahil) + DB `snapshots` belgesi eşit. 44 vektör: boş filo, claude argv/canlı jsonl, sid var-jsonl yok, başka sid, effort başka modelden taşınmaz, synthetic/sidechain, bozuk satırlar, boş dosya, sayısal effort, sid `../x`/boş, None alanlar, Türkçe cwd kodlaması, ucli/agy/copilot/codex jsonl yok sayılır, karışık + yinelenen ad, aynalar (uzak/yerel/sıralama/`ad:ek`/bozuk spec), geçmişe ekleme, budama 49/50/60, dict olmayan öğeler, float/BigInt biçimleri (`1e16`, `2.0`, 20 haneli tam sayı), bozuk/liste-olmayan/boş/boşluk dosyası, legacy göç (4 durum), `dual` (3), `db` (6: lazy içe aktarım, DB dosyadan farklı, bozuk dosya + DB var/yok, budama). Ek birim testleri: tarama düşünce yan etkisiz Defer, geçmiş okunamaz Defer, db'de DB yok = Defer + DB yaratılmaz. Mutasyon denemesi: `MAX_SNAPSHOTS` 49 ve `local` süzgecinin kalkması 6 vektörü kırdı.
- **Uçtan uca:** `copsd/tests/snapshot_save_e2e.rs` (gerçek ikili; `snapshot_resume_e2e` yalıtımı: geçici durum/HOME/tmux soketi, `env_clear`, X aracı nöbetçileri; tarama GERÇEK `/proc` okur, salt okuma): dosya yokken 502; 401; 400 (bozuk JSON, nesne değil); ilk kayıt (yanıt = dosya: `saved_at`, `count`, `mirrors`, anahtar kümesi); ikinci kayıt eklenir; 50 kayıtlı geçmişte en eski düşer; bozuk geçmişte `.corrupt-<sha8>` kopyası; `front_force_proxy` geri dönüşü (dosya değişmez); nöbetçiler çağrılmadı, tmux oturumu açılmadı.
- **Bulunan farklar / notlar:** (a) Python `_load_all` legacy göçünde `time.time()` ayrı çağrıdır (girdi damgasından mikrosaniye farklı); Rust aynı `now`ı kullanır (yalnız `last_snapshot.json`da `saved_at` yokken görünür; parite testinde damga sabit). (b) Python `_live_mirror_entries` istisnada boş döner ve `mirror_entries_failed` tanı olayı yazar; Rust'ta başarısız olabilecek adım yok (okunamayan süreç atlanır, sonuç aynı). (c) Rust taraması `agy_sids` öğrenmesini yapmaz (Python `find_sessions` yazar): yeni öğrenme olan istek Python'a bırakılır (yukarıda). (d) `find_sessions` Rust portu (`cops-procscan`) ve `Live::last_assistant_*` (`cops-providers`) bu ucun sorumluluğu değil, mevcut parite testlerine dayanır; bu uçta jsonl okuyucusu uçtan uca yeniden sınandı. (e) Python'a özellik eklenmedi.
- **Canlıya almadan önce (copsdev):** `front_snapshot_save` dosyası açılmadan önce aynı fleet'te Python ve Rust yanıtlarını yan yana çalıştırıp `snapshots.json` girdisini karşılaştır (canlıda sınanmadı); kapanış kaydı (kapsam dışı) için Python süreci çalışmaya devam etmeli.

## 15. W76 `POST /api/diag/ask` (15 Ara 2026, rs-prov) — kodda, anahtar KAPALI, canlı yok
- **Ne:** Python `web._diag_ask` bire bir Rust'ta: `cops-ep-session::diag` (`plan_diag_ask`, `DiagEnv`, `Asked`) + `exec::apply_diag_ask`. **Düzeltme:** görev tanımı "`_new_chat`i çağırır" diyordu; gerçek `_diag_ask` `_new_chat`i ÇAĞIRMAZ (kendi ad üretimi, kendi `spawn_session(prompt=...)` çağrısı). Ortak olanlar yeniden kullanıldı: `known_names`/ad üretimi kuralı (`ops::known`), `spawn_kv`, `Instances::record`, new-chat'in kilitli açılış gövdesi (`exec::reopen`, iki çağıran için hata politikası parametreli: kopya yok).
- **Sıra (Python gibi):** `cli` = `str(data.get("cli",""))`.strip(), `PROVIDERS`ta değilse `claude` -> ad `diag<gün>[_N]` (çakışma: roster + instance + canlı oturum adı/tabanı) -> model = sağlayıcı varsayılanı, izin kipi = sağlayıcının İLK kipi, effort = sağlayıcı varsayılanı -> istem (aşağıda) -> `Instances::record(blueprint=None, cwd=REPO_DIR, origin="diag")` -> `lock(60)` -> `spawn_session(name,cwd,model,display,permission_mode,effort,force_new=True,prompt,cli)` (`cli_opts`/`hidden` YOK) -> `wait_stable(25)` (güven diyaloğu YOK, erken ölüm izlemi YOK, kota geri verme YOK) -> `unlock` -> başarıda `diag_log("ask", name=, cli=)` -> `{ok,name,kind}`. `lang` gövdedeki `lang=="en"` kuralı.
- **İstem:** başlık satırı, `- web sunucu: pid= uptime=s`, `- gnome-terminal-server: pid= uptime=s` ya da `çalışmıyor`, penceresiz oturumlar satırı (yalnız boş değilse), `- son diag-log kayıtları:` + son 10 satır (`  ` girintili; yalnız boş değilse), boş satır, `Kullanıcının sorusu: <strip>` ya da `Kullanıcı ek bir soru yazmadı — ...`. Soru KIRPILMAZ (Python da kırpmaz; 14 KB'lık vektör). Dizge olmayan alanlar Python `str()` gibi (`null`->`None`, sayı, `repr`).
- **Hata politikası (new-chat'ten FARKLI, vektörlü):** kilit zaman aşımı = `{ok:false,error}` ve instance kaydı KALIR (new-chat siler); spawn reddi (`ValueError`) = kayıt silinir + `refusal`; açılmadı = `newchat_start_failed` + kayıt KALIR.
- **Python'a BIRAKILANLAR (yan etkiden ÖNCE, `Asked::Defer`):** (1) ucli açılışı (maliyet payı süreç başına; kayıt bile yazılmaz, birim + e2e testli); (2) roster okunamadı / instance kaydı yazılamadı. Uzak `host`: `/api/diag/ask` Python'da host-routed DEĞİL, gövdedeki `host` yok sayılır (vektör: `host-yok-sayilir`); `cli_opts` `_diag_ask`ta okunmaz (vektör: `cli-opts-yok-sayilir`); çok kullanıcı kipinde ve K14 `session_open_block` doluyken kanca KAYDEDİLMEZ (`front_session_open` kalıbı).
- **copsd bağı:** `session_hook::DiagAskHook` (`SessionHook::diag_ask_hook`), etkinleştirme dosyası `front_diag_ask` (durum dizini, açılışta okunur, varsayılan KAPALI; `front_session_open` ŞART DEĞİL), `routes::register_session`. Geri dönüş: `front_force_proxy` dosyasına `/api/diag/ask` + SIGHUP. K5 olayı YOK (`EVENT_PATHS`te yok); yanıt `ok` ise durum yayını uyandırılır. Ad üretimi + kayıt `new_chat` muteksi altında (Python `_diag_ask` kilitsiz; Rust new-chat ile aynı kilidi paylaşır, zararsız). Gövde ayrıştırma `parse_json_body` (400 gövdeleri Python gibi).
- **Bulunan farklar / notlar:** (a) **web pid/uptime:** istemdeki "web sunucu" satırı Rust'ta bu süreç (copsd) için, Python'da Python sunucusu için; metin LLM'e giden bilgi, işlevsel etkisi yok, dosya/yan etki eşitliği etkilenmez. (b) gnome-terminal-server ve penceresiz oturumlar Rust'ta procfs + `tmux list-clients` ile (`cops-ep-status::local::diag` ile aynı kural: `Err` istemci sayısı "penceresiz" sayılmaz); Python taraması düşerse `windowless=None` = Rust'ta boş liste (satır yok, aynı). (c) Python `spawn_session` yakalanmayan istisnası (`OSError`; `_diag_ask` yalnız `TimeoutError`/`ValueError` yakalar) Python'da bağlantıyı düşürür; Rust `{ok:false,error}` 200 döner, kayıt kalır (vektör yok). (d) `diag_log_tail` Rust'ta `cops_ep_state::diag::diag_log_tail` (kendi parite testli).
- **Parite:** `tests/parity_diag.rs` + `tests/probe_diag.py`: gerçek `web._diag_ask` (`_generate_new_chat_name`, `_all_known_names`, `record_instance`, `forget_instance`, `ucli_cost.refusal` gerçek; `spawn_session`, `guard_lock`, `_wait_stable`, `diag_log`, `_diag_status`, `diag_log_tail`, `get_provider`/model/effort varsayılanları, `REPO_DIR`, tarih yamalı; geçici `CLAUDEOPS_DIR`) = Rust `plan_diag_ask` + `apply_diag_ask` (sahte `Host`/`DiagEnv`). Yanıt + yan etki günlüğü (kilit, spawn kwargs'ı İSTEM METNİ DAHİL bayt bayt, bekleme, `diag|ask|cli=|name=`) + `roster.tsv`/`models.tsv`/`instances.json` eşit. 39 vektör: varsayılan, 9 cli varyasyonu (codex/agy/shell boşluklu/copilot/bilinmeyen/null/sayı/true/boş), soru (soyulma, yalnız boşluk, boş, null/sayı/dizi/nesne repr, 14 KB uzun, unicode), ad çakışması (4 kaynak), gt yok, penceresiz (dolu/boş), diag log (3/15/10 satır), hepsi bir arada, kilit zaman aşımı, spawn reddi, açılmadı, en (3), `host`/`cli_opts`/`lang:"fr"` yok sayılır. Mutasyon denemesi (`çalışmıyor` metni) tam 1 vektörü kırdı. Ek birim: ucli yan etkisiz Defer, spawn anahtar kümesi.
- **Uçtan uca:** `copsd/tests/diag_ask_e2e.rs` (gerçek ikili, özel soket `cops-test-<pid>`, sahte CLI `cli=shell`, `snapshot_resume_e2e` yalıtımı): dosya yokken 502; 401; 400 (bozuk JSON, nesne değil); ucli 502 + kayıt yok; açılış (instance `origin=diag`, blueprint null, cwd = repo kökü, roster'a yazılmaz); ikinci istek `_1`; `front_force_proxy` + SIGHUP geri dönüşü; X aracı nöbetçileri çağrılmadı.
- **Canlıya almadan önce (copsdev):** §11/§12 ön koşulları geçerli (K14 oturum MCP'si bağlı olmadan `front_diag_ask` AÇILMAZ: `session_open_block` kaydı zaten reddeder).
