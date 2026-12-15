# rs/proc: cops-procscan (Rust sprinti W1-pre, süreç taraması)

Durum (26 Kas 2026 gece, birleştirme kapısı turu sonrası): kod, testler, altın vektörler ve canlı parite koşucusu var. Eşleme tablosunda ([rs-proc-mapping.md](rs-proc-mapping.md)) EKSİK satır yok (`--check --strict` 0). TBD#365 uygulandı: "Python hataları" listesindeki maddeler hem Python'da (ayrı `fix:` commit'i, kırmızı-sonra-yeşil test) hem Rust'ta düzeltildi; Rust bozuk kaydı atlayıp sayar. Birleştirme kapısının (cops) sekiz bulgusu da kapandı ("Birleştirme kapısı bulguları" bölümü). Parite koşucusu kararı (TBD#388): `parity/run.py` kalır (Açık işler).

## Kapsam (taşınan)
| Python | Rust (`rust/crates/cops-procscan/src`) |
|---|---|
| `discovery.py` | `discovery.rs`, `session.rs`, `status.rs` |
| `providers/*` matches_proc/extract_name/extract_info | `providers.rs` |
| `session.py` | `session.rs` |
| `mirrors.py` | `mirrors.rs` |
| `commands/ls.py` | `list.rs`, `bin/cops-procscan.rs` |
| `needs_ho.py` | `needs_ho.rs` |
| `session_usage.py` (+ `model_usage._family`) | `usage.rs` |
| `tmux_backend.is_tmux_backed`, `web._ucli_flags/_usage_total/_process_started_at` | `status.rs` |
| `claude_provider._encode_cwd/jsonl_path_for` | `transcript.rs` |
| `paths.parse_proc_stat/proc_ppid` | `procfs.rs` |
| `orphan_watch.scan_procs/scan_cpu_hogs` (aşama 1), `scan_sockets/_server_alive` sınıflandırması (aşama 2) | `leftovers.rs` |

**Sağlayıcı satırları (`mapping.py` `CHAT`, `LIVE`, `RESUME`):** sohbet geçmişi okuma, transkriptten model/effort ve önbellek yaşı, `session_file_sid`/`resolve_resume_id` bu crate'in kapsamı dışında; izi `rs/prov` (dal `rs/prov` `docs/rs-prov.md` G2, G3 taşındı; G1 açık, 26 Kas `7ce46ef9`), canlı uca bağlama T1/T4. Eski "T1, cops onayı bekler" varsayımı bununla kalktı. Tabloda T2/T4/T7 yazan başka sağlayıcı satırlarının saf kısmını da `rs/prov` sahipleniyor olabilir: orada onun tablosu geçerli, buradaki iz canlı bağlantıyı gösterir.

İkili (salt okur): `cops-procscan list|ls [--json] [--no-cpu] [--base AD]`, `scan [--no-cpu]` (çıktıda ayrıca `diag`, `agy_learned`), `leftovers` (sahipsiz CLI süreçleri, pane kümesi boş verilir; `sockets` altında soket aday listeleri, `tmux list-sessions` dışında komut yok), `usage DOSYA`, `needs-ho DURUM_DIZINI CWD [JSONL]` (tek yazımı yok; git'i yalnız okur).

## Ölçüm
- `cargo test -p cops-procscan`: **84 test** (50 birim, 24 sahte `/proc`, 6 altın vektör, 2 gerçek süreç, 1 alt süreç yaşam döngüsü, 1 git); `clippy --all-targets -D warnings` ve `fmt --check` temiz (26 Kas gece, birleştirme kapısı turu sonrası).
- Transkript satır uzunluğu (26 Kas, yalnız uzunluk ölçüldü, içerik basılmadı): bu kullanıcının `~/.claude/projects` altında 11.252 `.jsonl`, 2.381.065 satır; en uzun 10 satır 13.234.801, 13.234.467, 11.464.260, 11.092.212, 7.971.396 ... bayt; 4 satır 8-16 MiB aralığında. Sınır 64 MiB (en uzunun ~5 katı).
- Altın vektörler (`parity/gen_golden.py` -> `tests/golden/`, Python 3.10.12): RFH 39, taban/yedek ad + cwd kodlama + `fmt_tokens` 54, `committed_after` 1155 çift, sağlayıcı tanıma + `extract_info` 50 argv, watch hedefi 20, transkript fikstürü 28 (iki işlev), kullanım fikstürü 23 (iki ardışık çağrı). Tek bilinen fark: `nan_line` (sapma 4), testte adıyla listeli.
- Canlı parite (`parity/run.py`, 26 Kas akşam, bu makine): sayılar "Parite koşucusu" bölümünde.
- Tarama maliyeti: 636 süreç, release `list --no-cpu` 0,06-0,11 sn (3 koşu, 26 Kas öğle). Parite koşusunun tamamı 3-6 dk (çoğu Python içe aktarma + 120 transkriptin iki dilde okunması).
- Tick maliyeti ön ölçümü (4 Ara 2026, bu makine, 518 süreç, 13 oturum, release): `list --no-cpu` 0,02 sn (CLI, 3 koşu); Python `find_sessions(measure_cpu=False)` süreç içinde 0,025-0,028 sn; CPU kipi Python'da 0,33 sn (0,3 sn bekleme). `scan --no-cpu` (soğuk süreç; keşfe ek tmux/terminal yoklaması ve transkriptlerin ilk kez tümden okunduğu `usage_total`) 0,09-0,15 sn, `scan` CPU kipiyle 0,42-0,45 sn, tepe RSS ~7 MB. `scan`deki ek payın kalem kalem dökümü ölçülmedi. Sonuç: keşifte iyileştirme gerektiren maliyet görülmedi; `/api/status` bağlanınca uçtan uca tick ayrıca ölçülür.

## Kararlar
- Başka kullanıcının sürecinden yalnız `status` okunur (tip kapısı `OwnProc`); FIFO testi içerik okunmadığını sınar.
- `OwnProc` TOCTOU'ya karşı (birleştirme kapısı): her içerik okuması `/proc/<pid>`i `O_DIRECTORY` fd olarak açar, aynı fd üzerinden gerçek uid'i ve oluşturulma anındaki `starttime`ı okumadan ÖNCE ve SONRA doğrular, içeriği `openat`/`readlinkat` (`O_NOFOLLOW`) ile okur; tutmazsa `ESRCH` ("değişmiş/yok"). pid yeniden kullanımında ya da uid değişiminde başka sürecin içeriği dönmez (T `own_proc_never_returns_content_of_a_replaced_or_foreign_process`). Tutamak fd tutmaz (yüzlerce süreçte fd sınırına takılmasın), her okumada açıp kapatır.
- Transkript satır sınırı `transcript::MAX_LINE_BYTES` (64 MiB; Python `needs_ho._MAX_LINE_BYTES`, `session_usage._MAX_LINE_BYTES` aynı): `transcript::read_line` tamponu en çok sınır+1 bayt tutar, aşan satırı tampona almadan parça parça tüketir. Aşan satır atlanır ve sayılır (Rust `Usage.skipped_rows`/`Checked.skipped`, Python `usage_line_too_long`/`transcript_line_too_long`). Kullanımda dosya sonundaki yazımı süren aşırı uzun satır bir kez sayılır, `FileState.skip` kalanını sonraki okumada atar; sınırı aşmamış yarım satırda offset başında kalır. Kapsam: crate'teki tüm transkript okumaları (`usage::UsageReader::update`, `needs_ho::each_row`). Sınırsız okuma kalan tek yer agy durum dosyası (`providers::read_object`, transkript değil, küçük JSON).
- Crate durum dosyası yazmaz; tek yazım `NeedsHo::repo_baseline_set` (çağıranın verdiği dizin).
- Süreç kimliği `ProcId{pid,start_time}` (`Session.proc_id`, JSON'a yazılmaz). Eylemden önce `ProcFs::verify` `Liveness::Same` dönmeli; `Replaced`/`Gone`/`NotOwn`/`Unknown` ayrı. Crate sinyal göndermez.
- Sinyal yasağı TÜM çalışma alanında: `rust/clippy.toml` `disallowed-methods` (`libc::kill/killpg/tgkill/raise/pthread_kill/sigqueue/pthread_sigqueue/syscall`, `std::process::Child::kill`, `tokio::process::Child::kill/start_kill` `allow-invalid` ile: tokio `process` özelliği bugün kapalı). Crate'e ayrı `clippy.toml` konmaz (ortak dosyayı gölgeler). İzinli yerler tek tek `allow` + gerekçe: yalnız kendi çocuğu (ya da `process_group(0)` ile açılan kendi grubu) ve sinyal 0 yoklaması. Clippy'nin göremediği `Command::new("kill"|"pkill"|"killall")` için `cops-procscan/tests/signal_hygiene.rs` bütün `src/` ağaçlarını tarar (`tests/` taranmaz; `copsd/tests/force_proxy.rs` kendi çocuğuna `kill -HUP` gönderir). Rust'ta başka süreci öldüren yol YOK (kill `py` `kill.py`de kalır); ileride eklenirse ön şart `ProcId` + `verify`. Bu crate'te süreç öldürme yalnız `proc_cmd::ChildGuard` (kendi git/wmctrl çocuğu; `Drop`ta kill+wait). Denendi: `cops-state`e eklenen `libc::kill`, `libc::raise` ve `Child::kill` clippy'yi kırdı.
- `proc_cmd::run` (birleştirme kapısı): çocuk `process_group(0)` ile ayrı grupta başlar; grup yalnız `getpgid(çocuk) == çocuk` ve grup 0/1/bizim grubumuz DEĞİLSE (`safe_group`) öldürülebilir işaretlenir, aksi halde yalnız çocuk öldürülür. Zaman aşımı/hata yolunda `Drop` önce `killpg(SIGKILL)`, sonra kill+wait (çocuk biçilmeden: grup numarası başka sürece geçemez). stdout iş parçacığı olmadan son tarihe kadar `poll` ile okunur: torun boruyu tutsa da (gruptan `setsid` ile kaçsa bile) çağrı sürede döner, sızan okuyucu yok. Başarılı çıkışta torunlara dokunulmaz (Python `subprocess.run` gibi).
- Üretim kodunda `unwrap/expect/panic` `deny` (testler hariç).
- Yutulan hatalar `Scan.diag` (`ScanDiag`) sayaçlarında: okunamayan `/proc` kökü (`proc_root_error`), okunamayan `sessions/` (`sessions_dir_error`; yokluğu hata değil), kaybolan/okunamayan süreç, okunamayan cmdline/cwd/stat, okunamayan ya da geçersiz oturum dosyası, kökü nesne olmayan ya da `name`i dizgi olmayan oturum dosyası (`session_files_bad`, TBD#365), bozuk agy dosyası. Davranış ve JSON çıktısı Python gibi kalır.
- Bozuk kayıt sayaçları (TBD#365): transkript kararları `needs_ho::Checked{value, skipped}` döner (nesne olmayan satır, nesne olmayan `message`, dizgi olmayan `text` bloğu, sınırı aşan satır); kullanım `Usage.skipped_rows` (artık JSON'da; dosya başına `FileState.bad`, dosya baştan okununca sıfırlanır). Python karşılıkları süreç geneli `_skipped` sayaçları (`discovery`, `needs_ho`, `session_usage`); log'a yazılmaz (tarama her tick'te koşar, aynı bozuk dosya log'u taşırırdı). Görünürlük (birleştirme kapısı): Python Tanılama yükü (`/api/status` `diag.skipped`, sıfırdan farklı anahtarlar: `session_file`, `transcript_row`, `transcript_line_too_long`, `usage_row`, `usage_line_too_long`); Rust `scan` çıktısında `diag` ve `usage_total.skipped_rows`, `usage` çıktısında `skipped_rows`, `needs-ho` çıktısında `skipped_rows`. Yeni uç ve panel değişikliği yok: panel (Tanılama sekmesi) `diag.skipped`i OKUMAZ, sayaçlar yalnız yükten (ham JSON) görülür (kapı 2. tur D1).
- Yeni bağımlılıklar: `libc`, `regex`, `sha1`, `serde` (`rust/Cargo.lock` da değişti).

## Python'dan bilinen sapmalar
1. `jsonl_path_for` (KASITLI fark): Rust sid ister, "cwd'deki en yeni dosya" tahmini YOK; Python yalnız sid HİÇ YOKKEN tahmine düşer. Sid varken iki dil aynı: yalnız `<sid>.jsonl`, yoksa ya da sid geçersizse (`/`, NUL) `None` (Python düzeltildi: 43753998; önceden geçersiz/dosyasız sid de tahmine düşüyordu). **Tüketici sözleşmesi: `None` = transkript yok** (Rust API belge yorumu `transcript::jsonl_path_for`): çağıran "bilinmiyor" sayar, başka dosyayla doldurmaz. Python çağıranlarının hepsi `None`'ı zaten ele alıyor (grep: `handover`, `web` `_needs_ho_cached`/`_usage_total`/`_live_model_effort`/`_compact`/sohbet, `web_steward`, `commands/usage`, `claude_provider`). Parite koşucusu bu farkı `KNOWN_DEVIATIONS`ta listeler, sid yokken Python'un tahmin ettiği oturumları `python_guess_without_sid` olarak sayar (karşılaştırmaz); sid VARKEN tahmin görürse FAIL (`python_fallback_with_sid`).
2. Alt kabuk ata zinciri (`_ancestors`, yalnız `stat` okur) başka kullanıcının sürecinde durur, Python geçer: gizlilik kuralı. tmux ata yürüyüşü artık sapma DEĞİL: Python `is_tmux_backed` de başka kullanıcının atasında durur, cmdline'ını okumaz (Python düzeltildi: 6ae5da3).
3. agy sid öğrenme yazılmaz; `Scan::agy_learned` döner. Yazım `cops-state` ile (T1) yapılmadan `/api/status` Rust'a alınmamalı. `agy_sids` DB yerine dosya aynasından okunur.
4. serde farkları: `NaN`/`Infinity`/`1e400` ve 128'den derin JSON reddedilir (oturum dosyasında geçersiz dosya `session_files_invalid`, Python `session_file`; kullanım satırında satır tur sayılmaz, Python 0 sayar). Transkriptte `NaN` içeren satır Python'da sayılır, Rust'ta atlanır (altın `nan_line`, parite koşucusunda `known_deviation`). Oturum dosyasında `Infinity`/`1e400` pid (kapı 2. tur D2): Python `diag.skipped.session_file` artar; Rust'ta `session_files_bad` ARTMAZ, `session_files_invalid` artar (`session_file` karşılaştırmasında bu girdi için sayaç farkı beklenir). İki dilde de dosya atlanır. claude transkriptlerini Node `JSON.stringify` yazar, bu belirteçleri üretmez. Yinelenen anahtar Python gibi son değeri alır (altın `dup_keys`, transkript ve kullanım).
5. `procStart`/pid gibi alanlarda dizi/nesne değerlerinin `str()` yazımı birebir değil (yalnız eşitlik denetimi).
6. Unicode rakamlar: Python `int("٣")`/`float("١")` kabul eder (oturum dosyasında dizgi pid, transkriptte dizgi token sayısı, `--max-cost-usd`); Rust yalnız ASCII.
7. `fromisoformat` Python 3.10 kuralıyla (yerel yorumlayıcı 3.10.12). 3.11+ (`Z`, `+0300`, kısa biçimler) kabul eder: başka sürümlü uzak hostta Python sonucu farklı olabilir.
8. Canlılık: Python `os.kill(pid, 0)` çekirdek kuralı (gönderen uid = hedefin gerçek YA DA saklı uid'i); Rust yalnız gerçek uid'e bakar. Fark yalnız başka kullanıcının çalıştırdığı, saklı uid'i bize ait süreçte.
9. `--max-cost-usd` `NaN`/`inf`: Python `float` kabul eder ve `json.dumps` geçersiz JSON (`NaN`) yazar; Rust değeri kabul eder, serde `null` yazar. `_ucli_flags`ın pid başına süresiz önbelleği (pid yeniden kullanımında bayat rozet) Rust'ta yok (önbellek T1'in işi).
10. Artık sapma DEĞİL (numara korunuyor): arka plan iş parçacığı başlatılamazsa iki dil de `None` döner ve `running`i geri alır, sonraki çağrı yeniden dener (Python düzeltildi: 6ae5da3; Rust testi `usage::tests::spawn_failure_does_not_lock_the_path`).
11. Kullanım önbelleği taşması artık sapma DEĞİL (numara korunuyor): iki tablo da Python `dict` gibi ekleme sırasını tutar (`usage::Ordered`) ve en eski eklenenleri atar (dosya durumu 1, özet 200). Testler `usage::tests::file_cache_evicts_in_insertion_order`, `summary_cache_evicts_oldest_200`; aynı senaryolar 26 Kas'ta Python `session_usage` üzerinde elle koşuldu, sonuç aynı (bir kerelik denetim, parite koşucusunda adım değil). Küçülen dosya artık iki dilde de yer açtırmaz (Python düzeltildi: 6ae5da3; Python testi `test_procscan_tbd365.UsageRowsTest.test_shrinking_file_does_not_evict_another_when_full`).
12. `HOME` tanımsızsa `Config::from_env` `None` döner; Python `expanduser` parola veritabanına düşer.
13. `Scan.mirrors` her taramada doldurulur (Python'da yalnız `mirrors_out` verilirse).
14. Eşsiz vekil kaçışı (`\ud800`): Python dizgide aynen tutar, Rust dizgisi tutamaz; `py::json` onu U+FFFD yapar (satır ya da dosya düşmesin diye, KASITLI). Sonuç: yalnız vekilleri farklı iki dizgi Rust'ta eşitlenir. Ölçüldü (27 Kas): `message.id`si `a\ud800` ve `a\ud801` olan iki kullanım satırını Python 2 tur (in 20), Rust 1 tur (in 10) sayar. Kimlik alanları gerçek transkriptlerde ASCII beklenir (gerçek dosyalarda taranmadı). Ad/cwd/model'de U+FFFD görülürse `cops list` Python'a devreder (`cops-cli` `list.rs`).
15. `leftovers` ata zinciri bize ait olmayan ilk süreçte durur (sapma 2 ile aynı gizlilik kuralı): o sürecin pid'i zincire girer (çocuğun `stat`ından bilinir), kendi `stat`ı okunmaz. Python `psutil.Process.parent()` yukarı yürür (herkese açık `stat`; cmdline yalnız kendi sürecimizde). Fark: bilinen oturum/pane/panel pid'i başka kullanıcının sürecinin ÜSTÜNDEYSE (ör. pane altında `su` benzeri) Rust süreci sahipsiz sayar, Python saymaz (altın `pane_above_foreign`). Yabancı atada pid yeniden kullanımı (`create_time`) denetlenemez.
16. `leftovers` dizgileri: geçersiz UTF-8 Python'da `surrogateescape`, Rust'ta U+FFFD; yalnız bozuk baytlı `cmdline`/`comm`/`cwd`de `cmd`nin 160 karakter kesimi ve ad/cwd yazımı farklı olabilir. `/proc` kökü ya da `btime` okunamazsa Rust `Err` döner (Python `check` istisnayı `ok: false` yapar; `scan_cpu_hogs` `Err`inde çağıran eski tabloyu korumalı). Okunamayan süreçler `LeftoverDiag`ta sayılır; Python sessizce atlar. Önceki örnek tablosu tipli girer: bozuk kayıt ayıklamak çağıranın işi (Python o süreci atlar).

17. Artık sapma DEĞİL (numara korunuyor): iki dil de yoklamaya listelenen kökü `TMUX_TMPDIR` olarak açıkça verir (Python `kill-server`e de; 5 Ara `fix:`). Önceden `TMUX_TMPDIR` başka yeri gösterirse Python `/tmp`deki canlı soketi "ölü" sayıp silebilirdi (kod okuması; testle sabitlendi).
18. Soket sahibi canlılığı: `os.kill(pid, 0)` yerine `ProcFs::access != Gone`. `hidepid` ile bağlı `/proc`ta başkasının süreci Rust'ta "yok" görünür (Python EPERM = canlı); bu makinede sınanmadı. `/proc/stat` okunamazsa Rust `Err`.
19. Addaki sayı `pid_t`ye sığmıyorsa Python sahibi "canlı" sayar (raporlamaz; 5 Ara `fix:`, önceden `OverflowError` taramayı bitiriyordu), Rust soketi `unknown`a (`owner_pid`) koyar. ASCII dışı rakam da `unknown` (Python sayıya çevirir). Pid 0 (ve sayısız ad) iki dilde "sahip ölü".
20. Soket raporu: Rust ek olarak `unknown` listeler (yoklama sonuçsuz, sayı, UTF-8 olmayan ad, `stat` hatası; Python sessizce atlar). UTF-8 olmayan ad ya da stderr hiçbir aday listesine girmez. Dizin yoksa boş; başka listeleme hatasında Rust `Err` (Python boş). `would_kill` Python'un `kill-server`i BAŞARILI sayılmış halidir (başarısızsa Python `orphans`a koyar; aşama 3). Zaman aşımında Rust yalnız kendi istemci çocuğunu (ve grubunu) sonlandırır.

## Python hataları (TBD#365, sahip 26 Kas: ikisi de düzelsin)
Her madde Python'da ayrı `fix:` commit'inde kırmızı-sonra-yeşil testle (`py/tests/test_procscan_tbd365.py`, 14 test, düzeltmeden önce 14'ü de kırmızı) ve Rust'ta aynı güvenli davranışla düzeltildi. Altın vektörler yeni Python davranışından yeniden üretildi (altında Python istisnası kalmadı).
- Nesne olmayan ya da `name`i dizgi olmayan `sessions/*.json` tüm taramayı düşürüyordu. Şimdi dosya atlanır ve sayılır (Python `discovery._skipped["session_file"]`, Rust `ScanDiag.session_files_bad`; `ScanError` kaldırıldı, `find_sessions` hata döndürmez). Python düzeltildi: 6ae5da3
- Transkriptte nesne olmayan satır / nesne olmayan `message` / dizgi olmayan `text` `needs_ho`yu istisnayla bitiriyordu. Şimdi satır (ya da dizgi olmayan blok) atlanır ve sayılır; aynı satırın dizgi blokları sayılmaya devam eder, önceden düşmeyen girdide sonuç değişmez (Python `needs_ho._skipped["transcript_row"]`, Rust `Checked.skipped`; `BadTranscript` kaldırıldı). Python düzeltildi: 6ae5da3
- Kullanım toplamı `None` oluyordu (dizgi olmayan doğru `message.model`; tur anahtarında hashlenemeyen `message.id`/`requestId`/`uuid`; ana ya da herhangi bir alt ajan dosyasında). Şimdi yalnız o satır atlanır ve sayılır, toplam ilk çağrıda doğru (Python `session_usage._skipped["usage_row"]`, Rust `Usage.skipped_rows`). Aynı `_from_row`u kullanan gün dökümü (`day_usage`) de artık bozuk satırda dosyanın kalanını kaybetmiyor. Tur anahtarı Python sözlük eşitliğiyle (`1 == 1.0 == true`) birebir kaldı. Python düzeltildi: 6ae5da3
- Dolu dosya önbelleğinde (2000) küçülen transkript en eski başka girdiyi attırıyordu. Şimdi yalnız yeni girdi yer açtırır, küçülen dosya yerinde sıfırlanır (zararsızdı; düzeltme bir satır). Python düzeltildi: 6ae5da3
- `cached_usage_for_path` iş parçacığı başlatamazsa `running` açık kalıyor, yol bir daha yenilenmiyordu. Şimdi bayrak geri alınır (Rust zaten böyleydi; Rust'a sınamak için test kancası eklendi). Python düzeltildi: 6ae5da3
- `needs_ho` baseline yazımı atomik değildi. Şimdi Python `atomic_json.atomic_write_text`, Rust `needs_ho::write_atomic` (aynı dizinde `O_EXCL|O_NOFOLLOW` geçici dosya, `fsync`, `rename`). Python düzeltildi: 6ae5da3
- `sid` yol parçası olarak süzülmüyordu (`jsonl_path_for`). Şimdi `/` ya da NUL içeren sid yok sayılır (Python NUL'da `ValueError`la da düşüyordu); Python'da sid yokmuş gibi eski tahmine düşer (sapma 1 aynen). Python düzeltildi: 6ae5da3
- Python başka kullanıcının süreç İÇERİĞİNİ okuyordu: `process_iter(["pid","cmdline","uids"])` (`find_sessions`, `mirrors.running_mirrors`) uid süzgecinden önce herkesin cmdline'ını çekiyordu; `is_tmux_backed` başka kullanıcının atasının cmdline'ını okuyordu. Şimdi `process_iter(["pid","uids"])` + yalnız kendi sürecinde `cmdline()`; tmux yürüyüşü başka kullanıcının atasında durur. Sonuç değişmez (bizim `tmux -L cops` sunucumuz bizimdir). Rust zaten böyleydi. Python düzeltildi: 6ae5da3
- Negatif/sıfır `pid`li oturum dosyası Python'da `os.kill(<=0, 0)` ile süreç GRUBUNU yokluyor, canlı sanılabiliyordu. Şimdi atlanır (Rust zaten atlıyordu). Python düzeltildi: 6ae5da3

## Birleştirme kapısı bulguları (cops, 26 Kas gece)
Her madde kırmızı-sonra-yeşil testle (düzeltmeden önce koşulup kırmızı görüldü). Python ayrı `fix:` commit'leri (TBD#365 kapsamı), Rust ayrı commit'ler.
1. Büyük pid: `os.kill(2**32, 0)`/`int(inf)` OverflowError ile tek bozuk `sessions/*.json` `find_sessions`ı (dolayısıyla `/api/status`, `cops list`) düşürüyordu. Şimdi atlanır ve `_skipped["session_file"]`a girer (test vektörü 2**31, 2**32, 2**63, 2**64+5, dev dizgi, `Infinity`, `1e400`). Aynı sınıf: `session_usage._int` `int(inf)`de toplamı `None` yapıyordu (artık 0). Python düzeltildi: 35a1eb78. Rust: u32'ye sığan ama `pid_t`ye sığmayan pid (2**31..2**32) kabul edilip `/proc`ta aranıyordu (sahte `/proc`ta oturum sayıldı); artık `JsonPid::Overflow`, `session_files_bad` (T `overflowing_pids_are_skipped_and_counted`). Başka taşma yolu yok: ISO ayrıştırma basamak sınırlı, toplamlar doyurmalı (`saturating_add`, `as` doyar).
2. Geçersiz ya da dosyası olmayan sid `find_latest_jsonl` tahminine düşüyordu (ortak cwd'de yanlış transkript, needs_ho/usage yanlış). Şimdi `None`; tahmin yalnız sid yokken. Test `find_latest_jsonl`ı SAHTELEMEDEN geçer (aynı dizinde gerçek "en yeni" dosya var). Eski davranışı sabitleyen `test_needs_ho_transcript` testi yeni sözleşmeye güncellendi. Python düzeltildi: 43753998.
3. `_skipped` ve Rust `skipped_rows` görünmüyordu: Python Tanılama `diag.skipped` (tek sözlük), Rust `skipped_rows` JSON'da; altın vektör ve parite koşucusu Python artışıyla kıyaslar. Python düzeltildi: 1af088ef.
4. `orphan_watch.scan_procs`/`scan_cpu_hogs` uid süzgeci yoktu (başka kullanıcının eski claude süreci pid+cmdline ile yetim listesine düşebilirdi); `web._find_gnome_terminal_server` cmdline'ı uid'den önce okuyordu. Şimdi `process_iter(["pid","uids"])`, içerik yalnız kendi sürecimizde. Aynı sınıf: `orphan_watch._ancestor_cmd` başka kullanıcının atasının (root sshd vb.) cmdline'ını okuyordu, şimdi okumaz. CPU yakan uyarısı artık yalnız kendi süreçlerimizi kapsar (başkasının sürecini durduramayız; adını okumak bile psutil'de cmdline okuyabilir). Python düzeltildi: f51a442f. Rust: o tarihte `orphan_watch` karşılığı yoktu (5 Ara: `leftovers.rs` aşama 1, aynı kural `OwnProc` ile); en yakın yol `OrphanTracker::report` yalnız kendi oturumlarını görür, içeriği `OwnProc` ile okur: kanıt testi `other_users_processes_are_never_read` (elle verilen yabancı satır bile rapora girmez, FIFO'lar okunmaz). Crate kapsamında aynı sınıftan başka yer bulunmadı (tüm `/proc` içerik okumaları `OwnProc`, `mirrors` `own_processes`).
5. Kasıtlı fark ve `None` sözleşmesi: sapma 1 ve parite koşucusu `KNOWN_DEVIATIONS`.
6. `OwnProc` TOCTOU: "Kararlar" bölümü.
7. `run_observed` okuyucu sızıntısı: "Kararlar" bölümü; C testi uzun torunun grupla öldürüldüğünü, `setsid` ile kaçan torunda çağrının sürede döndüğünü, iş parçacığı ve fd sayısının geri döndüğünü sınar.
8. Sınırsız satır: "Ölçüm" (en uzun 13.234.801 bayt) ve "Kararlar" (64 MiB); sınırda/sınır+1, yarım uzun son satır ve bellek (tampon tepe boyu) testleri iki dilde. Python düzeltildi: 66b47a37 (`model_usage`/`day_usage` transkript okumaları crate kapsamı dışında (T7); Python'da onlar da aynı 64 MiB sınırına ve `session_usage._skipped["usage_line_too_long"]` sayacına bağlı).
- Ek: `parity/run.py` geçici dizin silmesi `finally` içinde.

Düzeltilmeyen: yok. Not: Python `_ancestors` (alt kabuk katlama) başka kullanıcının `stat`ını okumaya devam eder; bu listede değildi, içerik değil, sapma 2'de kalır.

## Parite koşucusu (`rust/crates/cops-procscan/parity/`)
- `pyenv.py`: `CLAUDEOPS_DIR` claudeops import edilmeden önce geçici dizine, `CLAUDEOPS_EXTENSIONS` boş, `GIT_OPTIONAL_LOCKS=0`, bayt kodu yazılmaz. Audit hook geçici dizin dışına her yazma açılışını, silme/taşıma/dizin oluşturmayı, sqlite bağlantısını ve sinyali durdurur (ilk denemede `py/**/__pycache__` yazımlarını da yakaladı). `os.kill(pid,0)` sinyalsiz taklitle değişir; psutil'in başka kullanıcının cmdline/environ/cwd okuması engellenir. `web.py` içe aktarılmaz (bağımlılıkları yok): `_ucli_flags` kaynağından ast ile derlenir.
- Kod okuması (yazım yolları): `discovery`/`providers` keşif yolunda tek yazım `agy_provider._remember_agy_sid` (koşucuda yazmayan kayıtçıyla değişir, Rust `agy_learned` ile karşılaştırılır); `session_usage` yalnız bellek önbelleği; `needs_ho` yalnız `repo_baseline_set` (fikstürde geçici dizine bilerek çağrılır); `statedocs.read_json` `dual` kipte DB'ye yazabilir: DB geçici dizindedir.
- `gen_golden.py`: altın vektörleri üretir (`tests/golden/`, `.gitattributes` `-text`: CRLF ve bozuk UTF-8 fikstürleri bayt bayt korunur).
- `run.py` (geçici dizin her çıkışta `finally` ile silinir; `KNOWN_DEVIATIONS` raporda listelenir): `list` (JSON + tablo), `scan` (oturum alanları + türetilmiş alanlar + mirrors/duplicates/orphans/agy_learned), gerçek transkriptlerde usage ve transkript işaretleri, fikstür depolarında ve canlı oturum cwd'lerinde needs_ho. Rust Python'dan önce ve sonra koşar; fark iki görüntüde de varsa kalıcı. Çıktı yalnız sayı ve alan adı. Koşum: `python3 -I rust/crates/cops-procscan/parity/run.py`.
- Son koşu (26 Kas 21:00, birleştirme kapısı turu ve origin/main merge'ü sonrası): çıkış 0, `fail` boş. Büyüyen transkriptte `usage_total` kıyaslanmaz, sayılır (`usage_total_skipped_growing` 4). `usage_total`/`usage` artık `skipped_rows`u da kıyaslar (Python: önbellek temizlendiğinden beri sayaç artışı).
  - `list --json --no-cpu`: Python 30, Rust 30/30 satır, kalıcı fark 0; tablo bir Rust görüntüsüyle aynı (34 satır).
  - `scan`: oturum alanları kalıcı fark 0; mirrors (5), duplicates, orphans, agy_learned eşit; `python_newest_file_fallback` 0 (sid varken tahmin yok), `python_guess_without_sid` 0; Python'un engellenen yazımı 0.
  - usage: 123 gerçek transkript fark 0. Transkript işaretleri 123 x 3 fark 0. needs_ho: 1276 fikstür durumu x 4 sinyal fark 0 (14 bilinen `nan_line`), canlı 30 cwd x 4 sinyal fark 0.
  - Koşucu değişikliği: fikstür baseline'ı artık Python ad/içerik kuralıyla (`_repo_key`, `rev-parse HEAD`) düz yazılıyor; `repo_baseline_set`in `atomic_write_text`i (`os.fdopen`) pyenv korumasına takılıyordu, koruma gevşetilmedi.

## Test eşlemesi (Python testi -> Rust)
Dosya düzeyi özet. Test durumu düzeyinde bağlayıcı olan [rs-proc-mapping.md](rs-proc-mapping.md).
| Python | Rust |
|---|---|
| test_discovery_sid | `fake_proc::json_sid_merge_rules_like_python`, `json_source_merges_with_proc_scan`, `discovers_each_cli_and_names`, `is_fresh_without_json_entry_for_every_cli`, `session::tests::is_fresh_flag_and_sid_combinations` |
| test_discovery_bg_fold (fold) | `session::tests::background_folds_into_single_front`, `background_fold_edge_cases_like_python`, `fake_proc::background_session_folds`; KillBgTests: kapsam dışı (kill, T4) |
| test_discovery_subshell | `session::tests::subshell_tree_like_python`, `subshells_fold_only_for_shell`, `real_proc::real_background_subshell_is_one_session` |
| test_ls_json | `list::tests::*`, canlı parite `list_json`/`list_table` |
| test_mirror_marker (note/spec/gerçek süreç) | `mirrors::tests::*`, altın `mirror_spec`, `real_proc::real_viewer_process_is_seen`, `fake_proc::mirrors_terminal_and_ucli_flag_edges`; panel işaretleme satırları kapsam dışı (web, T1) |
| test_mirror_window (mirrors kısmı) | `mirrors::tests::focus_reports_exit_status_and_passes_exact_args`, `fake_proc::mirrors_terminal_and_ucli_flag_edges`; pencere açma/döşeme kapsam dışı (web/watch) |
| test_orphan_cli | `discovery::tests::fallback_names`, altın `fallback_name`, `fake_proc::tmux_terminal_and_orphans`, `mirrors_terminal_and_ucli_flag_edges` (fd/0 okunamaz) |
| test_proc_stat_parse | `procfs::tests::stat_with_parens_in_comm`, `fake_proc::own_ppid_from_real_proc` |
| test_rfh_marker | `needs_ho::tests::*`, altın `rfh` |
| test_triage_fixes_20261107 (needs_ho) | `needs_ho::tests::only_assistant_rows_carry_the_marker`, altın `transcripts` |
| test_review_fixes_2026_11_04 (committed_since) | `needs_ho::tests::iso_times_compare_as_instants`, altın `committed_after`, `needs_ho_git` |
| test_session_usage | `fake_proc::usage_dedups_subagents_and_increments`, `usage::tests::*` (UsageCache, tahliye sırası, bozuk satır sayacı, anahtar eşitliği, fmt_tokens), altın `usage` |
| test_procscan_tbd365 (TBD#365 + birleştirme kapısı) | `fake_proc::overflowing_pids_are_skipped_and_counted`, `own_proc_never_returns_content_of_a_replaced_or_foreign_process`, `usage::tests::long_lines_are_skipped_and_counted`, `overflowing_count_row_does_not_blank_total`, `needs_ho::tests::long_lines_are_skipped_and_counted`, `fake_proc::bad_session_files_are_skipped_and_counted`, `other_users_processes_are_never_read`, `transcript_requires_exact_sid`, `needs_ho::tests::broken_input_is_skipped_and_counted`, `needs_ho_decides_with_bad_rows`, `baseline_is_written_atomically`, `usage::tests::bad_row_is_skipped_and_counted`, `spawn_failure_does_not_lock_the_path`, `file_cache_evicts_in_insertion_order`, altın `transcripts`/`usage`; `day_usage` kapsam dışı (T7) |
| test_usage_cli | `usage_for_path`/`fmt_tokens` (yukarıda), `fake_proc::probe_usage_total_claude_exact_sid_without_blocking`; CLI tablosu kapsam dışı (T6) |
| test_proc07_io_ucli_not_fleet (matches_proc) | `providers::tests::detect`, altın `detect_info`; `_io_ask` kapsam dışı (web) |
| test_web_ucli_flags | `fake_proc::ucli_flags`, `ucli_flags_all_set`, `ucli_flags_lost_process_is_none_and_not_cached`, `mirrors_terminal_and_ucli_flag_edges`, `py::tests::python_string_rules` (`float`); `tools` alanı ve pid önbelleği kapsam dışı (T1) |
| test_ucli_web (ayrıştırma yönü) | `providers::tests::ucli_effort_presets`, `ucli_effort_unknown_when_any_limit_changed_or_missing`, `ucli_every_preset_without_context_flag`, altın `detect_info`; argv üretimi kapsam dışı |

## Açık işler
- [x] Eşleme tablosu (sahip EK 2): [rs-proc-mapping.md](rs-proc-mapping.md), üreten ve denetleyen `rust/crates/cops-procscan/parity/mapping.py`. Güncel sayılar tablonun başındaki özette (burada elle tekrarlanmaz).
  - Koşum (repo kökünden): `python3 -I rust/crates/cops-procscan/parity/mapping.py` yazar; `--check` tabloyu `ast` ve Rust kaynağıyla karşılaştırır (eksik/fazla/boş satır, uydurma Rust adı, bayat tablo ya da veri = çıkış 1); `--check --strict` EKSİK varken de 1 döner. `py/` modülleri içe aktarılmaz.
  - Sınır: betik adların varlığını sınar, testin davranışı kapsadığını sınamaz ve testleri koşturmaz. Crate davranışını sınamayan test dosyaları dosya başına gerekçe/izle girildi (adet + ad özeti; dosya değişince betik durur, `--pins` yeni özeti basar).
- [x] Eşleme tablosundaki 13 EKSİK kapandı: Rust testleri yazıldı; iki davranış Python'a eşitlendi (önbellek tahliye sırası; `ucli_flags` `cmdline`ı okunamayan süreçte artık "bütün bayraklar kapalı" yerine `None`).
- [x] Sohbet geçmişi okumanın izi: `rs/prov` ("Kapsam" bölümü).
- [x] TBD#365: "Python hataları" maddeleri iki dilde düzeltildi (yukarıda; Python `fix:` commit'i 6ae5da3).
- [x] Parite koşucusu: büyüyen transkriptte `scan` `usage_total` yanlış farkı kapatıldı (pencere içinde değişen dosya sayılıp atlanır).
- [x] Parite koşucusu (TBD#388, karar (a), 26 Kas): `parity/run.py` kalır; `/api/status` Rust'a alınırken (T1) istekler `cops-parity` listesine eklenir, betik yalnız HTTP'den görünmeyen denetimler için durur.
- [ ] `ProcId` doğrulamasını kullanan kill yolu T4'te (crate yalnız tipi ve `verify`ı sağlar).
- [ ] Tick içi tarama maliyeti T1'de `/api/status`a bağlanınca ölçülmeli (CPU kipi +0,3 sn bekler).
- [ ] `Config::from_env` `$HOME`/`$CLAUDEOPS_DIR`i doğrudan okur; `cops-state` birleşince `state_dir()` oradan alınmalı (H14).

## orphan_watch Rust karşılığı: plan (4 Ara 2026; aşama 1 ve 2 yapıldı, 5 Ara)
Kaynak `py/claudeops/orphan_watch.py`, tek tüketici periyodik iş `periodic.run_orphan_watch` (durum dosyası, telefon bildirimi, `/api/status` `orphan_watch` özeti). Testleri `py/tests/test_orphan_watch.py`. `status::OrphanTracker` AYRI iştir (terminalsiz oturumlar); ad karışmasın diye modül `leftovers.rs` (`cops-procscan`).

Aşamalar (her biri ayrı commit; zamanlayıcı ve bildirim periyodik iş taşınana kadar Python'da kalır):
1. **Süreç taraması, salt okur. YAPILDI** (`leftovers.rs`; aşağıda "Aşama 1 durumu"). `scan_procs` ve `scan_cpu_hogs`: `ProcFs::own_processes` (uid süzgeci tipte), `Stat.ppid/starttime/utime/stime` + `boot_time` (psutil `create_time`, `cpu_times`). Girdiler enjekte: bilinen pid'ler (`find_sessions`), cops pane pid'leri (`cops-tmux`), kendi pid, `now`, önceki örnek tablosu. Atlama kuralları birebir: `CLI_NAMES`, `native-host`/`--chrome`, `app-server` kendisi ve çocukları, 40 adımlık ata zinciri, başka kullanıcının atası okunmaz. psutil `name()` 15 karakterlik `comm`u cmdline'dan tamamlar: Rust'ta aynı kural gerekir, vektörle sınanır.
2. **Soket taraması, yalnız sınıflandırma. YAPILDI** (aşağıda "Aşama 2 durumu"). Ad ön ekleri, yaş, sahip pid canlılığı (`ProcFs::access` != `Gone`; sinyal 0 gerekmez). Sunucu yoklaması üç durumlu olur: `Alive` / `Dead` / `Unknown` (zaman aşımı, tmux çalışmadı). Çıktı "silinecek/kapatılacak" ADAY listesi; Rust bu aşamada hiçbir şey silmez.
3. **Yıkıcı adımlar** (ölü soket `unlink`, yalnız `cops-usage-*` için `tmux -L <ad> kill-server`): ancak periyodik iş Rust'a taşınınca. `Unknown`da hiçbir şey yapılmaz; ad `KILLABLE_PREFIXES` ile yeniden denetlenir; ana `cops` soketi hiçbir ön eke uymamalı (testle sabit). Süreç öldürme yok.

Parite ve test: `Procs`/`Sockets` senaryoları sahte `/proc` + geçici soket dizini + sahte tmux koşucusuyla; saf kurallar için altın vektör; canlı karşılaştırma yalnız aşama 1-2 (salt okur). `Job` testleri Python'da kalır. Eşleme tablosuna `orphan_watch.py` satırları aşama aşama girer.

**Aşama 1 durumu (5 Ara):** `leftovers::scan_procs(cfg, &ProcsInput{known, panes, own_pid, now})` ve `scan_cpu_hogs(cfg, prev, own_pid, now, threshold)`. Dosya silmez, sinyal göndermez, tmux çalıştırmaz. Pane pid'lerini (`_pane_pids`) çağıran verir; tmux'a sorulamazsa Python boş küme kullanır. Henüz canlı tüketicisi yok. Testler `tests/leftovers.rs` (Python `Procs`, `test_cpu_hogs`, TBD#365 yabancı süreç senaryoları, okunamayan kök), altın `leftovers` (19) ve `cpu_hogs` (9): Python işlevleri sahte psutil nesneleriyle (`name()` gerçek psutil kuralı; `parent()` kuralı sahtede yeniden yazıldı), Rust aynı tariften sahte `/proc` ile. Canlı parite `run.py` `leftovers` (iki tarafta pane kümesi boş); CPU uyarısının canlı karşılaştırması yok (en az 5 dk pencere ister). Sapma 15-16.

**Aşama 2 durumu (5 Ara):** `leftovers::scan_sockets(cfg, sock_dir, now, probe)` aday listeleri döner: `would_delete`, `would_kill` (yalnız `cops-usage-*`), `orphans`, `unknown`. Yoklama enjekte; gerçeği `tmux_probe` (`list-sessions`, 10 sn, yalnız kesin "no server running on " ölü). Dosya silmez, `kill-server` ve sinyal yok. Henüz canlı tüketicisi yok. Testler `tests/sockets.rs` (Python `Sockets` senaryoları, altın `sockets` (9) ve `server_probe` (12); `real_probe_is_read_only` geçici `TMUX_TMPDIR`de tmux 3.2a ile: bayat soket ve düz dosya `Dead`, dizin içeriği ve inode'lar değişmez). Canlı karşılaştırma yok (Python `scan_sockets` siler); `run.py` yalnız Rust çıktısının ön ek değişmezlerini denetler (5 Ara koşuldu: `fail` boş, soket dizini değişmedi). Sapma 17-20.

| orphan_watch | Durum |
|---|---|
| `scan_procs`, `scan_cpu_hogs`, yardımcıları ve sabitleri | aşama 1: taşındı |
| `scan_sockets`, `_server_alive`, `_pid_alive`, soket ön ekleri (sınıflandırma) | aşama 2: taşındı |
| `unlink`, `kill-server` | aşama 3: yok |
| `_pane_pids` | çağıranın işi |
| `check`, `periodic.run_orphan_watch` (`Job` testleri) | periyodik iş taşınınca (T7) |

**Kapanan risk (5 Ara):** Python `_server_alive` zaman aşımı/hatada da "ölü" diyordu. Şimdi üç durumlu: yalnız "no server running on" iletisi ölü (tmux 3.2a ölçüldü: bayat soket ve düz dosya bu iletiyi verir, takılı sunucu zaman aşımı); bilinmeyende soket silinmez, `kill-server` denenmez, raporlanmaz; başarısız `kill-server`de soket kalır. Rust aynı kuralı taşır.

## Ders listesi karşılığı (`docs/rust-lessons-from-python.md`, 26 Kas)
T = `tests/fake_proc.rs`, R = `tests/real_proc.rs`, C = `tests/child_lifecycle.rs`, G = `tests/golden.rs`, birim testleri `modül::tests::ad`.

### 2.4 cops-procscan
| Madde | Durum | Test / gerekçe |
|---|---|---|
| `ProcId{pid,start_time}`, sinyalden önce doğrulama | karşılandı (tip + doğrulama); kill T4 | `Session.proc_id`, `ProcFs::verify`; T `sessions_carry_proc_id_and_verify_detects_reuse` (Same/Replaced/Gone/NotOwn/Unknown), R alt kabuk testi gerçek süreçte Same -> Gone. CPU örneklemesi pid yeniden kullanımını `starttime` ile eler. |
| EPERM/ESRCH, yalnız kendi UID | karşılandı | `kill(pid,0)` yok; `ProcFs::access` (Own/NotOwn/Gone/Unreadable); T `other_users_processes_are_never_read` |
| Tüm taramalar UID süzgeçli | karşılandı | aynı test; `mirrors::running_mirrors` de `own_processes`; T `mirrors_terminal_and_ucli_flag_edges` (başkasının görüntüleyicisi) |
| `kill` tek modül, lint ile yasak | karşılandı (çalışma alanı geneli) | `rust/clippy.toml` `disallowed-methods` + `tests/signal_hygiene.rs` (dış `kill`/`pkill`/`killall`, gölgeleyen `clippy.toml`). Rust'ta kill yolu yok (`py` `kill.py`); ileride eklenirse ön şart `ProcId`/`verify`. İstisnalar yalnız kendi çocuğu ya da sinyal 0. |
| Alt süreç kill+wait, zombi testi | karşılandı | `ChildGuard` `Drop`ta (doğrulanmış kendi grubu için killpg) + kill+wait; `proc_cmd::tests::guard_reaps_on_drop`, `group_kill_only_for_childs_own_verified_group`; C 100 koşu (başarı + zaman aşımı + kapalı stdout + torun): biçilmemiş çocuk 0, zombi 0, fd farkı 0; uzun torun grupla öldürülür, `setsid` torunda çağrı sürede döner, iş parçacığı sızmaz (okuyucu `poll`, iş parçacığı yok). |
| app-server ve alt kabuk ikinci satır üretmez | karşılandı | `providers::tests::detect`, altın `detect_info` (codex alt komutları), `session::tests::subshell_tree_like_python`, R `real_background_subshell_is_one_session`. app-server ÇOCUĞU Python keşfinde de elenmez (`orphan_watch`, T7). |
| Hayalet tmux oturumu | kapsam dışı | spawn/tmux işi: W0-b + T4. |
| Tarama maliyeti ölçülür | KISMİ | 636 süreç, release 0,06-0,11 sn. Tick içi maliyet T1'de. |
| %50/10 dk yanlış pozitif | karşılandı | T `tmux_terminal_and_orphans` |

### 3. Birleştirme öncesi 20 madde
| # | Durum | Test / gerekçe |
|---|---|---|
| 1 | karşılandı | yıkıcı eylem yok; transkript yalnız tam sid: T `transcript_requires_exact_sid`; `find_by_name` tam ad; `ProcId` |
| 2 | karşılandı | tek yazım `repo_baseline_set` atomik (`write_atomic`), Python da (TBD#365); `needs_ho::tests::baseline_is_written_atomically` |
| 3 | karşılandı | `ScanDiag` okunamayan `/proc` kökünü ve `sessions/`i "yok"tan ayırır; `Liveness::Unknown`, `Access::Unreadable`; T `unreadable_roots_are_not_absence`. Git hatası "temiz" sayılır (Python aynı; sinyal yalnız devir önerisi). |
| 4 | uygulanmaz | crate eylem yapmaz (`focus_window` sonucu döner, negatif test var) |
| 5 | karşılandı | yutulan okuma hataları `ScanDiag` sayaçlarında; agy dosyası `AgyState::unreadable`; T `broken_proc_fields`, `broken_agy_files`. Log yok (kütüphane; sayaçları çağıran yayımlar). |
| 6 | karşılandı | ayar/sır önbelleği yok; `UsageCache` hata eski değeri ezmez: `usage::tests::cache_first_none_then_value_and_error_keeps_last_good`, TTL: `cache_respects_ttl` |
| 7 | karşılandı | ata yürüyüşü 64/6 adım, git 15 sn, wmctrl 3 sn |
| 8 | KISMİ | argv fixture'ları altın `detect_info` (50); sürüm etiketli CLI fixture dizini yok; ekran okuma yok |
| 9 | karşılandı | `ChildGuard`, C (fd/zombi) |
| 10 | karşılandı | altın `transcripts`/`usage` (bozuk UTF-8, CRLF, eşsiz vekil, NaN, yinelenen anahtar, tip hataları), T bozuk `/proc` alanları ve bozuk agy dosyaları, `py::tests` |
| 11 | karşılandı | RFH tek modül (`needs_ho::rfh_marker_in`), Python altın vektörü G `rfh_marker` (39), transkript düzeyi G `transcripts_needs_ho` |
| 12 | KISMİ | altın vektör + canlı diferansiyel koşucu var; `Config::from_env` `$HOME` kullanır (`cops-state` birleşince) |
| 13 | karşılandı | sır okunmaz/yazılmaz; `environ`den yalnız `COPS_NAME`; parite çıktısı yalnız sayı/alan adı |
| 14 | karşılandı | `sid` tek yol parçası olmalı (`/`, NUL yok sayılır), Python da (TBD#365); T `transcript_requires_exact_sid` |
| 15 | uygulanmaz | vekil/WS yok |
| 16 | uygulanmaz | uç/route yok |
| 17 | karşılandı | testler yalnız geçici dizin ve kendi açtığı süreçler; parite koşucusu audit hook ile canlı duruma yazamaz (koşu sonunda engellenen yazım 0) |
| 18 | uygulanmaz | uzak host kodu yok |
| 19 | uygulanmaz | canlı ikili değil; T1 bağlayınca `copsd` sürümü |
| 20 | karşılandı | ölçümler yukarıda; `--dry-run` yok; Python'da yalnız TBD#365 `fix:` commit'leri (yeni özellik yok) |

### 1. Hata sınıfları (bu crate'e değen önleme satırları)
| Sınıf | Durum | Karşılık |
|---|---|---|
| H1 süreç yaşam döngüsü | karşılandı | `ProcId`+`verify`, `ChildGuard`, `disallowed-methods`, C fd/zombi testi |
| H2 atomik yazım | karşılandı | tek yazım (baseline) atomik; Python da düzeltildi (TBD#365) |
| H3 bayat önbellek | karşılandı | `UsageCache` last-good testi; agy durumu her taramada okunur |
| H4 dış CLI varsayımı | KISMİ | sağlayıcı tanıma tek modül + altın argv; sürüm etiketli fixture yok (ekran okuma bu izde yok) |
| H5 bozuk girdi | karşılandı | bozuk dosya fikstürleri (altın + sahte `/proc`), `deny(unwrap/expect/panic)`; bozuk kayıt atlanır ve sayılır (TBD#365); proptest yok |
| H6 işaretçi ayrıştırma | karşılandı | RFH tek fonksiyon + altın corpus; yalnız asistan satırı |
| H7 kimlik çözümleme | karşılandı | tam sid transkript, en-yeni düşüşü yok, `ProcId` |
| H8 sınırsız döngü | karşılandı | tüm döngüler adım/süre sınırlı |
| H9 sessiz başarı | karşılandı | `ScanDiag`, `Liveness::Unknown`, `Access::Unreadable` |
| H14 parite | karşılandı | altın vektörler + `parity/run.py` |
| H16 test yalıtımı | karşılandı | geçici dizin, kendi süreçleri, pyenv koruması |
| H17 yol | karşılandı | `sid` yol parçası olarak süzülür; Python da (TBD#365) |
| H20 gözlemlenebilirlik | KISMİ | sayaçlar var, log yayını çağıranda |
| H21 ölçüm | karşılandı | sayılar ölçümle |
| H10-H13, H15, H18, H19 | uygulanmaz | uzak host, dağıtım, sır, yetki, vekil, HTTP/WS, faz mantığı bu crate'te yok |

## Devir 6 Ara (rsproc, Sonnet 5.5 -> yeni rsproc)

Worktree `claudeops-wt-rs-proc`, dal `rs/proc`, iki remote (`origin`, `gitlab`). Dalga 3 planı `docs/rust-wave3-plan.md`, CLI envanteri `docs/rust-cli-inventory.md` (ikisi `-prv`, ana checkout'ta; `git --git-dir=$HOME/.claudeops-docs.git --work-tree=.` ile yalnız AÇIK yolla add).

**Bitenler (sha):**
- C1 `GET /` copsd'de yerel: `167a6a62` (cops-proxy `RouteHook::pass_unauthorized`, `front_force_proxy` `=/` tam eşleşme, `copsd/src/index.rs`). copsdev birleştirecek; TODO.md'de madde + masaüstü "Loading…" notu (canlıda yeniden bakılacak).
- C11 envanter: `3d60a88e`, sahip kararlarıyla `899be589` (memory-backup aynen; watch/layout/winact taşınacak, CLI-6'da; soru yok).
- CLI-1 `config`: `9bbd5ab9`. `usage` (varsayılan kip): `ee1224f2`. `cache`: `e1bf0e19` (kod `cache_cmd.rs`, parite `cli1_parity::parity_cache`).

**Sıradaki CLI-1 (bu sırayla, her biri Python'a bayt eşit parite testiyle):** `ucli-cost` (`ucli_cost.py` 528 satır: `rate_by_session`, `per_session_usd`; önce okuma), `routing show` (Ayarlar `routing_guidance_text`/`routing_guidance` + paketlenmiş `py/claudeops/data/routing.md` yolu = Python `BUNDLED_PATH`; `sync` Python'da kalır), `db status|export` (`--drift`, `import`, `migrate-to-pg`, `materialize` Python'da kalır; `cops-state` var).
**Bekleyenler:** `periodic list` C7'ye (iş varsayılanları Python `JOBS`'ta, kopyalamak parite riski); `stuck` AYRI iş (meşgul tespiti, sahip diyaloğu, 4 sağlayıcının son-mesaj rolü; envantere yazıldı). C7 yan etkisiz dörtlü (`orphan_watch`, `host_probe`, `model_watch`, `usage_refresh`) C0 (rstmux) + C6a (rsstate) gelince.

**Kalıp (yeni komut ekleme):** `src/<ad>_cmd.rs` (saf `parse(&[String]) -> Option<Args>` + `run(...) -> Result<String,&str>`; `Err` = Python'a devret, HİÇBİR ŞEY yazılmadan), `lib.rs` `Simple` enum + `route`, `main.rs` `run_simple`. Rust "kesin" bilmediği her şeyi (kısaltılmış bayrak, `--x=y`, bilinmeyen biçim, Python'un farklı davranacağı veri) devreder. Parite: `tests/cli1_parity.rs` (Sandbox, `both()`, `same()`); süreç gerektiren komutlarda `tests/usage_bin.rs` kalıbı (sahte `claude` bash süreci + `seed_agy` + `serial()`). JSON anahtar SIRASI: serde_json bu derlemede sıralıdır, Python sırasını elle yaz. Python `%g`, `round`, `sorted` kararlılığı, dilim `[:top]` negatif gibi tuzaklara birim test yaz.

**Yasaklar:** canlı durum dizinine/filoya dokunma (testler yalıtık HOME/CLAUDEOPS_DIR); token argv'ye girmez; Python'a özellik yazma (yalnız hata düzeltmesi); `feat` commit'i `py/` altında `.py` büyütemez; yıkıcı komutlar (`kill/close/rc/handover/guard/winact`) CLI-5, C2/C5 canlı olmadan başlama; Fable cila yok; Claude-Session satırı commit'e YAZILMAZ.

**Kapı/derleme:** `cd rust; export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TARGET_DIR=$HOME/.cargo-target/rs-proc` (her çağrıda; kabuk durumu kalmaz). `cargo fmt --all`, `cargo clippy -p cops-cli --all-targets -- -D warnings`, `cargo test --no-fail-fast -p cops-cli` (py_parity ~2 dk, arka planda koş). İş bitince `rm -rf ~/.cargo-target/rs-proc`; disk %92-93'te yeni derleme yok. Başlamadan `git fetch --all && git merge origin/main`. Push iki remote, TODO.md'ye copsdev birleştirme maddesi (S1: parite + başsız tarayıcı + geri dönüşü olan adım sormadan canlıya).

## Devir 6 Ara akşam (rsproc, yeni oturum): CLI-1 TAMAM

CLI-1 listesinin kalanı bitti, her biri Python'a bayt eşitliği testiyle (`tests/cli1_parity.rs`), eşleme satırları `docs/rs-cli.md`:
- `ucli-cost`: `2ea59fd1` (`ucli_cost_cmd.rs`; fiyat/satır mantığı `cops-review-core::report::usage_cost_usd`, yeni kopya YOK). Tuzaklar: boş sözlükte Python `sum` int 0 döner (JSON `0`); `rv.usage_cost_usd` atlanan kaydı `diag.log`a yazar, Rust yazmaz: `badrec::set_sink` bayrağı görülürse komut Python'a devredilir; komut çarpanı ayardan DEĞİL sabit 1,6.
- `routing show`: `36f9580e` (`routing_cmd.rs`; paketlenmiş yol = başlatıcının gerçek yolu `/claudeops/data/routing.md`; metin kipi okuma `\r\n` -> `\n`; Python `str.strip` U+001C..1F'i de boşluk sayar).
- `db status|export`: bu devrin son commit'i (`db_cmd.rs`; `cops_state::Store::open_read_only`, DB yok/şema != 2 ise Python oluşturur/göç eder, devir; `export` dosyası `exported` dışında bayt eşit).

**Kalan:** `periodic list` C7'ye, `stuck` ayrı iş (meşgul tespiti). C7 yan etkisiz dörtlüsü C0 (rstmux) + C6a (rsstate) gelince. CLI-2 (yazan komutlar) envanterden: önce `docs/rust-cli-inventory.md` (-prv) sıra, yıkıcı komutlar C2/C5 canlı olmadan başlama.

## C6a (rsproc, 6 Ara akşam): ayar yazımı kodda, canlıda DEĞİL

`rs/proc` C0 `d9762050` birleşik (merge `1bee029a`). `rust/crates/cops-ep-settings` + `copsd` kaydı (`front_settings_local`
etkinleştirme dosyası, çok kullanıcıda kayıtsız) + `endpoints.json` iki satır. Ayrıntı ve devir kuralları `docs/rs-ep-settings.md`.
Python hata düzeltmesi: byok bool maske yankısı gerçek anahtarı ezmesin (`py/tests/test_settings_byok_mask_echo.py`).
**Sıradaki:** C7 yan etkisiz dörtlü (`orphan_watch`, `host_probe`, `model_watch`, `usage_refresh`); C6a canlıya copsdev S1 ile.

**C7 dilim 1 (aynı oturum):** `rust/crates/cops-periodic` `schedule.rs` (`parse_cron`/`cron_due`/`is_due` saf, Python'a 10 000 girdilik parite, üç saat dilimi); canlı etkisi YOK. Ayrıntı ve sıradaki dilimler `docs/rs-periodic.md`. Dörtlünün kendisi (durum tablosu + `/api/periodic` + iş başına devir) sonraki oturum işi.

## Devir 6 Ara 20:00 (rsproc, Sonnet 5.5 -> yeni rsproc)

Worktree `claudeops-wt-rs-proc`, dal `rs/proc`, iki remote (`origin`, `gitlab`). Planlar `docs/rust-wave3-plan.md`, `docs/rust-cli-inventory.md` (-prv, ana checkout).

**Bitenler (sha):**
- CLI-1 tamam: `cache` `e1bf0e19`, `ucli-cost` `2ea59fd1`, `routing show` `36f9580e`, `db status|export` `d583668a` (parite `tests/cli1_parity.rs`, eşleme `docs/rs-cli.md`).
- C0 `d9762050` birleşik (`1bee029a`).
- C6a ayar yazımı `86cc310d` (`cops-ep-settings`, etkinleştirme `front_settings_local`, `docs/rs-ep-settings.md`); Python düzeltmesi `a5bfa3b2` (byok bool maske yankısı gerçek anahtarı ezmesin).
- C7 dilim 1 zamanlama çekirdeği `cedd4552` + clippy düzeltmesi `2776ff98` (`cops-periodic`, canlı etkisi yok, `docs/rs-periodic.md`).
- Hiçbiri canlıda değil: copsdev birleştirme maddesi TODO.md'de (2776ff98).

**Sıradaki iş:** C7 yan etkisiz dörtlü (`orphan_watch`, `host_probe`, `model_watch`, `usage_refresh`): önce Rust'ta SQLite durum tablosu (Python `periodic_state` devir anında bir kez içe alınır), sonra `/api/periodic` GET+POST Rust'a (C0 kancası), sonra iş başına devir (Python'da `enabled=false` + Rust kaydı açık; aynı dakikada çift koşu olmasın). Sıra ve riskler `docs/rs-periodic.md`.

**Bekleyenler:** `periodic list` C7'ye (iş varsayılanları Python `JOBS`'ta); `stuck` ayrı iş (meşgul tespiti, sahip diyaloğu, 4 sağlayıcı son-mesaj rolü); C6a canlıda "ayar değiştir -> gecikmeli yansıma" elle denenecek (Rust'ın Python `notify_status_changed` kanalı yok, en geç 30 sn); Python tam paket ve `cops-cli` tam kapısı C6a/C7 sonrası yeniden koşulmadı (copsdev birleştirmede koşar).

**Yasaklar:** canlı durum dizinine/filoya dokunma (testler yalıtık HOME/CLAUDEOPS_DIR); token argv'ye girmez; byok/gizli değer log'a ve yanıta girmez, maske gerçek anahtarı ezmez; Python'a özellik yazma (yalnız hata düzeltmesi, ayrı `fix` commit'i; `feat` commit'i `py/` altında `.py` büyütemez); yıkıcı komutlar (`kill/close/rc/handover/guard/winact`) CLI-5, C2/C5 canlı olmadan başlama; `disk_clean`/git yazan işler dörtlüden sonra; Fable cila yok; commit'e `Claude-Session` satırı YAZILMAZ; `docs/rust-*.md` (-prv) public repoya add edilmez (blanket `git add -A` yok, açık yol).

**Kapı/derleme:** `cd rust; export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TARGET_DIR=$HOME/.cargo-target/rs-proc`. `cargo fmt --all --check`, `cargo clippy -p <crate> --all-targets -- -D warnings` (clippy hatasıyla commit etme: `&&` zinciri), `cargo test --no-fail-fast -p <crate>`; `cops-cli` py_parity ~4 dk arka planda. İş bitince `rm -rf ~/.cargo-target/rs-proc`; disk %92-93'te yeni derleme yok. Başlamadan `git fetch --all && git merge origin/main`. Push iki remote.

## Devir 6 Ara 21:00 (rsproc, Sonnet 5.5 -> yeni rsproc)

Worktree `claudeops-wt-rs-proc`, dal `rs/proc`, iki remote (`origin`, `gitlab`). Planlar `docs/rust-wave3-plan.md`, `docs/rs-periodic.md` (dilim 1-5), `docs/rs-cli.md`.

**Bitenler (sha):**
- Önceki devirden: CLI-1, C0 `d9762050`, C6a `86cc310d` + Python düzeltmesi `a5bfa3b2`, C7 dilim 1 `cedd4552`.
- C7 dilim 2 `122805de`: `cops-periodic::state` (`periodic.db` iş durumu, Python `periodic_state.json`'dan bir kez içe alma).
- C7 dilim 3+4 `7a1d6a2d`: `/api/periodic` GET+POST Rust'ta (Python ile bayt parite, `data/defaults.json` sürüklenme testi, `front_periodic_local` ile açılır) ve iş başına devir mekanizması (çift koşu yok kanıtı, varsayılan kapalı).
- C7 dilim 5 (bu devir notunun işlendiği commit, `git log -1`): `orphan_watch` Rust yürütücüsü (`orphan.rs`, `exec.rs`, `notify.rs`), copsd 60 sn zamanlayıcı (`front_periodic_exec`), `cops-rs periodic handover|handback|owners|rust-run`. Kapı: `cops-periodic`, `cops-ep-periodic`, `copsd`, `cops-cli` tam testleri (py_parity dahil) YEŞİL, clippy `-D warnings` temiz.
- Hiçbiri canlıda değil, hiçbir iş devredilmedi.

**Sıradaki iş:** (1) dörtlünün kalanı için Rust yürütücüsü: `host_probe`, `model_watch`, `usage_refresh` (her biri `exec::READY`'ye eklenir, Python işi `periodic.py` `run_*` ile parite; `tick` zaten READY'ye bakar). (2) `periodic list` Rust'ta (`defaults.json` hazır). (3) `stuck` ayrı iş. (4) git yazanlar (`chat_backup`, `memory_prv`) ve en son `disk_clean`. (5) GET `running_since` farkı (Python `_RUNNING` Rust'tan görünmez) canlıya almada elle denenecek.

**cops'un ana TODO.md'ye ekleyeceği maddeler (iz yazmaz):**
- copsdev: rs/proc son sha'yı birleştir (C7 dilim 2-5). Anahtarlar KAPALI: `front_periodic_local` (`/api/periodic`), `front_periodic_exec` (Rust zamanlayıcı). Canlıya alma sırası: önce `front_periodic_local` + GET'te `running_since` farkına elle bak; sonra `front_periodic_exec` + copsd restart; en son `cops periodic handover orphan_watch` (geri alma `handback`).
- rsproc: host_probe/model_watch/usage_refresh yürütücüleri; `periodic list`; `stuck`.

**Yasaklar:** canlı durum dizinine/filoya dokunma (testler yalıtık dizin; `run_job_with(sock_dir)` gerçek `/tmp/tmux-<uid>`a dokunmasın); token/ntfy topic argv'ye girmez; hiçbir süreç öldürülmez (yalnız kendi `cops-usage-*` tmux sunucusu); Python'a özellik yazma (yalnız `fix`); yürütücüsü olmayan iş devredilmez; ana `TODO.md`/`TOBEDECIDED.md`'ye YAZMA (izin penceresi kilitliyor): maddeleri raporda ver; yıkıcı komutlar (`kill/close/rc/handover/guard/winact`) CLI-5, C2/C5 canlı olmadan başlama; Fable cila yok; commit'e `Claude-Session` satırı YAZILMAZ; `docs/rust-*.md` (-prv) public repoya add edilmez (açık yol).

**Kapı/derleme:** `cd rust; export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TARGET_DIR=$HOME/.cargo-target/rs-proc`. `cargo fmt --all`, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo test --no-fail-fast -p cops-periodic -p cops-ep-periodic -p copsd -p cops-cli` (~5 dk; tek seferde tek derleme). İş bitince `rm -rf ~/.cargo-target/rs-proc` (silmeden önce `/proc/*/environ` `CARGO_TARGET_DIR` bak). Disk %92-93. Başlamadan `git fetch --all && git merge origin/main`. Push iki remote.

## Devir notu 7 Ara (rsproc) — C7 dilim 6 `563c4358`
Bitti: `model_watch` + `host_probe` Rust yürütücüleri (`exec::Hooks`, bağlar `copsd/src/periodic_hooks.rs`), `periodic list` Rust'ta (bayt parite), READY = orphan_watch, model_watch, host_probe. Kapı: clippy `-D warnings` + cops-periodic/cops-ep-periodic/cops-cli/copsd tam testleri YEŞİL. Canlıda DEĞİL, anahtarlar kapalı. Ayrıntı `docs/rs-periodic.md` dilim 6.
Sıradaki: `usage_refresh` (U1 usage_state, U2 oturumsuz alt süreç, U3 TUI, U4 api_balance; plan dilim 6 sonunda), `stuck`, git yazanlar, en son `disk_clean`. Canlıya alırken `cops-rs periodic rust-run` CLI'dan bağsız çalışmaz (bağlar copsd'de): devri copsd üzerinden dene, ilk koşuyu `model_catalog.json`/`host_probe.json` farkıyla doğrula.

## Devir 6 Ara 23:50 (rsproc) — sahip "ilerletme dursun" (kota %96)
Süren iş yok. Worktree `claudeops-wt-rs-proc`, dal `rs/proc`, iki remote. Kod ucu `e39e1be7` (bu not ayrı commit).

**Bitenler:** C7 dilim 6 `563c4358` (`model_watch`, `host_probe` yürütücüleri + copsd bağları `periodic_hooks.rs`, `periodic list` Rust'ta); dilim 7 U1 `eddd8ae8` (`usage_state`), U2 `5ca8c5d2` (`usage_fresh`), U4 `e39e1be7` (`api_balance`). Hepsi canlıda DEĞİL, anahtarlar KAPALI, hiçbir iş devredilmedi. READY = `orphan_watch`, `model_watch`, `host_probe`. Son kapı: `cops-periodic` clippy `-D warnings` + tüm testler yeşil; `cops-cli`/`copsd` tam testleri dilim 6'da yeşildi, sonrasında o crate'ler değişmedi.

**Sıradaki:** (1) U3 TUI yolu (Python `_usage_fresh_tui`/`_usage_fresh_tui_run`/`usage_tui_sweep`; `cops-tmux`, güven diyaloğu, 30 dk TTL; YALNIZ yalıtık sahte CLI ve kendi tmux soketiyle dene). (2) Orkestratör (`_usage_all` + `usage_refresh` + `auth_backoff`), `Hooks` bağı copsd'de (`usage_fresh::Reader` için `cops-providers` + `cops-tmux::strip_ansi`; maliyet durumu `ucli_cost` karşılığı), sonra `usage_refresh` READY'ye. `CurlNet` gerçek ağda DENENMEDİ. (3) `stuck`. (4) git yazanlar, en son `disk_clean`. Ayrıntı `docs/rs-periodic.md`.

**8 Ara, U3 yazıldı (commit edilmedi):** yukarıdaki (1) bitti: `cops-periodic::usage_tui`, canlıda DEĞİL, copsd'ye bağlanmadı, anahtar açılmadı. Sıradaki (2) orkestratör + copsd bağı; bağdan önce `docs/rs-periodic.md` U3 "Açık" maddesine (tanınmayan `❯` menüsü) bak.

**8 Ara, orkestratör + copsd bağı yazıldı (commit edilmedi):** yukarıdaki (2) bitti; `usage_refresh` `READY`de. Canlıda DEĞİL, anahtar açılmadı, devredilmedi. Devirden önceki koşullar `docs/rs-periodic.md` "orkestratör + copsd bağı". Sıradaki (3) `stuck`, (4) git yazanlar, en son `disk_clean`.

**Dikkat:** `origin/main` `docs/rust-*.md` dosyalarını izliyor; bu worktree'deki aynı adlı izlenmeyen kopyalar `git merge origin/main`i durduruyor (dokunulmadı, `main` merge edilmedi). Kopyaların `main`de izlenmesinin bilerek olup olmadığına cops bakmalı.

**Yasaklar/kapı:** "Devir 6 Ara 21:00" bölümündeki gibi. Derleme hedefi `~/.cargo-target/rs-proc` silindi.

## `stuck` listelemesi (8 Ara; commit edilmedi)

`cops-rs stuck [--no-cpu] [--base AD]` Rust'ta; ayrıntı `docs/rs-cli.md` CLI-1 tablosu. Kurtarma (`--recover`, öldürme + yeniden açma) Python'da kalır ve C2/C5 canlı olmadan taşınmaz. `cops-providers` `last_message_role` claude'da artık dosya sonundan okur (256 KiB, gerekirse dört katı). `cops-rs` canlıya kurulmadı.

**Python'da görülen (düzeltilmedi, iki taraf aynı):** claude transkriptinin son satırı yarım JSON ise satır yok sayılır, önceki `user` yüzünden oturum takılı listelenir (`_parse_row` yalnız bozuk bayt ve nesne olmayan JSON için "bilinmiyor" der); `--recover` bu oturumu öldürüp açar.

## Devir notu 12 Ara (rsproc, dalga 3 yeniden) — C7 tamam + CLI-4/CLI-2 A-C
Dal `rs/proc`, kod ucu `81691783`, iki remote'ta; hiçbiri canlıda DEĞİL, anahtar açılmadı, devir yapılmadı. Birleştirme/anahtar/canlıya alma copsdev'de.

**Bitenler (commit):** C7 dilim 8 `memory_prv` (b60d1629), 9a `chat_backup` saf çekirdek (e52d0c4f), 9b yazan kısım (33f70fd2), 10 `disk_clean` (acbf80c6), 11 copsd bağları + READY 6 (754212a2), 12 `chat_dump.stage_dumps` (c0b5256b). CLI-4: `memory-backup` (29f0be71), `cleanup-backups` dry-run (73ff14df). CLI: `label` salt okur (2f757705). CLI-2 envanteri (e445feb2), dilim A `steward questions|ideas|log|persona|dry-report` (48737cc9), B `list|projects|cards|quota status` (e697c235), C `periodic add|set|rm` (81691783).

**Dersler:** (1) enum/struct değişince onu kullanan TÜM crate'leri derlet: dilim 11'in `ExecError::Unsupported`'ı `cops-cli`'yi kırdı, 754212a2 ve c0b5256b'de cops-cli derlenmiyordu (29f0be71'de düzeldi). (2) `cops-cli` artık `cops-steward-core`'a bağlı: serde_json `preserve_order` açılır; `copsd`'yi `cops-cli` ile aynı cargo komutunda derleme. (3) Alt ajan "tam test yeşil" derse son düzeltmeden sonra kendin yeniden koş. (4) Hedef `~/.cargo-target/rs-proc` her commit'ten sonra `cargo clean` (disk %94).

**Sıradaki:**
1. `chat_backup` READY'ye girmek için kalan uzak/ağ adımları: `raw_to_remote` (rclone), `ingest_remote_archives`/`prune_remote_archives`, `remote_pull`, `upload_files` (Hooks arkasında Unsupported); ya da `raw_remote`/tgz varken devri reddeden ön denetim. Canlıdan önce `memory_prv` dry-run'ı Python `render_prv` ile, `disk_clean` `cargo_sweep=dry` günlüğünü Python ile, `stage_dumps`'ı gerçek ev üzerinde kopya stage'de yan yana karşılaştır.
2. CLI-2 dilim E: `steward brain status` (süreç taraması, sahte `/proc` kalıbı `tests/stuck.rs`), `status` (en büyük), `summary` (yalnız yazmayan kol; `orphan_summary`), `exclude-check` (git alt süreci). `-s SID` çoklu değnekçi (`resolve_sid`) henüz yok.
3. CLI-2 dilim D (ERTELENDİ, bilerek): `ucli-push` + `steward cards --refresh` + ortak loopback HTTP istemcisi. Gerekçe: seyrek kullanılan, token'la uzağa ikili gönderen araç; `ucli_client.resolve_binary` (ayar+env+PATH+kardeş build) da taşınmalı; kazanç düşük, risk orta. İstemci yazılırsa `cops_proxy::upstream_guard` üzerinden, token yalnız `web.token` dosyasından (argv/ortam/günlük/hata metnine girmez), sahte loopback sunucusuyla test.
4. CLI-5/6 (yıkıcı, tmux, `watch`) C2/C5 canlı ve temiz olmadan başlama.

## Devir notu 12 Ara akşam (rsproc) — CLI-2 dilim E1 `1c505571`
Dal `rs/proc` ucu `1c505571` (bu not ayrı commit), iki remote'ta; canlıda DEĞİL. Süren alt ajan/arka plan işim YOK.

**Bu turda biten:** CLI-2 E1 `steward brain [status]` + `summary [--date --lang]` (1c505571). Önceki: A `48737cc9`, B `e697c235`, C `81691783`, envanter `e445feb2`, devir notu `6a336efe`.

**Dersler:** (1) Alt ajan "tam test yeşil" derse KENDİN tam koş ve çıktıyı DOSYAYA yaz (`> log; grep`); `| grep | head` filtresi sonucu keser/yanıltır (E1'de ilk koşuda 3 non-ok satır görüldü, ikinci tam koşuda 251 geçti 0 başarısız: flaky/yük, nedeni yakalanamadı). (2) Aynı raporu tekrar tekrar gönderen ajan: `TaskStop` ile kapat (işi bitmiş, kendi arka plan işini bekliyor). (3) Tam `cargo test -p cops-cli` ~15 dk (steward_read 140-190 sn, label ~230 sn): arka planda koş. (4) Her commit sonrası `cargo clean` (rs-proc).

**Sıradaki (öncelik sırası):**
1. CLI-2 E2: `steward status` (en büyük; `ucli_freshness`/`uzakgoz_freshness` git alt süreci, uzak sağlık satırı `GET /api/steward/state`: ağ gerekir, ortak HTTP istemcisi D ile birlikte düşün), `exclude-check` (git alt süreci), `-s SID` (`resolve_sid` metinleri).
2. `chat_backup`'ın READY'ye girmesi: `raw_to_remote` (rclone), `ingest_remote_archives`/`prune_remote_archives`, `remote_pull`, `upload_files` ya da `raw_remote`/tgz varken devri reddeden ön denetim.
3. CLI-2 D (ertelendi, gerekçe yukarıda): `ucli-push`, `cards --refresh`, loopback HTTP istemcisi (`cops_proxy::upstream_guard`).
4. Canlıya almadan önce copsdev: `memory_prv` dry-run vs Python `render_prv`; `disk_clean` `cargo_sweep=dry` günlüğü vs Python; `stage_dumps` gerçek ev kopya stage'de yan yana.
5. CLI-5/6 (yıkıcı/tmux/`watch`): C2/C5 canlı ve temiz olmadan başlama.

## Devir notu 12 Ara gece (rsproc) — C7 dilim 13-15 + CLI-2 E2a
Dal `rs/proc`, iki remote'ta; canlıda DEĞİL, anahtar/READY değişmedi. Süren alt ajan/arka plan işim YOK.

**Biten:** `55596f1c` `raw_to_remote`+`upload_files` (rclone, `LocalDump::with_rclone`) + tgz budama; `fb0ecdaf` `ingest_remote_archives` (`chat_ingest.rs`, yeni bağımlılık `tar`+`flate2`, ara dizinler 0700 bilinçli sıkı sapma); `542016d6` `chat_remote.pull` mantığı (`chat_pull.rs`, 14 senaryo parite, `LocalDump::with_transport`); CLI-2 E2a `steward exclude-check` (`steward_cmd_e2.rs`, Python ile bayt parite, 6 senaryo).

**Sıradaki:**
1. `chat_backup` READY için tek eksik: GERÇEK panel HTTP aktarımı (`PanelTransport`: `/api/term/input`, `/api/term/output`, `/api/files/list|download`), CLI-2 D ile ortak loopback istemcisi (`cops_proxy::upstream_guard`, token yalnız dosyadan). Sonra `exec.rs` `ChatHooks::system`a `with_rclone/with_transport/with_claudeops_dir` bağla ve READY'ye al.
2. CLI-2 E2b: `steward status` (git alt süreci `ucli_freshness`/`uzakgoz_freshness`, uzak sağlık satırı HTTP), `-s SID` (`resolve_sid`).
3. Canlıdan önce copsdev: `memory_prv`/`disk_clean`/`stage_dumps` yan yana karşılaştırma (önceki nottaki gibi).
Dersler: `cargo fmt` repoyu toptan yeniden biçimler, kullanma; `pgrep -f` bekleme döngüsü kendini eşler.

## Devir notu 13 Ara (rsproc) — CLI-2 D + chat_backup fabrikası + E2b
Dal `rs/proc`, iki remote'ta; canlıda DEĞİL. Süren alt ajan/arka plan işim YOK.
**Biten:** `911b18d5` `cops-loopback` (senkron loopback HTTP istemcisi, `upstream_guard`, token dosyadan Bearer; `PanelTransport`); `07908ea0` copsd `chat_hooks` (LocalDump + rclone + panel aktarımı, adres `127.0.0.1:8765`, `web.token`); E2b `steward status` (`steward_cmd_e3.rs`, 13 senaryo parite; uzak proje varsa komut Python'a; freshness Rust'ta).
**Sıradaki:** (1) `-s SID` (`resolve_sid`) tüm salt okur komutlarda; (2) `chat_backup` READY kararı copsdev'de (gerçek panelle elle deneme gerekir: `PanelTransport` yalnız sahte sunucuda sınandı; `PANEL_ADDR` sabit 8765, ön sunucu kapalıyken Python orada); (3) `ucli-push`, `cards --refresh` (cops-loopback ile yazılabilir); (4) status'ta uzak proje yolu (uzak sağlık satırı `GET /api/steward/state`, istemci hazır).

## Devir notu 13 Ara gece-2 (rsproc) — `-s SID` + status uzak yol
`-s/--steward SID`, `--steward SID`, `--steward=SID` (yalnız komutun ÖNÜNDE) tüm salt okur steward komutlarında Rust'ta (`steward_cmd::parse_sid/run_sid`); kimlik ayarda yoksa/geçersizse/`COPS_STEWARD` doluysa Python. `status` uzak projede panele `GET /api/steward/state` (cops-loopback, Bearer, `status --port N`); belirsiz yanıt Python gibi "bilinmiyor". Testler `steward_sid` (6), `steward_remote` (8, sahte 127.0.0.1 sunucu).
Bilinen kırılganlık: `steward_read::identity_env_and_help_are_delegated` göreli süre kovası (1dk/2dk) dakika sınırında yük altında bir kez düştü, yeniden koşuda geçti (fixture yaşı sınıra yakın; ileride kova ortasına çek).
**Sıradaki:** `ucli-push`, `cards --refresh` (cops-loopback ile); `chat_backup` READY kararı (copsdev, gerçek panelle elle deneme); `steward -s iso` komutsuz biçim; CLI-5/6 yalnız C2/C5 canlı ve temizse.

## Devir notu 13 Ara gece-3 (rsproc) — `cards --refresh`, `ucli-push`, komutsuz `-s`
Dal `rs/proc`, iki remote'ta; canlıda DEĞİL; süren alt ajan/arka plan işim YOK.
**Biten:** `panel_api.rs` (Python `mcp_queue._api` karşılığı), `steward_cmd_cards.rs` (`cards [NAME] --refresh [--port N]`), `ucli_push_cmd.rs` (`ucli-push`: ikili çözümü `--binary`/ayar/`UCLI_BIN`/`<repo>/bin/ucli`/PATH/kardeş build, sha256 + upload/download doğrulaması), `cops-loopback` `Client::request_with` (ikili gövde), komutsuz `-s SID` -> `status`. Hepsi sahte 127.0.0.1 sunucuyla Python parite.
**Açık noktalar:** istek gittikten sonra belirsiz hata olursa Rust Python'a devreder, Python isteği yeniden gönderir (`ucli-push`ta `overwrite=0` farkı yaratabilir; `ucli_push_cmd.rs` başlığında belgeli). Gövde/ikili belleğe okunur (akış yok). Komutsuz `steward` (kimliksiz) Python'da kaldı. Bir alt ajan paylaşımlı `~/.cargo-target/debug` altına yanlışlıkla derleme bıraktı: sahibi bakıp silsin (ben dokunmadım).
**Sıradaki:** `chat_backup` READY kararı (copsdev, gerçek panelle elle deneme); `steward_read` göreli süre fixture'ını kova ortasına çek; CLI-5/6 yalnız C2/C5 canlı ve temizse.

## Devir notu 13 Ara gece-4 (rsproc) — CLI A sınıfı doğrulaması
`docs/rust-cli-inventory.md` §2'deki A sınıfı (`config`, `cache`, `usage`, `ucli-cost`, `routing show`, `db status|export`, `stuck`) Rust'ta ZATEN VAR (CLI-1: `9bbd5ab9`, `e1bf0e19`, `ee1224f2`, `2ea59fd1`, `36f9580e`, `d583668a`); envanter tablosu bayat ("Sınıf A" satırları "Rust'ta" olmalı). Yeniden doğrulandı (13 Ara, `origin/main` üstünde): `cargo test -p cops-cli --test cli1_parity --test usage_bin` 7/7 yeşil (yalıtık HOME/CLAUDEOPS_DIR). Kalan A sınıfı: `routing sync` (gerçek `~/.codex/AGENTS.md` + `~/.gemini/GEMINI.md` yazar; symlink/`.bak-routing`/kırık bağlantı kenarları var, sahibe görünür yazma: ayrı dilim, bilerek yapılmadı), `db import|materialize|migrate-to-pg` (B). Yeni kod yazılmadı.

## Devir notu 13 Ara gece-5 (rsproc) — label yazan kipler
`4fb26e06` `label NAME +x -y`, `label defs add|rm` Rust'ta (`label_write_cmd.rs`; yazım `cops-ep-registry::labels::api_action` ile AYNI kod, panele istek yok, yerel `labels.json`). `tests/label_write.rs` 4 test (Python ile stdout/çıkış kodu/dosya baytı eşit, 7 bozuk/tuhaf tohum, 24 etiket sınırı, 300 karakter desc). `lib.rs`te `Simple::LabelWrite` + label kolunda ikinci `parse`; `Cargo.toml`a `cops-ep-registry` bağımlılığı. `tests/label.rs` eski "yazma devredilir" testi yalnız bilinmeyen biçimlere indirildi. Kapı: cops-cli lib 145/145, clippy `-D warnings` temiz, label testleri yeşil.
**CLI-2 kalan B sınıfı:** `periodic run [--apply]` BİLEREK Python'da (iş koşturur: `disk_clean` siler, `chat_backup` git push, özel `command` işleri kabuk çalıştırır; Rust karşılığı `periodic rust-run` devirli işler için ayrı), `routing sync` (sahip kararı: Python'da kalsın), `steward` alt komutları rstmux'ta. `periodic add|set|rm` ve `ucli-push`, `cards --refresh` zaten Rust'ta.

## Devir notu 14 Ara (rsproc) — `steward summary --save`
`steward summary [--date D] [--lang L] [--save]` Rust'ta (`steward_cmd_e::save_daily`: `steward/[stewards/<sid>/]daily/<tarih>.md`, `cops_state::fsutil::atomic_write_text` mode=None, çıktı sonuna `\n→ yol\n`). Yazım düşerse (ör. `daily` düz dosya) Python'a devir. `tests/steward_e.rs` `summary_save_parity` (4 argv sırası, üstüne yazma izin/bayt, `-s iso`; dosya baytı Python ile eşit) + `summary_save_unwritable_delegates`. Kapı: cops-cli lib 147/147, steward_e 18/18, clippy `-D warnings` temiz, rustfmt.
**CLI-2 kalan B:** `periodic run` (bilerek Python), `routing sync` (sahip kararı Python), `db import|materialize|migrate-to-pg`, `quota check|mode|limit|...` (yazan), `steward answer|set|config|directive|up|off` (rstmux). Sıradaki aday: `steward quota mode|limit` ayar yazanları (önce Python davranış envanteri).

## Devir notu 14 Ara (rsproc) — `steward quota mode|limit|shutdown|final|poll|budget|day`
Rust'ta (`steward_cmd_quota.rs`): yama `cops_ep_settings::merge::apply` (POST /api/settings ile AYNI birleştirme) ile `settings.json`a yazılır, ardından `✓ kaydedildi ...` + `quota status` metni. Yalnız basit sayı (`\d{1,6}(\.\d{1,6})?`), geçerli mod/gün; son eşik %95 üstünde açma (onay), `--confirm`, geçersiz biçim, `check`, bozuk settings.json Python'a. `tests/steward_quota_write.rs`: 4 tohum x 2 kota belgesi x 11 argv Python ile stdout/çıkış kodu/settings.json baytı eşit; devir testi yazmadığını doğrular. Geçici durum dizini; gerçek bekçi ayarına dokunulmadı. Eski `summary --save`/`quota mode off` devir testleri güncellendi (`steward_read`, `steward_list`). Not: `steward_list::quota_status` yük altında bir kez düştü, tek başına geçti.
**Sıradaki:** `steward answer|set|config` (sahip cevabı yazımı; önce Python davranış envanteri).

## Devir notu 14 Ara (rsproc) — `steward config` Rust'ta; `set`/`answer` envanteri; quota_status dalgalanması
**`steward [-s SID] config KEY [VALUE]`** (`steward_cmd_config.rs`): okuma kipi tüm kimliklerde; yazma kipi YALNIZ `default` (`{"steward":{KEY:VALUE}}`, `merge::apply`, ardından `config` denetim olayı: source/caller(COPS_NAME)/cwd/ppid/key/old/value). Kimlikli yazım ve makine anahtarı uyarısı: uyarı Rust'ta, yazım Python'da (`stewards` bloğu merge'de Pass). Doğrulama metinleri (mode/ask_gate/summary_hour/bilinmeyen alan) Rust'ta. Python `repr`ine güvenilemeyen değerler yazmadan ÖNCE Python'a: ASCII-dışı/denetim karakterli dize, sınır dışı kesir, `-` ile başlayan argüman, sayı alanına sayı-olmayan değer. `tests/steward_config_cmd.rs`: 3 tohum x 21 argv (stdout/çıkış/settings.json baytı/günlük satırı eşit; cwd maskeli) + devir.
**quota_status dalgalanması (KÖK NEDEN):** `quota status` çıktısındaki `(N dk önce)` şimdiki zamana bağlı; Python ve Rust (ve Python'suz üçüncü) koşular arasında saniyeler geçer, dakika sınırı aşılınca N 1 artar. `at` yok/0 iken N = epoch/60 olduğundan sınıra düşme olasılığı koşu aralığı/60 sn (yükte yüksek). Sabitleme: `tests/steward_list.rs` `same_time_tolerant` (N için |fark| <= 1, kalan metin bayt eşit). Kod hatası DEĞİL.
**Envanter (taşınmadı):**
- `steward set NAME [--phase --kind --goal --priority --cadence --note --append-note --model --effort --only-task --host --force]`: yerel kol `sw.upsert_project` (kimlik-sahiplik kilidi, `ownership_index`, ad doğrulama, `projects.json` db/dosya, `project_set` günlüğü, `dataclasses.asdict` JSON çıktısı, roster uyarısı); `--host` kolu panele `POST /api/steward/project` (ağ). `cops_steward_core::store::upsert_project` var; eksik: roster okuma + asdict çıktı sırası + sahiplik kilidi paritesi. Sıradaki dilim bu olmalı (yerel kol önce, `--host`/`--append-note` Python'da).
- `steward answer ID "metin" [--force --as-owner --on-behalf]`: `answer_question` (kilit, `is_defer_answer` 24 sa erteleme, `resolve_answer`, `_mask_credentials`, `ON_BEHALF_PREFIX`, ek metin yeni soru) + `log_event` + `qa_log.append_qa` (PROJE dizinine yazar) + panele `POST /api/steward/answer persist_only` (TBD dosyasına yazım + git commit; panel yoksa süreç içi `_persist_if_due`) + `_in_claude_session` (`/proc` ata zinciri taraması: cops=on-behalf / owner_cli ayrımı). Sahibe görünür cevap kaydı olduğundan ve git/TBD yan etkisi C5'e bağlı parçalara dayandığından BİLEREK Python'da; Rust'a ancak `persist` parçası (rsstew `preserve_undelivered_answer`) CLI'dan çağrılabilir olunca.

## Devir notu 15 Ara (rsproc) — `steward [-s SID] set NAME ...` yerel kol Rust'ta
`steward_cmd_set.rs`: mevcut projenin alan güncellemesi (`--phase --kind --goal --priority --cadence --note --model --effort --only-task`); `.ownership.lock` + kimlik kilidi altında `projects.json` normalleşerek yeniden yazılır (`post::normalize_project` artık `pub`), `project_set` günlüğü, `indent=2` çıktı + roster/uzak-host notu. Python'a devir: yeni proje (rezerve ad), başka kimlikteki ad, `--host/--force/--append-note/--port`, kısaltılmış/yinelenen seçenek, `-` ile başlayan değer, geçersiz faz/tür/`on|off`/sayı, reviewer kimlik, `paused|done -> planned|planning` (etiket temizliği), `state.json` `no_work_paused` kaydı olan ad + faz değişimi. `tests/steward_set_cmd.rs`: 14 yazım argv'si Python ile stdout/çıkış/`projects.json`/günlük eşit (`updated_at` maskeli) + 12 devir (yazmadığı doğrulanır).
**Sıradaki:** `steward answer` BİLEREK Python'da; `config` kimlikli (`stewards.<sid>`) yazım; yeni proje oluşturma (`set` rezerve ad + `ownership_index`).

## Devir notu 15 Ara (rsproc) — kimlikli `steward -s SID config KEY VALUE` yazımı
`cops-ep-settings::merge`: `stewards` artık Rust'ta İKİ SEVİYELİ birleştirilir (Python `_save_settings_locked` ile aynı: dict olmayan blok silmez, `{sid: null}` kimliği siler, geçersiz kimlik `valid_custom_id` atlanır, boş değer alanı kaldırır, liste/bool dönüşümü; `str(dict)` ve kesirli sayı Python'a). `parity.rs` Python kehanetli 5 yeni vaka. CLI `steward_cmd_config`: kimlik yazımı `{"stewards":{SID:{KEY:V}}}` yamasıyla Rust'ta (`tests/steward_config_cmd.rs` kimlikli yazım vakaları eşit).

## Devir notu 15 Ara (rsproc) — `steward set` yeni proje oluşturma Rust'ta
`steward_cmd_set.rs`: yeni ad `.ownership.lock` + kimlik kilidi altında kaydedilir (`created_at = now`, öteki alanlar `normalize_project` varsayılanı). Rezerve ad denetimi `identity::reserved_reason` + elle kurulan indeks (her kimliğin `brain_name_for` adı: diskteki + ayardaki kimlikler, `degnekci`; `services.json` `match`): rezerve ya da başka kimlikte olan ad HATA metni için Python'a devredilir. `steward_cmd_config.rs` clippy düzeltmesi (davranış aynı). `tests/steward_set_cmd.rs` yeni proje vakaları + rezerve (brain öneki/uzantısı, exact/önek servis) devir vakaları.
**Sıradaki:** `steward answer` BİLEREK Python'da (`preserve_undelivered_answer` CLI'dan çağrılabilir olunca); `--host`/`--append-note` kolları; rsproc'a ait başka açık kalem yok.

## Devir notu 15 Ara (rsproc) — `steward [-s SID] drop NAME` Rust'ta; tam cops-cli testi
Tam `cargo test -p cops-cli --no-fail-fast` YEŞİL (tek koşu 3000 sn zaman aşımına `steward_sid`de takıldı; kalan 5 dosya ayrı koşuldu, hepsi ok). Tuzak: bekleme döngüsünde `pgrep -x cargo` BAŞKA oturumların cargo'sunu yakalar, kendi PID'ini izle.
`steward_cmd_set::drop_project` (Python `cmd_drop` -> `remove_project`): sahiplik + kimlik kilidi, kalan kayıtlar normalleşir, `project_remove` günlüğü (source=cli), kayıt yoksa Python hata metni (çıkış 1). `tests/steward_set_cmd.rs::drop_parity`. Seçim gerekçesi (rust-cli-inventory): yazan ama yıkıcı olmayan, başka iz üstlenmemiş, `set`in yazım altyapısını yeniden kullanır. Sıradaki aday: `steward import` (roster -> upsert, rezerve ad atlama), `steward owned set|clear` (rsstew ile çakışma riski: önce sor).

## Devir notu 15 Ara (rsproc) — `steward [-s SID] import [--phase P] [--cadence N]` Rust'ta
`steward_cmd_import.rs`: roster girdilerinden kayıtta olmayan geçerli adlar tek `.ownership.lock` + kimlik kilidi altında toplu eklenir (`created_at/updated_at = now`, faz/cadence), başka kimlikte olan ya da rezerve ad atlanır ve sayılır (`steward_cmd_set::reserved` ortak). Python'a devir: reviewer kimlik, yinelenen roster adı, nesne olmayan kayıt, `no_work_paused` kaydı olan yeni ad, bozuk belge/roster, `-`/6 haneden uzun/yinelenen/kısaltılmış seçenek. `tests/steward_set_cmd.rs::import_parity` (4 yazım + 6 devir). Tuzak: rustfmt dispatch satırını bölünce `replace` ile eklenen kol sessizce eklenmeyebilir; testte "devredilmeliydi" yerine boş stdout görürsen önce kolun varlığına bak.

## Devir notu 15 Ara (rsproc) — `steward [-s SID] owned [show|set|clear]` Rust'ta
`steward_cmd_owned.rs`: `state.json` `owned` göster/yaz (kimlik kilidi altında; `owned_override` Json üzerinde yeniden yazıldı, `manual_block` en çok 50, `manual_adopted` geri alma, `clear` "" yazar, `owned` günlük olayı). Python'a devir: eksik/boş/`-` argüman, şekilsiz `owned` (sözlük değil, değer dize değil), bozuk belge, kimlik dizini yok. Sahip kararı: bu komut rsproc'ta (rsstew almıyor). `tests/steward_set_cmd.rs::owned_parity` (3 durum x 11 argv; stdout/state.json/günlük eşit) + `owned_delegated`. `files()` artık `state.json`u da karşılaştırır.
**Kalan CLI-2 B:** `steward answer` (bilerek Python), `--host`/`--append-note` kolları; ask/idea/directive/on/off/up API istemcileri (C sınıfı, rstmux/rsstew bağımlı).

## Devir notu 15 Ara (rsproc) — `steward set` tamamlandı: `--append-note`, `--host/--force/--port`
`steward_cmd_set.rs`: `--append-note` yerel kolda Rust'ta (`merge_note`: `rstrip`/`strip` = Python `isspace` kümesi; boş değer yok sayılır; `--note` ile ya da `--host` ile birlikte Python'un hata metni, çıkış 1). `--host H [--force] [--port N]`: panele `POST /api/steward/project` (gövde alan sırası Python'la aynı, `steward` kimlik alanı sona, `only_task` "on"/"off" dizesi; yanıt `project` indent=2 + `uyarı:`; `ok:false` -> `hata: <error>`, çıkış 1). ASCII dışı/denetim karakterli gövde Python'a (`json.dumps` `ensure_ascii`). `tests/steward_set_host.rs` (sahte panel; stdout/çıkış/istek Python ile eşit, Python'suz Rust da), `steward_set_cmd` `--append-note` vakaları.

## Devir notu 15 Ara (rsproc) — `steward idea`, `steward on|off`; ask/directive/up ATLANDI
**API istemcileri kararı (cops 15 Ara):** `origin/main`de Rust sunucu ucu YOK: `/api/steward/ask`, `/api/steward/directive`, `/api/steward/brain` (rsstew/rstmux henüz eklemedi; yalnız `/api/steward/idea` ucu main'de) -> `ask`, `directive`, `up` BİLEREK Python'da. İkisi de gerçek bir API istemcisi değil, yerel yazıcı olduğundan alındı:
- `steward [-s SID] idea "metin"` (`steward_cmd_idea.rs`): `ideas.json`a ekler (`lists::ideas_records` yeni `pub`, `posthook::clock_now` yeni `pub`), `idea` günlüğü (id, source=cli), `✓ <id>`; boş/`-` ile başlayan metin Python'a. `steward_set_cmd::idea_parity` (kimlik maskeli).
- `steward [-s SID] on|off` (`steward_cmd_toggle.rs`): `enabled` yazar (`merge::apply`), `enable|disable` denetim olayı, `on` iken mod açıklaması; `off --all` Python'da. `steward_config_cmd::toggle_parity`.
**Sıradaki:** main'e `ask/directive/brain` Rust uçları gelince istemci kolları (panel_api::call hazır); `steward answer` bilerek Python'da.

## Devir notu 15 Ara (rsproc) — `db status --drift`, `db materialize [AD...] [--apply]`; `steward answer` yeniden değerlendirme
`db status --drift` ve `db materialize` Rust'ta (`db_cmd.rs`; `run` artık `(metin, çıkış kodu)` döner). Belge adı yalnız `[A-Za-z0-9._/-]`, `..`/boş/`.` bileşeni ve baştaki `-`/`/` yok; sembolik bağlı yol, NaN/Infinity içeren dosya, UTF-8 olmayan içerik/yol Python'a. argparse `nargs="*"` tuhaflığı: `--apply` yalnız başta ya da sonda. `tests/db_drift.rs`: iki yalıtık kum havuzu (Python/Rust aynı tohum), stdout+çıkış kodu+yazılan `.json` baytları eşit. `import`/`migrate-to-pg` Python'da.
**`steward answer` yeniden değerlendirme:** `qa_log.append_qa` rs/stew `6a9fe46a`da, ama engel o değil: panel yoksa `_persist_if_due` Python içi yedek yolu cevap yazıldıktan SONRA koşar; Rust yazıp panel düşerse Python'a devredemez (cevap zaten yazılı, "zaten cevaplanmış" der). Ayrıca `extra_texts` yeni soru üretimi (rastgele kimlik + `_unique_question_key`), `ASK_SOURCE` kolu (`apply_review_where_answer`), uzak kimlik `discover_steward_ids`. Engelsiz dilim yok; birleşme + `preserve_undelivered_answer` CLI'dan çağrılabilir olunca. Python'da kalır.

## Devir notu 15 Ara (rsproc) — `steward panic [on|off|status] [--reason R]`
Rust'ta (`steward_cmd_panic.rs`): `steward/PANIC` (default kök) doğrudan yazılır/silinir, panel gerekmez; içerik `<yerel damga> <neden|cli>\n`. `--reason=R`, birden çok eylem, `-` ile başlayan neden, bilinmeyen `-s` kimliği ve yazma hatası Python'a. `tests/steward_panic.rs`: 11 adımlı dizi Python ile stdout/çıkış kodu/dosya içeriği eşit + devir testi. Kapı: cops-cli lib 154, steward_read/list/argparse_parity yeşil, clippy temiz.
**Sıradaki aday:** API istemcisi `steward ask|stop|shutdown|tick|tour` (`panel_api::call` hazır; sunucu ucu hangi panelde olursa olsun istemci aynı).

## Devir notu 15 Ara (rsproc) — `steward ask|stop|shutdown|tick|tour` istemcileri
Rust'ta (`steward_cmd_panelcli.rs`): panele `POST /api/steward/{ask,stop,shutdown,tick,tour}` (127.0.0.1, token YALNIZ `web.token`). Bu uçlar YAZAR; `panel_api::call_once` yeni: istek HİÇ gitmemişse (`Err`) Python'a devir, GİTTİKTEN sonra belirsiz durum Python'a DEVREDİLMEZ (yinelenen soru/durdurma olurdu), `hata:`/`HTTP`/`bad response` metniyle bildirilir (okuma zaman aşımı Python ile aynı metin; öteki belirsizlikler Rust'a özgü metin, belgeli sapma). Gövde `json.dumps` varsayılanı (ensure_ascii=True) baytına eşit. Nesne olmayan yanıtta Python çöker, Rust `bad response` basar. Python'a devir: `=` biçimi, kısaltma, yinelenen seçenek, `-` ile başlayan değer/metin, geçersiz port, bilinmeyen `-s`. `tests/steward_panelcli.rs` 5 test: Python oracle ile stdout/çıkış kodu/sahte panele giden TEK istek (bayt) eşit; bağlantı reddi + token yok metni eşit. `steward_read` devir listesi güncellendi (`ask` artık Rust'ta → `up`). Not: `identity_env_and_help_are_delegated` yük altında (>4 dk) "1dk/2dk" yaş farkıyla oynak.
**Kalan API istemcileri:** `directive` (idempotent `_did`, yeniden deneme, durum yoklaması), `restart`, `skip`, `handover`, `brain start|stop`, `up`, `review`, `jobs poll/ack`, `service add/rm`, `create/remove/transfer`.

## Devir notu 15 Ara (rsproc) — `steward skip|handover|restart|brain start|stop` istemcileri
`steward_cmd_panelcli.rs`e eklendi (`call_once`, istek gittikten sonra Python'a devir yok): `skip NAME [--reason]`, `handover NAME [--reason]` (gövde `{name, reason|cli}`), `restart NAME [TEXT] [--model --effort --reason --force]`, `brain start|stop` (`{action}`); hepsi `indent=2` JSON basar, çıkış `ok`a göre. `brain` (status) zaten Rust'ta. argparse tuhaflığı: konumsallar (restart NAME TEXT) BİTİŞİK olmalı, araya seçenek girerse Python'a (`scan` `gap`). `tests/steward_panelcli.rs` 6 test (yeni `skip_handover_restart_brain_parity`). Kapı: lib steward_cmd 19, panelcli 6/6, clippy temiz.

## READY FOR HANDOVER (Sal 15 Ara 2026; rsproc → yeni rsproc, rs/proc ÖZET AŞAĞIDA)
- **Biten (iki remote'ta, anahtar KAPALI, canlı yok, Python kehanetli parite):** `fix-answered-by` `96e76598`, `db status --drift` + `db materialize` `90215501`, `steward panic` `5d2a8122`, `ask|stop|shutdown|tick|tour` `6daa7c90`, `skip|handover|restart|brain start|stop` (bu commit). `steward answer` BİLEREK Python (neden: `docs/rs-proc.md` "yeniden değerlendirme"). Tam `cops-cli` testi 15 Ara'da yeşildi (tek oynak: `steward_read::identity_env_and_help_are_delegated` yükte yaş farkı).
- **Yarım kalan: YOK.** Çalışma ağacı temiz, süren alt ajan/arka plan işi yok. `~/.cargo-target/rs-proc` silinecek (aşağıdaki tuzaklar).
- **Sıradaki (rsproc):** (1) `steward directive NAME [TEXT] [--model --effort --reason --did --keep-phase]`: `_api_idempotent` (aynı `_did`, en çok 3 deneme, 60 sn zaman aşımı, yalnız "timed out"/"bad response"/"cannot reach" yeniden denenir, aralarda 3 sn), `status=="queued"` ise `GET /api/steward/directive/status?id=` 60x2 sn yoklama, bitmeyende `unknown_outcome` + `hint`; sahte panel testinde sleep'i kısaltacak bir ortam/enjeksiyon gerek. (2) `steward up` (on + `models.tsv` `# CLOSED` satırlarını geri aç + beyni başlat; `--dry-run`): `models.tsv` yazımı var, önce Python davranış envanteri. (3) `steward review`, `jobs poll/ack`, `service add/rm`, `create/remove/transfer` (envanter yok). (4) `periodic run`, `routing sync`, `db import|migrate-to-pg` BİLEREK Python.
- **Kalıp:** yazan panel ucu = `panel_api::call_once` (istek gittikten sonra devir YOK, Python yinelerdi); salt-okur/zararsız = `call`. Gövde `json.dumps` (ensure_ascii=True) baytına eşit (`ascii_escape`). Parite = `tests/steward_panelcli.rs` kalıbı (Fake panel, Python oracle, aynı TEK istek, Python'suz `COPS_PY=/yok/cops`). Devir testleri `steward_read::identity_env...` listesinde (yeni Rust'a taşınan komut eski devir listesinden çıkarılmalı).
- **Tuzaklar:** `CARGO_TARGET_DIR=~/.cargo-target/rs-proc CARGO_BUILD_JOBS=4`, bitince `rm -rf`; testler `timeout`'lu, ilk derleme >120 sn: `run_in_background` + `until grep DONE` Monitor; `cargo fmt` enum/komut gövdelerini yeniden dizer: sonradan `str.replace` ile yama atarken önce dosyayı oku; sed/clippy `large_enum_variant`; TODO/CLAUDE.md worktree'de ana checkout symlink'i; `-prv`ye yalnız açık yolla add.

## Devir notu 15 Ara (rsproc) — `steward directive` istemcisi
`steward_cmd_panelcli.rs` `PanelCmd::Directive` + `directive_flow` (sleep enjekte edilir): gövde `{name,text,model,effort,reason:"cli",queue:true[,keep_phase:true],_did[,steward]}` (`--reason` Python gibi YOK SAYILIR), 60 sn zaman aşımı, en çok 3 deneme AYNI `_did` ile (3 sn ara; yalnız "timed out"/"bad response from claudeops panel"/"cannot reach claudeops panel" yeniden denenir), bitince `unknown_outcome`+`directive_id`+`hint`. `status=="queued"`+`id` ise `GET /api/steward/directive/status?id=[&steward=SID]` en çok 60x2 sn, `delivered|failed` ya da `ok` yoksa biter. `_did` yoksa `/dev/urandom`dan 12 hex. Devir: yalnız İLK istek hiç gitmediyse; sonraki deneme ön-gönderim sorunları yeniden denenebilir hata sayılır (devir yeni `_did` üretip direktifi YİNELERDİ). Python'a: `--did=x`, kısaltma, yinelenen seçenek, 3 konumsal. Testler `tests/steward_panelcli.rs` (+3: tek istek parite, queued yoklama parite Python oracle ile, retry/unknown_outcome enjekte uykuyla). `steward_read` devir listesi düzeltildi (`brain start|stop` zaten Rust'taydı; yerine `directive` hatalı biçimler). Kalan: `up`, `review`, `jobs poll/ack`, `service add/rm`, `create/remove/transfer`.

## Devir notu 15 Ara (rsproc) — `steward up` istemcisi (Python davranış envanteri)
Python `cmd_up`: (1) `cmd_toggle on` (Rust `steward_cmd_toggle`), (2) `sw.load_projects(sid)` adları SIRALI, her biri için `close.uncomment_models(ad, dry_run)`: `roster.lock` altında `models.tsv` okunur (metin kipi: `\r\n`/`\r` -> `\n`), `splitlines`, her satır `lstrip`; `#` ile başlayıp `rstrip().endswith("# CLOSED")` ve `_first_field(stripped[1:]) == ad` ise (yalnız İLK eşleşme, `status != restored`) satır `stripped[1:].rstrip()[:-8].rstrip("\t ")` olur (baştaki boşluklar `#` sonrası KORUNUR); aktif `ad` satırı `notfound` iken `active` yapar AMA sonradan gelen CLOSED yine açılır (aktif satır CLOSED'dan önceyse bile); yalnız `restored` ve `dry_run` değilse `atomic_write_text("\n".join(out)+"\n")` + `shadow_tsv(force)`; dosya yoksa `notfound`. Her `restored` için `  models.tsv: AD geri açıldı[ (kuru çalıştırma)]`. (3) `--dry-run`/`--no-brain` ise biter (dry-run'da `on` YİNE yazılır); değilse `POST /api/steward/brain {"action":"start"}` (yazan uç: `call_once`), çıktı `json.dumps(res, ensure_ascii=False)` DÜZ (indent yok), çıkış `ok`a göre.
Rust `steward_cmd_up.rs`: aynı akış (`FileLock::roster`, `fsutil::atomic_write_text`, `StateDocs::shadow_tsv(true)`); çıktı sona kadar biriktirilir. Python'a devir hep yazımdan ÖNCE: proje/ayar belgesi okunamaz, `models.tsv` Python `splitlines` ek ayracı (`\x0b \x0c \x1c-\x1e \x85    `) içerir, `=`/kısaltma/yinelenen seçenek/konumsal. Tek artakalan: `on` yazıldıktan sonra beyin isteği HİÇ gitmezse (http_proxy ortamı) devir `on`u yineler (idempotent; denetim olayı iki). `tests/steward_up.rs`: iki yalıtık durum dizini (Python / Rust), stdout+çıkış kodu+`models.tsv` BAYTI+`settings.json`+sahte panele giden istek eşit (12 models.tsv durumu x ok/ok:false x `--no-brain|--dry-run|-s iso`); mutasyonla (ilk-CLOSED kuralı) testin kırıldığı doğrulandı. Kalan: `review`, `jobs poll/ack`, `service add/rm`, `create/remove/transfer`.

## Devir notu 15 Ara (rsproc) — `steward jobs ack`
Python: `find_job(load_jobs, ID, --service)`; yoksa `hata: iş bulunamadı: ID[ (servis S)]` (1); durum `TERMINAL_STATES` (done|failed|cancelled|lost) dışıysa `hata: iş SVC#ID henüz açık (DURUM|?); yalnız bitmiş/...` (1); aksi halde `mark_delivered`: `steward_lock` altında jobs YENİDEN yüklenir (yalnız nesne öğeler), `find_job(id, service or "")` (servis boşsa ilk aynı-id'li iş!), `delivered=true, delivered_at=time.time(), attempts=0`, TÜM liste yeniden yazılır (nesne olmayan öğeler DÜŞER); bulunamazsa yazım yok ama `✓ iş SVC#ID iletildi sayıldı (yerel işaret)` yine basılır. Rust `steward_cmd_jobs::run_ack` aynısı (kilit `<kök>/.lock`, `docs.write` 0600); devir: bozuk/okunamayan belge, `id` yok, alan türü Python biçimlemesinden farklı, büyük tam sayı, kilit. `tests/steward_jobs_ack.rs`: iki yalıtık dizin, stdout+kod+jobs.json (damga maskeli) eşit (16 senaryo). `jobs poll` BİLİNÇLİ Python: varaka'ya token'lı dış HTTP + geri çekilme + olay günlüğü (`jobs kinds` ile aynı gerekçe).

## Devir notu 15 Ara (rsproc) — `steward review` YAZAN alt komutları
`steward_cmd_review.rs`: `review [--port N] pool add|rm|on|off|focus|unfocus P` (`{action: add|remove|enable|disable|focus|unfocus, project}`), `run P [mode/model] [--lens L]` (hedef biçim hatası YEREL: istek yok, çıkış 1), `cancel [P]`, `verify P [--fid F]...`, `exclude|include mod/model`, `approve-all|reject-all [--project P] [--severity S]...`, `approve|reject|undup FID`, `export P [--kind todo|tbd|rtodo|rtbd]`. Hepsi `call_once` ile TEK POST (yinelenmesi koşu/onay/dışa aktarma çoğaltır), çıktı Python f-dizeleriyle (`str(x)`: yok = `None`; `len(x or [])`; `', '.join(x or [])` boşsa `-`). `--port` YALNIZ `review`dan sonra, alt komuttan ÖNCE (argparse: alt ayrıştırıcıda yok): sonrası Python'a. Okuyan (`status|history|findings|models|lenses`) ve yerel (`usage|window`) alt komutlar Python'da; sıradaki dilim onlar (GET `/api/steward/review/{state,findings,models}`). `tests/steward_review.rs`: 28 senaryo x 6 yanıt, Python oracle ile stdout+kod+TEK istek bayt eşit; 22 devir biçimi istek atmaz. Belgeli sapma: yanıt alanı beklenmeyen türde (ör. `cancelled` içinde sayı) Python `join` ile çöker, Rust `str()` basar.

## Devir notu 15 Ara (rsproc) — `steward review` okuyan alt komutlar
`steward_cmd_review.rs` `read()`: `review [--port N]` (alt komutsuz = status), `status`, `history`, `lenses` (GET `/api/steward/review/state`), `models` (GET `.../models`), `findings [--project P] [--state S]` (GET `.../findings?project&state[&steward]`, boş değerler Python gibi sorgudan düşer, `urlencode`). `panel_api::call` (yinelenmesi zararsız): beklenmeyen alan türü (Python'un `f"{x:<N}"`/`join` ile çökeceği yer) `Err` = Python'a devir, yani Python aynı çökmeyi/çıktıyı kendisi üretir. `_run_dur` ve `round()` banker yuvarlaması (`round_ties_even`). `usage` ve `window` yerel/ayar işi, Python'da. `tests/steward_review.rs` `review_read_parity`: 15 yanıt x 10 biçim, Python oracle ile stdout+kod+TEK GET (yol+sorgu) eşit. `review` bitti sayılır: Python'da yalnız `usage`, `window`.

## Devir notu 15 Ara (review usage|window)

- `steward review usage [--project P] [--top N]` ve `review window [SAAT]` Rust'ta (`steward_cmd_review.rs`, yerel; panele istek YOK). usage: `cops_review_core::report::{usage_summary,duration_summary}` + `ReviewStore::load_history` (salt okur), çıktı Python f-dizeleriyle birebir (karakter sayan dolgu, `int(seconds)` kırpma, `--top 0` = 20). window: okuma `steward_config(sid).review_window_hours`, yazma `steward_cmd_config::run` (1-8760 ASCII rakam; ASCII dışı rakam, `--top` işaretli/yazılı/`=` biçimi, fazla konumsal Python'a).
- Parite: `tests/steward_review.rs` `review_usage_parity`, `review_usage_delegated`, `review_window_parity` (iki yalıtık Sandbox, settings.json eşitliği). Mutasyonla (saniye yuvarlama) testin kırıldığı elle doğrulandı. Anahtar yok, canlı yok.

## G8 devri: dilim planı (rsstew dilim 47'den rsproc'a, 15 Ara)

Kaynak `docs/rs-stew.md` G8 + B12 (`SetPorts::brain_control`). Başka rs/* dalında G8 kodu YOK (tüm `origin/rs/*` tarandı: yalnız `tourrun.rs` `brain_restart` portları ve eski belgeler anıyor). Anahtar KAPALI, tick/rotaya bağ yok, hepsi Python kehanetli parite. Yer: yeni `cops-steward-engine/src/brain*.rs` (G8a-G8d), MCP sunucusu için ayrı modül (G8c).

- **G8a (dosya işleri, saf + sahte saat):** `ensure_workspace` (beyin `CLAUDE.md`: `persona_text` seçimi, `has_remote`, `build_workspace_claude_md` hazır `prompts.rs`, `steward_ask.decisions_section` Rust'ta YOK: portlanır; aynı içerikte yeniden yazmaz), `_brain_close_note` (`NOTLAR.md` ekleme, asla fırlatmaz), `read_brain_mcp` + `_verify_brain_mcp` (`brain_mcp_check` kapalı = true, `brain_mcp_wait_seconds` bekleme; saat/uyku enjekte).
- **G8b (port arkasında):** `_brain_last_text` (`_collect_views` karşılığı `views.rs`), `_brain_ucli_opts` (`validate_cli_opts`, `ucli_services`, `instructions_check` portları; `brain_instructions_too_big` günlüğü).
- **G8c (MCP):** `brain_spec`/`default_spec` + `commands/mcp_steward.py` (318 satır, ~20 araç, hepsi panel API vekili, stdio JSON-RPC): araç şemaları + her aracın panele giden istek baytı Python ile eşit; sahte panel.
- **G8d (yaşam döngüsü):** `brain_start` (reviewer/enabled kapıları, `_mcp_retry` bir kez, `spawn_session`/`record_instance`/`guard_lock`/`_wait_ready`/`_notify` portları), `brain_stop` (`_brain_close_note` + `_act("stop")` yalnız `kill.py` yolu portu), `brain_restart_for_stuck_input`; `SetPorts::brain_control` gerçek bağı buraya.

Sıra: G8a, G8b, G8c, G8d. Her dilim ayrı commit, tam crate testi + clippy, mutasyon kontrolü.

### G8a TAMAM (rs/proc, anahtar KAPALI, bağ yok)
`cops-steward-engine/src/brainws.rs`: `ensure_workspace` (+ `decisions_section`), `brain_close_note`, `read_brain_mcp`, `verify_brain_mcp` (saat/uyku/okuma enjekte). Parite: `parity/brainws_golden.py` -> `fixtures/brainws_golden.json` (35 + 8 + 9 + 29 senaryo) + `tests/brainws_parity.rs`; 3 mutasyon (`>=`, sıralama, 8000 kırpma) testi kırdı. Bilinçli farklar modül başlığında (UTF-8 olmayan `CLAUDE.md` = `Err`; `i64` dışı tam sayı `brain_mcp.json` sıfırlanır). Sıradaki: G8b.

### G8c TAMAM (rs/proc, anahtar KAPALI, bağ yok)
`cops-steward-engine/src/mcpsteward.rs` (+ `mcpsteward_tools.json` = Python `TOOLS`ın `json.dumps`ı): `tools()` (19 araç şeması, sıra/anahtar sırası), `default_spec(sid, repo_dir)` (`BrainSpec`), `handle` (py `mcp_queue._handle`), `run_server` (py `run_server`: evrensel satır sonu, bozuk/nesne olmayan satır atlanır, `-32603`/`-32601` yanıtları, ASCII `json.dumps` satırı), 19 aracın handler'ı, `Panel` portu (`mcp_queue._api`; `Err` = `ApiError` metni). `brainws::touch_brain_mcp(root, file, kind, now)` (py `steward.touch_brain_mcp`, nabız dosyası bayt eşit, asla fırlatmaz). Parite: `parity/mcpsteward_golden.py` (508 stdin senaryosu: protokol, bozuk params/args/ad/kimlik, 19 aracın ~190 argüman vektörü x {default, kimlikli `ab`+COPS_NAME}, 16 panel yanıt çeşidi, 60 nabız dosyası vakası) → `tests/mcpsteward_parity.rs`: stdout baytları + panele giden (yöntem, yol+sorgu, `json.dumps(body)`) + nabız çağrıları eşit. 3 mutasyon (`start_if_stopped` varsayılanı, `steward=` eki, `%XX` büyük harf) testi kırdı. Bilinçli sapmalar (modül başlığında): stderr metinleri yaklaşık, `NaN`/`Infinity` satırı atlanır, UTF-8 olmayan stdin hata döner, `u64` üstü tam sayı argümanı ondalığa döner. Bağ (copsd/cops-cli, bu dilimde YOK): `Panel` gerçek uygulaması `cops-cli::panel_api::call`/`call_once` (token `web.token`), `mcp-steward [--port] [--steward]` komutu (`valid_steward_id` yanlışsa stderr `geçersiz değnekçi kimliği: 'x'`, çıkış 2), `touch` = `brainws::touch_brain_mcp(paths.root, brain_mcp_path, kind, now)`. `callers_parity::WRITERS` listesine `brainws.rs` ve `mcpsteward.rs` gerekçeyle eklendi.

### G8d TAMAM (rs/proc, anahtar KAPALI, bağ yok)
`cops-steward-engine/src/brainlife.rs`: `brain_start(cfg, ports, fresh, mcp_retry)` (reviewer/devre dışı kapıları, çalışıyorsa dönüş, `ensure_workspace`, sağlayıcı/model/effort/izin kipi seçimi, ucli seçenekleri `BrainPorts::ucli_opts` = `brainopts::brain_ucli_opts`, `record_instance`, kilit altında spawn, `mark_started`, `wait_ready`, `_verify_brain_mcp`, kutuda bekleyene dokunmama, BİR kez yeniden açma + `mcp_retried`), `brain_stop` (`close_note` + `act_stop`), `brain_restart_for_stuck_input` (`_waiting_refusal` kapısı + `close_refused_waiting` günlüğü), `brain_control(start, cfg, ports) -> Option<Json>` (= `http_brain` gövdesi; kilit çağıranda; Python istisnası = `None` = Python'a devir). Dış dünya `BrainPorts` (18 yöntem: `running`, `session_waiting`, `ensure_workspace`, `provider`, `ucli_opts`, `now`, `record_instance`, `spawn_locked` (guard_lock + `_scan_invalidate` + `spawn_session`; `TimeoutError`/`ValueError`/diğer ayrımı), `mark_started`, `wait_ready`, `scan_invalidate`, `log_event`, `verify_mcp`, `notify`, `close_note`, `act_stop` (`kill.py` yolu; bu crate süreç öldürmez), `sleep`). Parite: `parity/brainlife_golden.py` GERÇEK `web_steward.brain_start/brain_stop/brain_restart_for_stuck_input/http_brain` (bağımlılıklar kayıt tutan sahteler) → `tests/brainlife_parity.rs`: 138 senaryoda SONUÇ + tüm ÇAĞRI SIRASI (tarama, kilit, spawn kwargs, günlük alanları, bildirim metinleri, uyku, saat) + istisnalar (OSError, ValueError ucli dışı, RuntimeError) eşit. 5 mutasyon (`mcp_retried`, yeniden deneme koşulu, bekleme uykusu, `note` günlüğü, ucli izin kipi koşulu) testi kırdı.
**Bağ listesi (copsd/engine, anahtar KAPALI):** (1) `SetPorts::brain_control(sid, start)` ve `CtlPorts::brain_start(sid)` gerçek uygulaması = `_ctx(sid).lock` altında `brainlife::brain_control(start, &cfg, &mut ports)`; (2) `BrainPorts` gerçek uygulaması: `running` = `find_sessions` tam ad (`_running`), `session_waiting` = `owner_dialog.session_waiting_for(SESSIONS_DIR, pid)` (yalnız claude), `ensure_workspace` = `brainws::ensure_workspace` (`WorkspaceIn` ayarlardan), `provider` = `Providers` (`cli in PROVIDERS` else `claude`; `default_model_for/default_effort_for/permission_modes`), `ucli_opts` = `brainopts::brain_ucli_opts` + `ProvidersBrainOpts`, `spawn_locked` = `guard_lock(60 sn)` + `_scan_invalidate` + `spawn_session(force_new=fresh, mcp_server=mcpsteward::default_spec(sid, REPO_DIR), display, cli_opts)`, `verify_mcp` = `brainws::verify_brain_mcp`, `notify` = `_notify(cfg, ..)` (ntfy), `close_note` = `brainws::brain_close_note` (açık soru sayısı + `ho_pending` anahtarları `steward.load_*`), `act_stop` = `_act("stop", name, lang)` (YALNIZ `kill.py` yolu); (3) `mcp-steward` komutu = `mcpsteward::run_server` + `Panel` = `cops-cli::panel_api` (`web.token`) + `touch` = `brainws::touch_brain_mcp`; (4) `_brain_last_text` (G8b, rsstew) tur öncesi `brain_notools_verdict` için ayrı. Tuzak: `brain_start` Python'da 60 sn'ye kadar bloklar (`wait_ready`) ve yeniden denemede 3 sn uyur: çağıran `spawn_blocking`.
**Oynak test notu (rs/stew dilim 49, rsstew'in):** `callers_parity::concurrent_python_and_rust_writers_lose_no_update` tam crate koşusunda (yük) Python alt süreci `steward lock timeout` ile düşebiliyor (3 koşuda 1; tek başına çoğunlukla yeşil). G8c/G8d ile ilgisi yok; sahibi rsstew (Python tarafına da yeniden deneme ya da `PY_N` düşürmek).
