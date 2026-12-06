# C8: değnekçi motorunu Rust'a taşıma, tasarım (dalga 3)

Durum: TASARIM, kod yok. Dal `rs/stew`, 6 Ara 2026. Kaynak plan: `docs/rust-wave3-plan.md` C8 (bölüm 3), bölüm 4 sıra,
bölüm 5 tablo, S8. Önceki işler: `docs/rs-ep-steward.md` bölüm 12-14 (C4 sınıflaması, kilit taraması, kararlar),
`docs/rs-stew.md` (saf çekirdek eşleme tablosu). Satır numaraları `rs/stew` başındaki koddan (`3df0afff`); kod
değişince kayabilir. "Doğrulanmadı" yazan yer okunmadı ya da çalıştırılmadı.

## 1. Python motorunun envanteri

### 1.1 İş parçacıkları (hepsi `daemon=True`)

| Ad | Başlatan (satır) | Ne yapar | Sıklık |
|---|---|---|---|
| `steward-loop` | `start_loop` 6083-6089, gövde `_loop` 6040 | `tick_round` 5965: tüm kimlikler SIRAYLA | `tick_seconds` (en az 15 sn) |
| `steward-jobs-loop` | `start_loop` 6089, gövde `_jobs_loop` 6074 | `jobs_fast_step` 6057: kimlik başına `_persist_retry_step` (kapalıda da), `jobs_tick`, `_kick_delivery` (ara tick) | 4 sn (`JOBS_FAST_TICK_SECONDS`) |
| `steward-jobs-<sid>` | `jobs_tick` 4924-4949 | varaka yoklaması `_poll_job` -> `sj.poll_jobs` + onay ntfy'si | kimlik başına tek uçuş (`_JOBS_LOCKS`) |
| `jobs-refresh-<sid>` | `_refresh_jobs_bounded` 8479-8503 | HTTP `refresh=1` için arka plan yoklama, en çok 3 sn bekler | istek başına, kimlik başına tek |
| `steward-quota` | `quota_tick` 5818-5834 | `_quota_poll`: kullanım okuma (`usage_state` ya da `claude -p /usage`), karar, `_quota_stop`/yeniden açma | `poll_minutes` |
| `steward-cards` | `_run_cards_job` 3077-3094 | kart yenileme (yerel + uzak `_refresh_remote_cards` 3053) | turda bir, TÜM kimlikler için tek iş (`_CARD_LOCK` 87) |
| `steward-ntfy` | `notify_phone` 1064-1092 | ntfy.sh POST (10 sn zaman aşımı) | bildirim başına |
| `directive-<did>` | `_queue_directive` 7766-7801 | kapalı oturuma direktif: `http_directive` iki deneme, `_DELIVERIES` güncelleme | direktif başına, zaman aşımı yok |
| `steward-remote-read` | `_remote_last_assistant` 614-650 | uzak `GET /api/term/chat?mode=last`, paralel, toplam bütçe | tick içinde |
| `steward-remote-facts` | `_collect_views` uzak kolu ~795-830 | uzak `session_facts` yoklaması | tick içinde |
| `disk-notify` | `disk_watch` 5929-5944 | `du` + bildirim | gün başına bir |

Tick içinde ayrıca `quota_tick`, `usage_tick` 5803, `ucli_cost_watch` 5840, `disk_watch` 5929 çağrılır (`_tick_round_inner`
5976-5986): bunlar makine genelidir, kimliğe bağlı değildir. Reviewer kimlikleri aynı döngüde ayrı kolda koşar
(5995-6007: `web_review.review_tick`, `_mark_reviewer_tick`, `auto_review_verify` 9064, `review_disable`): C9 kapsamı.

Panelin süreci açılışta motoru bağlar: `web.py` 7144 `web_steward.configure(status_payload, fleet_status, start, stop,
handover, register_project)` ve 7146 `start_loop()`. Oturum açma/kapama eylemleri `_act` 862 üzerinden bu geri
çağrılara gider (`_ACTIONS` 82); oturum kümesini değiştirenler tarama önbelleğini düşürür (`_scan_invalidate`).

### 1.2 Tick sırası (`_tick_once_inner` 5086-5291)

1. `ctx.lock` (kimlik başına RLock) altında: kota kapsamı (5096-5098), PANIC -> observe+drain (5099).
2. `load_projects`, `_ownership_index`, `_world` 148, uzak anlık görüntü `_remote_snapshot` + `_probe_stale_hosts` (5114).
3. `_collect_views` 1558, L2 `_maintain_owned` 259, `_maintain_manual_adopt`, `_maintain_manual_hold`, `_sync_tbd_questions`,
   `_check_outcomes`, gerekirse `_replay_journal` (5132).
4. `steward_lock` (flock) altında planlama zinciri, SIRA ÖNEMLİ: `plan_tick` -> `start_decision_event` ->
   `sj.plan_job_deliveries` -> `sl.plan_lesson_deliveries` -> `skw.plan_keepwarm` (+ `idle_close` zinciri) ->
   `snw.plan_no_work_close`/`plan_no_work_reopen` -> `sa.plan_advance_deliveries` -> `plan_ucli_idle` ->
   `plan_claude_idle` -> `observe_filter` -> `loop_guard` -> `explain_idle_all` (`ctx.idle_why`) -> `act_journal` ->
   `save_state` (5136-5222).
5. Kilit DIŞINDA uygulama: `_apply` 3826 her eylem için, `_remember` 878, `_journal_done`, `_defer_destructive`,
   `_requeue_waiting`, sonuç doğrulama tabanı (`outcome_baseline`), `_audit_upper_main`, `_remote_tick_done` (5223-5259).
6. `ctx.last_tick`, `tick` olayı, `web_ws.notify_status_changed`, açık kimlikte `_audit_fable_rule`,
   `maybe_daily_summary` 3500, `maybe_dry_ask`, `maybe_pending_digest`; sonra `card_tick` 3097 (döngüde kapalı) ve
   `jobs_tick` (5263-5289).

`tick_round` ayrıca: makine geneli `max_starts_total` bütçesini kimlikler arasında taşır (5987, 6013), kartları turda bir
koşturur (`cards_round` 3104), TÜM kimliklerde `shutdown_tick` 5452 çalıştırır (kapalıda da, 6022-6028), kapalı
kimliklerde `passive_scan` 5294 (STEWARD-* işaretlerini soru/fikir olarak kaydeder, 6029-6036).

### 1.3 Bellekte yaşayan durum

| Durum | Satır | Kapsam | Kalıcı mı | Devirde ne olur |
|---|---|---|---|---|
| `_CTX[sid]`: `lock`, `recent` (12), `last_tick`, `summary_cache`, `conflicts`, `conflict_logged`, `idle_why` | 93-126 | kimlik | HAYIR | `recent` ve `last_tick` sıfırlanır (panel "hiç tick yok" görür); `idle_why` ilk tick'te yeniden hesaplanır; `ownership_conflict` olayı aynı gün bir kez daha yazılır |
| `_LOG_SEEN` (log tekilleştirme) | `steward.py` 2002-2028 | süreç | HAYIR | aynı olay bir kez daha yazılır (C4 kararı (a): kabul) |
| `_HOST_HEALTH` (devre kesici: `streak`, `until`, `down`) | 415-435 | makine (host) | HAYIR | geri çekilme sıfırlanır; kapalı host'a bir tick boyunca yeniden denenir |
| `_RemoteTick` (`failed`, `destructive`, `started`) | 437-466 | tick | tick ömrü | etkilenmez |
| `_CAPS` (uzak yetenek önbelleği) | 685 | makine | HAYIR | yeniden yoklanır |
| `_FAIL_LOGGED`, `_DENIED_LOGGED` | 873, 974 | süreç | HAYIR | hata satırı bir kez daha |
| `_REMOTE_CARD_CHECKED` | 1349 | süreç | HAYIR | uzak kart sırası baştan |
| `_ANSWER_FAILS`, `_ANSWER_FAIL_SINCE` | 1657-1658 | oturum | HAYIR | 3 hata eşiği sıfırlanır |
| `_DIALOG_STUCK`, `_SEND_FAILS` | 1716-1717 | oturum | HAYIR | 6 sa bildirim kısıtı sıfırlanır: bir yinelenen ntfy olabilir |
| `_UCLI_STUCK`, `_UCLI_STUCK_NOTIFIED` | 1815-1816 | oturum | HAYIR | ucli kısaltma kademesi sıfırlanır |
| `_SCAN` (tick içi `find_sessions` önbelleği) | 1898-1931 | iş parçacığı | tick ömrü | etkilenmez |
| `_START_FAILS` (başlatma geri çekilmesi 10 dk/1 sa/6 sa) | 2377-2378 | ad | HAYIR | RİSK: bozuk projeyi hemen yeniden başlatmayı dener |
| `_SENT_UNMARKED` | 2842 | (kimlik, tür, id) | HAYIR | RİSK: bir cevap/iş bir kez daha iletilebilir (koddaki yorum bunu kabul ediyor) |
| `_KICKS` | 4892 | kimlik | HAYIR | ara tick sayacı sıfırlanır |
| `_FABLE_WARN_AT` | 4955 | kimlik | HAYIR | uyarı bir kez daha |
| `_QUOTA` | 5521 | makine | EVET, `steward/quota` belgesi (`_quota_save`/`_quota_restore` ~5601-5635) | geri yüklenir |
| `_COST_WATCH`, `_DISK_WATCH` | 5837, 5899 | makine/gün | HAYIR | günlük uyarı bir kez daha olabilir |
| `_JOB_RED_SEEN`, `_JOB_KINDS_CACHE`, `_JOB_NOTE_SENT` | 6936-6953 | süreç | HAYIR | "STEWARD-JOB yalnız servis içindir" notu oturuma bir kez daha |
| `_DELIVERIES` (DOĞRULANDI: `_deliveries_save` 7686 bütün sözlüğü `steward/deliveries` belgesine yazar, `_deliveries_load` 7667 yalnız ilk erişimde okur; iki süreçte son yazan kazanır) | 7661-7716 | MAKİNE (did anahtarlı, kimlik yok) | EVET, `steward/deliveries` belgesi TEK dosya | `queued` olan `failed/restart_lost` olur (`_deliveries_load` 7667) |
| `_DID_DONE` (istemci `_did` yinelenme ayıklama, 256) | 7869-7870 | (sid, did) | HAYIR | aynı `_did` ile yeniden deneyen istemci direktifi bir kez daha gönderebilir |
| `_JOBS_REFRESH_INFLIGHT` | 8475-8476 | kimlik | HAYIR | etkilenmez |

`state.json`da (kalıcı, `steward_lock` altında) yaşayanlar devirde KAYBOLMAZ: `loop_guard` (`steward.py` 5511-5559),
`act_journal`, `outcome_pending`, `persist_retry`, `shutdown`, `ho_pending`, `no_work_close`, `last_directive_at` vb.

### 1.4 Kilitler

- `ctx.lock` (RLock, kimlik başına, 98): tick, `passive_scan`, `shutdown_tick`, elle eylemler. Yeniden girişli
  (`http_restart` -> `http_directive`, 80. satır yorumu).
- `steward_lock(paths)` (`steward.py` 610): `<kök>/.lock` üzerinde `fcntl.flock`. Süreçler arası. `state.json` RMW'nin
  tek kapısı; C4 taraması bunu doğruladı (`rs-ep-steward.md` 13).
- `ownership_lock` (`steward.py` 616): `STEWARD_DIR/.ownership.lock`, herhangi bir `projects.json` yazımı; sıra önce
  bu, sonra kimlik kilidi.
- Süreç içi: `_CARD_LOCK` 87 (tüm kimlikler), `_CTX_GUARD` 114, `_HEALTH_LOCK` 416, `_CAPS_LOCK` 686, `_QUOTA_LOCK`
  5523, `_DELIVERY_LOCK` 7662, `_JOBS_GUARD`/`_JOBS_LOCKS` 4870-4871, `_JOBS_REFRESH_LOCK` 8475.

### 1.5 Motora bağlı HTTP ve dış girişler

- `POST_PATHS` 9372-9414: 41 yol. C4 sınıflaması (`rs-ep-steward.md` 12): M/X sınıfı 22 yol C8 ya da C9'a kalır.
  C8'inkiler: `directive`, `restart`, `stop`, `handover`, `brain`, `up`, `shutdown`, `tick`, `tour`, `cards/refresh`,
  `job/submit`, `register`, `ask`, `answer`, `project`, `idea/export`. Reviewer yolları C9.
- GET: `state` (`ctx.recent`, `ctx.idle_why`), `summary`/`list` (`summary` 6111: `ctx.last_tick`, `ctx.recent`),
  `directive/status` (`http_directive_status` 7706, yalnız Python belleği + `deliveries` belgesi).
- `/q/<id>?k=` sayfası: `http_question_page` 6895, `web.py` do_GET/do_POST başında çağrılır.
- `web.py`nin doğrudan çağırdıkları: `summary`, `stewards_summary` 6153, `waiting_row_fields` 1478,
  `human_stop_with_ho` (C5c), `context_tokens_for`, `owner_dialog_for`, `subagent_active_for`, uzak satır yardımcıları.
- `mcp_steward.py` (318 satır): AYRI süreç, panel HTTP API'sini çağırır (`_api` 38). Motor değişince değişmez; yalnız
  yönlendirme doğru kimliğe gitmeli.
- CLI `commands/steward.py`: çoğunlukla HTTP (`_api` 76), İKİ süreç içi çağrı var: 482 `web_steward._persist_if_due`
  (uzak cevap yazımı) ve 568 `web_steward.quota_read_usage`. İlki Rust'a geçen kimlikte motorla yarışır (bölüm 5).

## 2. Rust mimarisi

### 2.1 Süreç yerleşimi: AYRI servis (öneri)

Seçenekler:
- (A) `copsd` içinde. YASAK: B0/R1 kararı (`docs/rs-b0.md`, `copsd/Cargo.toml` 13-14 yorumu). `cops-steward-core`
  `serde_json`u `preserve_order` ile ister; Cargo özellik birleşmesi bunu `copsd` ikilisine yayar ve copsd'nin JSON
  sırası/ondalık davranışı değişir. Ayrıca copsd her deploy'da restart edilir; motor restart'ı süren teslimleri öldürür.
- (B) Yeni servis `claudeops-steward.service`, ikili `cops-stewardd` (yeni crate `rust/crates/cops-steward-engine`,
  ikili onun `bin/`inde). `cops-steward-core`, `cops-procscan`, `cops-tmux`, `cops-state`, `cops-hosts`,
  `cops-providers`a bağlanır; `copsd`e bağlanmaz. ÖNERİ BU.

Gerekçe: B0 korunur; motorun yaşam döngüsü vekilden ayrılır (copsd restart'ı motoru öldürmez, geri dönüş tek
`systemctl --user stop`); bellek bütçesi ayrı ölçülür. HTTP: `cops-stewardd` yalnız loopback'te dinler (unix soket
ya da `127.0.0.1:<port>`), copsd motor sınıfı uçları ona vekiller; kimlik doğrulama copsd'de kalır, iç istekte
`front.secret` kalıbı (iç uçlar loopback + gizli). Yönlendirme kimliğe göredir (bölüm 3.4), bu yüzden C0'ın gövdeyi
okuyan POST kancası şart.

### 2.2 Saf çekirdek ve G/Ç ayrımı

- Saf: `cops-steward-core` (`plan_tick` `tick.rs` 59, `plan_shutdown` `closing.rs` 256, `observe_filter`,
  `loop_guard` `recovery.rs`, `explain_idle_all` `explain.rs`, `plan_markers`/`review_items`/`start_decision_event`
  `tour.rs`, `plan_ucli_idle`/`plan_claude_idle` `idle.rs`, `log_dedup` `logdedup.rs`).
- Çekirdekte EKSİK görünen saf planlayıcılar (adla grep, `cops-steward-core/src`te bulunamadı; başka adla var
  olabilir, doğrulanmadı): `steward_keepwarm.plan_keepwarm` (159 satır modül), `steward_nowork.plan_no_work_close`
  ve `plan_no_work_reopen` (199), `steward_jobs.plan_job_deliveries`/`due_jobs`/`pending_stage` (842),
  `steward_lessons.plan_lesson_deliveries` (254), `steward_advance.plan_advance_deliveries` (193),
  `steward_quota.decide`/`reopen_ready`/`parse_usage`/`usage_from_entries` (203). C8a bunları taşır.
- Yeni saf katman `compose_tick`: 1.2'deki 4. adımın zincirini AYNI sırada kurar (girdi: görünümler, projeler, önceki
  state, ayar, dünya, sorular, fikirler, işler, dersler, ilerletme adayları, kapanış bağlamı; çıktı: eylemler, kuru
  eylemler, yeni state, `idle_why`, günlük satırları). Python'da bu zincir G/Ç ile iç içe (`_tick_once_inner`); Rust'ta
  önce saf, sonra G/Ç.
- G/Ç (`cops-steward-engine`): görünüm toplama (`cops-procscan` yerel, B3b uzak önbellek, uzak facts/term-chat
  okuması), belge okuma/yazma (`cops-state`), eylem uygulayıcılar (`_apply` karşılığı: tmux gönderimi C2, açma/kapama
  C5, ntfy, varaka HTTP, uzak `_remote_post`), zamanlayıcılar (C7 kalıbı), HTTP yüzü.
- Saat, rastgele kimlik ve ağ, Python test kalıbı gibi dışarıdan verilir (golden ve kuru koşu için).

### 2.3 Durum deposu

- `state.json`, `projects.json`, `questions`, `ideas`, `jobs`, log: Python ile AYNI belgeler, AYNI `steward_lock`
  (`<kök>/.lock` flock). `cops-state::FileLock` da flock (C4 bulgusu). `store_backend` kipine uyulur (canlıda `steward/*`
  DB_READY: DB doğru kaynak, dosya ayna). Yazım `statedocs.write_json` eşi üzerinden; dosyaya doğrudan yazma YOK.
- Kimlik kökü `paths_for` kuralı: `default` = `STEWARD_DIR`, diğerleri `STEWARD_DIR/stewards/<sid>/`; `cards`,
  `oneshot` ORTAK (`steward.py` 63-100).
- Yeni bellek dışı durum için yeni JSON AÇILMAZ (DB kuralı): `claudeops.db`ye `store.py` `MIGRATIONS` sonuna
  eklenecek iki tablo önerisi:
  - `steward_engine_mem(sid, key, json, updated_at)`: Rust'ın kalıcı tuttuğu, Python'da bellekte olanlar:
    `start_fails`, `sent_unmarked`, `did_done`, `dialog_stuck`/`send_fails` bildirim zamanları, `answer_fails`,
    `job_note_sent`, `recent`, `last_tick`, `idle_why`. Böylece Rust restart'ında bunlar KAYBOLMAZ (Python'dan daha iyi).
  - `steward_deliveries(did PRIMARY KEY, sid, name, status, reason, attempts, at, done_at, ...)`: Python'un tek
    `steward/deliveries` belgesini iki süreç bütün sözlük olarak yazarsa kayıp olur (son yazan kazanır). Rust kendi
    teslimlerini satır olarak yazar; `directive/status?id=` önce Rust tablosuna, yoksa Python'a bakar.
  Göç Python `store.py`de olduğundan bu bir Python değişikliğidir: `Python-exception` gerekir (bölüm 5, karar K1).
  Alternatif: tabloyu yalnız Rust kendi `cops-steward-engine` DB dosyasında tutar (enterprise kalıbı, modül başına ayrı
  db); panelin Python okuyucusu onu görmez. Öneri: ayrı db dosyası (`steward_engine.db`, 0600, WAL), Python'a dokunmaz.

### 2.4 Bellek durumunun yeniden kurulumu

| Python | Rust karşılığı |
|---|---|
| `ctx.recent`, `ctx.last_tick`, `ctx.idle_why` | bellekte + `steward_engine_mem`e her tick sonunda yazılır; panelin okuması bölüm 3.5 |
| `_LOG_SEEN` | süreç başına küme, C4 kararı (a) ile aynı anahtar ve pencere; süreçler arası tekrar KABUL |
| `loop_guard` | zaten `state.json`da; Rust aynı alanı okur-yazar |
| devre kesici `_HOST_HEALTH` | bellekte, host başına; Rust ve Python AYRI tutar (geçiş döneminde iki ayrı sayaç). Zararı: kapalı host'a iki motor ayrı ayrı bir tick dener. KABUL önerisi |
| `_START_FAILS`, `_SENT_UNMARKED`, `_DID_DONE` | `steward_engine_mem` (kalıcı) |
| `_QUOTA` kararı | Rust yalnız OKUR: `steward/quota` belgesindeki `decision` (`cops-ep-steward/src/quota.rs` bugün aynı belgeyi okuyor). Kota bekçisi C8f'ye dek Python'da |
| `_DELIVERIES` | `steward_deliveries` tablosu (2.3) |

Python'dan Rust'a devirde Python'un belleğinde olup aktarılamayanlar (Python bunları yazmıyor): `recent` (12 satır),
`_START_FAILS`, `_SENT_UNMARKED`, `_DID_DONE`, bildirim kısıtları, `_ANSWER_FAILS`, `_UCLI_STUCK`, `_JOB_NOTE_SENT`,
`_FABLE_WARN_AT`, `_COST_WATCH`/`_DISK_WATCH`. Azaltma: devir yalnız "sessiz" kimlikte yapılır (bölüm 3.3 ön denetimleri).

## 3. Devir birimi: değnekçi kimliği

### 3.1 İki parça: niyet bayrağı ve canlılık kilidi

- Niyet: `settings.stewards.<sid>.engine = python|rust` (`default` için `settings.steward.engine`). Kalıcı, restart'ta
  korunur, panelde görünür. Yazımı `cops steward engine <sid> rust|python` (Rust CLI) ya da ayar yazma ailesi (C6a).
- Canlılık ve dışlama: kimlik kökünde YENİ dosya `<kök>/.engine.lock` üzerinde flock.
  - Rust motoru sahip olduğu her kimlik için `LOCK_EX`i süreç ömrü boyunca tutar. Süreç ölünce çekirdek kilidi bırakır
    (saat/son kullanma tarihi yok, saat kayması riski yok).
  - Python her motor girişinde (`tick_once`, `passive_scan`, `shutdown_tick`, `jobs_fast_step` kimlik adımı,
    `_persist_retry_step`, motor sınıfı POST işleyicileri, `directive-*`, kart işi o kimlik için) önce `engine` bayrağına
    bakar: `rust` ise HİÇBİR şey yapmaz (`engine_moved` olayı günde bir). `python` ise iş süresince `LOCK_SH|LOCK_NB`
    alır; alamazsa (Rust tutuyor) atlar. Arka plan iş parçacıkları da kendi fd'leriyle SH tutar.
- Neden ikisi birden: bayrak tek başına canlılığı bilmez (Rust çökerse kimse yönetmez ama bunu kimse fark etmez);
  kilit tek başına niyeti bilmez (Rust çökünce Python sessizce devralır, sahip bilmeden geri dönüş olur).
- Python'un `steward_lock` (`.lock`) kilidi DEĞİŞMEZ: belge RMW'si için iki motor da onu kullanmaya devam eder.

### 3.2 Python tarafında gereken değişiklik

Bugünkü `steward off -s <sid>` YETMEZ (kodla DOĞRULANDI, 7 Ara: `tick_round` 6022-6036, `jobs_fast_step` 6065): kapalı kimlikte de Python `shutdown_tick` (çağrı 6026; yalnız state'te bitmemiş `shutdown` kaydı varsa iş yapar, yoksa `None` döner), `passive_scan` (6029-6036; reviewer olmayan kapalı kimlikte; `default` dışında projesi yoksa hemen döner;
`plan_markers` + `_apply` ile soru/fikir yazar) ve `_persist_retry_step` (6065, `if not cfg.enabled` denetiminden ÖNCE çağrılır; yalnız vadesi gelmiş `persist_retry` girdisi varken uzak cevap yazar) koşar. Rust aynı
kimliği yönetirken bunlar ikinci yazar olur (çift soru, çift uzak yazım). Bu yüzden 3.1'deki kapı Python'a eklenmeli:
yeni uç yok, yalnız mevcut girişlere bayrak + kilit denetimi. Bu yeni davranıştır: commit-gate `Python-exception:
TBD#<n>` ister, onay satırını ajan YAZMAZ (karar K1).

### 3.3 Devir adımları (Python -> Rust), kimlik başına

1. Ön denetim (Rust CLI, salt okuma): kimlik `observe` ya da kapalı tercih edilir; `state.shutdown` yok ya da bitmiş;
   `act_journal` boş; `persist_retry` boş; `steward_deliveries`/`deliveries` belgesinde bu kimliğin projelerine `queued`
   yok; son 30 dk günlükte başlatma hatası yok; `ask_gate` kapalı (`steward_ask` kancası Rust'ta yok, 5. bölüm);
   kimlik reviewer DEĞİL. Biri tutmazsa devir yapılmaz, neden yazılır.
2. Bayrak `engine=rust` yazılır. Python yeni motor işine başlamaz.
3. Rust motoru o kimlik için `LOCK_EX` ister (bloklayan, 10 dk zaman aşımı): Python'un süren tick'i ya da arka plan
   işi SH tutuyorsa bitmesini bekler. Zaman aşımında bayrak `python`a geri yazılır, devir iptal, olay + ntfy.
4. Rust ilk tick'i `observe` kipinde koşar (ayar ne olursa olsun bir tick), kendi kuru eylemlerini Python'un son
   tick'inin `recent`iyle karşılaştırıp günlüğe yazar; sonra ayardaki kipe geçer.
5. `engine_takeover` olayı (kimlik, zaman, Rust sürümü) kimliğin günlüğüne.

### 3.4 Yönlendirme

copsd motor sınıfı uçlarda (`/api/steward/*` M sınıfı, `GET state|summary|list|directive/status`, `/q/<id>`) kimliği
gövdeden ya da sorgudan çözer (Python `http_post` 9417-9428 ile aynı kural: gövde `steward`, yoksa sorgu, yoksa
`default`) ve `engine=rust` olan kimliği `cops-stewardd`ye, diğerini Python'a gönderir. `/q/<id>` için kimlik soru
kaydından bulunur (soru hangi kimliğin `questions` belgesinde). `/api/status`un değnekçi özeti (`summary`,
`stewards_summary`) Rust kimlikleri için `steward_engine_mem`den okunmalı: `/api/status` Rust'a geçiyorsa (copsdev işi)
oradan, geçmemişse Python özetine iç okuma gerekir (karar K3).

### 3.5 Geri dönüş

`cops steward engine <sid> python`: Rust o kimliğin kilidini bırakır (motor kimliği bırakır, süreç ayakta kalabilir),
bayrak `python` olur, Python bir sonraki turda devralır. Tüm motor için: `systemctl --user stop claudeops-steward` +
tüm bayraklar `python`. Rust'ın `steward_engine_mem`deki kayıtları Python'a geçmez (Python okumaz); bu bilinen kayıptır.
Rust çökerse: bayrak `rust` kalır, kilit serbesttir; Python DEVRALMAZ, panel "motor yok" uyarısı ve ntfy (karar K4).

## 4. Alt dilimler

Önkoşullar: C2 (tmux yazma, `_send`/`_send_verified` kuralları), C4 (D sınıfı POST'lar + log tekilleştirme eşi),
C5 (C5a kayıt, C5b açma, C5c kapama: `_ACTIONS` geri çağrılarının Rust karşılığı), C7 (zamanlayıcı kalıbı), B3b
(uzak önbellek, host poller), C3 (yayın uyandırma: Python `web_ws.notify_status_changed` yerine), C0 (POST gövde
kancası). Plan tahmini toplam 15-25 gün; aşağıdaki dağılım TAHMİN.

| Dilim | İçerik | Bağımlı | Kabul | Tahmin |
|---|---|---|---|---|
| C8a | Saf eksikler (2.2 listesi) + `compose_tick` saf zinciri | yok (C4 ile paralel) | Python testlerinin yalıtılmış kaydıyla parite (rs-stew kalıbı); `test_steward_engine_multi.TestEngineGolden.test_default_tick_once_matches_golden` fikstürü (`py/tests/steward_golden_tick.json`, 9 kayıt) Rust `compose_tick` + kaydedici `_apply` ile birebir; aynı dışlamalar (`loop_guard`, `outcome_pending`, `no_work_close`, `no_work_report`, `_maintain_owned` kapalı) ve ayrı L4/L2 vakaları `test_steward_loop_guard`, `test_steward_owned` kayıtlarından | 4-6 gün |
| C8b | `cops-stewardd` iskeleti, GÖLGE kip: görünüm toplama + `compose_tick`, HİÇBİR yazım yok, yalnız kendi gölge günlüğü (ayrı db) | C8a, B3b, C7 | Tüm (reviewer dışı) kimliklerde 7 gün: gölge eylem listesi Python'un aynı turdaki eylemleriyle karşılaştırılır (Python `_remember` günlüğünden); fark oranı ve her fark sınıfı raporlanır, açıklanamayan fark 0 | 4-6 gün |
| C8c | Kilit + bayrak (Python kapısı, K1), copsd yönlendirmesi, `cops steward engine` CLI, `steward_engine_mem` | C8b, C0, K1 onayı | Yalıtılmış ortamda (özel `CLAUDEOPS_DIR`, sahte saat): Python ve Rust aynı kimliği ASLA birlikte işlemez (her motor girişinde kilit denemesi testi), devir ve geri dönüş her yönde, Rust öldürülünce Python devralmaz | 2-3 gün |
| C8d | Uygulayıcılar: `_apply` türleri (direktif, cevap teslimi, `start`/`stop`/`handover`/`respawn`, soru/fikir kaydı, `act_journal`, `outcome` tabanı, ntfy), `_send_verified`, trust dialog kurtarma, uzak eylem kapıları (`_target`, A4 yıkıcı bütçe) | C8c, C2, C5b, C5c | Y6 kuru koşu (sahte tmux soketi, sahte `gnome-terminal`, sahte saat; çağrı günlüğü bayt bayt Python'la); TEST KİMLİĞİ (`rsdeneme`, `^[a-z]{2,16}$`) ve sahte projeyle 7 gün canlı, `act` kipinde | 5-7 gün |
| C8e | Yan döngüler: iş döngüsü (varaka yoklama 4 sn, `_kick_delivery`, `_notify_approvals`), `persist_retry`, `run_tour` + beyin, günlük özet/digest, `passive_scan` (kapalı kimlik), `shutdown_tick`, `/q/` sayfası, motor sınıfı POST/GET'ler | C8d | Her uç için kuru koşu + "Python yazdı, Rust okudu" testi; en az projeli gerçek kimlik ile 7 gün | 3-5 gün |
| C8f | Makine geneli: kota bekçisi (`_quota_poll`, `_quota_stop`, yeniden açma), `disk_watch`, `ucli_cost_watch`, `usage_tick`, kart turu (`_CARD_LOCK` karşılığı makine kilidi), `max_starts_total` turu; Python döngüsü kapanır | C8e tüm kimliklerde | Son reviewer dışı kimlik (`iso`/`default`) 7 gün temiz; kota kademeleri sahte kullanımla kuru koşu (manual drain, shutdown, final hard stop, yeniden açma) | 2-4 gün |

Kimlik sırası (plan C8 ile aynı): test kimliği -> en az projeli kimlik -> ... -> `iso`/`default`. Her kimlik geçişi
kendi 7 gününü ister; paralel kimlik geçişi yapılmaz (aynı anda tek "yeni" kimlik).

Kota bekçisi C8f'ye dek Python'da kalır: `_quota_stop` (~5642) Rust kimliği için de `shutdown_start` çağırır;
bu yalnız `state.shutdown` yazımı + `settings` `enabled=off` (belge sınıfı) olduğu için kapıdan GEÇER (istisna:
`shutdown_start` kilit kapısının dışında, yalnız yazar); yürütme (`shutdown_tick`) Rust'ta. Rust her tick `steward/quota`
kararını, `state.shutdown`ı ve PANIC dosyasını okur.

## 5. Riskler, açık sorular, kararlar

### 5.1 Riskler

- Canlı filo: Rust motoru direktif gönderir, devir yapar, oturum kapatır. Yanlış hedef = başka projenin oturumuna metin
  ya da yanlış oturumu kapatma. Korumalar Python'la aynı olmalı: `_target` kapısı (kimliğin kendi projesi + beyni),
  L2 `owned`/`manual` süzgeci (sahibin elle açtığı oturuma hiçbir eylem), `_waiting_refusal`, A4 host başına yıkıcı
  bütçe, kill yalnız tam ad + SIGTERM (C5c, `kill.py` semantiği), `pkill` yok.
- `_send_verified` 7723-7763 ve `_send` 1676: pane okuma `strip_ansi` ile, giriş kutusu (`input_box`), `[Pasted text]`
  denetimi, en çok 3 Enter (ikinciden itibaren önce boşluk), en çok 2 yeniden gönderim, trust dialog sınıflama ve yalnız
  kayıtlı klasörde ok tuşuyla Yes, enjeksiyondan önce `pane_is_masked_input()`, hedef hep tam ad (`_exact()`), uzak
  pane'i copy-mode'a sokmama, gönderilen metin argv'ye girmez (stdin tamponu), `;` ile biten argv elemanı. C2'nin
  `cops-tmux` kuralları aynen; parite çağrı günlüğüyle.
- Kota kademeleri: geçiş döneminde karar Python'da, uygulama iki motorda. Rust kararı okumazsa `drain` sırasında yeni
  iş başlatır (abonelik tükenir). Kabul testinde zorunlu vaka.
- `max_starts_total`: Python turu bütçeyi yalnız kendi kimlikleri arasında taşır (5987-6013). İki motor varken spawn
  dalgası en kötü iki katına çıkar (`max_active_total` görünümden sayıldığı için korunur). K2.
- Restart kaybı: Python'da `_SENT_UNMARKED` ve `_DID_DONE` kaybı bir yinelenen teslim, `_START_FAILS` kaybı geri
  çekilmesiz yeniden başlatma demek. Rust bunları kalıcı tutar (2.3); devir anındaki tek seferlik kayıp ön denetimle
  azaltılır.
- `_DELIVERIES` tek belge: iki süreç bütün sözlüğü yazarsa kayıt kaybı (2.3 tablo önerisi bunu çözer).
- CLI süreç içi `_persist_if_due` (`commands/steward.py` 482): Rust kimliğinde Rust'ın `persist_retry`siyle yarışır.
  Python kapısı (3.2) bu çağrıyı da kapsamalı.
- `steward_ask` kapısı (`register_answer_gate`, enterprise `danis`): Rust'ta yok. Kimlik `ask_gate` açıkken devredilmez.
- Uzak hostlar (yuhem, ulak_31) uzak Python paneliyle konuşur; Rust motoru uzak eylemi aynı HTTP yoluyla yapar
  (`_remote_post`). Uzak Python'u değiştirmez. Uzak "meşgul shell" ve ortak `shell_yuhem` panosu tuzakları motorla
  ilgili değil (deploy işi).
- copsd restart'ı motoru öldürmez (ayrı servis); motor restart'ı süren `directive-*` teslimini öldürür: Rust'ta teslim
  durumu tabloda olduğu için yeniden başlarken `queued` satırlar `restart_lost` yerine yeniden denenebilir (davranış
  değişikliği, parite dışı: sahibe görünür not).

### 5.2 Doğrulanmadı

- 2.2'deki eksik planlayıcıların Rust'ta başka adla bulunmadığı (yalnız adla grep yapıldı).
- `plan_markers` iki motor aynı işareti aynı anda işlerse çift soru açar mı (kapı bunu zaten engeller; kapısız durum
  ölçülmedi).
- Python `_remember` günlüğünün C8b gölge karşılaştırması için yeterli alan taşıdığı (eylem türü, ad, neden var; yük
  alanları kısmi olabilir).
- `cops-procscan`ın `find_sessions(measure_cpu=False)` çıktısının `_collect_views`in ihtiyaç duyduğu alanların hepsini
  verdiği (rs/proc parite kapsamı okunmadı).
- Bellek: `cops-stewardd` RSS bütçesi ölçülmedi.

### 5.3 Sahibe gidecek kararlar (tek cevaplı, öneriyle)

- K1: Python'a "motor bayrağı + `.engine.lock`" kapısı eklensin mi (yeni uç yok, mevcut motor girişlerine denetim;
  `Python-exception` trailer'ı ister)? Seçenekler: (a) evet; (b) hayır, kimlik yalnız Python döngüsü tümden
  kapatılınca (tek seferde tüm kimlikler) Rust'a geçer. Öneri: (a), kimlik kimlik devir ancak böyle güvenli.
- K2: Geçiş döneminde `max_starts_total` iki motor arasında paylaşılmasın, her motor kendi kimlikleri için ayrı uygulasın
  (en kötü spawn dalgası iki kat)? Seçenekler: (a) evet, kabul; (b) hayır, ortak sayaç (Python'a ikinci değişiklik).
  Öneri: (a), `max_active_total` korunuyor ve test kimliği tek projeli.
- K3: `/api/status` değnekçi özeti Rust kimlikleri için nereden okunsun? Seçenekler: (a) C8c'den önce `/api/status`
  Rust'a geçmiş olmalı (copsdev işi), özet Rust'ta birleşir; (b) Python `summary` Rust'ın ayrı db'sini okusun (Python
  değişikliği). Öneri: (a), C8c'nin önkoşulu yapılır.
- K4: Rust motoru çökerse Python kendiliğinden devralsın mı? Seçenekler: (a) hayır, kimlik yönetimsiz kalır, panel
  uyarısı + ntfy, systemd `Restart=on-failure` motoru geri getirir; (b) 10 dk kilit boş kalırsa Python devralır ve
  bayrağı `python` yapar. Öneri: (a), çift yönetim riski sıfır; systemd yeniden başlatması kısa kesintiyi kapatır.
- K5 (bilgi, onay S8 içinde): motor ayrı servis `claudeops-steward.service` olarak açılır, copsd'ye bağlanmaz (B0).
