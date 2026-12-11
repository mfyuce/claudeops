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

## Ses akışı (`/api/audio/state`, `/api/audio/live.mp3`; 11 Ara, rstmux)

- `cops-proxy`: yeni AKIŞLI GET YANITI kancası (`gate::StreamGetHook`, `RouteTable::stream_get`): karar yanıttan önce (`Pass`/`Respond`/`Stream`), gövde `http_body_util::channel` kanalından parça parça, yanıt `Connection: close`. Kimlik vekilde yalnız `web.token` (`LocalAuth` sorulmaz: çok kullanıcıda kayıt YOK).
- `cops-ep-desktop::audio`: `audio_stream.py` karşılığı. `parec -d <pactl get-default-sink>.monitor | ffmpeg -> mp3 64k`, bağlantı başına bir boru hattı, dinleyici sınırı 2 (429 `too many listeners`), en çok 6 saat, araç yoksa 503 `audio tools missing: ...`, çıkış yoksa 503 `no default audio output`; `/api/audio/state` JSON'u Python sırasıyla (`ok, available, missing, listeners, max_listeners, source`). Alt süreçler copsd'den doğar, `kill_on_drop`: istemci kopunca gövde düşer, pompa biter, parec+ffmpeg ölür (PID/ağaç öldürme YOK).
- Anahtar: durum dizininde `front_audio_local` (VARSAYILAN KAPALI, `front_desktop_local`tan bağımsız). Geri dönüş: dosyayı sil + restart/SIGHUP.
- Testler `tests/audio.rs` (sahte `Backend`, gerçek vekil): kimlik 401, durum biçimi, 503 iki hata, akış başlıkları, üçüncü dinleyici 429, kopunca boru hattı düşer ve yuva boşalır.
- Doğrulanmadı: gerçek `parec`/`ffmpeg` ile ses (yalnız sahte kaynak); tarayıcıda `<audio>` elle denenmeli; Python ile aynı anda çalışan kendi sayacı yok (Rust anahtarı açıkken akışı Rust verir).
