# rs-ep-term: terminal okuma uçları (Rust dalga 2, İz B2a)

Dal `rs/state`, taban `main` `34048c58` (B1 birleşmiş). Plan: `docs/rust-wave2-plan.md` bölüm 2 (R1-R6) ve 3 (B2a); B1 kalıbı
`docs/rs-ep-state.md`. Canlıya ALINMADI (servis, `8765`/`28765`, `~/.claude`, sahibin tmux sunucusu dokunulmadı); canlıya alma
cops işi (aşağıda).

## Yapılanlar

| Madde | Kod | Test |
|---|---|---|
| `GET /api/term/output` yerel dalı (web.py `_term_output`, `_term_output_viewport`, `web_term_lite.to_lite`) | `rust/crates/cops-ep-term/src/{lib,frame,lite,mode}.rs` | `tests/real_tmux.rs` (Python'a karşı bayt bayt, gerçek tmux + gerçek süreç), `tests/pure_parity.rs` |
| `GET /api/term/history` yerel dalı (web.py `_term_history`) | `cops-ep-term/src/frame.rs` | `tests/real_tmux.rs` (aralık kırpma, 500 satır sınırı, doyan tamsayılar) |
| Ad çözümü (`_find_running_for_action`, `_term_resolve`) ve 30 sn önbellek (`_TERM_OUTPUT_RESOLVE_TTL`, `_term_resolve_for_output`) | `cops-ep-term/src/resolve.rs` | birim (sahte `Probe`: sıra, kayıtlı taban, süre, hata önbelleğe girmez) + `real_tmux.rs::gone_session_drops_the_cache_and_rescans` |
| Hata şablonları (web.py `ERR`, `_err`) | `cops-ep-term/src/err.rs` | `pure_parity.rs` (6 anahtar x 3 dil değeri, `{...}` içeren ad) |
| Mod algılama (`_detect_mode_in_text`, sağlayıcı desenleri) | `cops-ep-term/src/mode.rs` | `pure_parity.rs` (406 ekran x 8 cli; harf sınıfları tüm BMP'de Python `re.IGNORECASE` ile) |
| copsd kaydı + `--tmux-socket` (yalnız yalıtılmış deneme) | `copsd/src/{routes,lib,main}.rs`, `copsd/Cargo.toml` | `copsd/tests/b2a_routes.rs` (4), `route_force.rs` (gerçek tablo 4 rota) |
| Parite listesi | `cops-parity/requests/endpoints.json` (+6 istek, hepsi `"expect": "local"`) | `route_force::parity_list_matches_registered_routes` |
| Ek: şema sürümü (TODO "B1 bağımsız incelemesi") | `cops-state/src/{store,statedocs}.rs` | `store::tests::read_only_accepts_newer_schema_with_the_docs_contract` |

Kapsam dışı (bilerek): `/api/term/input|key|raw|resize|set-mode` (yazan uçlar), `/ws/term`, `/api/ws-ticket` bilet deposu
(B2b, sahip onayı), uzak host dalı (Python'da), `cops-proxy` kanca türü (değişmedi).

### tmux kullanımı

Yalnız okuma komutları: `has-session`, `capture-pane -e -p -S/-E` (copy-mode YOK), `list-panes -F`, `display-message -p`
(`pane_tty` ve tek süreçli anlık görüntü). Hedef hep `=ad:` (`cops_tmux::exact_target`; `$`, `:`, `#`, denetim karakterli ad
tmux'a hiç gitmez, Python `_exact` ValueError ile aynı sonuç). Bayraklar `cops-tmux`un 3.0a/3.2a ortak kümesi (`docs/rs-tmux.md`);
B2a yeni tmux komutu ya da bayrağı eklemedi, `cops-tmux` değişmedi. Maskeli giriş yoklaması `O_NOCTTY` ile (`cops_tmux::tty_is_masked`).
`real_tmux.rs::every_tmux_call_uses_the_test_socket`: Rust'ın bütün tmux çağrıları argv günlüğü tutan bir sarmalayıcıdan geçirilir;
her satır test soketi (`-L cxet...`) ve geçici `TMUX_TMPDIR` ile başlar, komut kümesi tam olarak `capture-pane`, `display-message`,
`has-session`, `list-panes`; `send-keys`/`copy-mode` ve ön ekli (`-t ad`) hedef yok.

Soket: canlıda `cops` (Python `tmux_backend.TMUX_SOCKET` ile aynı; `b2a_routes::live_socket_is_pythons` Python kaynağını okuyup
denetler), soket dizini süreç ortamındaki `TMUX_TMPDIR`. Canlı servislerde ikisinde de `TMUX_TMPDIR` yok (systemd kullanıcı ortamı,
`~/.bashrc` okundu), tmux `/usr/bin/tmux`. `--tmux-socket AD` yalnız yalıtılmış deneme içindir. Testler: her tmux çağrısı özel
soket + geçici `TMUX_TMPDIR`, `TMUX` ortamı silinir, `kill-server` yalnız kendi soketine; copsd testlerinde kayıt bağlamı da var
olmayan özel sokete ayarlanır (`b1_routes.rs`, `route_force.rs`).

## Python -> Rust eşleme tablosu

Durum: **eş** (aynı sonuç, testle), **fark** (bilinçli, gerekçeli), **Python** (Python'a devredilir).

| Python davranışı | Rust | Durum |
|---|---|---|
| `do_GET` `urlparse(path).path == "/api/term/output"` / `"/api/term/history"` | `RouteTable::get` tam yol; `;param` gibi biçimler tabloya düşmez | eş / Python |
| `name = (qs.get("name") or [""])[0].strip()`; boşsa `name_required` 400 | `cops_auth::query_param` (Python `parse_qs`: boş değer atılır) + `pycompat::strip` | eş (birim + parite) |
| `lang`: yalnız tam `"en"`; `lite`/`viewport`: yalnız tam `"1"`, İLK dolu değer | aynı | eş |
| sıra: ad denetimi, (history) `int()` denetimi, SONRA `host` | `route()` uzak `host`ta `None`: Python aynı sırayla yanıtlar | eş / Python |
| history `int((qs.get("start") or [""])[0])`, `ValueError` -> `invalid_range` 400 | `pycompat::parse_int` (Unicode rakam, `_`, `+`, boşluk; 4300 haneden uzun = `ValueError`, `INT_MAX_STR_DIGITS`, R-B2a-1) -> `i64`e doyurma | eş (`%D9%A3`, `1_0`, `+3`, 23 basamak: izole parite; 4300/4301 hane `parity_settings.rs::int_digit_limit_matches_python`) |
| sınırsız Python `int` | doyurulmuş `i64`: iki kırpma adımı aynı sonucu verir (aynı uca doyan çift ikinci denetimde `invalid_range`) | eş (`i64::MIN/MAX` çiftleri, 23 basamak) |
| `host` yerel değil -> `web_hosts.proxy_get` | `route()` `None` | Python |
| imzalı kimlik iletimi (`X-Cops-Fwd*` başlığı, enterprise `fwd`) | `route()` `None` | Python (bkz. Kimlik kararı) |
| `_term_resolve_for_output`: önbellekte ve 30 sn'den taze ise taramasız | `Resolver` (`RESOLVE_TTL` 30 sn, `production_ttl_is_pythons_30s`) | eş |
| önbellek yalnız başarılı çözümü saklar; hata dalında `pop` | aynı | eş (birim) |
| tarama tek-uçuş (`_shared_find_sessions`, R-B2a-4): çağrıdan SONRA başlamış tarama paylaşılır, patlamada en çok iki tarama | `Resolver::shared_sessions` | eş (Python `test_term_scan_coalesce.py`, Rust `concurrent_cold_resolves_share_scans`); Python'da `_find_running_for_action`ın tüm çağıranları, Rust'ta iki REST ucu |
| önbellek web.py modül sözlüğü: `/ws/term` tikleri ve iki REST ucu ORTAK | copsd'de yalnız iki REST ucunun (Python'un `/ws/term`i kendi önbelleğini kullanmaya devam eder) | fark (R3): sonuç aynı kural; ad başına 30 sn'de en çok bir ek `/proc` taraması (Rust tarafında). Python'da REST'in `pop`u WS kaydını da düşürürdü; WS kendi başarısız capture'ında zaten düşürür |
| `_find_running_for_action`: `find_sessions(measure_cpu=False)`; tam ad; yoksa `s.base == name` ve `get_instance(s.name) is None`; 2+ belirsiz | `resolve::find_for_action` + `cops_procscan::find_sessions(CpuMode::Skip)` + `session::base_name` | eş (gerçek süreçle: tam, tek taban, belirsiz, kayıtlı taban) |
| `get_instance(n) is None` (değeri `null` olan kayıt da "yok") | `!matches!(get, None \| Some(Null))` | eş (null kayıt: birim + izole parite) |
| `find_sessions` içinde agy eşlemesi öğrenilince `agy_sids.json` yazımı | yazılmaz | fark (B1 ile aynı; yalnız agy `sid`ini etkiler, ad/pid/cli değişmez) |
| `procs[0]` (aynı adlı birden çok süreç: tarama sırasındaki ilki) | ilk eleman | eş (`docs/rs-proc.md` sıra paritesine dayanır; aynı adlı iki süreç ayrıca sınanmadı) |
| `ambiguous_name` adaylar `", ".join(...)`, tarama sırası | aynı | eş |
| `is_tmux_backed(pid)`: ata zinciri (6), gerçek uid, `tmux -L <soket>` | `Tmux::is_tmux_backed` (`docs/rs-tmux.md`) | eş (tmux dışı süreç: `not_tmux_backed`) |
| `tmux_has_session` hata/istisna -> `False` | `has_session().unwrap_or(false)` | eş (`:`'lı ad: `term_session_gone`) |
| hata kodları: çözüm hataları ve `term_session_gone`, `invalid_range` (ters/kırpılmış aralık) 200 + `ok:false` | aynı | eş |
| `_err`: `{"ok", "error", "code"}`, `str.format` değeri yorumlamaz | `err::err` tek geçiş | eş (ad `ad {x} ç\x1c`, aday `a, {name}`) |
| `_term_output`: `tmux_capture(lines=2000)` (`-e -p -S -2000`); None -> `pop` + `term_session_gone` | `Tmux::capture(…, 2000)`; hata -> `forget` | eş |
| `tmux_pane_size` None -> `cols/rows/history_size/alternate_screen` `null` | aynı | eş |
| `masked: bool(pane_is_masked_input)` (`None` -> `false`) | `== Some(true)` | eş (getpass benzeri pane: `true`) |
| `mode: _detect_mode_in_text(text, get_provider(cli))` | `mode::detect`; tanınmayan cli `claude` desenleri | eş (406 ekran x 8 cli) |
| `re.IGNORECASE` (`i` ~ `İ`/`ı`, `s` ~ `ſ`), `\s` (U+001C..U+001F dahil), `splitlines`, `strip` | açık karakter sınıfları, `py_splitlines`, `pycompat::strip` | eş (BMP taraması) |
| `viewport=1`: `tmux_pane_snapshot` (tek süreç), `viewport_text`, `tty_is_masked`, `urls/paths` boş, `lite: true` | `Tmux::snapshot` + aynı alanlar | eş |
| snapshot başarısızsa sıradan yola düşülür (önbellek DÜŞMEZ) | aynı | eş |
| snapshot `fields[4].strip()` (Python boşluk kümesi) | `str::trim` (`cops-tmux`) | fark değil pratikte: pty yolu boşluk/denetim karakteri içermez |
| `lite=1`: `to_lite(result)` memo'suz: `ok` ve `rows >= 1` (bool değil) ise son `rows` satır, `urls` (3), `paths` (8, en az 2 kod noktası), sondaki noktalama kırpılır | `lite::to_lite` | eş (406 ekran x 3 `rows`) |
| `viewport_text(text, 0)` Python `[-0:]` = tüm satırlar | aynı | eş |
| `_term_history`: `end < start` -> `invalid_range`; `pane_size` None -> `pop` + `term_session_gone`; `max(start, -hist)`, `min(end, rows-1)`; yeniden ters -> `invalid_range`; `end <= start+499`; `capture_range` None -> `pop` + `term_session_gone`; sondaki tek `\n` atılır | `frame::term_history` | eş (12 aralık + 6 adda iki aralık) |
| `subprocess.run(text=True)`: UTF-8 + evrensel satır sonu; çözme hatası -> `None` | `Output::text` (aynı), hata -> `Err` | eş |
| `self._json(obj, status)`: `json.dumps` (`ensure_ascii`), `Content-Type: application/json; charset=utf-8` | `cops_ep_state::json_response` + durum | eş (bayt bayt, izole parite) |
| `psutil.process_iter` istisnası (`/proc` okunamaz): yanıt yazılmadan bağlantı kapanır | 500 `{"ok": false, "error": "internal error"}` + günlük | fark (B1 "istisna yolları") |
| `HOME` yok | uçlar KAYDEDİLMEZ (`b2a_routes::without_home_term_stays_in_python`) | Python |
| `do_HEAD` yok (501) | yalnız `GET` kayıtlı | Python |

R3 (bellek durumu) özeti: Python'un bu uçlarda dokunduğu süreç içi durum yalnız çözüm önbelleği (yukarıda, fark) ve içerik
anahtarlı desen önbelleği (`_MODE_PATTERN_CACHE`, sonuç aynı). Başka önbellek, damga, poller tetiklemesi ya da yazım yok
(web.py `_term_output`/`_term_history`/`to_lite` okundu). Uydurulan alan yok. Rust bu uçlarda durum belgesine YAZMAZ
(`real_tmux.rs`: durum ve ev dizininin anlık görüntüsü okuma öncesi/sonrası aynı).

## Kimlik kararı

- Python: `action_for("GET", "/api/term/output"|"/api/term/history")` = `term.read` (`/api/term/` öneki; yazan uçlar `term.write`);
  `resources_from`: `name` ve `host` sorgudan -> `Resource(kind="session", host=<qs host>, name=<ad>)`. Yanıt `filter_status` (K3)
  ile SÜZÜLMEZ; `extensions.match_route` yalnız `/api/enterprise/` önekini kabul eder (bu uçlara eklenti kancası yok).
- Enterprise `authorize` (salt okundu, `claudeops_enterprise/auth/service.py`): yönetici her şeye; yönetici olmayan için yerel
  `session` kaynağında oturum sahibi (`owners()`), salt okur atanmış (`viewers()`, `SESSION_VIEWER`) ya da red. Karar yalnız
  İSTEKTEKİ ada bağlı; yanıt içeriği kimliğe göre değişmez.
- Rust: `RouteTable::get` (vekil). copsd-ent `EntLocalAuth`: `on` kipinde aynı eylem tablosu (`cops_auth::authz::action_for`,
  `b2a_routes` denetler) ve aynı kaynak kuralı (`cops_proxy::resources`) ile karar verir; `shadow` kipinde Python karar verir;
  `off` kipinde ve tek kullanıcıda `Default` = yalnız `web.token`. Kanca yalnız izin verilen isteği görür ve izin verilen kişi
  Python'da da aynı baytları görürdü: sızıntı yolu yok. `own_auth` gerekmez.
- Taban adı çözümü (istenen ad `x`, cevaplanan oturum `x7`): yetki istekteki ada verildiği için `x`in sahibi kayıtsız `x7`yi
  okuyabiliyordu (Python'da da). 28 Kas düzeltildi (kapalı yön, iki tarafta): çok kullanıcıda (Python authorizer kayıtlı;
  copsd'de `Hooks.local_auth` takılı, `RouteCtx.multi_user`) `_find_running_for_action` / `Resolver::exact_only` yalnız TAM
  adı çözer; taban ad ve belirsizlik `not_running` (aday adı sızmaz). Tek kullanıcıda davranış aynı. Python bu kuralı TÜM
  tekil hedefli uçlara uygular (dosya, terminal yazma, kapatma); copsd yalnız iki okuma ucunu taşır. Testler
  `py/tests/test_base_name_authz.py`, `resolve.rs` `exact_only_resolver_never_falls_back_to_base`, copsd
  `state_ctx.rs` `term_resolver_is_exact_only_in_multi_user`.
- K9 denetim: Python'da yalnız authorizer kayıtlıyken (`_gate` -> `authz.check` -> denetim kancaları). Rust `on` kipinde
  `gate_audit` aynı kararı denetime yazar; `shadow` kipinde karar (ve denetim) Python'da; `off`/tek kullanıcıda iki tarafta da
  denetim yok. Fark yok.
- Kimlik iletimi (`fwd`): imzalı istek (`X-Cops-Fwd*` başlığı) her kipte Python'a gider (`route()` `None`;
  `b2a_routes::local_pane_in_rust_remote_and_signed_in_python`). Gerekçe: `off` kipinde Rust imzayı görmeden `web.token`la tam yetki
  verir, Python ise imzalı isteği iletilen (daha dar) kimliğe indirir.
- AÇIK NOKTA (cops/sahip; B1'den beri var, B2a'da da geçerli): `ent_fwd_mode=require` iken Python imzasız (yalnız host
  token'lı) isteği durum uçları dışında reddeder (401). copsd-ent `ent_auth_rust=off` iken yerel Rust uçları `Default` ->
  `web.token`la kabul eder: bu kipte terminal okuması imzasız token'la Rust'tan alınabilir. `on`/`shadow` kipinde karar Python'a
  sorulduğu için sorun yok. Öneri: (a) copsd-ent `Off` + `!fwd_off()` iken de Python'a sorsun (enterprise değişikliği), ya da
  (b) `ent_fwd_mode` açık bir host'ta `/api/term/` (ve B1 önekleri) `front_force_proxy`de kalsın. Canlıda `ent_fwd_mode` uzak
  host'larda (yuhem, ulak_31) önemlidir; yerel canlıda değeri okunmadı (doğrulanmadı).
- Çok kullanıcı kipi AÇIK ve `ent_auth_rust=off` iken çerezli kullanıcılar bu uçlarda Rust'tan 401 alır (Python 200 verirdi):
  kapalı yön, veri sızmaz; B1'deki notla aynı. Çok kullanıcı açılmadan önce ya `ent_auth_rust=on` ya da `/api/term/` önekinin
  `front_force_proxy`de kalması gerekir. Canlıda `ent_multi_user` kapalı.

## TICK ölçümü

Yöntem (hafıza `remote-panel-cpu-measurement-method`): `/proc/<pid>/stat` `utime+stime` (sürecin kendisi) ve `cutime+cstime`
(toplanmış çocuklar: her istekte açılan tmux istemci süreçleri) farkı, 60 sn pencere, çekirdek yüzdesi; tmux SUNUCUSU ayrıca.
Önce taban, sonra yük, sonda yeniden taban. Ortam YALITILMIŞ: `unshare -rn` (yalnız loopback, dış ağ yok), geçici
`CLAUDEOPS_DIR`/`HOME`, özel tmux soketi (`tmux -L b2a<pid>x<rastgele>`, geçici `TMUX_TMPDIR`, `-f /dev/null`), rastgele loopback
port; Python paneli worktree `py/`den (periyodik işler kapalı, `tmux_backend.TMUX_SOCKET` özel sokete yamalı), copsd release
`--tmux-socket` ile. Yük: 10 sahte claude oturumu (120x40 pane, 600 satır durağan renkli metin + mod satırı),
`poll.py` oturum başına 1 istek/sn (10 istek/sn), her istekten önce ısınma (önbellek dolu). Betikler scratch'te
(`term/tick.sh`, `env.sh`, `poll.py`, `cpu.py`, `fake_cli.py`, `launch.py`); yalnız başlatılan PID'ler ve kendi tmux sunucusu
kapatıldı. Makine 8 çekirdek, ölçüm boyunca yük ortalaması 3-10 (başka oturumlar): tek koşu, sayılar gürültülü; ±%2-3 puanı
fark saymayın.

Python (istek doğrudan Python portuna; 27 Kas 23:28-23:35):

| Yük (10 x 1 istek/sn) | Python kendi | Python çocuk (tmux istemcileri) | Toplam | tmux sunucusu | ort. gecikme |
|---|---|---|---|---|---|
| taban (yük yok) | %0,5 | %1,6 | %2,1 | %0,0 | |
| `lite=1` | %16,3 | %7,5 | %23,8 | %7,7 | 169 ms |
| `lite=1&viewport=1` | %7,6 | %3,1 | %10,7 | %1,2 | 93 ms |
| tam kare (`lite`siz) | %11,2 | %9,0 | %20,2 | %9,8 | 192 ms |
| `history` 120 satır | %7,8 | %6,1 | %13,9 | %3,0 | 80 ms |
| taban (sonra) | %0,6 | %0,8 | %1,4 | %0,0 | |

Rust (istek copsd'ye, `x-cops-served: local` 650/650; 23:35-23:41; Python paneli aynı anda boşta):

| Yük (10 x 1 istek/sn) | copsd kendi | copsd çocuk | Toplam | tmux sunucusu | Python (boşta) | ort. gecikme |
|---|---|---|---|---|---|---|
| taban | %0,0 | %0,0 | %0,0 | %0,0 | %0,7 | |
| `lite=1` | %3,6 | %6,1 | %9,7 | %6,8 | %0,5 | 65 ms |
| `lite=1&viewport=1` | %1,9 | %1,5 | %3,4 | %0,7 | %0,5 | 5,4 ms |
| tam kare | %4,4 | %6,0 | %10,4 | %6,5 | %0,4 | 70 ms |
| `history` 120 satır | %2,2 | %3,5 | %5,7 | %1,6 | %0,7 | 13,7 ms |
| taban (sonra) | %0,0 | %0,0 | %0,0 | %0,0 | %0,3 | |

Okuma: istek başına iş aynı (3 tmux istemcisi + capture; `viewport` 1 istemci); çocuk (tmux istemcisi) maliyeti iki tarafta benzer
(%6 civarı tam kare/lite), fark sürecin kendi işinde: Python `lite` %16,3 -> Rust %3,6, tam kare %11,2 -> %4,4, `viewport`
%7,6 -> %1,9, `history` %7,8 -> %2,2. Gecikme Python'da GIL ve yükle büyüyor (169/93 ms), Rust'ta tmux süreç süresine iniyor
(`viewport` 5 ms). tmux SUNUCUSU tarafı istek türüne bağlı ve iki tarafta aynı büyüklükte (tam capture `-S -2000`). 30 sn
çözüm önbelleği iki tarafta da açık (10 oturum için 3 sn'de bir tam `/proc` taraması); pencere 60 sn olduğu için her oturum
pencerede ~2 kez yeniden çözüldü (iki tarafta eşit).

Bu ölçüm REST uçlarınındır; panelin terminal görünümü `/ws/term` (Python, B2b) kullanır, REST yolu `cops watch` mirror'ının
yedeği (`lite=1`, canlıyken 1/sn), geçmiş kaydırma (`history`) ve tam kare çekişidir. Canlıdaki gerçek kazanç bu uçların
kullanım sıklığına bağlıdır; canlı ölçülmedi.

## Kabul koşuları

Kapı betiği `~/.claude/claudeops/backups/gates/rsstate/gate-b2a.sh` (B1 `gate.sh` kopyası; günlükler aynı dizinde `b2a-*`;
`CARGO_TARGET_DIR=~/.cargo-target/rs-state`, repoda `target/` yok). Not: B1 `gate.sh` ve günlükleri `~/.cargo-target/rs-state`
silinince kayboldu; kapı yolu sahip/cops kararıyla yeni dizine taşındı. Sonuçlar (28 Kas, tek tam koşu):

- `cargo test --workspace --no-fail-fast`: 1104 geçti, 0 kaldı, 1 yok sayıldı.
- `cargo test -p copsd --no-fail-fast`: 33 geçti, 1 kaldı: `state_dir::taken_port_is_reported_with_the_reason` ("dolu portta
  açıldı sayıldı"). Aynı test aynı kapının workspace koşusunda geçti; tek başına 3 ardışık koşuda 4/4 geçti. B2a koduna dokunmayan
  port/zamanlama testi (makine yük ortalaması 3-10); OYNAK olarak işaretlendi, kök nedeni araştırılmadı. `b2a_routes` 4/4,
  `route_force` 6/6 (gerçek tabloda 4 rota force_proxy ile Python'a gidiyor, parite listesi eşleşiyor), `b1_routes` 3/3.
- `cargo clippy --workspace --all-targets -- -D warnings`: temiz. `cargo fmt --all --check`: temiz.
- Eşlemeler `--check`: steward `map.py` (EKSİK 0), procscan `mapping.py` (2232 satır, EKSİK 0, hata 0), hosts `mapping.py`
  (1311 satır, AÇIK 0, hata 0) temiz. review `map_table.py`: KIRMIZI, "eşleme tablosu bayat". Yeniden üretilen tablodaki tek
  fark `load_history` satırına eklenen "okuma sırasında başka iş parçacığı yazdı (dosya karşılaştırılmadı): 1" parçası; betik
  bu yarış parçasını karşılaştırmadan siler ama önündeki "; " ayıracını silmez (`map_table.py` `race` deseni yalnız SONRAKİ
  ayıracı yutar). B2a ile ilgisiz oynak denetim; `docs/rs-rev.md` değiştirilmedi. Yeniden koşu (`cops-review-core --test parity` + `map_table.py --check`, günlük `b2a-map-rev-2.log`): temiz (rc 0).
- `cargo tree -e features -i serde_json -p copsd`: `preserve_order` 0 satır (R1).
- `cargo build --release -p copsd`: başarılı, 9 045 112 bayt.
- Birim/entegrasyon (`cops-ep-term`): 15 birim, `real_tmux` 3 (84 istek Python'a karşı bayt bayt; argv günlüğü; önbellek düşüşü),
  `pure_parity` 2 (406 ekran; BMP sınıfları). Mutasyonla kırmızı gösterildi: `i` sınıfından `ı`, `\s` sınıfından U+001C..1F ve
  URL deseninden U+001C..1F çıkarılınca iki parite testi de kırmızı (geri alındı).

İzole parite koşusu (canlıya dokunmadan; `unshare -rn`, geçici `CLAUDEOPS_DIR`/`HOME`, özel tmux soketi + geçici `TMUX_TMPDIR`,
worktree Python paneli + release copsd `--tmux-socket`; betikler scratch `term/parity.sh`, `term/bytecmp.py`, `term/fake2.py`).
Fikstür: 11 tmux oturumu (tam ad, tek taban, belirsiz taban, kayıtlı taban, maskeli, alternatif ekran, copilot, ucli, Türkçe ad,
başka adlı tmux oturumundaki süreç) + tmux dışı süreç; hepsi durağan içerik.

| Kip | `term-requests.json` (178 istek) | `endpoints.json` (11) | Bayt karşılaştırması (durum + Content-Type + gövde) | Ek |
|---|---|---|---|---|
| files | geçti 178, fark 0, hata 0, hepsi `local` | geçti 11 | 178 istek, fark 0 | `host=yuhem` ve `X-Cops-Fwd-Sig` -> `python` |
| db | geçti 178, fark 0, hata 0, hepsi `local` | geçti 11 | 178 istek, fark 0 | aynı |

Sonuç dağılımı (her kipte): 200 `ok` 71, `not_running` 24, `ambiguous_name` 17, `not_tmux_backed` 17, `term_session_gone` 17,
`invalid_range` 11; 400 `invalid_range` 18, `name_required` 3.

## Ek: şema sürümü düzeltmesi (TODO "B1 bağımsız incelemesi")

Sorun: `Store::open_read_only` şema sürümünde TAM eşleşme istiyordu. Python yeni göç ekleyip canlı DB'yi `v3`e taşıyınca güncellenmemiş
copsd'nin her okuması `Schema` hatasıyla dosya aynasına düşüyordu (`statedocs` her okumada `read X: DB sürümü 3 ... -> dosya`
satırı yazıyordu: sessiz değildi ama her istekte tekrar eden, gürültülü bir düşüş).

Karar: salt OKUMA açılışı daha yeni sürümü kabul eder, YAZMA açılışı tam eşleşmede kalır.

- Neden `>=` (okuma için): `store.py` sözleşmesi göçlerin yalnız SONA eklendiğini, var olan öğenin değiştirilmediğini söyler; yeni bir
  göç eski okuma sorgularını bozmaz. Yine de Rust'ın okuduğu `docs(name, body, version, updated)` sütunları açılışta hazırlanarak
  sınanır (`READ_CONTRACT`); yoksa `Schema` hatası ve dosyaya düşüş (eskisi gibi). Daha ESKİ sürüm reddedilir.
- Riskler tartıldı: db kipinde dosya aynasına düşmek, ayna yazımı başarısızken BAYAT değer okumak ve elle düzenlenen aynayı (Python
  okumaz) okumak demektir; Python ile ayrışma kaynağıdır. Bilinmeyen (yeni) şemayı okumanın riski, sözleşmeyi bozan bir göçün
  (sütun anlamı değişimi) yanlış okunmasıdır; bu durumda gövde JSON değilse `BadDoc` -> dosya, sütun yoksa `Schema` -> dosya.
  Kalan risk (aynı sütunda anlamı değişen veri) yalnız sözleşme ihlaliyle olur. Yazma tarafında bilinmeyen şemaya yazmak çok daha
  zararlı olduğu için tam eşleşme korunur.
- Parite: `cops-state/tests/parity.rs` zaten `SCHEMA_VERSION == len(store.MIGRATIONS)` denetler (Python göç ekleyince kırmızı,
  ikili güncellenmeden birleştirilemez). Çalışma anında daha yeni şema görülürse süreç başına sürüm başına BİR kez günlüğe
  yazılır (`StateDocs::read_only_store`).
- Test: `store::tests::read_only_accepts_newer_schema_with_the_docs_contract` (daha yeni: okunur ve `schema()` döner; yazma açılışı
  reddeder; eski: red; sütunu eksik yeni: red; aynı: kabul).

## Canlıya alma ve geri dönüş (cops yapacak)

1. Önce öneki Python'a sabitle: `~/.claude/claudeops/front_force_proxy` dosyasına `/api/term/` satırı ekle, `kill -HUP <copsd pid>`
   (restart yok). Önek yazan uçları ETKİLEMEZ: `front_force_proxy` yalnız Rust tablosunda kayıtlı yolları Python'a geri verir;
   `/api/term/` altında tabloda yalnız iki GET okuma ucu var (`b2a_routes::b2a_routes_registered_read_only_with_python_action`),
   yazan uçlar (`input|key|raw|resize|set-mode|open-window|mirror-window`) ve `/api/term/chat` tabloda değil, zaten Python'a gider.
   `/ws/term` `/api/term/` altında değildir.
2. `main`e birleştir, `cargo build --release -p copsd` (ÖZELLİKSİZ; kökten `cargo build --release` DEĞİL, R1), `bin/copsd` ->
   `copsd.prev`, yenisini koy, YALNIZ `claudeops-front.service` restart. Günlükte `copsd: yerel uç açık: GET /api/term/output` ve
   `GET /api/term/history` satırları; `copsd: tmux soketi:` satırı OLMAMALI (canlı `--tmux-socket` almaz).
3. Önek duruyorken canlı çifte parite: `cops-parity rust/crates/cops-parity/requests/endpoints.json` (8765 dış, 28765 iç); önekli
   koşuda Rust tarafı da Python'a gider.
4. Öneki sil + `kill -HUP`; parite yeniden: 0 fark ve `served local` (B2a'nın 6 isteği olmayan oturum adıyla: canlı pane'e
   dokunmaz). Gerçek bir pane için ek elle denetim: sessiz bir oturumda `viewport=1&lite=1` iki porttan art arda (pane zamanla
   değiştiği için yalnız durağan pane'de bayt eşitliği beklenir). `/api/front/stats` `local` sayacı artmalı.
5. 24 saat `route_hook_failed` ve `copsd: /api/term/` hata satırı yok; panelde terminal açılır, geçmiş kaydırılır, `cops watch`
   mirror'ı (REST yedeği `lite=1`) çalışır.
- Geri dönüş (uç bazında): `/api/term/` önekini `front_force_proxy`ye geri yaz + `kill -HUP`. Tam geri dönüş: `copsd.prev` + front
  restart.
- copsd-ent: çekirdek rev iki `Cargo.toml`da birlikte yükselir; `run_auth_on.py` e2e bu uçlarda 401/403 kuralını korumalı
  (koşulmadı). Yukarıdaki `fwd` açık noktası karara bağlanmadan `ent_fwd_mode != off` olan bir host'ta önek KALMALI.

## Doğrulanmayanlar

- Canlı çift paritesi, `/api/front/stats` sayaçları, 24 saatlik günlük, canlı TICK (canlıya dokunulmadı; ölçüm yalnız yalıtılmış).
- tmux 3.0a (yuhem): yerelde yalnız 3.2a var. B2a yeni tmux komutu/bayrağı eklemedi; kullanılanlar `cops-tmux`un iki sürümde
  ortak sayılan kümesi (`docs/rs-tmux.md`), 3.0a'da gerçek koşu yapılmadı. B2a yalnız YEREL pane'i cevaplar; yuhem'in kendi
  copsd'si bu sürümle canlıya alınırsa 3.0a orada sınanmalı.
- copsd-ent derlemesi ve `run_auth_on.py`/`run_auth_shadow.py` e2e (enterprise yalnız okundu). `RouteCtx`a alan eklendi (`tmux`);
  copsd-ent `RouteCtx`i kurmuyor, `register` imzası değişmedi.
- `ent_fwd_mode` + `ent_auth_rust=off` açık noktası (Kimlik kararı): kodla gösterildi, e2e ile sınanmadı.
- Aynı adlı iki canlı süreçte `procs[0]` seçimi: `cops-procscan` sıra paritesine dayanır, B2a'da ayrıca sınanmadı.
- Başsız tarayıcıda terminal görünümü ve `cops watch` mirror'ı (gövde Python'la bayt bayt aynı; arayüz değişikliği beklenmez).
- İkili boyutu: release `copsd` 9 045 128 bayt (B1 belgesi 6 495 608; +2 549 520, +%39). Hangi bağımlılığın büyüttüğü (`cops-tmux`
  + `regex` Unicode tabloları + `cops-ep-term` olası) ayrıştırılmadı. RSS ölçülmedi.
- Ölçüm sırasında (27 Kas 23:35:54) `~/.cargo-target` altındaki `rs-*` hedef dizinleri (B1 kapı günlükleri dahil) bu işin
  dışında silindi; ölçümdeki copsd silinmeden önce başlamıştı, sonuçlar etkilenmedi; ikili ve kapı yeniden üretildi.

# B2b: `/ws/term` yerel dalı ve WS bilet deposu (TBD#480, 6 Ara)

Dal `rs/tmux`, taban `main` `1797e834`. Sahip onayı TBD#480 ("B2b EVET, parite + başsız tarayıcı denemesiyle canlıya"). Plan:
`docs/rust-wave2-plan.md` R6, B2b, §4; ders 2.8 (`docs/rust-lessons-from-python.md`). Canlıya ALINMADI (servis, `8765`/`28765`,
`~/.claude/claudeops`, sahibin tmux sunucusu dokunulmadı); canlıya alma cops işi (aşağıda).

## Tasarım

### R6: yükseltme alabilen kanca

`RouteResponse` tamponludur (`gate.rs`), `RouteHook::handle` bağlantıya erişemez; WS rota tablosundan bu türle cevaplanamaz.
Yeni tür `gate::UpgradeHook` (`route`: G/Ç'siz, yan etkisiz üstlenme; `prepare`: kimlik + doğrulama + el sıkışma, G/Ç yapabilir) ve
karar `gate::Upgrade` (`Respond(RouteResponse)` ya da `Accept { headers, session }`). Kayıt `RouteTable::ws(desen, kanca)`: tabloda
sıradan bir `GET` satırıdır, bu yüzden `force_proxy`, `/api/front/stats` sayaçları, parite listesi denetimi ve `route_force`
yardımcısı aynen çalışır. Vekil (`lib.rs` `try_table` -> `upgrade_response`): `prepare` ayrı görevde, 10 sn sınırla (`upgrade_call`:
panik 500, süre aşımı 503, Python'a düşülmez: kanca bileti tüketmiş olabilir); `Accept` ise `hyper::upgrade::on` alınır, 101 +
kancanın başlıkları yazılır, oturum (`WsSession::run`) yükseltme tamamlanınca ayrı görevde bağlantı kapanana dek koşar. Kimlik
`Auth::Own`: `LocalAuth` SORULMAZ, kanca bilet ya da token denetler. Bu yüzden `ws` kaydı yalnız `LocalAuth` takılı değilken yapılır
(aşağıda "çok kullanıcı").

### Bilet deposu: tek sahip

Python'da bilet (`ws_ticket.py`) `POST /api/ws-ticket` ile doğar, `/ws` (durum yayını) ve `/ws/term` el sıkışmasında tüketilir
(`_authorized_ws`; çok kullanıcıda `_principal`). Panel her (yeniden) bağlanmada yeni bilet alır (`wsAuthQS`), alamazsa `?token=`e
düşer. `/ws` bu dalgada Python'da kalır; bilet deposu Rust'a geçince Python'a giden el sıkışmalar da Rust biletini taşır.

Kural: bilet YALNIZ onu veren depoda yaşar ve her tüketim onu siler; "kim verir" o anda `POST /api/ws-ticket`i kimin cevapladığıdır
(tek bir istek tek yere gider, iki depo aynı bileti asla tutmaz). Tüketen taraf önce kendi deposuna, bulamazsa ötekine bakar:

| `POST /api/ws-ticket` | El sıkışma | Tüketim |
|---|---|---|
| Rust (`ws_ticket::TicketStore`) | `/ws/term` Rust | Rust deposu (bulunamazsa Python iç ucu, bkz. alt satır) |
| Rust | `/ws` ya da Python'a giden `/ws/term` (uzak `host`, `interval`, `force_proxy`) | vekil köprüsü (`Proxy::with_ws_tickets`): Rust deposunda geçerliyse silinir ve upstream isteğe `Authorization: Bearer <web.token>` eklenir; Python `_authorized_ws` biletini bulamaz, `_authorized()` Bearer'ı kabul eder (tek kullanıcıda ikisi de `LEGACY`) |
| Python (`force_proxy` `/api/ws-ticket`) | `/ws/term` Rust | Rust deposunda yok -> `POST /api/_internal/ws-ticket/consume` (ön kapı gizlisi, `front.ws_ticket_consume`, tek atomik çağrı); geçerli + kimliksiz ya da `legacy` kabul, kişiye bağlı RED |
| Python | Python'a giden | köprü bileti Rust deposunda bulamaz, istek DOKUNULMADAN gider, Python kendi deposunda tüketir |

Tek kullanım iki depoda da korunur: köprü ve Rust WS kendi deposunda bulduğu bileti siler (geçersiz/süresi dolmuşu da); Python'a
yalnız Rust deposunda olmayan bilet sorulur ve Python da siler. `force_proxy` değişiminde (SIGHUP) açık sekme kırılmaz: Python'un
verdiği ama henüz kullanılmamış bilet Rust WS'te iç uçtan tüketilir; Rust'ın verdiği bilet Python'a giden istekte köprülenir.
Süreç yeniden başlarsa o sürecin biletleri düşer (Python'da da öyle); panel yeni bilet alır.

Kimlik: Rust bileti, alındığı andaki `web.token`un çerez özetine (`Token::cookie_value`, HMAC) bağlanır; tüketimde o anki token'ın
özetiyle karşılaştırılır. Token döndürülünce eski token'la alınmış bilet RED (Python tek kullanıcıda kimliksiz bilet tutar ve kabul
eder: fark, kapalı yön, en çok 30 sn'lik pencere). Token'ın kendisi depoda tutulmaz; köprünün eklediği `Authorization` yalnız
loopback Python'a giden istekte, günlüğe/URL'ye/argv'ye yazılmaz (`Token::bearer_value`).

Çok kullanıcı (`LocalAuth` takılı = `RouteCtx.multi_user`; copsd-ent `ent_multi_user` açıkken): `/ws/term` ve `/api/ws-ticket`
KAYDEDİLMEZ, köprü TAKILMAZ (`routes::ws_tickets_owned`); bilet de WS de Python'da (tek sahip Python). Gerekçe: Python bileti
`Principal`e bağlar ve el sıkışmada o kimliği geri verir (K3 süzgeci `_cur_principal` okur); `LocalAuth::decide` yalnız karar döner,
kimliği vermez: Rust ne bileti kişiye bağlayabilir ne de Python'a kimliği taşıyabilir (Python'a yeni kimlik başlığı = Python'a yeni
özellik, yasak). SAHİBE (ileride): çok kullanıcıda da Rust'ın sahiplenmesi için enterprise `LocalAuth`a "kim" döndüren bir yöntem
(çekirdekte varsayılanlı trait yöntemi) ve Python'a imzalı kimlik aktarımı gerekir; bugün gerek yok (`ent_multi_user` kapalı).

### Tuş girişi ve yazan mesajlar

Python `/ws/term` istemciden gelen mesajı İŞLEMEZ: `_reader_loop` gelen baytları yalnız protokole verir ve olayları atar (Ping'e
Pong, Close'a yanıt kütüphanenin işi); tuş/metin/boyut `POST /api/term/input|key|raw|resize` REST uçlarıyla gider (Python, bu
dalgada YOK). Panel tarafı da öyle: `useTermOutput.ts` yalnız `onMessage` dinler, `send` çağrısı yok (`grep` ile bakıldı;
`cops watch` aynı). Yani "yazan WS mesajı" diye bir yol yok; Rust oturumu da gelen mesajı yalnız canlılık sayar. Yazan yol açılmadı.

Tek bağ: Python'un girdi uçları yazdıktan sonra `web_ws.notify_term_activity(name)` ile AYNI süreçteki `/ws/term` döngülerini uyandırır
(hemen bir yoklama + 3 sn hızlı yoklama). Rust döngüsüne bu uyandırma ulaşmaz. Veriler: varsayılan döngü zaten 0,2 sn'de bir yoklar,
uyandırmanın kazancı en çok 0,2 sn'lik bir bekleyişi atlamaktır (hızlı yoklama da 0,2 sn: değişmez). `interval` verilmiş (mirror,
0,3-5 sn) bağlantıda ise kayıp büyük olurdu (yankı `interval` kadar gecikir). Karar: `interval` parametresi olan istek Python'a gider
(`WsTermHook::route`), varsayılan sıklıkta Rust; yazdıktan sonraki yankı Rust'ta en çok 0,2 sn geç görünebilir (fark, ölçülmedi:
panel REST yedeği 3 sn'de bir zaten çeker). Uyandırmayı Rust'a taşımanın yolu girdi uçlarının Rust'a geçmesidir (bu dalga dışı).

## Python -> Rust eşleme tablosu (B2b)

| Python davranışı | Rust | Durum |
|---|---|---|
| `do_GET` sırası: kimlik (`_authorized_ws`) -> `_gate` (tek kullanıcıda yok) -> `name` boş 400 -> `_ws_accept` | `route()` önce el sıkışma geçerliliğine bakar (geçersizse Python), sonra `prepare`: kimlik -> ad -> 101 | eş / Python |
| `_authorized_ws`: `ws_ticket.consume(ticket)` YA DA `_authorized()` (`?token=`, Bearer) | `ws::ws_authorized`: Rust deposu, yoksa Python iç ucu, sonra `Token::authorized` | eş (+ kimlik bağı farkı, yukarıda) |
| `_unauthorized()` 401 `UNAUTHORIZED_HTML`, `text/html; charset=utf-8` | `ws::unauthorized` | eş (bayt, `tickets_are_single_use_bound_and_expire`) |
| ad yok -> 400 `_err(lang, "name_required")` | aynı (bilet tüketilmiş olur, Python'da da) | eş |
| websockets `accept`: `Connection` içinde `upgrade`, tek `Upgrade: websocket`, tek `Sec-WebSocket-Version: 13`, tek ve katı base64 16 baytlık anahtar; aksi 4xx | `ws::handshake_key`; geçersizse `route()` `None` -> Python reddeder | eş / Python (birim) |
| 101 başlıkları: `Date`, `Upgrade`, `Connection`, `Sec-WebSocket-Accept`; uzantı yok (`ServerProtocol()`) | aynı + `harden` başlıkları (+ istenirse `x-cops-served`) | fark (tarayıcıya etkisiz) |
| `host` yerel değil, `X-Cops-Fwd*` | Python | Python |
| `interval` verilmiş (`parse_term_interval`: 0,1'e çift yuvarlama, en çok 5 sn, ≤0,2 sn/geçersiz = yok) | `ws::parse_interval`; döngü o aralıkta yoklar, `notify_activity` uyandırması hemen yoklatır ve 3 sn varsayılan sıklığa döner (`WAKE_BURST`) | eş (C2b; birim + e2e `interval_connection_polls_slowly_and_wakes_on_input`) |
| `_term_fetch_fn` yerel: `_term_output(name, lang[, viewport])`, `lite` ise `to_lite(.., memo)` | `frame::term_output` + `lite::to_lite_memo` (satır satır tarama) | eş (ilk kare 16 durumda bayt bayt; memo dizisi parite testi) |
| `_encode_term`: `json.dumps({"type": "term", "data": ..})` | `ws::encode_term` (`pyjson`) | eş |
| `_term_poll_loop`: anahtar (ok, text, cols, rows, error, history_size, alternate_screen, masked, mode, urls, paths) değişince ya da 30 sn'de bir yolla; 0,2 sn eksi yoklama süresi bekle; `fetch_fn` istisnası tick'i atlar | aynı (`dedup_key`, `HEARTBEAT`, `POLL`); süreç tablosu hatası tick'i atlar, bağlantı başına bir kez günlüğe | eş (birim + e2e) |
| `_reader_loop`: 30 sn sessizlikte Ping, ardından 30 sn daha hiçbir bayt yoksa kapat (Close yollamadan) | aynı (`IDLE`); bağlantı düşürülür | eş (`silent_client_is_pinged_then_dropped`, süre 400 ms'ye indirilmiş) |
| gelen mesaj sınırı `max_size` 1 MiB (aşan: Close 1009) | `max_message_size`/`max_frame_size` 1 MiB (aşan: bağlantı düşer) | fark (küçük; panel mesaj yollamaz) |
| `notify_term_activity` uyandırması | yok | fark (yukarıda) |
| çözüm önbelleği REST ile ortak (`_term_resolve_for_output`) | Rust WS, Rust REST uçlarıyla aynı `Term` önbelleğini paylaşır; Python'un önbelleği ayrı | eş (Rust içinde) / R3 |
| `POST /api/ws-ticket`: `_authorized()` yoksa 401 HTML; `{"ok": true, "ticket": token_urlsafe(24), "ttl": 30}`; gövde okunmaz | `ws::TicketHook` (`own_auth`), gövde en çok 64 KiB okunup atılır | eş (`ticket()` yardımcısı bayt sırasını denetler) |
| `ws_ticket`: 30 sn, tek kullanım, `MAX_PENDING` 256 (önce süresi dolanlar, sonra en erken bitecek), bellekte | `cops_proxy::ws_ticket` | eş (birim) |
| çok kullanıcı: bilet `Principal`e bağlı | kayıt yok, Python | Python |

## Testler

- `cops-proxy` birim (`ws_ticket.rs`): biçim (32 karakter base64url, Python `urlsafe_b64encode` vektörleri), tek kullanım, tam 30 sn'de
  geçersiz, süresi dolanın da tüketilmesi, 256 sınırı ve süpürme.
- `cops-ep-term` birim (`ws.rs`): el sıkışma denetimi (eksik/yanlış başlık, iki anahtar, bozuk base64), uzak/imzalı/`interval`/
  yükseltmesiz istek Python'a, kare kodlaması ve tekilleştirme anahtarı.
- `cops-ep-term/tests/pure_parity.rs::memo_lite_sequence_matches_python`: 170+ karelik dizi (tekrar, satır ekleme, satırları bölen
  bitmemiş OSC) Python `to_lite(.., memo)` ile bayt bayt; memo'suz yoldan gerçekten ayrışan örnek var.
- `cops-ep-term/tests/ws_e2e.rs` (gerçek vekil + gerçek tmux yalıtılmış soket + gerçek istemciler, ağsız):
  - `first_frames_match_python_byte_for_byte`: 16 durum (4 ad x 4 lang/lite/viewport) ilk kare Python `_term_fetch_fn` +
    `_encode_term` ile bayt bayt (ok tam, ok lite, `not_running`).
  - `two_real_clients_one_closes_the_other_keeps_streaming` (ders 2.8): Rust istemcisi + Python `websockets` istemcisi (ping 0,3 sn,
    zaman aşımı 0,6 sn) aynı pane'de, ikisi de kendi biletiyle; değişikliği ikisi görür, Rust istemcisi kapanınca Python istemcisi
    ping'leri yanıtlanarak yeni kareyi alır.
  - `tickets_are_single_use_bound_and_expire`: kimliksiz 401 (HTML bayt), bilet ucu token ister, ikinci kullanım 401, ad yok 400 +
    bilet tüketildi, süresi dolmuş 401, başka kimliğe bağlı 401, token döndürülünce eski bilet 401 + yeni token geçer, Python bileti
    (iç uç) kimliksiz geçer, kişiye bağlı ve geçersiz 401; Rust deposunda bulunan bilet Python'a sorulmaz; depo boşalır.
  - `force_proxy_bridge_and_stats`: `/ws/term` + `/api/ws-ticket` önekleri: istekler Python'a, geçerli Rust bileti köprülenir
    (upstream `Authorization: Bearer`), tüketilmiş bilet köprülenmez, `/ws` de köprülenir; liste boşalınca yerel; `/api/front/stats`
    `/ws/term` local/forced, `/ws` fallback (bilet panel kimliği sayılır), `/api/ws-ticket` local/forced.
  - `silent_client_is_pinged_then_dropped`: sessiz ham istemciye Ping (0x89 0x00), sonra bağlantı kapanır; Pong veren istemci açık.
  - Mutasyon: kimlik denetimi kaldırılınca ve köprü `Authorization` eklemeyince ilgili iki test kırmızı (geri alındı).
- copsd: `tests/b2b_ws.rs` (ikili düzeyinde: bilet + WS yerel 101 ve ilk kare, ikinci kullanım 401, `front_force_proxy`
  `/ws/term` + `/api/ws-ticket` + SIGHUP ile ikisi Python'a (502), dosya silinip SIGHUP ile yerel, süreç yaşar, sayaçlar;
  çok kullanıcıda iki uç kayıtsız; `HOME` yoksa yalnız bilet ucu), `tests/route_force.rs` (kayıtlı 13 rotanın her biri önekle
  Python'a; WS kaydı için el sıkışma başlıklı istek), parite listesi `cops-parity/requests/endpoints.json` (+3 istek: WS ad yok
  400 iki biçim, `POST /api/ws-ticket` `dynamic: ticket`).

## Başsız tarayıcı denemesi (6 Ara, yalıtılmış)

Kurulum (betikler scratch `br/`: `run.sh`, `panel.py`, `ticker.py`, `cdp.mjs`): geçici `CLAUDEOPS_DIR`/`HOME`/`TMUX_TMPDIR`, özel tmux
soketi (`cxbr<pid>`), sahte claude oturumu `qqb2bbr` (saniyede bir satır yazar), worktree Python paneli (`tmux_backend.TMUX_SOCKET`
özel sokete yamalı; periyodik işler, değnekçi döngüsü, uzak yoklayıcı, model tazeleme, ucli metrik örnekleyici KAPALI) iç port
28901, debug copsd 28900 (`--dist py/webui/dist`, `--tmux-socket`), kendi profilli başsız Chrome (CDP 28909), Node 24 CDP betiği.
`unshare -rn` denendi: kullanıcı ad alanında `/usr/bin` sahibi `nobody` göründüğü için copsd `secure_path_environ` PATH'in tamamını
attı (tmux bulunamadı, kare `term_session_gone`); bu yüzden ad alanısız, yalnız loopback portlarla koşuldu (panelin dışarı
konuşan işleri kapalıydı). Canlı panele, `-L cops` soketine, `~/.claude/claudeops`a dokunulmadı; başlatılan süreçler sonda kapatıldı.

Akış: sekme `/?token=` ile açıldı, Çalışan sekmesinde `qqb2bbr` satırının "terminal" düğmesine basıldı. Sonuç (son koşu):
- `/ws/term`: 101, bilet ile (`ticket=`), 6 sn'de 6 kare (ekran her saniye değişiyor), ekranda `tick 00025`. `/ws` (durum) Python'a
  gitti, Rust bileti köprülendi: 101, kareler geldi.
- copsd SIGTERM, 3 sn kapalı: sekme bu sürede iki kez denedi (bilet alınamadığı için `?token=` ile, bağlanamadı).
- copsd yeniden açıldı: sekme KENDİLİĞİNDEN yeniden bağlandı; ilk kare copsd açılışından 3,16 sn sonra (geri çekilme bekleyişi; önceki
  iki koşuda 1,33 ve 1,81 sn), yeni bağlantı yine biletli 101, 3 sn'de 4 kare; ekran `tick 00034`e ilerledi. `/ws` da yeniden bağlandı
  (1,77 sn).
- Yeni copsd'nin sayaçları: `GET /ws/term` local 1, `POST /api/ws-ticket` local 2, `GET /ws` fallback 1, `GET /api/term/output`
  local 2 (panelin REST yedeği).

## Kabul koşuları

Kapı betiği `~/.claude/claudeops/backups/gates/rstmux/gate-b2b.sh` (`gate-b4.sh` kopyası + Python tam paketi; günlükler aynı dizinde
`b2b-*`; `CARGO_TARGET_DIR=~/.cargo-target/rs-tmux`, `CARGO_INCREMENTAL=0`). Sonuçlar (6 Ara, tek tam koşu, commit `81a0d8e5`):

- `cargo test --workspace --no-fail-fast`: 1593 geçti, 0 kaldı, 3 yok sayıldı. `cargo test -p copsd`: 48 geçti, 0 kaldı, 1 yok sayıldı.
- `clippy --workspace --all-targets -D warnings` temiz, `fmt --check` temiz.
- Eşlemeler `--check`: steward, procscan, review, hosts dördü de temiz (Python dosyası değişmedi, eşleme tabloları yeniden üretilmedi).
- `cargo tree -e features -i serde_json -p copsd`: `preserve_order` 0 satır (R1).
- `cargo build --release -p copsd`: 11 682 632 bayt (canlıdaki `main` ikilisi 11 135 336; +547 296, `tokio-tungstenite` + WS kodu).
- Python tam paket (`cd py && python3 -m unittest discover -s tests`): 7105 test, OK (23 atlandı), 601 sn.

## Canlıya alma ve geri dönüş (cops yapacak)

1. ÖNCE önekleri Python'a sabitle: `~/.claude/claudeops/front_force_proxy` dosyasına `/ws/term` ve `/api/ws-ticket` satırları,
   `kill -HUP <ön sunucu pid>` (restart yok). Önek `/ws/term` yalnız tabloda kayıtlı WS yolunu etkiler; `/ws` (durum) zaten Python.
2. `main`e birleştir; ön sunucu `copsd-ent` olduğundan çekirdek rev'i enterprise'ta iki `Cargo.toml`da yükselt, `copsd-ent` derle +
   `bin/copsd-ent` kur, `bin/copsd` geri dönüşü de güncelle (enterprise `docs/DEPLOY.md`), YALNIZ `claudeops-front.service` restart
   (açık sekmeler bir kez yeniden bağlanır: ölçüldü, 1-3 sn). Günlükte `yerel uç ... GET /ws/term` ve `POST /api/ws-ticket` satırları;
   `ent_multi_user` kapalı olduğu için "Python'da: yerel uç yetki kancası takılı" satırı OLMAMALI.
3. Önekler duruyorken canlı çift paritesi (`cops-parity ... endpoints.json`; WS istekleri iki yanda da Python).
4. Önekleri sil + SIGHUP. Elle: panelde terminal aç (sessiz bir oturum), `/api/front/stats` `GET /ws/term` `local` ve
   `POST /api/ws-ticket` `local` artmalı, `GET /ws` satırı `fallback` saymalı (köprü). Telefon genişliğinde terminal; `cops watch`
   mirror'ı (`interval`li: Python'da kalır) değişmemeli.
5. 24 saat: `upgrade_hook_failed`, `ws yükseltme tamamlanmadı`, `/ws/term: kare alınamadı` satırları yok/az.
- Geri dönüş (uç bazında): iki satırı `front_force_proxy`ye geri yaz + SIGHUP; açık Rust WS bağlantıları sürer (yeni bağlantılar
  Python'a), Rust'ın verdiği ama kullanılmamış bilet köprüyle Python'da geçer. Tam geri dönüş: önceki ikili + front restart.
- `ent_fwd_mode=require` açık noktası (B2a "Kimlik kararı") `/ws/term` için de geçerli: o kipte bir host'ta önekler kalmalı.

## Doğrulanmayanlar (B2b)

- Canlı çift paritesi, canlı sayaçlar, 24 saatlik günlük (canlıya dokunulmadı).
- copsd-ent derlemesi ve `run_auth_on.py`/`run_auth_shadow.py` e2e: enterprise okunmadı/derlenmedi. Çekirdek API'si genişledi
  (`RouteCtx.ws` alanı, `RouteTable::ws`, `gate::UpgradeHook`, `Proxy::with_ws_tickets`, `Token::bearer_value`), kaldırılan/değişen
  imza yok; `RouteCtx`i copsd-ent kurmuyor (B2a notu). copsd-ent `ent_multi_user` kapalıyken `local_auth` takmıyorsa Rust bilet sahibi
  olur (koddan beklenen; copsd-ent'te denetlenmedi).
- tmux 3.0a (yuhem): yeni tmux komutu yok (B2a okuma yolu), denenmedi.
- Telefon genişliği ve gerçek tünel (cloudflared) üzerinden WS: denenmedi.
- `notify_term_activity` farkının (en çok 0,2 sn) panelde hissedilip hissedilmediği ölçülmedi.

## C2: terminal yazma uçları (dalga 3, yerel dal)

`POST /api/term/input|key|raw|resize|set-mode` (`cops-ep-term/src/write.rs`), `RouteTable::post` (panel kimliği vekilde, C0) +
`may_pass_body`. Tek kullanıcı kipinde kaydedilir; çok kullanıcıda Python (yetki gövdedeki ada bağlı, kişiye bağlı kimlik Rust'ta
yok, plan Y5). Beşi tek aile: `front_force_proxy` önekleri `/api/term/input`, `/api/term/key`, `/api/term/raw`,
`/api/term/resize`, `/api/term/set-mode` + SIGHUP geri alır (Y1).

| Uç | Rust | Python'a bırakılan |
|---|---|---|
| input | insanın yazdığı (`MaskGuard::UserTyped`, `guard=False` ile aynı), `prepare_input` + `input_settle_delay` | `exact:true` (`auto:true` ARTIK Rust'ta, aşağıda) |
| key | `ALLOWED_SPECIAL_KEYS`, `invalid_key` | |
| raw | 8192 karakter sınırı, `-r` ham yapıştırma (`-S` sürüm yoklaması `cops-tmux`te) | |
| resize | tam sayı 20-500 / 5-200, istemci bağlıysa `resize_attached`, `release` | |
| set-mode | `cyclable_modes` yalnız claude, BTab döngüsü (8 basış, 0,6 sn) | |

Her uçta Python'a bırakılanlar: gövde nesne/UTF-8 değil, `host` yerel değil, `name`/`text`/`data`/`key`/`mode` metin değil, imzalı
iletim başlığı (`X-Cops-Fwd*`). Bırakılan istek AYNI gövdeyle Python'a gider (C0 tampon). 2 MiB aşımı Python gibi 400.

tmux kuralları ve sınayan test (`tests/write_tmux.rs`, gerçek yalıtılmış tmux): hedef tam ad (`a` yokken `ab`ye yazılmaz); `;` ile
biten, Unicode, boş metin (yalın Enter), 64 KiB; metin/veri argv'ye girmez (argv günlüğü sarmalayıcısı: `load-buffer`, sır yok);
maskeli pane'de insan girdisi gider, `auto` reddedilir (`mask_blocked`); `input_id` tekrar teslimi (başarısızda kayıt bırakılır). Y6 kuru koşu
(`tests/write_parity.rs`): ~60 istek Python işleyicilerine (çözüm sabit, aynı test soketi) ve Rust'a verilir; JSON yanıtları ve
pane'in aldığı baytlar bayt bayt eşit.

`term_dedup`: Rust'ın tablosu Python'unkinden AYRI (TTL 300 sn, 4096 kayıt). SIGHUP devrinde iki tablo arasında istemci yeniden
teslimi aynı tuşu iki kez yazabilir: pencere = devir anı + yeniden deneme süresi; kabul edilen risk. Uyandırma: yazma sonrası
`Term::notify_activity` Rust `/ws/term` döngülerini hemen yoklatır (Python'un 3 sn'lik hızlı yoklama patlaması YOK: sonraki
yoklamalar 200 ms'lik normal ritimde). `interval`li (mirror) `/ws/term` hâlâ Python'da: C2b.


## C2b: `interval`li mirror `/ws/term` Rust'ta

`WsTermHook::route` artık `interval` parametresine bakmaz; mirror (`cops watch`) bağlantıları da Rust döngüsüne gelir. `TermSession.interval` = `parse_interval` sonucu; bekleme süresi `interval`, yazma ucu `notify_activity()` çağırınca (C2) hemen yoklanır ve `WAKE_BURST` (3 sn) boyunca `cfg.poll` (0,2 sn) kullanılır, Python `_term_poll_loop` ile aynı. Uzak `host` ve imzalı iletim Python'da kalır. Geri dönüş: `force_proxy` listesine `/ws/term`.

## `auto:true` yazma (11 Ara, rstmux): `open_dialog_reason` Rust'ta

- `POST /api/term/input` + `auto:true` (Python `data.get("auto") is True`; yalnız bu yolda anlamlı, key/raw/resize/set-mode yok sayar) artık Rust'ta: `write::do_input_auto`. Sıra Python `_term_input(auto=True)` ile aynı: çözüm; `pane_is_masked_input` `Some(false)` DEĞİLSE `{"ok": false, "error": <term_mask_blocked>, "code": "mask_blocked"}`; `Probe::open_dialog` doluysa `question_open` (kod da `question_open`); gönderim `MaskGuard::RefuseMasked` (gönderime en yakın ikinci yoklama; red = `term_session_gone`, Python gibi).
- `cops_procscan::owner_dialog` (yeni): `session_waiting_for` (`sessions/<pid>.json`, 1 MiB sınırı, FIFO'da bloklamaz), `dialog_pending` (cevapsız `AskUserQuestion`/`ExitPlanMode`, sidechain sayılmaz, sonraki tur/insan girdisi kapatır), `open_dialog_reason` (`session:<waitingFor>` | `transcript` | ""; yalnız claude; transkript kuyruğu 8 MiB).
- KASITLI FARK (TBD#365 ile aynı gerekçe): `sid` yokken Python cwd'nin en yeni transkriptine düşer, Rust transkript sinyalini ATLAR (yalnız süreç kaydı kalır). Ortak cwd'de kardeş oturumun transkripti yanlış kararı verirdi.
- `SysProbe::open_dialog` oturumu adıyla yeniden tarar (yalnız `auto` yolunda; insan girdisi tarama yapmaz).
- `exact:true` (15 Ara, rstmux) ARTIK Rust'ta, yalnız `/api/term/input` (diğer yollar yok sayar, Python gibi): `resolve::term_resolve_exact_with` tam ad değilse (yok/belirsiz/`unique_base`) `{"ok":false,"error":"no_exact_match"}` (`not_running` DEĞİL); auto yolu dahil. Test: `write_tmux.rs::exact_true_requires_full_name` (taban ad pane'e yazmaz). Python paritesi kod okumasıyla (`_term_resolve(exact=True)`), `write_parity` kehanetine eklenmedi.
- Testler: `cops-procscan` birim (diyalog durumları, kayıt, transkript), `cops-ep-term/tests/write_tmux.rs` (gerçek tmux: maskeli pane `mask_blocked` ve pane'e hiçbir şey gitmez; temiz pane'e gider; açık diyalogda `question_open` TR/EN ve gitmez; `auto` key yolunda yok sayılır).
- Doğrulanmadı: gerçek claude oturumunda `waitingFor` kaydıyla uçtan uca; canlı filoya karşı koşu yok.

## `POST /api/context` Rust'ta (13 Ara, rstmux20261213) ve B2b/C2 canlı ölçümü

**Kod:** `cops-ep-term/src/context.rs` (`ContextHook`, `do_context`), `Probe::busy` (varsayılan `None`; üretimde `SysProbe` son 8 satırda `busy_status_pattern`), kayıt `copsd/src/routes.rs` `register_term`. Anahtar: durum dizininde `front_context_local` (VARSAYILAN KAPALI; açılışta/SIGHUP'ta bakılır; çok kullanıcıda kaydedilmez). Geri dönüş: dosyayı sil + front restart/SIGHUP. Yetki `usage.read` (`cops-auth` tablosunda zaten var; vekil kapısı).

**Python eşlemesi (`web._context`, sıra aynı):** `name` boş 400 `name_required`; `not_running`/`ambiguous_name` (HTTP 200, `find_for_action_with`); sonra `ok:true, available:false, reason`: `unsupported` (claude dışı), `no_tmux`, `busy`, `masked`, `mask_unknown` (TBD#367, `pane_is_masked_input` `None`), `send_failed` (`MaskGuard::RefuseMasked` gönderime en yakın ikinci yoklama), `parse_failed`; başarı `available:true, entries[{label,percent,detail}]`. 2 sn bekleme `spawn_blocking`te (Tokio çalışanı tutulmaz). Python'a BIRAKILAN: gövde nesne değil/bozuk, uzak `host`, `name` metin değil, imzalı iletim başlığı.

**Bilinçli fark:** `busy` ölçümü Python'un 2 sn önbelleği olmadan taze yapılır (tek atımlık kullanıcı eylemi; daha güvenli yön). `send_failed` yalnız kod incelemesiyle kapsanır (gerçek tmux'ta tetiklenemez). `host` yerel ise uç Python'daki gibi hiçbir durum belgesine yazmaz.

**Testler:** `tests/context_parity.rs` Y6 kuru koşu: aynı senaryo Python `_context` (sabitlenmiş yoklamalar, gerçek yalıtılmış tmux) ve Rust, 11 senaryo (ok tr/en, not_running tr/en, unsupported, no_tmux, busy, not_busy, masked, mask_unknown, parse_failed): JSON eşit + pane ekranı eşit. `context::tests::body_rules_match_python` gövde kuralları. Kapı: fmt, clippy `-D warnings` (`cops-ep-term`, `copsd`), `cops-ep-term` + `copsd` testleri temiz (ayrı hedef dizin `~/.cargo-target/rs-tmux`).

**C3 notu:** `/api/context` `/ws` uyandırmaz (Python `_json`); C3 hariç listesine eklenmesi hâlâ açık (rsstate bulgusu, bu uç Rust'ta ek uyandırma yapmaz).

### B2b ve C2'nin canlıda olup olmadığı (ölçüm, 13 Ara 20:5x)
Ölçüm: `journalctl --user -u claudeops-front --since 20:28` (front restart 20:28:31, canlı ikili `copsd-ent` 19:43:03 kurulum) "yerel uç açık" satırları: `GET /ws/term`, `POST /api/ws-ticket`, `GET /api/term/output|history|chat`, `POST /api/term/input|key|raw|resize|set-mode` HEPSİ kayıtlı. Durum dizininde bu aileler için ayrı anahtar dosyası YOK (`front_force_proxy` ya da yalnız çok kullanıcı kipi kapatır; `front_*` listesi: force_proxy, hosts_local, poller_owner, poller_shadow, registry_write, status_local). Sonuç: **B2b (ws-ticket + `/ws/term` yerel dal) ve C2 yazma uçları CANLI**; `/api/context`ın önkoşulu (C2 yazma yolu canlı) SAĞLANIYOR. Doğrulanmadı: bu oturumda gerçek bir WS el sıkışması/yazma denenmedi (panel token'ı okunmadı, canlı pane'lere yazılmadı). Canlı `copsd-ent` `/api/context` kodundan ESKİ: açmadan önce `copsd`+`copsd-ent` yeniden derlenip kurulmalı (ders: `rs-ep-status.md` §17), sonra `front_context_local` + front restart.

## `POST /api/term/open-window` Rust'ta (15 Ara, rstmux)
Seçim gerekçesi (envanter W109): başka izin kapsamında değil (`/api/compact|handover` `cops-ep-session`, `new-chat/start/adopt` T4), Python işlevi küçük (`_term_resolve` + `tmux_client_count` + `open_window`), tmux/pencere yardımcıları (`Tmux::client_count`, `cops-providers::spawn_exec::open_window`) zaten Rust'ta. `mirror-window` (W110) bilerek ayrı: `cops watch` ikilisi, X11 odak/süreç taraması, yerel-only.

- Kod: `cops-ep-term/src/window.rs` (`do_open_window`, `WindowHook`, `WindowOpener` sınırı), `Term::set_window_opener`, hata `window_already_attached` `write::WRITE_ERRORS`ta (11. kayıt, ileti `err_catalog.json` ile aynı).
- Sıra Python'la aynı: `name` boş 400 `name_required`; `_term_resolve` hata çerçevesi; `force` (Python `bool()`) yoksa bağlı istemci sayısı > 0 ise `window_already_attached` (`count` = sayı; tmux sorulamadı = `None` = geçer); pencere açıcı `false` ise `term_session_gone`; başarıda `{"ok": true}` + `/ws` durum uyandırması (`_json_notify`).
- Python'a bırakılanlar: bozuk/nesne olmayan gövde, yerel olmayan `host`, metin olmayan `name`, imzalı iletim başlığı, **açıcı bağlı değilken her istek** (`route()` None), çok kullanıcı kipi (yazma uçlarıyla aynı kapı).
- Parite: `tests/window_parity.rs` Python'un GERÇEK `_open_window`'unu (`open_window`/`detect_display` yamalı: pencere açılmaz) 10 gövde x 3 durumda (istemcisiz açılır, istemcisiz açılmaz, GERÇEK pty istemcisi `script` ile bağlı) Rust'a karşı yanıt bayt bayt + açıcı çağrı adları + uyandırma sayısı olarak karşılaştırır. Kontrol kipi (`-C`) istemcisi `client_tty` boş olduğundan sayılmaz, bu yüzden `script`.
- **BAĞ YOK (copsdev):** (1) `WindowOpener` gerçek uygulaması: oturumun `cwd`si (`/proc`) + `detect_display()` + `spawn_exec::open_window(&Launcher, name, cwd, None)` (`RuntimeCtx::launcher(tmux)`); `wake()` = `/ws` uyandırması (agents `notify` ile aynı kanca); `Err` = Python istisnası = 500. (2) `copsd/src/routes.rs`: `ACTIVATION_FILE` (`front_term_open_window`) varsa `term.set_window_opener(..)` + `table.post(window::PATH, Arc::new(WindowHook(term.clone())))`, `ctx.multi_user` kapısı içinde. (3) Canlıya almadan: gerçek masaüstünde bir penceresiz oturumla elle dene; `cops-auth` eylem tablosunda yol zaten `term.write`.

## `POST /api/term/mirror-window` Rust'ta (15 Ara, rstmux, ikinci dilim)
Seçim gerekçesi (envanter W110): `open-window`dan sonra term ailesinde taşınmamış tek yazan uç (`/api/term/chat` zaten kayıtlı, `/api/compact|handover` `cops-ep-session`'da). Yapı taşları Rust'ta hazır: `cops-procscan::mirrors::{running_mirrors,focus_window}`, `cops-providers::spawn_exec::open_mirror_window`; eksik olan yalnız uç ve karar sırası.

- Kod: `cops-ep-term/src/mirror.rs` (`do_mirror`, `MirrorHook`, `MirrorOps` sınırı, `MirrorRow`), `Term::set_mirror_ops`; 5 yeni hata (`mirror_local`, `mirror_bad_target`, `unknown_host`, `no_x11`, `mirror_launch_failed`) `write::WRITE_ERRORS`ta (16 kayıt, metinler web.py `ERR`den üretildi).
- YEREL-only: `host` gövdede oturumun host'udur, kanca onu Python'a bırakma ölçütü YAPMAZ (open-window'dan fark). `/ws` uyandırması yok (Python `_json`). Sıra ve Python'a bırakılanlar `mirror.rs` başlık yorumunda.
- İnce noktalar: ad/host regex'inde Python `$` sondaki tek `\n`i kabul eder (taşındı); `_x11_display_ok` `:N[.S]` dışı biçimi sorgulamadan geçirir; önbellekte aynı adlı 2+ çalışan satır `force` ile bile `ambiguous_name` (aday listesi `host:ad` tekrarı).
- Parite: `tests/mirror_parity.rs`, Python'un GERÇEK `_open_mirror_window`'u (host kaydı, `get_cached`, `running_mirrors`, `focus_window`, `open_mirror_window`, `detect_display` yamalı; X11 soket yoklaması gerçek dosya sistemi) 23 gövde x 8 yapılandırma (5 display biçimi, açık mirror var/yok, başlatma başarılı/başarısız) = 184 karşılaştırma: yanıt bayt bayt + dış dünya çağrıları (argümanlarıyla, sırayla). Mutasyon (`ambiguous` eşiği) testi kırdı, geri alındı.
- **BAĞ YOK (copsdev):** (1) `MirrorOps` gerçek uygulaması: `host_registered` = `cops-hosts` kayıt dosyası, `cached_rows` = poller önbelleği (B3b-2 sahibi Rust ise onun kendi önbelleği; `sessions` içindeki yalnız sözlük satırları, `running`/`tmux` doğruluk değeri), `mirror_running`/`focus` = `cops_procscan::mirrors`, `launch` = `spawn_exec::open_mirror_window(&Launcher, &Paths, host, name, port, Some(display))`, `detect_display` = `Launcher::detect_display`. (2) **`port()` DIŞ porttur (copsd, 8765)**: Python'da `server_address[1]` iç porttu (28765) ve ön sunucu varken `cops watch --port` yanlış porta giderdi; Rust'a geçince doğru port burada bağlanmalı (canlıda önce yeni pencere elle denensin). (3) `copsd/src/routes.rs`: `mirror::ACTIVATION_FILE` (`front_term_mirror_window`) varsa `term.set_mirror_ops(..)` + `table.post(mirror::PATH, Arc::new(MirrorHook(term.clone())))`, `ctx.multi_user` kapısı içinde.
