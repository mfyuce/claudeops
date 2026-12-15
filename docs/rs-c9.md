# rs-c9: C9 review koşucusu, envanter + dilim planı (14 Ara 2026, rs-prov)

## C9 durumu + copsdev bağlama listesi (15 Ara 2026, rs-prov; D9 işletim yüzü + dışa aktarım dilimi sonrası)

**C9 KOD OLARAK TAMAM, BAĞLAMA copsdev'de.** D1-D9 kodu bitik (anahtar KAPALI, canlı yok); eksik kalan yalnız aşağıdaki "Hâlâ eksik" listesi (gerçek port/io uygulamaları ve adaptörler, copsdev'in işi). D9 (uzak kol):

| D9 parçası | Durum |
|---|---|
| `remote/{mod,driver,proc,verify}.rs`: kapılar (`remote_denied`, `files_gate`, `host_fresh`, `rows_of`, `running_row`, `wait_closed`, `remote_post`, `read_full`, `remote_before`, `derived_of`, `folder_of`, `is_transport_error`), `RemoteReviewDriver` (ready/cwd/start/send/poll/read_rel/export_file/sweep/stop), `RemoteReviewProc` (communicate/abort/wait/poll), `ProxyVerifyIo` + `Runner::remote_verify` | YAPILDI |
| `Runner` uzak kolu (`ReviewSettings::remote_driver`, `prepare_remote`, `run_remote`, `finish` ortak yol, iptal = `abort`) + 12 sahte-io testi (`tests/remote_run.rs`) | YAPILDI |
| Python kehanetli parite: `parity/remote_golden.py` -> `fixtures/remote.json` -> `tests/remote_parity.rs`: 184 vektör / 313 işlem (142 birim: kapı + tablo 39, `RemoteReviewDriver` 80, `RemoteReviewProc` 23; 26 `remote_verify`; 16 `run_job` uzak kolu) | YAPILDI (aşağıdaki "Parite sonucu") |
| `rvw_<proje>` adlandırma testi (`derived_of("rvw_x","x")` false, 48 karakter kesimi) | YAPILDI (`remote_parity.rs`) |
| `remote/ops.rs`: `RemoteOps` (`remote_projects/remote_host/remote_driver/is_remote/remote_ready/remote_copy_path/remote_block_reason/local_owned_names/sweep_remote/ask_remote_choice`), PORT trait'leri `RemoteOwnership` (`ownership()` indeksi + `load_projects`) ve `RemoteQuestions` (`load_questions/add_question/upsert_project` + bildirim), `owner_of`, `RemoteRuns for RemoteOps` (`rvw_<proje>` taraması), `SlotTable::begin_sweep_if_idle` (+ `Runner::{try_review_lock,unlock_review}`), D8 `HttpHost` kancalarının gövdeleri `RemoteOps::{http_remote_denied,http_remote_verify}` | YAPILDI (aşağıdaki "Parite sonucu (işletim yüzü)") |
| `remote/export.rs`: `RemoteOps::{export_findings (doğrulama + uzak kol), export_remote}` = `_export_remote` + `review/export` UZAK kolu (`ExportFlow::{Done,Local,Python}`) | YAPILDI |
| `parity/remote_ops_golden.py` -> `fixtures/remote_ops.json` -> `tests/remote_ops_parity.rs`: 113 vektör / 182 işlem (sahiplik/sürücü/hazırlık/kopya/engel 21, sweep 13, ask 23, HTTP kancaları 13, `open_remote` 8 [Python'da işlev yok: belirtim], export 35) + `session_name`/`open_runs` testleri | YAPILDI |

**Parite sonucu.** Python kehanetiyle ayrışan tek davranış: `remote_post` taşıma-hatası tanılaması (`remote_transport_error` `error` alanı) yanıtta `error` yokken
Python `str(None)` = `"None"`, gövde sözlük değilse gövdenin `str`i yazar; Rust boş dizge yazıyordu. Python doğru kabul edilerek
`remote/mod.rs` `remote_post` düzeltildi (yalnız tanılama günlüğü; dönüş değeri etkilenmedi). Başka ayrışma çıkmadı. Belgelenen farklar
(vektörlenmedi, Rust'ta karşılığı yok): (a) Python `_remote.get/post` ve `RemoteVerifyIO.sessions` İSTİSNASI: Rust `RemoteReviewIo` hata dönmez
(ağ hatası `{"ok": false, "error": "<host> unreachable: ..."}` + durum 0 ile bildirilir; Python aynı gövdeye çevirir), `remote_verify` `host_unreachable` kolu yalnız
`RemoteVerifyIo::sessions` `Err` verirse; (b) uzak projede sürücü yoksa Python yerel koşuya düşer, Rust `deferred` (Python'a bırakır); (c)
`_late` zamanlayıcısı ve kalp atışı iş parçacığı yok (bkz. D9 dilim A); (d) koşu `Err`/hata dönüşünde Python `key`/`argv` koymaz, Rust çift anahtarını
da döner (test temsil farkını yok sayar); (e) eşzamanlı iptal (koşu sürerken) sanal saatle yarışsız kehanetlenemez: yalnız `tests/remote_run.rs`
(gerçek iş parçacığı) ve açılmadan iptal vektörü. Vektörlenmeyenler: `remote_verify` `already_running` (Rust `sv` alanı crate-içi; `selfverify` kehaneti kapsar),
host düzeyi V10/V11 (C6c).

**Hâlâ eksik (dürüst liste; hepsi copsdev bağlama işi, koşucu kodunda eksik YOK):** (1) `RealRemoteReviewIo` (cops-hosts asenkron vekil, poller önbelleği), `RemoteOwnership`,
`RemoteQuestions` gerçek uygulamaları (steward çekirdeğine bağlı olduklarından bu crate'te YOK: `cops-steward-core` bağımlılığı eklenmedi); (2) `TickHost`/`HttpHost`/`ReviewSettings`
ince adaptörleri ve `review/export` rotasının `RemoteOps::export_findings`i önce çağırması; (3) kimlikler arası tek yuva/iş tablosu kararı (bağlama listesi 8); (4) uzak koşunun
gerçek host üzerinde (canlı) denenmesi: bu crate'te yalnız sahte host kehaneti ve sahte-io testleri var, gerçek `term/input`/`files/write` ağı hiç çağrılmadı; (5) canlıda 7 gün temiz koşu.

**Parite sonucu (işletim yüzü + dışa aktarım).** 113 vektörün hepsi Python kehanetiyle ilk koşuda bire bir (bulgu: Python'dan ayrışan davranış YOK; harness'in
ısırdığı bir mutasyonla doğrulandı: `ask` aralığı `<` yerine `<=` yapılınca "tam 24 saatte yeniden sorulur" vektörü düştü). Kehanet gerçek Python işlevlerini
(`web_review.remote_*`, `sweep_remote`, `ask_remote_choice`, `export_findings`/`_export_remote`, `remote_verify`, `web_steward._remote_denied` ve `RemoteReviewDriver`)
yamalı sahiplik/soru deposu/uzak host ile koşturur; karşılaştırılan: dönüşler, uzak çağrılar (yol+gövde+zaman aşımı), olaylar, tanılama, soru deposu çağrıları, uzak dosya
modeli, `findings.json`, sanal saat. Belgelenen farklar/sınırlar: (a) `open_remote` (RemoteRuns) için Python'da işlev YOK; golden'daki tanım kehanet değil belirtim
(gerçek `_remote_rows`/`_remote_named_rows` ile): bayat/önbelleksiz host SAYILMAZ (yetim oturumu `sweep_remote` kapatır), aynı adlı birden çok çalışan satır açık sayılır;
(b) depo/kilit okunamaz ya da maskeleme Python ile kanıtlanamazsa `export_findings` `ExportFlow::Python` döner (hiçbir şey yazılmadı; uzak yazım olduysa yeniden koşu
idempotent), Python o durumda istisna fırlatır ya da maskeleyip yazar; (c) Python'un `_REMOTE_FN` istisnaları (sürücü fabrikası/`sweep()` fırlatırsa `continue`) Rust'ta yok
(sürücü hata dönmez); (d) `sweep_remote` çalışan işleri YALNIZ bağlı `Runner`ın `SlotTable`/iş tablosundan görür: Python `_ACTIVE`/`_JOBS` süreç geneli (tüm kimlikler),
reviewer kimliği başına bir `Runner` kurulursa başka kimliğin aynı uzak projedeki işi görünmez (bkz. bağlama listesi 8); (e) `running_keys()` yuva kilidi DIŞINDA okunur
(iş kaydı yalnız yuva tutarken var olur: yarış yok); (f) `http_remote_verify` arka plan iş parçacığını `take_handles()`ta saklar (Python `_SELF_VERIFY` kaydı `Runner.sv`de);
(g) vektörlenmeyenler: `ownership()`/`load_projects` istisnası (port bunu `{}`/`None` yapar), `notify` istisnası (Rust portu hata dönmez; Python'un yutması vektörlendi),
`export` sırasında eşzamanlı `findings.json` değişimi.

**copsdev bağlama listesi (D9 bitince; şimdi koda bağlanacak parçalar eksik, sıra kalıbı):**

1. **Rota:** `/api/steward/review/` ÖNEKİNİN koşucu uçları (`review/run|cancel|verify|pool` POST, `review/state|live|chat|runs` GET) VE reviewer tick'i AYNI
   süreçte olmalı (`_JOBS`, `_ACTIVE`, `_SELF_VERIFY` bellek durumu süreç içi; kısmi taşıma iptali kırar, risk 10). Etkinleştirme dosyaları C6c kalıbıyla `front_*`
   (anahtar KAPALI varsayılan).
2. **`RemoteOps` (kimlik başına BİR tane) ve adaptörler:** `RemoteOps::new(Arc<dyn RemoteOwnership>, Arc<dyn RemoteQuestions>, Arc<dyn RemoteReviewIo>, Arc<Runner>)` (+ `with_wired(false)` yalnız
   Python `_REMOTE_FN is None` taklidi, `with_background(false)` yalnız test). copsdev'in yazacağı ince adaptörler (hepsi tek satır delege):
   `HttpHost::remote_denied` -> `ops.http_remote_denied(project, rhost)`; `HttpHost::remote_verify` -> `ops.http_remote_verify(sid, project, rhost, rows)` (arka plan iş parçacıkları
   `ops.take_handles()`); `HttpHost::remote_block_reason` -> `ops.remote_block_reason(project, None)`; `TickHost::{remote_host, remote_ready, remote_choice, local_owned_names,
   ask_remote_choice, sweep_remote}` -> `ops.remote_host(p, None)`, `ops.remote_ready(p, None)`, `ops.remote_projects(None).get(n)` (`review_where`, `local_path`),
   `ops.local_owned_names(None)`, `ops.ask_remote_choice(lang, now, None)`, `ops.sweep_remote(now, None)`; `ReviewSettings::is_remote/remote_driver` -> `ops.is_remote(p)` /
   `ops.remote_driver(p)` (`is_remote` doğru + sürücü yok = `deferred`; `RemoteOps` ikisini tutarlı tutar); `guards::open_runs(Some(&runner), &store, &ops)` (`RemoteRuns`).
   `review/export` HTTP rotası: `cops-ep-steward` uzak projede `None` döner; copsdev rotası ÖNCE `ops.export_findings(&store, &ExportCfg{sid,lang}, project, fname, now, by, states, only, note)`
   çağırır: `Done(j)` = yanıt, `Local` = `cops-ep-steward` yerel kolu, `Python` = istek Python'a (kind -> (fname, states, only, note) eşlemesi `ep-steward` `kind_of`ta).
3. **`RealReviewEnv::project_head`:** `git rev-parse` gerçek uygulayıcıya bağlanmalı (varsayılan `None`; geçmişteki `head` alanı için).
4. **`RealRemoteReviewIo`** (copsd, `cops-hosts` ASENKRON vekil): `post/get` = `web_hosts.proxy_action/proxy_get` ile aynı gövde ve zaman aşımı (`ProxyVerifyIo` ve sürücü sabitleri
   `fixtures/remote.json` `calls` ile sınanır); `status(host)` = poller önbelleği + `last_ok_at` (ağa GİTMEZ); `host_known` = `hosts.json`; `remote_actions(sid)` = `steward_config(sid).remote_actions`;
   `backing_off(host, now)` = `_HOST_HEALTH`; `remote_ref(host, name)` = `_remote_ref` (dünya + proje çözümü: kanca); `owner_of(project)` = `remote_projects()` sahibi (yoksa `default`);
   `log_event` = `sw.log_event(paths=<kimlik>)`; `diag` = `diag_log`; `sleep`/`now`/`clock` gerçek saat; tek `DeniedLog` süreç ömrü boyunca. `ReviewSettings::remote_driver(project)` her çağrıda
   (yoksa `None`) `Arc<RemoteReviewDriver::new(io, proje, host)>` döner; `ReviewSettings::is_remote` ile tutarlı olmalı (`is_remote` doğru + sürücü yok = `deferred`).
5. **Etkinleştirme dosyaları:** C6c'deki `front_*` kalıbı; uzak kol için ayrı anahtar önerilir (`front_review_remote`), yerel koşu açıkken uzak kapalı kalabilsin.
6. **Geri dönüş:** `force_proxy` YALNIZ `guards::open_runs(runner, store, &RemoteRuns)` boşken (açık koşu, `verify_sent`, `running` çift, uzak `rvw_<proje>` yok);
   `RemoteRuns` uygulaması `RemoteOps::open_remote` (yalnız poller önbelleğindeki TAZE host satırlarına bakar; bayat host sayılmaz). Servis restart'ı süren self/uzak doğrulamayı öldürür (`recover_self_verify`).
7. **Port uygulamaları (copsdev):** `RemoteOwnership` (`index()` = `web_review.ownership()` [`sw.ownership_index(steward_ids())`, hata = boş indeks], `project(sid, ad)` =
   `sw.load_projects(sid).get(ad)` [hata/yok = `None`], `lang(sid)` = `steward_config(sid).lang`) ve `RemoteQuestions` (`load(sid)` = `sw.load_questions(paths_for(sid))` TÜM kaynaklar,
   `add(sid, proje, metin, seçenekler)` = `sw.add_question(.., source="reviewer-where", options=.., paths=paths_for(sid))`, `mark_asked` = `upsert_project(.., review_where="ask")`,
   `notify` = `set_notifier` bildiricisi, bağlı değilse hiçbir şey). `RemoteReviewIo::owner_of` = `remote::owner_of(&*ownership, proje)` (gerçek uygulayıcı bunu çağırsın:
   `remote_projects().get(proje)[0]`, yoksa `default`). Soru metni/seçenekleri Rust'ta (`ops::ask_text`, `ASK_OPTIONS`; Python ile bire bir vektörlendi).
8. **Süreç geneli yuva/iş tablosu:** Python `_ACTIVE`/`_JOBS`/`_SWEEPING`/`_REVIEW_LOCK` TÜM reviewer kimlikleri için ortak; Rust'ta her `Runner`ın kendi `SlotTable`ı var. Aynı uzak proje iki
   reviewer kimliğinin havuzundaysa `sweep_remote` (ve yuva çakışması) yalnız kendi `Runner`ını görür: ya kimlikler arası TEK `SlotTable`/`Runner` paylaşılmalı ya da copsdev süpürmeyi
   tüm `Runner`ların `busy_keys()` birleşimiyle denetlemeli (`begin_sweep_if_idle(proje, &tüm_çalışanlar)` hazır). Tek reviewer kimliği (canlıda `reviewer`) için sorun yok.
9. **Sızıntı denetimi:** `calls` ve olaylarda anahtar yok (`fixture_has_enough_vectors_and_no_secret`, `remote_run_never_carries_a_key_or_a_local_process`); `RealRemoteReviewIo` günlüğü gövde
   yazmamalı (istem metni yalnız `term/input` gövdesinde).

Durum (eski, D1-D9 öncesi): PLAN, kod yok. Taban `rs/prov` `4c84a22a`; satır numaraları bu tabandaki `py/claudeops/commands/web_review.py` (3812 satır),
`py/claudeops/commands/web_steward.py`, `py/claudeops/review_remote.py` (99), `review_remote_run.py` (135), `review_store.py` (358),
`evren_scale.py` (131). Kapsam notu `docs/rs-c9-review-runner-scope.md` (satırları `3df0afff` tabanlı: `RemoteReviewDriver` artık 9244,
`POST_PATHS` 9455-9465). Plan: `../claudeops/docs/rust-wave3-plan.md` C9 (satır 249-256), sıra tablosu "5 | C9 | 6-10 gün | C5b, C6c".

Kurallar (C6c ile aynı): anahtar KAPALI, canlı yok, copsd bağı yok, Python'a özellik yok. Her dilim bağsız: saf çekirdek + gerçek
uygulayıcı (`Real*`) + Python kehanetli parite (`parity/*_golden.py` -> `fixtures/*.json` -> `tests/*_parity.rs`) ya da gerçek süreçli
kuru koşu (`tests/dry_run.rs`). Bağlama, rota ve etkinleştirme dosyası copsdev'de.

## 0. Önceden yapılmış C9 parçaları (rsstew, `cops-ep-steward`; bu planda YENİDEN YAPILMAZ)

| Parça | Rust yeri | Belge |
|---|---|---|
| GET `review/findings`, `review/models` | `cops-ep-steward/src/review.rs` | `docs/rs-ep-steward.md` §1 |
| GET `review/file`, `review/io` (`read_review_file` 2626, `read_io` 719, `_read_io_file` 683) | `src/reviewfiles.rs` | §1 |
| POST `review/finding`, `review/bulk`, `review/lesson` (C4, D sınıfı) | `src/post.rs` `D_PATHS` | §16-19 |
| POST `review/pool` yalnız `add|enable|focus|unfocus` | `post::handle_plus` | §22 (C9 ilk dilim) |
| POST `review/where` (`set_where` 2667, `remote_where_rows` 2657) | `post::handle_plus` | §24 (C9 ikinci dilim) |
| POST `review/export` YEREL kol (`export_findings` 3709, `_export_write_path` 3689) | `src/post/export.rs`, `src/exportio.rs` | §28-29 (C9 üçüncü dilim) |
| Ders dosyası okuma/yazma (`steward_lessons`) | `cops-steward-core/src/lessons.rs` | C8a |

Kalan (bu plan): koşucu (süreç başlatma/izleme/iptal/sahiplenme), yuvalar + `evren_scale`, tick ve yan işleri, `review/run|cancel|verify`,
`review/pool` `disable|remove|only` + uzak proje, GET `review/state|live|chat|runs`, `review/export` UZAK kolu, self/uzak doğrulama,
saklama (`store_reports`/`store_commit`), `RemoteReviewDriver`. GET `review/lessons` C8'in (`steward_lessons` + tüm kimliklerin `state`i).

## 1. Kabul ölçütü (kapsam notundan, aynen)

- Koşu sözleşmesi kuru koşusu: sahte ucli/agy/codex/`claude -p` ikilileriyle her mod için başlatma, kalp atışı, çıktı izleme, rapor
  ayrıştırma, `findings` geçişleri, iptal, restart sahiplenmesi; Python'la çağrı günlüğü ve yazılan belgeler bayt bayt (files/dual/db).
- Dışa aktarım: geçici git deposunda `TODO.md`/`TOBEDECIDED.md` yazımı Python'la aynı (yerel kol §28'de VAR); uzak kol sahte `files/write` ile.
- Canlı: bir reviewer kimliği 7 gün temiz; geri dönüş `/api/steward/review/` önekinde force_proxy (yalnız açık koşu yokken).

## 2. Python envanteri

Sütunlar: **Tür** S = saf (girdi -> çıktı), D = deterministik dosya G/Ç, G = gerçek G/Ç (süreç/ağ/git/thread). **Çekirdek** = `cops-review-core`
(ya da başka crate) karşılığı. **Dış** = bağımlılık. **Yazar** = dokunduğu durum. **Kehanet** = parite için Python nasıl koşturulur.

Ortak kehanet kalıbı (aşağıda "K-iz"): `python3 -I` betiği, `env.isolate()` (geçici `HOME`, `CLAUDEOPS_DIR`, `TZ=UTC`, `PYTHONHASHSEED=0`),
`time.time`/`sw.time` yamalı, ağ kapalı (`socket.socket` yaması, parite ağ dersi), `PATH` başında sahte ikili dizini. Sahte ikili
(`claude`, `codex`, `copilot`, `ucli`, `agy`, `bwrap`, `git`) = kabuk betiği: argv'yi + seçili ortam ADLARINI (değer değil; yalnız
`UCLI_API_KEY` için "var/yok" ve uzunluk) `calls.jsonl`e ekler, senaryo dosyasındaki stdout/stderr/çıkış kodunu basar, isteğe göre
uyur/sinyal bekler. Çıktı: çağrı günlüğü + `review_history.json`, `findings.json`, `reviews/**` (rapor, `.io.jsonl`, `.usage.jsonl`,
hata günlüğü), `steward/log` satırları; zaman/pid/yol normalize (`@ROOT@`, `@PID@`). Kip: files|dual|db (C4 kalıbı).

### Grup 1: argv kurucuları ve ortam

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `claude_argv` 245 | S | YOK (`targets::FORBIDDEN_PATHS` var) | yok | yok | doğrudan çağrı, model/effort/json_out/prompt (boşluk, `-` ile başlayan) |
| `codex_argv` 262 | S | YOK | yok | yok | doğrudan çağrı |
| `copilot_argv` 281 + `COPILOT_*` 272-278 | S | YOK | yok | yok | doğrudan çağrı + sabit eşitliği |
| `evren_argv` 295 | S | `cops-providers::oneshot::build_chat_argv` (52) | yok | yok | doğrudan çağrı; `ucli_client.build_chat_argv` ile aynı çıktı |
| ucli bütçe bayrakları (`run_job` 1526-1598 içinde, satır içi) | S (bayrak desteği kancalı) | YOK; çıkarılmalı: `ucli_budget(cfg, supports, rpath, target, lang)` | `binary_supports_flag` (alt süreç `--help`), `reasoning_effort_for` (`cops-providers::ucli` 255) | yok | `run_job(popen=yakalayıcı)` dönen `argv` + `env` adları; `supports_flag` yaması ile her bayrak alt kümesi |
| `effective_wall_secs` 88 | S | YOK | yok | yok | tablo (0, negatif, kısa/uzun zaman aşımı) |
| `agy_argv` 386 | S (sağlayıcı kancalı) | `cops-providers::agy::model_effort_levels` (112), `provider::resolve_effort` (248) | agy model listesi | yok | doğrudan çağrı, sahte sağlayıcı |
| `bwrap_jail` 376 | S | YOK | yok | yok | doğrudan çağrı |
| `clean_env` 210 | S (ortam girdisi) | YOK | `os.environ` | yok | sabit ortam sözlüğü ile |
| `_api_key` 217, `_anthropic_review_key` 229, `_evren_key` 125 | G (dosya, ayar) | YOK | `settings.byok.ucli`, `ucli_key_file`, `~/.claude/claudeops/anthropic_review_key` | yok | geçici HOME'da dosya var/yok/boş; ANAHTAR değeri çıktıya girmez |
| `agy_home` 328, `_copy_private` 309, `agy_shared_env` 347, `_prune_agy_tmp` 358 | D | `agy::agy_settings` (31), `agy::agy_allow_list` (9) | dosya (0600, `O_EXCL|O_NOFOLLOW`), mtime | `<kök>/agy_home[_n]/` | geçici HOME; ağaç listesi + izinler + `settings.json` bayt |
| `_ensure_claude_trust` 44, `_uniq_tmp` 70 | D | YOK | `.claude.json` | `<kök>/claude_cfg/.claude.json` | geçici dizin, bayt |
| `verify_argv` 2950, `verify_provider` 2924, `verify_model` 2929, `verify_agy_slot` 2917 | S | YOK | yok | yok | doğrudan çağrı, 4 sağlayıcı |
| `_agy_log_names` 401, `_first_new_agy_log` 408 | D | `agy::agy_label_ok` (57) | mtime | yok | geçici günlük dizini |

### Grup 2: yuvalar, `_slots_for`, `evren_scale`, `--usage-log`

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `_take_slot` 167, `_release_slot` 194, `active_slots` 199 | S (bellek `_ACTIVE` 110, `_SWEEPING` 111, `_SLOT_LOCK` 109) | `targets::parse_slots` (159) | yok | bellek | olay dizisi betiği (al/bırak/süpür), her adımda `_ACTIVE` dökümü |
| `_slots_for` 130 | S + ağ kancası | `parse_slots` | `evren_scale.snapshot` (ağ `GET /v1/quota`) | `evren_scale` bellek | `snapshot` yaması ile |
| `_evren_model_slug` 147, `_key_mode` 2438, `busy_keys` 2442, `running_keys` 2142 | S | YOK | bellek `_JOBS` | yok | doğrudan |
| `evren_scale.model_cap` 31, `compute_slots` 92, `_level` 85, `note_capacity_error` 67, `note_if_capacity` 77, `view` 117 | S (saat + bellek) | YOK | saat | bellek geri çekilme düzeyi | saat yamalı dizi betiği |
| `evren_scale.fetch_quota` 36, `snapshot` 48 | G (ağ, 15 sn, 60 sn önbellek) | YOK | Evren `/v1/quota`, anahtar | önbellek | sahte `opener` (yanıt JSON / hata / zaman aşımı) |
| `_evren_quota_view` 154 | S | YOK | yukarıdakiler | yok | `review_state` içinden |
| `--usage-log` / `--status-path` / `--partial-file` bayrakları (1569-1585) | S | `paths::{partial_path,draft_path}`, `usage.rs` (okuma) | bayrak desteği | `<ts>.usage.jsonl` ucli yazar | grup 1 bütçe vektörleri içinde |

### Grup 3: `run_job`, `_execute`, `IoLog`, izleme, kalp atışı, pompa, sahiplenme

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `run_job` 1489-1669 | G (thread başlatır) | `prompts::build_review_prompt`, `paths::{review_path,effort_for,draft_prompt_suffix}`, `targets::claude_is_subscription`, `store::update_pair` | kilit `_REVIEW_LOCK` 104, yuva, `remote_driver`, ikili çözümü (`resolved_binary`), anahtar | `review_history.json` (`running`, `io_file`, `head`), bellek `_JOBS` | K-iz; dönen `{ok,key,file,argv}` + belgeler; hata kolları (anahtar yok, bilinmeyen mod, agy model yok, uzak + evren dışı) |
| `_execute` 1111-1380 | G (süreç, thread x4) | `redact::redact_secrets`, `report::{report_bodyless,report_incomplete}`, `limits::*`, `targets::{is_capacity_error,capacity_retry_seconds}`, `parse::parse_findings`, `store::{update_pair,set_block,add_findings}`, `agy::agy_label_ok` | `popen` (`/bin/sh -c _DETACH_SH` 1037, `start_new_session`), `os.read`, dosya izleme, saat, `copilot_quota_info` (2237, `usage_state`), `evren_scale.note_if_capacity` | rapor `.md`, `.io.jsonl`, `.usage.jsonl` (claude/codex), hata günlüğü, ders (`_write_lesson` 1459), `review_history.json` (son alanlar, blok), `findings.json` | K-iz; sahte ikili senaryoları (aşağıda D4) |
| `_execute` iç işlevleri: `_beat` 1168 (`review-hb-<key>`, `HEARTBEAT_SECONDS` 101), `_pump` 1178 (`review-pump-*`), `_follow` 1202 (`review-follow-*`) | G (thread) | YOK | dosya/boru | `.io.jsonl` | kuru koşu; `HEARTBEAT_SECONDS` küçültülür, kalp satırları sayıca normalize |
| `_execute` sonuç kararı 1264-1366 (durum, hata metni, blok, kapasite geri çekilmesi, ders, agy etiket) | S (çıkarılabilir) | parçaları `limits`, `targets`, `report` | yok (saat girdi) | (karar nesnesi) | `_execute`i sahte süreçle koşup `update_pair` / `set_block` / `_write_lesson` çağrı günlüğü; ya da kararı Python'da ayrı işlev gibi saran golden (Python değişmez, yama ile yakalanır) |
| `IoLog` 497-681 (`event` 527, `_trim` 548, `out` 567, `_delta` 587, `feed_err` 622, `_plain` 646, `_line` 664, `close` 672, `learned` 603, `streamed_*` 608/614) | D | YOK | saat | `<rapor>.io.jsonl` (50 MiB kırpma 486-488) | sabit saatle olay dizisi; dosya bayt + `learned()` |
| `io_path_for` 493, `stream_paths` 1040, `_read_text` 1094, `_remove_streams` 1102 | S/D | YOK | yok | yok | doğrudan |
| `_claude_result` 896, `claude_usage_event` 907, `codex_usage_event` 933, `_extract_text` 942, `_partial_turn_text` 972 | S | YOK (`usage.rs` yalnız okuyucu) | yok | yok | doğrudan, örnek stdout/stderr gövdeleri |
| `_recover_partial` 984, `_recover_draft` 1382, `_recover_findings` 1415, `_write_error_log` 1007, `_write_report` 1023, `_tail` 1027 | D | `paths::{draft_path,partial_path,error_path}`, `redact` | dosya | rapor/hata günlüğü | geçici dizin |
| `_error_text` 1448, `_provider_failure` 1454, `_PROVIDER_FAILURE_RE` 1437, `_UCLI_CAPACITY_NOTICE_RE` 1445, `_REPORT_HEAD_RE` 968 | S | YOK | yok | yok | doğrudan |
| `_write_lesson` 1459 | D | `cops-steward-core::lessons` | `ucli-lessons.md` | ders dosyası | kuru koşu içinde |
| `_proc_stat` 1045, `proc_start` 1055, `_read_rc` 1059, `AdoptedProc` 1067-1092 | G (`/proc/<pid>/stat`) | YOK (`cops-procscan` benzeri okuyucu var) | `/proc` | yok | gerçek alt süreç (test kendi çocuğu), sahte `proc_root` |
| `_pid_tree` 798 | G (`/proc`) | YOK | `/proc` | yok | test kendi çocuk ağacı |

### Grup 4: `_killpg` ve iptal

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `_killpg` 429 | G (sinyal, YALNIZ kendi grubu; `abort` varsa uzak) | YOK | `os.killpg` | yok | kuru koşu: sahte ikili SIGTERM'i günlüğe yazar |
| `_terminate` 444 (`KILL_GRACE_SECONDS` 76) | G | YOK | sinyal + bekleme | yok | SIGTERM'i yok sayan sahte ikili -> SIGKILL |
| `cancel_job` 456, `cancel_key` 461 (`_late` Timer 471) | G | YOK | bellek `_JOBS` | `job.cancelled` | süreç öncesi iptal + süreç sırasında iptal; sonuçta `partial|error` + `cancelled` |
| `cancel_all` 2147, `cancel_action` 2817 | G | YOK | `_JOBS` | yok | HTTP yüzeyi vektörleri (D8) |

### Grup 5: tick, yuvalı tur, anthropic süzgeci, birikim

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `review_tick` 2261-2398 | G (orkestrasyon) | `planner::{pool_sync,pool_enabled,next_review,window_seconds}`, `targets::claude_is_subscription` | yan işler (grup 7, 8), `_RECOVERED` 1837, `quota_blocking` (C8 kota bekçisi), `self_verify_running` | `review_history.json`, `review_pool.json`, günlük | yan işler yamalı (her biri çağrı günlüğüne), `start_job` yamalı: dönen `actions` dizisi + belgeler |
| `_tick_slots` 2493-2541 | S (kancalı) | `planner::next_review` | `busy_keys`, `_ready_project`, `start_job` | yok | aynı; yuva senaryoları |
| `anthropic_excluded` 2449, `anthropic_trial_complete` 2455, `anthropic_filter` 2463 | S | `planner::pool_enabled`, `planner::pairs` | yok | yok | doğrudan |
| `anthropic_budget_block` 2475 | D | `report::anthropic_spend` (575) | `reviews/**/*.usage.jsonl` | günlük | geçici `reviews/` ağacı |
| `review_backlog` 1858 (`_BACKLOG_CACHE` 1855, TTL 600), `_backlog_skip` 1878 | D | `planner::{open_review_lines,backlogged_projects}` | proje `TODO.md`/`TOBEDECIDED.md`/`RTODO.md`/`RTBD.md` | önbellek | geçici proje dizinleri |
| `_ready_project` 2413, `review_cwd` 1882, `project_cwd` 1840, `prepare_project` 1950, `_log_copy_fail` 1900 (`_COPY_FAIL` 1887) | G | `cops-ep-steward::projdir::project_cwd` (VAR) | süreç taraması, git (`review_remote.prepare_copy`) | günlük | geçici git depoları |
| `_head_of` 2409, `project_head` 2129 | G (git) | YOK | `git rev-parse` | yok | geçici git deposu |
| `refresh_agy_blocks` 2200, `fetch_agy_usage` 2185 | G (agy `/usage` alt süreci) | `limits::{parse_agy_usage,reconcile_agy_blocks}` | sahte agy | `review_history.json` blokları | sahte agy çıktısı |
| `refresh_copilot_blocks` 2218, `copilot_quota_info` 2237, `_copilot_quota_view` 2245 | G (copilot `usage_state` dosyası) | `limits::{parse_copilot_entries,reconcile_copilot_blocks}` | copilot durum dosyası | blok | geçici dosya |
| `sync_pool` 2157, `current_targets` 2118, `available_models` 2101 | G (model listeleri, sağlayıcı) | `planner::pool_sync`, `targets::targets_from_config`, `claude_catalog_from` | `claude_models` belgesi, ucli/agy model listeleri | `review_pool.json` | sağlayıcı listeleri yamalı |
| `review_disable` 2169, `start_job` 2176 | G | YOK | `cancel_all`, `run_job` | yok | tick vektörleri içinde |
| `_quota_blocking` 2401 | G (C8 kota) | YOK | `web_steward.quota_blocking` | yok | yamalı bayrak |

### Grup 6: HTTP yüzeyi (`web_steward` + `web_review`)

GET (`web_steward._GET_PATHS` 8713, dağıtım 8731-8752), POST (`POST_PATHS` 9455-9465):

| Uç | İşleyici (satır) | `web_review` | Durum |
|---|---|---|---|
| GET `review/state` | `http_review_state` 8938 | `review_state` 2578 (+ `_slot_rows` 2547, `_ext_status` 2556, `_finite_only` 2561, `_evren_quota_view`, `_copilot_quota_view`) | KALAN, bellek `_JOBS`/`_ACTIVE` ister |
| GET `review/live` | `http_review_live` 8948 | `read_live` 874 | KALAN |
| GET `review/chat` | `http_review_chat` 8966 | `read_chat` 778, `io_to_messages` 747 | KALAN |
| GET `review/runs` | `http_review_runs` 8953 (kimliksiz, tüm reviewer'lar) | `review_runs` 829, `_pid_tree` 798 | KALAN |
| GET `review/file`, `review/io`, `review/findings`, `review/models` | 8943, 8971, 8976, 9182 | | VAR (§0) |
| GET `review/lessons` | 8981 | | C8 |
| POST `review/run` | `http_review_run` 9035 (`_human_only`, `_reviewer_cfg`) | `manual_run` 2749 | KALAN |
| POST `review/cancel` | `http_review_cancel` 9048 | `cancel_action` 2817 | KALAN |
| POST `review/verify` | `http_review_verify` 9089 | `verify_candidates` 3497, `self_verify` 3029, `remote_verify` 3208; oturum kolu `http_directive` (C8) + `rv.mark_verify_sent` | KALAN (self + uzak); oturum kolu C8'e dek Python |
| POST `review/pool` | `http_review_pool` 9015 | `pool_action` 2691 | `disable|remove|only` + uzak proje KALAN |
| POST `review/where` | 9028 | `set_where` 2667 | VAR |
| POST `review/export` | `http_review_export` 9226 | yerel `export_findings` VAR; uzak `_export_remote` 3612 | uzak KALAN |
| POST `review/finding|bulk|lesson|exclude` | 9172, 9211, 8996, 9192 | `decide` 3514, `bulk_decide` 3257 | VAR (C4) / `exclude` A sınıfı ayar |
| (döngü) `auto_review_verify` | `web_steward` 9146 | oturum kolu `http_review_verify` | C8 (self kipinde `self_verify`e iner) |

Kehanet: C4/D+ kalıbı, gerçek `web_steward.http_post` / GET dağıtımı (`cops-ep-steward/tests/post_d.rs`, `tests/review_export.rs`):
yanıt + belgeler + günlük bayt bayt, 3 kip. Bellek durumu (`_JOBS`, `_ACTIVE`) gerektiren vektörlerde Python tarafına önce sahte iş
eklenir (`wr._JOBS[key] = wr._Job(key)`, `wr._ACTIVE[key] = (mod, n)`), Rust tarafına `RunnerState` aynı içerikle verilir.

### Grup 7: doğrulama, kararlar, otomatik onay

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `self_verify` 3029, `_self_verify_run` 2983 (`review-self-verify`), `_SELF_VERIFY` 2881-2883, `self_verify_running` 2886, `verify_busy` 2941 | G (`claude -p` Sonnet, 900 sn, thread) | `flow::{build_self_verify_prompt,apply_verdicts,text_hash}`, `parse::scan_verdicts`, `store::mark_verify_sent` | sahte `claude`/`codex`/`ucli`/`agy` | `findings.json` (`verify_sent` -> karar), günlük | K-iz; sahte doğrulayıcı `STEWARD-REVIEW-VERDICT:` satırları basar |
| `_self_verify_fail` 2896 | D | `store` | yok | `findings.json` (deneme sayacı, `SELF_VERIFY_MAX_TRIES` 2880) | zaman aşımı/çıkış hatası senaryosu |
| `recover_self_verify` 3072 | D | `flow` | yok | `verify_sent` (self/remote) -> `new` | açılış senaryosu |
| `process_verdicts` 2835, `set_verdict_reader` 2830 | D + kanca | `flow::{requeue_stale_verify,apply_verdicts}`, `parse::scan_verdicts` | okuyucu (`_review_verdict_reader` 9081: sahibin oturumunun son asistan metni = C8 görünüm toplayıcı) | `findings.json`, günlük | okuyucu yamalı (sabit metin) |
| `auto_approve` 3291 (`AUTO_APPROVE_*` 3284-3285, `_HELD_SENSITIVE_NOTIFIED` 3288) | D | `store::decide_finding` | bildirici (`set_notifier` 1894) | `findings.json`, günlük | bildirici yamalı |
| `before_tbd` 3331 | D | `export` | proje TBD dosyası | proje dosyası, `findings.json` | geçici git deposu |
| `bulk_decide` 3257, `decide` 3514 | D | `store::decide_finding` | yok | `findings.json` | VAR (C4) |
| `RemoteVerifyIO` 3096-3130, `_remote_project_sessions` 3133, `_remote_verify_run` 3139 (`REMOTE_VERIFY_*` 3089-3093), `remote_verify` 3208 | G (uzak panel, thread, 2400 sn) | `flow` | `web_hosts.proxy_get/proxy_action`: `/api/start`, `/api/term/input`, `/api/term/chat`, `/api/stop` | `findings.json` | sahte uzak (`proxy_*` yaması, çağrı günlüğü), `sleep` yamalı |

### Grup 8: saklama ve dışa aktarım

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `store_reports` 3447, `_copy_masked` 3438 (`_STORE_TS` 3376, `STORE_SUFFIXES` 3377, `_STORE_DENIED` 3435) | D | `redact` | `review_store.dest_guard` (git görünürlük) | depo kökü kopyaları, Fable dizini (`write_fable_index` 341) | geçici depo + sahte `git`/`gh` |
| `store_commit` 3380 | G (git commit + push) | YOK | `review_store.commit_reviews` 158, `_push_pending` 257, `repo_visibility` 57, `remote_visibility` 40, `gitdir_visibility` 89 | depo git geçmişi, durum dosyası (`tmp` yazımı), bildirim | gerçek geçici git deposu + sahte uzak (bare repo), `run` yaması |
| `review_store.py` yardımcıları: `parse_remote` 18, `scan_text` 148, `is_fable_path` 284, `severity_counts` 289, `fable_reports` 296, `build_fable_index` 314 | S/D | YOK | yok | Fable dizin dosyası | doğrudan |
| `auto_export` 3572, `manual_export_needed` 3532, `export_sensitive` 3524, `_note_skipped_secret` 3549, `_redacted_row` 3600 | D | `export`, `redact` | yerel `export_findings` (VAR) | proje dosyaları, `findings.json` | `tests/review_export.rs` kalıbı |
| `_export_remote` 3612 | G (uzak `files/write`) | `export::appended_export` (290) | `RemoteReviewDriver.export_file` 9378 | uzak dosya, `findings.json` | sahte `_remote_post` |
| `export_findings` 3709, `_export_write_path` 3689 | D + git | | | | VAR (§0) |

### Grup 9: uzak sürücü ve `review_remote*.py`

| Python (satır) | Tür | Çekirdek | Dış | Yazar | Kehanet |
|---|---|---|---|---|---|
| `RemoteReviewDriver` `web_steward` 9244: `__init__` 9253, `_owner` 9258, `_rows` 9262, `_project_cwd_remote` 9265, `_ambiguous` 9274, `ready` 9280, `cwd` 9292, `_wait_closed` 9299, `start` 9302 (`/api/register`, `/api/start`, `/clear`), `send` 9341, `poll` 9352 (`/api/term/chat` mode=last), `read_rel` 9367, `export_file` 9378 (`/api/files/write` + bildirim `term/input`), `sweep` 9425, `stop` 9437 (`/api/stop`) | G (uzak panel) | YOK | `_remote_post` 567, `_remote.get`, host önbelleği | uzak oturum `rvw_<proje>` | sahte `_remote_post`/`get` (çağrı günlüğü + kalıp yanıtlar) |
| `RemoteReviewProc` `review_remote_run.py` 32 (`poll` 55, `wait` 58, `terminate` 63, `abort` 66, `_stop` 70, `_matches` 76, `communicate` 83), `_norm` 28 | G (sürücü üzerinden) | YOK | sürücü | yok | sahte sürücü (Python testleri `test_review_remote_run.py` 13 test kalıbı) |
| `remote_projects` 1972, `remote_host` 2002, `remote_driver` 2011, `set_remote_driver` 1996, `remote_ready` 2059, `remote_copy_path` 2069, `remote_block_reason` 2078, `local_owned_names` 2092, `ownership` 1963 | D | `cops-ep-steward::resolver::owners_hosts` (VAR) | sahiplik indeksi, hosts | yok | C4 kalıbı |
| `sweep_remote` 2023, `_sweep_remote_locked` 2036 (`SWEEP_EVERY_SECONDS` 2019, `_SWEPT_AT` 2020) | G | YOK | sürücü `sweep` | bellek | sahte sürücü |
| `ask_remote_choice` 1908 (`ASK_RETRY_SECONDS` 1891) | D + bildirim | YOK | `sw.add_question`, bildirici | soru deposu | C8 soru yazıcısı (`cops-steward-engine::storewrite` VAR) |
| `review_remote.ask_text` 22, `parse_answer` 55, `eligible` 97 | S | YOK | yok | yok | doğrudan |
| `review_remote.is_git_dir` 32, `find_local_copy` 36, `prepare_copy` 72 | G (git pull) | YOK | git | yerel kopya | geçici git deposu + bare uzak |

## 3. Rust'ta olan / olmayan özet

- **Olan:** tüm saf review çekirdeği (`cops-review-core`: planner, prompts, parse, flow, store, export, limits, usage, redact, agy, paths,
  report); `evren_argv` için `cops-providers::oneshot::build_chat_argv`; ucli bayrak desteği `cops-providers::ucli::supports_flag` (388) ve
  `reasoning_effort_for` (255); agy effort (`cops-providers::agy`, `provider.rs`); süreç koşucusu `cops-providers::real::process::run` (149,
  süreç grubu + zaman aşımı) ve `real::lock::FileLock`; dosya yazımı `cops-state::fsutil::atomic_write_{json,text}`; §0'daki uçlar;
  `projdir::live_scan`, `resolver::owners_hosts`; ders yazımı `cops-steward-core::lessons`; soru yazımı `cops-steward-engine` `StoreWriter`.
- **Olmayan:** grup 1 argv kurucularının hepsi (evren hariç), ucli bütçe bayrak kurucusu (Python'da satır içi), `effective_wall_secs`,
  yuva tablosu, `evren_scale` tümü, `IoLog`, kullanım olayı üreticileri (`claude_usage_event`, `codex_usage_event`), metin kurtarıcılar,
  `_execute` sonuç kararı, bağımsız süreç başlatıcı (`_DETACH_SH` + rc dosyası), `AdoptedProc`, kalp atışı/izleyici, iptal, tick,
  yan işler, `review_store.py` tümü, `RemoteReviewDriver`/`RemoteReviewProc`, `RemoteVerifyIO`.

## 4. Env/Host trait tasarımı (öneri)

C6c kalıbı: saf planlayıcı + dış dünyayı tek trait'te toplayan `Env` + gerçek `Real*` + testte `Fake`. Yeni crate önerisi
`rust/crates/cops-review-run` (koşucu, `cops-review-core` + `cops-providers` + `cops-state`a bağlı; `cops-steward-core`a BAĞLANMAZ,
C4 notu). HTTP planlayıcıları ayrı modül `cops-review-run::http` (copsd bağı copsdev'de, `cops-ep-steward` `StewardPostHook` gibi).

```text
trait ReviewEnv: Sync            // yerel dünya (Real: RealReviewEnv)
  now() -> f64; stamp() -> String
  settings() -> ReviewConfig + ham ayar (byok.ucli var/yok, review_* alanları)
  binary(cli) -> String                   // resolved_binary
  supports_flag(bin, flag) -> bool        // --help önbellekli (cops-providers::ucli::supports_flag)
  ucli_key() / anthropic_key() -> Option<ApiKey>   // ApiKey Debug basmaz (C6c dilim 4 kalıbı)
  spawn_detached(argv, cwd, env, out, err, rc) -> Result<Child>   // /bin/sh -c _DETACH_SH, setsid
  proc_start(pid) -> String; read_rc(path) -> Option<i32>
  killpg(pid, sig)                        // YALNIZ kendi grubumuz; pid<=1 no-op
  git(cwd, args, timeout) -> GitOut       // env_clear, güvenilir PATH (exportio.rs kalıbı)
  run_short(argv, timeout) -> Out         // agy /usage, copilot usage
  evren_quota(key) -> Option<Json>        // ağ; yoksa elle yuva
  diag(event, fields); notify(sid, text)  // log_event + ntfy (C8 yazıcısı)
trait RemoteReviewIo: Sync      // uzak panel (OrchEnv::proxy_get/proxy_action ile AYNI şekil; Real copsd'de)
  post(host, path, body, timeout) -> (Json, u16); get(host, path, params) -> (Json, u16)
  cached_rows(host) -> Option<Vec<Row>>
trait VerdictReader: Sync        // sahibin oturumunun son asistan metni (C8 görünüm toplayıcı); C8'e dek None = Python'a
struct RunnerState               // _JOBS, _ACTIVE, _SWEEPING, _SELF_VERIFY, _RESERVED, _RECOVERED, _BACKLOG_CACHE, _COPY_FAIL,
                                 // _SWEPT_AT, _HELD_SENSITIVE_NOTIFIED, _STORE_DENIED: hepsi Mutex arkasında, Sync
```

- **Sync dersi (RealOrchHost, `docs/rs-prov.md` SON DEVİR 5c):** koşu, kalp atışı, izleyici ve doğrulama iş parçacığına geçen her
  host nesnesi `Sync` olmalı. Alanlar `&(dyn Trait + Sync)` ya da `Arc<dyn Trait + Send + Sync>`; `Live` benzeri Sync olmayan yardımcı
  çağrı başına kurulur. Her dilime `fn _assert_sync<T: Sync>() {}` derleme testi konur (hata ancak üretim bağında görünüyordu).
- Thread modeli: Python 4 thread/koşu (`review-<key>`, `-hb-`, `-follow-{out,err}-` ya da `-pump-`). Rust: koşu başına tek
  `std::thread` + zamanlayıcı döngüsü (kalp atışı ve dosya izleme aynı döngüde, 0,2 sn adım) yeterli; çıktı dosyası bayt eşitliği
  kalp satırı SAYISINI normalize ederek karşılaştırılır.
- Kilit: Python `_REVIEW_LOCK` süreç içidir; Rust ile Python AYNI ANDA koşu başlatamaz kuralı rota düzeyinde (önek tek sürece) + veri
  düzeyinde `store` kilidi (`<kök>/.lock`, ZATEN ortak). Ek öneri: `<kimlik kökü>/review_run.lock` `flock` (C6c `/v1` kalıbı); TBD.

## 5. Dilim planı (9 dilim, sıralı, her biri tek commit, bağsız)

Her dilimde kapı: `cargo fmt -p`, `clippy -D warnings`, `cargo test -p cops-review-run` (+ değişen komşular), Python tarafına dokunulmaz.

### D1: argv kurucuları + ortam (saf)

- Kapsam: `claude_argv`, `codex_argv`, `copilot_argv` (+ sabitler), `evren_argv` (sarmal), `agy_argv`, `bwrap_jail`, `clean_env`,
  `effective_wall_secs`, `verify_argv`/`verify_provider`/`verify_model`/`verify_agy_slot`, ve `run_job` 1526-1598'den ÇIKARILAN
  `ucli_budget(cfg, supports, rpath, target, lang) -> (Vec<String>, prompt_suffix, create_dir)`.
- Parite: `parity/argv_golden.py` doğrudan çağrılar + `run_job(popen=yakalayıcı)` ile uçtan uca argv (her mod; ucli için bayrak destek
  alt kümeleri 2^n'den seçilmiş ~20 kombinasyon; anthropic/evren effort kapısı; `review_evren_script=read`; sıfır = kapalı değerler).
- Vektör: ~180. Anahtar sızıntı testi: `UCLI_API_KEY`/`ANTHROPIC_API_KEY` değeri argv'de YOK, yalnız ortamda (Python ile aynı).
- Risk: düşük. `supports_flag` Python'da `--help` önbelleği; Rust'ta kanca. `build_review_prompt` dil/mercek vektörleri `cops-review-core`ta zaten var.

- **D1 SONUÇ (15 Ara, rs-prov):** `rust/crates/cops-review-run` (`argv`, `job`, `verify`, `secret`), 408 Python kehanetli vektör (`parity/argv_golden.py` -> `fixtures/argv.json` -> `tests/argv_parity.rs`; `run_job` vektörleri `_execute` yakalayıcısıyla gerçek argv/ortam, 180 adet) + anahtar sızıntı + Sync + crc32/realpath testleri. `ucli_budget` Rust'ta saf işlev; ek olarak `plan_job_argv` (mod başına argv + ortam eki; agy HOME yolu hesaplanır, dizin/dosya KURULMAZ, D4'e kalır). Kancalar: `UcliProbe` (supports_flag + reasoning_effort), `AgyEffort`, `JobHost` (hepsi `Sync`). Bilinçli farklar: `verify_argv`/`run_job` anahtarı çözülmüş `Secret` olarak alır (dosya/ayar okuma D4); uzak (rdrv) kol ve `agy_home`/`_ensure_claude_trust` yan etkileri kapsam dışı; `verify_agy_slot` yalnız mutlak yol vektörlü (Python `realpath("")` süreç cwd'sine bağlı).

### D2: yuvalar + `evren_scale` (saf + ağ kancası)

- Kapsam: `SlotTable` (`_take_slot`, `_release_slot`, `active_slots`, `busy_keys`, `_key_mode`, `_evren_model_slug`, adopt yolundaki
  zorla yuva kaydı 1756), `_slots_for`, `evren_scale` tümü (`fetch_quota` ağ kancalı), `_evren_quota_view`.
- Parite: `parity/slots_golden.py` olay dizileri (al/bırak/süpür/adopt, tek iş kipi, mod 0, adil pay, aynı proje iki mod) + saat yamalı
  `evren_scale` dizileri (geri çekilme düzeyi, 60 sn önbellek, kota yok -> elle ayar).
- Vektör: ~120 (en az 6 claude vakası: `claude=0` yuvada claude koşusu reddi; `review_slots=""` tek iş kipi; belirtilmeyen claude = 1).
- Risk: düşük. Python `review_evren_autoscale` varsayılanı `steward.Config`te "on" (365), `getattr` yedeğinde "off": Rust `ReviewConfig`ten okur.

- **D2 SONUÇ (15 Ara, rs-prov):** `cops-review-run` `slots` (`SlotTable`: take/release/adopt/active_slots/busy_keys/sweep, `SlotConfig`, `slots_for`, `evren_model_slug`, `key_mode`) + `evren_scale` (`EvrenScale`: snapshot/compute_slots/note_*/view, `QuotaFetch` ağ kancası; saat `now` parametresi). 301 Python kehanetli vektör (`parity/slots_golden.py` -> `fixtures/slots.json` -> `tests/slots_parity.rs`; 56 doğrudan + 245 olay dizisi adımı, 17 claude vakası). BİLİNÇLİ FARK (Karar 1): `SlotTable::take` claude'u açık `claude=N` (N>0) yoksa `claude kapalı (0 yuva)` ile reddeder (tek iş kipi dahil); 6 vektör `deliberate_diff.rust` ile ayrı denetlenir, öteki hepsi Python ile bire bir. Notlar: `review_slots`/`review_evren_autoscale` `ReviewConfig`te yok, işlevler ham dize alır; `_JOBS` anahtarları `busy_keys(running)` parametresi; Python'daki `compute_slots` istisna yedeği (log + elle ayar) Rust'ta gereksiz (panik yok).

### D3: `IoLog` + çıktı metni yardımcıları + saf sonuç kararı

- Kapsam: `IoLog` (kırpma dahil), `io_path_for`, `stream_paths`, `_claude_result`, `claude_usage_event`, `codex_usage_event`,
  `_extract_text`, `_partial_turn_text`, `_recover_partial`, `_recover_draft`, `_recover_findings`, `_write_error_log`, `_write_report`,
  `_tail`, `_error_text`, `_provider_failure`, regex'ler; `_execute` 1264-1366 sonuç kararı saf işlev `outcome(Inputs) -> Outcome
  {fields, block: Option<(key, until, reason)>, retry_at, lesson, write_error_log, add_findings, usage_event}`.
- Parite: `parity/iolog_golden.py` (sabit saat olay dizileri -> `.io.jsonl` bayt + `learned()`), `parity/outcome_golden.py`: Python
  `_execute`i sahte `proc` nesnesiyle (iptal, zaman aşımı, jerr, rc, gövdesiz, eksik, günlük/aylık sınır, kota, kapasite, sağlayıcı
  hatası, agy etiket uyuşmazlığı) koşturup `update_pair`/`set_block`/`_write_lesson`/`add_findings` çağrılarını yakalar.
- Vektör: ~60 IoLog + ~90 sonuç.
- Risk: orta. `IoLog` 50 MiB kırpma vektörü büyük dosya ister (testte `max_bytes` küçültülür, Python kurucu parametresi var 504).
  `redact_secrets` + `learned()` birleşimi: `redaction_matches_python` korumasını kullan.

- **D3 SONUÇ (15 Ara, rs-prov):** `cops-review-run` `iolog` (`IoLog`: event/out/feed_err/close/streamed_*/kırpma, `&mut self`, `Send+Sync`), `text` (`io_path_for`, `stream_paths`, `claude_usage_event`, `codex_usage_event`, `extract_text`, `partial_turn_text`, `report_head`, `report_tail`, `tail`, `error_text`, `provider_failure`, `ucli_capacity_notices`, `recover_partial/draft/findings`, `write_error_log`, `write_report`, `derive_text` = `_execute` 1263-1285 kurtarma zinciri), `outcome` (`outcome(&OutcomeIn) -> Result<Outcome, PyException>`: durum/hata, `block`, `retry_at`, `label_seen`, `lesson` {None,Write,SkippedProvider}, `capacity_note`, `add_findings`, `usage`, `fields(error_file)` Python sözlük sırasıyla) ve `redact_guard` (`redaction_matches_python` kopyası; ep-steward tokio çeker, bağlanmadı). Parite: `parity/iolog_golden.py` -> `fixtures/iolog.json` (86 IoLog olay dizisi bayt bayt + 267 doğrudan metin yardımcısı vektörü; `ambiguous` 2 vektörde yalnız koruma false denetlenir) ve `parity/outcome_golden.py` -> `fixtures/outcome.json` (143 vektör, GERÇEK `_execute` sahte süreçle: `update_pair` alanları SIRALI, `set_block`, `add_findings`, `_write_lesson`/atlama, `note_if_capacity`, rapor, `.error.txt`, `.usage.jsonl`, kurtarılan dosyalar, `.io.jsonl` baytları; Rust testi akışı IoLog+`derive_text`+`outcome`+yazıcılarla yeniden kurar). Bilinçli farklar/notlar: (1) `outcome` tek `now` alır (Python birkaç `now()` çağırır, sabit saatte aynı); (2) `local_fmt` kancası (`outcome::local_minute` üretimde; testte UTC), mutlak "try again at" vektörü YOK (süreç saat dilimine bağlı); (3) `claude_usage_event` istisnaları (`float("abc")`, liste) `PyException` döner = Python `_execute` dış `except` kolu (`status=error`), ileti yalnız tür önekiyle denetlenir; (4) `Infinity` token sayısı Python'da OverflowError, Rust 0 sayar; (5) çok derin JSON (>512) Python RecursionError, Rust ayrıştırma hatası; (6) `IoLog` saat float döner (Python `round(int,3)` int olurdu); (7) `_beat/_pump/_follow` kalp atışı/izleme D4; `derive_text`/`outcome` yalnız bitişten sonrasını karar verir; (8) ders yazımı (`_write_lesson`) ve `add_findings` uygulaması `cops-steward-core`/depo gerektirdiğinden D4: `outcome` yalnız karar verir.

### D4: koşu yürütücüsü (`run_job` + `_execute` + iptal), gerçek süreçli kuru koşu

- Kapsam: `run_job` hazırlık kolları (yerel; uzak kol D9), `RealReviewEnv::spawn_detached` (`_DETACH_SH` birebir), kalp atışı, dosya
  izleme, zaman aşımı + `_terminate`, `cancel_key`/`cancel_job` (süreç öncesi ve sırası), `_killpg`, `_release_slot`, `update_pair`
  yazımları, `_write_lesson`, `.usage.jsonl` (claude/codex), agy izole HOME + bwrap kolu (bwrap yoksa izin listesi kolu).
- Kuru koşu: `tests/dry_run.rs` (C6c dilim 5-6 kalıbı): sahte ikililer GEÇİCİ dizinde, her mod x {başarılı rapor, BULGU YOK, rc!=0,
  zaman aşımı, iptal öncesi, iptal sırası, SIGTERM'i yok sayan, günlük sınırı, kapasite 429}; Python aynı senaryoyu K-iz ile koşar
  (`_no_real_review` koruması DIŞINDA, `python3 -I` betiği; detached yol için `popen is _default_popen` olmalı).
  Karşılaştırma: `calls.jsonl` (argv + ortam adları), `review_history.json`, `findings.json`, rapor, `.io.jsonl` (kalp satırı sayısı
  ve zaman normalize), hata günlüğü, ders dosyası; 3 kip.
- Vektör: ~6 mod x ~9 senaryo = ~50 kuru koşu.
- Risk: YÜKSEK (süreç, sinyal). Yalnız kendi süreç grubumuz öldürülür; testte `pkill` YOK; ETXTBSY (sahte ikili yazıp hemen çalıştırma)
  için yazım+`fsync`+kapat sonra çalıştır ve testleri serileştir; `/proc` fd bağlarını izleme (hafıza dersi).

- **D4 SONUÇ (15 Ara, rs-prov):** `cops-review-run` `env` (`ReviewSettings` = ayardan türeyen kancalar; `ReviewEnv: Send + Sync` = koşucunun tek kapısı; `RealReviewEnv`: `/bin/sh -c _DETACH_SH` birebir + `setsid` + `/proc/<pid>/stat` + `.rc` okuyucu + YALNIZ kendi grubumuza `killpg`, `pid <= 1` no-op; anahtar okuma `byok.ucli`/`ucli_key_file`/`anthropic_review_key` `Secret` olarak), `fsx` (agy izole HOME + `_copy_private`, `_ensure_claude_trust`, `_prune_agy_tmp`, agy günlük taraması, artımlı UTF-8, Python biçimli `OSError`), `lesson` (`_write_lesson` + `prune_lessons`, `cops-steward-core`a bağlanmadan), `runner` (`Runner`: `run_job` hazırlık kolları + koşu başına TEK `std::thread` + 0,2 sn adımlı döngü [kalp atışı, dosya izleme, çıkış, zaman aşımı, iptal], `cancel_key`, `_terminate`, D3 `outcome`un bağı, `set_block`/`add_findings`/`update_pair`/`.usage.jsonl`/ders/hata günlüğü, yuva + tek-iş kilidi bırakma) ve `sys` (TEK `unsafe`: `setsid` + `killpg`, `#[allow(clippy::disallowed_methods)]` gerekçeli). Kuru koşu: `parity/dryrun_golden.py` GERÇEK `run_job`/`_execute`i (bağımsız kip, `popen is _default_popen`) sahte ikililerle (`parity/fake_cli.py`: claude/codex/copilot/agy/ucli/bwrap adıyla kopya, PATH yalnız geçici `bin/`) koşturur -> `fixtures/dryrun.json`; `tests/dry_run.rs` aynı 71 senaryoyu gerçek Rust koşucusuyla koşturur (6 mod x {rapor, BULGU YOK, rc!=0, zaman aşımı, iptal öncesi, iptal sırası} + SIGTERM'i yok sayan, günlük/kullanım/kota/kapasite 429, gövdesiz rapor + ders, sağlayıcı hatası, taslak/partial/bulgu dosyası kurtarma, sır maskeleme, bayrak desteği yok, effort+lens, bilinmeyen mercek, kalp atışı, cwd yok, anahtar yok, claude api kimliği + güven dosyası, bozuk usage istisnası, agy izin kapalı/bwrap yok/bwrap kafesi/etiket uyuşmaz/model listede yok, tek-iş kilidi ve yuva kipi meşgul) ve çağrı günlüğü (argv + ortam ADLARI + anahtar UZUNLUĞU), `review_history.json`, `findings.json`, rapor/hata günlüğü/usage/ders/agy HOME/claude_cfg ağacı (izinlerle), `.io.jsonl`, `log_event` çağrıları, süreç sızıntısı eşitliğini denetler; anahtar değeri durum ağacında/çağrı günlüğünde/argv/Debug'ta aranır (YOK). `tests/runner_units.rs` 12 birim sınaması. Bilinçli farklar/kapsam dışı: (1) Karar 1: claude yuvası açık `claude=N` yoksa `claude kapalı (0 yuva)` ile reddedilir (senaryo Python'da koşar, Rust'ta `busy`; kuru koşuda diğer claude senaryoları `review_slots=claude=1` ile bire bir). (2) Tek döngü: Python'un iki akış iş parçacığı yarışı yüzünden stdout+stderr birlikte doluysa `.io.jsonl` olay SIRASI çoklu küme olarak, kalp atışı yalnız var/yok karşılaştırılır; tek akışta olay sırası bire bir. (3) Sonlandırma: Python yalnız `sh` sarmalayıcıyı bekler (SIGTERM'i yok sayan torun kalır); Rust SIGTERM'den `kill_grace` sonra grupta üye kaldıysa SIGKILL gönderir (sonuç kaydı aynı, süreç sızmaz). (4) Maskeleme koruması: istem, akış parçaları (önceki ~300 karakterle pencere), `.stdout/.stderr`, kurtarılan taslak/partial/bulgu dosyaları ve JSON çözülmüş cevap metni `redaction_matches_python`tan geçmezse (belirsiz Unicode) Rust sonucu YAZMAZ: kayıt `running` + `.stdout/.stderr/.rc` yerinde kalır (D5 `recover_on_start` ile Python sahiplenir), `review_left_to_python` olayı; istem belirsizse hiçbir şey başlamaz, `RunResult.deferred` döner. (5) Uzak proje (`is_remote`) D9'a dek `deferred` döner, durum belgesine dokunulmaz; eski boru yolu (sahte `popen`) YOK, yalnız bağımsız kip. (6) Git yok: `project_head` hep `None` (`head` null; Python kehanetinde `project_head` "" yamalı). (7) `ReviewSettings::log_event` varsayılanı `<kök>/log.jsonl`a yalın ekleme (dedup + DB aynası YOK; copsdev'de ep-steward `logwrite::log_event`e bağlanır); ders satırı saati `env.now()` (üretimde gerçek saat = Python). (8) Süreç açılamazsa iletiyi Python biçimine (`[Errno N] ...: '<cwd>'`) çevirir; dosya adı `cwd` mevcut değilse cwd, değilse `/bin/sh` varsayılır. (9) `Runner` yuva tablosu/Evren ölçekleyici/iş kaydı/tek-iş kilidini örnek başına tutar (Python modül globalleri); süreçler arası kilit yok (Karar 2). (10) `AdoptedProc`, `recover_on_start`, `_pump` (boru) D5/yok; `ReviewEnv::{proc_start, read_rc}` D5 için hazır. (11) `ReviewSettings` kancalarının gerçek bağı (ikili çözümü, `--help` bayrak önbelleği, `reasoning_effort_for`, uç nokta, agy model/effort, `LensRegistry`, `copilot_quota_info`, uzak sürücü, `ReviewStore` + `StateDocs` kipi) copsdev'de; canlı bağ YOK, anahtar KAPALI.

### D5: restart sahiplenmesi + self doğrulama

- Kapsam: `AdoptedProc` (`/proc/<pid>/stat` başlangıç saati eşleşmesi, `rc` dosyası), `_adoptable`, `_adopt`, `_mark_partial`,
  `_recover_restart_report`, `_recover_from_io`, `_report_tail`, `recover_on_start`; `self_verify`, `_self_verify_run`,
  `_self_verify_fail`, `self_verify_running`, `verify_busy`, `recover_self_verify`.
- Kuru koşu: (a) Python başlatır, Python süreci "ölür" (iş parçacığı bırakılır), Rust `recover_on_start` sahiplenir ve bitirir; (b) tersi;
  (c) süreç servis kapalıyken bitmiş (rc dosyası var); (d) pid yeniden kullanılmış (başlangıç saati farklı) -> `partial`; (e) eski boru
  yolu kaydı -> `partial` + taslak kurtarma. Self doğrulama: sahte `claude -p` karar satırları, zaman aşımı, deneme sayacı dolumu (`unclear`).
- Vektör: ~12 sahiplenme + ~15 doğrulama.
- Risk: YÜKSEK. Çapraz sahiplenme (Python başlattı, Rust sahiplendi) geçiş anının kendisi; kayıt alanları (`detached`, `proc_start`,
  `report`, `target`, `agy_log_dir`) iki yönde okunmalı. `claude -p` doğrulayıcı abonelikten gider: kuru koşuda YALNIZ sahte ikili.

- **D5 SONUÇ (15 Ara, rs-prov):** `cops-review-run` `adopt` (`AdoptedProc` [canlılık = pid + `/proc` başlangıç saati, zombi/`X` ölü; `.rc` yoksa `-15`; `/proc` kökü `ReviewEnv::proc_root` ile enjekte edilir], `adoptable`, `recover_from_io`, `recover_restart_report`), `Runner::recover_on_start` (+ `adopt`, `mark_partial`; `Recovered {partial, adopted, deferred, handles}`) ve D4 yürütücüsüyle TEK bitiş yolu (`run_with(adopt)`: süreç AÇILMAZ, dosyalar mevcut boyuttan izlenir, `IoLog` ekleme kipi, kalan süre, `sahiplenildi` satırı, `_remove_streams`), `selfverify` (`Runner::{self_verify, self_verify_run, self_verify_fail, self_verify_running, verify_busy, recover_self_verify}`; süreç `ReviewEnv::spawn_piped`, zaman aşımı `ReviewEnv::verify_timeout`, `SelfVerifyCfg`/`VerifyResult`; her şey `Sync`, `_assert_sync` testleri), `guards` (açık koşu bekçisi: `open_runs(Option<&Runner>, &ReviewStore, &dyn RemoteRuns) -> OpenRuns {jobs, self_verify, verify_sent, running_pairs, remote, unreadable}`, `is_empty()`/`describe()`; uzak `rvw_<proje>` kolu `RemoteRuns` kancası = D9; yalnız disk kipi `runner=None`; bozuk `review_history.json`/`findings.json` "açık" sayılır ve dosyaya dokunulmaz). Kayıt alanları (`detached`, `pid`, `proc_start`, `report`, `target`, `agy_log_dir`) İKİ yönde: Rust Python'un yazdığını sahiplenir (a) ve Rust'ın yazdığı başlangıç kaydı Python'unkiyle AYNI (b; Python o kaydı sahiplenir, kehanet = aynı kayıt). Python kehaneti: `parity/adopt_golden.py` -> `fixtures/adopt.json` (31 vektör: 13 SÜREÇLİ [Python `run_job` gerçek sahte süreci başlatır, izleyici iş parçacığı terk edilir (`Abandon` BaseException + izleyiciler başlatılmaz), sonra GERÇEK `recover_on_start`; canlı x6 mod, rc1, ucli akışı, zaman aşımı, SIGTERM yok sayan, servis kapalıyken bitti x2, sinyalle öldü, pid yeniden kullanıldı] + 18 EL YAPIMI [eski boru taslak/partial/sohbet kaydı/bulgu dosyası kurtarma, kurtarılacak yok, rapor korunur, `BULGU YOK` taslağı, stdout yok, bozuk hedef, `cfg=None`, meşgul anahtar, ölü pid + rc dosyası var/yok/bozuk, gövdesiz, iki çift karışık, belirsiz Unicode]) ile `tests/adopt.rs` (süreçli 13 vektör x 2 yön = 26 koşu + 18) ve `parity/verify_golden.py` -> `fixtures/verify.json` (28 vektör: GERÇEK `self_verify`/`recover_self_verify` sahte ikiliyle: karar satırları, eksik karar, rc!=0, zaman aşımı, ikili yok, deneme sayacı dolumu -> `unclear`, aynı model notu, bilinmeyen kimlik/uzun gerekçe/kod bloğu içi, İngilizce istem + effort, codex/evren/agy doğrulayıcı, anahtar yok, Evren meşgul, model yok, klasör yok, satır yok, tek canlı doğrulama, açılış kurtarma x3) ile `tests/selfverify.rs`. Karşılaştırılan: dönüş, `review_history.json`, `findings.json`, rapor/hata günlüğü/usage/ders ağacı (izinlerle), `.io.jsonl`, `log_event` çağrıları, çağrı günlüğü, süreç sızıntısı; anahtar değeri durum ağacında/çağrı günlüğünde/olaylarda aranır (YOK). `tests/adopt_units.rs`: sahte `/proc` kökü (zombi, başlangıç saati, grup lideri olmama, pid<=1/taşan pid), SİNYAL YETKİSİ (sahibi olmadığımız grup HİÇ sinyal almaz; sahip olunanda yalnız SIGTERM sonra SIGKILL), `recover_from_io`, bekçi. Bilinçli farklar/kapsam dışı: (1) Sahiplenilen sürece sinyal YALNIZ `/proc` başlangıç saati eşleşiyor VE süreç grup lideriyse (`pgrp == pid`) gider (Python yalnız `pid > 1` bakar); sahiplenilende lider öldükten sonra grup artığı TARANMAZ/süpürülmez (pid yeniden kullanımı kanıtlanamaz; Python da bırakır), kendi çocuğumuzda D4 süpürmesi sürer. (2) Maskeleme koruması (D4 ile aynı): kurtarma dosyaları (taslak/partial/bulgu/sohbet kaydı) belirsiz Unicode içeriyorsa eski boru kaydı `running` BIRAKILIR (`Recovered.deferred`, hiçbir dosya yazılmaz) ve Python sahiplenir (vektör `rust: {deferred}` ile ayrı denetlenir). (3) `Runner::abandon_all` (servis kapanışı): koşu döngüleri SONUÇ yazmadan çıkar, süreç ÖLDÜRÜLMEZ, kayıt `running` kalır; bırakılan çocuklar `reap_orphans` ile biçilir (testlerde `leaks` temiz); Python'da karşılığı yok (süreç ölür). (4) Self doğrulama çıktısı geçersiz UTF-8 ise Rust `U+FFFD` ile okur (Python `text=True` UnicodeDecodeError -> "başlatılamadı"); `review_self_verify_failed` olay iletisi yalnız süreç/anahtar/argv hatalarında Python `repr` biçimindedir (`FileNotFoundError(2, 'No such file or directory')`, `RuntimeError('...')`); karar uygulama hatasında Rust `Debug` metni. (5) Zaman aşımında yalnız doğrudan çocuk öldürülür (Python `proc.kill()`); artık boru okuması en çok 10 sn. (6) `self_verify` `cwd` ve `rows`u çağırandan alır (`review_cwd` ve `verify_candidates` D8/HTTP; testte yardımcı); oturum kolu (`review_verify_mode != self`) C8'e dek Python'da. (7) `RealReviewEnv::proc_root`/`verify_timeout` ve `ReviewEnv` varsayılanlı yeni yöntemleri (`proc_root`, `verify_timeout`, `spawn_piped`) geriye uyumlu. (8) Python'da `bool` pid (`True`) `isinstance(.., int)` geçer, Rust yalnız JSON tamsayısını kabul eder. (9) Süreçler arası kilit yok (Karar 2): geçiş denetimi `guards::open_runs` ile (copsdev forwarder kapısı): `OpenRuns::is_empty()` olmadan rota değiştirilmez. (10) `serde_json` dev-bağımlılığı `preserve_order` (fixture anahtar sırası; `Cargo.lock` değişmedi).

### D6: tick yan işleri (yazanlar)

- Kapsam: `process_verdicts` (okuyucu kancası), `auto_approve`, `before_tbd`, `auto_export` + `manual_export_needed` + `_note_skipped_secret`
  (yerel `export_findings` §28 çağrılır), `store_reports`, `_copy_masked`, `store_commit` + `review_store.py` tümü (`commit_reviews`,
  `_push_pending`, görünürlük denetimleri, Fable dizini).
- Parite: `parity/side_golden.py` her işlevi tek tek (bildirici, okuyucu, `run` yamalı) + gerçek geçici git deposu ve bare uzak ile
  `store_commit` (commit ağacı, mesaj, push edilen ref'ler; zaman damgası `GIT_*_DATE` sabit).
- Vektör: ~70.
- Risk: orta. `store_commit` push eder: testte YALNIZ yerel bare depo, ağ kapalı; `dest_guard` public depoya yazmayı reddetmeli
  (görünürlük `gh`/`glab` çağrısı sahte ikiliyle).

- **D6 SONUÇ (15 Ara, rs-prov):** `cops-review-run` `gitrun` (`Exec` kapısı + `RealExec`: kabuk yok, ortam TEMİZ [güvenilir `PATH`, `LC_ALL=C`, izin listesi: `HOME`, `XDG_CONFIG_HOME`, `SSH_AUTH_SOCK`, gh/glab belirteçleri; `GIT_*` kendiliğinden geçmez], zaman aşımında yalnız o çağrının çocuğu; `run_cmd` = Python `_run`), `revstore` (`review_store.py` TÜMÜ: `parse_remote`, `scan_text`, `remote_visibility`/`repo_visibility` [1 saat önbellek, 256 üst sınır]/`gitdir_visibility`, `dest_guard`, `commit_reviews` + `_push_pending`, `is_fable_path`, `severity_counts`, `fable_reports`, `build_fable_index`, `write_fable_index`) ve `side` (`Side`: `process_verdicts`, `auto_approve`, `before_tbd`, `auto_export` + `manual_export_needed` + `export_sensitive` + `note_skipped_secret` + `redacted_row`, `store_reports` + `_copy_masked`, `store_commit`; `_HELD_SENSITIVE_NOTIFIED`/`_STORE_DENIED`/görünürlük önbelleği örnek başına). Dış dünya `SideHost` kancası (hepsi `Send + Sync`): günlük, `notify_phone`, `VerdictReader` (`set_verdict_reader`), `remote_projects` (`ownership().hosts`), yerel `export_local` (`export_findings` `cops-ep-steward`ta VAR ama `Cx`e bağlı ve tokio çeker: KOPYALANMADI, kanca; copsdev bağlar), `mask_chat` (`periodic.redact`), `exec`. `_export_remote` D9. Kehanet: `parity/side_golden.py` -> `fixtures/side.json` -> `tests/side_parity.rs`: 76 senaryo, 527 tek tek denetlenen sonuç (70 doğrudan çağrı [`parse_remote` 19 URL, `scan_text`, `is_sensitive`/`body_sensitive`/`export_sensitive`/`redacted_row`, Türkçe İ/ı/ſ], 314 betikli-`run` görünürlük/`dest_guard` adımı [257 yollu önbellek atma dahil], 15 Fable dizini adımı, 128 dünya adımı: 61 senaryo, 25'i GERÇEK geçici git deposu + BARE yerel uzak). Karşılaştırılan: dönüş, `log_event`/bildirim/export/okuyucu çağrıları, `findings.json`, `state.json`, durum+depo ağacı (bayt), git çıktıları (commit KARMALARI dahil: aynı ağaç+ileti+sabit yazar/tarih), `gh`/`glab`/`git` argv çoklu kümesi (alt süreç sarmalayıcısı kaydeder). Güvenlik: ağ yok (`GIT_ALLOW_PROTOCOL=file`, uzaklar `file://`/yol, github/gitlab URL'li uzaklarda `pushurl` yerel bare), gerçek `gh`/`glab` YOK (sahte ikili, PATH yalnız geçici `bin/`), proje deposuna git yazımı YOK, sahte sırlar fixture'a GİRMEZ (yer tutucu `@SK@`..., çalışma anında açılır; test fixture'da değer aranır), public/unknown depoda uzak ref ve hedef kopya boş (`side_denials_write_nothing_and_fixture_has_no_secrets`), test sonu sızan alt süreç yok. Bilinçli farklar/kapsam dışı: (1) Maskeleme Python ile bire bir kanıtlanamıyorsa (`redaction_matches_python` false: belirsiz Unicode) fail-closed: `store_commit` dosyası `held`, `export_sensitive` true, `redacted_row` `None`, `manual_export_needed` başlığı boş; sohbet kopyası (`mask_chat` `None`) atlanır ve sonraki turda yeniden denenir. (2) `state.json` bozuksa Python yedek alıp `{}` üstüne yazar; burada `review_auto_export_failed` olayı, yazım YOK. (3) Kopyalama hatasında geçici dosya silinir (Python bırakır). (4) Alt süreç çıktısı geçersiz UTF-8 ise `U+FFFD` (Python `text=True` istisna); `glab` JSON'u nesne değilse `unknown` (Python `AttributeError`); `expanduser` yalnız `~`/`~/`. (5) `is_sensitive` `regex` crate'i ile (`dsn` sözcük sınırı elle, `char::is_alphanumeric`: Other_Alphabetic işaretlerde Python'dan ayrışabilir). (6) `os.walk` sırası belirsizdir; Rust ad sırasıyla yürür (kümeler eşit; kehanet `would`/`held`i ve `add/commit/reset` yol kuyruğunu sıralar). (7) Kök yol uzunluğu: `out[-200:]` kesimi yola bağlı, test `mkdtemp` ile aynı uzunlukta kök kurar (uzunluk fixture'da `root_len`, farklıysa test düşer). (8) Python'un yerel `export_findings` çağrısı kancadır: `auto_export` testi kancayı sahte tablo ile sürer (gerçek yazım §28 testlerinde); `Side` tek kimlik deposuna bağlıdır (kilit `ReviewStore::lock`, `state.json` `StateDocs` üzerinden, yalnız Files kipi kehanetli). (9) `store_commit` `review_store_commit.json`u Python gibi `json.dump` (ASCII kaçışlı) ve kilitsiz yazar; süreçler arası kilit yok (Karar 2). Canlı bağ YOK, anahtar KAPALI.

### D7: tick planlayıcı

- Kapsam: `review_tick`, `_tick_slots`, `anthropic_excluded`/`anthropic_trial_complete`/`anthropic_filter`/`anthropic_budget_block`,
  `review_backlog`/`_backlog_skip`, `_ready_project` (yerel kol + `review_remote.{find_local_copy,prepare_copy,is_git_dir,eligible}`),
  `prepare_project`, `_log_copy_fail`, `_head_of`/`project_head`, `refresh_agy_blocks`/`fetch_agy_usage`, `refresh_copilot_blocks`/
  `copilot_quota_info`, `sync_pool`, `current_targets`, `available_models`, `review_disable`, `start_job`, `cancel_all`.
- Parite: `parity/tick_golden.py`: yan işler (D6) ve `start_job` çağrı günlüğüne yamalı, dönen `actions` + belgeler; tek iş ve yuva
  kipi, `drain`, `review_min_gap_minutes`, havuzdan çıkan projenin iptali (elle koşu muaf), kota bekçisi engeli, Evren doğrulaması
  sürerken Evren elemesi, birikim eşiği, uzak proje + evren dışı hedef (`mode` eleme).
- Vektör: ~80.
- Risk: orta. Tick C8 zamanlayıcısına bağlanır ama reviewer kimlikleri C8 kilidinin DIŞINDA (kapsam notu): bağ copsdev'de, devir birimi kimlik.

- **D7 SONUÇ (15 Ara, rs-prov):** `cops-review-run` `tick` (`Tick::tick(&TickCfg, Option<now>) -> Result<TickOut, String>` + `review_disable`, `cancel_all(sid, project)`, `sync_pool`, `current_targets`, `refresh_agy_blocks`/`refresh_copilot_blocks`/`copilot_quota_info`, `anthropic_{excluded,trial_complete,budget_block,filter}`, `review_backlog` [600 sn önbellek] + `backlog_skip`, `ready_project`/`prepare_project`/`review_cwd`/`log_copy_fail` [saatte bir], `head_of`, `tick_slots`) ve `localcopy` (`is_git_dir`, `find_local_copy`, `eligible`, `prepare_copy`, `project_head`; git yalnız `gitrun::Exec`). Karar saf çekirdekte (`planner::next_review`, `pool_sync`, `backlogged_projects`, `limits::reconcile_*`, `targets_from_config`, `report::anthropic_spend`): çağrıldı, yeniden yazılmadı. Dış dünya 3 kancada (hepsi `Send + Sync`, `_assert_sync` testli): `TickHost` (proje klasörü, sahiplik `remote_choice`/`remote_host`/`remote_ready`, `local_owned_names`, `available_models`, `claude_catalog`, `quota_blocking`, `usage_provider` [= `usage_state.provider`; `Err` = Python istisnası `repr`i], `ask_remote_choice`/`sweep_remote` [D9, varsayılan boş], saat, `log_event`, git `exec`), `RunOps` (üretimde `RunnerOps`: iş kayıtları + `manual`, `busy_keys`, `slots_for`, `cancel_key`, `run_job`, `recover_on_start`, `recover_self_verify`, `self_verify_running`; yeni `Runner::running_jobs(sid)`), `SideOps` (üretimde `impl SideOps for Side`). Python kehaneti `parity/tick_golden.py` -> `fixtures/tick.json` -> `tests/tick_parity.rs`: 154 vektör / 222 adım (yan işler, `start_job`, `cancel_key`, açılış kurtarması, `ask`/`sweep`, `remote_ready`, model listeleri, kota bekçisi, `usage_state`, sahiplik YAMALI ve çağrı günlüğü SIRALI karşılaştırılır; gerçek: `review_tick`, `_tick_slots`, `anthropic_*`, `review_backlog`, `_ready_project`, `prepare_project`, `_head_of`, `refresh_*`, `sync_pool`, `current_targets`, `review_disable`, `cancel_all`, `review_remote.*`) + GERÇEK geçici git depoları (+ BARE yerel uzaklar, file://; temiz/ileri/kirli/ayrışmış/izlenen dal yok/git yok) ile `prepare_copy`, `project_head`; karşılaştırılan: dönüş sözlüğü, kanca çağrıları, `log_event`, git argv çoklu kümesi, `review_history.json`/`review_pool.json`. Kapsanan: tek iş ve yuva kipi, kapalı kimlik, `drain`, `review_min_gap_minutes` (negatif dahil), pencere/geçersiz pencere, aynı HEAD, havuzdan çıkan iş iptali (elle koşu ve başka kimlik muaf), kota bekçisi, Evren doğrulaması sürerken Evren elemesi, agy/copilot blok yenileme (bayat/yok/istisna/eşik 0), anthropic bütçe/deneme/izin listesi/sayılamayan harcama, birikim eşiği (+ odak muaf, önbellek TTL), hazır olmayan/klasörü olmayan proje, uzak proje + evren dışı hedef (mod elenir), yerel kopya hataları (saatte bir günlük). `tests/tick_real.rs`: GERÇEK `Tick` + `RunnerOps` + `Side` + sahte `ucli` (tek iş, meşgul, yuva kipinde iki eşzamanlı koşu, kapalı kimlikte gerçek iptal). BİLİNÇLİ FARK (Karar 1): claude yuvası açık `claude=N` (N>0) yoksa 0; Rust claude hedeflerini hiç planlamaz (tek iş kipi dahil, aksi halde koşucu `claude kapalı (0 yuva)` ile reddeder ve her tick `review_failed` döner); 2 vektör `deliberate_diff` etiketli, beklenen = claude modelleri olmayan ikiz Python koşusu (`rust_py`), özgün Python sonucunun ikizden farklı olduğu da denetlenir. Notlar/kapsam dışı: (1) `Tick` kimlik başına bir örnek (`_RECOVERED` = örnek bayrağı, `_BACKLOG_CACHE`, `_COPY_FAIL` örnek başına). (2) `ask_remote_choice`/`sweep_remote` D9; `TickHost` varsayılanı boş. (3) Store hatası/`recover_on_start` hatası `Err(String)` döner (Python istisnası `tick_round`da yakalanır); ileti Python `repr`i DEĞİL, kehanette yalnız "istisna var mı" denetlenir. `SideOps for Side` hatası `Error` Display metnidir (Python `repr(e)` değil); kancayı Python `repr` ile veren çağıranın işi. (4) `project_head` `Exec` üzerinden (`localcopy::project_head`): `RealReviewEnv::project_head` (D4) hâlâ `None`, copsdev `ReviewEnv`i bu işleve bağlayabilir. (5) `RunnerOps::start` `RunResult.deferred`i (uzak D9 / belirsiz Unicode) `review_failed` hatası olarak taşır; iş parçacıkları `take_handles` ile alınır (Python `_REVIEW_BACKGROUND`: `join` yok). (6) `review_backlog` saati `TickHost::now()` (Python `time.time()`), dosya okuması `from_utf8_lossy`. (7) `prepare_copy` istisna iletileri `OSError`/`TimeoutExpired` metnini taklit eder (`[Errno 2] No such file or directory: 'git'`; zaman aşımı birim testli, kehanette yok). (8) Evren otomatik ölçekleme (`slots_for` + ağ) tick kehanetinde KAPALI (`review_evren_autoscale=off`; D2 vektörleri kapsar), `RunnerOps::slots` gerçek `slots_for`u çağırır. (9) `refresh_agy_blocks` yalnız `usage_state` kaydını kullanır (Python `run=` sahte okuyucu parametresi test içindir, Rust'ta yok). Canlı bağ YOK (rota, saat, kota bekçisi, `usage_state`, sahiplik, ders/model kaynakları copsdev'de), anahtar KAPALI.

### D8: HTTP yüzeyi

- Kapsam: POST `review/run` (`manual_run`), `review/cancel` (`cancel_action`), `review/pool` `disable|remove|only` (+ `cancel_all`),
  `review/verify` self ve uzak yönlendirmesi (oturum kolu `None` = Python'a, C8'e dek), GET `review/state` (`review_state`, `_slot_rows`,
  `_ext_status`, `_finite_only`), `review/live` (`read_live`), `review/chat` (`read_chat`, `io_to_messages`), `review/runs` (`review_runs`,
  `_pid_tree`). `_human_only`, `_reviewer_cfg`, `brain` reddi C4'ten hazır.
- Parite: gerçek `web_steward.http_post` / GET dağıtımı (C4/D+ `post_d.rs` kalıbı), bellek durumu iki tarafa aynı enjekte edilir.
- Vektör: ~90.
- Risk: orta. `review/state` eklenti durumu (`_ext_status`: kayıtlı mercekler) Rust `LensRegistry`den gelir; enterprise mercekleri
  copsd-ent bağında. Bellek durumu süreçler arası paylaşılmaz: rota düzeyinde tek süreç ŞART (önekin tamamı birlikte taşınır).

- **D8 SONUÇ (15 Ara, rs-prov):** `cops-review-run` `http` modülü (`src/http/{mod,view,act,ioread}.rs`). Giriş `Http::get(path, qs)` / `Http::post(path, body, qs)` (`Option<Json>`: `None` = Python'a, hiçbir şey yazılmadı); yollar `http::GET_PATHS` (`review/state|live|chat|runs`) ve `http::POST_PATHS` (`review/run|cancel|verify|pool`). Dış dünya iki kanca: `HttpHost` (ayar kimlikleri, rol, kimliğin çalışma nesneleri `Reviewer {cfg: HttpCfg, store, tick, run: Arc<dyn RunOps>, http_run: Arc<dyn HttpRun>}`, `remote_where_rows`, `ext_status` [`extensions.status()`; copsd-ent `LensRegistry`], `lenses`, `manual_export_needed`, `remote_block_reason`, `owned`, `project_host`, `remote_denied`, `remote_verify` [D9, varsayılan `None`]) ve `HttpRun` (üretimde `impl HttpRun for RunnerOps`: `start_manual` = `run_job(manual=true)`, `evren_view` = `evren_quota_view`, `self_verify` = `Runner::self_verify`); hepsi `Send + Sync`, `_assert_sync` testli. Uygulananlar: GET `review_state` (+ `_slot_rows`, `_finite_only`, `_evren_quota_view`, `_copilot_quota_view`), `read_live`, `read_chat` + `io_to_messages`, `review_runs` + `_pid_tree` (`pid_tree`, gerçek `/proc`), `read_io` (sondan pencere en çok 512 KiB, yol kaçışı/sembolik bağ reddi); POST `http_review_run` + `manual_run`, `http_review_cancel` + `cancel_action`, `http_review_verify` + `verify_candidates` (self ve uzak yönlendirmesi), `http_review_pool` + `pool_action` YALNIZ `disable|remove|only` (+ `cancel_all`). `_human_only` (brain reddi), `_reviewer_cfg` ve `_ctx_for` (`unknown steward`, `not a reviewer`, gövde `steward` önceliği, liste/sayı değeri) Python ile aynı. Kehanet: `parity/http_golden.py` -> `fixtures/http.json` -> `tests/http_parity.rs`: 130 vektör / 239 adım (GET 97: state 46, live 26, chat 15, runs 10; POST 142: run 57, pool 44, verify 23, cancel 18), GERÇEK `web_steward.http_get/http_post`; `_JOBS`/`_ACTIVE` iki tarafa aynı içerikle enjekte edilir; `start_job`, `cancel_key`, `self_verify`, `remote_verify`, `_remote_denied`, `remote_ready`, model listeleri, `usage_state`, sahiplik, kota, eklenti durumu YAMALI/kanca (çağrı günlüğü sıralı karşılaştırılır); `prepare_project` gerçek geçici git depoları (+ BARE yerel uzak) ile. Karşılaştırılan: yanıt, kanca çağrıları, `log_event` (kimlik + alanlar), `review_pool.json`/`review_history.json`/`findings.json`, dual/db kiplerinde `claudeops.db` `docs` satırları (6 vektör: havuz yazan uçlar + state/runs/live; Python `store.py` şeması fixture'a dökülür, Rust testi aynı şemayla boş DB kurar). 9 adım `passthrough` (Rust `None` olmalı ve yan etki olmamalı: oturum kipinde doğrulama, `add|enable|focus|unfocus`, sözlük olmayan havuz kaydı = Python `AttributeError`, ham `\u2028` ayırıcılı IO satırı). `tests/http_real.rs`: GERÇEK `Http` + `Tick` + `RunnerOps` + sahte `ucli`/`claude` (manuel koşu, done, state/runs/live/chat; iptal; tek iş kipinde meşgul; claude yuvasız ret; self doğrulama gerçek `Runner` ile `verified`; oturum kipi `None`), `pid_tree` (kendi çocuk ağacımız, öldürme yok), sembolik bağ kaçışı, büyük dosya penceresi. Bilinçli farklar/kapsam dışı: (1) BİLİNÇLİ FARK Karar 1: açık `claude=N` (N>0) yoksa `review/state` `slots.claude.slots` 0 (Python yuva kipinde belirtilmemiş claude için 1), `review/run` claude hedefi tek iş kipi dahil `claude is disabled (0 slots)` ile reddedilir, otomatik hedef seçimi claude'u dışlar; golden bunları `deliberate_diff` (Python yanıtına yama) ve `deliberate_twin` (ikiz Python koşusu = Rust beklentisi, 3 vektör) ile ayrı denetler, özgün Python sonucunun farklı olduğunu da doğrular. (2) Oturum kipinde doğrulama (`review_verify_mode != self`, `http_directive` + `mark_verify_sent`) C8'e dek `None`; uzak doğrulama `HttpHost::remote_verify` (D9), `None` dönerse Python. (3) `review/pool` `add|enable|focus|unfocus` bu modülde YOK (`cops-ep-steward` `post::handle_plus`); doğru yönlendirme sırası: ep-steward, `None` ise `Http::post`, `None` ise Python (ep-steward `disable|remove|only` için zaten `None` verir). `review/where|finding|bulk|lesson|exclude|export` ve GET `file|io|findings|models|lessons` bu modülün dışı. (4) `review/run` uzak kol (D9) ve belirsiz Unicode maskeleme (`start_manual` `None`) Python'a; `prepare_project` o ana dek çalışmış olabilir (idempotent `git pull --ff-only`). (5) Bellek durumu (`Runner`: iş kayıtları, yuvalar, Evren ölçekleyici, self doğrulama) süreçler arası paylaşılmaz: `/api/steward/review/` önekinin koşucu uçları (`run|cancel|verify|pool`, GET `state|live|chat|runs`) ve reviewer tick'i AYNI süreçte olmak ZORUNDA; kısmi taşıma (ör. `run` Rust, `cancel` Python) iptali kırar. Python modül globalleri (`_JOBS`, `_ACTIVE`, `busy_keys`) süreç geneli, Rust `Runner` kimlik başına (D4 notu 9): reviewer kimlikleri arası yuva paylaşımı yok. (6) `evren_quota_view` kota sayılarını tam sayı değerliyse `int` yazar (API sayaçları tamsayıdır; Python API'nin verdiğini aynen geçirir). (7) Depo hatası, kilit zaman aşımı, sözlük olmayan havuz kaydı `None` (Python istisna verir); bozuk havuz/geçmiş dosyası Python gibi boş okunur. (8) `pid_tree` kardeş sırası pid artan (Python `listdir` sırası belirsiz); kök tamsayıya sığmıyorsa Python'a. (9) `review/state` `evren_quota` üretimde `RunnerOps` + `Runner` ölçekleyicisiyle, testte aynı kütüphane işleviyle ve sahte kota kancasıyla (gerçek ağ YOK). (10) `Tick::host` ve `RunnerOps::keep` eklendi (davranış değişmedi). `rusqlite` YALNIZ dev-bağımlılık (dual/db satır karşılaştırması). Canlı bağ YOK, anahtar KAPALI. copsdev'in bağlaması: `Http` + `HttpHost` uygulayıcısı (ayar, `steward_ids`, rol; kimlik başına `Reviewer` = `ReviewStore` + `Tick` + `RunnerOps` + `RealReviewEnv`; sahiplik/`remote_*`; `LensRegistry` -> `ext_status`/`lenses`; `manual_export_needed` = `Side` + `export_local`; uzak `remote_denied`/`remote_verify` D9), `cops-ep-steward` `StewardPostHook` kalıbında `RouteTable` kancası (GET + POST; çok kullanıcıda ve `X-Cops-Fwd*` başlıklı istekte üstlenme yok; gövde sınırı; yazan yanıttan sonra `/ws` uyandırma; `invalidate_summary` karşılığı), önek tek süreç kuralı, geri dönüş `force_proxy` yalnız açık koşu yokken (`guards::open_runs`).

### D9: uzak kol

- Kapsam: `RemoteReviewDriver` (tüm yöntemler), `RemoteReviewProc`, `run_job` uzak kolu, `remote_verify`/`_remote_verify_run`/
  `RemoteVerifyIO`, `_export_remote` (+ `review/export` uzak kolu), `sweep_remote`, `remote_ready`, `remote_copy_path`,
  `remote_block_reason`, `ask_remote_choice` + `review_remote.{ask_text,parse_answer}`.
- Parite: sahte `_remote_post`/`_remote.get` (Python) ve `Fake RemoteReviewIo` (Rust) aynı kalıp yanıtlarla; çağrı dizisi + gövde
  + `findings.json` + soru deposu bayt bayt. Gerçek uzak YOK.
- Vektör: ~60.
- Risk: orta-yüksek. Bağımlılık "C5b" değil "B3b uzak POST" (kapsam notu, doğrulandı): Real uygulayıcı `cops-hosts` asenkron vekil ister
  (`OrchEnv` ile aynı engel, SON DEVİR 3 madde 1) = copsdev bağı. `rvw_<proje>` oturumu değnekçinin dokunmadığı adlandırmayı korumalı.

- **D9 DURUM (15 Ara, rs-prov; ARSIV: bu giris ara durumdu, guncel durum basta "C9 durumu" ve asagidaki "D9 TAMAM" notu):** (eski metin) C9 TAMAM DEGIL. Derlenen/temiz kisim (`cargo check`, `clippy --all-targets -D warnings`, `rustfmt` temiz; `selfverify`+`runner_units` testleri gecti; tam suite KOSULMADI): `cops-review-run/src/remote/{mod,driver,proc,verify}.rs`, `lib.rs`te `pub mod remote`, `selfverify.rs`te yalniz gorunurluk (`SvState` alanlari, `Finish`, `runtime_repr` `pub(crate)`). Icerik: `RemoteReviewIo` (post/get/status/host_known/remote_actions/backing_off/remote_ref/owner_of/now/clock/sleep/log_event/denied_log/proc_timing + varsayilan `cached_rows`), saf kapilar (`remote_denied`, `files_gate`, `host_fresh`, `rows_of`, `running_row`, `wait_closed`, `remote_post`, `read_full`, `remote_before`, `derived_of`), `RemoteReviewDriver` (ready/cwd/start/send/poll/read_rel/export_file/sweep/stop), `RemoteReviewProc` (communicate/abort/wait/poll; `CommOutcome::{Done,TimedOut,Abandoned}`), `ProxyVerifyIo` + `Runner::remote_verify` (`RemoteVerifyCfg`, `RemoteVerifyOut`). Hepsi YALNIZ derlendi: HICBIR Python kehanetli parite vektoru, Fake `RemoteReviewIo`, test YOK.
  YAZILMADI (ESKI LISTE; asagidaki "D9 TAMAM" notunda hepsi yapildi): (1) `remote/ops.rs`: `RemoteOps` (`remote_host/remote_driver/remote_ready/remote_copy_path/remote_block_reason/sweep_remote/ask_remote_choice`, `RemoteOwnership`, `RemoteQuestions` portu [soru deposu `cops-steward-core`a bagli olamadigindan kanca; `StoreWriter` rs/stew dalinda, bu agacta YOK], `RemoteRuns for RemoteOps` icin `rvw_<proje>` taramasi, `RemoteHttp::{remote_denied,remote_verify}` = D8 `HttpHost` kancalari); `SlotTable::begin_sweep_if_idle` eklenecek; (2) `remote/export.rs`: `_export_remote` + `review/export` uzak kolu (`export_sensitive`/`redacted_row` `side.rs`te hazir, `appended_export`/`where_relpath`/`stale_reason_text`/`keep_verdict_state` review-core'da); (3) Runner uzak kolu: `ReviewSettings::remote_driver(project) -> Option<Arc<RemoteReviewDriver>>` (varsayilan None; `is_remote` yedek `deferred` kalir), `prepare` uzak kolu (yalniz evren, `drv.cwd()`, argv `["remote-review", host, project, model]`), `Job.remote` + `cancel_key` `abort()`, `run_with` kuyrugunun `finish(...)` olarak ayrilmasi, uzak yurutucu (`pid None`, kalp atisi kancasi, zaman asimi = `abort`+`wait`+ikinci `communicate`, `before_spawn` iptal-oncesi); (4) `parity/remote_golden.py` + `fixtures/remote.json` + `tests/remote_parity.rs` (~60+ vektor: Python `_remote_post`/`_remote.get`/`web_hosts.proxy_*`/`_remote_ref`/`remote_projects` yamali, sanal saat+sleep, `rrun.RemoteReviewProc` fabrikasi ile kucuk poll sureleri, ag ENGELLI); (5) `rvw_` adlandirma testi (`derived_of("rvw_x","x")` false); (6) tam `cargo test -p cops-review-run --no-fail-fast`.
  **D9 dilim A (Runner uzak kolu) YAPILDI (15 Ara, commit yok):** (3) tamam. `ReviewSettings::remote_driver(project) -> Option<Arc<RemoteReviewDriver>>` (varsayilan None; `is_remote` dogru + None = eski `deferred`), `Job.remote` + `cancel_key` -> `abort()` (kilit disinda), `prepare_remote` (yalniz evren; cwd = `drv.cwd()`; argv `["remote-review", host, proje, model]`; istem eksiz; `Built.cwd` artik uzakta uzak klasor), `run_remote` (`before_spawn` -> proc -> iptal-oncesi `abort` -> `pid=None` kaydi -> `communicate` + kalp atisi/servis kapanisi kancasi; `TimedOut` = `abort`+`wait`+ikinci `communicate`), `run_with` sonu `finish(Done{..})` olarak ayrildi (yerel/uzak ortak; `remove_streams` yalniz `detached`). Test: `tests/remote_run.rs` (12, sahte `RemoteReviewIo`). Bilincli farklar: (a) Python `_late` zamanlayicisi (iptalden KILL_GRACE sonra ikinci `abort`) YOK: `communicate` abort bayragini her turda gorur, abort idempotent; (b) kalp atisi ayri is parcacigi degil `communicate` yoklama kancasinda (aralik `max(poll, heartbeat)`); (c) `LeftToPython` (belirsiz Unicode) uzakta da kaydi `running` birakir: ilk `recover_on_start` `partial` yapar, rapor `.io.jsonl`den kurtarilir (Python ile ayni sonuc, uzak oturum zaten kapali); (d) `abandon_all` uzak koşuda sonuc yazmaz, uzak oturumu KAPATMAZ (sweep kapatir), `detached` kaydi olmadigindan restart sonrasi sahiplenme yok. Python kehanetli parite (golden) hala yok.
  SIRADAKI ADIM (3 bitti): (1)(2), sonra golden. `docs/rs-c9.md` basindaki "C9 tamam, copsdev baglama listesi" ozeti D9 bitince yazilacak (simdi YAZILMADI).
  **D9 TAMAM (15 Ara, rs-prov; commit YOK, kosucu birlestirme/commit'i cops yapar):** (1) `remote/ops.rs` (`RemoteOps`, `RemoteOwnership`/`RemoteQuestions` portlari, `owner_of`, `RemoteRuns`, HTTP kanca govdeleri, `SlotTable::begin_sweep_if_idle`, `Runner::{try_review_lock,unlock_review}`) ve (2) `remote/export.rs` (`export_findings` uzak kolu + `_export_remote`) yazildi; `side::local_date` crate-ici gorunur. (4) `parity/remote_ops_golden.py` + `fixtures/remote_ops.json` + `tests/remote_ops_parity.rs` (113 vektor / 182 islem, hepsi Python ile bire bir). Hala eksik (copsdev): gercek `RemoteReviewIo`/`RemoteOwnership`/`RemoteQuestions` uygulamalari, `TickHost`/`HttpHost`/`ReviewSettings` ince adaptorleri, rota + `front_*` anahtarlari, kimlikler arasi tek yuva tablosu (bagl. listesi 8), `review/export` rotasinin `ops.export_findings` once cagirmasi, canli 7 gun temiz kosu.

Sıra gerekçesi: D1-D3 saf/deterministik (bağımsız, risksiz), D4-D5 gerçek süreç (D1-D3'e bağlı), D6 D4'ün yazdığı belgeleri tüketir,
D7 D2+D4+D6'yı çağırır, D8 D4+D5+D7'nin durumunu gösterir, D9 en son (dış bağımlılık). D1, D2, D3 birbirinden bağımsız; diğerleri sıralı.

## 6. Riskler / tuzaklar

1. **`claude=0` kuralı:** Python `parse_slots` belirtilmeyen modu 1 yapar ve `review_slots=""` (tek iş kipi) claude'u yuva ile hiç
   sınırlamaz; kural AYARDA (`claude=0`) yaşar, ayrıştırıcıda değil. Rust `parse_slots` aynısını yapar (parite). Kapsam notundaki
   "Rust ayrıştırıcısı varsayılanı ASLA 0'dan büyük yapmaz" cümlesi Python davranışıyla çelişir: bkz. açık soru 1. D2'de en az şu
   vakalar: `claude=0` -> red; `agy=5` (claude belirtilmemiş) -> claude 1; boş ayar + claude hedefi.
2. **Devir yalnız açık koşu yokken:** `_JOBS` boş, `findings.json`da `verify_sent` yok, `review_history` `running` çift yok, uzak
   `rvw_<proje>` yok. D5'te `open_review_runs(store)` bekçisi (C6c `guards::open_runs` kalıbı) yazılır; copsdev geri dönüş/etkinleştirme
   betiği bunu çağırır. Servis restart'ı süren self doğrulamayı öldürür (`recover_self_verify` `new`e çevirir).
3. **Anahtar sızıntısı:** `UCLI_API_KEY`/`ANTHROPIC_API_KEY` yalnız çocuk ortamında; argv, günlük, `.io.jsonl`, hata günlüğü, Debug,
   yanıt gövdesinde YOK. Her dilimde ayrı test (C6c dilim 4 kalıbı: `sk-SECRET` aranır). `clean_env` `CLAUDE*`/`GEMINI*`/`ANTIGRAVITY*`/
   `ANTHROPIC*` önekli değişkenleri süzer: Rust'ta aynı süzgeç ve copsd'nin kendi ortamı (panel token'ı) çocuğa geçmemeli.
4. **Ortak `CARGO_TARGET_DIR`:** her Bash çağrısında `CARGO_TARGET_DIR=~/.cargo-target/rs-prov CARGO_BUILD_JOBS=4` (export ayrı çağrıda
   kalmaz); iş bitince `rm -rf`. Ortak hedefte başka ağacın crate'leri bağlanır (hafıza 8 Ara).
5. **Gerçek review koşusu kazara başlamamalı:** Python testlerinde `_no_real_review` koruması var; kehanet betikleri korumanın DIŞINDA
   koşar, bu yüzden `PATH` YALNIZ sahte dizin + `/usr/bin:/bin` olmalı ve gerçek `claude`/`agy` ikilisi çözülememeli (`resolved_binary`
   ayar yolları geçici `settings.json`a sabitlenir). Gerçek ikili çağrısı = abonelik/Fable kotası yanar (30 Kas olayı).
6. **Süreç öldürme:** yalnız kendi `setsid` grubumuz (`killpg(pid)`, pid>1); PID/ağaç taraması yok; testte `pkill` yasak.
7. **ETXTBSY ve `/proc`:** sahte ikili yazıp hemen exec eden testler serileştirilir; testler `/proc/<pid>/fd` bağlarını izlemez.
8. **Python'dan bilinçli fark adayları** (her biri dilim notunda yazılır): thread sayısı (tek döngü), kalp satırı zamanlaması,
   `IoLog` bellek sınırı davranışı; durum belgeleri bayt eşit kalmalı.
9. **Büyük dosyalar:** `.io.jsonl` 50 MiB'e dek; GET `review/live|io` sondan okuma (29 Kas kuralı; `reviewfiles.rs` zaten
   `LIVE_READ_BYTES`).
10. **Rota bölünmesi:** bellek durumu (`_JOBS`, `_ACTIVE`, `_SELF_VERIFY`) süreç içidir; `/api/steward/review/` önekinin koşucu
    uçları ve reviewer tick'i AYNI süreçte olmalı. Kısmi taşıma (ör. `run` Rust, `cancel` Python) iptali kırar.
11. **`rust/Cargo.toml` üye satırı** (`cops-review-run`) birleşmede çakışabilir.

## 7. Açık sorular (sahibe/copsdev'e)

1. **`claude=0` sertleştirmesi:** Rust koşucusu, Python'dan bilinçli farkla, claude yuvasını açık `claude=N` (N>0) yazılmadıkça 0 mı
   saysın (tek iş kipi dahil)? Öneri: EVET (kural ayara değil koda bağlanır; Fable sayacı olayı tekrarlanmaz). Hayır ise D2 Python ile
   bire bir kalır ve kural yalnız ayarda yaşar.
2. **Süreçler arası koşu kilidi:** `<kimlik kökü>/review_run.lock` `flock` eklensin mi (C6c `/v1` kalıbı), yoksa rota düzeyi tek
   süreç yeterli mi? Öneri: rota düzeyi + D5 açık koşu bekçisi; Python'a dokunulmaz (C6c TBD (a) ile aynı).
3. **Oturum kipinde doğrulama** (`review_verify_mode` != self, `auto_review_verify`) `http_directive` (C8) ister: C9 bu kolu `None`
   (Python'a) bırakır; C8'e dek kabul mü? Öneri: evet, canlıda `self` kipi.
4. Yeni crate adı `cops-review-run` mı, yoksa koşucu `cops-ep-steward` içine mi? Öneri: ayrı crate (`cops-ep-steward` belge sınıfı
   kalır, koşucu süreç sahibi).

### Kararlar (rsprov, 15 Ara 2026; öneriler aynen benimsendi, sahibe soru AÇILMADI: Rust koşucusu kapalı anahtarlı, geri alınabilir)

1. `claude=0`: Rust koşucusu claude yuvasını açık `claude=N` (N>0) yok iken 0 sayar (tek iş kipi dahil). Ayrıştırıcı Python ile bire bir
   kalır; koruma koşucu katmanında (D2) ve parite vektöründe "bilinçli fark" etiketiyle. Sahip itirazı olursa D2'de tek satır.
2. Süreçler arası kilit: rota düzeyi + D5 açık koşu bekçisi; ek `flock` YOK.
3. Oturum kipinde doğrulama C8'e dek Python'a (`None`).
4. Crate adı `cops-review-run`.

## Bağlama adaptörleri, dilim 1 (15 Ara 2026, rs-prov): `cops-review-wire`

Yeni crate `rust/crates/cops-review-wire` (sahip kararı: adaptörler `copsd`den ayrı crate'te; `copsd` steward çekirdeğine bağlanamaz, docs/rs-b0 R1). Bağlama listesi 7 TAMAM: `StewardOwnership` (`RemoteOwnership`: `index` = `Reader::ownership_index` [hata = boş indeks], `project` = `Reader::projects(sid)`, `lang` = `steward_config.lang`, yoksa `tr`) ve `StewardQuestions` (`RemoteQuestions`: `load` = `Reader::questions`, `add` = `StoreWriter::add_question_ex` [source `reviewer-where`, seçenekler], `mark_asked` = `upsert_project_fields(review_where=ask)`, `notify` = `with_notifier` bildiricisi; yoksa sessiz). Dual/db kipine `StateDocs` uyar. Test: `tests/adapters.rs` (3, geçici durum dizini). `copsd`e BAĞLI DEĞİL.

**Kalan (rs-prov'un, sıradaki dilimler):** `TickHost` (14 yöntem: `project_cwd` instances, `available_models`/`claude_catalog`, `quota_blocking`, `usage_provider`, `remote_*` = `RemoteOps` delege), `ReviewSettings` (`resolved_binary`, `ucli_endpoint`, `agy_models`/`agy_effort`, `byok_ucli`, `build_prompt` = `LensRegistry`, `copilot_reset`, `quota`, `is_remote`/`remote_driver` = `RemoteOps`), `HttpHost` (kimlik başına `Reviewer`: `ReviewStore` + `Tick` + `RunnerOps` + `RealReviewEnv`), `RealRemoteReviewIo` (cops-hosts vekil), `review/export` rotası, `copsd` rota kancası (`routes.rs`, etkinleştirme dosyası `front_review*`). Bunların her biri ayrı gerçek veri kaynağı ister (settings.json, ucli yapılandırması, kota/kullanım belgeleri, poller önbelleği); `routes.rs`/`session_hook.rs`e HENÜZ dokunulmadı.

## Bağlama adaptörleri, dilim 2 (15 Ara 2026, rs-prov): `TickHost` + `ReviewSettings`

`cops-review-wire` `src/tickhost.rs` (`WireTickHost`: `RemoteOps` delegeleri, `project_cwd` [uzak host'lu = "", `with_live_cwd` kancası, `instances.json`, 5 sn önbellek], `available_models`, `claude_catalog`, `quota_blocking` [`steward_quota.mode` manual|auto + `quota.json` aynası], `usage_provider`, `log_event` = engine `Reader::append_log`) ve `src/settings.rs` (`WireSettings`: `cops-providers` ikili/effort/ucli, `WireQuota` Evren `/quota`, `WireAgyEffort`, `copilot_reset` = `usage_state.json`). Zincir RealReviewEnv -> WireSettings -> RemoteOps -> Runner döngüsü için uzak kol `settings.bind_remote(&ops)` ile SONRADAN (Weak) bağlanır; bağlanmazsa `is_remote` false. Test: 23 (uçtan uca `ask_remote_choice`: gerçek StewardOwnership/StewardQuestions/RemoteOps/Runner + sahte uzak io; soru + `review_where=ask` + bildirim + ikinci çağrı `None`). `// TODO(copsdev)`: (1) `project_cwd` canlı filo/`find_sessions` kancası, (2) `quota_blocking` yalnız `quota.json` aynası (bir yoklama geride), (3) `ucli_binary` bulunamazsa çıplak `ucli` (SpawnError ipucu kaybolur), (4) `copilot_reset` okuma hatası `None`. Sapma: `WireQuota` yalnız JSON sayı/bool kabul eder (Python `int("8")` = `None`).
**Sıradaki dilim 3:** `HttpHost` (kimlik başına `Reviewer`) + `RealRemoteReviewIo` + `copsd` rota kancası.

## Bağlama, dilim 3a (15 Ara 2026, rs-prov): `copsd` reviewer rota kancası

`cops-review-run::front::ReviewFront` (trait: `get/post/export/open_runs`, `ExportOutcome::{Done,Local,Python}`) + `copsd/src/review.rs` (`ReviewGetHook`: GET `review/state|live|chat|runs`; `ReviewPostHook`: POST `review/run|cancel|verify|pool|export`) + `routes.rs` `register_review` + `Hooks::review` / `RouteCtx::review`. VARSAYILAN KAPALI: yalnız durum dizininde `front_review` dosyası + tek kullanıcı + gömen ikili `Hooks::review` verdiyse kaydedilir (çekirdek `copsd` tek başına bir şey kaydetmez: gerçek uygulama steward çekirdeğine bağlı, `copsd`e bağlanamaz, docs/rs-b0 R1; copsd-ent `cops-review-wire` ile gömer). Sıralama: `review/pool` önce ep-steward D+ kancası (`add|enable|focus|unfocus`, yerel kollar), `None` verirse koşucu kolu (`Http::post` `disable|remove|only`), o da `None` ise Python; `review/export` önce `front.export` (uzak proje), `Local` ise ep-steward yerel kolu, `Python` ise Python. ep-steward POST kancası `front_review` açıkken `pool`/`export` yollarını kaydetmez (yineleme paniği olmasın): ikisi review kancasının İÇİNDEN ona sorulur. Yazan `ok:true` yanıt `/ws`i uyandırır. `X-Cops-Fwd*` başlıklı, `host=` uzak, çok kullanıcı ve yetkisiz istek Python'a/401'e. Test: `copsd/tests/review_route.rs` (5, sahte `ReviewFront`). Geri dönüş: dosyayı sil + restart, YALNIZ `ReviewFront::open_runs()` `false` iken. TEK SÜREÇ şartı: koşucu uçları + reviewer tick'i aynı süreçte (gömen ikili tick'i de buna bağlar).

**Kalan dilim 3b (routes.rs/session_hook.rs'e DOKUNMAZ):** `cops-review-wire`: `ReviewFront` gerçek uygulaması (`WireFront`: `Http` + kimlik başına `Reviewer`/`HttpHost` + `RemoteOps::export_findings`), `RealRemoteReviewIo` (cops-hosts vekil).

## Bağlama, dilim 3b-1 (15 Ara 2026, rs-prov): `WireHttpHost` + `WireFront`

`cops-review-wire` `src/front.rs`. `WireHttpHost: HttpHost`: kimlik başına `Reviewer` KURAR ve önbelleğe alır (`ReviewStore` + `WireSettings`/`RealReviewEnv` + `Runner` + `RemoteOps` [`settings.bind_remote`] + `RunnerOps` + `Side` + `Tick`; bellek durumu süreç boyunca aynı nesnede), `HttpCfg`/`TickCfg` her çağrıda `steward_config(sid)`ten (`front::tick_cfg`/`http_cfg`, `Config` alan eşlemesi). `steward_ids`/`role`/`reviewer_ids` ayardan (`Reader`), `remote_where_rows` (`remote_projects` -> `{project,host,where,local_path}`, boş karar `ask`), `owned`/`project_host` = `StewardOwnership`, `remote_denied`/`remote_verify` = `RemoteOps` delegesi, `lenses` = `WireCore::lenses()`, `ext_status` = `not_loaded` ya da `with_ext_status` (copsd-ent). `WireFront: ReviewFront`: `get/post` = `Http`; `export` yalnız UZAK proje (`RemoteOps::export_findings`, tür tablosu ep-steward `kind_of` ile aynı, `only` = `cops_review_core::export::is_decision`); kimlik yok/default/reviewer değil, brain, bilinmeyen tür, nesne olmayan gövde = `Python`; yerel proje = `Local`; geçersiz proje adı = Python'la aynı hata; `open_runs` = her reviewer kimliğinde `guards::open_runs` (kurulamayan kimlik = açık say). Tick için `WireHttpHost::tick(sid)` (gömen ikili zamanlayıcıya bağlar, HTTP yüzüyle AYNI nesne). Test: `tests/front.rs` (5, gerçek `Http` + kimlik başına gerçek nesneler, sahte uzak G/Ç).
**TODO(copsdev) (bu dilimde bağlanmayanlar):** (a) `WireSideHost::notify_phone` `Ok(false)` (ntfy kancası yok), (b) `WireSideHost::export_local` hata döner: `review_auto_export` açıkken tick otomatik yerel dışa aktaramaz (elle `review/export` ep-steward yerel kolu çalışır), (c) `verdict_reader` yok (oturum kipi doğrulaması C8), (d) `ExportCfg.lang` `steward_config.lang`.
**Sıradaki dilim 3b-2:** `RealRemoteReviewIo` (cops-hosts asenkron vekil; `WireHttpHost::new` `Arc<dyn RemoteReviewIo>` alır, şimdilik testte sahte) + uçtan uca (gerçek copsd + `WireFront` + sahte uzak host).

## Bağlama, dilim 3b-2 (15 Ara 2026, rs-prov): `RealRemoteReviewIo` + uçtan uca

`cops-review-wire` `src/remote_io.rs`: `RealRemoteReviewIo: RemoteReviewIo` = `cops-hosts` `Federation` (`client.proxy_action/proxy_get`, `source.load()`, `book` durum defteri) + `Breaker` + tokio `Handle` (senkron koşucu iş parçacığından `block_on`; çalışma zamanı iş parçacığından `block_in_place`, çok iş parçacıklı çalışma zamanı ister). İstekler `Caller::Unbound` (imzasız), GET `dedup:false`, kayıtlı token yalnız vekilde, çağıranın `host/token/ticket` parametresi uzağa gitmez, giden gövdede `host=local`. `status` = `StatusBook::cached` + `last_ok_at` (poller önbelleği; ağa gitmez, yoksa `None`), `host_known` = kayıt var mı, `remote_actions(sid)` = `steward_config(sid).remote_actions` (uzak eylem kapısı sahibin kimliğine bakar: tek sahipli projede `default`), `owner_of` = `remote::ops::owner_of`, `log_event` = engine `Reader::append_log`. `remote_ref` YALNIZ adı tam eşleşen kol (çalışan satır ya da klasörlü satır; çalışan ad çiftlenmesi belirsiz = boş): TODO(copsdev) `state.owned` izlenen oturum + proje anahtarı çözümü (`oiso` -> `oiso20261017`) dünya gerektirir, yok; eşleşmezse `("","")` ve dışa aktarım reddedilir (kapalı yön).
Test `tests/remote_io.rs` (3): GERÇEK `HostClient`/`Federation::poll_once` + `RealRemoteReviewIo` + `WireHttpHost`/`WireFront` (gerçek `Http`, `RemoteOps`, `Runner`) YEREL sahte HTTP panele (127.0.0.1, std iş parçacıkları, gerçek host'a gitmez): durum önbelleği + `remote_ref`, GET/POST vekili (token yalnız sorguda, `host=local`, bilinmeyen host'a istek GİTMEZ), taşıma hatası (`<host> unreachable:`, token sızmaz), `review/export` uzak projede uçtan uca (okuma -> TODO.md'ye ekleme -> yazma -> geri okuma doğrulaması, bulgu `exported`). Gerçek copsd ile koşu YOK: `copsd` bu crate'e bağlanamaz (preserve_order, rs-b0 R1); rota kancası `copsd/tests/review_route.rs`te (sahte `ReviewFront`) denetli, gömme copsd-ent'te copsdev'in.
**copsdev'e kalan (C9):** `copsd-ent` `Hooks::review` gömmesi (`WireHttpHost::new` + `RealRemoteReviewIo::new` + `Federation` canlı paylaşımı: poller `StatusBook`/`Breaker` aynı örnek olmalı), `RealReviewEnv::project_head`, kimlikler arası tek yuva tablosu (liste 8), `notify_phone`/`export_local`/`verdict_reader`, `remote_ref` dünya kolu, `with_live_cwd`, canlıda 7 gün.

## Bağlama, dilim 4 (15 Ara 2026, rs-prov): kalan bağlama maddeleri

`RealReviewEnv::project_head` (git `rev-parse HEAD`, `Exec` kapısı, `with_exec`; `localcopy::project_head` zaten Python kehanetli parite altında). Kimlikler arası TEK yuva tablosu: `Runner::with_slots` + `WireHttpHost` tek `Arc<SlotTable>` (Python `_ACTIVE`), `WireHttpHost::runner(sid)`. `WireSideHost::notify_phone` = ortak `ntfy_topic.txt` + engine `ntfy::plan/send`; gönderici `with_ntfy_sender` ile değişir (testler gerçek bildirim ATMAZ). `RealRemoteReviewIo::remote_ref` dünya kolu (`_remote_key` + `_remote_project_rows`: `oiso` -> `oiso20261017`, `World.resolve/select_rows`, `default` kimliği dünyası; `state.owned` kolu reviewer yolunda yok çünkü Python `sid`siz çağırır; belirsizlik kapalı yön). Kancalar: `with_live_cwd` (`WireTickHost`e iletilir), `with_verdict_reader`, `with_local_export`.
**HÂLÂ KANCA (gerçek gövde yok):** `export_local` (`by="auto"`: `export_sensitive` + `_redacted_row(by)` ep-steward'da yok, geri alınamaz yazım; ya ep-steward'a `by=auto` taşınır ya copsdev kancayı bağlar), `verdict_reader` (canlı oturum görünümü + son asistan metni, C8), `with_live_cwd` varsayılanı (canlı filo). copsdev'e kalan: `copsd-ent` gömmesi, canlıda 7 gün.

## Bağlama, dilim 5 (15 Ara 2026, rs-prov): `export_local` (by="auto") + `verdict_reader` gövdeleri

**export_local:** `cops-ep-steward` `post::export_findings_local` + `AutoRules` (Python `web_review.export_findings(by="auto")`: `export_sensitive` bulgusu atlanır, gövdede gizli desen varsa gövde çıkar, kayıtta `exported_by`, günlükte `by`). Kurallar işlev olarak çağıranın (review-run `side::export_sensitive/body_sensitive`; ep-steward review-run'a BAĞLI DEĞİL, yalnız dev-bağımlılık). `by="auto"` iken kural yoksa `None` (kapalı yön). Parite: `cops-ep-steward/tests/review_export.rs` yeni 7 `auto:` senaryosu GERÇEK `web_review.export_findings` ile bayt bayt (files/dual/db). `WireSideHost::export_local` varsayılanı artık gerçek (kanca `with_local_export` yine önceliklidir); belirsizlik (klasör çözülemedi, maskeleme kanıtlanamadı) = `Err` (tick `review_auto_export_failed`, diske yazılmaz). Geçici dizinde uçtan uca birim test (gerçek git deposu, gizli değerli bulgu atlanır).
**verdict_reader:** `WireVerdictReader` (`verdict.rs`): sahip (`ownership_index`) -> sahibin dünyası -> `cops-procscan::find_sessions` (CPU yok) -> `gate::project_for_session` -> TEK oturum ise `Live::last_assistant_text`. Yeni `cops-providers` `Live::last_assistant_text` claude'da transkripti SONDAN okur (`claude_last_answer_tail`, pencere x4, tavan 256 MiB; baştan ayrıştırma yok); diğer CLI'lar `last_exchange`. Varsayılan olarak `WireHttpHost` bunu kurar (`with_verdict_reader` önceliklidir). Sapma: Python fleet satırından da görünüm kurar (süreci bulunamayan "running" kayıt boş metin); burada süreci bulunamayan sayılmaz (sonuç `None`/boş, doğrulama uygulanmaz). Pozitif yol (gerçek canlı oturum) TESTLENMEDİ (gerçek claude süreci gerekir); negatif yollar testli, tail okuyucu birim testli.
Hâlâ copsdev: `with_live_cwd` varsayılanı, `copsd-ent` gömmesi, canlıda 7 gün.
