# rs-periodic: C7 periyodik işler Rust zamanlayıcıya (dilim 1: saf zamanlama çekirdeği)

Dal `rs/proc`. Kod `rust/crates/cops-periodic` (`schedule.rs`). CANLI ETKİSİ YOK: hiçbir yerden çağrılmıyor.

## Bu dilim
Python `periodic.py` `parse_cron`, `cron_match`, `cron_due`, `is_due` (+ `_hot_hours`, `_is_on`) Rust'ta, saf ve enjekte saatli
(`now` epoch, `Env.disk_used_pct`). Python'un `float(...)`/`int(...)`/`str(...)` yorumunun Rust'ın bilmediği biçimleri
`Unsupported` verir (çağıran Python'a bırakır; Python orada çoğu kez istisna fırlatır). DST boşluğu/belirsizliği de `Unsupported`.

Parite (`tests/parity.rs`): tek Python süreci, sabit tohumlu 10 000 rastgele girdi (cron ve is_due), üç saat dilimi
(`Europe/Istanbul`, `UTC`, `America/New_York`). Kural: Rust `Ok` ise Python ile aynı; Python istisna verirse Rust `Err`.
Test kendini sınar: `RETRY_MAX` ya da gün/haftagünü kuralı bozulunca kırmızı (elle denendi).

## Sıradaki dilimler (plan `docs/rust-wave3-plan.md` C7)
1. DONE (dilim 2, `state.rs`): `periodic.db` (WAL, 0600, `user_version` göçü) `job_state(name, entry_json, updated)`; `put` yalnız o işin satırını yazar (Python `_save_job_state` sözleşmesi); `import_python_once` `periodic_state.json`'u BİR KEZ alır (işaret `meta.imported_py`, var olan Rust satırını ezmez, bilinmeyen alanları korur, dosya yok/bozuksa işaret koymaz). Henüz çağrılmıyor, canlı etkisi yok.
2. `/api/periodic` GET+POST Rust'a (panel tek doğruyu Rust'tan okusun; yazan uç, C0 kancası). Python `JOBS` bilgisi derleme sabiti +
   parite (iş varsayılanlarını kopyalamak parite riski: `periodic list` buna bağlı).
3. Yan etkisiz dörtlü, iş başına devir: `orphan_watch` (`cops-procscan` Rust'ta var), `host_probe`, `model_watch`, `usage_refresh`.
   Devir = Python'da işi `enabled=false` + Rust'ın kendi kaydında açık (Y3). İki zamanlayıcı aynı dakikada aynı işi koşmasın (Y1).
4. Git yazanlar (`chat_backup`, `memory_prv`), en son `disk_clean`.

## Dilim 3: `/api/periodic` GET + POST Rust'ta (canlıda DEĞİL)
Kod `cops-periodic` (`config.rs` saf ayar mantığı, `api.rs` uç gövdesi) + `cops-ep-periodic` (vekil kancası) + `copsd` `register_periodic`.
Etkinleştirme: durum dizininde `front_periodic_local` dosyası (açılışta bakılır; yoksa/çok kullanıcıda kaydedilmez). Geri dönüş: dosyayı sil + copsd restart.
- GET = `periodic.overview`; POST `add|set|remove` = `api_action`. `run` ve Rust'ın kesin bilmediği her biçim (`Fail::Pass`: `float("1e3")`,
  `str(liste)`, dict olmayan `fields`, bozuk `periodic.json`, repr kaçışı gerektiren `KeyError` metni, geçersiz JSON) Python'a gider, o yolda DOSYAYA DOKUNULMAZ.
- **Varsayılanlar sürüklenme testli:** `data/defaults.json` Python `JOBS`/`CUSTOM_DEFAULTS`/`LIGHT_JOBS`'tan üretildi; `tests/config_parity.rs`
  `defaults_match_python_no_drift` Python değişince kırılır (yeniden üret: `py` içinden `json.dumps` ile, test mesajı yolu söyler).
- **Parite:** `post_matches_python_bytes` 4 tohum x 47 gövde + 6 Pass: yanıt gövdesi, durum kodu ve `periodic.json` BAYT eşit. Test kendini sınar
  (hata metni bozulunca kırmızı, elle denendi). `overview_matches_python` (due hariç; zamana bağlı).
- **Bilinen fark:** `running_since` Rust'ta hep `null` (Python `_RUNNING` süreç içi tablosu görünmez). Panelde koşan işin dönen göstergesi
  Rust GET aktifken görünmez; canlıya alırken elle bakılmalı. Kilit Python `file_lock(periodic.json)` ile AYNI dosyada (`periodic.json.lock`).

## Dilim 4: iş başına devir (`handover.rs`, varsayılan KAPALI)
Devir kaydı `periodic.db` `owner` tablosu (satır yok = hiçbir iş Rust'ın; `rust_due` hep `false`). Yalnız `orphan_watch`, `host_probe`,
`model_watch`, `usage_refresh` devredilir. Adımlar (her ara durumda en çok BİR taraf koşar):
- devir: (1) Rust kaydı `enabled=off` açılır (Python sürer) -> (2) `periodic.json` işi `enabled="off"` (kilit altında, Python durur) -> (3) Rust kaydı özgün `enabled` değerini alır.
- geri alma: (1) Rust `off` -> (2) Python `enabled` = Rust'ın değeri -> (3) kayıt silinir.
Çökme/arıza ara adımda kalırsa iş KAÇAR (iki taraf kapalı), asla çift koşmaz. Devirde `periodic_state.json` bir kez içe alınır.
Devirli işte `enabled` değerinin doğruluk kaynağı Rust kaydıdır; `POST set enabled` kaydı yazar, dosyadaki `off` devir işareti olarak kalır.
**Kanıt (`tests/handover.rs`):** 24 saat x dakika dakika benzetim, her adım ve çökme noktasında `python_due && rust_due` hiç doğru olmaz;
Python tarafı gerçek `periodic.is_due` ile de denetlenir; geri almada uçlar; kapalı iş devirle açılmaz; yalnız dörtlü; bozuk dosyaya yazılmaz.
Henüz tetikleyen yüzey yok (kütüphane: `handover::{handover,handback}`); CLI/panel düğmesi ve işi gerçekten koşturan Rust yürütücüsü sonraki dilim.

## Dilim 5: `orphan_watch` Rust yürütücüsü + `cops periodic handover` (canlıda DEVREDİLMEDİ)
- `orphan.rs`: tarama `cops-procscan` (`scan_sockets/scan_procs/scan_cpu_hogs`); eylemler: ölü soket dosyası silme, kendi `cops-usage-*` sunucusunu `kill-server` + silme
  (kapanmazsa `orphans`a düşer), hiçbir süreç öldürülmez. Saf `assemble` (anahtarlar, `notified`, `detail`, ileti, TEK bildirim) Python `run_orphan_watch` ile parite testli
  (`tests/orphan.rs`, Python `check/scan_cpu_hogs/notify_phone` sahtelenerek).
- `exec.rs`: `run_job` (Python `run_job` sözleşmesi: `last_start/last_end/last_ok/fail_streak/last_msg/last_notify`, `periodic_light.lock` flock, 6 sa hata bildirimi),
  durum DB'ye VE `periodic_state.json`a (yalnız o anahtar) yazılır: `/api/status` `orphan_summary` ve Python okuyucuları bozulmaz. Metrik `metrics.db`ye doğrudan (`job.orphan_watch` ms/ok).
  `READY=[orphan_watch]`: yürütücüsü olmayan iş devredilemez (`NotReady`), yoksa HİÇ koşmazdı. `tick`: devirli + `rust_due` işleri koşturur.
- `notify.rs`: ntfy `curl -K -` (topic/gövde argv'de YOK). Rust'ta HTTP istemcisi olmadığı için; `ntfy_topic.txt` yoksa sessiz.
- copsd: durum dizininde `front_periodic_exec` varsa 60 sn'de bir `tick` (devir kaydı yoksa hiçbir şey yapmaz). Dosya yokken `cops periodic handover` REDDEDER.
- CLI (`cops-rs periodic ...`, yalnız Rust): `handover <iş>`, `handback <iş>`, `owners`, `rust-run <iş> [--apply]` (devirli iş; planı yazmaz). `list/run/set/add/rm` Python'da kalır.
- Bilinen farklar: hata durumunda Python `scan_cpu_hogs` istisnasında örnek tablosunu sıfırlar, Rust eski tabloyu korur; tarama hata metni Rust'ta `io::ErrorKind` adıdır.

## Dilim 6: `model_watch` + `host_probe` yürütücüleri, `periodic list` (canlıda DEVREDİLMEDİ)
- **Bağlar (`exec::Hooks`)**: `cops-periodic` HTTP/sağlayıcı bağımlılığı taşımaz (cops-cli de onu çeker). Dış dünyaya dokunan parça `Hooks` ile gelir; bağ yoksa iş `NotReady` verir (sessizce boş koşmaz). Gerçek bağlar `copsd/src/periodic_hooks.rs`: `model_fetch` = `cops-providers` `ModelSources::catalog` + `Providers::model_choices` (Python `provider.model_choices()` ile aynı kaynak), `host_probe` = `cops-hosts` `HostClient::proxy_get` (önce `/api/session/facts?names=`, 404 ise `/api/status`; 3 sn). Bağlar `--dist`ten (depo kökü) kurulur; copsd `tick_with` ile verir. `cops-rs periodic rust-run model_watch|host_probe` CLI'dan bağsız: "bağı yok" der, copsd içinde koşar.
- **model_watch** (`model_watch.rs`): `compare` saf (Python ile aynı yeni/kaybolan/taban çizgisi/boş-tarama kuralları), `model_catalog.json` 0600, `ucli` canlı listesinden `instances` `model_gone` (cops-state `mark_models_gone`). Parite `tests/model_watch.rs` (15 senaryo: taban, yeni, kaybolan, boş sağlayıcı, bozuk dosya, sözlük olmayan kayıt = Python istisnası -> Rust `ok=false`). Fark: Python `models` sözlüğü küme sırasıyla yazılır (rastgele), Rust sıralı; içerik aynı.
- **host_probe** (`host_probe.rs`): `record`/`candidates`/`run_probe` Python ile aynı; host'lar paralel (en çok 8), bir host'un adresleri sıralı, 4 deneme; `avg_ms`/`ms` Python `round` gibi YARIDAN ÇİFTE (`py_round`). Parite `tests/host_probe.rs` iki tur (aynı depo dosyası üstünde birikim, kaybolan host/adres düşer, yarı-çift yuvarlama). Fark: host sırası Python'da iş parçacığı tamamlanma sırası, Rust'ta liste sırası.
- **periodic list** (`cops-cli periodic_cmd::list`): Rust'ta salt okur, Python çıktısıyla BAYT eşit (`tests/periodic_list.rs`); durum DB'si açmaz/oluşturmaz (`State::open_memory`), kesin bilmediği biçimde (bozuk durum dosyası, sayısal olmayan `interval_hours`) Python'a devreder.
- **usage_refresh YOK** (dilim 7+): `usage_state` (set_all/auth_backoff, file_lock), `_usage_fresh` (alt süreç, zaman aşımı, transkript temizliği), `_usage_fresh_tui` (ayrı tmux, güven diyaloğu, TTL 30 dk), `api_balance` (4 hizmet, byok anahtarları) ve auth_backoff birlikte taşınmadan devredilemez. Önerilen sıra: U1 `usage_state` + parite, U2 oturumsuz alt süreç yolu (ayrıştırıcılar `cops-providers/usage.rs`te var), U3 TUI yolu (`cops-tmux` + güven diyaloğu), U4 `api_balance`.

## Dilim 7 / U1: `usage_state` (Rust, canlıda DEĞİL)
`cops-periodic::usage_state`: `set_all` (kilit `usage_state.json.lock`, 0600, okunamayan sağlayıcı eski başarılı değeri/`ok_at`'ı ezmez, `stale_data`) ve `auth_backoff` Python ile parite (`tests/usage_state.rs`, 4 adımlı dizi: dosya + backoff kümesi). Çağıran yok; `usage_refresh` HÂLÂ devredilemez (READY'de değil). Kalan: U2 oturumsuz alt süreç (`usage_fresh_argv`/`parse_fresh_usage`/`usage_auth_missing` `cops-providers/usage.rs`te var; eksik: süreç koşturma + zaman aşımı + transkript temizliği + `CLAUDE*` ortam süzgeci, bağ `Hooks`ta), U3 TUI (`cops-tmux` + güven diyaloğu + 30 dk TTL), U4 `api_balance`. `stuck` ayrı.

## Dilim 7 / U2: oturumsuz okuma (`usage_fresh.rs`, canlıda DEĞİL)
`run_capture` (45 sn, `CLAUDE_CODE*`/`CLAUDECODE*` süzgeci, cwd `/tmp`, stdin boş, zaman aşımında kısmi çıktı), `decide` (rc/zaman aşımı/giriş yok kararı), `prune_transcripts`, `read`. Sağlayıcıya özgü parça `Reader` ile dışarıdan (argv, ayrıştırıcı, `usage_auth_missing`, ANSI süzme): bağ copsd'de `cops-providers` `usage_fresh_argv/parse_fresh_usage` + `cops-tmux::strip_ansi` ile kurulacak (U-bağ dilimi). Parite `tests/usage_fresh.rs`: 8 süreç senaryosu (ayrıştırılan, ayrışmayan, rc!=0 + giriş yok, rc!=0, zaman aşımı +/- giriş metni, ikili yok, ANSI) Python `_usage_fresh` ile eşit; transkript temizliği Python ile aynı dosya kümesini siler. Hiçbir işe bağlı değil; `usage_refresh` U3 (TUI) + U4 (`api_balance`) + orkestratör (`_usage_all`, `usage_refresh`, TTL önbelleği) bitmeden READY'ye girmez.

## Dilim 7 / U3: TUI yolu (`usage_tui.rs`, canlıda DEĞİL)
`run_once` (Python `_usage_fresh_tui_run`: yalıtım denetimi, ön süpürme, `cops-usage-<sağlayıcı>-<pid>` soketi, 0700 `usage-cwd`, güven diyaloğu, `/usage`, `/exit`, `Drop` ile her yolda `kill-server` + soket silme), `sweep`/`sweep_with` (`usage_tui_sweep`), `Cache` (`_usage_fresh_tui`, 30 dk TTL, 2 x TTL'e dek `stale_read`), `is_isolated`. Süreler `Timing` (varsayılan = Python). Sağlayıcı ve diyalog `Reader` ile dışarıdan: bağ copsd'de `cops-providers` (`usage_fresh_tui_argv`, `usage_command`, `parse_fresh_usage`) + `cops-ep-session::trust` (`Pane` üstünde `TrustIo`; örnek `tests/usage_tui.rs`) ile kurulacak. Yeni normal bağımlılık yalnız `cops-tmux`.
Parite `tests/usage_tui.rs` (yalnız sahte CLI + testin kendi `TMUX_TMPDIR`ı): TTL dizisi, süpürme seçimi (17 girdi: silinen/kalan/günlük) ve güven diyaloğundan okumaya tam akış Python ile eşit; kalanı Rust başarısızlık yolları (tanınmayan/boş/Yes'siz diyalog, okunamayan ekran, asılı tmux, panik: kör tuş yok, sunucu kalmaz).
**Python'dan bilinçli farklar:** (1) CLI `exec timeout 90 ...` ile açılır: tmux `default-shell`i dash ise Python yolunda CLI ilk tty okumasında durduruluyor (ölçüldü). (2) Süpürme sembolik bağ için `kill-server` yapmaz (bağ `cops` gibi başka sunucuya gidebilir), bağı siler. (3) `TMUX_TMPDIR` açıkça verilir (varsayılan `/tmp`); soket dizini ile hep aynı. (4) `-c` klasörü `format_literal`den geçer. (5) UTF-8 olmayan ekran okumayı iptal eder (Python istisna fırlatırdı). (6) `pid_t`ye sığmayan soket adı ve UTF-8 olmayan ad atlanır. (7) Sahip canlılığı `/proc`tan (sinyal 0 yasak). (8) `trust_dialog_accepted` günlüğünde `option` alanı yok (`TrustIo::log` veri taşımıyor).
**U2'ye de giren düzeltme:** `spawn_wait` süresi artık boruyu açık tutan torun süreçte de geçerli (önce süresiz bekliyordu).
**Bağlanmamış:** panel açılışındaki süpürme (Python `web.py` sunucu başlangıcı; işin parçası değil, her TUI okuması zaten önce süpürür).
**Açık (Python ile aynı):** numaralı menüye (`❯ 1. …`) artık yazılmıyor (`3b35a175`); NUMARASIZ, güven dışı bir `❯` menüsü hâlâ "hazır istem" sayılır.

## Dilim 7 / U4: `api_balance` (`api_balance.rs`, canlıda DEĞİL)
`collect` (anahtarı olan her sağlayıcı için `api:<Ad>`), `openrouter`, `evren`, `local_cost` Python ile parite (`tests/api_balance.rs`, 34 senaryo: yuvarlama köşeleri `0.125 -> $0.12`, `%0.5 -> 0`, HTTP 401/403/500, ağ hatası, bozuk JSON, `data: null`, Evren eksik/boş/ayrışmayan alanlar, token büyüklükleri, Anthropic yerel tahmin ve kredi/gün alanları, boşluklu/boş/sayı anahtar). Ağ `Net` özelliğinde: gerçek ağ `CurlNet` (`curl -K -`; anahtar yalnız stdin yapılandırmasında, argv/günlük/hata metnine girmez; OpenRouter 8 sn, Evren 15 sn). Python'un yakalanmayan istisnası (OpenRouter yanıtı sözlük değil, `data` sözlük değil, `cost_state` bozuk tip) Rust'ta `Err` (hiç satır üretmez; Python `_api_read` de boş bırakır). Bilinen fark: sözlük/liste tipli anahtar değeri `Err` (Python `str()` ile satır üretir). `CurlNet` gerçek ağda DENENMEDİ (anahtar kullanmamak için): U-orkestratör bağlanınca yalıtık denemeyle doğrulanacak. Hiçbir işe bağlı değil.

## Dilim 7 / orkestratör + copsd bağı (`usage_refresh.rs`, `copsd/src/periodic_usage.rs`; canlıda DEĞİL, devredilmedi)
- `usage_refresh::exec` = `_usage_all` + `_usage_without_auth_backoff` + `usage_refresh("periodic")` + `run_usage_refresh`: sağlayıcılar `PROVIDERS` sırasıyla (oturumsuz süreç, yoksa 30 dk TTL'li TUI), `not_installed`/`read_failed`, codex/ucli notları, `api:*` aynı anda (60 sn), girişsiz sağlayıcı saatte bir, `usage_state.json` (`source=periodic`), aynı iş iletisi. `READY` dörtlünün tamamı; `Hooks.usage` yoksa `NotReady`.
- Bağ: argv/ayrıştırıcı/"giriş yok" `cops-providers`, güven diyaloğu `cops-ep-session::trust`, ANSI `cops-tmux`, API `api_balance` + `CostLedger::state` (`ucli_cost.state()`), ağ `CurlNet`. Çalıştırılan ikili daima `PATH`ten çözülmüş yoldur.
- Parite: `cops-periodic/tests/usage_refresh.rs` (7 adım: iş sonucu, `usage_state.json` BAYT eşit, okuyucu çağrıları; plan), `copsd/tests/periodic_usage.rs` (argv listesi Python `PROVIDERS` ile, `api:*` satırları Python `collect` ile; sahte CLI/ağ ile uçtan uca, güven diyaloğu dahil).
- **Python'dan bilinçli farklar:** (1) yalıtık durum dizininde (`CLAUDEOPS_DIR` varsayılan değil) hiçbir CLI/ağ okuması ve `usage_state` yazımı yok (Python yalnız TUI yolunu kapatır; oturumsuz süreç ve API okuması orada gerçek koşuyor). (2) Bir okuyucunun panik'i yalnız o satırı düşürür. (3) TUI TTL önbelleği copsd sürecinde; panel düğmesi Python'da kendi önbelleğini tutar.
- **Python ile aynı bırakılan:** önbellekten dönen (`stale_read` dahil, 60 dk'ya dek eski) TUI satırı `available` olduğu için `usage_state`te `ok_at = şimdi` alır, "bayat" görünmez.
- **Devirden önce:** copsd servisinin `PATH`inde claude/agy/copilot olmalı (ya da `provider_bin`), yoksa `not_installed` yazılır; `CurlNet` gerçek ağda HÂLÂ denenmedi (ilk koşuda `api:*` satırlarını panel okumasıyla karşılaştır; curl yönlendirme izlemez, urllib izler). Devir `cops-rs periodic handover usage_refresh`; CLI `rust-run` bağsızdır, iş copsd içinde koşar. Geri alma `handback`.

## Dilim 8: `memory_prv` (`memory_prv.rs`, canlıda DEĞİL, hiçbir işe/READY'ye bağlı DEĞİL)
- Python `memory_backup.py` -prv kipi + `periodic.run_memory_prv` birebir: `plan_prv`/`apply_prv`/`run_prv`/`run_memory_prv`/`render_prv`, `scan_secrets`, `visibility_of`, `parse_remote`, `remotes_of`, `roster_cwds`, `read_cwd` (+ sohbet aynası), `slug`, `targets_for`, `gitdir_of`, `remote_repo_exists`. İş iletisi (`N proje, hata, oluşturulan, SIR TARAMASINDA TAKILAN, (plan)`), `created`/`secret`/`skipped` Python ile aynı.
- Dış dünya tek arayüzden: `Sys::run(argv, cwd, timeout) -> (rc, stdout)` (Python `_run`; başlatılamaz/zaman aşımı = 127). Gerçek bağ `RealSys` (stdin boş, stderr atılır, zaman aşımında yalnız kendi çocuğu sonlanır). `Ctx{sys, home}`: `~` ev dizini enjekte edilir (roster.tsv, `~/.<ad>-docs.git`, `memory-prv-created.log`, sohbet aynası), testler gerçek `~/.claude`a dokunmaz. İşaretler (`memory_prv_public`) çağıranın verdiği haritadır (`marks_from_json`); ayar okuyucu copsd bağında.
- Sır taraması aynı altı kalıp (`regex` crate; `\s` Python gibi `\x1c-\x1f`i de kapsar). Hiçbir iletiye sır değeri girmez (yalnız `dosya: etiket`); testte doğrulanır. `cops-credmask` kullanılmadı: o parola MASKELEME kalıpları, `SECRET_PATTERNS` farklı bir küme.
- Parite `tests/memory_prv.rs` (25 test): Python `test_memory_prv.py` senaryoları (plan, roster dışı, sır, şirket remote, ad çakışması, public/private/belirsiz görünürlük, işaretli özel ad, apply + untrack + iki remote push, ikinci koşu no-op, var olan uzak depo + geçmiş korunur, şirket repoya itme YOK, iggy yalnız GitLab, iş özeti) + staged koruması, `render_prv`, roster/işaret ayrıştırma, ayna cwd, `--only`, `RealSys`. Gerçek git YALNIZ geçici dizinde (yalıtık `GIT_CONFIG_GLOBAL`, `HOME`); gh/glab sahte; remote'lar yerel bare.
- **Python'a bırakılan (`Unsupported`)**: okunamayan kaynak hafıza dizini, apply sırasında dosya/dizin G/Ç hatası (Python istisna fırlatırdı; koşu idempotent, Python yeniden dener), geçersiz UTF-8 `roster.tsv`, ayar değerinde kayan nokta/liste/sözlük (Python `str()` biçimi bilinmiyor).
- **Bilinen farklar**: (1) Python `copyfile` izin bitlerini kopyalamaz, Rust da yalnız içerik yazar (aynı). (2) Python mtime eşitliğinde transkript sırası `listdir` sırasıdır (belirsiz); Rust kararsız sıralama. (3) `realpath` var olmayan yolda en uzun var olan öneki çözer (Python gibi), kenar durumlarda `..` sözcüksel. (4) `is_private`/`_cwd_from_dir` eski kip (`--legacy-repo`) taşınmadı. (5) `settings` okuma ve `created.log` zaman damgası `localtime_r` ile.
- **Kalan (copsd bağı)**: `Hooks`/READY'ye eklenmedi (struct değişimi copsd'yi kırar); bağ sırasında `marks` = `settings.memory_prv_public`, `Ctx.home` = gerçek ev, `Sys` = `RealSys`. Canlı koşudan önce `dry-run` çıktısı Python `render_prv` ile karşılaştırılmalı. Devir varsayılanı kapalı (`memory_prv` işi `enabled=off`).
