# rs-ep-hosts: uzak host vekili Rust'ta (Rust dalga 2, İz B3a; TASARIM + hazırlık, 6 Ara 2026)

Dayanak: `docs/rust-wave2-plan.md` B3 + §2 R1-R6, `docs/rs-hosts.md` "Entegrasyon sözleşmesi" ve "Python'dan bilinçli
farklar", `docs/rs-ep-term.md` (B2a/B2b), `py/claudeops/commands/web_hosts.py`, `py/claudeops/commands/web.py` (`do_GET`
uzak dalları, `_handle_files_download`, `_handle_files_upload`, `do_POST` host yönlendirmesi, `_json_notify`),
`py/claudeops/authz.py` (giden imza), enterprise `claudeops_enterprise/fwd/{core,wire}.py`, `__init__.py`
(`_register_fwd_standalone`) ve `crates/copsd-ent/src/lib.rs` (`build_hooks`).

Sahip onayı TBD#480: B3a evet, AMA "D2a canlıya oturduktan sonra". 6 Ara 13:3x ölçümünde D2a canlı DEĞİL (canlı copsd-ent
çekirdek `fa8a1967`; `/api/status` local 0 / fallback 5). Bu yüzden bu turda yalnız tasarım, test ve KAPALI bayraklı hazırlık
kodu: etkinleştirme dosyası yokken copsd rota tablosu bit bit aynı (testle kanıtlı), canlı davranış sıfır değişim.

## 1. Ölçüm ve hedef

Canlı `/api/front/stats` (cops, 6 Ara): `/api/term/output` 112 fallback'in 112'si `remote` (sorguda yerel olmayan `host` ya
da `X-Cops-Fwd*` başlığı; `cops-proxy::targets_remote`). Yerel panelde bu başlığı taşıyan istek ancak başka bir panel bize
imzalı vekil isteği gönderirse olur; yerel makine başka panelin host kaydında mı, ölçülmedi (canlıya istek YASAK). Tarayıcıdan
gelen `?host=yuhem|ulak_31` istekleri bu sayının büyük kısmı olmalı: B3a bunları Rust'ta cevaplar.

Diğer fallback'lerin dökümü canlıdan alınmadı (yasak). Koddan: `targets_remote` yalnız SORGUDAKİ `host`a bakar, POST
gövdesindeki `host`u görmez; yani uzak POST'lar (`/api/term/input` vb.) `remote` sayacında hiç görünmez, `fallback`ta görünür.

## 2. Yol dökümü ve sınıflama (Python'dan)

`web_hosts.py`: `HOST_ROUTED_PATHS` (POST, JSON gövde, 29 yol), `GET_HOST_ROUTED_PATHS` (GET, JSON, 14 yol),
`FILE_DOWNLOAD_PATH` (GET, ham yanıt), `FILE_UPLOAD_PATH` (POST, ham istek gövdesi). `cops-hosts::consts` aynı listeleri
taşır; `cops-ep-hosts` testi Python kaynağındaki kümeyi okuyup Rust listesiyle kıyaslar (sapma = kırmızı).

| Sınıf | Yollar | `host` nerede | Python işlevi | B3a adımı |
|---|---|---|---|---|
| GET okuma (JSON) | `/api/term/output`, `/api/term/history`, `/api/term/chat`, `/api/files/list`, `/api/files/read`, `/api/instances`, `/api/cli/status`, `/api/session/facts`, `/api/session/graphical`, `/api/ucli/checks`, `/api/ucli/checks-mode`, `/api/ucli/metrics`, `/api/ucli/metrics/sessions`, `/api/ucli/compare` | sorgu | `proxy_get` | **B3a-1 (bu tur, kapalı bayrak)** |
| İndirme | `/api/files/download` | sorgu | `proxy_get_raw` | **B3a-1** |
| Yükleme | `/api/files/upload` | sorgu | `proxy_post_raw` (akış) | B3a-2 (ön koşul: akışlı gövde kancası) |
| POST aksiyon | `HOST_ROUTED_PATHS` (start/stop/.../term/input/key/raw/resize/...) | JSON GÖVDE | `proxy_term_action` -> `proxy_action` + `_json_notify` | B3a-3 (ön koşullar §9, sahibe soru) |
| Akış (WS) | `/ws/term` uzak dalı, durum tüketicisi | sorgu | `term_output_relay`, push tüketicileri | B3b (poller tek sahip, R3) |
| Bilet kipi indirme | `/readfile/...` (`_handle_files_download(params)`) | bilet | `proxy_get_raw` | KAPSAM DIŞI (bilet deposu Python'da) |

`ambiguous_sessions` yalnız devir+kapat akışında (`_ho_stop_*`, `_remote_stop`, POST `/api/stop` `ho:true`); GET
yollarında yok. B3a-1'de hiç üretilmez; B3a-3'te `/api/stop` `ho:true` Python'da KALIR (aşağıda).

### Neden POST ve yükleme bu adımda yok

1. `RouteHook::route` gövdeyi görmez (yalnız `RequestView`); POST'ta `host` GÖVDEDE. Kanca ya yerel POST'ları da üstlenir
   (Rust yazamaz: R2) ya hiçbirini. Gövdeyi okuyup "Python'a bırak" diyebilen kanca türü yok (`may_pass` yalnız GET ve
   gövdesiz). Gerekirse yeni tür: gövdeyi sınırla okur, karar verir, bırakırsa TAMPONLANMIŞ gövdeyi Python'a yeniden yollar.
2. `_json_notify`: Python her başarılı uzak POST'tan sonra K5 olayı (`authz.emit_event`, enterprise sahiplik belgesi)
   ve `web_ws.notify_status_changed()` (bellekteki WS yayıncısı, R3) çağırır. Rust bunları yapamaz; atlarsa çok kullanıcıda
   sahiplik (K5), tek kullanıcıda panel tazeliği (2 sn yayın turunu beklemeden itme) bozulur. Köprü = Python'a yeni iç uç
   (`/api/_internal/notify`), yani Python'a ÖZELLİK: sahip kararı + `Python-exception` trailer'ı gerekir.
3. `/api/stop` `ho:true` host yönlendirmesinden ÖNCE Python'da arka plan işi başlatır (`_ho_stop_begin`); Rust bunu
   ayırt etmek için gövdeyi okumalı (madde 1).
4. Yükleme: Python 200 MiB'a dek AKITIR (`_BoundedReader`); `RouteHook` gövdeyi TAMPONLAR. Rust'ta bellek tepe noktası
   200 MiB olurdu. `cops-hosts::proxy_post_raw` akışlı gövde alır ama kanca türü vermez: B2b'deki `UpgradeHook` gibi
   "akışlı istek gövdesi" kancası (R6 benzeri) gerekir.

## 3. Uç başına Python davranışı (eşleme tablosu, B3a-1)

Ortak: `host` = `_host_from_qs` (`parse_qs` ilk dolu değer, `str.strip`, boş = `local`); yerel ya da istekte `X-Cops-Fwd*`
başlığı varsa kanca üstlenmez (Python). `name` = `(qs.get("name") or [""])[0].strip()`; `lang` yalnız tam `en` İngilizce,
gerisi `tr`. Uzağa giden sorgu Python'daki gibi AÇIK listeyle kurulur (istemcinin sorgusu AKTARILMAZ), sonra `cops-hosts`
kayıtlı token'ı `Authorization: Bearer` başlığında gönderir (sorguda DEĞİL), istemcinin `host`/`token`/`ticket`ı uzağa gitmez. Zaman aşımı: JSON `TERM_READ` 12 sn, indirme `ACTION` 200 sn.

| Uç | Python (web.py) | Önce yerel doğrulama | Uzağa giden sorgu (sırayla) | dedup | Sonradan |
|---|---|---|---|---|---|
| `/api/cli/status` | `proxy_get(path, host, {"lang"})` | yok | `lang` | evet | yok |
| `/api/ucli/checks-mode` | `{"name": nm}` (`nm` KIRPILMAZ) | yok | `name` (boş da gider) | hayır | yok |
| `/api/ucli/checks` | `{}` | yok | (boş) | hayır | yok |
| `/api/ucli/metrics`, `/metrics/sessions` | `{k for k in (name,since,limit) if qs.get(k)}` | yok | dolu olanlar, bu sırayla | hayır | yok |
| `/api/ucli/compare` | `{since}` dolu ise | yok | `since` | hayır | yok |
| `/api/instances` | `{"lang"}` | yok | `lang` | evet | `instances` dizisindeki her nesneye `host` = istek host'u |
| `/api/term/output` | `_term_remote_query` | `name` boş: 400 `name_required` | `name`, `lang`, `lite=1`?, `viewport=1`? | evet | `lite=1` ise `to_lite` (eski uzak `lite` bilmez) |
| `/api/session/graphical` | `{}` | yok | (boş) | hayır | yok |
| `/api/session/facts` | `names` virgülle böl, kırp, boşları at, `,` ile birleştir | yok | `names` (boş da gider) | hayır | yok |
| `/api/term/history` | `start`,`end` `int()` | `name` 400; sayı değil 400 `invalid_range` | `name`, `lang`, `start`, `end` (`str(int)`) | hayır | yok |
| `/api/term/chat` | `since` `int()` hata = 0; `mode` `full`/`last` | `name` 400 | `name`, `lang`, `mode`, `since` | hayır | yok |
| `/api/files/list` | `path` kırpılmış, doluysa | `name` 400 | `name`, `lang`, `path`? | hayır | yok |
| `/api/files/read` | | `name` 400, `path` 400 `path_required` | `name`, `lang`, `path` | hayır | yok |
| `/api/files/download` | `proxy_get_raw` | `name` 400, `path` 400 | `name`, `lang`, `path` | eşzamanlı aynı indirme geri çevrilir | ham gövde + `content-type`/`content-disposition` |

Rust karşılığı: `rust/crates/cops-ep-hosts/src/plan.rs` (`Endpoint::plan`), birim testleri her satırı ayrı sınar.

## 4. Hata kodu ve gövde tablosu (Python ile birebir)

| Durum | Python | Rust (`cops-hosts` + `cops-ep-hosts`) |
|---|---|---|
| `name`/`path` eksik, aralık sayı değil | 400 `_err(lang, key)` (`{"ok": false, "error": <metin>, "code": <key>}`) | aynı metin (`cops-ep-term::err` + `path_required`; parite testi web.py `ERR` sözlüğünü okur) |
| Kayıtsız host (JSON) | 200 `{"ok": false, "error": "unknown host: X", "code": "unknown_host"}` | aynı (`proxy::unknown_host`) |
| Taşıma hatası / JSON değil / nesne değil / dedup meşgul ve önbellek yok | 200 `{"ok": false, "error": "X unreachable: <neden>", "code": "host_unreachable"}` | aynı biçim; `<neden>` metni OS/kütüphane hatasında farklı olabilir (`cops-hosts` bilinçli fark) |
| İmza reddi (`fwd_policy=strict`) | **502** `{"ok": false, "error": "X: signed identity required, request not sent (<reason>)", "reason": <reason>}` | aynı (`proxy::refused_reply`); Rust'ta yalnız takılı `OutboundSigner` reddederse (çekirdekte imzalayıcı yok, bkz. §5) |
| Uzak cevap (her durum kodu, JSON nesne) | `(parsed, status)` aynen | aynen; anahtar SIRASI farklı (§8) |
| İndirme: kayıtsız host / taşıma / imza reddi | **502** `{"ok": false, "error": <mesaj>}` (`_handle_files_download` her hatada 502) | aynı: `proxy_get_raw` hatası durum kodundan bağımsız 502 |
| İndirme: başarı | uzak durum kodu + `content-type`/`content-disposition` + gövde | aynı |
| Yetkisiz | 401 `{"ok": false, "error": "unauthorized"}` (vekil önce) | aynı (vekil, B1'den beri) |
| `ambiguous_sessions` | yalnız devir+kapat (POST) | B3a-1'de yok; B3a-3'te Python'da kalır |

## 5. İmza (`Signer`)

- Arayüz ÇEKİRDEKTE VAR: `cops_hosts::sign::OutboundSigner` (Python `authz.set_outbound_signer` kancasının karşılığı;
  `SignRequest {principal, host_name, method, path, body}`, her denemede yeniden çağrılır, panik/geçersiz başlık = RED).
  `cops-ep-hosts` bunu `RemoteCfg::signer: Option<Arc<dyn OutboundSigner>>` olarak alır; copsd çekirdekte `None` verir.
- Enterprise karşılığı copsd-ent'te olmalı: `claudeops_enterprise/fwd/core.py::make_outbound_signer` + `sign_headers`
  (HMAC, `fwd_keys.json`, `ent_fwd_policy`, `remote_check`, gövde ≤ `MAX_BIND` 4 MiB sha256'ya bağlı, üstü "stream"
  imzası). Rust'ta yazılınca `copsd::Hooks`a yeni alan (`outbound_signer`) gerekir. DİKKAT: copsd-ent `build_hooks`
  `copsd::Hooks { local_auth, forward_filter, routes }` YAZIMIYLA kurar; alan eklemek enterprise derlemesini kırar, bu yüzden
  alan enterprise değişikliğiyle AYNI rev yükseltmesinde eklenir (bu turda eklenmedi).
- Tek kullanıcı kipinde Python ne yapar (koddan doğrulandı): enterprise eklentisi yüklüyse `_register_fwd_standalone` imzalayıcıyı
  HER ZAMAN kaydeder; `_principal` tek kullanıcıda `LEGACY`yi bağlar; imzalayıcı host anahtarı yoksa `ent_fwd_policy=warn`
  (varsayılan) altında `{}` döner = İMZASIZ. Canlı durum dizininde (6 Ara, yalnız okuma) `fwd_keys.json`, `ent_fwd_mode`,
  `ent_fwd_policy` YOK: canlı Python bugün uzağa imzasız gidiyor, Rust (`None`) ile AYNI.
- Sapma koruması (kod): imzalayıcı takılı DEĞİLKEN durum dizininde `fwd_keys.json` ya da `ent_fwd_policy` VARSA kanca
  isteği Python'a bırakır (`may_pass`; her istekte `spawn_blocking`te `stat`). Böylece `cops fwd install` sonrası Python imzalar,
  Rust imzasız gönderemez; strict'te Python 502 verir, Rust aynı isteği hiç göndermez.
- Kimlik: tek kullanıcıda `Caller::User(LEGACY)` (Python bağlı kimliği); çok kullanıcıda kanca KAYDEDİLMEZ (`RouteTable::get`
  kancası soranı bilmez, kullanıcı adına imza atılamaz; Y4 `host_acl` de Python'da). `cops-hosts` dedup anahtarında uid var.

## 6. `host=` ve `X-Cops-Fwd*` dallarının kapanışı

- B2a/B1 yerel kancaları (`/api/term/output|history`, `/api/instances`) uzak `host`ta `None` döner. B3a kancası AYNI desene
  İKİNCİ aday olarak kaydedilir (`RouteTable::get_also`, yeni; aday sırası kayıt sırası, yerel önce). Diğer 12 yolda yerel
  kanca yok: B3a kancası yalnız uzak `host`u üstlenir, yerel istek Python'a gider (bugünkü gibi).
- `X-Cops-Fwd*` = GELEN imzalı istek (başka panel bizi uzak host olarak kullanıyor). Doğrulaması enterprise Python
  (`fwd` authenticator) ya da copsd-ent'te Python'a sorulur ("Rust `X-Cops-Fwd*` tanımaz"). B3a bunu KAPATMAZ: başlık varsa
  kanca üstlenmez. Ayrıca Python vekili giden sorgudan `host`u siler ve gövdede `local`a zorlar: imzalı gelen istekte uzak
  `host` yapısal olarak olmaz (tek hop). Bu dal ancak Rust imza DOĞRULAYICISI (enterprise) gelince kapanır.

## 7. Uzak sürüm karışıklığı (eski uzak + yeni yerel)

- `lite`/`viewport`ı bilmeyen eski uzak tam kare döner: Rust da `lite=1`de `to_lite` uygular (Python gibi; `lite:true` gelen
  kare aynen geçer). e2e: sahte uzak `lite`ı yok sayar, yanıt yine lite.
- Eski uzakta olmayan uç (`/api/ucli/*`): uzağın 404 `{"error": "not found"}` yanıtı durum koduyla aynen geçer.
- JSON olmayan uzak yanıt (tünel hata sayfası): `host_unreachable` (200) "bad response (not JSON)".
- Uzak `require` kipinde imzasız istek: uzağın 401'i aynen (Python da imzasız gider).
- Uzak panel Rust/Python fark etmez: vekil HTTP sözleşmesine bakar.

## 8. Bilinen farklar (Python'dan)

1. Yanıt JSON anahtar SIRASI: `cops-hosts` `serde_json::Value` ile ayrıştırır (preserve_order KAPALI, R1): Rust sıralı
   anahtar yazar, Python uzağın sırasını korur. `cops-hosts`in kendi ürettiği hata gövdeleri (`unknown_host`,
   `host_unreachable`, imza reddi) de `json!` ile kurulduğu için sıralı (`{"code": .., "error": .., "ok": false}`); Python
   `{"ok": false, "error": .., "code": ..}`. §4'teki "aynı" içerik içindir. İstemci (`JSON.parse`) etkilenmez; `cops-parity` nesneleri sırasız kıyaslar.
   Bayt paritesi gerekirse `cops-hosts`a ham bayt dönen okuma yolu eklenir (öneri, bu turda yok).
2. Uzak yanıtta `NaN`/`Infinity` ya da i64/u64 dışı tam sayı: Rust `host_unreachable` ya da yuvarlama (serde), Python kabul.
3. Zaman aşımı adım başı + mutlak tavan 600 sn (`cops-hosts`); kanca süre sınırı JSON 60 sn, indirme 420 sn. Sınır aşılırsa
   `may_pass` yolu isteği PYTHON'A bırakır (GET, yan etkisiz: uzak isteği bir kez daha alır). Sayaçta `fallback` olarak görünür.
4. Bağlantı havuzu ve dedup önbelleği Python'dan AYRI (iki süreç): aynı uzağa bir havuz daha (en çok 4 boşta bağlantı/host).
5. `instances` dizi değil de sayı/mantıksal ise Python `TypeError` (500); Rust dokunmadan geçer.
6. İndirme en çok 201 MiB (`cops-hosts::MAX_RAW_BODY`; uzak 200 MiB'ta keser, pay çerçeve için); bellekte tamponlanır (Python da).

## 9. `/api/front/stats` sayacı (karar önerisi)

Öneri: Rust'ın cevapladığı uzak istek **`local`** sayılır (Rust cevapladı; `local`ın tanımı bu). `remote` alt sayacı yalnız
Python'a giden uzak istekleri sayar ve B3a-1 canlıya girince GET uçlarında ~0'a inmelidir (kalan: `X-Cops-Fwd*`, fwd
koruması, zaman aşımı). Ayrı `local_remote` alanı ŞEMAYI değiştirir (`cops front status`, Rust/Python araçları okuyor): bu
turda eklenmedi; gerekirse sahibe soru 3.

## 10. Kayıt bayrağı, geri dönüş

- Etkinleştirme dosyası `<durum dizini>/front_hosts_local` (D2a `front_status_local` kalıbı). Açılışta YOKSA hiçbir rota
  kaydedilmez (`copsd/tests/b3a_routes.rs`: tablo, dosyasız kurulumla BİREBİR aynı). Çok kullanıcıda (yerel yetki kancası)
  kaydedilmez.
- Dosya açılışta vardıysa kanca HER İSTEKTE yeniden bakar: dosya silinince istek Python'a (restart yok). Bu, uç bazlı
  `front_force_proxy`den ince bir şalter: `force_proxy` `/api/term/output` satırı B2a yerel dalını DA Python'a verir, dosyayı
  silmek yalnız uzak dalı.
- Uç bazlı geri dönüş: `front_force_proxy`ye önek + `kill -HUP <copsd>` (test: `b3a_routes.rs`). Tam geri dönüş:
  `rm front_hosts_local` (anında) ya da `copsd.prev`.

## 11. Dağıtım sırası (D2a SONRASI)

Kontrol listesi, sırayla (cops/copsdev yapar; bu iz deploy ETMEZ):
1. D2a canlı mı: `journalctl --user -u claudeops-front` içinde `/api/status` yerel uç açık satırı; `/api/front/stats`
   `GET /api/status` satırında `local` artıyor, `fallback` yalnız `forced` kadar; 24 saat `route_hook_failed` yok.
2. `rs/tmux` -> `main` birleşti, copsd-ent rev'i yükseldi (enterprise `docs/DEPLOY.md`), `bin/copsd-ent` yenilendi, yalnız
   `claudeops-front` restart. Dosya YOK: davranış aynı (stats'ta değişim olmamalı).
3. Ön koşul: `fwd_keys.json`/`ent_fwd_policy` yok (yoksa kanca zaten Python'a bırakır; varsa önce enterprise Rust imzalayıcı).
4. `touch ~/.claude/claudeops/front_hosts_local` + front restart (kayıt açılışta). Önce `front_force_proxy`ye uzak-yalnız
   yolları yazıp parite: canlı çift (8765 Rust / 28765 Python) üzerinde `?host=yuhem` ile `cops-parity
   requests/b3a-remote.json` (uzak oturum adı elle). 0 fark (sırasız) -> önekleri sil + HUP.
5. Gözlem: `/api/front/stats` `remote` düşüyor, `local` artıyor; panelde yuhem/ulak_31 terminali, dosya listesi, indirme
   (Chrome masaüstü + telefon); `diag.log`ta `route_hook_failed` yok.
6. Geri dönüş hazır: `rm front_hosts_local` (restart yok).

## 12. Sahibe sorular

1. B3a-3 (uzak POST: tuş, start/stop...) için Python'a `/api/_internal/notify` iç ucu (K5 olayı + WS itmesi) eklenmesi =
   Python'a özellik: `Python-exception` onayı verilir mi, yoksa POST'lar Rust'a ancak WS yayıncısı (R3) Rust'a geçince mi
   taşınsın? Öneri: ikincisi (B3b ile birlikte); tuş gecikmesi ölçülmeden taşımaya değmez.
2. Yükleme (B3a-2) için akışlı gövde kancası (`cops-proxy`a yeni kanca türü) şimdi mi, yoksa yükleme Python'da mı kalsın?
   Öneri: kalsın (seyrek kullanıcı eylemi, ölçümde yok).
3. `/api/front/stats`a `local_remote` alanı eklensin mi? Öneri: hayır; `remote`ın düşmesi yeter.

## 13. Doğrulanmayanlar

- Canlıdaki 112 `remote`un kaçının `host=` kaçının `X-Cops-Fwd*` olduğu (canlıya istek yasak). Yerel makine başka bir panelin
  host kaydında değilse hepsi `host=`.
- Gerçek uzak panellere (yuhem tmux 3.0a + devtunnel, ulak_31) karşı davranış: yalnız sahte uzakla (loopback) sınandı.
- copsd ikili boyutu artışı (`cops-hosts` tonic/rustls çeker): kapı `release` satırında ölçülür, B2b 11 682 632 bayttı.
- enterprise `tests/e2e/run_fwd.py` (imzalı iletim) Rust vekiliyle koşulmadı: çekirdekte imzalayıcı yok, fwd dosyası varken
  kanca Python'a bırakır.
- `to_lite`ın uzaktan gelen hata gövdelerinde Python'la aynı davrandığı yalnız B2a parite testlerinin kapsadığı kadar.

## 14. Uygulama (hazırlık kodu, canlıya çıkmaz)

| Parça | Yer | Not |
|---|---|---|
| İkinci aday kaydı | `cops-proxy/src/routes.rs` `RouteTable::get_also` | aynı GET desende yerel kancadan SONRA sorulur; `get`in yinelenen kayıt paniği aynen; farklı kimlik kuralına ikinci aday panikler |
| Uç planı | `cops-ep-hosts/src/plan.rs` `Endpoint::{ALL, path, plan, raw, has_local_hook}`, `tag_instances`, `path_required` | §3 tablosu; saf |
| Kanca | `cops-ep-hosts/src/lib.rs` `RemoteHook` (`may_pass`), `RemoteCfg::defer`, `StateHosts`, `FixedHosts` | `cops-hosts::HostClient` üstünde; `LEGACY` adına; JSON 60 sn, indirme 420 sn |
| Kayıt | `copsd/src/routes.rs` `register_hosts` (`register` sonunda) | yalnız `front_hosts_local` dosyası + tek kullanıcı; `HostClient::default()` (imzalayıcı yok) |
| Parite istekleri | `cops-parity/requests/b3a-remote.json` | canlı çift için (uzak `host=yuhem`, olmayan oturum `qqb3ayok`); `endpoints.json`a GİRMEZ (orada kayıtsız rota = kırmızı) |

Testler:
- `cops-ep-hosts/tests/plan.rs` (8): her ucun sorgusu/dedup/sonradan işlemi; Python `int()` uyumu; uç listesi `web_hosts.py`
  kaynağından ve `cops-hosts::consts`tan okunup kıyaslanır; `path_required` metni `web.py`dan okunur.
- `cops-ep-hosts/tests/fake_remote.rs` (6, ağsız: gerçek `Proxy` + sahte uzak + sahte Python): hata gövdeleri ve kodları (§4:
  unknown_host 200, host_unreachable 200, JSON değil, uzak 404 aynen, 400'ler, 401, imza reddi 502, indirme 502); uzağa giden
  sorgu (istemcinin `host`/`token`/fazlası gitmez, kayıtlı token `Authorization: Bearer` başlığında gider); eski uzaktan `lite`; `instances` etiketi; İKİ GERÇEK
  İSTEMCİ eşzamanlı aynı okuma (uzağa tek istek; ilkinde `busy`, sonra son başarılı yanıt); indirme başlık/gövde/durum;
  takılı imzalayıcının başlığı (`owner` = Python `LEGACY.uid`); şalterler (fwd başlığı, fwd dosyaları, etkinleştirme
  dosyası silinmesi, `force_proxy` yeniden yükleme) ve `/api/front/stats` (`local` 3, `remote` 5, `forced` 1).
- `copsd/tests/b3a_routes.rs` (4): dosyasız tablo BİREBİR aynı (sıra dahil), dosyayla +15 kayıt, çok kullanıcıda 0, dizin
  "dosya" sayılmaz; yerel kanca önce; her B3a rotası `b3a-remote.json`da; İKİLİ: sahte uzak + kapalı Python portu,
  `force_proxy` + SIGHUP uç bazında Python'a verir ve geri alır, dosya silinince restart'sız Python, süreç yaşar, stats.
- `cops-proxy/tests/route_table.rs`: `second_candidate_on_same_pattern_is_asked_in_order` + kötü kayıt paniği.

## 15. D2a canlı olunca yapılacaklar (kısa liste)

1. §11 sırası: D2a 24 saat temiz -> `main` + copsd-ent rev + yalnız front restart (dosya YOK, davranış aynı) -> fwd dosyası
   yok mu -> B1 kalıbıyla (önce `front_force_proxy` önekleri, sonra dosya + restart, parite 0 farkla önekler silinir + HUP)
   `front_hosts_local` açılır -> gözlem -> geri dönüş `rm front_hosts_local`. Ortak üç yolun (`/api/instances`,
   `/api/term/output|history`) önekleri B2a/B1 yerel dalını da Python'a verir: parite sırasında bunu bilerek kısa tut.
2. Bayt paritesi istenirse `cops-hosts`a ham bayt okuma yolu (§8.1) ayrı iş.
3. B3a-2/B3a-3 sahip cevabına bağlı (§12).

## 16. Kapı sonuçları (6 Ara, `gate-b3a.sh`, günlükler `~/.claude/claudeops/backups/gates/rstmux/b3a-*`)

cargo workspace `--no-fail-fast` 0 (1614 geçti, 0 kaldı, 3 yok sayıldı), copsd 0 (52), clippy `-D warnings` 0, fmt 0, dört
eşleme `--check` 0 (stew, proc, rev, hosts), `preserve_order` 0, release 0: copsd 12 571 328 bayt (B2b 11 682 632: +888 696,
`cops-hosts` + `cops-ep-hosts`; çoğu tonic/rustls). Python tam paket 0 (dal `origin/main` farkında `py/` olduğu için koştu;
bu iz Python'a dokunmadı).

## 17. Canlı açıldı (6 Ara 17:4x, copsdev, çekirdek `5c7918e9`, copsd-ent `44f790a`)

`fwd_keys.json`/`ent_fwd_policy` yok; `front_hosts_local` oluşturuldu + yalnız `claudeops-front` restart. `front_status_local` YOK
(D2a `/api/status` RSS yüzünden kapalı, bkz. rs-ep-status §11); §11 madde 1'deki "24 saat D2a" şartı bu yüzden karşılanmadı,
B3a uçları `/api/status`'tan bağımsız.
- Parite (canlı çift, `host=yuhem`): `cli/status`, `ucli/checks`, `ucli/metrics`, `session/graphical`, `instances`,
  `term/output?lite=1`, `files/list`, `term/history`, `session/facts` JSON olarak eşit (`facts` yalnız `started_age_s`
  zaman farkı). `host=ulak_31` (`instances`, `cli/status`, `ucli/checks`) ve geçersiz host eşit. Bayt sırası farkı yok (JSON).
- Hız aynı bantta (88-190 ms, Python 87-185 ms); `copsd-ent` RSS 12,7 MB.
- Sayaç: `/api/front/stats` bu uçlarda `local` artıyor, `fallback` 0. `route_hook_failed`/panik 0 (5 dk).
- Yapılmayanlar: Chrome masaüstü/telefon paneli ile elle gözlem, uzaktan imzalı iletim (fwd dosyası yok), 24 saatlik gözlem.
- Geri dönüş: `rm ~/.claude/claudeops/front_hosts_local` (restart gerekmez, kanca her istekte bakar); ya da `copsd-ent.prev`.

## 15. B3a-2: uzak `host` akışlı yükleme (11 Ara, rstmux; TBD#483 s.2)

- `cops-ep-hosts::upload::RemoteUploadHook` (`StreamHook`): `POST /api/files/upload` uzak `host`u. Gövde tamponlanmaz; vekilin parçaları `http_body_util::channel` (4 parça) üzerinden `HostClient::proxy_post_raw`a akar (Python `web_hosts.proxy_post_raw(self.rfile)` eşi). Sorgu Python gibi normalleşir (`name`, `lang`, `filename`, `overwrite=0|1`, `path`; `host` düşer, uzak token `Authorization: Bearer` başlığında), `Content-Type` aktarılır.
- Karar gövdeden ÖNCE; şunlar `Pass` (Python aynı yanıtı verir, gövde okunmamış): `front_hosts_local` yok, `fwd_keys.json`/`ent_fwd_policy` var ve imzalayıcı takılı değil, gelen `X-Cops-Fwd*`, host listesi okunamadı, bilinmeyen host, `name`/`filename` eksik, boş ya da 200 MiB üstü `Content-Length`.
- Uzak yanıtı gövde bitmeden verirse (ör. 413) o yanıt döner; istemci yarıda keserse uzağa eksik gövde bitirilmez (görev iptal, bağlantı düşer; istemciye 400).
- Tek yola tek kanca kaydedilebildiğinden `copsd::routes::register_upload` yerel (`front_upload_local`) ve uzak (`front_upload_remote`) dalı tek kancada birleştirir; anahtarlar bağımsız, ikisi de VARSAYILAN KAPALI, çok kullanıcıda kayıt yok. Geri dönüş: dosyayı sil + SIGHUP/restart.
- Testler `cops-ep-hosts/tests/upload.rs` (300 KB gövde bayt bayt, sorgu normalleşmesi, Pass koşulları, kesik gövde). Kapı: fmt, clippy -D warnings, `cargo test -p cops-ep-hosts -p cops-ep-files -p copsd` temiz.
- Açık: imzalayıcı (enterprise `fwd`) copsd-ent'te takılıyken akışlı yolun imzası (`sign(..., None)`, gövdesiz) e2e (`run_fwd.py`) ile koşulmadı; imzalayıcı yokken `fwd` dosyası varsa Python'a düşer. Gerçek uzak panele karşı denenmedi (yalnız loopback sahte uzak).
