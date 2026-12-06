# Rust geçişi hızlı faz (26 Kas 2026, cops)

Dayanak: `docs/rust-strangler-plan.md` (onaylı, TBD#266), `docs/rust-strangler-inventory.md`, `docs/rust-auth-plan.md`.
Sahip (26 Kas): "işleri parçala, istediğin kadar worktree ve cli ile başla; amaç bu hafta hızlıca bitirip Rust'a geçmek".

## Ölçek (26 Kas ölçümü)
- Python çekirdek `py/claudeops`: 155 dosya, ~67.400 satır. Testler ~64.500 satır. Enterprise Python ~8.900 satır.
- En büyükler: `web_steward.py` 8.797, `web.py` 6.983, `steward.py` 6.253, `web_review.py` 3.687, `watch.py` 2.237, `review.py` 1.813, `web_hosts.py` 1.760, `periodic.py` 1.397, sağlayıcılar (~4.500).
- Rust bugün ~8.000 satır: `cops-proxy` 5.285 (ön kapı, mount, RouteHook), `cops-auth`, `cops-local` (salt okuma), `cops-metrics`, `cops-progress`, `commit-gate`, `copsd`; enterprise `copsd-ent`, `cops-ent-auth`, `dalgic`, `danis`.
- Canlı: copsd önde (D0), Python iç portta (28765). Yerel Rust uç: yalnız `GET /api/steward/questions`. Auth A1-A6b kodda, canlıda değil.

## İlke
- Strangler sürer: her uç Rust'ta `RouteHook` ile cevaplanır, Python fallback olarak kalır; uç başına `force_proxy` ile geri alınır.
- Paralel çalışmanın ön koşulu ORTAK SÖZLEŞMELER (Dalga 0). Bunlar birleşmeden izler başlarsa aynı şeyi üç kez yazarlar.
- Doğruluk ölçütü: PARITE. Aynı isteği Python (28765) ve Rust'a verip JSON farkı 0 (izinli alan listesi hariç). Python testleri Rust'a tek tek taşınmaz; parite koşucusu + Rust birim testi.
- Python'a yalnız hata düzeltmesi (mevcut kural). Geçiş süresince Python'a yeni özellik YOK.
- Her iz ayrı worktree + ayrı dal; birleştirme `main`e `--ff-only` ya da rebase; birleştirmeyi cops yapar (kapı: `cargo test` + `cargo clippy -D warnings` + parite).

## Dalga 0: temel (paralel, 1-2 gün)
| İz | Worktree / dal | Kapsam | Yazabileceği yollar |
|---|---|---|---|
| W0-a durum | `claudeops-wt-rs-state` / `rs/state` | yeni crate `cops-state`: durum dizini çözümü (`CLAUDEOPS_DIR`, test yalıtımı), `claudeops.db` docs tablosu OKU+YAZ (`statedocs` semantiği: db_ready belgeleri DB, diğerleri dual; ayna dosya yazımı), `settings.json` okuma (varsayılanlarla), `roster.tsv`/`models.tsv`, `instances`; Python ile byte-düzeyi parite testleri | `rust/crates/cops-state/**`, `rust/Cargo.toml` members satırı |
| W0-b tmux | `claudeops-wt-rs-tmux` / `rs/tmux` | yeni crate `cops-tmux`: `tmux_backend.py` karşılığı (capture-pane + `strip_ansi`, `_exact` hedef, `pane_is_masked_input`, send-keys/literal, `;` ile biten argv kaçışı, copy-mode'a sokmama), oturum listesi; Python ile parite | `rust/crates/cops-tmux/**`, members satırı |
| W0-c kapı | `claudeops-wt-rs-gate` / `rs/gate` | `cops-proxy`/`copsd`: çoklu RouteHook kaydı (önek tablosu), `force_proxy` listesi (dosya + SIGHUP), `/api/front/stats` fallback sayacı (uç başına); yeni `cops-parity` ikilisi (istek listesi -> iki uca -> normalize JSON diff, izinli alan listesi) | `rust/crates/cops-proxy/**`, `rust/crates/copsd/**`, `rust/crates/cops-parity/**`, members satırı |
| W1-pre süreç | `claudeops-wt-rs-proc` / `rs/proc` (oturum rsproc) | `cops-procscan`: /proc taraması, CLI süreçleri, transkript yolu, token toplamı | `rust/crates/cops-procscan/**` |
| W1-pre sağlayıcı | `claudeops-wt-rs-prov` / `rs/prov` (oturum rsprov) | `cops-providers`: spawn argv/env, effort/model kuralları (saf) | `rust/crates/cops-providers/**` |
| W1-pre değnekçi çekirdeği | `claudeops-wt-rs-stew` / `rs/stew` (rsstew) | `cops-steward-core`: steward.py saf kararları | `rust/crates/cops-steward-core/**` |
| W1-pre review çekirdeği | `claudeops-wt-rs-rev` / `rs/rev` (rsrev) | `cops-review-core`: review.py saf çekirdek | `rust/crates/cops-review-core/**` |
| W1-pre federasyon | `claudeops-wt-rs-hosts` / `rs/hosts` (rshosts) | `cops-hosts`: web_hosts istemcisi, kademeler, devre kesici | `rust/crates/cops-hosts/**` |
| W0-d envanter | alt ajan (Sonnet), worktree yok | `rust-strangler-inventory.md` sınıflama: her uç için durum sahibi, akış/WS, enterprise kancası, hangi ize düştüğü | yalnız `docs/rust-strangler-inventory.md` |

`rust/Cargo.toml` members satırı üç izde de değişir: çakışma birleştirmede elle çözülür (tek satır).

## Dalga 1: uç aileleri (Dalga 0 birleşince, paralel)
- T1 durum: `/api/status` + `/ws` yayını, `/proc` taraması (psutil karşılığı), K3 süzgeci, `/api/instances`, `/api/diag`, `/api/periodic` GET.
- T2 terminal: `/api/term/*`, `/ws/term`, `/api/ws-ticket` (bilet deposu), `web_term_lite`.
- T3 dosya: `/api/files/*`, `/readfile/`, `/api/snapshot`, `/api/audio`.
- T4 oturum yaşam döngüsü: `/api/start|stop|close|handover|compact|retire|adopt|register|edit|new-chat|live-model|live-effort|context`, `spawn` + sağlayıcılar (claude, codex, agy, copilot, ucli, shell), `kill.py` semantiği, `trust_dialog`.
- T5 federasyon: `web_hosts` (rest/ws/grpc kademeleri, devre kesici, imzalı başlıklar), `/api/hosts`.
- T6 CLI: `cops` ikilisinin Rust'a geçişi (komut komut; Python CLI aynı adla sarılır).
  - [ ] (TBD#371/4, sahip 26 Kas) `cops front on/off` taşınırken: port ayrıştırma (`--internal` iki noktasız, sayı olmayan, `[::1]`), yabancı porta vekillik (drop-in varken başka süreç), geri sarma yokluğu; ayrıntı `docs/rs-gate-eslik.md` "Python hatası?" 4-6 (dal `rs/gate`).

## Dalga 2
- T7 periyodik + kullanım (`periodic`, `session_usage`, `model_usage`, `usage`), ayarlar POST, `/v1/*`, ucli/ajan/orch uçları, Uzak Masaüstü vekili.
- T8 reviewer (`review.py` + `web_review.py`; TBD#357 durum dosyası ekiyle).
- T9 enterprise Python (~8.900 satır) -> `copsd-ent`; auth A7 (sahiplik, kota, host_acl, fwd).
  - [ ] (TBD#371/5, sahip 26 Kas) eklentiye giden başlıklar her erişimde harf duyarsız olsun (`front.py` `_H` yalnız `get`); ayrıntı `docs/rs-gate-eslik.md` "Python hatası?" 7.

## Dalga 3
- T10 değnekçi (`steward.py` + `web_steward.py` + `mcp_steward` + `/q/`): en son, ~15.000 satır, canlı filoyu yönetir.
- Uzak hostlar: musl derleme + ulak_31/yuhem kurulumu (D-uzak).

## Bu hafta gerçekçi hedef
Dalga 0 + Dalga 1 T1-T3 canlıda Rust, T4-T6 kodda. Dalga 2-3 bu haftaya sığmaz (değnekçi tek başına web.py.nin iki katı). Kota kısıt DEĞİL (sahip 26 Kas: sıfırlama var): Dalga 0 birleşince 6 iz birden açılır.

## Oturum kuralları (her iz)
- Ana oturum Sonnet 5.5 medium; tasarım/zor parça Opus alt ajanda; Fable yok.
- Yalnız tablodaki yollara yaz; Python'a dokunma (parite için okuma serbest); `main`e push etme, kendi dalına push et; bitince `STEWARD-DONE` yerine cops'a "BİRLEŞTİRMEYE HAZIR: <dal> <commit>" yaz.
- Testler: `cargo test -p <crate>`; Cargo hedefi `~/.cargo-target`; canlı durum dizinine yazan test YASAK (geçici dizin).
- İlerleme ve kararlar dalın `docs/rs-<iz>.md` dosyasında (dal ile birleşir).

## Sahip eki (26 Kas akşam)
- Canlıya alma PARÇA PARÇA: iz testleri bitince cops birleştirir ve canlıya alır (uç uç, `force_proxy` ile geri alınabilir).
- Aynı anda istenen kadar iz; ayrı yapılabilecekler hızla çıksın.
- Python tecrübesi yansısın: `docs/rust-lessons-from-python.md` (hata sınıfları + iz kontrol listeleri) her izde ZORUNLU.
- Birleştirme kapısı (cops): `cargo test` + `clippy -D warnings` + parite + kapsam (diff yalnız izin verilen yollar) + BAĞIMSIZ Opus gözden geçirme (taze ajan, yalnız diff + ders listesi; iz oturumunun gerekçesi verilmez). Bulgu varsa iz düzeltir, kapı yeniden koşar.
- Tüm rs* oturumları değnekçi `iso`da kayıtlı (owned), faz planned, Sonnet medium.
- İŞLEVCE EŞLİK (sahip 26 Kas): Rust, Python'un yaptığından eksik olamaz. Her izde `docs/rs-<iz>.md` eşleme tablosu: kapsanan Python modüllerinin HER işlevi/sınıfı/sabiti/regex'i (ast ile) ve ilgili HER Python test durumu -> Rust karşılığı + parite testi ya da "kapsam dışı: neden, hangi iz". Kapıda cops tabloyu ast çıktısıyla karşılaştırır; eksik satır = birleştirme yok. Python davranışı hatalıysa sessiz düzeltme yok: işaretle + sahibe sor.
- Python hatası bulunursa (sahip 26 Kas, rsstate ilk örnek): Rust güvenli davranır VE aynı düzeltme Python'a ayrı 'fix:' commit'i + test olarak girer; eşlik korunur. Her durum STEWARD-ASK ile sorulur.
- KALICI KURAL (sahip 26 Kas 22:1x): Rust izinin bulduğu Python hatası VARSAYILAN olarak Python ve Rust'ta ayrı fix + testle düzelir, belirsizlikte kapalı yön (reddet). İz bunu SORMADAN uygular, TOBEDECIDED'a kayıt düşer. Sahibe YALNIZ canlı davranışı görünür değiştirenler sorulur: değnekçi teslimi, oturum açma/kapama, veri göçü ya da kimlik değişimi, kurulum, harcama. Rutin sorular cops tarafından sahip adına bu kurala göre cevaplanır.
