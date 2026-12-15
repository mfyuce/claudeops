# rs-ep-status: `/api/status` + `/ws` Rust'a (D2a hazırlığı)

Dal `rs/state`, taban `main` `3cd02f98`. Canlıya alınmadı; D2a-1 (bölüm 5), D2a-2 (bölüm 6) ve D2a-3 (bölüm 7) kodda. Alan alan döküm salt kod okumasıdır;
Rust karşılıklarının davranış eşliği doğrulanmadı.

## 1. Bugünkü maliyet (canlı, 5 Ara 2026 akşamı, strangler planı bölüm 7)

Yöntem: `claudeops-web` ve `claudeops-front` için `/proc/<pid>/stat` farkı, 3 x 60 sn; `GET /api/status` loopback.
Açık panel sekmesi sayısı denetlenmedi (yani "boşta" ölçümü değildir). `/ws` ilk itme süresi ölçülmedi.

| Ölçü | Değer |
|---|---|
| Python CPU (kendi / alt süreç), 3 pencere | %26,4/4,9 · %13,3/4,1 · %8,7/1,0 |
| Python RSS | 699 - 794 MB |
| copsd-ent CPU / RSS | %0,03 - 0,05 / 36 MB (bütçe 20 MB: AŞIYOR, nedeni incelenmedi) |
| Yanıt | 158 592 bayt; 196 açık, 26 kapalı, 7 emekli satır; 2 uzak host (`sessions` 126 KB) |
| 1 istemci p50 / en uzun (Python iç port; copsd üstünden) | 576 / 882 ms; 555 / 840 ms |
| 2 istemci | 818 / 1016 ms; 841 / 1026 ms |
| 8 istemci (40 istek) | 5156 / 11144 ms; 4162 / 5671 ms |

Bütçe "Python'un en az 5 katı iyi p50": tek istemcide hedef yaklaşık 110 ms ve altı.

## 2. Engeller

1. **Yalnız Python belleğinde olan alanlar**: `steward.last_tick|recent|ownership_conflicts`, `orch.active` (aktif koşu
   kimliği), `ext_routes`, eklenti ilanları (`fwd`), `build.running|started_at`, `server_started_at`,
   `diag.web_pid|web_uptime_seconds|skipped`.
2. **Uzak birleştirme**: `web_hosts._cache`i poller dolduruyor; steward, orch, `/api/hosts` de okuyor. İki poller =
   `hosts.json`a iki yazar.
3. **Durum yolu yazıyor**: tmux `@cops_ctx` push, `agy_sids`, TSV DB gölgesi, snapshot göçü, `remote_desktop` yetim
   temizliği (süreç öldürebilir).
4. **Python yayını sürer**: gRPC akışı ve steward tick'i `_status_payload`ı ayrıca çağırır. `/ws` taşınsa da CPU kazancı
   bunlar kadar eksik kalır (tick payı ölçülmedi).
5. **Uyandırma**: `notify_status_changed` Python içinden (POST'lar + arka plan thread'leri) tetikleniyor; copsd'ye kanal yok.
6. **Güvenlik**: `settings.byok` maskelemesi Rust'ta yok (taşınırsa ilk yazılacak ve testlenecek şey); K3 süzgecinin Rust
   karşılığı yok.

## 3. Öneri: melez geçiş

copsd yerel kısmı kendisi kurar; bellek alanlarını Python'un loopback + ön kapı gizlili tek bir iç ucundan
(`/api/_internal/status-slice`, `/api/_internal/authz` kalıbı) alır; dilim alınamazsa istek tümüyle Python'a vekillenir.
Bu uç Python'a yeni koddur: **sahip onayı gerekir** (D2a-3'ün ön koşulu).

| Dilim | İçerik | Canlı etki | Ön koşul |
|---|---|---|---|
| D2a-1 | `cops-ep-status`: saf dosya alanları (ayar maskeleme, etiketler, `closed`/`retired`, tünel, snapshot, `usage_state`, orch taslak/son koşular, periodic özetleri), Python'a karşı parite testi | yok (rota kaydı yok) | yok |
| D2a-2 | yerel `sessions` satırları ve `diag` (`cops-procscan`, `cops-tmux`, `cops-providers`) | yok | D2a-1 |
| D2a-3 | Python dilimi (+ uzak birleştirme) + `GET /api/status` yerel cevap (`front_force_proxy` ile geri alınır) | gövde aynı | sahip onayı |
| D2a-4 | uzak birleştirme: poller'ın tek sahibi copsd (plandaki B3b) | **görünür**, uzak yoklama sahibi değişir | STEWARD-ASK |
| D2a-5 | `/ws` yayını Rust'ta | **görünür**, sekmeler yeniden bağlanır | STEWARD-ASK |

D2a-3, uzak satırlar için dilimde Python'un birleştirdiği `hosts` ve uzak satırları da taşıyabilir; D2a-4 bundan bağımsız
ertelenebilir. Çok kullanıcı açıkken (`ent_multi_user`) K3 Rust'a yazılana dek `/api/status` Python'da kalır.

## 4. Yazma yan etkileri (R2: tek yazar Python)

D2a-3'te Rust yazmaz. Python yayını ve tick'i sürdüğü sürece yazmalar orada olur; panel yalnız copsd'den okurken ve tick
kapalıyken (`ctx push`, `agy_sids`) seyrekleşir. D2a-3 kabulünde bu ayrıca denenir.

## 5. D2a-1: `cops-ep-status` (saf dosya/DB alanları)

`rust/crates/cops-ep-status`. copsd'ye BAĞLI DEĞİL, rota kaydı yok. Giriş noktası `file_slice(docs, settings, now, disk)`;
`docs` salt okuma kipinde olmalı (değilse panik). Parite `tests/parity.rs`: web.py `_status_payload()` geçici
`CLAUDEOPS_DIR`/`HOME` ile alt süreçte koşar (süreç/ağ/bellek üreticileri sahte), bu alanlar `json.dumps` baytlarıyla
karşılaştırılır; `time.time` ve `shutil.disk_usage` sabitlenir. Her Rust okumasında dizinin değişmediği denetlenir.

### Python -> Rust eşleme tablosu

Durum: **eş** (aynı sonuç, testle), **fark** (bilinçli), **hata** (Python istisna verir, Rust `StatusError`; bağlayan uç
isteği Python'a bırakmalı).

| Python davranışı | Rust | Durum |
|---|---|---|
| `settings`: `_redact_settings_for_wire(load_settings())` | `redacted_settings(SettingsReader::load())` | eş (bozuk/derin/BOM/vekil şekilleri testli) |
| `byok`: `{cli: {ENV: bool}}`, sözlük olmayan cli bloğu atılır | aynı; sözlük olmayan `byok` `{}` olur | eş (sızıntı testi) |
| `_fleet_status` + `closed`/`retired` döngüsü, `fleet_sort` (`lower`, kararlı) | `closed_and_retired` (`Roster::fleet_status`) | eş |
| `_read_tsv_raw` DB gölgesi yazar | salt okumada yazılmaz | fark (R2) |
| roster/models UTF-8 değil ya da okunamıyor | `closed` | hata |
| `labels.definitions` / `assignments` | `label_definitions` / `label_assignments` | eş |
| `labels.attach` / `key_for` | `attach_labels` / `label_key` | eş (yerel `sessions` satırlarına D2a-2 uygular) |
| dize olmayan doğru değerli `blueprint` (bozuk kayıt) anahtar olur | `local_slice` hata verir | hata (D2a-2) |
| `list(PROVIDERS.keys())` | `cli_list` | eş; eklenti sağlayıcı eklerse görünmez (doğrulanmadı) |
| `HANDOVER_MSG_DEFAULT[_EN]` | `handover_msg.json` (derleme sabiti) | eş (Python metni değişirse parite testi kırılır) |
| sistem etiketleri `labels.SYSTEM` | `system_labels.json` (derleme sabiti) | eş (aynı) |
| `_tunnel_info`; UTF-8 olmayan dosya `UnicodeDecodeError` | `tunnel_info` | eş / hata |
| `_snapshot_info` (`_load_all`: db/dual/files, legacy bellekte) | `snapshot_info` | eş; Python da göçü diske YAZMAZ (yazım yalnız `save_snapshot`) |
| `sessions`/`mirrors` uzunluğu olmayan değer, legacy UTF-8 değil | `snapshot` | hata |
| `usage_state.get` + her istisnada sabit özet | `usage_state` | eş |
| `orch.draft` (`load_draft`), `orch.recent` (`list_runs(5)`) | `orch_draft` / `orch_recent` | eş |
| bozuk run/taslak belgesinde `<yol>.corrupt` kopyası | yazılmaz | fark (R2) |
| `orphan_summary` / `disk_summary` | aynı adlar; `statvfs("/")` | eş; sözlük/uzunluk olmayan değer hata |
| `DEFAULT_DISK_CLEAN` `enabled`/`mode`/`docker` | Rust sabiti | eş (varsayılanlar boş durum testinde) |

Ortak farklar (yalnız bozuk/elle yazılmış dosya): eşlenmemiş vekil kaçışı U+FFFD olur; 512 düzeyden derin JSON bozuk
sayılır (Python `json.load` daha derinini de okur; `settings.json`da iki taraf da bozuk sayar); UTF-8 olmayan run dosyası
ADI farklı sıralanabilir.

### Atlananlar

- `orch.active`: aktif koşu kimliği yalnız Python belleğinde (bölüm 2). `file_slice` `orch`ta yalnız `draft`, `recent` verir.
- `sessions`, `diag`, `config_*`, `dups`, `layout_missing_deps`: D2a-2; `cli_options`, `ucli_cost`, `model_usage`,
  `remote_desktop`: D2a-2b (bölüm 6).

### Kabul koşusu (D2a-1)

`~/.cargo-target/rs-state/gate-logs/gate-d2a1.sh`: `cargo test --workspace --no-fail-fast` 1540 geçti, 0 kaldı, 3 yok
sayıldı; `clippy -D warnings` ve `fmt --check` temiz; dört eşleme `--check` (steward, procscan, review, hosts) temiz.
`cargo tree -e features -i serde_json -p cops-ep-status`: `preserve_order` yok. Canlı veriyle koşu yapılmadı.

## 6. D2a-2: yerel süreç dilimi

`local_slice(sources, scan, state, now, mono)`; copsd'ye BAĞLI DEĞİL. `scan` çağıranın tek `find_sessions` turudur,
`state` çağrılar arasında yaşar (`history_size` 30 sn önbelleği, boşa dönme başlangıçları). Bloklar (tmux alt süreci).

Alanlar: `config_ok|code|detail`, `dups`, `sessions`, `layout_missing_deps`, `diag.orphans|gt|
windowless|recent_fallback_count|fallback_alert|fallback_alert_window_minutes|dist`.

Satır alanları: `name`, `model`, `cwd`, `cli`, `running`, `pid`, `cpu`, `kind`, `history_size`, `registered`, `instance`,
`blueprint`, `tmux`, `no_terminal`, `idle_spin` (son ikisi yalnız kayıtsız/instance), `host`, `labels`, `label_key`;
roster eşlemesi (tam ad, sonra taban ad) ve `fleet_sort` sıralaması.

Parite `tests/local_parity.rs`: sahte `/proc` (Python tarafında psutil `PROCFS_PATH` + `open`/`readlink`/`kill`
yönlendirmesi), sahte tmux, `files` ve `db` kipleri; `find_sessions` iki dilde de gerçek koddur. CPU yüzdesi iki
tarafa da elle verilir: **CPU örneklemesinin kendisi bu testte karşılaştırılmaz.** Gerçek süreç/tmux ile koşu yapılmadı.

### Atlananlar

Satır alanlarının tamamı üretilir (D2a-2b, aşağıda). `diag.skipped`, `web_pid`, `web_uptime_seconds` Python süreç
belleğindedir (`MISSING_DIAG_KEYS`).

### D2a-2b: satır zenginleştirmeleri (`enrich.rs`)

`needs_ho`, `busy`, `usage`, `phase`, `failed_turns`, `cache`, `context`, `usage_total`, `live_model`, `live_effort`,
`ucli_flags`, `waiting_for`, `waiting_since`. Önbellek süreleri Python'la aynı (`needs_ho` 30 sn, `busy` 2 sn, `cache` ve
`context` 20 sn, `usage_total` arka planda ve ilk çağrıda `null`). Sağlayıcı okuyucuları çağıranın verdiği
`cops_providers::Live`tan gelir (ayar, yollar, G/Ç; saat o turun saati). `cops-steward-core`a bağlanılmaz:
`context_threshold` küçük kopyadır (Python'a karşı testli). Parite: `local_parity.rs` `enriched_rows` (sahte `/proc`,
tmux, transkript, ucli durum dosyası, geçici git ağacı).

| Python | Rust | Durum |
|---|---|---|
| `_context_info_cached` tmux `@cops_ctx` iter | itilmez | fark (R2) |
| `usage_total.by_family` anahtarları ilk görülme sırasıyla | abece sırası | fark (yalnız anahtar sırası) |
| `needs_ho` / `usage` ekleri istisnada `null` / ham sözlük | Rust yolu hata vermez; her zaman hesaplanır | fark |
| `usage` sayaçları ve `phase` tam sayıları sınırsız | `i64`e doyurulur | fark (yalnız bozuk dosya) |
| `context`: `int()` alt çizgili/Unicode rakamlı metni de kabul eder | `null` | fark (yalnız bozuk transkript) |

### D2a-2b: kök alanlar (`root.rs`, `model_usage.rs`)

`root_slice(RootSources, now)`: `cli_options`, `ucli_cost`, `model_usage`, `remote_desktop`. `ModelSources`,
`CostLedger`, `ModelUsage` çağıranın süreç başına TEK örneğidir (TTL önbellekleri onlarda; `model_usage` ilk çağrıda
`null`). Parite `tests/root_parity.rs`: ağ yok (ucli anahtarsız sabit liste), `agy` sahte betik, sahte `/proc`, testin
kendi loopback dinleyicisi. Canlı ucli/agy listesiyle koşulmadı.

| Python | Rust | Durum |
|---|---|---|
| `remote_desktop`: yetim temizliği (pid/token silme, token'sız daemon'ı öldürme) | yok; yalnız okunur | fark (R2) |
| `remote_desktop`: panelin kendi çocuğu port açılmadan da `running` | yalnız PID dosyası + açık port | fark |
| `ucli_cost` ayar önbelleğini POST `invalidate()` düşürür | bağlayan uç `CostLedger::invalidate` çağırmalı | açık iş |
| `ucli_cost` ikinci örnek yazma dizini | çağıran `with_write_dir` vermeli | açık iş |
| `model_usage` 64 düzeyden derin proje ağacı | taranmaz | fark |
| `model_usage` `int()`in kabul ettiği alt çizgili/Unicode rakamlı metin | satır atlanır | fark (yalnız bozuk transkript) |

### Bilinen farklar

| Python | Rust | Durum |
|---|---|---|
| `config_detail`li bozuk/okunamayan `~/.claude.json` (`corrupt`, `unreadable`), BOM | istisna metni üretilemez | hata |
| `find_sessions` `agy_sids` yazabilir; TSV okuması DB gölgesi yazar; satır turu `@cops_ctx` iter | yazılmaz | fark (R2) |
| `is_tmux_backed`: psutil `parent()` çocuğundan genç "ata"yı (pid yeniden kullanımı) reddeder | `Probe::is_tmux_backed` başlangıç zamanına bakmaz | fark (yalnız yarışta) |
| boş olmayan nesne-dışı instance kaydı; UTF-8 olmayan `index.html` (bütün istek düşer) | `StatusError` | hata |
| `diag.log`da yılla başlayan ama `diaglog` biçiminde olmayan `ts` (`fromisoformat` bazılarını kabul eder) | `StatusError` | hata |
| süreç listesi okunamazsa psutil istisnası | `StatusError` | hata |
| `windowless` beklenmedik istisnada `null` | her zaman liste (sayısı bilinmeyen oturum girmez) | fark |


## 7. D2a-3: `GET /api/status` yerel cevap (`serve.rs`)

Sahip onayı TBD#477: Python'a TEK iç uç `GET /api/_internal/status-slice` (loopback + ön kapı gizlisi; aksi 404; vekil
dışarıdan `/api/_internal/*`ı zaten 404ler). Verdikleri: `server_started_at`, `ext_routes`, `extras` (eklenti ilanları),
`build`, `orch_active`, `steward`, `stewards`, `diag.{skipped,web_pid,web_uptime_seconds}` ve `remote`. `running=` sorgu
parametreleri copsd'nin kendi taramasındaki adlardır (değnekçi `brain.running`; Python ikinci tarama yapmaz), `mirror=`
aynı taramanın açık mirror pencereleri (`host:ad`).

`remote` (sahip onayı q20261205_184140_6aef): `web_hosts.merge_status`ın boş yerel yüke uygulanmışı, yani `hosts` ve uzak
`sessions`/`closed`/`retired` satırları (`mirror_open` dahil). Yalnız poller önbelleği okunur, uçta ağ çağrısı yok;
poller Python'da kalır, copsd uzak hosta istek atmaz. copsd uzak satırları yerellerin ardına ekleyip `merge_status`la aynı
anahtarla kararlı sıralar.

Yetki/süzgeç kancası takılıysa ya da uzak kısım üretilemezse `{"ok": false, "reason": "authz"|"hosts"}`.

### Etkinleştirme ve geri alma

Rota YALNIZ durum dizininde `front_status_local` dosyası varsa açılışta kaydedilir (dosya + `claudeops-front` restart).
Ayrıca şart: `--dist <depo>/py/webui/dist`, `HOME`, yerel uç yetki kancası YOK, `--instances` durum dizininde.
Geri alma: `front_force_proxy`ye `/api/status` + SIGHUP, ya da dosyayı silip restart. Canlıda dosya yok.

### Yerel cevap verilmeyen (Python'a aktarılan) durumlar

| Durum | Not |
|---|---|
| `web.token` uymuyor / yok | 401'i vekil (copsd) verir (`RouteTable::get`, diğer yerel uçlar gibi) |
| sorguda `token`, `lang`, `host=local|` dışında bir şey | kaçışlı yazım da dahil |
| iç dilim alınamadı (gizli yok, 404, süre aşımı 5 sn, 4 MiB üstü) ya da şekli bozuk | anahtar kümesi ve türler tam eşleşmeli |
| `ok: false` | 30 sn boyunca tarama bile yapılmadan aktarılır: neden kalkınca en geç 30 sn sonra yerel |
| `StatusError`, panik, kanca süresi 20 sn | |
| `front_force_proxy` | |

**copsd-ent**: `ent_multi_user` kapalıyken `EntLocalAuth` takılmaz, rota KAYDEDİLİR (bölüm 8'de izole ölçüldü; önceki
"her zaman takılı" cümlesi yanlıştı). Açıkken kaydedilmez. Canlıda yerel cevap, etkinleştirme dosyası olmadığı için YOK.

### Süreç başına tek örnekler

`ModelSources`, `CostLedger` (ayar dosyası değişince `invalidate`; `with_write_dir`), `ModelUsage`, `LocalState`,
`RealProbe`. Eşzamanlı istekler tek hesabı paylaşır; engelleyen iş `spawn_blocking`te.

Vekilde yeni sözleşme: `main`deki `RouteHook::may_pass/handle_or_pass` (yalnız panel kimlikli tablo GET'i; `None`, panik, süre aşımı = Python) ve
`cops_proxy::internal_get` (yalnız loopback `/api/_internal/*`).

### Farklar (bölüm 5-6'dakilere ek)

- Sağlayıcı okumaları ve `layout_missing_deps` copsd sürecinin ortamını/`PATH`ini kullanır; Python servisininkinden farklıysa
  `cli_options`, ucli seçenekleri ve eksik araç listesi ayrışır. Canlı birimlerin ortamı karşılaştırılmadı.
- R2: yerel cevapta Python'un durum yolu yazmaları (bölüm 4) olmaz.
- Python sayaçları (`diag.skipped`) Python'un kendi okumalarını sayar; copsd'nin atladıkları görünmez.

### Parite ve süre (izole koşu)

`unshare -rnpf --mount-proc` (ağ ve süreç ad alanı), geçici `CLAUDEOPS_DIR`/`HOME`/`TMUX_TMPDIR`, eklentiler kapalı,
periyodik işler kapalı; release `copsd` + Python paneli; 4 yerel oturum satırı (2 çalışan), 1 emekli. "Uzak" koşuda ayrıca
ad alanı içinde sahte uzak panel (200 oturum satırı; gerçek poller önbelleğe alır), ulaşılamayan ikinci host ve açık bir
mirror süreci. Betik scratch'te (`e2e/run.py`). `files` ve `db`, uzaklı ve uzaksız: anahtar ve satır sırası dahil fark
yalnız zamana bağlı alanlar (`disk_clean.free_bytes`, `model_usage.at`, `diag.web_uptime_seconds`). Uzaklıda yanıt 73 KB,
`mirror_open` doğru satırda, uzak token gövdede yok. Dış istemci iç uçtan 404.

| p50 / en uzun (ms) | Python 1 istemci | copsd 1 istemci | Python 8 istemci | copsd 8 istemci |
|---|---|---|---|---|
| `files`, uzak satırlı | 327 / 353 | 334 / 360 | 438 / 519 | 328 / 342 |
| `db`, uzak satırlı | 323 / 337 | 332 / 350 | 403 / 526 | 329 / 351 |
| `db`, uzaksız | 318 / 341 | 316 / 339 | 402 / 503 | 317 / 333 |

(1 istemci 30 istek, 8 istemci 40 istek.)

**Bütçe tutmuyor**: iki tarafın süresini de 300 ms CPU örneklemesi (`CPU_SAMPLE`) belirliyor; hedef (5 kat iyi p50) bu
örnekleme istek içinde kaldıkça olamaz (arka plan örneklemesi ayrı iş). Tek istemcide copsd uzak satırlıda Python'dan
7-9 ms yavaş (dilim aktarımı + yeniden serileştirme). Yerel oturum sayısı küçük: canlı büyüklükte ölçülmedi.

## 8. CPU örneklemesi istek dışında + canlıya alma öncesi ölçüm (`086fd62a`)

`cpu.rs`: istek son ölçümü kullanır; 1 sn'den eskiyse arka planda (tek uçuş) yenilenir; ilk istek ve 30 sn'den uzun
aradan sonrası senkron ölçer (300 ms). Yeni açılan süreç bir sonraki yenilemeye dek `0.0`. Python değişmedi.
Bölüm 7'deki "Bütçe tutmuyor" bu değişiklikten ÖNCEsidir.

İzole koşu (`unshare`, release; 214 satır: 17 çalışan oturum + transkript, 150 kayıtlı proje, 1175 instance kaydı,
200 dolgu süreci, 2 sahte uzak panel x 22 satır; yanıt 171 KB). Canlı veri DEĞİL (canlı 5 Ara: 196 satır, 160 KB).

| p50 / en uzun (ms) | Python | copsd | oran (p50) |
|---|---|---|---|
| `db`, 1 istemci ardışık (n=30) | 356 / 509 | 58 / 354 | 6,1 |
| `db`, 2 sn aralıklı (n=20) | 364 / 958 | 50 / 298 | 7,3 |
| `db`, 8 istemci (n=40) | 1327 / 1602 | 55 / 69 | 24 |
| `files`, 1 istemci ardışık | 362 / 707 | 76 / 561 | 4,8 |
| `files`, 2 sn aralıklı | 363 / 1430 | 53 / 314 | 6,8 |
| `files`, 8 istemci | 1487 / 1778 | 63 / 66 | 24 |
| `copsd-ent`, `db`, 1 istemci | 427 / 1376 | 61 / 315 | 7,0 |

- Canlı kip `db`: 5 kat bütçesi tutuyor. En uzun değer senkron ölçüm / ilk hesap.
- copsd CPU: istek başına 55-70 ms; boşta 0. RSS 30-32 MB (`copsd-ent` aynı): 20 MB bütçesini AŞIYOR. Canlı
  `copsd-ent` (eski sürüm, bu rota yok) 42 MB.
- İkili: `copsd` 6,56 -> 11,15 MB; `copsd-ent` 16,25 -> 19,45 MB (çekirdek `086fd62a`, enterprise `44f790a`).
- Parite (`cops-parity endpoints.json`, izole): 18/19 geçti; `/api/status` farkı yalnız `sessions.*.cache.age` (zaman,
  1 sn). Listenin `dynamic` alanlarına eklenmedi.
- Başsız Chrome copsd üzerinden paneli yükledi (214 satır, 2 uzak host düğmesi).
- Canlı birim ortamı: `HOME`, `LANG`, `TMUX_TMPDIR`, `CLAUDEOPS_DIR` aynı; `PATH` farklı. Bakılan 15 araçta tek fark
  `node` (web nvm 20, front `/usr/bin/node`).
- Yapılmayan: canlı veriyle çift paritesi (etkinleştirme dosyası ve web restart ister).
- Ölçüm betiği kapanışta takılıyor (sonuçlar yazıldıktan sonra `timeout -s KILL` ile sonlandı); nedeni incelenmedi.

## 9. Tasarım notu: B3b (poller sahipliği) ve D2a-4/5 (`/ws` yayını)

Durum: sahip onayı var (TBD#480); sıra **B3a'dan sonra** (`rs/tmux`, terminal yazma/oturum kontrolü). Uygulama B3a `main`e
girmeden başlamaz. Bu bölüm yalnız plandır; kod yok.

### 9.1 Neden bu sıra
- B3b (uzak yoklama sahibi) ve `/ws` yayını aynı veriye dayanır: `web_hosts._cache`. Önce yoklamayı taşımadan yayını taşırsak
  copsd her 2 sn Python'dan iç uç ile veri çeker (şimdiki melez), kazanç yarım kalır.
- B3a önce, çünkü uzak oturum aksiyonları (`proxy_action`, terminal girdisi) aynı host havuzunu ve kimlik imzalamayı kullanır;
  iki izin aynı dosyada (`web_hosts.rs` eşi) çalışması çakışma getirir.

### 9.2 Adımlar (her biri ayrı commit, kapı yeşil, kendi geri dönüş anahtarı)
1. **B3b-0 ölçüm**: şimdiki poller maliyeti (iki host, `fetch_remote_status` süresi, push tier oranı), `hosts.json` yazar
   sayısı. Çıktı: bütçe (poller CPU/RSS, `_cache` yaş dağılımı).
2. **B3b-1 salt okuma Rust yoklayıcı (gölge)**: copsd uzak hostları kendi önbelleğine çeker, Python poller SÜRER; iki önbellek
   karşılaştırılır (`cache.age` hariç eşit olmalı). Yazan yok. Anahtar: `<durum dizini>/front_poller_shadow`.
3. **B3b-2 sahiplik devri**: Python poller kapanır (`poller_owner=rust` dosyası), Python `web_hosts.get_cached` iç uçtan
   (`/api/_internal/hosts-cache`, loopback + gizli) okur; steward/orch/`/api/hosts` tüketicileri değişmez. `hosts.json`ın tek
   yazarı copsd. Push tier (WS/gRPC tüketici) ve H3 `_push_seq` yarış kuralı Rust'ta aynen taşınır.
4. **D2a-4 uzak birleştirme**: `/api/status` uzak satırları copsd'nin kendi önbelleğinden birleştirir (`status-slice` artık
   uzak alan taşımaz). Python tarafında `merge_status` yalnız iç uca hizmet verir.
5. **D2a-5 `/ws`**: copsd `/ws` bağlantılarını kabul eder (şimdi vekil), yayın döngüsü 2 sn + `notify_status_changed` uyandırması.
   Uyandırma kanalı: Python POST sonrası copsd'ye `POST /api/_internal/status-wake` (loopback + gizli); kanal koparsa 2 sn
   döngü yeter. Çok kullanıcı kipinde (K3 süzgeci) `/ws` Python'da kalır.

### 9.3 Görünür değişiklikler (sahibe)
- Uzak host yoklamasını yapan süreç değişir; hosts.json'a yazan süreç değişir.
- Açık panel sekmeleri `/ws` taşınırken bir kez yeniden bağlanır (otomatik).
- Aksi davranış değişmez; uzak host satırlarının yaşı (`cache.age`) yoklama sıklığı kadar oynar.

### 9.4 Ölçüm (her adımda, canlıdan önce izole)
- `/api/status` p50 ve CPU (şimdiki: Python 356 ms, copsd 58 ms).
- `/ws` 8 sekme: yayın CPU (Python tick payı bu işte ilk kez ölçülür), RSS, ilk kare gecikmesi.
- Poller: tur süresi, hata sayacı, `hosts.json` yazım sayısı, iki host kesintisinde davranış.
- copsd RSS bütçesi 20 MB; şimdi 30-32 MB (bkz. bölüm 10); yeni özellik bunu daha da büyütmemeli.

### 9.5 Geri dönüş
- Her adımın kendi anahtarı: `front_poller_shadow` sil → gölge kapanır; `poller_owner` sil + web restart → Python poller geri
  gelir; `front_status_local` sil → `/api/status` Python'a döner; `/ws` için `front_force_proxy`. Hiçbiri veri taşımaz,
  `hosts.json` yalnız tek yazarlıdır (geçiş anında yazar değişimi kilit altında: eski yazar kapandı kanıtı beklenir).
- Python tarafı kodu silinmez; kaldırma ancak 24 saat sorunsuz canlı + sahip onayı sonrası.

### 9.6 Açık noktalar
- `_status_payload` gRPC akışı ve steward tick'inde de çağrılıyor; `/ws` taşınsa da Python bunları sürer (bölüm 2, madde 4).
  Bunların da Rust'a taşınması ayrı iş; kazanç ölçümü 9.4'te.
- Uzak host kimlik imzası (`web_hosts._signed_headers`) Rust eşi B3a ile gelir; B3b ondan yararlanır.

## 10. copsd RSS: 28 MB nereden (ölçüm, 6 Ara)

İzole koşu (214 satır, 100 istek sonrası, `copsd` release 11,1 MB): `VmRSS` 28,1 MB = `RssAnon` 18,0 MB + `RssFile` 10,0 MB; 11 iş parçacığı.
- `RssFile` ikilinin kendi sayfaları (paylaşılır, sayfa önbelleğinden gelir); yığın büyüklüğüyle ilgisi yok. 20 MB bütçesi
  `VmRSS` olarak okunursa aşılır, `RssAnon` olarak okunursa (18 MB) tutar.
- `MALLOC_ARENA_MAX=2` fark etmedi (28,0 MB): bellek arena parçalanması değil. 
- Anon 18 MB'ın baskın kalemleri (ölçülmedi, sıralı varsayım): 171 KB yanıtın JSON ağacı ve tamponları, model kullanımı taraması,
  tokio/hyper tamponları. Daha dar bir dökümü gerekirse `heaptrack` ile ayrı iş.
- Karar için sahip sorusu: bütçe `VmRSS` mi `RssAnon` mu. Öneri: `RssAnon` (dosya sayfaları çekirdek tarafından geri alınabilir).

## 11. Canlı açma denemesi (6 Ara 17:3x, copsdev, çekirdek `5c7918e9`): AÇILMADI, geri alındı

`front_status_local` + front restart ile canlıda (194 oturum) açıldı, ölçüldü, dosya silinip front yeniden başlatıldı.
- Parite (8765 Rust / 28765 Python, JSON yapısal): 35 fark, hepsi zamana bağlı (`sessions.*.cache.age`, `sessions.*.cpu`
  örnekleme, `model_usage` sayaçları, `disk_clean.free_bytes`, `*uptime*`, `usage_state.*.age_secs`). Başka fark yok.
- Hız: Rust p50 ~190 ms (ilk istek 2,4 sn, soğuk), Python 1,0-1,3 sn (yaklaşık 5-6 kat). Bütçe tutuyor.
- **RSS tutmadı**: `copsd-ent` 9-19 MB iken açılınca VmRSS 142-146 MB (RssAnon 130 MB), yük altında artmıyor (VmHWM 157 MB).
  Bütçe 20 MB (RssAnon bile 130 MB). Nedeni incelenmedi (şüphe: 157 KB yanıtın `serde_json::Value` ağaçları + dilim aktarımı).
- Karar (sahip kuralı "RSS tutmazsa açma"): kapalı bırakıldı. Açmak için önce RSS nedeni bulunmalı (kendi kopya sayısı, akış
  yazımı) ya da sahip bütçeyi `VmRSS` 150 MB'a gevşetmeli (Python panel 700+ MB; net kazanç var, TBD).
- Geri dönüş anahtarı: `~/.claude/claudeops/front_status_local` (yoksa kapalı) + `claudeops-front` restart.

## 12. RSS nedeni bulundu ve giderildi (6 Ara 17:5x, rsstate)

Ölçüm: `rust/crates/cops-ep-status/examples/rss_probe.rs` (gerçek durum dizinini SALT okur, sahte Python dilimiyle
`StatusHook`u 4 kez koşar; `DIST=<repo>/py/webui/dist`). Bulgu `valgrind --tool=massif` (`CARGO_PROFILE_RELEASE_STRIP=false`)
ile: zirve yığının %100'ü `periodic::load_state` -> `statedocs::read_file` (19,5 MB dosya baytı) + `Json::parse` ağacı.
- **Neden:** `periodic_state.json` canlıda 19,5 MB; 18,4 MB'ı `chat_backup.manifest` (başka işin kaydı). `/api/status` yalnız
  `orphan_watch` + `disk_clean` ister ama `orphan_summary` ve `disk_summary` belgeyi İKİ KEZ, tamamını ağaca çeviriyordu
  (istek başına ~60 MB ağaç + 19 MB bayt, x2). glibc arenaları serbest bırakılan belleği süreçte tuttuğu için `RssAnon` düşmüyordu.
- **Düzeltme:** `topkeys.rs` dosyayı 64 KB parçalarla akıtır, istenmeyen üst düzey değerleri ağaç kurmadan atlar, yalnız
  istenenleri `Json::parse_lossy` ile okur; sonuç dosya imzasına (ino, mtime, boyut) göre önbelleklenir. Akış yolu yapıyı
  doğrulayamazsa (yok/yarım/UTF-8 değil/üst düzey nesne değil) ESKİ tam ayrıştırmaya düşer. Bilinen fark: ATLANAN değerin iç
  sözdizimi (`nul` gibi) doğrulanmaz; Python yazıcısı geçerli JSON yazdığı için kabul edildi.
- **Sonuç (aynı ölçüm, release):** VmHWM 142,7 MB -> 30,8 MB; kararlı `VmRSS` 130,7 -> 25,0 MB; `RssAnon` 121,9 -> 16,2 MB
  (20 MB `RssAnon` bütçesi TUTUYOR; `VmRSS` 20 MB'ın üstünde: dosya sayfaları 8,8 MB, ikili 11 MB). 4 istekte artış yok.
- Kök neden Python tarafında da var: `chat_backup.manifest` durum belgesine yazılmamalı (18 MB; Python her `load_state` çağrısında
  okur). Ayrı iş (TODO: copsdev/Python `periodic` manifest'i ayrı dosyaya).
- Açık kalan: kalan 16 MB `RssAnon` kalem dökümü ölçülmedi (B3b başlarken `rss_probe` ile bakılacak).

### 11.1 Karar ve canlı açılış (6 Ara 17:2x-18:2x, sahip kararı, copsdev)

Sahip: bellek bütçesi `VmRSS` 150 MB; `/api/status` ŞİMDİ açılsın, rsstate paralelde belleği düşürecek.
- `front_status_local` oluşturuldu + front restart (17:2x). Parite canlı çift: yalnız zamana/canlı etkinliğe bağlı alanlar
  (Python'un kendi iki çağrısı arasında da fark çıkıyor). `/api/front/stats` `/api/status` `local` artıyor, `fallback` 0.
- 10 dk gözlem: panik/`route_hook_failed` 0; VmRSS 138 -> 155,7 MB'ta durdu (bütçe 150 MB'ı ~6 MB aşıyor, sahibe bildirildi,
  dosya açık bırakıldı). Başsız Chrome paneli yükledi (HTML+script), oturum satırı sayımı yapılmadı.
- Sonra çekirdek `6fbefd9c` (rs/stew + rs/prov) ile yeniden dağıtımda dosya kaldı (VmRSS ilk dakikada 92 MB).
- Geri dönüş: `rm ~/.claude/claudeops/front_status_local` + `claudeops-front` restart.

## 13. B3b-0 ölçüm ve B3b-1 gölge yoklayıcı (6 Ara 18:5x-19:3x, rsstate)

### 13.1 B3b-0: şimdiki poller maliyeti (canlı, salt okuma; iki host: yuhem, ulak_31)
- Kademe: ikisi de **ws** (gRPC yok). Push kare aralığı ort. 2,3-2,5 sn, kare boyu 25,6 KB (yuhem, 17 oturum) ve 31,9 KB
  (ulak_31, 24 oturum). Python kare başına `_parse_ws_status_frame` + `_finalize_remote_result` CPU 0,76-0,86 ms
  => iki host için toplam ~0,7 ms/sn (**çekirdeğin %0,07'si**). `_record_poll_result` 0,05 ms. Poller CPU'su ihmal edilebilir:
  B3b'nin kazancı CPU değil, `/api/status` uzak birleştirmesi ve `/ws` yayınını Rust'a taşımanın ön koşulu olması.
- REST yedeği (WS düşünce): `/api/status` tek istek 0,6-0,9 sn (loopback yönlendirmeli tünel), 25-32 KB; host'lar eşzamanlı.
- `_cache` verisi: host başına ~30 KB JSON (iki host ~60 KB). RSS etkisi ihmal edilebilir.
- `hosts.json` yazarları: yalnız kullanıcı eylemleri (`add/update/remove`, `hosts.py:377,411,422`) ve adres terfisi
  (`promote_base_url`, kalıcı yazım). Poller kendiliğinden yazmıyor (dosya mtime'ı saatlerce eski). Tek yazar kuralı B3b-2'de
  terfi yazımını Rust'a verirken önem kazanır.
- Bütçe önerisi (B3b-2 için): poller RSS <= 6 MB `RssAnon`, CPU <= %0,2; `cache.age` tabanı push aralığı (2,5 sn).

### 13.2 B3b-1: gölge (`cops-ep-hosts::shadow`, `copsd` `register_poller_shadow`)
- Anahtar: `<durum dizini>/front_poller_shadow` (açılışta bakılır; kapatmak = dosyayı sil + front restart). `front_hosts_local`
  kaydı açıkken ve imzalı iletim dosyaları (`fwd_keys.json`, `ent_fwd_policy`) YOKken kurulur.
- Rust `cops-hosts::Federation`ı (REST + WS/gRPC push + kademe yoklayıcı) kendi `StatusBook`una yazar. YAZMAZ: `promote` ve
  `note_switch` boş, `hosts.json` salt okuma. Python poller aynen sürer (uzak panellere ikinci bir `/ws` istemcisi bağlanır).
- Görünüm: `GET /api/poller-shadow[?full=1]` (panel kimlikli; token/adres içermez): host başına `ok/error/tier/fail_streak/
  last_ok_at/last_try_at/build_running/counts`, `full=1` satırları da verir. `poller.{alive,age_secs,restarts}`.
- Ölçüm (`examples/shadow_probe.rs`, 25 sn, canlı hosts.json): iki host da `ws`, `ok`; satır sayıları Python ile aynı
  (17/4/2 ve 24/2/0). `full=1` karşılaştırması (Python `/api/status` `sessions/closed/retired` host satırları, `cache.age`/`cpu`
  hariç): `closed`/`retired` birebir; `sessions` yalnız `mirror_open` farkı (Python `merge_status`ın birleştirme anında
  eklediği yerel alan, poller verisi değil); `cli_list`/`cli_options` eşit; `disk_clean`/`orphan_watch` yalnız canlı
  kayma (`free_bytes`).
- Süreç: RssAnon 3,7 MB, VmRSS 10 MB (probe, 25 sn; poller + 2 WS).
- **Bulgu (düzeltildi):** `orphan_watch.last_end` Python 1796572203.3721395, Rust ...397 (1 ULP): serde_json varsayılan ayrıştırıcısı
  `float_roundtrip` olmadan kayıyor. `cops-hosts` ve `cops-ep-hosts` serde_json'a `float_roundtrip` eklendi; test
  `status::float_roundtrip` önce kırmızı (bit farkı), sonra yeşil. Özellik copsd ikilisine yayılır (hızlı yol yalnız yavaşlar,
  davranış doğru).
- Kabul (B3b-2'ye geçmeden): canlıda en az 24 saat gölge açık; `/api/poller-shadow?full=1` ile Python `/api/status`
  karşılaştırması (betik: `scripts/poller-shadow-compare.py`) tutarsa; panik/`poller_restarts` 0; RssAnon <= 6 MB artış.

## 14. D2a-4 / D2a-5 / C3 (6 Ara 19:5x-21:xx, rsstate; hepsi kodda, canlıda KAPALI)

**D2a-5, B3b-2'ye bağlı DEĞİL.** `/ws` kare gövdesi `/api/status` gövdesinin AYNISIDIR (canlı doğrulama: Python `/ws` ilk karesi ile
`/api/status` aynı anahtar kümesi, aynı sıra, aynı boyut). Rust `/ws`, `/api/status` kancasının hesabını paylaşır; uzak satırlar
Python dilimindeki `remote`tan gelir (bugünkü gibi). Gölge verisi (D2a-4) yalnız bir iyileştirmedir, `/ws` için ön koşul değil. B3b-2
(poller sahipliği) `hosts.json` yazarını ve uzak yoklamanın tek sahibini değiştirir; `/ws` bundan etkilenmez. Sonuç: B3b-2'nin
24 saatlik gözlemi D2a-5/C3'ü BEKLETMEZ.

### 14.1 D2a-4: uzak satırlar Rust önbelleğinden
- Anahtar: `<durum dizini>/front_status_remote` (açılışta; `front_poller_shadow` da şart, `front_status_local` zaten şart).
- `StatusConfig::remote: Option<Arc<dyn RemoteRows>>`; kaynak `Shadow::remote_rows` = `cops-hosts::StatusBook::merge_status`
  (Python `web_hosts.merge_status`ın aynası, parite haritası `cops-hosts/tools/mapping.py`) boş yüke uygulanmış hâli.
  `mirror_open` için fleet taramasının `"host:ad"` kümesi, sıralama için `fleet_sort` kullanılır.
- Güvenli düşüş: poller canlı değil, son tur 20 sn'den eski ya da kayıtlı bir host'un önbelleği yoksa `None` => Python diliminin
  `remote` değeri kullanılır (gölge bozulunca `/api/status` kendiliğinden Python verisine döner). Python dilimi hâlâ çağrılır
  (Python'a yeni kod eklenmedi, Y3); uzak kısmı yoksayılır.

### 14.2 D2a-5: `GET /ws` Rust'ta (`cops-ep-status::wsstatus`)
- Anahtar: `<durum dizini>/front_ws_local` (açılışta; çok kullanıcıda kayıtlanmaz). Geri dönüş: dosyayı sil + front restart, ya da
  `front_force_proxy`a `/ws` + SIGHUP. Açık sekmeler bir kez otomatik yeniden bağlanır.
- Python ile birebir sözleşme: tek paylaşılan yayıncı görevi, 2 sn tick, YALNIZ dinleyici varken hesap; `_comparable` (cpu,
  `diag.web_uptime_seconds`, `diag.gt.uptime_seconds` hariç, anahtar sıralı); değişmediyse 30 sn heartbeat; yeni bağlantı kendi
  anlık karesini alır (Python gibi yayıncının ilk turu bir kez daha iter); yavaş istemci yalnız en SON kareyi görür (watch kanalı);
  ilk sessizlikte ping, ikincisinde kapanış (`WsCfg::idle`); kimlik: bilet (Rust deposu, yoksa Python iç ucu) ya da `web.token`.
  İmzalı iletim başlığı (`X-Cops-Fwd*`) varsa Python'a bırakılır.
- Test (`tests/ws_status.rs`, gerçek vekil + gerçek WS istemcileri): yetkisiz reddi, ilk kare bayt bayt, değişimde <= 1 tick,
  değişmeyende sessizlik, iki istemci (biri ayrılınca öteki sürer), dinleyicisiz hesap YOK, `_comparable` kuralı.

### 14.3 C3: uyandırma köprüsü (`cops-proxy`, `Proxy::with_waker`)
- Python'a aktarılan `POST` yanıtı `200` + `application/json` + `Content-Length <= 64 KiB` ve gövde `{"ok": true, ...}` ise
  yayıncı uyandırılır (gövde istemciye aynen gider; akışlı ya da büyük yanıtlar dokunulmadan geçer). Python `_json_notify` yalnız
  listelenmiş uçlarda bildirir; burada `/api/*` POST'larından yüksek frekanslı/mutasyon olmayanlar (`/api/term/input|key|raw|
  resize|set-mode`, `/api/ws-ticket`, `/api/files/*`, `/api/metrics/*`, `/api/layout`) hariç hepsi uyandırır: fazladan uyandırma
  yalnız bir yeniden hesap demektir, yanlış veri üretmez; yayıncı uyandırmaları en çok 300 ms'de bir işler ve birleştirir.
- Yalnız `front_ws_local` varken bağlanır (aksi hâlde vekil davranışı değişmez). Kabul testi: `POST /api/edit` sonrası `/ws`
  istemcisi <= 1 sn'de yeni durumu alır (`ws_status.rs`).
- Ters yön (Rust POST -> Python `/ws`) gerekmez: `/ws` Rust'ta iken Python yayıncısının dinleyicisi kalmaz.
- Python'un arka plan iş parçacıklarının tetiklediği uyandırmalar (poller, steward tick) Rust yayıncısının 2 sn tick'iyle karşılanır
  (bugün Python `notify_status_changed` çağrıları: `web.py` 2509 ve 6325/6426 civarı; hepsi POST yolunda ya da 2 sn tick içinde).

### 14.4 Canlı kabul (copsdev; hepsi geri alınabilir, dosya sil + front restart)
1. `front_poller_shadow` açık, `scripts/poller-shadow-compare.py` tutarlı (>= 24 sa, bkz. §13).
2. `front_status_remote`: `/api/status` Rust yanıtı ile Python yanıtı karşılaştırması (yalnız zamana bağlı alanlar farklı).
3. `front_ws_local`: başsız tarayıcı (CDP) + `/ws` istemcisi: ilk kare, `POST /api/edit` sonrası <= 1 sn, 8 sekmede copsd CPU/RSS,
   telefon genişliği; sekme kapanınca dinleyici düşer (`/api/front/stats`).

### 14.4b Canlı kabul sonuçları (14 Ara, copsdev, çekirdek `a658d317`)
- **`front_status_remote`:** 13 Ara 23:49:04 açıldı, 30 dk gözlem temiz: `/api/status` 200, tünel 401, panik 0, `poller-shadow-compare` 6/6 fark 0, VmRSS 37,4 -> 39,7 MB, CPU %0,9 (taban %1,0). Rust ve Python `/api/status`: anahtarlar aynı, uzak satırlar (`hosts`, `closed`, `retired`, `dups`) eşit; fark yalnız canlı sayaçlarda (bağlam token'ı, `busy`, `free_bytes`, `model_usage`).
- **`front_ws_local`:** 14 Ara 00:20:19 açıldı, 30 dk gözlem (00:27-00:57) temiz: `/api/status` 200, tünel 401, panik 0, VmRSS 45,5 -> 46,1 MB (HWM 49,8). İlk kare 0,19 sn, anahtar kümesi `/api/status` ile aynı, boyut oranı 1,000; `POST /api/labels` sonrası yeni durum `/ws`'te 0,42 sn (hedef <= 1 sn); 8 sekme 60 sn: copsd CPU %5,45 (aynı yükte Python `/ws` web CPU'su %13,25). Sayaç: kapalıyken toplam (front + web) %14,8 (0,63 + 14,13), açıkken %10,8 (4,98 + 5,78, 2 gerçek sekme): açık olan daha ucuz. Python dilimi her 2 sn çağrıldığından web CPU'su sıfıra inmez (§14.1). Doğrulanamayan: telefon genişliği, sekme kapanınca dinleyicinin düşmesi (`/api/front/stats`ta dinleyici sayacı yok; ayrı iş: sayaç eklenmeli).
- **`front_steward_post_local` (C4):** 14 Ara 01:18:17 açıldı, 30 dk gözlem temiz: `/api/status` 200, tünel 401, VmRSS 39,6 -> 41,4 MB (HWM 47,4), gerçek `panic`/`route_hook_failed` 0 (grep'teki tek satır `POST /api/steward/panic` yolunun kayıt günlüğüdür). Yan etkisiz kabul: 7 yola (`idea`, `job/ack`, `service/rm`, `review/finding|bulk|lesson`, `loop-reset`) x 4 hatalı gövde (`{}`, olmayan id, olmayan ad, `[1]`): açmadan önce Python ve açtıktan sonra Rust yanıtları 28/28 bayt bayt eşit (`[1]` Python'a düşer: `fallback` 1); `ideas.json`/`jobs.json`/`deliveries.json` aynı. Atlanan: `panic` (canlı sistemi etkiler) ve başarılı yazma yolu (canlı `ideas.json` başka oturumlarca yazılır, geri yükleme çakışır): ilk gerçek yazma kullanımı izlenmeli.
- **`front_files_local` (C6b):** 14 Ara 02:52:50 açıldı (çekirdek `a658d317`, `2f21479b` + `b6d54403` Secure çerez içinde), 30 dk gözlem (02:53-03:23) temiz: `/api/status` 200, tünel/kimliksiz `POST /api/files/ticket` 401, gerçek `panic`/`route_hook_failed` 0 (tek grep satırı açılış günlüğündeki `POST /api/steward/panic` kaydı), VmRSS 43,2-43,3 MB (HWM 47,3), CPU ~%5 (genel yük). Açmadan önce Python ve açtıktan sonra Rust bileti: aynı 200 + `cops_ext` çerezi (HttpOnly, SameSite=Strict), aynı başlıklar. Taze tarayıcı profili (yeni `--user-data-dir`, çerezsiz, başsız Chrome) bilet URL'sini açtı, dosya içeriği döndü (`text/plain`, `sandbox` CSP, `inline`, `no-store`); sahte bilet 404; `[1]` gövde 400 `name_required`. Kapı: cops-ep-files + cops-proxy testleri worktree'de hepsi geçti. Atlanan: uzak host / roster-yedek yolları (Python'da kalır), 16 MiB üstü dosya.
- **`front_audio_local` (C6d ses):** 14 Ara 03:48:22 açıldı, 30 dk gözlem (-04:18) temiz: `/api/status` 200, kimliksiz `live.mp3` 401, panik/`route_hook_failed` 0, VmRSS 39,5 MB (HWM 41,0). `/api/audio/state` gövdesi Python ile aynı (`available`, `listeners`, `source`); `live.mp3` Python ve Rust'ta aynı başlıklar (`audio/mpeg`, `no-store`, chunked), Rust akışı geçerli MP3 (64 kbps, 44,1 kHz JntStereo); istemci kopunca parec/ffmpeg kalmadı, `listeners` 0. Doğrulanmayan: tarayıcıda `<audio>` ile elle dinleme; 3. dinleyici 429 canlıda denenmedi (testte var).
- **`front_desktop_local` (C6d masaüstü):** 14 Ara 04:18:17 açıldı, 30 dk gözlem (-04:48) temiz: `/api/status` 200, kimliksiz `/desktop/viewer.js` ve `/ws/desktop` 401, panik 0, VmRSS 39,2 MB (HWM 41,2). Daemon kapalıyken Python ve Rust yanıtları bayt bayt eşit: `viewer.js` 503 `remote desktop daemon calismiyor`, `/ws/desktop` 503 `... once /api/desktop/start`. ATLANAN: daemon çalışırken video/dokunma/jest yolu (sahibin ekranını paylaşır, `/api/desktop/start` cargo build ister; yalnız `tests/e2e.rs` ham bayt köprüsüyle kapsanıyor); Uzak Masaüstü sekmesi elle sınanmadı.
- **C1 `GET /` (anahtarsız, 6 Ara'dan beri canlı; 14 Ara 04:5x doğrulama):** `/api/front/stats`ta `/` local 1 / fallback 31 (kimliksiz istek Python'a düşer: 401); `GET /?token=` 200 (0,5 ms), `/api/status` 0,14-0,25 sn (186 KB). 'Loading…' takılması GERÇEK DEĞİL: taze profil, 1280x800, başsız Chrome, gerçek zamanlı CDP yoklaması: 1,0 sn'de 'Loading' yok, 21 tablo satırı. `--virtual-time-budget=8000` ile takılı görünmesi sanal zaman yapaylığı (15000'de dolu: 13,7 KB DOM, 21 satır). TODO 11. satırdaki NOT kapanabilir. Telefon genişliği bu turda yeniden sınanmadı (§15'te 390 px geçmişti).
- Kabul betiği: `/api/labels` define/delete ile geçici etiket (sonra silindi, `labels.json` aynı).

### 14.4a Canlı deneme notu (6 Ara 21:18, copsdev, çekirdek `42a0e278`): `front_poller_shadow` AÇILAMADI

`front_poller_shadow` oluşturulup front yeniden başlatılınca `copsd-ent` açılışta PANİK etti ve ~12 sn kapalı kaldı:
`cops-proxy/src/routes.rs:138 rota: ayrılmış yol "/api/front/poller-shadow"` (kayıt kuralı `api/front/*` ve `api/_internal*` yollarını
ayırıyor; gölge uç bu önekte). Dosya silinip front yeniden başlatıldı (`/api/status` 200, tünel 401, geri dönüş doğrulandı).
Birim/entegrasyon testleri anahtar KAPALI kurulumla koştuğu için yakalamadı: anahtar AÇIK kayıt testi eksik. Düzeltme rsstate'te
(uç yolu ya da ayrılmış önek kuralı + anahtar açık kayıt testi). 24 saatlik gözlem saati BAŞLAMADI.

DÜZELTME (7 Ara, copsdev): uç `/api/poller-shadow`e taşındı (ayrılmış önek kuralı korunur); anahtar-AÇIK kayıt testi
`rust/crates/copsd/tests/poller_shadow_route.rs`.
CANLIDA 7 Ara 22:49 (copsd-ent `bf9a671`, çekirdek `51a19240`): anahtar açık, ilk karşılaştırma yuhem 17/17, ulak_31 24/24,
fark 0, `restarts` 0. 24 saatlik gözlem saati BAŞLADI (8 Ara 22:49da dolar).

## 15. `/ws` yük ölçümü, telefon genişliği, kalan RssAnon dökümü (6 Ara 20:xx, rsstate)

Araçlar (canlıya dokunmaz; gerçek durum dizinini SALT okur, sahte Python dilimi): `cops-ep-status/examples/ws_load.rs`
(`serve <sn>`: gerçek vekil + gerçek `WsStatusHook` + gerçek `StatusHook` yükü, her 10 sn CPU/RSS; `client <port> <n> <sn>`:
ayrı süreçte n WS istemcisi; `UPSTREAM=<adres>` sahte Python yerine statik panel; `DUMP_FIRST=<yol>` ilk kareyi yazar) ve
`rss_probe.rs`. Her ikisi `copsd::tune_malloc()` çağırır (ham ölçüm: `COPS_PROBE_RAW_MALLOC=1`).

**8 sekme (release, 55 sn, canlı veri 120 KB/kare):** ortalama CPU %7,8 (tek çekirdeğin), VmRSS 26 MB, RssAnon 15,5 MB,
VmHWM 27,9 MB. **1 sekme:** CPU %7,6, VmRSS 21 MB. Sonuç: maliyet sekme sayısından BAĞIMSIZ (tek paylaşılan yayıncı; sekme başına
yalnız en son kare tamponu); 2 sn tick'te yük hesabı ~150 ms/tick (hepsi `StatusHook` yükü: süreç taraması + belge okuma),
Python'un aynı hesabıyla kıyas yapılmadı (bütçe 150 MB VmRSS'in çok altında). Kare başına 8 sekme x ~120 KB = ~1 MB / 3 sn
(değişim olduğunda; 55 sn'de 19 kare/istemci). İyileştirme adayı (yapılmadı): hesabı yalnız girdi dosyaları/`/proc` imzası
değişince yenilemek; bugün gereksiz.

**Telefon genişliği (başsız Chrome, CDP, 390x844 mobil emülasyonu; veri YALNIZ `/ws`'ten, HTTP `/api/status` boş):**
`innerWidth` = `scrollWidth` = 390 (yatay taşma yok), 21/156 çalışan, sekmeler ve eylem düğmeleri sarılıyor, tablo satırları
görünüyor. 1280 genişlikte `scrollWidth` 1265 (taşma yok). Kozmetik (Python'dan gelen, Rust'tan bağımsız): "Fable last 60 min"
satırı 390'da `…` ile kesiliyor.

**Kalan RssAnon dökümü:** veri değil, glibc çok-arena parçalanması. `rss_probe` (4 istek): RssAnon 17,7 MB; `MALLOC_ARENA_MAX=1`
9,6; `MALLOC_ARENA_MAX=2` + `MALLOC_TRIM_THRESHOLD_=65536` 9,7-10 MB. İlk istek +14,6 MB (ağaçlar + arena sayfaları), sonrası artmıyor.
**Düzeltme:** `copsd::tune_malloc()` (`process_prelude`, iş parçacıklarından önce): `mallopt(M_ARENA_MAX, 2)` +
`mallopt(M_TRIM_THRESHOLD, 64 KiB)`; ortam değişkeni açıkça verilmişse dokunmaz. Süreç içi ölçüm (mallopt, ortam değil): RssAnon
17,7 -> 10-14 MB (ortam değişkeni kadar iyi değil: `mallopt` ilk arenalardan sonra çağrılıyor; ek kazanç için systemd drop-in
`Environment=MALLOC_ARENA_MAX=2` mümkün, sahip kararı gerekmez ama canlıya copsdev alır). Canlıya etki: copsd yeniden
başlatılınca (davranış değişmez, yalnız bellek).

## 16. `/ws` CPU: ağır aşama bulundu ve girdi imzasına bağlandı (6 Ara 21:xx, rsstate)

Ölçüm (`perf record -g`, sembollü release, `ws_load`; `strace -f -c` ile süreç sayımı): 8 sekmede %7,8 CPU'nun iki bileşeni var.
- **Sürekli taban (~%7, her 2 sn tick):** `/proc` taraması (`procfs::read_at` ~%14 öz süre), tmux (tick başına ~5 çağrı), oturum başına
  `needs_ho` git sinyalleri (30 sn TTL, tick başına ~20 git süreci ortalama; Python `_needs_ho_cached` ile aynı TTL). Bunlar CANLI
  durum (süreç/tmux/git) olduğundan dosya imzasına bağlanamaz; Python'la parite için TTL'ler aynen kalır. `copsd` kendi CPU'sunu
  sayar, git/tmux alt süreçlerinin CPU'su ayrıca (ölçüme dahil değil).
- **60 sn'de bir patlama (öz sürenin ~%30'u):** `model_usage::scan` (her 60 sn arka planda, son 60 dk transkriptlerini SONDAN okuyup
  her satırda `"usage"` arar; 21 oturumun transkriptleri). Eski ölçüm: o 10 sn diliminde %27 / %26 (taban %7).
- **Düzeltme (`model_usage.rs`):** dosya imzası (ino, boyut, mtime ns) değişmediyse o transkriptin turları yeniden okunmaz; turlar
  kayan pencereye göre `ts >= cutoff` ile süzülür (cutoff yalnız ileri gider; turun `ts`i birleşmiş satırların en yenisi). Büyüyen
  dosya baştan okunur; yeni dosya/silinen dosya doğal. Test: `cached_scan_equals_fresh_scan_and_skips_unchanged_files` (önbellekli sonuç
  = sıfırdan tarama sonucu; imza aynıyken içerik değişse de okunmaz; pencere kayınca eski tur düşer; büyüyen dosya yeniden okunur).
- **A/B (aynı makine, 1 sekme, 130 sn, 10 sn dilimleri; tarama dilimi):** eski 27,4 / 26,2 %; yeni 40,6 (soğuk ilk tarama) -> 12,8 -> 3,5 %
  (patlama yok). Taban dilimleri ikisinde de ~%7 (makine yükü ortalama 6-18 olduğundan ortalamalar gürültülü: 10,2/12,8 eski, 11,1/9,5 yeni).
  Beklenen kazanç ~ tarama maliyeti / 60 sn ~ %2-3 çekirdek.
- **Yapılmayan (neden):** tick hesabının tamamını "girdi imzası"na bağlamak mümkün değil; girdilerin çoğu süreç/tmux/git/Python dilimi
  (canlı). Dosya kaynaklı tek ağır girdi `model_usage` idi. Sıradaki aday: `needs_ho` git çağrılarını `.git` imzasına (HEAD/index mtime) bağlamak
  (oturum başına ~6 git süreci / 30 sn); Python paritesini bozar, ayrı karar.

## 17. B3b-2 Rust yarısı + RSS ölçüm planı (13 Ara, rsstate)

Önkoşul sağlandı: gölge 13 Ara 02:56 temiz (yuhem 17/4/2, ulak_31 25/2/0, fark 0, `restarts: 0`). `origin/main` (`9d588d15`) alındı.

### 17.1 Yapılan (kodda, anahtar KAPALI)
- `cops-ep-hosts::shadow::WritingSource` (`HostSource`): `promote` = Python `hosts.promote_base_url` eşi. `hosts.json.lock` `flock` altında oku,
  `record::promote_base_url`, `StateDocs::write("hosts", .., 0600)` (db kipinde DB doğruluk kaynağı + dosya ayna). Bozuk, `Lossy`,
  düzensiz (`irregular`) belge ya da kayıtsız host = sessiz no-op. Test: `writing_source_promotes_under_lock_and_skips_bad_docs`.
- Anahtar `<durum dizini>/front_poller_owner` (açılışta; `front_poller_shadow` da şart). `/api/poller-shadow` yanıtına `owner`: `rust|shadow`.
  `copsd` `shadow_of` yazma için C6a kalıbıyla AYRI salt okuma olmayan `StateDocs` kurar.
- `note_switch` Rust'ta no-op (Python'daki probe deposu bildirimi; poller sahipliği geçince probe deposu kararı ayrı, TBD#532 kapsamı dışı).

### 17.2 İç uç + Python yarısı (13 Ara, sahip onaylı: TBD#532 "Python-istisnası: ONAYLI"; anahtar KAPALI)
- **copsd iç ucu** `GET /api/_internal/hosts-cache` (`cops-proxy` `Proxy::with_internal_get`, `gate::InternalGet`, `cops-ep-hosts` `Shadow::cache_json`).
  `/api/_internal/*` dışarıya HER ZAMAN 404 kalır (vekilin ilk denetimi); yalnız bu TEK yol, üç koşul birlikte tutarsa cevaplanır:
  (1) soket eşi loopback, (2) `X-Cops-Front` ön kapı gizlisine sabit zamanlı eşit (`FrontSecret::trusted`), (3) eşin soketinin sahibi
  bizim uid'imiz ya da root (`upstream_guard::Guard::check_peer`: `/proc/net/tcp{,6}`te yerel adresi eş olan kurulu satır; bulunamaz/okunamaz = RED).
  Yöntem GET dışı, sorgu, alt yol, `//` biçimi: 404. Veri yok (poller canlı değil/20 sn'den eski) = 503. Yalnız yazıcı kipinde
  (`front_poller_owner`) kurulur. Yanıt: `{ok, hosts: {ad: {status: <Python _cache biçimi>, last_ok_at, last_try_at}}}`; token/adres YOK.
  Testler: `cops-proxy/tests/internal_get.rs` (gizli yok/yanlış/boş, yöntem, sorgu, başka iç yol, 503, kapalı vekil), `upstream_guard::tests::inbound_peer_*` (sahte `/proc`: uid, root, yabancı uid, satır yok, kurulu olmayan durum, loopback dışı, okunamayan tablo), `shadow::tests::cache_json_*`.
- **Python** (`feat`, `Python-exception: TBD#532`): `front.py` `poller_owned_by_rust()` (copsd ile AYNI `front_poller_owner` dosyası: tek bayrak), `front.hosts_cache()` (gizli yalnız portu bizim uid'imiz dinliyorsa gönderilir: `upstream_guard.refusal`; adres `COPSD_ADDR`/`COPSD_METRICS_ADDR`/`127.0.0.1:8765`),
  `web_hosts.start_remote_poller` bayrak varken poller + watchdog + akış tüketicisini AÇMAZ, `get_cached`/`last_ok_at`/`last_try_at` önce copsd anlık görüntüsünü (1 sn paylaşımlı, başarısızlık da) sonra yerel `_cache`i (`test_now`/`probe_host` sonuçları) okur. Testler `py/tests/test_web_hosts_rust_owner.py` (9).
- **Açma sırası (copsdev, canlı):** `touch front_poller_shadow front_poller_owner` -> `claudeops-front` restart (copsd iç ucu kurar; günlük "iç uç ... açık") -> `claudeops-web` restart (Python poller başlamaz; günlük `host_poller_owned_by_rust`). Ters sıra (önce web) kısa süre uzak satırları "bilinmiyor" yapar. Geri dönüş: `rm front_poller_owner`, iki restart (aynı sıra).
- **Canlı açıldı (13 Ara 19:43:03, sahip onaylı, 24 sa beklenmeden; çekirdek `a658d317`):** 10 dk gözlem: VmRSS 37,5 -> 47,5 MB, VmHWM 49,8 MB, CPU %0,75, gölge farkı 0, `poller.restarts` 0, iç uç dışarıdan 404, günlükte `host_poller_owned_by_rust`. `front_status_remote` ve `front_ws_local` BİLEREK açılmadı: §14.0 gereği B3b-2'ye bağlı değiller ve kendi kabul testlerini (§14.4 adım 2-3) ister; ayrı iş. Ders: canlı ikili `front_poller_owner` kodundan ESKİYDİ (iç uç yoktu); bayraktan ÖNCE `copsd`+`copsd-ent` yeniden derlenip kuruldu.
- Dikkat: Python `poller_health()` bayrak açıkken `alive:false` döner (poller yok); panel/teşhis bunu "poller ölü" okuyabilir, gerçek sağlık `/api/poller-shadow` `poller.*`. Python `merge_status` ve diğer `_cache` okuyucuları (tier/probe) bu turda DEĞİŞMEDİ (D2a-4 uzak satırları zaten Rust'tan; kalanı poller Python'dan tamamen çıkınca silinir).

- **`GET /api/hosts` Rust okuyucusu (15 Ara, rsstate; anahtar `front_hosts_list`, varsayılan KAPALI):** `cops-ep-hosts::probe_view` (`score_of`/`public_view` = Python `host_probe`, `HostsListHook`) + `Federation::public_rows` (get_cached + tier + build_diff). YALNIZ yazıcı kipinde (`front_poller_owner`) VE dosya varken kurulur; geri dönüş dosyayı sil + front restart. Parite: `tests/probe_view.rs` Python kehanetli. Bilinen fark: yerel sürüm kimliği (`build_info.RUNNING`) Rust'ta yok, `build_diff` hep false (kanca hazır, copsdev bağlar). Python `get_cached`/`get_tier`/`probe_host` SİLİNMEDİ (copsdev onayı). `probe_host` (15 sn hız sınırlı tek yoklama) steward'a hizmet eder: Rust eşi `Federation::probe_at` zaten var.

- **`POST /api/hosts/test` (W91) Rust'ta (15 Ara, rsstate; anahtar `front_hosts_test`, varsayılan KAPALI):** `cops-ep-hosts::hosts_test` (`reply` saf, `HostsTestHook`; `Federation::test_now` poller ile aynı önbelleğe yazar). YALNIZ yazıcı kipinde (`front_poller_owner`) ve çok kullanıcı kapalıyken kurulur (aksi halde Python kendi `_cache`ine yazar, iki taraf ayrışır). Gövde bozuk/nesne değil/`name` metin değil = Python'a bırakılır. Başarıda `wake` (Python `_json_notify` karşılığı). Parite `tests/hosts_test.rs`: gerçek `web._Handler` HTTP + sahte `test_now`. Seçim gerekçesi: kalan T5 uçları arasında (W88 save, W89 remove, W91 test) yalnız W91 `hosts.json`a YAZMAZ, kütüphane parçası (`test_now`, kademe yoklaması) hazırdı ve rs/state'in önbellek/tier sahipliğinin doğal devamı; W88/W89 yazıcı + `host_is_blocked` DNS + kilit sırası ister (ayrı dilim, hosts.json tek yazarlık denemesinden SONRA).

- **`POST /api/snapshot/list` (W93) Rust'ta (15 Ara, rsstate; anahtar `front_snapshot_list`, varsayılan KAPALI):** `cops-ep-status::snaplist` (salt okuma; `docs::snapshot_list` = `snapshot.list_snapshots`, `_load_all` mantığı `snapshot_info` ile paylaşılır). Çok kullanıcıda kaydedilmez. Gövde bozuk/nesne değil ya da kayıttaki `sessions` Python'da istisna verecek türdeyse (sayı/`true`) istek Python'a bırakılır. Parite `tests/snaplist_parity.rs` (Python `list_snapshots`, 12 durum: karma/bozuk/yok/liste değil/legacy göç/istisna dalları). Seçim gerekçesi: sıradaki T3 uçları içinde tek salt okuma ve durum belgesi (statedocs `snapshots`) okuyucusu rs/state'in kapsamında; `snapshot/save` ve `resume` /proc + tmux + spawn ister (rs/session izi).

### 17.3 RSS/CPU ölçüm planı (anahtar açılınca; canlıdan önce izole, sonra canlıda salt `/proc`)
- Taban (11 Ara 23:2x): VmRSS 43,5 MB, VmHWM 66,2 MB, RssAnon 34,0 MB, CPU ort. %1,1. Bütçe: VmRSS 150 MB, poller eki RssAnon <= 6 MB, CPU <= %0,2.
- Adımlar: (1) açmadan önce 60 sn x 5 örnek VmRSS/VmHWM/RssAnon + `utime+stime` farkı (`/proc/<copsd-ent pid>/status|stat`); (2) `front_poller_owner` + front restart;
  (3) 10 dk, 1 sa, 24 sa sonra aynı ölçüm; (4) `/api/poller-shadow` `poller.restarts` 0 ve `scripts/poller-shadow-compare.py` fark 0; (5) bir adres terfisi
  provasi: izole sahte uzak host ile `extra_urls` terfisi, `hosts.json` 0600 ve tek yazar doğrulaması (`ls -l`, `.lock`).
- Alarm: VmHWM > 100 MB ya da RssAnon artışı > 6 MB ya da CPU > %0,2 ise anahtarı kapat (`rm front_poller_owner` + restart).
- Not: ölçümde `pgrep -f` kullanma (kendini eşler); pid `systemctl --user show claudeops-front -p MainPID`.

## 16 Ara: `status-prewarm` (rs/prov)
`web._prewarm_status` karşılığı: `StatusHook::prewarm()` (`/api/status` gövdesini bir kez hesaplar, sonuç atılır, hata `false`) ve `RouteCtx::status_prewarm` (varsayılan KAPALI; açıksa kayıtta arka planda bir kez, tokio yoksa atlanır). Test: `copsd/tests/status_route.rs::prewarm_computes_once_only_when_enabled`. Bağlama = copsdev: açılışta `status_prewarm = true`. Dikkat: hesap Python iç dilimini çağırır; Python henüz kalkmadıysa ilk ısıtma düşer ve ilk gerçek istek hesaplar.
