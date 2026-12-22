# C10: uzak hostlarda copsd (rs/remote)

Durum (12 Ara 2026): musl derlemesi + kurulum betiği + uzak salt okuma ölçümü HAZIR. Uzak hostlara HİÇBİR ŞEY kurulmadı/yazılmadı.
Gerçek kurulum S10 (sahip görünür adımı): sahip onayıyla `--apply`.

## 1. Hangi ikili: `copsd` (OSS), `copsd-ent` DEĞİL
Uzak paneller enterprise eklentisi içermez (yuhem/ulak_31 çekirdeği `237d6658`, `ent_multi_user` yok). Ön kapı olarak `copsd` yeter;
yerelde `copsd-ent` koşar (auth/fwd). Uzak hosta çok kullanıcı gelirse `copsd-ent` ayrıca derlenir (`crates/copsd-ent` kök çalışma alanı DIŞINDA,
aynı musl ayarı `--manifest-path` ile; denenmedi).

## 2. musl statik derleme
- `rust/.cargo/config.toml`: yalnız `x86_64-unknown-linux-musl` hedefinde linker `musl-gcc`, `+crt-static`, `relocation-model=static`,
  `CC_x86_64_unknown_linux_musl=musl-gcc` (rusqlite `bundled` C kodu için). Varsayılan glibc derlemesi DEĞİŞMEZ.
- ÖNEMLİ: `relocation-model=static` olmadan çıktı static-PIE olur ve `musl-gcc` ile ilk çalıştırmada SEGFAULT verir (denendi: `--version` çöktü).
- Önkoşul: `rustup target add x86_64-unknown-linux-musl`, `musl-tools` (yerelde `/usr/bin/musl-gcc` var).
- Derleme: `cd rust && CARGO_TARGET_DIR=~/.cargo-target/rs-remote CARGO_BUILD_JOBS=4 cargo build --release --target x86_64-unknown-linux-musl -p copsd` (~2,6 dk).
- Çıktı `~/.cargo-target/rs-remote/x86_64-unknown-linux-musl/release/copsd`: 17.315.104 bayt, "statically linked", `ldd`: dinamik değil,
  `--version` = `copsd a23f96bf3e8e`; xz -9e sonrası ~5,2 MB (base64 ~7 MB, 1500 karakterlik 4495 parça).
- Yerel kanıt: izole durum dizini + boş portla başlatıldı, `/` -> 502 (upstream yok, beklenen), `metrics.db` oluştu, mount/yerel uç "web.token yok" diye kapalı mesajı verdi.
  Gerçek uçtan uca (uzak python arkasında) ancak kurulumda sınanır.

## 3. Uzak risk ölçümü (12 Ara, YALNIZ okuma; `rsh.py run`)
| | ulak_31 (`shell_ulak`, kullanıcı `claudeops` uid 1002) | yuhem (`shell_yuhem20261206`, `gpuadmin` uid 1000) |
|---|---|---|
| mimari | x86_64, çekirdek 6.8.0-149 | x86_64, 6.8.0-155 |
| OS / glibc | Ubuntu 22.04.5, 2.35 | Ubuntu 24.04.5, 2.39 (musl glibc'den bağımsız) |
| `$HOME/.claude` bağlama | `/` rw,relatime (noexec YOK) | `/` rw (noexec YOK) |
| `systemctl --user` | running, Linger=yes | running, Linger=yes |
| uzak web birimi | `/usr/bin/python3 -m claudeops web` (bash -ic), WD `/home/claudeops/claudeops/py` | `…/ancient-script-pipeline/cc/claudeops/py/.venv/bin/python3 -m claudeops web` |
| dış 8765 / iç 28765 | 8765 dolu (Python), 28765 boş | aynı |
| disk | 160 GB boş | 4,5 TB boş |
| uzak çekirdek | `237d6658` (`front` komutu VAR) | `237d6658` (VAR) |
| ek | `claudeops-tunnel.service` (cloudflared) 8765'e bakar: copsd 8765'i alınca tünel DEĞİŞMEDEN çalışır | tünel birimi yok |
| DNS | nsswitch `files dns`, 1 nameserver | `files mdns4_minimal [NOTFOUND=return] dns` |

Sonuç ve riskler (strangler R6):
- Mimari/noexec/`systemctl --user`: engel YOK. Linger açık: oturum kapansa da birimler yaşar.
- musl DNS: musl `nsswitch`/mdns okumaz, yalnız `resolv.conf`. Ön kapının `--upstream` değeri IP (127.0.0.1:28765); uzak panelin başka host
  adlarını çözmesi Python'da kalır. copsd'nin ada bağlanan uzak istemcisi (cops-hosts) uzakta kullanılırsa yuhem'in mdns/`NOTFOUND=return` zinciri yerine yalnız DNS kullanılır: sınanmadı.
- Uzak Python kendi python'uyla koşar: betik `claudeops-web.service`ten python'u ve WorkingDirectory'yi okur (yuhem `.venv`, ulak sistem python3).
  `front on` planı iki hostta da temiz ayrıştı (ExecStart tanındı, drop-in çakışması yok); tek engel "ikili yok" (kurulumda kalkar).
- `--dist`: ulak `/home/claudeops/claudeops/py/webui/dist` VAR; yuhem'in dist'i `~/claudeops/...`de YOK ama planın yazdığı yol `cc/claudeops/py/webui/dist`
  (betik planı gösterir; kurulum öncesi o yolun varlığına bakılmalı, yoksa uzakta `npm run build` ya da yerelden dist aktarımı AYRI iş).
- Çok kullanıcılı makine (yuhem): `$(whoami)` süzgeci; birim kullanıcı birimidir, başka tenant'ın 8765'üne dokunmaz. 8765 ve 28765 yuhem'de başka kullanıcıda doluysa plan ENGEL verir.

## 4. Kurulum betiği: `scripts/remote-front-install.sh`
- `--self-test`: kanal olmadan xz+base64 turu (sha256).
- Kuru koşu (varsayılan, uzakta YAZMAZ): ön kontrol + uzak `front status` + `front on` planı. İki hostta çalıştırıldı, çıktı yukarıdaki tablo.
- `--apply`: parçalı aktarım (`printf >> copsd.new.b64`, 8 satır/çağrı), uzakta `base64 -d | xz -dc`, sha256 DOĞRULA (uyuşmazsa DURUR), `--version`,
  `copsd.prev` yedeği, rozet `~/.claude/claudeops/bin/copsd.version`, uzak `front on --apply --bin ... --internal 127.0.0.1:28765`, sağlık (8765 -> 401 beklenir).
- `--rollback --apply`: uzakta `front off --apply`.
- Aktarım kodlaması yerelde kanıtlandı (4495 parçanın hepsi `printf >>` ile yazılıp çözüldü, sha256 eşit). KANAL hızı/üst sınırı uzakta ölçülmedi
  (yazma yasaktı); bellek: ortak panoda uzun satır ulaşmaz, o yüzden 1500 karakter; takılırsa `CHUNK=800`, `PERCALL=4`.
- Kanal uyarısı: kabuk MEŞGULSE yazma (betik önce `rsh.py tail` ile bakmaz; elle bak). `shell_ulak` adı `rsh.py list`ten alındı (`shell_ulak20261002` listede yok).

## 5. S10 için sıradaki (sahip onayıyla)
1. Yerelde canlı panel sağlam; ulak_31 için `scripts/remote-front-install.sh --host ulak_31 --shell shell_ulak --apply` (önce küçük host).
2. 8765'te 401 + `/api/front/stats` izle; sonra yuhem (dist yolu doğrula; panel kesintisi: Python restart'ı).
3. Sorun: `--rollback --apply`. Uzak tünel URL'i etkilenmez (cloudflared 8765'e bakar).

## Devir notu
Bu dosya + betik + `.cargo/config.toml` rs/remote'ta. Süren iş yok. Kalan: yalnız sahip onaylı kurulum (S10), ve uzak `dist` yolu doğrulaması.

## 6. ulak_31 kurulumu (13 Ara 2026 03:0x-03:1x, TBD#531 (c) sahip kararı)
- İkili main `9d588d15` tabanından derlendi (`copsd 9d588d151422`, sha256 `5e98212d026fc4a6f5ec79f335e178a1c5f5058d3ffb39f36a968d04e23edede`, 17.319.200 bayt). `scripts/remote-front-install.sh --host ulak_31 --shell shell_ulak --apply`: 4495 parça ~8,5 dk, sha256 uzakta eşleşti, `front on --apply` tamam.
- Sonuç: dış 127.0.0.1:8765 = copsd (anonim 401), iç 28765 = Python (panel 200), `claudeops-front` + `claudeops-web` + `claudeops-tunnel` active, copsd RSS ~10 MB. Yerel panelde `ulak_31` hosts[] ok, 25 oturum görünüyor; uzak `/api/status` hem 8765 hem 28765'te 200.
- Rozet: uzakta `~/.claude/claudeops/bin/copsd.version`. Eski ikili yoktu (`copsd.prev` yok). Yuhem'e DOKUNULMADI.
- Geri dönüş (doğrulanmış plan): `scripts/remote-front-install.sh --host ulak_31 --shell shell_ulak --rollback --apply` (uzakta `front off --apply`: front birimi kapanır, `front.conf` silinir, Python 8765'e döner).

### 24 saat izleme (13 Ara ~03:10 -> 14 Ara ~03:10)
Her ~2 saatte, `rsh.py run ulak_31 shell_ulak` ile (salt okuma):
1. `systemctl --user is-active claudeops-front claudeops-web claudeops-tunnel` hepsi active; `NRestarts` (`systemctl --user show -p NRestarts claudeops-front`) 0 kalmalı.
2. 8765 anonim 401, token'lı `/api/status` 200; 28765 token'lı 200.
3. Yerel panelde `hosts[]` ulak_31 ok, oturum sayısı ~25; terminal (`/ws/term`) ve dosya indirme bir kez elle denensin.
4. `journalctl --user -u claudeops-front -n 20`: `reddedildi`/panic yok; RSS (~10 MB) büyümüyor.
5. Tünel adresi 401 (servise değil adrese bak).
Herhangi biri bozulursa hemen rollback. Temiz geçerse yuhem için ayrı sahip/cops onayı (dist yolu doğrulaması önce).

### ulak_31 24 sa izleme sonucu (14 Ara 03:18, kontrol listesi 1-5, salt okuma): TEMİZ
- 3 birim active; `NRestarts` 0 (front 13 Ara 03:10:44'ten beri kesintisiz); anonim 8765 = 401, token'lı 8765 ve 28765 `/api/status` = 200; RSS 10,3 MB (başta 9,8 MB, büyüme yok); 24 sa günlükte `reddedildi|panic|error` 0; tünel adresi 401; yerel `hosts[]` ulak_31 ok, 25 oturum.
- Yapılmadı (dürüst not): `/ws/term` tarayıcıda ve dosya indirme elle denenmedi (terminal girdisi/çıktısı panel kanalından her gün çalışıyor).

## 7. yuhem kurulumu (14 Ara 2026 03:2x-03:3x, TBD#531 (a))
- İkili origin/main `6c75857a` (`copsd 6c75857a94fb`, sha256 `cb81a5bcfcd11ab2c0b55d63d4ff3d4dbb15feb2d3efa2455baf73d509ec8c79`), kanal `shell_yuhem20261206` (boştaydı, ortak pano: marker'lı kısa adımlar). Kuru koşu temizdi (dist `…/cc/claudeops/py/webui/dist` VAR, tek engel "ikili yok"); `--apply` 8 dk, sha256 eşleşti, `front on --apply` tamam.
- Sağlık: anonim 8765 = 401, token'lı 8765 ve 28765 = 200, `claudeops-front` + `claudeops-web` active, NRestarts 0, RSS 10,3 MB; yerel `hosts[]` yuhem ok, 18 oturum.
- Tünel: yuhem'de `claudeops-tunnel` birimi YOK (ön kapı öncesi de yoktu); `tunnel_url.txt` eski kalıntı (000), kurulumdan bağımsız. Erişim yolu devtunnel/yerel host kaydı.
- Geri dönüş: `scripts/remote-front-install.sh --host yuhem --shell shell_yuhem20261206 --rollback --apply` (uzakta `front off --apply`; `copsd.prev` yok, ilk kurulum).

### yuhem 24 sa izleme (14 Ara ~03:35 -> 15 Ara ~03:35)
Bölüm 6'daki 1-4 maddesi aynen (`rsh.py run yuhem shell_yuhem20261206`; ortak panoda kısa komut, benzersiz marker, meşgulse bekle); 5. madde yuhem'de yok (tünel). Ek: Python RSS'si (yuhem paneli büyük transkriptte asılmıştı, hafıza `yuhem-panel-hang`) ve `front` günlüğünde `502` yağmuru (Python restart/asılma işareti). Bozulursa `--rollback --apply`.

### yuhem izleme ara kontrol (14 Ara 17:07, ~13,5 sa, salt okuma): TEMİZ
- `claudeops-front` + `claudeops-web` active, NRestarts 0, copsd RSS 10,7 MB (başta 10,3), 6 sa günlükte `reddedildi|panic|error|502` 0. Kalan: 15 Ara ~03:35 son kontrol; temizse C10 kapanır.

### yuhem 24 sa izleme sonucu (15 Ara 13:38, ~34 sa, kontrol listesi 1-4 + Python RSS, salt okuma): TEMİZ, C10 KAPANDI
- `claudeops-front` + `claudeops-web` active (14 Ara 03:34'ten beri kesintisiz), `NRestarts` 0; anonim 8765 = 401, token'lı 8765 ve 28765 `/api/status` = 200; copsd RSS 10,7 MB (kurulumda 10,3, büyüme yok); Python RSS 254 MB (asılma işareti yok); 24 sa `claudeops-front` günlüğünde `reddedildi|panic|error` 0 ve `502` 0; yerel `hosts[]` yuhem ok, 18 oturum.
- Yapılmadı (dürüst not): `/ws/term` ve dosya indirme elle denenmedi (terminal girdisi/çıktısı panel kanalından çalışıyor). Rollback gerekmedi. C10 (ulak_31 + yuhem) tamam.

## 8. Dalga 4 (22 Ara 2026, rsremote; TODO.md "Rust dalga 4"): `hosts/remove`, `instances/forget`, `cli/status`, `cli/install`, `hosts` (ekle/güncelle)
Ölçüm (main `65cfb192`): `cops-hosts::record::remove` kütüphane olarak vardı ama HTTP bağı yoktu; `instances/forget` ve `/api/cli/*` yerel dalı Rust'ta HİÇ yoktu (yalnız `cli/status` uzak vekili B3a'da var). C10: ulak_31 (`copsd 9d588d151422`) ve yuhem (`6c75857a94fb`) 22 Ara'da canlı, `claudeops-front` active, NRestarts 0, anonim 401 / token'lı 200; uzak kuruluma DOKUNULMADI (yeni sürüm = `scripts/remote-front-install.sh`, önce cops'a yazılır).

| Uç | Dilim | Anahtar (durum dizini, varsayılan KAPALI) | Parite |
|---|---|---|---|
| `POST /api/hosts/remove` | `cops-ep-hosts::hosts_remove` `8f80296b` | `front_hosts_remove` | Python `hosts.remove_host` ile sonuç belgesi eşit; bozuk/düzensiz belge Python'a |
| `POST /api/instances/forget` | `cops-ep-registry::instance_forget` + `copsd::forget_hook` `098ff4e6` | `front_instances_forget` | Python `web._instance_forget` (tarama yamalı), 9 vektör, yanıt + `instances.json` |
| `GET /api/cli/status` (yerel) | `cops-ep-hosts::cli_status` `24e6154d` | `front_cli_status_local` | Python `cli_install.all_cli_status`, `shutil.which` birebir, kontrollü PATH |
| `POST /api/cli/install` (yerel) | `cops-ep-hosts::cli_install` | `front_cli_install` | Python `cli_install.install_cli`; iki tarafta yalnız komut çalıştırıcı sahte: komut dizisi + süre sınırları, yanıt, `settings.json`, `~/.claude/settings.json`, geçici dosya |
| `POST /api/hosts` | `cops-ep-hosts::hosts_save` | `front_hosts_save` | Python `hosts.save_host`; 24 vektör, yanıt + `hosts.json` bayt eşit |

Notlar: beşi de çok kullanıcıda kaydedilmez. `cli/status` PATH'i copsd sürecinin ortamından okur (Python panel süreciyle aynı oturum ortamı olmalı; canlıya almadan önce `systemctl --user show claudeops-front -p Environment` ile karşılaştır). `hosts/remove` poller yazıcı kipine bağlı DEĞİL (Python da yalnız belgeyi yazar).

`cli/install` notları: kurulum komutları yalnız `Runner` üzerinden (gerçek: `ProcessRunner`, stdin kapalı, süre aşımında yalnız kendi çocuğu). "Python'a bırak" kararlarının hepsi ilk komuttan önce (uzak `host`, metin olmayan `cli`, birleştirilemeyen `settings.json`). Ayar yazımı C6a birleştiricisi (`cops_ep_settings::merge::save_patch`). Farklar: UTF-8 olmayan çıktı kayıplı çözülür; arka planda süreç bırakan betik beklenmez; beklenmeyen hata 500 `{"ok": false}`. **Gerçek kurulumla (ağ) HİÇ denenmedi**: canlıda açmadan önce ayrı `CLAUDEOPS_DIR` + `HOME` ile elle bir kurulum gerekir; `PATH`/`HOME` copsd birimininkidir.
`hosts` notları: doğrulama (DNS dahil) kilit dışında `cops_hosts::Draft::new`, yazım `FileLock` altında ham belge üstünde (öteki kayıtlar ve anahtar sırası korunur); token günlüğe yazılmaz. Emin olunamayan istek yazmadan Python'a geçer: metin olmayan alan, denetim karakterli token, ASCII dışı ya da ayrıştırılamayan http(s) adresi, bozuk `host_loopback_ports`, bozuk/düzensiz belge. Aynı dilimde `cops-hosts` `guard::is_reach_loopback` Python'a eşitlendi: loopback muafiyeti artık AÇIK port ister (önce portsuz adres 80 sayılıp muaf tutulabiliyordu). `copsd` üzerinden HTTP testi yok; sınanan modülün kendisi.
