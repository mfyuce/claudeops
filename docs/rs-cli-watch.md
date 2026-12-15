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
