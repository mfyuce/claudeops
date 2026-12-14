# İz rs/stew: değnekçi saf çekirdeği (`rust/crates/cops-steward-core`)

## Kapsam ve ayrım

`py/claudeops/steward.py` (6.253 satır). Saf kararlar ve prompt üreticileri bu crate'e taşınır; dosya deposu, kilit,
olay günlüğü, alt süreç ve saat okuyan işlevler taşınmaz (gerekçe ve ait olduğu iz: `parity/out_of_scope.json`, aşağıdaki
tabloda satır satır). `web_steward.py` bu izde yok. İşlev haritası (saf / G/Ç) = alttaki eşleme tablosu.

## Parite düzeni

- `parity/gen.py`: tüm modül sabitleri/regex'leri ve veri sınıfları Python'dan ÜRETİLİR (`generated` testi bayatlığı yakalar).
- `parity/record.py`: Python steward testleri (2.591 test, yalıtılmış geçici dizin) koşarken saf işlevlerin girdi/çıktısı
  `fixtures/vectors/*.jsonl.gz`'ye kaydedilir; `tests/parity` Rust'ta tekrar oynatır. İşlev başına en çok 250
  (`plan_tick` 600, `scan_markers` 500) tekil çağrı, özet sırasıyla seçilir (her test çağrısı değil).
- `parity/map.py`: aşağıdaki tabloyu `ast` ile üretir; EKSİK satır varsa `--check` kırmızı.
- Altın tick: `py/tests/steward_golden_tick.json`.
- Yerel saat dilimi: `parity/tz_cases.py` (`--check` var) Python `time.localtime`/`mktime` çıktısını altı dilimde yaz
  saati geçişleri çevresinde `fixtures/tz.json`a yazar; `tests/tz_parity.rs` her dilimi ayrı süreçte koşar. Diğer
  parite vektörleri yine UTC iledir. Tekrar eden saatte Python (glibc) sonucu önceki çağrılara bağlı olabilir;
  vektör üreticinin gördüğü (erken) an esas alındı.

## C8 kapsam denetimi (15 Ara 2026, rsstew; `web_steward.py` 9541 satır, 400 üst düzey öğe)

**Yöntem.** `ast` ile `py/claudeops/commands/web_steward.py`nin her üst düzey `def`/`class`ı çıkarıldı (400); her adın Rust `src/` ağacındaki
izi (Python adı ya da `_`siz biçimi, `git grep -w`) HEAD'de ve `origin/main` ile TÜM `origin/rs/*` dallarında (auth, auth-admin, cli, copsd-ent-a1, gate,
hosts, proc, prov, prov-g9-wip, prov-merge, remote, rev, small-4ara, state, stew-387, stew-tz, stew-validators, tmux) arandı; HTTP uçları
`POST_PATHS` + `http_get` ile Rust'ta kayıtlı `/api/steward/*` dizgeleri (`cops-ep-steward`, `cops-proxy::engine_route`, dallar) arasında karşılaştırıldı.
Ad eşleşmesi "TAMAM" ölçütüdür: her satırın gerçekten Python ile bayt eşit olduğunu GÖSTERMEZ (o kanıt ilgili `*_golden.py`/`*_parity.rs`te, dilim başına
yazılı); eşleşme yok ve yönlendirme dışıysa "YOK". `origin/main` rs/stew'in `6a9fe46a` (dilim 38) dahil dilimlerini içerir; `3df110ac` (dilim 39) main'de DEĞİL.

**Özet.** TAMAM 237, KISMİ 70, YOK 42, KD 25, PORT 19, RED 4, DALDA 3. Durumlar: `TAMAM` Rust'ta karşılığı var (ad eşleşmesi);
`KISMİ` bir kolu/ucu eksik; `PORT` karar Rust'ta, dış dünya `trait` kapısı (gerçek bağ copsdev); `RED` bilinçli RED (Python yapar); `YOK` Rust'ta karşılığı yok;
`DALDA` yalnız başka `rs/*` dalında; `KD` kapsam dışı (test/panel/süreç belleği).

### Konu bazlı eşleme (istenen alanlar)

| Alan | Python | Rust | Durum |
|---|---|---|---|
| Değnekçi döngüsü (tur) | `tick_once`, `_tick_round_inner`, `_loop`, `start_loop` | `tickloop.rs` `live_tick` (gölge -> `observe` -> `apply`), `engine.rs` bayrak/kilit/`precheck`, `bin/cops-stewardd.rs` (`--own-engine`, `--apply`, `--interval`) | TAMAM (karar+uygulama); tek-süreç döngü ve `apply` gerçek bağı KAPALI/`UNBOUND`: B1 |
| Tick ön adımları | `_maintain_owned/_manual_*`, `_sync_tbd_questions`, `_check_outcomes`, `_replay_journal` | `tickprep.rs`, `engine.rs::precheck` | TAMAM (`tickloop.rs` başlık yorumu "HENÜZ yok" BAYATTI, düzeltildi) |
| Tick yan adımları | `_passive_scan_inner`, `_shutdown_tick_inner`, `_persist_retry_step`, `card_tick` | `passive_scan`+`shutdown_tick`+`shutdown_blockers`: `tickside.rs` (dilim 40, kütüphane; `tick_round`/`tickloop`a BAĞLI DEĞİL, anahtar KAPALI); `persist_retry_step`, `card_tick` YOK | KISMİ: G1 kütüphane TAMAM (bağ: B6), G2, G3 YOK |
| İş döngüsü (varaka) | `jobs_fast_step`, `_jobs_loop`, `_poll_job`, `_kick_delivery` | `jobpoll.rs` (`jobs_tick`, `_kick_delivery` kararı), `varaka_http.rs` (`https`), `jobport.rs` | TAMAM; ayrı hızlı iş parçacığı copsd/stewardd tarafı: B1 |
| Kota | `steward_quota`, `quota_tick`, `_quota_*`, `_shutdown_*` | `quotaguard.rs` (durum makinesi, `QuotaPorts`), `cops-ep-steward::quota` (GET), kapatma tick'i `tickside.rs` | TAMAM; `http_shutdown` (`shutdown_start` hariç durum kolu) ve `/shutdown` + `POST /quota` uçları YOK: G7; kullanım okuma/`shutdown_start` bağı: B3 |
| Kartlar | `refresh_card`, `refresh_due_cards`, `summarize_card`, `card_tick`, `http_cards*` | okuma yanı: `cards.rs`, `tododoc::remote_raw_card`, `ep-steward` `GET /card`; YAZMA/özet işi YOK | KISMİ: G2 |
| ntfy | `_notify`, `notify_phone`, `/q/` sayfası | `ntfy.rs` (başlık/konu/istek), `ticktail.rs`/`audit.rs` çağıranları; `/q/<id>` sayfası YOK (kapatma kararı: `4f4d0ca4` Python'da `/q/` bağlantısı KALKTI) | TAMAM (gönderici); `/q/` sayfası ve cevap formu YOK: G4 |
| Direktif teslimi | `_give_directive(_impl)`, `_send`, `_send_verified`, `_wake_gate`, `_dialog_refusal`, `_todo_record_directive`, `qa_log` | `realfx/directive.rs`, `sendfx.rs`, `delivery.rs`, `wake.rs`, `localsess.rs`, `tododoc.rs`, `cops-ep-steward::qalog` | TAMAM (yerel, `verify` + `qa` dahil, dilim 29-39); uzak kol RED; HTTP direktif girişi YOK: G5, G6 |
| Varaka iş yoklama | `jobs_tick`, `_deliver_job`, `steward_jobs`, `STEWARD-JOB` | `jobpoll.rs`, `jobport.rs`, core `jobs.rs`, `apply.rs` (`deliver_job`) | TAMAM |
| Uzak okuma | `_remote_ref`, `_remote_read_full`, `_remote_file_head`, `_remote_last_exchange`, `_remote_read_context`, `_remote_raw_card`, `_remote_append_idea`, `_remote_edit_doc` | `tododoc.rs` (hepsi, Python kehanetli parite), `remote.rs`, `remotesess.rs` (`RemoteIo`) | TAMAM; host vekili/olgu yoklaması `RemoteIo` gerçek bağı: B3 |
| Fikir aktarımı | `http_idea_export`, `_append_idea_item`, `_idea_project` | `ideaexport.rs` (dilim 37) | TAMAM (mantık); `POST /idea/export` ucu YOK: G7 |
| Q&A kaydı | `qa_log.append_qa` | `cops-ep-steward::qalog` (dilim 38; rsproc `steward answer` da kullanır) | TAMAM |
| Çalışma ağacı yönetimi, reviewer | `web_review.py` | `cops-review-*`, rs/prov (`docs/rs-c9.md`) | bu denetimin DIŞINDA (C9) |

### Eksik çıkanlar (SIRAYLA; hepsinin Rust'ta yazılması gerekir, Python'a özellik yazılmaz)

Sıra, "motor gerçek tick'i tek başına koşabilsin" hedefine göre: önce tick içindeki yan adımlar, sonra uçlar. Her madde `cops steward` sahibine bildirildi.

1. **G1: tick yan adımları. KÜTÜPHANE TAMAM (dilim 40, `tickside.rs`).** `passive_scan`, `shutdown_tick`, `shutdown_blockers`, `quota_skip_waiting`, `shell_command`/`bg_shells`/`bg_shell_running`/`long_bg_shells` (`ProcTree`: gerçek `ProcFsTree` = `/proc` + `cops-procscan::ProcFs` yalnız kendi uid'i; testte sahte), Python kehanetli parite (`parity/tickside_golden.py`: 9 `_shell_command` + 4 `bg_shells` + 4 `long_bg_shells` + 10 pasif tarama + 30 kapatma tick'i + 3 kota atlama durumu; dosya içeriği bayt eşit, `ProcFsTree` için sahte `/proc` testi). KALAN: `tick_round`/`tickloop` bağı (B6: `passive_scan`/`shutdown_tick` çağrısı, `views`/`pids`/`jobs` besleme, `find_sessions` pid haritası), `http_shutdown` durum kolu ve `POST /shutdown` (G7). Anahtar KAPALI.
2. **G2: kart yenileme işi.** `summarize_card`, `refresh_card`, `refresh_due_cards`, `_refresh_remote_cards`, `_run_cards_job`, `card_tick`, `oneshot_cwd`, `http_cards`, `http_cards_refresh` (tek seferlik headless model çağrısı; `provider.oneshot` Rust eşi rs/prov `io_providers` ile birlikte düşünülmeli). Okuma yanı hazır.
3. **G3: sahip cevabının kalıcılığı.** `_persist_owner_answer`, `_persist_if_due`, `_persist_queue`, `_persist_retryable`, `_persist_retry_step(_inner)`, `_persist_failed_notify`: cevap proje dosyasına (yerel/uzak) yazılır, uzak geçici hatada `state.persist_retry` kuyruğu. Şimdi Rust yalnız `persist_retry` doluyken tick'i REDDEDER (`engine.rs`). `/api/steward/answer` işleyicisi de YOK.
4. **G4: soru/cevap girişi.** `http_ask`, `http_answer`, `http_question_page` (`/q/<id>` GET+POST), `_find_question_any`, `_brain_ask_answer`, `_claim_ask_gate`, `_record_brain_denied`, `_job_red_feedback`, `_job_red_seen`, `_job_kinds_list`. Çekirdek kararlar (`ask.rs`, `gates`) hazır; uygulama ve uçlar YOK.
5. **G5: HTTP direktif girişi.** `http_directive` + `_brain_directive_defer`, `_upper_model_gate`, `_brain_directive_blocks`, `_extension_park_note`, `_no_work_directive_reopen`, `_register_brain_outcome`, `_queue_directive` + `_deliveries_*`/`_delivery_set`/`http_directive_status`, `http_restart` + `_restart_dialog_refusal`/`_dialog_still_open`, `http_stop`, `http_handover`. Motorun kendi `give_directive`i (`realfx/directive.rs`) var; dış çağrı yüzeyi YOK. (`http_directive` adı yalnız rs/auth, rs/prov dallarında geçer: yönetici denetimi, değnekçi ucu değil.)
6. **G6: uzak yaşam döngüsü.** `_ensure_running_remote`, `_remote_handover`, `_remote_stop_and_wait`, `_remote_respawn`: BİLİNÇLİ RED (apply.rs/sessact.rs `UNBOUND`); uzak host projeleri bunlar Rust'a geçene dek Python motorunda kalır. `_remote_wait_closed`/`_human_only` rs/prov dalında (`DALDA`).
7. **G7: HTTP uçları.** POST: `register`, `project`, `identity/create|remove`, `config`, `enable`, `up`, `brain`, `quota`, `ask`, `answer`, `idea/export`, `job/submit`, `shutdown`, `tick`, `tour`, `review/exclude` (+ `run|cancel|verify`: rs/prov D8 dalında); GET: `state`, `list`, `projects`, `summary`, `jobs`, `cards`, `context`, `file`, `services`, `directive/status`, `review/state|runs|live|chat|lessons`. `cops-ep-steward` yalnız: GET log/quota/digests/digest-file/questions/ideas/card/review(findings|models|file|io), POST (D sınıfı, opt-in) loop-reset/idea/job-ack/service(add|rm)/review(finding|bulk|lesson|pool|where|export)/panic/skip/note/project-remove/identity-transfer. MCP beyin araçları (`mcp_steward.py`) ve `/api/steward/context|file` Rust'ta YOK.
8. **G8: beyin işleri.** `ensure_workspace` (beyin `CLAUDE.md`), `brain_spec`, `_verify_brain_mcp`, `_brain_ucli_opts`, `_brain_close_note`, `_brain_last_text`; `tourrun.rs` yalnız tur gönderimi/`brain_restart` taşır.
9. **G9: kayıt/proje yönetimi.** `_register_remote`, `_resource_blocked`, `_prefix_warning`, `_note_conflicts`, `_project_running_anywhere`, `_normalize_*`, `loop_guard_list` (listeleme).

### Bayat satırlar (bu denetimde düzeltildi)
- `tickloop.rs` başlık yorumu "`_maintain_manual_*`, bekleyen cevap/iş hızlı adımları HENÜZ yok": `_maintain_manual_*` `tickprep.rs`te (dilim 12/1a-1b), iş hızlı adımı `jobpoll.rs`te; doğru metin yazıldı.
- `realfx/directive.rs` başlığı "`qa_log.append_qa` YOK" (dilim 39'da düzeltildi).
- "Python dersleri" 2.6/8 "Teslim doğrulanır; GEÇERSİZ (teslim bu crate'te yok); T10'da AÇIK": teslim doğrulama `delivery.rs` (`send_verified`), `sendfx.rs` (`_send`), `directive.rs` (`verify` kolu) ile Rust'ta (cops-steward-engine, çekirdek crate DEĞİL); satır güncellendi.
- "Açık davranışlar": `web_steward.py` saf kararlarının T10 kapsamı, `steward_advance`/`steward_quota`/`steward_nowork` ile birlikte C8 dilim 12-39'da taşındı; kalan gerçek boşluklar yukarıdaki G1-G9.
- CLAUDE.md "Kalan paritesiz" listesi (`_remote_read_context`, `http_idea_export`, `qa_log.append_qa`, `give_directive verify`) BOŞ: dilim 36-39.

### C8 bağlama listesi (copsdev; tek yer)

Hiçbiri canlıda DEĞİL; anahtarlar KAPALI. Sıra önerisi: B1 -> B2 -> B3 -> B4 -> B5 (her biri geri alınabilir).
- **B1: tek süreç + uygulama.** `cops-stewardd` `--own-engine --apply` + `cops-proxy::engine_route` forwarder (`front_steward_engine`; `/api/steward/*` ve tick AYNI süreçte; makine geneli/`review/*` Python'da kalır). `RealEffects` bağları: `with_gate`, `with_local`, `with_directive`, `with_tour`, `with_sleeper` (varsayılan gerçek uyku), ayrı hızlı iş iş parçacığı (`jobs_fast_step` eşi). Anahtar: kimlikte `engine=rust` (+ `.engine.lock`).
- **B2: yerel oturum kapıları (rs/prov `SpawnRuntime` + `cops-tmux`).** `DirectivePorts` (`live_sessions`, `running`, `session_waiting`, `live_ho_done`, `stop_exact_and_wait`, `main_model_effort`, `ensure_running` + `--resume`/hazır bekleme/bağlam kararları, `proc_born`), `Local` (`session`, `tmux_backed`, `capture_plain|ansi`, `send_text`, `send_raw`, `recover_trust`, `open_dialog_reason`), `SessOps`/`TourPorts`. Öldürme YALNIZ `cops-ep-session` kill kuralı (`killpg` istisnası gözden geçirilmeli). Gönderim `tmux` yığın tamponu, argv'de metin yok.
- **B3: dış dünya portları.** `RemoteIo` (`rows`, `status_fresh`, `status_any`, `get_raw`, `post_raw`, `blocked`, `note_transport`; host vekili `cops-hosts`), `QuotaPorts` (kullanım okuma, `shutdown_start`, ayar yazma), `audit::set_usage_provider` (`cops-ep-status::ModelUsage`), `orphan_summary` kaynağı (orphan_watch periodic.db'ye geçtiyse `periodic_state.json` eski), stewardd `hosts[]` tazeliği, uzak `session_facts` zenginleştirmesi.
- **B4: HTTP.** `ep-steward` GET (`StewardHook`, kayıtlı) + POST D sınıfı (`StewardPostHook`, `front_steward_post_local` dosyası; çok kullanıcıda Python). G7 uçları yazıldıkça aynı kancaya eklenir. Geri dönüş `front_force_proxy` + SIGHUP.
- **B5: çağıran girdileri.** `idea_export` için `cwd_of` (`_project_cwd`), `observe` (`steward_config.mode`), `stamp` (yerel `%Y-%m-%d`); `append_qa` için `now` (gerçek saat); `StoreWriter` tek yazım yolu (`.lock` flock, Python ile aynı).
- **B6: G1 bağı (dilim 40).** `tickside::passive_scan(&SideCtx, views, &mut SidePorts)` kapalı kimliklerde (`tickctx` `passive_prepare` + `passive_scan` sırası), `shutdown_tick(&SideCtx, ShutdownIn, &mut dyn ProcTree, &mut SidePorts)` her kimlikte tick başında; `SidePorts.apply` = `apply::apply` + `RealEffects` kapanışı, `notify` = ntfy, `status_changed` = panel yenileme, `diag` = diag günlüğü; `ProcFsTree::from_procscan(&cops_procscan::Config::from_env())`; `ShutdownIn.pids` = `find_sessions` ad->pid haritası (`Err` = tarama düştü), `jobs` = `reader.jobs(sid)`, `blueprint_of` = instance kaydı. Kimlik başına bellek kilidi ve `python_gate` çağıranda. Durum yazımı `commit_plan` (karşılaştır-ve-yaz): planlama sırasında state başkasınca değişirse pasif tarama `{ok:false}` döner (Python tek kilit bölgesi; sonuçta aynı dosya).
- **Birleşme durumu:** `origin/main` rs/stew `6a9fe46a` (dilim 38) dahil; dilim 39 `3df110ac` birleştirilecek. Bu denetim commit'i sonrası güncel uç: bkz "copsdev'e hazır" satırı.

### Python öğesi tablosu (`web_steward.py`, 400 satır)

| Python adı (satır) | durum | Rust | not |
|---|---|---|---|
| `StewardContext` (94, 17s) | TAMAM | rust/crates/steward-engine:tickpost.rs |  |
| `_ctx` (118, 10s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_reset_contexts` (130, 5s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_ownership_index` (137, 10s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:reader.rs, rust/crates/steward-engine:realfx.rs |  |
| `_world` (149, 5s) | TAMAM | rust/crates/ep-steward:resolver.rs, rust/crates/steward-engine:reader.rs |  |
| `_owned_of` (156, 7s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `_maintain_manual_hold` (165, 28s) | TAMAM | rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickprep.rs |  |
| `_idle_confirmed_of` (195, 25s) | TAMAM | rust/crates/steward-engine:live.rs, rust/crates/steward-engine:shadow.rs |  |
| `_maintain_manual_adopt` (222, 32s) | TAMAM | rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickprep.rs |  |
| `_maintain_owned` (260, 26s) | TAMAM | rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickloop.rs |  |
| `_record_owned` (288, 18s) | TAMAM | rust/crates/steward-engine:storewrite.rs |  |
| `_owned_project` (308, 8s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `_manual_sessions` (318, 14s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `_wh` (368, 3s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_RemoteIO` (373, 22s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `_host_fresh` (400, 7s) | TAMAM | rust/crates/steward-core:hosthealth.rs, rust/crates/steward-engine:gate.rs, rust/crates/steward-engine:remote.rs |  |
| `_fresh_hosts` (409, 2s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `_backing_off` (420, 3s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `_clear_backoff` (425, 10s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `_RemoteTick` (438, 28s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `_probe_stale_hosts` (472, 23s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `_remote_snapshot` (497, 6s) | TAMAM | rust/crates/steward-core:hosthealth.rs, rust/crates/steward-engine:remote.rs, rust/crates/steward-engine:shadow.rs |  |
| `_with_availability` (505, 13s) | TAMAM | rust/crates/steward-core:hosthealth.rs, rust/crates/steward-engine:remote.rs, rust/crates/steward-engine:shadow.rs |  |
| `_remote_tick_done` (520, 23s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `_is_transport_error` (545, 8s) | TAMAM | rust/crates/steward-core:hosthealth.rs, rust/crates/steward-engine:remotesess.rs |  |
| `_box_has_typed_input` (555, 11s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:localsess.rs |  |
| `_remote_post` (568, 26s) | TAMAM | rust/crates/hosts:health.rs, rust/crates/steward-core:hosthealth.rs, rust/crates/steward-engine:remotesess.rs |  |
| `_locate` (596, 9s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:gate.rs, rust/crates/steward-engine:realfx.rs |  |
| `_name_host` (607, 7s) | TAMAM | rust/crates/ep-steward:projdir.rs, rust/crates/ep-steward:resolver.rs |  |
| `_remote_last_assistant` (616, 42s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `_remote_view` (660, 21s) | TAMAM | rust/crates/steward-engine:remote.rs |  |
| `_caps_put` (690, 6s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_caps_cached` (698, 9s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_probe_facts` (709, 26s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `host_capabilities` (737, 8s) | TAMAM | rust/crates/hosts:health.rs |  |
| `_apply_facts` (747, 24s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `_remote_views` (773, 79s) | TAMAM | rust/crates/steward-engine:remote.rs, rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:views.rs |  |
| `configure` (854, 4s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_act` (863, 9s) | TAMAM | rust/crates/ep-steward:projdir.rs, rust/crates/steward-engine:realfx/sessact.rs, rust/crates/steward-engine:tourrun.rs |  |
| `_remember` (879, 26s) | TAMAM | rust/crates/steward-engine:compare.rs, rust/crates/steward-engine:tickpost.rs |  |
| `_remember_dry` (907, 23s) | TAMAM | rust/crates/steward-engine:compare.rs, rust/crates/steward-engine:tickpost.rs |  |
| `_brain_dry` (932, 11s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_gate` (950, 13s) | TAMAM | rust/crates/providers:real/ledger.rs, rust/crates/proxy:gate.rs, rust/crates/proxy:routes.rs |  |
| `_service_session` (965, 6s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_log_remote_denied` (979, 11s) | TAMAM | rust/crates/steward-engine:gate.rs |  |
| `_remote_denied` (992, 25s) | TAMAM | rust/crates/steward-engine:gate.rs, rust/crates/steward-engine:realfx.rs |  |
| `_target` (1019, 43s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:gate.rs, rust/crates/steward-engine:realfx.rs |  |
| `notify_phone` (1066, 28s) | TAMAM | rust/crates/periodic:exec.rs, rust/crates/periodic:notify.rs, rust/crates/steward-core:hosthealth.rs |  |
| `_ask_prefix` (1096, 3s) | TAMAM | rust/crates/steward-engine:apply.rs |  |
| `_notify` (1101, 10s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:ntfy.rs |  |
| `public_base` (1113, 9s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_project_cwd` (1126, 16s) | TAMAM | rust/crates/ep-steward:projdir.rs, rust/crates/steward-engine:ideaexport.rs |  |
| `_project_cli` (1144, 9s) | TAMAM | rust/crates/ep-steward:projdir.rs, rust/crates/steward-core:launch.rs, rust/crates/steward-core:watchdecide.rs |  |
| `_read_head` (1155, 6s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_git_short` (1163, 9s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_safe_project_file` (1174, 9s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_remote_running_listing` (1190, 17s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `remote_health` (1209, 18s) | TAMAM | rust/crates/hosts:health.rs |  |
| `_remote_folder_of` (1229, 8s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `_remote_ref` (1239, 37s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:tododoc.rs |  |
| `_remote_cwd` (1278, 3s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `_remote_file_head` (1283, 13s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:tododoc.rs |  |
| `_remote_last_exchange` (1298, 11s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `_remote_read_context` (1311, 27s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `_remote_files_gate` (1340, 6s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:tododoc.rs |  |
| `_remote_raw_card` (1353, 23s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `context_tokens_for` (1380, 27s) | TAMAM | rust/crates/ep-status:enrich.rs, rust/crates/providers:live.rs, rust/crates/steward-engine:facts.rs |  |
| `_shell_only_stale` (1409, 9s) | TAMAM | (ad eşleşmesi) | karşılığı var |
| `subagent_active_for` (1420, 33s) | TAMAM | rust/crates/steward-engine:facts.rs |  |
| `owner_dialog_for` (1455, 15s) | TAMAM | rust/crates/steward-engine:facts.rs |  |
| `_session_waiting` (1472, 5s) | TAMAM | rust/crates/steward-engine:realfx/directive.rs, rust/crates/steward-engine:realfx/sessact.rs |  |
| `waiting_row_fields` (1479, 7s) | TAMAM | rust/crates/ep-status:enrich.rs |  |
| `_waiting_error` (1488, 4s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_waiting_refusal` (1494, 9s) | TAMAM | rust/crates/steward-engine:realfx/sessact.rs, rust/crates/steward-engine:tourrun.rs |  |
| `_remote_waiting` (1505, 5s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `_undo_refused_handover` (1512, 15s) | TAMAM | rust/crates/steward-engine:realfx/sessact.rs |  |
| `_ucli_idle_info` (1529, 29s) | TAMAM | rust/crates/steward-engine:facts.rs |  |
| `_collect_views` (1560, 66s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:live.rs, rust/crates/steward-engine:views.rs |  |
| `_wait_ready` (1630, 24s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_transient_host_error` (1663, 3s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_dialog_refusal` (1668, 8s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:localsess.rs |  |
| `_send` (1678, 26s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:realfx.rs |  |
| `_send_fail_result` (1706, 9s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:sendfx.rs |  |
| `_dialog_notify_cfg` (1723, 5s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_wait_prompt_ready` (1734, 18s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_recover_dialog` (1754, 38s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:sendfx.rs |  |
| `_note_send_result` (1794, 15s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:sendfx.rs |  |
| `ucli_shorten_text` (1821, 8s) | TAMAM | rust/crates/steward-core:sendflow.rs |  |
| `_ucli_stuck_update` (1831, 16s) | TAMAM | rust/crates/steward-core:sendflow.rs |  |
| `_ucli_box_text` (1852, 18s) | TAMAM | rust/crates/steward-core:sendflow.rs |  |
| `_ucli_box_recheck` (1872, 26s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:sendfx.rs |  |
| `_scan_scope` (1904, 12s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_scan_invalidate` (1918, 4s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_scan` (1924, 7s) | TAMAM | rust/crates/ep-steward:posthook.rs, rust/crates/ep-steward:resolver.rs, rust/crates/ep-ucli:compare.rs |  |
| `_running` (1933, 5s) | TAMAM | rust/crates/ep-agents:lib.rs, rust/crates/ep-agents:lifecycle.rs, rust/crates/ep-agents:real_env.rs |  |
| `_live_sessions` (1940, 18s) | TAMAM | rust/crates/ep-steward:resolver.rs, rust/crates/steward-engine:realfx/directive.rs |  |
| `_resolved_local_name` (1960, 6s) | TAMAM | rust/crates/ep-steward:post.rs, rust/crates/ep-steward:resolver.rs, rust/crates/steward-engine:realfx/sessact.rs |  |
| `_project_for_session` (1972, 31s) | TAMAM | rust/crates/ep-steward:post/transfer.rs, rust/crates/ep-steward:resolver.rs, rust/crates/steward-engine:gate.rs |  |
| `_remote_rows` (2005, 12s) | TAMAM | rust/crates/hosts:health.rs, rust/crates/steward-engine:remotesess.rs |  |
| `_remote_running_row` (2019, 12s) | TAMAM | rust/crates/hosts:health.rs |  |
| `_remote_named_rows` (2033, 3s) | TAMAM | rust/crates/hosts:health.rs, rust/crates/steward-engine:remotesess.rs |  |
| `_remote_key` (2038, 4s) | TAMAM | rust/crates/steward-engine:remotesess.rs |  |
| `_remote_project_rows` (2047, 8s) | TAMAM | rust/crates/steward-engine:remotesess.rs |  |
| `_remote_session` (2057, 54s) | TAMAM | rust/crates/steward-engine:remotesess.rs |  |
| `_remote_wait_ready` (2116, 20s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_ensure_running_remote` (2138, 51s) | RED | `realfx::UNBOUND` (apply.rs/sessact.rs) | uzak devir/durdur/yeniden açma Rust'ta BİLİNÇLİ RED: Python yapar (tek-motor bayrağı); uzak kol ayrı iş: G6 |
| `_remote_oversized_resume` (2191, 14s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `remote_resume_warning` (2207, 8s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `resume_context_tokens` (2217, 13s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_oversized_resume` (2232, 8s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_closed_in_models` (2242, 7s) | TAMAM | (ad eşleşmesi) | karşılığı var |
| `_last_launch` (2251, 17s) | TAMAM | rust/crates/steward-core:launch.rs |  |
| `_main_default_model` (2270, 15s) | TAMAM | rust/crates/steward-engine:audit.rs |  |
| `_remote_cli` (2287, 6s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `_main_model_effort` (2295, 14s) | TAMAM | rust/crates/steward-engine:realfx/directive.rs, rust/crates/steward-engine:realfx/sessact.rs |  |
| `_launch_kwargs` (2311, 25s) | TAMAM | rust/crates/steward-core:launch.rs |  |
| `_model_endpoint_mismatch` (2338, 17s) | TAMAM | rust/crates/steward-core:launch.rs |  |
| `_api_blocked` (2357, 20s) | TAMAM | rust/crates/steward-core:launch.rs |  |
| `_start_backoff_remaining` (2383, 7s) | TAMAM | rust/crates/steward-core:launch.rs |  |
| `_start_backoff_note` (2392, 6s) | TAMAM | rust/crates/steward-core:launch.rs |  |
| `_ensure_running` (2400, 68s) | TAMAM | rust/crates/steward-engine:realfx/directive.rs, rust/crates/steward-engine:realfx/sessact.rs |  |
| `_resume_ho_done` (2470, 19s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_resume_lacks_ho` (2491, 20s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_start_appeared` (2516, 14s) | PORT | `DirectivePorts::ensure_running` (realfx/directive.rs) | açılış/hazır bekleme/--resume bağlam kararları SPAWN tarafı (rs/prov `SpawnRuntime`, C5b/C5c); engine yalnız portu çağırır: B2 |
| `_proc_born` (2532, 6s) | TAMAM | rust/crates/steward-engine:realfx/directive.rs |  |
| `_remote_born` (2540, 13s) | PORT | `RemoteIo` (remotesess.rs) + remote.rs | kararlar taşındı (parite); gerçek host vekili/olgu yoklaması (`/api/session/facts`) copsd bağı: C8 bağlama listesi B3 |
| `_same_life` (2555, 6s) | TAMAM | rust/crates/steward-engine:realfx/directive.rs |  |
| `_wake_kind` (2566, 7s) | TAMAM | rust/crates/steward-engine:wake.rs |  |
| `_wake_sha` (2575, 2s) | TAMAM | rust/crates/steward-engine:wake.rs |  |
| `_wake_gate` (2579, 27s) | TAMAM | rust/crates/steward-engine:wake.rs |  |
| `_wake_record` (2608, 20s) | TAMAM | rust/crates/steward-engine:wake.rs |  |
| `_live_ho_done` (2634, 20s) | TAMAM | rust/crates/steward-engine:realfx/directive.rs |  |
| `_stop_exact_and_wait` (2659, 15s) | TAMAM | rust/crates/steward-engine:realfx/directive.rs |  |
| `_give_directive` (2676, 8s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:realfx.rs, rust/crates/steward-engine:realfx/directive.rs |  |
| `_give_directive_impl` (2686, 153s) | KISMİ | realfx/directive.rs | yerel kol TAMAM (dilim 29/39: verify + qa dahil); uzak kol RED (G6) |
| `_mark_after_send` (2847, 16s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:realfx.rs |  |
| `_already_sent` (2865, 7s) | TAMAM | rust/crates/steward-engine:apply.rs |  |
| `oneshot_cwd` (2880, 3s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `summarize_card` (2885, 25s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_cwd_resolver` (2912, 18s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-core:todoscan.rs, rust/crates/steward-core:watchdecide.rs |  |
| `refresh_card` (2932, 32s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_running_names_for` (2966, 23s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_name_host_in` (2991, 3s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_running_project_names` (2996, 4s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `refresh_due_cards` (3002, 51s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_refresh_remote_cards` (3055, 22s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_run_cards_job` (3079, 18s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `card_tick` (3099, 5s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `cards_round` (3106, 18s) | TAMAM | rust/crates/steward-core:tickctx.rs |  |
| `brain_spec` (3128, 4s) | KISMİ | tourrun.rs (`brain_restart`, TourPorts) | tur/brain yeniden açma portları var; beyin çalışma alanı + MCP doğrulama + ucli seçenekleri + kapanış notu YOK: G8 |
| `ensure_workspace` (3134, 22s) | KISMİ | tourrun.rs (`brain_restart`, TourPorts) | tur/brain yeniden açma portları var; beyin çalışma alanı + MCP doğrulama + ucli seçenekleri + kapanış notu YOK: G8 |
| `_verify_brain_mcp` (3158, 12s) | KISMİ | tourrun.rs (`brain_restart`, TourPorts) | tur/brain yeniden açma portları var; beyin çalışma alanı + MCP doğrulama + ucli seçenekleri + kapanış notu YOK: G8 |
| `_brain_ucli_opts` (3172, 28s) | KISMİ | tourrun.rs (`brain_restart`, TourPorts) | tur/brain yeniden açma portları var; beyin çalışma alanı + MCP doğrulama + ucli seçenekleri + kapanış notu YOK: G8 |
| `brain_start` (3202, 62s) | TAMAM | rust/crates/steward-engine:realfx.rs, rust/crates/steward-engine:realfx/sessact.rs, rust/crates/steward-engine:tourrun.rs |  |
| `brain_stop` (3266, 8s) | TAMAM | rust/crates/steward-core:watchdecide.rs |  |
| `_brain_close_note` (3276, 16s) | KISMİ | tourrun.rs (`brain_restart`, TourPorts) | tur/brain yeniden açma portları var; beyin çalışma alanı + MCP doğrulama + ucli seçenekleri + kapanış notu YOK: G8 |
| `_enrich_item` (3294, 43s) | TAMAM | rust/crates/steward-engine:tourrun.rs |  |
| `_attach_backlog` (3342, 14s) | TAMAM | rust/crates/steward-engine:tourrun.rs |  |
| `brain_restart_for_stuck_input` (3361, 11s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:realfx.rs, rust/crates/steward-engine:tourrun.rs |  |
| `_brain_last_text` (3374, 7s) | KISMİ | tourrun.rs (`brain_restart`, TourPorts) | tur/brain yeniden açma portları var; beyin çalışma alanı + MCP doğrulama + ucli seçenekleri + kapanış notu YOK: G8 |
| `_brain_notools_recover` (3383, 31s) | TAMAM | rust/crates/steward-engine:tourrun.rs |  |
| `run_tour` (3416, 62s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:realfx.rs, rust/crates/steward-engine:tourrun.rs |  |
| `_write_summary` (3485, 15s) | TAMAM | rust/crates/steward-engine:ticktail.rs |  |
| `maybe_daily_summary` (3502, 19s) | TAMAM | rust/crates/steward-engine:tickloop.rs, rust/crates/steward-engine:ticktail.rs |  |
| `maybe_pending_digest` (3523, 19s) | TAMAM | rust/crates/steward-engine:tickloop.rs, rust/crates/steward-engine:ticktail.rs |  |
| `maybe_dry_ask` (3544, 30s) | TAMAM | rust/crates/steward-engine:tickloop.rs, rust/crates/steward-engine:ticktail.rs |  |
| `http_summary` (3576, 10s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_remote_nudge` (3594, 21s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:remotesess.rs |  |
| `_local_handover` (3617, 11s) | TAMAM | rust/crates/steward-engine:realfx/sessact.rs |  |
| `_remote_handover` (3630, 15s) | RED | `realfx::UNBOUND` (apply.rs/sessact.rs) | uzak devir/durdur/yeniden açma Rust'ta BİLİNÇLİ RED: Python yapar (tek-motor bayrağı); uzak kol ayrı iş: G6 |
| `_remote_stop` (3647, 54s) | TAMAM | rust/crates/hosts:health.rs |  |
| `_remote_wait_closed` (3703, 12s) | DALDA | main; rs/auth; rs/prov | başka rs/* dalında |
| `_remote_stop_and_wait` (3717, 25s) | RED | `realfx::UNBOUND` (apply.rs/sessact.rs) | uzak devir/durdur/yeniden açma Rust'ta BİLİNÇLİ RED: Python yapar (tek-motor bayrağı); uzak kol ayrı iş: G6 |
| `_remote_respawn` (3744, 35s) | RED | `realfx::UNBOUND` (apply.rs/sessact.rs) | uzak devir/durdur/yeniden açma Rust'ta BİLİNÇLİ RED: Python yapar (tek-motor bayrağı); uzak kol ayrı iş: G6 |
| `_defer_destructive` (3781, 22s) | TAMAM | rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickpost.rs |  |
| `_requeue_waiting` (3805, 21s) | TAMAM | rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickpost.rs |  |
| `_respawn_local` (3831, 20s) | TAMAM | rust/crates/steward-engine:realfx/sessact.rs |  |
| `_note_respawn` (3853, 34s) | TAMAM | rust/crates/steward-engine:realfx/sessact.rs |  |
| `_apply` (3889, 362s) | TAMAM | rust/crates/periodic:chat_backup_run.rs, rust/crates/steward-core:compose.rs, rust/crates/steward-engine:apply.rs |  |
| `_register_outcomes` (4253, 12s) | TAMAM | rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickpost.rs |  |
| `_check_outcomes` (4267, 25s) | TAMAM | rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickloop.rs |  |
| `_deliver_job` (4294, 26s) | TAMAM | core: jobs.rs/lessons.rs/advance.rs; engine: apply.rs | teslim kararı + uygulama (`give_directive` ile) |
| `_answer_extra` (4325, 10s) | TAMAM | rust/crates/steward-engine:apply.rs |  |
| `_deliver_lesson` (4337, 38s) | TAMAM | core: jobs.rs/lessons.rs/advance.rs; engine: apply.rs | teslim kararı + uygulama (`give_directive` ile) |
| `_deliver_findings` (4377, 20s) | TAMAM | core: jobs.rs/lessons.rs/advance.rs; engine: apply.rs | teslim kararı + uygulama (`give_directive` ile) |
| `_doc_path` (4399, 18s) | TAMAM | rust/crates/steward-core:todoscan.rs, rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:todofs.rs |  |
| `_todo_owned_by_other` (4422, 18s) | TAMAM | rust/crates/steward-core:todoscan.rs, rust/crates/steward-engine:todofs.rs |  |
| `_todo_line_tagged` (4445, 8s) | TAMAM | rust/crates/steward-core:todoscan.rs |  |
| `_scan_todo` (4455, 42s) | TAMAM | rust/crates/steward-core:todoscan.rs, rust/crates/steward-engine:todofs.rs |  |
| `_oldest_open_of` (4499, 24s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:todoscan.rs, rust/crates/steward-engine:todofs.rs |  |
| `_doc_text_of` (4525, 15s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:todofs.rs |  |
| `_fresh_note_project` (4542, 10s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:shadow.rs |  |
| `_open_work_of` (4554, 7s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-engine:shadow.rs |  |
| `_open_work_gated_of` (4563, 16s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:todoscan.rs, rust/crates/steward-engine:todofs.rs |  |
| `_no_work_reopen` (4581, 24s) | TAMAM | rust/crates/steward-engine:storewrite.rs |  |
| `_no_work_directive_reopen` (4607, 24s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_consume_fresh_start` (4633, 18s) | TAMAM | rust/crates/steward-engine:storewrite.rs |  |
| `_has_question_of` (4653, 8s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:tickctx.rs |  |
| `_close_ctx` (4663, 50s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:nowork.rs, rust/crates/steward-core:tickctx.rs |  |
| `_todo_sha_of` (4715, 20s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:todofs.rs |  |
| `_owner_todo_of` (4737, 6s) | TAMAM | rust/crates/steward-core:compose.rs |  |
| `_pid_alive` (4745, 14s) | TAMAM | rust/crates/steward-engine:todofs.rs |  |
| `_gate_ahead` (4761, 7s) | TAMAM | rust/crates/steward-engine:todofs.rs |  |
| `_claim_check_of` (4770, 22s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:todoscan.rs, rust/crates/steward-engine:shadow.rs |  |
| `_ready_check_of` (4794, 45s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:shadow.rs |  |
| `_open_tbd_of` (4841, 16s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-engine:todofs.rs |  |
| `_sync_tbd_questions` (4859, 8s) | TAMAM | rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:tickloop.rs, rust/crates/steward-engine:tickprep.rs |  |
| `_advance_candidates` (4869, 31s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:closectx.rs |  |
| `_lessons` (4902, 8s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:closectx.rs |  |
| `_note_conflicts` (4912, 12s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `_notify_approvals` (4937, 14s) | TAMAM | rust/crates/steward-engine:jobpoll.rs |  |
| `_kick_delivery` (4958, 21s) | TAMAM | rust/crates/steward-engine:bin/stewardd.rs, rust/crates/steward-engine:jobpoll.rs, rust/crates/steward-engine:tickloop.rs |  |
| `_poll_job` (4981, 4s) | KISMİ | tickloop.rs (`live_tick`), cops-stewardd (döngü), jobpoll.rs (`jobs_tick`), tickctx.rs | tick turu + iş yoklama TAMAM; ayrı hızlı iş iş parçacığı (`jobs_fast_step`, zamanlı tick'ten bağımsız) ve `_kick_delivery` bağı copsd/stewardd tarafında: B1 |
| `jobs_tick` (4987, 29s) | TAMAM | rust/crates/steward-engine:jobpoll.rs, rust/crates/steward-engine:tickloop.rs |  |
| `_audit_fable_rule` (5021, 13s) | TAMAM | rust/crates/steward-engine:audit.rs |  |
| `_upper_main_same` (5042, 9s) | TAMAM | rust/crates/steward-engine:audit.rs |  |
| `_audit_upper_main` (5053, 35s) | TAMAM | rust/crates/steward-engine:audit.rs, rust/crates/steward-engine:tickpost.rs |  |
| `_journal_id` (5093, 3s) | TAMAM | rust/crates/steward-core:compose.rs |  |
| `_journal_entries` (5098, 5s) | TAMAM | rust/crates/steward-core:compose.rs |  |
| `_journal_done` (5105, 14s) | TAMAM | rust/crates/steward-engine:storewrite.rs, rust/crates/steward-engine:tickpost.rs |  |
| `_replay_journal` (5121, 19s) | TAMAM | rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:tickloop.rs, rust/crates/steward-engine:tickprep.rs |  |
| `tick_once` (5142, 8s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:jobpoll.rs, rust/crates/steward-engine:tickloop.rs |  |
| `_tick_once_inner` (5152, 208s) | TAMAM | rust/crates/steward-core:compose.rs, rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:storewrite.rs |  |
| `passive_scan` (5362, 9s) | TAMAM | rust/crates/steward-core:tickctx.rs |  |
| `_passive_scan_inner` (5373, 31s) | TAMAM | rust/crates/steward-engine:tickside.rs | dilim 40: `passive_scan` (plan_markers + `ports.apply` + `remember` + `passive_scan` olayı); tick_round bağı B6 |
| `shutdown_start` (5408, 31s) | TAMAM | rust/crates/steward-engine:quotaguard.rs |  |
| `_shell_command` (5447, 6s) | TAMAM | rust/crates/steward-engine:tickside.rs | dilim 40: `shell_command` |
| `bg_shells` (5455, 21s) | TAMAM | rust/crates/steward-engine:tickside.rs | dilim 40: `bg_shells` + `ProcTree` (gerçek `ProcFsTree` = `cops-procscan::ProcFs`, yalnız kendi uid'i) |
| `bg_shell_running` (5478, 5s) | TAMAM | rust/crates/steward-engine:tickside.rs | dilim 40 |
| `long_bg_shells` (5485, 13s) | TAMAM | rust/crates/steward-engine:tickside.rs | dilim 40 |
| `_shutdown_blockers` (5500, 26s) | TAMAM | rust/crates/steward-engine:tickside.rs | dilim 40: `shutdown_blockers` (açık varaka işi + yerel bg kabuk) |
| `shutdown_tick` (5528, 7s) | TAMAM | rust/crates/steward-core:tickctx.rs |  |
| `_shutdown_tick_inner` (5537, 52s) | TAMAM | rust/crates/steward-engine:tickside.rs | dilim 40: `shutdown_tick` (iptal dalı, plan_shutdown, eylemler, `left_paused`, AÇIK kalan ntfy); tick_round bağı B6 |
| `http_shutdown` (5591, 10s) | KISMİ | tickside.rs (durum kolu verisi: state `shutdown`) | `POST /shutdown` ucu ve `shutdown_start` kolu YOK: G7 |
| `quota_config` (5614, 3s) | TAMAM | rust/crates/steward-engine:quotaguard.rs |  |
| `quota_read_usage` (5619, 24s) | TAMAM | rust/crates/steward-engine:quotaguard.rs |  |
| `quota_blocking` (5645, 4s) | TAMAM | rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:shadow.rs, rust/crates/steward-engine:worldx.rs |  |
| `quota_scoped` (5655, 5s) | TAMAM | rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:quotaguard.rs, rust/crates/steward-engine:shadow.rs |  |
| `quota_held_projects` (5662, 12s) | TAMAM | rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:worldx.rs |  |
| `quota_blocks_target` (5676, 10s) | TAMAM | rust/crates/steward-core:watchdecide.rs |  |
| `_quota_save` (5688, 12s) | TAMAM | rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:quotaguard.rs |  |
| `_quota_restore` (5702, 19s) | TAMAM | rust/crates/steward-engine:quotaguard.rs |  |
| `_quota_skip_waiting` (5723, 4s) | TAMAM | rust/crates/steward-engine:tickside.rs, quotaguard.rs | dilim 40: `quota_skip_waiting` (aynı olay `quotaguard.rs` sert durdurmada da yazılır) |
| `_quota_stop` (5729, 53s) | TAMAM | rust/crates/steward-engine:quotaguard.rs |  |
| `_quota_reopen_check` (5787, 36s) | TAMAM | rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:quotaguard.rs |  |
| `_quota_idle_alarm` (5825, 26s) | TAMAM | rust/crates/steward-engine:quotaguard.rs |  |
| `_quota_poll` (5853, 27s) | TAMAM | rust/crates/steward-engine:quotaguard.rs |  |
| `set_usage_collector` (5885, 3s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `usage_tick` (5890, 13s) | TAMAM | rust/crates/steward-core:tickctx.rs |  |
| `quota_tick` (5905, 17s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:quotaguard.rs |  |
| `_ucli_brains` (5927, 11s) | TAMAM | rust/crates/steward-core:watchdecide.rs |  |
| `ucli_cost_watch` (5940, 46s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-core:watchdecide.rs |  |
| `disk_top_dirs` (5993, 16s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `_disk_notify` (6011, 7s) | TAMAM | rust/crates/steward-core:hosthealth.rs |  |
| `disk_watch` (6020, 17s) | TAMAM | rust/crates/steward-core:hosthealth.rs, rust/crates/steward-core:tickctx.rs |  |
| `_mark_reviewer_tick` (6039, 15s) | KISMİ | tickloop.rs (`live_tick`), cops-stewardd (döngü), jobpoll.rs (`jobs_tick`), tickctx.rs | tick turu + iş yoklama TAMAM; ayrı hızlı iş iş parçacığı (`jobs_fast_step`, zamanlı tick'ten bağımsız) ve `_kick_delivery` bağı copsd/stewardd tarafında: B1 |
| `tick_round` (6056, 4s) | TAMAM | rust/crates/steward-core:tickctx.rs, rust/crates/steward-engine:bin/stewardd.rs |  |
| `_tick_round_inner` (6062, 67s) | TAMAM | rust/crates/steward-core:tickctx.rs |  |
| `_loop` (6131, 12s) | KISMİ | tickloop.rs (`live_tick`), cops-stewardd (döngü), jobpoll.rs (`jobs_tick`), tickctx.rs | tick turu + iş yoklama TAMAM; ayrı hızlı iş iş parçacığı (`jobs_fast_step`, zamanlı tick'ten bağımsız) ve `_kick_delivery` bağı copsd/stewardd tarafında: B1 |
| `jobs_fast_step` (6148, 17s) | KISMİ | tickloop.rs (`live_tick`), cops-stewardd (döngü), jobpoll.rs (`jobs_tick`), tickctx.rs | tick turu + iş yoklama TAMAM; ayrı hızlı iş iş parçacığı (`jobs_fast_step`, zamanlı tick'ten bağımsız) ve `_kick_delivery` bağı copsd/stewardd tarafında: B1 |
| `_jobs_loop` (6167, 7s) | KISMİ | tickloop.rs (`live_tick`), cops-stewardd (döngü), jobpoll.rs (`jobs_tick`), tickctx.rs | tick turu + iş yoklama TAMAM; ayrı hızlı iş iş parçacığı (`jobs_fast_step`, zamanlı tick'ten bağımsız) ve `_kick_delivery` bağı copsd/stewardd tarafında: B1 |
| `start_loop` (6176, 7s) | KISMİ | tickloop.rs (`live_tick`), cops-stewardd (döngü), jobpoll.rs (`jobs_tick`), tickctx.rs | tick turu + iş yoklama TAMAM; ayrı hızlı iş iş parçacığı (`jobs_fast_step`, zamanlı tick'ten bağımsız) ve `_kick_delivery` bağı copsd/stewardd tarafında: B1 |
| `_docs_stamp` (6190, 12s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `summary` (6204, 40s) | TAMAM | rust/crates/cli:steward_cmd.rs, rust/crates/cli:steward_cmd_e.rs, rust/crates/ep-status:handover_msg.json |  |
| `stewards_summary` (6246, 24s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `http_list` (6272, 2s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `invalidate_summary` (6276, 9s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_project_dict` (6287, 9s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `http_state` (6298, 62s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `http_projects` (6362, 3s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `http_questions` (6367, 7s) | TAMAM | rust/crates/ep-steward:lists.rs |  |
| `http_ideas` (6376, 5s) | TAMAM | rust/crates/ep-steward:lists.rs |  |
| `_idea_project` (6388, 10s) | TAMAM | rust/crates/steward-engine:ideaexport.rs |  |
| `_idea_appended` (6400, 13s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `_append_idea_item` (6415, 13s) | TAMAM | rust/crates/steward-engine:ideaexport.rs |  |
| `_remote_read_full` (6430, 10s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `_remote_append_idea` (6442, 32s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `http_idea_export` (6476, 63s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `http_log` (6541, 2s) | TAMAM | rust/crates/ep-steward:log.rs |  |
| `_read_denied` (6548, 8s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `http_context` (6558, 44s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `http_file` (6604, 25s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `_in_roster` (6631, 3s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_in_remote_roster` (6636, 8s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_project_running_anywhere` (6646, 16s) | YOK | - | `http_register` ön denetimi (proje bir yerde çalışıyor mu): G7 |
| `http_project_upsert` (6664, 93s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `_prefix_warning` (6759, 10s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_project_remove` (6771, 9s) | TAMAM | rust/crates/ep-steward:post.rs |  |
| `_register_remote` (6782, 33s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `_resource_blocked` (6823, 14s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_register` (6839, 96s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `_auto_detail` (6937, 7s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:realfx.rs |  |
| `http_ask` (6946, 20s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_known_sids` (6968, 3s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_find_question_any` (6973, 20s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `http_question_page` (6995, 39s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_job_red_seen` (7040, 9s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_registered_job_kinds` (7056, 27s) | TAMAM | rust/crates/steward-engine:jobport.rs |  |
| `_job_fast_path` (7085, 38s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:jobport.rs |  |
| `_job_marker_gate` (7125, 23s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:jobport.rs |  |
| `_preserve_undelivered_answer` (7150, 45s) | TAMAM | rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:realfx.rs |  |
| `_persist_retryable` (7202, 5s) | YOK | engine.rs yalnız `persist_retry` varken Rust tick'ini REDDEDER | sahip cevabının proje dosyasına yazımı + uzak yeniden deneme kuyruğu Rust'ta YOK: G3 |
| `_persist_queue` (7209, 13s) | YOK | engine.rs yalnız `persist_retry` varken Rust tick'ini REDDEDER | sahip cevabının proje dosyasına yazımı + uzak yeniden deneme kuyruğu Rust'ta YOK: G3 |
| `_persist_failed_notify` (7224, 9s) | YOK | engine.rs yalnız `persist_retry` varken Rust tick'ini REDDEDER | sahip cevabının proje dosyasına yazımı + uzak yeniden deneme kuyruğu Rust'ta YOK: G3 |
| `_persist_retry_step` (7235, 6s) | YOK | engine.rs yalnız `persist_retry` varken Rust tick'ini REDDEDER | sahip cevabının proje dosyasına yazımı + uzak yeniden deneme kuyruğu Rust'ta YOK: G3 |
| `_persist_retry_step_inner` (7243, 29s) | YOK | engine.rs yalnız `persist_retry` varken Rust tick'ini REDDEDER | sahip cevabının proje dosyasına yazımı + uzak yeniden deneme kuyruğu Rust'ta YOK: G3 |
| `_persist_owner_answer` (7274, 61s) | YOK | engine.rs yalnız `persist_retry` varken Rust tick'ini REDDEDER | sahip cevabının proje dosyasına yazımı + uzak yeniden deneme kuyruğu Rust'ta YOK: G3 |
| `_remote_before` (7340, 12s) | TAMAM | rust/crates/steward-engine:tododoc.rs |  |
| `_remote_edit_doc` (7354, 23s) | TAMAM | rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:tododoc.rs |  |
| `_job_kinds_list` (7379, 13s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_job_red_feedback` (7394, 14s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_record_brain_denied` (7413, 11s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_claim_ask_gate` (7426, 12s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_brain_ask_answer` (7440, 56s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `_persist_if_due` (7498, 9s) | YOK | engine.rs yalnız `persist_retry` varken Rust tick'ini REDDEDER | sahip cevabının proje dosyasına yazımı + uzak yeniden deneme kuyruğu Rust'ta YOK: G3 |
| `http_answer` (7509, 47s) | KISMİ | core ask.rs/gates; ideaexport.rs | çekirdek kararlar + `idea_export` mantığı (dilim 37; uç yok) var; `/answer`, `/ask`, `/q/<id>` sayfası, beyin cevap kapısı (`ask_gate` uygulaması), iş RED geri bildirimi YOK: G4 |
| `http_idea` (7558, 17s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `http_note` (7577, 11s) | TAMAM | rust/crates/ep-steward:post.rs |  |
| `_directive_trace` (7590, 8s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_brain_directive_defer` (7600, 51s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_upper_model_gate` (7653, 31s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `http_panic` (7686, 12s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `_brain_directive_blocks` (7700, 32s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_extension_park_note` (7734, 24s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_deliveries_load` (7773, 17s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_deliveries_save` (7792, 7s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_delivery_set` (7801, 9s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `http_directive_status` (7812, 11s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_pane_norm` (7825, 2s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:delivery.rs |  |
| `_send_verified` (7829, 41s) | TAMAM | rust/crates/steward-core:sendflow.rs, rust/crates/steward-engine:apply.rs, rust/crates/steward-engine:delivery.rs |  |
| `_queue_directive` (7872, 36s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_directive_is_nudge` (7913, 4s) | TAMAM | rust/crates/steward-core:watchdecide.rs |  |
| `_todo_record_directive` (7919, 36s) | TAMAM | rust/crates/steward-core:watchdecide.rs, rust/crates/steward-engine:tododoc.rs |  |
| `_todo_directive_state` (7957, 15s) | TAMAM | rust/crates/steward-core:watchdecide.rs |  |
| `http_directive` (7979, 63s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_register_brain_outcome` (8044, 7s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_dialog_still_open` (8053, 7s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `_restart_dialog_refusal` (8062, 21s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `http_restart` (8085, 44s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `http_stop` (8131, 53s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `human_stop_with_ho` (8186, 17s) | TAMAM | rust/crates/ep-session:lib.rs, rust/crates/copsd:session_hook.rs |  |
| `http_handover` (8205, 22s) | YOK | - | HTTP direktif girişi (`/api/steward/directive/restart/stop/handover/directive/status`): beyin/uzantı kapıları, sıraya alma, teslim durumu Rust'ta YOK (motorun KENDİ `give_directive`i var: `realfx/directive.rs`); `_directive_trace` günlük alanı directive.rs'te: G5 |
| `http_skip` (8229, 16s) | TAMAM | rust/crates/ep-steward:post.rs |  |
| `_normalize_review_slots` (8274, 13s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `_normalize_model_list` (8289, 5s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_config` (8296, 66s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_quota` (8364, 10s) | TAMAM | rust/crates/ep-steward:quota.rs |  |
| `http_quota_set` (8379, 32s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `loop_guard_list` (8413, 15s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_loop_reset` (8430, 20s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `http_enable` (8452, 10s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_up` (8464, 15s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_brain` (8481, 5s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_cards` (8488, 6s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `http_card` (8496, 7s) | TAMAM | rust/crates/ep-steward:lists.rs |  |
| `http_cards_refresh` (8505, 17s) | YOK | - | kart yenileme işi (tek seferlik headless model çağrısı + yazım) Rust'ta YOK; yalnız okuma yan (`cards.rs`, `remote_raw_card`): G2 |
| `_owns_project` (8531, 3s) | TAMAM | rust/crates/steward-engine:bin/stewardd.rs |  |
| `http_job_submit` (8536, 45s) | TAMAM | rust/crates/steward-engine:jobport.rs, rust/crates/steward-engine:varaka_http.rs |  |
| `_refresh_jobs_bounded` (8588, 25s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `http_jobs` (8615, 31s) | KISMİ | ep-steward lists.rs/post.rs; core world.rs | `/list`, `/state` (rs/* dalında), sahiplik kararları var; `/projects`, `/jobs`, `/file`, `/context`, `/summary` GET uçları YOK: G7 |
| `UnknownSteward` (8648, 2s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_ctx_for` (8652, 15s) | TAMAM | rust/crates/ep-steward:post.rs, rust/crates/ep-steward:store.rs |  |
| `_unknown_steward` (8669, 2s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `_digest_dir` (8678, 3s) | KD | - | test/panel yardımcısı, süreç belleği ya da HTTP önbelleği; Rust ucu kendi önbelleğini taşır |
| `http_digests` (8683, 34s) | TAMAM | rust/crates/ep-steward:digests.rs |  |
| `http_digest_file` (8719, 19s) | TAMAM | rust/crates/ep-steward:digests.rs |  |
| `http_get` (8744, 71s) | TAMAM | rust/crates/ep-steward:lib.rs, rust/crates/providers:model_sources.rs, rust/crates/providers:real/http.rs |  |
| `_human_only` (8817, 2s) | DALDA | main; rs/auth; rs/prov | başka rs/* dalında |
| `http_identity_create` (8821, 21s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_identity_remove` (8844, 29s) | KISMİ | core identity.rs, ep-steward `/quota` GET | `GET /quota` var; POST `/quota`, kimlik/proje kaydı (`register`, `project`, `identity/*`), `config`, `enable`, `up`, `brain` ayar uçları ve `_register_remote` YOK: G7 |
| `http_identity_transfer` (8875, 20s) | TAMAM | rust/crates/ep-steward:post/transfer.rs |  |
| `http_services` (8897, 15s) | YOK | - | GET `/services` işleyicisi Rust'ta YOK (yalnız engine_route yönlendirmesi): G7 |
| `http_service_add` (8914, 12s) | TAMAM | rust/crates/ep-steward:post.rs |  |
| `http_service_rm` (8928, 15s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `http_job_ack` (8945, 11s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `_reviewer_cfg` (8958, 5s) | TAMAM | rust/crates/ep-steward:post.rs, rust/crates/ep-steward:review.rs |  |
| `http_review_state` (8965, 3s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_file` (8970, 3s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_live` (8975, 3s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_runs` (8980, 11s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_chat` (8993, 3s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_io` (8998, 3s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_findings` (9003, 3s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_lessons` (9008, 13s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_lesson` (9023, 17s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `http_review_pool` (9042, 11s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_where` (9055, 5s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_run` (9062, 11s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_cancel` (9075, 9s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `_owner_project_views` (9086, 20s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `_review_verdict_reader` (9108, 6s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_verify` (9116, 51s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `auto_review_verify` (9173, 24s) | TAMAM | rust/crates/steward-core:tickctx.rs |  |
| `http_review_finding` (9199, 8s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `http_review_models` (9209, 8s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_exclude` (9219, 17s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `http_review_bulk` (9238, 13s) | TAMAM | ep-steward post.rs | POST işleyici UYGULANDI (parite) ama copsd'e `front_steward_post_local` etkinleştirme dosyasıyla bağlı (varsayılan KAPALI, çok kullanıcıda Python): B4 |
| `http_review_export` (9253, 16s) | KISMİ | ep-steward post.rs/lib.rs; rs/prov D8 `http::Http` (dal) | review: GET findings/models/file/io + POST pool/where/export var (ep-steward); `exclude`, `lessons`, `state/runs/live/chat`, `run/cancel/verify` ep-steward'da YOK (run/cancel/verify/live/chat/runs/state rs/prov dalında D8): G7 |
| `RemoteReviewDriver` (9271, 202s) | DALDA | main; rs/auth; rs/prov | başka rs/* dalında |
| `http_post` (9526, 16s) | TAMAM | rust/crates/ep-steward:post.rs, rust/crates/proxy:engine_route.rs |  |

## READY FOR HANDOVER: Devir 14 Ara 2026 (rsstew -> yeni rsstew; dal rs/stew `6e3dd773`)

- **Bu turda (cops: "6 ilkel + LiveSources, sonra kalan boşluklar"):** dilim 3a-3g BİTTİ, hepsi iki remote'ta: `355abe47` (TODO geri
  çağrıları + fresh_note, `todofs.rs`), `7ba57e3d` (close_ctx dosya kaynakları), `1722b59c` (6 ilkel `facts.rs` + procscan
  `session_waiting`), `a71e02ae` (`LiveFacts`, ikili `--live-facts`), `23a26913` (ders + ilerletme, `extras.rs`), `bf65d2d6`
  (kota kararı + models.tsv closed, `worldx.rs`), `23f0a85a` (uzak host satırları, `remote.rs`), `66ab225c` (`starts_left`),
  `6e3dd773` (perf + gerçek veri koşusu). Her biri için "copsdev'e hazır: rs/stew <sha>" verildi; GÜNCEL tek sha `6e3dd773`
  (ara commitlerden `5581a3aa` ve `4d78bf0b` kırık test içerir, sonrakiler düzeltti).
- **Kalan (boşluk listesi):** yalnız `close_ctx_live` + `proc_memory` = Python SÜREÇ BELLEĞİ, gölgeden görünmez (KALICI sınır, C8c
  kendi belleğini taşır). Alt notlar: remote `session_facts` zenginleştirmesi yok (`subagent_unknown`), `hosts[]` `last_ok_at` yok.
- **C8c (14 Ara, TBD#488 ONAYLI; kod bitti, canlıya alma/birim/anahtar YOK):** (1) Python K1 kapısı `5dd2ca88` (`feat`, `Python-exception: TBD#488`): `py/claudeops/steward_engine.py` `engine_of`/`python_gate`; `tick_once`, `passive_scan`, `shutdown_tick`, `_persist_retry_step`, `jobs_fast_step` kimlik adımı ve `http_post` bayrak `rust` iken hiçbir şey yapmaz, `python` iken `.engine.lock` `LOCK_SH|NB` tutar (alamazsa atlar); test `py/tests/test_steward_engine_gate.py`. (2) Rust `cops-steward-engine::engine`: bayrak okuma/yazma (`set_flag` yalnız `engine` anahtarını yazar), `EngineLock` (LOCK_EX), `precheck` (reviewer/shutdown/persist_retry/act_journal/ask_gate), `Owner::sync` (saat dışarıdan: bayrak rust -> kilit al, alınamazsa 600 sn sonra bayrağı python'a geri yaz; bayrak python -> bırak; olaylar `steward_engine_mem` `events`), `cli`. (3) `steward_engine_mem` = `steward_engine.db` göç 2 (ayrı db, Python'a dokunmaz; anahtarlar `events`, `first_tick_observe`, `last_tick`). (4) `cops steward engine [status | <kimlik> [rust|python]]` (`cops-cli`, Python'a devir YOK). (5) `cops-stewardd --own-engine` kilidi tutar (tick hâlâ gölge; ilk tick `observe` bayrağı `first_tick_observe` olarak yazılır, uygulayıcılar C8d okur). (6) `cops-proxy::engine_route` saf yönlendirme kararı (gövde `steward` > sorgu > default; makine geneli ve `review/*` hep Python; `/q/<id>` sahibine göre) + `front_steward_engine` anahtar adı: `cops-stewardd`nin HTTP yüzü olmadığı için canlı forwarder'a BAĞLANMADI (C8d/C8e). Kabul testleri `rust/crates/cops-steward-engine/tests/engine.rs` (gerçek Python kapısı alt süreçte, yalıtılmış `CLAUDEOPS_DIR`, sahte saat): her yönde devir, kilit varken Python girmez, Rust ölünce Python devralmaz, Python süren işte Rust alamaz + zaman aşımı geri dönüşü, ikili `--own-engine`. Bilinen: `engine_takeover` olayı kimliğin `log.jsonl`ine DEĞİL `steward_engine_mem`e yazılır (Python günlüğüne yazım C8d).
- **Dilim 4 golden BİTTİ (14 Ara):** `tests/golden.rs` (disk belgeleri + durum satırları + olgular -> `shadow_tick`, 3 yapılandırma x 3 tick, eylemler birebir). Beklenen çıktı `fixtures/golden_e2e.json` (`parity/golden_e2e.py`, `python3 -I`): `steward_golden_tick.json` doğrudan KULLANILAMAZ, çünkü Python testi sahte `_view` görünümleriyle `ncs20261019` gibi tarihli oturumları proje oturumu saymaz; gerçek `_collect_views` blueprint türetir (golden_e2e.py bunu uygular). Python koduna dokunulmadı.
- **Sıradaki:** dilim 4 golden. UYARI: `steward_golden_tick.json` yalnız ÇIKTI taşır, girdiler Python yardımcılarında
  (`py/tests/test_steward_multi.py` `_golden_*`); çekirdek `compose_golden` zaten fikstürü kapatıyor. Uçtan uca (disk belgeleri ->
  `shadow_tick`) golden için girdiler Rust'ta elle yeniden kurulmalı (Python'a dokunma). Daha değerli: `cops-stewardd compare` ile
  gerçek `log.jsonl` karşılaştırması ve `--live-facts` alan eşliği (copsdev/cops canlı koşusu).
- **Kural:** `CARGO_TARGET_DIR=~/.cargo-target/rs-stew`, `CARGO_BUILD_JOBS=4`; `rustfmt --edition 2021 <dosya>`; testler `cargo test -p
  cops-steward-engine` (yeşil, clippy temiz). Gerçek veri koşusu: durum dizini KOPYASI + `claudeops.db` `backup()` (db kipinde
  dosya yetmez); boş `--status-file` `{"sessions":[],"hosts":[]}`. Süren alt ajan/arka plan işi YOK; scratch temizlendi.

## C8b plan (13 Ara gece; cops: "başla, birleştirmeyi bekleme")

Tasarım kaynağı `docs/rs-c8-steward-engine-design.md` 2.1-2.4 ve 4 (C8b satırı). Bu not yalnız iskeletin sınırını ve
dilim sırasını sabitler. Kural: Python'a, canlıya, anahtara dokunulmaz; servis KURULMAZ, ikili yalnız testte koşar;
C8c (kilit/bayrak/yönlendirme, TBD#488 K1) bu izde YOK.

- **Crate:** `rust/crates/cops-steward-engine` (lib) + ikili `cops-stewardd` (`src/bin/`). `copsd`e bağlanmaz (B0/R1:
  `preserve_order` copsd'ye yayılmasın; copsd sürümü `-p copsd` ile derlenir). Bağımlılık: `cops-steward-core`,
  `cops-state` (ayar + belge okuma), `rusqlite` (yalnız kendi gölge db'si).
- **Salt okuma güvencesi:** motorun G/Ç'si iki tipe ayrılır: `Sources` (OKUMA: ayar, kimlik belgeleri, TODO/TBD
  metni, durum satırları, yerel olgular) ve `ShadowSink` (YAZMA: yalnız `steward_engine.db`). Crate `cops-state`in
  yazıcılarını, tmux'u, süreç açmayı, ağ yazımını içe aktarmaz. Test: tick öncesi/sonrası durum dizininin tüm
  dosyalarının (ad, boyut, sha256) birebir aynı kaldığı denetlenir.
- **Gölge db:** `<durum dizini>/steward_engine.db` (0600, WAL, `user_version` göçleri, ORM yok; DB kuralı, Python'un
  `claudeops.db`sine DOKUNMAZ). Tablo `shadow_tick(id, sid, at, mode, actions, dry, idle_why, logs, error,
  inputs_sha)`. C8c'nin `steward_engine_mem`i ileride aynı dosyaya göçle eklenir.
- **Tick (gölge):** kimlik başına: ayar (`steward_config` -> çekirdek `Config`), belgeler (`load_projects`,
  `load_state`, `load_questions`, `load_ideas`, `jobs` eşleri, okuma hatası = tick yok + `error` satırı), görünümler,
  `compose_tick` (C8a) -> `shadow_tick` satırı. Kip ne olursa olsun HİÇBİR eylem uygulanmaz; `actions` "Python
  uygulasaydı" listesidir.
- **Dilimler:**
  1. İskelet: crate, gölge db, okuyucular, saf yerel görünüm kurucu (`_collect_views`in yerel kolu; olgular girdi),
     dosyadan durum satırı kaynağı, `cops-stewardd --once|--interval`, salt okuma testi.
  2. Karşılaştırma: Python `_remember` günlüğü (kimliğin `log.jsonl`i) ile gölge eylemlerin aynı tura eşlenmesi,
     fark sınıfları, `cops-stewardd compare` raporu (C8b kabul ölçütü bu raporla okunur).
  3. Canlı kaynaklar: yerel `/api/status` (loopback, token dosyadan, argv'ye girmez) ve yerel olgular
     (`cops-procscan`: son cevap, son etkinlik, bağlam, sahip diyaloğu, alt ajan; PaneObs için `cops-tmux::text`
     paritesi), uzak satırlar aynı `/api/status`tan (B3b önbelleği) + uzak facts yoklaması.
  4. Golden: `py/tests/steward_golden_tick.json` fikstürü uçtan uca (okuyucular + görünüm + `compose_tick`).
- **Canlıya alma bu izde YOK:** 7 günlük gölge koşusu (servis birimi, ölçüm) copsdev kuyruğunda; birim dosyası
  yalnız örnek olarak `docs/`a yazılır.
- **Dilim 1 (iskelet) BİTTİ:** `rust/crates/cops-steward-engine`: `reader.rs` (ayar -> `Config`, `load_projects/state/
  questions/ideas/jobs`, `_ownership_index`, `_world`; `cops-ep-steward::store::load` üzerinden, bozuk belge = hata
  satırı, kanıt yedeği YAZILMAZ; `cops-ep-steward`te `project_meta`/`reviewer_ids`/`discover_ids` `pub` oldu),
  `views.rs` (`_collect_views` yerel kolu, saf; olgular `LocalFacts`), `shadowdb.rs` (`shadow_tick` tablosu, göç 1),
  `shadow.rs` (`Sources` okuma arayüzü, `Gap` listesi: `remote_views`, `todo_callbacks`, `fresh_note`,
  `lessons_advance`, `close_ctx`, `proc_memory`, `quota`, `world_extras`, `local_facts`), ikili `cops-stewardd`
  (`--state-dir` ZORUNLU, `--status-file`, `--sid`, `--db`, `--once|--interval`, en az 15 sn). ACİL DURDURMA ->
  `observe`+`drain`; kapalı kimlik `skipped=disabled` (Python `tick_round` gibi koşmaz). Bilinen fark: Python
  `_from_dict` türe bakmaz, Rust tür uyuşmazlığında hata satırı yazar. Testler `tests/shadow.rs` (7): durum dizini
  tick öncesi/sonrası bayt bayt aynı, bozuk belgede yazım yok, ikili uçtan uca.
- **Dilim 2 (karşılaştırma) BİTTİ:** `compare.rs` (saf) + `cops-stewardd compare --state-dir DIR [--db] [--sid]...
  [--hours 24] [--pay 120]`: Python günlüğü (`log.jsonl.1` + `log.jsonl`, yalnız okunur) `event=action`/`would:<kind>`
  olayları, imza `(kind, name, reason)`. `log_event` 15 dk tekilleştirdiği için gölge eylemi `[at-900-pay, at+pay]`
  içinde günlükte varsa eşleşir; günlük olayı `[ts-pay, ts+900+pay]` içindeki gölge satırlarında yoksa `python_only`
  (gölgenin koşmadığı aralık sayılmaz). Fark sınıfı = satırın `gaps` adları ya da `unexplained` (kabulde 0 olmalı).
  Rapor: `shadow_compared/matched`, `python_compared/matched`, `shadow_only`, `python_only`, `classes`. db yoksa
  hata, OLUŞTURMAZ. Testler `tests/compare.rs` (4). Sınır: imza yükü (`payload`) karşılaştırmaz; `_remember` başarısız
  eylemi de yazar (`ok=false`), eşleşmede ayrılmaz.
- **Sıradaki (dilim 3) boşluklarını kapatma sırası: `todo_callbacks`+`fresh_note` (TODO/TBD okuyucu, `todoscan`),
  `local_facts` (`cops-procscan`), `close_ctx`/`lessons_advance` (`tickctx::close_ctx` G/Ç'si), `quota`, `remote_views`.
- **Dilim 3a (TODO geri çağrıları + `fresh_note`) BİTTİ:** `todofs.rs` (SALT OKUMA: `_doc_path` worktree ana klasörü `.git`
  dosyasından süreçsiz, 2 MB sınırı, `_scan_todo`/`_doc_text_of`/`_todo_sha_of`/`_open_tbd_of`/`_open_work_gated_of`/
  `_oldest_open_of`/`_claim_check_of`/`_ready_check_of` yerel kol, `_fresh_note_project`); cwd çözümü Python sırası (uzak = "",
  filo satırı, `instances` kaydı). `pid_alive` sinyalsiz (`/proc/<pid>/stat`; clippy `libc::kill` yasağı). `shadow.rs` `gaps`
  listesinden `todo_callbacks` ve `fresh_note` çıktı. Kalan: `lessons_advance`, `close_ctx`, `proc_memory`, `quota`,
  `world_extras`, `remote_views`, `local_facts`. Uzak ready/claim = dilim 3c. Testler `tests/todofs.rs` (3).

- **Dilim 3b (`close_ctx`) BİTTİ:** `closectx.rs` (`FileCloseIo`: sorular, varaka işleri, reviewer kimliklerinin `findings.json`ı, SALT
  OKUMA; saf gövde C8a `tickctx::close_ctx`). Hâlâ boş: koşan review anahtarları, ilerletme adayları, ders satırları; satırda
  `close_ctx_live` boşluğu olarak durur (eski `close_ctx` tam boşluğu kalktı, `iş yok` kapatma artık hata satırıyla engellenmez).
  Kalan boşluklar: `lessons_advance`, `close_ctx_live`, `proc_memory`, `quota`, `world_extras`, `remote_views`, `local_facts`.

- **Dilim 3c (`local_facts`) eşleme (Sonnet taraması, 14 Ara; Python `_collect_views` L1559-1612, `web_steward.py`):**
  Var: `last_assistant` = `cops_providers::live::Live::last_exchange` (chat.rs); `last_activity` = `Live::last_request_epoch`
  (claude_transcript.rs); ucli `context_tokens` = `Live::live_context`; `waiting_for` = `cops_procscan::owner_dialog::
  session_waiting_for`; `shell_only_stale` = `Live::shell_only_stale` (claude + sid kapısı çağıranda); `started_at` =
  `cops_procscan::status::Probe::started_at`; `subagent_active` (b)+(c) = `Live::background_work` (pane `cops-tmux`
  `capture_plain`); oturum bulma `cops_procscan::discovery::find_sessions`/`find_by_name`, transkript `transcript::jsonl_path_for`.
  YOK (yeni yazılacak): claude `context_tokens_for` (son 256 KB, son asistan `usage` girdi+cache_read+cache_creation),
  `owner_input_at` ve `waiting_since` (`statusUpdatedAt/1000`), `question_open` "input needed" kuralı (`open_dialog_reason`
  benzer ama farklı), `subagent_active` (a) kolu (`<jsonl>/subagents/agent-*.jsonl` mtime, `SUBAGENT_QUIET_SECONDS`), ucli
  `idle_since` (`activity==waiting_for_stdin` -> `last_activity_unix`) ve `cache_ttl` (`--cache-ttl` argv, sonuncu kazanır, yoksa
  `ucli_cost_config`). Sıra: önce bu 6 ilkel (saf, vektörlü), sonra `LiveSources: Sources`.

- **Dilim 3c BİTTİ (kodda):** `facts.rs` (6 ilkel: `context_tokens`, `dialog_state` + `iso_epoch`, `question_open`, `subagent_dir_active`,
  `ucli_idle_since`, `ucli_cache_ttl`; procscan'a `owner_dialog::session_waiting` = `waitingFor` + `statusUpdatedAt`), `live.rs`
  (`LiveFacts`: `find_sessions` + `cops_providers::Live` + `Tmux::capture_plain`, `stuck_cmd` kalıbı), ikili `--live-facts`
  (varsayılan KAPALI; açıkken `local_facts` boşluğu satırdan düşer). DOĞRULANMADI: gerçek filoda Python ile alan alan karşılaştırma
  (yalnız birim testleri + boş tarama testi); `compare` ile canlı koşuda okunmalı. Bilinen fark: Python `float(statusUpdatedAt)`
  sayısal metni de kabul eder, Rust yalnız sayı.

- **Dilim 3d (`lessons_advance`) BİTTİ:** `extras.rs`: `_lessons` (reviewer kimliklerinin `ucli-lessons.md`'si, hedef kapalıysa boş),
  `_advance_candidates` (`advance_findings` açıkken `exported` bulgular + yerel `todo_status`; uzak aday için uzak TODO okunmaz,
  dilim 3g), `close_ctx` artık ders/ilerletme girdilerini de görür; `lessons_advance` boşluğu satırdan kalktı. Ders durumları
  `Reader::all_states` (gölgede koşan kimlikler; Python `steward_ids()` ile eşitliği doğrulanmadı).

- **Dilim 3e (`quota` + `world_extras`) BİTTİ:** `worldx.rs`: `models.tsv` `# CLOSED` (`world.closed`), kota bekçisinin KALICI son kararı
  (`steward/quota.json` `decision.action` drain/shutdown/stop): drain ya da beyin ucli ise `quota_held` (proje CLI'ı satır `cli`,
  yoksa instance kaydı, yoksa claude). Python bellekteki taze karardan bir yoklama kadar geride olabilir (fark sınıfı). Görünümler
  Python gibi EXTRA'sız dünyayla, `compose_tick` genişletilmiş dünyayla kurulur. Kalan boşluk adı `world_extras` = YALNIZ
  `starts_left` (tur başlatma bütçesi: gölgede başlatma yok, kimlikler arası düşüm hesaplanmıyor).

- **Dilim 3f (`remote_views`) BİTTİ (zenginleştirmesiz):** `remote.rs`: uzak satırlar `/api/status` `sessions` (host damgalı) ve `hosts[]`
  (ikili `--status-file` artık `hosts`u da okur; `Sources::host_status`, `None` = `remote_views` boşluğu satırda kalır).
  `fresh_hosts`, `with_availability` (`unavailable`, `remote_actions`), `remote_view`/`remote_views` (`select_rows` + blueprint
  çözümü). Bilinen farklar: `hosts[]` `last_ok_at` taşımaz (taze = `ok`; stale-while-error bayat satırı taze sayar), geri çekilme
  Python belleği, `session_facts` zenginleştirmesi (son asistan, başlangıç, alt ajan) YOK: `subagent_unknown` kalır.

- **Dilim 3g (`starts_left`) BİTTİ:** `shadow_tick_with(.., starts_left)`; ikili turu Python gibi `max(0, max_starts_total)` ile açar, her
  kimlikten sonra o satırın uygulanacak `start` eylemi kadar düşer (`world_extras` boşluğu tur içinde kalkar).
- **Gerçek veriyle ilk koşu (14 Ara, doğrulama):** canlı durum dizininin KOPYASI (`settings.json`, `steward/`, `models.tsv`, `claudeops.db`
  `backup()`; db kipinde belge okuması DB ister, dosya kopyası yetmez; kimlikler `observe` açıldı) boş `--status-file` ile
  `cops-stewardd --once`: 4 kimlik hatasız, `default` 5 / `iso` 10 eylem. Canlı dizine yazım YOK (dosya sayımı aynı). Debug derlemede
  ~22 sn (sıcak nokta: proje başına dosya taramaları; `instances` tek yükleme + klasör çözümü önbelleği 37 -> 22 sn); release ölçülmedi.
  HÂLÂ doğrulanmadı: Python `log.jsonl` ile `cops-stewardd compare` ve canlı `/api/status` ile alan eşliği.
- **KALICI gölge sınırı (boşluk DEĞİL, tasarım):** `proc_memory` (`_DIALOG_STUCK`, `_SEND_FAILS`) ve `close_ctx_live` içindeki koşan
  review anahtarları (`web_review.running_keys`) Python SÜREÇ BELLEĞİDİR; ayrı süreçteki gölge motor göremez. Karşılaştırma
  raporunda `gap:proc_memory`/`gap:close_ctx_live` sınıfı olarak kalır; Rust motor kendi belleğini C8c'de (`steward_engine_mem`,
  TBD#488) taşıyacak. Dilim 4 (golden fikstür) sırada.

## Devir 13 Ara 2026 23:2x (rsstew20261213; dal rs/stew `3ae22789`)

- **Bu turda:** T10 `tickctx` `dccf87db` (`_ready_check_of` yerel içerme + uzak bütçe, `_fresh_note_project`, `_has_question_of`, `_close_ctx`, `usage_tick` + `usage_poll`, `_tick_round_inner` tur bütçesi; ayrıntı "## C8a" tickctx maddesi). Kapı `parity/c8a_gate.sh [--test] [dilim...]` `45d033dd`: üreticiler `PYTHONHASHSEED=0` ile, bayat vektör/`map.py --check` kirliyse durur. İlk koşusu nowork, todoscan (geçici yol), usage_poll, advance (`3ae22789`) belirlenimsizliğini buldu, düzeltildi. `map.py` UNPORTED daraldı (AÇIK (Rust'ta yok) 107 -> 6), EKSİK 0.
- **Sıradaki:** C8b gölge kip iskeleti; ön koşullar (C7 rs/proc `3ae902a8`, B3b, rs/tmux `54d40b6b`, rs/prov `dc1f5791`) `origin/main`de. Önce `origin/main`i dala al (dal 7 commit geride). PaneObs paritesi (`cops-tmux::text` ile gözlem kurulumu) C8b motor crate'inde. C8c TBD#488 K1 onay satırı sahipte (girme).
- **Kural:** üreticiyi elle koşarken de `PYTHONHASHSEED=0`; kapının çıkış kodunu boru hattında (`| tail`) kaybetme. Süren alt ajan/arka plan işi yok; `~/.cargo-target/rs-stew` silindi.

## Devir 13 Ara 2026 gece (rsstew20261213; dal rs/stew `7417d592`)

- **Bu devirde (hepsi `cops-steward-core`, C8a saf dilimleri, Python paritesi, motor bağı ve anahtar YOK, Python'a dokunulmadı):** `todoscan` `43327fbd` (compose TODO/TBD geri çağrılarının çekirdeği), `launch` `46e88c72` (`_launch_kwargs`, başlatma kapıları, `StartFails`), `sendflow` `fd639357` (`_send_verified` adım makinesi, ucli takılma merdiveni, gönderim/diyalog kayıtları; pane ayrıştırma çağıranda, `PaneObs`), `watchdecide` `0aa6eefb` (ucli maliyet bekçisi, kota tutma/yeniden açma, direktif TODO kaydı), `hosthealth` `7417d592` (uzak devre kesici, `_remote_post` eşlemesi, disk bekçisi). Ayrıntı her dilimin "## C8a" maddesinde. Hepsi iki remote'ta; "copsdev'e hazır" satırları yazıldı.
- **Tasarım kararı:** çekirdek `cops-tmux`a bağlanmaz (regex özellik birleşmesi, B0); karar makineleri önceden ayrıştırılmış gözlem alır, G/Ç iki aşamalı (plan -> sonuç) ya da `RemoteIo` gibi özellikle verilir. Bellek durumları (`StartFails`, `UcliStuck`, `SendState`, `CostWatch`, `QuotaClosed`, `HostHealth`, `DiskWatch`) C8c'de `steward_engine_mem`e yazılacak tipler.
- **Sıradaki (sahipsiz) iş:** T10'un kalan saf kararları: `_ready_check_of` yerel yol içerme kısmı, `_fresh_note_project`, `_has_question_of`, `_close_ctx` küme kurulumu (C8b görünüm toplamanın saf kenarı), `usage_tick`, `max_starts_total` turu bütçesi (5987-6013). Sonra C8b iskeleti B3b/C7 hazır olunca. C8c için TBD#488 K1 onay satırı sahipte (ajan yazmaz).
- **Açık kalanlar:** `map.py` eşleme bloğu yeni dilimler (keepwarm..hosthealth) için yeniden üretilmedi (`python3 parity/map.py`); üreticiler `-I` OLMADAN koşar (`web_steward` içe aktarımı site-paketindeki `websockets`i ister); üreticileri `cargo test`ten önce koşturan kapı betiği yok; `strip_ansi`/`input_box` gözlem kurulumunun Rust (`cops-tmux::text`) paritesi motor bağlanırken denetlenmeli.
- **Kurallar:** `CARGO_TARGET_DIR=~/.cargo-target/rs-stew`, `CARGO_BUILD_JOBS=4` (silindi, yeniden derler); `cargo fmt --all` koşma. Süren alt ajan/arka plan işim YOK.

## Devir 12 Ara 2026 (rsstew, dalga 3; dal rs/stew)

- **Biten (hepsi `cops-ep-steward`, anahtar `front_steward_post_local` KAPALI, Python paritesi, ayrıntı `docs/rs-ep-steward.md`):** C9 `review/where` (§24), C4 D+ `note` + `project/remove` (§26), `projdir::project_cwd/project_cli` çözücüsü (§27), C9 `review/export` (§28), `projdir::live_scan` gerçek tarama kapanışı (§29), `identity/transfer` (§30). `cops-steward-core` fmt-only `style:` commit'i `3e9c11f4`. C8a saf dilimlerinin tamamı (keepwarm, nowork, lessons, advance, quota, jobs1/2, tbd, compose) daha önce bitti.
- **Kalan işler ve bağımlılıkları:**
  - C9 koşucusu (`review/run|cancel|verify`, `disable|remove|only` çalışan işi iptal eder): C5b (oturum açma, rsprov) ve C6c (ucli alt süreci) gerekir.
  - C4 ayar yazma ailesi (`config|quota|enable|review/exclude|identity/create|identity/remove`): C4 kapsamı DEĞİL, ayar yazma ailesi Rust'a geçince.
  - C8 motoru: C8a saf çekirdek hazır; C8b gölge kip B3b (uzak önbellek) ve C7 (zamanlayıcı kalıbı) ister, C8c K1 onayı ister. Motor sınıfı uçlar (`directive|restart|stop|handover|brain|up|shutdown|tick|tour|cards/refresh|job/submit|register|ask|answer|project`, `idea/export`) C8'e kalır.
  - C8a K1 (Python istisnası): TBD#488 onay satırı sahipten gelmeden BAŞLAMA; satırı ajan yazmaz.
- **Bilinen sınırlar:** `reviews_root` Rust'ta `docs.dir()`, Python'da `STEWARD_DIR` (sembolik bağ yazımı farkı `review/export` metnini değiştirir); `cops-procscan` `usage::tests::cache_first_none_then_value_and_error_keeps_last_good` yük altında bir kez flaky; `identity/transfer` geri alma en iyi çaba, yalnız `files` kipinde sınandı.
- **Kurallar:** `cargo fmt --all` koşma (`-p`/`rustfmt <dosya>`); `CARGO_TARGET_DIR=~/.cargo-target/rs-stew` + `CARGO_BUILD_JOBS=4`, iş bitince sil. Süren alt ajan/arka plan işim YOK.

## Durum ve devir (27 Kas 2026): BİRLEŞTİRMEYE HAZIR (kapsam: `steward.py` saf kararları); AÇIK maddeler aşağıda

`parity/map.py --check` temiz (EKSİK 0). `steward.py` öğelerinde `AÇIK` kalmadı; bu "eşlik tamam" DEMEK DEĞİL: diğer
değnekçi modülleri ve çağıranlar test satırlarında `AÇIK` durur ("Açık davranışlar"), ders listesinin kısmen ya da hiç
karşılanmayan maddeleri "Python dersleri"ndedir. Crate hiçbir yere bağlı değil (canlıya alınacak Rust ucu yok);
canlı davranışı yalnız bu daldaki `py/` `fix:` commit'leri değiştirir (web restart gerekir). Kapı kararı cops'ta.

`origin/main` dalda (`6c5588a6`, main `7e7d8b72`, rs/rev dahil). Birleşik ağaçta `cargo test --workspace` 889/0, clippy temiz, tam
Python 5968 OK (23 atlandı), `cops-steward-core` (map/gen/golden) denetimleri temiz. `tail_log` da bozuk satırı atlar
(`a23c2b60`; G/Ç, Rust eşi yok). `cops-procscan`
eşleme denetimi de bu `main` ile temiz (EKSİK 0, hata 0).

Grup 7 (27 Kas, `02a8020b`, `3a16c731`, `8743427e`): `steward.py`deki G/Ç işlevlerinin içinde kalan saf mantık taşındı;
Python öğesi satırlarında `AÇIK` 10 -> 0, test satırlarında 189 -> 184 (`CardCoreTest` iki testi, `TourDeliveryTest`
iki testi ve persona testi Rust testiyle kapandı). Taşınanlar ve G/Ç sınırı (okuma/yazma çağıranda, girdi
parametre ya da geri çağrı, çıktı veri):
- `prompts::persona_text(override, bundled)`: paketli dosya `bundled()` (okunamazsa `None`).
- `tour::tour_delivery(prompt, workspace, now, lang)` -> `TourDelivery { message, path, dir }` (+ `tour_prune(adlar)`:
  silinecekler). Klasörü oluşturma, yazma, listeleme, silme çağıranda.
- `cards::git_recent(cwd, n, exists, run)` (argv `git_recent_argv`, ayrıştırma `parse_git_log`) ve
  `cards::build_raw_card(cwd, read_head, git)`: `source_hash` Python ile birebir (`raw_card_from_docs` ile ortak yardımcı).
- `store::transfer_source` (kilitlerden önceki denetimler, hata sırası Python'la aynı; kilit sırası döner) +
  `store::transfer_project` (kilitler altında taşıma planı: kayıt, `open` ya da iletilmemiş sorular, iki iş listesi de
  listeyse `project`i bu ad olan işler; yazım sırası belgede). `project_owner`, `steward_ids()`, reviewer kümesi girdidir.
- `report::log_entries_for_date(metin, tarih)`, `report::compact_log(tarih, metin)` (`None` = dokunma),
  `report::dry_report(günlükler, hours, now)`, `report::missed_summary_dates(now, days, has_daily, has_entries)` (Python'un
  `_NO_LOG_DAYS` önbelleği yalnız hız içindir, çağıranda kalır), `report::summary_text(..)` (bekleyen sayıları ve sahipsiz
  kaynak satırı; `orphan_summary` sonucu girdidir).
- `store::apply_review_where_answer(q, parsed, find_local_copy, projects, ctx, questions)`: `parsed` =
  `review_remote.parse_answer(q.answer)` sonucu. `parse_answer` `review_remote.py`dedir (bu crate'in kaynağı değil) ve
  taşınmadı: test satırları AÇIK kalır (aşağıda).
`pyc`: `readlines` (metin kipi satırları), `int_str` (`"%d" % int(x)`), `mktime_iso_seconds` (`mktime(strptime(..))`),
`to_float` artık Unicode ondalık rakamı kabul eder (Python `float("１２")` 12; eski Rust `None` dönüyordu, bu düzeltme diğer
grupların vektörlerini değiştirmedi). Parite: `parity/io_cases.py` Python işlevlerini yalıtılmış geçici dizinde GERÇEK
dosyalarla (git deposu sabit tarihli) çalıştırıp `fixtures/io/<işlev>.json.gz` yazar (11 işlev, 1033 kayıt; çıktı
belirlenimli, iki koşu aynı); `tests/parity/iocore.rs` aynı girdileri Rust'a verir. Kenarlar: boş/bozuk tipli alan, eksik
dosya, Unicode (tam genişlik rakam, U+2028, emoji), CRLF, NaN/inf, bozuk JSON satırı, reviewer/geçersiz/ayarsız kimlik,
silinmiş proje. Yerel saat yalnız `TZ=UTC` ile sınandı.
`origin/main` bu daldan ileride (27 Kas, `feae0764`, 61 commit; rs/state orada). Deneme birleştirmesinde (`git merge-tree`)
çakışan dosyalar: `py/tests/test_steward_tbd370.py`, `rust/Cargo.toml`, `rust/Cargo.lock`. Birleşik ağaçta testler ve
`map.py --check` yeniden koşulmalı (merge bu turda YAPILMADI). Açık dallara yapılan atıflar o dallar birleşene dek
bu ağaçta doğrulanamaz.

Taşınan: `identity.rs`, `markers.rs` (`fa5cecc`), `cards.rs`, `prompts.rs` (`c9e1d80`), grup 1 (soru/fikir):
`questions.rs`, `store.rs`, `notify.rs`, `inserts.rs`, `logdedup.rs` (+ `cards.rs`de `make_card`, `mark_card_stale`,
`note_card_failure`; `identity.rs`de `derived_of`, `project_key`: `owner_key` kopyası kalktı) ve grup 2 (`a619ca2`):
`world.rs` (`World`, izlenen oturumlar, satır seçimi, teslim), `closing.rs` (devir erteleme, kontrollü kapatma, bağlam
sorusu, toparlama, DONE çelişkisi), `gates.rs` (iş/cevap kapıları, beyin araç hükmü), `generic.rs` (`generic` rolü),
`ask.rs` (`steward_ask`: `owner_class`, `blocked_reason`, `tour_eligible`), `tour.rs` (`review_items`, işaret kayıt
eylemleri, `plan_markers`); grup 2'nin bağımlılığı olduğu için `markers.rs`e `clip_words`, `is_conditional_note`,
`marker_next_work` de alındı (grup 3 bunları atlar). `map.py`: 1331 -> 921 EKSİK satır (grup 1 ve 2 işlev
satırlarında EKSİK yok; kalanlar sonraki grupların öğeleri ve testleri). Grup 2 işlevlerini de çağıran üç test satırı
başka grubun öğesini beklediği için EKSİK kalır (`_ask_gate_lines`, `daily_summary`, `plan_tick`). "Saf çekirdek çağrısı
yok, gerekçe yazılmadı" satırlarının tümü kapanış grubunundur. `owner_class`/`blocked_reason` kaydı için `record.py`
`steward_ask` sarmalı ve `map.py` `DEPS` genişletildi.

Grup 3 (boşta/kurtarma): `recovery.rs` (API hatası ve otomatik "devam", `loop_guard`, sonuç doğrulama),
`idletext.rs` (son cevap/sahip cevabı okuyucuları, sıradaki iş, bayat not), `idle.rs` (`plan_ucli_idle`,
`plan_claude_idle`), `explain.rs` (`explain_idle`, `explain_idle_all`). `explain_idle_all` saf olduğu için
kapsam dışı ve `io_functions.json` listelerinden çıkarıldı. Grup 3'te taşınmayan öğe yok. `map.py`: 921 -> 718 EKSİK.
`pyc`: `ci_span` eklendi, `py_pattern` `(?im)`/`(?is)` bayrak gruplarında da büyük/küçük harf hazırlığı yapar.

Grup 3 sözleşmesi (T10): saat parametredir. Boşta planları `IdleInput` + geri çağrılar alır (`None` dönüşü =
bilinmiyor/Python istisnası; `has_question` için "soru var"). `explain_idle` `ExplainInput` alır
(`from_idle` ile boşta girdisinden). `without_stale_note` `Cow` döner. Parite: elle girdiler `parity/hand_cases.py`
"grup 3" bölümü (geri çağrı tabloları girdide; istisna fırlatan çağrı `null` kaydedilir; `plan_api_recovery`
`eligible` tablosu görünüm başınadır). Python istisnası beklenen vektörde Rust'ın hata dönmesi yeterlidir (sınıf ve
ileti karşılaştırılmaz).

Grup 4 (gözlem/rapor): `observe.rs` (`observe_filter`), `report.rs` (`daily_path`, `dry_report_text`,
`dry_ask_due`, `summary_due`, `_names`, `_kind_counts`, `_ask_gate_lines`, `daily_summary`, `summarize_projects`).
Taşınmayanlar (kapsam dışı listesinde, günlük/rapor dosyası G/Ç'si, T10): `write_daily`; `log_entries_for_date`,
`dry_report`, `missed_summary_dates`, `summary_text`in saf kısmı grup 7'de taşındı (`_NO_LOG_DAYS` önbelleği çağıranda). `map.py`: 718 -> 662 EKSİK; kalan 662'nin
10'u `plan_tick` ve iç işlevleri, 219'u `plan_tick`i çağırdığı için bekleyen test satırı, 433'ü kapanış grubunun "saf
çekirdek çağrısı yok" satırıdır.

Grup 4 sözleşmesi (T10): `daily_path(STEWARD_DIR, ..)`; `daily_summary` günlük kayıtlarını ve `SummaryExtras`ı
(bekleyen sayıları, sahipsiz kaynak, `answered_by`) çağırandan alır; `summary_due` sürecin `TZ`sine uyar. Parite:
elle girdiler `parity/hand_cases.py` "grup 4" bölümü.

Grup 5 (`plan_tick`): `tick.rs` (`TickInput`, `plan_tick`, ortak yardımcılar, `Tick` durumu) + aşama modülleri
`tick/economy.rs` (1 eşik devri, 1b bağlam sorusu, 2 devir sonrası yeniden açma, 2b sahibin paused kapatması),
`tick/marks.rs` (3 işaretler ve iki adımlı DONE, ertelenmiş DONE), `tick/slots.rs` (4 cevap iletimi, 5 uğrama/başlatma,
6 slot baskısı), `tick/tour.rs` (6a API kurtarma, 6b rutin yükseltme, 7 beyin turu). Aşama sırası, eylem sırası
(`auto_answer`ın devirden önceye eklenmesi, aynı oturuma birleşen `more_ids` dahil) ve `state` yazım sırası Python'la
aynı. Python iç işlevleri `Tick` yöntemleridir (`// py: plan_tick._mine` vb.; `map.py` onları üst işlevden çözer).
Parite: 600 kayıtlı vektör (yeniden kaydedildi, TBD#370 düzeltmelerinden sonraki `steward.py`) + 673 elle girdi
(`parity/hand_cases.py` "grup 5": tohum 5, 3 tick'lik zincirler, durum bir sonrakine geçer; erişilemeyen host ve keepwarm
zinciri için hedefli girdiler; bozuk tipli durum alanları). Altın tick (`py/tests/steward_golden_tick.json`) Rust'ta 3
biçimde birebir: `world=None`, Python'un kurduğu default dünyası, Rust `build_ownership_index`+`world_for` ile kurulan
dünya (ikisinin eşitliği de sınanır); girdiler testin kendi üreticilerinden `parity/golden.py` ile
`fixtures/golden_tick_input.json`a yazılır (`--check` bayatlığı söyler). Satır kapsamı `parity/tick_cover.py`
(`sys.settrace`, coverage paketi yok): 515 çalıştırılabilir satırın 515i koştu (kayıt 498, elle girdiler +17). Bu SATIR kapsamıdır, dal kapsamı değil: tek satırlı koşulların her iki yönü (ör. `any(...)` kısa devresinin her alt koşulu) ayrıca ölçülmedi. `map.py`: 662 -> 433 EKSİK; `plan_tick` öğelerinde ve onu çağıran
428 test satırında EKSİK yok, kalan 433'ün tümü kapanış grubunun "saf çekirdek çağrısı yok" satırı.

Grup 5 sözleşmesi (T10): `plan_tick(TickInput)` -> `(eylemler, yeni state)`; girdi `state` değişmez. Geri çağrılar
`&dyn Fn`: `open_work`/`open_tbd`/`open_work_real` `Option<i64>` (None = bilinmiyor), `claim_check` `Vec<String>`,
`todo_sha` `Option<String>` (None = okunamadı ya da istisna; Python yutar). Bozuk tipli `state` alanında `BadValue`.

Grup 2'de taşınmayanlar (`tour_delivery`in saf kısmı grup 7'de taşındı): `panic_active`, `set_panic`, `read_brain_mcp`, `touch_brain_mcp` (dosya G/Ç'si;
kapsam dışı listesinde); `steward_ask.passes`, `decisions_path`, `decisions_section` (cevap kapısı uygulaması; `steward.py` bölgesinde
değil, `map.py` satırı yok; `passes` saftır, cevap yolunu taşıyan iz almalı).

Grup 2 sözleşmesi (T10): `review_items(TourInput)`; `plan_markers(.., now)` (Python `time.time()` okur);
`ask::*` ve `plan_deliveries`te saat parametredir; `panic_path(STEWARD_DIR)`; `upper_main_views`/`pick_delivery_view`
ödünç referans döner; `shutdown_note_result`, `note_project_next`, `request_pause_close` verilen sözlüğü yerinde
değiştirir, `plan_shutdown` yeni `sd` döner. Parite: elle girdiler `parity/hand_cases.py` "grup 2" bölümünde (ayrı
tohumlu rastgele üretici; geri çağrılı dallar yalnız kayıtlı vektörlerde). `topic_match` elle girdisi küme sırasına
bağlıydı, sıralı seçime çevrildi (artık belirlenimli).

Grup 1'de taşınmayanlar (kapsam dışı listesinde duruyor; T10 uygulama katmanı ya da sonraki grup):
- `apply_review_where_answer` ve `transfer_project`: grup 7'de taşındı (yukarıda). `answer_question` çekirdeği
  `Answered::Done { review_where: true }` ile çağırana bildirir; çağıran `apply_review_where_answer`i çağırır.
- `remove_project`, `auto_remove_labels`, `project_owner`, `log_event` ve diğer günlük/depo G/Ç'si.

Depo çekirdeği sözleşmesi (T10): çağıran kimlik kilidini alır, belgeyi okur, çekirdeği `now` ve kimlik üreticisiyle çağırır,
`dirty`/`Some`/`true` ise kaydeder. `upsert_project` sonrası: kaydet; `host_changed` ise `clear_project_state` + `project_host`
olayı; `auto_label_via` doluysa etiket kaldırma. `log_dedup` durumu (`LogSeen`) çağıranda tek kopya tutulur.
`questions::{open_questions, undelivered_answers, recent_answers}` bu süzgeçlerin tek kopyasıdır (`prompts` bunları kullanır).

Parite kaydı: durumlu işlevler `record.py` `STATEFUL` listesinde (saat dondurulur; önceki/sonraki belge, üretilen kimlikler ve
istisnalar kaydedilir; ana iş parçacığı dışındaki çağrılar ve kilit/disk hataları kaydedilmez). `record.py <ad...>` yalnız o
vektörleri yeniden yazar. `python3 -I` ile koşar (kullanıcı paketleri sistem paketlerinin önüne eklenir; yoksa testlerin bir
kısmı yüklenemez). `gen.py` artık `src/unicode_gen.rs`yi de üretir (`casefold`, `isdigit`). Crate'te `rustfmt.toml`
(`max_width = 120`): mevcut dosyaların biçimi buydu, ayar commit'lenmemişti.

Grup 6 (kapanış): test satırları testler okunarak kapatıldı. Bir test satırı şu dört yoldan biriyle kapanır: (a) kayıtlı
saf çağrılarının parite testi; (b) kendi adını `/// py:` ile taşıyan Rust testi (`tests/parity/pytests.rs`); (c)
`parity/test_reasons.json` gerekçesi (G/Ç, uç, CLI ya da başka dalda taşınmış; dal ve commit yazılı, o dallar yazım
anındaki uç hallerine göre); (d) `AÇIK:` ile başlayan gerekçe (taşınmadı). Sınırlar: (a) türü satır, o testin KENDİ
girdisinin tekrar oynatıldığını söylemez (işlev başına en çok 250, `plan_tick` 600 çağrı özet sırasıyla seçilir); aynı
satırdaki "bu crate dışındaki çağrıları" notu `map.py`nin statik taramasıdır (testin ve yardımcılarının doğrudan
`modül.işlev(...)` çağrıları; dolaylı çağrıları ve sınanan iddiayı bilmez) ve en çok 5 adı yazar.

Kapanış doğrulaması (27 Kas): `record.py` yeniden koşuldu (2.591 test, 0 hata; `test_calls.json` birebir aynı) ve
`hand_cases.py` ile birlikte TAZE üretilen vektörlere karşı crate testleri geçti; sonra depodaki fixture'lar korundu.

Python `re` farkları için `pyc::py_regex` (`\b \w \W \s \S` Python tanımıyla; `(?i)` desende girdi `pyc::ci_input`tan geçer);
sonraki gruplarda da bunu kullanın, desenleri elle yazmayın.

## C8a: değnekçi motorunun saf eksikleri (`docs/rs-c8-steward-engine-design.md` 2.2)

Dilim başına: kaynak modül `src/<dilim>.rs`, üretici `parity/c8a_<dilim>.py` (GERÇEK Python, `env.isolate()`, ağ ve
`~/.claude` yok; kapı `parity/c8a_gate.sh [--test] [dilim...]` hepsini `PYTHONHASHSEED=0` ile `cargo test`ten ÖNCE koşar, üretici
kırmızıysa, `fixtures/c8a` git'tekinden farklıysa (bayat vektör) ya da `map.py --check` temiz değilse durur), vektörler `fixtures/c8a/<modül>.<işlev>.jsonl.gz` (üretici yalnız
kendi önekini silip yazar; `fixtures/hand` `hand_cases.py`nin, oraya yazılmaz), testler `tests/parity/<dilim>.rs`
(`harness::run_c8a`). `/// py:` adları modülle nitelenir (`steward_keepwarm.plan_keepwarm`): `map.py` yalnız
`steward.py` + `DEPS` öğelerini tabloya alır, bu adlar tabloyu değiştirmez.

- keepwarm (`steward_keepwarm.py`, 159 satır) -> `src/keepwarm.rs`: `plan_keepwarm`, `_skip_reason` (`skip_reason`),
  `_waits_on_owner` (`waits_on_owner`), `chain_exempt`, `keepwarm_text`, `has_work` ve modül sabitleri. Hepsi taşındı.
  Sözleşme: `plan_keepwarm(IdleInput, open_work, owner_projects, answer_pending)` -> `(eylemler, yeni state)`; girdi
  `state` değişmez; `open_work`in `None` dönüşü (bilinmiyor/Python istisnası) iş yok sayılır; `owner_projects` ve
  `answer_pending` için Python'daki `None` = boş dilim. Bozuk tipli `keepwarm`/`ho_pending`/`ho_close`/`ho_pause` ya da
  oturum kaydı (`at`/`n`) `BadValue` (Python `TypeError`/`ValueError`/`AttributeError`); kayıt Python'daki gibi yalnız
  ilk süzgeci (planlanan, `ho_pending`, diyalog) geçen oturum için okunur. İkili listesini `dict()` gibi kabul etmek
  taklit edilmez (`recovery::dict_of`, öteki gruplarla aynı). `age_min` = Python `round(x, 1)`: `pyc::round_to` (tam
  ondalık değer, yarımda çift; `{:.1}` biçimine güvenilmedi). Parite: üretici elle kenarları (boş girdi, kip kapısı,
  bozuk/eksik alanlar, 52/58 dk ve 10 dk/300 sn eşikleri, zincir kapanışı dry/act/observe, muaf liste, dünya sınıfları),
  `test_steward_keepwarm` sahnelerini, 2.500 tohumlu rastgele sahneyi ve state'i taşıyan 72 zinciri (24 tick) kaydeder;
  dal kapsamı eksikse üretici kırmızı çıkar.
  Python hatası bulunmadı. Davranışı etkilemeyen fazlalıklar aynen taşındı: kapanış koşulundaki `v.tmux`, `proj is not
  None` ve döngü öncesi `ho_pending` denetimi o noktada hep doğrudur. Bilinen (aynen) yan etki: önceki state'te
  `ho_pause` doluysa sıradan bir keepwarm eylemi de `ho_pending`/`ho_close`/`ho_pause`u (gerekirse boş `{}` ile) yeniden
  yazar.
  Açık: `map.py` `UNPORTED` listesinde `steward_keepwarm` duruyor (test satırlarında `AÇIK (Rust'ta yok)` notu); listeden
  çıkarmak eşleme bloğunu yeniden üretmeyi ister (`python3 parity/map.py`), bu turda komut koşulamadığı için yapılmadı.
- nowork (`steward_nowork.py`, 199 satır) -> `src/nowork.rs`: `check_session`, `plan_no_work_close`, `plan_no_work_reopen`,
  `verified_is_stale`, `verified_stuck_reason` ve modül sabitleri. Hepsi taşındı. Sözleşme: `ctx` sözlüğü tipli
  `NoWorkCtx` (`open_q`, `open_q_since`, `answer_pending`, `review`, `jobs`, `review_stuck`; eksik alan ve Python'daki
  `ctx=None` = boş; `errors` okunmaz, çağıran hata varsa planlayıcıyı çağırmaz). `check_session` -> `SessionCheck`
  (`to_doc` Python sözlüğünü verir); `plan_no_work_close(IdleInput, open_work, ctx)` -> `(eylemler, yeni state)`;
  `plan_no_work_reopen(projects, state, ctx, todo_sha)` -> eylemler (Python'daki kullanılmayan `now` parametresi yok).
  `open_work`/`todo_sha`in `None` dönüşü (bilinmiyor, Python istisnası dahil) 0 / "" sayılır. Bozuk tipli
  `no_work_close`/`ho_pending`/`ho_close`/`ho_pause`/`no_work_paused` ya da okunduğu dalda bozuk `owner_claim_nudge`,
  karar kaydı (`at`) ve sha okunurken sözlük olmayan `no_work_paused` kaydı `BadValue`; Python'daki gibi karar kaydı yalnız
  kapanacak oturumda ve aynı kipteyse, dürtme kaydı yalnız "sahipte" metninde ve aynı oturumdaysa okunur. `idle_min` =
  `pyc::round_to(x, 1)`; `idle_secs` = `int(round(x, 1) * 60)` (aynı sıra). Parite (`parity/c8a_nowork.py`): elle kenarlar
  (boş girdi, kip kapısı, bozuk/eksik alanlar, 30 dk boşta, 2 sa yaşlı soru ve 2 sa bayat bulgu eşikleri, `owner_claim_nudge`
  susturması, muaf adlar, dünya sınıfları, yeniden açma sırası Unicode adlarla), `test_steward_nowork` sahneleri, 2.500 +
  1.500 tohumlu rastgele sahne ve state'i taşıyan 24 zincir (9 tick); dal kapsamı eksikse üretici kırmızı çıkar.
  Python hatası bulunmadı. Notlar (aynen taşındı): modül belgesindeki "cadence + `periodic` projede faz DEĞİŞMEZ" kuralı
  planlayıcıda değil uygulamada (`web_steward._apply`); planlayıcı her etkin projede `ho_pause` yazar. Kapanış
  koşulundaki `v.tmux` o noktada hep doğrudur. `verified_stuck_reason` negatif düzeyde de `review_auto_approve=0` yazar.
  `map.py` `UNPORTED` listesinde `steward_nowork` de duruyor (keepwarm ile aynı açık).
- lessons (`steward_lessons.py`, 254 satır) -> `src/lessons.rs`: saf kısmın tümü: `plan_lesson_deliveries`, `pending`,
  `lesson_rows`, `read_lessons`, `prune_lessons`, `signature`, `duplicate_ids`, `line_hash`, `target_project`,
  `build_lesson_message`, `parse_ack` ve modül sabitleri (`_SIG_TS_RE`/`_SIG_PROJECT_RE` desenleri dahil). Taşınmayan:
  `mark_sent`/`mark_failed`/`mark_done`/`resend` (kilit altında `load_state`/`save_state`: G/Ç, motorun uygulama adımı;
  zincir vektörlerinde GERÇEK hâlleri state üretir). Sözleşme: ders = `(özet, satır)`; `read_lessons(texts)` dosyayı
  okumaz, kök başına içerik alır (`String::from_utf8_lossy` = Python `errors="replace"`; okunamayan = `None`; metin
  kipinin `\r\n`/`\r` çevirisi `splitlines` sonucunu değiştirmez). `plan_lesson_deliveries` -> `(eylemler, yeni state)`,
  yalnız `last_directive_at` yazılır, girdi state değişmez. Bozuk tipli `lessons_sent` (yinelenemeyen ya da hashlenemez
  öğeli), `lessons_fail`/`lessons_sent_at`/`lessons_done`/`last_directive_at`, sayıya çevrilemeyen sayaç/zaman ya da dolu
  ama sözlük olmayan onay kaydı `BadValue`; Python'daki gibi `pending`de `lessons_fail` yalnız sayacı okunan ders için,
  `lesson_rows`ta gönderim zamanı yalnız gönderilmiş ders için okunur. `dict()`/`update()`in ikili listesini kabul etmesi
  taklit edilmez (öteki dilimlerle aynı); i64'e sığmayan sayaç (`int(1e20)`) Rust'ta `BadValue`. Yeni `pyc` yardımcıları:
  `split_ws_max` (`str.split(None, n)`), `splitlines_keepends`. Parite (`parity/c8a_lessons.py`; test dosyası
  `tests/parity/c8a_lessons.rs`, çünkü `lessons.rs` adı ders güvence testlerinin): elle kenarlar (boş girdi, bozuk/eksik
  alanlar, `STALE_HOURS` ve `FAIL_MAX` eşikleri, Unicode boşluk/rakamlı imza ve onay satırları, geçersiz UTF-8 baytlı ders
  dosyası, en kısa adlı teslim oturumu, dünya sınıfları), `test_steward_lessons` sahneleri, 2.500 tohumlu rastgele sahne +
  500 rastgele onay satırı ve GERÇEK `mark_*` ile state'i taşıyan 40 zincir (8 tick, saat sabitlenmiş); dal kapsamı
  eksikse üretici kırmızı çıkar. Python hatası bulunmadı. `map.py` `UNPORTED` açığı keepwarm/nowork ile aynı.
- advance (`steward_advance.py`, 193 satır) -> `src/advance.rs`: `plan_advance_deliveries`, `candidates`,
  `build_advance_message` (+ `_build_remote_message`), `is_sensitive`, `body_sensitive`, `todo_status_text` ve modül
  sabitleri (`_SEV`, `_SENSITIVE_RE` deseni; Python'daki `re.IGNORECASE` Rust'ta `(?i)` + `pyc::ci_input`). Taşınmayan:
  `todo_status` (gerçek yol + proje klasörü altı denetimi, boyut, dosya okuma: G/Ç; saf çekirdeği `todo_status_text`) ve
  `mark_sent` (kilit altında state yazımı; zincir vektörlerinde GERÇEK hâli state üretir). Sözleşme: `candidates`
  geri çağrıları Python'daki koşullarla çağırır (`remote_of` proje doluysa, yerelde `cwd_of` proje doluysa +
  `todo_of(dosya, klasör, kimlik)` = `todo_status`, uzakta `remote_todo_of`); `None` dönen Python geri çağrısı "".
  Adaylar ve eylem `rows` yükü sözlük (`Doc`) kalır (Python'da elle kurulan aday da geçer, fazladan anahtarlar yükte
  taşınır). `plan_advance_deliveries` -> `(eylemler, yeni state)`, yalnız `last_directive_at`; satır sıralaması
  Python'daki gibi teslim döngüsünün çektiği üreteçte (tembel): `limit`e ulaşınca sonraki projeler sıralanmaz, sıralama
  hataları da çıkmaz. Hatalar Python'un istisna attığı noktada: eksik `project`/`todo`/`id`/`severity`, hashlenemez
  proje/kimlik/önem, dolu ama sözlük olmayan `advance_sent` ya da kayıt (yalnız süzgeçten geçen satırda; `tracked` satırda
  kayıt okunmaz ama `advance_sent.get` çağrılır), sayıya çevrilemeyen `n`/`at` (`n` sınırdaysa `at` okunmaz),
  `last_directive_at`. Taklit edilmeyen: aynı önemdeki iki satırdan birinin kimliği dizge değilse Rust `BadValue`
  (Python'da sonuç timsort'un o çifti karşılaştırmasına bağlı; sayı-sayı çifti Python'da geçer); `candidates` kimlikleri
  hep dizgedir. Parite (`parity/c8a_advance.py`): gizli desen kenarları (Türkçe I/ı/İ, Kelvin K, uzun s, `\b` ile alt
  çizgi/birleşen işaret/Unicode harf, başlık+yer birleşimi), onay kutusu biçimleri (Unicode boşluk, `[xx]`, tam genişlik
  X, satır sonu türleri), geçici köklere yazılmış GERÇEK TODO dosyalarıyla `candidates` (dış klasör, symlink kaçışı,
  `TODO_MAX_BYTES` üstü dosya, dizin, yok, geçersiz UTF-8, `cli`/`cli2` önek tuzağı; yol vektörde `/c8a-advance`),
  `test_steward_advance` sahneleri, eksik/bozuk anahtar ve `advance_sent` kenarları, 12 saat ve `SEND_MAX`/
  `SEND_MAX_REMOTE` eşikleri, çok projede `limit` ve tembel sıralama hatası, dünya sınıfları, 2.500 tohumlu rastgele
  sahne (aday -> plan -> mesaj) ve GERÇEK `mark_sent` ile state'i taşıyan 30 zincir (9 tick); dal kapsamı eksikse
  üretici kırmızı çıkar. Python hatası bulunmadı. Not (aynen taşındı): `is_sensitive`in `body=True` dalı bu modülde
  çağrılmıyor; uzak adayda gövde taranmaz, desenliyse çıkarılır (`body_sensitive`, TBD#268 c). `map.py` `UNPORTED`
  açığı öteki dilimlerle aynı.
- quota (`steward_quota.py`, 203 satır) -> `src/quota.rs`: `decide`, `reopen_ready`, `parse_usage`,
  `usage_from_entries` ve saf yardımcılar `_parse_reset` (`parse_reset`), `_num` (`num`), `limits`,
  `enable_needs_confirm`, `_week_day_index` (`week_day_index`), `day_label`, `day_cap`, `idle_capacity_alarm`, `Usage`,
  `Decision`, modül sabitleri ve desenleri (satır içi `_parse_reset`/`usage_from_entries` desenleri ve ay listesi
  `consts` vektöründe kaynak koddan denetlenir). Hepsi taşındı; modülde G/Ç yok. Sözleşme: saat dilimi verisi (tzdata)
  okumak G/Ç olduğundan dilim çağırandan gelir: `Zone::utcoffset(UTC anı)`; `Tz { zone, naive }` Python'daki `tz`
  (`Tz::local()` = `tz=None`, chrono `Local`); `ZoneOf` = `ZoneInfo(ad)` (yüklenemezse `None`, dilimi çağıran tzdata'dan
  kurar). Python `datetime` davranışı izlenir: `fromtimestamp` mikro saniyeye yarımda çift yuvarlar (`split_ts`), duvar
  saati `+timedelta(days)` aritmetiği, `timestamp()` `fold=0` (CPython `local_to_seconds`: tekrar eden saatte ilk an,
  atlanan saatte geçişten önceki ofset; `ZoneInfo` aynı sonucu verir), aware sonuç `toplam_µs / 10**6` tam
  yuvarlanır, naif sonuç `saniye + µs/1e6`; yıl 1..=9999 dışı ve time_t taşması `BadValue`; naif kipte CPython'un
  katlanma yoklaması (bir gün önceki an) ve `local()` yıl denetimi de taşındı (yıl 1'in ilk günü naif kipte Python'da da
  hata). `re.I` desenlerinde Python `[a-z]` `İ`/`ı`yi de kabul eder: girdi `pyc::ci_input`tan geçer (Kelvin K ve uzun s
  Rust `(?i)`de de denk); `ZoneInfo(ad)` desenden ÖNCE çağrılır (geri çağrı sırası da parite). Parite
  (`parity/c8a_quota.py`): dilimler üreticinin yazdığı geçiş tablosundan (`fixtures/c8a/steward_quota.zones.json.gz`:
  `zi:<ad>` ZoneInfo, `tz:<ad>` `TZ=<ad>` + glibc; 1960-2110, sabit olmayan dilimde zamanlar bu pencerede tutulur ve
  üretici bunu denetler). Elle kenarlar: kademe sınırları, `budget_pct`/`final_limit` 0, `nan`/`inf`/Unicode rakamlı/alt
  çizgili/yanlış tipli ayar, eksik ve bozuk girdi alanları, `now - 86400` yıl devri, 29 Şubat, geçersiz gün/dakika,
  Unicode boşluk ve rakamlar, Türkçe I/Kelvin K/uzun s ay adları, geçersiz/yol kaçışlı/NUL'lu dilim adları,
  `REOPEN_MIN_*` ve alarm eşikleri. Ayrıca `test_steward_quota*`/`test_quota_*` sahneleri, yaz saatli haftalar (Berlin,
  New York, Lord Howe, Havana, Dublin, Kathmandu; gün sınırının tam anı ve ±1 µs; sıfırlanma duvar saati atlanan/tekrar
  eden aralıkta; aware ve `tz=None`), yerel gece yarısı çevresinde takvim günü, uç zamanlar (yıl 1/9999, 1e18/1e20,
  mikro saniye taşması) ve 2.500 tohumlu rastgele sahne; dal kapsamı eksikse üretici kırmızı çıkar (LIMIT'e takılan
  vektör dal sayılmaz). Python hatası bulunmadı. Taşınmayan: `float()`ın i64 dışı tam sayı yazımı (JSON'dan gelen 2**64
  üstü tam sayı `str()` ile farklı yazılır; üretici kullanmaz). `map.py` `UNPORTED` açığı öteki dilimlerle aynı.
- C8a vektörlerinde ondalıklar TAM okunur (`harness::exact_floats`): serde_json `float_roundtrip` kapalıyken 17 haneli
  yazımı 1 ulp saptırabiliyor, `_week_day_index` mikro saniyesi Python'dan ayrışıyordu (18/3834). Eski `run`
  (`fixtures/vectors`, `fixtures/hand`) aynı gizli açığı taşır, `same`in 1e-6 payı ondalık dönüşleri örter; açık.
- jobs1 (`steward_jobs.py` saf kısmının ilk yarısı) -> `src/jobs.rs`: `find_job`, `is_open`, `is_known_state`,
  `new_record` (`now` parametre), `job_view`, `_approval_state` (`approval_state`), `apply_remote`,
  `requester_mismatch`, `pending_stage`, `plan_job_deliveries`, `build_job_message`, `job_interval`, `due_jobs` ve
  modül sabitleri; `pyc::json_dumps` (`json.dumps(ensure_ascii=False)`, `apply_remote` özet yedeği) eklendi. Üretici
  `parity/c8a_jobs1.py`: elle kenarlar (`str()` kimlik eşleşmesi, `notified` üyeliği: liste/alt dize/anahtar/`TypeError`,
  `DELIVER_MAX_ATTEMPTS`, yoklama aralığı sınırları, 48/80/400/500/2000 kırpmaları, 10 çıktı, `created_at` sırası:
  eşit anahtar, -0.0, sonsuz, Unicode rakam), tembel sıralama/`pending_stage` (`limit <= 0`da hiç, `limit`e ulaşınca
  sonraki bozuk kayıt okunmaz), test sahneleri, 2.500 tohumlu sahne ve GERÇEK `save_record`/`update_records`/
  `mark_delivered`/`mark_attempt` ile 40 zincir. Testler `tests/parity/jobs1.rs`. Önek `steward_jobs.` iki dilimde ortak:
  üretici yalnız KENDİ işlevlerinin dosyalarını (`OWN`) silip yazar, jobs2 de öyle yapmalı. Python hatası bulunmadı.
  Taşınmayan: `created_at` anahtarı NaN olan 2+ işin sıralaması (sonuç timsort karşılaştırma sırasına bağlı; Rust
  `BadValue`, üretici kullanmaz); G/Ç (`load_jobs`, `save_record`, `update_records`, `mark_*`, HTTP, `poll_jobs`,
  `submit_job`). İkinci yarı (`parse_auto_request`, `sql_from_file_text`, `parse_kinds`/`closest_kinds`/`format_kinds`,
  `validate_url`, `_safe_filename`, `_parse_json`, `make_idempotency_key`) jobs2. `map.py` `UNPORTED` açığı aynı.
- jobs2 (`steward_jobs.py` saf kısmının kalanı) -> `src/jobs2.rs`: `parse_auto_request`, `sql_from_file_text`,
  `parse_kinds`, `closest_kinds`, `file_rule_text`, `format_kinds`, `validate_url`, `_safe_filename`
  (`safe_filename`), `_parse_json` (`parse_json`, bayt girdi), `make_idempotency_key`, sabitler (`JOB_AUTO_KINDS`,
  `KINDS_HINT`, `_SQL_FENCE_RE`, `_SQL_START_RE`, satır içi üç desen). Standart kütüphane karşılıkları yeni
  `src/pylib.rs`te: `json` C tarayıcısı (`raw_decode`/`loads`: katı denetim karakteri, vekil çiftleri, sayı geri
  izlemesi, 4300 basamak sınırı, yinelenen anahtarda ilk konum + son değer), `urllib.parse.urlsplit` + `hostname`/
  kullanıcı bilgisi (C0 kırpma, `\t\r\n` silme, `_check_bracketed_netloc`, NFKC netloc tablosu), `ipaddress` IPv4/IPv6
  doğrulaması, `difflib.SequenceMatcher.ratio` (autojunk dahil), `sha256` (bağımlılıksız); `pyc::json_dumps_canonical`
  (`sort_keys`, sıkı ayırıcılar). Üretici `parity/c8a_jobs2.py`: elle kenarlar (`.sql` 65536 bayt sınırı ve çok baytlı
  sınır, 2000/255/22/6 karakter sınırları, autojunk 199/200/201, JSON tarayıcı kenarları, `urlsplit` güvenlik
  denetimleri, IPv6/IPvFuture biçimleri, NFKC karakterleri), test sahneleri ve tohumlu rastgele sahneler; `consts2`
  satır içi desenleri kaynaktan, NFKC tablosunu tüm kod noktalarını tarayarak, `urlsplit` biçimini
  (`URLSPLIT_VARIANT`) ve basamak sınırını yüklü Python'dan alır. `_seq_ratio` vektörü `difflib` yardımcı paritesi.
  Testler `tests/parity/jobs2.rs`. Python hatası bulunmadı. Taşınmayan: Python'da geçerli ama `serde_json::Value`nun
  tutamadığı JSON değeri SONUÇTA kalırsa (NaN/sonsuz, i64/u64 dışı tam sayı, eşi olmayan vekil) `BadValue` (sonuca
  girmeyen değer, ör. `sql` anahtarsız `sql_readonly` parametresi ya da yinelenen anahtarla ezilen değer, Python gibi
  sonucu etkilemez); Python `RecursionError` sınırı (~1000, çağrı derinliğine bağlı) yerine `JSON_MAX_DEPTH` 512, arası
  kullanılmaz; `format_kinds`te ikili listeyi sözlük sayan `dict()`; `str.lower` Python'un Unicode 13 tablosu yerine
  Rust'ınki (yeni eklenen karakterlerde ayrışabilir); G/Ç (`token_file_warning`, `resolve_local_files`,
  `default_service`, `load_services`, `file_sha256`, `MultipartBody`, HTTP, `submit_job` tekilleştirme döngüsü).
  Kapı düzeltmesi (jobs2): üreticinin kendi özyinelemeli yardımcıları (`enc`, `representable`) 500 kat iç içe
  sonuçta `RecursionError` veriyordu; sınır yalnız bu yardımcılar için yükseltilir (`deep_ok`), sınanan işlev
  varsayılan sınırla koşar. 64 kattan derin sonuç `{"__deep__": json.dumps(ret, ensure_ascii=False)}` yazılır
  (harness satırı `serde_json::from_str` ile okur, 128 kat sınırı; `unbounded_depth` özelliği yok); test Rust
  sonucunu `pyc::json_dumps` ile metne çevirip karşılaştırır (sıra dahil). `deep:` dalları zorunlu.
  Kapı düzeltmesi 2 (jobs2): `pylib::urlsplit` şemanın ilk karakterini ASCII harf sanıyordu; Python 3.10.12'de
  `i > 0` ve tüm karakterlerin `scheme_chars`ta olması yeter (`1a://h` şeması `1a`; ilk-harf denetimi daha yeni
  sürümlerde). `consts2` bunu yakaladı (`URLSPLIT_SCHEME_FIRST_ALPHA` = false). `validate_url` yalnız http/https
  kabul ettiğinden fark vektörlerde görünmüyordu: üretici artık ayrıştırıcıyı da doğrudan kaydeder
  (`steward_jobs._urlsplit`, modül işlevi değil; `split:alpha|nonalpha|no_scheme|error` dalları zorunlu).
- tbd (`tbd_questions.py`, tamamı) -> `src/tbd.rs`: `open_items`, `Item` (`number` = Python `int`in ASCII onluk
  yazımı, sınırsız; karşılaştırma uzunluk + metin), `_blocks` (`blocks`), `_mentions` (`mentions`: desen + `re.I`),
  `is_tbd_file`, `engine_view`, sabitler (`SOURCE_PREFIX`, `PER_PROJECT_OPEN`, `CLOSED_ANSWER`, `_STARTS`,
  `_CLOSED_RE`, `_ASKS_RE`). Üç başlangıç deseni ve `_ASKS_RE` elle eşlenir (`\d` = `pyc::is_decimal`; `(?=.*\*\*)`
  satırın kalanında `**`); `_CLOSED_RE` ve anılış desenleri `pyc::py_regex` (madde deseni `re.I`: girdi
  `pyc::ci_input`tan). `sync` iki saf adıma bölündü (G/Ç sınırında): `sync_docs` (kilitten önce, ilk okuma: dosya
  sorusu olan projeler önce, boş metin ve paylaşılan dosyanın ikincisi alınmaz; boşsa kilit yok) ve `sync_apply`
  (kilit altında, ikinci okuma: kapanan maddenin açık sorusu `motor` cevabıyla kapanır, yeni maddeler en büyük
  numara önce `PER_PROJECT_OPEN`e dek açılır; kimlik/anahtar `mint`, `Synced::changed` = kaydet). Madde numarası
  4300 basamağı aşarsa Python `ValueError` -> `BadValue`; `sync_apply`de o zaman depo KAYDEDİLMEZ (önceki projelerin
  bellekteki değişikliği de atılır, Python gibi). Üretici `parity/c8a_tbd.py`: elle kenarlar (kalıp sınırları, CRLF,
  Unicode rakam/boşluk, baştaki sıfır, 4300/4301 basamak, her kapanış sözcüğü ve `\b` sınırları, `Q`/`#N`/`TBD #N`/
  `madde`/`İtem`/`ıtem` anılışları, 4/5/6 açık soru sınırı, eşit numarada dosya sırası, parola maskeleme, 2000/6000
  kırpma), `test_steward_tbd_file_questions` sahneleri, 4000 tohumlu rastgele belge ve GERÇEK depoyla 400 `sync`
  zinciri (`_now`/`_new_id`/`_unique_question_key` sayaçla değiştirilir, `save_questions`a verilen liste kaydedilir).
  Testler `tests/parity/tbd.rs`. Python hatası bulunmadı. Taşınmayan: `sync`in kilit/okuma/yazma G/Ç'si (çağıranda);
  Python'da `q.source` dizge olmayabilir (`str(... or "")`), Rust `Question.source` dizge; Unicode 13 sonrası
  rakam/harf (Rust tabloları daha yeni; üretici kullanmaz). `parity/test_reasons.json`deki
  `test_steward_tbd_file_questions` satırları ve `map.py` `UNPORTED` açığı yeniden üretilmedi (öteki dilimlerle aynı).
- compose (`web_steward._tick_once_inner`in `steward_lock` altındaki planlama zinciri) -> `src/compose.rs`:
  `compose_tick(ComposeInput) -> ComposeOut` Python'la AYNI sırada `plan_tick` -> `start_decision_event` ->
  `plan_job_deliveries` (limit 3) -> `plan_lesson_deliveries` (hedef `target_project(cfg.lessons_project)`; observe'da
  state alınmaz) -> `plan_keepwarm` (`idle_close` zinciri `keepwarm_chain_close`, kalan dürtmeler `keepwarm` dry ise
  yalnız `would:` olayı) -> `no_work_close` dry/act iken `_close_ctx` (geri çağrı; `errors` doluysa yalnız
  `no_work_ctx_error` olayı) + `plan_no_work_close` + `plan_no_work_reopen` -> `plan_advance_deliveries` (limit 1;
  observe'da state alınmaz) -> `plan_ucli_idle` -> `plan_claude_idle` (dry'da `would:<tür>`) -> `observe_filter` ->
  `loop_guard` -> `explain_idle_all` (state'e `dialog_stuck`/`send_fail` eklenir; hata = `idle_why` `None`) ->
  `_journal_entries` (`act_journal`e eklenir; `list(x or [])` taklidi). Girdiler: görünümler, kayıt (`projects`: iş/
  ders/ilerletme iletimi, yeniden açma) ve planlama kopyası (`planning`: öteki planlayıcılar), önceki state, ETKİN ayar,
  diskteki TÜM sorular (motor görünümü, keepwarm'ın `owner_projects`/`answer_pending`i ve `_has_question_of` burada
  türetilir), fikirler, dünya, işler, dersler, ilerletme adayları, `_DIALOG_STUCK`/`_SEND_FAILS`; TODO/TBD sayaçları
  `ComposeCallbacks`. Çıktı: uygulanacak ve kuru eylemler, kaydedilecek state, `idle_why`, günlük olayları
  (`start_blocked` yalnız değişince, `start_decision`, `would:*`, `no_work_ctx_error`; alanlar `log_event`e giden
  sırayla, tekilleştirme çağıranda); zincir hata verirse `result` `Err`, o ana dek yazılan olaylar yine döner. Ayrıca
  `JOURNAL_KINDS`, `journal_id`, `journal_entries`; `pyc::json_dumps_sorted` (`sort_keys=True`, varsayılan ayırıcılar).
  Üretici `parity/c8a_compose.py`: GERÇEK `tick_once` (`TestEngineGolden` düzeni) sarmalarla yakalanır (zincir
  penceresi = `plan_tick` çağrısı -> ilk `save_state`; `steward_tick_crashed` pencereyi kapatır); altın tick 9 vektör
  (Python çıktısının `_golden_world()`e eşitliği üreticide de denetlenir; Rust testi çıktıyı `steward_golden_tick.json`
  ile DOĞRUDAN da karşılaştırır, uygulama sonrası değişen `act_journal`/`outcome_pending` ve `TestEngineGolden`ın
  attığı anahtarlar hariç), 150 tohumlu 3 tick'lik rastgele zincir (kipler, iş/ders/ilerletme, `_close_ctx` hatası,
  soru türleri, diyalogda takılı oturum, bozuk tipli state), `_journal_entries` (kaydedilen eylemler + Unicode/ondalık
  yüklü elle eylemler), sabitler. Testler `tests/parity/compose.rs`. Python hatası bulunmadı. Taşınmayan (G/Ç, C8b'nin
  işi): kota/ACİL DURDURMA ayar değişimi (etkin ayar girdi), görünüm toplama ve 3. adım (`_maintain_*`,
  `_sync_tbd_questions`, `_check_outcomes`, `_replay_journal`), `_fresh_note_project`, kilit ve kayıt, 5.-6. adım
  (uygulama, `_remember`, `_journal_done`, sonuç doğrulama, denetimler, özetler); `_has_question_of`in okuma hatası
  dalı (`True`: sorular girdi olarak gelir).

- todoscan (`web_steward.py` ~4397-4860: `_TODO_DONE_RE`, `_TODO_OPEN_TAG_RE`, `_todo_line_tagged`, `_scan_todo`,
  `_todo_owned_by_other`, `_oldest_open_of`, `_open_work_gated_of`, `_claim_check_of`) -> `src/todoscan.rs`: SAF çekirdek
  `todo_line_tagged(ln, proj)`, `scan_todo_text(text, proj, shared, skip_cila) -> Option<(i64, i64)>`,
  `oldest_open_text(text)`, `owned_by_other(proj, own_real, home, others)`, `gated_open_work(real, all, tbd)`,
  `claim_check(notes, todo_text, done_text, pid_alive, gate_ahead)`. Yeni yardımcılar: `pyc::universal_newlines` (metin
  kipi `\r\n`/`\r` -> `\n`; `pyc::readlines` bunu kullanır), `pyc::lower` (`str.lower`), `idletext::has_next_note`
  (`_NEXT_NOTE_RE.search(notes)`, tüm notta). Sözleşme: `text` dosyanın `errors="replace"` ile çözülmüş HAM içeriğidir;
  satırlar Python'un `for ln in f` okuması gibi yalnız `\n`de bölünür (`\r\n` ve tek `\r` önce `\n` olur; `\x0b \x0c
  \x1c-\x1e \x85 U+2028 U+2029` BÖLMEZ, `pyc::splitlines` KULLANILMAZ), satır sonu satırda kalır. `shared` =
  `owned_by_other` sonucu: paylaşılan dosyada yalnız bu projeye etiketli satırlar sayılır ve iki sayı da 0 ise `None`;
  paylaşılmayanda kutulu satır (`[ ]/[~]/[x]`) ve açık sayı hiç yoksa kutusuz maddeler sayılır (isparta biçimi).
  `owned_by_other`: `others` kayıt sırasıyla `(ad, çözülmüş realpath ya da "")`, `proj` kendisi atlanır, klasörü boş olan
  atlanır; `home != own_real` ya da (`proj` adı diğerinden uzun ve onunla başlıyorsa) true. `gated_open_work`: `real` `None`
  ya da > 0 ise aynen; aksi hâlde `cila = max(0, all - real)`, `cila` doluyken `tbd > 0` ise 0, değilse `cila` (`None` =
  0). `claim_check`: notu boş/boşluk ise `[]`; `sıradaki:` kalıbı varsa bayat not uyarısı, PID/kapı iddiası varsa
  `check_note_claims(.., tr=true)`; `pid_alive`/`gate_ahead` yalnız ilgili iddia varken çağrılır (vektör çağrı kaydını
  da karşılaştırır). Desenler `OWNER_*_LINE_RE`nin Python metninden `pyc::py_regex` ile kurulur (`consts_gen`in `regex`
  sürümü Python `\w`/`\s` ile ayrışır, KULLANILMADI). Taşınmayan (çağıranın işi): `_doc_path` (git ortak kökü, realpath,
  kök içinde kalma), 2 MB (`TODO_MAX_BYTES`) sınırı, dosyayı açma ve bayt -> `str` çözme (`errors="replace"`;
  `String::from_utf8_lossy` ile aynı kabul edilir, bozuk UTF-8 vektörü YOK), uzak/kayıtsız/klasörsüz proje = `None`/`""`/`[]`
  (`p.host`, `projects.get`), `_cwd_resolver`, `_pid_alive`, `_gate_ahead` ve Python'daki `except Exception: -> []`
  (`claim_check` saftır, hata vermez; G/Ç hatası çağıranda `[]`dır; `OSError` -> `None`/`""` aynı yerde). `gated_open_work`
  Python'da `all`/`tbd`yi yalnız gerektiğinde okur; saf çekirdek üçünü de değer olarak alır (G/Ç yan etkisiz, çağıran
  tembel de okuyabilir). Parite (`parity/c8a_todoscan.py`, `python3` ile; `-I` değil: `web_steward` içe aktarımı
  kullanıcı site-paketindeki `websockets`i ister): GERÇEK işlevler, `_scan_todo`/`_oldest_open_of`/`_claim_check_of` için
  yalıtılmış dizinde gerçek dosyalar (CRLF, tek CR, satır bölmeyen özel karakterler dahil), `_cwd_resolver` ve `_doc_path`ın
  git çağrısı taklit edilir, üç yerleşim (`plain`, symlink'li `link`, aynı klasörlü `samecwd`/`samecwd_unrelated`);
  elle kenarlar (`- [ ]`, `* [~]`, `4. [ ]`, `3) [x]`, `[X]`, kutusuz madde, `YAPILDI`/`✅`/`DONE` `\b` sınırları,
  `OWNER_WAIT/OWNER_TODO` desenleri, `Fable cila`, `(rs-prov, ...)`, `(26 Kas, copsdev; kapı: cops)`, `İ`/`ı`/`Σ`/`ß`/
  Unicode rakamlı proje adları, `٣.`), `test_steward_owner_todo`, `test_steward_symlinked_todo`, `test_cila_gate_nudge` ve
  `test_steward_stale_note` sahneleri, tohumlu rastgele belgeler (3.000 + 2.000 etiket satırı + 1.500 not), 11.9 bin
  vektör; dal kapsamı eksikse üretici kırmızı çıkar. Python hatası bulunmadı. Bilinen fark: `str.lower`, `\d` ve `isalnum`
  Python 3.10 (Unicode 13) tablolarıyla, Rust tabloları daha yenidir (yalnız sonradan eklenen harf/rakamlarda ayrışır;
  vektörde YOK). `map.py` eşleme bloğu bu turda yeniden üretilmedi.

- launch (`web_steward.py` ~2310-2397: `_launch_kwargs`, `_model_endpoint_mismatch`, `_api_blocked`, `_START_FAILS`,
  `_START_BACKOFF_STEPS`, `_start_backoff_remaining`, `_start_backoff_note`) -> `src/launch.rs`: SAF çekirdek
  `launch_kwargs(rec: Option<&Doc>, project_cli: &str) -> Doc`, `launch_needs_project_cli(rec) -> bool`,
  `model_endpoint_mismatch(name, rec) -> Option<Doc>`, `api_blocked(name, until_raw: &Value, today, rec) -> Option<Doc>`,
  `StartFails` (`remaining(name, now) -> f64`, `note(name, ok, now)`, `seed(name, n, at)`), sabitler `DEFAULT_CLI` ("claude",
  `providers/__init__.py`ten doğrulandı) ve `START_BACKOFF_STEPS` (600/3600/21600). Sözleşme: `rec` = `_last_launch(name)`
  (`None` ya da dict; `Fırlatmaz`), hata metinleri ve `code` değerleri (`model_endpoint_mismatch`, `anthropic_api_blocked`)
  Python'dan birebir. `_launch_kwargs`ın `model`/`effort` parametreleri gövdede KULLANILMAZ (yalnız imza; üretici her vektörde
  iki farklı değerle çağırıp sonucun aynı olduğunu doğrular), Rust imzasında yoktur. `_project_cli` yalnız gerekince çağrılır
  (kayıt `claude` + boş/dict olmayan `cli_opts` iken kısa devre): `_project_cli` yan etkisiz bir okumadır, bu yüzden değeri
  HAZIR almak sonucu değiştirmez; gereksiz okumayı önlemek isteyen çağıran `launch_needs_project_cli(rec)` ile kısa devre
  yapar (vektör Python'un gerçek çağrı kaydıyla `pcli_called` karşılaştırır). `str(rec[..])` (`permission_mode`/`model`/
  `effort`, kayıttaki str dışı truthy değerler) `pyc::str_of` ile: int, float (`str(1.0)`, `1e+16`), `True`, liste, dict,
  tırnaklı dizge `repr`leri vektörde. `api_blocked`: `str(x or "").strip()` taklidi (`pyc::strip` Python boşlukları), tarih
  karşılaştırması `today >= until` dizge karşılaştırması (Rust `&str` bayt sırası = kod noktası sırası); `until_raw` str dışı
  (5, liste, float) `str()` ile karşılaştırılır. `StartFails`: `now` açık parametre; `max(0.0, ..)` = sonuç `> 0.0` değilse
  `0.0` (-0.0/NaN dahil), `n <= 0` kayıtlı durumda 0.0 (yalnız `seed` ile oluşur), `n > 3` 6 saatte kalır. `time.time()`
  (`now=None`) ve `time.strftime` (`today=None`) çağıranda. Çağıranda kalan G/Ç: `_last_launch` (instances.json),
  `_project_cli` (fleet/roster), `settings_mod.load_settings()`, saat; Python'daki `except Exception: return None`
  dalı yalnız dict olmayan `rec`te (ya da `_last_launch`/`load_settings` istisnasında) tetiklenir: Rust `rec` zaten `Doc`
  tipidir (`_last_launch` dict garantiler); vektör dict olmayan `rec`i (`[1]`, `"x"`, `5`, `True`) `None` döner diye kaydeder
  ve test onu `None` kayıt sayar. `_api_blocked(today="")` Python'da saate düşer; çağıran çözümlenmiş `today` verir (vektörde
  `today` hep dolu). Taşınmayan: `_launch_kwargs`ın dict olmayan `rec`i (Python AttributeError, ulaşılamaz).
  Parite (`parity/c8a_launch.py`, `python3` ile; `-I` değil): GERÇEK işlevler; `_last_launch`/`_project_cli`/`load_settings`
  sahte; `py/tests` sahneleri (`test_steward_launch_cli`, `test_api_block_gate`, `test_steward_start_backoff`) `inst._shared`
  sahtesiyle GERÇEK `_last_launch` zincirinden geçer ve sabit-kayıt yoluyla eşit olduğu doğrulanır; elle kenarlar (cli str
  dışı, `cli_opts` dict olmayan/boş, str dışı truthy `model`/`permission_mode`/`effort`, Unicode ve tırnaklı değerler,
  `İ`/`ＣＬＡＵＤＥ`/`İANTHROPİC` büyük-küçük harf kenarları, `until` boşluklu/str dışı/eşit tarih); geri çekilme için not/sorgu
  zincirleri (n=1..6, adım sınırları 599/600/601, 3599/3600/3601, 21599/21600/21601, başarı sıfırlaması, ad ayrımı) ve
  tohumlu rastgele kayıt/zincirler. 8.004 vektör (`_launch_kwargs` 2.163, `_model_endpoint_mismatch` 1.554, `_api_blocked` 3.000,
  `_start_backoff` 1.286); dal kapsamı eksikse üretici kırmızı çıkar. Python hatası bulunmadı. Bilinen fark: `str.lower`
  Python 3.10 tablolarıyla (todoscan notuna bak; vektörde ayrışan YOK). `map.py` eşleme bloğu yeniden üretilmedi.
- sendflow (`web_steward.py` ~554 `_box_has_typed_input`, ~1677-1890 `_send` ucli yolu/`_note_send_result`/`_send_fail_result`/
  `_recover_dialog`/`ucli_*`, ~7734-7842 `DELIVERY_*`/`_pane_norm`/`_send_verified`) -> `src/sendflow.rs`: oturuma gönderim ve teslim
  doğrulamasının KARAR kısmı. TASARIM: çekirdek pane'i AYRIŞTIRMAZ; `tmux_capture`, `strip_ansi`, `input_box` (`cops-tmux::text`,
  `cops-tmux` bağımlılığı EKLENMEDİ) çağıranda (motor) kalır, makineler ÖNCEDEN ayrıştırılmış gözlem alıp "adım" döndürür; G/Ç, uyku,
  tmux yazımı, ntfy ve olay yazımı çağıranda. Sözleşme:
  - `SendVerify` (`_send_verified`): `new(cli, strip_ansi(message), &PaneObs)` (başlık = `pane_norm(message)[:40]`, `before` = gönderim
    ÖNCESİ kutu dışı/tüm pane'deki sayım), `after_send(ok)` (`Done(Failed)` ilk `_send` başarısız; `Done(Unverified)` ucli ya da boş
    başlık; yoksa `Wait`), sonra `while sv.polling() { uyku(DELIVERY_VERIFY_DELAY); sv.observe(&gözlem) }`: `Wait` | `Enter{nudge}` (nudge:
    `tmux_send_raw(" ")` + `sleep(DELIVERY_NUDGE_DELAY)` sonra `tmux_send_raw("\r")`) | `Resend` (`_send` yeniden; False dönerse sonuç
    `failed`) | `Done(Delivered|Failed)`; yoklamalar bitince sonuç `failed`. Eylem günlüğü sırası (cap, send, sleep, raw) Python ile birebir.
  - `PaneObs` (serde, `{"k":"box"|"nobox",..}`): `Box{box_text, typed, outside}` = `input_box(raw)` üçlüsünün her biri `strip_ansi`li;
    `NoBox{raw, tail12}` = `strip_ansi(raw)` ve `strip_ansi("\n".join(strip_ansi(raw).splitlines()[-12:]))`. (`raw = tmux_capture(name) or ""`;
    Python `_pane_norm` = `strip_ansi` + `\s` silme: `strip_ansi` çağıranda, boşluk silme `pane_norm_stripped` ile çekirdekte; ikinci
    `strip_ansi` geçişi gözleme önceden uygulandığı için Python ile bire bir.) `message` de `strip_ansi(message)` olarak verilir.
  - ucli: `ucli_shorten_text(text)` (1500 sınırı, 1000 baş + 500 son, kod noktası), `send_text(cli, stuck_n, text)` (`_send`teki n>=2 kısaltma),
    `UcliStuck` (`count`, `update(name, stuck, now) -> ""|"shorten"|"ask"`, 6 saatte bir bildirim; `now` açık; `ucli_stuck_ask_text`),
    `ucli_box_text(strip_ansi(capture(lines=10)))` (`_UCLI_TURN_RE` `pyc::py_regex` + `ci_input`), `UcliRecheck` (`polling()`, `observe(
    strip_ansi(capture)) -> Wait|Enter|Done(UcliOutcome{stuck, event{left[:120], enters}})`, `finish()`); olayı çağıran
    `sw.log_event("ucli_send_stuck", paths=sw.paths_for(sid or "default"), name, left, enters)` ile yazar.
  - `box_has_typed_input(cli, ucli_box_text, typed_in_box: Option<bool>)`: ucli = `ucli_box_text` boş değil; diğerleri `typed_input_in_box
    == Some(true)` (snapshot `None`, kutu yok `None`). Python'daki `except Exception -> False` (G/Ç istisnası) çağıranda: istisna = `false`.
  - `SendState` (`_DIALOG_STUCK` + `_SEND_FAILS`; `now` açık): `note_send_result(name, ok, error, now) -> Option<SendFailAlert>` (art arda 3
    hata, 6 saat, `name not in _DIALOG_STUCK`; `alert.event()` = `send_failed_streak` alanları (`name`, `n`, `error[:120]`), `alert.text(lang)`
    tr/en), `dialog_blocked(name, kind, head, now) -> DialogBlock{diag_head (head[:160]), alert}` (`_recover_dialog`un trust-kabul DIŞI
    dalı: kayıt güncelle, `diag_log("send_blocked_dialog")` çağıranda, 6 saatte bir `dialog_stuck` olayı + ntfy; `trust` türü ama klasör
    kayıtsız/kabul edilemedi dalı da buradan geçer), `dialog_clear(name)`, `send_fail_result(name) -> Doc` (`dialog_blocked:<tür>` + `code` +
    `dialog[:160]` ya da `send failed`), `dialog_snapshot()`/`fails_snapshot()`. `lang`: `cfg.lang != "en"` = Türkçe (her değer; `"en"` hariç),
    `cfg.sid`/`paths` çağıranda (`_dialog_notify_cfg()` yalnız uyarı çıkınca çağrılabilir: önce `Option` bak).
  - `_send` bileşimi (çağıranda): claude: `trust_dialog.classify(strip_ansi(capture))`; sınıf varsa `_recover_dialog` (trust kabulü =
    `trust_dialog.handle`, T4 izi: TAŞINMADI) False ise `note_send_result(name, false, "dialog:<tür>")` + `send_fail_result`; sınıf yoksa
    `dialog_clear`. ucli: `send_text(cli, us.count(name), text)` -> `tmux_send_keys(prepare_input(..))` -> `note_send_result(name, ok, if ok {""}
    else {"send failed"})`; ok ise `UcliRecheck` sonucu ile `us.update(..)`, `"ask"` ise `notify_phone(ucli_stuck_ask_text(name))`.
  Parite (`parity/c8a_sendflow.py`, `python3` ile; `-I` değil): GERÇEK `_send_verified` (`tmux_capture`/`_send`/`tmux_send_raw`/`sleep` kaydeden
  sahte; `test_directive_delivery` sahneleri dinamik pane ile: gönderimde görünür, eski kopya, `[Pasted text]` + Enter, boşluk+Enter, kalıcı
  takılı, kutuda düz metin, transkriptte yer tutucu, gri öneri, yeniden gönderim başarılı/başarısız, sarılı uzun metin, tanınmayan kutu,
  son 12 satır dışındaki yer tutucu), 3.200 tohumlu rastgele zincir (18 pane türü, ANSI/OSC/NBSP/tam genişlik/boş/`None`) ve her mesajla tek-tür
  zincirleri; GERÇEK `_ucli_box_text` (istem x ek satır tablosu, `İ`/`ı` büyük-küçük, kayma, tur çıktısı, `\u2028`/`\x0b`/`\r`), `_ucli_box_recheck`
  (boş/dolu/tur dizileri, 0..21 boş yoklama sınırları, 3 Enter sonrası `break`, `left[:120]`), `ucli_shorten_text` (1499/1500/1501 sınırları, Unicode),
  `_ucli_stuck_update` (6 saat sınırı ±0,001 sn), GERÇEK `_send` ucli yolu (`get_provider`/`tmux_send_keys`/`_ucli_box_recheck`/`notify_phone` sahte),
  `_box_has_typed_input` (gerçek `typed_input_in_box` değeri girdi olarak), `_note_send_result`/`_recover_dialog`/`_send_fail_result` zincirleri (tr/en/
  başka dil, 160/120 karakter kesmeleri, 6 saat sınırı, diyalog kaydı varken bastırma). 8.551 vektör (`_send_verified` 2.535, `_ucli_box_text` 2.500,
  `_send_state` 1.506, `_ucli_stuck_update` 700, `_ucli_box_recheck` 688, `_ucli_send` 453, `ucli_shorten_text` 144, `_box_has_typed_input` 24,
  sabitler 1); dal kapsamı eksikse üretici kırmızı çıkar. Python hatası bulunmadı.
  Bilinen farklar/notlar: (1) `_ucli_box_recheck`te `UCLI_BOX_POLLS`un doğal bitişi (`finish()`) varsayılan sabitlerle ULAŞILAMAZ (en çok 3 Enter +
  4'lük boş serileri = en çok 19 yoklama); dal sabit değişirse diye korundu, vektörde YOK. (2) `ucli_shorten_text` yalnız varsayılan `limit` ile (Python
  `limit` parametresini kimse geçmez). (3) `str.lower`/boşluk tabloları: `pyc::is_space` Python `str.isspace` ile (vektörde NBSP, U+2003, U+3000).
  (4) Gözlem kurulumu çağıranın SÖZLEŞMESİdir: `strip_ansi`/`input_box` Rust'ta `cops-tmux::text` ile aynı sonucu vermelidir (bu dilimin testi onu
  kapsamaz; motor ilk bağlanırken `input_box`/`strip_ansi` Rust paritesi ayrıca denetlenmeli). (5) `strip_ansi` kayıtlı gözleme önceden uygulandığı için
  `_pane_norm`in iç `strip_ansi`si ikinci geçiş olarak Rust'ta yok; iki geçişin farklı çıktı vereceği iç içe kaçış dizisi (ör. `ESC[ESC[0m1m`) vektörde
  YOK, gözlemi Python'daki tek geçişle kurmak yeter. Taşınmayan: `_send`in claude/trust diyalog dalı (`trust_dialog.classify/handle`, `_wait_prompt_ready`;
  T4 izi), `provider.prepare_input`/`tmux_send_keys`, `_dialog_notify_cfg`, ntfy/olay yazımı ve `time.sleep` (çağıranda). `map.py` eşleme bloğu yeniden
  üretilmedi.
- watchdecide (`web_steward.py` ~5633-5667 `QUOTA_METERED_CLIS`/`quota_scoped`/`quota_held_projects`/`quota_blocks_target`, ~5765-5805
  `QUOTA_COLD_REOPEN_SECONDS`/`_quota_reopen_check`, ~5905-5967 `_COST_WATCH`/`ucli_cost_watch`, ~7883-7945 `_TODO_DIRECTIVE_SKIP_REASONS`/
  `_directive_is_nudge`/`_todo_record_directive`/`_todo_directive_state`) -> `src/watchdecide.rs`: maliyet bekçisi, kota tutma/yeniden açma ve
  direktif TODO kaydının KARAR kısmı. Durumlu kararlar bellek durumunu tutar (`now`/`day` açık); G/Ç içeren adımlar İKİ AŞAMALIDIR: ilk aşama durumu
  günceller ve "ne yapılacağını" söyler, çağıran G/Ç'yi yapıp sonucu ikinci aşamaya verir.
  Sözleşme: (1) `CostWatch` (`_COST_WATCH`; `Default` = Python'un ilk sözlüğü, `cap`/`notified`/`warn_stage` ilk güncellemeye dek yok = `None`/`false`/0):
  `plan(day, cap, usd) -> CostPlan` gün/tavan değişiminde bayrakları sıfırlar ve `NoCap` | `StopBrains` | `Warn{stage}` | `Quiet` döner (`StopBrains` önünde
  `stopped` ZATEN `true` yapılmıştır). `StopBrains` ise çağıran `_ucli_brains(base)` beyinlerini `brain_stop` ile durdurur (istisna/`None`/`ok` yanlış = başarısız),
  `finish_stop(stopped_n, failed, usd, cap) -> Option<CostCap>`: durdurulamayan varsa `stopped` geri açılır (sonraki tick yeniden dener), bildirim/olay
  yalnız ilk seferde (`notified`): `CostCap{usd (= round(usd, 2), pyc::round_to), cap, text, title}` -> `sw.log_event("ucli_cost_cap", paths="all", usd, cap)` +
  `notify_phone(text, title="claudeops ucli tavan")`. `Warn` ise çağıran `_ucli_brains(base)` boş mu bakar, `cost_warn_text(stage, usd, cap, has_brains)`.
  Dönüş sözlüğü `cost_watch_result(&plan, cap, usd)` (`{"cap": 0}` | `{"cap", "usd"}`). `{usd:.2f}`/`{cap:.0f}` = Rust `{:.2}`/`{:.0}`: sonlu değerlerde
  Python ile BİREBİR (yarım değerlerde 2.5 -> `2`, 0.125 -> `0.12`, 10.005 -> `10.01`, 12345678.125, -0.0, 1e22 vektörde; çift-yarım yuvarlama tam ondalık
  değerden), `pyc`ye yardımcı gerekmedi. (2) `quota_blocking(action: Option<&str>)`, `quota_scoped(brain_cli: Option<&str>)` SAF (karar/Config okuması çağıranda);
  `quota_held_projects(names, cli_of -> CliLookup) -> BTreeSet` (istisna = `DEFAULT_CLI` = sayaçlı); `quota_blocks_target(blocking, scoped, &CliLookup)` ve
  `quota_blocks_needs_cli(blocking, scoped)` (Python `_project_cli`yi yalnız engelliyor VE kapsam dar iken çağırır: çağıran kısa devre yapabilir; vektör
  `pcli_called`). `CliLookup = Result<Option<String>, ()>` (`Err` = istisna, `Ok(None)` = cli yok). (3) `QuotaClosed{ok_polls, closed, closed_at}` (`_QUOTA`nun
  üç alanı): `begin(action, now) -> Option<ReopenPlan{closed, gap_s}>` (`action != "ok"` -> sayaç 0; `ok` -> sayaç +1, kapı `quota::reopen_ready`);
  `finish(&plan, &[SidIo], week_pct) -> (açılanlar, Vec<ReopenCall>)`; `SidIo` = `AlreadyEnabled` (`steward_config(sid).enabled` doğru) | `Enabled`
  (`save_settings` yapıldı) | `Failed(repr(e))` (kimlik listede KALIR, ertesi yoklamada yeniden denenir). `ReopenCall` SIRALI çağrılar:
  `Save(yama: {"steward":{"enabled":"on"}} | {"stewards":{sid:{..}}})`, `Event{sid, used, gap_min=int(gap_s//60), cold}`, `Diag`, `NotifyCold`, `QuotaSave`,
  `NotifyReopened`; `row()` vektör günlük biçimi. `QUOTA_COLD_REOPEN_SECONDS = 7200` (`gap_s < 7200` = soğuk, 7200 tam = soğuk DEĞİL). `week_pct` nesnede yoksa
  `None` verilir ("?" yazar, olay `used` null); var ve `None` ise `"%None"`. (4) `plan_todo_directive(project_known, host, text, actor, reason) -> Skip("skipped:system"
  | "skipped:no_local_project" | "skipped:nudge") | Insert{summary, host}` (sıra Python ile aynı; `answer_has_action`/`directive_is_nudge`; özet `collapse_ws`,
  400 kod noktası aşılırsa ilk 397 + `...`); uygulama: uzak -> `directive_remote_result(res)` (`written`/`already` -> `added`/`duplicate`, başka/istisna `error`),
  yerel -> `directive_apply_local(TodoFile, did, summary, date) -> LocalApply{result, append}` (`Missing` = `skipped:no_todo`, `Unreadable` = `error`;
  metin `\r\n`/`\r` -> `\n` çevrilerek okunur, `append` = `new[len(body):]` dosyaya "a" kipinde eklenir; var olan bayta dokunulmaz). `todo_directive_state(Option<&str>,
  did)` (`pyc::readlines` satırları, `- [ ]` ile BAŞLAYAN = `open`, başka = `closed`, yok/dosya yok = `missing`).
  Çağıranda kalan G/Ç: `ucli_cost.state(use_cache=False)`, `time.strftime`/`time.time`, `_ucli_brains`, `brain_stop`, `notify_phone`, `sw.log_event`,
  `steward_config`, `save_settings`, `diag_log`, `_quota_save`, `_QUOTA_LOCK` (çağıran kilidi tutarak `begin`i, kilitsiz `finish`i çağırır: Python da aynı
  bölümlemeyi yapar), `_project_cli`, `_cwd_resolver`/`_doc_path`/git kök çözümü, dosya okuma (utf-8, `errors="replace"`)/ekleme, `_remote_edit_doc`,
  `time.strftime('%Y-%m-%d')` (`date`).
  Parite (`parity/c8a_watchdecide.py`, `python3` ile; `-I` değil): GERÇEK `ucli_cost_watch` (`ucli_cost.state`/`time.strftime`/`_ucli_brains`/`brain_stop`/
  `notify_phone`/`sw.log_event` sahte; ÇAĞRI GÜNLÜĞÜ + `_COST_WATCH` durumu her işlemde kaydedilir; `test_ucli_cost_watch` sahneleri, %80/%90/tavan tam ve
  ±1e-10 sınırları 10 tavan x 16 oran, gün/tavan değişimi, `cap <= 0`, beyin yok/durdurulamayan/istisna/`None`/`ok0`/`okstr`, tohum durumlar, yarım değer biçimleri,
  1.700 tohumlu rastgele zincir), GERÇEK `quota_blocking`/`quota_scoped`/`quota_held_projects`/`quota_blocks_target` (karar x beyin cli x proje cli ızgarası, `_project_cli`
  çağrılıp çağrılmadığı kaydedilir; `test_quota_scoped_api_credit` sahnesi), GERÇEK `_quota_reopen_check` (`steward_config`/`claudeops.settings.save_settings`/
  `notify_phone`/`sw.log_event`/`diag_log`/`_quota_save` sahte, günlük + `_QUOTA` durumu; `test_empty_fleet_p0` sahneleri, kapanış-açılış aralığı 0..1e6 (1800/7199/
  7200/7320 sınırları), `week_pct` türleri, zaten açık sid, kayıt hatası, çift sid, 1.700 rastgele zincir), `_directive_is_nudge` (119/120/121 sınırı, `İ`/`Σ`/NBSP/
  `\u2028`/`\x1c`), GERÇEK `_todo_record_directive` (geçici dizin, GERÇEK `_cwd_resolver`/`_doc_path` çözümü; dosya ham baytı sonrası kaydedilir: yazılan ek TAM aynı;
  `test_directive_auto_todo` sahneleri; skip nedeni x aktör x metin, 4 sözcük/40 karakter süzgeci, 397/400/401 kırpma Unicode, CRLF/CR dosya, çiftleme kimlik/özet/kapalı,
  yerel dosya yok/klasör/dışa sembolik bağ/okunamaz (chmod 0), uzak apply/fixed/istisna, 1.900 rastgele kayıt), `_todo_directive_state` (CRLF/CR/`\u2028`/`\x1c`/
  girintili satır/`[X]`, 1.300 rastgele dosya). 10.448 vektör (`ucli_cost_watch` 2.081, `_todo_record_directive` 2.568, `_quota_reopen_check` 1.756, `_todo_directive_state`
  1.438, `_directive_is_nudge` 1.380, `quota_held_projects` 705, `quota_blocks_target` 504, `quota_blocking` 8, `quota_scoped` 7, sabitler 1); dal kapsamı eksikse üretici
  kırmızı çıkar. Python hatası bulunmadı.
  Bilinen farklar/notlar: (1) `{usd:.2f}` NaN/inf: Python `nan` Rust `NaN`; vektör JSON NaN taşıyamaz, `ucli_cost.state` sonlu değer döner, vektörde YOK. (2) `ucli_cost_watch`ta
  `float(st[..])` dönüşümü ve `time.strftime` çağıranda; `cap`/`usd` verilmiş `f64`dür. (3) `_quota_reopen_check`te `sw.log_event` istisnası (kimlik zaten `reopened`a
  eklenmişken `diag` + devam) modellenmedi (`log_event` fırlatmaz). (4) `_QUOTA["closed"]`/`closed_at`in `_quota_stop` tarafındaki yazımı (kimlik ekleme) bu dilimin dışında;
  alanlar `pub`. (5) `_todo_record_directive`in dönüşündeki `diag_log` (genel `except`) metni ve `except` ile yutulan G/Ç hataları çağıranda; yalnız "açılamadı" =
  `Unreadable` -> `error` vektörlüdür; dosya baytlarında geçersiz UTF-8 çağıranın kod çözümüdür (vektörde YOK). (6) `quota_held_projects` projeleri `projects` yinelemesinin
  ad sırasıyla alır; Rust `BTreeSet` döner (Python `frozenset`, vektör sıralı liste). `map.py` eşleme bloğu yeniden üretilmedi.
- hosthealth (`web_steward.py` ~348-364 `REMOTE_*` sabitleri, ~399-529 `_host_fresh`/`_HOST_HEALTH`/`_backing_off`/`_clear_backoff`/`_RemoteTick`/`_RECOVERED_DOWN`/
  `_probe_stale_hosts`/`_remote_snapshot`/`_with_availability`/`_remote_tick_done`, ~544-612 `_is_transport_error`/`_remote_post`, ~5970-6020 `DISK_WARN_PCT`/`_DISK_WATCH`/
  `disk_top_dirs`/`_disk_notify`/`disk_watch`) -> `src/hosthealth.rs`: uzak host devre kesicisi + disk bekçisinin KARAR kısmı. Durum tipleri Python modül durumunun eşidir
  (`HostHealth` = `_HOST_HEALTH`, `DiskWatch` = `_DISK_WATCH`, `RemoteTick` = `_RemoteTick`; `now`/`day` açık). Önbellek/yoklama/saat ucu `RemoteIo` özelliğiyle (çağıran
  `_remote`i sarar; çağrı sırası Python ile aynı: `status` sonra `time`); `_remote_post` ve `disk_watch` İKİ AŞAMALI (gate/`decide` -> çağıran G/Ç -> finish/`disk_notify_body`).
  Sözleşme: (1) `host_fresh(Option<&Value>, now) -> Result<bool, PyError>` (`PyError` = Python istisnası): `float(x or 0.0)` taklidi (`pyc::to_float`; `"100"`/`" 1e2 "`/`"1_0"`/`"１２"`/`True` geçerli, `"abc"`/`[1]` ve
  boş OLMAYAN sözlük-dışı `st` = `Err` = Python istisnası; `nan` -> taze değil, `inf` -> taze). (2) `HostHealth{map: host -> HostEntry{streak, until, down}}`: `backing_off(host, now)`
  (`until > now`, eşit = geri çekilme YOK), `clear_backoff(host) -> was_down` (kayıt yoksa dokunmaz/false), `tick_done(failed, succeeded, now) -> Vec<HostChange>` (`sorted`
  birleşim; ikisinde de olan host `failed` sayılır; `until = now + 600` her hatalı tick'te yenilenir, `down` yalnız streak >= 3'te ilk kez; `up` yalnız `down` iken başarılı tick'te;
  `HostChange::event_fields()` = `remote_unreachable` alanları, `down`da `backoff_seconds` + `ticks`). (3) `RemoteTick::snapshot` (boş host atılır, sıralı `status`, taze = `host_fresh && !backing_off`),
  `blocked`, `refresh(host, io, health)` (`status` -> `time`; `Err` = bozuk `last_ok_at`, `statuses` yenilenmiş kalır), `probe_stale_hosts(rt, health, recovered_down, io) -> Result<Vec<String>>`
  (aday = `sorted(statuses - fresh)` TEK kez, bütçe 2: `None` (atlandı ya da istisna) bütçe YEMEZ, `false` yer; toparlanan: listeye, `clear_backoff` ise `_RECOVERED_DOWN`a, sonra
  `refresh`). (4) `with_availability(&World, &Config, fresh) -> World`: uzak proje yoksa aynen (mevcut `unavailable` dahil); aksi halde `unavailable` ÜZERİNE YAZILIR (birleşim değil);
  `mode != "observe"` ve `!remote_actions` ise TÜM uzak projeler. `rt=None` yolu (`_fresh_hosts`: küme yinelemesi, `status` çağrı sırası tanımsız) çağıranda. (5) `is_transport_error(host, parsed,
  status)`; `remote_post_gate(host, body_has_host, rt) -> BodyHasHost (ValueError) | HostDown(sözlük) | Send`; `remote_post_finish(host, path, PostIo::{Reply, Raised{repr}}, rt) ->
  PostResult{out, diag}`: istisna metni `"<host> unreachable: <repr>"` (`repr(e)` ÇAĞIRANDA kurulur, ör. `RuntimeError('boom')`), taşıma hatasında `diag` (`error` = `str(...)[:200]`,
  sözlük değilse `str(parsed)`) + `rt.failed`, aksi halde `rt.succeeded`; 404 -> `remote_not_found` (taşıma sayılmaz, `succeeded` olur); sözlük olmayan yanıt `bad response from <host>`;
  taşımada `ok=False, code=host_down, host`. (6) Disk: `DiskWatch::decide(used, total, free, day, threshold) -> (DiskReading{pct, free_gb, warned}, Option<DiskWarning{pct (round 1), free_gb
  (round 1), head}>)` (`total == 0` -> pct 0; gün değişimi ya da eşik altı bayrağı sıfırlar; tam eşik (`pct == threshold`) uyarır); `disk_notify_body(head, top)` (`\n{b/2**30:.1f} GB {p}`; `du`
  hatası/boş = yalnız `head`); `disk_roots(home)`; `disk_top_dirs(&[(kök, Option<stdout>)], n) -> Result<Vec<(bayt, yol)>, DuError>` (`splitlines` Python anlamı, `partition("\t")`, `kb.isdigit()`
  Unicode: `٣`/`１２` `int()` ile geçer, `²`/`①` `isdigit` doğru ama `int` `ValueError` = `Err(NotDecimal)` = Python işlevi fırlatır, `_disk_notify` bunu yutup `top=[]` yapar;
  `path == root` ve boş yol atlanır; `sorted(reverse=True)` (bayt, yol) çifti, ilk `n`). Çağıranda kalan G/Ç: `_remote.status/probe/post`, `time.time`/`strftime`, `sw.log_event`
  (`remote_unreachable`, `remote_probe_recovered`, `_tick_once`taki `_RECOVERED_DOWN` boşaltma + `via="probe"` olayı), `diag_log`, `shutil.disk_usage`, `subprocess.run(du)`, `notify_phone`,
  `threading.Thread`, `_HEALTH_LOCK`.
  Parite (`parity/c8a_hosthealth.py`, `python3` ile; `-I` değil): GERÇEK işlevler, `ws._remote`/`time.time`/`sw.log_event`/`diag_log`/`shutil`/`subprocess`/`notify_phone`/`threading.Thread`
  (senkron) sahte, `_HOST_HEALTH`/`_DISK_WATCH`/`_RECOVERED_DOWN` zincir başında tohumlanır, çağrı günlüğü + durum kaydedilir; `test_host_liveness`/`test_steward_remote_actions`/
  `test_disk_watch` sahneleri, streak 2/3/4, `until` tam eşit `now`, down->up olayı bir kez, probe bütçesi/`None`/istisna, 60 sn bayatlık sınırı (59.99/60/60.0000001), bozuk `last_ok_at`
  tipleri, 404/502/503/504/0/200 x gövde biçimleri x `unreachable:` öneki (başka host adı, boşluk, büyük/küçük harf), 300+ karakter hata kırpması (Unicode), `rt=None`, observe/act x
  `remote_actions`, disk %95 tam sınır/gün değişimi/eşik altına inip çıkma/`total=0`/yarım değerler (95.5, 96.5, x.05/x.25/x.35 `round(.,1)`, `{:.0f}`/`{:.1f}` yarımları), `du` bozuk satırları
  ve Unicode rakamlar, 2.400+ tohumlu rastgele zincir. 8.235 vektör (`_host_fresh` 2.500, `_is_transport_error` 1.512, `_remote_post` 994, `disk_top_dirs` 818, `_with_availability` 512, `_HOST_HEALTH`
  509, `disk_watch` 430, `_probe_stale_hosts` 413, `_remote_snapshot` 311, `_RemoteTick.refresh` 182, `_disk_notify` 53, sabitler 1); dal kapsamı eksikse üretici kırmızı çıkar.
  Python hatası bulunmadı. Bilinen farklar/notlar: (1) `int(kb) * 1024` i64'e sığmazsa `DuError::Overflow` (Python sınırsız tamsayı; gerçek `du` çıktısında olamaz, vektörde YOK). (2) Vektör JSON
  NaN/inf taşıyamaz: `last_ok_at` için `"nan"`/`"inf"` METİNLERİ vektörlü, sayı NaN değil. (3) `_remote.probe` istisnası `RemoteIo::probe`da `None` verilir (Python `except Exception: ok = None`).
  (4) `status` kodu `i64`; Python'da float/başka tür durum kodu vektörde YOK. (5) `_with_availability`in `rt=None` kolu ve `_fresh_hosts` taşınmadı (bkz. 4). `map.py` eşleme bloğu yeniden üretilmedi.

- tickctx (T10; `web_steward.py` ~4541 `_fresh_note_project`, ~4652 `_has_question_of`, ~4662 `_close_ctx`, ~4793 `_ready_check_of`, ~5871 `usage_tick`,
  ~6043 `_tick_round_inner`; `usage_poll.py` tümü) -> `src/tickctx.rs`: tick görünüm toplamanın SAF kenarı (C8b'nin girdileri). G/Ç özellikle
  (`ReadyIo`, `CloseIo`, `RoundIo`) ya da geri çağrıyla verilir; çağrı SIRASI ve tembellik (kısa devre, bloğun kalanının atlanması) Python ile aynı;
  Python `except Exception` dalları `Err(repr)` (repr ÇAĞIRANDA kurulur) ve Python'daki yerde yutulur.
  Sözleşme: (1) `ReadyCheck` (`_ready_check_of` nesnesi; `left` = tick başına toplam uzak bütçe, çağrılar arasında taşınır): `check(view, project, paths, io)
  -> (var olanlar, Option<diag hatası>)`. Host = `normalize_host(view.host)` yoksa `project.host` (NORMALİZE EDİLMEZ, aynen); yerel: `cwd` boşsa
  `resolve_cwd`, mutlak değilse boş; kök = `realpath(cwd)`, her yol `realpath(path_join(kök, rel))` `kök + "/"` ile başlıyorsa VE `is_file` (kök `/` ise hiçbir
  yol içeride sayılmaz, aynen); `realpath` istisnası (gömülü NUL = `ValueError`) bütün denetimi boşaltır. Uzak: `files_gate` -> `remote_ref` (boş `cwd` = boş)
  -> yol başına bütçe `min(3, left)`, `<= 0.2` ise kesilir (TAM 0,2 kesilir, vektörde), `monotonic` önce/sonra, hedef `real or name`, yol `cwd.rstrip("/") + "/" + rel`.
  (2) `fresh_note_project(p, lang, todo, done) -> (Cow, diag)`: uzak proje ya da notta `sıradaki:` yoksa belge OKUNMAZ; önce TODO sonra DONE; istisna = aynı
  proje. (3) `has_question_of(Result<&[Question], ()>) -> QuestionGate` (`Err` = HER proje doğru); Python depoyu iki kez okur, burada çağıran bir kez verir.
  (4) `close_ctx(review_auto_approve, lessons_project, now, io) -> CloseCtx` (`to_doc` = Python sözlüğü; `review_stuck` yalnız doluysa): üç blok (sorular:
  `questions` sonra `answers`; işler; review: `reviewer_ids` -> kimlik başına `findings` -> `advance_candidates` -> `running_keys` -> ders hedefi varsa `lessons`),
  hata metni `<blok>:` + `repr[:80]`, hata anına dek eklenenler kalır. `now` TEK an (Python her bulgu/ders için `time.time()` okur). İç bozuk değer
  (`pending_stage`/`lesson_rows` `BadValue`) metni Python `repr`i DEĞİL (vektörde yalnız önek, `<iç>`). (5) `normalize_mode`, `usage_due` (tam 1800 sn dahil),
  `usage_tick_gate(hook, mode)`, `UsagePoll` (`usage_poll._STATE`): `begin(mode, kinds, now) -> Option<adlar>` (kilit altı kısım), `finish(t, Result<res>)`
  (`busy` hep kalkar; sözlük `providers` birleşir ve `at = t`; sözlük olmayan doğru değer yutulur, `dict.update`in ikili listesi taklit edilmez).
  (6) `tick_round(max_starts_total, sids, io) -> results`: `quota_tick`, `usage_tick`, `cost_watch`/`disk_watch` (hata diag), kimlik başına `config`
  (reviewer: açık = `review_tick` + `{sid, role}` sonuç, `mark`, `auto_review_verify` hatası `review_auto_verify_failed` olayı `[:200]`; kapalı =
  `review_disable`; kapalı kimlik listeye; açık = `tick_once(sid, starts_left)`), bütçe `max(0, left - int(started or 0))` (negatif `started` bütçeyi
  BÜYÜTÜR, aynen; `int()` hatası `started_of` ile Python `repr`i birebir: `ValueError(...)`/`TypeError(...)`, kimlik hata sonucu olur), kimlik hatası
  `{ok:false, sid, error}` + `steward_tick_round_crashed`, sonra `cards_round(etkinler)`, reviewer DIŞI her kimlikte `shutdown_tick`, kapalılar için
  `passive_prepare(ilk)` (= `steward_config(ilk)` + `_collect_views` + `_ownership_index`) ve sırayla `passive_scan` (ilk hatada durur).
  Çağıranda kalan G/Ç: `_cwd_resolver`, `os.path.realpath/isfile`, `_remote_files_gate/_remote_ref/_remote_file_head`, `time.monotonic/time`, `_doc_text_of`,
  `sw.load_questions`, `sj.load_jobs`, `rv.load_findings`, `_advance_candidates`, `web_review.*`, `_lessons`, `sw.load_state`, `load_settings`,
  `threading`, `diag_log`, `sw.log_event`, `steward_config`, `tick_once` ve öteki tick adımları; `quota_tick`in istisnası (Python'da turu düşürür) modellenmedi.
  Parite (`parity/c8a_tickctx.py`, `python3` ile; `-I` değil): GERÇEK işlevler, G/Ç sahte + çağrı günlüğü. `_ready_check_of` yerelde GERÇEK geçici dosya ağacı
  (iç/dış sembolik bağ, kırık/döngü bağ, kök takma adı, `/` kök, `..`, mutlak yol, NUL, Unicode ad), `realpath`/`isfile` sonuçları kaydedilir ve Rust onları oynatır
  (geçici kök vektörde `/T`); uzakta kapı/ref/okuma istisnaları, art arda 3 çağrıda bütçe taşıma, kalan TAM 0,2; 500 tohumlu rastgele zincir.
  `_fresh_note_project` not x TODO x DONE x dil ızgarası; `_has_question_of` dosya sorusu (`tbd-file:`) x durum x iletim; `_close_ctx` blok başına istisna, bayat
  `verified` (7199/7200/7201 sn), gizli başlık, `project` tipleri, ders hedefi değerleri, 3.000 rastgele; `usage_poll` kip yazımları (Unicode boşluk, `İ`), 1799,999/
  1800/1800,001 aralıkları, bekleyen okuma (`busy`), toplayıcı dönüş tipleri, 1.200 zincir; `_tick_round_inner` `started` türleri (bool, float, `"٣"`, `"1_0"`, `"2.0"`,
  tırnaklı dizge, liste, sözlük), her adımda istisna, 2.400 rastgele tur. 8.769 vektör; dal kapsamı eksikse üretici kırmızı çıkar; iki koşu aynı çıktı.
  Elle mutasyon denetimi: bütçe `<=`/`<`, 1800 `>=`/`>`, `started` hatası, `split("|")[0]`, kanca kapısı ve `created_at` karşılaştırması bozulunca testler kırmızı
  (eşit değerde `max` sırası gözlemlenemez). Python hatası bulunmadı. `map.py` eşleme bloğu yeniden üretilmedi.

## Açık davranışlar (Rust'ta yok)

Satır satır liste eşleme tablosunda (`AÇIK`; Python öğesi satırında 0, test satırında 184). `steward.py`nin kendi
öğelerinde açık kalan yok (grup 7). Açıkların tümü `steward.py` DIŞINDAKİ modüllerdedir ve hiçbiri bu izin işi
değildir: `docs/rust-sprint-plan.md` bu izin kapsamını "`cops-steward-core`: steward.py saf kararları" diye koyar
(W1-pre rsstew). İz adları plandan (Dalga 1-3):

- T10 (değnekçi, Dalga 3: plan adıyla `steward.py` + `web_steward.py` + `mcp_steward` + `/q/`): `web_steward.py`
  içindeki saf kararlar (teslim doğrulama, TODO sayımı, başlatma geri çekilmesi, `_launch_kwargs`, ucli takılma merdiveni,
  maliyet bekçisi, kota yeniden açma, `quota_held_projects`, `_box_has_typed_input`, `_todo_record_directive` vb.).
- T6 (CLI, Dalga 1: "`cops` ikilisinin Rust'a geçişi, komut komut"): `commands/steward.py` (`_answer_by`, `_run_dur`,
  `--force` kapısı).
- T8 (reviewer, Dalga 2: plan adıyla `review.py` + `web_review.py`): `web_review.py` saf yardımcıları (argv üreticileri,
  çıktı/kullanım ayrıştırma, dışa aktarım gövde ayıklama, yuva kararı). Sağlayıcı tek atımlık çağrısının yürütülmesi:
  rs/prov G10 (`docs/rs-prov.md`, o dalda).
- T4 (oturum yaşam döngüsü, Dalga 1: plan `trust_dialog`u adıyla sayar): `trust_dialog.classify`; diyalog tespiti ve
  restart (ders 2.6/10).
- Planda ADIYLA geçmeyen, sahibi belirsiz modüller (aşağıdaki iz tahmindir, plan bunu söylemez; karar cops'ta):
  `steward_quota`, `steward_keepwarm`, `steward_nowork`, `steward_advance`, `steward_lessons`, `steward_jobs` (saf
  kısımlar) ve `steward_ask.passes`/`decisions_path`/`decisions_section` (değnekçi ailesi: büyük olasılıkla T10);
  `review_remote.parse_answer` (review cevabı: T8 ya da T10; `apply_review_where_answer` bunu girdi alır);
  `ucli_cost.credit_window` (gerekçede T7 yazılı; plan T7'yi "periyodik + kullanım, ucli/ajan/orch uçları" diye
  tanımlar, `ucli_cost`u adıyla saymaz); `question_detail` (soru ayrıntısı üretimi, `/q/` sayfasının yanında: T10?);
  `labels` (ad kuralları; hiçbir ize atanmamış). Eşleme tablosundaki test gerekçelerinde bu modüller için yazılı
  `iz T10` / `iz T8` / `iz T7` bu tahmindir, plan kararı değildir.

## Python dersleri (`docs/rust-lessons-from-python.md` 2.6 ve bölüm 3)

Durumlar: KARŞILANIYOR, KISMEN (açık kalan parça yazılı), GEÇERSİZ (bu izde geçerli değil), AÇIK. Test adları
`tests/parity` içindedir (`dosya::test`). Saf çekirdek G/Ç yapmadığı için "uygulama" yarısı T10'dur.

### 2.6 Değnekçi çekirdeği

| # | Madde | Durum | Kanıt / eksik |
|---|---|---|---|
| 1 | Karar saf, uygulama ayrı; faz x olay x aktör tablo testi | KISMEN | `plan_tick(TickInput)` -> (eylemler, yeni state), uygulama yok: `tick::plan_tick_vectors`, `tick::golden_world_none`, elle girdiler. Tam faz x olay x aktör tablosu YOK (kayıt + rastgele elle girdi + `lessons`) |
| 2 | Aktör türü zorunlu, varsayılansız; ortamdan sessizce `owner` olmaz | AÇIK | Python gibi `answered_by` dizgedir: `Reply` `Default` türetir, tanınmayan değer "" olur ve `held_instruction_item` ""yi sahip sayar. `set_answered_by` bilinmeyeni reddeder (`store::set_answered_by_vectors`). Ortam tespiti (`_answer_by`) taşınmadı (T6). Tip düzeyinde kural T10 çağıranı yazılmadan karar ister |
| 3 | Bekle/olumsuz cevap paused/done projeyi açmaz | KARŞILANIYOR | `lessons::negative_or_hold_answer_never_opens_a_halted_project`, `lessons::clearly_positive_answer_opens_a_paused_project`, `idletext::is_open_answer_vectors`. Bilinen davranış: "ok, ama bekle" açar (aynen) |
| 4 | Reddedilen cevap direktif olarak dolanamaz | KISMEN | Yüklem taşındı: `gates::owner_pending_block_vectors`, `gates::brain_may_answer_vectors`. Direktif yolunda uygulanması `web_steward` (T10) |
| 5 | Dürtme eyleyebilecek aktöre; "bildirildi" kalıcı | KISMEN | Kayıtlar dönen `state`te (`tbd_asked`, `todo_paused_asked`, `blocked_tours`; soru `notified_at`): `tick::plan_tick_vectors`, `store::mark_notified_vectors`. "Eyleyebilir mi" diye ayrı kural yok (Python'da da çekirdekte yok); bildirim T10 |
| 6 | Döngü kesici ve üstel geri çekilme | KISMEN | `recovery::loop_guard_vectors`, `recovery::loop_paused_vectors`, API hatası gecikmeleri `recovery::plan_api_recovery_vectors`. Başlatma geri çekilmesi `web_steward`da (tablo AÇIK) |
| 7 | İşaret taraması kod bloğu/alıntı/yer tutucu saymaz; corpus | KARŞILANIYOR | `markers::scan_markers_corpus`, `markers::scan_markers_vectors`, `markers::is_confirm_line_vectors`, `markers::needs_ho_rfh_marker_in`, `gates::job_marker_verdict_vectors` |
| 8 | Teslim doğrulanır; sebep kodlu hata | GEÇERSİZ (teslim bu crate'te yok); `cops-steward-engine`de TAMAM (`delivery.rs` `send_verified`, `sendfx.rs`, `realfx/directive.rs` `verify`; 15 Ara) | Eylemin etki doğrulaması çekirdekte: `recovery::check_outcomes_vectors`. Pane teslimi `web_steward` (tablo AÇIK: `test_directive_delivery`, `test_steward_answer_dialog_blocked`) |
| 9 | Yıkıcı hedef kilit içinde, tam adla; belirsizse hiçbir şey | KISMEN | Eylem tam oturum adı taşır; sahibin elle açtığı oturuma eylem yok: `world::world_session_class`, `world::update_owned_vectors`, `tick::plan_tick_vectors`. Kilit içinde yeniden çözme T10. Yıkıcı olmayan teslimde `pick_delivery_view` birden çok adaydan en kısa adı seçer (Python aynen) |
| 10 | Alt ajan/meşgul/diyalogda direktif, devir, restart ertelenir | KISMEN | `lessons::active_subagent_defers_the_threshold_handover`, `lessons::busy_or_subagent_session_gets_no_answer_delivery`, `closing::handover_defer_decision_vectors`, `gates::directive_defer_reason_vectors`. Eksik (aynen): `directive_defer_reason` alt ajana bakmaz; kayıtsız projenin cevap iletimi `subagent_active`e bakmaz; süre/oran aşılınca devir zorlanır. Diyalog tespiti ve restart T4/T10 |
| 11 | Eşikler tek kaynak; paused/done'da otomatik devir/açma yok | KISMEN | `closing::context_threshold_vectors`, `lessons::halted_project_gets_no_automatic_handover`, `tick::plan_tick_vectors` (`ho_halted`). Kota eşikleri (`steward_quota`) taşınmadı |
| 12 | Soru kimliği tam; cevaplanmış ezilmez | KISMEN | `questions::find_question_vectors` (tam kimlik), `lessons::brain_cannot_answer_owner_questions_or_overwrite_an_answered_one` (`only_open`). `only_open=false` ile çekirdek cevaplanmışı ezer (Python aynen); `--force` kapısı CLI'da (T6) |
| 13 | Uzak yazım: "yok" ≠ "okunamadı"; `persist_retry` | GEÇERSİZ | Crate G/Ç yapmaz; T10 uygulama katmanı |
| 14 | Beynin hangi ASK/rutin soruyu gördüğü yazılı ve testli | KARŞILANIYOR (çekirdek) | `brain_may_answer` (yalnız rutin; sahip konusu hariç), `tour::review_items_vectors`, `gates::tour_eligible_hand`, `gates::owner_class_vectors`, `gates::blocked_reason_vectors`. Cevap kapısının uygulanması T10 |

### Bölüm 3 genel liste

| # | Madde (kısa) | Durum | Kanıt / eksik |
|---|---|---|---|
| 1 | Hedef `Unique` kanıtlı | KISMEN | 2.6/9 ile aynı: `Unique` tipi yok; kilit içinde çözme T10 |
| 2 | Atomik yazım / kilit sözleşmesi | GEÇERSİZ | `src/` dosya yazmaz (`std::fs` yok); depo çekirdeği sözleşmesi yukarıda (grup 1): kilit ve kayıt çağıranda; `cops-state` (rs/state) |
| 3 | Belirsiz durum `Allow`/başarı/"yok" olmaz | KISMEN | Kapalı yön: `owner_only` ve konu kapısı desen hatasında "sahip", `is_open_answer` açmaz; bozuk tipli girdi `BadValue` (`tick::bad_state_types_are_errors`, `closing::bad_state_types_are_errors`, `tour::bad_state_types_are_errors`, `gates::bad_values_are_errors`). Geri çağrının `None` (bilinmiyor) dönüşü Python'daki gibi işlenir; her kullanım ayrıca denetlenmedi |
| 4 | Eylem sonucu doğrulanır, negatif test | KISMEN | `recovery::check_outcomes_vectors`; uygulama T10 |
| 5 | Hata yutma yok; yutulan sayaç/log taşır | AÇIK | `let _ =` yok; `unwrap/expect/panic` clippy ile yasak (`consts_gen` sabit desen `expect`i hariç). Ama `src/`te onlarca `.ok()` ve `unwrap_or_default` var (desen derlemesi, Python `.get() or ""` karşılığı, desen arama hatası -> "eşleşme yok"); sayaç/log YOK (crate günlük yazmaz) ve her birinin hata yönü tek tek denetlenmedi |
| 6 | Bir kez okunup bayatlayan önbellek yok | KARŞILANIYOR | Yalnız sabit desenler `LazyLock`; ayar, saat, durum girdidir; `LogSeen` çağıranda |
| 7 | Döngüler sınırlı; bildirim durumu kalıcı | KARŞILANIYOR | `loop {}` yok, `while`lar girdi üzerinde ilerler; yeniden denemeler `state` kayıtlarıyla sınırlı (`recovery`) |
| 8 | Dış CLI/TUI davranışı fixture'lı | GEÇERSİZ | Ekran okumaz, CLI çağırmaz; transkript metni tanıma `recovery::api_error_kind_vectors` |
| 9 | Alt süreç/bağlantı sahipliği | GEÇERSİZ | Süreç/bağlantı yok |
| 10 | Girdi sınırları (boş, dev, NaN/inf, UTF-8, tip) | KISMEN | Tip: `BadValue` testleri, `store::wrong_field_type_is_rejected_without_changes`; uzun metin `gates::long_texts_stay_within_regex_limits`; UTF-8 `&str` ile garanti. NaN/inf: `pyc::to_float` Python `float` gibi "nan"/"inf" dizgesini kabul eder, özel test ve ret kuralı YOK (rs/rev TBD#368 b'den farklı) |
| 11 | İşaret ayrıştırma tek modül, corpus, altın vektör | KARŞILANIYOR | `markers.rs`; 2.6/7 testleri |
| 12 | Python ile paylaşılan kural altın vektör/diferansiyel; `$HOME` yok | KARŞILANIYOR | `generated::generated_files_are_current`, kayıtlı ve elle vektörler, altın tick; `src/`te ortam/`$HOME` okuması yok (`STEWARD_DIR` parametre) |
| 13 | Sırlar `Secret<T>`; sızıntı yok; yetki matrisi | AÇIK | Soru anahtarı (`Question.key`, `/q/` yetkisi) düz `String`; `Question` `Debug` türetir, anahtar `{:?}` ile basılabilir (crate kendisi günlük yazmaz). `Secret<T>` yok; yetki yalnız `brain_may_answer` |
| 14 | Yol/adres girdileri güvenli | KISMEN | Kimlik doğrulaması yol kaçışını reddeder: `identity::paths_layout_and_errors`, `identity::name_rules_edges`, `identity::normalize_host_edges`. Çağırandan gelen diğer yollar ve symlink denetimi T10 |
| 15 | Vekil/WS e2e | GEÇERSİZ | Vekil/WS yok |
| 16 | Yeni uç tabloları eşit | GEÇERSİZ | Uç yok |
| 17 | Test yalıtımı; canlı dizin değişmez | KARŞILANIYOR (yapısal) | Rust testleri dosya yazmaz; parite betikleri `env.isolate()` ile geçici `HOME`/`CLAUDEOPS_DIR`. "Canlı dizin değişmedi" diye otomatik iddia yok |
| 18 | Uzak host sürüm/yetenek, deploy notu | GEÇERSİZ | Uzak çağrı yok (T5/T10) |
| 19 | İkili sürümü, geri dönüş, restart kurtarma | GEÇERSİZ | Kütüphane; canlı ikiliye bağlı değil |
| 20 | İddia ölçümlü; kuru koşu yan etkisiz; Python'a özellik yok | KARŞILANIYOR | Hız notu ölçüm olarak yazılı (debug; release ölçülmedi); bu daldaki `py/` commit'leri `fix:`/`test:` ve merge; kuru koşu yolu yok |

## Python hatası?

"Python düzeltildi" işaretliler iki tarafta düzeltildi (TBD#370 sahip cevabı (c); TBD#377 (b); TBD#382 (b); TBD#387 (b));
diğerleri aynen taşındı:

- Python düzeltildi: `aa59573a` (TBD#400). `apply_review_where_answer` silinen projeyi yeniden yaratmaz
  (`upsert_project(must_exist=True)`, kilit altında): cevap soru kaydında kalır, `review_where_failed` düşer.
  Rust: `apply_review_where_answer` -> `UpsertError::Missing`; yalnız bu işlevin G/Ç fikstürü yeniden üretildi.
- Python düzeltildi: `290f6a3`. `valid_name`, `valid_custom_id`, `valid_steward_id`, `reviewer_ids`: `^...$` + `match` sondaki TEK
  satır sonunu geçiriyordu (`"default\n"` rezerve listesini aşıyordu). Python `fullmatch`; Rust `is_match` (`$` metin sonu).
  Aynı kalıbı kullanan öteki doğrulayıcılar çağrı yollarıyla incelendi (`rs/stew-validators`).
  - AÇIKTI, `fullmatch` yapıldı (testler `py/tests/test_newline_*.py`):
    - `5580e9e9` `labels.NAME_RE`, `_COLOR_RE`: `/api/labels` gövdesi kırpılmıyor (`"stuck\n"` ayrı etiket oluyordu); renk
      yalnız elle düzenlenen dosyadan.
    - `e2ae91b2` `periodic._ID_RE`: `/api/periodic` ve CLI kimliği kırpılmıyor (`"disk_clean\n"` yerleşik ad denetimini aşıyordu).
    - `5a3cf962` `chat_remote._TAG` (`remote_pull` ayar anahtarı kabuk satırına girer; gün deseni de aynı satırda),
      `chat_index._valid_day` (arşiv yolundan; listede yoktu).
    - `02ff2109` `settings` hizmet URL deseni: `".../v1\n/"` sondaki `/` kırpılınca geçiyordu. Rust `cops-state` zaten reddediyor.
    - `226f93f4` `web_steward._DID_RE`: istemcinin `_did`i kırpılmadan TODO satırına yazılıyordu.
    - `a59e7850`, `b81aac19` `ucli_ask._SAFE` (`/api/ucli/ask`), `ucli_approval._ID` (istek gövdesi, ucli çıktısı ve dosyası),
      `ucli_checks._NAME` (`/api/ucli/checks`), `ucli_client._SAFE_ENV_NAME_RE` (`/api/io/ask`),
      `ucli_session_opts.path_executables`taki `_CMD_RE` (PATH dosya adı).
    - `e260c43c` `window_actions._MODEL_RE`: panel durum satırındaki model.
  - GÜVENLİ, değiştirilmedi:
    - Girdi her çağrı yolunda kırpılıyor: `web._NAME_VALID_RE`, `web._MIRROR_ARG_RE`, `hosts._NAME_RE`, `settings`
      `_SVC_ID_RE`/`_SVC_ENV_RE`/`_HOST_RE`/tarih, `ucli_session_opts` `validate_opts` (`_CMD_RE`, `_PATTERN_CHARS`, `_GLOB_RE`,
      `_BIND_RE`), `web_steward` `_MODEL_LIST_RE`, `brain_model`, `brain_service`, inceleme hedefi ve `_DIGEST_NAME_RES` (HTTP
      `name` kırpılır), `review_store._URL_RE`, `memory_backup` ve `review._worktree_main` desenleri.
    - Girdi boşluktan bölünüyor: `graphical_session._DIGITS`, `steward._JOB_KIND_RE`.
    - Önce kayıtta tam ad araması var ya da ad claudeops'un kendi kaydından geliyor: `ucli_approval._KEY`,
      `ucli_checks._OWNER`, `ucli_agents._SAFE_NAME_RE`.
    - Yalnız koddan ya da claudeops'un ürettiği dizin adından: `review._LENS_NAME_RE` (eklenti kaydı; Rust `register_lens`
      aynen taklit ediyor), `ucli_provider._MCP_TOOL_RE`, `web_review._STORE_TS`, `review_store._FABLE_TS_RE`.
    - Doğrulayıcı değil, ayrıştırıcı: `session._NAME_RE`, `instances.AUTO_NAME_RE`/`DERIVED_NAME_RE`, `labels._DERIVED_RE`,
      `claude_provider._SONNET_PIN_RE`.
- Python düzeltildi: `6097ed9`. `scan_markers`: düzyazıdaki `STEWARD-DONE-CONFIRMED yazmıyorum, ...` `confirmed` dolduruyordu.
  Kural (`_is_confirm_line`): işaretin ardında `:` varsa teyit; yoksa işaret satır başında (ya da `…:` ardında) olmalı ve
  ardından commit hash'i gelmeli ya da hiçbir şey gelmemeli. `:`siz "son commit abc1234 ..." biçimi artık sayılmaz.
- Python düzeltildi: `bdc2d68`. `build_tour_prompt(now=...)` kart yaşını verilen `now`dan hesaplar (Rust: `stamp` = Python `now`,
  başlık ve kart yaşı; yoksa `now` = saat).
- Python düzeltildi: `bdc2d68`. İngilizce turda faz satırının tür etiketi `kind:`.
- Python düzeltildi: `453edcad` (TBD#382/1). Otomatik bağlam cevabı (`plan_tick` 1b, `is_context_question`) sahibe ait konu
  geçen soruyu cevaplamaz: `_context_owner_topic` = `OWNER_ONLY_RE`, bağlam ÖLÇÜSÜ olarak geçen "token" ayıklandıktan sonra
  (`_CTX_TOKEN_MEASURE_RE`: büyüklük ekli/binlik ayraçlı sayı + token, "token sayısı/kullanımı/count/usage", "tokens: 200K";
  ayrıca `OWNER_ONLY_RE`nin kendi "bağlam token" istisnası). 1b seçenek, detay, ek ve eski metinlere de bakar. Eski
  `commit|push|...` dışlaması yalnız soru metninde, aynen. Bilinen sınır: "bağlam harcamasın" gibi `\bharca` geçen bağlam sorusu
  da otomatik cevaplanmaz (güvenli yön).
- Python düzeltildi: `40b1229f` (TBD#382/2). `brain_tools_missing_text`: "no tools (calls/use) (are) needed/required/necessary"
  araç eksiği sayılmaz.
- Python düzeltildi: `40b1229f` (TBD#382/3). `upper_tier_approved`: sondaki boşluk ve `.!` birlikte kırpılır ("evet ." onaydır).
- Python düzeltildi: `40b1229f` (TBD#382/4). `plan_deliveries`: `limit <= 0` eylem üretmez, state değişmez.
- Python düzeltildi: `40b1229f` (TBD#382/5). `plan_markers` saati `_now()`dan okur.
- Python düzeltildi: `40b1229f` (TBD#382/6). `steward_ask.owner_class`: `now=0.0` saat okumaz.
- Python düzeltildi: `40b1229f` (TBD#382/7). `review_items`in kendi metinleri (`routine`, `ask`, `blocked`, STEWARD-NEXT çelişkisi)
  panel dili `en` ise İngilizce. `claim_check`ten gelen çelişki metinleri (`web_steward._claim_check_of`,
  `check_note_claims`) hâlâ Türkçe (bu maddenin dışında).
- Python düzeltildi: `57c6de78` (TBD#377/1). `resolve_answer`: "²", "①", "ß" gibi tek karakterlik cevap istisna atmaz, serbest
  metin kalır (casefold ile bir seçeneğe eşitse o seçenek).
- Python düzeltildi: `57c6de78` (TBD#377/2). `add_question_ex`: `CEVAP OTURUM AÇMADI:` kaydı rutin işaretsiz gelse de açık soru
  sınırında başka soruya ek olmaz (sonradan gelen sıradan soru sınır dolunca en yeni açık soruya, bu kayıt olsa da, ek
  olabilir; değiştirilmedi).
- Python düzeltildi: `57c6de78` (TBD#377/3). `mark_notified` / `mark_delivered`: soru yoksa depo yazılmaz (Rust `bool` döner).
- Python düzeltildi: `57c6de78` (TBD#377/4). `upsert_project`: `goal`/`model`/`effort`/`last_directive` metin değilse
  `_BadFieldType` (`ValueError`), kayıt yazılmaz.
- Python düzeltildi: `57c6de78` (TBD#377/5). `is_defer_answer`: "simdi verecegim", "kararlari simdi/sonra verecegim" erteleme.
- Python düzeltildi: `bdc2d68`. `_clip(text, 0)` boş döner (eskiden `text[:-1] + "…"`).

Grup 3 (aynen taşınan):

- `is_open_answer`: baştaki olumlu sözcük deseni olumsuz çekimi de yakalar: "Başlamasın", "başlama", "devam etme",
  "start etme" -> `True` (paused/done proje AÇILIR). "ok, ama bekle" de `True` (baştaki olumlu sözcük kazanır; bu
  belgelenen davranış). Python düzeltildi: `e33208ec` (TBD#387/1, `main`den alındı; Rust `is_open_answer` eşitlendi):
  olumsuzlanmış istek baştaysa açmaz, sonradaysa olumlu sözcük sayılmaz.

Grup 3-4, TBD#387/2-6:

- Python düzeltildi: `ef0e7691` (TBD#387/2). "sıradaki: -", "—", "–", "n/a", "bitti", "done" (noktalama, parantez ya da
  tireli açıklamayla da) iş sayılmaz: `_is_no_work_value` (`next_line`, `next_work_hint`, `marker_next_work`,
  `next_none_stated`in `STEWARD-NEXT` kolu, `note_project_next`). "- testleri koş", "bitti mi bak", "done.md düzenle" iş
  kalır; "bitti, şimdi X" belirsizdir ve iş sayılmaz. Düz "sıradaki: bitti" satırı `_NEXT_NONE_LINE_RE`ye eklenmedi
  ("yok dendi" sayılmaz).
- Python düzeltildi: `ef0e7691` (TBD#387/3). `next_line` yalnız aynı satırı okur; boş "sıradaki:" satırı `(True, "")`.
  Boş satırın ardında metin varsa `idle_finish_marker` bitti DEMEZ (blok biçimli liste olabilir; oturum kapatılmaz).
  `_NEXT_NONE_LINE_RE` hâlâ satır sonunu geçer (iş metni üretmez, dokunulmadı).
- Python düzeltildi: `ef0e7691` (TBD#387/4). `explain_idle` `idle_wait` ayrıntısı İngilizcede "min", `daily_summary` skip
  oranı "75%"; `dry_report_text(rep, hours, lang)` panel dilini izler (CLI `dry-report` ve `maybe_dry_ask` soru metni ile
  seçenekleri dahil).
- Python düzeltildi: `ef0e7691` (TBD#387/5). `loop_guard` `pause_h` yukarı yuvarlanır (15 ve 45 dk -> 1).
- Python düzeltildi: `ef0e7691` (TBD#387/6). `_ask_gate_lines`: `applied` olan kayıt gölge sayılmaz. `web_steward`
  `_brain_ask_answer` hem `applied` hem `mode="shadow"` kayıt ÜRETMİYOR (kod okundu: `shadow` kipi her zaman
  `applied=False` yazar); düzeltme yalnız savunmacı.

Grup 5 (aynen taşındı):

- Blueprint'siz türetilmiş adlı oturum (`ncs20261019`) projesini "çalışıyor" saydırmaz: `running_projects`, `_mine` ve
  `pick_delivery_view` `v.project` (blueprint ya da TAM ad) ile bakar, `_sibling_running` ise önek kuralıyla. Sonuç: aynı
  tick'te o oturuma devir giderken projeye `answer → start` / `due` başlatması da üretilir (altın kayıtta tick 0 `ncs`,
  tick 6 `wifi5gppr`); cevap da o oturuma iletilmez. Üretimde instance satırları hep blueprint taşıyorsa oluşmaz
  (doğrulanmadı).
- Ad hoc (kayıtsız proje) cevap iletimi `subagent_active`e bakmaz; kayıtlı proje yolu alt ajan çalışırken iletmez.
- "yalnız TBD kaldı" sorusunun metnindeki sayı için `open_tbd` ikinci kez çağrılır (iki çağrı farklı dönerse metin
  koşulla tutarsız olabilir).

Grup 7 (Python hata adayları; "Python düzeltildi" işaretsiz olanlar aynen taşındı):

- `apply_review_where_answer`: proje silinmişse "cevap kayıtta kalır" yorumuna karşın `upsert_project` projeyi
  YENİDEN OLUŞTURUR (yeni kayıt, `review_where` yazılmış; `review_where_failed` olayı yok). 112 vakanın 22'si
  (`fixtures/io/apply_review_where_answer.json.gz`, `before.projects` boş). Yalnız geçersiz ad (ör. "Bad Name!") hata verir.
- Python düzeltildi: `c5cdcb90`. `dry_report`: bozuk satır (geçersiz UTF-8/JSON/`ts`, sözlük olmayan) atlanır; sayıya
  çevrilemeyen `chars` 0 sayılır, satırın kalanı sayılır (`_count_or_zero`). Eskiden tek bozuk satır tüm raporu düşürüyordu.
- Python düzeltildi: `ec77f6df`. `summary_text`: `log_entries_for_date` (dolayısıyla `missed_summary_dates`) geçersiz
  UTF-8 ve sözlük olmayan kaydı atlar; yalnız bozuk kaydı olan gün özetlenmez. `daily_summary` sözlük olmayan kaydı atlar,
  sayıya çevrilemeyen `n`/`manual`/`errors`/`pending_items` 0 sayılır, liste olmayan `review_store_held.files` boş sayılır.
- Python düzeltildi: `2181415d`. `compact_log`: geçersiz UTF-8 günlükte dosyaya dokunmaz, 0 döner.
- `compact_log`: `NaN`/`Infinity` içeren tick satırını Python katlar (Rust katlamaz, aşağıda).

Rust'ta kaçınılmaz farklar (tipli arayüz):

- Grup 7: günlük satırları `serde_json` ile çözülür: `NaN`/`Infinity`/`-Infinity` sabiti ya da eşsiz `\ud800` kaçışı içeren
  satır Rust'ta bozuk sayılır (Python çözer): `compact_log` onu katlamaz ve yerinde bırakır, `log_entries_for_date` atlar
  (`iocore` testlerinde "nan" vakası bu farkı açıkça sınar). i64'e sığmayan tek sayı Rust'ta 0 sayılır, `chars`/tick toplamı i64 sınırında doyar (Python sınırsız).
  `mktime_iso_seconds` yaz saati boşluğundaki yerel saatte `None` döner (Python bir değer üretir); yalnız UTC sınandı.
  `transfer_project` hataları `TransferError::{Value, Reviewer}` (ileti Python'la aynı); `apply_review_where_answer`
  `upsert_project` hatasını Python `str(e)` biçimiyle `failed`e yazar. Geçersiz UTF-8 `git` çıktısı
  çağıranın sorunudur: `&str` alınır; günlük okuyucuları (`log_entries_for_date`, `dry_report`, `compact_log`) ham bayt alır.

- Grup 5: `plan_tick` bozuk tipli `state` alanında `BadValue` (Python çoğunlukla `TypeError`/`ValueError`;
  `pause_close` dizge ise `AttributeError`). Python'dan farklı: `last_directive_at`/`reviewed_at` `review_items`e
  verilirken tümü sayıya çevrilir (yalnız sayı/bool); Python yalnız ilgili görünümün `max(...)`ında düşerdi, Rust'ta
  herhangi bir bozuk değer tüm tick'i düşürür. `done_pending` değeri liste/sözlükse hata, başka dizge olmayan değer
  "kayıtlı proje değil" (Python `in` ile aynı). `todo_sha` dizge olmayan dolu dönüşü çağıran `str()` eder.

- Grup 4: `observe_filter` bozuk tipli `observed` / `blocked_tours` / tur maddesinde `BadValue` döner (Python
  istisna; sözlük olmayan tur maddesinin `AttributeError`ı dahil). `dry_report_text` / `dry_ask_due` sayı beklenen
  alanda dizge görürse `BadValue` döner (sayısal olmayan `count`/`first` için Python da hata verir). `dry_report_text`
  `hours`u `f64` alır. `daily_summary`de kayıtlar sözlüktür.

- Grup 3: bozuk tipli `state` bölümü/kaydında `BadValue` (`loop_guard`, `loop_paused`, `check_outcomes`,
  `api_error_brief`, `plan_api_recovery`, `plan_ucli_idle`, `plan_claude_idle`, `explain_idle`). `plan_claude_idle`
  `ho_pending` sözlük ister (Python `in` listeyi de kabul ederdi). `plan_api_recovery` `st_err` sözlük alır. Python'un
  `try` ile yuttuğu geri çağrı istisnaları `None` dönüşüyle ifade edilir. `explain_idle_all` Python gibi tek projenin
  hatasında o projeyi atlar; bozuk `project_next` tüm çağrıyı düşürür. Zaman damgaları (`loop_guard`,
  `brain_stopped` ayrıntısı) sürecin `TZ`sine uyar.

- `identity::from_dict`: Python `_from_dict` yanlış tipli alanı olduğu gibi saklar; Rust `BadType` hatası döner (`null`, `3.0` -> tamsayı
  dahil). Yükleyiciyi yazan katman buna göre davranmalı.
- `lang_fix_action`: `state.lang_fix_at` sözlük olmayan dolu değerse hata (Python `dict()` ikili listesini kabul ederdi).
- Grup 2: bozuk tipli `state`/`sd`/`card` alanında `BadValue` (`plan_shutdown`, `shutdown_note_result`,
  `request_pause_close`, `plan_deliveries`, `plan_markers`, `note_project_next`, `start_decision_event`, `tour_eligible`,
  `review_items`, `job_request_gate`, `generic_backlog`). Python'dan farklı: `plan_shutdown` `items` sözlük değilse hemen
  hata; `dict()`in ikili listesi kabul etmesi taklit edilmez; sözlük olması beklenen yerde yanlış tip hep hatadır.
  `owner_class`/`blocked_reason` `now`u zorunlu alır (0.0 saat okumaz). `owned_evidence` yaz saati boşluğundaki damgayı
  bir saat sonrasından hesaplar (`mktime` platforma bağlı; TZ=UTC/İstanbul'da oluşmaz). Desen araması hata verirse
  (geri izleme sınırı) kapılar KAPALI yöne düşer: `owner_only` doğru, bağlam sorusu otomatik cevaplanmaz, DONE "bitti"
  sayılmaz, soru sahipte kalır.
- Hız: `pyc::py_regex`in `\b` çevirisi `OWNER_ONLY_RE` gibi uzun desende yavaştır (debug derlemede 73 bin karakterde
  yaklaşık 3,6 sn; release ölçülmedi). `backtrack_limit` 2^28'e çıkarıldı (varsayılan 1e6 uzun metinde aşılıyordu).
- `marker_texts` yalnız `Markers` alır (Python'un sözlük öğeli girdi dalı `scan_markers` çıktısında oluşmaz).
- Kartlar (`cards`): ham kart tipli `RawCard`dır; bozuk tipli kart/tur maddesi/`state` alanında (Python istisna fırlatır)
  `cards::BadValue` döner (`brain_pause_verdict`, `card_refresh_reason`, `card_lines`, `build_tour_prompt`, `mark_ask_seen`).
- `parse_card_json`: `serde_json` Python `json.loads`tan dardır: `NaN`/`Infinity`, eşsiz `\ud800` kaçışı ve 128'den derin iç içe
  yapı `None` verir (Python ayrıştırır); i64/u64 dışı tamsayılar ve `-0` kayan sayı olarak yazılır.
- `build_directive` `paths` yerine kimliğin soru listesini alır; `recent_answers`/`undelivered_answers`ın süzme kısmı
  `prompts` içinde (depo okuma çağıranda). Kayıtlı vektörlerde "Önceki cevaplarım" bloğu olan kayıtlarda depo beklenen metinden
  kurulur; süzme, sıralama ve kırpma `fixtures/hand` ile gerçek depoya karşı sınanır.
- `note_claims`: üretilen regex'lerde `\s` U+001C..U+001F'i saymaz, `\b` birleşen işaretleri sözcük sayar (Python tersi).
- Grup 1: `upsert_project` yanlış tipli metin alanında iki taraf da reddeder; sayı alanında (`last_visit`, `updated_at`)
  yalnız Rust `BadType` döner (Python saklar), i64 dışı tamsayı alanı yok sayılır (Python `priority`yi 5'e kırpardı); `os.path.expanduser` çağırandan
  (`UpsertContext::expanduser`); `log_dedup` içerik özetini kendi kanonik biçiminden alır (özet bellek içidir, dışarı çıkmaz);
  `casefold`/`isdigit` tablosu kaydın Python sürümünden (3.10, Unicode 13), diğer karakter sınıfları Rust'ın daha yeni
  Unicode'undan; 4300 haneden uzun sayı cevabında Python `int` istisnası taklit edilmez.
- `serde_json/preserve_order` cargo birleştirmesiyle tüm çalışma alanında açılır; `cops-parity` `canonical` bu yüzden nesne
  anahtarlarını sıralar (27 Kas: birleşik ağaçta `cargo test --workspace` 494/0, clippy temiz).
- `fixtures/hand` (`python3 -I parity/hand_cases.py`): kaydın kapsamadığı dallar için elle yazılmış girdiler, beklenen değer Python'dan.

## Eşleme tablosu

<!-- MAP:BEGIN (parity/map.py üretir) -->

### Python öğeleri (622 satır)

| Python adı (dosya:satır) | Rust karşılığı | parite testi | durum |
|---|---|---|---|
| `STEWARD_DIR` (steward.py:51) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `PROJECTS_JSON` (steward.py:52) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `IDEAS_JSON` (steward.py:53) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `QUESTIONS_JSON` (steward.py:54) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `STATE_JSON` (steward.py:55) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `LOG_JSONL` (steward.py:56) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `WORKSPACE_DIR` (steward.py:57) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `BUNDLED_PERSONA` (steward.py:58) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `StewardPaths` (steward.py:63) | `identity::StewardPaths` | identity::paths_layout_and_errors | tamam |
| `_SID_RE` (steward.py:85) | `consts_gen::P_SID_RE` | generated::generated_files_are_current | tamam |
| `paths_for` (steward.py:88) | `identity::paths_for` | identity::paths_for_vectors, identity::paths_layout_and_errors | tamam |
| `paths_for._rv` (steward.py:95) | `identity::paths_for (içinde)` | identity::paths_for_vectors, identity::paths_layout_and_errors | tamam |
| `_pp` (steward.py:113) | `identity::pp` | identity::p_pp | tamam |
| `CARD_DOCS` (steward.py:116) | `consts_gen::CARD_DOCS` | generated::generated_files_are_current | tamam |
| `CARD_DOC_CHARS` (steward.py:117) | `consts_gen::CARD_DOC_CHARS` | generated::generated_files_are_current | tamam |
| `CARD_LIST_ITEMS` (steward.py:118) | `consts_gen::CARD_LIST_ITEMS` | generated::generated_files_are_current | tamam |
| `CARD_TEXT_CHARS` (steward.py:119) | `consts_gen::CARD_TEXT_CHARS` | generated::generated_files_are_current | tamam |
| `PHASES` (steward.py:121) | `consts_gen::PHASES` | generated::generated_files_are_current | tamam |
| `KINDS` (steward.py:122) | `consts_gen::KINDS` | generated::generated_files_are_current | tamam |
| `ACTIVE_PHASES` (steward.py:123) | `consts_gen::ACTIVE_PHASES` | generated::generated_files_are_current | tamam |
| `MODES` (steward.py:126) | `consts_gen::MODES` | generated::generated_files_are_current | tamam |
| `SUBAGENT_QUIET_SECONDS` (steward.py:129) | `consts_gen::SUBAGENT_QUIET_SECONDS` | generated::generated_files_are_current | tamam |
| `OBSERVE_SKIPPED` (steward.py:130) | `consts_gen::OBSERVE_SKIPPED` | generated::generated_files_are_current | tamam |
| `OBSERVE_DEDUP_SECONDS` (steward.py:131) | `consts_gen::OBSERVE_DEDUP_SECONDS` | generated::generated_files_are_current | tamam |
| `MARK_END` (steward.py:136) | `consts_gen::MARK_END` | generated::generated_files_are_current | tamam |
| `MARK_ASK` (steward.py:137) | `consts_gen::MARK_ASK` | generated::generated_files_are_current | tamam |
| `MARK_IDEA` (steward.py:138) | `consts_gen::MARK_IDEA` | generated::generated_files_are_current | tamam |
| `MARK_DETAIL` (steward.py:139) | `consts_gen::MARK_DETAIL` | generated::generated_files_are_current | tamam |
| `MARK_ROUTINE` (steward.py:140) | `consts_gen::MARK_ROUTINE` | generated::generated_files_are_current | tamam |
| `MARK_BLOCKED` (steward.py:141) | `consts_gen::MARK_BLOCKED` | generated::generated_files_are_current | tamam |
| `MARK_LESSON` (steward.py:142) | `consts_gen::MARK_LESSON` | generated::generated_files_are_current | tamam |
| `MARK_NEXT` (steward.py:143) | `consts_gen::MARK_NEXT` | generated::generated_files_are_current | tamam |
| `MARK_JOB` (steward.py:144) | `consts_gen::MARK_JOB` | generated::generated_files_are_current | tamam |
| `JOB_REQUEST_PREFIX` (steward.py:145) | `consts_gen::JOB_REQUEST_PREFIX` | generated::generated_files_are_current | tamam |
| `MARK_PLAN_READY` (steward.py:146) | `consts_gen::MARK_PLAN_READY` | generated::generated_files_are_current | tamam |
| `MARK_DONE` (steward.py:147) | `consts_gen::MARK_DONE` | generated::generated_files_are_current | tamam |
| `MARK_DONE_CONFIRMED` (steward.py:148) | `consts_gen::MARK_DONE_CONFIRMED` | generated::generated_files_are_current | tamam |
| `DONE_CONFIRM_TTL` (steward.py:149) | `consts_gen::DONE_CONFIRM_TTL` | generated::generated_files_are_current | tamam |
| `_CONFIRM_HASH_RE` (steward.py:150) | `consts_gen::P_CONFIRM_HASH_RE` | generated::generated_files_are_current | tamam |
| `_CONFIRM_ZERO_RE` (steward.py:151) | `consts_gen::P_CONFIRM_ZERO_RE` | generated::generated_files_are_current | tamam |
| `_CONFIRM_COLON_RE` (steward.py:152) | `consts_gen::P_CONFIRM_COLON_RE` | generated::generated_files_are_current | tamam |
| `_CONFIRM_LEAD_HASH_RE` (steward.py:153) | `consts_gen::P_CONFIRM_LEAD_HASH_RE` | generated::generated_files_are_current | tamam |
| `_CONFIRM_DENIAL_RE` (steward.py:155) | `consts_gen::P_CONFIRM_DENIAL_RE` | generated::generated_files_are_current | tamam |
| `NO_DONE_TAG` (steward.py:158) | `consts_gen::NO_DONE_TAG` | generated::generated_files_are_current | tamam |
| `READY_FOR_HANDOVER` (steward.py:159) | `consts_gen::READY_FOR_HANDOVER` | generated::generated_files_are_current | tamam |
| `_NAME_RE` (steward.py:163) | `consts_gen::P_NAME_RE` | generated::generated_files_are_current | tamam |
| `_MAX_QUESTION_CHARS` (steward.py:164) | `consts_gen::P_MAX_QUESTION_CHARS` | generated::generated_files_are_current | tamam |
| `QUESTION_MAX_OPTIONS` (steward.py:165) | `consts_gen::QUESTION_MAX_OPTIONS` | generated::generated_files_are_current | tamam |
| `_MAX_OPTION_CHARS` (steward.py:166) | `consts_gen::P_MAX_OPTION_CHARS` | generated::generated_files_are_current | tamam |
| `_MAX_IDEA_CHARS` (steward.py:167) | `consts_gen::P_MAX_IDEA_CHARS` | generated::generated_files_are_current | tamam |
| `_MAX_NOTE_CHARS` (steward.py:168) | `consts_gen::P_MAX_NOTE_CHARS` | generated::generated_files_are_current | tamam |
| `Project` (steward.py:174) | `types::Project` | generated::generated_files_are_current | tamam |
| `_BOOL_WORDS` (steward.py:195) | `consts_gen::P_BOOL_WORDS` | generated::generated_files_are_current | tamam |
| `coerce_bool` (steward.py:198) | `identity::coerce_bool` | identity::coerce_bool_vectors | tamam |
| `normalize_host` (steward.py:209) | `identity::normalize_host` | identity::normalize_host_edges, identity::normalize_host_vectors | tamam |
| `Idea` (steward.py:216) | `types::Idea` | generated::generated_files_are_current | tamam |
| `Question` (steward.py:228) | `types::Question` | generated::generated_files_are_current | tamam |
| `SessionView` (steward.py:253) | `types::SessionView` | generated::generated_files_are_current | tamam |
| `SessionView.project` (steward.py:285) | `types::SessionView::project` | basics::session_view_project | tamam |
| `Action` (steward.py:290) | `types::Action` | generated::generated_files_are_current | tamam |
| `Config` (steward.py:301) | `types::Config` | generated::generated_files_are_current | tamam |
| `MACHINE_KEYS` (steward.py:429) | `consts_gen::MACHINE_KEYS` | generated::generated_files_are_current | tamam |
| `STEWARD_ID_RE` (steward.py:433) | `consts_gen::STEWARD_ID_RE` | generated::generated_files_are_current | tamam |
| `ROLES` (steward.py:434) | `consts_gen::ROLES` | generated::generated_files_are_current | tamam |
| `RESERVED_IDS` (steward.py:435) | `consts_gen::RESERVED_IDS` | generated::generated_files_are_current | tamam |
| `BRAIN_PREFIX` (steward.py:436) | `consts_gen::BRAIN_PREFIX` | generated::generated_files_are_current | tamam |
| `valid_custom_id` (steward.py:439) | `identity::valid_custom_id` | identity::name_rules_edges, identity::valid_custom_id_vectors | tamam |
| `valid_steward_id` (steward.py:445) | `identity::valid_steward_id` | identity::name_rules_edges, identity::valid_steward_id_vectors | tamam |
| `ReviewerRefused` (steward.py:450) | `identity::ReviewerRefused` | identity::error_messages | tamam |
| `reviewer_ids` (steward.py:454) | `identity::reviewer_ids` | identity::reviewers_from_settings | tamam |
| `is_reviewer` (steward.py:466) | `identity::is_reviewer` | identity::reviewers_from_settings | tamam |
| `brain_name_for` (steward.py:472) | `identity::brain_name_for` | identity::brain_name_for_vectors | tamam |
| `steward_title` (steward.py:477) | `identity::steward_title` | identity::steward_title_vectors | tamam |
| `steward_badge` (steward.py:485) | `identity::steward_badge` | identity::badge_edges, identity::steward_badge_vectors | tamam |
| `_now` (steward.py:505) | - | - | kapsam dışı: G/Ç (saat/rastgele kimlik): crate saat ve kimliği parametre alır; T10 uygulama katmanı |
| `_new_id` (steward.py:509) | - | - | kapsam dışı: G/Ç (saat/rastgele kimlik): crate saat ve kimliği parametre alır; T10 uygulama katmanı |
| `valid_name` (steward.py:513) | `identity::valid_name` | identity::name_rules_edges, identity::valid_name_vectors | tamam |
| `_corrupt_backup` (steward.py:519) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `_load_json` (steward.py:532) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `_save_json` (steward.py:546) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `LOCK_TIMEOUT` (steward.py:557) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `_LOCK_POLL` (steward.py:558) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `_HELD` (steward.py:559) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `LockTimeout` (steward.py:562) | `identity::LockTimeout` | identity::error_messages | tamam |
| `OwnedElsewhere` (steward.py:566) | `identity::OwnedElsewhere` | identity::error_messages | tamam |
| `OwnedElsewhere.__init__` (steward.py:568) | `identity::OwnedElsewhere::new` | identity::error_messages | tamam |
| `_flock` (steward.py:575) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `steward_lock` (steward.py:610) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `ownership_lock` (steward.py:615) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `project_owner` (steward.py:621) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `_OWN_CACHE` (steward.py:642) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `ReservedName` (steward.py:645) | `identity::ReservedName` | identity::error_messages | tamam |
| `ReservedName.__init__` (steward.py:647) | `identity::ReservedName::new` | identity::error_messages | tamam |
| `services_path` (steward.py:653) | `identity::services_path` | identity::services_path_vectors | tamam |
| `discover_steward_ids` (steward.py:658) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `_project_meta` (steward.py:669) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `_project_names` (steward.py:688) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `build_ownership_index` (steward.py:692) | `identity::build_ownership_index` | identity::build_ownership_index_vectors, identity::ownership_index_edges_keep_order | tamam |
| `ownership_index` (steward.py:715) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `reserved_reason` (steward.py:728) | `identity::reserved_reason` | identity::reserved_reason_edges, identity::reserved_reason_vectors | tamam |
| `_from_dict` (steward.py:741) | `identity::from_dict` | identity::from_dict_drops_unknown_and_requires | tamam |
| `load_projects` (steward.py:746) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `save_projects` (steward.py:763) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `HostChangeRefused` (steward.py:768) | `store::HostChangeRefused` | store::error_messages | tamam |
| `HO_OWNER_MARGIN_SECONDS` (steward.py:774) | `consts_gen::HO_OWNER_MARGIN_SECONDS` | generated::generated_files_are_current | tamam |
| `_HOST_STATE_KEYS` (steward.py:775) | `consts_gen::P_HOST_STATE_KEYS` | generated::generated_files_are_current | tamam |
| `_clear_project_state` (steward.py:778) | `store::clear_project_state` | store::p_clear_project_state | tamam |
| `_PROJECT_TEXT_FIELDS` (steward.py:797) | `consts_gen::P_PROJECT_TEXT_FIELDS` | generated::generated_files_are_current | tamam |
| `_BadFieldType` (steward.py:800) | `store::UpsertError` | store::wrong_field_type_is_rejected_without_changes | tamam |
| `_BadFieldType.__init__` (steward.py:802) | `store::fmt::fmt` | store::wrong_field_type_is_rejected_without_changes | tamam |
| `upsert_project` (steward.py:806) | `store::upsert_project` | store::upsert_project_vectors, store::wrong_field_type_is_rejected_without_changes | tamam |
| `_drop_no_work_record` (steward.py:889) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `auto_remove_labels` (steward.py:902) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `remove_project` (steward.py:916) | - | - | kapsam dışı: G/Ç sarmalayıcı (depodan okuyup yazan işlem): T10 uygulama katmanı |
| `transfer_project` (steward.py:926) | `store::transfer_project` | iocore::transfer_project_io_cases | tamam |
| `load_ideas` (steward.py:989) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `save_ideas` (steward.py:994) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `add_idea` (steward.py:999) | `store::add_idea` | store::add_idea_vectors | tamam |
| `update_idea` (steward.py:1011) | `store::update_idea` | store::update_idea_vectors | tamam |
| `record_idea_export` (steward.py:1028) | `store::record_idea_export` | store::record_idea_export_vectors | tamam |
| `load_questions` (steward.py:1041) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `save_questions` (steward.py:1046) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `CRED_MASK` (steward.py:1055) | `consts_gen::CRED_MASK` | generated::generated_files_are_current | tamam |
| `_CRED_KEY_RE` (steward.py:1056) | `consts_gen::P_CRED_KEY_RE` | generated::generated_files_are_current | tamam |
| `_CRED_PWD_RE` (steward.py:1058) | `consts_gen::P_CRED_PWD_RE` | generated::generated_files_are_current | tamam |
| `_CRED_VALUE_RE` (steward.py:1059) | `consts_gen::P_CRED_VALUE_RE` | generated::generated_files_are_current | tamam |
| `_CRED_SAME_MARK` (steward.py:1060) | `consts_gen::P_CRED_SAME_MARK` | generated::generated_files_are_current | tamam |
| `_CRED_SYMBOLS` (steward.py:1061) | `consts_gen::P_CRED_SYMBOLS` | generated::generated_files_are_current | tamam |
| `_secret_like` (steward.py:1064) | `mask::secret_like` | questions::secret_like_vectors | tamam |
| `_mask_credentials` (steward.py:1073) | `mask::mask_credentials` | questions::mask_credentials_vectors | tamam |
| `normalize_options` (steward.py:1108) | `questions::normalize_options` | questions::normalize_options_vectors | tamam |
| `resolve_answer` (steward.py:1127) | `questions::resolve_answer` | questions::resolve_answer_vectors | tamam |
| `DEFER_SECONDS` (steward.py:1143) | `consts_gen::DEFER_SECONDS` | generated::generated_files_are_current | tamam |
| `_DEFER_ANSWER_RE` (steward.py:1144) | `consts_gen::P_DEFER_ANSWER_RE` | generated::generated_files_are_current | tamam |
| `is_defer_answer` (steward.py:1150) | `questions::is_defer_answer` | questions::is_defer_answer_vectors | tamam |
| `REASK_WINDOW_SECONDS` (steward.py:1156) | `consts_gen::REASK_WINDOW_SECONDS` | generated::generated_files_are_current | tamam |
| `REASK_MIN_SIMILARITY` (steward.py:1157) | `consts_gen::REASK_MIN_SIMILARITY` | generated::generated_files_are_current | tamam |
| `TOUR_INLINE_MAX_CHARS` (steward.py:1158) | `consts_gen::TOUR_INLINE_MAX_CHARS` | generated::generated_files_are_current | tamam |
| `TOUR_FILES_KEEP` (steward.py:1159) | `consts_gen::TOUR_FILES_KEEP` | generated::generated_files_are_current | tamam |
| `TOUR_MAX_ITEMS` (steward.py:1160) | `consts_gen::TOUR_MAX_ITEMS` | generated::generated_files_are_current | tamam |
| `TOUR_MAX_QUESTION_ITEMS` (steward.py:1161) | `consts_gen::TOUR_MAX_QUESTION_ITEMS` | generated::generated_files_are_current | tamam |
| `ASK_ITEM_CHARS` (steward.py:1162) | `consts_gen::ASK_ITEM_CHARS` | generated::generated_files_are_current | tamam |
| `BRAIN_ASK_PREFIX` (steward.py:1163) | `consts_gen::BRAIN_ASK_PREFIX` | generated::generated_files_are_current | tamam |
| `BLOCKED_ESCALATE_SECONDS` (steward.py:1164) | `consts_gen::BLOCKED_ESCALATE_SECONDS` | generated::generated_files_are_current | tamam |
| `BLOCKED_TEXT_PREFIX` (steward.py:1165) | `consts_gen::BLOCKED_TEXT_PREFIX` | generated::generated_files_are_current | tamam |
| `OWNER_ONLY_TOPICS_TR` (steward.py:1167) | `consts_gen::OWNER_ONLY_TOPICS_TR` | generated::generated_files_are_current | tamam |
| `OWNER_ONLY_TOPICS_EN` (steward.py:1168) | `consts_gen::OWNER_ONLY_TOPICS_EN` | generated::generated_files_are_current | tamam |
| `ROUTINE_ESCALATE_SECONDS` (steward.py:1169) | `consts_gen::ROUTINE_ESCALATE_SECONDS` | generated::generated_files_are_current | tamam |
| `REASK_MAX_REPEATS` (steward.py:1170) | `consts_gen::REASK_MAX_REPEATS` | generated::generated_files_are_current | tamam |
| `_WORD_RE` (steward.py:1171) | `consts_gen::P_WORD_RE` | generated::generated_files_are_current | tamam |
| `_words` (steward.py:1174) | `questions::words` | questions::p_words | tamam |
| `_SALIENT_RE` (steward.py:1178) | `consts_gen::P_SALIENT_RE` | generated::generated_files_are_current | tamam |
| `SALIENT_MIN_TOKENS` (steward.py:1179) | `consts_gen::SALIENT_MIN_TOKENS` | generated::generated_files_are_current | tamam |
| `_salient` (steward.py:1182) | `questions::salient` | questions::p_salient | tamam |
| `_TOPIC_BT_RE` (steward.py:1190) | `consts_gen::P_TOPIC_BT_RE` | generated::generated_files_are_current | tamam |
| `_TOPIC_CODE_RE` (steward.py:1191) | `consts_gen::P_TOPIC_CODE_RE` | generated::generated_files_are_current | tamam |
| `_TOPIC_CAP_RE` (steward.py:1192) | `consts_gen::P_TOPIC_CAP_RE` | generated::generated_files_are_current | tamam |
| `_TOPIC_CAP_STOP` (steward.py:1193) | `consts_gen::P_TOPIC_CAP_STOP` | generated::generated_files_are_current | tamam |
| `TOPIC_MIN_OVERLAP` (steward.py:1195) | `consts_gen::TOPIC_MIN_OVERLAP` | generated::generated_files_are_current | tamam |
| `TOPIC_PREV_KEEP` (steward.py:1196) | `consts_gen::TOPIC_PREV_KEEP` | generated::generated_files_are_current | tamam |
| `MAX_OPEN_QUESTIONS_PER_PROJECT` (steward.py:1197) | `consts_gen::MAX_OPEN_QUESTIONS_PER_PROJECT` | generated::generated_files_are_current | tamam |
| `EXTRA_TEXTS_KEEP` (steward.py:1198) | `consts_gen::EXTRA_TEXTS_KEEP` | generated::generated_files_are_current | tamam |
| `_BARE_CHOICE_RE` (steward.py:1199) | `consts_gen::P_BARE_CHOICE_RE` | generated::generated_files_are_current | tamam |
| `TOPIC_OPEN_WINDOW_SECONDS` (steward.py:1200) | `consts_gen::TOPIC_OPEN_WINDOW_SECONDS` | generated::generated_files_are_current | tamam |
| `TOPIC_HOLD_WINDOW_SECONDS` (steward.py:1201) | `consts_gen::TOPIC_HOLD_WINDOW_SECONDS` | generated::generated_files_are_current | tamam |
| `HOLD_ANSWER_RE` (steward.py:1203) | `consts_gen::HOLD_ANSWER_RE` | generated::generated_files_are_current | tamam |
| `topic_tokens` (steward.py:1207) | `questions::topic_tokens` | questions::topic_tokens_vectors | tamam |
| `_strong_topic` (steward.py:1222) | `questions::strong_topic` | questions::p_strong_topic | tamam |
| `topic_match` (steward.py:1226) | `questions::topic_match` | questions::topic_match_vectors | tamam |
| `SIMILAR_MIN_SCORE` (steward.py:1240) | `consts_gen::SIMILAR_MIN_SCORE` | generated::generated_files_are_current | tamam |
| `similar_answers` (steward.py:1243) | `questions::similar_answers` | questions::similar_answers_vectors | tamam |
| `find_answered_duplicate` (steward.py:1270) | `questions::find_answered_duplicate` | questions::find_answered_duplicate_vectors | tamam |
| `OPEN_MERGE_WINDOW_SECONDS` (steward.py:1299) | `consts_gen::OPEN_MERGE_WINDOW_SECONDS` | generated::generated_files_are_current | tamam |
| `OPEN_MERGE_MIN_WORDS` (steward.py:1300) | `consts_gen::OPEN_MERGE_MIN_WORDS` | generated::generated_files_are_current | tamam |
| `find_open_similar` (steward.py:1303) | `questions::find_open_similar` | questions::find_open_similar_vectors | tamam |
| `find_open_topic` (steward.py:1328) | `questions::find_open_topic` | questions::find_open_topic_vectors | tamam |
| `_PAUSED_SWEEP_RE` (steward.py:1347) | `consts_gen::P_PAUSED_SWEEP_RE` | generated::generated_files_are_current | tamam |
| `_COUNT_RE` (steward.py:1349) | `consts_gen::P_COUNT_RE` | generated::generated_files_are_current | tamam |
| `SAME_SENTENCE_MIN_SIMILARITY` (steward.py:1350) | `consts_gen::SAME_SENTENCE_MIN_SIMILARITY` | generated::generated_files_are_current | tamam |
| `paused_sweep_text` (steward.py:1353) | `questions::paused_sweep_text` | questions::paused_sweep_text_vectors | tamam |
| `paused_sweep_muted` (steward.py:1357) | `questions::paused_sweep_muted` | questions::paused_sweep_muted_vectors | tamam |
| `_question_sentences` (steward.py:1369) | `questions::question_sentences` | questions::p_question_sentences | tamam |
| `find_open_same_ask` (steward.py:1380) | `questions::find_open_same_ask` | questions::find_open_same_ask_vectors | tamam |
| `find_answered_hold` (steward.py:1407) | `questions::find_answered_hold` | questions::find_answered_hold_vectors | tamam |
| `recent_answers` (steward.py:1429) | `questions::recent_answers` | questions::recent_answers_vectors | tamam |
| `_unique_question_key` (steward.py:1438) | - | - | kapsam dışı: G/Ç (saat/rastgele kimlik): crate saat ve kimliği parametre alır; T10 uygulama katmanı |
| `_MAX_DETAIL_CHARS` (steward.py:1451) | `consts_gen::P_MAX_DETAIL_CHARS` | generated::generated_files_are_current | tamam |
| `TBD_FILE_SOURCE` (steward.py:1452) | `consts_gen::TBD_FILE_SOURCE` | generated::generated_files_are_current | tamam |
| `add_question_ex` (steward.py:1455) | `store::add_question_ex` | store::add_question_ex_vectors | tamam |
| `set_question_detail` (steward.py:1535) | `store::set_question_detail` | store::set_question_detail_vectors | tamam |
| `add_question` (steward.py:1550) | `store::add_question` | store::add_question_vectors | tamam |
| `ANSWERED_BY` (steward.py:1556) | `consts_gen::ANSWERED_BY` | generated::generated_files_are_current | tamam |
| `ON_BEHALF_PREFIX` (steward.py:1557) | `consts_gen::ON_BEHALF_PREFIX` | generated::generated_files_are_current | tamam |
| `answer_question` (steward.py:1560) | `store::answer_question` | store::answer_question_vectors | tamam |
| `set_answered_by` (steward.py:1604) | `store::set_answered_by` | store::set_answered_by_vectors | tamam |
| `apply_review_where_answer` (steward.py:1620) | `store::apply_review_where_answer` | iocore::apply_review_where_answer_io_cases | tamam |
| `find_question` (steward.py:1642) | `questions::find_question` | questions::find_question_vectors | tamam |
| `mark_notified` (steward.py:1646) | `store::mark_notified` | store::mark_notified_vectors | tamam |
| `question_link` (steward.py:1656) | `notify::question_link` | notify::question_link_vectors | tamam |
| `ask_hint` (steward.py:1665) | `notify::ask_hint` | notify::ask_hint_vectors | tamam |
| `ask_prefix` (steward.py:1670) | `notify::ask_prefix` | notify::ask_prefix_vectors | tamam |
| `PENDING_DIGEST_HOURS` (steward.py:1678) | `consts_gen::PENDING_DIGEST_HOURS` | generated::generated_files_are_current | tamam |
| `pending_digest_slot` (steward.py:1681) | `notify::pending_digest_slot` | notify::pending_digest_slot_vectors | tamam |
| `pending_digest_text` (steward.py:1688) | `notify::pending_digest_text` | notify::pending_digest_text_vectors | tamam |
| `question_notification` (steward.py:1708) | `notify::question_notification` | notify::question_notification_vectors | tamam |
| `_QPAGE_TXT` (steward.py:1719) | `consts_gen::P_QPAGE_TXT` | generated::generated_files_are_current | tamam |
| `_QPAGE_CSS` (steward.py:1732) | `consts_gen::P_QPAGE_CSS` | generated::generated_files_are_current | tamam |
| `question_page_html` (steward.py:1748) | `notify::question_page_html` | notify::question_page_html_vectors | tamam |
| `escalate_routine` (steward.py:1792) | `store::escalate_routine` | store::escalate_routine_vectors | tamam |
| `mark_delivered` (steward.py:1806) | `store::mark_delivered` | store::mark_delivered_vectors | tamam |
| `_TBD_ID_RE` (steward.py:1816) | `consts_gen::P_TBD_ID_RE` | generated::generated_files_are_current | tamam |
| `_ITEM_START_RE` (steward.py:1817) | `consts_gen::P_ITEM_START_RE` | generated::generated_files_are_current | tamam |
| `_TBD_HEAD_RE` (steward.py:1820) | `consts_gen::P_TBD_HEAD_RE` | generated::generated_files_are_current | tamam |
| `TBD_UNLINKED_ANSWERS_HEADING` (steward.py:1821) | `consts_gen::TBD_UNLINKED_ANSWERS_HEADING` | generated::generated_files_are_current | tamam |
| `_tbd_section_end` (steward.py:1824) | `inserts::tbd_section_end` | inserts::p_tbd_section_end | tamam |
| `tbd_insert_answer` (steward.py:1838) | `inserts::tbd_insert_answer` | inserts::tbd_insert_answer_vectors | tamam |
| `tbd_insert_answer.under` (steward.py:1849) | `inserts::tbd_insert_answer (içinde)` | inserts::tbd_insert_answer_vectors | tamam |
| `answer_has_action` (steward.py:1893) | `inserts::answer_has_action` | inserts::answer_has_action_vectors | tamam |
| `todo_insert_directive` (steward.py:1900) | `inserts::todo_insert_directive` | inserts::todo_insert_directive_vectors | tamam |
| `todo_insert_answer` (steward.py:1911) | `inserts::todo_insert_answer` | inserts::todo_insert_answer_vectors | tamam |
| `mark_undeliverable` (steward.py:1920) | `store::mark_undeliverable` | store::mark_undeliverable_vectors | tamam |
| `open_questions` (steward.py:1936) | `questions::open_questions` | questions::open_questions_vectors | tamam |
| `HANDOVER_QUESTIONS_MAX` (steward.py:1940) | `consts_gen::HANDOVER_QUESTIONS_MAX` | generated::generated_files_are_current | tamam |
| `HANDOVER_QUESTION_CHARS` (steward.py:1941) | `consts_gen::HANDOVER_QUESTION_CHARS` | generated::generated_files_are_current | tamam |
| `handover_questions_note` (steward.py:1944) | `notify::handover_questions_note` | notify::handover_questions_note_vectors | tamam |
| `undelivered_answers` (steward.py:1974) | `questions::undelivered_answers` | questions::undelivered_answers_vectors | tamam |
| `load_state` (steward.py:1979) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `save_state` (steward.py:1984) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `_LOG_LOCK` (steward.py:1989) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `LOG_MAX_BYTES` (steward.py:1990) | `consts_gen::LOG_MAX_BYTES` | generated::generated_files_are_current | tamam |
| `SUMMARY_CATCHUP_DAYS` (steward.py:1991) | `consts_gen::SUMMARY_CATCHUP_DAYS` | generated::generated_files_are_current | tamam |
| `_log_guard` (steward.py:1995) | - | - | kapsam dışı: G/Ç (olay günlüğü, rapor dosyaları): T10 uygulama katmanı |
| `LOG_DEDUP_SECONDS` (steward.py:2013) | `consts_gen::LOG_DEDUP_SECONDS` | generated::generated_files_are_current | tamam |
| `LOG_DEDUP_EXEMPT` (steward.py:2014) | `consts_gen::LOG_DEDUP_EXEMPT` | generated::generated_files_are_current | tamam |
| `_LOG_SEEN` (steward.py:2015) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `_log_dedup` (steward.py:2018) | `logdedup::log_dedup` | logdedup::old_subjects_are_evicted_past_the_cap, logdedup::p_log_dedup | tamam |
| `log_event` (steward.py:2044) | - | - | kapsam dışı: G/Ç (olay günlüğü, rapor dosyaları): T10 uygulama katmanı |
| `_rewrite_log` (steward.py:2064) | - | - | kapsam dışı: G/Ç (olay günlüğü, rapor dosyaları): T10 uygulama katmanı |
| `compact_log` (steward.py:2069) | `report::compact_log` | iocore::compact_log_io_cases | tamam |
| `rotate_log` (steward.py:2110) | - | - | kapsam dışı: G/Ç (olay günlüğü, rapor dosyaları): T10 uygulama katmanı |
| `tail_log` (steward.py:2124) | - | - | kapsam dışı: G/Ç (olay günlüğü, rapor dosyaları): T10 uygulama katmanı |
| `card_path` (steward.py:2150) | `cards::card_path` | cards::card_path_vectors | tamam |
| `_read_doc_head` (steward.py:2154) | - | - | kapsam dışı: G/Ç (proje/beyin dosyaları, alt süreç): T10 uygulama katmanı |
| `_git_recent` (steward.py:2162) | `cards::git_recent` | iocore::p_git_recent_io_cases | tamam |
| `build_raw_card` (steward.py:2189) | `cards::build_raw_card` | iocore::build_raw_card_io_cases | tamam |
| `raw_card_from_docs` (steward.py:2207) | `cards::raw_card_from_docs` | cards::raw_card_from_docs_vectors | tamam |
| `_short` (steward.py:2217) | `cards::short` | cards::p_short | tamam |
| `_str_list` (steward.py:2221) | `cards::str_list` | cards::p_str_list | tamam |
| `_tbd_lines` (steward.py:2230) | `cards::tbd_lines` | cards::p_tbd_lines | tamam |
| `_goal_from_docs` (steward.py:2242) | `cards::goal_from_docs` | cards::p_goal_from_docs | tamam |
| `raw_card_fields` (steward.py:2250) | `cards::raw_card_fields` | cards::raw_card_fields_vectors | tamam |
| `parse_card_json` (steward.py:2264) | `cards::parse_card_json` | cards::parse_card_json_vectors | tamam |
| `build_card_prompt` (steward.py:2297) | `cards::build_card_prompt` | cards::build_card_prompt_vectors | tamam |
| `pick_card_model` (steward.py:2335) | `cards::pick_card_model` | cards::pick_card_model_vectors | tamam |
| `make_card` (steward.py:2344) | `cards::make_card` | store::make_card_vectors | tamam |
| `BRAIN_PAUSE_RECENT_SECONDS` (steward.py:2365) | `consts_gen::BRAIN_PAUSE_RECENT_SECONDS` | generated::generated_files_are_current | tamam |
| `brain_pause_verdict` (steward.py:2368) | `cards::brain_pause_verdict` | cards::brain_pause_verdict_vectors | tamam |
| `load_card` (steward.py:2389) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `save_card` (steward.py:2394) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `load_cards` (steward.py:2398) | - | - | kapsam dışı: G/Ç (dosya deposu, kilit, DB aynası): rs/state (cops-state) + T10 |
| `mark_card_stale` (steward.py:2412) | `cards::mark_card_stale` | store::mark_card_stale_vectors | tamam |
| `card_refresh_reason` (steward.py:2422) | `cards::card_refresh_reason` | cards::card_refresh_reason_vectors | tamam |
| `note_card_failure` (steward.py:2441) | `cards::note_card_failure` | store::note_card_failure_vectors | tamam |
| `card_one_liner` (steward.py:2452) | `cards::card_one_liner` | cards::card_one_liner_vectors | tamam |
| `persona_text` (steward.py:2458) | `prompts::persona_text` | iocore::persona_text_io_cases | tamam |
| `_unwrap_ticks` (steward.py:2471) | `markers::unwrap_ticks` | markers::p_unwrap_ticks | tamam |
| `_PLACEHOLDER_BODY_RE` (steward.py:2484) | `consts_gen::P_PLACEHOLDER_BODY_RE` | generated::generated_files_are_current | tamam |
| `_TBD_STATUS_OPEN_RE` (steward.py:2488) | `consts_gen::P_TBD_STATUS_OPEN_RE` | generated::generated_files_are_current | tamam |
| `_TBD_HEAD_OPEN_RE` (steward.py:2489) | `consts_gen::P_TBD_HEAD_OPEN_RE` | generated::generated_files_are_current | tamam |
| `count_open_tbd` (steward.py:2492) | `markers::count_open_tbd` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors | tamam |
| `done_blocked` (steward.py:2527) | `markers::done_blocked` | markers::done_blocked_vectors | tamam |
| `_bare_marker` (steward.py:2533) | `markers::bare_marker` | markers::p_bare_marker | tamam |
| `_is_confirm_line` (steward.py:2551) | `markers::is_confirm_line` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors | tamam |
| `scan_markers` (steward.py:2566) | `markers::scan_markers` | markers::scan_markers_corpus, markers::scan_markers_vectors | tamam |
| `_PROTOCOL_TR` (steward.py:2634) | `consts_gen::P_PROTOCOL_TR` | generated::generated_files_are_current | tamam |
| `_PROTOCOL_EN` (steward.py:2670) | `consts_gen::P_PROTOCOL_EN` | generated::generated_files_are_current | tamam |
| `REPLY_LANG_TR` (steward.py:2705) | `consts_gen::REPLY_LANG_TR` | generated::generated_files_are_current | tamam |
| `REPLY_LANG_EN` (steward.py:2706) | `consts_gen::REPLY_LANG_EN` | generated::generated_files_are_current | tamam |
| `LANG_FIX_TEXT_TR` (steward.py:2707) | `consts_gen::LANG_FIX_TEXT_TR` | generated::generated_files_are_current | tamam |
| `LANG_FIX_TEXT_EN` (steward.py:2708) | `consts_gen::LANG_FIX_TEXT_EN` | generated::generated_files_are_current | tamam |
| `LANG_FIX_COOLDOWN_SECONDS` (steward.py:2709) | `consts_gen::LANG_FIX_COOLDOWN_SECONDS` | generated::generated_files_are_current | tamam |
| `_TR_WORDS` (steward.py:2711) | `consts_gen::P_TR_WORDS` | generated::generated_files_are_current | tamam |
| `_EN_WORDS` (steward.py:2712) | `consts_gen::P_EN_WORDS` | generated::generated_files_are_current | tamam |
| `_DE_WORDS` (steward.py:2713) | `consts_gen::P_DE_WORDS` | generated::generated_files_are_current | tamam |
| `reply_language_line` (steward.py:2716) | `markers::reply_language_line` | markers::reply_language_line_vectors | tamam |
| `text_lang_mismatch` (steward.py:2720) | `markers::text_lang_mismatch` | markers::text_lang_mismatch_edges, markers::text_lang_mismatch_vectors | tamam |
| `marker_texts` (steward.py:2735) | `markers::marker_texts` | markers::marker_texts_vectors | tamam |
| `lang_fix_action` (steward.py:2746) | `markers::lang_fix_action` | markers::lang_fix_action_state_handling, markers::lang_fix_action_vectors | tamam |
| `ONLY_TASK_TEXT_TR` (steward.py:2759) | `consts_gen::ONLY_TASK_TEXT_TR` | generated::generated_files_are_current | tamam |
| `ONLY_TASK_TEXT_EN` (steward.py:2764) | `consts_gen::ONLY_TASK_TEXT_EN` | generated::generated_files_are_current | tamam |
| `only_task_text` (steward.py:2771) | `prompts::only_task_text` | prompts::only_task_text_vectors | tamam |
| `respawn_note` (steward.py:2775) | `prompts::respawn_note` | prompts::respawn_note_vectors | tamam |
| `build_directive` (steward.py:2783) | `prompts::build_directive` | prompts::build_directive_vectors | tamam |
| `_clip` (steward.py:2866) | `prompts::clip` | prompts::p_clip | tamam |
| `card_lines` (steward.py:2873) | `prompts::card_lines` | prompts::card_lines_vectors | tamam |
| `build_tour_prompt` (steward.py:2894) | `prompts::build_tour_prompt` | prompts::build_tour_prompt_vectors | tamam |
| `MODEL_RULE_TR` (steward.py:2999) | `consts_gen::MODEL_RULE_TR` | generated::generated_files_are_current | tamam |
| `MODEL_RULE_EN` (steward.py:3034) | `consts_gen::MODEL_RULE_EN` | generated::generated_files_are_current | tamam |
| `identity_section` (steward.py:3072) | `prompts::identity_section` | prompts::identity_section_vectors | tamam |
| `MEMORY_TR` (steward.py:3093) | `consts_gen::MEMORY_TR` | generated::generated_files_are_current | tamam |
| `MEMORY_EN` (steward.py:3099) | `consts_gen::MEMORY_EN` | generated::generated_files_are_current | tamam |
| `REMOTE_NOTE_TR` (steward.py:3106) | `consts_gen::REMOTE_NOTE_TR` | generated::generated_files_are_current | tamam |
| `REMOTE_NOTE_EN` (steward.py:3111) | `consts_gen::REMOTE_NOTE_EN` | generated::generated_files_are_current | tamam |
| `build_workspace_claude_md` (steward.py:3119) | `prompts::build_workspace_claude_md` | prompts::build_workspace_claude_md_vectors | tamam |
| `_is_project_session` (steward.py:3172) | `prompts::is_project_session` | prompts::p_is_project_session | tamam |
| `phase_model_effort` (steward.py:3176) | `prompts::phase_model_effort` | prompts::phase_model_effort_vectors | tamam |
| `main_session_model_effort` (steward.py:3185) | `prompts::main_session_model_effort` | prompts::main_session_model_effort_vectors | tamam |
| `RESUME_GAP_SECONDS` (steward.py:3197) | `consts_gen::RESUME_GAP_SECONDS` | generated::generated_files_are_current | tamam |
| `SKIP_QUIET_SECONDS` (steward.py:3198) | `consts_gen::SKIP_QUIET_SECONDS` | generated::generated_files_are_current | tamam |
| `STALE_ANSWER_SECONDS` (steward.py:3199) | `consts_gen::STALE_ANSWER_SECONDS` | generated::generated_files_are_current | tamam |
| `BLOCKED_MAX_TOURS` (steward.py:3200) | `consts_gen::BLOCKED_MAX_TOURS` | generated::generated_files_are_current | tamam |
| `item_signature` (steward.py:3203) | `prompts::item_signature` | prompts::item_signature_vectors | tamam |
| `stale_answers` (steward.py:3220) | `prompts::stale_answers` | prompts::stale_answers_vectors | tamam |
| `NOTE_PID_RE` (steward.py:3237) | `consts_gen::NOTE_PID_RE` | generated::generated_files_are_current | tamam |
| `NOTE_GATE_RE` (steward.py:3238) | `consts_gen::NOTE_GATE_RE` | generated::generated_files_are_current | tamam |
| `note_claims` (steward.py:3241) | `prompts::note_claims` | prompts::note_claims_vectors | tamam |
| `check_note_claims` (steward.py:3247) | `prompts::check_note_claims` | prompts::check_note_claims_branches, prompts::check_note_claims_vectors | tamam |
| `cut_tour_items` (steward.py:3266) | `prompts::cut_tour_items` | prompts::cut_tour_items_vectors | tamam |
| `mark_ask_seen` (steward.py:3278) | `prompts::mark_ask_seen` | prompts::mark_ask_seen_vectors | tamam |
| `review_items` (steward.py:3289) | `tour::review_items` | tour::review_items_vectors | tamam |
| `OWNER_TODO_LINE_RE` (steward.py:3413) | `consts_gen::OWNER_TODO_LINE_RE` | generated::generated_files_are_current | tamam |
| `TODO_TRIAGE_TEXT` (steward.py:3414) | `consts_gen::TODO_TRIAGE_TEXT` | generated::generated_files_are_current | tamam |
| `OWNER_TODO_MOVE_SECONDS` (steward.py:3417) | `consts_gen::OWNER_TODO_MOVE_SECONDS` | generated::generated_files_are_current | tamam |
| `OWNER_WAIT_LINE_RE` (steward.py:3418) | `consts_gen::OWNER_WAIT_LINE_RE` | generated::generated_files_are_current | tamam |
| `BRAIN_STOP_COOLDOWN_SECONDS` (steward.py:3420) | `consts_gen::BRAIN_STOP_COOLDOWN_SECONDS` | generated::generated_files_are_current | tamam |
| `DERIVED_TAIL_RE` (steward.py:3423) | `consts_gen::DERIVED_TAIL_RE` | generated::generated_files_are_current | tamam |
| `derived_of` (steward.py:3426) | `identity::derived_of` | identity::derived_of_vectors | tamam |
| `_project_key` (steward.py:3433) | `identity::project_key` | identity::p_project_key | tamam |
| `_DENY` (steward.py:3445) | `consts_gen::P_DENY` | generated::generated_files_are_current | tamam |
| `World` (steward.py:3449) | `types::World` | generated::generated_files_are_current | tamam |
| `World.start_held` (steward.py:3470) | `world::World::start_held` | world::world_start_held | tamam |
| `World.host_of` (steward.py:3474) | `world::World::host_of` | world::world_host_of | tamam |
| `World.owner_of` (steward.py:3478) | `world::World::owner_of` | world::world_owner_of | tamam |
| `World.owns` (steward.py:3482) | `world::World::owns` | world::world_owns | tamam |
| `World.own_projects` (steward.py:3485) | `world::World::own_projects` | world::world_own_projects | tamam |
| `World._owner_tag` (steward.py:3489) | `world::World::owner_tag` | world::world_p_owner_tag | tamam |
| `World.resolve` (steward.py:3492) | `world::World::resolve` | world::world_resolve | tamam |
| `World._class` (steward.py:3511) | `world::World::class` | world::world_p_class | tamam |
| `World.name_class` (steward.py:3523) | `world::World::name_class` | world::world_name_class | tamam |
| `World.session_class` (steward.py:3527) | `world::World::session_class` | world::world_session_class | tamam |
| `World.owned_key` (steward.py:3549) | `world::World::owned_key` | world::world_owned_key | tamam |
| `World.is_manual` (steward.py:3555) | `world::World::is_manual` | world::world_is_manual | tamam |
| `World.project_key` (steward.py:3561) | `world::World::project_key` | world::world_project_key | tamam |
| `world_for` (steward.py:3567) | `world::world_for` | world::world_for_vectors | tamam |
| `OWNED_EVIDENCE_EVENTS` (steward.py:3581) | `consts_gen::OWNED_EVIDENCE_EVENTS` | generated::generated_files_are_current | tamam |
| `_OWNED_EVIDENCE_KINDS` (steward.py:3582) | `consts_gen::P_OWNED_EVIDENCE_KINDS` | generated::generated_files_are_current | tamam |
| `owned_evidence` (steward.py:3585) | `world::owned_evidence` | world::owned_evidence_vectors | tamam |
| `update_owned` (steward.py:3610) | `world::update_owned` | world::update_owned_vectors | tamam |
| `OWNED_ADOPT_SOURCE` (steward.py:3644) | `consts_gen::OWNED_ADOPT_SOURCE` | generated::generated_files_are_current | tamam |
| `MANUAL_HOLD_ASK_SECONDS` (steward.py:3645) | `consts_gen::MANUAL_HOLD_ASK_SECONDS` | generated::generated_files_are_current | tamam |
| `MANUAL_ASK_MARKS` (steward.py:3646) | `consts_gen::MANUAL_ASK_MARKS` | generated::generated_files_are_current | tamam |
| `OWNED_AUTO_ADOPT_ANSWER` (steward.py:3647) | `consts_gen::OWNED_AUTO_ADOPT_ANSWER` | generated::generated_files_are_current | tamam |
| `MANUAL_BLOCK_KEEP` (steward.py:3648) | `consts_gen::MANUAL_BLOCK_KEEP` | generated::generated_files_are_current | tamam |
| `manual_hold_step` (steward.py:3651) | `world::manual_hold_step` | world::manual_hold_step_vectors | tamam |
| `_manual_refusal` (steward.py:3705) | `world::manual_refusal` | world::p_manual_refusal | tamam |
| `manual_adopt_blocked` (steward.py:3719) | `world::manual_adopt_blocked` | world::manual_adopt_blocked_vectors | tamam |
| `_block_manual` (steward.py:3732) | `world::block_manual` | world::p_block_manual | tamam |
| `owned_override` (steward.py:3741) | `world::owned_override` | world::owned_override_vectors | tamam |
| `manual_adopt_notice` (steward.py:3764) | `world::manual_adopt_notice` | world::manual_adopt_notice_vectors | tamam |
| `_manual_adopt_candidate` (steward.py:3775) | `world::manual_adopt_candidate` | world::p_manual_adopt_candidate | tamam |
| `manual_adopt_step` (steward.py:3835) | `world::manual_adopt_step` | world::manual_adopt_step_vectors | tamam |
| `select_rows` (steward.py:3885) | `world::select_rows` | world::select_rows_vectors | tamam |
| `_sibling_running` (steward.py:3910) | `world::sibling_running` | world::p_sibling_running | tamam |
| `plan_deliveries` (steward.py:3924) | `world::plan_deliveries` | world::plan_deliveries_vectors | tamam |
| `pick_delivery_view` (steward.py:3950) | `world::pick_delivery_view` | world::pick_delivery_view_vectors | tamam |
| `context_threshold` (steward.py:3962) | `closing::context_threshold` | closing::context_threshold_vectors | tamam |
| `handover_defer_decision` (steward.py:3969) | `closing::handover_defer_decision` | closing::handover_defer_decision_vectors | tamam |
| `SHUTDOWN_QUIET_SECONDS` (steward.py:3996) | `consts_gen::SHUTDOWN_QUIET_SECONDS` | generated::generated_files_are_current | tamam |
| `SHUTDOWN_WAIT_MAX_SECONDS` (steward.py:3997) | `consts_gen::SHUTDOWN_WAIT_MAX_SECONDS` | generated::generated_files_are_current | tamam |
| `SHUTDOWN_HO_MAX_SECONDS` (steward.py:3998) | `consts_gen::SHUTDOWN_HO_MAX_SECONDS` | generated::generated_files_are_current | tamam |
| `SHUTDOWN_ACTION_FAIL_MAX` (steward.py:3999) | `consts_gen::SHUTDOWN_ACTION_FAIL_MAX` | generated::generated_files_are_current | tamam |
| `WAIT_NOTICE_SECONDS` (steward.py:4000) | `consts_gen::WAIT_NOTICE_SECONDS` | generated::generated_files_are_current | tamam |
| `_SD_TERMINAL` (steward.py:4001) | `consts_gen::P_SD_TERMINAL` | generated::generated_files_are_current | tamam |
| `shutdown_note_result` (steward.py:4004) | `closing::shutdown_note_result` | closing::bad_state_types_are_errors, closing::shutdown_note_result_vectors | tamam |
| `plan_shutdown` (steward.py:4026) | `closing::plan_shutdown` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors | tamam |
| `plan_shutdown._is_own` (steward.py:4043) | `closing::plan_shutdown (içinde)` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors | tamam |
| `plan_shutdown._step` (steward.py:4060) | `closing::plan_shutdown (içinde)` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors | tamam |
| `_CTX_Q_SESSION_RE` (steward.py:4109) | `consts_gen::P_CTX_Q_SESSION_RE` | generated::generated_files_are_current | tamam |
| `_CTX_Q_HANDOVER_RE` (steward.py:4110) | `consts_gen::P_CTX_Q_HANDOVER_RE` | generated::generated_files_are_current | tamam |
| `_CTX_Q_EXCLUDE_RE` (steward.py:4111) | `consts_gen::P_CTX_Q_EXCLUDE_RE` | generated::generated_files_are_current | tamam |
| `_CTX_NUM` (steward.py:4114) | `consts_gen::P_CTX_NUM` | generated::generated_files_are_current | tamam |
| `_CTX_TOKEN_MEASURE_RE` (steward.py:4115) | `consts_gen::P_CTX_TOKEN_MEASURE_RE` | generated::generated_files_are_current | tamam |
| `_CTX_OWNER_EXTRA_RE` (steward.py:4122) | `consts_gen::P_CTX_OWNER_EXTRA_RE` | generated::generated_files_are_current | tamam |
| `_context_owner_topic` (steward.py:4128) | `closing::context_owner_topic` | closing::p_context_owner_topic | tamam |
| `is_context_question` (steward.py:4135) | `closing::is_context_question` | closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits | tamam |
| `context_answer` (steward.py:4142) | `closing::context_answer` | closing::context_answer_vectors | tamam |
| `tour_delivery` (steward.py:4156) | `tour::tour_delivery` | iocore::tour_delivery_io_cases | tamam |
| `SLOT_RECENT_SECONDS` (steward.py:4179) | `consts_gen::SLOT_RECENT_SECONDS` | generated::generated_files_are_current | tamam |
| `DIRECTIVE_MIN_GAP_SECONDS` (steward.py:4180) | `consts_gen::DIRECTIVE_MIN_GAP_SECONDS` | generated::generated_files_are_current | tamam |
| `OWNER_ONLY_RE` (steward.py:4186) | `consts_gen::OWNER_ONLY_RE` | generated::generated_files_are_current | tamam |
| `_JOB_RED_RE` (steward.py:4189) | `consts_gen::P_JOB_RED_RE` | generated::generated_files_are_current | tamam |
| `JOB_RED_MIN_CHARS` (steward.py:4190) | `consts_gen::JOB_RED_MIN_CHARS` | generated::generated_files_are_current | tamam |
| `panic_path` (steward.py:4193) | `gates::panic_path` | gates::panic_path_is_under_default_root | tamam |
| `panic_active` (steward.py:4198) | - | - | kapsam dışı: G/Ç (proje/beyin dosyaları, alt süreç): T10 uygulama katmanı |
| `set_panic` (steward.py:4202) | - | - | kapsam dışı: G/Ç (proje/beyin dosyaları, alt süreç): T10 uygulama katmanı |
| `job_request_gate` (steward.py:4215) | `gates::job_request_gate` | gates::bad_values_are_errors, gates::job_request_gate_vectors | tamam |
| `READONLY_JOB_KINDS` (steward.py:4234) | `consts_gen::READONLY_JOB_KINDS` | generated::generated_files_are_current | tamam |
| `is_readonly_job_request` (steward.py:4237) | `gates::is_readonly_job_request` | gates::is_readonly_job_request_vectors | tamam |
| `brain_may_answer` (steward.py:4245) | `gates::brain_may_answer` | gates::brain_may_answer_vectors, gates::long_texts_stay_within_regex_limits | tamam |
| `owner_pending_block` (steward.py:4257) | `gates::owner_pending_block` | gates::owner_pending_block_vectors | tamam |
| `directive_defer_reason` (steward.py:4269) | `gates::directive_defer_reason` | gates::directive_defer_reason_vectors | tamam |
| `GENERIC_MODEL` (steward.py:4283) | `consts_gen::GENERIC_MODEL` | generated::generated_files_are_current | tamam |
| `GENERIC_EFFORT` (steward.py:4284) | `consts_gen::GENERIC_EFFORT` | generated::generated_files_are_current | tamam |
| `UPPER_MODEL_RE` (steward.py:4285) | `consts_gen::UPPER_MODEL_RE` | generated::generated_files_are_current | tamam |
| `UPPER_EFFORTS` (steward.py:4286) | `consts_gen::UPPER_EFFORTS` | generated::generated_files_are_current | tamam |
| `UPPER_MODEL_SOURCE` (steward.py:4287) | `consts_gen::UPPER_MODEL_SOURCE` | generated::generated_files_are_current | tamam |
| `APPROVE_WORDS` (steward.py:4288) | `consts_gen::APPROVE_WORDS` | generated::generated_files_are_current | tamam |
| `GENERIC_BACKLOG_ITEMS` (steward.py:4289) | `consts_gen::GENERIC_BACKLOG_ITEMS` | generated::generated_files_are_current | tamam |
| `_TODO_DONE_RE` (steward.py:4290) | `consts_gen::P_TODO_DONE_RE` | generated::generated_files_are_current | tamam |
| `_TBD_DECIDED_RE` (steward.py:4291) | `consts_gen::P_TBD_DECIDED_RE` | generated::generated_files_are_current | tamam |
| `is_generic` (steward.py:4294) | `generic::is_generic` | gates::is_generic_vectors | tamam |
| `is_upper_tier` (steward.py:4298) | `generic::is_upper_tier` | gates::is_upper_tier_vectors | tamam |
| `is_claude_model` (steward.py:4303) | `generic::is_claude_model` | gates::is_claude_model_vectors | tamam |
| `upper_main_views` (steward.py:4309) | `generic::upper_main_views` | gates::upper_main_views_vectors | tamam |
| `upper_main_text` (steward.py:4339) | `generic::upper_main_text` | gates::upper_main_text_vectors | tamam |
| `upper_tier_tag` (steward.py:4353) | `generic::upper_tier_tag` | gates::upper_tier_tag_vectors | tamam |
| `upper_tier_question_text` (steward.py:4358) | `generic::upper_tier_question_text` | gates::upper_tier_question_text_vectors | tamam |
| `upper_tier_approved` (steward.py:4367) | `generic::upper_tier_approved` | gates::upper_tier_approved_vectors | tamam |
| `generic_backlog` (steward.py:4377) | `generic::generic_backlog` | gates::generic_backlog_vectors | tamam |
| `generic_backlog._add` (steward.py:4385) | `generic::generic_backlog (içinde)` | gates::generic_backlog_vectors | tamam |
| `GENERIC_RULE_TR` (steward.py:4407) | `consts_gen::GENERIC_RULE_TR` | generated::generated_files_are_current | tamam |
| `GENERIC_RULE_EN` (steward.py:4423) | `consts_gen::GENERIC_RULE_EN` | generated::generated_files_are_current | tamam |
| `_JOB_KIND_RE` (steward.py:4441) | `consts_gen::P_JOB_KIND_RE` | generated::generated_files_are_current | tamam |
| `_JOB_STATUS_NOTE_RE` (steward.py:4443) | `consts_gen::P_JOB_STATUS_NOTE_RE` | generated::generated_files_are_current | tamam |
| `JOB_NOTE_TEXT` (steward.py:4445) | `consts_gen::JOB_NOTE_TEXT` | generated::generated_files_are_current | tamam |
| `job_marker_verdict` (steward.py:4449) | `gates::job_marker_verdict` | gates::job_marker_verdict_vectors | tamam |
| `_ASK_STATUS_RE` (steward.py:4468) | `consts_gen::P_ASK_STATUS_RE` | generated::generated_files_are_current | tamam |
| `_ask_is_status_line` (steward.py:4471) | `gates::ask_is_status_line` | gates::p_ask_is_status_line | tamam |
| `_DATED_NAME_RE` (steward.py:4478) | `consts_gen::P_DATED_NAME_RE` | generated::generated_files_are_current | tamam |
| `_ask_base` (steward.py:4481) | `tour::ask_base` | tour::p_ask_base | tamam |
| `start_decision_event` (steward.py:4488) | `tour::start_decision_event` | tour::bad_state_types_are_errors, tour::start_decision_event_vectors | tamam |
| `marker_record_actions` (steward.py:4504) | `tour::marker_record_actions` | tour::marker_record_actions_vectors | tamam |
| `note_project_next` (steward.py:4533) | `tour::note_project_next` | tour::bad_state_types_are_errors, tour::note_project_next_vectors | tamam |
| `plan_markers` (steward.py:4546) | `tour::plan_markers` | tour::bad_state_types_are_errors, tour::plan_markers_vectors | tamam |
| `bg_blocks_message` (steward.py:4575) | `world::bg_blocks_message` | world::bg_blocks_message_vectors | tamam |
| `holds_total_slot` (steward.py:4584) | `world::holds_total_slot` | world::holds_total_slot_vectors | tamam |
| `DONE_CONFIRM_TEXT_TR` (steward.py:4597) | `consts_gen::DONE_CONFIRM_TEXT_TR` | generated::generated_files_are_current | tamam |
| `DONE_CONFIRM_TEXT_EN` (steward.py:4600) | `consts_gen::DONE_CONFIRM_TEXT_EN` | generated::generated_files_are_current | tamam |
| `BRAIN_MCP_FILE` (steward.py:4606) | `consts_gen::BRAIN_MCP_FILE` | generated::generated_files_are_current | tamam |
| `BRAIN_MCP_RESTART_COOLDOWN` (steward.py:4607) | `consts_gen::BRAIN_MCP_RESTART_COOLDOWN` | generated::generated_files_are_current | tamam |
| `BRAIN_NOTOOLS_MIN_AGE` (steward.py:4608) | `consts_gen::BRAIN_NOTOOLS_MIN_AGE` | generated::generated_files_are_current | tamam |
| `_NO_TOOLS_RE` (steward.py:4609) | `consts_gen::P_NO_TOOLS_RE` | generated::generated_files_are_current | tamam |
| `brain_mcp_path` (steward.py:4617) | `gates::brain_mcp_path` | gates::brain_mcp_path_vectors | tamam |
| `read_brain_mcp` (steward.py:4621) | - | - | kapsam dışı: G/Ç (proje/beyin dosyaları, alt süreç): T10 uygulama katmanı |
| `touch_brain_mcp` (steward.py:4631) | - | - | kapsam dışı: G/Ç (proje/beyin dosyaları, alt süreç): T10 uygulama katmanı |
| `brain_tools_missing_text` (steward.py:4647) | `gates::brain_tools_missing_text` | gates::brain_tools_missing_text_vectors | tamam |
| `brain_notools_verdict` (steward.py:4652) | `gates::brain_notools_verdict` | gates::brain_notools_verdict_vectors | tamam |
| `DONE_ANSWER_TTL` (steward.py:4667) | `consts_gen::DONE_ANSWER_TTL` | generated::generated_files_are_current | tamam |
| `_DONE_NO_RE` (steward.py:4668) | `consts_gen::P_DONE_NO_RE` | generated::generated_files_are_current | tamam |
| `_DONE_HEDGE_RE` (steward.py:4670) | `consts_gen::P_DONE_HEDGE_RE` | generated::generated_files_are_current | tamam |
| `_DONE_YES_RE` (steward.py:4672) | `consts_gen::P_DONE_YES_RE` | generated::generated_files_are_current | tamam |
| `done_conflict_answer` (steward.py:4675) | `closing::done_conflict_answer` | closing::done_conflict_answer_vectors | tamam |
| `_confirm_action` (steward.py:4691) | `closing::confirm_action` | closing::p_confirm_action | tamam |
| `_WRAP_UP_RE` (steward.py:4697) | `consts_gen::P_WRAP_UP_RE` | generated::generated_files_are_current | tamam |
| `_WRAP_UP_ACT_RE` (steward.py:4698) | `consts_gen::P_WRAP_UP_ACT_RE` | generated::generated_files_are_current | tamam |
| `PAUSE_CLOSE_EXPIRE_SECONDS` (steward.py:4699) | `consts_gen::PAUSE_CLOSE_EXPIRE_SECONDS` | generated::generated_files_are_current | tamam |
| `is_wrap_up_directive` (steward.py:4702) | `closing::is_wrap_up_directive` | closing::is_wrap_up_directive_vectors | tamam |
| `directive_keeps_phase` (steward.py:4709) | `closing::directive_keeps_phase` | closing::directive_keeps_phase_vectors | tamam |
| `request_pause_close` (steward.py:4714) | `closing::request_pause_close` | closing::bad_state_types_are_errors, closing::request_pause_close_vectors | tamam |
| `plan_tick` (steward.py:4721) | `tick::plan_tick` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._mine` (steward.py:4751) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._unavail` (steward.py:4770) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._managed` (steward.py:4775) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._threshold_handover` (steward.py:4790) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._halted_phase` (steward.py:4809) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._close_done` (steward.py:4945) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._quiet_idle` (steward.py:4963) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._active_busy` (steward.py:5120) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `plan_tick._slots` (steward.py:5126) | `tick::plan_tick (içinde)` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index | tamam |
| `_API_ERR_RE` (steward.py:5482) | `consts_gen::P_API_ERR_RE` | generated::generated_files_are_current | tamam |
| `_API_RETRY_HEAD_RE` (steward.py:5483) | `consts_gen::P_API_RETRY_HEAD_RE` | generated::generated_files_are_current | tamam |
| `_API_RETRY_WORD_RE` (steward.py:5488) | `consts_gen::P_API_RETRY_WORD_RE` | generated::generated_files_are_current | tamam |
| `API_NUDGE_TEXT` (steward.py:5492) | `consts_gen::API_NUDGE_TEXT` | generated::generated_files_are_current | tamam |
| `API_NUDGE_DELAYS` (steward.py:5493) | `consts_gen::API_NUDGE_DELAYS` | generated::generated_files_are_current | tamam |
| `API_NUDGE_MAX` (steward.py:5494) | `consts_gen::API_NUDGE_MAX` | generated::generated_files_are_current | tamam |
| `API_GIVEUP_AFTER` (steward.py:5495) | `consts_gen::API_GIVEUP_AFTER` | generated::generated_files_are_current | tamam |
| `API_QUIET_SECONDS` (steward.py:5496) | `consts_gen::API_QUIET_SECONDS` | generated::generated_files_are_current | tamam |
| `API_OUTAGE_MIN` (steward.py:5497) | `consts_gen::API_OUTAGE_MIN` | generated::generated_files_are_current | tamam |
| `API_OUTAGE_PROBE_SECONDS` (steward.py:5498) | `consts_gen::API_OUTAGE_PROBE_SECONDS` | generated::generated_files_are_current | tamam |
| `API_WAKE_GROUP` (steward.py:5499) | `consts_gen::API_WAKE_GROUP` | generated::generated_files_are_current | tamam |
| `api_error_kind` (steward.py:5502) | `recovery::api_error_kind` | recovery::api_error_kind_vectors | tamam |
| `LOOP_MAX` (steward.py:5516) | `consts_gen::LOOP_MAX` | generated::generated_files_are_current | tamam |
| `LOOP_PAUSE_SECONDS` (steward.py:5517) | `consts_gen::LOOP_PAUSE_SECONDS` | generated::generated_files_are_current | tamam |
| `LOOP_PAUSE_TOUR_SECONDS` (steward.py:5518) | `consts_gen::LOOP_PAUSE_TOUR_SECONDS` | generated::generated_files_are_current | tamam |
| `LOOP_PAUSE_DELIVER_SECONDS` (steward.py:5519) | `consts_gen::LOOP_PAUSE_DELIVER_SECONDS` | generated::generated_files_are_current | tamam |
| `LOOP_FORGET_SECONDS` (steward.py:5520) | `consts_gen::LOOP_FORGET_SECONDS` | generated::generated_files_are_current | tamam |
| `LOOP_KINDS` (steward.py:5521) | `consts_gen::LOOP_KINDS` | generated::generated_files_are_current | tamam |
| `_loop_sig` (steward.py:5524) | `recovery::loop_sig` | recovery::p_loop_sig | tamam |
| `loop_guard` (steward.py:5533) | `recovery::loop_guard` | recovery::loop_guard_vectors | tamam |
| `VERIFY_KINDS` (steward.py:5588) | `consts_gen::VERIFY_KINDS` | generated::generated_files_are_current | tamam |
| `VERIFY_WINDOW_SECONDS` (steward.py:5589) | `consts_gen::VERIFY_WINDOW_SECONDS` | generated::generated_files_are_current | tamam |
| `VERIFY_MAX_PENDING` (steward.py:5590) | `consts_gen::VERIFY_MAX_PENDING` | generated::generated_files_are_current | tamam |
| `_outcome_views` (steward.py:5595) | `recovery::outcome_views` | recovery::p_outcome_views | tamam |
| `_DATED_TAIL_RE` (steward.py:5602) | `consts_gen::P_DATED_TAIL_RE` | generated::generated_files_are_current | tamam |
| `_outcome_project` (steward.py:5605) | `recovery::outcome_project` | recovery::p_outcome_project | tamam |
| `outcome_baseline` (steward.py:5614) | `recovery::outcome_baseline` | recovery::outcome_baseline_vectors | tamam |
| `_via` (steward.py:5626) | `recovery::via` | recovery::p_via | tamam |
| `check_outcomes` (steward.py:5630) | `recovery::check_outcomes` | recovery::check_outcomes_vectors | tamam |
| `loop_paused` (steward.py:5661) | `recovery::loop_paused` | recovery::loop_paused_vectors | tamam |
| `api_error_brief` (steward.py:5671) | `recovery::api_error_brief` | recovery::api_error_brief_vectors | tamam |
| `plan_api_recovery` (steward.py:5681) | `recovery::plan_api_recovery` | recovery::plan_api_recovery_vectors | tamam |
| `plan_api_recovery._nudge` (steward.py:5707) | `recovery::plan_api_recovery (içinde)` | recovery::plan_api_recovery_vectors | tamam |
| `plan_api_recovery._due_single` (steward.py:5713) | `recovery::plan_api_recovery (içinde)` | recovery::plan_api_recovery_vectors | tamam |
| `plan_api_recovery._giveup` (steward.py:5721) | `recovery::plan_api_recovery (içinde)` | recovery::plan_api_recovery_vectors | tamam |
| `_observe_cluster` (steward.py:5773) | `recovery::observe_cluster` | recovery::p_observe_cluster | tamam |
| `_AJ_CHILD_RE` (steward.py:5785) | `consts_gen::P_AJ_CHILD_RE` | generated::generated_files_are_current | tamam |
| `_NEXT_NOTE_RE` (steward.py:5786) | `consts_gen::P_NEXT_NOTE_RE` | generated::generated_files_are_current | tamam |
| `_NO_WORK_VALUES` (steward.py:5787) | `consts_gen::P_NO_WORK_VALUES` | generated::generated_files_are_current | tamam |
| `_NEXT_DONE_VALUE_RE` (steward.py:5790) | `consts_gen::P_NEXT_DONE_VALUE_RE` | generated::generated_files_are_current | tamam |
| `_NEXT_DONE_THEN_RE` (steward.py:5793) | `consts_gen::P_NEXT_DONE_THEN_RE` | generated::generated_files_are_current | tamam |
| `_NEXT_IDLE_REST_RE` (steward.py:5797) | `consts_gen::P_NEXT_IDLE_REST_RE` | generated::generated_files_are_current | tamam |
| `_is_no_work_value` (steward.py:5800) | `markers::is_no_work` | markers::done_then_work_is_work, markers::p_is_no_work_value | tamam |
| `marker_next_work` (steward.py:5813) | `markers::marker_next_work` | tour::marker_next_work_vectors | tamam |
| `_AWAIT_DONE_RE` (steward.py:5825) | `consts_gen::P_AWAIT_DONE_RE` | generated::generated_files_are_current | tamam |
| `_PAREN_RE` (steward.py:5826) | `consts_gen::P_PAREN_RE` | generated::generated_files_are_current | tamam |
| `AWAITED_MARKER_NAMES` (steward.py:5827) | `consts_gen::AWAITED_MARKER_NAMES` | generated::generated_files_are_current | tamam |
| `AWAITED_MARKER_MAX_PATHS` (steward.py:5828) | `consts_gen::AWAITED_MARKER_MAX_PATHS` | generated::generated_files_are_current | tamam |
| `AWAITED_MARKER_MAX_CHARS` (steward.py:5829) | `consts_gen::AWAITED_MARKER_MAX_CHARS` | generated::generated_files_are_current | tamam |
| `_is_marker_path` (steward.py:5832) | `markers::is_marker_path` | tour::p_is_marker_path | tamam |
| `awaited_markers` (steward.py:5843) | `markers::awaited_markers` | tour::awaited_markers_vectors | tamam |
| `_DONE_TEXT_RE` (steward.py:5860) | `consts_gen::P_DONE_TEXT_RE` | generated::generated_files_are_current | tamam |
| `_NEGATED_TAIL_RE` (steward.py:5861) | `consts_gen::P_NEGATED_TAIL_RE` | generated::generated_files_are_current | tamam |
| `_NEXT_NONE_LINE_RE` (steward.py:5863) | `consts_gen::P_NEXT_NONE_LINE_RE` | generated::generated_files_are_current | tamam |
| `CLAUDE_IDLE_NUDGE_TEXT` (steward.py:5864) | `consts_gen::CLAUDE_IDLE_NUDGE_TEXT` | generated::generated_files_are_current | tamam |
| `next_none_stated` (steward.py:5868) | `idletext::next_none_stated` | idletext::next_none_stated_vectors | tamam |
| `_NO_WORK_PHRASES` (steward.py:5875) | `consts_gen::P_NO_WORK_PHRASES` | generated::generated_files_are_current | tamam |
| `_GATE_WAIT_RE` (steward.py:5881) | `consts_gen::P_GATE_WAIT_RE` | generated::generated_files_are_current | tamam |
| `IDLE_STALE_NOTE_ESCAPE` (steward.py:5887) | `consts_gen::IDLE_STALE_NOTE_ESCAPE` | generated::generated_files_are_current | tamam |
| `_TODO_HINT_PREFIX` (steward.py:5888) | `consts_gen::P_TODO_HINT_PREFIX` | generated::generated_files_are_current | tamam |
| `_TURN_FAILED_RE` (steward.py:5893) | `consts_gen::P_TURN_FAILED_RE` | generated::generated_files_are_current | tamam |
| `_TURN_FAILED_STATUS_RE` (steward.py:5896) | `consts_gen::P_TURN_FAILED_STATUS_RE` | generated::generated_files_are_current | tamam |
| `_TURN_FAILED_WORD_RE` (steward.py:5897) | `consts_gen::P_TURN_FAILED_WORD_RE` | generated::generated_files_are_current | tamam |
| `turn_failed` (steward.py:5900) | `idletext::turn_failed` | idletext::turn_failed_vectors | tamam |
| `waiting_for_gate` (steward.py:5908) | `idletext::waiting_for_gate` | idletext::waiting_for_gate_vectors | tamam |
| `one_line` (steward.py:5913) | `idletext::one_line` | idletext::one_line_vectors | tamam |
| `clip_words` (steward.py:5918) | `markers::clip_words` | tour::clip_words_vectors | tamam |
| `notes_wait` (steward.py:5929) | `idletext::notes_wait` | idletext::notes_wait_vectors | tamam |
| `ucli_idle_threshold` (steward.py:5934) | `idletext::ucli_idle_threshold` | idletext::ucli_idle_threshold_vectors | tamam |
| `_COND_RE` (steward.py:5939) | `consts_gen::P_COND_RE` | generated::generated_files_are_current | tamam |
| `_NEG_ANSWER_RE` (steward.py:5943) | `consts_gen::P_NEG_ANSWER_RE` | generated::generated_files_are_current | tamam |
| `NEG_ANSWER_MAX_CHARS` (steward.py:5946) | `consts_gen::NEG_ANSWER_MAX_CHARS` | generated::generated_files_are_current | tamam |
| `is_negative_answer` (steward.py:5949) | `idletext::is_negative_answer` | idletext::is_negative_answer_vectors | tamam |
| `_OPEN_LEAD_RE` (steward.py:5956) | `consts_gen::P_OPEN_LEAD_RE` | generated::generated_files_are_current | tamam |
| `_OPEN_ANY_RE` (steward.py:5957) | `consts_gen::P_OPEN_ANY_RE` | generated::generated_files_are_current | tamam |
| `_HOLD_ANY_RE` (steward.py:5958) | `consts_gen::P_HOLD_ANY_RE` | generated::generated_files_are_current | tamam |
| `_OPT_NUM_RE` (steward.py:5959) | `consts_gen::P_OPT_NUM_RE` | generated::generated_files_are_current | tamam |
| `_NEG_OPEN` (steward.py:5961) | `consts_gen::P_NEG_OPEN` | generated::generated_files_are_current | tamam |
| `_NEG_OPEN_RE` (steward.py:5964) | `consts_gen::P_NEG_OPEN_RE` | generated::generated_files_are_current | tamam |
| `_NEG_OPEN_LEAD_RE` (steward.py:5965) | `consts_gen::P_NEG_OPEN_LEAD_RE` | generated::generated_files_are_current | tamam |
| `is_open_answer` (steward.py:5968) | `idletext::is_open_answer` | idletext::is_open_answer_vectors | tamam |
| `_HELD_ANSWER_PREFIX` (steward.py:5985) | `consts_gen::P_HELD_ANSWER_PREFIX` | generated::generated_files_are_current | tamam |
| `_held_instruction_item` (steward.py:5988) | `idletext::held_instruction_item` | idletext::p_held_instruction_item | tamam |
| `CARD_NOTE_MAX_CHARS` (steward.py:6001) | `consts_gen::CARD_NOTE_MAX_CHARS` | generated::generated_files_are_current | tamam |
| `expired_handover_note` (steward.py:6004) | `idletext::expired_handover_note` | idletext::expired_handover_note_vectors | tamam |
| `is_conditional_note` (steward.py:6017) | `markers::is_conditional_note` | tour::is_conditional_note_vectors | tamam |
| `_FABLE_POLISH_RE` (steward.py:6022) | `consts_gen::P_FABLE_POLISH_RE` | generated::generated_files_are_current | tamam |
| `is_fable_polish` (steward.py:6025) | `idletext::is_fable_polish` | idletext::is_fable_polish_vectors | tamam |
| `next_work_hint` (steward.py:6030) | `idletext::next_work_hint` | idletext::next_work_hint_vectors | tamam |
| `_TODO_ITEM_RE` (steward.py:6065) | `consts_gen::P_TODO_ITEM_RE` | generated::generated_files_are_current | tamam |
| `_NOTE_WORD_RE` (steward.py:6066) | `consts_gen::P_NOTE_WORD_RE` | generated::generated_files_are_current | tamam |
| `_NOTE_STOPWORDS` (steward.py:6067) | `consts_gen::P_NOTE_STOPWORDS` | generated::generated_files_are_current | tamam |
| `STALE_NOTE_MIN_WORDS` (steward.py:6068) | `consts_gen::STALE_NOTE_MIN_WORDS` | generated::generated_files_are_current | tamam |
| `STALE_NOTE_CLOSED_MIN` (steward.py:6069) | `consts_gen::STALE_NOTE_CLOSED_MIN` | generated::generated_files_are_current | tamam |
| `STALE_NOTE_MARGIN` (steward.py:6070) | `consts_gen::STALE_NOTE_MARGIN` | generated::generated_files_are_current | tamam |
| `STALE_NOTE_DONE_MIN` (steward.py:6071) | `consts_gen::STALE_NOTE_DONE_MIN` | generated::generated_files_are_current | tamam |
| `_DONE_BULLET_RE` (steward.py:6072) | `consts_gen::P_DONE_BULLET_RE` | generated::generated_files_are_current | tamam |
| `_note_words` (steward.py:6075) | `idletext::note_words` | idletext::p_note_words | tamam |
| `stale_next_note` (steward.py:6079) | `idletext::stale_next_note` | idletext::stale_next_note_vectors | tamam |
| `without_stale_note` (steward.py:6111) | `idletext::without_stale_note` | idletext::without_stale_note_vectors | tamam |
| `_OWNER_WAIT_PHRASES` (steward.py:6127) | `consts_gen::P_OWNER_WAIT_PHRASES` | generated::generated_files_are_current | tamam |
| `_NEXT_LINE_RE` (steward.py:6130) | `consts_gen::P_NEXT_LINE_RE` | generated::generated_files_are_current | tamam |
| `_NEXT_NONE_RE` (steward.py:6131) | `consts_gen::P_NEXT_NONE_RE` | generated::generated_files_are_current | tamam |
| `_last_next_line` (steward.py:6134) | `idletext::last_next_line` | idletext::p_last_next_line | tamam |
| `next_line` (steward.py:6144) | `idletext::next_line` | idletext::next_line_vectors | tamam |
| `_STATED_NEXT_RE` (steward.py:6155) | `consts_gen::P_STATED_NEXT_RE` | generated::generated_files_are_current | tamam |
| `stated_next_work` (steward.py:6161) | `idletext::stated_next_work` | idletext::stated_next_work_vectors | tamam |
| `owner_wait` (steward.py:6180) | `idletext::owner_wait` | idletext::owner_wait_vectors | tamam |
| `_done_at_line_end` (steward.py:6186) | `idletext::done_at_line_end` | idletext::p_done_at_line_end | tamam |
| `idle_finish_marker` (steward.py:6192) | `idletext::idle_finish_marker` | idletext::idle_finish_marker_vectors | tamam |
| `plan_ucli_idle` (steward.py:6223) | `idle::plan_ucli_idle` | idle::plan_ucli_idle_vectors | tamam |
| `_ASK_MARKERS` (steward.py:6321) | `consts_gen::P_ASK_MARKERS` | generated::generated_files_are_current | tamam |
| `_forced_open_nudge` (steward.py:6324) | `idle::forced_open_nudge` | idle::p_forced_open_nudge | tamam |
| `OWNER_CLAIM_MIN_IDLE_SECS` (steward.py:6337) | `consts_gen::OWNER_CLAIM_MIN_IDLE_SECS` | generated::generated_files_are_current | tamam |
| `OWNER_CLAIM_NUDGE_TEXT` (steward.py:6338) | `consts_gen::OWNER_CLAIM_NUDGE_TEXT` | generated::generated_files_are_current | tamam |
| `NUDGE_WAIT_HOLD_SECONDS` (steward.py:6343) | `consts_gen::NUDGE_WAIT_HOLD_SECONDS` | generated::generated_files_are_current | tamam |
| `NUDGE_SKIP_HOLD_SECONDS` (steward.py:6344) | `consts_gen::NUDGE_SKIP_HOLD_SECONDS` | generated::generated_files_are_current | tamam |
| `_NEXT_ETA_RE` (steward.py:6345) | `consts_gen::P_NEXT_ETA_RE` | generated::generated_files_are_current | tamam |
| `_NOTE_NO_NUDGE_RE` (steward.py:6346) | `consts_gen::P_NOTE_NO_NUDGE_RE` | generated::generated_files_are_current | tamam |
| `idle_hold_reason` (steward.py:6349) | `idle::idle_hold_reason` | idle::idle_hold_reason_vectors | tamam |
| `plan_claude_idle` (steward.py:6362) | `idle::plan_claude_idle` | idle::plan_claude_idle_vectors | tamam |
| `_WHY_TR` (steward.py:6535) | `consts_gen::P_WHY_TR` | generated::generated_files_are_current | tamam |
| `_WHY_EN` (steward.py:6556) | `consts_gen::P_WHY_EN` | generated::generated_files_are_current | tamam |
| `_START_BLOCK_TR` (steward.py:6576) | `consts_gen::P_START_BLOCK_TR` | generated::generated_files_are_current | tamam |
| `_why` (steward.py:6581) | `explain::why` | explain::p_why | tamam |
| `explain_idle` (steward.py:6587) | `explain::explain_idle` | explain::explain_idle_vectors | tamam |
| `explain_idle.why` (steward.py:6661) | `explain::explain_idle (içinde)` | explain::explain_idle_vectors | tamam |
| `explain_idle_all` (steward.py:6724) | `explain::explain_idle_all` | explain::explain_idle_all_vectors | tamam |
| `observe_filter` (steward.py:6751) | `observe::observe_filter` | observe::observe_filter_vectors | tamam |
| `daily_path` (steward.py:6802) | `report::daily_path` | report::daily_path_vectors | tamam |
| `log_entries_for_date` (steward.py:6806) | `report::log_entries_for_date` | iocore::log_entries_for_date_io_cases | tamam |
| `DRY_KIPS` (steward.py:6829) | `consts_gen::DRY_KIPS` | generated::generated_files_are_current | tamam |
| `DRY_REPORT_HOURS` (steward.py:6831) | `consts_gen::DRY_REPORT_HOURS` | generated::generated_files_are_current | tamam |
| `_count_or_zero` (steward.py:6834) | `report::count_or_zero` | report::p_count_or_zero | tamam |
| `dry_report` (steward.py:6842) | `report::dry_report` | iocore::dry_report_io_cases | tamam |
| `dry_report_text` (steward.py:6876) | `report::dry_report_text` | report::dry_report_text_vectors | tamam |
| `dry_ask_due` (steward.py:6888) | `report::dry_ask_due` | report::dry_ask_due_vectors | tamam |
| `summary_due` (steward.py:6899) | `report::summary_due` | report::summary_due_vectors | tamam |
| `missed_summary_dates` (steward.py:6906) | `report::missed_summary_dates` | iocore::missed_summary_dates_io_cases | tamam |
| `_NO_LOG_DAYS` (steward.py:6930) | - | - | kapsam dışı: yol ya da çalışma zamanı nesnesi (dosya yolu, kilit, bellek içi önbellek): rs/state + T10 |
| `_SUMMARY_TXT` (steward.py:6933) | `consts_gen::P_SUMMARY_TXT` | generated::generated_files_are_current | tamam |
| `_names` (steward.py:6957) | `report::names_line` | report::p_names | tamam |
| `_kind_counts` (steward.py:6962) | `report::kind_counts` | report::p_kind_counts | tamam |
| `_ask_gate_lines` (steward.py:6967) | `report::ask_gate_lines` | report::p_ask_gate_lines | tamam |
| `daily_summary` (steward.py:6986) | `report::daily_summary` | report::daily_summary_vectors | tamam |
| `summary_text` (steward.py:7071) | `report::summary_text` | iocore::summary_text_io_cases | tamam |
| `write_daily` (steward.py:7089) | - | - | kapsam dışı: G/Ç (olay günlüğü, rapor dosyaları): T10 uygulama katmanı |
| `summarize_projects` (steward.py:7096) | `report::summarize_projects` | report::summarize_projects_vectors | tamam |
| `rfh_marker_in` (needs_ho.py:164) | `markers::rfh_marker_in` | markers::rfh_marker_edges | tamam |
| `collapse_ws` (textutil.py:7) | `pyc::collapse_ws` | markers::collapse_ws_edges | tamam |
| `owner_class` (steward_ask.py:36) | `ask::owner_class` | gates::owner_class_vectors | tamam |
| `blocked_reason` (steward_ask.py:61) | `ask::blocked_reason` | gates::blocked_reason_vectors | tamam |
| `tour_eligible` (steward_ask.py:71) | `ask::tour_eligible` | gates::bad_values_are_errors, gates::tour_eligible_hand | tamam |

### Python testleri (2246 satır)

Test satırı özeti: 2246 satır; doğrudan açık (aşağıda `AÇIK`) 235; parite ile bağlı olup crate dışı çağrısı da olan 921, bunlardan Rust'ta hiç olmayan değnekçi modülünü de çağıran (`AÇIK (Rust'ta yok)`) 6. Python öğesi satırında `AÇIK`: 0.

| Python testi | Rust karşılığı / gerekçe |
|---|---|
| `test_answered_by.AnsweredByTest.test_by_recorded_and_unknown_dropped` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_answered_by.AnsweredByTest.test_cops_adds_prefix_once_and_keeps_option_resolution` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_answered_by.AnsweredByTest.test_load_old_record_without_field` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15) |
| `test_answered_by.AnsweredByTest.test_cli_default_by_env` | AÇIK (taşınmadı ya da kısmen): `commands/steward._answer_by`: cevabın sahibi mi cops mu olduğu (bayrak, COPS_NAME, claude ortamı, /proc üst süreç); CLI, iz T6/T10 |
| `test_answered_by.AnsweredByTest.test_cli_fallback_detects_claude_parent_or_claude_env_without_cops_name` | AÇIK (taşınmadı ya da kısmen): `commands/steward._answer_by`: cevabın sahibi mi cops mu olduğu (bayrak, COPS_NAME, claude ortamı, /proc üst süreç); CLI, iz T6/T10 |
| `test_answered_by.AnsweredByTest.test_fix_answered_by_changes_only_the_field_and_does_not_redeliver` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+17) |
| `test_answered_by.HttpAnswerByTest.test_panel_default_cli_by_and_brain` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+23) |
| `test_answered_by.CmdAnswerGuardTest.test_overwrite_refused_without_force` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+17) |
| `test_body_sensitive_c.BodySensitive.test_flags` | AÇIK (taşınmadı ya da kısmen): `steward_advance.is_sensitive/body_sensitive` (başlık/yer ile gövde ayrımı); saf, bu crate yalnız steward.py, iz T10 |
| `test_body_sensitive_c.BodySensitive.test_remote_candidate_body_omitted_not_skipped` | AÇIK (taşınmadı ya da kısmen): `steward_advance.candidates`: uzak bulguda gizli desenli gövde çıkar, başlıkta desen bulguyu tutar; saf (geri çağrılı), iz T10 |
| `test_body_sensitive_c.BodySensitive.test_redacted_row_strips_body_only_for_auto` | AÇIK (taşınmadı ya da kısmen): `web_review._redacted_row/export_sensitive` dışa aktarımda gövde ayıklama kararı; saf, iz T8 (`commands/web_review.py`) |
| `test_body_sensitive_c.BodySensitive.test_export_sensitive_ignores_body_keyword` | AÇIK (taşınmadı ya da kısmen): `web_review._redacted_row/export_sensitive` dışa aktarımda gövde ayıklama kararı; saf, iz T8 (`commands/web_review.py`) |
| `test_body_sensitive_c.AutoApprove.test_body_keyword_approved_title_keyword_held` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.auto_approve` bulgu deposunu okuyup onaylar, bildirim yollar (depo ve bildirim sahte); uygulama katmanı, iz T8 (`commands/web_review.py`) |
| `test_brain_directive_subagent_gate.TestBrainDirectiveSubagentGate.test_subagent_active_defers` | identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._brain_directive_defer |
| `test_brain_directive_subagent_gate.TestBrainDirectiveSubagentGate.test_idle_without_subagent_sends` | gates::directive_defer_reason_vectors, identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._brain_directive_defer |
| `test_brain_directive_subagent_gate.TestBrainDirectiveSubagentGate.test_busy_names_long_background_shell` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._brain_directive_defer` + `long_bg_shells`: meşgul ertelemede uzun arka plan kabuğunu (komut + yaş) yanıta ve `bg_shell_long` olayına yazma; uygulama katmanı (psutil süreç ağacı), saf kural `directive_defer_reason` vektörlerinde, iz T10 |
| `test_brain_directive_subagent_gate.TestBrainDirectiveSubagentGate.test_busy_without_long_shell_keeps_message` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._brain_directive_defer` + `long_bg_shells`: meşgul ertelemede uzun arka plan kabuğunu (komut + yaş) yanıta ve `bg_shell_long` olayına yazma; uygulama katmanı (psutil süreç ağacı), saf kural `directive_defer_reason` vektörlerinde, iz T10 |
| `test_brain_pause.TestVerdict.test_finished_project_is_accepted` | cards::brain_pause_verdict_vectors |
| `test_brain_pause.TestVerdict.test_blocked_project_with_open_work_is_accepted` | cards::brain_pause_verdict_vectors |
| `test_brain_pause.TestVerdict.test_refusals` | cards::brain_pause_verdict_vectors |
| `test_brain_pause.TestGate.test_accepted_when_finished_and_logged` | cards::brain_pause_verdict_vectors, cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_brain_pause.TestGate.test_refused_when_work_should_continue` | cards::brain_pause_verdict_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_brain_pause.TestGate.test_refused_without_reason_or_when_running` | cards::brain_pause_verdict_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_brain_pause.TestGate.test_idea_and_done_stay_owner_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_brain_permission_ucli.BrainPermission.test_default_allow_edit_is_a_valid_ucli_mode` | Rust testi: pytests::default_brain_permission_is_allow_edit; testin ucli izin kipi listesi iddiası rs/prov `Cli::permission_modes` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_brain_permission_ucli.BrainPermission.test_applied_only_for_ucli` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.py` kaynak satırı denetimi (izin kipi yalnız ucli'de uygulanır); iz T10 |
| `test_brain_rules_g_h.TestBrainRules.test_rules_present_in_both_languages` | Rust testi: pytests::writing_map_rule_in_both_languages |
| `test_brain_rules_g_h.TestBrainRules.test_h_is_limited_to_reversible_questions` | Rust testi: pytests::owner_answer_reading_is_limited_to_reversible |
| `test_card_prompt_blockers.CardPromptBlockersTest.test_tr_prompt_demands_currently_open_blockers` | cards::build_card_prompt_vectors |
| `test_card_prompt_blockers.CardPromptBlockersTest.test_en_prompt_demands_currently_open_blockers` | cards::build_card_prompt_vectors |
| `test_cila_gate_nudge.CilaGatedOpenWork.test_only_cila_and_open_tbd_is_no_work` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._open_work_gated_of |
| `test_cila_gate_nudge.CilaGatedOpenWork.test_only_cila_and_no_open_tbd_is_cila_ready` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._open_work_gated_of |
| `test_cila_gate_nudge.CilaGatedOpenWork.test_only_cila_and_durum_acik_section_is_no_work` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._open_work_gated_of |
| `test_cila_gate_nudge.CilaGatedOpenWork.test_durum_acik_variants` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors |
| `test_cila_gate_nudge.CilaGatedOpenWork.test_oldest_open_prefers_non_cila` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._open_work_gated_of`: TODO.md/TOBEDECIDED.md okuyup dürtü/keepwarm/no_work sayacını kuran uygulama katmanı (dosya G/Ç); saf çekirdekte yeni karar yok, `count_open_tbd` vektörlerde, iz T10 |
| `test_cila_gate_nudge.CilaGatedOpenWork.test_real_work_counts_without_cila` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._open_work_gated_of`: TODO.md/TOBEDECIDED.md okuyup dürtü/keepwarm/no_work sayacını kuran uygulama katmanı (dosya G/Ç); saf çekirdekte yeni karar yok, `count_open_tbd` vektörlerde, iz T10 |
| `test_cila_gate_nudge.CilaGatedOpenWork.test_unknown_stays_unknown` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._open_work_gated_of`: TODO.md/TOBEDECIDED.md okuyup dürtü/keepwarm/no_work sayacını kuran uygulama katmanı (dosya G/Ç); saf çekirdekte yeni karar yok, `count_open_tbd` vektörlerde, iz T10 |
| `test_directive_auto_todo.DirectiveAutoTodo.test_adds_line_with_id_and_flattens_text` | inserts::todo_insert_directive_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._todo_record_directive |
| `test_directive_auto_todo.DirectiveAutoTodo.test_same_content_or_same_id_not_duplicated` | inserts::todo_insert_directive_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._todo_record_directive |
| `test_directive_auto_todo.DirectiveAutoTodo.test_closed_line_allows_same_text_again` | inserts::todo_insert_directive_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._todo_record_directive |
| `test_directive_auto_todo.DirectiveAutoTodo.test_brain_directive_recorded_unless_short_or_nudge` | inserts::answer_has_action_vectors, inserts::todo_insert_directive_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._todo_record_directive |
| `test_directive_auto_todo.DirectiveAutoTodo.test_system_directives_skipped` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_record_directive` sistem direktifi ve projesiz durumda TODO'ya yazmaz; TODO dosya yazımı + atlama kuralı, iz T10 |
| `test_directive_auto_todo.DirectiveAutoTodo.test_missing_project_skipped` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_record_directive` sistem direktifi ve projesiz durumda TODO'ya yazmaz; TODO dosya yazımı + atlama kuralı, iz T10 |
| `test_directive_auto_todo.DirectiveAutoTodo.test_remote_project_uses_host_routed_edit` | inserts::todo_insert_directive_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._todo_record_directive |
| `test_directive_auto_todo.DirectiveAutoTodo.test_state_open_then_closed_then_missing` | inserts::todo_insert_directive_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._todo_directive_state, web_steward._todo_record_directive |
| `test_directive_delivery.SendVerified.test_delivered_when_message_appears` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_old_identical_header_does_not_fake_delivery` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_pasted_text_in_box_gets_enter` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_pasted_text_ignoring_enter_gets_space_then_enter` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_permanently_stuck_paste_fails_without_resend` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_text_unsent_in_input_box_is_not_delivered` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_text_stuck_in_input_box_forever_fails_without_resend` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_placeholder_text_in_transcript_does_not_trigger_enter` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_pasted_placeholder_in_input_box_gets_enter` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_grey_suggestion_in_box_is_not_unsent_text` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_colored_typed_text_in_box_counts_as_unsent` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_resend_when_nothing_arrived` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.SendVerified.test_ucli_unverified_skip` | AÇIK (taşınmadı ya da kısmen): `web_steward` teslim doğrulaması (pane'de mesaj, yapışık metinde Enter/boşluk, yeniden gönderme sınırı, gri öneri); sahte pane ile karar döngüsü, iz T10 |
| `test_directive_delivery.Queue.test_start_path_returns_queued_immediately_then_delivered` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive_status |
| `test_directive_delivery.Queue.test_failure_is_visible_with_reason_and_notifies` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive_status |
| `test_directive_delivery.Queue.test_brain_actor_stays_synchronous` | gates::panic_path_is_under_default_root, identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_directive_delivery.HoDoneFresh.test_ho_done_live_session_stopped_exact_and_started_fresh` | identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::main_session_model_effort_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._give_directive_impl |
| `test_directive_delivery.ClosedHoDoneAndPersistence.test_closed_ho_done_conversation_starts_fresh` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_directive_delivery.ClosedHoDoneAndPersistence.test_deliveries_survive_restart_and_queued_becomes_failed` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._delivery_set, web_steward.http_directive_status |
| `test_done_conflict_answer.DoneAnswerTest.test_clear_yes_closes` | closing::done_conflict_answer_vectors |
| `test_done_conflict_answer.DoneAnswerTest.test_clear_no_does_not` | closing::done_conflict_answer_vectors |
| `test_done_conflict_answer.DoneAnswerTest.test_hedged_yes_does_not_close` | closing::done_conflict_answer_vectors |
| `test_done_conflict_answer.DoneAnswerTest.test_no_answer_or_stale_or_other_project` | closing::done_conflict_answer_vectors |
| `test_empty_fleet_p0.NoneRejected.test_second_none_with_same_todo_gets_oldest_item_not_silence` | idle::p_forced_open_nudge, idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::one_line_vectors (+10) |
| `test_empty_fleet_p0.NoneRejected.test_without_oldest_callback_old_behaviour` | idle::p_forced_open_nudge, idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::turn_failed_vectors (+8) |
| `test_empty_fleet_p0.NoneRejected.test_zero_open_still_silent` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+14) |
| `test_empty_fleet_p0.NoneRejected.test_loop_guard_caps_repeated_rejection` | idle::p_forced_open_nudge, idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::one_line_vectors (+10) |
| `test_empty_fleet_p0.QuotaReopen.test_reopen_ready_gate` | AÇIK (taşınmadı ya da kısmen): `reopen_ready` / `idle_capacity_alarm`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_empty_fleet_p0.QuotaReopen.test_alarm_rules` | AÇIK (taşınmadı ya da kısmen): `reopen_ready` / `idle_capacity_alarm`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_empty_fleet_p0.QuotaReopen.test_reopens_recorded_sids_after_two_ok_polls_and_clears` | AÇIK (taşınmadı ya da kısmen): `web_steward._quota_reopen_check`: art arda ok sayacı, kapatılan kimlikleri yeniden açma, tek bildirim (ayar/bildirim sahte); web_steward'daki karar, iz T10 |
| `test_empty_fleet_p0.QuotaReopen.test_cold_reopen_under_two_hours_sends_one_summary` | AÇIK (taşınmadı ya da kısmen): `web_steward._quota_reopen_check`: art arda ok sayacı, kapatılan kimlikleri yeniden açma, tek bildirim (ayar/bildirim sahte); web_steward'daki karar, iz T10 |
| `test_empty_fleet_p0.QuotaReopen.test_not_ok_resets_streak_and_keeps_list` | AÇIK (taşınmadı ya da kısmen): `web_steward._quota_reopen_check`: art arda ok sayacı, kapatılan kimlikleri yeniden açma, tek bildirim (ayar/bildirim sahte); web_steward'daki karar, iz T10 |
| `test_extension_directive_park.ExtensionDirectivePark.test_closed_session_writes_todo_and_does_not_open` | identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_extension_directive_park.ExtensionDirectivePark.test_paused_project_not_revived_even_if_session_live` | identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_extension_directive_park.ExtensionDirectivePark.test_live_active_session_goes_through` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::name_rules_edges, identity::valid_name_vectors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_extension_directive_park.ExtensionDirectivePark.test_drain_blocks_extension` | identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_extension_directive_park.ExtensionDirectivePark.test_repeated_note_not_duplicated` | identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_handover_session_wait.WebHandover.test_waiting_session_gets_no_keys_even_if_transcript_is_silent` | gereksiz (bu crate'te sınanacak saf çağrı yok): süreç kaydı `waiting` olan oturuma web devri gitmez; web ucu, iz T10 |
| `test_handover_session_wait.WebHandover.test_other_states_do_not_block` | gereksiz (bu crate'te sınanacak saf çağrı yok): süreç kaydı `waiting` olan oturuma web devri gitmez; web ucu, iz T10 |
| `test_handover_session_wait.SteerView.test_waiting_for_input_counts_as_open_question` | gereksiz (bu crate'te sınanacak saf çağrı yok): `owner_dialog_for` süreç kaydı okur; Rust'ta yok, iz T10 |
| `test_handover_session_wait.SteerView.test_other_waits_do_not_freeze_the_planner` | gereksiz (bu crate'te sınanacak saf çağrı yok): `owner_dialog_for` süreç kaydı okur; Rust'ta yok, iz T10 |
| `test_handover_session_wait.BatchHandover.test_batch_skips_waiting_session` | gereksiz (bu crate'te sınanacak saf çağrı yok): CLI toplu devri diyaloglu oturumu atlar; Rust'ta yok, iz T10 |
| `test_handover_session_wait.BatchHandover.test_batch_skips_open_question_in_transcript` | gereksiz (bu crate'te sınanacak saf çağrı yok): CLI toplu devri diyaloglu oturumu atlar; Rust'ta yok, iz T10 |
| `test_handover_session_wait.EngineDelivery.test_directive` | gereksiz (bu crate'te sınanacak saf çağrı yok): direktif/cevap/ders/iş/dürtme/beyin turu açık diyaloğa yazmaz; motor yürütücüsü, Rust'ta yok, iz T10 |
| `test_handover_session_wait.EngineDelivery.test_directive_goes_through_when_idle` | gereksiz (bu crate'te sınanacak saf çağrı yok): direktif/cevap/ders/iş/dürtme/beyin turu açık diyaloğa yazmaz; motor yürütücüsü, Rust'ta yok, iz T10 |
| `test_handover_session_wait.EngineDelivery.test_nudges` | gereksiz (bu crate'te sınanacak saf çağrı yok): direktif/cevap/ders/iş/dürtme/beyin turu açık diyaloğa yazmaz; motor yürütücüsü, Rust'ta yok, iz T10 |
| `test_handover_session_wait.EngineDelivery.test_brain_tour` | gereksiz (bu crate'te sınanacak saf çağrı yok): direktif/cevap/ders/iş/dürtme/beyin turu açık diyaloğa yazmaz; motor yürütücüsü, Rust'ta yok, iz T10 |
| `test_handover_session_wait.EngineDelivery.test_refusal_does_not_use_up_lesson_or_job_attempts` | gereksiz (bu crate'te sınanacak saf çağrı yok): direktif/cevap/ders/iş/dürtme/beyin turu açık diyaloğa yazmaz; motor yürütücüsü, Rust'ta yok, iz T10 |
| `test_handover_session_wait.EngineDelivery.test_unregistered_answer_is_kept_and_not_reported` | gereksiz (bu crate'te sınanacak saf çağrı yok): direktif/cevap/ders/iş/dürtme/beyin turu açık diyaloğa yazmaz; motor yürütücüsü, Rust'ta yok, iz T10 |
| `test_handover_session_wait.TermInput.test_engine_input_is_refused_but_owner_typing_is_not` | gereksiz (bu crate'te sınanacak saf çağrı yok): `/api/term/input` motor metnini diyaloğa yazmaz; web ucu, iz T10 |
| `test_idea_project.IdeaProject.test_idea_with_project_and_unknown_project` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_idea |
| `test_input_box_typed.TypedBoxTest.test_empty_box_is_not_typed` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tmux_backend.typed_input_in_box`, rs/tmux izinde `text::typed_input_in_box` (dal rs/tmux 6ce6a135, docs/rs-tmux.md) |
| `test_input_box_typed.TypedBoxTest.test_grey_suggestion_is_not_typed` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tmux_backend.typed_input_in_box`, rs/tmux izinde `text::typed_input_in_box` (dal rs/tmux 6ce6a135, docs/rs-tmux.md) |
| `test_input_box_typed.TypedBoxTest.test_default_color_text_is_typed` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tmux_backend.typed_input_in_box`, rs/tmux izinde `text::typed_input_in_box` (dal rs/tmux 6ce6a135, docs/rs-tmux.md) |
| `test_input_box_typed.TypedBoxTest.test_whitespace_only_and_borders_ignored` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tmux_backend.typed_input_in_box`, rs/tmux izinde `text::typed_input_in_box` (dal rs/tmux 6ce6a135, docs/rs-tmux.md) |
| `test_input_box_typed.TypedBoxTest.test_no_box_is_unknown` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tmux_backend.typed_input_in_box`, rs/tmux izinde `text::typed_input_in_box` (dal rs/tmux 6ce6a135, docs/rs-tmux.md) |
| `test_input_box_typed.TypedBoxTest.test_last_box_wins` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tmux_backend.typed_input_in_box`, rs/tmux izinde `text::typed_input_in_box` (dal rs/tmux 6ce6a135, docs/rs-tmux.md) |
| `test_input_box_typed.TypedBoxTest.test_ucli_uses_its_own_box_reader` | AÇIK (taşınmadı ya da kısmen): `web_steward._box_has_typed_input`: ucli için ayrı okuyucu, hata/bilinmiyor = yazılmamış; web_steward kararı, iz T10 |
| `test_input_box_typed.TypedBoxTest.test_helper_false_on_error_and_unknown` | AÇIK (taşınmadı ya da kısmen): `web_steward._box_has_typed_input`: ucli için ayrı okuyucu, hata/bilinmiyor = yazılmamış; web_steward kararı, iz T10 |
| `test_input_box_typed.KeepwarmApplyTest.test_box_full_skips_keepwarm` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_input_box_typed.KeepwarmApplyTest.test_box_empty_sends_keepwarm` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_input_box_typed.ApiNudgeApplyTest.test_box_full_skips_nudge` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_input_box_typed.ApiNudgeApplyTest.test_target_denied_skips_nudge` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_input_box_typed.ApiNudgeApplyTest.test_box_empty_sends_nudge` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_labels.TestLabels.test_concurrent_updates_lose_nothing` | gereksiz (bu crate'te sınanacak saf çağrı yok): `labels.py` etiket deposu: kilitli oku-değiştir-yaz, sistem tanımları, otomatik kaldırma (`labels.json`); dosya deposu, sprint planında ize atanmamış (T10 değnekçi etiket kaldırmayı kullanır) |
| `test_labels.TestLabels.test_system_defs_present_and_undeletable` | gereksiz (bu crate'te sınanacak saf çağrı yok): `labels.py` etiket deposu: kilitli oku-değiştir-yaz, sistem tanımları, otomatik kaldırma (`labels.json`); dosya deposu, sprint planında ize atanmamış (T10 değnekçi etiket kaldırmayı kullanır) |
| `test_labels.TestLabels.test_name_validation` | AÇIK (taşınmadı ya da kısmen): `labels.valid_name/key_for/attach` ad doğrulama ve tarihli adı projeye çözme; saf kısım, hiçbir dalda yok (sprint planında ize atanmamış) |
| `test_labels.TestLabels.test_add_remove_autodefine_and_find` | gereksiz (bu crate'te sınanacak saf çağrı yok): `labels.py` etiket deposu: kilitli oku-değiştir-yaz, sistem tanımları, otomatik kaldırma (`labels.json`); dosya deposu, sprint planında ize atanmamış (T10 değnekçi etiket kaldırmayı kullanır) |
| `test_labels.TestLabels.test_delete_def_strips_assignments` | gereksiz (bu crate'te sınanacak saf çağrı yok): `labels.py` etiket deposu: kilitli oku-değiştir-yaz, sistem tanımları, otomatik kaldırma (`labels.json`); dosya deposu, sprint planında ize atanmamış (T10 değnekçi etiket kaldırmayı kullanır) |
| `test_labels.TestLabels.test_key_for_and_attach` | AÇIK (taşınmadı ya da kısmen): `labels.valid_name/key_for/attach` ad doğrulama ve tarihli adı projeye çözme; saf kısım, hiçbir dalda yok (sprint planında ize atanmamış) |
| `test_labels.TestLabels.test_api_action` | gereksiz (bu crate'te sınanacak saf çağrı yok): `labels.py` etiket deposu: kilitli oku-değiştir-yaz, sistem tanımları, otomatik kaldırma (`labels.json`); dosya deposu, sprint planında ize atanmamış (T10 değnekçi etiket kaldırmayı kullanır) |
| `test_labels.TestLabels.test_corrupt_file_is_empty` | gereksiz (bu crate'te sınanacak saf çağrı yok): `labels.py` etiket deposu: kilitli oku-değiştir-yaz, sistem tanımları, otomatik kaldırma (`labels.json`); dosya deposu, sprint planında ize atanmamış (T10 değnekçi etiket kaldırmayı kullanır) |
| `test_labels.TestLabels.test_auto_remove_only_listed` | gereksiz (bu crate'te sınanacak saf çağrı yok): `labels.py` etiket deposu: kilitli oku-değiştir-yaz, sistem tanımları, otomatik kaldırma (`labels.json`); dosya deposu, sprint planında ize atanmamış (T10 değnekçi etiket kaldırmayı kullanır) |
| `test_labels.TestCli.test_flow` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/label_cmd` CLI akışı (etiket dosyası); iz T6 |
| `test_labels.TestStewardAutoRemove.test_phase_back_to_planned_removes` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): labels.labels_of, labels.update; AÇIK (Rust'ta yok): labels.labels_of, labels.update |
| `test_labels.TestStewardAutoRemove.test_new_project_in_planned_does_not_touch_labels` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): labels.labels_of, labels.update; AÇIK (Rust'ta yok): labels.labels_of, labels.update |
| `test_labels.TestStewardAutoRemove.test_directive_success_removes_but_not_job_delivery` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): labels.labels_of, labels.update, web_steward._give_directive; AÇIK (Rust'ta yok): labels.labels_of, labels.update |
| `test_labels.TestApi.test_local_only_route` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web.py` `/api/labels` POST ucu (yetki, host alanı yok sayma, durum satırına etiket); iz T7/T10 |
| `test_labels.TestApi.test_post_flow_ignores_host_field` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web.py` `/api/labels` POST ucu (yetki, host alanı yok sayma, durum satırına etiket); iz T7/T10 |
| `test_labels.TestApi.test_status_payload_has_labels` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web.py` `/api/labels` POST ucu (yetki, host alanı yok sayma, durum satırına etiket); iz T7/T10 |
| `test_labels.TestSearchParserTs.test_label_terms` | gereksiz (bu crate'te sınanacak saf çağrı yok): webui `searchFilter.ts` node ile sınanır; ön yüz, Rust geçişi dışında |
| `test_note_claims.TestClaims.test_parse` | prompts::note_claims_vectors |
| `test_note_claims.TestClaims.test_dead_pid_and_empty_gate_are_contradictions` | prompts::check_note_claims_branches, prompts::check_note_claims_vectors, prompts::note_claims_vectors |
| `test_note_claims.TestClaims.test_alive_unknown_or_ahead_are_silent` | prompts::check_note_claims_branches, prompts::check_note_claims_vectors, prompts::note_claims_vectors |
| `test_note_claims.TestClaims.test_contradiction_rides_the_idle_item_and_renders` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::build_tour_prompt_vectors (+10) |
| `test_orphan_digest.OrphanDigestTest.test_line_shown_only_when_orphans` | report::daily_summary_vectors, report::p_ask_gate_lines |
| `test_orphan_digest.BrainTourRatioTest.test_ratio_line` | report::daily_summary_vectors, report::p_ask_gate_lines, report::p_names |
| `test_owner_answer_persist.Pure.test_action_heuristic` | inserts::answer_has_action_vectors |
| `test_owner_answer_persist.Pure.test_todo_insert_once` | inserts::todo_insert_answer_vectors |
| `test_owner_answer_persist.Http.test_owner_answer_written_under_tbd_and_todo` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+25) |
| `test_owner_answer_persist.Http.test_short_answer_only_tbd` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+24) |
| `test_owner_answer_persist.Http.test_second_answer_same_qid_not_duplicated` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+25) |
| `test_owner_answer_persist.Http.test_phone_page_answer_persisted` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+27) |
| `test_owner_answer_persist.Http.test_cli_answer_asks_panel_to_persist` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+26) |
| `test_owner_answer_persist.Http.test_cli_answer_persists_locally_when_panel_down` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+26); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): mcp_queue.ApiError |
| `test_owner_answer_persist.Http.test_persist_only_rejects_open_question` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+12) |
| `test_owner_answer_persist.Http.test_brain_action_answer_persisted` | gates::bad_values_are_errors, gates::brain_may_answer_vectors, gates::job_request_gate_vectors, gates::long_texts_stay_within_regex_limits (+27) |
| `test_owner_answer_persist.Http.test_brain_short_or_nudge_answer_not_persisted` | gates::bad_values_are_errors, gates::brain_may_answer_vectors, gates::job_request_gate_vectors, gates::long_texts_stay_within_regex_limits (+19) |
| `test_owner_claim_nudge.OwnerClaim.test_nudges_once_when_no_recorded_question` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::owner_wait_vectors (+7) |
| `test_owner_claim_nudge.OwnerClaim.test_no_nudge_when_question_recorded_or_short_idle` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::owner_wait_vectors (+7) |
| `test_owner_claim_nudge.OwnerClaim.test_no_nudge_without_owner_phrase` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+8) |
| `test_owner_claim_nudge.OwnerClaim.test_close_blocked_until_nudged_then_waived` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_owner_claim_nudge.UsageScan.test_counters_not_secret` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review_store.scan_text` kullanım dosyasında sır taraması yanlış pozitifi; review deposu aktarımı, iz T8 |
| `test_owner_claim_nudge.UsageScan.test_real_secret_in_usage_still_held` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review_store.scan_text` kullanım dosyasında sır taraması yanlış pozitifi; review deposu aktarımı, iz T8 |
| `test_owner_claim_nudge.UsageScan.test_md_unchanged` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review_store.scan_text` kullanım dosyasında sır taraması yanlış pozitifi; review deposu aktarımı, iz T8 |
| `test_p2_atomic_writes.AtomicWriteTextTest.test_writes_and_leaves_no_tmp` | gereksiz (bu crate'te sınanacak saf çağrı yok): `atomic_json.atomic_write_text`, rs/state izinde `fsutil` (`fs_atomic.rs`, `parity_store.rs::atomic_write_text_matches_python`) (dal rs/state 544c7846, docs/rs-state.md) |
| `test_p2_atomic_writes.AtomicWriteTextTest.test_tmp_name_is_per_thread` | gereksiz (bu crate'te sınanacak saf çağrı yok): `atomic_json.atomic_write_text`, rs/state izinde `fsutil` (`fs_atomic.rs`, `parity_store.rs::atomic_write_text_matches_python`) (dal rs/state 544c7846, docs/rs-state.md) |
| `test_p2_atomic_writes.AtomicWriteTextTest.test_concurrent_writers_never_raise` | gereksiz (bu crate'te sınanacak saf çağrı yok): `atomic_json.atomic_write_text`, rs/state izinde `fsutil` (`fs_atomic.rs`, `parity_store.rs::atomic_write_text_matches_python`) (dal rs/state 544c7846, docs/rs-state.md) |
| `test_p2_atomic_writes.AtomicWriteTextTest.test_failed_write_removes_tmp` | gereksiz (bu crate'te sınanacak saf çağrı yok): `atomic_json.atomic_write_text`, rs/state izinde `fsutil` (`fs_atomic.rs`, `parity_store.rs::atomic_write_text_matches_python`) (dal rs/state 544c7846, docs/rs-state.md) |
| `test_p2_atomic_writes.WriteLessonTest.test_concurrent_lessons_no_tmp_race_and_no_stale_tmp` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review._write_lesson` eşzamanlı yazımda geçici dosya yarışı; dosya G/Ç'si, iz T8 |
| `test_p2_atomic_writes.CloseModelsTest.test_comment_and_restore` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/close.comment_out_models/uncomment_models` models.tsv satır yorumlama (kilitli dosya yazımı); iz T6 (rs/state eşlemesi), taşınmadı |
| `test_p2_atomic_writes.CloseModelsTest.test_dry_run_and_missing_do_not_write` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/close.comment_out_models/uncomment_models` models.tsv satır yorumlama (kilitli dosya yazımı); iz T6 (rs/state eşlemesi), taşınmadı |
| `test_p2_atomic_writes.CloseModelsTest.test_missing_file_is_notfound` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/close.comment_out_models/uncomment_models` models.tsv satır yorumlama (kilitli dosya yazımı); iz T6 (rs/state eşlemesi), taşınmadı |
| `test_p2_atomic_writes.CloseModelsTest.test_concurrent_closes_lose_no_update` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/close.comment_out_models/uncomment_models` models.tsv satır yorumlama (kilitli dosya yazımı); iz T6 (rs/state eşlemesi), taşınmadı |
| `test_p2_atomic_writes.FilesWriteTextFsyncTest.test_fsync_before_replace` | gereksiz (bu crate'te sınanacak saf çağrı yok): `files.write_text` fsync sırası; dosya ucu, iz T3 |
| `test_p2_atomic_writes.QuotaTest.test_parse_reset_invalid_day_returns_none` | AÇIK (taşınmadı ya da kısmen): geçersiz tarih ve nan/inf `_parse_reset/_num/decide`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_p2_atomic_writes.QuotaTest.test_parse_reset_leap_day_rollover_does_not_raise` | AÇIK (taşınmadı ya da kısmen): geçersiz tarih ve nan/inf `_parse_reset/_num/decide`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_p2_atomic_writes.QuotaTest.test_parse_reset_normal` | AÇIK (taşınmadı ya da kısmen): geçersiz tarih ve nan/inf `_parse_reset/_num/decide`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_p2_atomic_writes.QuotaTest.test_num_rejects_nan_inf` | AÇIK (taşınmadı ya da kısmen): geçersiz tarih ve nan/inf `_parse_reset/_num/decide`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_p2_atomic_writes.QuotaTest.test_decide_nan_limit_falls_back_to_default_final` | AÇIK (taşınmadı ya da kısmen): geçersiz tarih ve nan/inf `_parse_reset/_num/decide`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_p3_fixes.FilesRootTest.test_filesystem_root_allows_children` | gereksiz (bu crate'te sınanacak saf çağrı yok): `files._resolve_within_roots` kök `/` ve kardeş önek reddi (realpath); dosya ucu, iz T3 |
| `test_p3_fixes.FilesRootTest.test_sibling_prefix_still_rejected` | gereksiz (bu crate'te sınanacak saf çağrı yok): `files._resolve_within_roots` kök `/` ve kardeş önek reddi (realpath); dosya ucu, iz T3 |
| `test_p3_fixes.QuotaDstTest.test_day_boundary_uses_wall_clock_across_dst_end` | AÇIK (taşınmadı ya da kısmen): yaz saati bitişinde gün sınırı `day_label/day_cap`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_p3_fixes.FileLockReentrantTest.test_nested_same_thread_does_not_deadlock` | gereksiz (bu crate'te sınanacak saf çağrı yok): `atomic_json.file_lock` yeniden girişlilik, rs/state `fsutil.rs::reentrant_same_thread_exclusive_across_threads` (dal rs/state 544c7846, docs/rs-state.md) |
| `test_pool_focus_action.TestPoolFocusAction.test_focus_then_unfocus` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, review.pool_focus, web_review.pool_action |
| `test_pool_focus_action.TestPoolFocusAction.test_focus_needs_enabled_project` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, web_review.pool_action |
| `test_pool_focus_action.TestPoolFocusAction.test_focus_unknown_project` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.pool_action |
| `test_pool_focus_action.TestPoolFocusAction.test_disable_and_remove_clear_focus` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, web_review.pool_action |
| `test_pool_only_action.TestPoolOnly.test_only_enables_target_disables_rest_atomically` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, web_review.pool_action |
| `test_pool_only_action.TestPoolOnly.test_only_unknown_project_changes_nothing` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, web_review.pool_action |
| `test_pool_only_action.TestPoolOnly.test_only_remote_block_refuses_before_any_change` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, web_review.pool_action |
| `test_question_detail_gen.GenTest.test_generates_once_and_caches` | AÇIK (taşınmadı ya da kısmen): `question_detail.generate_detail` soru başına tek üretim, önbellek dosyası, günlük tavan; model çağrısı + dosya, tavan kararı dahil taşınmadı, iz T10 |
| `test_question_detail_gen.GenTest.test_failure_is_silent_and_not_retried_within_cache` | AÇIK (taşınmadı ya da kısmen): `question_detail.generate_detail` soru başına tek üretim, önbellek dosyası, günlük tavan; model çağrısı + dosya, tavan kararı dahil taşınmadı, iz T10 |
| `test_question_detail_gen.GenTest.test_daily_cap` | AÇIK (taşınmadı ya da kısmen): `question_detail.generate_detail` soru başına tek üretim, önbellek dosyası, günlük tavan; model çağrısı + dosya, tavan kararı dahil taşınmadı, iz T10 |
| `test_question_detail_gen.GenTest.test_model_is_cheap` | AÇIK (taşınmadı ya da kısmen): `question_detail.MODEL` sabiti ucuz model; modül taşınmadı, iz T10 |
| `test_question_detail_gen.GenTest.test_ensure_detail_saves_on_question` | identity::from_dict_drops_unknown_and_requires, store::set_question_detail_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, steward.save_questions |
| `test_question_detail_gen.HookTest.test_ensure_async_skips_routine_detailed_answered` | AÇIK (taşınmadı ya da kısmen): `question_detail.ensure_async` rutin/detaylı/cevaplı soruyu atlar, `web_steward._auto_detail` hatayı yutar; iş parçacığı + atlama kararı, iz T10 |
| `test_question_detail_gen.HookTest.test_ws_auto_detail_swallows_errors` | AÇIK (taşınmadı ya da kısmen): `question_detail.ensure_async` rutin/detaylı/cevaplı soruyu atlar, `web_steward._auto_detail` hatayı yutar; iş parçacığı + atlama kararı, iz T10 |
| `test_quota_manual_and_month.MonthTests.test_unknown_month_returns_none` | AÇIK (taşınmadı ya da kısmen): bilinmeyen ay adı `_parse_reset`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_quota_manual_and_month.MonthTests.test_known_month_still_parses` | AÇIK (taşınmadı ya da kısmen): bilinmeyen ay adı `_parse_reset`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_quota_manual_and_month.ManualDayCapTests.test_manual_without_limit_honours_day_cap` | AÇIK (taşınmadı ya da kısmen): manual kipte gün tavanı `decide`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_quota_manual_and_month.ManualDayCapTests.test_manual_without_limit_and_cap_is_ok` | AÇIK (taşınmadı ya da kısmen): manual kipte gün tavanı `decide`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_quota_scoped_api_credit.TestPlanTickQuotaHeld.test_quota_held_project_is_not_started_others_are` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+18) |
| `test_quota_scoped_api_credit.TestPlanTickQuotaHeld.test_answer_does_not_start_held_project` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+19) |
| `test_quota_scoped_api_credit.TestQuotaScopeHelpers.test_held_projects_only_metered_cli` | AÇIK (taşınmadı ya da kısmen): `web_steward.quota_held_projects/quota_blocks_target`: kota dolunca yalnız claude CLI projeleri tutulur; web_steward kararı, iz T10 |
| `test_quota_scoped_api_credit.TestQuotaScopeHelpers.test_blocks_target_depends_on_brain_cli` | AÇIK (taşınmadı ya da kısmen): `web_steward.quota_held_projects/quota_blocks_target`: kota dolunca yalnız claude CLI projeleri tutulur; web_steward kararı, iz T10 |
| `test_quota_scoped_api_credit.TestBrainCliConfig.test_set_brain_cli_service_cost` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_config, web_steward.steward_config |
| `test_quota_scoped_api_credit.TestBrainCliConfig.test_rejects_bad` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_config` beyin cli/hizmet/maliyet alanlarının reddi; HTTP ucu, iz T10 |
| `test_quota_scoped_api_credit.TestCreditWindow.test_config_dates_validated` | gereksiz (bu crate'te sınanacak saf çağrı yok): `settings.ucli_cost_config` tarih doğrulama, rs/state `parity_settings.rs::settings_readers_match_python` (dal rs/state 544c7846, docs/rs-state.md) |
| `test_quota_scoped_api_credit.TestCreditWindow.test_spent_counts_only_since` | gereksiz (bu crate'te sınanacak saf çağrı yok): `ucli_cost.state` kullanım jsonl dosyalarından dönem harcaması; dosya taraması, iz T7 |
| `test_quota_scoped_api_credit.TestCreditWindow.test_window_days_and_budget` | AÇIK (taşınmadı ya da kısmen): `ucli_cost.credit_window` kalan gün ve günlük bütçe; saf, iz T7 |
| `test_remote_duplicate_name.TestResolvers.test_remote_session_refuses_two_running_rows_of_the_same_name` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_session |
| `test_remote_duplicate_name.TestResolvers.test_running_row_is_unknown_not_absent` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_running_row |
| `test_remote_duplicate_name.TestResolvers.test_one_running_and_one_closed_row_is_not_ambiguous` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_running_row, web_steward._remote_session |
| `test_remote_duplicate_name.TestResolvers.test_registered_project_with_duplicate_name_is_refused_too` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_running_row |
| `test_remote_duplicate_name.TestCallers.test_ensure_running_neither_adopts_nor_starts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running_remote |
| `test_remote_duplicate_name.TestCallers.test_nudge_handover_and_stop_send_nothing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_handover, web_steward._remote_nudge, web_steward._remote_stop, web_steward._remote_stop_and_wait, web_steward._world (+1) |
| `test_remote_duplicate_name.TestCallers.test_waits_do_not_report_ready_or_closed` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_wait_closed, web_steward._remote_wait_ready |
| `test_remote_duplicate_name.TestCallers.test_panel_stop_with_handover_fails_closed_without_plain_stop_fallback` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web._remote_stop_with_handover |
| `test_remote_duplicate_name.TestReviewDriver.test_start_stop_send_and_sweep_post_nothing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16) |
| `test_remote_duplicate_name.TestReviewDriver.test_poll_reports_unknown_not_ended` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13) |
| `test_remote_duplicate_name.TestReviewDriver.test_single_review_session_still_gets_stop_and_send` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13) |
| `test_remote_duplicate_name.TestTwinAppearsDuringHandover.test_no_second_handover_request` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web._remote_stop_with_handover |
| `test_remote_duplicate_name.TestTwinAppearsDuringHandover.test_no_stop_after_reply` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web._remote_stop_with_handover |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_remote_ref_refuses` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_cwd, web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_closed_row_of_the_same_name_does_not_rescue_twins` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_tracked_session_twins_are_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward._remote_edit_doc, web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_one_running_and_one_closed_row_still_resolves` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_context_and_file_views_read_nothing` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_read_context, web_steward.http_context, web_steward.http_file |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_card_is_not_read_or_overwritten` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_card, steward.load_projects, steward.save_card, web_steward._refresh_remote_cards, web_steward._remote_raw_card (+2) |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_advance_todo_status_is_unknown` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._advance_candidates, web_steward.steward_config |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_idea_export_writes_nothing_and_keeps_the_idea` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, web_steward.http_idea_export |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_owner_answer_stays_queued_for_retry` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+37); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward._persist_owner_answer |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_directive_reports_the_unwritten_todo_line` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+32) |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_review_driver_has_no_folder_and_keeps_findings` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._export_remote, web_steward.RemoteReviewDriver, web_steward.steward_config |
| `test_remote_duplicate_name.TestRemoteRefTwins.test_review_cwd_fallback_refuses_dated_twins` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.RemoteReviewDriver |
| `test_remote_duplicate_name.TestMirrorWindowTwins.test_twins_are_refused_whatever_their_folder_or_tmux_state` | AÇIK (taşınmadı ya da kısmen): masaüstü yansı penceresi. iz T2 (terminal) Rust'ta yok (docs/rs-hosts-mapping.md 'kapsam dışı') |
| `test_remote_duplicate_name.TestMirrorWindowTwins.test_a_stopped_row_of_the_same_name_does_not_hide_the_running_one` | AÇIK (taşınmadı ya da kısmen): masaüstü yansı penceresi. iz T2 (terminal) Rust'ta yok (docs/rs-hosts-mapping.md 'kapsam dışı') |
| `test_remote_duplicate_name.TestRemoteRefRowChoice.test_running_row_wins_over_an_earlier_stopped_one` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefRowChoice.test_running_row_without_folder_does_not_borrow_a_stopped_one` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefRowChoice.test_stopped_twins_with_different_folders_are_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefRowChoice.test_stopped_twins_with_one_folder_resolve` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_ref |
| `test_remote_duplicate_name.TestRemoteRefRowChoice.test_tracked_session_follows_the_same_rule` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward._remote_ref |
| `test_remote_duplicate_name.TestReviewFolderFallback.test_prefix_of_another_project_is_not_matched` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.RemoteReviewDriver |
| `test_remote_duplicate_name.TestReviewFolderFallback.test_two_dated_sessions_with_different_names_are_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.RemoteReviewDriver |
| `test_remote_duplicate_name.TestReviewFolderFallback.test_running_session_wins_over_a_stopped_one` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.RemoteReviewDriver |
| `test_remote_duplicate_name.TestReviewFolderFallback.test_stopped_sessions_need_a_common_folder` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.RemoteReviewDriver |
| `test_remote_duplicate_name.TestReviewFolderFallback.test_exact_name_prefers_the_running_row` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.RemoteReviewDriver |
| `test_remote_duplicate_name.TestContextAmbiguity.test_two_sessions_of_the_project_with_different_names` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_read_context |
| `test_remote_duplicate_name.TestContextAmbiguity.test_stopped_twins_with_different_folders` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_read_context |
| `test_remote_duplicate_name.TestWindowRowTwins.test_two_running_rows_give_no_row` | AÇIK (taşınmadı ya da kısmen): pencere eylemi satır seçimi (TBD#390). iz T2 (terminal) Rust'ta yok (docs/rs-hosts-mapping.md 'kapsam dışı') |
| `test_remote_duplicate_name.TestWindowRowTwins.test_running_row_wins` | AÇIK (taşınmadı ya da kısmen): pencere eylemi satır seçimi (TBD#390). iz T2 (terminal) Rust'ta yok (docs/rs-hosts-mapping.md 'kapsam dışı') |
| `test_remote_duplicate_name.TestWindowRowTwins.test_stopped_twins_need_a_common_folder` | AÇIK (taşınmadı ya da kısmen): pencere eylemi satır seçimi (TBD#390). iz T2 (terminal) Rust'ta yok (docs/rs-hosts-mapping.md 'kapsam dışı') |
| `test_remote_duplicate_name.TestWindowRowTwins.test_action_reports_ambiguity_and_posts_nothing` | AÇIK (taşınmadı ya da kısmen): pencere eylemi satır seçimi (TBD#390). iz T2 (terminal) Rust'ta yok (docs/rs-hosts-mapping.md 'kapsam dışı') |
| `test_remote_duplicate_name.TestRecheckBeforeWrite.test_edit_doc_does_not_write` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_edit_doc |
| `test_remote_duplicate_name.TestRecheckBeforeWrite.test_idea_append_does_not_write` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_append_idea |
| `test_remote_duplicate_name.TestRecheckBeforeWrite.test_export_file_does_not_write` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.RemoteReviewDriver |
| `test_review.TestSlugTargets.test_slug` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::slug_model; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestSlugTargets.test_targets_all_and_filtered` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::targets_from_config; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestSlugTargets.test_claude_mode_opt_in` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::targets_from_config; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_complete_window` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::project_complete; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_skip_pairs_drops_only_that_pair_not_the_project` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::next_review, planner.rs::pair_key; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_focus_project_goes_first` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::next_review, planner.rs::pool_focus; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_order_partial_then_never_then_oldest` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::next_review; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_unchanged_head_is_not_reviewed_again_after_the_window` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::next_review; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_busy_running_disabled_and_empty` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::next_review; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_attempt_cap` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::next_review; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPlanner.test_evren_single_attempt_per_window` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::MAX_ATTEMPTS, targets.rs::max_attempts, planner.rs::next_review; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestUncountedAttempts.test_restart_cancel_spawn_do_not_consume_attempt` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::next_review; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestUncountedAttempts.test_single_word_denetlenmemistir_is_not_incomplete` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::report_incomplete; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPoolSync.test_sync` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: planner.rs::pool_sync; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestParse.test_findings` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: parse.rs::parse_findings; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestParse.test_findings_relaxed_forms` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: parse.rs::parse_findings (önem notu + başlıksız üç alan, `cef7a980`); Rust testi cops-review-core tests/helpers.rs::findings_relaxed_forms |
| `test_review.TestParse.test_prompt` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: prompts.rs::LensRegistry::build_review_prompt, parse.rs::parse_findings; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestRedactLabel.test_redact` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: redact.rs::redact_secrets; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestRedactLabel.test_agy_label` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: agy.rs::agy_label_ok; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestPathsAndStores.test_paths` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_custom_id_vectors |
| `test_review.TestPathsAndStores.test_review_path` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.review_path |
| `test_review.TestPathsAndStores.test_history_and_pool_roundtrip` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.load_pool, review.pool_enabled, review.save_pool, review.update_pair |
| `test_review.TestPathsAndStores.test_running_without_started_at_does_not_carry_old_window_attempts` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.update_pair |
| `test_review.TestPathsAndStores.test_findings_store` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.add_findings, review.load_findings, review.parse_findings |
| `test_review.TestPathsAndStores.test_findings_dedup_by_key` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.add_findings, review.load_findings, review.parse_findings |
| `test_review.TestPathsAndStores.test_dedup_canonical_prefers_live_over_refuted` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.add_findings, review.load_findings, review.parse_findings, review.save_findings |
| `test_review.TestPathsAndStores.test_dedup_same_report_never_and_undup` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.add_findings, review.decide_finding, review.load_findings |
| `test_review.TestPathsAndStores.test_findings_fid_collision_prefix_case_severity` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.add_findings, review.finding_key, review.load_findings |
| `test_review.TestPathsAndStores.test_finding_key_folds_turkish_case_and_accents` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.finding_key |
| `test_review.TestPathsAndStores.test_planner_survives_corrupt_history_numbers` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review._num |
| `test_review.TestConfigRole.test_defaults_and_settings` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_review.TestClaudeArgv.test_claude_argv_read_only_and_prompt_first` | AÇIK (taşınmadı ya da kısmen): claude review koşusunun argv'si (salt okunur araç listesi, yasak yollar) `web_review.claude_argv`; saf ama koşucuya ait, iz T8 (`commands/web_review.py`) |
| `test_review.TestClaudeArgv.test_claude_argv_denies_every_forbidden_path_at_tool_level` | AÇIK (taşınmadı ya da kısmen): claude review koşusunun argv'si (salt okunur araç listesi, yasak yollar) `web_review.claude_argv`; saf ama koşucuya ait, iz T8 (`commands/web_review.py`) |
| `test_review.TestCodexArgv.test_codex_argv_read_only` | AÇIK (taşınmadı ya da kısmen): codex review argv'si (read-only) `web_review.codex_argv`; saf, iz T8 (`commands/web_review.py`) |
| `test_review.TestCopilotMode.test_argv_read_only_and_prompt` | AÇIK (taşınmadı ya da kısmen): copilot review argv'si (izin/ret araç listeleri) `web_review.copilot_argv`; saf, iz T8 (`commands/web_review.py`) |
| `test_review.TestCopilotMode.test_targets_and_effort_path` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::MODES, paths.rs::effort_for, targets.rs::targets_from_config; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestCopilotMode.test_monthly_quota_is_a_limit` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::is_daily_limit; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestRequeueStaleVerify.test_stale_goes_back_then_gives_up` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: flow.rs::VERIFY_MAX_TRIES, flow.rs::VERIFY_REQUEUE_SECONDS, flow.rs::requeue_stale_verify; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestRequeueStaleVerify.test_self_verify_and_other_states_untouched` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: flow.rs::requeue_stale_verify; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestUsageSummary.test_sums_per_project_and_target` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::usage_summary; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestRedactLeaks.test_leaks_closed` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: redact.rs::redact_secrets; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestRedactLeaks.test_plain_text_untouched` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: redact.rs::redact_secrets; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestDsnRedact.test_dsn_password_masked_and_learned` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: redact.rs::dsn_passwords, redact.rs::redact_secrets; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestDsnRedact.test_redact_learns_dsn_password_from_same_text` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: redact.rs::redact_secrets; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestDsnRedact.test_iolog_learns_across_events` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` dosyaya yazarken olaylar arası parola öğrenme; dosya G/Ç'si, iz T8 (`commands/web_review.py`) |
| `test_review.TestEffortPairs.test_same_model_two_efforts_are_separate_pairs` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: paths.rs::draft_path, paths.rs::effort_for, planner.rs::pair_key, paths.rs::review_path, targets.rs::split_spec, targets.rs::targets_from_config; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TerminateReapsTest.test_wait_after_sigkill` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review._terminate` alt süreci SIGKILL sonrası bekliyor mu; süreç yönetimi, iz T8 (`commands/web_review.py`) |
| `test_review.TestReviewSmallFixes.test_report_incomplete_recognizes_parser_heading_forms` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: parse.rs::parse_findings, report.rs::report_incomplete; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestReviewSmallFixes.test_usage_summary_ignores_unreadable_file` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::usage_summary; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestDsnEdgeCases.test_uppercase_scheme_and_special_chars_in_password` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: redact.rs::dsn_passwords, redact.rs::redact_secrets; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.TestLearnedPasswordLength.test_short_learned_password_does_not_corrupt_text` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: redact.rs::redact_secrets; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.ExportNoLocalPathTest.test_absolute_path_outside_root_is_shortened` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: export.rs::export_lines; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.R10SubMigrationTest.test_moves_only_post_switch_claude_pairs` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: store.rs::R10_SUB_SINCE, store.rs::migrate_r10_sub; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review.R10SubMigrationTest.test_idempotent` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: store.rs::R10_SUB_SINCE, store.rs::migrate_r10_sub; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_bad_records.BadRecordTest.test_blocked_modes_skips_bad_until` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `limits.rs::blocked_modes` (docs/rs-rev.md) |
| `test_review_bad_records.BadRecordTest.test_same_bad_record_logged_once` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `limits.rs::blocked_modes` (docs/rs-rev.md) |
| `test_review_bad_records.BadRecordTest.test_migrate_skips_bad_started_at` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `store.rs::R10_SUB_SINCE`, `store.rs::migrate_r10_sub` (docs/rs-rev.md) |
| `test_review_bad_records.BadRecordTest.test_requeue_skips_bad_numbers` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `flow.rs::requeue_stale_verify` (docs/rs-rev.md) |
| `test_review_bad_records.BadRecordTest.test_non_object_pair_record_is_not_an_attempt` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `targets.rs::counts_as_attempt` (docs/rs-rev.md) |
| `test_review_bad_records.BadRecordTest.test_update_pair_replaces_non_object_record` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.pair_key, review.save_history, review.update_pair |
| `test_review_bad_records.BadRecordTest.test_reconcile_blocks_with_bad_until` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `planner.rs::agy_pool`, `limits.rs::reconcile_agy_blocks`, `limits.rs::reconcile_copilot_blocks` (docs/rs-rev.md) |
| `test_review_bad_records.BadRecordTest.test_usage_summary_skips_bad_seconds` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `report.rs::usage_summary` (docs/rs-rev.md) |
| `test_review_bad_records.BadRecordTest.test_usage_cost_skips_non_utf8_line` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `report.rs::usage_cost_usd` (docs/rs-rev.md) |
| `test_review_bad_records.CorruptStoreTest.test_write_refused_and_file_untouched` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, review.save_history, review.save_pool |
| `test_review_bad_records.CorruptStoreTest.test_decide_on_corrupt_findings_names_the_store_not_the_finding` | gereksiz (bu crate'te sınanacak saf çağrı yok): rs/rev `cops-review-core` karşılıyor: `store.rs::ReviewStore::decide_finding` (docs/rs-rev.md) |
| `test_review_bad_records.CorruptStoreTest.test_update_pair_refused_on_corrupt_history` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.update_pair |
| `test_review_bad_records.CorruptStoreTest.test_missing_and_healthy_stores_are_written` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings, review.save_findings, review.save_history, review.save_pool |
| `test_review_bad_records.CorruptStoreTest.test_corrupt_backup_not_repeated` | gereksiz (bu crate'te sınanacak saf çağrı yok): G/Ç: `steward._corrupt_backup` (bozuk dosyanın kanıt kopyası); review payı rs/rev `cops-review-core` `store.rs::backed_up` (docs/rs-rev.md), değnekçi deposu tarafı iz T10 |
| `test_review_cleanup_fixes.FindingKeyTest.test_markdown_link_where_same_key_as_plain` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: store.rs::finding_key; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_cleanup_fixes.FindingKeyTest.test_different_file_or_title_differs` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: store.rs::finding_key; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_cleanup_fixes.ConditionalNoteTest.test_turkish_conditions` | tour::is_conditional_note_vectors |
| `test_review_duration_summary.DurationTest.test_run_seconds` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: store.rs::run_seconds (o testte değil, başka testte karşılaştırılıyor); dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_duration_summary.DurationTest.test_update_pair_records_seconds_in_runs` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.ReviewTarget, review.load_history, review.update_pair |
| `test_review_duration_summary.DurationTest.test_duration_summary` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::duration_summary; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_duration_summary.StaleTextTest.test_where_relpath` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: export.rs::where_relpath; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_duration_summary.StaleTextTest.test_stale_reason_text` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: export.rs::stale_reason_text; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_duration_summary.ClaudeJsonTest.test_argv_json_flag_only_for_review` | AÇIK (taşınmadı ya da kısmen): `web_review.claude_argv/_extract_text/claude_usage_event` claude JSON çıktısı ayrıştırma; saf, iz T8 (`commands/web_review.py`) |
| `test_review_duration_summary.ClaudeJsonTest.test_extract_and_usage` | AÇIK (taşınmadı ya da kısmen): `web_review.claude_argv/_extract_text/claude_usage_event` claude JSON çıktısı ayrıştırma; saf, iz T8 (`commands/web_review.py`) |
| `test_review_duration_summary.ClaudeJsonTest.test_non_json_and_errors_fall_back` | AÇIK (taşınmadı ya da kısmen): `web_review.claude_argv/_extract_text/claude_usage_event` claude JSON çıktısı ayrıştırma; saf, iz T8 (`commands/web_review.py`) |
| `test_review_duration_summary.CodexUsageTest.test_parse` | AÇIK (taşınmadı ya da kısmen): `web_review.codex_usage_event` codex stderr kullanım ayrıştırma; saf, iz T8 (`commands/web_review.py`) |
| `test_review_duration_summary.CodexUsageTest.test_summary_totals_without_invented_split` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::usage_summary; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_duration_summary.RunDurTest.test_run_dur` | AÇIK (taşınmadı ya da kısmen): `commands/steward._run_dur` süre biçimlendirme; saf CLI yardımcısı, iz T6 |
| `test_review_findings_flow.TestAutoFindings.test_done_review_records_findings_as_new` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.run_job |
| `test_review_findings_flow.TestExportStaleCheck.test_stale_reason_pure` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.stale_reason |
| `test_review_findings_flow.TestExportStaleCheck.test_stale_finding_not_exported_and_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestExportStaleCheck.test_changed_after_review_is_marked` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestScanVerdicts.test_only_real_line_start` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: parse.rs::scan_verdicts; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_findings_flow.TestVerify.test_verify_sends_via_owner_human_directive_and_marks` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+33) |
| `test_review_findings_flow.TestVerify.test_closed_project_is_explicit_error_and_nothing_sent` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16) |
| `test_review_findings_flow.TestVerify.test_busy_or_subagent_defers` | gates::directive_defer_reason_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+31) |
| `test_review_findings_flow.TestVerify.test_remote_routed_to_its_host_unknown_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+16) |
| `test_review_findings_flow.TestVerdicts.test_verdict_from_owner_session_applied_once` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+46) |
| `test_review_findings_flow.TestVerdicts.test_code_block_example_not_counted` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+46) |
| `test_review_findings_flow.TestVerdicts.test_other_session_source_rejected` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+46) |
| `test_review_findings_flow.TestVerdicts.test_baseline_text_not_reprocessed` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+46); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.mark_verify_sent, review.save_findings, review.text_hash |
| `test_review_findings_flow.TestVerdicts.test_ambiguous_sessions_not_read` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+46) |
| `test_review_findings_flow.TestExportUnverifiedToRtodo.test_split_by_kind_and_note_and_state` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestExportUnverifiedToRtodo.test_unknown_kind_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15) |
| `test_review_findings_flow.TestDecideExport.test_approve_rules` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestDecideExport.test_export_only_approved_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestDecideExport.test_export_tbd_and_remote_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestRemoteExport.test_remote_export_once_and_sensitive_skipped` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestRemoteExport.test_remote_stale_finding_rejected_not_written` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestRemoteExport.test_remote_unreadable_source_does_not_block_export` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestRemoteExport.test_remote_missing_file_stops_and_reports` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestRemoteExport.test_remote_sensitive_finding_skipped` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings, review.save_findings |
| `test_review_findings_flow.TestRemoteExport.test_no_driver_is_error_not_crash` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestRemoteExportRealDriver.test_real_driver_writes_once_and_marks_exported` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestRemoteExportRealDriver.test_real_driver_conflict_between_reads_leaves_finding_approved` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestGates.test_brain_actor_rejected_on_all_new_posts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15) |
| `test_review_findings_flow.TestGates.test_non_reviewer_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_review_findings_flow.TestGates.test_reviewer_target_refusal_unchanged` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._target |
| `test_review_findings_flow.TestCli.test_cli_maps` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15) |
| `test_review_findings_flow.TestEvrenRemoteExportE2E.test_report_to_remote_todo_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestEvrenRemoteExportE2E.test_busy_session_written_but_not_notified` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestEvrenRemoteExportE2E.test_write_failure_keeps_approved_for_retry` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestEvrenRemoteExportE2E.test_conflict_during_export_keeps_approved` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestEvrenRemoteExportE2E.test_transient_conflict_retries_once_and_succeeds` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings |
| `test_review_findings_flow.TestAutoApprove.test_held_sensitive_finding_notifies_owner_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_approve |
| `test_review_findings_flow.TestAutoApprove.test_level_1_approves_only_verified_p3_without_secrets` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_approve |
| `test_review_findings_flow.TestAutoApprove.test_level_2_adds_p2_but_never_p1_unclear_or_secret` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_approve |
| `test_review_findings_flow.TestAutoApprove.test_level_3_approves_all_but_secret_and_unclear` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_approve |
| `test_review_findings_flow.TestAutoApprove.test_off_and_tick_wiring` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, settings.save_settings, web_review.auto_approve |
| `test_review_findings_flow.TestAutoExport.test_off_by_default_writes_nothing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_on_exports_to_todo_only_never_tbd` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_unclear_goes_to_tbd_after_todo` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_already_in_file_is_not_written_twice` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_sensitive_and_remote_are_skipped` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_body_secret_is_exported_without_body` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_secret_skip_is_loud_once_and_listed_for_manual_export` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, steward.tail_log, web_review.auto_export, web_review.manual_export_needed, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_word_only_finding_is_auto_written_redacted` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_review.export_sensitive, web_review.manual_export_needed, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_one_project_per_tick_and_error_continues` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_exception_is_logged_and_next_project_goes` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.auto_export, web_steward.steward_config |
| `test_review_findings_flow.TestAutoExport.test_review_tick_runs_it_when_on` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, settings.save_settings |
| `test_review_findings_flow.TestAutoVerify.test_sends_once_per_tick_and_marks` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.sync_pool, web_steward.auto_review_verify, web_steward.steward_config |
| `test_review_findings_flow.TestAutoVerify.test_stale_waiting_does_not_block` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, identity::brain_name_for_vectors (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.sync_pool, web_steward.auto_review_verify, web_steward.steward_config |
| `test_review_findings_flow.TestAutoVerify.test_off_and_busy_send_nothing` | gates::directive_defer_reason_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.sync_pool, web_steward.auto_review_verify, web_steward.steward_config |
| `test_review_findings_flow.TestBeforeTbd.test_writes_only_unclear_and_refuted_once_and_hides_secrets` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.before_tbd |
| `test_review_findings_flow.TestBeforeTbd.test_off_when_dir_empty_or_missing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.before_tbd |
| `test_review_findings_flow.TestBeforeTbd.test_tick_wiring` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, settings.save_settings |
| `test_review_findings_flow.StoreReportsTest.test_copies_report_and_usage_once_and_skips_private_traces` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.store_reports` rapor/kullanım/io dosyalarını depoya kopyalayıp maskeler; dosya G/Ç'si, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestIoLog.test_incremental_and_roles` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` / `io_to_messages` / `_read_io_file`: koşu günlüğünün artımlı yazımı, parça sınırında maskeleme, kırpma, okuma; dosya G/Ç'li koşucu sınıfı, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestIoLog.test_stdout_secret_split_across_chunks_is_redacted` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` / `io_to_messages` / `_read_io_file`: koşu günlüğünün artımlı yazımı, parça sınırında maskeleme, kırpma, okuma; dosya G/Ç'li koşucu sınıfı, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestIoLog.test_stdout_stream_flush_emits_held_tail_and_nonstream_unchanged` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` / `io_to_messages` / `_read_io_file`: koşu günlüğünün artımlı yazımı, parça sınırında maskeleme, kırpma, okuma; dosya G/Ç'li koşucu sınıfı, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestIoLog.test_plain_stderr_is_system_when_not_a_delta_stream` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` / `io_to_messages` / `_read_io_file`: koşu günlüğünün artımlı yazımı, parça sınırında maskeleme, kırpma, okuma; dosya G/Ç'li koşucu sınıfı, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestIoLog.test_split_prefix_and_secret` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` / `io_to_messages` / `_read_io_file`: koşu günlüğünün artımlı yazımı, parça sınırında maskeleme, kırpma, okuma; dosya G/Ç'li koşucu sınıfı, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestIoLog.test_trim_note` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` / `io_to_messages` / `_read_io_file`: koşu günlüğünün artımlı yazımı, parça sınırında maskeleme, kırpma, okuma; dosya G/Ç'li koşucu sınıfı, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestIoLog.test_bad_line_tolerated` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.IoLog` / `io_to_messages` / `_read_io_file`: koşu günlüğünün artımlı yazımı, parça sınırında maskeleme, kırpma, okuma; dosya G/Ç'li koşucu sınıfı, iz T8 (`commands/web_review.py`) |
| `test_review_io_history.TestRunWritesIo.test_persisted_after_done_and_cancel` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.io_path_for |
| `test_review_io_history.TestRunWritesIo.test_error_keeps_io_and_redacts_stdout` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.io_path_for |
| `test_review_io_history.TestRunWritesIo.test_stream_flags_gated` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_review_io_history.TestRunWritesIo.test_real_pipes_stream_and_heartbeat` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.io_path_for |
| `test_review_io_history.TestRunWritesIo.test_budget_flags_gated_and_configurable` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_review_io_history.TestRunWritesIo.test_create_dir_flag_and_draft_recovery` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.draft_path, review.parse_findings |
| `test_review_io_history.TestRunWritesIo.test_findings_written_as_found_survive_a_cut_run` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.finding_paths, review.parse_findings |
| `test_review_io_history.TestRunWritesIo.test_streamed_report_recovery_on_empty_stdout` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.parse_findings, web_review.IoLog |
| `test_review_io_history.TestRunWritesIo.test_status_path_flag_per_run_only_when_binary_knows_it` | gereksiz (bu crate'te sınanacak saf çağrı yok): reviewer koşucusunun (`web_review.run_job`) argv kuruluşu; koşucu Rust'a taşınırken `--status-path` de taşınacak (TBD#357), iz T8 |
| `test_review_io_history.TestRunWritesIo.test_report_and_draft_mask_password_learned_from_stream` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.draft_path |
| `test_review_io_history.TestRunWritesIo.test_recovered_text_with_clean_exit_is_partial_not_done` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_review_io_history.TestRunWritesIo.test_no_findings_report_recovered_from_stream` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.IoLog |
| `test_review_io_history.TestRunWritesIo.test_deltas_memory_bounded_keeps_tail_report` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.IoLog |
| `test_review_io_history.TestRunWritesIo.test_recover_draft_atomic_and_ignores_symlink` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.draft_path, web_review._recover_draft |
| `test_review_io_history.TestRunWritesIo.test_tool_call_cap_and_usage_log_flags` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_review_io_history.TestRunWritesIo.test_script_read_flag_is_on_by_default_and_read_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_review_io_history.TestRunWritesIo.test_effective_wall_secs_keeps_wrap_up_margin` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.effective_wall_secs |
| `test_review_io_history.TestRunWritesIo.test_wall_and_request_timeout_flags` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_review_io_history.TestRunWritesIo.test_max_output_tokens_flag` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_review_io_history.TestRunWritesIo.test_recover_leaves_io` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.update_pair, web_review.io_path_for, web_review.recover_on_start |
| `test_review_io_history.TestChatApi.test_chat_conversion_and_runs_row` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.review_path, review.update_pair, web_review.io_path_for, web_steward.http_get |
| `test_review_io_history.TestChatApi.test_runs_are_newest_first_across_projects` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.review_path, review.update_pair, web_review.io_path_for, web_steward.http_get |
| `test_review_io_history.TestChatApi.test_result_without_stream_is_answer` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.io_to_messages |
| `test_review_io_history.TestChatApi.test_path_security` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.review_path, review.update_pair, web_review.io_path_for, web_steward.http_get |
| `test_review_io_history.TestChatApi.test_needs_reviewer` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get |
| `test_review_io_history.TestChatApi.test_live_by_pair_no_client_path` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.review_path, review.update_pair, web_review.io_path_for, web_steward.http_get |
| `test_review_io_history.TestNaming.test_review_title` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::review_title; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_io_history.TestNaming.test_steward_title_and_badge` | identity::badge_edges, identity::derived_of_vectors, identity::p_project_key, identity::steward_badge_vectors (+1) |
| `test_review_io_history.ReportIncompleteTests.test_budget_exhausted_without_finding_is_incomplete` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::report_incomplete; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_io_history.ReportIncompleteTests.test_real_findings_or_clean_reports_are_not` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::report_incomplete; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_model_health.TestHealth.test_limit_runs_do_not_count_and_candidates_need_min_runs` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::model_health; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_model_health.TestHealth.test_old_runs_are_outside_the_window` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::model_health; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_model_health.TestHealth.test_digest_lists_only_non_excluded_candidates` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: report.rs::health_digest, report.rs::model_health; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_model_health.TestExclusion.test_toggle_and_targets_filter` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::targets_from_config, targets.rs::toggle_excluded; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_model_health.TestHttp.test_human_only_and_validation` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_review_exclude` ucu: beyin aktörü reddi ve girdi doğrulama; HTTP ucu, iz T8/T10 |
| `test_review_remote.PureTest.test_parse_answer` | AÇIK (taşınmadı ya da kısmen): sahibin uzak review cevabını yorumlayan `review_remote.parse_answer` (yerel/uzak/vazgeç); saf. rs-stew `answer_question` bunu `review_where: true` ile çağırana bırakır (bkz. grup 1 notu); hiçbir dal taşımadı, iz T8 |
| `test_review_remote.PureTest.test_parse_answer_long_free_text_starting_with_no_is_not_off` | AÇIK (taşınmadı ya da kısmen): sahibin uzak review cevabını yorumlayan `review_remote.parse_answer` (yerel/uzak/vazgeç); saf. rs-stew `answer_question` bunu `review_where: true` ile çağırana bırakır (bkz. grup 1 notu); hiçbir dal taşımadı, iz T8 |
| `test_review_remote.PureTest.test_parse_answer_keyword_beats_path` | AÇIK (taşınmadı ya da kısmen): sahibin uzak review cevabını yorumlayan `review_remote.parse_answer` (yerel/uzak/vazgeç); saf. rs-stew `answer_question` bunu `review_where: true` ile çağırana bırakır (bkz. grup 1 notu); hiçbir dal taşımadı, iz T8 |
| `test_review_remote.PureTest.test_parse_answer_word_boundary` | AÇIK (taşınmadı ya da kısmen): sahibin uzak review cevabını yorumlayan `review_remote.parse_answer` (yerel/uzak/vazgeç); saf. rs-stew `answer_question` bunu `review_where: true` ile çağırana bırakır (bkz. grup 1 notu); hiçbir dal taşımadı, iz T8 |
| `test_review_remote.PureTest.test_prepare_copy_updates_and_refuses_dirty` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review_remote.prepare_copy`: gerçek git klonunda ff-only güncelleme, kirli ağaç reddi; alt süreç, iz T8 |
| `test_review_remote.PureTest.test_prepare_copy_stops_on_divergence` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review_remote.prepare_copy` ayrışmış dalda durur; alt süreç, iz T8 |
| `test_review_remote.RemoteFlowTest.test_set_where_from_panel` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_review.remote_block_reason, web_review.remote_where_rows, web_review.review_state, web_review.set_where (+1) |
| `test_review_remote.RemoteFlowTest.test_unknown_choice_blocks_review_and_asks_the_owner_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, web_review.ask_remote_choice, web_review.pool_action, web_review.remote_block_reason (+1) |
| `test_review_remote.RemoteFlowTest.test_local_answer_enables_the_copy_and_runs_there` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, web_review.ask_remote_choice, web_review.local_owned_names, web_review.manual_run (+2) |
| `test_review_remote.RemoteFlowTest.test_dirty_copy_blocks_manual_run_and_tick_logs_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_review.manual_run, web_review.review_tick, web_steward.steward_config |
| `test_review_remote.RemoteFlowTest.test_off_answer_stops_asking_and_remote_is_recorded_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, web_review.ask_remote_choice, web_review.remote_block_reason, web_steward.steward_config |
| `test_review_remote.RemoteFlowTest.test_remote_mode_tick_starts_job_with_empty_cwd_when_ready` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.local_owned_names, web_review.review_tick, web_steward.steward_config |
| `test_review_remote.RemoteFlowTest.test_remote_mode_tick_waits_when_gates_say_no` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.review_tick, web_steward.steward_config |
| `test_review_remote.RemoteFlowTest.test_remote_mode_accepts_only_evren_targets` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.manual_run, web_steward.steward_config |
| `test_review_remote.RemoteFlowTest.test_remote_run_job_end_to_end_writes_report_and_stops_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.steward_config |
| `test_review_remote.RemoteFlowTest.test_recover_on_start_skips_live_job_of_this_process` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._Job, web_review.recover_on_start |
| `test_review_remote.RemoteFlowTest.test_sweep_closes_orphan_only_when_no_live_job_and_is_throttled` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._Job, web_review.sweep_remote |
| `test_review_remote.RemoteFlowTest.test_unrecognized_answer_reasks_only_after_retry_window` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, web_review.ask_remote_choice, web_steward.steward_config |
| `test_review_remote.RemoteFlowTest.test_invalid_values_are_ignored_by_upsert` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_review_remote.FirstPollRaceTest.test_early_running_false_is_not_a_dead_run` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review_remote_run.RemoteReviewProc` uzak oturum yoklama döngüsü (sahte sürücü/saat): erken 'çalışmıyor' ölü sayılmaz; koşucu, iz T8 |
| `test_review_remote.FirstPollRaceTest.test_running_false_after_grace_still_ends_run` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review_remote_run.RemoteReviewProc` uzak oturum yoklama döngüsü (sahte sürücü/saat): erken 'çalışmıyor' ölü sayılmaz; koşucu, iz T8 |
| `test_review_self_verify.SelfVerifyTest.test_verdicts_applied_session_not_woken` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_failure_returns_to_new_then_unclear_after_max_tries` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_apply_verdicts_exception_requeues_not_stuck` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_timeout_kills_and_requeues` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_concurrent_calls_same_project_only_one_starts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_missing_verdict_line_requeues_only_that_finding` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_recover_returns_orphaned_self_verify_to_new` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.mark_verify_sent, web_review.recover_self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_recover_also_returns_orphaned_remote_verify_to_new` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.mark_verify_sent, web_review.recover_self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_recover_leaves_live_remote_verify_alone` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.mark_verify_sent, web_review.recover_self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_process_verdicts_ignores_self_sessions` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.mark_verify_sent, web_review.process_verdicts, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_http_verify_and_auto_verify_use_self_mode` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.sync_pool, web_steward.auto_review_verify |
| `test_review_self_verify.SelfVerifyTest.test_bulk_approve_only_verified_filtered` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.save_findings, web_review.bulk_decide, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_bulk_endpoint_is_human_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_review_self_verify.SelfVerifyTest.test_default_verifier_is_claude_sonnet` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.verify_model, web_review.verify_provider |
| `test_review_self_verify.SelfVerifyTest.test_codex_verifier_read_only_argv` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_evren_verifier_waits_for_running_evren_review_and_has_no_allow_flags` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_missing_model_is_busy_not_marked` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.self_verify, web_review.verify_candidates |
| `test_review_self_verify.SelfVerifyTest.test_config_accepts_provider_and_single_model` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.verify_model, web_steward.http_config, web_steward.steward_config |
| `test_review_slots.TestParseSlots.test_parse` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: targets.rs::parse_slots; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.TestTakeSlot.test_single_mode_one_job` | AÇIK (taşınmadı ya da kısmen): `web_review._take_slot` tek iş yuvası kararı (süreç içi tablo), iz T8 (`commands/web_review.py`) |
| `test_review_slots.TestTakeSlot.test_slots` | AÇIK (taşınmadı ya da kısmen): `web_review._take_slot/_release_slot` mod başına yuva ve aynı proje yasağı (süreç içi tablo), iz T8 (`commands/web_review.py`) |
| `test_review_slots.TestTakeSlot.test_agy_home_per_slot` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.agy_home` yuva başına HOME dizini kurar; dosya sistemi, iz T8 (`commands/web_review.py`) |
| `test_review_slots.TestSlotsTick.test_default_single_job` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_slot_counts_per_mode` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_same_project_never_twice` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_zero_slot_mode_never_starts_and_running_survives` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.manual_run, web_review.review_state, web_review.review_tick, web_review.running_keys |
| `test_review_slots.TestSlotsTick.test_remote_project_only_evren` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_evren_review_not_started_while_evren_self_verify_runs` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_single_job_mode_also_skips_evren_during_verify` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_quota_blocked_target_skipped` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.set_block, settings.save_settings, web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_freed_slot_refilled_next_tick` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.update_pair, settings.save_settings, web_review.review_tick |
| `test_review_slots.TestSlotsTick.test_min_gap_one_start_per_tick` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick |
| `test_review_slots.TestAgyHomeTokenPrivate.test_token_copy_is_0600_never_wider_and_replaces_symlink` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.agy_home` OAuth belirteci kopyasının 0600 kipi ve symlink değiştirme; dosya sistemi, iz T8 (`commands/web_review.py`) |
| `test_review_slots.TestReportFilesPrivateUtf8.test_write_report_utf8_0600_and_recover_partial_0600` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review._write_report/_recover_partial` rapor dosyası kipi ve UTF-8; dosya G/Ç'si, iz T8 (`commands/web_review.py`) |
| `test_review_slots.TestClaudeIsError.test_is_error_message_is_not_a_report_but_real_report_is_kept` | AÇIK (taşınmadı ya da kısmen): `web_review._extract_text` is_error sonucunun rapor sayılmaması; saf, iz T8 (`commands/web_review.py`) |
| `test_review_slots.AgyBlockClearedBySuccessTest.test_done_after_limit_clears_pool_block` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::blocked_modes; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyBlockClearedBySuccessTest.test_done_before_block_or_other_pool_keeps_block` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::blocked_modes; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyBlockClearedBySuccessTest.test_non_agy_block_unaffected_and_planner_picks_pool_again` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::blocked_modes, planner.rs::next_review; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyBlockClearedBySuccessTest.test_set_block_records_set_at` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: store.rs::ReviewStore::set_block (o testte değil, başka testte karşılaştırılıyor); dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyUsageBlocksTest.test_parse` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::parse_agy_usage; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyUsageBlocksTest.test_blocked_until_picks_window` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::agy_pool_blocked_until, limits.rs::parse_agy_usage; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyUsageBlocksTest.test_reconcile_removes_stale_and_sets_five_hour` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::parse_agy_usage, limits.rs::reconcile_agy_blocks; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyUsageBlocksTest.test_unknown_pool_untouched` | gereksiz (bu crate'te sınanacak saf çağrı yok): `review.py` saf çekirdeği, rs/rev izinde: limits.rs::parse_agy_usage, limits.rs::reconcile_agy_blocks; dal rs/rev 40b29bf4, docs/rs-rev.md |
| `test_review_slots.AgyUsageBlocksTest.test_fetch_reads_shared_usage_state_not_own_measure` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.fetch_agy_usage` ortak `usage_state` dosyasından okuma ve bayatlık eşiği; dosya G/Ç'si, iz T8 (`commands/web_review.py`) |
| `test_review_slots.AgyUsageBlocksTest.test_refresh_skips_without_agy_targets` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.refresh_agy_blocks` agy hedefi yoksa ölçüm çağırmaz (geçmiş deposu); uygulama katmanı, iz T8 (`commands/web_review.py`) |
| `test_review_store.PureTest.test_parse_remote` | AÇIK (taşınmadı ya da kısmen): git remote adresi ayrıştırma `parse_remote`; saf, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.PureTest.test_dest_guard_fails_closed_on_check_ignore_error` | gereksiz (bu crate'te sınanacak saf çağrı yok): `dest_guard`: git alt süreciyle hedefin public repoya girip girmeyeceği (hata = kapalı); alt süreç, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.PureTest.test_dest_guard_localized_not_a_repo_is_rejected_not_open` | gereksiz (bu crate'te sınanacak saf çağrı yok): `dest_guard`: git alt süreciyle hedefin public repoya girip girmeyeceği (hata = kapalı); alt süreç, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.PureTest.test_dest_guard` | gereksiz (bu crate'te sınanacak saf çağrı yok): `dest_guard`: git alt süreciyle hedefin public repoya girip girmeyeceği (hata = kapalı); alt süreç, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.PureTest.test_unrecognized_remote_makes_repo_unknown_not_private` | gereksiz (bu crate'te sınanacak saf çağrı yok): `repo_visibility`: git/gh/glab çağrılarından görünürlük birleştirme ve önbellek; alt süreç (testte sahte), `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.PureTest.test_visibility_any_public_wins_and_cache` | gereksiz (bu crate'te sınanacak saf çağrı yok): `repo_visibility`: git/gh/glab çağrılarından görünürlük birleştirme ve önbellek; alt süreç (testte sahte), `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_dry_run_lists_without_touching_anything` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_commit_refuses_when_prv_remote_is_public_or_unverifiable` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_gitdir_visibility_classifies_remotes_fresh` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_visibility_cache_is_bounded` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_glob_chars_in_filename_are_literal` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_junk_files_skipped` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_secret_written_between_scan_and_add_is_unstaged` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_saved_page_files_dirs_are_skipped` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_act_commits_only_reviews_to_prv_and_pushes_both` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_unpushed_local_commit_is_pushed_on_next_run` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_no_commit_yet_and_nothing_new_is_noop` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_act_works_from_foreign_cwd` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.CommitTest.test_refuses_main_repo_git_dir` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commit_reviews`/`gitdir_visibility`: gerçek geçici git depolarında tarama, ekleme, commit, push, görünürlük; alt süreç ve dosya G/Ç'si, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.StoreCommitGateTest.test_off_dry_first_then_act_daily` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.store_commit` günlük off/dry/act kapısı (CommitTest kalıtımıyla aynı git düzeni); iz T8 |
| `test_review_store.ParseRemotePortTest.test_ssh_port_and_alt_hosts` | AÇIK (taşınmadı ya da kısmen): ssh portlu remote ayrıştırma `parse_remote`; saf, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_store.ParseRemotePortTest.test_unknown_not_cached` | gereksiz (bu crate'te sınanacak saf çağrı yok): `repo_visibility` bilinmeyen sonucu önbelleğe almaz; alt süreç sahte, `review_store.py` (iz T8 review deposu aktarımı) |
| `test_review_where_deleted.ReviewWhereDeletedProjectTest.test_deleted_project_is_not_recreated` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.apply_review_where_answer, steward.load_projects, steward.tail_log |
| `test_review_where_deleted.ReviewWhereDeletedProjectTest.test_existing_project_still_gets_the_answer` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges, identity::normalize_host_vectors (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.apply_review_where_answer, steward.load_projects, steward.save_projects |
| `test_shell_only_stale.RecordShellSince.test_shell_older_than_30_min_is_stale` | gereksiz (bu crate'te sınanacak saf çağrı yok): `bg_work.session_record_shell_since/shell_only_stale`: claude süreç kaydı (`sessions/<pid>.json`, /proc procStart) okuma; G/Ç, Rust eşi `cops-providers` bg_work (iz rs-prov) |
| `test_shell_only_stale.RecordShellSince.test_fresh_shell_busy_idle_or_missing_is_not_stale` | gereksiz (bu crate'te sınanacak saf çağrı yok): `bg_work.session_record_shell_since/shell_only_stale`: claude süreç kaydı (`sessions/<pid>.json`, /proc procStart) okuma; G/Ç, Rust eşi `cops-providers` bg_work (iz rs-prov) |
| `test_shell_only_stale.RecordShellSince.test_bad_timestamp_is_unknown` | gereksiz (bu crate'te sınanacak saf çağrı yok): `bg_work.session_record_shell_since/shell_only_stale`: claude süreç kaydı (`sessions/<pid>.json`, /proc procStart) okuma; G/Ç, Rust eşi `cops-providers` bg_work (iz rs-prov) |
| `test_shell_only_stale.RecordShellSince.test_busy_record_of_same_conversation_wins` | gereksiz (bu crate'te sınanacak saf çağrı yok): `bg_work.session_record_shell_since/shell_only_stale`: claude süreç kaydı (`sessions/<pid>.json`, /proc procStart) okuma; G/Ç, Rust eşi `cops-providers` bg_work (iz rs-prov) |
| `test_shell_only_stale.BlocksMessage.test_rule` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `bg_blocks_message` (+ `handover_defer_decision`, `holds_total_slot` değişmedi): Rust `world::bg_blocks_message`, el vakaları `hand_cases.py` TBD#442 bloğu (tam doğruluk tablosu + teslim/boşta dürtü) |
| `test_shell_only_stale.BlocksMessage.test_handover_still_defers` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `bg_blocks_message` (+ `handover_defer_decision`, `holds_total_slot` değişmedi): Rust `world::bg_blocks_message`, el vakaları `hand_cases.py` TBD#442 bloğu (tam doğruluk tablosu + teslim/boşta dürtü) |
| `test_shell_only_stale.DirectiveDefer.test_stale_shell_lets_directive_through` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._brain_directive_defer`: `_shell_only_stale` iken alt ajan ertelemesi kalkar; uygulama katmanı, saf kural `bg_blocks_message` vektörlerinde, iz T10 |
| `test_shell_only_stale.ExplainIdle.test_background_work_blocks` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf `explain_idle`: `bg_running` nedeni + `shell_only_stale` işareti; Rust `explain::with_session`/`explain_idle`, el vakaları `hand_cases.py` 4429 bloğu + kayıtlı vektörler |
| `test_shell_only_stale.ExplainIdle.test_stale_shell_does_not_block_and_is_flagged` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf `explain_idle`: `bg_running` nedeni + `shell_only_stale` işareti; Rust `explain::with_session`/`explain_idle`, el vakaları `hand_cases.py` 4429 bloğu + kayıtlı vektörler |
| `test_shell_only_stale.ExplainIdle.test_plain_idle_unchanged` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf `explain_idle`: `bg_running` nedeni + `shell_only_stale` işareti; Rust `explain::with_session`/`explain_idle`, el vakaları `hand_cases.py` 4429 bloğu + kayıtlı vektörler |
| `test_stated_next.Helper.test_marker_next_work` | markers::done_then_work_is_work, markers::p_bare_marker, markers::p_is_no_work_value, markers::p_unwrap_ticks (+5) |
| `test_stated_next.Helper.test_none_with_reason_is_not_work` | idletext::next_none_stated_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value, markers::p_unwrap_ticks (+3) |
| `test_stated_next.Keepwarm.test_keepwarm_sends_devam_with_next_not_ok` | idletext::next_work_hint_vectors, idletext::one_line_vectors, idletext::turn_failed_vectors, markers::done_then_work_is_work (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.keepwarm_text |
| `test_stated_next.IdleNudge.test_nudges_with_stated_next_even_with_empty_todo_and_ask_marker` | idle::plan_claude_idle_vectors, idletext::one_line_vectors, idletext::turn_failed_vectors, markers::done_then_work_is_work (+8) |
| `test_stated_next.IdleNudge.test_no_next_empty_todo_no_nudge_as_before` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+13) |
| `test_stated_next.IdleNudge.test_none_with_reason_gets_no_nudge` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+15) |
| `test_stated_next.IdleNudge.test_chain_limit_still_applies` | idle::plan_claude_idle_vectors, idletext::one_line_vectors, idletext::turn_failed_vectors, markers::done_then_work_is_work (+8) |
| `test_stated_next.TourItem.test_prompt_shows_stated_next_and_contradiction` | prompts::build_tour_prompt_vectors, prompts::p_clip |
| `test_statedocs_writers.WritersShadowTests.test_name_for` | gereksiz (bu crate'te sınanacak saf çağrı yok): `statedocs` ad/kip davranışı, rs/state izinde `parity.rs::statedocs_modes_with_python` (dal rs/state 544c7846, docs/rs-state.md) |
| `test_statedocs_writers.WritersShadowTests.test_steward_save_load_shadow` | gereksiz (bu crate'te sınanacak saf çağrı yok): `steward._save_json/_load_json` dosya+DB yazımı (out_of_scope G/Ç); rs/state eşlemesi bunu T10'a bırakıyor |
| `test_statedocs_writers.WritersShadowTests.test_steward_corrupt_backup_kept_and_db_recovers` | gereksiz (bu crate'te sınanacak saf çağrı yok): bozuk dosyada DB kopyası ve kanıt yedeği: rs/state `parity_statedocs.rs::dual_read_branches` (dal rs/state 544c7846, docs/rs-state.md); `steward._load_json`ın yedek adı T10 |
| `test_statedocs_writers.WritersShadowTests.test_non_ready_docs_stay_file_even_in_db_mode` | gereksiz (bu crate'te sınanacak saf çağrı yok): `statedocs` ad/kip davranışı, rs/state izinde `parity.rs::statedocs_modes_with_python` (dal rs/state 544c7846, docs/rs-state.md) |
| `test_statedocs_writers.WritersShadowTests.test_ready_docs_db_only_in_db_mode` | gereksiz (bu crate'te sınanacak saf çağrı yok): `statedocs` ad/kip davranışı, rs/state izinde `parity.rs::statedocs_modes_with_python` (dal rs/state 544c7846, docs/rs-state.md) |
| `test_statedocs_writers.WritersShadowTests.test_mocked_writer_never_touches_db_or_file` | gereksiz (bu crate'te sınanacak saf çağrı yok): taklit edilen Python yazıcısı DB/dosyaya dokunmaz (monkeypatch korumasına özgü); rs/state: Rust'ta yazıcı enjeksiyonu yok, ayrı koruma `guard.rs` |
| `test_statedocs_writers.WritersShadowTests.test_instances_shadow` | gereksiz (bu crate'te sınanacak saf çağrı yok): instances yazımının DB gölgesi, rs/state izinde `parity_roster.rs::instances_dual_shadow` (dal rs/state 544c7846, docs/rs-state.md) |
| `test_steward_advance.TodoStatusTest.test_open_done_missing_and_path_safety` | AÇIK (taşınmadı ya da kısmen): `todo_status`: TODO satırı durumu ve proje klasörü dışına/symlink kaçışı reddi (dosya okur); `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.TodoStatusTest.test_candidates_only_exported` | AÇIK (taşınmadı ya da kısmen): `candidates` yalnız exported ve gizli desensiz bulgular; `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.TodoStatusTest.test_secret_findings_are_held_back` | AÇIK (taşınmadı ya da kısmen): `candidates` yalnız exported ve gizli desensiz bulgular; `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.PlanTest.test_p1_first_batch_limit_and_single_action` | prompts::p_is_project_session, world::pick_delivery_view_vectors, world::plan_deliveries_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_advance.plan_advance_deliveries |
| `test_steward_advance.PlanTest.test_only_own_open_and_idle` | prompts::p_is_project_session, world::pick_delivery_view_vectors, world::plan_deliveries_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_advance.plan_advance_deliveries |
| `test_steward_advance.PlanTest.test_resend_policy` | prompts::p_is_project_session, world::pick_delivery_view_vectors, world::plan_deliveries_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_advance.plan_advance_deliveries |
| `test_steward_advance.PlanTest.test_message_carries_authority_limits` | AÇIK (taşınmadı ya da kısmen): `build_advance_message` yetki sınırı metni (TR/EN); `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.RemoteAdvanceTest.test_remote_candidates_take_approved_without_todo_check` | AÇIK (taşınmadı ya da kısmen): uzak adaylar, `todo_status_text`, uzak ileti metni; `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.RemoteAdvanceTest.test_remote_secret_in_body_is_stripped_not_held` | AÇIK (taşınmadı ya da kısmen): uzak adaylar, `todo_status_text`, uzak ileti metni; `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.RemoteAdvanceTest.test_plan_delivers_to_remote_view_and_sends_once` | prompts::p_is_project_session, world::pick_delivery_view_vectors, world::plan_deliveries_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_advance.plan_advance_deliveries |
| `test_steward_advance.RemoteAdvanceTest.test_remote_todo_state_tracks_and_resends` | prompts::p_is_project_session, world::pick_delivery_view_vectors, world::plan_deliveries_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_advance.candidates, steward_advance.plan_advance_deliveries |
| `test_steward_advance.RemoteAdvanceTest.test_todo_status_text` | AÇIK (taşınmadı ya da kısmen): uzak adaylar, `todo_status_text`, uzak ileti metni; `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.RemoteAdvanceTest.test_remote_message_carries_detail_and_limits` | AÇIK (taşınmadı ya da kısmen): uzak adaylar, `todo_status_text`, uzak ileti metni; `steward_advance.py`; saf planlayıcı ailesi, bu crate yalnız steward.py, iz T10 |
| `test_steward_advance.RemoteAdvanceTest.test_deliver_findings_passes_host` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._deliver_findings |
| `test_steward_advance.TickE2E.test_exported_finding_delivered_once_then_done_line_stops_it` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.tail_log, web_steward.tick_once |
| `test_steward_advance.TickE2E.test_done_line_never_sent_and_flag_off_sends_nothing` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+71); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_steward.tick_once |
| `test_steward_advance.TickE2E.test_act_mode_never_sends_secret_findings` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings, review.save_findings, web_steward.tick_once |
| `test_steward_advance.TickE2E.test_observe_mode_only_logs_would` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_steward.tick_once |
| `test_steward_advance.TickE2E.test_observe_does_not_change_state_and_repeats_only_when_set_changes` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings, review.save_findings, settings.save_settings, steward.load_state, web_steward.tick_once |
| `test_steward_ago.AgoTest.test_units` | AÇIK (taşınmadı ya da kısmen): `commands/steward._ago` süre biçimi; saf CLI yardımcısı, iz T6 |
| `test_steward_answer_dialog_blocked.SendFailResult.test_dialog_reason_is_reported` | AÇIK (taşınmadı ya da kısmen): `web_steward._note_send_result/_send_fail_result` gönderim hatasının `dialog_blocked:<tür>` nedeni; web_steward'daki karar, iz T10 |
| `test_steward_answer_dialog_blocked.SendFailResult.test_plain_failure_stays_send_failed` | AÇIK (taşınmadı ya da kısmen): `web_steward._note_send_result/_send_fail_result` gönderim hatasının `dialog_blocked:<tür>` nedeni; web_steward'daki karar, iz T10 |
| `test_steward_answer_dialog_blocked.LoopGuardDeliverAnswer.test_short_pause_then_retry` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_answer_dialog_blocked.LoopGuardDeliverAnswer.test_other_kinds_keep_long_pause` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_answer_dialog_blocked.PermissionDialog.test_classified_as_permission_not_pressed` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): trust_dialog.classify, web_steward._recover_dialog; AÇIK (Rust'ta yok): trust_dialog.classify |
| `test_steward_answer_dialog_blocked.PermissionDialog.test_brain_restart_refused_while_dialog_open_but_not_when_stale` | identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._dialog_still_open, web_steward.http_restart |
| `test_steward_answer_dialog_blocked.TrustRecheckRace.test_stale_screen_after_accept_is_waited_out` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._recover_dialog` güven diyaloğu kabulünden sonra bayat ekranı bekler (tmux/saat sahte); uygulama döngüsü, iz T10 |
| `test_steward_answer_dialog_blocked.TrustRecheckRace.test_dialog_that_never_clears_still_fails` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._recover_dialog` güven diyaloğu kabulünden sonra bayat ekranı bekler (tmux/saat sahte); uygulama döngüsü, iz T10 |
| `test_steward_api_recovery.KindTest.test_classification` | recovery::api_error_kind_vectors |
| `test_steward_api_recovery.KindTest.test_network_and_cut_responses_are_retry` | recovery::api_error_kind_vectors |
| `test_steward_api_recovery.KindTest.test_brain_eai_again_gets_nudged` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.SingleSessionTest.test_backoff_nudges_then_giveup` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.SingleSessionTest.test_recovery_clears_state_and_new_error_resets` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.SingleSessionTest.test_untouched_when_busy_subagent_recent_activity_fatal_or_skipped` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.OutageTest.test_outage_single_notice_probe_then_grouped_wake` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.OutageTest.test_exhausted_outage_gives_up_instead_of_staying_silent` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.OutageTest.test_closed_probe_session_is_not_a_recovery` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.OutageTest.test_two_sessions_is_an_outage_one_is_not` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.PlanTickIntegrationTest.test_state_keys_absent_when_clean_and_present_when_stuck` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+26) |
| `test_steward_api_recovery.PlanTickIntegrationTest.test_observe_mode_does_not_apply_nudge` | observe::observe_filter_vectors, recovery::p_observe_cluster |
| `test_steward_api_recovery.ApplyTest.test_nudge_sends_devam_to_tmux_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_api_recovery.ApplyTest.test_nudge_refused_when_not_tmux_or_not_running` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_api_recovery.ApplyTest.test_giveup_and_outage_only_notify` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_api_recovery.WokenButStuckTest.test_woken_still_stuck_is_renudged_then_gives_up` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_api_recovery.WokenButStuckTest.test_state_clears_after_giveup` | recovery::api_error_kind_vectors, recovery::plan_api_recovery_vectors |
| `test_steward_append_note.AppendNote.test_merge` | AÇIK (taşınmadı ya da kısmen): `commands/steward.merge_note` not ekleme; saf CLI yardımcısı, iz T6 |
| `test_steward_append_note.AppendNote.test_appends_to_existing_and_does_not_overwrite` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/steward.cmd_set --append-note` eski notu koruyarak yazar, çakışan bayrakları reddeder; CLI, iz T6 |
| `test_steward_append_note.AppendNote.test_conflicts_refused` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/steward.cmd_set --append-note` eski notu koruyarak yazar, çakışan bayrakları reddeder; CLI, iz T6 |
| `test_steward_ask_gate.OwnerClassTest.test_plain_process_question_is_eligible` | gates::steward_ask_owner_class |
| `test_steward_ask_gate.OwnerClassTest.test_owner_only_classes` | gates::steward_ask_owner_class |
| `test_steward_ask_gate.OwnerClassTest.test_scans_options_detail_and_previous_texts` | gates::steward_ask_owner_class |
| `test_steward_ask_gate.OwnerClassTest.test_structural_classes` | gates::steward_ask_owner_class |
| `test_steward_ask_gate.OwnerClassTest.test_owner_projects_setting_and_project_note` | gates::steward_ask_owner_class |
| `test_steward_ask_gate.ConfigTest.test_defaults_and_validation` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.http_config |
| `test_steward_ask_gate.AnswerPathTest.test_off_is_unchanged_owner_only_and_hook_not_called` | gates::brain_may_answer_vectors, gates::long_texts_stay_within_regex_limits, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+29); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state |
| `test_steward_ask_gate.AnswerPathTest.test_on_allowed_closes_question_with_brain_prefix` | gates::panic_path_is_under_default_root, gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors (+34) |
| `test_steward_ask_gate.AnswerPathTest.test_on_denied_keeps_open_notifies_once_and_calls_gate_once` | gates::panic_path_is_under_default_root, gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors (+39); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state |
| `test_steward_ask_gate.AnswerPathTest.test_core_rechecks_the_three_conditions` | gates::panic_path_is_under_default_root, gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors (+39) |
| `test_steward_ask_gate.AnswerPathTest.test_missing_or_failing_hook_fails_closed` | gates::panic_path_is_under_default_root, gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors (+39) |
| `test_steward_ask_gate.AnswerPathTest.test_shadow_records_only` | gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.log_entries_for_date |
| `test_steward_ask_gate.AnswerPathTest.test_panic_turns_on_into_shadow` | gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+31) |
| `test_steward_ask_gate.AnswerPathTest.test_owner_class_never_reaches_gate` | gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+29) |
| `test_steward_ask_gate.AnswerPathTest.test_brain_cannot_defer_owner_question` | gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+29) |
| `test_steward_ask_gate.AnswerPathTest.test_owner_answer_in_between_is_not_overwritten` | gates::panic_path_is_under_default_root, gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): extensions.set_answer_gate |
| `test_steward_ask_gate.AnswerPathTest.test_answered_question_is_refused_without_gate_call` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+28) |
| `test_steward_ask_gate.TourTest.test_off_has_no_ask_items` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions |
| `test_steward_ask_gate.TourTest.test_eligible_ask_listed_owner_class_not` | gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, gates::steward_ask_tour_eligible, identity::brain_name_for_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions |
| `test_steward_ask_gate.TourTest.test_seen_limits_and_gated` | gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, gates::steward_ask_tour_eligible, identity::brain_name_for_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions |
| `test_steward_ask_gate.TourTest.test_tour_prompt_mentions_ask_item` | gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, gates::steward_ask_tour_eligible, identity::brain_name_for_vectors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions |
| `test_steward_ask_gate.TourTest.test_cut_question_items_16_others_8` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14) |
| `test_steward_ask_gate.TourTest.test_plan_tick_sends_ask_and_records_seen` | closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits, gates::steward_ask_blocked_reason, gates::steward_ask_owner_class (+43); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions |
| `test_steward_ask_gate.DecisionsAndSummaryTest.test_owner_decisions_appended_to_brain_claude_md` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward_ask.decisions_path, web_steward.ensure_workspace |
| `test_steward_ask_gate.DecisionsAndSummaryTest.test_summary_lists_brain_answers_override_and_shadow` | gates::panic_path_is_under_default_root, gates::steward_ask_blocked_reason, gates::steward_ask_owner_class, identity::brain_name_for_vectors (+39); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.summary_text |
| `test_steward_audit_p9.TestY1TransferredQuestionLink.test_old_link_with_the_previous_identity_still_finds_the_question_by_key` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.transfer_project, web_steward.http_question_page |
| `test_steward_audit_p9.TestY1TransferredQuestionLink.test_fallback_needs_the_key_not_just_the_id` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.transfer_project, web_steward.http_question_page |
| `test_steward_audit_p9.TestY1TransferredQuestionLink.test_find_question_any_prefers_the_stated_store` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._find_question_any |
| `test_steward_audit_p9.TestY1TransferredQuestionLink.test_cli_answer_reports_the_other_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.transfer_project |
| `test_steward_audit_p9.TestY2JobsAck.test_ack_on_an_open_job_is_refused_and_the_result_is_still_delivered_later` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.find_job, steward_jobs.load_jobs, steward_jobs.new_record, steward_jobs.pending_stage, steward_jobs.save_record (+1) |
| `test_steward_audit_p9.TestY2JobsAck.test_ack_on_a_terminal_job_still_works` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.find_job, steward_jobs.load_jobs, steward_jobs.new_record, steward_jobs.save_record |
| `test_steward_audit_p9.TestY2JobsAck.test_ack_on_an_unknown_state_is_refused_too` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.find_job, steward_jobs.load_jobs, steward_jobs.new_record, steward_jobs.save_record |
| `test_steward_audit_p9.TestO1BrainCannotCreateProjects.test_brain_upsert_of_a_new_name_is_refused_but_existing_updates_work` | cards::brain_pause_verdict_vectors, cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_steward_audit_p9.TestO1BrainCannotCreateProjects.test_human_may_still_create_a_project` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_steward_audit_p9.TestO1BrainCannotCreateProjects.test_brain_refusal_applies_in_other_identities_and_the_mcp_tool_marks_the_actor` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): mcp_steward._set_project, steward.load_projects, web_steward.http_post |
| `test_steward_audit_p9.TestO2UnknownRemoteState.test_an_unknown_state_stays_open_keeps_polling_and_is_logged_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.due_jobs, steward_jobs.find_job, steward_jobs.is_open, steward_jobs.load_jobs (+2) |
| `test_steward_audit_p9.TestO2UnknownRemoteState.test_known_states_unchanged` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.is_open |
| `test_steward_audit_p9.TestO3TransferWriteOrder.test_failure_writing_the_destination_leaves_everything_at_the_source` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+26); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.transfer_project, steward_jobs.load_jobs |
| `test_steward_audit_p9.TestO3TransferWriteOrder.test_failure_writing_the_source_leaves_the_name_in_both_places_and_loses_nothing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+26); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.transfer_project, steward_jobs.load_jobs |
| `test_steward_audit_p9.TestO3TransferWriteOrder.test_successful_transfer_unchanged` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.transfer_project, steward_jobs.load_jobs |
| `test_steward_audit_p9.TestO4OrphanBrain.test_degnekci_family_without_an_owner_is_another_brain_not_adhoc` | identity::brain_name_for_vectors, identity::p_project_key, world::world_for_vectors, world::world_name_class (+3) |
| `test_steward_audit_p9.TestO4OrphanBrain.test_remove_refuses_while_the_identity_brain_runs` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_ids |
| `test_steward_audit_p9.TestD5LockTimeoutAfterSend.test_lock_timeout_while_recording_the_directive_does_not_unmark_the_delivery` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+40); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward._give_directive |
| `test_steward_audit_p9.TestD5LockTimeoutAfterSend.test_a_single_lock_timeout_on_the_delivery_mark_is_retried` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+40); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._give_directive |
| `test_steward_audit_p9.TestD5LockTimeoutAfterSend.test_persistent_lock_timeout_on_the_mark_is_logged_not_raised` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+39); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward._give_directive |
| `test_steward_audit_p9.TestD5LockTimeoutAfterSend.test_next_tick_does_not_resend_what_already_went_out` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+40); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._give_directive |
| `test_steward_audit_p9.TestD5LockTimeoutAfterSend.test_job_delivery_mark_timeout_is_not_raised_either` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+38); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward_jobs.new_record, steward_jobs.save_record, web_steward._deliver_job, web_steward.steward_config |
| `test_steward_audit_p9.TestD8TransferTargetMustBeConfigured.test_unconfigured_target_is_refused_without_creating_a_directory` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.transfer_project |
| `test_steward_audit_p9.TestD8TransferTargetMustBeConfigured.test_configured_target_and_default_still_work` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.transfer_project |
| `test_steward_auto_start_off.AutoStart.test_default_true_and_field_exists` | Rust testi: pytests::default_auto_start_is_on |
| `test_steward_auto_start_off.AutoStart.test_source_guard` | Rust testi: pytests::auto_start_off_never_starts_a_due_project |
| `test_steward_brain.TestDefaultClaudeMdGolden.test_default_output_is_byte_identical_to_pre_p5` | prompts::build_workspace_claude_md_vectors, prompts::identity_section_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.persona_text |
| `test_steward_brain.TestDefaultClaudeMdGolden.test_identity_section_only_for_non_default` | prompts::build_workspace_claude_md_vectors, prompts::identity_section_vectors |
| `test_steward_brain.TestWorkspace.test_default_workspace_claude_md_is_unchanged_and_not_rewritten` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.persona_text, web_steward.ensure_workspace |
| `test_steward_brain.TestWorkspace.test_default_persona_override_still_applies` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, web_steward.ensure_workspace |
| `test_steward_brain.TestWorkspace.test_identity_workspace_is_separate_with_identity_and_model_rule` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.ensure_workspace |
| `test_steward_brain.TestWorkspace.test_identity_persona_falls_back_to_shared` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, web_steward.ensure_workspace |
| `test_steward_brain.TestBrainMcp.test_verify_uses_connect_heartbeat` | gates::brain_mcp_path_vectors, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.touch_brain_mcp |
| `test_steward_brain.TestBrainMcp.test_start_without_mcp_restarts_once_then_gives_up` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.tail_log, web_steward.brain_start |
| `test_steward_brain.TestBrainMcp.test_start_defaults_to_new_conversation` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.brain_start |
| `test_steward_brain.TestBrainMcp.test_close_note_written_without_model_turn` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward._brain_close_note |
| `test_steward_brain.TestBrainMcp.test_notools_verdict_pure` | gates::brain_notools_verdict_vectors, gates::brain_tools_missing_text_vectors |
| `test_steward_brain.TestBrainMcp.test_recover_restarts_once_with_cooldown` | gates::brain_mcp_path_vectors, gates::brain_notools_verdict_vectors, gates::brain_tools_missing_text_vectors, identity::p_pp (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward._brain_notools_recover |
| `test_steward_brain.TestBrainMcp.test_mcp_server_heartbeat_hook` | gereksiz (bu crate'te sınanacak saf çağrı yok): `mcp_queue.run_server` her iletide kalp atışı geri çağrısı (stdin döngüsü); MCP sunucusu, iz T10 |
| `test_steward_brain.TestBrainMcp.test_touch_records_call_and_connect` | gates::brain_mcp_path_vectors, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.read_brain_mcp, steward.touch_brain_mcp |
| `test_steward_brain.TestBrainStart.test_brain_spec_default_is_the_old_command_line` | AÇIK (taşınmadı ya da kısmen): `web_steward.brain_spec` beyin MCP komut satırı (default eskisiyle aynı, diğer kimlik `--steward`); saf, iz T10 |
| `test_steward_brain.TestBrainStart.test_disabled_identity_never_starts_a_brain` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, web_steward.brain_start, web_steward.http_post |
| `test_steward_brain.TestBrainStart.test_enabled_identity_starts_its_own_brain` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.tail_log, web_steward.brain_start |
| `test_steward_brain.TestBrainStart.test_default_brain_start_is_unchanged` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.brain_start |
| `test_steward_brain.TestBrainStart.test_running_brain_is_not_started_twice` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.brain_start |
| `test_steward_brain.TestBrainStart.test_brain_stop_uses_only_the_act_stop_path_with_the_exact_name` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_brain.TestClaudeMcpConfigFile.test_identity_gets_its_own_config_file` | gereksiz (bu crate'te sınanacak saf çağrı yok): kimlik başına MCP yapılandırma dosyası ve yol kaçışı, rs/prov `claude.rs::mcp_config_json` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_steward_brain.TestMcpIdentity.test_default_server_adds_nothing` | gereksiz (bu crate'te sınanacak saf çağrı yok): `mcp_steward` araçları her API çağrısına sunucu kimliğini ekler, beyin değiştiremez; CLI bayrağı; MCP sunucusu, iz T10 |
| `test_steward_brain.TestMcpIdentity.test_identity_server_adds_it_to_every_call_and_the_brain_cannot_change_it` | gereksiz (bu crate'te sınanacak saf çağrı yok): `mcp_steward` araçları her API çağrısına sunucu kimliğini ekler, beyin değiştiremez; CLI bayrağı; MCP sunucusu, iz T10 |
| `test_steward_brain.TestMcpIdentity.test_run_validates_the_identity_and_sets_it` | identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): mcp_steward.run |
| `test_steward_brain.TestMcpIdentity.test_cli_parses_the_flag` | gereksiz (bu crate'te sınanacak saf çağrı yok): `mcp_steward` araçları her API çağrısına sunucu kimliğini ekler, beyin değiştiremez; CLI bayrağı; MCP sunucusu, iz T10 |
| `test_steward_brain.TestCtxFor.test_resolution` | identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ctx, web_steward._ctx_for |
| `test_steward_brain.TestCtxFor.test_unknown_identity_is_an_explicit_error_and_writes_nothing` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_questions, web_steward.http_get, web_steward.http_post |
| `test_steward_brain.TestCtxFor.test_no_param_means_default_and_old_callers_work` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, web_steward.http_get, web_steward.http_post |
| `test_steward_brain.TestCtxFor.test_requests_reach_the_right_store` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+48); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_projects, steward.load_questions, web_steward.http_get, web_steward.http_post |
| `test_steward_brain.TestCtxFor.test_manual_tick_and_note_and_skip_use_the_identity` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+53); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, web_steward._ctx, web_steward.http_post |
| `test_steward_brain.TestHumanGate.test_human_in_default_context_is_unrestricted` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_brain.TestHumanGate.test_human_in_other_context_only_own_projects_and_brain` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.http_post |
| `test_steward_brain.TestHumanGate.test_brain_in_identity_context` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_brain.TestHumanGate.test_reads_are_limited_to_own_projects_outside_default` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get |
| `test_steward_bridges_e2e.LessonsBridge.test_reviewer_lesson_reaches_cli_session_once` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+72); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_review._write_lesson, web_steward.tick_once |
| `test_steward_bridges_e2e.LessonsBridge.test_lesson_masks_learned_password_in_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._write_lesson |
| `test_steward_bridges_e2e.LessonsBridge.test_lesson_already_sent_in_state_is_not_resent` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_lessons.mark_sent, steward_lessons.read_lessons, web_review._write_lesson, web_steward._deliver_lesson, web_steward.steward_config |
| `test_steward_bridges_e2e.LessonsBridge.test_waits_for_idle_session_and_never_starts_one` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._write_lesson, web_steward.tick_once |
| `test_steward_bridges_e2e.LessonsBridge.test_observe_mode_only_logs_would_and_disabled_project_sends_nothing` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+72); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review._write_lesson, web_steward.tick_once |
| `test_steward_bridges_e2e.LessonsBridge.test_hand_written_and_old_lines_are_not_delivered` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+69); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_bridges_e2e.HandoverQuestions.test_open_question_travels_in_handover_extra` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+45); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.configure, web_steward.http_handover |
| `test_steward_bridges_e2e.HandoverQuestions.test_ask_user_notifies_once_and_again_only_on_promotion` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward.steward_config |
| `test_steward_bridges_e2e.HandoverQuestions.test_directive_prior_answers_come_from_the_identitys_own_store` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+18) |
| `test_steward_bridges_e2e.HandoverQuestions.test_project_name_resolves_to_the_dated_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+42); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.configure, web_steward.http_handover, web_steward.http_skip, web_steward.http_stop |
| `test_steward_broken_log.DryReportTest.test_non_dict_line_skipped` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, report::p_count_or_zero; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.dry_report |
| `test_steward_broken_log.DryReportTest.test_bad_chars_counts_zero` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, report::p_count_or_zero; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.dry_report |
| `test_steward_broken_log.DryReportTest.test_invalid_utf8_line_skipped` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, report::p_count_or_zero; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.dry_report |
| `test_steward_broken_log.SummaryTextTest.test_non_dict_record_skipped` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, questions::open_questions_vectors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.log_entries_for_date, steward.summary_text |
| `test_steward_broken_log.SummaryTextTest.test_daily_summary_skips_non_dict` | report::daily_summary_vectors, report::p_ask_gate_lines |
| `test_steward_broken_log.SummaryTextTest.test_invalid_utf8_line_skipped` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, questions::open_questions_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.log_entries_for_date, steward.missed_summary_dates, steward.summary_text |
| `test_steward_broken_log.SummaryTextTest.test_day_with_only_broken_records_is_not_missed` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, report::daily_path_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.missed_summary_dates |
| `test_steward_broken_log.SummaryTextTest.test_bad_pending_items_is_zero` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, questions::open_questions_vectors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, steward.summary_text |
| `test_steward_broken_log.SummaryTextTest.test_bad_numbers_in_records_are_zero` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, questions::open_questions_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.summary_text |
| `test_steward_broken_log.CompactLogTest.test_invalid_utf8_leaves_file_untouched` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.compact_log |
| `test_steward_broken_log.TailLogTest.test_broken_lines_skipped` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log |
| `test_steward_card_blockers_not_stale.CardBlockersNotStale.test_raw_card_has_no_blockers` | cards::p_goal_from_docs, cards::p_short, cards::p_tbd_lines, cards::raw_card_fields_vectors (+1) |
| `test_steward_card_blockers_not_stale.CardBlockersNotStale.test_make_card_without_parse_has_empty_blockers` | cards::p_goal_from_docs, cards::p_short, cards::p_tbd_lines, cards::raw_card_fields_vectors (+2) |
| `test_steward_card_blockers_not_stale.CardBlockersNotStale.test_fresh_parse_without_blockers_does_not_inherit_old` | cards::p_goal_from_docs, cards::p_short, cards::p_tbd_lines, cards::raw_card_fields_vectors (+2) |
| `test_steward_card_blockers_not_stale.CardBlockersNotStale.test_fresh_parse_blockers_are_used` | cards::p_goal_from_docs, cards::p_short, cards::p_tbd_lines, cards::raw_card_fields_vectors (+2) |
| `test_steward_claude_idle_stated.StatedNextWorkTest.test_extracts_last_stated_next` | idletext::next_line_vectors, idletext::p_last_next_line, idletext::stated_next_work_vectors, tour::clip_words_vectors |
| `test_steward_claude_idle_stated.StatedNextWorkTest.test_nothing_stated` | idletext::next_line_vectors, idletext::p_last_next_line, idletext::stated_next_work_vectors |
| `test_steward_claude_idle_stated.StatedNextWorkTest.test_explicit_next_line` | idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::p_last_next_line, idletext::stated_next_work_vectors (+3) |
| `test_steward_claude_idle_stated.StatedNextWorkTest.test_next_none_is_not_work` | idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::p_done_at_line_end, idletext::p_last_next_line (+3) |
| `test_steward_claude_idle_work.WorkBasedNudgeTest.test_open_ownerless_todo_nudges_with_fixed_text` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+9) |
| `test_steward_claude_idle_work.WorkBasedNudgeTest.test_no_open_work_no_nudge` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+6) |
| `test_steward_claude_idle_work.WorkBasedNudgeTest.test_text_content_does_not_matter` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+11) |
| `test_steward_claude_idle_work.WorkBasedNudgeTest.test_next_none_stops_until_todo_changes` | idle::p_forced_open_nudge, idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+12) |
| `test_steward_claude_idle_work.WorkBasedNudgeTest.test_steward_next_none_marker_also_stops_and_new_activity_resumes` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+14) |
| `test_steward_claude_idle_work.WorkBasedNudgeTest.test_max_consecutive_kept` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+9) |
| `test_steward_claude_idle_work.WorkBasedNudgeTest.test_owner_wait_and_gate_still_skip` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::owner_wait_vectors (+7) |
| `test_steward_claude_idle_work.StewardNextMarkerTest.test_scan_next_marker_last_wins_and_ignores_fenced_and_prose` | markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_claude_idle_work.StewardNextMarkerTest.test_next_creates_no_question_or_decision` | markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors, tour::marker_record_actions_vectors |
| `test_steward_claude_idle_work.StewardNextMarkerTest.test_note_project_next_state` | markers::done_then_work_is_work, markers::p_is_no_work_value, markers::p_unwrap_ticks, markers::scan_markers_corpus (+4) |
| `test_steward_claude_idle_work.StewardNextMarkerTest.test_plan_markers_records_state` | markers::done_then_work_is_work, markers::p_bare_marker, markers::p_is_no_work_value, markers::p_unwrap_ticks (+7) |
| `test_steward_claude_idle_work.StewardNextMarkerTest.test_explain_shows_next_work_and_next_none` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, idletext::idle_finish_marker_vectors (+16) |
| `test_steward_claude_idle_work.StewardNextMarkerTest.test_protocol_mentions_marker` | Rust testi: pytests::protocol_mentions_next_marker |
| `test_steward_claude_idle_work.FinishMarkerNegationTest.test_negative_phrasings_are_not_finished` | idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::p_done_at_line_end, idletext::p_last_next_line (+2) |
| `test_steward_claude_idle_work.FinishMarkerNegationTest.test_real_finish_still_detected` | idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::p_done_at_line_end, idletext::p_last_next_line (+2) |
| `test_steward_cli.TestSkipHandoverCommands.test_skip_and_handover_post_to_the_api` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_custom_id_vectors (+1) |
| `test_steward_cli.TestBrainCommand.test_bare_brain_is_read_only_status` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors (+2) |
| `test_steward_cli.TestBrainCommand.test_start_and_stop_are_explicit` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_custom_id_vectors (+1) |
| `test_steward_cli.TestBrainCommand.test_help_mentions_status` | gereksiz (bu crate'te sınanacak saf çağrı yok): `cops steward brain --help` argparse çıktısı; CLI, iz T6 |
| `test_steward_cli.TestSidResolution.test_flag_env_default_and_unknown` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+11) |
| `test_steward_cli.TestSidResolution.test_data_commands_use_selected_store_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_projects, steward.tail_log |
| `test_steward_cli.TestSidResolution.test_api_body_default_unchanged_other_gets_steward` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_custom_id_vectors (+1) |
| `test_steward_cli.TestIdentityCommands.test_create_list_and_defaults_off` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_cli.TestIdentityCommands.test_remove_refuses_with_projects_then_moves_dir` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_ids, steward.discover_steward_ids, steward.remove_project |
| `test_steward_cli.TestIdentityCommands.test_transfer_moves_record_questions_and_logs` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.project_owner, steward.tail_log |
| `test_steward_cli.TestIdentityCommands.test_transfer_refusals` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.project_owner |
| `test_steward_cli.TestIdentityCommands.test_transfer_moves_pending_jobs` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17) |
| `test_steward_cli.TestConfigAndStatus.test_config_machine_key_warns_and_is_not_written` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.steward_config |
| `test_steward_cli.TestConfigAndStatus.test_on_off_per_identity_and_off_all` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_cli.TestConfigAndStatus.test_status_prints_ownership_conflict_for_this_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward._save_json |
| `test_steward_cli.TestConfigAndStatus.test_default_status_output_has_no_new_lines` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings |
| `test_steward_cli.TestNtfy.test_default_ask_is_byte_identical_to_before` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges (+29); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_ask |
| `test_steward_cli.TestNtfy.test_other_identity_title_prefix_and_link` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_ask |
| `test_steward_cli.TestNtfy.test_per_identity_topic_reaches_urlopen` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward._notify |
| `test_steward_cli.TestSummaryPerIdentity.test_daily_summary_and_compact_are_per_identity` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_state, web_steward.maybe_daily_summary |
| `test_steward_cli.TestSummaryPerIdentity.test_default_summary_unchanged_call_shape` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, steward.load_state, web_steward.maybe_daily_summary |
| `test_steward_cli.TestQuestionPage.test_s_param_and_legacy_search` | identity::brain_name_for_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::p_pp (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_question_page |
| `test_steward_cli.TestQuestionPage.test_post_answers_into_owning_store` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.http_question_page |
| `test_steward_cli.TestQuestionPage.test_keys_do_not_collide_across_identities` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_cli.TestQuestionPage.test_same_id_in_two_stores_prefers_matching_key` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_questions, web_steward._find_question_any |
| `test_steward_cli.TestListAndStatusSlice.test_list_endpoint_and_stewards_slice` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get, web_steward.invalidate_summary, web_steward.stewards_summary |
| `test_steward_cli.TestListAndStatusSlice.test_default_summary_keys_unchanged` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.summary |
| `test_steward_cli_jobs_service.JobsServiceTest.test_show_picks_named_service` | AÇIK (taşınmadı ya da kısmen): `commands/steward.cmd_jobs` aynı kimlikli iki servis kaydını `--service` ile ayırır (`sj.find_job`); CLI + saf arama, iz T6/T10 |
| `test_steward_cli_jobs_service.JobsServiceTest.test_show_unknown_service_errors` | AÇIK (taşınmadı ya da kısmen): `commands/steward.cmd_jobs` aynı kimlikli iki servis kaydını `--service` ile ayırır (`sj.find_job`); CLI + saf arama, iz T6/T10 |
| `test_steward_cli_jobs_service.JobsServiceTest.test_ack_marks_named_service` | AÇIK (taşınmadı ya da kısmen): `commands/steward.cmd_jobs` aynı kimlikli iki servis kaydını `--service` ile ayırır (`sj.find_job`); CLI + saf arama, iz T6/T10 |
| `test_steward_cli_stop.CmdStopTest.test_posts_stop_with_actor_cli` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/steward.cmd_stop` `/api/steward/stop`a actor=cli POST; CLI istemcisi, iz T6 |
| `test_steward_cli_stop.CmdStopTest.test_failure_returns_1` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/steward.cmd_stop` `/api/steward/stop`a actor=cli POST; CLI istemcisi, iz T6 |
| `test_steward_closed_answer.ClosedProjectAnswer.test_open_project_still_starts` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` + `World.closed`: parite `parity/hand_cases.py` kapalı proje `plan_tick` vakalarında |
| `test_steward_closed_answer.ClosedProjectAnswer.test_closed_project_is_not_started_by_an_answer_and_phase_is_untouched` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` + `World.closed`: parite `parity/hand_cases.py` kapalı proje `plan_tick` vakalarında |
| `test_steward_closed_answer.ClosedProjectAnswer.test_explicit_open_answer_to_sweep_question_still_opens` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` + `World.closed`: parite `parity/hand_cases.py` kapalı proje `plan_tick` vakalarında |
| `test_steward_closed_due.Due.test_closed_project_is_not_due` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index, tick::golden_world_none (+1) |
| `test_steward_closed_due.Reopen.test_human_active_phase_reopens_brain_and_pause_do_not` | AÇIK (taşınmadı ya da kısmen): `web_steward.http_project_upsert` models.tsv geri açma; HTTP yazma ucu henüz Rust'ta yok, iz T10 |
| `test_steward_core_a.StoreTest.test_project_roundtrip_and_validation` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.remove_project |
| `test_steward_core_a.StoreTest.test_defer_answer_keeps_question_open` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15) |
| `test_steward_core_a.StoreTest.test_questions_dedup_answer_deliver` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+17) |
| `test_steward_core_a.StoreTest.test_ideas_and_log` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.log_event, steward.tail_log |
| `test_steward_core_a.StoreTest.test_persona_override_and_bundled` | Rust testi: iocore::persona_override_and_bundled |
| `test_steward_core_a.MarkerTest.test_scan_markers_ask_ending_with_colon_takes_following_lines` | markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_a.MarkerTest.test_scan_markers_ignores_writing_examples` | markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_a.MarkerTest.test_scan_markers_ignores_inline_code_mention_in_prose` | markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_a.MarkerTest.test_scan_markers_job_line` | markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors (+1) |
| `test_steward_core_a.MarkerTest.test_scan_markers` | markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_a.PromptTest.test_directive_by_phase_and_answer` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, markers::reply_language_line_vectors (+2) |
| `test_steward_core_a.PromptTest.test_tour_prompt_lists_items_and_end_marker` | prompts::build_tour_prompt_vectors, prompts::p_clip |
| `test_steward_core_a.PromptTest.test_workspace_claude_md` | prompts::build_workspace_claude_md_vectors, prompts::identity_section_vectors |
| `test_steward_core_a.RulesTest.test_handover_then_respawn` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+27) |
| `test_steward_core_a.RulesTest.test_handover_grace_expiry_and_gone_session` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+15) |
| `test_steward_core_a.RulesTest.test_markers_once_per_reply` | closing::context_threshold_vectors, gates::p_ask_is_status_line, identity::derived_of_vectors, identity::p_pp (+29) |
| `test_steward_core_a.RulesTest.test_done_marker_stops_session` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+28) |
| `test_steward_core_a.RulesTest.test_done_confirmed_with_open_owner_question_pauses_not_done` | closing::context_threshold_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits, identity::derived_of_vectors (+31) |
| `test_steward_core_a.RulesTest.test_done_marker_ignored_when_project_notes_have_no_done_tag` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+31) |
| `test_steward_core_a.RulesTest.test_due_projects_respect_slots_priority_and_cadence` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+16) |
| `test_steward_core_a.RulesTest.test_todo_change_opens_active_project_without_waiting_cadence` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+10) |
| `test_steward_core_a.RulesTest.test_todo_change_reopens_done_project_to_planned` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+9) |
| `test_steward_core_a.RulesTest.test_todo_change_paused_project_asks_owner_once_per_day` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+10) |
| `test_steward_core_a.RulesTest.test_first_observation_done_project_with_open_work_goes_planned` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+9) |
| `test_steward_core_a.RulesTest.test_daily_sweep_done_project_with_unchanged_sha` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+9) |
| `test_steward_core_a.RulesTest.test_daily_sweep_paused_asks_once` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+10) |
| `test_steward_core_a.RulesTest.test_only_fable_cila_open_work_does_not_trigger` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+9) |
| `test_steward_core_a.RulesTest.test_drain_starts_nothing_but_keeps_answers_and_running` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+29) |
| `test_steward_core_a.RulesTest.test_slot_pressure_stops_idle_session` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+17) |
| `test_steward_core_a.RulesTest.test_answer_delivery_running_busy_or_stopped` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+17) |
| `test_steward_core_a.RulesTest.test_adhoc_session_answer_goes_to_asking_session_only_if_running` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+12) |
| `test_steward_core_a.RulesTest.test_adhoc_session_answer_waits_for_running_subagent` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+12) |
| `test_steward_core_a.RulesTest.test_instance_sessions_map_to_blueprint_project` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+17) |
| `test_steward_core_a.RulesTest.test_tour_only_when_brain_idle_and_due` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+17) |
| `test_steward_core_a.RulesTest.test_phase_model_effort` | prompts::phase_model_effort_vectors |
| `test_steward_core_a.CardCoreTest.test_build_raw_card_reads_doc_heads_and_git` | Rust testi: iocore::build_raw_card_doc_heads_and_git |
| `test_steward_core_a.CardCoreTest.test_raw_card_without_git_or_docs` | Rust testi: iocore::raw_card_without_git_or_docs |
| `test_steward_core_a.CardCoreTest.test_parse_card_json_variants` | cards::p_short, cards::p_str_list, cards::parse_card_json_vectors, prompts::p_clip |
| `test_steward_core_a.CardCoreTest.test_make_card_falls_back_to_raw_fields` | cards::p_goal_from_docs, cards::p_short, cards::p_tbd_lines, cards::raw_card_fields_vectors (+2) |
| `test_steward_core_a.CardCoreTest.test_refresh_reason_matrix_and_failure_backoff` | cards::card_path_vectors, cards::card_refresh_reason_vectors, cards::p_short, identity::p_pp (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_card, steward.save_card |
| `test_steward_core_a.CardCoreTest.test_store_stale_and_listing` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::name_rules_edges, identity::p_pp (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_card, steward.load_cards, steward.save_card |
| `test_steward_core_a.CardCoreTest.test_model_pick_prompt_and_tour_rendering` | cards::build_card_prompt_vectors, cards::p_short, cards::pick_card_model_vectors, prompts::build_tour_prompt_vectors (+2) |
| `test_steward_core_a.OneshotProviderTest.test_claude_argv_shape_and_unsupported_default` | gereksiz (bu crate'te sınanacak saf çağrı yok): sağlayıcı `oneshot_argv` ve `--help` yoklaması, rs/prov `claude.rs::oneshot_argv` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_steward_core_a.OneshotProviderTest.test_ucli_oneshot_uses_chat_once_without_key_in_argv` | AÇIK (taşınmadı ya da kısmen): tek atımlık model çağrısının yürütülmesi (alt süreç, anahtar ortamda); rs/prov kendi tablosunda EKSİK(G10) (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_steward_core_a.OneshotProviderTest.test_oneshot_runs_argv_and_reports_failures` | AÇIK (taşınmadı ya da kısmen): tek atımlık model çağrısının yürütülmesi (alt süreç, anahtar ortamda); rs/prov kendi tablosunda EKSİK(G10) (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_steward_core_a.SimilarAnswersTest.test_ranks_by_similarity_and_excludes_self` | questions::p_salient, questions::p_words, questions::similar_answers_vectors |
| `test_steward_core_a.SimilarAnswersTest.test_open_or_unanswered_ignored_and_prompt_renders` | prompts::build_tour_prompt_vectors, prompts::p_clip, questions::p_salient, questions::p_words (+1) |
| `test_steward_core_a.RosterGateTest.test_active_phase_needs_roster_but_idea_does_not` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_project_upsert |
| `test_steward_core_a.ScanCacheTest.test_scan_is_cached_inside_a_scope_and_invalidated_by_start` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._scan/_scan_scope` süreç taraması önbelleği; uygulama katmanı, iz T10 |
| `test_steward_core_a.EngineSmallsTest.test_fail_logged_is_pruned_and_thread_safe` | identity::normalize_host_edges, identity::normalize_host_vectors, identity::p_pp, identity::paths_for_vectors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ctx, web_steward._remember |
| `test_steward_core_a.EngineSmallsTest.test_shutdown_blockers_survive_corrupt_jobs_file` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._shutdown_blockers, web_steward._world |
| `test_steward_core_a.ShutdownOnlyReportsOpenSessionsTest.test_left_open_sessions_are_notified_once` | AÇIK (taşınmadı ya da kısmen): `web_steward.shutdown_tick` bildirimi; kapatma sürücüsü henüz Rust'ta yok, iz T10 |
| `test_steward_core_a.ShutdownOnlyReportsOpenSessionsTest.test_nothing_left_open_is_silent` | AÇIK (taşınmadı ya da kısmen): `web_steward.shutdown_tick` bildirimi; kapatma sürücüsü henüz Rust'ta yok, iz T10 |
| `test_steward_core_a.ShutdownOnlyLeavesPausedTest.test_done_records_left_paused_and_warns` | cards::card_one_liner_vectors, cards::card_path_vectors, closing::bad_state_types_are_errors, closing::plan_shutdown_vectors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, steward.save_state, steward.steward_lock, steward.tail_log (+3) |
| `test_steward_core_a.BrainCannotPauseTest.test_brain_cannot_pause_or_done_but_owner_can` | cards::brain_pause_verdict_vectors, cards::card_one_liner_vectors, cards::card_path_vectors, closing::bad_state_types_are_errors (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_project_upsert |
| `test_steward_core_a.ShutdownPlanTest.test_waits_for_quiet_then_handover_then_stop_then_brain` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_core_a.ShutdownPlanTest.test_subagent_blocks_and_timeouts_leave_session_open` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_core_a.ShutdownPlanTest.test_stale_ready_text_before_handover_does_not_count` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_core_a.ReviewFindings20261029Test.test_job_requests_for_different_files_are_not_merged` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+2) |
| `test_steward_core_a.ReviewFindings20261029Test.test_done_and_plan_ready_in_prose_are_ignored` | markers::p_bare_marker, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_a.ReviewFindings20261029Test.test_owner_only_bare_number_after_token_stays_owner` | Rust testi: pytests::owner_only_bare_number_after_token_stays_owner |
| `test_steward_core_a.ReviewFindings20261029Test.test_owner_only_false_positives` | Rust testi: pytests::owner_only_pattern_false_positives |
| `test_steward_core_a.OpenQuestionMergeTest.test_paraphrased_open_question_is_merged` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+13) |
| `test_steward_core_a.OpenQuestionMergeTest.test_other_project_or_topic_not_merged` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+12) |
| `test_steward_core_a.OpenQuestionMergeTest.test_short_distinct_questions_not_merged` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+11) |
| `test_steward_core_a.OpenQuestionMergeTest.test_routine_question_promoted_when_asked_to_owner` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+12) |
| `test_steward_core_a.OpenQuestionMergeTest.test_answered_question_not_merged_into_open_path` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15) |
| `test_steward_core_a.TopicMergeTest.test_topic_tokens` | questions::topic_tokens_vectors |
| `test_steward_core_a.TopicMergeTest.test_generic_names_alone_do_not_match` | questions::p_strong_topic, questions::topic_match_vectors, questions::topic_tokens_vectors |
| `test_steward_core_a.TopicMergeTest.test_open_question_rephrased_is_merged_and_keeps_old_text` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+16) |
| `test_steward_core_a.TopicMergeTest.test_hold_answer_suppresses_same_topic` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+18) |
| `test_steward_core_a.TopicMergeTest.test_non_hold_answer_lets_new_decision_open` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15) |
| `test_steward_core_a.TopicMergeTest.test_old_open_question_outside_window_not_merged` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, steward.save_questions |
| `test_steward_core_a.TopicMergeTest.test_other_project_not_merged` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+11) |
| `test_steward_core_a.SalientReaskTest.test_paraphrased_same_topic_is_duplicate` | questions::find_answered_duplicate_vectors, questions::p_salient, questions::p_words |
| `test_steward_core_a.SalientReaskTest.test_different_topic_not_duplicate` | questions::find_answered_duplicate_vectors, questions::p_salient, questions::p_words |
| `test_steward_core_a.DoneDeferralTest.test_done_deferred_while_subagent_then_applied` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+30) |
| `test_steward_core_a.DoneDeferralTest.test_deferred_done_dropped_when_no_done_tag_added_later` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+30) |
| `test_steward_core_a.DoneDeferralTest.test_done_immediate_without_subagent` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+27) |
| `test_steward_core_a.AnswerStartPhaseTest.test_active_phase_starts` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::stale_answers_vectors (+9) |
| `test_steward_core_a.AnswerStartPhaseTest.test_owner_answer_reopens_paused_and_done_project` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::is_negative_answer_vectors (+11) |
| `test_steward_core_a.NegativeAnswerTest.test_is_negative_answer` | idletext::is_negative_answer_vectors |
| `test_steward_core_a.NegativeAnswerTest.test_negative_answer_does_not_reopen` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::is_negative_answer_vectors (+12) |
| `test_steward_core_a.NegativeAnswerTest.test_hold_answers_real_texts_do_not_reopen` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::is_negative_answer_vectors (+12) |
| `test_steward_core_a.NegativeAnswerTest.test_open_answer_to_sweep_with_running_session_sets_planned` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` çağrısı; aynı girdiler `parity/hand_cases.py` sonundaki 28 Kas el vakalarında (oturum açık + süpürme sorusu + Aç/tut/başka soru) `plan_tick` vektörüyle Rust'ta sınanıyor |
| `test_steward_core_a.NegativeAnswerTest.test_sweep_question_has_options` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::stale_answers_vectors (+9) |
| `test_steward_core_a.HeldInstructionAnswerTest.test_long_owner_instruction_reaches_brain` | closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits, identity::from_dict_drops_unknown_and_requires, identity::p_pp (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward._apply |
| `test_steward_core_a.HeldInstructionAnswerTest.test_second_held_instruction_gets_its_own_item` | closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits, identity::from_dict_drops_unknown_and_requires, identity::p_pp (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward._apply |
| `test_steward_core_a.HeldInstructionAnswerTest.test_later_question_does_not_overwrite_held_item` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward._apply |
| `test_steward_core_a.HeldInstructionAnswerTest.test_short_hold_brain_and_routine_answers_stay_silent` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward._apply |
| `test_steward_core_a.DoneHandoverTest.test_done_hands_over_then_stops_never_respawns` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+29) |
| `test_steward_core_a.DoneHandoverTest.test_session_gone_during_done_handover_is_not_respawned` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+27) |
| `test_steward_core_a.DoneHandoverTest.test_grace_expiry_still_stops` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+29) |
| `test_steward_core_a.DoneHandoverTest.test_small_context_skips_handover` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+27) |
| `test_steward_core_a.DoneHandoverTest.test_switch_off_is_old_direct_stop` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+27) |
| `test_steward_core_a.DoneHandoverTest.test_owner_answer_stops_reasking_and_bitti_closes` | closing::context_threshold_vectors, closing::done_conflict_answer_vectors, identity::derived_of_vectors, identity::p_pp (+29) |
| `test_steward_core_a.DoneHandoverTest.test_unknown_open_work_symlinked_worktree_accepts_proof` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+27) |
| `test_steward_core_a.DoneHandoverTest.test_unanswered_conflict_still_asks` | closing::context_threshold_vectors, closing::done_conflict_answer_vectors, identity::derived_of_vectors, identity::p_pp (+31) |
| `test_steward_core_a.DoneConfirmTest.test_plain_done_asks_for_confirmation_and_keeps_phase` | closing::context_threshold_vectors, closing::p_confirm_action, identity::derived_of_vectors, identity::p_pp (+28) |
| `test_steward_core_a.DoneConfirmTest.test_second_plain_done_does_not_spam_but_ttl_reasks` | closing::context_threshold_vectors, closing::p_confirm_action, identity::derived_of_vectors, identity::p_pp (+28) |
| `test_steward_core_a.DoneConfirmTest.test_confirmed_with_evidence_sets_done_and_stops` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+27) |
| `test_steward_core_a.DoneConfirmTest.test_confirmed_without_evidence_is_not_done` | closing::context_threshold_vectors, closing::p_confirm_action, identity::derived_of_vectors, identity::p_pp (+31) |
| `test_steward_core_a.DoneConfirmTest.test_confirmed_but_local_open_work_asks_owner_not_done` | closing::context_threshold_vectors, closing::done_conflict_answer_vectors, identity::derived_of_vectors, identity::p_pp (+31) |
| `test_steward_core_a.DoneConfirmTest.test_no_steward_done_tag_ignores_both_markers` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+30) |
| `test_steward_core_a.DoneConfirmTest.test_confirm_marker_is_not_plain_done_and_placeholder_ignored` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::p_bare_marker, markers::p_unwrap_ticks (+2) |
| `test_steward_core_a.DoneConfirmTest.test_subagent_active_defers_confirmed` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+30) |
| `test_steward_core_a.DoneConfirmTest.test_open_work_of_counts_local_todo` | AÇIK (taşınmadı ya da kısmen): `web_steward` TODO.md okuma/sayma (`_scan_todo/_open_work_of/_owner_todo_of`): kutulu/numaralı/kutusuz madde ve sahibe bağlı etiket sayımı; dosya okur ama sayım kuralı saf ve Rust'ta yok (desen sabitleri taşındı), iz T10 |
| `test_steward_core_a.DoneConfirmTest.test_open_tbd_of_falls_back_to_main_worktree` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._open_tbd_of, web_steward._open_work_of |
| `test_steward_core_a.TourQuietTest.test_skipped_unchanged_item_stays_out_until_state_changes_or_ttl` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::item_signature_vectors (+5) |
| `test_steward_core_a.TourQuietTest.test_plan_tick_records_tour_sig_and_honors_skip_seen` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+28) |
| `test_steward_core_a.TourQuietTest.test_stale_undelivered_answer_closed_not_toured` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+14) |
| `test_steward_core_a.TourQuietTest.test_projectless_answer_closes_when_brain_never_runs` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::stale_answers_vectors (+8) |
| `test_steward_core_a.TourQuietTest.test_brain_question_answer_goes_to_live_session_named_by_project` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+13) |
| `test_steward_core_a.TourQuietTest.test_keepwarm_ok_does_not_change_the_item_signature_and_routine_carries_age` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::item_signature_vectors (+3) |
| `test_steward_core_a.TourQuietTest.test_observe_tour_does_not_burn_blocked_tour_budget` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+18) |
| `test_steward_core_a.TourQuietTest.test_pending_count_is_the_full_list_even_when_a_tour_is_sent` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+16) |
| `test_steward_core_a.TourQuietTest.test_count_open_tbd_new_format_needs_an_AÇIK_heading` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors |
| `test_steward_core_a.TourQuietTest.test_shutdown_unknown_activity_waits_unless_idle` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors |
| `test_steward_core_a.TourQuietTest.test_blocked_item_closed_after_max_tours_not_urgent_again` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+16) |
| `test_steward_core_a.IdleSkipTest.test_no_idle_item_for_waiting_or_done_projects` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::item_signature_vectors (+5) |
| `test_steward_core_a.MergedAnswersTest.test_planner_merges_same_session_answers_in_one_action` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+13) |
| `test_steward_core_a.MergedAnswersTest.test_answer_waits_while_subagent_active` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+16) |
| `test_steward_core_a.MergedAnswersTest.test_subagent_active_for_reads_mtime` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.subagent_active_for` alt ajan transkriptinin mtime'ı; dosya sistemi, iz T10/T1 |
| `test_steward_core_a.MergedAnswersTest.test_compact_answer_directive_drops_preamble` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, markers::reply_language_line_vectors (+2) |
| `test_steward_core_a.MergedAnswersTest.test_directive_contains_all_answers` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, markers::reply_language_line_vectors (+2) |
| `test_steward_core_b.ScanTicksTest.test_leading_code_tick_in_question_kept` | markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_b.ScanTicksTest.test_wrapped_marker_and_wrapped_body` | markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_b.PlanMarkersTest.test_records_asks_and_ideas_only` | gates::p_ask_is_status_line, markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::p_bare_marker (+7) |
| `test_steward_core_b.PlanMarkersTest.test_same_reply_not_rescanned_and_routine_needs_question_mark` | markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors, tour::bad_state_types_are_errors (+3) |
| `test_steward_core_b.PlanMarkersTest.test_matches_plan_tick_marker_actions` | closing::context_threshold_vectors, gates::p_ask_is_status_line, identity::derived_of_vectors, identity::p_pp (+28) |
| `test_steward_core_b.ObserveCoreTest.test_filter_act_passes_everything_and_clears_traces` | observe::observe_filter_vectors |
| `test_steward_core_b.ObserveCoreTest.test_filter_observe_splits_dedups_and_prunes` | observe::observe_filter_vectors, recovery::p_observe_cluster |
| `test_steward_core_b.ObserveCoreTest.test_observed_visit_paces_due_projects_across_ticks` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+11) |
| `test_steward_core_b.SummaryCoreTest.test_daily_summary_counts_and_filters_by_date` | report::daily_summary_vectors, report::p_ask_gate_lines, report::p_kind_counts, report::p_names |
| `test_steward_core_b.SummaryCoreTest.test_summary_due` | report::summary_due_vectors |
| `test_steward_core_b.SummaryCoreTest.test_log_reader_and_summary_text` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.log_entries_for_date, steward.log_event, steward.summary_text, steward.write_daily |
| `test_steward_core_b.SummaryCoreTest.test_compact_log_folds_ticks_and_keeps_summary_identical` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.compact_log, steward.log_entries_for_date, steward.log_event, steward.rotate_log, steward.tail_log |
| `test_steward_core_b.SummaryCoreTest.test_missed_summary_dates_and_catch_up` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, steward.load_state, steward.log_entries_for_date, steward.missed_summary_dates (+3) |
| `test_steward_core_b.RoutineQuestionTest.test_marker_scan_and_session_reply_opens_routine_ask` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+27) |
| `test_steward_core_b.RoutineQuestionTest.test_routine_goes_to_brain_tour_not_phone_and_escalates_late` | closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+40); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_projects, web_steward._apply |
| `test_steward_core_b.RoutineQuestionTest.test_brain_answer_is_delivered_like_any_answer` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_finished_handover_of_second_session_stops_it_instead_of_respawn` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+26) |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_economy_rules_only_touch_managed_sessions` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+14) |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_brain_respawn_after_handover_is_a_new_conversation` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward._apply |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_context_tokens_trigger_handover` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+14) |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_line_count_is_only_a_fallback_and_ignores_young_sessions` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+16) |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_workspace_claude_md_carries_the_permanent_model_rule` | prompts::build_workspace_claude_md_vectors, prompts::identity_section_vectors |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_fable_sessions_use_the_lower_context_threshold` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+14) |
| `test_steward_core_b.OneLiveSessionPerProjectTest.test_context_tokens_from_transcript_tail` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.context_tokens_for` transkript kuyruğundan bağlam token'ı; dosya okuma, iz T10/T1 |
| `test_steward_core_b.StuckBrainTest.test_status_sentence_is_not_a_routine_question_and_tour_is_capped` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+29) |
| `test_steward_core_b.StuckBrainTest.test_two_failed_tours_restart_the_brain` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_state, steward.save_state, web_steward._apply |
| `test_steward_core_b.StuckBrainTest.test_undeliverable_adhoc_answer_is_given_up` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_questions, web_steward._apply |
| `test_steward_core_b.DeliveryTargetTest.test_prefers_asking_session_then_main_over_experiment_sessions` | world::pick_delivery_view_vectors |
| `test_steward_core_b.ReaskTest.test_similar_answered_question_is_redelivered_not_reopened` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward._now, steward.load_questions, steward.save_questions |
| `test_steward_core_b.ReaskTest.test_repeat_cap_other_project_old_and_clarification_open_new` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward._now, steward.load_questions, steward.save_questions |
| `test_steward_core_b.ReaskTest.test_answered_routine_question_asked_to_owner_opens_new` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+12) |
| `test_steward_core_b.ReaskTest.test_directive_lists_earlier_answers` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward._now, steward.load_questions, steward.save_questions |
| `test_steward_core_b.QuestionOptionsTest.test_options_normalize_resolve_and_key` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, steward.save_questions |
| `test_steward_core_b.QuestionOptionsTest.test_notification_text_and_page_html` | identity::normalize_host_edges, identity::normalize_host_vectors, notify::ask_hint_vectors, notify::ask_prefix_vectors (+2) |
| `test_steward_core_b.SettingsTest.test_defaults_parse_and_clamp` | identity::name_rules_edges, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.save_settings, settings.steward_config |
| `test_steward_core_b.McpTest.test_tools_list_and_dispatch_cover_each_other` | gereksiz (bu crate'te sınanacak saf çağrı yok): `mcp_steward`/`mcp_queue` araç listesi, dispatch ve uç eşlemesi; MCP sunucusu, iz T10 |
| `test_steward_core_b.McpTest.test_tool_calls_hit_expected_endpoints` | gereksiz (bu crate'te sınanacak saf çağrı yok): `mcp_steward`/`mcp_queue` araç listesi, dispatch ve uç eşlemesi; MCP sunucusu, iz T10 |
| `test_steward_core_b.JobMarkerParseTest.test_hyphenated_kind_and_malformed_body_are_not_dropped` | markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_b.JobMarkerParseTest.test_prose_mentions_and_placeholders_still_ignored` | markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_core_b.QuestionPageHttpTest.test_question_page_round_trip` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+25) |
| `test_steward_core_b.QuestionPageHttpTest.test_notify_phone_sets_click_header` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.notify_phone` ntfy isteğine Click başlığı (urlopen sahte, gerçek HTTP sunucusu kurulu); ağ, iz T10 |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_non_routine_question_is_owner_only` | gates::brain_may_answer_vectors, gates::long_texts_stay_within_regex_limits |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_routine_owner_only_topics` | gates::brain_may_answer_vectors, gates::is_readonly_job_request_vectors, gates::long_texts_stay_within_regex_limits |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_commit_push_merge_build_deploy_are_not_owner_only` | gates::brain_may_answer_vectors, gates::long_texts_stay_within_regex_limits |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_blocked_marker_goes_to_brain_not_owner` | tour::marker_record_actions_vectors |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_rules_text_no_longer_reserves_commit_push_for_owner` | Rust testi: pytests::rules_do_not_reserve_commit_push_for_owner |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_readonly_job_request_not_owner_only` | gates::brain_may_answer_vectors, gates::is_readonly_job_request_vectors, gates::long_texts_stay_within_regex_limits |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_held_answer_item_with_owner_words_is_answerable` | gates::brain_may_answer_vectors, gates::long_texts_stay_within_regex_limits, idletext::p_held_instruction_item |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_plain_routine_is_answerable` | gates::brain_may_answer_vectors, gates::long_texts_stay_within_regex_limits |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_defer_reason` | gates::directive_defer_reason_vectors |
| `test_steward_core_b.BrainAuthorityAndDeferTest.test_tour_retry_gap_after_deferral` | Rust testi: pytests::default_tour_retry_is_five_minutes |
| `test_steward_core_b.TourDeliveryTest.test_short_tour_inline` | Rust testi: iocore::short_tour_inline |
| `test_steward_core_b.TourDeliveryTest.test_long_tour_goes_to_file_and_old_files_pruned` | Rust testi: iocore::long_tour_goes_to_file_and_old_files_pruned |
| `test_steward_core_b.ShutdownKeepModeTest.test_keep_does_not_stop` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_core_b.ShutdownKeepModeTest.test_default_stops` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_core_b.ShutdownOnlyTest.test_only_closes_selected_project_and_leaves_rest` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_core_b.ShutdownBlockersTest.test_quiet_session_without_blocker_gets_handover` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors |
| `test_steward_core_b.ShutdownBlockersTest.test_blocked_session_waits_and_records_reason` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors |
| `test_steward_core_b.ShutdownBlockersTest.test_blocked_session_left_open_after_wait_max` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors |
| `test_steward_core_b.SmartTickTest.test_count_open_tbd` | markers::count_open_tbd_edges, markers::count_open_tbd_vectors |
| `test_steward_core_b.SmartTickTest.test_count_open_tbd_dash_suffix_heading` | Rust testi: markers::count_open_tbd_dash_suffix_heading |
| `test_steward_core_b.SmartTickTest.test_routine_question_skips_tour_interval` | closing::context_threshold_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits, identity::derived_of_vectors (+18) |
| `test_steward_core_b.SmartTickTest.test_done_confirmed_with_open_tbd_asks_owner` | closing::context_threshold_vectors, closing::done_conflict_answer_vectors, identity::derived_of_vectors, identity::p_pp (+28) |
| `test_steward_core_b.SmartTickTest.test_tbd_only_question_counts_once` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::stale_answers_vectors (+8) |
| `test_steward_core_b.SmartTickTest.test_tbd_only_project_not_started_owner_asked_once` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+9) |
| `test_steward_core_b.SmartTickTest.test_brain_stopped_project_not_restarted_by_cadence_until_cooldown` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+11) |
| `test_steward_core_b.SmartTickTest.test_idle_session_without_open_todo_not_nudged` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::item_signature_vectors (+5) |
| `test_steward_core_b.AskStatusLineTests.test_status_lines_do_not_open_records` | gates::p_ask_is_status_line, tour::marker_record_actions_vectors |
| `test_steward_core_b.AskBaseTests.test_dated_session_name_collapses_to_base` | gates::p_ask_is_status_line, tour::marker_record_actions_vectors, tour::p_ask_base |
| `test_steward_core_b.DeferAnswerTests.test_is_defer_answer` | questions::is_defer_answer_vectors |
| `test_steward_core_b.DeferAnswerTests.test_digest_hides_deferred_until_expiry` | notify::pending_digest_text_vectors |
| `test_steward_core_b.StartDecisionEventTests.test_event_shape` | tour::bad_state_types_are_errors, tour::start_decision_event_vectors |
| `test_steward_core_b.ExpiredHandoverNoteTest.test_note_helper` | idletext::expired_handover_note_vectors |
| `test_steward_core_b.ExpiredHandoverNoteTest.test_expired_without_marker_carries_note` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+25) |
| `test_steward_core_b.ExpiredHandoverNoteTest.test_ready_marker_has_no_card_note` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+24) |
| `test_steward_core_b.UcliStuckLadderTest.test_shorten_helper` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_shorten_text/_ucli_stuck_update` takılma merdiveni (Enter, kısalt, sahibe sor, 6 sa); saf, iz T10 |
| `test_steward_core_b.UcliStuckLadderTest.test_ladder` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_shorten_text/_ucli_stuck_update` takılma merdiveni (Enter, kısalt, sahibe sor, 6 sa); saf, iz T10 |
| `test_steward_core_b.RemoteRespawnNoteTest.test_note_reaches_directive` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_respawn |
| `test_steward_core_b.RemoteRespawnNoteTest.test_no_note_keeps_empty_directive` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_respawn |
| `test_steward_cred_mask.MaskText.test_keyword_with_separator` | questions::mask_credentials_vectors, questions::secret_like_vectors |
| `test_steward_cred_mask.MaskText.test_json_escaped_quotes` | questions::mask_credentials_vectors, questions::secret_like_vectors |
| `test_steward_cred_mask.MaskText.test_pwd_user_value` | questions::mask_credentials_vectors, questions::secret_like_vectors |
| `test_steward_cred_mask.MaskText.test_same_user_and_password` | questions::mask_credentials_vectors |
| `test_steward_cred_mask.MaskText.test_plain_text_untouched` | questions::mask_credentials_vectors, questions::secret_like_vectors |
| `test_steward_cred_mask.MaskText.test_idempotent` | questions::mask_credentials_vectors, questions::secret_like_vectors |
| `test_steward_cred_mask.MaskText.test_long_unbroken_token_is_linear` | questions::mask_credentials_vectors, questions::secret_like_vectors |
| `test_steward_cred_mask.MaskRecords.test_question_and_answer_are_masked_on_record` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+16) |
| `test_steward_cred_mask.MaskRecords.test_same_question_still_deduplicated` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+12) |
| `test_steward_cred_mask.MaskRecords.test_detail_set_later_and_options_are_masked` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_ctx.ContextQuestionTest.test_classifier` | closing::is_context_question_vectors, closing::p_context_owner_topic, gates::long_texts_stay_within_regex_limits |
| `test_steward_ctx.ContextQuestionTest.test_low_context_continues_without_handover` | closing::context_answer_vectors, closing::context_threshold_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic (+17) |
| `test_steward_ctx.ContextQuestionTest.test_high_context_hands_over` | closing::context_answer_vectors, closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors (+17) |
| `test_steward_ctx.ContextQuestionTest.test_unknown_context_or_disabled_leaves_question` | closing::context_threshold_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic, gates::long_texts_stay_within_regex_limits (+16) |
| `test_steward_ctx.ContextQuestionTest.test_over_threshold_single_handover` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic (+16) |
| `test_steward_ctx.PausedProjectNoContextHandoverTest.test_paused_over_threshold_sends_no_handover_on_any_tick` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+12) |
| `test_steward_ctx.PausedProjectNoContextHandoverTest.test_done_project_also_gets_no_threshold_handover` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+12) |
| `test_steward_ctx.PausedProjectNoContextHandoverTest.test_planned_project_still_hands_over_at_threshold` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+13) |
| `test_steward_ctx.PausedProjectNoContextHandoverTest.test_context_question_on_paused_project_does_not_start_a_handover` | closing::context_threshold_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic, gates::long_texts_stay_within_regex_limits (+16) |
| `test_steward_ctx.HandoverDeferTest.test_pure_decision` | closing::handover_defer_decision_vectors |
| `test_steward_ctx.HandoverDeferTest.test_subagent_active_defers_then_hands_over_when_quiet` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+13) |
| `test_steward_ctx.HandoverDeferTest.test_busy_and_unknown_defer` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+13) |
| `test_steward_ctx.HandoverDeferTest.test_history_fallback_defers_too` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+13) |
| `test_steward_ctx.HandoverDeferTest.test_force_by_ratio` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+13) |
| `test_steward_ctx.HandoverDeferTest.test_force_by_time` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+13) |
| `test_steward_ctx.HandoverDeferTest.test_defer_disabled_keeps_old_behaviour` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+13) |
| `test_steward_ctx.HandoverDeferTest.test_below_threshold_drops_deferral` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+15) |
| `test_steward_ctx.HandoverDeferTest.test_brain_same_rule` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+14) |
| `test_steward_ctx.HandoverDeferTest.test_no_second_action_while_deferred` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::p_pp (+14) |
| `test_steward_ctx.HandoverDeferTest.test_context_question_path_defers` | closing::context_answer_vectors, closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors (+18) |
| `test_steward_ctx.HandoverDeferTest.test_engine_logs_deferral` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_dialog_stuck.ClassifyTest.test_kinds` | AÇIK (taşınmadı ya da kısmen): `trust_dialog.classify` pane metninden diyalog türü (güven/devam seçici/bilinmeyen) saf sınıflandırma; rs/tmux ve rs/prov taşımadı, iz T4 |
| `test_steward_dialog_stuck.ClassifyTest.test_history_mention_is_not_dialog` | AÇIK (taşınmadı ya da kısmen): `trust_dialog.classify` pane metninden diyalog türü (güven/devam seçici/bilinmeyen) saf sınıflandırma; rs/tmux ve rs/prov taşımadı, iz T4 |
| `test_steward_dialog_stuck.ClassifyTest.test_head_is_first_two_lines` | AÇIK (taşınmadı ya da kısmen): `trust_dialog.classify` pane metninden diyalog türü (güven/devam seçici/bilinmeyen) saf sınıflandırma; rs/tmux ve rs/prov taşımadı, iz T4 |
| `test_steward_dialog_stuck.RecoverTest.test_unknown_dialog_presses_no_keys_and_notifies_once` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): trust_dialog.classify, web_steward._recover_dialog; AÇIK (Rust'ta yok): trust_dialog.classify |
| `test_steward_dialog_stuck.RecoverTest.test_trust_unregistered_folder_not_touched` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): trust_dialog.classify, web_steward._recover_dialog; AÇIK (Rust'ta yok): trust_dialog.classify |
| `test_steward_dialog_stuck.RecoverTest.test_trust_registered_folder_accepted` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._recover_dialog/_wait_prompt_ready` tuş gönderme ve bekleme döngüsü (tmux sahte); uygulama, iz T10 |
| `test_steward_dialog_stuck.RecoverTest.test_accepted_then_waits_for_prompt_marker_before_send` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._recover_dialog/_wait_prompt_ready` tuş gönderme ve bekleme döngüsü (tmux sahte); uygulama, iz T10 |
| `test_steward_dialog_stuck.RecoverTest.test_wait_prompt_ready_times_out_but_does_not_block` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._recover_dialog/_wait_prompt_ready` tuş gönderme ve bekleme döngüsü (tmux sahte); uygulama, iz T10 |
| `test_steward_dialog_stuck.RecoverTest.test_wait_prompt_ready_immediate` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._recover_dialog/_wait_prompt_ready` tuş gönderme ve bekleme döngüsü (tmux sahte); uygulama, iz T10 |
| `test_steward_dialog_stuck.RecoverTest.test_send_fail_streak_notifies` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._note_send_result |
| `test_steward_dialog_stuck.ExplainTest.test_dialog_stuck_and_send_failed_codes` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, idletext::next_work_hint_vectors (+2) |
| `test_steward_digests.TestDigests.test_empty` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_digests.TestDigests.test_order_and_cap` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_digests.TestDigests.test_read_and_redact` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_digests.TestDigests.test_size_cap` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_digests.TestDigests.test_path_safety` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_digests.TestDigests.test_other_identity_and_reviewer` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings |
| `test_steward_directive_retry.ClientRetry.test_timeout_then_success_same_did_long_timeout` | AÇIK (taşınmadı ya da kısmen): `commands/steward._api_idempotent` aynı `_did` ile yeniden deneme ve `unknown_outcome`; CLI istemcisinde karar, iz T6 |
| `test_steward_directive_retry.ClientRetry.test_all_attempts_timeout_reports_unknown_outcome` | AÇIK (taşınmadı ya da kısmen): `commands/steward._api_idempotent` aynı `_did` ile yeniden deneme ve `unknown_outcome`; CLI istemcisinde karar, iz T6 |
| `test_steward_directive_retry.ClientRetry.test_real_errors_are_not_retried` | AÇIK (taşınmadı ya da kısmen): `commands/steward._api_idempotent` aynı `_did` ile yeniden deneme ve `unknown_outcome`; CLI istemcisinde karar, iz T6 |
| `test_steward_directive_retry.ServerDedupe.test_same_did_delivers_once` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_steward_directive_retry.ServerDedupe.test_bad_did_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_steward_directive_retry.ServerDedupe.test_failed_delivery_not_cached` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_steward_directive_trace.Trace.test_trace_has_sha1_prefix_and_delivered_flag` | AÇIK (taşınmadı ya da kısmen): `web_steward._directive_trace` günlükte metin yerine sha1 öneki ve teslim bayrağı; saf, iz T10 |
| `test_steward_directive_trace.Trace.test_empty_text_has_no_hash` | AÇIK (taşınmadı ya da kısmen): `web_steward._directive_trace` günlükte metin yerine sha1 öneki ve teslim bayrağı; saf, iz T10 |
| `test_steward_directive_trace.DeferLogged.test_deferred_event_carries_hash_and_not_delivered` | gates::directive_defer_reason_vectors, identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._brain_directive_defer |
| `test_steward_directive_trace.DeferLogged.test_old_call_without_text_still_works` | gates::directive_defer_reason_vectors, identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._brain_directive_defer |
| `test_steward_engine_multi.TestTwoIdentityTick.test_each_identity_acts_only_on_its_own_and_writes_only_its_own_files` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+64); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.tail_log, web_steward._ctx, web_steward.summary, web_steward.tick_round |
| `test_steward_engine_multi.TestTwoIdentityTick.test_markers_land_in_the_owners_store_adhoc_only_default` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+89); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_questions, web_steward.tick_round |
| `test_steward_engine_multi.TestTwoIdentityTick.test_max_starts_total_is_shared_across_identities` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+61); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_round |
| `test_steward_engine_multi.TestTwoIdentityTick.test_max_active_total_counts_the_other_identity` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+70); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_round |
| `test_steward_engine_multi.TestTwoIdentityTick.test_disabled_identity_is_skipped` | explain::explain_idle_all_vectors, gates::panic_path_is_under_default_root, gates::upper_main_views_vectors, identity::brain_name_for_vectors (+46); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.tick_round |
| `test_steward_engine_multi.TestTwoIdentityTick.test_one_identity_failing_does_not_skip_the_other` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+61); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, web_steward.tick_round |
| `test_steward_engine_multi.TestTwoIdentityTick.test_manual_action_does_not_wait_for_another_identitys_tick` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+58); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ctx, web_steward.http_post, web_steward.tick_once |
| `test_steward_engine_multi.TestTwoIdentityTick.test_restart_does_not_deadlock_on_its_own_lock` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_engine_multi.TestIdentityGate.test_engine_of_one_identity_cannot_touch_the_other` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.tail_log, web_steward._apply |
| `test_steward_engine_multi.TestIdentityGate.test_global_prefix_resolution` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._project_for_session, web_steward._running_names_for, web_steward._target, web_steward._world |
| `test_steward_engine_multi.TestIdentityGate.test_human_calls_are_unrestricted` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_engine_multi.TestIdentityGate.test_non_default_brain_is_governed_like_default_p5` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_engine_multi.TestConflictAndRegister.test_ownership_conflict_logged_once_a_day_and_in_status` | cards::card_one_liner_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+55); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.http_get, web_steward.invalidate_summary, web_steward.summary, web_steward.tick_once |
| `test_steward_engine_multi.TestConflictAndRegister.test_no_conflict_key_without_conflicts` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+50); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.invalidate_summary, web_steward.summary, web_steward.tick_once |
| `test_steward_engine_multi.TestConflictAndRegister.test_register_checks_claim_before_side_effects_and_warns_on_prefix` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_steward_engine_multi.TestEngineGolden.test_default_tick_once_matches_golden` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors, explain::explain_idle_all_vectors (+100); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_ideas, steward.save_projects, steward.save_questions, steward.save_state (+2) |
| `test_steward_explain_idle.Explain.test_phase` | explain::explain_idle_vectors, explain::p_why |
| `test_steward_explain_idle.Explain.test_notes_wait_and_cadence` | explain::explain_idle_vectors, explain::p_why, idletext::notes_wait_vectors, idletext::one_line_vectors |
| `test_steward_explain_idle.Explain.test_questions` | explain::explain_idle_vectors, explain::p_why, idletext::notes_wait_vectors, idletext::one_line_vectors |
| `test_steward_explain_idle.Explain.test_not_running_decisions` | explain::explain_idle_vectors, explain::p_why, identity::derived_of_vectors, identity::p_project_key (+1) |
| `test_steward_explain_idle.Explain.test_loop_guard` | explain::explain_idle_vectors, explain::p_why, idletext::notes_wait_vectors |
| `test_steward_explain_idle.Explain.test_running_session_reasons` | explain::explain_idle_vectors, explain::p_why, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors (+19) |
| `test_steward_explain_idle.Explain.test_matches_engine_nudge_decision` | explain::explain_idle_vectors, explain::p_why, idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors (+17) |
| `test_steward_explain_idle.Explain.test_all_and_lang` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why |
| `test_steward_explain_idle.ConfigAndLoopReset.test_new_ui_keys` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_config, web_steward.steward_config |
| `test_steward_explain_idle.ConfigAndLoopReset.test_loop_reset_human_only` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward.http_loop_reset, web_steward.loop_guard_list |
| `test_steward_generic.TestConfig.test_generic_defaults_to_sonnet_medium` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_projects |
| `test_steward_generic.TestConfig.test_own_block_is_the_owners_explicit_choice` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config |
| `test_steward_generic.TestConfig.test_default_can_never_be_generic` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config |
| `test_steward_generic.TestCreate.test_http_create_with_role_generic` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.http_identity_create |
| `test_steward_generic.TestCreate.test_cli_create_with_role_generic` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings |
| `test_steward_generic.TestCreate.test_list_row_carries_role_generic` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_steward.stewards_summary |
| `test_steward_generic.TestBrainMd.test_generic_section_only_for_generic` | prompts::build_workspace_claude_md_vectors, prompts::identity_section_vectors |
| `test_steward_generic.TestBrainMd.test_ensure_workspace_writes_generic_section` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.ensure_workspace |
| `test_steward_generic.TestBacklog.test_classification` | cards::p_short, gates::generic_backlog_vectors, prompts::p_clip |
| `test_steward_generic.TestBacklog.test_empty_and_dedup_and_cap` | cards::p_short, gates::generic_backlog_vectors, prompts::p_clip |
| `test_steward_generic.TestBacklog.test_tour_prompt_renders_backlog_only_when_present` | prompts::build_tour_prompt_vectors, prompts::p_clip |
| `test_steward_generic.TestUpperTier.test_is_upper_tier` | gates::is_upper_tier_vectors |
| `test_steward_generic.TestUpperTier.test_approval_is_specific_to_project_model_effort` | gates::upper_tier_approved_vectors, gates::upper_tier_question_text_vectors, gates::upper_tier_tag_vectors |
| `test_steward_generic.TestUpperGate.test_brain_directive_to_opus_refused_and_question_opened_once` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::brain_may_answer_vectors, gates::is_generic_vectors (+57); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, steward.tail_log, web_steward.http_directive |
| `test_steward_generic.TestUpperGate.test_owner_approval_opens_the_gate` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::is_generic_vectors, gates::is_upper_tier_vectors (+58); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_steward_generic.TestUpperGate.test_owner_rejection_keeps_it_closed` | gates::is_generic_vectors, gates::is_upper_tier_vectors, gates::panic_path_is_under_default_root, gates::upper_tier_approved_vectors (+55); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_directive |
| `test_steward_generic.TestUpperGate.test_human_and_non_generic_are_free` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::is_upper_tier_vectors, gates::panic_path_is_under_default_root (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward.http_directive |
| `test_steward_generic.TestUpperGate.test_restart_refused_before_stop` | gates::is_generic_vectors, gates::is_upper_tier_vectors, gates::upper_tier_approved_vectors, gates::upper_tier_question_text_vectors (+51); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_restart |
| `test_steward_generic.TestUpperGate.test_set_project_gate` | cards::card_one_liner_vectors, cards::card_path_vectors, gates::is_generic_vectors, gates::is_upper_tier_vectors (+40); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_project_upsert |
| `test_steward_generic.TestUpperGate.test_register_gate_before_side_effects` | gates::is_generic_vectors, gates::is_upper_tier_vectors, gates::upper_tier_approved_vectors, gates::upper_tier_question_text_vectors (+38); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_register |
| `test_steward_generic.TestDynamicProjects.test_remove_is_human_only_and_logged` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.tail_log, web_steward.http_project_remove |
| `test_steward_generic.TestDynamicProjects.test_cli_drop` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_generic.TestDynamicProjects.test_panel_add_then_tick_treats_it_as_normal_project` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.project_owner, web_steward.http_project_upsert |
| `test_steward_generic.TestTourBacklog.test_generic_tour_item_has_backlog` | cards::p_short, gates::generic_backlog_vectors, gates::is_generic_vectors, identity::brain_name_for_vectors (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.run_tour |
| `test_steward_generic.TestTourBacklog.test_plain_steward_tour_is_unchanged` | gates::is_generic_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.run_tour |
| `test_steward_get_paths_complete.GetPathsCompleteTest.test_every_handled_get_path_is_registered` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.py` kaynağında her işlenen GET yolunun `_GET_PATHS`te olduğu denetimi; Python route tablosu, iz T10 |
| `test_steward_handover_log_session.HandoverLogSessionTest.test_log_has_session_name` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_handover` günlük kaydına gerçek oturum adını yazar (hepsi sahte); HTTP ucu, iz T10 |
| `test_steward_handover_questions.HandoverQuestionsTest.test_note_lists_only_own_open_questions` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_handover_questions.HandoverQuestionsTest.test_note_is_bounded` | notify::handover_questions_note_vectors |
| `test_steward_handover_questions.HandoverQuestionsTest.test_local_handover_passes_extra_only_when_open_questions` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._local_handover |
| `test_steward_ho_halted.HoHaltedTest.test_paused_ready_no_respawn_session_stays` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+24) |
| `test_steward_ho_halted.HoHaltedTest.test_paused_session_gone_no_start` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+10) |
| `test_steward_ho_halted.HoHaltedTest.test_done_ready_no_respawn` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+24) |
| `test_steward_ho_halted.HoHaltedTest.test_planned_unchanged_respawn_and_start` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+24) |
| `test_steward_ho_halted.HoHaltedTest.test_planning_unchanged` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+24) |
| `test_steward_ho_halted.HoHaltedTest.test_done_close_flow_still_stops` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+24) |
| `test_steward_ho_halted.HoHaltedTest.test_paused_busy_waits_then_halts` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+12) |
| `test_steward_ho_on_open.ResumeLacksHoTest.test_work_without_ho_is_detected` | markers::needs_ho_rfh_marker_in; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._resume_lacks_ho |
| `test_steward_ho_on_open.ResumeLacksHoTest.test_ho_done_is_clean` | markers::needs_ho_rfh_marker_in; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._resume_lacks_ho |
| `test_steward_ho_on_open.ResumeLacksHoTest.test_new_request_after_ho_needs_ho_again` | markers::needs_ho_rfh_marker_in; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._resume_lacks_ho |
| `test_steward_ho_on_open.ResumeLacksHoTest.test_empty_conversation_is_clean` | AÇIK (taşınmadı ya da kısmen): `web_steward._resume_lacks_ho` devirsiz biten konuşmayı transkriptten saptar (cli/ayar kapıları); dosya okuyan karar, iz T10 |
| `test_steward_ho_on_open.ResumeLacksHoTest.test_off_and_non_claude_and_ucli_record` | AÇIK (taşınmadı ya da kısmen): `web_steward._resume_lacks_ho` devirsiz biten konuşmayı transkriptten saptar (cli/ayar kapıları); dosya okuyan karar, iz T10 |
| `test_steward_ho_on_open.ResumeLacksHoTest.test_missing_jsonl` | AÇIK (taşınmadı ya da kısmen): `web_steward._resume_lacks_ho` devirsiz biten konuşmayı transkriptten saptar (cli/ayar kapıları); dosya okuyan karar, iz T10 |
| `test_steward_ho_on_open.EnsureRunningHoOnOpenTest.test_lacking_ho_resumes_then_hands_over` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_steward_ho_on_open.EnsureRunningHoOnOpenTest.test_clean_open_no_handover` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_steward_ho_on_open.EnsureRunningHoOnOpenTest.test_handover_failure_no_pending` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_steward_ho_reask.Reask.test_owner_talk_after_request_asks_again_once` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index, tick::golden_world_none (+1) |
| `test_steward_ho_reask.Reask.test_the_request_itself_is_not_owner_talk` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index, tick::golden_world_none (+1) |
| `test_steward_ho_reask.Reask.test_ready_marker_still_closes` | tick::bad_state_types_are_errors, tick::golden_default_world, tick::golden_default_world_built_index, tick::golden_world_none (+1) |
| `test_steward_http.HttpTest.test_idea_export_project_todo_hides_idea_and_keeps_record` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get, web_steward.http_post |
| `test_steward_http.HttpTest.test_idea_export_all_tbd_and_idempotent` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_http.HttpTest.test_idea_export_appends_under_existing_heading_and_validates` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get, web_steward.http_post |
| `test_steward_http.HttpTest.test_running_names_resolve_digit_in_project_name` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._running_names_for |
| `test_steward_http.HttpTest.test_project_ask_answer_idea_note` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+48); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get, web_steward.http_post |
| `test_steward_http.HttpTest.test_ask_with_options_notifies_with_link_once` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get, web_steward.http_post |
| `test_steward_http.HttpTest.test_question_page_auth_and_answer_flow` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+25); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.http_question_page |
| `test_steward_http.HttpTest.test_register_creates_folder_goal_and_roster` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_get, web_steward.http_post |
| `test_steward_http.HttpTest.test_tick_applies_actions_with_mocked_views` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+65); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.load_state, web_steward.tick_once |
| `test_steward_http.HttpTest.test_refresh_card_writes_summary_and_logs` | cards::build_card_prompt_vectors, cards::card_path_vectors, cards::p_short, cards::p_str_list (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.build_raw_card, steward.load_card, steward.tail_log, web_steward.refresh_card |
| `test_steward_http.HttpTest.test_refresh_card_failure_keeps_old_card_or_writes_raw` | cards::build_card_prompt_vectors, cards::card_path_vectors, cards::p_short, cards::p_str_list (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.build_raw_card, steward.load_card, web_steward.refresh_card |
| `test_steward_http.HttpTest.test_refresh_due_cards_rules` | cards::build_card_prompt_vectors, cards::card_path_vectors, cards::card_refresh_reason_vectors, cards::p_goal_from_docs (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.refresh_due_cards |
| `test_steward_http.HttpTest.test_tick_runs_card_step_unless_disabled` | cards::build_card_prompt_vectors, cards::card_path_vectors, cards::card_refresh_reason_vectors, cards::p_short (+65); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, steward.load_card, steward.save_card, web_steward.card_tick (+1) |
| `test_steward_http.HttpTest.test_respawn_marks_card_stale` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_card, steward.load_projects, steward.save_card, web_steward._apply (+1) |
| `test_steward_http.HttpTest.test_cards_in_context_projects_and_api` | cards::build_card_prompt_vectors, cards::card_one_liner_vectors, cards::card_path_vectors, cards::card_refresh_reason_vectors (+45); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_projects, web_steward._enrich_item, web_steward.http_get, web_steward.http_post (+1) |
| `test_steward_http.HttpTest.test_observe_tick_records_would_and_touches_nothing` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+55); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.load_projects, steward.tail_log, web_steward.summary, web_steward.tick_once |
| `test_steward_http.HttpTest.test_observe_still_runs_questions_ideas_and_phase_changes` | closing::context_threshold_vectors, closing::is_context_question_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+95); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.load_ideas, steward.load_projects, web_steward.tick_once |
| `test_steward_http.HttpTest.test_act_mode_applies_and_logs_actions` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+60); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.tail_log, web_steward.tick_once |
| `test_steward_http.HttpTest.test_brain_calls_are_dry_in_observe_but_cli_calls_apply` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::directive_defer_reason_vectors, gates::is_upper_tier_vectors (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): mcp_steward._directive, mcp_steward._handover, mcp_steward._restart, mcp_steward._stop, settings.save_settings (+2) |
| `test_steward_http.HttpTest.test_brain_cannot_touch_unregistered_session` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::panic_path_is_under_default_root, identity::brain_name_for_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.tail_log, web_steward.http_post |
| `test_steward_http.HttpTest.test_brain_may_touch_brain_and_registered_projects` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, steward.load_state, web_steward.http_post |
| `test_steward_http.HttpTest.test_apply_gate_denies_engine_actions_on_unregistered_sessions` | identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward._apply |
| `test_steward_http.HttpTest.test_daily_summary_runs_once_after_hour_and_notifies` | explain::explain_idle_all_vectors, gates::panic_path_is_under_default_root, gates::upper_main_views_vectors, identity::build_ownership_index_vectors (+36); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, steward.load_state, steward.log_event, steward.save_state (+3) |
| `test_steward_http.HttpTest.test_summary_api_and_cli` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.log_event, web_steward.http_get |
| `test_steward_http.HttpTest.test_handover_route_marks_pending` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+12); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.http_post |
| `test_steward_http.JobRequestGateTest.test_gate_pure` | gates::bad_values_are_errors, gates::job_request_gate_vectors |
| `test_steward_http.JobRequestGateTest.test_brain_bare_devam_rejected_owner_allowed` | gates::bad_values_are_errors, gates::brain_may_answer_vectors, gates::job_request_gate_vectors, gates::long_texts_stay_within_regex_limits (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_answer |
| `test_steward_http.JobRequestGateTest.test_brain_red_closes_and_opens_owner_question` | gates::bad_values_are_errors, gates::brain_may_answer_vectors, gates::job_request_gate_vectors, gates::long_texts_stay_within_regex_limits (+36); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_answer |
| `test_steward_http.JobRequestGateTest.test_red_feedback_to_project_session_and_no_repeat_owner_question` | gates::bad_values_are_errors, gates::brain_may_answer_vectors, gates::job_request_gate_vectors, gates::long_texts_stay_within_regex_limits (+36); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_answer |
| `test_steward_http.JobRequestGateTest.test_job_kinds_list_shapes` | AÇIK (taşınmadı ya da kısmen): `web_steward._job_kinds_list` iş türü yanıtı biçimleri; saf normalize, iz T10 |
| `test_steward_http.JobRequestGateTest.test_brain_answer_after_submit_ok` | gates::bad_values_are_errors, gates::brain_may_answer_vectors, gates::job_request_gate_vectors, gates::long_texts_stay_within_regex_limits (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.new_record, steward_jobs.save_record, web_steward.http_answer |
| `test_steward_http.SkipMemoryHttpTest.test_skip_records_signature_from_last_tour` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward.http_skip |
| `test_steward_http.SkipMemoryHttpTest.test_close_stale_answer_action_marks_delivered` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_http.ActionJournalTest.test_crash_between_state_save_and_apply_replays_once` | closing::context_threshold_vectors, closing::is_context_question_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+95); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_state, web_steward.tick_once |
| `test_steward_http.ActionJournalTest.test_normal_tick_leaves_no_journal_and_no_duplicates` | closing::context_threshold_vectors, closing::is_context_question_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+95); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_state, web_steward.tick_once |
| `test_steward_http.ActionJournalTest.test_replay_skips_duplicate_idea` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+47); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_state, steward.save_state, web_steward._journal_entries, web_steward.tick_once |
| `test_steward_http.DryReportTest.test_report_counts_and_window` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, report::dry_report_text_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.dry_report |
| `test_steward_http.DryReportTest.test_ask_due_only_known_kip_after_72h_once` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, report::dry_ask_due_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.dry_report |
| `test_steward_http.DryReportTest.test_maybe_dry_ask_opens_one_question_and_not_again` | identity::from_dict_drops_unknown_and_requires, identity::normalize_host_edges, identity::normalize_host_vectors, identity::p_pp (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.maybe_dry_ask |
| `test_steward_http.DryReportTest.test_no_ask_when_kip_already_act` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, report::dry_ask_due_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.maybe_dry_ask |
| `test_steward_http.BrainWakeGateTest.test_brain_directive_capped_per_day_separately_from_due` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._wake_gate, web_steward._wake_record |
| `test_steward_http.BrainWakeGateTest.test_brain_gate_dry_logs_would_and_sends` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._wake_gate, web_steward._wake_record |
| `test_steward_http.WakeGateTest.test_first_send_never_gated_then_repeat_dry_logs_but_sends_act_skips` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, steward.tail_log, web_steward._wake_gate, web_steward._wake_record |
| `test_steward_http.WakeGateTest.test_gate_is_skipped_when_the_directive_just_opened_the_session` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, web_steward._give_directive, web_steward._wake_record |
| `test_steward_http.WakeGateTest.test_other_text_other_reason_answer_off_and_window` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward._wake_gate, web_steward._wake_record |
| `test_steward_http.BigResumeTest.test_oversized_detection` | AÇIK (taşınmadı ya da kısmen): `web_steward._oversized_resume` büyük bağlamda resume etmeme eşiği (token okuyucu sahte); web_steward kararı, iz T10 |
| `test_steward_http.BigResumeTest.test_small_unknown_other_cli_and_off_keep_resume` | AÇIK (taşınmadı ya da kısmen): `web_steward._oversized_resume` büyük bağlamda resume etmeme eşiği (token okuyucu sahte); web_steward kararı, iz T10 |
| `test_steward_http.BigResumeTest.test_ensure_running_starts_fresh_for_big_context` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward._ensure_running, web_steward.configure |
| `test_steward_http.WakeCapPanicTest.test_daily_cap_dry_and_act_and_reset_on_answer` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, steward.tail_log, web_steward._wake_gate, web_steward._wake_record |
| `test_steward_http.WakeCapPanicTest.test_panic_flag_forces_observe_and_blocks_brain_directive` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+47); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.panic_active, web_steward.http_directive, web_steward.http_panic, web_steward.tick_once |
| `test_steward_http.BlockedEscalationTest.test_blocked_waits_four_hours_routine_thirty_minutes` | closing::context_threshold_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits, identity::derived_of_vectors (+16) |
| `test_steward_http.BlockedEscalationTest.test_owner_only_denial_escalates_routine_immediately` | gates::brain_may_answer_vectors, gates::is_readonly_job_request_vectors, gates::long_texts_stay_within_regex_limits, identity::build_ownership_index_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_answer |
| `test_steward_http.BlockedEscalationTest.test_owner_only_denial_blocks_brain_directive_until_answered` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::brain_may_answer_vectors, gates::is_readonly_job_request_vectors (+55); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_answer, web_steward.http_directive |
| `test_steward_http.BlockedEscalationTest.test_owner_pending_block_pure` | gates::owner_pending_block_vectors |
| `test_steward_http.BlockedEscalationTest.test_protocol_and_guide_derive_from_owner_topics` | prompts::build_workspace_claude_md_vectors, prompts::identity_section_vectors |
| `test_steward_hyphen_names.ValidNameTest.test_hyphen_rules` | identity::name_rules_edges, identity::valid_name_vectors |
| `test_steward_hyphen_names.HyphenProjectTest.test_store_and_session_mapping` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.ownership_index |
| `test_steward_hyphen_names.HyphenProjectTest.test_shorter_prefix_does_not_claim` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_job_gate_and_qcap.Verdict.test_real_request` | gates::job_marker_verdict_vectors |
| `test_steward_job_gate_and_qcap.Verdict.test_status_notes` | gates::job_marker_verdict_vectors |
| `test_steward_job_gate_and_qcap.Verdict.test_unknown_kind_and_no_service` | gates::job_marker_verdict_vectors |
| `test_steward_job_gate_and_qcap.Verdict.test_catalog_unreachable_skips_kind_check_only` | gates::job_marker_verdict_vectors |
| `test_steward_job_gate_and_qcap.Cap.test_open_question_cap_appends_extra` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_job_gate_and_qcap.Cap.test_other_project_job_and_routine_unaffected` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+11) |
| `test_steward_job_gate_and_qcap.Cap.test_bare_choice_answers_only_main_and_reopens_extras` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, steward.save_questions |
| `test_steward_job_gate_and_qcap.Cap.test_written_answer_closes_extras_too` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_job_gate_and_qcap.Cap.test_answered_frees_slot` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_job_gate_and_qcap.Gate.test_rejected_without_service_no_question` | gates::job_marker_verdict_vectors, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward._job_marker_gate |
| `test_steward_job_gate_and_qcap.KindsCatalogue.test_parse_both_shapes` | AÇIK (taşınmadı ya da kısmen): `parse_kinds/closest_kinds/format_kinds` saf; `steward_jobs.py` (dış iş kuyruğu istemcisi), iz T10 |
| `test_steward_job_gate_and_qcap.KindsCatalogue.test_closest_three` | AÇIK (taşınmadı ya da kısmen): `parse_kinds/closest_kinds/format_kinds` saf; `steward_jobs.py` (dış iş kuyruğu istemcisi), iz T10 |
| `test_steward_job_gate_and_qcap.KindsCatalogue.test_format` | AÇIK (taşınmadı ya da kısmen): `parse_kinds/closest_kinds/format_kinds` saf; `steward_jobs.py` (dış iş kuyruğu istemcisi), iz T10 |
| `test_steward_job_gate_and_qcap.KindsCatalogue.test_prompts_mention_catalogue` | Rust testi: pytests::model_rule_mentions_job_kinds_catalogue; AÇIK (taşınmadı ya da kısmen): aynı testin `sj.KINDS_HINT` iddiası Rust'ta yok; `steward_jobs.py` (dış iş kuyruğu istemcisi), iz T10 |
| `test_steward_job_gate_and_qcap.TourLoopSig.test_changing_items_do_not_trip` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_job_gate_and_qcap.TourLoopSig.test_same_items_same_reply_trip` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_job_gate_and_qcap.GateMessage.test_note_has_catalogue_hint_file_rule_and_closest_kinds` | gates::job_marker_verdict_vectors, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward._job_marker_gate |
| `test_steward_jobs.TestServiceRegistry.test_add_list_rm_without_token_in_records` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_services, steward_jobs.remove_service |
| `test_steward_jobs.TestServiceRegistry.test_validation` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service |
| `test_steward_jobs.TestServiceRegistry.test_service_name_cannot_shadow_a_project_and_projects_cannot_take_service_names` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service |
| `test_steward_jobs.TestServiceRegistry.test_token_file_permission_warning` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.token_file_warning |
| `test_steward_jobs.TestPassiveService.test_target_denies_everyone_for_service_sessions` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service, web_steward._target |
| `test_steward_jobs.TestPassiveService.test_every_http_action_refuses_service_sessions` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17) |
| `test_steward_jobs.TestPassiveService.test_tick_never_touches_a_service_session` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+64); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_questions, steward.tail_log, web_steward.tick_once |
| `test_steward_jobs.TestSubmit.test_json_submit_contract_and_local_record` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs |
| `test_steward_jobs.TestSubmit.test_same_request_is_idempotent_locally_and_on_the_server` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs |
| `test_steward_jobs.TestSubmit.test_failed_or_lost_job_can_be_resubmitted_but_live_or_done_cannot` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.update_records |
| `test_steward_jobs.TestSubmit.test_multipart_upload_with_project_files` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24) |
| `test_steward_jobs.TestSubmit.test_file_path_escape_is_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs |
| `test_steward_jobs.TestSubmit.test_only_own_registered_projects` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_job_submit |
| `test_steward_jobs.TestSubmit.test_unregistered_service_and_server_errors` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service, steward_jobs.load_jobs, steward_jobs.remove_service |
| `test_steward_jobs.TestSubmit.test_service_down_at_submit_is_reported_not_raised` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service, steward_jobs.load_jobs, steward_jobs.remove_service |
| `test_steward_jobs.TestSubmit.test_observe_mode_brain_submit_is_only_recorded` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.load_jobs, web_steward.http_job_submit |
| `test_steward_jobs.TestSubmit.test_awaiting_approval_is_surfaced_and_never_approved` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+74); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_jobs, web_steward.tick_once |
| `test_steward_jobs.TestSubmit.test_token_never_reaches_logs_or_state_files` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+25); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service, steward_jobs.poll_jobs, steward_jobs.remove_service |
| `test_steward_jobs.TestPoll.test_poll_updates_record_and_respects_interval` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs, steward_jobs.poll_jobs |
| `test_steward_jobs.TestPoll.test_interval_limits_open_job_polling` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.poll_jobs |
| `test_steward_jobs.TestPoll.test_due_interval_is_per_state_and_finished_counted` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.due_jobs, steward_jobs.poll_jobs |
| `test_steward_jobs.TestPoll.test_summary_is_clipped_and_404_marks_lost_and_foreign_requester_ignored` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.find_job, steward_jobs.load_jobs, steward_jobs.poll_jobs |
| `test_steward_jobs.TestPoll.test_unreachable_is_one_event_with_backoff_and_recovery` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.add_service, steward_jobs.load_jobs, steward_jobs.poll_jobs, steward_jobs.remove_service |
| `test_steward_jobs.TestPoll.test_auth_failure_is_swallowed_and_logged` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.poll_jobs |
| `test_steward_jobs.TestPoll.test_down_service_does_not_break_the_tick` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+71); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service, steward_jobs.remove_service, web_steward.tick_once |
| `test_steward_jobs.TestPoll.test_service_removed_leaves_jobs_untouched` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs, steward_jobs.poll_jobs, steward_jobs.remove_service |
| `test_steward_jobs.TestPoll.test_redirects_are_not_followed` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service, steward_jobs.poll_jobs, steward_jobs.remove_service |
| `test_steward_jobs.TestDeliver.test_result_is_delivered_once_to_the_running_idle_session` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.load_jobs, steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_kick_delivers_without_waiting_for_the_timed_tick` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+74); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.poll_jobs, web_steward._kick_delivery, web_steward.steward_config |
| `test_steward_jobs.TestDeliver.test_kick_is_noop_in_observe_mode` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.poll_jobs, web_steward._kick_delivery, web_steward.steward_config |
| `test_steward_jobs.TestDeliver.test_fast_path_submits_auto_kind_without_the_brain_and_answers_the_item` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, steward.tail_log, web_steward._job_fast_path, web_steward.steward_config |
| `test_steward_jobs.TestDeliver.test_fast_path_defers_to_brain_when_ambiguous_or_not_auto_or_observe` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward._job_fast_path, web_steward.steward_config |
| `test_steward_jobs.TestDeliver.test_fast_path_reads_sql_file_in_project` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._job_fast_path, web_steward.steward_config |
| `test_steward_jobs.TestDeliver.test_fast_path_json_params_and_file` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+29); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._job_fast_path, web_steward.steward_config |
| `test_steward_jobs.TestDeliver.test_waits_while_a_subagent_is_active_or_unknown` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_waits_when_session_busy_or_not_running_and_never_starts_one` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+74); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs, steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_observe_mode_logs_would_deliver_job_and_does_not_mark` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+64); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.load_jobs, steward_jobs.poll_jobs, web_steward.http_job_submit, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_failed_and_cancelled_results_and_artifacts_in_message` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+65); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_approval_notice_then_result_are_two_separate_deliveries` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+66); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs, steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_approval_notice_is_skipped_when_already_approved_before_delivery` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+72); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_only_the_owner_delivers_and_transfer_moves_the_jobs` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+65); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.transfer_project, steward_jobs.load_jobs, steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_failed_send_is_retried_then_given_up` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, steward_jobs.load_jobs, steward_jobs.poll_jobs, web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_tick_polls_in_background_slot_and_delivers_next_tick` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_jobs.TestDeliver.test_no_jobs_means_no_poll_and_no_files` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+69); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_jobs.TestHttpAndMcp.test_routes_and_jobs_listing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get, web_steward.http_post |
| `test_steward_jobs.TestHttpAndMcp.test_list_refresh_polls_now` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_job_submit, web_steward.http_jobs |
| `test_steward_jobs.TestHttpAndMcp.test_mcp_tools_exist_and_have_no_approve_tool` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14) |
| `test_steward_jobs.TestHttpAndMcp.test_mcp_submit_goes_through_panel_api_as_brain` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14) |
| `test_steward_jobs.TestHttpAndMcp.test_kitap_brain_cannot_submit_default_projects_through_mcp_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_jobs.TestCli.test_service_add_list_rm` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.remove_service |
| `test_steward_jobs.TestCli.test_service_does_not_need_a_steward_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14) |
| `test_steward_jobs.TestCli.test_jobs_list_show_poll_ack` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+29); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.load_jobs |
| `test_steward_jobs.TestCli.test_jobs_poll_with_service_down_reports_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.add_service, steward_jobs.remove_service |
| `test_steward_jobs.TestCli.test_identity_selection_for_jobs` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24) |
| `test_steward_jobs.TestParseAutoRequest.test_parser` | AÇIK (taşınmadı ya da kısmen): `parse_auto_request/sql_from_file_text` saf; `steward_jobs.py` (dış iş kuyruğu istemcisi), iz T10 |
| `test_steward_jobs.TestRefreshBounded.test_slow_poll_returns_false_and_runs_in_background_once` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._refresh_jobs_bounded` iş parçacığıyla sınırlı süreli yoklama; eşzamanlılık/uygulama katmanı, iz T10 |
| `test_steward_jobs.TestRefreshBounded.test_fast_poll_is_fresh_and_reports_no_refreshing_flag` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._refresh_jobs_bounded` iş parçacığıyla sınırlı süreli yoklama; eşzamanlılık/uygulama katmanı, iz T10 |
| `test_steward_keepwarm.KeepwarmTest.test_pings_due_idle_big_active` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, markers::scan_markers_corpus (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.KeepwarmTest.test_no_ping_for_session_in_ho_pending` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, markers::scan_markers_corpus (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.KeepwarmTest.test_not_due_window` | AÇIK (taşınmadı ya da kısmen): dürtme penceresi ve asla dürtülmeyen oturum durumları; `steward_keepwarm.plan_keepwarm`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_keepwarm.KeepwarmTest.test_never_definitely_idle` | AÇIK (taşınmadı ya da kısmen): dürtme penceresi ve asla dürtülmeyen oturum durumları; `steward_keepwarm.plan_keepwarm`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_keepwarm.KeepwarmTest.test_no_repeat_in_same_window_and_chain_cap` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, markers::scan_markers_corpus (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.KeepwarmTest.test_text_default_when_no_work` | idletext::next_work_hint_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value, tour::clip_words_vectors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.keepwarm_text |
| `test_steward_keepwarm.KeepwarmTest.test_text_continue_when_work_pending` | idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+12); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.KeepwarmTest.test_text_light_ping_when_finished` | idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.KeepwarmTest.test_empty_last_assistant_is_not_finished` | idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+12); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.KeepwarmTest.test_dry_mode_payload_has_text` | idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+12); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.ChainCloseTest.test_default_dry_and_max3` | Rust testi: pytests::default_keepwarm_chain_close_is_dry_with_three |
| `test_steward_keepwarm.ChainCloseTest.test_act_hands_over_closes_and_defers_pause` | idletext::owner_wait_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.ChainCloseTest.test_dry_writes_no_handover_state_and_does_not_block_act` | idletext::owner_wait_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.ChainCloseTest.test_exempt_off_unregistered_and_paused_only_cut` | AÇIK (taşınmadı ya da kısmen): zincir kapatma muafları; `steward_keepwarm.plan_keepwarm`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_keepwarm.ChainCloseTest.test_real_activity_resets_chain_no_close` | idletext::next_none_stated_vectors, idletext::owner_wait_vectors, markers::p_bare_marker, markers::scan_markers_corpus (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.NoWorkTest.test_no_work_no_keepwarm` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, markers::done_then_work_is_work (+7) |
| `test_steward_keepwarm.NoWorkTest.test_work_gets_keepwarm` | idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+15) |
| `test_steward_keepwarm.NoWorkTest.test_answer_pending_keeps_warm` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, markers::scan_markers_corpus (+2) |
| `test_steward_keepwarm.NoWorkTest.test_no_work_does_not_burn_chain_counter` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, markers::scan_markers_corpus (+2) |
| `test_steward_keepwarm.OwnerWaitTest.test_owner_wait` | idletext::owner_wait_vectors |
| `test_steward_keepwarm.ConditionalNoteTest.test_detect` | tour::is_conditional_note_vectors |
| `test_steward_keepwarm.ConditionalNoteTest.test_conditional_note_gives_no_hint_and_plain_keepwarm` | idletext::is_fable_polish_vectors, idletext::next_work_hint_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.keepwarm_text |
| `test_steward_keepwarm.ChainCloseWarmTest.test_full_chain_closes_while_cache_warm` | idletext::owner_wait_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.ChainCloseWarmTest.test_act_sets_handover_state` | idletext::owner_wait_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.ChainCloseWarmTest.test_real_activity_after_nudge_no_action_before_due` | AÇIK (taşınmadı ya da kısmen): gerçek etkinlik / eksik zincirde eylem yok; `steward_keepwarm.plan_keepwarm`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_keepwarm.ChainCloseWarmTest.test_incomplete_chain_waits_for_due` | AÇIK (taşınmadı ya da kısmen): gerçek etkinlik / eksik zincirde eylem yok; `steward_keepwarm.plan_keepwarm`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_keepwarm.NotOwnerWaitTest.test_waiting_on_other_project_not_closed` | idletext::owner_wait_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.NotOwnerWaitTest.test_open_owner_question_closes` | AÇIK (taşınmadı ya da kısmen): sahip bekleyen açık soruda zincir kapanışı; `steward_keepwarm.plan_keepwarm`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_keepwarm.NotOwnerWaitTest.test_owner_phrase_closes` | idletext::owner_wait_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_keepwarm.NotOwnerWaitTest.test_question_of_other_project_does_not_count` | idletext::owner_wait_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_launch_cli.LaunchKwargsTest.test_no_record_gives_nothing` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_ucli_record_passes_cli_opts_model_effort_from_record` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_ucli_record_passes_permission_mode` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_record_without_permission_mode_omits_key` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_claude_plain_record_with_permission_mode_stays_empty` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_opts_copied_not_aliased` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_latest_instance_of_blueprint_when_no_own_record` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_claude_record_matching_roster_is_old_behaviour` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_claude_record_with_ucli_roster_forces_claude_keeps_steward_model` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_newer_agy_helper_record_does_not_override_claude_roster` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.LaunchKwargsTest.test_unknown_cli_record_ignored` | AÇIK (taşınmadı ya da kısmen): `web_steward._launch_kwargs` oturumu başladığı cli+seçeneklerle yeniden açma (instances kayıtlarından); web_steward kararı, iz T10 |
| `test_steward_launch_cli.EnsureRunningUsesRecordTest.test_ucli_start_gets_recorded_cli_and_opts_and_fresh` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_steward_launch_cli.EnsureRunningUsesRecordTest.test_permission_mode_reaches_start` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_steward_launch_cli.EnsureRunningUsesRecordTest.test_no_record_leaves_start_args_unchanged` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_steward_launch_cli.InstanceRecordsCliOptsTest.test_record_and_mark_started_persist_and_clear_on_cli_change` | gereksiz (bu crate'te sınanacak saf çağrı yok): `instances.record_instance/mark_started` cli_opts saklama, rs/state `parity_roster.rs::mark_started_cli_opts_like_python` (dal rs/state 544c7846, docs/rs-state.md) |
| `test_steward_lessons.ReadTest.test_only_auto_tagged_lines_and_dedup` | AÇIK (taşınmadı ya da kısmen): `read_lessons`: ders dosyasından yalnız otomatik etiketli, tekrarsız satırlar (dosya okur); `steward_lessons.py`, iz T10 |
| `test_steward_lessons.DuplicateSignatureTest.test_same_signature_second_is_duplicate_and_not_sent` | AÇIK (taşınmadı ya da kısmen): `signature/duplicate_ids/pending/lesson_rows` saf; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.SameCauseSignatureTest.test_project_and_numbers_do_not_make_a_new_lesson` | AÇIK (taşınmadı ya da kısmen): `signature/duplicate_ids/pending` saf; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.SameCauseSignatureTest.test_model_digits_still_distinguish` | AÇIK (taşınmadı ya da kısmen): `signature/duplicate_ids/pending` saf; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.SameCauseSignatureTest.test_same_cause_as_a_sent_line_is_not_pending` | AÇIK (taşınmadı ya da kısmen): `signature/duplicate_ids/pending` saf; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.StaleAnswerNoteTest.test_old_answer_carries_its_date` | AÇIK (taşınmadı ya da kısmen): `web_steward._answer_extra` saf; cevap teslimi henüz Rust'ta yok, iz T10 |
| `test_steward_lessons.PruneTest.test_keeps_last_auto_lines_and_manual_notes` | AÇIK (taşınmadı ya da kısmen): `prune_lessons` saf; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.PruneTest.test_write_lesson_prunes_file` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review._write_lesson` ders dosyasını yazıp budar; dosya G/Ç'si, iz T8 |
| `test_steward_lessons.PlanTest.test_sends_one_action_with_batch_limit` | prompts::p_is_project_session, world::pick_delivery_view_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_lessons.line_hash, steward_lessons.plan_lesson_deliveries |
| `test_steward_lessons.PlanTest.test_gates` | prompts::p_is_project_session, world::pick_delivery_view_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_lessons.line_hash, steward_lessons.plan_lesson_deliveries |
| `test_steward_lessons.PlanTest.test_sent_lines_not_resent_and_failures_capped` | prompts::p_is_project_session, world::pick_delivery_view_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_lessons.line_hash, steward_lessons.plan_lesson_deliveries |
| `test_steward_lessons.DeliverTest.test_success_marks_sent_once_and_failure_counts` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward_lessons.line_hash, steward_lessons.pending, web_steward._deliver_lesson |
| `test_steward_lessons.DeliverTest.test_answer_delivery_failures_alert_once_and_answer_stays` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+26); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_lessons.DeliverTest.test_stop_with_pause_payload_pauses_with_reason_after_ok_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_lessons.DeliverTest.test_lessons_reads_reviewer_workspaces_only_when_enabled` | AÇIK (taşınmadı ya da kısmen): `target_project` ve `web_steward._lessons` kapalı ayarda boş; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.AckTest.test_scan_markers_reads_lesson_ack` | markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors (+1) |
| `test_steward_lessons.AckTest.test_parse_ack` | AÇIK (taşınmadı ya da kısmen): `parse_ack/build_lesson_message` saf; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.AckTest.test_message_carries_ids_and_ack_instruction` | AÇIK (taşınmadı ya da kısmen): `parse_ack/build_lesson_message` saf; `steward_lessons.py`, iz T10 |
| `test_steward_lessons.AckStateTest.test_ack_only_for_sent_lessons_first_wins_and_rows` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward_lessons.lesson_rows, steward_lessons.line_hash, steward_lessons.mark_done, steward_lessons.mark_sent |
| `test_steward_lessons.AckStateTest.test_stale_failed_and_resend` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward_lessons.lesson_rows, steward_lessons.line_hash, steward_lessons.mark_sent, steward_lessons.pending (+1) |
| `test_steward_lessons.AckStateTest.test_apply_lesson_ack_action` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward_lessons.line_hash, steward_lessons.mark_sent, web_steward._apply |
| `test_steward_lock.LockRaceTest.test_two_processes_upsert_same_projects_json_lose_nothing` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges, identity::normalize_host_vectors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_lock.LockRaceTest.test_two_processes_questions_and_ideas_lose_nothing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_questions |
| `test_steward_lock.LockRaceTest.test_two_processes_claim_same_name_exactly_one_winner` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges, identity::normalize_host_vectors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_lock.OwnershipTest.test_default_behaviour_unchanged_single_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.remove_project |
| `test_steward_lock.OwnershipTest.test_second_identity_cannot_claim_existing_name` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_lock.OwnershipTest.test_default_cannot_claim_name_owned_by_other_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_lock.OwnershipTest.test_name_free_again_after_remove` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.remove_project |
| `test_steward_lock.OwnershipTest.test_rejected_claim_writes_nothing_for_second_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13) |
| `test_steward_lock.OwnershipTest.test_project_owner_ignores_exclude_and_invalid_dirs` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.project_owner |
| `test_steward_lock.LockTimeoutTest.test_timeout_raises_not_silent` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.steward_lock |
| `test_steward_lock.LockTimeoutTest.test_write_paths_raise_and_leave_file_untouched` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, steward.load_questions, steward.load_state, steward.remove_project, steward.save_state |
| `test_steward_lock.LockTimeoutTest.test_ownership_lock_timeout_blocks_upsert_of_any_identity` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_lock.LockTimeoutTest.test_locks_are_per_identity` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1) |
| `test_steward_lock.LockTimeoutTest.test_lock_released_after_timeout_and_after_exception` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.steward_lock |
| `test_steward_lock.ReentrancyTest.test_same_thread_can_nest_same_lock` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.ownership_lock, steward.steward_lock |
| `test_steward_lock.ReentrancyTest.test_other_thread_blocked_until_release` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.steward_lock |
| `test_steward_loop_guard.LoopGuardTest.test_repeats_without_change_break_once_then_pause` | recovery::loop_guard_vectors, recovery::loop_paused_vectors, recovery::p_loop_sig |
| `test_steward_loop_guard.LoopGuardTest.test_progress_resets_counter` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_loop_guard.LoopGuardTest.test_failing_start_on_absent_session_breaks` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_loop_guard.LoopGuardTest.test_other_kinds_untouched` | recovery::loop_guard_vectors |
| `test_steward_loop_guard.LogDedupTest.test_identical_events_within_window_are_suppressed_and_counted` | logdedup::old_subjects_are_evicted_past_the_cap, logdedup::p_log_dedup; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.log_event |
| `test_steward_main_model.MainSessionModel.test_registered_model_and_effort_are_kept` | prompts::main_session_model_effort_vectors |
| `test_steward_main_model.MainSessionModel.test_only_blank_fields_are_filled` | prompts::main_session_model_effort_vectors |
| `test_steward_main_model.MainSessionModel.test_non_claude_cli_untouched` | prompts::main_session_model_effort_vectors |
| `test_steward_main_model.MainSessionModel.test_remote_unknown_cli_only_claude_models` | prompts::main_session_model_effort_vectors |
| `test_steward_main_model.MainSessionModel.test_non_claude_model_on_claude_cli_untouched` | prompts::main_session_model_effort_vectors |
| `test_steward_main_model.MainSessionModel.test_no_sonnet_known_is_noop` | prompts::main_session_model_effort_vectors |
| `test_steward_main_model.MainModelFromSettings.test_empty_setting_gives_sonnet_medium` | identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::main_session_model_effort_vectors, prompts::phase_model_effort_vectors |
| `test_steward_main_model.MainModelFromSettings.test_registered_record_wins_over_setting` | identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::main_session_model_effort_vectors, prompts::phase_model_effort_vectors |
| `test_steward_main_model.MainModelFromSettings.test_setting_fills_blank_model` | identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::main_session_model_effort_vectors, prompts::phase_model_effort_vectors |
| `test_steward_main_model.MainModelFromSettings.test_invalid_setting_falls_back_to_sonnet` | prompts::main_session_model_effort_vectors, prompts::phase_model_effort_vectors |
| `test_steward_main_model.MainModelFromSettings.test_no_sonnet_in_list_falls_back_to_provider_default` | identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::main_session_model_effort_vectors, prompts::phase_model_effort_vectors |
| `test_steward_main_model.RemoteBlankModel.test_blank_model_on_claude_row_sends_main_default` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._remote_cli/_main_model_effort`: uzak host satırından cli okuyup Ayarlar modelini `/api/start`a gönderme (sahte uzak host); uygulama katmanı, saf kural `main_session_model_effort` vektörlerinde, iz T10 |
| `test_steward_main_model.RemoteBlankModel.test_blank_model_with_leftover_effort` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._remote_cli/_main_model_effort`: uzak host satırından cli okuyup Ayarlar modelini `/api/start`a gönderme (sahte uzak host); uygulama katmanı, saf kural `main_session_model_effort` vektörlerinde, iz T10 |
| `test_steward_main_model.RemoteBlankModel.test_settings_can_revert` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._remote_cli/_main_model_effort`: uzak host satırından cli okuyup Ayarlar modelini `/api/start`a gönderme (sahte uzak host); uygulama katmanı, saf kural `main_session_model_effort` vektörlerinde, iz T10 |
| `test_steward_main_model.RemoteBlankModel.test_non_claude_cli_gets_no_claude_model` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._remote_cli/_main_model_effort`: uzak host satırından cli okuyup Ayarlar modelini `/api/start`a gönderme (sahte uzak host); uygulama katmanı, saf kural `main_session_model_effort` vektörlerinde, iz T10 |
| `test_steward_main_model.RemoteBlankModel.test_non_claude_cli_with_claude_record_is_untouched` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._remote_cli/_main_model_effort`: uzak host satırından cli okuyup Ayarlar modelini `/api/start`a gönderme (sahte uzak host); uygulama katmanı, saf kural `main_session_model_effort` vektörlerinde, iz T10 |
| `test_steward_main_model.RemoteBlankModel.test_unknown_cli_keeps_old_behaviour` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._remote_cli/_main_model_effort`: uzak host satırından cli okuyup Ayarlar modelini `/api/start`a gönderme (sahte uzak host); uygulama katmanı, saf kural `main_session_model_effort` vektörlerinde, iz T10 |
| `test_steward_main_model.RemoteBlankModel.test_respawn_sends_main_default` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._remote_cli/_main_model_effort`: uzak host satırından cli okuyup Ayarlar modelini `/api/start`a gönderme (sahte uzak host); uygulama katmanı, saf kural `main_session_model_effort` vektörlerinde, iz T10 |
| `test_steward_manual_adopt.Adopt.test_all_conditions_adopt_without_question` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Adopt.test_open_question_does_not_delay_and_is_listed_for_closing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+20) |
| `test_steward_manual_adopt.Adopt.test_boundaries_are_exactly_the_hold_duration` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Adopt.test_never_for_done_paused_only_task_or_remote_project` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+17) |
| `test_steward_manual_adopt.Adopt.test_planning_phase_adopts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Adopt.test_needs_closed_registered_name` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Adopt.test_exactly_one_manual_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+13) |
| `test_steward_manual_adopt.Adopt.test_session_signals_fail_closed` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+17) |
| `test_steward_manual_adopt.Adopt.test_recent_or_unreadable_directive_stamp` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Adopt.test_hold_record_required` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+17) |
| `test_steward_manual_adopt.Adopt.test_open_work_required_and_unknown_is_no` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+18) |
| `test_steward_manual_adopt.Adopt.test_confirmation_required` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+18) |
| `test_steward_manual_adopt.Adopt.test_callbacks_only_for_candidates` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+18) |
| `test_steward_manual_adopt.Adopt.test_drain_takes_nothing_new` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+3) |
| `test_steward_manual_adopt.Adopt.test_observe_mode_reports_once_and_writes_no_ownership` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+20) |
| `test_steward_manual_adopt.Refusals.test_negative_answer_blocks_that_name_forever` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+20) |
| `test_steward_manual_adopt.Refusals.test_affirmative_or_other_session_does_not_block` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+22) |
| `test_steward_manual_adopt.Refusals.test_refusal_found_in_merged_texts_and_unknown_format` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+20) |
| `test_steward_manual_adopt.Refusals.test_other_project_answer_ignored` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Refusals.test_deferred_and_pending_answers_hold` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Refusals.test_block_list` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+19) |
| `test_steward_manual_adopt.Refusals.test_later_no_untracks_and_never_readopts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+23) |
| `test_steward_manual_adopt.Refusals.test_no_before_adoption_or_motor_close_does_not_untrack` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+22) |
| `test_steward_manual_adopt.Refusals.test_later_no_after_record_moved_blocks_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+22) |
| `test_steward_manual_adopt.Refusals.test_revert_applies_in_observe_mode_too` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+23) |
| `test_steward_manual_adopt.Override.test_clear_after_auto_adopt_means_owners_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+9) |
| `test_steward_manual_adopt.Override.test_set_back_blocks_undone_name` | world::owned_override_vectors, world::p_block_manual |
| `test_steward_manual_adopt.Override.test_set_same_name_keeps_adoption` | world::owned_override_vectors |
| `test_steward_manual_adopt.Override.test_ordinary_set_and_clear` | world::owned_override_vectors, world::p_block_manual |
| `test_steward_manual_adopt.Override.test_clear_keeps_the_running_session_the_owners` | world::owned_override_vectors, world::p_block_manual, world::update_owned_vectors |
| `test_steward_manual_adopt.Override.test_stale_adoption_record_is_dropped` | world::owned_override_vectors, world::p_block_manual |
| `test_steward_manual_adopt.Override.test_block_list_no_duplicates_and_bounded` | world::owned_override_vectors, world::p_block_manual |
| `test_steward_manual_adopt.Texts.test_notice_has_undo_command` | world::manual_adopt_notice_vectors |
| `test_steward_manual_adopt.Texts.test_close_answer_is_neither_yes_nor_hold` | idletext::is_open_answer_vectors, questions::is_defer_answer_vectors |
| `test_steward_manual_adopt.Texts.test_ask_texts_carry_the_recognised_marks` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+13) |
| `test_steward_manual_adopt.Texts.test_motor_close_never_swallows_a_new_ask` | questions::find_answered_duplicate_vectors, questions::p_words |
| `test_steward_manual_adopt.IdleConfirmed.test_idle_with_old_owner_input` | AÇIK (taşınmadı ya da kısmen): `web_steward._idle_confirmed_of` süreç kaydı + transkript okuyan sıkı boşta doğrulaması (G/Ç); saf kural `manual_adopt_step` vektörlerinde `idle_confirmed` geri çağrısıyla, iz T10 |
| `test_steward_manual_adopt.IdleConfirmed.test_unknown_or_closed_session` | AÇIK (taşınmadı ya da kısmen): `web_steward._idle_confirmed_of` süreç kaydı + transkript okuyan sıkı boşta doğrulaması (G/Ç); saf kural `manual_adopt_step` vektörlerinde `idle_confirmed` geri çağrısıyla, iz T10 |
| `test_steward_manual_adopt.IdleConfirmed.test_record_must_say_idle` | AÇIK (taşınmadı ya da kısmen): `web_steward._idle_confirmed_of` süreç kaydı + transkript okuyan sıkı boşta doğrulaması (G/Ç); saf kural `manual_adopt_step` vektörlerinde `idle_confirmed` geri çağrısıyla, iz T10 |
| `test_steward_manual_adopt.IdleConfirmed.test_owner_input_unknown_recent_or_dialog_open` | AÇIK (taşınmadı ya da kısmen): `web_steward._idle_confirmed_of` süreç kaydı + transkript okuyan sıkı boşta doğrulaması (G/Ç); saf kural `manual_adopt_step` vektörlerinde `idle_confirmed` geri çağrısıyla, iz T10 |
| `test_steward_manual_adopt.IdleConfirmed.test_sibling_transcript_is_not_evidence` | AÇIK (taşınmadı ya da kısmen): `web_steward._idle_confirmed_of` süreç kaydı + transkript okuyan sıkı boşta doğrulaması (G/Ç); saf kural `manual_adopt_step` vektörlerinde `idle_confirmed` geri çağrısıyla, iz T10 |
| `test_steward_manual_adopt.IdleConfirmed.test_current_conversation_needs_own_input_and_launch_sid_counts` | AÇIK (taşınmadı ya da kısmen): `web_steward._idle_confirmed_of` süreç kaydı + transkript okuyan sıkı boşta doğrulaması (G/Ç); saf kural `manual_adopt_step` vektörlerinde `idle_confirmed` geri çağrısıyla, iz T10 |
| `test_steward_manual_adopt.IdleConfirmed.test_probe_error_is_no` | AÇIK (taşınmadı ya da kısmen): `web_steward._idle_confirmed_of` süreç kaydı + transkript okuyan sıkı boşta doğrulaması (G/Ç); saf kural `manual_adopt_step` vektörlerinde `idle_confirmed` geri çağrısıyla, iz T10 |
| `test_steward_manual_adopt.Apply.test_adopts_once_notifies_once_closes_question` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+50); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.load_state, steward.tail_log, web_steward._maintain_manual_adopt (+2) |
| `test_steward_manual_adopt.Apply.test_no_question_is_opened_when_conditions_hold_at_six_hours` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.save_state, web_steward._maintain_manual_adopt, web_steward._maintain_manual_hold (+1) |
| `test_steward_manual_adopt.Apply.test_conditions_not_met_keeps_old_question_path` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+43); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.save_state, steward.tail_log, web_steward._maintain_manual_adopt (+2) |
| `test_steward_manual_adopt.Apply.test_observe_mode_writes_nothing` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, steward.tail_log, web_steward._maintain_manual_adopt, web_steward._maintain_manual_hold (+1) |
| `test_steward_manual_adopt.Apply.test_cli_clear_undoes_and_stays_undone` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, web_steward._maintain_manual_adopt, web_steward._maintain_manual_hold, web_steward._world |
| `test_steward_manual_adopt.Apply.test_cli_set_back_undoes_and_stays_undone` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+47); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, steward.tail_log, web_steward._maintain_manual_adopt, web_steward._maintain_manual_hold (+1) |
| `test_steward_manual_adopt.Apply.test_later_owner_no_untracks` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+53); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.load_state, steward.save_state, steward.tail_log (+3) |
| `test_steward_manual_adopt.Apply.test_error_leaves_world_unchanged` | identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._maintain_manual_adopt, web_steward._maintain_manual_hold, web_steward._world |
| `test_steward_manual_adopt.Apply.test_tick_runs_adoption_before_the_question` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+78); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.load_questions, steward.load_state, steward.save_state, web_steward.tick_once |
| `test_steward_manual_hold.ManualHold.test_classifies_manual` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `manual_hold_step` (+ `World.session_class`): Rust `world::manual_hold_step`, el vakaları `hand_cases.py` L2 bayat izleme bloğu (900 vaka, bozuk `since` dahil) |
| `test_steward_manual_hold.ManualHold.test_starts_clock_then_asks_once_after_6h` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `manual_hold_step` (+ `World.session_class`): Rust `world::manual_hold_step`, el vakaları `hand_cases.py` L2 bayat izleme bloğu (900 vaka, bozuk `since` dahil) |
| `test_steward_manual_hold.ManualHold.test_no_clock_when_registered_runs_paused_or_two_manual` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `manual_hold_step` (+ `World.session_class`): Rust `world::manual_hold_step`, el vakaları `hand_cases.py` L2 bayat izleme bloğu (900 vaka, bozuk `since` dahil) |
| `test_steward_manual_hold.ManualHold.test_session_change_restarts_clock` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `manual_hold_step` (+ `World.session_class`): Rust `world::manual_hold_step`, el vakaları `hand_cases.py` L2 bayat izleme bloğu (900 vaka, bozuk `since` dahil) |
| `test_steward_manual_hold.ManualHold.test_yes_adopts_no_closes` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `manual_hold_step` (+ `World.session_class`): Rust `world::manual_hold_step`, el vakaları `hand_cases.py` L2 bayat izleme bloğu (900 vaka, bozuk `since` dahil) |
| `test_steward_manual_hold.ManualHold.test_yes_after_session_closed_does_not_adopt` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `manual_hold_step` (+ `World.session_class`): Rust `world::manual_hold_step`, el vakaları `hand_cases.py` L2 bayat izleme bloğu (900 vaka, bozuk `since` dahil) |
| `test_steward_manual_hold.ManualHold.test_other_sources_and_delivered_ignored` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf kural `manual_hold_step` (+ `World.session_class`): Rust `world::manual_hold_step`, el vakaları `hand_cases.py` L2 bayat izleme bloğu (900 vaka, bozuk `since` dahil) |
| `test_steward_manual_hold.ExplainManual.test_waiting_shows_minutes_left` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf `explain_idle` `manual_session`: `state.manual_hold` izleme sorusu durumu (`hold_asked`, `hold_minutes_left`); Rust `explain::manual_session`, el vakaları `hand_cases.py` 4430 bloğu |
| `test_steward_manual_hold.ExplainManual.test_asked_and_answered` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf `explain_idle` `manual_session`: `state.manual_hold` izleme sorusu durumu (`hold_asked`, `hold_minutes_left`); Rust `explain::manual_session`, el vakaları `hand_cases.py` 4430 bloğu |
| `test_steward_manual_hold.ExplainManual.test_no_or_foreign_or_bad_record_keeps_old_shape` | gereksiz (bu crate'te sınanacak saf çağrı yok): saf `explain_idle` `manual_session`: `state.manual_hold` izleme sorusu durumu (`hold_asked`, `hold_minutes_left`); Rust `explain::manual_session`, el vakaları `hand_cases.py` 4430 bloğu |
| `test_steward_manual_hold.Apply.test_ask_then_yes_adopts` | AÇIK (taşınmadı ya da kısmen): `web_steward._maintain_manual_hold` state/soru/bildirim/`_record_owned` uygulayıcısı (G/Ç); saf kural `manual_hold_step` vektörlerinde, iz T10 |
| `test_steward_multi.TestGolden.test_world_none_is_byte_identical` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits (+45) |
| `test_steward_multi.TestGolden.test_default_world_is_identical` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits (+62) |
| `test_steward_multi.TestGolden.test_default_world_from_disk_index_is_identical` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits (+66); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.ownership_index, steward.save_projects |
| `test_steward_multi.TestOwnershipIndex.test_two_identities_owners_and_brains` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.discover_steward_ids, steward.ownership_index |
| `test_steward_multi.TestOwnershipIndex.test_settings_ids_reserve_brains_without_dirs` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.ownership_index |
| `test_steward_multi.TestOwnershipIndex.test_conflict_nobody_owns` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.ownership_index |
| `test_steward_multi.TestOwnershipIndex.test_cache_follows_file_changes` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.ownership_index, steward.remove_project |
| `test_steward_multi.TestOwnershipIndex.test_services_are_read_and_reserved` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.ownership_index |
| `test_steward_multi.TestOwnershipIndex.test_reading_writes_nothing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.ownership_index |
| `test_steward_multi.TestReservedNames.test_reserved_reason` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::ownership_index_edges_keep_order, identity::reserved_reason_edges (+1) |
| `test_steward_multi.TestReservedNames.test_claim_rejects_new_reserved_name_but_keeps_existing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.remove_project, steward.save_projects |
| `test_steward_multi.TestReservedNames.test_owned_elsewhere_still_wins_for_other_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13) |
| `test_steward_multi.TestGlobalPrefix.test_ncs_vs_ncs2` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+13) |
| `test_steward_multi.TestGlobalPrefix.test_same_owner_keeps_old_longest_prefix` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+5) |
| `test_steward_multi.TestGlobalPrefix.test_brains_are_never_projects` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+7) |
| `test_steward_multi.TestGlobalPrefix.test_blueprint_can_only_deny` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+12) |
| `test_steward_multi.TestNoCrossActions.test_each_identity_touches_only_its_own` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits (+59) |
| `test_steward_multi.TestNoCrossActions.test_kitap_brain_tours_and_economy_only_for_kitap` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, closing::is_context_question_vectors, gates::long_texts_stay_within_regex_limits (+56) |
| `test_steward_multi.TestNoCrossActions.test_sibling_check_is_per_identity` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+42) |
| `test_steward_multi.TestNoCrossActions.test_conflicted_project_gets_no_actions` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+27) |
| `test_steward_multi.TestMarkers.test_adhoc_markers_only_default_and_project_markers_only_owner` | closing::context_threshold_vectors, gates::p_ask_is_status_line, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+48) |
| `test_steward_multi.TestMarkers.test_adhoc_answer_delivery_only_default` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+27) |
| `test_steward_multi.TestSlots.test_max_active_total_counts_other_identities` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33) |
| `test_steward_multi.TestSlots.test_start_blocked_reason_is_visible` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33) |
| `test_steward_multi.TestSlots.test_start_blocked_reason_auto_start_off` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33) |
| `test_steward_multi.TestSlots.test_max_active_total_counts_only_busy_sessions` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33) |
| `test_steward_multi.TestSlots.test_busy_signal_variants_for_total_slot` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33) |
| `test_steward_multi.TestSlots.test_local_max_active_still_counts_open_sessions` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+30) |
| `test_steward_multi.TestSlots.test_starts_left_budget` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33) |
| `test_steward_multi.TestReviewItems.test_only_own_sessions` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+23) |
| `test_steward_nowork.Check.test_closes_when_nothing_pending` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_nowork.Check.test_aged_open_question_does_not_block_but_answer_pending_does` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_nowork.Check.test_each_blocker` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_nowork.Check.test_open_todo_means_work_unless_session_says_none` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_nowork.Plan.test_dry_lists_and_records_report_without_ho_state` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.plan_no_work_close |
| `test_steward_nowork.Plan.test_act_queues_handover_close_pause_like_keepwarm_chain` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.plan_no_work_close |
| `test_steward_nowork.Plan.test_report_covers_blocked_candidates_too` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.plan_no_work_close |
| `test_steward_nowork.Plan.test_off_and_drain_do_nothing` | AÇIK (taşınmadı ya da kısmen): `plan_no_work_close`: kapalı/drain, muaf adlar, manual sınıf; `steward_nowork.py`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_nowork.Plan.test_exempt_brain_manual_and_phases` | AÇIK (taşınmadı ya da kısmen): `plan_no_work_close`: kapalı/drain, muaf adlar, manual sınıf; `steward_nowork.py`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_nowork.Plan.test_same_idle_period_decided_once` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.plan_no_work_close |
| `test_steward_nowork.Plan.test_world_manual_class_skipped` | AÇIK (taşınmadı ya da kısmen): `plan_no_work_close`: kapalı/drain, muaf adlar, manual sınıf; `steward_nowork.py`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_nowork.PausedOpen.test_idle_open_session_of_inactive_project_is_closed_without_pause` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.plan_no_work_close |
| `test_steward_nowork.PausedOpen.test_work_or_review_items_do_not_block_inactive_but_questions_and_subagents_do` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.plan_no_work_close |
| `test_steward_nowork.StaleVerified.test_stale_after_two_hours_and_reasons` | AÇIK (taşınmadı ya da kısmen): `verified_is_stale/verified_stuck_reason`; `steward_nowork.py`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_nowork.FablePolish.test_note_next_that_is_fable_polish_is_not_work` | idletext::is_fable_polish_vectors, idletext::next_work_hint_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value (+2) |
| `test_steward_nowork.FablePolish.test_polish_only_note_lets_session_close` | idletext::is_fable_polish_vectors, idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.plan_no_work_close |
| `test_steward_nowork.Reopen.test_triggers` | AÇIK (taşınmadı ya da kısmen): `plan_no_work_reopen` tetikleyicileri; `steward_nowork.py`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_nowork.Reopen.test_no_trigger_no_reopen` | AÇIK (taşınmadı ya da kısmen): `plan_no_work_reopen` tetikleyicileri; `steward_nowork.py`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_nowork.ResumeAfterOff.test_changes_made_while_off_only_refresh_the_baseline` | AÇIK (taşınmadı ya da kısmen): `steward_nowork` / `web_steward` uygulama katmanı Rust'ta yok; taban yenilemenin saf kısmı `plan_tick` vektörlerinde |
| `test_steward_nowork.ResumeAfterOff.test_change_between_ordinary_ticks_still_triggers` | AÇIK (taşınmadı ya da kısmen): `steward_nowork` / `web_steward` uygulama katmanı Rust'ta yok; taban yenilemenin saf kısmı `plan_tick` vektörlerinde |
| `test_steward_nowork.OwnerPause.test_setting_phase_by_hand_drops_the_engine_record` | AÇIK (taşınmadı ya da kısmen): `steward_nowork` / `web_steward` uygulama katmanı Rust'ta yok; taban yenilemenin saf kısmı `plan_tick` vektörlerinde |
| `test_steward_nowork.OwnerPause.test_closing_an_owner_paused_session_adds_no_record` | AÇIK (taşınmadı ya da kısmen): `steward_nowork` / `web_steward` uygulama katmanı Rust'ta yok; taban yenilemenin saf kısmı `plan_tick` vektörlerinde |
| `test_steward_nowork.OwnerPause.test_reclosing_an_engine_paused_project_keeps_the_record` | AÇIK (taşınmadı ya da kısmen): `steward_nowork` / `web_steward` uygulama katmanı Rust'ta yok; taban yenilemenin saf kısmı `plan_tick` vektörlerinde |
| `test_steward_nowork.Apply.test_directive_reopens_only_no_work_paused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, steward.save_state, steward.tail_log, web_steward._consume_fresh_start (+1) |
| `test_steward_nowork.Apply.test_cadence_project_stays_planned_after_no_work_close` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, web_steward._apply, web_steward._consume_fresh_start |
| `test_steward_nowork.Apply.test_cadence_project_without_periodic_label_is_paused_after_no_work_close` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, web_steward._apply, web_steward._consume_fresh_start |
| `test_steward_nowork.Apply.test_periodic_label_without_cadence_is_paused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_nowork.Apply.test_manual_only_project_is_still_paused_after_no_work_close` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, web_steward._apply, web_steward._consume_fresh_start |
| `test_steward_nowork.Apply.test_owner_paused_cadence_project_stays_paused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_nowork.Apply.test_manual_pause_is_not_reopened_by_directive` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._no_work_directive_reopen |
| `test_steward_nowork.LessonContext.test_undelivered_lesson_blocks_close_and_reopens` | AÇIK (taşınmadı ya da kısmen): `web_steward._close_ctx` ders kümesi (yalnız `pending`); G/Ç katmanı taşınmadı, iz T10 |
| `test_steward_nowork.LessonContext.test_sent_or_failed_lesson_neither_blocks_nor_reopens` | AÇIK (taşınmadı ya da kısmen): `web_steward._close_ctx` ders kümesi (yalnız `pending`); G/Ç katmanı taşınmadı, iz T10 |
| `test_steward_nowork.ChainStopIsExact.test_pause_payload_stop_passes_exact` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_nudge_hold.NudgeHold.test_plain_idle_is_still_nudged` | idle::idle_hold_reason_vectors, idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+13) |
| `test_steward_nudge_hold.NudgeHold.test_waiting_for_a_run_holds_two_hours` | idle::idle_hold_reason_vectors, idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+19) |
| `test_steward_nudge_hold.NudgeHold.test_project_note_forbids_nudges` | idle::idle_hold_reason_vectors, idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+13) |
| `test_steward_nudge_hold.NudgeHold.test_brain_skip_holds_one_hour` | idle::idle_hold_reason_vectors, idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+13) |
| `test_steward_on_behalf_hold.OnBehalf.test_hold_is_negative_and_not_an_action` | Rust testi: idletext::on_behalf_hold_is_negative_and_not_an_action |
| `test_steward_on_behalf_hold.OnBehalf.test_open_and_instruction_unchanged` | Rust testi: idletext::on_behalf_open_and_instruction_unchanged |
| `test_steward_one_start_per_project.OneStartPerProject.test_two_answers_one_start_and_slot_left_for_other_project` | gereksiz (bu crate'te sınanacak saf çağrı yok): aynı senaryo (planned, paused, done) elle vektörde: `parity/hand_cases.py` "aynı projeye iki cevap" -> `plan_tick_vectors` |
| `test_steward_only_task.Setting.test_default_off_and_bool_roundtrip` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_only_task.Setting.test_text_and_number_forms_are_coerced` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_only_task.Setting.test_bad_type_is_rejected_before_writing` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_only_task.Setting.test_hand_edited_record_is_normalized_on_load` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward._load_json, steward._save_json, steward.load_projects |
| `test_steward_only_task.Directive.test_planned_phase_text_is_replaced` | markers::reply_language_line_vectors, prompts::build_directive_vectors, prompts::only_task_text_vectors |
| `test_steward_only_task.Directive.test_flag_off_keeps_next_item_text` | markers::reply_language_line_vectors, prompts::build_directive_vectors |
| `test_steward_only_task.Directive.test_extra_and_planning_unchanged` | markers::reply_language_line_vectors, prompts::build_directive_vectors |
| `test_steward_only_task.Directive.test_compact_answer_path_gives_no_todo_job` | markers::reply_language_line_vectors, prompts::build_directive_vectors |
| `test_steward_only_task.Directive.test_stale_note_is_not_rewritten_into_a_todo_job` | idletext::p_note_words, idletext::stale_next_note_vectors, idletext::without_stale_note_vectors, tour::clip_words_vectors |
| `test_steward_only_task.Directive.test_respawn_card_note_keeps_the_restriction` | prompts::only_task_text_vectors, prompts::respawn_note_vectors |
| `test_steward_only_task.ClaudeIdle.test_no_nudge_of_any_kind` | idle::plan_claude_idle_vectors, world::bg_blocks_message_vectors |
| `test_steward_only_task.ClaudeIdle.test_control_flag_off_nudges` | idle::p_forced_open_nudge, idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+19) |
| `test_steward_only_task.UcliIdle.test_no_nudge` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+14) |
| `test_steward_only_task.UcliIdle.test_marker_closes_with_stop_and_no_pause` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+13) |
| `test_steward_only_task.UcliIdle.test_failed_turn_chain_close_does_not_pause` | idle::plan_ucli_idle_vectors, idletext::turn_failed_vectors, idletext::ucli_idle_threshold_vectors, world::bg_blocks_message_vectors |
| `test_steward_only_task.Keepwarm.test_no_keepwarm_and_no_chain_close` | idletext::one_line_vectors, idletext::turn_failed_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm |
| `test_steward_only_task.Tick.test_todo_change_does_not_open_early` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10) |
| `test_steward_only_task.Tick.test_done_and_paused_are_not_touched_by_todo` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10) |
| `test_steward_only_task.Tick.test_cadence_round_still_starts` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10) |
| `test_steward_only_task.Tick.test_only_tbd_left_does_not_suppress_the_round_or_ask` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10) |
| `test_steward_only_task.Tick.test_owner_answer_still_starts_and_follows_phase_rules` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+12) |
| `test_steward_only_task.Tick.test_tour_item_has_flag_and_no_directive_push` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15) |
| `test_steward_only_task.NoWork.test_open_todo_note_and_stated_next_do_not_keep_the_round_open` | idletext::is_fable_polish_vectors, idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_only_task.NoWork.test_undeliverable_review_items_and_owner_claim_do_not_block` | idletext::is_fable_polish_vectors, idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_only_task.NoWork.test_questions_jobs_idle_and_subagent_still_block` | idletext::is_fable_polish_vectors, idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::turn_failed_vectors (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_only_task.NoWork.test_reopen_only_on_owner_answer` | AÇIK (taşınmadı ya da kısmen): `plan_no_work_reopen` yalnız görev projesinde yalnız sahip cevabı tetiği (TODO/review tetiği yok); `steward_nowork.py`; saf planlayıcı, bu crate yalnız steward.py, iz T10 |
| `test_steward_only_task.Deliveries.test_review_findings_are_not_pushed` | prompts::p_is_project_session, world::bg_blocks_message_vectors, world::pick_delivery_view_vectors, world::plan_deliveries_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_advance.plan_advance_deliveries |
| `test_steward_only_task.Deliveries.test_lessons_are_not_pushed` | prompts::p_is_project_session, world::pick_delivery_view_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_lessons.plan_lesson_deliveries |
| `test_steward_only_task.Explain.test_idle_session_reason` | explain::explain_idle_vectors, explain::p_why, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+14) |
| `test_steward_only_task.Explain.test_waiting_cadence_says_why_todo_does_not_open_it` | explain::explain_idle_vectors, explain::p_why, idletext::notes_wait_vectors |
| `test_steward_only_task.Apply.test_no_work_close_keeps_cadence_project_planned` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, web_steward._apply, web_steward._consume_fresh_start |
| `test_steward_only_task.Apply.test_without_cadence_it_is_paused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_only_task.Apply.test_failed_turn_question_does_not_claim_pause` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_only_task.Apply.test_respawn_with_card_note_carries_restriction` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors (+26); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward._remote_respawn |
| `test_steward_only_task.Brain.test_brain_directive_and_restart_are_refused` | gates::is_upper_tier_vectors, gates::panic_path_is_under_default_root, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.http_post |
| `test_steward_only_task.Brain.test_brain_directive_to_other_project_passes` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, gates::is_upper_tier_vectors, gates::panic_path_is_under_default_root (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_only_task.Brain.test_owner_and_cops_directives_pass` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_only_task.Brain.test_brain_cannot_change_the_setting` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.tail_log, web_steward.http_post |
| `test_steward_only_task.Brain.test_mcp_tool_does_not_forward_the_setting` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): mcp_steward._set_project |
| `test_steward_only_task.Brain.test_owner_paths_change_the_setting_and_state_shows_it` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_only_task.Brain.test_tour_item_enrichment_carries_the_flag` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._enrich_item |
| `test_steward_only_task.AutoVerify.test_review_auto_verify_skips_only_task_project` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.auto_review_verify |
| `test_steward_only_task.Cli.test_set_and_listing` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_open_dialog.Transcript.test_unanswered_question_is_open` | gereksiz (bu crate'te sınanacak saf çağrı yok): `owner_dialog.owner_dialog_state` transkriptten açık diyalog; Rust'ta yok, iz T10 |
| `test_steward_open_dialog.Transcript.test_answer_or_dismissal_closes_and_is_owner_input` | gereksiz (bu crate'te sınanacak saf çağrı yok): `owner_dialog.owner_dialog_state` transkriptten açık diyalog; Rust'ta yok, iz T10 |
| `test_steward_open_dialog.Transcript.test_later_turn_or_typed_prompt_closes_an_orphan` | gereksiz (bu crate'te sınanacak saf çağrı yok): `owner_dialog.owner_dialog_state` transkriptten açık diyalog; Rust'ta yok, iz T10 |
| `test_steward_open_dialog.Transcript.test_noise_is_not_owner_input` | gereksiz (bu crate'te sınanacak saf çağrı yok): `owner_dialog.owner_dialog_state` transkriptten açık diyalog; Rust'ta yok, iz T10 |
| `test_steward_open_dialog.Plan.test_threshold_handover_is_never_typed_into_a_dialog` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+14) |
| `test_steward_open_dialog.Plan.test_expired_grace_waits_while_dialog_open_and_records_once` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+23) |
| `test_steward_open_dialog.Plan.test_grace_restarts_when_the_owner_answers` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+26) |
| `test_steward_open_dialog.Plan.test_done_close_is_retried_after_the_dialog` | closing::bad_state_types_are_errors, closing::context_threshold_vectors, closing::request_pause_close_vectors, identity::derived_of_vectors (+31) |
| `test_steward_open_dialog.Plan.test_done_close_is_dropped_when_project_reopens` | closing::bad_state_types_are_errors, closing::context_threshold_vectors, closing::request_pause_close_vectors, identity::derived_of_vectors (+33) |
| `test_steward_open_dialog.Plan.test_deferred_done_close_survives_a_dialog` | closing::bad_state_types_are_errors, closing::context_threshold_vectors, closing::request_pause_close_vectors, identity::derived_of_vectors (+16) |
| `test_steward_open_dialog.Plan.test_pause_close_waits_for_the_dialog` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+13) |
| `test_steward_open_dialog.Plan.test_shutdown_does_not_type_into_a_dialog` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors |
| `test_steward_open_dialog.Plan.test_no_nudge_keepwarm_or_no_work_close` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+12); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_nowork.check_session |
| `test_steward_open_dialog.Send.test_web_handover_refuses_while_dialog_open` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._handover` reddi, `_undo_refused_handover`, uzak olgular; web ucu, iz T10 |
| `test_steward_open_dialog.Send.test_refused_engine_handover_is_not_left_pending` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._handover` reddi, `_undo_refused_handover`, uzak olgular; web ucu, iz T10 |
| `test_steward_open_dialog.Send.test_switch_blocked_handover_is_not_left_pending` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._handover` reddi, `_undo_refused_handover`, uzak olgular; web ucu, iz T10 |
| `test_steward_open_dialog.Send.test_remote_facts_carry_the_dialog` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._handover` reddi, `_undo_refused_handover`, uzak olgular; web ucu, iz T10 |
| `test_steward_outcomes.OutcomeTest.test_start_opened_under_dated_name` | identity::derived_of_vectors, recovery::check_outcomes_vectors, recovery::outcome_baseline_vectors, recovery::p_outcome_project (+2) |
| `test_steward_outcomes.OutcomeTest.test_start_never_opened_is_none_after_window` | recovery::check_outcomes_vectors, recovery::outcome_baseline_vectors, recovery::p_outcome_project, recovery::p_outcome_views (+1) |
| `test_steward_outcomes.OutcomeTest.test_directive_with_new_activity_or_reply` | identity::derived_of_vectors, recovery::check_outcomes_vectors, recovery::outcome_baseline_vectors, recovery::p_loop_sig (+2) |
| `test_steward_outcomes.OutcomeTest.test_other_project_with_same_prefix_does_not_count` | identity::derived_of_vectors, recovery::check_outcomes_vectors, recovery::outcome_baseline_vectors, recovery::p_outcome_project (+1) |
| `test_steward_outcomes.OutcomeTest.test_respawn_new_session_under_project_name` | identity::derived_of_vectors, recovery::check_outcomes_vectors, recovery::outcome_baseline_vectors, recovery::p_loop_sig (+3) |
| `test_steward_outcomes.OutcomeTest.test_directive_baseline_has_no_project` | recovery::outcome_baseline_vectors, recovery::p_outcome_views |
| `test_steward_outcomes.OutcomeTest.test_pending_is_capped` | recovery::check_outcomes_vectors, recovery::p_outcome_views |
| `test_steward_outcomes.OutcomeTest.test_via_passes_through` | identity::derived_of_vectors, recovery::check_outcomes_vectors, recovery::p_outcome_views, recovery::p_via |
| `test_steward_outcomes.BrainDirectiveOutcomeTest.test_register_only_real_sends` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._register_brain_outcome |
| `test_steward_owned.SessionClassTest.test_unrecorded_project_is_own` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+13) |
| `test_steward_owned.SessionClassTest.test_recorded_name_own_other_name_manual` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+13) |
| `test_steward_owned.SessionClassTest.test_empty_record_means_every_session_is_manual` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+13) |
| `test_steward_owned.SessionClassTest.test_brain_never_manual` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+6) |
| `test_steward_owned.UpdateOwnedTest.test_first_sight_rules` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+11) |
| `test_steward_owned.UpdateOwnedTest.test_two_sessions_ambiguous_hands_off` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+11) |
| `test_steward_owned.UpdateOwnedTest.test_recorded_project_untouched` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+11) |
| `test_steward_owned.UpdateOwnedTest.test_seeding_needs_evidence` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+11) |
| `test_steward_owned.EvidenceTest.test_rules` | world::owned_evidence_vectors |
| `test_steward_owned.PlanTickManualTest.test_manual_session_holds_project_no_start_no_handover` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+29) |
| `test_steward_owned.PlanTickManualTest.test_owned_dead_and_no_manual_starts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+18) |
| `test_steward_owned.TargetAndEnsureTest.test_target_denies_manual_session` | identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._target |
| `test_steward_owned.TargetAndEnsureTest.test_ensure_running_refuses_beside_manual_session` | identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running |
| `test_steward_owned.TargetAndEnsureTest.test_ensure_running_uses_owned_session` | identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward._live_sessions, web_steward._target |
| `test_steward_owned.TargetAndEnsureTest.test_start_records_the_new_session` | identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward._ensure_running |
| `test_steward_owned.TargetAndEnsureTest.test_seed_request_seeds_by_evidence_once` | identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, steward.save_state, web_steward._maintain_owned, web_steward._world |
| `test_steward_owned.OwnedCliTest.test_set_and_clear` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state |
| `test_steward_owner_todo.Regex.test_tags` | Rust testi: pytests::owner_todo_line_tags |
| `test_steward_owner_todo.Regex.test_wait_re_covers_new_and_old` | Rust testi: pytests::owner_wait_line_covers_new_and_old |
| `test_steward_owner_todo.Counting.test_scan` | AÇIK (taşınmadı ya da kısmen): `web_steward` TODO.md okuma/sayma (`_scan_todo/_open_work_of/_owner_todo_of`): kutulu/numaralı/kutusuz madde ve sahibe bağlı etiket sayımı; dosya okur ama sayım kuralı saf ve Rust'ta yok (desen sabitleri taşındı), iz T10 |
| `test_steward_owner_todo.Counting.test_scan_unboxed_todo_not_no_work` | AÇIK (taşınmadı ya da kısmen): `web_steward` TODO.md okuma/sayma (`_scan_todo/_open_work_of/_owner_todo_of`): kutulu/numaralı/kutusuz madde ve sahibe bağlı etiket sayımı; dosya okur ama sayım kuralı saf ve Rust'ta yok (desen sabitleri taşındı), iz T10 |
| `test_steward_owner_todo.Counting.test_scan_numbered_checkboxes` | AÇIK (taşınmadı ya da kısmen): `web_steward` TODO.md okuma/sayma (`_scan_todo/_open_work_of/_owner_todo_of`): kutulu/numaralı/kutusuz madde ve sahibe bağlı etiket sayımı; dosya okur ama sayım kuralı saf ve Rust'ta yok (desen sabitleri taşındı), iz T10 |
| `test_steward_owner_todo.Move.test_sent_once_per_24h` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+7) |
| `test_steward_owner_todo.Move.test_zero_remote_busy_and_off` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+6) |
| `test_steward_owner_todo.Move.test_done_project_skipped` | idle::plan_claude_idle_vectors |
| `test_steward_owner_todo.Move.test_dry_mode_does_not_lock_act` | idle::plan_claude_idle_vectors, idletext::one_line_vectors, idletext::turn_failed_vectors, idletext::waiting_for_gate_vectors (+1) |
| `test_steward_owner_todo.Move.test_observe_skips_kind` | Rust testi: pytests::owner_todo_move_is_observe_skipped |
| `test_steward_owner_todo.Explain.test_count_in_why` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, idletext::notes_wait_vectors |
| `test_steward_paths.PathsForTest.test_default_equals_legacy_layout` | cards::card_path_vectors, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1) |
| `test_steward_paths.PathsForTest.test_default_follows_constant_patches` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_paths.PathsForTest.test_other_sid_under_stewards` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_paths.PathsForTest.test_sid_rejects_traversal` | identity::paths_for_vectors, identity::paths_layout_and_errors |
| `test_steward_paths.PathsForTest.test_no_arg_matches_explicit_default_byte_for_byte` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.log_event, steward.save_card, steward.save_state (+2) |
| `test_steward_paths.PathsForTest.test_other_sid_isolated_from_default` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, steward.load_state, steward.log_event, steward.save_state (+1) |
| `test_steward_pause_close.WrapUpText.test_wrap_up_detected` | closing::is_wrap_up_directive_vectors |
| `test_steward_pause_close.WrapUpText.test_plain_work_not_wrap_up` | closing::is_wrap_up_directive_vectors |
| `test_steward_pause_close.WrapUpText.test_keep_phase_flag` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors |
| `test_steward_pause_close.PauseClose.test_idle_session_gets_handover_then_close` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+12) |
| `test_steward_pause_close.PauseClose.test_busy_session_waits` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+12) |
| `test_steward_pause_close.PauseClose.test_not_paused_anymore_clears` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::p_pp, identity::p_project_key (+15) |
| `test_steward_pause_close.PauseClose.test_no_request_no_action` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+12) |
| `test_steward_pause_close.PauseClose.test_gone_session_clears_request` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, prompts::stale_answers_vectors (+8) |
| `test_steward_pause_close.PauseClose.test_request_helper` | closing::bad_state_types_are_errors, closing::request_pause_close_vectors |
| `test_steward_pending_digest.SlotTest.test_slots` | notify::pending_digest_slot_vectors |
| `test_steward_pending_digest.TextTest.test_empty_when_nothing_open` | notify::pending_digest_text_vectors |
| `test_steward_pending_digest.TextTest.test_counts_oldest_and_unnotified` | notify::pending_digest_text_vectors |
| `test_steward_pending_digest.ApplyTest.test_once_per_slot_and_skipped_without_questions` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.maybe_pending_digest |
| `test_steward_question_detail.DetailTest.test_scan_and_actions` | gates::p_ask_is_status_line, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors (+1) |
| `test_steward_question_detail.DetailTest.test_no_detail` | gates::p_ask_is_status_line, markers::p_unwrap_ticks, markers::scan_markers_corpus, markers::scan_markers_vectors (+1) |
| `test_steward_question_detail.DetailTest.test_page_shows_detail` | notify::question_page_html_vectors |
| `test_steward_question_same_ask.SameAskTest.test_two_consecutive_sweeps_keep_one_open_question` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_question_same_ask.SameAskTest.test_answered_sweep_question_does_not_swallow_next_one` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_question_same_ask.SameAskTest.test_same_question_sentence_with_different_lead_merges` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_question_same_ask.SameAskTest.test_only_count_differs_merges_even_after_a_day` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_question_same_ask.SameAskTest.test_identifier_numbers_and_generic_sentences_stay_separate` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10) |
| `test_steward_question_same_ask.SameAskTest.test_other_project_never_merges` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+10) |
| `test_steward_questions_pending_delivery.QuestionHeadTests.test_answered_not_delivered_shows_pending` | AÇIK (taşınmadı ya da kısmen): `commands/steward.question_head` 'teslim bekliyor' etiketi; saf CLI biçimlendirme, iz T6 |
| `test_steward_questions_pending_delivery.QuestionHeadTests.test_answered_delivered_has_no_pending_label` | AÇIK (taşınmadı ya da kısmen): `commands/steward.question_head` 'teslim bekliyor' etiketi; saf CLI biçimlendirme, iz T6 |
| `test_steward_questions_pending_delivery.QuestionHeadTests.test_open_question_has_no_pending_label` | AÇIK (taşınmadı ya da kısmen): `commands/steward.question_head` 'teslim bekliyor' etiketi; saf CLI biçimlendirme, iz T6 |
| `test_steward_quota.ParseTest.test_parse_real_output` | AÇIK (taşınmadı ya da kısmen): `/usage` çıktısı ayrıştırma `parse_usage`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.ParseTest.test_parse_unknown_format_is_none` | AÇIK (taşınmadı ya da kısmen): `/usage` çıktısı ayrıştırma `parse_usage`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.ParseTest.test_reset_rolls_into_next_year` | AÇIK (taşınmadı ya da kısmen): `/usage` çıktısı ayrıştırma `parse_usage`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_off_and_unknown_never_act` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_manual_stops_at_limit` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_budget_pct_derives_the_three_tiers_and_overrides_explicit_limits` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_budget_pct_zero_or_missing_keeps_the_explicit_limits` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_enabling_above_95_needs_confirmation` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_manual_three_tiers` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_manual_without_limit_only_final_acts` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_auto_daily_cap_pacing` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_per_weekday_override` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_day_after_monday_reset_is_tuesday` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota.DecideTest.test_auto_without_reset_has_no_cap` | AÇIK (taşınmadı ya da kısmen): `decide/limits/day_cap/day_label/enable_needs_confirm` kademeleri ve gün tavanı; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota_http.QuotaHttp.test_brain_denied` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_quota_set/http_quota` uçları: beyin reddi, doğrulama, geçici settings.json yazımı, route kaydı; HTTP ucu ve ayar dosyası, iz T10 |
| `test_steward_quota_http.QuotaHttp.test_set_and_get` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_quota_set/http_quota` uçları: beyin reddi, doğrulama, geçici settings.json yazımı, route kaydı; HTTP ucu ve ayar dosyası, iz T10 |
| `test_steward_quota_http.QuotaHttp.test_enable_above_95_needs_confirm` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_quota_set/http_quota` uçları: beyin reddi, doğrulama, geçici settings.json yazımı, route kaydı; HTTP ucu ve ayar dosyası, iz T10 |
| `test_steward_quota_http.QuotaHttp.test_day_empty_deletes` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_quota_set/http_quota` uçları: beyin reddi, doğrulama, geçici settings.json yazımı, route kaydı; HTTP ucu ve ayar dosyası, iz T10 |
| `test_steward_quota_http.QuotaHttp.test_validation` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_quota_set/http_quota` uçları: beyin reddi, doğrulama, geçici settings.json yazımı, route kaydı; HTTP ucu ve ayar dosyası, iz T10 |
| `test_steward_quota_http.QuotaHttp.test_routes_registered` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_quota_set/http_quota` uçları: beyin reddi, doğrulama, geçici settings.json yazımı, route kaydı; HTTP ucu ve ayar dosyası, iz T10 |
| `test_steward_quota_restore.QuotaRestoreTest.test_restart_at_same_level_does_not_stop_again` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_quota.Decision, steward_quota.Usage, web_steward._quota_poll, web_steward._quota_restore |
| `test_steward_quota_restore.QuotaRestoreTest.test_higher_level_after_restart_still_stops` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_quota.Decision, steward_quota.Usage, web_steward._quota_poll, web_steward._quota_restore |
| `test_steward_quota_restore.QuotaRestoreTest.test_no_file_behaves_as_before` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_quota.Decision, steward_quota.Usage, web_steward._quota_poll, web_steward._quota_restore |
| `test_steward_quota_unresolved_reset.UnresolvedResetTests.test_auto_without_reset_reports_reason_and_does_not_drain` | AÇIK (taşınmadı ya da kısmen): sıfırlanma zamanı çözülemeyince `decide/_parse_reset`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota_unresolved_reset.UnresolvedResetTests.test_auto_without_reset_still_stops_at_final_limit` | AÇIK (taşınmadı ya da kısmen): sıfırlanma zamanı çözülemeyince `decide/_parse_reset`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota_unresolved_reset.UnresolvedResetTests.test_unparseable_reset_text_gives_none` | AÇIK (taşınmadı ya da kısmen): sıfırlanma zamanı çözülemeyince `decide/_parse_reset`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_quota_unresolved_reset.UnresolvedResetTests.test_manual_mode_without_reset_has_no_unresolved_warning` | AÇIK (taşınmadı ya da kısmen): sıfırlanma zamanı çözülemeyince `decide/_parse_reset`; `steward_quota.py` saf kota kararı; bu crate yalnız steward.py, hiçbir dalda taşınmadı, iz T10 |
| `test_steward_ready_marker.ExtractTest.test_reported_line` | markers::done_then_work_is_work, markers::p_bare_marker, markers::p_is_no_work_value, markers::p_unwrap_ticks (+4) |
| `test_steward_ready_marker.ExtractTest.test_wait_words_and_marker_names` | markers::done_then_work_is_work, markers::p_is_no_work_value, markers::p_unwrap_ticks, markers::scan_markers_corpus (+3) |
| `test_steward_ready_marker.ExtractTest.test_cap_and_duplicates` | markers::done_then_work_is_work, markers::p_is_no_work_value, markers::p_unwrap_ticks, markers::scan_markers_corpus (+3) |
| `test_steward_ready_marker.ExtractTest.test_fail_closed` | markers::done_then_work_is_work, markers::p_is_no_work_value, markers::p_unwrap_ticks, markers::scan_markers_corpus (+3) |
| `test_steward_ready_marker.ReviewItemsTest.test_old_skip_no_longer_applies_once_marker_exists` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_ready_marker.ReviewItemsTest.test_signature_unchanged_when_nothing_ready` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_ready_marker.ReviewItemsTest.test_english_line` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_ready_marker.ReviewItemsTest.test_only_requested_paths_count` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_ready_marker.ReviewItemsTest.test_called_only_for_candidates` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15) |
| `test_steward_ready_marker.ReviewItemsTest.test_exception_does_not_break_the_tick` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_ready_marker.ReviewItemsTest.test_plan_tick_passes_it_to_the_tour` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+31) |
| `test_steward_ready_marker.ReadyCheckTest.test_local_existing_regular_file_only` | identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ready_check_of |
| `test_steward_ready_marker.ReadyCheckTest.test_local_project_folder_when_view_has_no_cwd` | identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ready_check_of |
| `test_steward_ready_marker.ReadyCheckTest.test_local_symlink_escape_and_unsafe_paths_not_ready` | identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ready_check_of |
| `test_steward_ready_marker.ReadyCheckTest.test_remote_existing` | identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ready_check_of |
| `test_steward_ready_marker.ReadyCheckTest.test_remote_failures_not_ready` | identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ready_check_of |
| `test_steward_ready_marker.ReadyCheckTest.test_error_is_logged_and_not_ready` | identity::normalize_host_edges, identity::normalize_host_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ready_check_of |
| `test_steward_ready_marker.ReadyCheckTest.test_forced_tour_and_tick_are_wired` | gates::panic_path_is_under_default_root, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+46); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.run_tour, web_steward.tick_once |
| `test_steward_ready_marker_protocol.ProtocolMarkerExampleTest.test_protocol_examples_are_recognised` | markers::done_then_work_is_work, markers::p_is_no_work_value, markers::p_unwrap_ticks, markers::scan_markers_corpus (+3) |
| `test_steward_remote.TestSelectRows.test_remote_rows_only_for_their_projects_on_fresh_hosts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::name_rules_edges (+9) |
| `test_steward_remote.TestSelectRows.test_stale_host_rows_drop` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::name_rules_edges (+9) |
| `test_steward_remote.TestSelectRows.test_index_hosts_skip_local_and_conflicts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+3) |
| `test_steward_remote.TestPlanTickRemote.test_unavailable_project_is_not_started_nor_forgotten` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+28) |
| `test_steward_remote.TestPlanTickRemote.test_pending_answer_for_unavailable_project_neither_starts_nor_blocks` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::normalize_host_edges, identity::normalize_host_vectors (+20) |
| `test_steward_remote.TestPlanTickRemote.test_remote_session_counts_for_max_active` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33) |
| `test_steward_remote.TestPlanTickRemote.test_subagent_unknown_defers_done_and_shutdown_handover` | closing::bad_state_types_are_errors, closing::context_threshold_vectors, closing::plan_shutdown_vectors, identity::brain_name_for_vectors (+50) |
| `test_steward_remote.TestPlanTickRemote.test_subagent_unknown_but_quiet_idle_session_is_closed` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+48) |
| `test_steward_remote.TestPlanTickRemote.test_answer_delivery_still_allowed_with_unknown_subagent` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+31) |
| `test_steward_remote.TestProjectHost.test_old_records_load_as_local` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.ownership_index |
| `test_steward_remote.TestProjectHost.test_validation_and_normalization` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.ownership_index |
| `test_steward_remote.TestProjectHost.test_host_change_needs_a_stopped_project_or_force_and_clears_state` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_state, steward.save_state |
| `test_steward_remote.TestProjectHost.test_ownership_lock_first` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16) |
| `test_steward_remote.TestEngineRemote.test_views_come_from_cache_and_term_chat` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward._collect_views |
| `test_steward_remote.TestEngineRemote.test_observe_records_would_with_host_and_never_posts` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+87); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote.TestEngineRemote.test_observe_start_and_answer_of_remote_project` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, web_steward.tick_once |
| `test_steward_remote.TestEngineRemote.test_act_mode_denies_remote_while_remote_actions_off` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+63); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote.TestEngineRemote.test_act_mode_remote_project_does_not_eat_local_start_budget` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+61); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote.TestEngineRemote.test_host_down_keeps_state_and_drops_views` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+56); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_state, steward.save_state, web_steward._collect_views, web_steward.tick_once |
| `test_steward_remote.TestEngineRemote.test_last_assistant_reads_share_a_budget` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_last_assistant |
| `test_steward_remote.TestEngineRemote.test_one_slow_session_does_not_blame_a_reachable_host` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_last_assistant |
| `test_steward_remote.TestEngineRemote.test_all_reads_timing_out_still_blames_host` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_last_assistant |
| `test_steward_remote.TestTargetRemote.test_rules` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+29); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._target |
| `test_steward_remote.TestTargetRemote.test_http_endpoints` | gates::panic_path_is_under_default_root, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote.TestLocalFsGuards.test_cwd_and_cards` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_card, web_steward._cwd_resolver, web_steward._project_cwd, web_steward.refresh_card (+1) |
| `test_steward_remote.TestLocalFsGuards.test_idea_export_register_file_context` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+25); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_context, web_steward.http_file, web_steward.http_post |
| `test_steward_remote.TestLocalFsGuards.test_project_for_session_skips_local_instance_registry` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._project_for_session, web_steward._world |
| `test_steward_remote.TestUpsertRemote.test_active_phase_needs_remote_roster` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote.TestUpsertRemote.test_host_change_checks_running_sessions` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_steward_remote.TestUpsertRemote.test_cli_set_host_goes_through_the_panel` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_remote.TestWebHostsLastOk.test_last_ok_at_tracks_only_successes` | AÇIK (taşınmadı ya da kısmen): `web_hosts` last_ok_at, rs/hosts `fake_poller::consecutive_failures_are_tolerated_then_rows_are_kept_stale` (dal rs/hosts d95fdc5, docs/rs-hosts-mapping.md); testteki `_host_fresh` tazelik kararı web_steward'da (T10) |
| `test_steward_remote_actions.TestRemoteActions.test_handover_path_body_timeout` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+63); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteActions.test_handover_needs_an_exact_running_row` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward._remote_handover, web_steward.http_post |
| `test_steward_remote_actions.TestRemoteActions.test_answer_goes_through_term_input_exact_and_preamble_key_is_host_colon_name` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+84); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, steward.load_state, web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteActions.test_unknown_born_sends_full_preamble_and_records_nothing` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+82); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteActions.test_start_waits_on_the_poller_cache_without_network` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+66); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._main_default_model, web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteActions.test_start_ready_timeout_is_bounded` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running |
| `test_steward_remote_actions.TestRemoteActions.test_unknown_busy_is_ready_after_a_few_polls_not_the_full_timeout` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running |
| `test_steward_remote_actions.TestRemoteActions.test_start_is_not_attempted_on_a_down_host` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running |
| `test_steward_remote_actions.TestRemoteActions.test_directive_endpoint_and_remote_reject_passes_through` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_actions.TestRemoteActions.test_not_tmux_backed_or_not_running_rows_are_not_sent` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_actions.TestRemoteGates.test_observe_records_would_and_never_posts` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, web_steward.http_post, web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteGates.test_remote_actions_off_denies_in_act_and_logs_once` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+76); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteGates.test_mismatch_unknown_and_unregistered_are_denied` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_actions.TestRemoteGates.test_down_or_stale_host_gets_no_actions` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+66); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post, web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteGates.test_destructive_kinds_need_exact_target_on_the_host` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward._world, web_steward.http_post, web_steward.steward_config |
| `test_steward_remote_actions.TestRemoteGates.test_local_actions_are_unchanged_next_to_a_remote_project` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward._world, web_steward.steward_config |
| `test_steward_remote_actions.TestRemoteResilience.test_breaker_stops_after_first_transport_error_in_a_tick` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+79); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteResilience.test_404_and_app_level_reject_do_not_open_the_breaker` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+83); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions, web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteResilience.test_backoff_after_three_failed_ticks_and_single_state_events` | closing::context_threshold_vectors, closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, explain::explain_idle_all_vectors (+86); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post, web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteResilience.test_no_phone_notification_for_unreachable` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+82); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteResilience.test_one_freshness_snapshot_per_tick` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+63); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote_actions.TestRemoteResilience.test_read_timeouts_feed_the_breaker` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_snapshot, web_steward._remote_views, web_steward._world |
| `test_steward_remote_actions.TestRemoteResilience.test_snapshot_drives_both_unavailable_and_views` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_snapshot, web_steward._remote_views, web_steward._with_availability, web_steward._world, web_steward.steward_config |
| `test_steward_remote_actions.TestRemoteResilience.test_proxy_action_timeout_and_forced_local_host` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_hosts.proxy_action, web_steward._RemoteIO |
| `test_steward_remote_actions.TestRemoteResilience.test_remote_post_refuses_a_body_with_host` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_post |
| `test_steward_remote_answer_persist.MissingFile.test_200_files_not_found_creates_file` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+33) |
| `test_steward_remote_answer_persist.MissingFile.test_other_error_code_does_not_create` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+31) |
| `test_steward_remote_answer_persist.Retry.test_timeout_queued_silently_then_written` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._persist_retry_step |
| `test_steward_remote_answer_persist.Retry.test_stale_host_notifies_once_after_30_min_and_gives_up_after_a_day` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._persist_retry_step |
| `test_steward_remote_answer_persist.Retry.test_remote_actions_off_notifies_at_once_without_queue` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+31) |
| `test_steward_remote_answer_persist.Retry.test_tick_keeps_queue_and_jobs_step_retries` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+75); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.jobs_fast_step, web_steward.tick_once |
| `test_steward_remote_answer_persist.OwnedSessionName.test_tracked_hyphen_session_gives_project_folder` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, steward.steward_lock |
| `test_steward_remote_answer_persist.DeliveryAlert.test_transient_host_errors_alert_only_after_30_min` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward._world, web_steward.steward_config |
| `test_steward_remote_cards.TestRemoteCards.test_card_built_from_remote_reads_and_written_locally` | cards::build_card_prompt_vectors, cards::card_path_vectors, cards::card_refresh_reason_vectors, cards::p_goal_from_docs (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_card, web_steward.refresh_due_cards |
| `test_steward_remote_cards.TestRemoteCards.test_manual_refresh_card_uses_remote` | cards::card_path_vectors, cards::p_goal_from_docs, cards::p_short, cards::p_tbd_lines (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_card, web_steward.refresh_card |
| `test_steward_remote_cards.TestRemoteCards.test_skipped_when_off_or_host_unavailable` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_card, web_steward.refresh_card, web_steward.refresh_due_cards |
| `test_steward_remote_cards.TestRemoteCards.test_running_remote_project_is_skipped` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.refresh_due_cards |
| `test_steward_remote_cards.TestRemoteCards.test_one_remote_card_per_tick_oldest_checked_first` | cards::card_path_vectors, cards::card_refresh_reason_vectors, cards::p_goal_from_docs, cards::p_short (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.refresh_due_cards |
| `test_steward_remote_cards.TestRemoteCards.test_remote_card_budget_stops_reads` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, steward.load_card, web_steward.refresh_due_cards |
| `test_steward_remote_cards.TestRemoteIdeaExport.test_reads_first_then_writes_to_remote_path` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, web_steward.http_post |
| `test_steward_remote_cards.TestRemoteIdeaExport.test_tbd_target_file` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_cards.TestRemoteIdeaExport.test_missing_remote_notes_file_is_created_with_flag` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_cards.TestRemoteIdeaExport.test_conflict_between_reads_leaves_file_alone` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, web_steward.http_post |
| `test_steward_remote_cards.TestRemoteIdeaExport.test_observe_brain_is_dry_but_human_http_writes` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, web_steward.http_post |
| `test_steward_remote_cards.TestRemoteIdeaExport.test_gate_off_stale_down_skip_without_any_request` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_cards.TestRemoteIdeaExport.test_write_failure_reported` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_ideas, web_steward.http_post |
| `test_steward_remote_cards.TestRemoteRegister.test_adopts_existing_remote_roster_row_without_creating_anything` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_steward_remote_cards.TestRemoteRegister.test_missing_remote_row_or_gate_gives_clear_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_post |
| `test_steward_remote_cards.TestRemoteRegister.test_conflicting_host_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestRemoteStop.test_steward_done_stop_path_body_timeout` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+84); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote_destructive.TestRemoteStop.test_done_confirmed_read_from_term_chat_when_facts_last_assistant_is_empty` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+84); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.tick_once |
| `test_steward_remote_destructive.TestRemoteStop.test_done_confirmed_on_host_without_facts_closes_a_quiet_idle_session` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+84); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.tick_once |
| `test_steward_remote_destructive.TestRemoteStop.test_no_exact_target_logs_remote_too_old_once_and_never_posts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._caps_put |
| `test_steward_remote_destructive.TestRemoteStop.test_unknown_capabilities_are_not_treated_as_supported` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30) |
| `test_steward_remote_destructive.TestRemoteStop.test_precheck_exact_running_own_row` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+25); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_stop, web_steward._world |
| `test_steward_remote_destructive.TestRemoteStop.test_no_exact_match_is_not_applied_and_does_not_open_the_breaker` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_snapshot, web_steward._remote_stop, web_steward._world |
| `test_steward_remote_destructive.TestRemoteStop.test_transport_error_still_opens_the_breaker` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_snapshot, web_steward._remote_stop, web_steward._world |
| `test_steward_remote_destructive.TestRemoteStop.test_observe_records_would_and_never_posts` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+85); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, web_steward.http_post, web_steward.tick_once |
| `test_steward_remote_destructive.TestRemoteStop.test_remote_actions_off_and_down_host_are_denied` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestRemoteStop.test_one_destructive_action_per_host_per_tick` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+84); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.tick_once |
| `test_steward_remote_destructive.TestRemoteStop.test_human_http_stop_gates` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestRemoteRespawn.test_ready_after_handover_respawns_stop_start_directive_in_order` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+88); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward._main_default_model, web_steward.tick_once |
| `test_steward_remote_destructive.TestRemoteRespawn.test_stop_failure_means_no_start` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30) |
| `test_steward_remote_destructive.TestRemoteRespawn.test_stop_ok_but_row_never_closes_waits_bounded_then_stops` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30) |
| `test_steward_remote_destructive.TestRemoteRespawn.test_start_failure_means_no_directive` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+32) |
| `test_steward_remote_destructive.TestRemoteRespawn.test_session_already_gone_skips_stop` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+34) |
| `test_steward_remote_destructive.TestRemoteRespawn.test_old_host_respawn_is_refused_without_any_post` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30) |
| `test_steward_remote_destructive.TestRemoteRespawn.test_two_respawns_on_one_host_second_is_deferred_to_next_tick` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+88); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward.tick_once |
| `test_steward_remote_destructive.TestRemoteRespawn.test_restart_stops_waits_then_directs` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+36); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestRemoteRespawn.test_restart_leaves_open_remote_question_alone` | gereksiz (bu crate'te sınanacak saf çağrı yok): `http_restart` uzak `question_open` olgusunda durdurmaz; değnekçi HTTP ucu, Rust'ta yok, iz T10 |
| `test_steward_remote_destructive.TestRemoteRespawn.test_restart_leaves_a_waiting_remote_session_alone` | gates::is_upper_tier_vectors, gates::panic_path_is_under_default_root, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestRemoteRespawn.test_brain_cannot_stop_a_waiting_remote_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestRemoteRespawn.test_restart_without_confirmed_stop_sends_nothing_more` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestRemoteRespawn.test_restart_host_mismatch_is_denied` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_destructive.TestLocalUnchanged.test_local_stop_and_respawn_use_the_local_callbacks` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_facts.TestFactsEndpoint.test_facts_for_exact_names` | closing::context_threshold_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web._session_facts |
| `test_steward_remote_facts.TestFactsEndpoint.test_non_claude_has_no_context_or_subagent` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._session_facts` uzak host'a oturum olguları ucu (süreç taraması sahte); iz T10/T5 |
| `test_steward_remote_facts.TestFactsEndpoint.test_codex_context_from_provider_live_context` | closing::context_threshold_vectors, identity::name_rules_edges, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web._session_facts |
| `test_steward_remote_facts.TestFactsEndpoint.test_codex_background_work_reported` | closing::context_threshold_vectors, identity::name_rules_edges, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web._session_facts |
| `test_steward_remote_facts.TestFactsEndpoint.test_no_names_gives_capabilities_only` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._session_facts` uzak host'a oturum olguları ucu (süreç taraması sahte); iz T10/T5 |
| `test_steward_remote_facts.TestFactsEndpoint.test_route_is_host_routed` | gereksiz (bu crate'te sınanacak saf çağrı yok): `/api/session/facts` host yönlendirme listesinde, rs/hosts `parity.rs::host_routed_route_sets_equal_python_source` (dal rs/hosts d95fdc5, docs/rs-hosts-mapping.md) |
| `test_steward_remote_facts.TestExact.test_stop_exact_requires_full_name` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._stop/_term_input/_handover/_term_resolve(exact=True)` yalnız tam adla yıkıcı eylem; oturum yaşam döngüsü ve terminal uçları, iz T4/T2 |
| `test_steward_remote_facts.TestExact.test_stop_without_exact_keeps_unique_base` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._stop/_term_input/_handover/_term_resolve(exact=True)` yalnız tam adla yıkıcı eylem; oturum yaşam döngüsü ve terminal uçları, iz T4/T2 |
| `test_steward_remote_facts.TestExact.test_term_input_exact` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._stop/_term_input/_handover/_term_resolve(exact=True)` yalnız tam adla yıkıcı eylem; oturum yaşam döngüsü ve terminal uçları, iz T4/T2 |
| `test_steward_remote_facts.TestExact.test_handover_exact_refuses_before_touching_session` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._stop/_term_input/_handover/_term_resolve(exact=True)` yalnız tam adla yıkıcı eylem; oturum yaşam döngüsü ve terminal uçları, iz T4/T2 |
| `test_steward_remote_facts.TestExact.test_term_resolve_exact` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web._stop/_term_input/_handover/_term_resolve(exact=True)` yalnız tam adla yıkıcı eylem; oturum yaşam döngüsü ve terminal uçları, iz T4/T2 |
| `test_steward_remote_facts.TestClient.test_404_caches_api0_and_rechecks_after_ten_minutes` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._collect_views, web_steward.host_capabilities, web_steward.steward_config |
| `test_steward_remote_facts.TestClient.test_404_is_not_a_transport_failure` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._host_fresh, web_steward.host_capabilities |
| `test_steward_remote_facts.TestClient.test_network_error_does_not_write_cache` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.host_capabilities |
| `test_steward_remote_facts.TestClient.test_view_enriched_from_facts_single_request` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._collect_views, web_steward.steward_config |
| `test_steward_remote_facts.TestClient.test_empty_facts_last_assistant_falls_back_to_term_chat_but_keeps_facts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._collect_views, web_steward.steward_config |
| `test_steward_remote_facts.TestClient.test_facts_missing_for_a_session_falls_back_to_term_chat` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._collect_views, web_steward.steward_config |
| `test_steward_remote_facts.TestClient.test_old_host_keeps_a1_behavior` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._collect_views, web_steward.steward_config |
| `test_steward_remote_facts.TestClient.test_enriched_view_clears_subagent_unknown` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._collect_views, web_steward.steward_config |
| `test_steward_remote_nudge.TestRemoteNudge.test_nudge_posts_exact_devam_without_local_fallback` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward._world, web_steward.steward_config |
| `test_steward_remote_nudge.TestRemoteNudge.test_two_sessions_is_refused_and_nothing_is_sent` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward._world, web_steward.steward_config |
| `test_steward_remote_nudge.TestRemoteNudge.test_no_session_and_no_tmux_are_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply, web_steward._world, web_steward.steward_config |
| `test_steward_remote_nudge.TestRemoteNudge.test_tick_wakes_a_stuck_remote_session_after_the_first_delay` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward.tick_once |
| `test_steward_remote_session_resolve.TestDirective.test_project_name_reaches_the_single_dated_session_without_any_start` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state |
| `test_steward_remote_session_resolve.TestDirective.test_engine_counts_a_dated_session_without_blueprint_as_running` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+61); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._collect_views, web_steward.steward_config, web_steward.tick_once |
| `test_steward_remote_session_resolve.TestDirective.test_no_running_session_starts_with_the_project_name` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+36); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.steward_config |
| `test_steward_remote_session_resolve.TestDirective.test_prefix_neighbour_session_is_not_a_second_session_of_the_project` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+34) |
| `test_steward_remote_session_resolve.TestDirective.test_repeated_identical_failure_is_logged_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ctx, web_steward._remember |
| `test_steward_remote_session_resolve.TestDirective.test_two_running_sessions_are_ambiguous_and_nothing_is_posted` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_session_resolve.TestDirective.test_full_session_name_is_verified_against_the_rows` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_session_resolve.TestDirective.test_underscore_suffix_resolves` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_session_resolve.TestDirective.test_another_projects_prefix_does_not_mix_in` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+36) |
| `test_steward_remote_session_resolve.TestDestructiveAndHandover.test_handover_uses_the_real_name_and_records_it` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.http_post |
| `test_steward_remote_session_resolve.TestDestructiveAndHandover.test_stop_uses_the_real_name` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_session_resolve.TestDestructiveAndHandover.test_wait_closed_watches_the_real_name` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_stop_and_wait, web_steward._remote_wait_closed, web_steward._world |
| `test_steward_remote_session_resolve.TestDestructiveAndHandover.test_respawn_after_handover_stops_real_name_starts_project_directs_new_name` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+87); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward.tick_once |
| `test_steward_remote_session_resolve.TestDestructiveAndHandover.test_human_restart_stops_real_name_then_starts_the_project` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+36); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_session_resolve.TestDestructiveAndHandover.test_engine_handover_on_dated_view_name` | closing::context_threshold_vectors, closing::handover_defer_decision_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors (+62); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_remote_session_resolve.TestStartOnceAndReads.test_refresh_after_start_sees_the_new_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running_remote, web_steward._remote_snapshot |
| `test_steward_remote_session_resolve.TestStartOnceAndReads.test_lagging_cache_still_gets_no_second_start_in_the_tick` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._give_directive, web_steward._remote_snapshot, web_steward.steward_config |
| `test_steward_remote_session_resolve.TestStartOnceAndReads.test_cwd_and_file_reads_use_the_real_name` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._remote_cwd, web_steward._remote_ref, web_steward.http_file |
| `test_steward_remote_session_resolve.TestLocalUnchanged.test_local_directive_still_uses_the_local_path` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+31); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_surface.TestState.test_running_has_remote_rows_with_host_and_project_flag` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_state |
| `test_steward_remote_surface.TestState.test_state_shows_open_tbd_and_todo_counts` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_state |
| `test_steward_remote_surface.TestState.test_local_namesake_does_not_make_remote_project_running` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_state |
| `test_steward_remote_surface.TestState.test_no_double_count` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+27); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._running_names_for, web_steward._world |
| `test_steward_remote_surface.TestState.test_stale_host_rows_not_listed` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_state |
| `test_steward_remote_surface.TestState.test_question_host_and_remote_hosts_health` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+38); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._caps_put, web_steward.http_state |
| `test_steward_remote_surface.TestState.test_local_only_state_has_no_remote_keys` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.remove_project, web_steward.http_state |
| `test_steward_remote_surface.TestRemoteReads.test_context_reads_over_host_not_local_fs` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_context |
| `test_steward_remote_surface.TestRemoteReads.test_context_running_with_dated_session_name` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+28); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_context, web_steward.http_state |
| `test_steward_remote_surface.TestRemoteReads.test_same_path_local_folder_is_never_read` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_context, web_steward.http_file |
| `test_steward_remote_surface.TestRemoteReads.test_errors_and_down_host_return_empty_never_raise` | cards::card_one_liner_vectors, cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_context, web_steward.http_file |
| `test_steward_remote_surface.TestRemoteReads.test_file_read_and_path_guard` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_file |
| `test_steward_remote_surface.TestRemoteReads.test_enrich_item_remote` | cards::card_path_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._enrich_item, web_steward._world |
| `test_steward_remote_surface.TestNotifyAndLog.test_ask_prefix` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+27) |
| `test_steward_remote_surface.TestNotifyAndLog.test_ask_goes_out_with_host_prefix` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+37); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_surface.TestNotifyAndLog.test_action_log_host_only_remote` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ctx, web_steward._remember, web_steward._remember_dry |
| `test_steward_remote_surface.TestJobSubmit.test_host_is_the_projects_host` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_surface.TestJobSubmit.test_remote_project_rejects_local_files` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_remote_surface.TestMcpAndBrain.test_mcp_overview_carries_host_only_for_remote` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+33); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): mcp_steward._overview, web_steward.http_state |
| `test_steward_remote_surface.TestMcpAndBrain.test_mcp_signatures_unchanged_notes_added` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13) |
| `test_steward_remote_surface.TestMcpAndBrain.test_workspace_note_only_when_remote` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+16); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.remove_project, web_steward.ensure_workspace |
| `test_steward_remote_surface.TestCli.test_projects_host_column_only_with_remote` | cards::card_one_liner_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.remove_project |
| `test_steward_remote_surface.TestCli.test_status_remote_summary_and_health` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18) |
| `test_steward_remote_surface.TestCli.test_status_panel_down_is_unknown_not_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18) |
| `test_steward_remote_surface.TestCli.test_status_without_remote_does_not_call_panel` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.remove_project |
| `test_steward_remove_lock.RemoveLock.test_settings_delete_happens_while_lock_held` | gereksiz (bu crate'te sınanacak saf çağrı yok): `commands/steward.cmd_remove` ayar silmeyi ownership_lock içinde yapar; kilit sırası, iz T6/T10 |
| `test_steward_reply_language.Heuristic.test_mismatch_both_ways` | markers::text_lang_mismatch_edges, markers::text_lang_mismatch_vectors |
| `test_steward_reply_language.Heuristic.test_short_or_neutral_text_never_flagged` | markers::text_lang_mismatch_edges, markers::text_lang_mismatch_vectors |
| `test_steward_reply_language.Directive.test_language_line_in_full_and_compact_both_languages` | markers::reply_language_line_vectors, prompts::build_directive_vectors |
| `test_steward_reply_language.Directive.test_handover_messages_carry_language` | gereksiz (bu crate'te sınanacak saf çağrı yok): `handover.HANDOVER_MSG_DEFAULT(_EN)` metinleri yanıt dili satırı taşır; devir modülü sabiti, iz T4 |
| `test_steward_reply_language.FixNote.test_once_per_day_per_session` | markers::lang_fix_action_state_handling, markers::lang_fix_action_vectors, markers::text_lang_mismatch_edges, markers::text_lang_mismatch_vectors |
| `test_steward_reply_language.FixNote.test_plan_tick_emits_note_for_wrong_language_marker` | markers::marker_texts_vectors, markers::p_bare_marker, markers::p_unwrap_ticks, markers::scan_markers_corpus (+3) |
| `test_steward_respawn_retry.RespawnRetry.test_session_gone_after_failed_directive_is_requeued` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._apply` respawn: yarıda kalan yeniden açmanın izini geri yazma ve bildirim; uygulama katmanı, iz T10 |
| `test_steward_respawn_retry.RespawnRetry.test_failed_start_is_requeued` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._apply` respawn: yarıda kalan yeniden açmanın izini geri yazma ve bildirim; uygulama katmanı, iz T10 |
| `test_steward_respawn_retry.RespawnRetry.test_running_session_is_not_requeued_so_it_is_not_killed_again` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._apply` respawn: yarıda kalan yeniden açmanın izini geri yazma ve bildirim; uygulama katmanı, iz T10 |
| `test_steward_respawn_retry.RespawnRetry.test_one_notification_after_repeated_failures_and_backoff_is_not_counted` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._apply` respawn: yarıda kalan yeniden açmanın izini geri yazma ve bildirim; uygulama katmanı, iz T10 |
| `test_steward_respawn_retry.RespawnRetry.test_success_resets_the_count` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._apply` respawn: yarıda kalan yeniden açmanın izini geri yazma ve bildirim; uygulama katmanı, iz T10 |
| `test_steward_review_api.TestPool.test_pool_add_disable_enable_remove` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, review.pool_enabled, web_steward.http_post |
| `test_steward_review_api.TestPool.test_remove_of_auto_project_is_not_reenabled_by_sync` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, review.pool_enabled, web_review.sync_pool, web_steward.http_post |
| `test_steward_review_api.TestPool.test_list_row_carries_role_only_for_reviewer` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.invalidate_summary, web_steward.stewards_summary |
| `test_steward_review_api.TestPool.test_non_reviewer_and_unknown_steward_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_review_api.TestPool.test_brain_actor_rejected_everywhere` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_review_api.TestRunCancel.test_manual_run_validates_and_starts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_post |
| `test_steward_review_api.TestRunCancel.test_manual_run_picks_the_effort_pair` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.ReviewTarget, web_steward.http_get, web_steward.http_post |
| `test_steward_review_api.TestRunCancel.test_manual_run_refused_when_disabled_or_busy` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review._Job, web_steward.http_post |
| `test_steward_review_api.TestRunCancel.test_cancel_calls_cancel_key` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+17); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._Job, web_steward.http_post |
| `test_steward_review_api.TestReads.test_state_findings_and_file` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.add_findings, review.parse_findings, review.review_path, review.update_pair, web_review.sync_pool (+1) |
| `test_steward_review_api.TestReads.test_file_path_escape_rejected` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get |
| `test_steward_review_api.TestReads.test_reads_need_reviewer` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_get |
| `test_steward_review_api.TestCli.test_parsing_maps_to_api` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15) |
| `test_steward_review_api.TestCli.test_reads_status_history_findings` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15) |
| `test_steward_review_notes.DoneThenWorkTest.test_continuation_is_work` | idletext::next_line_vectors, idletext::next_none_stated_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value (+1) |
| `test_steward_review_notes.DoneThenWorkTest.test_finished_without_work_stays_no_work` | markers::done_then_work_is_work, markers::p_is_no_work_value, tour::marker_next_work_vectors |
| `test_steward_review_notes.ConfirmColonMentionTest.test_denial_is_not_confirmation` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_review_notes.ConfirmColonMentionTest.test_claims_still_read` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::scan_markers_corpus, markers::scan_markers_vectors |
| `test_steward_reviewer_gate.TestReviewerTick.test_reviewer_tick_runs_only_review_tick` | explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why, gates::panic_path_is_under_default_root (+61); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.tick_round |
| `test_steward_reviewer_gate.TestReviewerTick.test_idle_review_tick_is_noop_and_spawns_nothing` | explain::explain_idle_all_vectors, gates::panic_path_is_under_default_root, gates::upper_main_views_vectors, identity::brain_name_for_vectors (+34); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_review.review_tick, web_steward.tick_round |
| `test_steward_reviewer_gate.TestReviewerTick.test_disabled_reviewer_is_not_passively_scanned` | explain::explain_idle_all_vectors, gates::p_ask_is_status_line, gates::panic_path_is_under_default_root, gates::upper_main_views_vectors (+70); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.load_questions, web_steward.tick_round |
| `test_steward_reviewer_gate.TestReviewerTick.test_ownership_ignores_reviewer_projects_json` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.ownership_index, steward.project_owner |
| `test_steward_reviewer_gate.TestReviewerTarget.test_target_always_denied` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._target |
| `test_steward_reviewer_gate.TestReviewerTarget.test_default_target_unchanged` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._target |
| `test_steward_reviewer_gate.TestReviewerTarget.test_brain_start_refused` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors (+2); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.brain_start, web_steward.http_brain |
| `test_steward_reviewer_gate.TestReviewerProjects.test_upsert_refused` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_register |
| `test_steward_reviewer_gate.TestReviewerProjects.test_transfer_to_reviewer_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.transfer_project, web_steward.http_identity_transfer |
| `test_steward_reviewer_gate.TestReviewerProjects.test_transfer_from_reviewer_refused` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.transfer_project |
| `test_steward_reviewer_gate.TestReviewerCreate.test_http_create_with_role` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.steward_config, web_steward.http_identity_create |
| `test_steward_reviewer_gate.TestReviewerCreate.test_http_create_unknown_role_refused` | identity::name_rules_edges, identity::valid_custom_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_ids, web_steward.http_identity_create |
| `test_steward_reviewer_gate.TestReviewerCreate.test_brain_cannot_create` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_identity_create` beyin aktörünü reddeder; HTTP ucu, iz T10 |
| `test_steward_reviewer_gate.TestReviewerCreate.test_cli_create_with_role` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, settings.steward_ids |
| `test_steward_reviewer_gate.TestReviewerCreate.test_cli_parser_role_choices` | gereksiz (bu crate'te sınanacak saf çağrı yok): `cops steward create --role` argparse seçenekleri; CLI, iz T6 |
| `test_steward_reviewer_gate.TestReviewerCreate.test_cli_config_cannot_change_role` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config |
| `test_steward_reviewer_gate.TestReviewerCreate.test_cli_config_without_value_reads_and_writes_nothing` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config, steward.tail_log |
| `test_steward_reviewer_gate.TestReviewerCreate.test_cli_config_and_toggle_leave_an_audit_trail` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, steward.tail_log |
| `test_steward_reviewer_gate.TestReviewerCreate.test_default_is_never_reviewer` | identity::name_rules_edges, identity::reviewers_from_settings, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, settings.steward_config |
| `test_steward_settings.TestIds.test_valid` | identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors |
| `test_steward_settings.TestIds.test_brain_name` | identity::brain_name_for_vectors |
| `test_steward_settings.TestStewardSettings.test_golden_default_empty` | identity::name_rules_edges, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_settings.TestStewardSettings.test_handover_defer_fields` | identity::name_rules_edges, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_settings.TestStewardSettings.test_default_ignores_stewards_block` | identity::name_rules_edges, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_settings.TestStewardSettings.test_default_brain_name_override_kept` | identity::name_rules_edges, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_settings.TestStewardSettings.test_ids` | identity::name_rules_edges, identity::valid_custom_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_ids |
| `test_steward_settings.TestStewardSettings.test_custom_cfg` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_settings.TestStewardSettings.test_unknown_and_invalid_sid` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_steward_settings.TestStewardSettings.test_custom_bad_values_tolerated` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, settings.steward_ids |
| `test_steward_settings.TestSaveTwoLevel.test_partial_update_keeps_other_ids` | identity::name_rules_edges, identity::valid_custom_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.save_settings |
| `test_steward_settings.TestSaveTwoLevel.test_empty_removes_field_none_removes_id` | identity::name_rules_edges, identity::valid_custom_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.save_settings |
| `test_steward_settings.TestSaveTwoLevel.test_invalid_ids_skipped_and_other_keys_untouched` | identity::name_rules_edges, identity::valid_custom_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.save_settings |
| `test_steward_settings.TestSaveTwoLevel.test_bool_and_steward_block_unaffected` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.save_settings, settings.steward_config |
| `test_steward_settings.TestSaveTwoLevel.test_non_dict_stored_recovers` | identity::name_rules_edges, identity::valid_custom_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.load_settings, settings.save_settings |
| `test_steward_shell_ignored.ShellIgnored.test_select_rows_drops_shell_local_and_remote` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+7) |
| `test_steward_shell_ignored.ShellIgnored.test_other_clis_kept` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+6) |
| `test_steward_shell_ignored.ShellIgnored.test_claude_plus_shell_is_adopted_not_ambiguous` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+13) |
| `test_steward_shell_ignored.ShellIgnored.test_unfiltered_would_have_been_ambiguous` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::normalize_host_edges (+11) |
| `test_steward_shutdown_fail.ShutdownNoteResultTests.test_failure_rolls_back_then_gives_up` | closing::bad_state_types_are_errors, closing::shutdown_note_result_vectors |
| `test_steward_shutdown_fail.ShutdownNoteResultTests.test_stop_failure_goes_back_to_ho` | closing::bad_state_types_are_errors, closing::shutdown_note_result_vectors |
| `test_steward_shutdown_fail.ShutdownNoteResultTests.test_failed_stop_is_retried_end_to_end` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, closing::shutdown_note_result_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_shutdown_fail.ShutdownNoteResultTests.test_success_resets_counter` | closing::bad_state_types_are_errors, closing::shutdown_note_result_vectors |
| `test_steward_shutdown_fail.ShutdownNoteResultTests.test_destructive_budget_defers_without_counting_failure` | closing::bad_state_types_are_errors, closing::shutdown_note_result_vectors |
| `test_steward_shutdown_fail.ShutdownNoteResultTests.test_terminal_plan_finishes` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors |
| `test_steward_stale_note.StaleNoteTest.test_closed_item_is_stale` | idletext::p_note_words, idletext::stale_next_note_vectors, tour::clip_words_vectors |
| `test_steward_stale_note.StaleNoteTest.test_open_item_wins` | idletext::p_note_words, idletext::stale_next_note_vectors |
| `test_steward_stale_note.StaleNoteTest.test_unknown_is_not_stale` | idletext::p_note_words, idletext::stale_next_note_vectors |
| `test_steward_stale_note.StaleNoteTest.test_copy_replaces_line_and_keeps_record` | idletext::next_work_hint_vectors, idletext::p_note_words, idletext::stale_next_note_vectors, idletext::without_stale_note_vectors (+3) |
| `test_steward_stale_note.StaleNoteTest.test_item_moved_to_done_is_stale` | idletext::p_note_words, idletext::stale_next_note_vectors, idletext::without_stale_note_vectors, tour::clip_words_vectors |
| `test_steward_stale_note.StaleNoteTest.test_open_item_wins_over_done` | idletext::p_note_words, idletext::stale_next_note_vectors |
| `test_steward_stale_note.StaleNoteTest.test_done_history_needs_stronger_match` | idletext::p_note_words, idletext::stale_next_note_vectors, tour::clip_words_vectors |
| `test_steward_stale_note.DoneFileWiringTest.test_note_project_reads_done_md` | idletext::p_note_words, idletext::stale_next_note_vectors, idletext::without_stale_note_vectors, prompts::note_claims_vectors (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._claim_check_of, web_steward._fresh_note_project |
| `test_steward_start_appears.StartAppearsTest.test_appears_after_a_few_polls` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._start_appeared` başlatılan oturum görünene dek yoklama (tarama/uyku sahte); uygulama döngüsü, iz T10 |
| `test_steward_start_appears.StartAppearsTest.test_never_appears_returns_false_without_real_sleep` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._start_appeared` başlatılan oturum görünene dek yoklama (tarama/uyku sahte); uygulama döngüsü, iz T10 |
| `test_steward_start_appears.StartAppearsTest.test_cache_is_invalidated_each_poll` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._start_appeared` başlatılan oturum görünene dek yoklama (tarama/uyku sahte); uygulama döngüsü, iz T10 |
| `test_steward_start_appears.StartAppearsTest.test_ensure_running_errors_when_ok_but_no_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running, web_steward.configure |
| `test_steward_start_backoff.BackoffMath.test_steps_and_reset` | AÇIK (taşınmadı ya da kısmen): `web_steward._start_backoff_note/_remaining` 10 dk / 1 sa / 6 sa geri çekilme; saf matematik (süreç içi tablo), iz T10 |
| `test_steward_start_backoff.EnsureRunningBackoff.test_failed_start_backs_off_and_logs_no_big_context` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running |
| `test_steward_start_backoff.EnsureRunningBackoff.test_success_logs_big_context_and_clears` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+9); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._ensure_running |
| `test_steward_summary_stamp.SummaryStampTest.test_external_ideas_write_refreshes_cache` | AÇIK (taşınmadı ya da kısmen): `steward` özet önbelleğinin belge sürümü (mtime/boyut/DB satırı) damgasına bağlanması: dosya G/Ç ve süreç içi önbellek (uygulama katmanı); Rust özet önbelleği yok (C4 öncesi), iz T10 |
| `test_steward_summary_stamp.SummaryStampTest.test_external_questions_write_refreshes_cache` | AÇIK (taşınmadı ya da kısmen): `steward` özet önbelleğinin belge sürümü (mtime/boyut/DB satırı) damgasına bağlanması: dosya G/Ç ve süreç içi önbellek (uygulama katmanı); Rust özet önbelleği yok (C4 öncesi), iz T10 |
| `test_steward_summary_stamp.SummaryStampTest.test_unchanged_docs_keep_cache` | AÇIK (taşınmadı ya da kısmen): `steward` özet önbelleğinin belge sürümü (mtime/boyut/DB satırı) damgasına bağlanması: dosya G/Ç ve süreç içi önbellek (uygulama katmanı); Rust özet önbelleği yok (C4 öncesi), iz T10 |
| `test_steward_summary_stamp.SummaryStampTest.test_mtime_change_alone_refreshes` | AÇIK (taşınmadı ya da kısmen): `steward` özet önbelleğinin belge sürümü (mtime/boyut/DB satırı) damgasına bağlanması: dosya G/Ç ve süreç içi önbellek (uygulama katmanı); Rust özet önbelleği yok (C4 öncesi), iz T10 |
| `test_steward_summary_stamp.SummaryStampDbTest.test_db_row_write_refreshes_cache_without_invalidate` | AÇIK (taşınmadı ya da kısmen): DB kipinde satır yazımı özet önbelleğini `invalidate` çağrılmadan tazeler (SQLite satır damgası, G/Ç); Rust karşılığı yok, iz T10 |
| `test_steward_sweep_answered.AnsweredSweep.test_never_asked_is_asked` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` süpürme bastırma: parite `parity/hand_cases.py` cevaplanmış süpürme vakalarında |
| `test_steward_sweep_answered.AnsweredSweep.test_hold_answer_is_not_asked_again_even_with_the_answer_line` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` süpürme bastırma: parite `parity/hand_cases.py` cevaplanmış süpürme vakalarında |
| `test_steward_sweep_answered.AnsweredSweep.test_real_new_work_after_hold_is_asked` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` süpürme bastırma: parite `parity/hand_cases.py` cevaplanmış süpürme vakalarında |
| `test_steward_sweep_answered.AnsweredSweep.test_open_answer_does_not_mute_the_next_sweep` | gereksiz (bu crate'te sınanacak saf çağrı yok): `plan_tick` süpürme bastırma: parite `parity/hand_cases.py` cevaplanmış süpürme vakalarında |
| `test_steward_symlinked_todo.SymlinkedTodo.test_symlinked_worktree_without_tagged_lines_is_unknown` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_owned_by_other`: başka projenin TODO.md'sine symlink ise sayı bilinmiyor (gerçek git worktree); sahiplik kuralı, iz T10 |
| `test_steward_symlinked_todo.SymlinkedTodo.test_owner_main_checkout_still_counts` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_owned_by_other`: başka projenin TODO.md'sine symlink ise sayı bilinmiyor (gerçek git worktree); sahiplik kuralı, iz T10 |
| `test_steward_symlinked_todo.SymlinkedTodo.test_symlinked_worktree_counts_its_tagged_lines` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_owned_by_other`: başka projenin TODO.md'sine symlink ise sayı bilinmiyor (gerçek git worktree); sahiplik kuralı, iz T10 |
| `test_steward_symlinked_todo.SymlinkedTodo.test_same_cwd_extension_project_is_shared` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_owned_by_other`: başka projenin TODO.md'sine symlink ise sayı bilinmiyor (gerçek git worktree); sahiplik kuralı, iz T10 |
| `test_steward_symlinked_todo.SymlinkedTodo.test_same_cwd_unrelated_names_keep_counting` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_owned_by_other`: başka projenin TODO.md'sine symlink ise sayı bilinmiyor (gerçek git worktree); sahiplik kuralı, iz T10 |
| `test_steward_symlinked_todo.SymlinkedTodo.test_symlink_to_unregistered_dir_still_counts` | AÇIK (taşınmadı ya da kısmen): `web_steward._todo_owned_by_other`: başka projenin TODO.md'sine symlink ise sayı bilinmiyor (gerçek git worktree); sahiplik kuralı, iz T10 |
| `test_steward_tbd370.TrailingNewlineNameTest.test_valid_name` | identity::name_rules_edges, identity::valid_name_vectors |
| `test_steward_tbd370.TrailingNewlineNameTest.test_valid_custom_id` | identity::name_rules_edges, identity::valid_custom_id_vectors |
| `test_steward_tbd370.TrailingNewlineNameTest.test_valid_steward_id` | identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors |
| `test_steward_tbd370.TrailingNewlineNameTest.test_reviewer_ids` | identity::name_rules_edges, identity::reviewers_from_settings, identity::valid_custom_id_vectors |
| `test_steward_tbd370.ConfirmedMentionTest.test_mention_is_not_a_confirmation` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::p_bare_marker, markers::p_unwrap_ticks (+2) |
| `test_steward_tbd370.ConfirmedMentionTest.test_mention_does_not_overwrite_real_confirmation` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::p_bare_marker, markers::p_unwrap_ticks (+2) |
| `test_steward_tbd370.ConfirmedMentionTest.test_colon_forms_still_count` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::p_bare_marker, markers::p_unwrap_ticks (+2) |
| `test_steward_tbd370.ConfirmedMentionTest.test_colonless_forms_still_count` | markers::denial_with_colon_is_not_confirmation, markers::is_confirm_line_vectors, markers::p_bare_marker, markers::p_unwrap_ticks (+2) |
| `test_steward_tbd370.TourPromptTest.test_card_age_uses_given_now` | prompts::build_tour_prompt_vectors, prompts::card_lines_vectors |
| `test_steward_tbd370.TourPromptTest.test_phase_line_kind_label_follows_language` | prompts::build_tour_prompt_vectors |
| `test_steward_tbd370.ClipTest.test_never_exceeds_limit` | prompts::p_clip |
| `test_steward_tbd370.ClipTest.test_zero_is_empty_and_positive_unchanged` | prompts::p_clip |
| `test_steward_tbd377.OddSingleCharAnswerTest.test_resolve_answer_keeps_free_text` | questions::resolve_answer_vectors |
| `test_steward_tbd377.OddSingleCharAnswerTest.test_choices_unchanged` | questions::resolve_answer_vectors |
| `test_steward_tbd377.OddSingleCharAnswerTest.test_answer_is_recorded` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+15) |
| `test_steward_tbd377.HeldAnswerRecordStandsAloneTest.test_not_appended_when_cap_is_full` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_questions |
| `test_steward_tbd377.HeldAnswerRecordStandsAloneTest.test_ordinary_question_still_appended` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+11) |
| `test_steward_tbd377.MarkUnknownQuestionTest.test_no_write_when_missing` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+13) |
| `test_steward_tbd377.MarkUnknownQuestionTest.test_found_is_written` | identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+14) |
| `test_steward_tbd377.UpsertTextTypeTest.test_non_string_is_refused_and_nothing_saved` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_tbd377.UpsertTextTypeTest.test_new_project_not_created` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects |
| `test_steward_tbd377.UpsertTextTypeTest.test_none_and_str_unchanged_and_notes_still_coerced` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13) |
| `test_steward_tbd377.UpsertTextTypeTest.test_http_endpoint_reports_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+13); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward.http_project_upsert |
| `test_steward_tbd377.AsciiDeferTest.test_ascii_forms` | questions::is_defer_answer_vectors |
| `test_steward_tbd377.AsciiDeferTest.test_not_defer` | questions::is_defer_answer_vectors |
| `test_steward_tbd382_context.OwnerTopicContextQuestionTest.test_owner_topics_are_not_context_questions` | closing::is_context_question_vectors, closing::p_context_owner_topic, gates::long_texts_stay_within_regex_limits |
| `test_steward_tbd382_context.OwnerTopicContextQuestionTest.test_context_measure_still_auto_answered` | closing::is_context_question_vectors, closing::p_context_owner_topic, gates::long_texts_stay_within_regex_limits |
| `test_steward_tbd382_context.OwnerTopicPlanTickTest.test_plain_question_is_answered` | closing::context_answer_vectors, closing::context_threshold_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic (+17) |
| `test_steward_tbd382_context.OwnerTopicPlanTickTest.test_owner_topic_in_text_left_open_and_no_handover` | closing::context_threshold_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic, gates::long_texts_stay_within_regex_limits (+16) |
| `test_steward_tbd382_context.OwnerTopicPlanTickTest.test_owner_topic_in_other_fields_left_open` | closing::context_threshold_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic, gates::long_texts_stay_within_regex_limits (+16) |
| `test_steward_tbd382_context.OwnerTopicPlanTickTest.test_context_measure_in_other_fields_is_fine` | closing::context_answer_vectors, closing::context_threshold_vectors, closing::is_context_question_vectors, closing::p_context_owner_topic (+17) |
| `test_steward_tbd382_small.BrainToolsMissingTest.test_ordinary_sentence_is_not_a_report` | gates::brain_tools_missing_text_vectors |
| `test_steward_tbd382_small.BrainToolsMissingTest.test_real_reports_still_detected` | gates::brain_tools_missing_text_vectors |
| `test_steward_tbd382_small.UpperTierApprovedTest.test_space_before_punctuation` | gates::upper_tier_approved_vectors, gates::upper_tier_tag_vectors |
| `test_steward_tbd382_small.UpperTierApprovedTest.test_non_approval_stays_non_approval` | gates::upper_tier_approved_vectors, gates::upper_tier_tag_vectors |
| `test_steward_tbd382_small.PlanDeliveriesLimitTest.test_non_positive_limit_yields_nothing` | world::plan_deliveries_vectors |
| `test_steward_tbd382_small.PlanDeliveriesLimitTest.test_positive_limit_unchanged` | world::pick_delivery_view_vectors, world::plan_deliveries_vectors |
| `test_steward_tbd382_small.PlanMarkersClockTest.test_uses_module_clock` | markers::done_then_work_is_work, markers::p_is_no_work_value, markers::p_unwrap_ticks, markers::scan_markers_corpus (+6) |
| `test_steward_tbd382_small.OwnerClassZeroNowTest.test_zero_now_is_not_replaced_by_the_clock` | gates::steward_ask_owner_class |
| `test_steward_tbd382_small.OwnerClassZeroNowTest.test_none_reads_the_clock` | gates::steward_ask_owner_class |
| `test_steward_tbd382_small.ReviewItemsLanguageTest.test_english_panel` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, markers::done_then_work_is_work (+13) |
| `test_steward_tbd382_small.ReviewItemsLanguageTest.test_turkish_panel_unchanged` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, markers::done_then_work_is_work (+13) |
| `test_steward_tbd387.OpenAnswerNegationTest.test_negated_answers_are_not_open` | idletext::is_open_answer_vectors |
| `test_steward_tbd387.OpenAnswerNegationTest.test_positive_answers_still_open` | idletext::is_open_answer_vectors |
| `test_steward_tbd387.OpenAnswerNegationTest.test_plan_tick_does_not_reopen_on_negated_answer` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::is_negative_answer_vectors (+12) |
| `test_steward_tbd387_small.NoWorkValuesTest.test_next_line` | idletext::next_line_vectors, idletext::p_last_next_line, idletext::stated_next_work_vectors, markers::done_then_work_is_work (+1) |
| `test_steward_tbd387_small.NoWorkValuesTest.test_finish_marker_not_hidden` | idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::p_last_next_line, markers::done_then_work_is_work (+3) |
| `test_steward_tbd387_small.NoWorkValuesTest.test_real_work_stays` | idletext::next_line_vectors, idletext::p_last_next_line, markers::done_then_work_is_work, markers::p_is_no_work_value (+1) |
| `test_steward_tbd387_small.NoWorkValuesTest.test_note_hint_and_marker` | idletext::is_fable_polish_vectors, idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, markers::done_then_work_is_work (+9) |
| `test_steward_tbd387_small.EmptyNextLineTest.test_next_line_is_not_taken_as_work` | idletext::next_line_vectors, idletext::p_last_next_line, idletext::stated_next_work_vectors |
| `test_steward_tbd387_small.EmptyNextLineTest.test_last_line_wins_even_when_empty` | idletext::next_line_vectors, idletext::p_last_next_line |
| `test_steward_tbd387_small.EmptyNextLineTest.test_same_line_still_read` | idletext::next_line_vectors, idletext::p_last_next_line, markers::done_then_work_is_work, markers::p_is_no_work_value (+1) |
| `test_steward_tbd387_small.EmptyNextLineTest.test_block_form_does_not_count_as_finished` | idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::p_last_next_line, markers::needs_ho_rfh_marker_in (+1) |
| `test_steward_tbd387_small.EnglishPanelTest.test_idle_wait_detail` | explain::explain_idle_vectors, explain::p_why, idletext::notes_wait_vectors |
| `test_steward_tbd387_small.EnglishPanelTest.test_skip_ratio` | report::daily_summary_vectors, report::p_ask_gate_lines |
| `test_steward_tbd387_small.EnglishPanelTest.test_dry_report_text` | report::dry_report_text_vectors |
| `test_steward_tbd387_small.EnglishPanelTest.test_cli_follows_panel_language` | identity::paths_for_vectors, identity::paths_layout_and_errors, report::dry_report_text_vectors |
| `test_steward_tbd387_small.DryQuestionLanguageTest.test_dry_question_follows_panel_language` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.maybe_dry_ask |
| `test_steward_tbd387_small.LoopPauseHoursTest.test_short_pauses_never_report_zero_hours` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_tbd387_small.AskGateSummaryTest.test_applied_shadow_record_counted_once` | prompts::p_clip, report::p_ask_gate_lines |
| `test_steward_tbd_file_questions.Parse.test_three_patterns_only_open` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_questions.open_items`: proje TOBEDECIDED.md ayrıştırma; yalnız Python modülü (tick uygulama katmanı), iz T10 |
| `test_steward_tbd_file_questions.Parse.test_closed_by_other_line` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_questions.open_items`: proje TOBEDECIDED.md ayrıştırma; yalnız Python modülü (tick uygulama katmanı), iz T10 |
| `test_steward_tbd_file_questions.Parse.test_owner_approved_item_awaiting_writing_is_not_open` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_questions.open_items`: proje TOBEDECIDED.md ayrıştırma; yalnız Python modülü (tick uygulama katmanı), iz T10 |
| `test_steward_tbd_file_questions.Parse.test_question_text_starts_with_ref` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_questions.open_items`: proje TOBEDECIDED.md ayrıştırma; yalnız Python modülü (tick uygulama katmanı), iz T10 |
| `test_steward_tbd_file_questions.Sync.test_once_per_item_silent_and_outside_limits` | AÇIK (taşınmadı ya da kısmen): `tbd_questions.sync` uygulama katmanı (iz T10); açık dosya sorusunu özet/devir/birleştirmeden dışlayan Rust süzgecinin parite vektörü yok |
| `test_steward_tbd_file_questions.Sync.test_shared_file_asked_once_and_without_recommendation_skipped` | AÇIK (taşınmadı ya da kısmen): `tbd_questions.sync` uygulama katmanı (iz T10); açık dosya sorusunu özet/devir/birleştirmeden dışlayan Rust süzgecinin parite vektörü yok |
| `test_steward_tbd_file_questions.Sync.test_session_question_not_merged_into_file_question` | AÇIK (taşınmadı ya da kısmen): `tbd_questions.sync` uygulama katmanı (iz T10); açık dosya sorusunu özet/devir/birleştirmeden dışlayan Rust süzgecinin parite vektörü yok |
| `test_steward_tbd_file_questions.Sync.test_per_project_cap_newest_first` | AÇIK (taşınmadı ya da kısmen): `tbd_questions.sync` uygulama katmanı (iz T10); açık dosya sorusunu özet/devir/birleştirmeden dışlayan Rust süzgecinin parite vektörü yok |
| `test_steward_tbd_file_questions.Sync.test_closed_in_file_closes_question_unreadable_does_not` | AÇIK (taşınmadı ya da kısmen): `tbd_questions.sync` uygulama katmanı (iz T10); açık dosya sorusunu özet/devir/birleştirmeden dışlayan Rust süzgecinin parite vektörü yok |
| `test_steward_tbd_file_questions.Sync.test_answer_reaches_project_file_and_is_not_reasked` | AÇIK (taşınmadı ya da kısmen): `tbd_questions.sync` uygulama katmanı (iz T10); açık dosya sorusunu özet/devir/birleştirmeden dışlayan Rust süzgecinin parite vektörü yok |
| `test_steward_tmp_isolation.DetailThreadIsolationTest.test_ask_starts_no_detail_generation` | identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges (+29) |
| `test_steward_ucli_idle.IdleModeTest.test_off_produces_nothing` | idle::plan_ucli_idle_vectors |
| `test_steward_ucli_idle.IdleModeTest.test_dry_plans_but_never_writes_handover_state` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+13) |
| `test_steward_ucli_idle.IdleModeTest.test_default_config_is_dry` | Rust testi: pytests::default_ucli_idle_is_dry |
| `test_steward_ucli_idle.FailedTurnChainTest.test_detect` | idletext::turn_failed_vectors |
| `test_steward_ucli_idle.FailedTurnChainTest.test_failed_turn_does_not_reset_chain` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+13) |
| `test_steward_ucli_idle.FailedTurnChainTest.test_successful_turn_still_resets_chain` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+13) |
| `test_steward_ucli_idle.GateWaitTest.test_gate_wait_text_detected` | idletext::waiting_for_gate_vectors |
| `test_steward_ucli_idle.GateWaitTest.test_no_nudge_no_close_while_waiting_for_gate` | idle::plan_ucli_idle_vectors, idletext::turn_failed_vectors, idletext::ucli_idle_threshold_vectors, idletext::waiting_for_gate_vectors |
| `test_steward_ucli_idle.GateWaitTest.test_old_gate_text_far_back_does_not_block` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+13) |
| `test_steward_ucli_idle.HelpersTest.test_one_line_folds_newlines` | idletext::one_line_vectors |
| `test_steward_ucli_idle.HelpersTest.test_threshold_by_cache_ttl` | idletext::ucli_idle_threshold_vectors |
| `test_steward_ucli_idle.HelpersTest.test_next_work_hint` | idletext::is_fable_polish_vectors, idletext::next_work_hint_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value (+2) |
| `test_steward_ucli_idle.HelpersTest.test_finish_marker` | idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::p_done_at_line_end, idletext::p_last_next_line (+2) |
| `test_steward_ucli_idle.PlanTest.test_nudge_with_next_work_single_line` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+11) |
| `test_steward_ucli_idle.PlanTest.test_below_threshold_nothing` | idle::plan_ucli_idle_vectors, idletext::ucli_idle_threshold_vectors |
| `test_steward_ucli_idle.PlanTest.test_threshold_follows_cache_ttl` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+11) |
| `test_steward_ucli_idle.PlanTest.test_configurable_threshold_and_off` | idle::plan_ucli_idle_vectors, idletext::ucli_idle_threshold_vectors |
| `test_steward_ucli_idle.PlanTest.test_no_work_no_marker_does_nothing` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+8) |
| `test_steward_ucli_idle.PlanTest.test_open_todo_alone_sends_no_blind_nudge` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+5) |
| `test_steward_ucli_idle.PlanTest.test_open_todo_still_counts_for_close_decisions` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+7) |
| `test_steward_ucli_idle.PlanTest.test_close_marker_with_work_requests_handover_then_reopen` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+12) |
| `test_steward_ucli_idle.PlanTest.test_close_marker_without_work_pauses_and_closes_after_handover` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+7) |
| `test_steward_ucli_idle.PlanTest.test_ready_for_handover_already_written` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+10) |
| `test_steward_ucli_idle.PlanTest.test_observe_does_not_touch_handover_state` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+14) |
| `test_steward_ucli_idle.PlanTest.test_skips` | idle::plan_ucli_idle_vectors, idletext::ucli_idle_threshold_vectors |
| `test_steward_ucli_idle.PlanTest.test_chain_limit_and_reset_on_activity` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+11) |
| `test_steward_ucli_idle.PlanTest.test_dry_counts_do_not_block_act` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+11) |
| `test_steward_ucli_idle.PlanTest.test_legacy_record_without_mode_counts_as_dry` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+11) |
| `test_steward_ucli_idle.ApplyTest.test_nudge_is_sent_as_one_line` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+22); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_ucli_idle.ApplyTest.test_every_nudge_kind_carries_reply_language_line` | AÇIK (taşınmadı ya da kısmen): `web_steward._apply` boşta dürtme/ayıklama metnine yanıt dili satırını ekler (gönderim sahte); uygulama katmanı Rust'ta yok, iz T10 |
| `test_steward_ucli_idle.ApplyTest.test_long_nudge_keeps_reply_language_line` | AÇIK (taşınmadı ya da kısmen): `web_steward._apply` boşta dürtme/ayıklama metnine yanıt dili satırını ekler (gönderim sahte); uygulama katmanı Rust'ta yok, iz T10 |
| `test_steward_ucli_idle.ApplyTest.test_nudge_skipped_when_input_box_has_text` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_ucli_idle.ApplyTest.test_close_handover_pauses_project_when_no_work` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_ucli_idle.ApplyTest.test_close_handover_keeps_phase_when_work_remains` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+21); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_ucli_idle.ApplyTest.test_close_stop_and_respawn_use_existing_paths` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+23); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._apply |
| `test_steward_ucli_idle.ApplyTest.test_turn_failed_close_stops_and_asks_owner_once` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+32); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.load_questions, web_steward._apply |
| `test_steward_ucli_idle.ApplyTest.test_close_rejects_unknown_mode` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+19); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply |
| `test_steward_ucli_idle.DevamTextTest.test_clip_words_never_cuts_mid_word` | tour::clip_words_vectors |
| `test_steward_ucli_idle.DevamTextTest.test_next_hint_long_note_cut_on_word` | idletext::is_fable_polish_vectors, idletext::next_work_hint_vectors, markers::done_then_work_is_work, markers::p_is_no_work_value (+2) |
| `test_steward_ucli_idle.DevamTextTest.test_same_devam_text_not_resent_after_answer` | idle::plan_ucli_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+11) |
| `test_steward_ucli_idle.ClaudeIdleTest.test_default_is_dry_and_ucli_untouched` | idle::plan_claude_idle_vectors, idle::plan_ucli_idle_vectors |
| `test_steward_ucli_idle.ClaudeIdleTest.test_nudges_after_threshold_with_next_work` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+14) |
| `test_steward_ucli_idle.ClaudeIdleTest.test_off_and_zero_do_nothing` | idle::plan_claude_idle_vectors |
| `test_steward_ucli_idle.ClaudeIdleTest.test_skips_busy_subagent_done_questions_no_work_paused` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_work_hint_vectors (+8) |
| `test_steward_ucli_idle.ClaudeIdleTest.test_chain_cap` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::is_fable_polish_vectors, idletext::next_line_vectors (+14) |
| `test_steward_ucli_idle.NotesWaitTest.test_notes_wait_detect` | idletext::notes_wait_vectors |
| `test_steward_ucli_idle.NotesWaitTest.test_due_project_with_bekleme_note_not_started_and_reason_recorded` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, idletext::notes_wait_vectors (+9) |
| `test_steward_ucli_idle.ChainPauseFlowTest.test_claude_idle_skips_owner_wait` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::owner_wait_vectors (+7) |
| `test_steward_ucli_idle.ChainPauseFlowTest.test_pause_written_only_after_handover_finishes` | identity::derived_of_vectors, identity::p_pp, identity::p_project_key, identity::paths_for_vectors (+24) |
| `test_steward_ucli_send.UcliSendTest.test_ucli_text_folded_not_truncated` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._send` ucli metnini tek satıra katlar, kutuda kalırsa bir Enter daha, her çağrı sid verir (tmux sahte + kaynak denetimi); gönderim uygulaması, iz T10 |
| `test_steward_ucli_send.UcliSendTest.test_non_ucli_untouched_and_no_recheck` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._send` ucli metnini tek satıra katlar, kutuda kalırsa bir Enter daha, her çağrı sid verir (tmux sahte + kaynak denetimi); gönderim uygulaması, iz T10 |
| `test_steward_ucli_send.UcliSendTest.test_claude_trust_dialog_blocks_send` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._send |
| `test_steward_ucli_send.UcliSendTest.test_text_left_in_box_sends_one_more_enter` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._send` ucli metnini tek satıra katlar, kutuda kalırsa bir Enter daha, her çağrı sid verir (tmux sahte + kaynak denetimi); gönderim uygulaması, iz T10 |
| `test_steward_ucli_send.UcliSendTest.test_still_stuck_logs_error` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._send |
| `test_steward_ucli_send.UcliSendTest.test_stuck_event_uses_caller_sid` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._send` ucli metnini tek satıra katlar, kutuda kalırsa bir Enter daha, her çağrı sid verir (tmux sahte + kaynak denetimi); gönderim uygulaması, iz T10 |
| `test_steward_ucli_send.UcliSendTest.test_every_steward_send_call_passes_sid` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._send` ucli metnini tek satıra katlar, kutuda kalırsa bir Enter daha, her çağrı sid verir (tmux sahte + kaynak denetimi); gönderim uygulaması, iz T10 |
| `test_steward_ucli_send.UcliSendTest.test_late_drawn_text_gets_enter` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._send` ucli metnini tek satıra katlar, kutuda kalırsa bir Enter daha, her çağrı sid verir (tmux sahte + kaynak denetimi); gönderim uygulaması, iz T10 |
| `test_steward_ucli_send.UcliSendTest.test_empty_box_no_extra_enter` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._send` ucli metnini tek satıra katlar, kutuda kalırsa bir Enter daha, her çağrı sid verir (tmux sahte + kaynak denetimi); gönderim uygulaması, iz T10 |
| `test_steward_ucli_send.BoxTextTest.test_prefixed_empty_prompt` | AÇIK (taşınmadı ya da kısmen): `web_steward._ucli_box_text` ucli giriş kutusundaki gönderilmemiş metni ekrandan ayıklar; saf ekran ayrıştırma, iz T10 |
| `test_steward_ucli_send.BoxTextTest.test_prefixed_with_text` | AÇIK (taşınmadı ya da kısmen): `web_steward._ucli_box_text` ucli giriş kutusundaki gönderilmemiş metni ekrandan ayıklar; saf ekran ayrıştırma, iz T10 |
| `test_steward_ucli_send.BoxTextTest.test_text_wrapped_over_two_lines` | AÇIK (taşınmadı ya da kısmen): `web_steward._ucli_box_text` ucli giriş kutusundaki gönderilmemiş metni ekrandan ayıklar; saf ekran ayrıştırma, iz T10 |
| `test_steward_ucli_send.BoxTextTest.test_waiting_for_response_is_empty` | AÇIK (taşınmadı ya da kısmen): `web_steward._ucli_box_text` ucli giriş kutusundaki gönderilmemiş metni ekrandan ayıklar; saf ekran ayrıştırma, iz T10 |
| `test_steward_ucli_send.BoxTextTest.test_turn_output_after_prompt_is_empty` | AÇIK (taşınmadı ya da kısmen): `web_steward._ucli_box_text` ucli giriş kutusundaki gönderilmemiş metni ekrandan ayıklar; saf ekran ayrıştırma, iz T10 |
| `test_steward_ucli_send.BoxTextTest.test_last_prompt_line_wins` | AÇIK (taşınmadı ya da kısmen): `web_steward._ucli_box_text` ucli giriş kutusundaki gönderilmemiş metni ekrandan ayıklar; saf ekran ayrıştırma, iz T10 |
| `test_steward_ucli_send.BoxTextTest.test_no_prompt` | AÇIK (taşınmadı ya da kısmen): `web_steward._ucli_box_text` ucli giriş kutusundaki gönderilmemiş metni ekrandan ayıklar; saf ekran ayrıştırma, iz T10 |
| `test_steward_ui_api.UiConfigTest.test_config_writes_valid_int_and_mode` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_config, web_steward.steward_config |
| `test_steward_ui_api.UiConfigTest.test_config_rejects_bad_values_and_unknown_fields` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_config/http_enable` geçersiz değer ve beyin aktörü reddi; HTTP ucu, iz T10 |
| `test_steward_ui_api.UiConfigTest.test_config_review_budgets_and_script_choice` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_config, web_steward.steward_config |
| `test_steward_ui_api.UiConfigTest.test_brain_cannot_change_config_or_enable` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_config/http_enable` geçersiz değer ve beyin aktörü reddi; HTTP ucu, iz T10 |
| `test_steward_ui_api.UiConfigTest.test_drain_toggle_and_brain_directive_gate` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_projects, web_steward.http_config, web_steward.http_directive, web_steward.steward_config |
| `test_steward_ui_api.UiConfigTest.test_enable_toggles` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+3); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_enable, web_steward.steward_config |
| `test_steward_ui_api.UiUpTest.test_up_enables_restores_and_starts_brain_but_brain_cannot` | identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges, identity::normalize_host_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_projects, web_steward.http_up, web_steward.steward_config |
| `test_steward_ui_api.UiShutdownStateTest.test_state_exposes_shutdown_only_when_started` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+12); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_state, web_steward.http_state |
| `test_steward_ui_api.UiIdentityTest.test_create_validates_and_opens_off_observe` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+5); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_identity_create, web_steward.steward_config |
| `test_steward_ui_api.UiIdentityTest.test_brain_cannot_manage_identities` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward.http_identity_*` beyin aktörü reddi; HTTP ucu, iz T10 |
| `test_steward_ui_api.UiIdentityTest.test_remove_refuses_default_unknown_and_nonempty` | identity::brain_name_for_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_projects, web_steward.http_identity_create, web_steward.http_identity_remove |
| `test_steward_ui_api.UiIdentityTest.test_remove_refuses_while_review_job_runs` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_identity_create, web_steward.http_identity_remove, web_steward.steward_ids |
| `test_steward_ui_api.UiIdentityTest.test_remove_empty_identity` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_identity_create, web_steward.http_identity_remove, web_steward.steward_ids |
| `test_steward_ui_api.UiIdentityTest.test_transfer_moves_project_and_refuses_running` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges, identity::normalize_host_edges (+11); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, steward.save_projects, web_steward.http_identity_create, web_steward.http_identity_transfer |
| `test_steward_ui_api.DirectiveDatedSessionTest.test_dated_session_gets_the_directive_without_a_start` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_projects, web_steward.http_directive |
| `test_steward_ui_api.DirectiveDatedSessionTest.test_two_live_sessions_are_ambiguous_and_nothing_starts` | closing::directive_keeps_phase_vectors, closing::is_wrap_up_directive_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.save_projects, web_steward.http_directive |
| `test_steward_ui_api.UiServiceJobTest.test_add_list_hides_token_and_rm` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_service_add, web_steward.http_service_rm, web_steward.http_services |
| `test_steward_ui_api.UiServiceJobTest.test_add_validates_and_brain_refused` | identity::name_rules_edges, identity::valid_name_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.http_job_ack, web_steward.http_service_add, web_steward.http_service_rm |
| `test_steward_ui_api.UiServiceJobTest.test_rm_refused_with_open_job_and_ack_only_terminal` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+10); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_jobs.new_record, steward_jobs.save_record, web_steward.http_job_ack, web_steward.http_service_add, web_steward.http_service_rm |
| `test_steward_upper_main.TestPure.test_picks_only_running_main_sessions_above_sonnet_medium` | gates::is_claude_model_vectors, gates::is_upper_tier_vectors, gates::upper_main_views_vectors, prompts::phase_model_effort_vectors |
| `test_steward_upper_main.TestPure.test_owners_explicit_upper_choice_is_not_flagged` | gates::is_claude_model_vectors, gates::is_upper_tier_vectors, gates::upper_main_views_vectors, prompts::phase_model_effort_vectors |
| `test_steward_upper_main.TestPure.test_settings_default_model_is_the_owners_choice` | gates::is_claude_model_vectors, gates::is_upper_tier_vectors, gates::upper_main_views_vectors, prompts::phase_model_effort_vectors |
| `test_steward_upper_main.TestPure.test_only_claude_family_models_are_audited` | gates::is_claude_model_vectors, gates::is_upper_tier_vectors, gates::upper_main_views_vectors, prompts::phase_model_effort_vectors |
| `test_steward_upper_main.TestPure.test_is_upper_tier_itself_stays_model_family_agnostic` | gates::is_upper_tier_vectors |
| `test_steward_upper_main.TestPure.test_reviewer_role_is_not_audited` | gates::upper_main_views_vectors |
| `test_steward_upper_main.TestPure.test_reminder_text_is_a_reminder_not_an_order` | gates::upper_main_text_vectors |
| `test_steward_upper_main.TestTick.test_upper_main_logged_once_and_never_sent_to_the_session` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_settings_default_model_is_not_logged` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+79); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_flapping_unknown_live_reading_is_not_a_change` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_unknown_effort_on_known_upper_model_is_not_a_change` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_known_change_or_back_and_up_again_logs_again` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_new_process_same_combo_logs_once_more` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_observe_mode_logs_too` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+77); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_setting_off_disables` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+73); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.tick_once |
| `test_steward_upper_main.TestTick.test_sonnet_medium_main_is_silent` | closing::context_threshold_vectors, explain::explain_idle_all_vectors, explain::explain_idle_vectors, explain::p_why (+76); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.tick_once |
| `test_steward_upper_main.TestCollectViews.test_status_row_live_values_reach_the_view` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::normalize_host_edges (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.configure |
| `test_steward_upper_main.TestCollectViews.test_dated_local_session_without_instance_resolves_to_its_project` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.configure |
| `test_steward_upper_main.TestCollectViews.test_remote_row_live_values_reach_the_view` | AÇIK (taşınmadı ya da kısmen): `web_steward._remote_view` uzak satırdan live_model/live_effort aktarımı; saf dönüşüm, iz T10 |
| `test_steward_urgent_answers.TourPause.test_break_is_short_and_retries` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_urgent_answers.TourPause.test_new_item_resumes_immediately` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_urgent_answers.TourPause.test_break_payload_has_minutes` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_urgent_answers.TourPause.test_other_kinds_keep_long_pause` | recovery::loop_guard_vectors, recovery::p_loop_sig |
| `test_steward_urgent_answers.TbdInsert.test_under_matching_item` | inserts::tbd_insert_answer_vectors |
| `test_steward_urgent_answers.TbdInsert.test_append_when_not_found_and_idempotent` | inserts::tbd_insert_answer_vectors |
| `test_steward_urgent_answers.TbdInsertSection.test_unlinked_answer_is_not_filed_under_the_last_heading` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_insert_answer` + `_tbd_section_end`: aynı belge biçimleri (soru kimliği bölümü, `## #N`/`### N)` başlığı, bağlanamayan cevap bölümü, başlıksız dosya) `parity/hand_cases.py` 28 Kas el vakalarında; Rust `inserts::tbd_insert_answer_vectors`, `inserts::p_tbd_section_end` |
| `test_steward_urgent_answers.TbdInsertSection.test_tbd_number_goes_to_its_heading_not_first_mention` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_insert_answer` + `_tbd_section_end`: aynı belge biçimleri (soru kimliği bölümü, `## #N`/`### N)` başlığı, bağlanamayan cevap bölümü, başlıksız dosya) `parity/hand_cases.py` 28 Kas el vakalarında; Rust `inserts::tbd_insert_answer_vectors`, `inserts::p_tbd_section_end` |
| `test_steward_urgent_answers.TbdInsertSection.test_question_id_in_a_section_wins` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_insert_answer` + `_tbd_section_end`: aynı belge biçimleri (soru kimliği bölümü, `## #N`/`### N)` başlığı, bağlanamayan cevap bölümü, başlıksız dosya) `parity/hand_cases.py` 28 Kas el vakalarında; Rust `inserts::tbd_insert_answer_vectors`, `inserts::p_tbd_section_end` |
| `test_steward_urgent_answers.TbdInsertSection.test_file_without_headings_still_appends` | gereksiz (bu crate'te sınanacak saf çağrı yok): `tbd_insert_answer` + `_tbd_section_end`: aynı belge biçimleri (soru kimliği bölümü, `## #N`/`### N)` başlığı, bağlanamayan cevap bölümü, başlıksız dosya) `parity/hand_cases.py` 28 Kas el vakalarında; Rust `inserts::tbd_insert_answer_vectors`, `inserts::p_tbd_section_end` |
| `test_steward_urgent_answers.Preserve.test_local_written_and_committed_only_that_file` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._preserve_undelivered_answer |
| `test_steward_urgent_answers.Preserve.test_remote_and_no_folder_notify` | identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order, identity::p_pp (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._preserve_undelivered_answer |
| `test_steward_wait_hold.HandoverPending.test_expired_grace_does_not_respawn` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+12) |
| `test_steward_wait_hold.HandoverPending.test_dialog_closed_restarts_grace_then_respawns` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+15) |
| `test_steward_wait_hold.HandoverPending.test_ready_marker_does_not_respawn` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+23) |
| `test_steward_wait_hold.HandoverPending.test_done_close_does_not_stop` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+12) |
| `test_steward_wait_hold.HandoverPending.test_any_non_empty_waiting_value_holds` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+12) |
| `test_steward_wait_hold.OtherClosers.test_threshold_handover_is_deferred_even_over_force_limits` | closing::handover_defer_decision_vectors |
| `test_steward_wait_hold.OtherClosers.test_done_phase_close_waits` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+13) |
| `test_steward_wait_hold.OtherClosers.test_done_confirmed_does_not_stop_or_hand_over` | closing::bad_state_types_are_errors, closing::context_threshold_vectors, closing::request_pause_close_vectors, identity::derived_of_vectors (+30) |
| `test_steward_wait_hold.OtherClosers.test_slot_pressure_idle_stop_skips_waiting` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp (+18) |
| `test_steward_wait_hold.OtherClosers.test_shutdown_sends_nothing_and_never_stops` | closing::bad_state_types_are_errors, closing::plan_shutdown_vectors, markers::needs_ho_rfh_marker_in |
| `test_steward_wait_hold.OtherClosers.test_no_work_close_and_keepwarm_skip_waiting` | idletext::next_none_stated_vectors, idletext::next_work_hint_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward_keepwarm.plan_keepwarm, steward_nowork.check_session |
| `test_steward_wait_hold.OwnerNotice.test_one_notice_after_ten_minutes` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp (+16) |
| `test_steward_wait_hold.OwnerNotice.test_new_episode_notifies_again_and_state_is_cleared` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp (+16) |
| `test_steward_wait_hold.OwnerNotice.test_unknown_start_is_counted_from_first_sight` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp (+16) |
| `test_steward_wait_hold.OwnerNotice.test_unmanaged_session_is_not_reported` | identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp, identity::p_project_key (+13) |
| `test_steward_wait_hold.OwnerNotice.test_observe_mode_still_notifies` | closing::context_threshold_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires, identity::p_pp (+16) |
| `test_steward_wait_hold.Facts.test_record_gives_waiting_value_and_start` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): owner_dialog.session_waiting |
| `test_steward_wait_hold.Facts.test_permission_prompt_is_waiting_but_not_a_question` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.owner_dialog_for |
| `test_steward_wait_hold.Facts.test_status_row_fields` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.waiting_row_fields |
| `test_steward_wait_hold.Facts.test_session_facts_report_value_and_age` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web._session_facts |
| `test_steward_wait_hold.Facts.test_remote_row_and_facts` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward._apply_facts, web_steward._remote_view |
| `test_steward_wait_hold.ApplyLayer.test_wait_notice_notifies_and_logs_without_touching_the_session` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings |
| `test_steward_wait_hold.ApplyLayer.test_last_gate_refuses_stop_and_respawn` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+30) |
| `test_steward_wait_hold.ApplyLayer.test_refused_close_keeps_its_trace` | closing::bad_state_types_are_errors, closing::request_pause_close_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+24); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, steward.save_state, web_steward._requeue_waiting, web_steward._world |
| `test_steward_wait_hold.ApplyLayer.test_shutdown_refusal_is_a_deferral` | closing::bad_state_types_are_errors, closing::shutdown_note_result_vectors, identity::brain_name_for_vectors, identity::build_ownership_index_vectors (+16) |
| `test_steward_wait_hold.ApplyLayer.test_brain_stop_request_is_refused` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+30); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward.http_stop |
| `test_steward_wait_hold.ApplyLayer.test_finished_conversation_is_not_restarted_while_waiting` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+20); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_projects, web_steward._give_directive |
| `test_steward_wait_hold.ApplyLayer.test_waiting_brain_is_not_restarted` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+18); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.load_state, web_steward._brain_notools_recover, web_steward.brain_restart_for_stuck_input, web_steward.steward_config |
| `test_steward_wait_hold.ApplyLayer.test_quota_hard_stop_skips_waiting_sessions` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::derived_of_vectors (+29); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_steward._quota_stop |
| `test_steward_wait_hold.ApplyLayer.test_stuck_recovery_skips_waiting_sessions` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::coerce_bool_vectors, identity::from_dict_drops_unknown_and_requires (+14); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): stuck.find_stuck |
| `test_tmux_send_raw_semicolon.RealTmux.test_literal_roundtrip` | gereksiz (bu crate'te sınanacak saf çağrı yok): gerçek tmux gidiş-dönüşü, rs/tmux izinde `real_tmux::literal_text_raw_and_special_keys_arrive_unchanged` (dal rs/tmux 6ce6a135, docs/rs-tmux.md) |
| `test_tmux_send_raw_semicolon.JobAttemptsResetOnStateChange.test_state_change_resets_attempts` | AÇIK (taşınmadı ya da kısmen): `pending_stage/apply_remote` durum değişince deneme sayacı sıfırlanır, saf; `steward_jobs.py` (dış iş kuyruğu istemcisi), iz T10 |
| `test_todo_triage.Plan.test_mismatch_sends_one_triage_not_continue` | idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::turn_failed_vectors, idletext::waiting_for_gate_vectors (+7) |
| `test_todo_triage.Plan.test_owner_wait_text_also_triggers` | idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::owner_wait_vectors, idletext::turn_failed_vectors (+5) |
| `test_todo_triage.Plan.test_same_sha_never_again_and_no_continue_nudge` | idle::p_forced_open_nudge, idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::turn_failed_vectors (+8) |
| `test_todo_triage.Plan.test_changed_todo_allows_again` | idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::turn_failed_vectors, idletext::waiting_for_gate_vectors (+7) |
| `test_todo_triage.Plan.test_zero_open_sends_nothing` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+14) |
| `test_todo_triage.Plan.test_no_sha_available_sends_nothing_extra` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+14) |
| `test_todo_triage.Plan.test_dry_and_act_counted_separately` | idle::plan_claude_idle_vectors, idletext::next_none_stated_vectors, idletext::turn_failed_vectors, idletext::waiting_for_gate_vectors (+7) |
| `test_todo_triage.Plan.test_session_with_real_work_still_gets_normal_nudge` | idle::plan_claude_idle_vectors, idletext::idle_finish_marker_vectors, idletext::next_line_vectors, idletext::next_none_stated_vectors (+11) |
| `test_todo_triage.Plan.test_busy_or_recent_untouched` | idle::plan_claude_idle_vectors |
| `test_todo_triage.Plan.test_explain_reason` | explain::explain_idle_vectors, explain::p_why, idletext::idle_finish_marker_vectors, idletext::next_line_vectors (+15) |
| `test_todo_triage.Plan.test_observe_list_and_preamble_rule` | Rust testi: pytests::todo_triage_is_observe_skipped_and_protocol_has_rule |
| `test_todo_triage.Sha.test_sha_changes_with_content_and_unknown_is_empty` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._todo_sha_of` yerel TODO.md içerik özeti, uzak/bilinmeyen boş; dosya okuma, iz T10 |
| `test_todo_triage.Sha.test_shared_todo_does_not_reopen_other_projects_closed_as_no_work` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_steward._todo_sha_of` yerel TODO.md içerik özeti, uzak/bilinmeyen boş; dosya okuma, iz T10 |
| `test_ucli_brain_mcp.ValidateMaxCostTests.test_valid_values` | gereksiz (bu crate'te sınanacak saf çağrı yok): `ucli_session_opts.validate_opts` maliyet tavanı, rs/prov `ucli_opts.rs::validate_opts` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.ValidateMaxCostTests.test_zero_or_empty_drops_the_key` | gereksiz (bu crate'te sınanacak saf çağrı yok): `ucli_session_opts.validate_opts` maliyet tavanı, rs/prov `ucli_opts.rs::validate_opts` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.ValidateMaxCostTests.test_invalid_values_rejected` | gereksiz (bu crate'te sınanacak saf çağrı yok): `ucli_session_opts.validate_opts` maliyet tavanı, rs/prov `ucli_opts.rs::validate_opts` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.MaxCostArgsTests.test_priced_model_gets_the_flag_once` | gereksiz (bu crate'te sınanacak saf çağrı yok): `ucli_provider._max_cost_args`, rs/prov `ucli.rs::apply_cli_opts` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.MaxCostArgsTests.test_unpriced_model_is_skipped_and_logged` | gereksiz (bu crate'te sınanacak saf çağrı yok): `ucli_provider._max_cost_args`, rs/prov `ucli.rs::apply_cli_opts` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.MaxCostArgsTests.test_binary_without_flag_is_skipped` | gereksiz (bu crate'te sınanacak saf çağrı yok): `ucli_provider._max_cost_args`, rs/prov `ucli.rs::apply_cli_opts` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.McpRegisterTests.test_server_name_follows_ucli_rule` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli MCP kaydı (`mcp_server_name/mcp_add_argv/mcp_launch_args`), rs/prov `ucli.rs` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.McpRegisterTests.test_add_argv_shape` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli MCP kaydı (`mcp_server_name/mcp_add_argv/mcp_launch_args`), rs/prov `ucli.rs` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.McpRegisterTests.test_launch_args_register_then_with_mcp` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli MCP kaydı (`mcp_server_name/mcp_add_argv/mcp_launch_args`), rs/prov `ucli.rs` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.McpRegisterTests.test_failed_add_means_no_with_mcp` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli MCP kaydı (`mcp_server_name/mcp_add_argv/mcp_launch_args`), rs/prov `ucli.rs` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.McpRegisterTests.test_nothing_runs_without_tools_workspace_or_flag` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli MCP kaydı (`mcp_server_name/mcp_add_argv/mcp_launch_args`), rs/prov `ucli.rs` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.McpRegisterTests.test_symlinked_state_dir_is_refused` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli MCP kaydı (`mcp_server_name/mcp_add_argv/mcp_launch_args`), rs/prov `ucli.rs` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.McpRegisterTests.test_steward_spec_allowlists_exactly_the_steward_tools` | gereksiz (bu crate'te sınanacak saf çağrı yok): `mcp_steward.default_spec` izinli araç listesi = TOOLS; beyin MCP sunucusu, iz T10 |
| `test_ucli_brain_mcp.BuildWithMcpTests.test_only_with_mcp_is_taken_from_extra_args` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli argv'sinde `--with-mcp`/maliyet bayrağı, rs/prov `parity_ucli` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.BuildWithMcpTests.test_claude_service_with_cost_cap_and_mcp` | gereksiz (bu crate'te sınanacak saf çağrı yok): ucli argv'sinde `--with-mcp`/maliyet bayrağı, rs/prov `parity_ucli` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.SpawnCwdWiringTests.test_cwd_only_for_providers_that_ask` | gereksiz (bu crate'te sınanacak saf çağrı yok): `spawn.spawn_session` cwd aktarımı ve kuru çalıştırma önizlemesi, rs/prov `parity_spawn` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.SpawnCwdWiringTests.test_dry_run_preview_shows_env_and_command_not_priority_prefix` | gereksiz (bu crate'te sınanacak saf çağrı yok): `spawn.spawn_session` cwd aktarımı ve kuru çalıştırma önizlemesi, rs/prov `parity_spawn` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.SpawnCwdWiringTests.test_dry_run_preview_masks_secret_env_values` | gereksiz (bu crate'te sınanacak saf çağrı yok): `spawn.spawn_session` cwd aktarımı ve kuru çalıştırma önizlemesi, rs/prov `parity_spawn` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.SpawnCwdWiringTests.test_dry_run_preview_caps_very_long_command` | gereksiz (bu crate'te sınanacak saf çağrı yok): `spawn.spawn_session` cwd aktarımı ve kuru çalıştırma önizlemesi, rs/prov `parity_spawn` (dal rs/prov 7ce46ef9, docs/rs-prov.md) |
| `test_ucli_brain_mcp.BrainUcliTests.test_default_claude_brain_passes_no_cli_opts` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.brain_start |
| `test_ucli_brain_mcp.BrainUcliTests.test_ucli_brain_uses_claude_service_and_cost_cap` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.brain_start |
| `test_ucli_brain_mcp.BrainUcliTests.test_settings_override_service_model_and_cap` | identity::brain_name_for_vectors, identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors (+7); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config, web_steward.brain_start |
| `test_ucli_brain_mcp.BrainUcliTests.test_defaults` | identity::name_rules_edges, identity::valid_custom_id_vectors, identity::valid_steward_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.steward_config |
| `test_ucli_brain_mcp.BrainUcliTests.test_unknown_service_refuses_without_spawn` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): steward.tail_log, web_steward.brain_start |
| `test_ucli_brain_mcp.BrainUcliTests.test_spawn_refusal_is_reported_not_raised` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.brain_start |
| `test_ucli_brain_mcp.BrainUcliTests.test_claude_brain_value_error_still_raises` | identity::name_rules_edges, identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors (+4); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_steward.brain_start |
| `test_ucli_cost_watch.CostWatch.test_no_cap_does_nothing` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_warn_once_at_80` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_second_warning_at_90_once` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_cap_stops_brain_once` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_default_identity_in_steward_ids_not_double_counted` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_claude_brain_not_stopped` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_raising_cap_rearms_watch` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_cap_stops_all_ucli_identities` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_failed_brain_stop_retries_without_renotify` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_ucli_cost_watch.CostWatch.test_same_cap_does_not_rearm` | AÇIK (taşınmadı ya da kısmen): `web_steward.ucli_cost_watch` %80/%90 uyarı, tavanda beyin durdurma, tavan yükselince yeniden kurulma (bildirim/durdurma sahte); web_steward'daki karar merdiveni, iz T10 |
| `test_web_review_runner.TestEvren.test_argv_safe_and_key_in_env_only` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_no_io_flag_when_unsupported` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_claude_env_filtered` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_redact_applied_and_answer_extracted` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_timeout_writes_partial` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8) |
| `test_web_review_runner.TestEvren.test_effort_always_sent_unless_model_rejects_it` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.ReviewTarget |
| `test_web_review_runner.TestEvren.test_partial_file_flag_added_only_when_supported` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_partial_file_path_is_symlink_free` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_killed_run_is_recovered_from_partial_file_masked` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.partial_path |
| `test_web_review_runner.TestEvren.test_partial_without_report_heading_is_not_a_report` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8) |
| `test_web_review_runner.TestEvren.test_partial_turn_in_error_json_is_recovered` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_failed_run_keeps_error_log_masked_0600` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.error_path |
| `test_web_review_runner.TestEvren.test_successful_run_has_no_error_log` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestEvren.test_nonzero_no_output_is_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8) |
| `test_web_review_runner.TestEvren.test_busy_lock` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.run_job |
| `test_web_review_runner.TestEvren.test_missing_key_errors_and_releases_lock` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestCancel.test_cancel_kills_own_group_and_marks_partial` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.cancel_job, web_review.run_job |
| `test_web_review_runner.TestCancel.test_cancel_before_process_exists_is_not_swallowed` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._Job, web_review.cancel_key |
| `test_web_review_runner.TestCancel.test_cancelled_before_spawn_kills_new_process` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.run_job |
| `test_web_review_runner.TestAgy.test_isolated_home_with_readonly_allow_list` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_bwrap_jail_wraps_argv_when_available` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_no_bwrap_or_jail_off_falls_back_to_allow_list` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_agy_model_quota_blocks_only_that_model_until_reset` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.blocked_modes, review.load_history |
| `test_web_review_runner.TestAgy.test_tmpdir_is_writable_home_tmp_and_stale_entries_pruned` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._prune_agy_tmp |
| `test_web_review_runner.TestAgy.test_allow_override_and_off` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_ok_done_and_argv` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_label_mismatch_is_model_fallback_but_file_kept` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_no_log_is_model_fallback` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_old_log_not_taken_for_new_run` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._agy_log_names, web_review._first_new_agy_log |
| `test_web_review_runner.TestAgy.test_no_effort_for_non_gemini` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestAgy.test_model_not_in_agy_list` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6) |
| `test_web_review_runner.TestBannerLimit.test_monthly_quota_banner_with_rc0_is_limit_not_done` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.next_utc_month_start |
| `test_web_review_runner.TestBannerLimit.test_real_report_mentioning_quota_stays_done` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+6); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history |
| `test_web_review_runner.TestBannerLimit.test_month_start_helper` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.next_utc_month_start |
| `test_web_review_runner.TestBodyless.test_failed_run_with_junk_body_is_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings |
| `test_web_review_runner.TestBodyless.test_successful_exit_with_junk_body_is_error` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::name_rules_edges, identity::ownership_index_edges_keep_order (+8); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings |
| `test_web_review_runner.TestBodyless.test_report_bodyless_rule` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.report_bodyless |
| `test_web_review_runner.TestProviderErrorNoLesson.test_provider_errors_write_no_lesson` | AÇIK (taşınmadı ya da kısmen): `web_review.run_job` sağlayıcı/ağ hatasında ucli dersi yazmaz (süreç sahte); koşucu Rust'ta yok, iz T8 (`commands/web_review.py`) |
| `test_web_review_runner.TestProviderErrorNoLesson.test_other_failures_still_write_lesson` | AÇIK (taşınmadı ya da kısmen): `web_review.run_job` sağlayıcı/ağ hatasında ucli dersi yazmaz (süreç sahte); koşucu Rust'ta yok, iz T8 (`commands/web_review.py`) |
| `test_web_review_runner.TestProviderErrorNoLesson.test_model_quoting_provider_error_in_long_stderr_still_writes_lesson` | AÇIK (taşınmadı ya da kısmen): `web_review.run_job` sağlayıcı/ağ hatasında ucli dersi yazmaz (süreç sahte); koşucu Rust'ta yok, iz T8 (`commands/web_review.py`) |
| `test_web_review_runner.TestProviderErrorNoLesson.test_quote_in_long_stderr_is_not_capacity` | AÇIK (taşınmadı ya da kısmen): `web_review.run_job` sağlayıcı/ağ hatasında ucli dersi yazmaz (süreç sahte); koşucu Rust'ta yok, iz T8 (`commands/web_review.py`) |
| `test_web_review_runner.TestProviderErrorNoLesson.test_structured_error_with_long_stderr_is_capacity` | AÇIK (taşınmadı ya da kısmen): `web_review.run_job` sağlayıcı/ağ hatasında ucli dersi yazmaz (süreç sahte); koşucu Rust'ta yok, iz T8 (`commands/web_review.py`) |
| `test_web_review_runner.TestProviderErrorNoLesson.test_ucli_own_retry_notice_still_backs_off_scaler` | AÇIK (taşınmadı ya da kısmen): `web_review.run_job` sağlayıcı/ağ hatasında ucli dersi yazmaz (süreç sahte); koşucu Rust'ta yok, iz T8 (`commands/web_review.py`) |
| `test_web_review_runner.TestRecover.test_recover_on_start` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.pair_key, review.update_pair, web_review.recover_on_start |
| `test_web_review_runner.TestRecover.test_recover_on_start_salvages_draft_report` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.draft_path, review.load_findings, review.update_pair, web_review.io_path_for, web_review.recover_on_start |
| `test_web_review_runner.TestRecover.test_recover_on_start_salvages_report_from_io_log` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings, review.update_pair, web_review.io_path_for, web_review.recover_on_start |
| `test_web_review_runner.TestRecover.test_recover_on_start_no_report_head_keeps_file_empty` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.draft_path, review.update_pair, web_review.io_path_for, web_review.recover_on_start |
| `test_web_review_runner.TestDetached.test_findings_are_saved_before_pair_turns_done` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings, review.pair_key, review.update_pair, web_review._Job, web_review._execute |
| `test_web_review_runner.TestDetached.test_detached_run_writes_files_and_finishes` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.pair_key, review.update_pair, web_review._Job, web_review._execute (+1) |
| `test_web_review_runner.TestDetached.test_restart_adopts_live_run_and_finishes_it` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_findings, review.load_history, review.pair_key, review.update_pair, web_review.active_slots (+5) |
| `test_web_review_runner.TestDetached.test_run_finished_while_service_down_is_processed` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.pair_key, review.update_pair, web_review._read_rc, web_review.busy_keys (+4) |
| `test_web_review_runner.TestDetached.test_pid_reuse_is_not_adopted_as_alive` | identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review.AdoptedProc |
| `test_web_review_runner.TestDetached.test_adopt_keeps_pre_restart_io_log` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.pair_key, review.update_pair, web_review.busy_keys, web_review.io_path_for (+3) |
| `test_web_review_runner.TestDetached.test_adopt_failure_marks_partial_not_stuck_running` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors, logdedup::old_subjects_are_evicted_past_the_cap (+1); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.pair_key, review.update_pair, web_review.busy_keys, web_review.io_path_for (+3) |
| `test_web_review_runner.TestDetached.test_without_cfg_old_behavior_partial` | identity::p_pp, identity::paths_for_vectors, identity::paths_layout_and_errors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.update_pair, web_review.io_path_for, web_review.proc_start, web_review.recover_on_start, web_review.stream_paths |
| `test_web_review_tick.TestReviewerSmalls.test_report_file_is_private` | identity::name_rules_edges, identity::paths_for_vectors, identity::paths_layout_and_errors, identity::valid_custom_id_vectors; testin bu crate dışındaki çağrıları (bu satır onları sınamaz): web_review._write_report |
| `test_web_review_tick.TestReviewerSmalls.test_cfg_lang_reaches_run_job` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick |
| `test_web_review_tick.TestTick.test_pool_autofills_and_starts_one_job_at_a_time` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, review.pool_enabled, web_review.review_tick |
| `test_web_review_tick.TestTick.test_remote_project_skipped` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::derived_of_vectors, identity::from_dict_drops_unknown_and_requires (+35); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, review.pool_enabled, web_review.review_tick |
| `test_web_review_tick.TestTick.test_disabled_identity_starts_nothing_and_cancels` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick, web_review.running_keys |
| `test_web_review_tick.TestTick.test_disabled_project_cancels_running_job` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_pool, review.save_pool, web_review.review_tick |
| `test_web_review_tick.TestTick.test_readded_project_resumes_skipping_done_pairs` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.update_pair, web_review.review_tick |
| `test_web_review_tick.TestTick.test_drain_finishes_running_job_but_starts_nothing_new` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick, web_review.running_keys |
| `test_web_review_tick.TestTick.test_min_gap_blocks_start` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): settings.save_settings, web_review.review_tick |
| `test_web_review_tick.TestTick.test_recover_once_and_missing_cwd_skipped_and_no_targets` | identity::brain_name_for_vectors, identity::build_ownership_index_vectors, identity::from_dict_drops_unknown_and_requires, identity::name_rules_edges (+15); testin bu crate dışındaki çağrıları (bu satır onları sınamaz): review.load_history, review.update_pair, web_review.review_tick |
| `test_web_review_tick.TestManualRunSurvivesTick.test_manual_run_on_disabled_project_is_not_cancelled` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review` koşucu tick'i: elle koşu havuz iptalinden muaf, iz T8 (`commands/web_review.py`) |
| `test_web_review_tick.TestModelsFailure.test_current_targets_swallows_errors` | gereksiz (bu crate'te sınanacak saf çağrı yok): `web_review.current_targets` model listesi istisnasını yutuyor mu (koşucu tick'i), iz T8 (`commands/web_review.py`) |

<!-- MAP:END -->
