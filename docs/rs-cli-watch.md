# `cops watch` Rust karşılığı: dilim 1 (dış dünya çekirdeği)

Kod: `rust/crates/cops-cli/src/watch/{mod,size,sys}.rs`, parite `tests/watch_parity.rs` + `tests/py_watch_oracle.py`.
Anahtar/bağ YOK: `cops-rs watch` yolu bağlı değil, komut Python'a devredilir (varsayılan KAPALI ile aynı sonuç).

## Önce arama (15 Ara)
Tüm `origin/*` ve `gitlab/*` rs/* dallarında `watch`/`SizeFollower`/`LockedHint` arandı: Rust karşılığı YOKTU
(yalnız `cops-ep-term::write` sözleşme yorumu, `cops-ep-term::mirror` = panelin mirror-window ucu, `cops-procscan::mirrors`
= süreç taraması). rsproc CLI izinde de yok.

## Bu dilimde (Python GERÇEK işleviyle parite)
| Python | Rust | not |
|---|---|---|
| `watch.SizeFollower` | `size::SizeFollower` (+ `interpret`, `body_json`) | saat/HTTP `Panel` trait'i; `observe` ateşlenecek boyutu döndürür, çağıran `send`i arka plan iş parçacığında koşar |
| `web._screen_locked` | `sys::screen_locked` | bash boru hattı yerine iki `loginctl` çağrısı; sonuç aynı |
| `graphical_session.status` | `sys::graph_status` | ayar alanları (`auto`, `unlock_enabled`) hariç; `activate/set_lock` YOK |
| `mirrors.focus_window` | `sys::focus_window` | `wmctrl -F -a`, DISPLAY ortamı |
Dış dünya: `Exec` (loginctl/wmctrl), `Panel` (loopback HTTP). Süreç ÖLDÜRME yok; `RealExec` zaman aşımında çocuğu bırakır.

## Bilinçli farklar
- `interpret`: `error` alanı dize olmayan (sayı/liste) değerde Python `str()` yerine JSON metni.
- `LoopbackPanel::post_resize` hata metni `Other` olarak Rust `Debug`; Python `URLError.reason`. Yalnız görüntülenen `last_error`.

## Python'da OLMAYANLAR (cops'un tarifindeki)
- "mirror-window yenileme" Python'da `watch.py`de değil `web._open_mirror_window(force)`: ZATEN Rust'ta (`cops-ep-term::mirror`).
- `xwininfo` Python kodunda YOK (yalnız CLAUDE.md kuralı ve testlerde nöbetçi); taşınacak kod yok.

## Kalan (sonraki dilimler)
TUI görüntüleyici: `Screen/Viewer` çizim, `WsTransport/RestTransport`, `KeyParser/Keys`, `InputController` (yazı/kısa tuş/ham/geçmiş/eylem),
`ContextClient`, `watch_loop`, `run/run_once`. Saf yardımcılar (`parse_target`, `classify_frame`, `fit_lines`, `truncate_ansi`,
`Backoff`) ilk aday. Bağlama = copsdev (`route` + anahtar).

## Dilim 2 (16 Ara): saf metin/çerçeve katmanı (`watch/text.rs`, `unitab.rs`)
`parse_target`, `classify_frame`, `char_width/display_width/truncate_ansi`, `frame_rows/fit_lines`, `fmt_age`, `build_body/build_status`,
`clean_text`, `wrap_text`, `describe_problem`, `popup_layout/build_popup`, `Backoff`. Parite `tests/watch_text_parity.rs` (+ `py_watch_text_oracle.py`):
Python GERÇEK işlevleri; `char_width` TÜM kod noktalarında karşılaştırılır. Genişlik tabloları Python `unicodedata`dan üretilir
(`tests/gen_watch_unitab.py` > `src/watch/unitab.rs`, Unicode 13.0: oracle python3 sürümü değişirse yeniden üret, test kırılır).
Bilinçli sınırlar: `classify_frame` dize olmayan `error` için JSON metni; `py_repr` yalnız ASCII/C1 kaçışları.
Kalan: `KeyParser/Keys`, `Screen/Viewer`, taşıyıcılar (WS/REST), `InputController`, `ContextClient`, `watch_loop`, `run/run_once`.

## Dilim 3 (16 Ara): girdi yardımcıları (`watch/keys.rs`)
`KeyParser` (+`Tok::Key|Paste`, bracketed paste durumu, `PASTE_STALE_SECONDS`, `PASTE_MAX_CHARS` aşımı bütünüyle atılır),
`wants_quit/wants_dismiss`, `one_line`, `drop_last_char/word`, `tail_fit`. Parite `tests/watch_keys_parity.rs`
(+ `py_watch_keys_oracle.py`): Python GERÇEK işlevleri; 12 ayrıştırıcı senaryosu (çok okumaya yayılan yapıştırma, bayat yapıştırma,
1 MiB aşımı, ESC tek başına) + yardımcı örnekleri. Mutasyon (bayat süre eşiği) testi kırdı.
Kalan: `Keys` (ham terminal/tty), `Screen/Viewer`, WS/REST taşıyıcıları, `InputController`, `ContextClient`, `watch_loop`, `run/run_once`.

## Dilim 4 (16 Ara): `Screen` + `Viewer` (`watch/view.rs`)
`Screen<W: Write>` (alternatif ekran/imleç/sarma/bracketed paste dizileri, başlık temizliği, yazma hatası = `dead`, boyut enjekte;
gerçek boyut `real_size`: TIOCGWINSZ, sonra COLUMNS/LINES, 80x24) ve `Viewer` (durum, kare anahtarı, popup gecikmesi/gizleme,
çubuk parçaları, `history_warn_at` amberi, gövde geçersiz kılma, `overlay`/`follow` geri çağrıları, yalnız değişeni çizme).
Parite `tests/watch_view_parity.rs` (+ `py_watch_view_oracle.py`): Python GERÇEK `Screen`/`Viewer` sahte yazıcı/saat/boyutla;
3 sahne (canlı akış+yeniden boyut, sorun/popup yaşam döngüsü, override/overlay/bozuk kare alanları), her adımın çıktısı bayt bayt.
Mutasyon: popup eşiği `>=`→`>` (sınır 3.0 sn senaryosu eklendikten sonra) testi kırdı. `real_size` paritesiz (tty gerektirir).
Kalan: `Keys` (ham tty/termios), WS/REST taşıyıcıları, `InputController`, `ContextClient`, `watch_loop`, `run/run_once`.

## Dilim 5 (16 Ara): taşıyıcı mantığı (`watch/transport.rs`)
`read_token`, `query`/`ws_query` (urlencode), `parse_term_message`, `ws_error`, `WsTransport::run` ve `RestTransport::{fetch,run}`
(Python üreteçleri yerine `on_item` geri çağrılı döngü; `stop` her döngü başında okunur). Dış dünya: `WsConnect/WsConn` (WS),
`HttpGet` (REST), saat, uyku. Parite `tests/watch_transport_parity.rs` (+ `py_watch_transport_oracle.py`): Python GERÇEK
`WsTransport/RestTransport` sahte bağlantı/HTTP/saat ile (8 WS + 10 REST senaryosu: sessizlik eşiği, hata sınıfları, 401/403, bozuk JSON,
arka arkaya tick/uyku); `connect` çağrı argümanları dahil. Mutasyon: `WS_SILENCE` `>`→`>=` ve REST aralığı `<`→`<=` testleri kırdı.
GERÇEK `WsConnect` (tungstenite, `Authorization: Bearer`, `open_timeout` 20 sn, `max_size` 16 MiB, ping yok) ve gerçek `HttpGet`
(`cops_loopback`/`upstream_guard` üzerinden; loopback'e kimlik bilgisi gönderen her bağlantı `Guard::connect` ister) YAZILMADI.

## Dilim 6 (16 Ara): `context_text_from_facts` + `ContextClient` (`watch/context.rs`)
`context_text_from_facts` (Python `round` yarım çifte = `round_ties_even`; bool/ondalık/negatif/eksik alanlar), `ContextClient::{new,fetch_once,run}`
(`HttpGet`/token/saat kapıları; hata yutulur, boş sonuç son iyi değeri siler YALNIZ oturum `running:false` ya da son iyi okumadan `>600` sn sonra).
Parite `tests/watch_context_parity.rs` (+ `py_watch_context_oracle.py`): Python GERÇEK işlev/sınıf; ~350 facts vektörü + 6 istemci senaryosu (URL/Bearer/zaman aşımı günlüğü dahil).
Mutasyon: bayat eşiği `>`→`>=` testi kırdı. Sınır: belirteç tamsayıları i64/u64 aralığında. Gerçek `HttpGet` hâlâ yok (dilim 6'daki WS/REST ile ortak, madde 6).

## Dilim 7 (16 Ara): `InputController` kip makinesi (`watch/input.rs`)
Sekiz kip (normal/yazı/kısa tuş/ham onay/ham/geçmiş/eylem/onay), geçmiş önbelleği + numaralama hizalama (`sync_ref`/`merge`/`history_tick`), durum çubuğu
(`bar`), ham geçiş kilidi/geri sayım, eylem tablosu `ACTIONS`. Dış dünya trait'leri: `Sender`, `History`, `Actions`, `Keys` (gerçek HTTP/tty/`window_actions`
YAZILMADI); görüntüleyici her çağrıda parametre (`handle(&mut Viewer, chunk)`, `bar(&Viewer, cols)`); `host/session` denetleyicide (Rust `Viewer`inde yok).
Parite `tests/watch_input_parity.rs` (+ `py_watch_input_oracle.py`): Python GERÇEK `InputController` sahte gönderici/geçmiş/eylem/tty ile; ~20 senaryo
(yazı satırı, kısa tuş, ham geçiş 8000 karakter parçalama, eylem menüsü/onay/meşgul, geçmiş girişi/çıkışı/büyüme/küçülme/hata/bool-ondalık alanlar), HER adımda
dönüş, kip, tampon, çubuk, gövde geçersiz kılma, popup gizleme, sahte çağrı günlüğü. Mutasyon: ham kilit `>=`, küçülme süresi `>`, kip zaman aşımı `>=` testi kırdı.
Python ince noktası: `_geometry` bool'u DIŞLAR, `_merge` `end`/`start`ta bool'u int sayar (ikisi de taklit edildi). `view.rs`e yalnız `body_override()` okuyucusu eklendi.

## DEVİR NOTU (rstmux, 16 Ara 2026, rs/tmux)
- **Biten (iki remote'ta, anahtar/bağ YOK, Python kehanetli parite):** dilim 1 `cefc252f` (SizeFollower, `screen_locked`, `graph_status`,
  `focus_window`), 2 `2843d1a7` (saf metin/çerçeve), 3 `93953f1f` (KeyParser, girdi yardımcıları), 4 `7a983400` (Screen, Viewer), 5 (bu commit; taşıyıcı mantığı).
  Önceki: `GET /api/files/download` `22bbd072`, `snapshot/save|resume` `b0f470a0` (canlı yolu rs/prov, bu crate bağlanmaz).
- **Yarım kalan: YOK.** Çalışma ağacı temiz; derleme hedefi silindi; alt ajan/arka plan işi yok.
- **Sıradaki (cops-rs watch kalanı, bağımsızdan bağımlıya):** (1) `Keys` (ham tty/termios, `set_passthrough`; paritesi tty ister, pty ile) ;
  (2) `InputSender`, `HistoryClient`, `ActionRunner` (iş parçacıklı HTTP istemcileri; `window_actions` Python modülüne bağlı: `ACTIONS/BY_ID/run_action/PanelClient`, önce onu incele);
  (3) BİTTİ (dilim 7);
  (4) BİTTİ (dilim 6); (5) `watch_loop`, `run`, `run_once`, argparse kaydı (`register`), `quiet_terminal`;
  (6) gerçek `WsConnect`/`HttpGet`; (7) `Route::Watch` + anahtar/varsayılan KAPALI (route eklemek copsdev kapısı).
- **Tuzaklar:** `CARGO_TARGET_DIR=~/.cargo-target/rs-tmux CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`, bitince `rm -rf`;
  Cargo.toml `rust/` altında (repo kökünden `cargo` çalışmaz); ilk derleme ~90 sn: `run_in_background` + `until grep DONE` döngüsü (`sleep` zincirleme engelli);
  `serde_json` ondalık ayrıştırması son basamağı kaydırır: float'ları metin olarak karşılaştır; sahte yanıt listesi tükenirse Python IndexError verir (limitleri yanıt sayısına göre ayarla);
  mutasyon eşdeğer çıkabilir (koşul zaten hep doğru): eşik/sınır senaryosu ekle; Python oracle `python3 -B`, `env_clear`, `PYTHONUSERBASE`; `rust-wave3-plan.md` §5 YALNIZ ana checkout `docs/`ta.
