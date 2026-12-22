# rs-c6c: C6c dalgası uygulama planı (14 Ara 2026, rs-prov)

Kapsam: `/v1`, `/api/ucli/*` (approvals POST, `ucli-resume`), `/api/agents/*`, `/api/orch/*`, `/api/io/*`. Sözleşme ve vektör kodları
`docs/rs-ep-c6c-rest.md` (UA*, V*, O*, IO*). Kurallar: anahtar KAPALI, canlı yok, Python'a özellik yok; her dilim bağsız saf çekirdek +
gerçek uygulayıcı + Python paritesi; copsd bağı copsdev'de ve C5a 7 gün temiz olmadan yok. TBD#529 (2)(3) cevabı (sahip, 12 Ara 18:4x,
`TOBEDECIDED.md` #529): `/v1` ve approvals POST + `ucli-resume` normal sırayla geçer, çift yazma/çift sürdürme tasarımda kapatılır (tek yazar, kilit).
Doğrulama: `rust/crates/copsd/Cargo.toml` bu crate'lerin hiçbirine bağlı değil (grep 14 Ara: `cops-ep-ucli|v1|orch|agents`, `cops-turns` yok).

## 1. Durum tablosu

| Aile | Kodda olan (doğrulandı) | Eksik | copsd bağı ön koşulu |
|---|---|---|---|
| `/api/ucli/*` GET + `io` okumaları | `cops-ep-ucli` `GET_PATHS` 11 yol (`src/lib.rs:575`), `io/{providers,sessions,history}` (`lib.rs:584-609`), `metrics`/`compare` + `MEASURE_PATHS` (`lib.rs:590`, `metrics.rs`, `compare.rs`) | `host=` uzak kolu (çağıranda, UA14), K2 (UA15) | C5a 7 gün; `cops-hosts` `consts.rs` yol listesi |
| `/api/ucli` küçük yazanlar | `post.rs:316` `POST_PATHS` = `ask`, `checks-mode`, `checks` (`post_checks.rs`, 114 POST vektörü, `docs/rs-prov.md` "devamı 15") | `LockError` Rust'ta 500 (Python `_lock_busy`) | C5a 7 gün |
| `/api/ucli/approvals` POST + `ucli-resume` | `cops-providers/src/real/approval.rs`: `dir_for`, `register`, `register_suspended` (306), `set_state` (334), `pending` (381), `recover_resuming` (390); başlık 6-7: "cevap yazma, sürdürme, koşu listeleme YOK" | `answer`, `begin_resume`, `set_result`, `_mark_consumed`/`_consumed`, `list_runs`, `_live_resumes`, `_recover_at_boot` (Python `py/claudeops/ucli_approval.py` 179-358), sürdürme koşucusu (`ucli_client.py:753`), POST planlayıcısı (`web.py` 6754-6770) | dilim 1-3 + §3 TBD kararı |
| `/api/io/ask` | `cops-providers/src/real/oneshot.rs` `OneShot::chat_once` (212), `oneshot` (321) | POST planlayıcısı (gövde, `_key_env_refusal`, PROC-07 çakışma reddi) | dilim 4 |
| `/v1` | `cops-ep-v1`: saf zarflar (`lib.rs`), `chat.rs` planlayıcı (13 senaryo parite), `real_turn.rs` `PaneTurnIo`, `real_host.rs` `RealV1Host` + `NameLocks` (56); `cops-turns` (34 senaryo) | `RealV1Host` resolve/models/wait için parite ya da uçtan uca kuru koşu YOK (`docs/rs-prov.md` "devamı 20"); süreçler arası oturum kilidi YOK | dilim 5; ön kapı 401'inin `/v1` JSON zarfı (`v1_error`) olması (rs-ep-c6c-rest §B.3, doğrulanmadı) |
| `/api/orch/*` | `cops-ep-orch` C0-C3: `lib.rs` `OrchState`/`reserve` (122-139, diskte `briefing|working|deciding` denetimi), `start.rs`, `dispatch.rs`, `runner.rs`, `remote_wait.rs`, `host.rs` `RealOrchHost`; `cops-orch-core`, `cops-orch-store` (O14 db/dual parite) | `OrchEnv` üretim uygulayıcısı (async `cops-hosts` için runtime tutamacı + `Federation`: copsd işi, `docs/rs-prov.md` "SON DEVİR 3" madde 1); yerel yol gerçek tmux paritesi YOK | copsdev; açık `working` koşu denetimi (S-C3) |
| `/api/agents/*` | `cops-ep-agents` A0 okuma (`lib.rs`), A1 `write.rs`, A2 `start.rs`, A3 `lifecycle.rs` (`ReapMode` Off/Shadow/Active), `real_env.rs`, `real_ops.rs` | yok (saf+gerçek tamam) | `start` C5b canlı olmadan geçmez; #526 cevabı: `parent_closed` C5c'den önce ya da aynı sürümde, önce gölge (`TOBEDECIDED.md` #526) |

## 2. Dilim sırası (her biri tek commit, bağsız)

1. **Onay defteri yazan yarı** (`cops-providers/src/real/approval.rs`): `list_runs(uid, all_users)`, `answer` (doğrulama: `DECISIONS`,
   `edit` + `edited_arguments`, 64 KiB, `MAX_NOTE_BYTES` 4 KiB, id biçimi, süre), `begin_resume` (`suspended -> resuming` + `argv_resume`
   döner, consumed işareti varsa `None`), `set_result`, `mark_consumed`/`consumed`. Hepsi mevcut `lock()` (`approval.rs:255-270`) altında.
   Kabul: çapraz parite (Python yazar Rust okur, Rust yazar Python okur, `index.json` + `answers/<id>.json` bayt ve 0600); UA5 hata
   metinleri bayt bayt; IO9: bir Python bir Rust süreci aynı koşuda eşzamanlı `begin_resume`, yalnız biri alır (gerçek iki süreç testi).
2. **Sürdürme koşucusu + açılış kurtarma**: `ResumeRunner` (`ucli_resume_approval` portu: kayıttaki `argv_resume` + `--resume-approval <id>`,
   `cops_providers::real::process` yeni süreç grubu, 1800 sn, zaman aşımında yalnız kendi grubu; 75 + `suspended` zinciri, sıfır dışı,
   JSON değil, sonuç yazım hatası -> consumed); `live_resumes(proc_root, uid)` + `recover_at_boot` (canlı `--resume-approval` süreci varsa
   dokunma, yoksa `recover_resuming`; `/proc` okunamazsa kapalı yön). Kabul: IO8, IO10 sahte `ucli` betiği ve sahte `proc_root` ile Python
   `ucli_resume_approval`/`_recover_at_boot` kehanetine karşı kayıt durumları eşit; testler gerçek `/proc` fd bağlarını izlemez.
3. **`POST /api/ucli/approvals` planlayıcısı** (`cops-ep-ucli/src/post.rs`, `POST_PATHS` 4): kayıt yok ya da `state != suspended` 409,
   `answer` hatası (`pending`/`expired` geçen 409, diğeri 400), başarıda `{"ok":true,"state":"resuming"}`; sürdürmeyi BAŞLATMAZ, yalnız
   `UcliEnv::start_resume(run_key, id)` ister (iş parçacığını çağıran açar). Kabul: `tests/probe_post.py` gerçek `do_POST` kehanetine UA4-UA6
   vektörleri (durum + gövde + `answers/` dizin listesi + başlatma çağrı günlüğü).
4. **`POST /api/io/ask`** (D1; `cops-ep-ucli`ye ya da ayrı modül): gövde doğrulama, `api_key` hemen `ApiKey`e sarılır, `api_key_env` reddi,
   PROC-07 (aynı adlı canlı filo oturumu), `OneShot::chat_once` 90 sn. Kabul: IO4-IO7 gerçek `do_POST` kehaneti, sahte `ucli`; anahtarın hiçbir
   gövde/günlük/Debug çıktısında geçmediği ayrı test.
5. **`/v1` tek yazar kilidi + uçtan uca kuru koşu**: `RealV1Host::lock` = mevcut `NameLocks` + süreçler arası `flock` (§3); `copsd/tests/c5bc_e2e.rs`
   kalıbıyla özel tmux soketi `cops-test-*`, sahte CLI, sahte transkript. Kabul: V2-V4, V10, V11 (iki Rust süreci aynı ada serileşir, farklı ad beklemez).
6. **Orch yerel yol kuru koşusu + açılış bekçileri**: `RealOrchHost` yerel gönderim/bekleme (push_check dahil) özel tmux soketinde; saf
   `open_runs(store)` (açık `briefing|working|deciding`) ve `open_resumes(store)` (`resuming`) denetimleri copsdev'in restart/etkinleştirme
   betiği için. Kabul: O8 (gönderim öncesi iptal), O9 push, O16 bildirim sayısı gerçek pane ile; denetim işlevleri birim testli.

`OrchEnv` üretim uygulayıcısı ve tüm rota kayıtları copsdev'dedir (dilim değil).

## 3. Tek yazar + kilit tasarımı

İki katman: **rota düzeyi** (bir uç aynı anda tek sürece verilir) ve **veri düzeyi** (iki süreç aynı belgeye ancak ortak `flock` altında yazar).

| Uç | Durum yeri | Kilit | Python ile aynı anda yazma riski nasıl kapanır |
|---|---|---|---|
| approvals POST, `ucli-resume`, açılış kurtarma | `<CLAUDEOPS_DIR>/ucli_approval/index.json` + `<run_key>/answers/<id>.json` (`ucli_approval.py:26,36`) | `<CLAUDEOPS_DIR>/ucli_approval/index.json.lock` `flock` (Python `atomic_json.file_lock` 234, Rust `real::lock::FileLock` `approval.rs:255`; başlık `approval.rs:1-2` "aynı flock") | `begin_resume` kilit altında ATOMİK `suspended -> resuming` + consumed işareti: kim önce alırsa o sürdürür, ikinci `None`. Python açılış kurtarması `/proc`ta `--resume-approval` argv'li canlı süreç görürse dokunmaz (`ucli_approval.py:264-292`), Rust'ın başlattığı çocuk da bu argv'yi taşır |
| `/v1/chat/completions` | kalıcı durum yok; hedef tmux pane | Python: süreç içi `_V1_SESSION_LOCKS`; Rust: `NameLocks` + öneri `<CLAUDEOPS_DIR>/v1_locks/<sha256(ad)>.lock` `flock` (0600, `O_NOFOLLOW`) | Rota düzeyi: etkinleştirme açıkken `/v1/*` yalnız Rust. Geçiş anında Python'da süren 180 sn'lik tur ile ilk Rust turu aynı pane'e yazabilir: copsd yeniden başlatması Python'u durdurmaz. Kapanış: geçiş penceresinde Python `/v1` boşta mı ölçülür (`diag` `v1_chat_*` son 180 sn) |
| `/api/orch/*` | `orchestration/runs/<id>.json` (statedocs, db_ready'de DB), bellek `_ACTIVE_RUN_ID`/`_WAITING` | Python `_LOCK` süreç içi; Rust `OrchState` süreç içi | `reserve` diskte etkin koşu görürse reddeder (`cops-ep-orch/src/lib.rs:122-139`), Python da aynı. Kalan yarış: iki sürecin aynı anda `start`ı (ortak kilit yok): rota düzeyi ile kapanır; `start`, `cancel`, `result` AYNI anda geçer (bellek durumu bölünmez, rs-ep-c6c-rest §C.5) |
| `/api/io/ask` | `.ucli/chat/<oturum>.jsonl` (ucli yazar) | ucli kendi | aynı oturuma iki çağrı Python'da da kilitsiz; davranış aynı kalır |

**Etkinleştirme dosyaları** (öneri adlar, `session_hook.rs` kalıbı, durum dizininde, copsd AÇILIŞINDA okunur, varsayılan KAPALI, geri dönüş
`front_force_proxy` + SIGHUP): `front_ucli_approvals` (approvals POST + sürdürme + Rust açılış kurtarması TEK birim), `front_v1`
(`/v1/models` + `/v1/chat/completions`), `front_orch` (`/api/orch/*` hepsi), `front_io_ask`. Geri dönüşten ÖNCE açık `resuming`/`working` yok denetimi (dilim 6).

**TBD (sahip kararı, öneri):** Etkinleştirme dosyası açıkken Python ne yapsın?
- (a) Python'a dokunma (öneri). Veri düzeyi koruma zaten ortak: approvals için `flock` + atomik geçiş + consumed + `/proc` taraması yeterli;
  `/v1` ve orch için rota düzeyi + geçiş penceresi ölçümü. Python'a satır eklenmez (commit-gate istisnası gerekmez).
- (b) Python o uçlarda dosyayı görünce 409 ya da "Rust'ta" yanıtı verir. Kazanç yalnız iç porta (28765, loopback + token) doğrudan gelen
  istekleri kapatmak; maliyet Python değişikliği (`Python-exception` + sahip onay satırı, ajan yazmaz).
Öneri (a); Python `/v1` turuna ortak `flock` eklemek de (b) sınıfıdır, gerekmedikçe yapılmaz.

## 4. Riskler / tuzaklar

1. **Çift sürdürme:** Rust `begin_resume` Python ile AYNI kilit dosyasını almazsa iki ucli süreci koşar. Dilim 1 kabulü gerçek iki süreçli test
   olmadan geçmez; `real::lock` yolu normalize edilmeli (Python `file_lock` `abspath`+`normpath`, `atomic_json.py:240`).
2. **Restart'ta ölen sürdürme:** copsd yeniden başlatması 1800 sn'lik çocuğu öldürebilir; `claudeops-front.service` `KillMode` değeri
   DOĞRULANMADI. Ölürse kayıt `resuming`de kalır; Rust açılış kurtarması şart (dilim 2).
3. **Onay defterine yazan başka yol:** `register` yalnız `ucli_chat_once(approval_run_key=...)` içinde (`ucli_client.py:608`); 14 Ara grep'inde
   Python'da bu argümanı veren çağıran yok, Rust `oneshot.rs:223` destekliyor. Yeni çağıran eklenirse aynı kilit kuralına uymalı.
4. **`/v1` dış sözleşme:** OpenAI istemcileri; 401 zarfı ön kapıda HTML/boş dönerse kırılır (V13). Token günlüğe girmez.
5. **Yanlış oturuma yazma:** `/v1` `model` adı `term_resolve(lang=en)` ile (ön ek tek canlıysa kabul); orch katılımcısı tam ad. Değiştirme.
6. **Blokaj:** `/v1` 180 sn, `io/ask` 90 sn, orch 900 sn x tur: `spawn_blocking`/ayrı iş parçacığı; copsd restart'ı süren isteği keser (mesaj teslim edilmiş olabilir).
7. **Büyük transkript:** `/v1` 0,5 sn'de bir `last_exchange` okur; sondan okuma kuralı (CLAUDE.md 29 Kas) Rust `chat.rs`te doğrulanmalı.
8. **Derleme/birleştirme:** her Bash çağrısında `CARGO_TARGET_DIR=~/.cargo-target/rs-prov`, `CARGO_BUILD_JOBS=4`; `rust/Cargo.toml` üye satırları
   birleşmede çakışabilir; `post_endpoints_match_python` ~3,5 dk (arka planda); sahte `ucli` betiği ETXTBSY verebilir (serileştir).

## 5. Dalga 4 bağ dilimleri (22 Ara 2026, rs/prov-w4)

Durum ölçümü (22 Ara, `origin/main` 65cfb192): §1 tablosundaki saf + gerçek çekirdekler kodda; `copsd` bunların HİÇBİRİNE bağlı değildi
(`copsd/Cargo.toml`'da `cops-ep-ucli|v1|orch` yoktu). Bağ dilimleri, her biri kapalı anahtarlı ve ayrı commit:

1. **`/api/ucli/*` + `/api/io/*` GET okumaları** (`copsd/src/ucli_hook.rs`, anahtar `front_ucli_read`, KAPALI): `cops_ep_ucli::GET_PATHS`
   11 yol. `RealUcliEnv` paylaşılan `SessionSvc`in üstüne kurulur (`rt.probe()`, `rt.models` süreç başına TEK model önbelleği, yazılabilir
   `StateDocs`); `Paths` `session_hook::paths_of` ile ortak. Python'a bırakılanlar: `host=<uzak>` (yalnız Python'un `proxy_get` yaptığı beş yol:
   `checks`, `checks-mode`, `metrics`, `metrics/sessions`, `compare`), imzalı iletim (`x-cops-fwd*`), çok kullanıcı kipi (`approvals` görünürlüğü
   kişiye bağlı), `--dist`/HOME yok. Test: `copsd/tests/ucli_read_route.rs` (kapalıyken davranış aynı dahil) + `ucli_hook` birim testleri;
   planlayıcıların Python paritesi `cops-ep-ucli` testlerinde. Geri dönüş: dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
   `/api/status/{metrics,metrics/sessions,compare}` (Rust'a özgü eşler) bu kancada DEĞİL.
2. **`POST /api/ucli/{ask,checks,checks-mode}`** (aynı `front_ucli_read` anahtarı, `ucli_hook::UcliWriteHook`, `may_pass_body`): gövde 2 MiB sınırlı JSON
   NESNESİ olmalı (değilse Python 400 verir: kanca `None`); `checks`/`checks-mode`te gövdede `host` uzaksa ya da metin olmayan doğru değerse Python
   (`proxy`); imzalı iletim Python. Çağıran `uid="panel"` (tek kullanıcı, Python `p is None`), `ip` = istemci adresi. `approvals` POST, `io/ask` bağlı DEĞİL
   (§2 dilim 2-4: sürdürme koşucusu + `with_scan` önce). Test: `copsd/tests/ucli_read_route.rs` `post_*` (kapalıyken aynı davranış dahil).
3. **`POST /api/ucli/approvals` + `ucli-resume` + açılış kurtarması** (AYRI anahtar `front_ucli_approvals`, KAPALI; `ucli_hook::register_approvals`):
   `plan_approvals_post` cevabı yazar, `RealUcliEnv::start_resume` `ResumeRunner`ı arka plan iş parçacığında koşar (1800 sn, kendi süreç grubu).
   Kayıt koşulları: tek kullanıcı, oturum çekirdeği kurulabilir ve `ResumeOwner::claim` (durum dizininde beklemesiz `flock`, süreç ömrü boyunca)
   alınabilir; alınamazsa (başka süreç tutuyor) Python cevaplar. Kayıtta `recover_approvals_at_boot` bir kez koşar (canlı sürdürme ya da `/proc` okunamazsa koşmaz).
   **KillMode ölçümü (22 Ara):** `claudeops-front.service` `KillMode=control-group` (Python web birimindeki `process` DEĞİL): front restart'ı sürdürme
   çocuğunu öldürür; kayıt `resuming`de kalır, sonraki açılışta kurtarma `suspended`a geri alır, cevap diskte durur (yeniden cevaplanabilir). Birimi
   değiştirmedim (canlı). Açma ön koşulları (copsdev): `guards::open_resumes` boş olmalı; Python web restart'ı `resuming` satırı yazılmışken ama
   çocuk henüz başlamamışken denk gelirse Python kurtarması aynı onayı geri alabilir (pencere milisaniye; Rust tarafı `ResumeOwner` ile tek).
   Test: `copsd/tests/ucli_read_route.rs` `approvals_*` (kapalıyken Python, okuma anahtarından bağımsız, 409 `run is not suspended`, sahiplik çakışması).
4. **`POST /api/io/ask`** (AYRI anahtar `front_ucli_ask`, KAPALI; `UcliWriteHook::io_ask`): `RealUcliEnv::build_env` artık `with_scan(cops_procscan::Config::for_dirs(home, durum))`
   verir (PROC-07: aynı adlı canlı filo oturumu reddi `/proc` taramasıyla; verilmezse hiç canlı oturum görülmezdi). Doğrulama (provider/cwd/prompt/PROC-07) alt süreçten ÖNCE ve
   200 + `ok:false`; `api_key` gövdeden hemen `ApiKey`e sarılır, hiçbir yanıtta geçmez (testle doğrulandı). Alt süreç en çok 90 sn: kanca `timeout()` 120 sn (vekil varsayılanı 60).
   Python'a bırakılanlar dilim 2 ile aynı (nesne olmayan gövde, imzalı iletim, çok kullanıcı, `--dist` yok). Gerçek `ucli` ile uçtan uca deneme YAPILMADI (anahtar/ağ gerektirir;
   `OneShot::chat_once` parite testleri `cops-providers`te); canlıya almadan önce sahte `ucli` ile kuru koşu önerilir.
   Test: `ucli_read_route.rs` `io_ask_*` (kapalıyken Python, kendi anahtarı, doğrulama alt süreçsiz, anahtar sızmaz).
5. **`/v1/chat/completions` + `/v1/models`** (`copsd/src/v1_hook.rs`, anahtar `front_v1_local`, KAPALI) — **DOĞRULANMADI (22 Ara, devir anı):** kod + `copsd/tests/v1_route.rs`
   yazıldı, `cargo check` sıradaydı, testler HİÇ koşmadı. Tasarım: `RealV1Host` (kuru koşusu cops-ep-v1/tests/dry_run.rs'te var, süreçler arası `flock` var) üstüne
   `CopsdV1Env` (procscan + Instances + cops-tmux); `pass_unauthorized()` ile kimliksiz istek Python'a düşer (OpenAI 401 zarfı Python'da, C6c riski (2) böylece kapanır);
   nesne olmayan/bozuk gövde ve imzalı iletim Python'a; kanca süresi 420 sn (tur 180 + kilit bekleme 210).
   Kilit isteğin gelişinden 210 sn içinde alınamazsa mesaj GÖNDERİLMEDEN 429 (Python sınırsız bekler); aynı anda en çok 128 sohbet iş parçacığı tutar. Açma ön koşulu: `guards::open_runs` boş.

## 6. `/api/orch/*` copsd bağı (`copsd::orch_hook`) — YAZILDI, henüz DERLENMEDİ (22 Ara)

- Altı uç birlikte: `GET runs|run`, `POST start|cancel|draft|result`. Etkinleştirme `front_orch` (varsayılan KAPALI).
- Ön koşullar (biri eksikse hiçbir şey kaydedilmez): tek kullanıcı, `front_status`, `front_poller_shadow`, `--dist` + HOME.
- `/api/status` `orch.active`: Python dilimi `OrchSlice` ile ezilir (`cops_ep_orch::active_summary`, paylaşılan
  `RouteCtx::orch_state`). Status o an Python'a düşerse `active` `null` görünür.
- `cops-orch-core` artık `cops-steward-core`e bağlı değil (`pyfold.rs`): `preserve_order` copsd'ye girmez.
- Python farkı (bilinen): tek vekil kod birimli ya da 512'den derin JSON Rust'ta ayrışmaz ve Python'a gider; `start` orada koşu açabilir.
- Geri dönüş: açık koşu yokken (`guards::open_runs`) `front_orch` sil + restart.
- copsd restart'ı: port alındıktan sonra `orch_hook::recover_at_boot` (`front_orch` KAPALI olsa da) yarım koşuları `failed` yapar, YALNIZ `runs/<id>/copsd.owner` işaretli
  (copsd'nin başlattığı) olanları; Python'a düşen koşulara dokunmaz. Python'un kendi `recover_at_boot`ı da
  işaretli koşuyu atlar: web restart'ı copsd'nin canlı koşusunu `failed` yazmaz.
- Açmadan önce: derleme + `tests/orch_route.rs`, sonra gerçek tmux'ta yalıtılmış bir `start` denemesi (rota testi koşu BAŞLATMAZ).
- `start`, diskte canlı görünen koşuyu (Python'un başlattığı; son kaydı `worker_timeout` + 300 sn'den yeni) de etkin sayar. Tersi YOK: Python
  copsd'nin koşusunu bilmez, `front_force_proxy` sonrası süren Rust koşusu iptal edilemez ve itilen sonucu reddedilir; geçişten önce `guards::open_runs` boş olmalı.
