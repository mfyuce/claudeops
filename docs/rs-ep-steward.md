# rs-ep-steward: değnekçi/review salt okuma uçları (Rust dalga 2, İz B4, ilk dilim)

Dal `rs/tmux`, taban `949608e5`. Plan `docs/rust-wave2-plan.md` bölüm 2 (R1-R6) ve 3 (B4). Canlıya ALINMADI.
Crate `rust/crates/cops-ep-steward` (`cops-steward-core`a bağlı DEĞİL), kayıt `copsd/src/routes.rs::register_steward`.

## 1. `/api/steward/` GET yollarının sınıfı (`web_steward._GET_PATHS`, 26 yol)

Satır numaraları taban commit'teki `py/claudeops/commands/{web_steward,web_review}.py`.
Sınıf: **dosya** (yalnız dosya/DB), **süreç** (Python süreç belleği, canlı süreç taraması, ağ ya da alt süreç:
Python'da kalmalı), **yan etki** (GET yazıyor/tetikliyor).

| Yol | Sınıf | Kod kanıtı | Durum |
|---|---|---|---|
| `log` | dosya | `http_log` 6420 -> `steward.tail_log` (`log.jsonl` okur; DB kipinde de dosya) | **taşındı** |
| `quota` | dosya | `http_quota` 8227: `load_settings().steward_quota` + `statedocs.read_json("steward/quota")` | **taşındı** |
| `digests` | dosya | `http_digests` 8546: `os.listdir`/`stat` (`daily/`, `workspace/tours/`) | **taşındı** |
| `digest/file` | dosya | `http_digest_file` 8582: dosya + `rv.redact_secrets` | **taşındı** |
| `review/findings` | dosya | `http_review_findings` 8866 -> `list_findings` 2649: `rv.load_findings` | **taşındı** |
| `review/models` | dosya | `http_review_models` 9072: `rv.load_history` + `model_health` + ayar | **taşındı** |
| `projects` | dosya | `http_projects` 6241: `load_projects` + `load_cards` | kaldı: `Project` dataclass zorlaması (`_from_dict`) steward modelinde |
| `questions` | dosya | `http_questions` 6258: `load_questions` + `asdict` | **taşındı** (7 Ara, `lists.rs`); Danış biçimi (`all`/`since`) hâlâ `cops-local` (önce `try_local`) |
| `ideas` | dosya | `http_ideas` 6267: `load_ideas` + `asdict` | **taşındı** (7 Ara, `lists.rs`) |
| `summary` | dosya | `http_summary` 3573 -> `summary_text`: log, soru/fikir, state, `orphan_summary` | kaldı: günlük özet üretimi steward çekirdeği |
| `card` | dosya | `http_card` 8371: `load_card` (+ `load_projects`) | **taşındı** (yalnız `default` kimlik; başka kimlikte proje sahipliği için Python) |
| `services` | dosya | `http_services` 8760: `services.json`, iş kayıtları, token dosyası `stat` | kaldı: aday değildi (token yolu/izin metni) |
| `review/file` | dosya | `read_review_file` 2626: `reviews/` altı dosya | **taşındı** (7 Ara, `reviewfiles.rs`) |
| `review/io` | dosya | `read_io` 719: `reviews/` altı `.io.jsonl` | **taşındı** (7 Ara, `reviewfiles.rs`) |
| `review/lessons` | dosya | `http_review_lessons` 8871: `sl.read_lessons` + tüm kimliklerin `state`i | kaldı: `steward_lessons` taşınmadı |
| `jobs` | yan etki | `http_jobs` 8478: `refresh=1` yoklar ve yazar (`_refresh_jobs_bounded` 8451), `kinds=1` ağ isteği; düz okuma dosya | kaldı |
| `directive/status` | yan etki | `http_directive_status` 7678: bellek `_DELIVERIES` (7633); `_deliveries_load` `queued` kaydı `failed` yapar | Python |
| `state` | süreç | `http_state` 6177: `find_sessions`, uzak önbellek, `ctx.recent`, `ctx.idle_why` | Python |
| `list` | süreç | `http_list` 6151 -> `summary()` (5 sn bellek önbelleği, `ctx.last_tick`, beyin süreç taraması) | Python |
| `context` | süreç | `http_context` 6437: canlı oturum, sağlayıcı, uzak okuma, git alt süreci | Python |
| `cards` | süreç | `http_cards` 8351: `busy = _CARD_LOCK.locked()` | Python |
| `file` | süreç | `http_file` 6483: proje klasörü canlı oturum/roster'dan, uzak projede ağ | Python |
| `review/state` | süreç | `review_state` 2578: `running_keys` (bellek `_JOBS`), `current_targets` (model listesi), yuvalar, eklenti | Python |
| `review/live` | süreç | `read_live` 874: `current_targets`, `running_keys` | Python |
| `review/chat` | süreç | `read_chat` 778: `running_keys` | Python |
| `review/runs` | süreç | `review_runs` 829: `running_keys`, `_pid_tree` | Python |

## 2. Python'a bırakma mekanizması

`cops-proxy`: `RouteHook::may_pass` + `handle_or_pass` (varsayılanları eski davranış). Panel kimlikli kayıtta kanca
kimlik denetiminden SONRA dosyayı okuyup `None` dönebilir; istek gövdesine dokunulmadan Python'a gider (sayaçta
`python`). Panik/süre aşımı da Python'a düşer. Test: `cops-proxy/tests/route_table.rs::passing_hook_answers_or_forwards_after_auth`.

| Python'a bırakılan durum | Kod |
|---|---|
| çok kullanıcı (`multi_user`), uzak `host`, `X-Cops-Fwd*` başlığı | `StewardHook::route` |
| tanımsız/geçersiz `steward` kimliği (`unknown steward` yanıtını Python verir) | `store::sid` |
| ayar okunamıyor/bozuk (kimlik ya da `quota` ayarı gerektiğinde) | `store::settings` |
| depo bozuk, eşlenmemiş vekil, UTF-8 değil; DB açılamıyor; `dual`da bozuk ayna (Python yedek alır) | `store::load` |
| `log`: pencerede Rust'ın ayrıştıramadığı satır ya da `i64` dışı sayı; 64 MiB üstü dosya | `log::answer` |
| `review/findings`: sonlu olmayan sayı (`_finite_only` günlüğe yazar), `i64` dışı sayı, sıralama alanı ondalık/dizi/nesne | `review::findings` |
| `review/models`: `pair`/`status` dize değil, `at` `i64` dışı | `review::models` |
| `digest/file`: maskelemenin ayrışabileceği metin (aşağıda) | `digests::redaction_matches_python` |

## 3. Kimlik ve çok kullanıcı

Python: `action_for("GET", "/api/steward/...")` = `steward.use`, kaynak `steward=<sorgu ya da default>`
(`authz.py` `resources_from`); yanıtlar `filter_status` ile süzülmez. Tek kullanıcıda vekil `web.token` denetimi yeterli
(`RouteTable::get`). Çok kullanıcıda hiçbir istek üstlenilmez.

Not (ana oturum denetimi, 5 Ara): `multi_user` = "copsd'ye `LocalAuth` kancası takılı". `copsd-ent` kancayı YALNIZ
`ent_multi_user` açıkken takar (`build_hooks`: kapalıyken `Hooks::default()`; canlı front günlüğü 5 Ara 07:53
"ent_multi_user kapalı: yerel uçlar copsd ile aynı"). Canlıda bayrak kapalı olduğu için bu uçlar canlıda Rust'tan
cevaplanır; çok kullanıcı açılırsa Python'a döner.

## 4. Eşleme tablosu

| Python | Rust | Durum |
|---|---|---|
| `_ctx_for(qs).sid` (ilk boş olmayan değer, `strip`, ayarlı kimlik) | `store::sid` | eş; bilinmeyen -> Python |
| `quota` kimlik seçmez | `quota::answer` sorguyu okumaz | eş |
| `int(g("n","50"))`, `ValueError` -> 50, 1..500 | `log::answer` | eş |
| metin kipi `readlines()[-n:]` (yalnız `\n`, `\r\n`, `\r`), UTF-8 olmayan satır atlanır, sözlük olmayan atlanır | `log::lines` | eş |
| `quota_config()`, `MODES`, `DAYS`, `state` sözlük değilse `null` | `quota::answer` | eş |
| `_DIGEST_NAME_RES` (`\d` Unicode, `$` sondaki `\n`), symlink/dizin atlanır, `mtime` kayan nokta, ters kararlı sıra, 60 | `digests::{Kind::group, rows}` | eş |
| reviewer kimliğinde boş liste / `not found`; denetim sırası (`bad digest name` önce) | `digests::{list, file}` | eş |
| 256 KiB, `decode("utf-8","replace")`, `truncated`, `redact_secrets` | `digests::file` + `cops_review_core::redact` | eş (süzgeçten geçen metin) |
| `_reviewer_cfg` red metni | `review::reviewer` | eş |
| `list_findings`: süzgeç, `dict(v, id=k)`, `str()` üçlü sıralama | `review::findings` | eş |
| `model_health(load_history)`, `excluded`, `health_digest` (tr) | `review::models` | eş |
| `load_history`in R10 göçü (yalnız bellek, `pairs`) ve `_log_bad` | yapılmaz (çıktıyı etkilemez; R2) | fark |
| `_corrupt_backup` | yazılmaz; o durum Python'a | eş |
| `statedocs` içe aktarma/uydurma, `_DIRTY` | salt okuma (`docs/rs-ep-state.md`) | fark (B1 ile aynı) |
| ayar: süreç içi son iyi `store_backend` | bozuk ayarda Python'a (kimlik/kota); kip `StateDocs` kuralı | eş |

Testler: `cops-ep-steward/tests/{log_quota,digests,review}.rs` gerçek `web_steward.http_get` çıktısıyla bayt bayt
(files/dual/db, geçici `CLAUDEOPS_DIR`/`HOME`), Rust okumasının dizine yazmadığı anlık görüntüyle;
`redaction_every_accepted_codepoint` süzgeçten geçen her kod noktasını (0..0x3FFFF) sırların yanına koyup karşılaştırır.

### Maskeleme süzgeci

Python `re` ile Rust `regex` `\w`/`\b` kararı birleşik işaret, bağlayıcı noktalama, ZWJ, `No`, alfabetik sembol ve
Unicode 13 sonrası atanan harflerde ayrışır. `digest/file` yalnız Latin/Yunan/Kiril/Arap, genel noktalama, ok/kutu/sembol
ve temel emoji bloklarındaki metni cevaplar; diğerleri (ör. `U+FE0F` taşıyan emoji, CJK, ayrık aksan) Python'a.

## 5. Bulgular (Python)

`steward._mask_credentials` tırnak sınıfı `[\"'`]` ham dizede yalnız tırnakları kabul eder; Rust `cops-credmask` aynı
yerde ters bölüyü de kabul eder (ikisi "birebir" diye belgelenmiş). Sonuç: JSON içinde kaçışlı yazılmış
`{\"parola\": \"<değer>\"}` metnini Python `redact_secrets` MASKELEMEZ (uydurma değerle koşuldu), Rust maskeler.
DÜZELTİLDİ (`e3ace598`, 5 Ara): Python kalıbı da ters bölüyü kabul ediyor, `consts_gen.rs` yeniden üretildi.
`digest/file`ın ters bölü süzgeç kuralı (`CRED_BACKSLASH`) ihtiyat olarak duruyor.

## 6. Canlıya alma ve geri dönüş

B1 kalıbı (`docs/rs-ep-state.md`): önce `front_force_proxy`ye `/api/steward/log`, `/api/steward/quota`,
`/api/steward/digest`, `/api/steward/review/findings`, `/api/steward/review/models` + `kill -HUP`; derle; front restart;
parite (`cops-parity/requests/endpoints.json`, 8 yeni istek); önekleri sil. Canlıda `copsd-ent`, `ent_multi_user` kapalı:
`expect: local` istekleri `local` dönmeli (bölüm 3 notu).

## 7. Doğrulanmayanlar

- Canlı çift paritesi, canlı veriyle koşu, `/api/front/stats` sayaçları.
- `copsd-ent` derlemesi (trait'e varsayılanlı iki yöntem eklendi) ve enterprise e2e.
- Panelin (tarayıcı) Değnekçi sekmesi.

## 8. İkinci dilim (7 Ara, rs/stew): `questions`, `ideas`, `card`

`cops-ep-steward/src/lists.rs`; testler `tests/lists.rs` (files/dual/db, gerçek `http_get` ile bayt bayt). `Question`/`Idea`
dataclass alanları sırayla yazılır: eksik alan varsayılanı alır, bilinmeyen alan düşer; ZORUNLU alan (`project`/`text`/
`created_at`, fikirde `text`/`created_at`) eksikse Python `TypeError` verir, Rust Python'a bırakır. `id` yok/yanlış kayıt atlanır.
Sonlu olmayan/`i64` dışı sayı, bozuk depo, bilinmeyen kimlik: Python'a. `card`: kartlar kimlikler arasında ORTAK
(`steward/cards/`); `steward=<başka>` Python'a (sahiplik `load_projects(sid)`).
Davranış notu: `GET /api/steward/questions` DB dosyası olmadan da rota tablosundan cevaplanır (Danış `all`/`since` biçimi
`cops-proxy::try_local` ile önce işlenir, değişmedi). `questions` ve `ideas` `statedocs` kipini (files/dual/db) `store::load`
ile izler; `cops-local`ın bayat DB okuması YALNIZ Danış biçiminde kaldı (TODO B4 maddesi açık: Danış biçimi de `store::load`a).

Python'da kalanlar (süreç/yan etki/model): `projects` (`_project_dict` + kartlar), `services`, `summary`, `review/file|io|lessons`
(sonraki dilim adayı: `review/file`, `review/io` yol kaçışı + `FILE_MAX_CHARS`), `state`, `list`, `context`, `cards`, `file`,
`jobs`, `directive/status`, `review/state|live|chat|runs`.

## 9. Danış okuması tekleşti (7 Ara, rs/stew)

`cops-local::questions_with(read, query)` belge okuyucusu alır; copsd `Proxy::with_local_reader` ile `cops_ep_steward::store::load`
(durum kipi: `files`/`dual`te DOSYA, `db`de DB, şema denetimi, bozuk ayna Python'a) bağlar. Okuyucu varken `claudeops.db` dosyası
şart değil (`files` kipte DB yoksa Danış ucu da açık). Okunamayan belge Danış'a 503 (Python'a düşmez: biçim farkı). Okuyucusuz
`cops_local::questions(db, ..)` aynen kaldı (kütüphane testleri). Test: `copsd/tests/danis_docs.rs` (files+bayat DB, files DB'siz,
dual, db).

## 10. `review/file`, `review/io` (7 Ara, rs/stew)

`reviewfiles.rs`; testler `tests/reviewfiles.rs` (files/dual/db, gerçek `http_get` ile bayt bayt). Yol denetimi Python ile aynı:
`cops_state::paths::realpath` (CPython `posixpath`), `..` bileşeni (`\` `/` sayılır), NUL, mutlak yol, sembolik bağ kaçışı (içeri bağ
okunur, dışarı bağ `path outside reviews`), dizin/olmayan = `not found`. `file`: metin kipi (`\r\n`/`\r` -> `\n`), `errors="replace"`,
200000 KARAKTER sınırı + `truncated`. `io`: `offset` Python `int()` kuralı, pencere son 512 KiB, pencere satır ortasında başlamaz,
yarım son satır sonraya, `reset`. Python'a bırakılanlar: 64 MiB üstü dosya, okurken boyutu değişen dosya, `str.splitlines()`in
`\n` dışında böldüğü karakter (`\r`, `\x0b`, `\x0c`, `\x1c-\x1e`, `\x85`, `\u2028/9`) taşıyan pencere, NaN/Infinity/eşlenmemiş
vekil kaçışı/derin iç içelik/`i64` dışı sayı içeren satır. Python'un da reddedeceği bozuk satır Rust'ta ham (`raw`) olay olur.
`review/chat` (aynı dosya + `io_to_messages` + canlı koşu durumu) ve `review/live` süreç belleğine dayandığı için Python'da.

## 11. Üçüncü dilim değerlendirmesi: kalan dosya/DB tabanlı GET'ler (7 Ara)

Taşınmadı (her biri ayrı bir Python modülünün/modelin Rust eşini ister, parite maliyeti getirisini aşıyor; panel sıkça yoklamıyor):
- `projects`: `Project` dataclass (`normalize_host`, `PHASES`, `coerce_bool`) + `card_one_liner` + `load_cards`; `state` ile aynı proje sözlüğü.
- `services`: `steward_jobs` (`load_services`, `token_file_path/warning`, `is_open`, tüm kimliklerin işleri) + token dosyası izin metni.
- `review/lessons`: `steward_lessons` (`read_lessons`, `lesson_rows`, `target_project`) + tüm kimliklerin `state`i.
- `summary`: `summary_text` (günlük özet, `orphan_summary`).
Hepsi `cops-steward-core`/yeni crate ile ayrı iz işi (sahip kararı gerekmez; sıra: `services` < `review/lessons` < `projects`).

## 12. C4 sınıflaması: `/api/steward/*` POST 41 yol (7 Ara, rs/stew; kod YOK)

Plan `docs/rust-wave3-plan.md` C4 "ilk iş". Yöntem: `web_steward.POST_PATHS` işleyicilerinden çağrı grafiği (4 düzey) çıkarıldı,
motor işaretleri arandı (`ctx`, `_DELIVERIES`, `_CARD_LOCK`, iş parçacığı, tmux gönderimi, ntfy, varaka, uzak host, süreç
tarama, `save_settings`), kısa işleyiciler elle okundu. Sınıflar: **D** = yalnız `steward/*` belgesi/dosyası, motor belleğine
dokunmaz; **D+** = D + canlı oturum/sahiplik çözümü (`cops-procscan`, roster, `World`); **A** = `settings.json` yazımı (ayar yazma
ailesi Rust'a geçince; C4'ün değil); **M** = motor (iş parçacığı, teslim, tmux, ntfy, uzak); **X** = dış/uzak yan etki.

| Yol | Sınıf | Kanıt / yazdığı yer | Not |
|---|---|---|---|
| `loop-reset` | D | `state.json` (`steward_lock(sid)` altında oku-değiştir-yaz) + `log_event` | `_human_only` kapısı |
| `idea` | D | `ideas.json` (`update_idea`/`add_idea`, `steward_lock`), `load_projects` okuma | |
| `job/ack` | D | jobs belgesi (`mark_delivered`, `steward_lock`) | `find_job` okuma |
| `service/add` | D | makine geneli servis kaydı (`ownership_lock`) | token değeri yok, yalnız yol; izin uyarı metni Python eşi |
| `service/rm` | D | servis kaydı + TÜM kimliklerin işlerini okur (`http_services`) | |
| `review/finding` | D | `web_review.decide` (`findings.json`; iş parçacığı/ağ yok) | `_reviewer_cfg` |
| `review/bulk` | D | `web_review.bulk_decide` (`findings.json`) | |
| `review/lesson` | D | `ucli-lessons.md` + alıcı `state` | `_reviewer_cfg` |
| `skip` | D+ | `state.json` (`last_directive_at`, `skip_seen`) AMA anahtar `_resolved_local_name`: `_live_sessions` -> `_scan` (canlı süreç taraması) + `_world`/sahiplik indeksi + instance `blueprint` | 7 fallback ile en sık; çözüm Rust'ta `cops-procscan` + `World` eşi ister |
| `note` | D+ | `upsert_project` (`projects.json`, `ownership_lock` + `steward_lock`), `valid_name` | sahiplik kuralı (başka kimlik) |
| `project/remove` | D+ | `remove_project` (`projects.json`, sahiplik) | |
| `identity/transfer` | D+ | iki kimliğin `projects.json`u + `_project_for_session` (canlı oturum) | |
| `config`, `quota`, `enable` | A | `save_settings` (`settings.json`) + `log_event` | ayar yazma ailesi; `actor=brain` reddi ve alan doğrulama tabloları Python eşi |
| `review/exclude` | A | `save_settings({"stewards": {sid: {"review_excluded"}}})` | |
| `identity/create`, `identity/remove` | A | `settings.json` + kimlik dizini (`.removed/` taşıma) + (remove) süreç taraması | |
| `panic` | D | `steward/PANIC` dosyası (`set_panic`) | motor her tick'te okur; küçük |
| `review/pool` | M | `web_review.pool_action`: `running_keys` (bellek `_JOBS`), `cancel_all`/`_killpg`, uzak proje | C9 |
| `review/where` | X | `web_review.set_where`: `remote_projects` | C9 |
| `review/run`, `review/cancel`, `review/verify` | M | koşucu iş parçacığı, `_JOBS`, proje oturumuna teslim, süreç öldürme | C9 |
| `review/export` | X | proje `TODO.md`/`TOBEDECIDED.md`/`RTODO.md` yazımı + git + uzak `files/write` | C9 |
| `idea/export` | X | proje dosyalarına yazım + uzak | C8 |
| `project` (upsert) | M | host doğrulama (uzak), roster/model, ntfy, iş parçacığı | |
| `register`, `ask`, `answer` | M | tmux teslimi, ntfy, `_DELIVERIES`, uzak yazım, iş parçacığı (`answer` 55 işlev) | |
| `directive`, `restart`, `stop`, `handover`, `brain`, `up`, `shutdown`, `tick`, `tour`, `cards/refresh`, `job/submit` | M | `ctx`, `_DELIVERIES`, `_CARD_LOCK`, tmux/spawn, varaka, iş parçacığı | C8 |

Sayım: D 9 (`panic` dahil), D+ 4, A 6, M ve X 22. **C4 kapsamı (motor dışı, belge)**: D'nin 9'u önce; D+ dört uç sahiplik ve canlı
oturum çözümü Rust'ta tamamlanınca (`skip` ilk).

**Motorla yarış kanıtı (plan C4 kabul koşulu).** `state.json` yazarları Python'da (43 `save_state`) hep `steward_lock` =
`fcntl.flock(LOCK_EX)` (`<kimlik>/.lock`, `StewardPaths.lock`) altında okur-değiştirir-yazar; HTTP işleyicileri de aynı. Rust
`cops-state::FileLock` da `flock` (yeniden girilebilir). Aynı kilit dosyasını alan Rust yazımı, Python motorunun yazdığı
bayttan farklı bir okuma-değiştir-yaz yarışı doğurmaz; motorun kilit DIŞINDA `load_state` tutup sonradan `save_state` ettiği yer
(var mı, grep ile 43 yerin tek tek taranması) YAPILMADI: C4'e başlarken ilk iş. Bellekte yaşayan alanlar (`ctx.recent`, `ctx.idle_why`,
`_DELIVERIES`) `state.json`da değildir ve D sınıfı uçlar bunlara dokunmaz.

**Önkoşullar (kodlamayı engelleyen):** C0 (`RouteTable::post`, gövde/yetki sırası, K5 olayı) ve C3 (yayın uyandırma) henüz yok
(`cops-proxy::routes` yalnız `get`). Bu belge C0'a kadar kodsuz kalır. C0 gelince sıra: `loop-reset`, `idea`, `job/ack`,
`service/add|rm`, `review/finding|bulk|lesson`, `panic`; her uç için "Rust yazdı, Python okudu" + "Python yazdı, Rust okudu" +
`flock` çekişme testi + Y6 kuru koşu. `/api/steward/state` motorla (S3).

## 13. C4 hazırlığı (7 Ara, rs/stew): kilit taraması ve kırmızı vektörler

**Kilit taraması** (AST: `web_steward.py`, `steward.py`, `steward_jobs.py`, `steward_quota.py`, `web_review.py`, `review.py`; her `save_state`
çağrısı için "`steward_lock` bloğu içinde mi, blok aynı bloğun içinde `load_state` ile yeniden okuyor mu"):
- `web_steward.py`deki `save_state` çağrılarından (şablonlar dahil 43 metin eşleşmesi) biri dışında hepsi `with steward_lock(...)` bloğunda VE blok içinde yeniden okuyor (kilit dışı ilk `load_state` sonradan
  kilit içinde tazelendiği için güvenli: ör. `_tick_once_inner`, `_apply`, `run_tour`, `_give_directive_impl`, `shutdown_tick`).
- 2 çağrı (`steward._clear_project_state`, `_drop_no_work_record`) bloksuz ama belgelerine göre ÇAĞIRAN kilidi tutar (yeniden girişli);
  çağıranlar elle doğrulandı, kilit altında.
- **1 gerçek bulgu:** `web_steward._mark_reviewer_tick` kilitsiz oku-değiştir-yaz yapıyordu (reviewer kimliklerinin `state.json`u): Rust
  ya da HTTP işleyicisi aynı anda `loop_guard`/`lessons_*` yazarsa ezilirdi. DÜZELTİLDİ (`fdb6b634`, Python `fix:`, kırmızı-yeşil test).
Sonuç: motor `state.json`u kilit altında okur-değiştirir-yazar; aynı `flock` dosyasını alan Rust yazımı güvenli (Y1/Y2). Bellekte yaşayan
alanlar (`ctx.recent`, `ctx.idle_why`, `_DELIVERIES`, `_LOG_SEEN`) belgede değildir.

**Tasarım bulguları (kodlamadan önce karar gerekir)**
1. `log_event` süreç belleğinde tekilleştirir (`_LOG_SEEN`, 15 dk, içerik özeti): Rust'ın yazdığı satırı Python bilmez ve tersi;
   ikisi aynı olayı yazarsa tekrar satır çıkar (zararsız, denetim izi). Rust `logdedup` eşi `cops-steward-core`da var ama B0 kararıyla
   `copsd`e BAĞLANMAZ (`preserve_order`): ya `cops-ep-steward` kendi küçük eşini taşır ya B0 yeniden açılır (sahip kararı, C4 kodundan önce).
2. `log_event` ayrıca `statedocs.mirror_log` ile DB'ye yansıtır (db/dual kipte).
3. Python işleyicileri bitince `invalidate_summary()` çağırır (`list`/`summary` 5 sn önbelleği). Rust'a geçen POST bunu çağıramaz:
   `GET /api/steward/list` en çok 5 sn bayat kalır (yayın uyandırma C3 ile aynı sınıf; kabul edilebilir mi, karar gerekir).
4. `service/add` D değil D+: `ownership_index` (rezerve ad + proje çakışması), `validate_url`, token dosyası `abspath/isfile`. `D_PATHS` 8 yol.
5. Bozuk depo (`*.corrupt-<ts>` yedeği + `diag.log`) ve bilinmeyen kimlik Python'da kalır (Rust `None`, hiçbir şey yazmaz): vektörlerde
   `PY_ONLY`.

**Hazır vektörler** (`cops-ep-steward/tests/post_d.rs`, 8 yol, 45 senaryo, files/dual/db): her senaryo iki yalıtılmış dizinde, Python
(`http_post`, `time.time`/`strftime`/`_new_id` sabit) ve Rust (`post::handle(docs, path, query, body, Clock)`) için koşar; yanıt ve
yazılan belgeler (dosyalar, `.lock` içeriksiz, `diag.log` yalnız varlık, dual/db `docs` satırları) bayt bayt karşılaştırılır.
`python_side_is_deterministic` (açık) vektörlerin Python tarafını, `unknown_steward_passes_without_writing` Python'a bırakma sözleşmesini
doğrular. `d_class_parity_with_python` `#[ignore]` ve KIRMIZI (`post::handle` hep `None`): `cargo test -p cops-ep-steward --test post_d -- --ignored`.
Kodlama C0 (`RouteTable::post`) + C3 sonrası; o güne dek `copsd`e bağlanmaz, `cops-proxy`ye dokunulmaz.

## 14. C4 kararları (cops, 7 Ara 18:3x; sahip adına)

- **(a) Log tekilleştirme:** eşi `cops-ep-steward` içinde yaşar (`cops-steward-core`a BAĞLANMAZ, B0 kararı sürer). Süreç başına bellek içi
  küme (Python `_LOG_SEEN` ile aynı anahtar `(log, event, name|project)`, içerik özeti sha1 ilk 16 hane, pencere `LOG_DEDUP_SECONDS`,
  `LOG_DEDUP_EXEMPT` ve `*denied` olayları hep yazılır, 4000 kayıt sınırı). Python `_log_dedup` ile PARİTE testi (aynı olay dizisi,
  aynı yazılan/bastırılan satırlar ve `repeated`/`repeated_prev` alanları). Python ve copsd AYRI süreç: süreçler arası tekrar satır
  olabilir; KABUL (tekilleştirme yalnız günlük gürültüsü içindir, denetim izi değildir).
- **(b) Özet önbelleği bayatlığı KABUL DEĞİL:** sahip panelde "temizle" deyince eski listeyi görürse "çalışmadı" sanır. Python `list`/`summary`
  5 sn önbelleği belgenin sürümüne bağlanır (DB kipinde `user_version`/satır sürümü, dosya kipinde `stat` mtime+boyut), ucuz `stat` ile
  geçersiz kılınır: Rust yazınca bir sonraki okuma tazeler. Bu bir Python `fix:` (yeni uç YOK, Y3'ün istisnası). Olmuyorsa ölç, nedenini
  yaz, sonra 5 sn tartışılır. YAPILDI (7 Ara, Python `fix:`): `web_steward._docs_stamp` projects/ideas/questions/state damgasını (DB `_db_stamp`, dosya mtime_ns+boyut) önbelleğe yazar, değişince 5 sn beklenmez; test `test_steward_summary_stamp.py`.
- **(3)** `service/add` D+ (sahiplik indeksi ister), **(4)** bozuk depo ve bilinmeyen kimlik Python'da kalır: ONAYLI.
- Kodlama sırası değişmedi: C0 (rstmux) + C3 sonrası; o güne dek `copsd`e bağlama ve `cops-proxy` dokunuşu YOK.

## 15. Devir 6 Ara (rsstew, ~18:40 +0300, bağlam ~320K → yeni rsstew)

- **Dal:** `rs/stew`, iki remote'ta, `origin/main` (`d6a0bcdc`) birleşik. Birleştirme + canlı deploy `copsdev`'de; canlıya alınmış hiçbir şey bu oturumun değil.
- **Biten:** B4 dilim 1 `979cb2af` (`questions`, `ideas`, `card`); Danış okuması `store_backend` kipine uyar `3348d108` (`cops-proxy`ye
  `Proxy::local_reader` + `with_local_reader` ekledi: rstmux C0 ile çakışabilir); `review/file` + `review/io` `219d4922` (tam Python suite OK,
  7106 test); C4 sınıflaması bölüm 12; kilit taraması + kırmızı vektörler bölüm 13; Python `fix:` `fdb6b634` (`_mark_reviewer_tick` kilit
  altında); kararlar bölüm 14.
- **Sıradaki:**
  - (a) Python `fix:` (C4'ten ÖNCE): `list`/`summary` 5 sn özet önbelleğini belge sürümüne bağla (DB kipinde `user_version`/satır sürümü, dosya
    kipinde `stat` mtime+boyut; Rust yazınca sonraki okuma tazelesin). Önce kırmızı test; olmuyorsa ölç ve nedenini yaz. Yeni uç YOK.
  - (b) C4 kodu, YALNIZ C0 (rstmux) + C3 birleşince: D sınıfı 8 POST (`loop-reset`, `idea`, `job/ack`, `service/rm`, `review/finding|bulk|lesson`,
    `panic`). İskelet `cops-ep-steward/src/post.rs::handle` (hep `None`); kırmızı test `tests/post_d.rs::d_class_parity_with_python` (`#[ignore]`,
    `cargo test -p cops-ep-steward --test post_d -- --ignored`). Aynı işte `cops-ep-steward` içinde log tekilleştirme eşi (süreç başına bellek içi
    küme) ve Python `_log_dedup` parite testi (bölüm 14).
  - (c) Sonra D+ (`skip` ilk: `cops-procscan` + `World` eşi gerekir), C9, C8 (tasarımı Opus alt ajanla).
- **Yasaklar:** C0 birleşmeden `cops-proxy`ye dokunma; `copsd`e bağlama C0+C3 sonrası; `cops-steward-core`u copsd'ye bağlama (B0); ana checkout'a ve
  başka izlerin dallarına yazma; `TODO.md` ana TODO'ya symlink: YALNIZ `>>` ile ekle, `sed -i`/editörle yeniden yazma.
- **Kapı/derleme:** `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TARGET_DIR=~/.cargo-target/rs-stew`; iş bitince
  `rm -rf ~/.cargo-target/rs-stew`; disk %93'ü geçerse yeni derleme başlatma. Rust: `cargo test -p cops-ep-steward -p copsd -p cops-proxy -p cops-local
  -p cops-parity --no-fail-fast`, `cargo clippy ... --all-targets`, `cargo fmt`. Python tam suite: `cd py && python3 -m unittest discover -s tests`
  (~8 dk). `post_d` Python tarafı testi ~60 sn.
- **Açık işler:** B4 kalanı sahipsiz: `services` < `review/lessons` < `projects` < `summary` GET'leri (bölüm 11). `copsdev` birleştirme maddesi
  TODO'da. Açık sahip kararı yok. Açık alt ajan, süreç, sekme, indirme yok.

## 16. C4 saf kısım yazıldı (7 Ara, rs/stew; `copsd`e BAĞLI DEĞİL)

- `cops-ep-steward::post::handle` D sınıfı 8 yolu uyguluyor; `tests/post_d.rs` 45 senaryo x files/dual/db yeşil (`#[ignore]` kalktı). Python
  `steward_lock` ile aynı `<kök>/.lock` dosyasında `flock` (10 sn; alınamazsa `None`), yazım `StateDocs::write` (dosya 0600, dual/db satırı).
- `logwrite.rs`: `log_event` eşi (satır biçimi, `log.jsonl.lock` 2 sn, DB `log` akışı) + `LogDedup` (Python `_log_dedup` paritesi,
  `tests/logdedup.rs`). İçerik özeti sha1 DEĞİL, kanonik dizgenin 64 bit özeti (yalnız süreç içi eşitlik; dışarı çıkmaz).
- Sapmalar/`None` kuralları: bozuk depo (kilit dosyası bile yaratılmadan), sözlük olmayan bulgu deposu, `i64` dışı/sonlu olmayan sayı,
  kilit zaman aşımı, yazım hatası, `TypeError` verecek kayıt, `steward` alanı dize değilse. `resend` kimlikler arasında yarıda kesilirse
  Python yeniden dener (sayaç `resent` düşük çıkabilir; kabul).
- Kalan: `copsd`e bağlama (C0 `RouteTable::post` + C3), D+ (`skip`, `service/add`), C9, C8.

## 17. Devir 6 Ara 20:00 (rsstew, bağlam ~263K → yeni rsstew)

- **Dal:** `rs/stew`, iki remote'ta (`origin`, `gitlab`) birleşik; canlıya alınmış hiçbir şey bu oturumun değil. Son iş: C4 saf kısım `f4ea4e74`
  (bölüm 16), öncesi Python `fix:` `1fbd0f64` (özet önbelleği belge sürümüne bağlı) + DB kipi testi `3df0afff`, C8/C9 belgeleri `db2d58ad`/`f4875ee2`.
- **Biten:** D sınıfı 8 POST (`post::handle`, `tests/post_d.rs` 45 senaryo x 3 kip yeşil), `logwrite.rs` (`log_event` + `LogDedup`, `tests/logdedup.rs`).
  Tam Python suite 7120 test OK. C8 tasarımı `docs/rs-c8-steward-engine-design.md` (çift yazar ve `_DELIVERIES` iddiaları kodla doğrulandı),
  C9 kapsamı `docs/rs-c9-review-runner-scope.md`. K1-K4 sahibe TBD#488 olarak yazıldı (cops).
- **Sıradaki:**
  - (a) D+ saf kısım: `skip` (ilk; `cops-procscan` + `World` eşi gerekir) ve `service/add` (sahiplik indeksi `ownership_index`, `validate_url`,
    token dosyası `abspath/isfile`). Önce kırmızı Python parite vektörleri (`post_d.rs` kalıbı), sonra `post::handle`e ekle, `D_PATHS` dışında ayrı liste.
  - (b) `copsd`e bağlama YALNIZ C0 (`RouteTable::post`, rstmux) + C3 birleşince: `post::handle` + `LogDedup` süreç geneli örneği; `StateDocs` yazma kipinde,
    `StewardHook` şimdilik GET ve salt okuma (`new` panik eder), POST için ayrı kanca gerekir.
  - (c) Sonra C9, C8 (K1-K4 cevabı gelince; tasarım belgede).
- **Yasaklar:** C0 birleşmeden `cops-proxy`ye dokunma; `copsd`e bağlama C0+C3 öncesi YOK; `cops-steward-core`u `copsd`ye bağlama (B0); ana checkout'a ve
  başka izlerin dallarına yazma; `TODO.md` ana TODO'ya symlink: YALNIZ `>>` ile ekle; onay satırını (APPROVAL) ajan YAZMAZ; yeni `.py` büyütme yok (Rust).
- **Kapı/derleme:** `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TARGET_DIR=~/.cargo-target/rs-stew`; iş bitince
  `rm -rf ~/.cargo-target/rs-stew`; disk %93'ü geçerse yeni derleme başlatma (şu an %93, 71 GB boş). `cargo test -p cops-ep-steward -p copsd -p cops-proxy
  -p cops-local -p cops-parity --no-fail-fast`, `cargo clippy ... --all-targets`, `cargo fmt`. Python tam suite `cd py && python3 -m unittest discover -s tests`
  (~8-13 dk). `post_d` testi ~2 dk (Python alt süreçleri).
- **Açık işler:** B4 kalanı sahipsiz: `services` < `review/lessons` < `projects` < `summary` GET'leri (bölüm 11). Açık sahip kararı: TBD#488 (cops'ta). Açık alt ajan,
  süreç, sekme, indirme yok.

## 18. D+ saf kısım: `skip` (rsstew, 6 Ara)

- `post::handle_plus` + `D_PLUS_PATHS` (`/api/steward/skip`): çözücü (`_resolved_local_name`) çağıran tarafından verilir; `copsd`e BAĞLI DEĞİL (C0+C3 sonrası).
  Şekilsiz `last_directive_at`/`tour_sig`/`skip_seen` Python'a bırakılır (`None`, yazım yok). Python anahtar sırasını küme belirler: takma ad farklıysa
  yalnız sözlük anlamı eşit sayılır.
- `tests/post_d.rs`: 13 `skip` senaryosu x 3 kip + `d_plus_ignores_other_paths`; Rust dual okumasında dosyayı DB'ye aynalar, `.lock` ve `diag.log` oluşabilir: parite
  karşılaştırması bunları yok sayar.
- **Sıradaki:** `service/add` (`sj.add_service`: `valid_name`, `validate_url` = `urlsplit` eşi, token dosyası `abspath`/`isfile`, `ownership_index` + `reserved_reason`, `ownership_lock`).

## 19. C4 copsd'ye bağlandı (rsstew, 6 Ara; C0 `fc521447` + C3 `21b4abef` dala alındı)

- `cops-ep-steward::posthook::StewardPostHook` (`RouteTable::post`, `may_pass_body`) D sınıfı 8 POST yolunu üstlenir; `copsd::routes::register_steward_post`.
  **VARSAYILAN KAPALI**: durum dizininde `front_steward_post_local` varsa (açılışta bakılır) ve çok kullanıcı değilken kaydedilir. Yazma kipinde AYRI `StateDocs`
  (copsd `docs`u salt okuma, R2); Python ile aynı `flock`. Yanıt `ok: true` ise `ctx.wake` (`/ws` uyanır).
- Python'a bırakılanlar: geçersiz JSON, nesne olmayan gövde, `X-Cops-Fwd*`, `post::handle` `None`. Boş gövde = `{}`. 2 MiB'yi (`MAX_JSON_BODY_BYTES`) aşan gövde Python'daki gibi 413.
- Geri dönüş: dosyayı sil + restart, ya da `front_force_proxy`ye `/api/steward/<uç>` + SIGHUP. Canlıya alma copsdev'in (dosyayı o oluşturur).
- Testler: `copsd/tests/steward_post_route.rs` (6). Kapı: 226 test yeşil, clippy `-D warnings` temiz.
- Açık: `skip` bağlanmadı (çözücü `_resolved_local_name` için copsd'de canlı oturum taraması yok); `service/add` saf kısmı yazılmadı.

## 20. D+ `service/add` + `skip` çözücüsü (rsstew, 6 Ara)

- `post::handle_plus` artık `/api/steward/service/add` da işler (`D_PLUS_PATHS` 2 yol). Parite: `tests/post_d.rs` `d_plus_service_add_parity_with_python`
  (38 senaryo x 3 kip, gerçek `http_post`, token dosyaları ortak geçici dizinde). Python'a bırakılanlar: kalıp dışı URL (`urlsplit` eşi yalnız düz
  `http(s)://host[:port][/yol]`), göreli/`~kullanıcı`/`//` token yolu, kilit zaman aşımı, bozuk belge. Sahiplik: `steward/.ownership.lock` altında
  `services.json` + proje adı çakışması (`discover_ids` + `reviewer_ids` + `project_names`, `cops-steward-core` OLMADAN).
- `resolver.rs`: `resolved_local_name(docs, sid, ad, canlı)` = `_resolved_local_name` (World `resolve`/`session_class`/`is_manual`, `ownership_index`,
  instance blueprint'i, `Session.base`); SALT OKUR; canlı oturum adları (`_scan`) ÇAĞIRANDAN. `live_resolver` = `handle_plus` çözücüsü
  (imza `Fn(&str,&str)->Option<String>`; `None` = Python'a). Parite `tests/resolver.rs` (3 dünya x 3 kip, ~40 sorgu) + uçtan uca `skip` testi.
- **Sıradaki:** `StewardPostHook`a `D_PLUS_PATHS` + `cops-procscan`tan canlı oturum adları (`live_resolver`); `skip` Python'un `_scan_scope` önbelleğine
  bağlı değildir (HTTP yolunda taze tarama). Kapı: fmt, clippy `-D warnings`, 229 test yeşil.

## 21. D+ copsd'ye bağlandı (rsstew, 6 Ara)

- `StewardPostHook::new(docs, wake, multi_user, scan)`: D sınıfı 8 yol + `service/add` her zaman; `skip` YALNIZ `scan` (`cops_procscan::Config`, `HOME` varsa) kuruluyken.
  `skip` canlı oturum adlarını `find_sessions(CpuMode::Skip)` ile alır (`/proc` listelenemezse Python'a) ve `resolver::live_resolver`a verir.
  `copsd::routes::register_steward_post` yolları `hook.paths()` ile kaydeder. Anahtar aynı: `front_steward_post_local` (VARSAYILAN KAPALI), geri dönüş §19.
- Testler: `copsd/tests/steward_post_route.rs` (9: `service/add` Rust yanıtı + uyandırma + yinelenen ad + kalıp dışı URL Python'a, `skip` tarama ile, `HOME` yokken Python).
  Kapı: fmt, clippy `-D warnings`, 232 test yeşil.
- Birleştirmeye HAZIR (cops: merge + canlıda yalnız `front_steward_post_local` dosyasını copsdev açar). Açık iş kalmadı; sıradaki C9/C8 (TBD#488 cevabı).

## 22. C9 ilk dilim: `review/pool` (rsstew, 6 Ara; TBD#488 K1-K4 (a), C8a K1 onay satırı gelene dek BEKLİYOR)

- `post::handle_plus` `/api/steward/review/pool` (D+ 3. yol): YALNIZ `add|enable|focus|unfocus` (`review_pool.json` + `review_pool` günlüğü). `disable|remove|only`
  çalışan işi iptal eder (`cancel_all`, Python `_JOBS`) ve uzak proje, bozuk havuz/`projects`, sahipsiz `add` (`project_cwd` çözücüsü) Python'a (`None`, yazım yok).
  Python her eylemde `ownership()` okur (dual kipte `projects` belgelerini DB'ye yansıtır): Rust da `resolver::owners_hosts` ile her eylemde okur.
- Parite `tests/post_d.rs` `d_plus_review_pool_parity_with_python` (27 senaryo x 3 kip). `StewardPostHook` yolu otomatik üstlenir (anahtar kapalı).
- **Sıradaki C9 dilimleri:** (`review/where` §24'te, `review/export` §28'de yapıldı) koşucu (süreç başlatma/kalp atışı/iptal: `cancel_all` ile
  `disable|remove|only` da o zaman Rust'a).

## 23. Devir 6 Ara 23:4x (rsstew; sahip: ilerletme dursun, kota %96)

- **Dal:** `rs/stew`, `origin` + `gitlab` aynı; son kod commit'i `5b7569c0`. Süren iş, açık alt ajan, derleme hedefi YOK (`~/.cargo-target/rs-stew` silindi).
- **Biten (bu oturum):** `skip` + `service/add` saf kısım ve `copsd` bağı (§20-21), oturum çözücüsü `resolver.rs`, C4 `StewardPostHook` (§19), C9 ilk dilim
  `review/pool` (§22). Hepsi anahtar KAPALI (`front_steward_post_local`); canlıya dokunulmadı. Son kapı: fmt, clippy `-D warnings`, 233 test yeşil
  (Python tam suite bu oturumda koşulmadı, Python koduna dokunulmadı).
- **Birleştirmeye hazır:** cops birleştirir; canlıda `front_steward_post_local` dosyasını yalnız copsdev açar. Geri dönüş: dosyayı sil + restart ya da
  `front_force_proxy`ye `/api/steward/<uç>` + SIGHUP.
- **Sıradaki (BAŞLATILMADI):** C9 `review/where` (`set_where`, projects.json; önce Python parite vektörleri), `review/export`, sonra koşucu
  (`disable|remove|only` o zaman). C8a: TBD#488 K1-K4 (a) ama K1'in Python istisna onay satırı sahipten gelmeden BAŞLAMA (satırı ajan yazmaz).
- **Yasaklar/tuzaklar:** ana `TODO.md`/`TOBEDECIDED.md`'ye yazma (izin penceresi kilitler, maddeyi raporda ver); `cops-steward-core`a bağlanma; tek derleme,
  `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TARGET_DIR=~/.cargo-target/rs-stew`, bitince sil. Kapı: `cargo test -p
  cops-ep-steward -p copsd -p cops-proxy -p cops-local -p cops-parity --no-fail-fast` + clippy `--all-targets -- -D warnings` + fmt.

## 24. C9 ikinci dilim: `review/where` (rsstew)

- `post::handle_plus` `/api/steward/review/where` (D+ 4. yol; `StewardPostHook` yolu otomatik üstlenir, anahtar `front_steward_post_local` KAPALI): `http_review_where`
  (`brain` reddi) -> `set_where`. Kimlikten bağımsız: uzak projenin SAHİBİ kimliğin `projects.json`'una yazılır, `review_where` günlüğü sahibin köküne. `remote_projects` =
  `resolver::owners_hosts` (`hosts` + tek sahip) + sahibin dosyasında kayıt. `local`: `expanduser` + mutlak + `.git` var (`is_git_dir`), yol yoksa kayıtlı `local_path`.
  Yazım `upsert_project`+`save_projects` taklidi: `.ownership.lock` sonra `<kök>/.lock`, tüm kayıtlar `Project` veri sınıfına göre yeniden yazılır (bilinmeyen alan düşer, eksik varsayılan,
  `phase`/`host`/`only_task` düzelir, sözlük olmayan/geçersiz adlı kayıt düşer), hedefe `review_where` (+`local_path`) + `updated_at`.
- **Python'a bırakılanlar (`None`, yazım yok):** bilinmeyen kimlik, bozuk/eşlenmemiş `projects.json`, kilit zaman aşımı, sahip reviewer (`ReviewerRefused`), aynı ad başka kimlikte
  (`OwnedElsewhere`), sahip dosyasında kayıt yok, `~kullanıcı`/`HOME`siz `~` yolu, dize olmayan `phase` (sözlük/dizi) ya da `host`, dize olmayan kayıtlı `local_path` ile `local`.
- Test: `tests/post_d.rs` `d_plus_review_where_parity_with_python` (34 senaryo x 3 kip; 4'ü Python'a bırakılan: yanıt + belgeler + günlük bayt bayt; geçici git/düz/.git-dosya dizinleri),
  `post::where_tests::expanduser_matches_python`.
- Kapı: fmt, clippy `-D warnings`, test (cops-ep-steward, copsd, cops-proxy, cops-local, cops-parity, --no-fail-fast): hepsi yeşil.

## 25. C9 üçüncü dilim değerlendirmesi: `review/export` TAŞINMADI (rsstew)

- Kaynak: `web_steward.http_review_export` -> `web_review.export_findings` (+ `review.py` `export_root`, `row_in_repo`, `stale_reason`, `changed_after_review`, `appended_export`).
  Uç git commit/push YAPMAZ (yalnız `git log -1` okur); asıl yazım proje klasörüne (`TODO.md`/`TOBEDECIDED.md`/`RTODO.md`/`RTBD.md`) ve `findings.json`a.
- **Engel (kod yazılmadı): proje klasörü çözücüsü.** Python `project_cwd(proje)` = `_project_cwd`: (1) `_name_host` uzak ise `""`, (2) CANLI `fleet_status` (`_act`, roster + süreç),
  (3) `instances.get_instance`, (4) `find_sessions` taraması; sıra belirleyici. Aynı çözücü `export_root`ta bulgunun `where` önekindeki BAŞKA projeler için de çağrılır
  (`claudeops/...` -> o projenin deposu). Rust'ta bu zincirin tamamı yok (`cops-ep-session` `Roster::fleet_status` ayrı sandık ve `cops-ep-steward` ona bağlı değil; `live_resolver` yalnız
  ADI çözer, klasörü değil). Yanlış klasör = bulguların BAŞKA projenin TODO'suna yazılması ve bulgunun `exported` işaretlenmesi: geri alınamaz, sessiz. Bu yüzden yarım çözücüyle
  "güvenli kenar" kurulamadı (her yerel proje çağrısı çözücüye ihtiyaç duyar; `None`'a düşmeyen kol kalmaz).
- Ek yüzey (çözücü gelirse yapılacak): `changed_after_review` `git -C <kök> --literal-pathspecs log -1 --format=%ct` alt süreci (10 sn zaman aşımı, hata = `False`); `_export_write_path` sembolik
  bağ kuralları (worktree not bağı, uid, `.git` dosyası); `_worktree_main`; yerel saat damgası (`%Y-%m-%d`); `redact_secrets` (`cops_review_core::redact` + `redaction_matches_python` korumasıyla);
  eskimiş bulgunun `rejected` yazımı ile dışa aktarma yazımının ayrı `save_findings` çağrıları (ara hata = yarım durum: Rust'ta tek geçişte sıralanmalı).
  `by=""` olduğu için uç `export_sensitive`/`body_sensitive` (steward_advance) yoluna girmez; uzak proje (`_export_remote`, `RemoteReviewDriver`) her hâlde Python'da kalır.
- **Önkoşul (sıradaki iş):** önce `project_cwd` çözücüsünün Rust eşi (fleet + instances + tarama sırası, Python parite testiyle) ayrı dilim olarak; sonra `review/export` bu bölümdeki listeyle.
  Anahtar `front_steward_post_local` KAPALI; kod, test ve Python'a dokunulmadı.
- **Güncelleme (§27):** çözücü HAZIR (`projdir::project_cwd`/`project_cli`, parite testli); `review/export` sıradaki dilim, bu bölümün ek yüzey listesiyle.
- **Güncelleme (§28):** `review/export` YAZILDI (bu bölümün ek yüzey listesiyle); ayrıntı ve Python'a bırakılan kenarlar §28'de.

## 26. D+ beşinci ve altıncı uç: `note`, `project/remove` (rsstew)

- `post::handle_plus` iki yol daha üstlenir (`D_PLUS_PATHS` 6 yol; `StewardPostHook` otomatik alır, anahtar `front_steward_post_local` KAPALI). Kimlik `resolve_sid` (gövde `steward` / sorgu).
- `note` = `http_note`: ad `project` doğruysa o, değilse `name` (`str(x or "")`, strip); metin strip. `valid_name` ya da boş metin -> `project and text are required`; kimliğin `projects.json`unda nesne kaydı yok -> `not a steward project`
  (kilitsiz, yazımsız). Sonra `upsert_project(notes=...)` taklidi: `.ownership.lock` + `<kök>/.lock`, başka (reviewer olmayan) kimlikte aynı ad kontrolü, tüm kayıtlar `normalize_project` ile yeniden yazılır,
  hedefe `notes` (ilk 4000 KARAKTER) + `updated_at`; günlük `note` (`name`, `chars` = kırpılmamış karakter sayısı). Sayı/liste/bool metin Python `str()` eşiyle.
- `project/remove` = `http_project_remove` (`brain` reddi: `brain cannot remove a project`) -> `remove_project`: kilitler OKUMADAN önce alınır (kayıt yoksa da `.lock` dosyaları oluşur; parite bunu yakaladı), kayıt yoksa
  `not a project of steward <sid>: <repr(ad)>` (`pycompat::repr_str`), varsa silinir, kalanlar yeniden yazılır, günlük `project_remove` (`name`, `source` boşsa `ui`). Oturuma/roster'a dokunmaz (Python da dokunmaz).
- **Python'a bırakılanlar (`None`, yazım yok):** bilinmeyen kimlik, bozuk/sayı-güvensiz `projects.json`, kilit zaman aşımı, kilit altında kaybolan kayıt, yeniden yazımda Python'un farklı çevireceği alan türleri
  (`normalize_project` `None`), ve yalnız `note`: sahip kimlik reviewer (`ReviewerRefused`), aynı ad başka kimlikte (`OwnedElsewhere`). `project/remove` reviewer/çakışma denetimi yapmaz (Python da yapmaz).
- Python'da bulunan, DEĞİŞTİRİLMEYEN gözlem: `http_note` yeni kayıt yolunu (kilit altında kayıt kaybolursa `upsert_project` yeni proje açar, `must_exist` verilmiyor) yarışta kullanabilir; Rust bu durumda Python'a bırakır.
- Test: `tests/post_d.rs` `d_plus_note_and_project_remove_parity_with_python` (56 senaryo x 3 kip; 6'sı Python'a bırakılan: yanıt + belgeler + `.lock` varlığı + günlük bayt bayt). ~6 dk.

## 27. Proje klasörü / CLI çözücüsü (rsstew; `copsd`e BAĞLI DEĞİL, anahtar yok)

- Kod: `crates/cops-ep-steward/src/projdir.rs` (yeni; `cops-steward-core`a bağlanmaz), `resolver.rs`e yalnız `pub(crate) name_host` eklendi (`_name_host` eşi, varsayılan kimliğin dünyasıyla GLOBAL çözüm). Test: `tests/projdir.rs`.
- İmza (çağıran dış dünyayı TEMBEL kapanışla verir, `resolver::live_resolver` kalıbı; kapanış `None` = bilgi alınamadı = sonuç `None` = Python'a):
  `project_cwd(docs, name, fleet: FnOnce() -> Option<Fleet>, live: FnOnce() -> Option<Vec<LiveCwd>>) -> Option<String>` ve `project_cli(docs, name, fleet) -> Option<String>`;
  `Fleet = IndexMap<String, cops_state::roster::Project>`, `LiveCwd {name, cwd}` = `find_sessions(measure_cpu=False)` satırından yalnız iki alan (sıra korunur); `live_fleet(&docs)` gerçek roster+models okuyucusu (`Roster::fleet_status`).
  `sid` parametresi YOK: Python `_name_host` her zaman `default` dünyasına bakar. `Some("")` Python'un `""`udur; `None` hiçbir zaman "boş" demek değildir.
- Sıra (Python ile aynı, tembel): uzak host'lu ad -> `""` (fleet/tarama ÇAĞRILMAZ); fleet `cwd` (dolu) -> instance `cwd` (dolu) -> canlı tarama (ad eşit VE cwd dolu, ilk eşleşme) -> `""`.
  `project_cli`: fleet `cli` (PROVIDERS içinde) -> instance `cli` (PROVIDERS içinde) -> `claude`; uzak ad ayrımı YOK, tarama YOK.
- Python'a bırakılanlar (`None`): `\n` içeren ad; `fleet_status`/tarama alınamadı (Python istisnayı yukarı taşırdı); `_name_host` için okunamayan/bozuk ayar ya da `projects.json`/`services.json`/`state.json`; dize olmayan DOĞRU DEĞERLİ instance `cwd` (Python onu aynen döndürür);
  hashlenemeyen (liste/nesne) instance `cli` (Python `TypeError`). Sayı/bool/null/boş `cwd`/`cli` Python gibi "yok" sayılır. Bozuk `instances.json` Python gibi boş okunur (yutulur).
- Parite (`tests/projdir.rs`, 7 dünya x 3 kip, ~74 sorgu x iki işlev): Python tarafı gerçek `_project_cwd`/`_project_cli`, GERÇEK `web._fleet_status` (roster+models dosyaları), `find_sessions` sahte; uzak/`local`/çakışmalı host, fleet cwd normpath/boş/yinelenen satır/kapalı/emekli, instance cwd/cli türleri (str/boş/0/null/[]/5/liste/nesne), yalnız canlı (boş cwd atlama, ilk eşleşme), boş/unicode ad, bozuk `instances.json`, yanlış şekilli belge, boş durum, `fleet_status` hatası, tarama hatası, bozuk ayar/`projects.json`. Kural: Rust `Some` ise Python ile BİREBİR; `None` yalnız işaretli durumda ya da Python hata verdiğinde. Tembellik ayrı testte (kapanış sayaçları). Dizine yazmaz.
- Python'da hata bulunmadı, Python'a dokunulmadı. Bilinen sınır: Rust `Instances::load` önbelleği ve `Roster::fleet_status` canlıda ayrı süreçte okunur (copsd); `review/export` bağlandığında çözücü sonucu ile Python'un `_act("fleet_status")` (panel süreci) aynı dosyalara bakar, ama Python'un yazıcı-oturum anlık (bellek içi) durumu yoktur: `fleet_status` tamamen dosya tabanlıdır, fark beklenmez.
- Sıradaki: `review/export` bu çözücüyü kullanır (§28'de yapıldı).

## 28. C9 üçüncü dilim: `review/export` (rsstew; anahtar `front_steward_post_local` KAPALI)

- Kod: `src/post/export.rs` (`Cx::review_export`, `post::D_PLUS_PATHS` 7. yol; `StewardPostHook` otomatik üstlenir), `src/exportio.rs` (hedef yol kuralı, hedef metni okuma, iki aşamalı yazım,
  `git` çağrısı), metin çekirdeği `cops-review-core::export` (`export_root`, `row_in_repo`, `stale_reason`, `appended_export`, `is_decision`) + `redact::redact_secrets`
  (`redaction_matches_python` korumalı) AYNEN kullanılır. Çözücü: `projdir::project_cwd` (§27; `live_fleet`, canlı tarama kapanışı §28'de `|| None`, §29'dan beri `projdir::live_scan`). Bağımlılık eklendi: `libc` (`getuid`), dev: `tempfile`.
  `cops-steward-core`a bağlanmaz.
- Taşınan: `http_review_export` (`brain` reddi, reviewer denetimi, `kind` todo|tbd|rtodo|rtbd, `rtodo/rtbd` `new|unclear` + `doğrulanmamış` notu) -> `export_findings` YEREL dalı:
  `invalid project name`, `project folder not found`, redaksiyon, eskimiş bulgunun `rejected` yazımı, `changed_after_review` notu, `export_root` gruplama, `no git repo target`,
  `beklenmeyen bir sembolik bağ`, `no writable target`, `review_export*` günlükleri, `exported`/`exported_to`/`exported_at`.
- **Yazım sırası (Python'dan bilerek farklı, SON DURUM aynı):** Python eskimiş bulgu kaydını hedef dosyalardan ÖNCE ayrı yazar. Rust önce HER ŞEYİ bellekte hesaplar (bulgular, eskime/değişme denetimi,
  kökler, hedef metinler, hedef başına geçici dosya `*.NNN.tmp`); herhangi bir belirsizlik `None` döner ve diskte görünür değişiklik bırakmaz (geçici dosyalar silinir). Sonra: (1) geçici dosyalar
  yerine konur (`os.replace`), (2) `findings.json` TEK yazımla (eskimişler `rejected` + dışa aktarılanlar `exported`), (3) günlük. Bulgu durumu hedef dosyadan SONRA yazıldığı için ara hata bulguyu dosya
  yokken `exported` bırakamaz; yeniden denemede dosyada olan bulgu `already` sayılır. Python'un son durumu ve yanıtı bayt bayt aynıdır (parite).
- Python'dan taklit edilen ayrıntılar: hedef dosya metin kipiyle okunur (`\r\n`/`\r` -> `\n`; mevcut TODO.md CRLF ise yazımda LF olur), yeni dosya izni `0666 & ~umask` (hedefin eski izni KORUNMAZ),
  `_export_write_path` sembolik bağ kuralları (yalnız worktree'nin ana checkout'undaki aynı adlı, bize ait normal dosya; `.git` dosyası `gitdir: ` ön ekli ve `worktrees/` altına çözülmeli;
  kopuk/yabancı bağ = `Refused`: uyarı + `review_export_symlink_refused`), `stamp` = `clock.stamp[..10]` (yerel tarih), `git -C <kök> --literal-pathspecs log -1 --format=%ct -- <yol>`.
- **`git` çağrısı:** sabit argv, kabuk yok, ortam TEMİZ (`env_clear`; yalnız güvenilir `PATH` (`trusted_path_env`), `HOME`, `XDG_CONFIG_HOME`, `LC_ALL=C`; `GIT_*` çocuğa geçmez), `git` yalnız güvenilir
  `PATH` girdilerinde aranır, 10 sn zaman aşımı (öldür + biç, tanıtıcı sızmaz). **Python'dan sapma:** Python git hatasında/zaman aşımında/sıfır olmayan çıkışta "değişmedi" (mtime) sayar; Rust bunlarda
  `None` (belirsiz = Python'a, görev kararı). Test: `tests/export_git.rs` (sahte `git`: takılma, sıfır olmayan çıkış, UTF-8 olmayan çıktı, git yok, ortam sızıntısı, argv).
- **Python'a bırakılanlar (`None`, hiçbir şey yazılmaz):** uzak proje (`_export_remote`, HER hâlde); bilinmeyen kimlik; bozuk/sayı-güvensiz ya da sözlük olmayan `findings.json`; kilit zaman aşımı;
  `project_cwd` çözülemedi (**§29'dan beri yalnız tarama KURULU DEĞİLSE ya da `/proc` listelenemediyse**; önceden: fleet + instances'ta klasörü olmayan, yalnız CANLI taramada görünen proje; aynı çözücü `where` önekindeki başka proje için de çağrılır);
  göreli klasör/kök/`gitdir` (süreç dizinine göre çözülür, copsd ile panel farklı olabilir); `.git` dosyası > 4096 bayt; `git` belirsiz sonuçlandı; redaksiyonu Python ile eşitliği kanıtlanamayan metin
  (`redaction_matches_python`); düz dosya olmayan hedef (dizin, FIFO), UTF-8 olmayan hedef metni, hedef dizine geçici dosya yazılamaması (izin, dolu disk), `rename` hatası; iki grubun AYNI hedef dosyaya
  çıkması (Python ikinciyi birincinin yazdığı metinle okur; hazırlık modeli bunu taşıyamaz).
- Python'la AYNI kalan (Rust cevaplar): `project folder not found`, `no git repo target`, sembolik bağ reddi, `no writable target`, hepsi eskimiş, redaksiyon, CRLF, boş/yok hedef, unicode.
- **Test:** `tests/review_export.rs` (46 senaryo x 3 kip; 35 `Same` = yanıt + proje klasöründeki tüm dosyalar ve izinleri + sembolik bağlar + `findings.json` + günlük + dual/db satırları bayt bayt, gerçek `git`
  depoları ve `git worktree`, gerçek `fleet_status`, canlı tarama boş; 11 `Defer` = Rust `None`, hiçbir şey yazmaz, geçici dosya bırakmaz, Python yanıtı/istisnası da doğrulanır: izin/dizin/UTF-8 hedefte
  Python istisna verir). Yollar `<R>`a normalleştirilir, her şey `TestEnv` kökünde, `*.tmp` kalmadığı denetlenir. ~100 sn. `tests/exportio.rs` (yol kuralları, hedef okuma, iki aşamalı yazım),
  `tests/export_git.rs` (alt süreç). Kapı: fmt (yalnız kendi dosyalar), clippy `-D warnings`, test: yeşil.
- **Python'da bulunan, DEĞİŞTİRİLMEYEN gözlemler:** (1) `export_findings` mevcut TODO.md'yi metin kipiyle okuyup tamamını yeniden yazar: CRLF dosya LF'ye çevrilir ve hedefin izni (`0600`, `0755`) yeni
  dosyanın varsayılanına düşer; (2) `_uniq_tmp` yazımı yarıda kalırsa geçici dosya proje klasöründe kalır (Rust siler); (3) eskimiş bulgu `rejected` kaydı hedef yazımından ÖNCE ayrı yazılır: hedef yazımı
  istisna verirse eskimişler `rejected`, diğerleri `approved` kalır (tutarlı ama iki aşamalı); (4) `changed_after_review` git zaman aşımı/hatasını sessizce "değişmedi" sayar.
- Bilinen sınır: `reviews_root` (`p.reviews`) Rust'ta `docs.dir()/steward/.../reviews`, Python'da `sw.STEWARD_DIR`dan; iki süreç aynı dizini FARKLI yazımla (sembolik bağ) görürse `(kaynak: ...)` göreli yerine
  son 4 bileşen olabilir. `log_event` tekilleştirmesi iki süreçte ayrıdır (§17 notu).

## 29. Canlı tarama kapanışı: `projdir::live_scan` (rsstew; `review/export` yalnız-canlı projeleri artık Rust'ta; anahtar `front_steward_post_local` KAPALI)

- Kod: `projdir::live_scan(cfg: &cops_procscan::Config) -> impl FnOnce() -> Option<Vec<LiveCwd>> + '_` = Python `find_sessions(measure_cpu=False)` ->
  `[LiveCwd{name, cwd}]`, `cops_procscan::find_sessions(cfg, CpuMode::Skip)` sırası AYNEN (pid sıralı proc-scan + `sessions/*.json` kaynağı, aynı ad iki canlı
  süreçse ikisi de listede, `project_cwd` ilk eşleşmeyi alır). `scan.diag.proc_root_error.is_some()` ise `None` (bilinmiyor = Python'a; `posthook.rs` `skip` yolundaki kalıp:
  boş liste "hiç oturum yok" demektir ve yanlış `""` verirdi). TEMBEL: kapanış çağrılmadıkça tarama yok (fleet/instance cwd verdiyse Python da taramaz). `cops-procscan`
  dosyalarına dokunulmadı; `cops-steward-core`a bağlanılmadı.
- Bağlama: `post::handle_plus_scan(.., scan: Option<&cops_procscan::Config>)` (yeni; `handle_plus` aynı imzayla `None` ile ona devreder, mevcut çağıranlar/testler değişmedi), `Cx.scan`;
  `post/export.rs` iki `project_cwd` çağrısı (proje klasörü + `where` önekindeki başka proje çözücüsü) `Cx::live()` kapanışını verir: `Some(cfg)` -> `live_scan`, `None` -> eski `|| None`
  (Python'a). `StewardPostHook` `scan`ı (`Option<Config>`) `handle_plus_scan`a geçirir: `copsd` ek ayar gerektirmez (zaten `skip` için kurulu). Etki: fleet + instances'ta klasörü olmayıp
  yalnız canlı süreç taramasında görünen proje (ve `where` öneki) artık Rust'ta çözülür; ad hiçbir yerde yoksa Python gibi `project folder not found` / `no git repo target`.
- Bilinen yan etki: `posthook.rs` D+ yollarında `/proc`u (skip için) zaten bir kez tarar; `review/export` için `project_cwd` ayrıca tarar (Python `_project_cwd` de çağrı başına tarar,
  `_SCAN` tick önbelleği yok). Tarama ~ms; satır başına `where` önek çözümü fleet/instances'ı bulamazsa her çağrıda yeniden taranır (Python ile aynı). Önbellek EKLENMEDİ (iki çağrı arası
  süreç değişimi Python'da da olabilir).
- **Python'a bırakılanlar (`None`):** tarama kurulu değil (`scan=None`); `/proc` listelenemedi. Süreç taraması düşmeden başarılı ama okunamayan süreçler (başka uid, cwd bağı yok) Python
  gibi taramanın kendisince atlanır.
- **Testler:** `tests/live_scan.rs` (6): sahte `proc_root` ağacı (sıra, ad/cwd, adsız claude, claude olmayan süreç, başka uid, cwd'siz süreç, yinelenen ad, `sessions/*.json` kaynağı, boş tarama
  `Some([])`, `proc_root_error` = yok/dosya -> `None`, `project_cwd` ilk eşleşme/yok/tarama düştü/tembellik) + Python paritesi: Python `psutil` ile GERÇEK `/proc` okur, `cops_procscan::Config.proc_root`
  sahte ağaca çevrilemez, bu yüzden testin KENDİ başlattığı üç `claude --remote-control <ad>` argv'li uyku süreci (`sh -c 'read x'`, `arg0=claude`, `tests/common::Sleeper`, düşerken yalnız kendi çocuğunu
  öldürür) hem Python `find_sessions(measure_cpu=False)` hem Rust `live_scan` tarafından görülür; karşılaştırma yalnız teste özgü ad önekiyle (`lsp<pid>x`) süzülür (makinedeki gerçek oturumlar
  etkilemez), sıra ve yinelenen ad dahil eşit. `tests/review_export.rs`: `Sc.live` (+ `same_live`); Python tarafı `ws.find_sessions` taklidi KAPALI (`EXPORT_LIVE`), canlı süreçler dünya başına SIRAYLA
  ayakta (Python dünyası, sonra Rust dünyası: aynı adlı iki süreç Python'a çift eşleşme verirdi); yeni senaryolar yanıt + dosyalar + `findings.json` + günlük + dual/db bayt bayt: yalnız-canlı proje (iki istek: yazar,
  sonra `already`), `kind tbd` hedefsiz, ad eşleşmeyen canlı süreç (klasör yok), `where` öneki yalnız canlıda görünen başka proje, bilinmeyen önek (tarama kurulu), instances canlı taramadan önce.
  Savunma: tarama kurulu değil/`/proc` bozuk -> `None`, hiçbir şey yazılmaz.
- **Güncelleme (§30):** `identity/transfer` YAZILDI; aşağıdaki liste yazılmadan önceki değerlendirmedir.
- **`identity/transfer` BU TURDA YAZILMADI.** `http_identity_transfer` canlı oturum çözümünü (`find_sessions` + `_project_for_session(s.name, projects)`, `world=None` kolu: `sw._project_key`/`derived_of` + instance
  `blueprint` + uzak host) YALNIZ `force` yokken "oturum çalışıyor" reddi için kullanır; o kısım `live_scan` + `resolver.rs`teki `derived_of`/`project_key` ile yazılabilir. Asıl engel ayrı bir yüzey:
  `sw.transfer_project` (`.ownership.lock` + iki kimlik kilidi, `project_owner` taraması, iki `projects.json`, soruların `open`/teslim edilmemiş olanları, `jobs.json` içinde `project` alanlı işler, iki günlükte
  `transfer` olayı, kimlik ayarı/reviewer denetimleri) ve `_human_only` kapısı; bu çok dosyalı sahiplik yazımı Rust'ta yok. Gereken girdiler: (a) `steward_ids()`/`is_reviewer` ayar eşi (`resolver.rs`
  kısmen), (b) `ownership_lock` + `steward_lock` sıralı kilit eşi (`cops_state::fsutil::FileLock`), (c) `load_questions`/`jobs` yazıcıları (`store.rs`/`lists.rs` kısmen), (d) `project_owner` sahiplik taraması,
  (e) bu dosyalara yazarken Python ile bayt eşitliği için yeni parite testi. Öneri: ayrı dilim (§30) olarak `transfer_project` + denetim, canlı oturum reddi `live_scan`la.
- Python'da hata bulunmadı, Python'a dokunulmadı.

## 30. D+ sekizinci uç: `identity/transfer` (rsstew; anahtar `front_steward_post_local` KAPALI)

- Kod: `crates/cops-ep-steward/src/post/transfer.rs` (`Cx::identity_transfer`, `post::D_PLUS_PATHS` 8. yol; `StewardPostHook` otomatik üstlenir). `lists::QUESTION` yalnız `pub(crate)` yapıldı.
  `cops-steward-core`a bağlanmaz; `cops-ep-agents`/`cops-ep-session`/`cops-procscan` dosyalarına dokunulmadı; Python'a dokunulmadı.
- Taşınan: `http_identity_transfer` (`_human_only`: `brain cannot transfer a project`; `project`/`to` kırpılır, `to` `steward_ids()` içinde olmalı, yoksa `project and a known target steward required (known: ...)`)
  + canlı oturum reddi (yalnız `force` yokken: `project_owner(name)` + `load_projects(src)` + `find_sessions(measure_cpu=False)`; oturum adı proje adına eşitse ya da `_project_for_session(world=None)` o projeye çözülüyorsa
  `{"ok": false, "error": "session '<ad>' is running; stop it first", "running": "<ad>"}`; çözüm: `_project_key` (`derived_of`, en uzun) ve uzak host'lu projede doğrudan o, sonra tam ad, instance `blueprint`, `_project_key`; tarama
  `projdir::live_scan`, yalnız `force` yokken ve doğrulama hataları geçtikten sonra) + `sw.transfer_project`: reviewer hedef hatası (Python `ReviewerRefused` bir `ValueError` olduğu için HTTP işleyicisi bunu yanıt yapar; Rust da yanıt verir), `.ownership.lock`,
  `project_owner` (varsayılan, sonra sıralı kimlikler; reviewer atlanır; dosyası olmayan kimlik atlanır = `glob`; bulunan kimlikten sonrasına bakılmaz), `not found in any steward` / `already belongs` / `already exists in steward` /
  `not found in steward` yanıtları (`!r` = `pycompat::repr_str`), iki kimlik kilidi KİMLİK ADINA GÖRE SIRALI (`sorted((src, to))`), iki `projects.json` (`Project`e göre yeniden yazılır: `normalize_project`, geçersiz adlı/nesne olmayan kayıt düşer, taşınan
  kayıt hedefin SONUNA eklenir), `questions.json` (`q.project == name` VE (`status == "open"` VEYA `delivered_at` yanlış) hedefin sonuna taşınır, kalan sorular yeniden yazılır: `id`siz/dict olmayan kayıt düşer, bilinmeyen alan düşer),
  `jobs.json` (YALNIZ iki belge de liste ise: `project` alanı `name`e eşit dict'ler hedefin sonuna taşınır, kaynaktan süzülür; boş taşıma = `jobs.json`a dokunulmaz), iki günlükte `transfer` olayı (`name`, `to`/`frm`, `questions`, `jobs`).
- **Yazım güvenliği:** her şey bellekte hesaplanır (sahip taraması, iki kimliğin projeleri/soruları/işleri, yeni gövdeler, yazımdan önce okunmuş eski gövdeler); belirsizlikte `None` ve hiçbir belge yazılmaz. Yazım sırası ve kilit sırası Python'la birebir (hedef projects ->
  hedef jobs -> hedef questions -> kaynak projects -> kaynak jobs -> kaynak questions -> günlükler). **Python'dan bilerek farklı:** yazım ARA adımda düşerse (disk/izin) Rust yazılmış adımları ters sırayla eski gövdeleriyle geri koyar (yoktan yaratılan dosya yalnız `files`
  kipinde silinir) ve `None` döner; Python aynı durumda istisna verir ve yarım sahiplik (ad iki yerde = `ownership_conflict`) bırakırdı. Geri alma en iyi çabadır: geri alma da düşerse yarım durum Python'un bıraktığıyla aynı türdendir (ad iki yerde, kaynak silinmeden hedefte tam kopya).
- **Python'a bırakılanlar (`None`, belge yazılmaz):** bilinmeyen kimlik (`steward` gövde/sorgu); ayar/`projects.json`/`questions.json`/`jobs.json`/`instances.json` okunamadı ya da bozuk (Python kanıt yedeği yazar ya da `{}` yutar); `i64` dışı/sonlu olmayan sayı;
  `normalize_project`ın Python'dan farklı çevireceği alan türü (dize olmayan `host`/`phase` gibi); zorunlu alanı eksik soru kaydı (Python `TypeError`); dize olmayan instance `blueprint` (Python liste/nesnede `TypeError`); satır sonu içeren proje adı ya da canlı oturum adı;
  ayarda tanımsız (elle açılmış) kaynak dizin; `find_sessions` karşılığı kurulu değil ya da `/proc` listelenemedi (yalnız `force` yokken); kilit zaman aşımı (Python `LockTimeout` mesajı yanıt olurdu: yol/süre içerir, taklit edilmedi); yazım ara adımda düştü (geri alındı, yukarıda).
  Doğrulama hataları (bilinmeyen kimlik adı, boş ad, brain actor) ve proje/sahiplik hataları taramadan ÖNCE yanıtlanır (Python da `find_sessions`a ancak doğrulamadan sonra gelir), bu yüzden tarama kurulu olmasa da Rust cevaplar.
- **Test:** `tests/identity_transfer.rs` (4 test; `identity_transfer_parity_with_python` ~75 senaryo x 3 kip, ~4,5 dk): yanıt + TÜM durum dizini (iki `projects.json`, `questions.json`, `jobs.json`, iki `log.jsonl`, `.lock` varlığı, dual/db `docs` satırları) bayt bayt, Python gerçek `http_post`.
  Başarılı taşımalar (her kimlik çifti ve kilit sırası, uzak proje, faz düzeltme, soru/iş taşıma ve kalanlar, dosya yok/sözlük/null/sözlük olmayan belgeler, hedef dizin yok, tekrar ve geri taşıma), tüm yanıt hataları (aynı kimlik, bilinmeyen proje/kimlik, boş, sayı, geçersiz ad, çöp kayıt,
  reviewer hedef/kaynak, hedefte aynı ad, çakışma, brain actor), 16 canlı oturum senaryosu (gerçek `claude --remote-control <ad>` argv'li uyku süreçleri `tests/common::Sleeper`, Python gerçek `find_sessions`: tam ad, `_N`/tarih soneki, blueprint, başka proje, salt önek, uzak proje,
  hiçbir kimlikte olmayan ad, `force`, iki oturum) ve `None`'a düşen kenarlar (Python'a düşme + hiçbir yazım yok) ile iki ara-adım yazım hatası senaryosu (salt okunur dizin: `files`, geri alma + Python'a düşme). Artık süreç kalmaz (`Sleeper` düşerken stdin'i kapatıp yalnız kendi çocuğunu bekler).
- **Python'da bulunan, DEĞİŞTİRİLMEYEN gözlemler:** (1) `transfer_project` yarım kalan yazımı (disk/izin) geri almaz: ad iki kimlikte kalır (kasıtlı "güvenli başarısızlık", kodda belgeli); (2) `LockTimeout` mesajı proje yolunu sızdırır (yalnız HTTP yanıtı); (3) `project_owner` yalnız anahtara bakar
  (`name in raw`): geçersiz adlı ya da nesne olmayan kayıt "sahip" sayılır, sonra `not found in steward` hatası verir (Rust aynı); (4) `http_identity_transfer` `find_sessions` istisnasını yakalamaz (500); Rust bu durumda Python'a bırakır.
