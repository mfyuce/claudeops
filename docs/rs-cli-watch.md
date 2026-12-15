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

## Dilim 8 (16 Ara): arka plan istemcileri (`watch/clients.rs`)
`InputSender` (tek iş parçacığı, sıralı POST, `input_id` ile en çok 3 deneme yalnız TAŞIMA hatasında, `close_wait`), `HistoryClient` (en son istek kazanır,
`history_get` saf işlevi), `ActionRunner` (tek eylem, kilit trait'i `ActionLockT`, eylem kapanışı `RunFn` ENJEKTE: `window_actions.run_action` bu dilimde YOK).
`input.rs` trait'lerini (`Sender`/`History`/`Actions`) uygular. Dış dünya: `HttpPost` (yeni, `POST_CONTENT_TYPE`), `HttpGet` (dilim 5), gerçek loopback uygulaması YOK.
Parite `tests/watch_clients_parity.rs` (+ `py_watch_clients_oracle.py`): Python GERÇEK sınıflar sahte urlopen/kilit/eylemle, GERÇEK iş parçacıklarıyla:
istek baytı (Python `json.dumps` gövdesi, ensure_ascii), URL, Bearer, zaman aşımı, yeniden deneme sayısı, hata metinleri (`str()` taklidi: sayı/liste/sözlük/bool),
sıra, en-son-kazanır, `close` zaman aşımı, kilit meşgul/diğer, eylem istisnası, ilerleme metni; 3 koşuda kararlı. Mutasyon: MAX_ATTEMPTS, en-son-kazanır, 404 kolu testi kırdı.
Bilinçli fark: iş parçacığı içi panik "iç hata: <tür>"e düşmez (hata değer taşır: `Err(tür)`); `diag_log` yazımı yok; `InputSender` bilinmeyen tür `try_submit` Err (Python ValueError).
**Kalan:** `window_actions` (PanelClient, ActionLock flock, `run_action`/`find_row`/`spawn_fields`/`preflight`/`check_new_name` (Session.base kuralı), önce Python'u oku),
`Keys` (ham tty), `watch_loop`/`run`/`run_once`/`register`, gerçek `WsConnect`/`HttpGet`/`HttpPost`, `Route::Watch`.

## DEVİR NOTU 1 (ESKİ, yerini 2 aldı; rstmux, 16 Ara 2026, rs/tmux)
- **Biten (iki remote'ta, anahtar/bağ YOK, Python kehanetli parite):** dilim 1 `cefc252f` (SizeFollower, `screen_locked`, `graph_status`,
  `focus_window`), 2 `2843d1a7` (saf metin/çerçeve), 3 `93953f1f` (KeyParser, girdi yardımcıları), 4 `7a983400` (Screen, Viewer), 5 (bu commit; taşıyıcı mantığı).
  Önceki: `GET /api/files/download` `22bbd072`, `snapshot/save|resume` `b0f470a0` (canlı yolu rs/prov, bu crate bağlanmaz).
- **Yarım kalan: YOK.** Çalışma ağacı temiz; derleme hedefi silindi; alt ajan/arka plan işi yok.
- **Sıradaki (cops-rs watch kalanı, bağımsızdan bağımlıya):** (1) `Keys` (ham tty/termios, `set_passthrough`; paritesi tty ister, pty ile) ;
  (2) BİTTİ (dilim 8; `window_actions` portu AYRI sıradaki iş);
  (3) BİTTİ (dilim 7);
  (4) BİTTİ (dilim 6); (5) `watch_loop`, `run`, `run_once`, argparse kaydı (`register`), `quiet_terminal`;
  (6) gerçek `WsConnect`/`HttpGet`; (7) `Route::Watch` + anahtar/varsayılan KAPALI (route eklemek copsdev kapısı).
- **Tuzaklar:** `CARGO_TARGET_DIR=~/.cargo-target/rs-tmux CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`, bitince `rm -rf`;
  Cargo.toml `rust/` altında (repo kökünden `cargo` çalışmaz); ilk derleme ~90 sn: `run_in_background` + `until grep DONE` döngüsü (`sleep` zincirleme engelli);
  `serde_json` ondalık ayrıştırması son basamağı kaydırır: float'ları metin olarak karşılaştır; sahte yanıt listesi tükenirse Python IndexError verir (limitleri yanıt sayısına göre ayarla);
  mutasyon eşdeğer çıkabilir (koşul zaten hep doğru): eşik/sınır senaryosu ekle; Python oracle `python3 -B`, `env_clear`, `PYTHONUSERBASE`; `rust-wave3-plan.md` §5 YALNIZ ana checkout `docs/`ta.

## Dilim 9 (16 Ara): `window_actions` portu (`watch/winact.rs`)
`PanelClient` (`PanelApi` trait'i; gerçek HTTP `HttpGet`/`HttpPost` kapılarının üstünde; gövde Python `json.dumps` baytı `py_dumps`), `ActionLock` (`flock` LOCK_EX|LOCK_NB, yol
`lock_path` = sha1[:10] + güvenli ad, kendi SHA-1 uygulaması; `lock_base` XDG_RUNTIME_DIR/CLAUDEOPS_DIR; `ActionLockT` uygular), `check_target`, `find_row`, `spawn_fields`,
`preflight`, `check_new_name`, `plausible_model`, `run_action` (5 eylem) ve `make_run_fn` (`ActionRunner`a bağlamak için `RunFn`). Parite `tests/watch_winact_parity.rs`
(+ `py_watch_winact_oracle.py`): Python GERÇEK işlev/sınıflar; ~700 `run_action` vakası (eylem x durum x post yanıtı x host, tek Python sürecinde), PanelClient istek baytı/hata sınıfları,
kilit yolları (Python ile aynı) ve süreçler arası flock (Rust tutarken Python meşgul görür). Mutasyon: SHA-1 sabiti, `find_row` tek-çalışan kuralı, hata metni testi kırdı.
Bilinçli sınırlar: `status` beklenen şekilde değilse (`sessions` dizi değil, satır/`settings`/`hosts` öğesi sözlük değil) Python AttributeError verir (ActionRunner'da "iç hata"), burada ilgili parça boş sayılır;
`effort_levels` yalnız dizi/dize; `plausible_model` `\w` = Rust `is_alphanumeric`+`_` (Python `isalnum`; sınır karakterlerde ufak fark olabilir).

## DEVİR NOTU 2 (rstmux, 16 Ara 2026, rs/tmux; bu not DEVİR NOTU'nun yerini alır)
- **Biten (iki remote'ta, anahtar/bağ YOK, canlı yok, hepsi Python kehanetli parite):** dilim 1-5 (`cefc252f`..`2defa4ce`), 6 `30bf7354` (ContextClient), 7 `86830c53` (InputController),
  8 `7ff0301e` (InputSender/HistoryClient/ActionRunner), 9 (window_actions; sha bu belgenin içeren commit'i, `git log -1 -- docs/rs-cli-watch.md`).
- **Yarım kalan: YOK.** Çalışma ağacı temiz, `~/.cargo-target/rs-tmux` silindi, süren alt ajan/arka plan işi yok.
- **Sıradaki (bağımsızdan bağımlıya):** (1) `Keys` (ham tty/termios, `set_passthrough`; pty ile parite: Python `Keys` + Rust, `openpty` ile); (2) gerçek dış kapılar: `WsConnect` (tungstenite, `Authorization: Bearer`,
  `open_timeout` 20 sn, `max_size` 16 MiB, ping yok), `HttpGet`/`HttpPost` (loopback; kimlik bilgisi gönderen her bağlantı `cops_proxy::upstream_guard` `Guard::connect`/`Connector` üzerinden, CLAUDE.md kuralı;
  `cops-loopback` crate'i bakılacak), gerçek `Panel`/`Exec` zaten dilim 1'de; (3) `watch_loop`, `run`, `run_once`, `register` (argparse), `quiet_terminal`, `history_warn_at` (Python `watch.py` 1982-2200 satırları: `_quit_requested`, `_wait_with_ticks`, `watch_loop` ...);
  (4) `Route::Watch` + anahtar/varsayılan KAPALI (route eklemek copsdev kapısı; `ActionRunner`a `make_run_fn(PanelClient)` + `ActionLock::new(lock_base(..))` bağı da orada). `window_actions.py` `Result`'ın `name` alanı yalnız `run_action` çıktısında; `ActResult` (input.rs) onsuz.
- **Tuzaklar:** `CARGO_TARGET_DIR=~/.cargo-target/rs-tmux CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`, bitince `rm -rf`; Cargo.toml `rust/` altında (repo kökünden `cargo` çalışmaz);
  Python oracle çağrısı başına süreç açmak yavaş (~0,2 sn): vakaları TEK süreçte toplu çalıştır (`cases` listesi); iş parçacıklı parite testinde bekleme için `wait_calls`/`wait_idle` kancaları kullan, `sleep` ile tahmin etme, 3 ardışık koşuyla kararlılığı doğrula;
  `serde_json` ondalık/tamsayı ayrımı (`45` vs `45.0`) JSON karşılaştırmasını bozar: sahte kapıda tamsayı sabitleri `as i64` yaz; clippy workspace'te `unwrap`/`expect` YASAK (regex yerine elle denetim); mutasyon eşdeğer çıkabilir: sınır değeri senaryosu ekle;
  CLAUDE.md/TODO.md worktree'de ana checkout symlink'i: gerçek yoldan düzenle, `-prv`ye yalnız açık yolla add.

## Dilim 10: `Keys` (ham tty) `rs/tmux`
- `watch/tty.rs`: `Keys::enter(fd)` (cbreak: ECHO/ICANON kapalı, VMIN=1/VTIME=0, TCSAFLUSH; TTY değilse etkisiz), `set_passthrough(bool)` (ICRNL/INLCR/IGNCR/IXON/IXOFF + ISIG/IEXTEN kapalı, TCSADRAIN), `poll()` (poll+read 64, artımlı UTF-8, geçersiz bayt düşer, yarım karakter bekler), `Drop` = özgün nitelikleri geri koyar.
- Parite: `tests/watch_tty_parity.rs` + `py_watch_tty_oracle.py` (GERÇEK `watch.Keys`, gerçek pty; iflag/lflag/VMIN/VTIME, geri yükleme tam eşitliği, UTF-8 bölünmesi, geçersiz bayt). Mutasyon (passthrough'ta ISIG'i açık bırakmak) iki testi kırdı. Bağ YOK (copsdev).
- **Sıradaki:** (2) gerçek dış kapılar `WsConnect`/`HttpGet`/`HttpPost` (`cops_proxy::upstream_guard`), (3) `watch_loop`/`run`/`run_once`/`register`/`quiet_terminal`, (4) `Route::Watch` + anahtar KAPALI = copsdev kapısı.

## Dilim 11: gerçek dış kapılar `HttpGet`/`HttpPost`/`WsConnect` `rs/tmux`
- `watch/net.rs`: `LoopbackHttp` (GET/POST; `cops_loopback::Client::request_token` = token çağıranın, dosya okunmaz; ek, mevcut `request`/`request_with` davranışı aynı), `TungsteniteConnect` (`tungstenite` 0.29 eşzamanlı, `open_timeout` 20 sn, `max_size` 16 MiB, ping yok, kapanışta 1 sn). Her bağlantıda `Guard::check` ve doğrulanmadan hiçbir bayt (token dahil) gitmez; yalnız 127.0.0.1.
- Hata metinleri Python'a eşlenir: reddedilen bağlantı `[Errno 111] Connection refused`, zaman aşımı `timed out`, WS `InvalidStatus`/`ConnectionClosedOK`. Eşlenmeyen diğer ağ hatalarında metin Python'dan FARKLI olabilir (yalnız `OSError` ayrıntısı).
- Parite: `tests/watch_net_parity.rs` + `py_watch_net_oracle.py` (GERÇEK `urllib` + `websockets`, canlı sahte panel; GET 200/401/403/500/JSON-dışı/dizi/reddedilen, POST 200/401/500/reddedilen, WS msgs/401/500/reddedilen; sunucunun gördüğü istek başlıkları ve gövdesi eşit). Mutasyon: HTTP ve WS Guard'ı kaldırmak `*_guard_refuses_*` testlerini kırdı (WS testi sonradan eklendi, ilk mutasyon yakalanmamıştı). Bağ YOK (copsdev).
- **Sıradaki:** (3) `watch_loop`/`run`/`run_once`/`register`/`quiet_terminal`; (4) `Route::Watch` + anahtar KAPALI + `make_run_fn`/`ActionLock` bağı = copsdev kapısı.

## Dilim 12: `watch_loop`, `_quit_requested`, `_wait_with_ticks`, `quiet_terminal` `rs/tmux`
- `watch/runner.rs`: `FrameSource` (üreteç yerine geri çağırmalı `run`; WS/REST uygulaması hazır), `Io` (görüntüleyici + tuş okuyucu + `InputController` + `Stop`), `Io::quit_requested`, `wait_with_ticks`, `watch_loop`, `DiagLogHandler` (5 sn sınırlayıcı), `QuietTerminal` (iş parçacığı paniklerini `diag.log`'a yönlendirir, kapanışta kancayı geri koyar).
- Tasarım notları: (1) `tick` artık `&dyn Fn() -> f64` (Python'daki çağrılabilir; `WsTransport::run`/`RestTransport::run` imzası değişti, eski çağıranlar `&|| sabit`); (2) `InputController::bar` görüntüleyiciyi ödünç aldığından Python'daki `viewer.overlay = controller.bar` yerine `Viewer.overlay_text`: `Io::render` her çizimden hemen önce `bar`ı hesaplar (aynı `cols`, aynı yan etkiler); (3) `break` = yerel `brk` bayrağı + `stop` işlevi: kaynak bağlantıyı kendisi kapatır; (4) beklenmeyen istisna yerine panik yakalanır (`iç hata: Panic`; Python'daki tür adı farkı bilinçli, parite dışı).
- Parite: `tests/watch_loop_parity.rs` + `py_watch_loop_oracle.py` (GERÇEK `watch_loop`, gerçek `Viewer`/`Screen`, sahte taşıyıcı/saat/uyku/tuş): 13 senaryo (ws biter, REST'e düşme, 60 sn pencere sonrası WS'e dönüş, auth hatası, başarı sonrası hata, geri çekilme sıfırlanması, ws yok, q, x + F2 içindeki Q, bekleme sırasında q, popup gizleme); ekran baytları + çağrı günlüğü + son durum eşit. Mutasyonlar (REST penceresi 30 sn, `backoff.reset` kaldırma, `x` gizleme kaldırma, auth ayrımı kaldırma, REST dönüş devamı kaldırma) hepsi yakalandı (ilk üçü ilk senaryo kümesinde yakalanmamıştı: senaryolar eklendi). Denetleyicili döngü (`controller` verili) bu dilimde parite DIŞI: denetleyicinin kendisi dilim 7'de, döngü bağı `Io` içinde yazıldı ama senaryosu yok.
- **Sıradaki:** dilim 13 = `register` (argparse), `history_warn_at`, `run_once`, `run` (sinyal, ContextClient iş parçacığı, SizeFollower, Screen/Keys/Controller kurulumu); sonra `Route::Watch` + anahtar KAPALI = copsdev kapısı (dokunma).

## Dilim 13: `register` (argparse), `history_warn_at`, `run_once`, `run` `rs/tmux`
- `watch/cmd.rs`: `parse_watch` (yalnız Python ile AYNI sonucu veren biçimler: tam seçenek adları, `--port N` (yalnız ASCII rakam, <=9 hane), `--transport auto|ws|rest`, bayraklar, tek konumsal; `-h`, `=` biçimi, önek kısaltma, `--`, `-`li değer, her hata `Parsed::Delegate` = Python), `history_warn_at(settings.json)`, `run_once` (çıktı yazıcıları enjekte), `run` (parse_target hatası 2, `--once`, tty değil 2, sonra etkileşimli gövde), `interactive` (sinyaller SIGTERM/SIGHUP/SIGINT durdurma bayrağına, `WsTransport`+`RestTransport`, `Screen`/`Viewer`, `SizeFollower` (arka plan gönderimi iş parçacığı), bağlam iş parçacığı (`Io.shared_context`), `tty::Keys`, `InputController` + `InputSender`/`HistoryClient`/`ActionRunner` (`make_run_fn(PanelClient)` + `ActionLock` kilit tabanı `$XDG_RUNTIME_DIR` yoksa durum dizini), `QuietTerminal`, `watch_loop`, kapanışta `shutdown`/`release`/`leave`).
- `Route::Watch` bağı YOK (copsdev kapısı). Test düzeneği: `examples/watch_smoke.rs` (`parse_watch` + `run` çağırır); ÖN KOŞUL `cargo build -p cops-cli --example watch_smoke` (`cargo test --test` örnekleri derlemez).
- Parite: `tests/watch_cmd_parity.rs` + `py_watch_cmd_oracle.py`: argparse (28 belirteç, uzunluk 0-3, ~22 bin kombinasyon; Rust işlediğinde Python da kabul edip alanlar eşit, 1078 vaka Rust'ta işlendi, kalan Python'a devir), `history_warn_at` (12 ayar biçimi), `run_once` (8 yanıt biçimi + token yok + reddedilen bağlantı; stdout/stderr/çıkış kodu eşit), `run` GERÇEK pty altında Rust (örnek ikili) ve Python (`watch.run`) canlı sahte panele karşı: alt ekrana girme, kare çizimi, `q` ve Ctrl-C ile çıkış kodu 0, ekranın geri alınması, bracketed paste yalnız girdi kipinde, durum çubuğu `canlı`, girdi ipucu yalnız girdi kipinde.
- Mutasyonlar: `screen.leave` kaldırma, `history_warn_at` `>= 0`, `--plain` ANSI temizleme kaldırma, bilinmeyen seçeneği devretmeme: yakalandı. `-` ile başlayan değer denetimi kaldırma EŞDEĞER (rakam/seçim denetimi zaten eler).
- Bilinçli farklar: Python `--port` herhangi bir `int`i kabul eder (`+5`, `٥`, `1_0`): Rust yalnız ASCII rakamı işler, kalanı Python'a devreder. `diag_log` satırı `ts` alanını boş yazar (Python ISO zaman damgası; Rust tarafında zaman biçimleyici yok, okuyucular `event`e bakar) ve `statedocs.mirror_log` aynası yok: Route bağında `cops-providers` `DiagLog` ile değiştirilmeli. `FollowSize` gönderimi Python'daki gibi arka plan iş parçacığında; çıkışta bekleyen gönderim beklenmez.
- **Sıradaki:** `Route::Watch` + anahtar KAPALI + `diag_log` bağı = copsdev kapısı (dokunma). rstmux'a ait başka kalem yok; istenirse denetleyicili `watch_loop` senaryoları (`controller` verili) ve `diag_log` zaman damgası.
