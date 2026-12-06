# cops-ep-desktop (C6d, dalga 3): uzak masaüstü akış vekilleri

Durum (6 Ara, rstmux): kod + test hazır; rotalar VARSAYILAN KAPALI (durum dizininde `front_desktop_local` dosyası yoksa kaydedilmez; çok kullanıcıda kayıt YOK).

| Python | Rust | Durum |
|---|---|---|
| `remote_desktop.current_port()/current_token()` | `read_daemon`: `remote_desktop.pid` (`<pid> <port>`) + `remote_desktop.token`; `/proc/<pid>/cmdline` `argv[0]` tabanı `uzakgoz`/`screenshare` | eş (pid yaşıyor + ad); fark: `_port_open` ön denetimi yok (kapalıysa bağlanma hatası aynı 502'ye düşer) |
| `GET /desktop/viewer.js\|gestures.js` (`_serve_desktop_viewer`) | `AssetHook` (panel kimlikli, vekil denetler) | eş: daemon yok `503 {"ok": false, "error": "remote desktop daemon calismiyor"}`, hata/200 dışı `502 "<asset> alinamadi"`, başarı `text/javascript; charset=utf-8` + `no-store`, en çok 2 MB |
| `GET /ws/desktop` (`_proxy_desktop_ws`, `_authorized()`: `?token=`/Bearer) | `WsDesktopHook` (`UpgradeHook`): kimlik `Token::authorized`; istek daemon'a iletilir (`authorization`, `cookie`, `origin`, `host`, `x-cops-front` düşer; `token`/`ticket` sorgusu silinir, daemon token'ı eklenir; `Host: 127.0.0.1:<port>`); daemon 101 başlıkları istemciye döner; sonra `copy_bidirectional` ham bayt köprüsü | eş; daemon yok `503 text/plain "remote desktop daemon calismiyor - once /api/desktop/start"`, bağlanamama/yanıt yok `502`, 101 dışı daemon yanıtı durum+başlık+gövde aynen |
| `POST /api/desktop/start\|stop` | YOK (Python) | Python: süreç sahibi (`_proc`/adopt, `cargo build`, yalnız PID-exact kill); Rust'a taşıma ayrı karar |

Testler: birim (yol yeniden yazımı, pid/token dosyası: yeniden kullanılmış pid, token yok), `tests/e2e.rs` (panel token'sız 401; panel token'ı daemon'a gitmez; Cookie/Origin/Host sızmaz; ham bayt iki yöne akar, daemon'un erken baytları (`HELO`) kaybolmaz; daemon yok 503; daemon 403 -> 502), `copsd/tests/route_force.rs`, `endpoints.json` (3 istek).
Açılış: `touch <durum dizini>/front_desktop_local` + copsd yeniden başlat. Geri dönüş: dosyayı sil ya da `front_force_proxy`ya `/desktop/` ve `/ws/desktop`. Canlı denetim: Uzak Masaüstü sekmesi elle (video akışı, dokunma/jest), `cops front stats`.
