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
