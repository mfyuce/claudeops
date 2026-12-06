# rs-ep-registry: C5a kayıt yazımı (saf uç kodu YAZILDI, copsd'ye BAĞLI DEĞİL)

Dal `rs/prov`, 6 Ara 2026. Plan: `docs/rust-wave3-plan.md` C5a (sahip onayı TBD#486 S4). Bu belge salt kod okumasıdır; Rust davranışı henüz yok.
Crate: `rust/crates/cops-ep-registry` (6 Ara: `register`, `edit`, `retire_idle`, `reactivate_toggle`, `labels` yazıldı; kırmızı testler yeşile döndü). Bağ (copsd rotası, authz kapısı, K5 olay yayını, `/ws` uyandırma, `front_force_proxy`) C0 + C3 sonrası ayrı iş; bağ yokken canlı davranış DEĞİŞMEZ.

## 1. Kapsam düzeltmesi (plana göre)

Plan C5a'yı "süreç açmaz/kapatmaz" diye tanımlıyor; kodda iki uç bunu aşıyor:

| Uç | Python | C5a'ya girer mi |
|---|---|---|
| `POST /api/register` | `_register_project` (iki TSV'ye ekler) | EVET |
| `POST /api/edit` | `_edit_project` (iki TSV'de yerinde değiştirir, `inst_mod.rename_blueprint`) | EVET |
| `POST /api/labels` | `labels.api_action` (`labels.json`, insan-yalnız, yerel, `host` yok) | EVET |
| `POST /api/retire` | `_retire`: süreç VARSA `kill_session_and_parent` ile ÖLDÜRÜR, sonra iki TSV'yi yorumlar | YALNIZ süreç yoksa (`retire_idle`); süreç/belirsiz ad = Python'a devir (öldürme C5c) |
| `POST /api/reactivate` | `_reactivate_and_start`: iki TSV'de `#` kaldırır, SONRA `_start` | YALNIZ başlatma öncesi (`reactivate_toggle`); `_start` C5b. Kısmen taşınmış uç olmaz: aile bazında devir (Y1) gereği ikisi birlikte C5b'de Rust'a geçer, o zamana dek uç Python'da |
| `POST /api/context` | planda "yalnız yazma kısmı; sınıflanacak" | SINIFLANMADI (bu belgede okunmadı) |

Sonuç: `/api/retire` ve `/api/reactivate` C5a'da canlıya BAĞLANMAZ; işlevler hazır ve sınanmış durur, uç C5b/C5c ile geçer.
Canlıya bağlanacak yalnız `/api/register`, `/api/edit`, `/api/labels`.

## 2. Zaten Rust'ta olan

`cops-state::roster`: `Roster::register_project` (parite `parity_roster.rs`), `RosterGuard::{append, set_active, replace}`,
`valid_project_name`, `FileLock::roster` (`roster.lock`, Python `_roster_lock` ile aynı kilit), `atomic_write_tsv`.
`cops-ep-status::labels`: yalnız OKUMA (`definitions`, `assignments`, `attach`).

## 3. Eksik

1. `edit` mantığı (`_edit_project`): sıra = kayıt var mı -> çalışırken reddet -> yeni ad geçerli + çakışma (roster, instance, canlı süreç) ->
   klasör boş/sekme -> cli/model çözümü -> uyarılar (klasör yok; klasör değişti ve ESKİ klasörde konuşma geçmişi var) -> kilit altında iki `replace`
   -> ad değiştiyse `Instances::rename_blueprint` (VAR: `cops-state` `instances.rs`, parite `parity_instances.rs` `rename` vektörü yeşil).
2. `labels` yazıcı: `update`, `define`, `delete_def`, `api_action` yönlendirmesi. Tek dosya `labels.json` (0600, atomik, `file_lock`). Sabitler:
   `MAX_LABELS_PER_PROJECT=24`, `MAX_DEFS=64`, `NAME_RE`, renk `^#[0-9a-fA-F]{6}$`, sistem etiketi değiştirilemez. Hata iletileri `code`suz düz
   metin (`{"ok":false,"error":...}`), durum 200 DEĞİL 400 (`do_POST` `status=200 if ok else 400`).
3. `ERR` şablon kataloğu (`web.py` 206-330, tr/en): `_err(lang, key, **kw)` = `{"ok":false,"error":<metin>,"code":<anahtar>}`. Kullanılan anahtarlar:
   `invalid_name already_registered name_in_use conflicts_running dir_not_found cwd_bad_chars model_bad_chars not_registered edit_while_running
   edit_warn_dir_not_found edit_warn_orphans_history undefined already_retired already_active`. YAPILDI (6 Ara): `cops-ep-registry/src/err_catalog.json` (84 anahtar, Python'dan üretilmiş) + `err::{msg,err}`; `tests/err_drift.rs` katalog eşitliğini ve tüm şablonların `str.format` çıktısını (`:.0f` dahil) kehanetle karşılaştırır (kataloğa tek harf değişikliği testi düşürür, denendi).
4. Dış bilgi sağlayıcıları (crate'te OLMAZ, `Ctx` ile gelir): canlı süreç listesi (`running`), `default_model_for`, `resolve_resume_id`.
5. Uç sarmalayıcısı (C0 sonrası): kimlik -> gövde ayrıştırma -> `authz` kapısı (ayrıştıktan SONRA) -> işleyici -> K5 olayı YANITTAN ÖNCE
   (`EVENT_PATHS`: register=`created`, edit=`renamed`, retire=`retired`, reactivate=`reactivated`) -> `ok:true` ise `/ws` uyandırma (C3).
   `labels`: ajan token'ı 403 `{"ok":false,"error":"forbidden"}`, gövdesiz kapı istisnası (plan C0), `notify_status_changed` yalnız `ok`ta, olay YOK.
   Gövde bozuk JSON 400 `invalid JSON`, `Content-Length` > `MAX_JSON_BODY_BYTES` 413 + bağlantı kapanır.
6. Uzak `host`: `/api/register|edit|retire|reactivate` `web_hosts.HOST_ROUTED_PATHS`ta; `host` yerel değilse Rust BAĞLANMAZ, vekil Python'a (ya da
   B3a uzak vekili) bırakır. `labels` yerel depo, `host` alanı yok sayılır.

## 4. Y1 tek yazar ve yarışlar

- `roster.tsv`/`models.tsv`/`labels.json`/`instances` belgesine aynı anda tek ailenin yazması: Python'un `cops close`, `migrate-instances`,
  `_toggle_comment` yazıcıları `roster.lock` ile uyumlu; Rust aynı kilidi kullandığı için karışık yazar bile güvenli (kilit parite testi
  `lock_e2e.rs` var). Devir: `front_force_proxy` `/api/register,/api/edit,/api/labels` öneki (tek satır grubu) + SIGHUP.
- Python arka plan yazarları (`web_steward` kayıt/etiket otomasyonu: `labels.auto_remove`, `_register_project` çağıranları) `labels.json`a
  yazmaya DEVAM eder; kilit (`file_lock`) iki tarafta ortak mı: SINANDI (6 Ara): `labels.py` `file_lock(labels.json)` = `FileLock::acquire(labels.json)` (`labels.json.lock`, aynı `flock`). `cops-state/tests/lock_e2e.rs` `labels_json_python_and_rust_writers_do_not_lose_updates` iki süreçli yarış (Python 20 + Rust 20 güncelleme, kayıp yok); kilitsiz Rust yazarı kaybeder (`labels_race_without_lock_loses_updates`). Rust yazıcı `FileLock::acquire` ŞART.

## 5. Testler (yeşil, 6 Ara)

`tests/parity_registry.rs`: 42 vektör, aynı başlangıç dosyalarıyla Python kehaneti (gerçek `web._register_project/_edit_project/_retire/
_reactivate_and_start`, `labels.api_action`; tarama, sağlayıcı ve `_start` yamalı) ve Rust işlevi; yanıt gövdesi + `roster.tsv` + `models.tsv` +
`labels.json` bayt bayt eşit. Önce kırmızıydı (iskelet 501), kod yazılınca ilk koşuda 27/27, sonra kenar vakaları eklenip 42/42 yeşil
(24 etiket sınırı, 64 tanım sınırı, 250 harflik açıklama kesimi, bozuk `labels.json` ayıklama, sayı olan `name`, yinelenen roster satırı,
boşluklu ad/dizin/renk). Ayrıca `err_drift.rs` (ERR kataloğu), `labels_consts.rs` (sistem etiketleri ve sınırlar), kilit yarışı
(`cops-state/tests/lock_e2e.rs`).

Bilinen sınırlar (vektörlerde YOK): gerçek `find_sessions` taraması ve `resolve_resume_id` (çağıranda; testte sahte), `name` başlık satırı adı,
iç içe/dizi/nesne değerli `name` (Python `str(dict)` biçimi `pycompat::repr` ile aynı mı BAKILMADI), eşzamanlı iki kayıt yarışı (yalnız labels
yarışı sınandı), çok kullanıcı (`has_authorizer`) tam-ad kuralı (`retire_idle` yalnız sahipsiz modda eşdeğer; çok kullanıcıda süreç varsa zaten
Python'a devreder, süreç yoksa aynı yazım). `retire_idle` belirsiz ad ve süreç varken HER ZAMAN `None` (Python'un `ambiguous_name` yanıtını Python verir).

## 6. Geri dönüş ve onay

Alt adım başına `front_force_proxy` öneki + SIGHUP; Python yolu silinmez. Sahibe görünür: EVET (TBD#486 S4 onaylı, ancak C0 + C3 birleşmeden BAĞLANMAZ).

## 7. Bağ (6 Ara, `copsd/src/registry_hook.rs`)

- `POST /api/register|edit|labels` copsd'de; YALNIZ durum dizininde `front_registry_write` dosyası varsa (açılışta bakılır; varsayılan KAPALI), tek kullanıcıda ve `--dist`/`HOME` varken kaydedilir (`routes::register_registry`). C0 `RouteTable::post` + `may_pass_body`: kimlik vekilde, gövde <= 2 MiB, uzak `host` (register/edit) gövdesiyle Python'a, `labels` `host`u yok sayar.
- Python gövde kuralları aynen: bozuk JSON 400 (`geçersiz JSON / invalid JSON`; labels `invalid JSON`), nesne değil 400 (labels `{}`), aşırı büyük 400 (labels 413 `payload too large`), boş gövde `{}`. Yazım `spawn_blocking`te; başarıda (`ok:true`) `ctx.wake` ile `/ws` uyandırılır, hatada uyandırma yok.
- Geri dönüş: `front_force_proxy` dosyasına `/api/register`, `/api/edit`, `/api/labels` yaz + SIGHUP (istek Python'a gider); ya da etkinleştirme dosyasını sil + copsd restart. Python yolu silinmedi.
- Sapmalar: ajan token'ı vekilde 401 (Python labels'ta 403); K5 olayı (`created`/`renamed`) kancada tanımlı ama olay yükü istek adını TAŞIMAZ (`event_for` gövdeyi görmez) ve çok kullanıcı kipinde bu uçlar zaten kaydedilmez, çekirdekte alıcı yok. Çok kullanıcı kipine bağ YOK (Y5).
- Testler: `copsd/tests/c5a_registry.rs` (tablo kapıları, yazım, gövde kuralları, uzak host, uyandırma). Kayıt/düzenleme mantığı paritesi `cops-ep-registry/tests/parity_registry.rs` (42 vektör).
- Canlıya alma copsdev'in işidir; 7 günlük temiz çalışma saati etkinleştirme dosyası konunca başlar.
