# Python geçmişinden Rust izlerine dersler (26 Kas 2026)

Amaç: claudeops'un Python'dan Rust'a geçişinde (strangler, `docs/rust-strangler-plan.md`) aynı hata sınıflarını yeniden üretmemek. Bu belge hata SINIFLARINI, her sınıf için Rust'ta önleme yolunu ve iz başına işaretlenebilir kontrol listelerini verir.

## Kaynaklar, yöntem, sınırlar

- Git geçmişi: `main` üzerinde 1497 commit, bunların 603'ü `fix` ile başlıyor (konu satırları tarandı, örnek commit'lerin gövdesi okundu). Sınıf başına sayılar KABA anahtar sözcük taramasıdır (konu satırında), sınıflar örtüşür; sıralama bu sayılara ve etki ağırlığına göre yaklaşık.
- Metinler: `CLAUDE.md` (Tuzak, ASLA, KASITLI satırları), `DONE.md` (kök neden bölümleri; satır numaraları 26 Kas durumuna göre, kayabilir), `TODO.md` "DERSLER L1-L7" ve "DEĞNEKÇİ DERSLERİ", `docs/review-dersleri-2026-11-16.md`, `docs/review/rust-auth-R1.md` ve `rust-auth-R2.md` (Rust izinin ilk bağımsız review'ları), `memory/feedback-*.md`.
- Kısaltmalar: `H1..H21` = hata sınıfı; `R1-n`/`R2-n` = Rust auth review bulgusu n; `D:<satır>` = `DONE.md` satırı; `mem:<ad>` = hafıza dosyası `feedback-<ad>-*.md`.
- Doğrulama düzeyi: commit hash'leri `git log` konu satırlarından alındı; yalnız aşağıdakilerin gövdesi okundu: 5b9f910, a19c9b4, a34e975, e8c64bf, 5d2309f, 030b4ab, 921d027, f7f9dbc, 812942e, 95b8998, c034b75, f0eeab9, 7289aee, 955bd20, 0f007f2, 2ad3bb2, a2076b7, 7b9a1ff, f35deff, 795abb2, e4c1791, 5db8da8, de592ee, 5a24e0e, f9b8c3d, 4a7fb48, b7022bc, eeb9340, 1f2b531, 9ba3ed3, 2aaa008, 99e24a2, 6b0107d, 506d77b, f99d422. Diğerleri yalnız konu satırına dayanır; kod diff'i tek tek açılmadı.
- "?" işareti: kaynakta olmayan, benim çıkarımım ya da doğrulanmamış demektir. "Rust'ta önleme" kısımları öneridir (kaynak olay tarafı gerçek, çözüm tarafı tasarım önerisi).
- Mevcut Rust izleri (`rust/crates`): `cops-auth`, `cops-local`, `cops-metrics`, `cops-progress`, `cops-proxy`, `copsd`, `commit-gate`. Aşağıdaki `cops-state`, `cops-tmux`, `cops-procscan`, `cops-providers` vb. iz adları HENÜZ yok, strangler planındaki hedef alanlar (adlar öneri?).

---

## 1. Hata sınıfları (kabaca sık olandan seyreğe)

### H1. Süreç yaşam döngüsü ve kaynak sızıntısı (konu satırı taraması: süreç/kill/zombi ~53, zaman aşımı/sızıntı ~40)
- Tanım: süreç kimliği, bağlantı, fd, boru ya da alt sürecin sahipliği/ömrü yanlış yönetilir; sızıntı, zombi, yanlış öldürme, asılma.
- Örnekler:
  - D:1953 (14 Eyl): uzak host HTTP istemcisi bağlantı KURULURKEN zaman aşımına uğrayınca `with urlopen` hiç `resp` bağlamadığı için TCP bağlantısını kapatmadı; `ss` ile 65 ESTABLISHED + 322 TIME-WAIT, hepsi claudeops-web'den.
  - D:1978 (21 Eyl): `rfile.read1()` bir kez `socket.timeout` atınca aynı `BufferedReader` kalıcı bozuk; sağlıklı ama sessiz her `/ws` bağlantısı 30 sn sonra "ölü" sayılıp kapanıyordu.
  - `0042edf`: ucli stderr PIPE'ı boşaltılmayınca dolup ucli bloklandı, cevap kilitlendi. `c2fb006`, `b9b8f76`: SIGKILL/kill sonrası `wait` yok, zombi. `ccdb521`: sqlite bağlantıları kapanmıyor (fd sızıntısı). `eacd56c`: kill öncesi `create_time` doğrulanmıyordu (PID yeniden kullanımı). `a3fec1d`: `EPERM` (başka kullanıcının süreci) "canlı" sayılmıyordu.
  - `d49f915`: CLI çıkmış ama `exec bash` ile canlı kalan "hayalet" tmux oturumu adı rehin tuttu. `658d001`, `f9b8c3d`: codex app-server çocukları sahipsiz sayıldı; psutil `parent()` `.info` taşımaz.
- Alan: süreç, tmux, HTTP/WS, uzak host.
- Rust'ta önleme:
  - Süreç kimliği tipi `ProcId{pid, start_time}`; sinyalden önce başlangıç zamanı doğrulanır, `kill(pid,0)` hata türleri ayrı eşlenir (`EPERM` canlı, `ESRCH` ölü).
  - Alt süreç her zaman bir sahip tipine sarılır: `Drop`ta kill+wait (ya da `kill_on_drop(true)`; tokio varsayılanının ne olduğu doğrulanmalı ?), stdout/stderr ayrı görevde boşaltılır ya da `Stdio::null`.
  - Sinyal gönderme TEK modülde (`kill`); `libc::kill`/`nix::sys::signal` başka crate'te clippy `disallowed-methods` ile yasak (CLAUDE: yalnız kill.py).
  - Her ağ çağrısında connect, okuma ve toplam süre ayrı sınır; zaman aşımı hatası bağlantıyı "ölü" saymaz ama okuma görevinin iptal güvenliği (cancel safety) ayrıca gözden geçirilir.
  - Zorunlu test: fd/bağlantı sayısı önce/sonra (`/proc/self/fd`), 100 zaman aşımı döngüsünden sonra sızıntı sıfır.

### H2. Yarışlı ya da atomik olmayan yazım (sabit tmp adı, kilitsiz oku-değiştir-yaz, fsync yok) (~84)
- Tanım: aynı dosya/belgeye birden çok yazar (iş parçacığı, süreç, dil) kilitsiz ya da çakışan geçici adla yazar; kayıp güncelleme, yarım dosya, güç kesintisinde boş dosya.
- Örnekler:
  - `99e24a2` (sabit `.tmp` + `O_TRUNC` eşzamanlı yazımda çarpışıyordu), `2aaa008` (`.tmp<pid>` yarışı; "eski kodda kırmızı" test), `a5f2589` (MCP yapılandırması benzersiz tmp ile atomik).
  - `4ff3e47` (periodic `config.json` ekle/sil lost-update), `518f75b` (roster.tsv/models.tsv tek kilit), `131c187` (hosts.json oku-değiştir-yaz kilidi), `0872f86` (`file_lock` yolu normalize edilmeyince aynı dosyanın iki yazımı farklı kilit).
  - `6b0107d`: dosya fsync + dizin fsync yoktu, roster/models güç kesintisinde boş kalabilirdi. `de592ee`: `_load_or_create_token` kilitsiz, ikinci üretici yazılmakta olan boş dosyayı silip farklı token üretebiliyordu. `7b9a1ff`: flock süresiz asılıyordu (30 sn sınır).
  - R1-3: Python denetim kırpması `os.replace` ile Rust'ın araya giren denetim satırını siliyor (iki dilli çift yazar, ortak kilit yok).
- Alan: durum/DB, dosyalar, çok-süreç, çok-dil.
- Rust'ta önleme:
  - Tek `atomic_write(path, bytes, mode)`: aynı dizinde `NamedTempFile`, mod `0600` açılışta verilir, dosya + dizin fsync, `persist`. `std::fs::write` ve `File::create` yazma yollarında `disallowed-methods`.
  - Oku-değiştir-yaz yalnız `with_lock(path, timeout, |doc| ...)` ile (kilit dosyası değişen inode'un kendisi olmaz, R1-3 düzeltmesi) ya da SQLite transaction. Sır/token "yoksa oluştur" `create_new` (O_EXCL) kilit altında.
  - Python ile ortak yazılan her belge için kilit sözleşmesi belgelenir ve iki yazarlı e2e test koşar (R1-3 senaryosu).
  - Durum yeni özellikte JSON değil SQLite (CLAUDE: yeni özellik DB tabanlı); migrasyon `user_version`.

### H3. Bayat durum ve çift doğruluk kaynağı (~69)
- Tanım: aynı bilgi iki yerde (önbellek/dosya/DB/ayna/başka süreç) tutulur; biri bayatlar ya da "iyi durum" hata ile üzerine yazılır.
- Örnekler:
  - D:1782 (arşiv): `_record_poll_result` önceki iyi durumu `_cache`'den okurken 5. hatada kaydı `ok:False` ile yeniden yazdı; "5 hataya tolerans" yalnız silinmeyi 6. hataya erteledi.
  - `6d88d8c`, `a12bf0e`, `0b4d1b4`: `live_model/live_effort` spawn anındaki komut satırından geliyordu (jsonl olmalıydı). D:1506: model listesi süreç ömründe TEK kez denendi, reboot sonrası tek modele sıkıştı.
  - `4c21cb5`: ölü term-relay son kareyi sonsuza kadar tekrarladı. `f732002`: WS push ve 3 sn REST poll `setResult`'u koşulsuz çağırıp eski/yeni titremesi yarattı.
  - `8abbf9c`: `dual` kipte okuyucu kilitsiz, yazar önce DB sonra dosya, sahte drift; `ba78a54`: db kipinde bayat dosya yerine DB değerine bakılmalı.
  - R1-1/`a19c9b4`: çekirdek `web.token`'ı yalnız açılışta okuyordu, silinen/döndürülen acil token Rust yerel uçlarında geçerli kaldı. R2-3: yazma anahtarı açılırken auth DB Python aynasından geride, devre dışı kullanıcı Rust'ta giriş yapabiliyordu.
- Alan: durum/DB, WS, uzak host, auth.
- Rust'ta önleme:
  - Her durum parçası için "tek yazar, tek doğruluk kaynağı" tablosu (docs); ayna dosya yalnız dışa aktarım.
  - Önbellek tipi `Cached<T>{last_good, last_attempt, last_err}`: hata `last_good`'un üzerine yazılmaz. Zorunlu test: N ardışık hata, N+1. hatada hâlâ `last_good` döner.
  - Dosyadan türeyen ayar/sır `FileSig{mtime,size,inode}` değişince yeniden okunur; sır/ayar `OnceCell`'e açılışta bir kez konmaz (gözden geçirme maddesi).
  - Arka plan akışı (relay/push) için `JoinHandle` sağlık yoklaması + sessizlik zaman aşımı (`silent_seconds`, `b472fb1`).
  - Mod geçişi (bayrak aç/kapat/geri al) testi: R2-3 ve R2-4 senaryoları (kapalı dönemde karşı tarafın yazması).

### H4. Dış CLI/TUI davranışını sabit varsaymak (diyaloglar, ekran okuma, sürüm) (~65)
- Tanım: claude/codex/agy/ucli/tmux çıktısı ve bayrakları sabit sanılır; ekran sınıflandırması ya da bayrak desteği yanlış çıkar, mesaj yanlış yere ya da hiç gitmez.
- Örnekler:
  - `a2076b7`: `is_trust_dialog` kaydırma geçmişindeki eski metne takıldı, copsdev 6 saat mesaj alamadı. `mem:send-failed-root-causes`: "send failed" iki ayrı nedendi (izin diyaloğu nedeni gizlenmişti; güven diyaloğu kabulünden sonra bayat ekran yarışı).
  - `955bd20`: Claude Code 2.1.332'de yapıştırılan çok satırlı metin kutuda gönderilmeden kalıyor; teslim doğrulaması başlığı panenin herhangi bir yerinde görünce "delivered" diyordu. `mem:gray-prompt-suggestion`: gri metin öneridir, `capture-pane -e` `ESC[2m` ile ayrılır. `fdac27b`: numarasız güven menüsü (imleç varsayılan "No, exit").
  - D:1351 (30 Eyl): ulak_31'de alternate-screen kök nedeni Claude Code'un önbelleğe aldığı GrowthBook kapısıydı (`tengu_pewter_brook`), host/sürüm değildi. D:1514: agy cwd başına TEK conversation-id tutuyor, `_snapshot_resume` kardeşlerden birine kaptırdı. `acec461`: ucli `--interactive` yalnız ikili bayrağı tanıyorsa eklenir.
  - D:1772 (`tmux_send_keys` `--` eksikliği): `-help` gibi tire ile başlayan metin tmux bayrağı sanıldı. `795abb2`, `e4c1791`: sondaki `;` tmux komut ayıracı sayılıp metin eksik gitti (tmux 3.2a ile doğrulandı).
- Alan: tmux, sağlayıcı/spawn, değnekçi, terminal.
- Rust'ta önleme:
  - Saf `classify(raw_ansi: &str) -> ScreenState` (Ready, Busy, TrustDialog, PermissionDialog, MaskedInput, Unknown); yalnız pane SONUNDAKİ N satıra bakar; `Unknown`'da metin göndermez (kapalı yön).
  - Golden fixture dizini `tests/fixtures/screens/<cli>-<sürüm>/` gerçek yakalanmış (ANSI korunmuş) ekranlarla; yeni CLI sürümünde yeni fixture zorunlu.
  - Tmux'a giden argv tek kurucuda: `send-keys -l -- <metin>`, `;` kaçışı, hedef `=ad` (`exact`); argv'de `;` ile biten eleman için birim test + gerçek tmux gidiş-dönüş testi.
  - Bayrak/özellik desteği `--help` çıktısından yoklanıp önbelleğe alınır, sürüm log'a yazılır.
  - Sağlayıcı başına tek modül (provider deseni), if-zinciri yok.

### H5. Sınır ve bozuk girdi (boş, negatif, NaN, tip hatası, UTF-8) (~60)
- Tanım: beklenmeyen boş/aşırı/yanlış tipli giriş güvenlik ya da bütünlük hatasına dönüşür.
- Örnekler:
  - `f99d422`: negatif/dev `Content-Length` sınırsız okumaya yol açıyordu. `6eaf870`: boş sunucu token'ı boş adayla eşleşti (fail-open). `683a750`: boş token dosyası paneli kilitledi; dict olmayan JSON-RPC satırı MCP döngüsünü öldürdü.
  - `8dab675`: `worker_timeout` inf/NaN/<=0. `eb3a07b`: boş TSV "yok" ile karıştı. `c5589d4`: geçersiz/sıfır tarih (year 0). `508bb7e`: sayısal olmayan `saved_at` bağlantıyı düşürüyordu (artık 400).
  - `e299e1f`: bozuk UTF-8 `instances.json/hosts.json` okuyucuyu çökertti. `411a403`, `8af5f19`: UTF-8 olmayan dosyaya yazma veri kaybı, eşleşmemiş vekil karakter. `4ab0ca4`: geçici ad hedef adını içerip `NAME_MAX` aşıyordu. `e8c64bf`: Rust `trim` ile Python `strip()` U+001C..U+001F'te ayrışıyordu.
- Alan: HTTP, auth/token, dosyalar, durum/DB.
- Rust'ta önleme:
  - Boş olamayan tipler: `NonEmptyToken` (kurucu boşu reddeder; karşılaştırma `subtle` sabit zamanlı), `Timeout` (`is_finite` ve `>0`), `ContentLength(u64)` + üst sınır.
  - İstek/ayar yolunda `unwrap/expect/panic/indeksleme` `clippy::deny`; hata `Result`, bozuk belge "yok" ile karıştırılmaz (`Missing` / `Empty` / `Corrupt` ayrı değerler).
  - Dosya okuma `from_utf8` hatası açık hata (`bad_encoding`); `lossy` yalnız görüntüleme.
  - `serde` ile `deny_unknown_fields` ya da bilinen alanları koruyan birleştirme (`save_host` bilinmeyen alanları silmesin, `411a403`).
  - Zorunlu test: her ayrıştırıcıya özellik (proptest) testi + gerçek bozuk dosya fixture'ı.

### H6. Metin işaretçisi ve ayrıştırma (STEWARD-*, RFH, regex, ad çözümleme) (~45)
- Tanım: ajan/insan metninden işaret ve ad çıkarılırken bağlam (kod bloğu, alıntı, cümle içi, Markdown, Unicode) gözetilmez; yanlış pozitif/negatif eylem tetikler.
- Örnekler:
  - `b7022bc`, `eeb9340`: devir işareti cümle içinde/ters tırnak/kod bloğu/alıntıda ve asistan olmayan satırlarda (api-request blob, CLAUDE.md metni) sayıldı; 18 Kas hcr APK derlemesinde canlı oturum "devir bitti" sanılıp öldürülecekti. `fcc8a05`: STEWARD-JOB yalnız satır başı ve `<tür> <dosya>` biçiminde.
  - `8cf9730`: kod çiti takibi (``` içinde ~~~ kapatmaz). `64a5e3b`: soru gövdesinin başındaki backtick silindi. `a50ada6`: pasif tarama kod bloğu/alıntı/`<yer tutucu>` örneklerini soru sandı.
  - `ae0fe1d`, `387ea90`: Markdown bağlantılı `where` alanı; `fa5102d`: Türkçe İ/I ve aksan; `412f5d3`: yol normalizasyonu (backtick, `./`, `file://`).
  - D:1788 (rc regex): tireli/altçizgili/rakamlı roster adlarını (`agy2`, `ancient-script-pipeline-fd`) yanlış parçaladı; `8dbe81f`: `DERIVED_NAME_RE` rakamla biten ad; `cb2eef6`: proje adında tire.
- Alan: değnekçi, review çekirdeği, oturum yaşam döngüsü.
- Rust'ta önleme:
  - `markers` modülü: satır tabanlı durum makinesi (kod çiti, alıntı, yer tutucu izlenir), tek giriş `scan_markers(text, role)`; rol (`assistant` vs diğer) tipte, yalnız asistan satırı.
  - Pozitif/negatif corpus dosyası (gerçek olay metinleri: kod bloğundaki işaret, cümle içi anma, Türkçe karakterli ad) zorunlu; yeni işaret türü corpus'suz birleşmez.
  - Ad çözümleme `parse_name(&str) -> Name{base, suffix}` TEK ayrıştırıcı; roster'da tam eşleşme önce, regex yalnız yedek (D:1788 düzeltmesi).
  - Python'la paylaşılan altın vektörler (aynı girdi, aynı çıktı) iki dilde okunur.

### H7. Hedef/kimlik çözümleme (önek eşleşmesi, "en yeni" tahmini, kilit dışı çözüm) (~24 doğrudan, etkisi büyük)
- Tanım: eylemin hedefi adın kısmı, "cwd'deki en yeni dosya" ya da kilit öncesi bir çözümden bulunur; yanlış oturuma/transkripte işlem yapılır.
- Örnekler:
  - D:2079 (17 Eyl): `kill_session_and_parent` önce süreci öldürüp oturumu yok etti, sonra `tmux kill-session -t ad` hedefi bulamayınca ÖNEK eşleşmesine düştü ve aynı günün `_1` kardeşini öldürdü. CLAUDE: hedef hep `_exact()`.
  - `1f2b531`: `needs_ho` ortak cwd'de mtime ile en yeni jsonl'i okudu, `sid` yok sayıldı; D:761 aynı sınıf (`sid=None`).
  - `0f007f2`, `2ad3bb2`: `_stop/_retire/_close_project/_adopt` hedefi kilit BEKLERKEN değişebiliyordu; hedef artık `guard_lock` İÇİNDE yeniden çözülür, belirsizse hiçbir şey öldürülmez. `8c82125`: keepwarm kapatması `exact=True`.
  - `mem:question-id-full-not-suffix`: 4 hex sonekli soru kimliği eski soruyla çakıştı, `steward answer` eski cevabı ezdi. `645e915`: önek komşusu oturum 2. oturum sayıldı.
- Alan: tmux, süreç, oturum yaşam döngüsü, değnekçi.
- Rust'ta önleme:
  - `Resolved{Unique(Id), Ambiguous(Vec<Id>), None}` enum'u; yıkıcı eylem imzası `Unique` kanıtı ister. Çözüm ve eylem aynı kilit kapsamında (`Locked<Target>` guard'ı kilit tutulurken verilir).
  - `SessionName` newtype yalnız tam eşleşmeyle kurulur; tmux'a `=ad` biçiminde yazılır (CLAUDE: `_exact()`).
  - Transkript yolu tek kurucu `TranscriptPath::for_sid(cwd, sid)`; "en yeni dosya" API'si ya yok ya da `#[deprecated]`.
  - Kimlik tipleri tam (`QuestionId`), kısaltma yalnız CLI girişinde; çoklu eşleşme hata.
  - Test: aynı gün iki kardeş oturum + önek örtüşmesi tablo testi; gerçek tmux ile ölü ad sonrası kardeşin yaşadığı doğrulanır.

### H8. Sınırsız tekrar, nag, geri çekilme yokluğu, bitmeyen bekleme (~27 doğrudan; değnekçi tarafında çok)
- Tanım: otomasyon aynı eylemi/uyarıyı/yoklamayı durum değişmeden tekrar eder; bekleme döngüsü kapanış koşulunu yanlış şeye bağlar.
- Örnekler:
  - `mem:nag-must-reach-actor`: `_audit_upper_main` aynı hatırlatmayı `line` oturumuna 24 saatte 16 kez gönderdi (bellek içi dedup restart'ta sıfırlanıyor, oturum zaten `/model` değiştiremez). TODO L4/`e9f3f39`: genel `loop_guard` (8 tekrar, imza değişmeden, 6 sa durdur + tek ntfy).
  - `f8740ff`: roster'da aktif olmayan `vc` için 582 `start_fresh_big_context` + 26 başarısız start (üstel geri çekilme 10dk/1sa/6sa eklendi). `c0de801`: iletilemeyen cevap beyin turlarını yakıyordu.
  - `5d2309f`: periodic döngü kendi iş süresini uyku sanıyordu. `mem:subagent-wait-loop-timeout`: `until` döngüsü son satırda "load average" bekledi, son satır `[exited with code 0]` idi, sonsuz döndü, copsdev "meşgul" göründü.
  - D:837 (13 Eki): yoklama döngüsünün sıklığı ayarlanırken TICK başına maliyet ölçülmedi; tick süresi aralığı aşınca döngü hiç uyumadı.
- Alan: değnekçi, periodic işler, terminal/WS yoklaması.
- Rust'ta önleme:
  - Her `loop`/yeniden deneme `Backoff{max_attempts | deadline}` ister; sonsuz döngü yalnız açık işaretli (`// forever: neden`) ve durdurulabilir.
  - "Bildirildi/uygulandı" kayıtları kalıcı depoda (SQLite), bellek içi küme yalnız önbellek; restart sonrası tekrar yok testi (sahte saat).
  - Ortak `LoopGuard`: aynı (olay, hedef) imzası N kez durum değişmeden tekrarlanırsa dur ve tek bildirim.
  - Bekleme koşulu süreç çıkışı/olay (ör. `wait()`), çıktı metni değil; her bekleme için zaman aşımı zorunlu.
  - Periyodik iş başına `tick_cost` metriği; `interval` + `MissedTickBehavior` bilinçli seçilir (kayma/sıkışma testi).

### H9. Başarıyı doğrulamadan "yapıldı" saymak, sessiz başarı (~40)
- Tanım: eylem sonucu (teslim, kapatma, bildirim, rapor) doğrulanmadan başarı sayılır ya da hata sessizce yutulur; sonuç logda yok.
- Örnekler:
  - `955bd20`, `7289aee`: metin kutuda gönderilmeden dururken "delivered". TODO L5: eylem başarısı sonuç doğrulanarak sayılsın (start gerçekten oturum açtı mı, tur cevabı API hatası mı, keepwarm etkinlik yarattı mı); `outcome` olayı changed|none (`b4dc1c5`).
  - `c34395e`: gövdesiz ucli raporu (başlık var içerik yok) `done` sayıldı. `8d01e14`: onay bildirimi başarısızsa "gönderildi" işaretlenmesin. `733a0c2`: `chat_backup` uzak çekme hataları "sahte temiz ok".
  - `f35deff`: uzak `ho:true` host durumu okunamayınca devirsiz, önek eşlemeli düz `/api/stop`'a düştü ve HİÇ iz bırakmadı (15 Kas devir mesajı ulaşmadı). `b5e0853`: kapanış snapshot istisnası yutuluyordu.
  - `f9b8c3d`: `subagent_active_for` içinde `Path.endswith` `AttributeError`'ı `except` ile yutuluyor, claude alt ajan sinyali hiç çalışmıyordu.
- Alan: değnekçi, oturum yaşam döngüsü, review çekirdeği, federasyon.
- Rust'ta önleme:
  - `bool` dönmek yerine `Delivery{Confirmed{kanıt}, Pending, Failed(neden)}` ve `Outcome{Changed, None}`; `#[must_use]`; "başarı" yalnız doğrulama fonksiyonunun ürettiği `Verified<T>` ile.
  - `let _ = ...` ve `.ok()` ile `Result` yutma `clippy::let_underscore_must_use` + gözden geçirme maddesi; yutulan hata en az `warn!` + sayaç.
  - Her eylem için zorunlu NEGATİF test: "teslim edilmedi" ekranı (sahte pane), "uzak okunamadı" durumu.
  - Rust tip sistemi `AttributeError` türünü kapatır (f9b8c3d), ama aynı etkiyi `unwrap_or_default()` ile yutulan hata yaratır: o kalıp gözden geçirilir.

### H10. Uzak host/federasyon varsayımları (konu satırı ~112, geniş eşleşme)
- Tanım: uzak çağrının "okunamadı", "eski sürüm", "yavaş", "bayat" durumları yerel varsayımlarla ele alınır; uzakta deploy edilmeyen düzeltme uzakta yaşamaz.
- Örnekler:
  - `f35deff` (yukarıda), `b472fb1`: uzak mirror bayat relay (45 sn sessizlikte durdurulur), `dbd0456`: ulak_31 "kapalı" bayrağı takıldı (sessiz push akışı), `e7e0b0a`: akış yeni kurulunca REST yoklaması sürer.
  - `28ae865`, `e16eacc`: uzak okuma hataları/zaman aşımı devre kesiciye; probe başarısında geri çekilme sıfırlanır. `3bb2c0b`: uzak okuma yavaşlığı host'u suçlamasın. `474e3bd`: eski sürümlü host için "tünel/URL geçersiz" yerine "host güncel değil".
  - D:2142 (16 Eyl): yuhem deploy'u `protobuf` bağımlılığı eksik olduğundan servisi çökertti. `b7051f4`: `/api/context` host-routed değildi, uzak oturumlar hep "çalışmıyor". `733373f`: `/api/steward/review/models` `_GET_PATHS`'te eksik, hep 404 (işleyici-kayıt tutarlılık testi eklendi).
  - CLAUDE: backend düzeltmesi uzak satırlara ancak oraya deploy edilince ulaşır; `mem:remote-deploy-and-panel-verify`: meşgul shell, git pager, ortak pano.
- Alan: uzak host, değnekçi, WS, dağıtım.
- Rust'ta önleme:
  - `Remote<T>{Ok(T), Unreachable, Stale(T, age), Unsupported{version}}`: "okunamadı" ≠ "yok" ≠ "boş"; yıkıcı eylem yalnız `Ok` ile.
  - Uç/route tablosu tek `const` + eşitlik testi (kayıtlı işleyici = host-routed liste = yetki tablosu).
  - Yetenek yoklaması (`/api/session/facts`) ve eski sürüme zarif düşüş, sürüm alanı tipte.
  - Devre kesici ve geri çekilme paylaşılan tip; her uzak çağrıda açık zaman aşımı (uzun ve ayrı, `mem:yuhem-calls-long-timeout`).
  - Deploy betiği: servisin KENDİ yorumlayıcı/ikilisiyle smoke/import testi, sonra restart (CLAUDE federasyon maddesi).

### H11. Dağıtım, restart, bayat ikili, canlı dizin (~63)
- Tanım: canlıda çalışan şey `main`'den farklı; restart uzun işi öldürür; paketlenmiş çıktı commit'e girmez; tünel/URL durumu yanlış raporlanır.
- Örnekler:
  - CLAUDE TUZAK: copsdev push edip ANA checkout'u ff etmezse canlı eski kalır; `mem:tour-check-main-behind`: canlı 20 commit bayat çalıştı; `mem:check-live-before-saying-not-live`. `f2295e8`: yeni dist bundle dosyaları commit'e girmemişti (`mem:dist-git-add-before-test`: test "flaky" görünüyordu). Review dersleri §1.3: `bin/ucli` bayat kopya, review sessizce eski ikiliyle koşar.
  - `4a7fb48`: `service install` değişmeyen tüneli yeniden başlatıp quick-tunnel URL'ini değiştiriyordu; `88e7e5b`: `--tunnel` URL'i "Registered tunnel connection" görmeden verilmez; `cecf9af`: unit şablonu `exec` yapmayınca MainPID bash kalıp KillMode çakıştı.
  - Review dersleri §2: servis restart'ı sunucu alt süreci olan reviewer koşusunu öldürdü (17:04 restart'ı 4 bulguyu kaybettirdi) → detached koşu + `recover_on_start`; self_verify thread'i restart'ta hâlâ ölür, bulgular `new`'e döner.
- Alan: dağıtım, süreç, durum/DB.
- Rust'ta önleme:
  - İkiliye `GIT_SHA` gömülür (`build.rs`/`env!`), `--version` ve `/api/front/stats` gösterir; `cops check` "canlı sürüm = main HEAD" uyarısı (stale bandı).
  - Cargo.lock commit'li; ikili statik/`ldd` ile bağımlılık eksiği yok testi; `copsd.prev` geri dönüş adımı betikte.
  - Uzun işler süreç dışı/detached ya da yeniden başlatma sonrası kurtarma (recover) testi (iş yarıda, restart, kayıp yok).
  - Üretilen çıktıların (webui dist) commit'te olduğunu doğrulayan test (git ls-files) ve test sırası.

### H12. Sır sızıntısı ve maskeleme (~29)
- Tanım: token/parola log, argv, URL, çerez ya da raporlarda görünür; maske regex'i varyantları kaçırır.
- Örnekler:
  - `a3ad94b`: panel token'ı `tunnel.log`'a düştü (cloudflared `dest=...?token=`), `sed` ile arındırma + `UMask=0077`. `e6596b3`: mount hata yanıtları tek satır, sorgu/token/çerez loglamaz. `f3da365`: uzakgoz oturum token'ı env ile (argv'de değil).
  - `aee9a43`, `811fe11`, `7c7cef8`, `8a57f1d`, `6de490d`: `redact_secrets` kaçakları (tırnaklı/kaçışlı anahtar, DSN parolası, JSON biçimli parola, `sk-proj`, `AIza`, `hf_`, `npm_`, `ya29`). `e192d3e`: kayıt ile `.ssh/.claude/.aws` kopyalanmaz. `c034b75`: dosya bileti her kullanıcıya `cops_ext` çerezi (web.token'dan türer, mount'larda tam yetki) veriyordu.
  - CLAUDE: token argv'ye girmez; ⚠ rotate edilmemiş sırlar (`remote-hosts.md`, `tunnel.log`).
- Alan: auth/token, vekil, loglama, review çekirdeği.
- Rust'ta önleme:
  - `Secret<T>`: `Debug/Display/Serialize` yok (R1 "temiz": sır `Debug`'da gizli, bunu tipte zorla); `redact_url()` olmadan URL loglanmaz; log makrosuna ham `Request`/`HeaderMap` geçmek yasak (gözden geçirme, mümkünse lint).
  - Alt süreç sırları env/dosya ile, `/proc/<pid>/cmdline` taraması testi.
  - Maske kuralları tek modül + altın corpus (her yeni anahtar türü bir satır).
  - Çerez/bilet yetki yükselmesi testi: her kimlik türü için "kendi yetkisinin ötesini alamaz" matrisi.

### H13. Yetki kapısı, fail-closed, çok kullanıcı (~18 doğrudan; Rust auth review'unda yoğun)
- Tanım: kimlik/yetki kararı belirsiz ya da kurulamadığında açık yöne düşülür; istemci denetimindeki girdiyle karar atlatılır.
- Örnekler:
  - `6eaf870` (boş token), `5e46d64`/`c1bb06e` (çok kullanıcıda ajan token/çerezli insan `/api/agents/*` 401), `dd1cb6e` (sahiplik olayı yanıttan ÖNCE yayılır, yoksa register hemen sonra start 403), `b7f51c2` (reddedilen cevap içeriği direktifle dolanıyordu).
  - R1-1: `Default` düşüşü saldırgan tetiklenebilir (70 KiB başlık + `X-Cops-Fwd` ile Python yanıtı hata → açılış token'ı). R2-1 (P1): yazma kipinde istemcinin eklediği `X-Cops-Fwd` kararı Python'a devrediyor, Python Rust iptallerini görmediği için iptalli çerezle yönetim yazımı. R2-2: yazma tarafı kurulamazsa süzgeç çerezlere dokunmuyor. R2-4: yalnız yazma anahtarını kapatmak iptalleri diriltiyor.
  - R1-7: denetim kuyruğu (1024, `try_send`) dolunca RED satırları düşüyor. R1-8: ilk kurulum asılırsa ön süzgeç tüm çok kullanıcı kimliğini siliyor (güvenli ama dayanıksız).
- Alan: auth/token, çok kullanıcı, vekil.
- Rust'ta önleme:
  - `Decision{Allow, Deny, Unavailable}`; `Unavailable` hiçbir yolda `Allow`'a ya da "varsayılan kimlik"e dönüşmez. İstemcinin denetleyebildiği hata (boyut, başlık, biçim) `Deny`.
  - Kimlik başlıkları (`X-Cops-Fwd` vb.) sunucuda TEK yerde süzülür/doğrulanır; imzasız istemci başlığı karar kaynağı olamaz.
  - İptal denetimi lisans/özellik bayrağından ayrı kurulur (R2-2); bayrak kapat/aç ve kurulamama durumları için test.
  - Zorunlu: her kimlik yolu için "iptal sonrası" testi (login → logout → aynı çerezle her uç, başlık varyantlarıyla).
  - Panik/zaman aşımı sınırı (görev + 2 sn) kapalı yön; `catch_unwind`/görev sınırı testi (A1 `gate.rs`).

### H14. Python-Rust davranış paritesi (ayrıştırma, kırpma, yol, tablo) (Rust döneminde ~8 fix)
- Tanım: aynı kuralı iki dilde uygulayan iki kod aynı girdide ayrışır; ya da bir dilin sessiz varsayılanı diğerinde yok.
- Örnekler:
  - `a34e975`/R1-11: `?token=`: Rust ham anahtar/ilk çift, Python `parse_qs` (anahtar çözülür, boş atılır); `?%74oken=x&token=<geçerli>` farkı. `e8c64bf`: `strip()` U+001C..U+001F. `030b4ab`: `::ffff:127.0.0.1` Python'da loopback, Rust'ta ham adresle değil.
  - `95b8998`/R1-10, `f7f9dbc`: durum dizini `CLAUDEOPS_DIR` ile `$HOME` ayrışınca iki acil token; DB/metrik/instances/mount varsayılan yolları `$HOME` altından okunuyordu.
  - `f9b8c3d`: copsd `GET /api/steward/questions` yalnız `all/since` (Danış) biçimini işlemeli; diğer biçim Python'a gitmeli (gözlenen: `[]` dönüyordu). R1-6: Rust denetim satırı DB `log` aynasına yansımıyor. R1-5: çerez silme kimlik sırasına bağlı (Python bağımsız okuyor).
  - `fe1c5fd` + `d324528`: eylem tablosu eşitlik vektörleri (Python tablosu JSON'a dökülür, Rust okur); strangler plan "iki dilde aynı tablo" riski (satır 253).
- Alan: auth, vekil, durum/DB, çok dil.
- Rust'ta önleme:
  - Taşınan her kural için altın vektör dosyası (JSON, iki dilde okunur; `UPDATE_AUTHZ_VECTORS` deseni); ayrıştırıcılar (query, cookie, header, URL yolu, strip) TEK crate'te, Python'a karşı diferansiyel test (aynı rastgele girdi iki yoruma, farkta kırmızı ?).
  - Rust'a yeni uç alınırken yalnız TAM taklit edilen biçimler Rust'ta işlenir, kalanı Python'a düşer (f9b8c3d).
  - Yol/dizin çözümü TEK fonksiyon (`state_dir()`), `$HOME` doğrudan kullanımı yasak (grep testi).
  - Rust'ın eklediği yeni davranış (ör. ek ad eşleşmesi) yalnız "daha sıkı" yönde olur ve belgelenir (R1 "bakıldı, sorun yok" gevşek ad eşleşmesi gerekçesi).

### H15. Vekil/yönlendirme, başlık ve açık adres semantiği (copsd, ~10 fix 21-26 Kas)
- Tanım: reverse proxy'de yol/başlık/yönlendirme davranışı uygulamaya göre değişir; ara hop doğru görünür ama kullanıcı yolu kırıktır.
- Örnekler:
  - `2d7a7b9` (mount altındaki derin sayfa `<base href>` köküne yönlendirilmeli; `/gw/grafana/` "not found"), `96f0fd2` (rootrel uygulamanın kendi `Authorization` başlığı aktarılmadı, Maya site listesi boştu), `f0eeab9` (kök başka köke bakan uygulama; `?token=` yönlendirmesi vekil önekini adrese sızdırdı), `921d027` (`//ana` ya da `/\ana` protokole göreli `Location`, açık yönlendirme), `b6bf9aa` (çerez + Referer ile panel yolu).
  - `812942e`: `copsd --help` kullanım yazıp çıkmalıydı, varsayılanlarla ikinci ön yüz başlatıyordu. `8d4b143`, `86c90bc`, `e6596b3`: mount hata logu hız sınırlı, 401 ayrı kova, 502 kök nedeni yazılır, token yok.
  - `mem:verify-broken-via-user-path`: ham upstream 502'si "Grafana düşük" teşhisine yol açtı; kullanıcı yolu çalışıyordu. `mem:verify-app-open-in-fresh-browser`: eski çerez telefondaki 401'i gizledi.
- Alan: HTTP/vekil, auth.
- Rust'ta önleme:
  - Senaryo matrisi testi: (mount içi/dışı) x (Referer var/yok) x (çerez/token/Authorization) x (yönlendirme) x (derin yol); kullanıcı yolundan e2e (panel mount + token + taze tarayıcı profili).
  - `Location` üreticisi tek fonksiyon; test: `//`, `/\`, `%2f`, `%5c`, çoklu eğik çizgi.
  - Başlık aktarımı beyaz liste tablosu (hangi başlık aktarılır/silinir/yeniden yazılır), her satır test; hop-by-hop başlıklar ayrı.
  - İkili `--help/--version` yan etkisiz (clap), test.
  - Vekil hata günlüğü: hız sınırı, kök neden, token/sorgu/çerez yok.

### H16. Test yalıtımı ve test kalıntısı (~13 fix + ders dosyaları)
- Tanım: testler canlı durum dizinine yazar, geçici dizin bırakır, portta yarışır ya da girdiye bağlı yalıtım atlar.
- Örnekler:
  - `5db8da8` + `mem:test-runner-isolation-argv`: özel `unittest.main` betiği canlı `~/.claude/claudeops`'a ~6 dk yazdı (yalıtım argv'ye bakıyordu). TODO L3 (`9d2ec39`): testler 6+ kez canlı duruma yazdı (102 sahte `quota_decision`, 48 `host:ulak31`, 7 sahte `ho_stop_*`).
  - `c22a533` + `mem:test-mkdtemp-needs-cleanup`: `test_periodic` 2 günde 23.466 dizin, 5,8 GB `/tmp`. `0b1bda8`: `.rustup` sahte dizin sızıntısı. `8d4b143`: Rust testleri `serve_on` ile port yarışından kurtarıldı.
  - `3faa3be`: seed commit tarihi sabit değil → kararsız test. `mem:dist-git-add-before-test`: "flaky" test aslında `git add` sırası.
- Alan: test yalıtımı.
- Rust'ta önleme:
  - Yalıtım ZORUNLU ve dolaylı değil: `TestEnv` (RAII `TempDir`, `CLAUDEOPS_DIR` yalnız onunla); üretim `state_dir()` testte env yoksa `panic`; `$HOME`'a doğrudan yazan yol yok (f7f9dbc).
  - `port 0` + gerçek listener (`serve_on`); sabit port yok.
  - CI/`cops check` adımı: test öncesi/sonrası canlı dizin ağacı özeti değişmedi.
  - Fixture küçük (eşikler test için küçültülür), `addCleanup` karşılığı RAII; testler yalnız belgelenen komutla (`cargo test -p <crate>`) koşar.

### H17. Yol, SSRF ve symlink (~19)
- Tanım: kullanıcı/uzak kaynaklı yol ya da adres güvenilir sanılır; symlink, `..`, adres biçimleri güvenlik duvarını aşar.
- Örnekler: `906a1c7` (`0.0.0.0` ve `::` SSRF engel listesinde yok), `fbe2f79`/`4378292` (menzil reach loopback dinleyicisi yalnız `extra_urls`'ta ve SSRF korumasıyla), `8183cf8` (`guard.lock` symlink/truncate), `28c4439` (delete/rename symlink'i izlemez, P1), `0f226ca` (`RENAME_NOREPLACE`), `980af26` (`O_EXCL|O_NOFOLLOW`), `c4718f7` (run_id traversal), `3af5010` (`--partial-file` realpath), `4611d98` (sabit `/tmp` adı symlink riski), `4772bd7` (spawn `env_overrides` `LD_PRELOAD/BASH_ENV` taşımaz).
- Alan: dosyalar, vekil/SSRF, süreç.
- Rust'ta önleme:
  - `SafePath` newtype: kök altında kanonik, `..`/mutlak/NUL reddi, dosya işlemleri `openat`/`O_NOFOLLOW` (cap-std ya da `openat2` ?), `std::fs` doğrudan çağrıları lint ile kısıtlı.
  - Adres denetimi `IpAddr::to_canonical()` sonrası (`::ffff:127.0.0.1`, 030b4ab) `is_loopback/is_unspecified/is_private/is_link_local` birlikte; DNS çözümünden SONRA denetim (yeniden bağlama ?); tablo testi.
  - Alt sürece env geçişi beyaz liste (`LD_PRELOAD`, `BASH_ENV`, `PATH` ele geçirme).

### H18. HTTP gövde/keep-alive ve WS çerçeveleme (~30)
- Tanım: istek gövdesi tüketilmeden dönmek, el ile kurulan WS el sıkışması, ölü akışlar.
- Örnekler:
  - `5b9f910`: erken ret (404/401/403) gövdeyi okumadan yanıtlayınca kalan bayt sonraki isteğin başı sanıldı ("bad response (not JSON)"); `end_headers` tek geçit. `f8913eb`: reddedilen gövde sonrası bağlantı kapanır. CLAUDE Keep-alive kuralı.
  - `506d77b`: `_ws_accept` el ile kurduğu Request'i `accept()`'e verince parser ilerlemedi; Ping'e Pong yok, close-ack yok; tarayıcı ping atmadığı için 6 hafta fark edilmedi, `cops watch` (varsayılan ping) 40. sn'de kopuyordu (D:861).
  - `b7f5f49`: `_TermRelay.is_alive` tanımsız, uzak `/ws/term` 1. kareden sonra ölüyordu. `d8991c5`: uzak WS `close_timeout` 10 sn. `033eb96`: proxy dedup in-flight işareti süresiz. `1b98029`: WS durum katmanında rozet verisi düşüyordu.
- Alan: HTTP/vekil/keep-alive, WS.
- Rust'ta önleme:
  - Entegrasyon testi dizisi: "erken ret + AYNI bağlantıda ikinci istek" (404/401/413, gövdeli/chunked/büyük gövde); gövde üst sınırı; `Content-Length` çelişkisi.
  - WS: iki gerçek istemciyle e2e (tarayıcı + ping gönderen Python `websockets`): sessiz bağlantı 60+ sn canlı, Ping→Pong, kapanış el sıkışması, ölü akış yeniden kurma.
  - Arka plan görevlerinin (relay, push consumer) sağlık yoklaması ve sessizlik watchdog'u; singleflight/dedup girdileri TTL'li.

### H19. Otomasyon politikası ters tepmesi (değnekçi/faz mantığı) (konu satırı ~169 politika sözcüğü, kaba)
- Tanım: motor kuralı bir olay türünü yanlış yorumlar; sahibin niyetinin tersi yönde eylem (açma, kapatma, yeniden başlatma, ezme) yapılır.
- Örnekler:
  - `mem:hold-answer-reopens-paused` (22 Kas): "paused kalsın/TBD'de kalsın" cevapları `plan_tick`'te sahip cevabı sayılıp paused projeleri `planned`+`start` yaptı, %94 kotada iki oturum açıldı; `1bcd270`/`80b554e` olumsuz cevap tanıma; `mem:cops-answer-on-behalf`: `COPS_NAME` boş → `answered_by` sessizce `owner_cli`.
  - `c31803d`: `steward answer` cevaplanmış soruyu sessizce eziyordu (`--force` ister). `323693f`: keepwarm zinciri kapatması paused yapmaz (paused sahibin kararı). `9ad8a53`: `extension` direktifi paused projeyi canlandırmaz. `a1372a2`: beyin sağlıklı oturumu restart ediyordu (diyalog nedeni yutulmuştu).
  - `mem:brain-blind-to-ask-questions`: 162 sorunun 148'i STEWARD-ASK idi, beyin yalnız rutin olanı görüyordu; kural hafızada vardı, eyleyene ulaşmıyordu. TODO DERSLER L1: üretimi düzeltme kapasitesine bağla (3.521 bulgu, ~%35 düzeltildi).
- Alan: değnekçi, review çekirdeği, kota.
- Rust'ta önleme:
  - Faz makinesi saf: `fn transition(phase, event, ctx) -> Transition`; (faz x olay x aktör türü) tablo testi, özellikle paused/done x {olumlu, olumsuz, hold, direktif(ActorKind)}; eylem sonuçları `Outcome`.
  - Maliyetli/geri alınamaz eylemler (start, restart, stop, devir) için ön koşul kanıtı tipte (`CanStart{phase, quota, dialog_free}`); kota/oturum ekonomisi kapıda.
  - Olay kaynağı (`ActorKind`: owner_phone/panel/cli, cops, brain, motor) ZORUNLU alan, varsayılanı yok; "kime yönelik" kontrolü (nag).
  - Kuralların eyleyene ulaşması: sahip kararı beynin okuduğu yere (yapılandırma/CLAUDE) yazılır, yalnız hafızaya değil (mem:brain-blind).

### H20. Gözlemlenebilirlik: neden görünmüyor (~60)
- Tanım: hata/atlama/ret nedeni loga yazılmaz, yanlış yere yazılır ya da log gürültüsü sinyali gömer.
- Örnekler: `a1372a2` ("send failed" gerçek nedeni yalnız `diag.log`'da, `send_blocked_dialog`); `f35deff` (devir adımı hiç loglanmıyordu); `8d4b143` (502 kök nedeni yazılsın, 401 ayrı kova, hız sınırı); `5a24e0e` (geçici uzak hata sessiz yeniden dene, bildirim yalnız 30 dk/24 sa); review dersleri §6: `R/log.jsonl` 25,8 MB, 45.357 satırın %89'u iki olay (`review_copy_not_ready`, `review_export_no_target`); `9878d59` (varaka 404 → lost geçişi olay olarak loglanır).
- Alan: değnekçi, vekil, review çekirdeği.
- Rust'ta önleme:
  - Hata/ret türleri `enum` ve `Display` sebep kodu taşır (`dialog_blocked:<kind>`); her "atla/reddet/ertele" kararı tek satır + sebep kodu (token'sız).
  - Tekilleştirilmiş/hız sınırlı log (15 dk ardışık aynı içerik), atlanan sayısı pencere bitince yazılır (`86c90bc`).
  - Her eylem `outcome` döner (H9); bildirim eşikleri kalıcı durumda.
  - Tanı yolu: kullanıcıya görünen hata mesajı kaynağına eşlenebilir (kod).

### H21. Ölçmeden hüküm verme ve yöntem hataları (kod dışı, ama kök neden üretiyor)
- Tanım: kök neden/performans/durum iddiası ölçülmeden ya da kullanıcı yolu denenmeden yazılır; sonraki "düzeltme" yanlış yere gider.
- Örnekler: D:837 (ilk kuram "5 Hz tmux yoklaması" ölçülmeden kök neden diye sunuldu, ikinci deploy gerekti); D:1138 (O_NOCTTY+SIGHUP hipotezi çürütüldü, "kök neden" diye kapatılamadı); D:1953 (kullanıcı ısrarı, gerçek kaynak socket sızıntısı); `mem:verify-broken-via-user-path`; `mem:read-help-before-state-flags` (`steward up --dry-run` gerçekten ACT açtı); review dersleri: alt ajanın "FIXED" iddiasını kodda kendin doğrula; `mem:subagent-triage-truncated-read` (kesik satırdan 235/302 "yapılabilir" yanlıştı ?).
- Alan: her yer (süreç/iz).
- Rust'ta önleme:
  - Performans iddiası (CPU/gecikme) ölçüm raporuyla (`criterion` ya da `top -H` tick maliyeti, p50/p95) PR açıklamasında; "kök neden" yazan commit kanıt satırı taşır.
  - `--dry-run` bayrağı gerçekten yan etkisiz olduğunu doğrulayan test (durum önce/sonra aynı).
  - Düzeltme doğrulaması kullanıcı yolundan (mount/token/taze profil); bulgu iddiası kodda yeniden doğrulanır.

### Rust'ın kendiliğinden kapattığı Python hata türleri (tek başına test gerektirmez, ama "yutma" kalıbı kalır)
- Tanımsız ad/yanlış tip: `4e86f77` (tanımsız adlar, kullanılmayan import), `f9b8c3d` (`Path.endswith` AttributeError, yutuldu), `1ce9ab3`/`8d01e14` (KeyError). Derleyici yakalar; yutulan `Result` yakalamaz (H9).
- `with urlopen` sızıntı kalıbı (D:1953) ve `fdopen` sızıntısı (`411a403`): `Drop` kapatır; ama sürecin kendisi (Child) ve görev (`JoinHandle`) sahipliği hâlâ elle (H1).
- Sözlük yinelerken değişim (`de592ee` `_log_dedup`): borrow checker kapatır; yerine `Mutex` guard'ının `await` boyunca tutulması ve kilit sırası riski gelir.

### Rust'a özgü yeni riskler (Python geçmişinde karşılığı yok ya da farklı; kaynak R1/R2 ve Rust commit'leri)
- Bloke eden iş async içinde: scrypt giriş yolunda `spawn_blocking` ve eşzamanlılık semaforu A6 ön koşuluydu (R1 "A6 ön koşulları").
- Sınırlı kuyruk `try_send` ile sessiz düşürür (R1-7); tek bağlantılı SQLite havuzu her doğrulamayı sıraya sokar, kapı 2 sn'yi aşınca 401 + çerez silme (R2-5, OLASI).
- `OnceCell::get_or_try_init` içinde asılan kurulum her isteği 2 sn sonra `on_failure` ile bozar (R1-8).
- Çalışma zamanında sır dosyası izin/symlink denetimi yok (R1-9); Redis düz `redis://` uzak sunucu, `rediss://` özel CA yok, `EXAT` sunucu saatine bağlı (R2-6).
- Panik = kapalı yön (gate.rs) doğru, ama panik sonrası paylaşılan durumun (zehirlenmiş `Mutex`) davranışı test edilmeli ?.
- `cargo deny` (lisans) yok, `cargo audit --no-fetch` yerel veritabanı eski (R1); kök çalışma alanı dışı crate (`copsd-ent`) için çekirdek rev'i iki Cargo.toml'da birlikte yükselir (CLAUDE).
- Python commit-gate: `feat` commit'i `py/` altında `.py` büyütemez (CLAUDE; `42e2674`); Rust'a taşıma sırasında Python'a yeni özellik yazmak yasak.

---

## 2. İz başına kontrol listeleri

Her madde bir sınıfa (`H#`) bağlıdır. Birleştirme öncesi ilgili iz listesini işaretleyin; uygulanamayan madde için gerekçe yazın.

### 2.1 cops-state (durum, DB, belgeler, ayar)
- [ ] Her durum parçası için TEK yazar ve doğruluk kaynağı yazılı; ayna dosya yalnız dışa aktarım (H3).
- [ ] Yeni durum SQLite (WAL, 0600, `user_version` göçü); yeni JSON/JSONL durum dosyası yok (CLAUDE) (H2).
- [ ] Dosya yazımı yalnız `atomic_write` (aynı dizinde tmp, dosya + dizin fsync, mod açılışta); `std::fs::write` yasak (H2).
- [ ] Oku-değiştir-yaz `with_lock` altında, zaman aşımlı flock; kilit yolu normalize (`0872f86`) (H2).
- [ ] Python ile paylaşılan belge: kilit sözleşmesi belgeli, iki yazarlı e2e test (R1-3) (H2, H14).
- [ ] "Yok", "boş", "bozuk" ayrı değerler; bozuk belge yazımdan önce `.corrupt-<sha>` yedeği (`d63c39d`) (H5).
- [ ] Ayarda varsayılanların derin kopyası paylaşılmaz; dict olmayan blok yama işlemini çökertmez, bloğu silmez (`de592ee`, `683a750`) (H5).
- [ ] Sır/token "yoksa oluştur" kilit altında `create_new`; boş token reddi (`de592ee`, `6eaf870`) (H2, H5).
- [ ] Durum/yol çözümü tek `state_dir()`; `$HOME`'a doğrudan yazma/okuma yok (`f7f9dbc`) (H14).
- [ ] Önbellek hata durumunda `last_good` korunur; N+1. hata testi (D:1782) (H3).
- [ ] Mod/bayrak geçişi (db/dual/files, aç-kapat-geri al) testi: kapalı dönemde karşı yazarın yazdığı veri (R2-3, R2-4) (H3).
- [ ] Testler yalnız `TestEnv` ile; canlı dizine yazım `panic` (H16).

### 2.2 cops-tmux (tmux sürücüsü, ekran okuma, giriş)
- [ ] Hedef her zaman `=ad` (exact); önek eşleşmesi yok, tam ad yoksa işlem yok (D:2079) (H7).
- [ ] `send-keys` argv'si tek kurucuda: `-l --`, `;` kaçışı; `-help`, `--- a/f`, `abc;` gidiş-dönüş testi (D:1772, `795abb2`, `e4c1791`) (H4).
- [ ] Capture sonrası önce ANSI ayıklama (`strip_ansi`) ve ANSI'li kopya ayrı; gri/dim öneri ayrımı (`mem:gray-prompt-suggestion`, `955bd20`) (H4).
- [ ] Enjeksiyon öncesi maskeli giriş (`pane_is_masked_input`) ve diyalog sınıflandırması; `Unknown` = gönderme (H4).
- [ ] Diyalog tespiti yalnız pane SONUNDA ve hazır-istem altbilgisi yokken (`a2076b7`) (H4).
- [ ] Teslim doğrulaması: kutuda kalan metin ≠ teslim; yer tutucu ("[Pasted text]") için Enter, ikinci denemede boşluk+Enter (`955bd20`, `7289aee`) (H9).
- [ ] Uzak pane'i copy-mode'a sokma yok; `pane_is_masked_input` `O_NOCTTY` ile açar (`2be1a67`) (H1, H4).
- [ ] tmux sürüm sınırı: ana `tmux.conf` yalnız düz `set-option -g` + sürüm kapılı satırlar (CLAUDE; yuhem 3.0a) (H4).
- [ ] Kill sırası: önce tmux oturumu exact ile, sonra süreç; ölü ad sonrası kardeş hayatta testi (D:2079) (H7).
- [ ] `display-menu` komutlarında oturum adı koyma, `#{client_name}` ver (CLAUDE) (H4).
- [ ] Gerçek tmux gidiş-dönüş entegrasyon testi (sahte yalnız ekran sınıflandırmasında) (H4).

### 2.3 copsd / cops-proxy (vekil, mount, yerel uçlar, auth kancaları)
- [ ] Erken ret + aynı bağlantıda ikinci istek testi (gövdeli, chunked, büyük) (`5b9f910`) (H18).
- [ ] `Content-Length` doğrulama (negatif/dev/çift başlık) ve gövde üst sınırı (`f99d422`) (H5, H18).
- [ ] `Location` üreticisi tek fonksiyon; `//`, `/\`, `%2f` açık yönlendirme testi (`921d027`) (H15, H17).
- [ ] Mount senaryo matrisi: mount içi/dışı x Referer x çerez/token/Authorization x derin yol; taze tarayıcı e2e (`2d7a7b9`, `96f0fd2`, `f0eeab9`) (H15).
- [ ] Başlık aktarımı beyaz liste tablosu + test; `X-Forwarded-For` güvenilir yalnız loopback eşten, uzak eşin başlığı silinir (`5b11899`) (H13, H15).
- [ ] Adres denetimi `to_canonical()` sonrası (`::ffff:127.0.0.1`) loopback/unspecified/private tablo testi (`030b4ab`) (H17).
- [ ] `Decision::Unavailable` asla `Allow`; istemci denetimindeki hata (boyut/başlık) `Deny` (R1-1) (H13).
- [ ] Yerel uç yalnız TAM taklit ettiği sorgu biçimlerini işler, kalanı Python'a gider (`f9b8c3d`) (H14).
- [ ] `web.token` her istekte (dosya imzasıyla) taze; açılışta bir kez okuma yok (`a19c9b4`) (H3).
- [ ] `?token=`, çerez, Bearer ayrıştırma Python ile altın vektör + diferansiyel test; `py_strip` tek yardımcı (`a34e975`, `e8c64bf`) (H14).
- [ ] Hata günlüğü hız sınırlı, 401 ayrı kova, token/sorgu/çerez yok, 502 kök nedeni (`8d4b143`, `e6596b3`) (H12, H20).
- [ ] Panik/zaman aşımı sınırı kapalı yön testi; kuyruk taşması RED satırını düşürmez (R1-7) (H13).
- [ ] İkili `--help` yan etkisiz; ikili sürümü (`GIT_SHA`) `/api/front/stats`'ta (`812942e`) (H11, H15).
- [ ] Canlı ikili güncelleme: `copsd.prev` kopyası, yalnız front servisi restart (CLAUDE) (H11).
- [ ] Route/yetki/host-routed tabloları tek kaynak + eşitlik testi (`733373f`, `fe1c5fd`) (H10, H14).

### 2.4 cops-procscan (süreç keşfi, orphan/yetim, kill)
- [ ] Süreç tutamacı `ProcId{pid, start_time}`; sinyalden önce başlangıç zamanı doğrulanır (`eacd56c`) (H1).
- [ ] `EPERM` canlı, `ESRCH` ölü; başka kullanıcının süreci "ölü" ya da "bizim" sayılmaz (`a3fec1d`, `baee8e2`: yalnız kendi UID'si) (H1).
- [ ] Çok kullanıcılı makine: tüm taramalar `$(whoami)`/UID süzgeçli (CLAUDE) (H1).
- [ ] `kill` TEK modül; `pkill`/ağaç öldürme yok; `libc::kill` başka yerde lint ile yasak (H1).
- [ ] Alt süreç sahibi `Drop`ta kill+wait; zombi testi (`c2fb006`, `b9b8f76`) (H1).
- [ ] Orphan tespiti: app-server ve çocukları, shell alt kabuğu ikinci oturum satırı üretmez (`658d001`, `6b87bba`) (H1).
- [ ] Hayalet tmux oturumu (CLI çıkmış, `exec bash` canlı) spawn'dan önce tespit (`d49f915`) (H1, H7).
- [ ] Süreç ağacı tarama maliyeti tick başına ölçülür; PID bağımsız işlemler PID taramasına bağlanmaz (D:2120) (H8, H21).
- [ ] Sürdürülen CPU eşiği (>=%50 10 dk) yetim raporu yanlış pozitif testi (CLAUDE: `idle_spin`) ?(H8).

### 2.5 cops-providers (claude/codex/agy/copilot/ucli spawn, effort, model)
- [ ] Sağlayıcı başına tek modül/trait; if-zinciri yok (CLAUDE: providers/) (H4).
- [ ] Bayrak desteği `--help`'ten yoklanır, sürüm log'a yazılır; desteklenmeyen bayrak eklenmez (`acec461`) (H4).
- [ ] Effort/model tek geçit (`spawn_session` → `resolve_effort`); çatışan `--effort` modeli sessizce değiştirebilir (agy) (CLAUDE) (H4).
- [ ] Gerçek model kanıtı sağlayıcının kendi logundan (agy `Propagating selected model override ... label=`) (CLAUDE) (H4, H21).
- [ ] Canlı model/effort jsonl'den; spawn-time cmdline'a güvenme (`6d88d8c`, `a12bf0e`) (H3).
- [ ] Kuru çalıştırma yan etkisiz: token üretmez, günlük tavan payını geri verir (`b88ab07`, `dad9130`) (H9, H21).
- [ ] Spawn env beyaz liste (`LD_PRELOAD`, `BASH_ENV` yok) ve sırlar argv'de değil (`4772bd7`, `f3da365`) (H12, H17).
- [ ] cwd başına tek conversation-id gibi sağlayıcı kısıtı için kardeş oturumlar test edilir (D:1514) (H4, H7).
- [ ] Trust/izin diyaloğu işleyicisi sürüm fixture'ları ile (numarasız menü dahil) (`fdac27b`) (H4).
- [ ] Başarısız spawn'da kayıtlar temizlenir (instance kaydı, günlük tavan payı) (`086b60b`, `78b5f23`) (H9, H2).
- [ ] Kota/maliyet: önbellek token sayımı doğru (`c3dbfd1`), kota kaynağı yoksa "bilinmiyor", sıfır değil (H3, H21).

### 2.6 Değnekçi çekirdeği (steward: saf karar + uygulama)
- [ ] Karar saf (`fn plan(state, event) -> Vec<Action>`), uygulama ayrı; tablo testi (faz x olay x aktör) (H19).
- [ ] `ActorKind` olay kaynağı zorunlu, varsayılan yok; `answered_by` tespiti ortamdan sessizce `owner` olmaz (`mem:cops-answer-on-behalf`) (H19).
- [ ] Hold/olumsuz sahip cevabı paused/done projeyi AÇMAZ (`1bcd270`, `80b554e`, `mem:hold-answer-reopens-paused`) (H19).
- [ ] Hiçbir yolda sahip kararını dolanma: reddedilen cevap içeriği direktif olarak geçmez (`b7f51c2`) (H19, H13).
- [ ] Nag/bildirim "kime yönelik, o eyleyebilir mi" kontrolü; "bildirildi" kalıcı depoda (mem:nag-must-reach-actor) (H8).
- [ ] `LoopGuard` (aynı imza N tekrar → dur + tek bildirim) ve üstel geri çekilme tüm yeniden denemelerde (`f8740ff`, `e9f3f39`) (H8).
- [ ] Marker tarama kod bloğu/alıntı/yer tutucu/cümle içi anmayı saymaz; satır başı; corpus testi (`fcc8a05`, `a50ada6`, `8cf9730`) (H6).
- [ ] Teslim sonucu doğrulanır; `send failed` sebep kodlu (`dialog_blocked:<kind>`) (`a1372a2`) (H9, H20).
- [ ] Yıkıcı eylem hedefi kilit İÇİNDE, `exact` ile çözülür; belirsizse hiçbir şey (`0f007f2`, `8c82125`) (H7).
- [ ] Alt ajan/busy/diyalog açıkken direktif, devir, restart ertelenir (`subagent_active`, `_send` koruması) (H4, H19).
- [ ] Kota/bağlam eşikleri tek kaynak; paused/done projede otomatik devir/restart yok (`6e2a57f`, `c90affc`) (H19).
- [ ] Soru kimliği tam; `answer` cevaplanmışı ezmez (`--force`) (`c31803d`, mem:question-id-full) (H7, H19).
- [ ] Uzak projeye yazım: "dosya yok" ≠ "okunamadı"; geçici hata `persist_retry`; bildirim eşikleri (`5a24e0e`) (H10).
- [ ] Beyin girdisi: ASK ve rutin soruların hangisini gördüğü yazılı, test (`mem:brain-blind-to-ask-questions`) (H19).

### 2.7 Review çekirdeği (reviewer, doğrulama, aktarım)
- [ ] Koşu süreç dışı/detached; `recover_on_start` canlıyı sahiplenir, biteni dosyadan işler; restart testi (D:223, review dersleri §2) (H11).
- [ ] Kurtarma kendi hatası: sahiplenmede `.io.jsonl` silinmez, sonsuz `running` yok (`81bccf6`) (H2, H11).
- [ ] Gövdesiz/başlıksız rapor `error`, bulgu kaydı yok (`c34395e`) (H9).
- [ ] Kota/limit taraması modelin KENDİ metnini taramaz (`d6d5a0e`); `hit your usage limit ... try again at` kota bloğu (`ca9a717`) (H4).
- [ ] Bulgu tekilleştirme anahtarı: yol normalizasyonu, Markdown bağlantılı `where`, Türkçe İ/I (`412f5d3`, `ae0fe1d`, `fa5102d`); aynı raporun bulguları asla dup (`57b9417`) (H6).
- [ ] Durum zincirinde bilgi kaybı yok (exported olunca verified/refuted silinmesin) (review dersleri §6) (H3).
- [ ] Gizli değer: `redact_secrets` varyant corpus'u (tırnaklı, kaçışlı, DSN, JSON, `sk-proj`) ve dışa aktarma öncesi tarama TOCTOU yok (`aee9a43`, `09ee5d4`) (H12, H2).
- [ ] Dışa aktarma hedefi: `dest_guard` hata durumunda kapalı, GitLab `internal` private sayılmaz, push öncesi remote görünürlüğü taze (`2e24a72`, `c0a27ac`) (H13).
- [ ] Aktarım doğru depoya (`export_root`), silinmiş worktree'ye gitmez (review dersleri §6) (H7).
- [ ] Geçici dosya adları benzersiz, `O_EXCL`, 0600; `git` çağrıları `-C <kök>`, `--literal-pathspecs`, stderr loglanır (`c315274`, `81e88c2`, `b092a74`) (H2, H20).
- [ ] Uzak proje bulgusu doğrulama sürücüsü var; "yerel klasör yok" sessiz atlanmaz (`06bb269`, `83b738f`) (H10).
- [ ] Üretim ≠ düzeltme: backlog eşiği (`review_backlog_max`) ve düzeltilen oran izlenir (L1) (H19, H21).
- [ ] Log gürültüsü: tekrarlayan "not ready/no target" olayları tekilleştirilir (H20).

### 2.8 Terminal/WS (panel terminali, relay, push)
- [ ] Gerçek iki istemciyle e2e: tarayıcı + Python `websockets` (ping 20 sn); sessiz bağlantı 60+ sn canlı, Ping→Pong (`506d77b`) (H18).
- [ ] Zaman aşımı hatası bağlantıyı "ölü" saymaz; okuma görevi iptal güvenli (D:1978) (H1, H18).
- [ ] Relay/consumer `is_alive` ve sessizlik watchdog'u; ölü relay yeniden kurulur, son kare tekrarlanmaz (`4c21cb5`, `b7f5f49`, `b472fb1`) (H3, H18).
- [ ] WS push ve REST poll çakışmasında taze olan kazanır (zaman damgası/sıra no) (`f732002`) (H3).
- [ ] Çok kullanıcıda süzülmüş durum yayını boş/yarım durumda çökmez; WS bileti kimliğe bağlı (`7aec7a8`) (H13).
- [ ] Giriş: `ok:true` gelmeden komut kutusu temizlenmez (`6a7629a`) (H9).
- [ ] Mirror boyutu: tmux istemcisi bağlıysa boyut uygulanmaz/reddedilir; yenileme ekran kilitliyken yapılmaz (CLAUDE) (H4).
- [ ] Alternate-screen ve scroll davranışı sağlayıcı/host farklarıyla (D:1351) fixture/e2e (H4).
- [ ] `close_timeout`, in-flight dedup işareti TTL'li (`d8991c5`, `033eb96`) (H1, H3).
- [ ] Çıktı yoklama sıklığı değiştirmeden önce TICK maliyeti ölçüldü (D:837) (H8, H21).

### 2.9 Dosyalar (files API, yükleme, yazma, yeniden adlandırma)
- [ ] Tüm yollar `SafePath`; `..`, mutlak, NUL reddi; symlink izlenmez (`28c4439`, `c4718f7`) (H17).
- [ ] `write_text` UTF-8 olmayanı reddeder (`bad_encoding`), CRLF korunur, izin korunur, setuid/setgid taşınmaz (`411a403`) (H5).
- [ ] Geçici ad hedef adını içermez (`NAME_MAX`), benzersiz, aynı dizinde, fsync (`4ab0ca4`, `99e24a2`) (H2).
- [ ] Sıfır bayt/eksik gövde mevcut dosyayı boşaltmaz (`0f5f64e`: `write_upload` sıfır baytlı gövdeyi reddeder) (H5).
- [ ] `rename`: hedef varsa `RENAME_NOREPLACE`; link+unlink düşerse yeni bağ geri alınır (`0f226ca`) (H2).
- [ ] Belirsiz ad (2+ aday) 409, rastgele seçim yok (`2c85284`) (H7).
- [ ] İndirme `Content-Disposition` ASCII-güvenli (`0ef723c`) (H5).
- [ ] Bilet kipi `/readfile/`: çift CSP yok, bozuk bilet 404, `.txt`/`..` reddi; çerez yetkisi bilet yoluna bulaşmaz (`18a5112`, `c034b75`) (H13, H17).
- [ ] Uzak yazım: `create` bayrağı, "dosya yok" ≠ "okunamadı" (`5a24e0e`) (H10).
- [ ] Yarım uzak yükleme tam temizlenir (`ed1c95d`) (H2, H10).

### 2.10 Oturum yaşam döngüsü (start, stop, adopt, handover, close)
- [ ] Hedef çözümü kilit İÇİNDE, `Unique` kanıtı ile (`0f007f2`, `2ad3bb2`) (H7).
- [ ] `adopt`: kuru ön doğrulama eski oturum ÖLDÜRÜLMEDEN önce, tüm sağlayıcılarda (`387db56`, `b88ab07`) (H9).
- [ ] `stop` + devir: açık `ho:true` asla sessizce yok sayılmaz; `exact` devri engellemez; ho+force 400 (`9ba3ed3`) (H9).
- [ ] Uzak devir+kapat: host durumu okunamazsa KAPATMA; her sonuç `diag.log`'a (`f35deff`) (H10, H20).
- [ ] Devir işareti yalnız satır başında, yalnız asistan satırında; transkript `sid` ile (`b7022bc`, `eeb9340`, `1f2b531`) (H6, H7).
- [ ] Devir/kapat başarısız eylemi yeniden dene, art arda N başarısızlıkta dur (`12abd9a`, `43fcf43`) (H8).
- [ ] Yeni sohbet adı çakışması/yarışı ve başarısız `_new_chat`'te kayıt temizliği (`ed1c95d`, `086b60b`, `df6f1af`) (H2, H7).
- [ ] Başarısız start'ta günlük tavan payı hemen geri verilir (`78b5f23`) (H9).
- [ ] `ho_halted`: paused/done projede otomatik devir/yeniden açma yok (`6e2a57f`) (H19).
- [ ] Restart sırasında yarım iş (self_verify thread, doğrulama) kurtarma testi (H11).
- [ ] Kapanış: tam ad, K5 `closed` olayı, kimlik iş parçacığına bağlı (`0a33582`) (H7, H13).

### 2.11 Federasyon (uzak host, hosts.json, relay, deploy)
- [ ] Uzak çağrı sonucu `Remote<T>{Ok, Unreachable, Stale, Unsupported}`; yıkıcı eylem yalnız `Ok` (`f35deff`) (H10).
- [ ] SSRF: host adresi canonical + unspecified/loopback/private tablo; menzil loopback istisnası yalnız `extra_urls` (`906a1c7`, `fbe2f79`) (H17).
- [ ] HTTPS'ten düz HTTP'ye sessiz düşüş yok (`5df4930`) (H13).
- [ ] Devre kesici + geri çekilme; probe başarısında sıfırlanır; uzak yavaşlık host'u suçlamaz (`28ae865`, `e16eacc`, `3bb2c0b`) (H8, H10).
- [ ] Yetenek yoklaması (`/api/session/facts`) ve eski sürüm için zarif metin (`474e3bd`) (H10).
- [ ] Yeni uç: route tablosu = host-routed liste = yetki eylem tablosu (eşitlik testi) (`733373f`, `b7051f4`) (H10, H14).
- [ ] Federasyon deploy: iki remote push, `ff-only`, servisin kendi yorumlayıcısıyla import/smoke, sonra restart; bağımlılık eksiği (protobuf) testi (D:2142) (H10, H11).
- [ ] Uzak host çağrısı açık, uzun zaman aşımı; kısa adım + marker (ortak pano, meşgul shell, pager) (`mem:remote-deploy-and-panel-verify`) (H10).
- [ ] İmzalı kimlik iletimi: istemci başlığı güvenilmez, imza ve gövde özeti (≤4 MiB) doğrulanır (R2-1 dersi) (H13).
- [ ] Hosts.json oku-değiştir-yaz kilitli; db kipinde bayat dosya değil DB (`131c187`, `ba78a54`) (H2, H3).
- [ ] Uzak WS bağlantıları `close_timeout` ve push akışı sessizlik watchdog'u (`d8991c5`, `dbd0456`) (H18).

---

## 3. Birleştirme öncesi genel gözden geçirme listesi (en çok 20 madde)

- [ ] 1. Hedef çözümü `Unique` kanıtlı mı; hiçbir yıkıcı eylem önek/"en yeni" tahminiyle çalışmıyor mu (H7)?
- [ ] 2. Her dosya/belge yazımı `atomic_write` ya da transaction; çok yazarlı belgede kilit sözleşmesi var mı (H2)?
- [ ] 3. Belirsiz/kurulamayan/okunamayan durum hiçbir yolda `Allow`, "başarı" ya da "yok" olmuyor mu; `Unavailable` ayrı mı (H13, H10, H9)?
- [ ] 4. Eylem sonucu doğrulanıyor mu (`Delivery`/`Outcome`); NEGATİF test var mı (H9)?
- [ ] 5. `let _ =`, `.ok()`, `unwrap_or_default()`, `expect` ile hata yutma/panik yok; yutulan her hata sayaç/log taşıyor mu (H9, H20)?
- [ ] 6. Önbellek/ayar/sır açılışta bir kez okunup bayatlamıyor mu; hata `last_good`'u ezmiyor mu (H3)?
- [ ] 7. Her `loop`/yeniden deneme/bekleme sınırlı mı (süre/deneme/geri çekilme); bildirim/uygulama durumu kalıcı mı (H8)?
- [ ] 8. Dış CLI/TUI davranışı fixture ile sabitlenmiş mi; `Unknown` ekranda gönderim yok mu (H4)?
- [ ] 9. Her alt süreç/bağlantı/görevin sahibi ve kapanışı belli mi (Drop/kill+wait, boşaltılan stderr, zaman aşımlı çağrılar); fd sızıntı testi var mı (H1)?
- [ ] 10. Girdi sınırları: boş token, negatif/dev uzunluk, NaN/inf, bozuk UTF-8, tip hatalı JSON için test var mı (H5)?
- [ ] 11. Metin işaret/ad ayrıştırma tek modülde, corpus'lu ve Python altın vektörleriyle eşit mi (H6, H14)?
- [ ] 12. Python ile paylaşılan kural/tablo/yol (query parse, strip, state_dir, eylem tablosu) altın vektör + diferansiyel testle eşitlendi mi; `$HOME` doğrudan kullanımı yok mu (H14)?
- [ ] 13. Sırlar `Secret<T>` ile mi; log/argv/URL/çerezde sızıntı yok; kimlik başına "yetkisinin ötesini alamaz" matrisi var mı (H12, H13)?
- [ ] 14. Yol/adres girdileri `SafePath`/canonical IP denetiminden geçiyor mu; symlink/`..`/`::ffff:` testleri var mı (H17)?
- [ ] 15. Vekil/WS davranışı kullanıcı yolundan e2e doğrulandı mı (erken ret + keep-alive, Ping→Pong, mount matrisi, taze profil) (H15, H18, H21)?
- [ ] 16. Yeni uç/route eklendiyse tüm tablolar (route, host-routed, yetki eylemi) eşitlik testinden geçiyor mu (H10, H14)?
- [ ] 17. Testler yalıtılmış mı (`TestEnv`, port 0, RAII temizlik); test sonrası canlı durum dizini değişmedi mi (H16)?
- [ ] 18. Uzak host için sürüm/yetenek, devre kesici ve "deploy edilmeden uzağa ulaşmaz" notu var mı; deploy smoke testi planlı mı (H10, H11)?
- [ ] 19. İkili sürümü (`GIT_SHA`) görünür mü; canlı = main HEAD kontrolü ve geri dönüş (`*.prev`) adımı belli mi; restart sırasında yarım iş kurtarılıyor mu (H11)?
- [ ] 20. Performans/kök neden iddiası ölçüm ya da kanıt satırı taşıyor mu; `--dry-run` gerçekten yan etkisiz mi; Python'a yeni özellik yazılmadı mı (commit-gate) (H21)?

---

## Ek: en önemli beş ders (kısa)

1. Hedefi tam ve kilit içinde çöz; "en yakın eşleşme"ye hiç güvenme (H7). En ağır sonuçlar buradan: yanlış oturumu öldürmek (D:2079), yanlış transkriptten karar.
2. Belirsizlik kapalı yöne düşer (H13, H10). Rust auth review'unun P1/P2'lerinin hepsi "kurulamadı/okunamadı/istemci başlığı" açık yöne düşmesiydi (R1-1, R2-1, R2-2, R2-4).
3. Aynı kuralı iki dilde tutma; tutmak zorundaysan altın vektör ve diferansiyel test (H14). `?token=`, `strip()`, `::ffff:`, `$HOME` farkı bir günde dört fix üretti (26 Kas).
4. Başarıyı kanıtla, eylem sonucunu tipte taşı, hatayı yutma (H9, H20). "delivered", "devir bitti", "temiz ok" yalanları en uzun süre fark edilmeyen hatalardı (`955bd20`, `b7022bc`, `f35deff`).
5. Kaynakların sahibini ve sınırını belirle: süreç, bağlantı, yazma kilidi, döngü (H1, H2, H8). Sızıntı ve yarış hataları ancak canlıda, kullanıcı ısrarıyla bulundu (D:1953, D:1978).
