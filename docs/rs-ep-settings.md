# rs-ep-settings: C6a ayar yazımı (`POST /api/settings`, `POST /api/settings/byok`)

Dal `rs/proc`, taban C0 `d9762050`. Kod `rust/crates/cops-ep-settings`, kayıt `copsd/src/routes.rs` `register_settings`.
Canlıya alınmadı: copsd rotayı YALNIZ durum dizininde `front_settings_local` dosyası varsa (açılışta) ve çok kullanıcı kipinde
DEĞİLKEN kaydeder. Geri dönüş: dosyayı sil + copsd yeniden başlat, ya da `front_force_proxy`e `/api/settings` ekle (SIGHUP).

## Kural: Rust yalnız KESİN bildiğini yazar
Kimlik, gövde ve `authz` kapısı vekilde (C0). Kanca `may_pass_body` ile çalışır: Rust yamayı işleyemezse gövde bayt bayt
Python'a gider ve o yolda HİÇBİR ŞEY yazılmaz (`passed_cases_touch_nothing`). Devredilenler:
- yan etkisi Python'da: `tunnel_protocol`, `ucli_cost` (önbellek `invalidate`), `routing_guidance*` (codex/agy eşitleme),
  `usage_mode` (doğrulama), `store_backend`;
- Rust'ın yorumlamadığı: `stewards` (kimlik doğrulama), `ucli_services` (normalleştirme), geçersiz `theme`, blok alanında
  `float`/iç içe liste/nesne (Python `str(...)` gösterimi), `dict` olmayan değerin normalleştirilen bloğa yazılması,
  bilinmeyen `cli` (Python listesi büyürse yanlış ret çıkmasın), `host` yerel değilse (`/byok` uzağa vekil), metin olmayan
  `host`, bozuk/nesne olmayan/okunamayan `settings.json` (Python `settings.json.corrupt-<sha8>` yedeğini yazar), bozuk JSON gövde.

## byok (sır) kuralları
- **Maske yankısı gerçek anahtarı EZMEZ.** `/api/settings` yanıtı `byok`u `{ENV: bool}` verir; istemci o maskeyi geri yollarsa
  (`true`/`false`) alan atlanır. Python'da da aynı hata vardı (`str(True)` = `"True"` yazıyordu): `settings.py`
  `_save_settings_locked`ta düzeltildi, Python testi `py/tests/test_settings_byok_mask_echo.py`.
- Değer yanıta ve günlüğe girmez; crate hiçbir şey loglamaz. Yanıt `redacted_settings` (D2a-1) ile bool'lanır; testler yanıtta
  sır dizesi arar (`secrets_absent`).
- Boş değer anahtarı siler, boşalan sağlayıcı kaldırılır; geçersiz env adı sessizce atlanır (Python gibi).

## Parite (`tests/parity.rs`, Python `web._save_settings` / `_settings_byok` ile)
28 işlenen biçim: yanıt gövdesi + `settings.json` BAYT eşit (dosya yok/boş/dolu, blok birleştirme, liste birleştirme,
bool -> on/off, `0`, kaldırma, `byok` ekleme/silme/maske, `/byok` durum + yazma + üç hata). 20 devredilen biçim: dosya değişmez.
Kilit Python `file_lock` ile AYNI dosyada (`settings.json.lock`, flock): iki yazar birbirini bekler.

## `/ws` uyandırma (kapandı, 11 Ara rsstate)
Python `_json_notify` yazımdan sonra `/ws` yayıncısını uyandırır. Rust artık C3 köprüsüyle aynısını yapar: `SettingsHook::with_wake(ctx.wake)`;
`/api/settings` her Rust cevabında, `/api/settings/byok` yalnız gövdede `value` varken (yazma) uyandırır (`should_wake`). Python'a devredilen
gövdelerde uyandırmayı Python yapar. Canlı denetim S1'de: ayarı değiştir, panel <= 1 sn'de yansımalı.

## Kapsam dışı (C6a'nın geri kalanı)
`/api/usage` ve diğer POST aileleri başka izler. `ucli_cost invalidate` Python önbelleği olduğu için `ucli_cost` yamaları
Python'da kalır.
