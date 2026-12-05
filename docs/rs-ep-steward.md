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
| `questions` | dosya | `http_questions` 6246: `load_questions` | kaldı: `Question` modeli; Danış biçimi (`all`/`since`) zaten `cops-local`da |
| `ideas` | dosya | `http_ideas` 6255: `load_ideas` | kaldı: `Idea` modeli |
| `summary` | dosya | `http_summary` 3573 -> `summary_text`: log, soru/fikir, state, `orphan_summary` | kaldı: günlük özet üretimi steward çekirdeği |
| `card` | dosya | `http_card` 8359: `load_card` (+ `load_projects`) | kaldı: aday değildi |
| `services` | dosya | `http_services` 8760: `services.json`, iş kayıtları, token dosyası `stat` | kaldı: aday değildi (token yolu/izin metni) |
| `review/file` | dosya | `read_review_file` 2626: `reviews/` altı dosya | kaldı: aday değildi |
| `review/io` | dosya | `read_io` 719: `reviews/` altı `.io.jsonl` | kaldı: aday değildi |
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

DİKKAT: `multi_user` = "copsd'ye `LocalAuth` kancası takılı". `copsd-ent` kancayı HER ZAMAN takar (`ent_*` kapalıyken de);
canlı ön sunucu `copsd-ent` olduğu için bu altı uç (terminaldeki tam ad kuralı gibi) canlıda **Python'da kalır**. Açmak
için `EntLocalAuth`un bu yollarda Python `_gate` ile aynı kararı verdiği doğrulanmalı ve bayrak ona göre ayrılmalı.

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
Python'a dokunulmadı (kapsam dışı); `digest/file` bu biçimi (anahtar sözcükten sonra aynı satırda ters bölü) Python'a
bırakır, yani bugünkü davranış aynen. Düzeltme Python tarafında yapılırsa süzgeç kuralı (`CRED_BACKSLASH`) kaldırılabilir.

## 6. Canlıya alma ve geri dönüş

B1 kalıbı (`docs/rs-ep-state.md`): önce `front_force_proxy`ye `/api/steward/log`, `/api/steward/quota`,
`/api/steward/digest`, `/api/steward/review/findings`, `/api/steward/review/models` + `kill -HUP`; derle; front restart;
parite (`cops-parity/requests/endpoints.json`, 8 yeni istek); önekleri sil. Bölüm 3'teki not nedeniyle `copsd-ent` ile
parite listesinin `expect: local` istekleri bu uçlarda `python` döner.

## 7. Doğrulanmayanlar

- Canlı çift paritesi, canlı veriyle koşu, `/api/front/stats` sayaçları.
- `copsd-ent` derlemesi (trait'e varsayılanlı iki yöntem eklendi) ve enterprise e2e.
- Panelin (tarayıcı) Değnekçi sekmesi.
