# Panel token yenileme (TBD#510 a)

`cops token ...` yalnız Rust'ta (`cops-cli/src/token_cmd.rs`). Token argv'ye, ortama, günlüğe, stdout'a girmez.

## Komutlar

| Komut | Ne yapar |
|---|---|
| `cops token rotate` | KURU KOŞU: yeni token üretmez, yazmaz; eski token'ın geçtiği yerleri ve yapılacakları listeler |
| `cops token rotate --apply` | yeni `web.token` (atomik 0600), eski token `web.token.prev`'e `pending`, yeni bağlantı `new_panel_link.txt` (0600), `config.yaml` güncelle, `tunnel*.log` redakte |
| `cops token link` | `new_panel_link.txt`'yi güncel `tunnel_url.txt` + token'dan yeniden yaz (tünel yeniden başladıysa) |
| `cops token mail-sent` | cops postayı (Gmail) DOĞRULADI: eski token şimdi + 24 sa sonra düşer |
| `cops token finalize` | eski token'ı hemen düşür, bağlantı dosyasını sil; `mail-sent` yoksa REDDEDER |
| `cops token redact LOG...` | eski token stdin'den okunur, günlükte aynı uzunlukta `REDACTED***` ile yerinde değiştirilir (uzak hostlar için) |

## Geçiş (sahip şartı: "mail atabilmelisin yoksa UI'ye giremem")

`--apply` sonrası iki token birlikte geçerlidir (query `?token=`, `Authorization: Bearer`, eski oturum çerezi). `web.token.prev`:
satır 1 eski token, satır 2 `pending` (süresiz) ya da düşme anı (epoch sn); 0600 değilse ya da bozuksa yok sayılır; yeni `web.token`
boşsa tek başına kapıyı AÇMAZ. Eski token yalnız `mail-sent`ten 24 sa sonra (ya da `finalize`) düşer; posta doğrulanmadıkça düşmez.
İkinci `rotate`, geçiş dosyası dururken reddedilir (ilk eski token'ı kilitlerdi). Doğrulayıcı: Rust `cops-auth::Token`
(`read_prev`). Python web'e dokunulmadı (Python yeni özellik kuralı): dış kapı Rust front'tur (tünel onu gösterir), eski token'ı
orada kabul eder ve Python'a YENİ token'ı Bearer olarak geçirir; Python yalnız loopback'ten, yeni token ile çağrılır.

## Bakım penceresi sırası (13 Ara 02:42 sonrası)

1. Canlıya alma temiz bitsin (front restart orada).
2. `cops token rotate` (kuru koşu) çıktısını kontrol et, sonra `--apply`.
3. `claudeops-web` yeniden başlat (Python token'ı başlangıçta okur; o zamana dek front'tan Python'a giden Bearer 401).
4. Tünel adresi değiştiyse `cops token link`.
5. cops `new_panel_link.txt`'yi sahibe Gmail ile yollar, gönderimi doğrular, `cops token mail-sent` çalıştırır.
6. Uzak hostlarda (ulak_31) `tunnel.log`: `cops token redact <log>` (eski token stdin'den).
7. Sahip girdikten sonra ya da 24 sa sonra: `cops token finalize` (isteğe bağlı; süre zaten düşürür), bağlantı dosyası silinir.

## Dokunulmayanlar

`hosts.json` (başka panellerin token'ları), `front.secret`, geçmiş kayıtlar (`~/.claude/history.jsonl`, `~/.claude/projects`,
`backups/chat-dump`, `copschats-*-prv`): yenilemeyle geçersiz olurlar, değiştirilmez.
