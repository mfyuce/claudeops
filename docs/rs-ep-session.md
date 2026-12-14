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
