# cops-ep-files (C6b, dalga 3): dosya okuma bileti saf çekirdeği

Durum (6 Ara, rstmux): saf çekirdek + rota kancaları hazır; rotalar VARSAYILAN KAPALI (durum dizininde `front_files_local` dosyası yoksa kaydedilmez, tek kullanıcı). Yükleme (`/api/files/upload`) Python'da kalır (TBD#483 soru 2 öneri).

| Python | Rust | Durum |
|---|---|---|
| `read_ticket.issue/verify` (HMAC-SHA256, `claudeops-read-ticket:` ön eki, TTL 1800, 2048 sınırı) | `ticket::issue/verify` + `Token::hmac` (cops-auth, ham token sızmaz) | eş; `issue_matches_python_bytes` bayt bayt, Python Rust biletini doğruladı |
| `read_ticket.resolve_url_path` | `ticket::resolve_url_path` | eş (birim) |
| `files._resolve_within_roots`, `_resolve_file` (`os.path.realpath`) | `resolve::realpath/within_roots/resolve_download` | eş (symlink kaçışı, `..`, olmayan yol, dizin, 200 MiB) ; symlink döngüsü Python'da çözülmeden kalır, Rust reddeder (daha sıkı) |
| `web._ticket_file_headers` | `headers::ticket_file_headers` | eş; `mimetypes` küçük tablo (nadir uzantı octet-stream'e düşer, parite denetimi tabloyu genişletir) |

## Rotalar (TBD#489 (a), cops kararı)
- `cops-proxy`: `own_auth("GET", ..)` kayıtları da `RouteHook::may_pass` ile Python'a düşebilir (önceden yalnız panel kimlikli). Düşen istek bayt bayt aynen gider; vekil panel kimliği/`Authorization`/çerez EKLEMEZ (yalnız her aktarımdaki `X-Cops-Front`/`X-Forwarded-For`).
- `GET /readfile/*` (`ReadfileHook`, bilet kimlikli) ve `POST /api/files/ticket` (`TicketHook`, panel kimlikli, `may_pass_body`).
- Rust YALNIZ başarı yolunu cevaplar: yerel host, TAM bir canlı oturum (aynı adlı 2+ ya da yok = Python), kök içi dosya, <= 16 MiB. Rust'ın Python ile AYNI yanıtı kendisinin verdiği iki durum: geçersiz bilet (yok/boş/süresi geçmiş/imzası tutmayan/kurcalanmış) `404 {"error": "not found"}`; boş ad / bozuk JSON / nesne olmayan gövde `400 name_required` (`lang` yalnız `en`). Her şey Python'a: uzak host, `X-Cops-Fwd*`, bilinmeyen/belirsiz/çalışmayan oturum (roster yedeği Python'da), hata kodları (403/404/413 gövdeleri Python'dan), gövde nesne değil / 8 KiB üstü / metin olmayan alanlar. Yani Rust bu yollarda dosya DÖNDÜRMEZ ve yazmaz.
- Başlıklar `ticket_file_headers` (etkin türler düz metin, `sandbox` CSP, inline, `no-store`); bilet çerezi yalnız tek kullanıcıda (`Set-Cookie: cops_ext=...`, çok kullanıcıda kayıt YOK).
- Testler: `tests/e2e.rs` (başarı; 11 olumsuz bilet durumu Python'a gider, dosya dönmez, kimlik eklenmez; bilet ucu token ister, 8 olağandışı gövde Python'a), `cops-proxy/tests/route_table.rs` (`own_auth` + `may_pass`), `copsd/tests/route_force.rs`, `endpoints.json` (2 istek).
- Açılış: `touch <durum dizini>/front_files_local` + copsd yeniden başlat. Geri dönüş: dosyayı sil ya da `front_force_proxy`ya `/readfile/` ve `/api/files/ticket`.
- Bilinen farklar: gövdesi 64 KiB'ı aşan bilet isteği 413 (Python 400); Python'un `mimetypes` tablosu küçük alt kümeyle taklit edilir (bilinmeyen uzantı octet-stream); `os.path.realpath` döngüde Python çözmeden bırakır, Rust Python'a bırakır (reddeder).

## Akışlı yükleme `POST /api/files/upload` (sahip kararı TBD#483 s.2, 6 Ara 22:4x)
- `cops-proxy`: yeni `StreamHook`/`BodySink` (`gate.rs`) + `RouteTable::stream_post`. Karar gövdeden ÖNCE (`start`): `Pass` ise istek Python'a gövdesi okunmadan bayt bayt gider; `Respond` gövde okunmadan yanıt (bağlantı kapanır); `Sink` ise gövde parça parça alıcıya akar (tampon YOK), parçalar arası 60 sn sessizlik (Python `BODY_READ_TIMEOUT`) = kesik. Kimlik vekilde (Panel); `decide_body` çağrılmaz (gövde okunmaz): çok kullanıcıda kayıt edilmez.
- `cops-ep-files::upload::UploadHook` (`files.resolve_upload_target` + `write_upload` eşi): 1 MiB parça, aynı dizinde `.claudeops-upload-*.tmp` (`O_EXCL|O_NOFOLLOW`, 0644), tam uzunluk gelince fsync, izin koru (rwx), `overwrite`: `rename`; yoksa `link`+`unlink` (ezmez, `exists` 409; EPERM/ENOTSUP/EXDEV/EMLINK'te `lexists` yedeği), dizin fsync. Yarım gövde/kopan bağlantı/zaman aşımı: tmp silinir, hedef değişmez (`files_upload_incomplete` 400).
- Rust'ın kendisinin cevapladığı: `name_required`, `filename_required`, `files_empty_upload` (400), `files_upload_too_large` (413, gövde HİÇ okunmadan), başarı `{"ok": true, "path": ...}`, `files_exists` (yarış), `files_incomplete`, `files_io_error`. Python'a (gövde okunmadan): uzak host, imzalı iletim, bilinmeyen/belirsiz oturum, kök dışı/olmayan hedef dizin, geçersiz ad, hedef var + overwrite yok, `no_roots`.
- Anahtar: durum dizininde `front_upload_local` (VARSAYILAN KAPALI, `front_files_local`tan bağımsız); çok kullanıcıda kayıt YOK.
- **Bellek tavanı ölçümü** (`tests/upload_mem.rs`, ayrı süreç): 192 MiB sahte gövde, tepe bellek (VmHWM) artışı 9 MiB; test eşiği 40 MiB. Kalan: yalnız Python'daki `str(OSError)` metni `files_io_error` ayrıntısında Rust'ta `io_error: <Rust metni>` (kaza yolu).
- Testler: `tests/upload.rs` (atomik yazma + izin koruma + overwrite, deterministik hatalar, 413 gövdesiz, 401, Python'a düşen 5 durum dosya yazmaz, kopan bağlantı tmp bırakmaz), `tests/upload_mem.rs`, `copsd/tests/route_force.rs`, `endpoints.json` (3 istek).
