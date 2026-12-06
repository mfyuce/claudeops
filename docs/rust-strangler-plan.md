# Rust strangler geçişi: plan (20 Kas 2026)

Durum: PLAN; 22 Kas itibarıyla `rust/crates/` altında 6 crate var (cops-auth, copsd, cops-local, cops-metrics, cops-progress, cops-proxy) ve copsd canlı (8765, arkada Python 28765). Plan onayı sahip kararına bağlıydı (TODO "ÖNCELİK 1, sahip 20 Kas akşam" maddesi, direktif `c8863ebd8b21`, ek direktif `05fcd83e3618`).

Sahip kararı (20 Kas akşam, TBD#259 kapandı): Python'a yatırım yok. Önde Rust sunucu: dışa açık panel portunu dinler, React dist'ini sunar, kendi yazdığı uçları kendisi cevaplar, bilmediği HER isteği (HTTP ve WS) arkadaki Python'a vekil iletir. Uçlar zamanla Rust'a taşınır; Rust hepsini alınca Python kalkar. Yeni özellik Rust'ta; Python'a yalnız zorunlu hata düzeltmesi. UI React+TypeScript kalır (Rust/WASM UI yok). Yeni modüller DB tabanlı: SQLite bugün, çok kullanıcılı prod'da Postgres; `sqlx`, SQLite'a özgü sözdizimi yok. Dalgıç = enterprise `crates/dalgic`; panel API'si Rust sunucunun ilk yerel ucu.

## 0. Okunan dayanak

Bu plan aşağıdakilere dayanır (okundu; satır numaraları bu tarihteki koddan):

- `TODO.md` 2734, 2737, 2738, 2745 (karar, tip tek kaynak eki, plan içeriği).
- `docs/derbent-integration-plan.md`; derbent repo `README.md`, `Cargo.toml` (Pingora 0.9.1, rustls, `vendor/pingora-proxy` yaması, `docs/ws-flake-2026-11-18.md` anılıyor).
- `py/claudeops/authz.py` (`Principal`, `Resource`, `RequestView`, `_ACTION_TABLE`, `action_for`, K1/K2/K3/K9 kancaları, `spawn_env`).
- `py/claudeops/extensions.py` (`register_route`, `register_public_route`, `register_api_route`, `register_ui_extension`, `register_command`, `register_mcp_server`, `cops_ext` çerezi = token'ın HMAC'i).
- `py/claudeops/commands/web.py`: `_Handler` (4683-), `_authorized` (4762, `?token=` ya da `Authorization: Bearer`, `compare_digest`), `_principal` (4811), `_gate` (4826), `_authorized_ws` (4839), `do_GET` dallanması (5283-5400: `/assets/` ve `/favicon.svg` kimliksiz, `/q/`, `/readfile/`, `/api/agents/`, eklenti rotaları, sonra genel kapı), `_question_page` (5673, `?k=` soru anahtarı), `/api/ws-ticket` (5794), `end_headers` güvenlik başlıkları (CSP, XFO, nosniff), `DEFAULT_HOST = 127.0.0.1`, `DEFAULT_PORT = 8765`, `ThreadingHTTPServer`.
- `py/claudeops/ws_ticket.py` (30 sn, tek kullanım, yalnız bellekte, kimliğe bağlanabilir), `read_ticket.py` (HMAC + 1800 sn).
- `py/claudeops/commands/web_hosts.py` (uzak hostlara `?token=` ile vekil, `HOST_ROUTED_PATHS`, tek hop zorlaması, rest/ws/grpc kademeleri).
- `py/claudeops/commands/web_ws.py` (yayıncı 2 sn tick, `server_started_at`).
- `claudeops-enterprise`: `Cargo.toml` (workspace, `crates/dalgic`), `crates/dalgic/Cargo.toml` (sqlx 0.8 `any`+`sqlite`+`postgres`), `claudeops_enterprise/__init__.py` (kayıtlı rotalar, `_register_dalgic`), `dalgic/client.py` (ikiliyi `subprocess` ile çağırır), `auth/service.py` (çerez `cops_t` = JWT, PAT `Bearer cpu_`, `client_addr` giriş denemesi için), `docs/SIGNED-IDENTITY-FORWARDING.md`, `docs/DEPLOY.md`.
- `py/webui/src/hooks/useStatus.ts`, `py/webui/src/state/statusDefaults.ts` (görev metnindeki `hooks/statusDefaults.ts` yolu yanlış; dosya `state/` altında), `py/webui/src/api/types.ts` (1289 satır, elle), `api/client.ts` (`TOKEN` sayfa URL'sinden, `wsAuthQS`).
- `~/.config/systemd/user/claudeops-web.service` (`KillMode=process`, `Restart=always`, `bash -ic python3 -m claudeops web`) ve enterprise drop-in.
- Hafıza notları: sahip ölçümü 19 Kas (ulak_31: iki eşzamanlı istek 0,4-1,7 sn'den 6-9 sn'ye; Python panel 284 MB, boşta %13-16 CPU; Rust parçalar 7-15 MB, %0), ulak_31 ve yuhem servis klonu yolları, yuhem `.venv` yorumcusu, uzak ölçüm yöntemi (60 sn `/proc` farkı + aynı saat A/B).
- `rust/` dizini claudeops'ta ARTIK YOK (`2fb181f`: eski `rust/screenshare` kaldırıldı; uzakgoz ayrı repo). Yani claudeops'ta şu an Rust kodu yok; ilk Rust kodu enterprise `crates/dalgic`.

## 1. Rust çerçevesi

**Seçim: axum (hyper 1 + tokio + tower) üzerine kendi ince vekil katmanı.** `Router` yerel uçları taşır, `Router::fallback` her bilinmeyen isteği hyper istemcisiyle Python'a akıtır. WS vekili çerçeve ayrıştırmadan yapılır: istemci ve Python tarafında `hyper::upgrade::on` ile iki ham bağlantı alınır, `tokio::io::copy_bidirectional` ile bayt kopyalanır. Gövdeler akış halinde (tamponsuz) geçer: `/api/files/upload` (64 MB'a kadar), `/api/files/download`, `/api/audio/live.mp3`, `/ws/desktop` ham vekili.

Gerekçe:

- Strangler'ın asıl işi "çok sayıda YEREL uç + geri kalanı vekil". axum'da yerel uç birinci sınıf (çıkarıcılar, serde, tower katmanları, `axum::extract::ws`); vekil tek fallback fonksiyonu.
- Pingora `ProxyHttp` modeli vekil önceliklidir: yerel cevap `request_filter` içinde elle yazılır, yönlendirici/çıkarıcı yoktur. 100+ uç yazılacak bir sunucu için yanlış soyutlama.
- derbent README'si stok pingora-proxy 0.9.1'de WS tünelinin 101'den hemen sonra kopabildiğini yazıyor (yükte yaklaşık 10 yükseltmede 1) ve yamalı `vendor/pingora-proxy` taşıyor. Panelin üç WS yolu (`/ws`, `/ws/term`, `/ws/desktop`) sıcak yol; yamalı vendor bağımlılığı burada risk.
- Kurum kısıtları (uzak hostlarda sudo yok, tek ikili): ikisi de rustls ile OpenSSL'siz derlenir; fark yok. derbent sürüm ikilisi yaklaşık 10,8 MB (README ölçümü); axum ikilisinin boyutu doğrulanmadı.

Alternatifler:

| Seçenek | Artı | Eksi |
|---|---|---|
| axum + hyper fallback (seçilen) | yerel uç yazımı kolay, WS ve akış hyper ile doğrudan, ekosistem geniş | vekil filtrelerini (başlık temizleme, X-Forwarded) kendimiz yazarız (yaklaşık 200-300 satır, tahmin) |
| derbent/Pingora'yı öne koymak | vekil filtreleri hazır (`StripCookie`, `AddForwardedHeaders`, `RewriteLocation`, `RequestSize`) | yerel uç modeli zayıf; WS yarış yaması; derbent'in kapsamı "uygulama geçidi", panel değil |
| derbent önde + axum arkada + Python arkada | her biri kendi işinde | üç süreç, iki hop, gecikme bütçesi ve hata ayıklama ikiye katlanır |
| actix-web | hızlı, olgun | kendi aktör çalışma zamanı; hyper upgrade ile ham WS tüneli daha dolambaçlı; ekipte deneyim yok (ucli tokio tabanlı) |

derbent'ten yeniden kullanılacaklar (kod değil, kural ve test kalıbı): hop-by-hop başlık listesi, `StripCookie=cops_*` mantığı (vekil Python'a giderken DEĞİL, derbent uygulamalarına giderken), `AddForwardedHeaders` sırası, sahte upstream ile entegrasyon testi kalıbı, `bench/loadgen` yöntemi. Ortak crate'e çıkarma yalnız iki tarafta da kullanılan kod belirince (bkz. Açık soru 6).

## 2. Repo ve crate yeri; OSS çekirdek / enterprise ayrımı

**Seçim: çekirdek claudeops (public) repoda yeni `rust/` cargo workspace; enterprise kendi repoda, çekirdek kütüphaneye bağımlı AYRI bir ikili üretir. Bağımlılık tek yönlü: enterprise -> çekirdek.** Python'daki kural ("çekirdek eklenti paketini ASLA içe aktarmaz", `extensions.py` başlığı) aynen korunur.

Önerilen düzen:

```
claudeops/rust/                      (public)
  Cargo.toml                         workspace
  crates/cops-api/                   istek/yanıt yapıları (serde + ts-rs), başka bağımlılık yok
  crates/cops-auth/                  web.token, cops_ext HMAC, read_ticket doğrulama, Principal/Resource, action_for tablosu
  crates/cops-proxy/                 Python'a HTTP+WS vekil, başlık temizleme
  crates/cops-server/                kütüphane: Router kurulumu, eklenti sözleşmesi (trait), statik dist, run()
  crates/copsd/                      OSS ikili: cops_server::run(vec![])
claudeops-enterprise/crates/         (private)
  dalgic/                            mevcut (lib + CLI); HTTP işleyicisi buraya `api` modülü olarak eklenir
  cops-ent/                          Extension trait uygulaması (dalgic rotaları, ileride auth)
  copsd-ent/                         ikili: cops_server::run(vec![Box::new(cops_ent::Ent::new())])
```

Enterprise, çekirdeği git bağımlılığı (sürüm etiketiyle) ya da yerel geliştirmede `[patch]` ile yol bağımlılığı olarak alır.

Alternatifler:

- **Çekirdekte cargo özellik bayrağı (`--features enterprise`) + private repoya opsiyonel git bağımlılığı:** reddedildi. Cargo, `Cargo.lock` üretirken opsiyonel bağımlılıkları da çözer (bilinen davranış; bu repo için denenmedi, doğrulanmadı), yani OSS kullanıcısının derlemesi private repoya erişmeye çalışır. Ayrıca public `Cargo.toml` private repo adresini ifşa eder.
- **Dinamik eklenti (dylib, `abi_stable`, WASM):** reddedildi. Rust'ta kararlı ABI yok; WASM sunucu eklentisi bu ölçek için ağır.
- **Enterprise ayrı süreç (yan servis, derbent `ExternalFilter` gibi HTTP ile kancalar):** yalnız geçiş dönemi kimlik doğrulaması için kullanılır (bkz. 4); kalıcı model olarak gecikme ve işletim yükü ekler.

Kanca sözleşmesi (`cops-server` içinde, Python `ExtensionAPI` karşılığı):

```rust
pub trait Extension: Send + Sync {
    fn register(&self, api: &mut ExtensionApi) -> anyhow::Result<()>;
}
```

`EXTENSION_API_VERSION` derleme zamanı sabiti olarak kalır ve `/api/status` yanıtında ilan edilir; ama enterprise ikilisi çekirdek kütüphaneyle birlikte derlendiği için sürüm uyuşmazlığı çalışma zamanında değil derleme hatası olarak çıkar (Python'daki `REQUIRES_CORE_API` reddinin daha güçlü karşılığı).

## 3. Python'un iç porta taşınması, dışa açık portun devri, kesinti

Bugün: Python `127.0.0.1:8765` dinliyor (yerel), Cloudflare tüneli `localhost:8765`'e gidiyor; `claudeops-web-react.service` 8766'da ikinci panel (feature dalı); izole e2e 8790; uzakgoz 8877; derbent uygulama portları için önerilen aralık 18100-18199.

Hedef: Rust `8765`'i alır (bugünkü `--host` değeriyle aynı adrese bağlanır); Python `127.0.0.1:18765` (öneri; boş olduğu doğrulanmadı, kurulumda denetlenir) iç porta geçer. Tünel, uzak hostların `hosts.json` `base_url`'leri ve tarayıcı yer imleri DEĞİŞMEZ, çünkü dış port aynı kalır.

Adımlar (yerel):

1. Rust ikilisi derlenir, `~/.claude/claudeops/bin/copsd` (enterprise kurulumda `copsd-ent`) yoluna kopyalanır (dalgic istemcisinin de aradığı dizin).
2. Yeni birim `claudeops-front.service` (Rust): `ExecStart=%h/.claude/claudeops/bin/copsd --listen 127.0.0.1:8765 --upstream 127.0.0.1:18765 --dist <repo>/py/webui/dist`, `Restart=always`. Python birimine bağımlı DEĞİL (`Wants=` yok): Python düşükken Rust kendi uçlarını ve statik dosyaları sunmaya devam eder, vekil uçlar 502 + JSON `{"error":"backend_down"}` döner.
3. Python birimine drop-in: `ExecStart=` yeniden tanımlanır, `--host 127.0.0.1 --port 18765` (bayraklar mevcut). `KillMode=process` korunur (oturumlar Python yeniden başlarken yaşar).
4. Geçiş: `daemon-reload`, `restart claudeops-web` (Python iç porta geçer, 8765 boşalır), hemen `start claudeops-front`. Kesinti = bugünkü normal Python yeniden başlatma süresi + Rust'ın bağlanma süresi. Python yeniden başlatma süresi ÖLÇÜLMEDİ; ilk aşamada ölçülür. UI zaten dayanıklı: `useStatus` WS üstel geri çekilmeyle (1 sn'den 20 sn'ye) yeniden bağlanır, 10-15 sn REST yedek yoklaması var.
5. Sonraki tüm Python yeniden başlatmaları dış portu KAPATMAZ: Rust ayakta kaldığı için yalnız vekil uçlar birkaç saniye 502 verir. Bu, bugünkünden iyi bir yan kazanç.

`server_started_at`: UI, değeri değişince sayfayı yeniden yükler (`useStatus.ts`). `/api/status` Python'dayken değer Python'un; Rust'a taşındığında `max(rust_start, python_start)` gibi birleşik bir değer ya da ayrı `build` alanı tasarlanır, aksi halde Python yeniden başlatması yeni dist'i tetiklemez (bkz. Risk 5).

`npm run build` = canlı dağıtım kuralı korunur: Rust dist'i diskten çalışma zamanında okur (gömmez), böylece dist değişikliği Rust yeniden başlatması gerektirmez. Uzak hostlarda da git klonu var, aynı yol geçerli.

## 4. Kimlik, token, çerez, `/q/` anahtarı, WS bileti, Principal: vekilde korunma

Temel ilke: **geçiş boyunca vekillenen isteklerde kimliği yalnız Python doğrular; Rust kimlik bilgisine dokunmaz, onu yalnız taşır.** Rust yerel uçlarında kimliği kendisi doğrular (aşamalı, aşağıda).

Vekil davranışı (vekillenen istekler):

- `Cookie`, `Authorization`, sorgu dizesi (`?token=`, `?ticket=`, `?k=`, `?s=`), gövde: DEĞİŞTİRİLMEDEN iletilir. `Set-Cookie` yanıtları (`cops_ext`, `cops_t`) değiştirilmeden geri iletilir. Böylece `_authorized`, `_principal`, `ws_ticket.consume_principal`, `/q/` anahtar denetimi, `/readfile/` HMAC bileti, `/api/agents/` ajan token'ı, K1 authenticator (JWT çerez, `Bearer cpu_` PAT) Python'da bugünkü gibi çalışır.
- Hop-by-hop başlıklar (`Connection`, `Keep-Alive`, `Proxy-*`, `TE`, `Trailer`, `Transfer-Encoding`, `Upgrade`, WS yolları hariç) iki yönde de silinir.
- **İstemciden gelen** `X-Forwarded-For`, `X-Forwarded-Proto`, `X-Forwarded-Host`, `Forwarded`, `X-Real-IP` ve `X-Cops-Front-*` başlıkları SİLİNİR, sonra Rust kendi değerlerini yazar. Bu, istemcinin sahte IP ya da sahte ön-kapı kimliği basmasını engeller.
- Python'un `client_address` okuduğu yerler var: `_request_view` (`RequestView.client_addr`), `RouteRequest.client_addr` (enterprise giriş denemesi sınırlaması bununla), `_session_lock` olay günlüğü, ucli kontrol kipi günlüğü. Vekil arkasında hepsi `127.0.0.1` görür, yani giriş kaba kuvvet sınırı tüm istemcileri tek IP sayar. Python'a gereken tek küçük değişiklik: `X-Forwarded-For`'u YALNIZ eş adres loopback VE `X-Cops-Front` başlığı ön-kapı gizlisiyle eşleşiyorsa (`~/.claude/claudeops/front.secret`, 0600, `compare_digest`) güven. Gizli olmadan güvenilmez, çünkü aynı makinedeki başka süreçler de iç porta bağlanabilir.
- Erişim günlüğü: Rust sorgu dizesini ASLA ham yazmaz (`token`, `ticket`, `k` gizlenir), `Authorization` ve `Cookie` yazmaz. ws_ticket'ın varlık nedeni zaten token'ın günlüğe düşmemesi.
- `Host` başlığı Python'a özgün haliyle iletilir (Python bugün `Host`'a bakmıyor, yalnız `Origin` bir günlük alanında okunuyor; değiştirmek için neden yok).
- Güvenlik başlıkları: vekillenen yanıtlar Python'un CSP/XFO/nosniff başlıklarını taşır; Rust bunlara ikinci kopya EKLEMEZ (iki CSP kesişir; Python'da eklenti yolu için aynı kural var: `_ext_own_csp`). Rust'ın kendi yanıtları aynı sabit CSP'yi `end_headers` ile birebir aynı metinle verir (tek kaynak: `cops-server` sabiti; Python kalkana kadar ikisini eşit tutan bir test).
- `X-Cops-Fwd` / `X-Cops-Fwd-Sig` (enterprise imzalı kimlik iletimi, TASARIM aşamasında): bunlar yerel panelden uzak panele gider. Uzak paneldeki Rust ön kapı bunları SİLMEZ, Python'a aynen iletir; doğrulama Python'daki enterprise authenticator'da kalır, Rust'a taşınınca Rust'ta yapılır. Yerel tarafta giden imzalama (`outbound_headers` kancası) web_hosts Python'dayken Python'da kalır. İki tasarım çelişmez; tek koşul, Rust'ın bu iki başlığı "istemci basamaz" listesine KOYMAMASI.

Rust yerel uçlarında kimlik (aşamalı):

- **Tek kullanıcı (authenticator yok):** Rust `web.token` dosyasını okur, `?token=` ve `Authorization: Bearer` adaylarını sabit zamanlı karşılaştırır (Python `_authorized` ile aynı kural: boş token = kapalı, ASCII olmayan aday = red). `cops_ext` çerezi (`HMAC-SHA256(token, "claudeops-ext-session")`) ve `read_ticket` HMAC'i Rust'ta da hesaplanabilir; token dosyası tek doğruluk kaynağı.
- **Çok kullanıcı (enterprise authenticator kayıtlı):** JWT çerezi, PAT, iptal listesi, kullanıcı deposu bugün Python enterprise `AuthService`'te. Geçişte Rust, yerel uçları için Python'a iç kimlik sorusu sorar: `POST /api/_internal/authz` (yalnız loopback + `X-Cops-Front` gizlisi; girdi: yöntem, yol, sorgu, `Cookie`, `Authorization`, istemci IP; çıktı: `Principal {uid, roles, kind, ticket_id}` ve istenen eylem + kaynak için izin). Önbellek yok ya da en çok 2 sn (iptal gecikmesi bütçesi; Açık soru 3). Dalgıç gibi düşük trafikli yönetici uçları için bu maliyet önemsiz. Auth tamamen Rust'a taşınınca (Aşama 4) bu iç uç kalkar.
- `Principal`, `Resource`, `action_for` tablosu `cops-auth` crate'inde Rust tipi olur; `_ACTION_TABLE` iki dilde tutulduğu sürece eşitlik testi (Python tablosunu JSON'a döken bir test + Rust tarafında okuyan test) zorunlu. Python'daki "her uç `ACTIONS`ta adlandırılmış olmalı" testinin Rust karşılığı: her yerel rota bir eylem adıyla kaydedilmeden `Router`'a eklenemez (derleme zamanı API'si).

WS bileti: bilet deposu Python belleğinde. Kural: **bir durumun sahibi, onu tüketen son uç taşınana kadar Python'dur.** `/ws` Rust'a taşındığında `/api/ws-ticket` ve `/ws/term` Python'da kalabilir; Rust `/ws` el sıkışmasında bileti Python'a `POST /api/_internal/ws-ticket/consume` ile tükettirir (bağlantı başına tek loopback çağrısı) ve dönen Principal'ı kullanır. `/ws/term` da taşındığında depo Rust'a geçer ve `/api/ws-ticket` Rust ucu olur.

`/q/` anahtarı: soru deposu değnekçide; `/q/` en son aşamaya (değnekçi) kadar vekillenir, anahtar sorguyla Python'a gider. Rust yalnız günlükte gizler.

## 5. Enterprise kancalarının Rust karşılığı

| Python (`ExtensionAPI`) | Rust (`ExtensionApi`) | Not |
|---|---|---|
| `register_api_route(prefix, fn, methods, action)` | `api_route(prefix, action, methods, axum::Router)` | önek `/api/enterprise/` ile başlar ve `/` ile biter; `action` `(admin|self)\.[a-z_]+`; kimlik + `_gate` karşılığı + denetim katmanı çekirdekte bir tower katmanı olarak sarılır, eklenti atlayamaz. JSON olmayan POST 415 kuralı korunur. |
| `register_route(prefix, fn, methods)` | `route(prefix, methods, Router)` | çekirdek yüzeyle çakışan önekler (`/api/`, `/ws`, `/v1/`, `/q/`, `/assets/`) aynı listeyle reddedilir |
| `register_public_route("/api/auth/", ...)` | `public_auth_route(Router)` | yalnız `/api/auth/` |
| `register_ui_extension(id, dir, roles, title, entry, title_en, group)` | `ui_extension(UiExtension { .. })` | aynı kimlik regex'i, `group` `""|tools|settings`; `/api/ui/extensions` ve `/api/ui/ext/<id>/<dosya>` (traversal/symlink koruması) Rust'a taşındığında. UI tarafı (`uiApi = 1`, `mount(el, ctx)`) DEĞİŞMEZ. |
| `register_command(name, fn, help)` | `command(clap::Command, fn)` | `cops` CLI Python'da kaldıkça Python kancası geçerli. Rust ikilisi alt komut kabul eder (`copsd-ent dalgic ...`); dalgic zaten bağımsız CLI. CLI'nın Rust'a geçişi bu planın son aşamasına kalır. |
| `set_authenticator` / `set_authorizer` / `set_status_filter` / `register_audit_sink` | `trait Authenticator`, `trait Authorizer`, `trait StatusFilter`, `trait AuditSink` (`Arc<dyn ..>`) | fail closed kuralı aynen: authenticator hata = 401, authorizer hata ya da false = 403. |
| `on_session_event`, `on_agent_child`, `set_spawn_hook` | aynı adlı trait'ler | oturum yaşam döngüsü Python'dayken Python'da kalır; taşınınca Rust'a. |
| `register_mcp_server`, `attach_mcp_to_sessions` | ertelendi | MCP stdio sunucusu `cops mcp-ext`; CLI ile birlikte taşınır. |
| `register_doc_prefix` (statedocs) | sqlx tabanlı belge deposu | yeni modüller DB tabanlı; statedocs'un Rust karşılığı ayrı plan. |

Geçiş dönemi ikili kayıt: bir `/api/enterprise/...` öneki Rust'a taşındığında Python tarafındaki kaydı kapatılır (enterprise `__init__.py` bayrağı; Dalgıç için `ent_dalgic` zaten var ve bugün kapalı), yoksa aynı önek iki yerde yaşar. Rust rotaları vekilden ÖNCE eşleştiği için çakışma güvenli tarafa düşer (Rust kazanır), ama Python kodunun ölü kalmaması için kayıt kapatılır.

## 6. Uzak hostlar (ulak_31, yuhem) dağıtımı

Bilinen gerçekler (hafıza notları): ulak_31 servisi `/home/claudeops/claudeops/py` klonundan, `/usr/bin/python3` ile; yuhem servisi `/home/gpuadmin/ancient-script-pipeline/cc/claudeops` klonundan, `py/.venv/bin/python3` ile; ikisi de `systemctl --user` birimi, `KillMode=process`. Uzak `origin`'ler farklı (yuhem GitLab, ulak_31 GitHub, ikisi https). SSH yok; erişim panelin `shell_yuhem` gibi kabuk oturumları ve `/api/term/*` üzerinden. yuhem'de `gpuadmin`'in parolasız sudo'su var ama kullanılmayacak (paylaşılan sunucu). Uzak glibc sürümleri DOĞRULANMADI; yereldeki glibc 2.35.

**Seçim: statik musl ikili (`x86_64-unknown-linux-musl`), rustls, OpenSSL yok.** glibc sürümünden bağımsız, kopyala-çalıştır. Derleme yerelde yapılır. Uzak mimarinin x86_64 olduğu DOĞRULANMADI (ilk iş: `uname -m`).

Dağıtım yolu:

1. Yerelde `cargo build --release --target x86_64-unknown-linux-musl`; ikili repoya GİRMEZ (git'te ikili tutulmaz).
2. Uzak hosta aktarım: (a) panelin mevcut `/api/files/upload` ucu (host-routed, 64 MB sınır) ile `~/.claude/claudeops/bin/copsd.new`'e yükleme, sha256 doğrulaması, `mv` ile atomik değiş (öneri, yeni bağımlılık yok); (b) GitLab/GitHub release varlığı + uzakta `curl` (dış ağ erişimi uzakta doğrulanmadı); (c) uzakta `cargo build` (uzakta Rust araç zinciri doğrulanmadı, ulak_31 paylaşımlı K8s düğümü, derleme yükü istenmez). Öneri (a).
3. Birimler: yereldeki gibi `claudeops-front.service` + Python drop-in'i; `systemctl --user` (sudo gerekmez). Kurulum betiği `scripts/bootstrap-remote-host.sh` kalıbında, uzak kabukta tek satırlık komutlarla (mobil kuralı: çok satırlı heredoc yok).
4. Sürüm uyumu: Rust ikilisi `/api/status`'a `front: {version, commit, api: 1}` ekler (`/api/status` Python'dayken yanıt gövdesine Rust dokunmaz; bunun yerine yanıt başlığı `X-Cops-Front: <commit>` ve ayrı `GET /api/front/version` ucu). Yerel panel uzak hostun ön kapı sürümünü Hostlar rozetinde gösterir (mevcut `build.stale` ile birleşik). Python ve Rust aynı commit'ten dağıtılır; Rust kendi derlendiği commit'i, Python `build_info` commit'ini bilir; ikisi farklıysa rozet uyarır.
5. Sıra: önce yerel (en az bir hafta), sonra ulak_31 (yük sorunu orada ölçülmüştü, kazanç en çok orada), sonra yuhem.

## 7. Ölçüm

Yöntem (mevcut hafıza notu "uzak panel CPU'sunu dürüst ölçme" ile aynı): 6 sn `top` değil, 60 sn `/proc/<pid>/stat` CPU farkı ve `/proc/<pid>/status` `VmRSS`; aynı saat diliminde A/B (yükü paylaşan makinede gürültü yüksek); her ölçüm 3 tur, aralık olarak raporlanır (derbent README'sindeki gibi).

Ölçülecekler, her aşamadan önce ve sonra:

- RSS ve CPU: Python ve Rust ayrı ayrı, boşta (panel açık değil), 1 sekme açık, 3 sekme açık.
- Gecikme: `/api/status` p50/p99 (doğrudan Python iç port vs Rust üzerinden), eşzamanlı 1, 2, 8 istemci (ulak_31'deki "iki eşzamanlı istek 6-9 sn" bulgusu bu senaryodan). Vekil ek yükü = Rust üzerinden - doğrudan Python, aynı istek dizisiyle, karışık sırayla.
- WS: el sıkışma süresi, `/ws` ilk itme süresi, `/ws/term` ilk kare.
- Akış: 50 MB yükleme ve indirme süresi ve Rust RSS artışı (tamponsuz akışın kanıtı: RSS sabit kalmalı).
- Kesinti: dış porttan 100 ms aralıkla yoklama yapan küçük bir istemciyle geçiş ve Python yeniden başlatması sırasındaki kayıp süre.

Bütçe (ÖNERİ, ölçülmüş değil; sahip onayıyla kesinleşir):

| Ölçü | Bütçe |
|---|---|
| Rust ön kapı boşta RSS | 20 MB altı (derbent: 10 uygulamayla boşta 8,5-8,8 MB, bütçesi 15 MB) |
| Rust ön kapı boşta CPU | ölçüm gürültüsü düzeyinde (%0,5 altı) |
| Vekil ek gecikmesi, loopback, p50 | 1 ms altı |
| Vekil ek gecikmesi, p99 | 5 ms altı |
| Akış sırasında Rust RSS artışı | 5 MB altı (gövde boyutundan bağımsız) |
| Dış port kesintisi, ilk geçiş | Python yeniden başlatma süresi + 1 sn |
| Taşınan uç (ör. `/api/status`) | Python değerinin en az 5 katı iyi p50, eşzamanlı 2 istemcide bozulma yok |

Ölçüm betiği `bench/` altında (claudeops'ta `bench/` dizini var); sonuçlar `bench/results/<tarih>-rust-front-<aşama>.md`.

## 8. Taşıma sırası ve çıkış ölçütleri

Her aşama ayrı dal ve ayrı birleştirme; her aşamanın sonunda geri dönüş (bölüm 9) denenmiş olmalı.

**Aşama 0: saf vekil.** Rust yalnız `/assets/*`, `/favicon.svg` (bugün de kimliksiz) sunar, geri kalan HER ŞEYİ (dahil `/`) vekiller. `/` Python'da kalır çünkü kimlik kapısı orada (`/` bugün token ister). Python'a tek değişiklik: iç port drop-in'i ve güvenilen `X-Forwarded-For`.
Çıkış ölçütü: izole e2e (`isolated-e2e-test-harness`, port 8790 kalıbı) Rust önde iken tam geçer; mevcut Python testleri değişmeden geçer; Chrome masaüstü + telefon genişliğinde panel, terminal, Uzak Masaüstü, dosya yükleme/indirme, `/q/` sayfası, `/readfile/` bileti, enterprise giriş (`cops_t`) ve uygulama sekmeleri elle doğrulanır; bölüm 7 bütçeleri tutar; yerelde 7 gün sorunsuz.

**Aşama 1: Dalgıç API'si (ilk yerel uç).** `/api/enterprise/dalgic/` Rust'ta (`copsd-ent`), `crates/dalgic` kütüphanesini doğrudan çağırır (bugünkü `subprocess` + JSON satırı kalkar), sqlx ile SQLite, `DALGIC_DB_URL` ile Postgres. Kimlik: tek kullanıcıda `web.token`, çok kullanıcıda iç `/api/_internal/authz`. UI uzantısı (`dalgic.js`) değişmez; `/api/ui/extensions` Python'da kaldığı için Dalgıç sekme kaydı geçici olarak Python enterprise'da kalır, yalnız API rotası kaydı kapatılır. İlk ts-rs üretilmiş tipler bu uçla gelir.
Çıkış ölçütü: Dalgıç sekmesi uçtan uca çalışır (tara, listele, karar ver, direktif); `sqlite` ve `postgres` arka uçlarıyla aynı test takımı geçer (Postgres testi yerel geçici örnekle; varlığı doğrulanmadı, yoksa TBD); tip üretimi build'de denetleniyor.

**Aşama 1b: çok kullanıcılı auth (sahip kararı 25 Kas 2026: öne alındı).** Plan `rust-auth-plan.md` (dilimler A1-A6b, güvenlik review turları R1 ve R2). `ent_multi_user` canlıda kapalı kalır. Sahiplik, kota, `host_acl` ve fwd doğrulayıcı (A7) D3 ile.

**Aşama 2: sıcak yollar.** Sıra: (a) `/api/status` + `/ws` yayını (psutil taramasının Rust karşılığı: `/proc` okuma; K3 durum süzgeci Rust trait'i; `web_hosts` uzak birleştirme önbelleği Rust'a), (b) `/api/term/output|history` + `/ws/term` + `/api/ws-ticket` (bilet deposu Rust'a), (c) `/api/term/input|key|raw|resize` (tmux komutları). Her alt adım ayrı birleştirme. Uzak host çağrıları (`web_hosts` kademeleri rest/ws/grpc) bu aşamada Rust'a taşınır, çünkü durum birleştirme onlara bağlı.
Çıkış ölçütü: bölüm 7 bütçeleri; ulak_31'de iki eşzamanlı istemcide `/api/status` bozulmaz; `useStatus` davranışı (ilk itme, yeniden bağlanma, `server_started_at` ile yeniden yükleme) Chrome'da doğrulanır; Python sürecinin boşta CPU'su ölçülebilir biçimde düşer (yayıncı ve psutil artık orada değil).

**Aşama 3: geri kalan uçlar.** Kabaca trafik ve risk sırasıyla: dosyalar, oturum yaşam döngüsü (`/api/start|stop|close|handover|...`, spawn kancası, `KillMode` davranışı korunarak), ayarlar, hostlar, tanılama, kullanım, periyodik işler, `/v1/*` OpenAI uyumlu katman, ucli/ajan uçları, Uzak Masaüstü vekili, ses akışı. Enterprise auth'un çekirdeği Aşama 1b'de taşınır (`rust-auth-plan.md`); burada kalan A7 (sahiplik, kota, `host_acl`, fwd), ardından iç `/api/_internal/authz` kalkar.
Çıkış ölçütü: uç başına izole e2e + Chrome doğrulaması; `_ACTION_TABLE` eşitlik testi; vekil fallback'e düşen istek sayısı (Rust sayacı, `/api/front/stats`) sıfıra yaklaşır.

**Aşama 4: değnekçi (en son).** `/api/steward/*`, `/q/`, değnekçi zamanlayıcıları, `mcp_steward`, periyodik değnekçi işleri. En son çünkü en çok durum ve en çok yan etki (oturumlara direktif) burada; ayrıca canlı filoyu yönetiyor.
Çıkış ölçütü: vekil fallback sayacı 7 gün boyunca 0; ardından Python birimi devre dışı, `cops-proxy` fallback'i 404'e döner; `py/` dizininin kaldırılması ayrı karar (CLI de taşınmış olmalı).

## 9. Geri dönüş

**Tek bayrak: birim seviyesinde.** Rust ön kapıyı durdurup Python'u dış porta geri almak için `cops front off` (yeni CLI alt komutu; Python'da küçük bir ekleme ya da tek satırlık kabuk betiği): `systemctl --user stop claudeops-front`, Python drop-in'ini kaldır, `daemon-reload`, `restart claudeops-web`. Python her aşamada TÜM uçları hâlâ bildiği için (Python kodu silinmiyor, yalnız Rust önde cevaplıyor) bu dönüş her aşamada eksiksiz çalışır. Tek istisna: Rust'a taşınmış ve verisi Rust'ta oluşmuş yeni modüller (Dalgıç DB'si zaten `dalgic` ikilisinde, Python istemcisi aynı DB'yi okur; sorun yok). Aşama 2(b) sonrası WS biletleri bellekte olduğu için dönüşte açık sekmeler bir kez yeniden bağlanır.

**İnce bayrak: uç seviyesinde.** Rust yapılandırmasında `force_proxy: ["/api/status", "/ws", ...]` listesi (dosya, sıcak yeniden yükleme ya da `SIGHUP`): listedeki önekler yerel rota olsa bile Python'a vekillenir. Bir uçta hata çıkarsa yalnız o uç geri alınır, ön kapı yerinde kalır. Bu liste, Python kaydı kapatılmış enterprise önekleri için işe yaramaz (Python o rotayı tanımaz); onlar için geri dönüş = enterprise bayrağını (ör. `ent_dalgic`) yeniden açmak.

Aşama 4 sonrası Python kaldırılınca geri dönüş yalnız git ile (önceki sürüme dönüp iki birimi yeniden kurmak).

## 10. Tip tek kaynak (sahip eki)

**Seçim: ts-rs.**

- `cops-api` crate'indeki her istek/yanıt yapısı `#[derive(Serialize, Deserialize, TS)]` ve `#[ts(export)]` taşır. `cargo test -p cops-api` .ts dosyalarını üretir (ts-rs'in dışa aktarımı test çalıştırmasıyla olur; hedef dizin ortam değişkeniyle verilir). Hedef: `py/webui/src/api/gen/` (her tip ayrı dosya + `index.ts`).
- serde öznitelikleri (`rename_all`, `tag`, `skip_serializing_if`, `flatten`) ts-rs tarafından okunur, yani JSON şekli ile TS tipi aynı kaynaktan gelir. `Option<T>` alanı `#[ts(optional)]` ile `alan?: T` olur (öznitelik adı ve davranışı kodlama aşamasında seçilen ts-rs sürümüyle doğrulanacak).
- Bağımlılık hafif (yalnız derleme zamanı türetme), çalışma zamanı maliyeti yok, düz REST + serde için yeterli.

Alternatifler:

| Araç | Artı | Eksi |
|---|---|---|
| ts-rs (seçilen) | serde ile doğrudan, `#[derive(TS)]`, test ile üretim, hafif | genel (generic) tipler ve karmaşık enum'larda sınırlar; tip başına dosya |
| specta | tip toplayıcı, fonksiyon düzeyi dışa aktarım, rspc/tauri ekosistemi | ağır, sürüm oynaklığı (uzun süreli ön sürüm dönemi; güncel durumu doğrulanmadı); RPC'ye yönelik, düz REST için fazla |
| utoipa (OpenAPI) + openapi-typescript | API belgesi ve şema da çıkar, Python uçları için de elle OpenAPI yazılabilir | iki adım ve Node tarafında ek araç; her uca öznitelik yükü; hedef "tipler" iken "belge" de üretir |
| elle (bugünkü) | araç yok | kayma: `types.ts` başlığı bile kaymayı elle denetlemeyi anlatıyor; `statusDefaults.ts` bu kaymanın yaması |

Geçiş kuralı: zorlanan bir genel tip ya da enum çıkarsa önce yapı sadeleştirilir (somut tip), olmazsa yalnız o tip için elle TS yazılır ve `gen/` dışında, adı `manual-` önekiyle tutulur; specta'ya geçiş ancak bu tür tiplerin sayısı artarsa yeniden değerlendirilir.

Build denetimi:

- `py/webui/package.json`: `"gen:types"` = `cargo test -p cops-api --manifest-path ../../rust/Cargo.toml` (export testleri), `"check:types"` = `npm run gen:types && git diff --exit-code -- src/api/gen`, `"build"` = `npm run check:types && tsc -b && vite build`. Fark varsa build kırılır; CI yok (repoda `.github`/`.gitlab-ci.yml` yok), bu yüzden denetim `npm run build` içinde olmak ZORUNDA (dist git'te ve build = canlı dağıtım).
- Rust tarafında `cargo test` aynı export testlerini çalıştırır; Rust yapısını değiştiren ama `gen/`'i commit etmeyen değişiklik webui build'inde yakalanır.
- `tsc -b` zaten üretilen tiplerle tüketici kodu birlikte denetler.

Taşınan uçlarla `types.ts` ve `statusDefaults.ts`'in kalkması:

- Bir uç Rust'a taşındığında o ucun TS tipi `api/gen/`'den gelir; `types.ts`'teki elle tip silinir ve `client.ts` importu `gen/`'e döner. `types.ts` dosyasının başına "kalan elle tip sayısı" yazılmaz; sayım `grep` ile yapılır ve bir test eşiği aşmadığını değil SIFIRA indiğini Aşama 4 çıkışında denetler.
- `statusDefaults.ts` K3 süzgecinin ANAHTAR SİLMESİNİN yamasıdır. Rust `StatusPayload` yapısında süzgeç anahtarı silmez, alanı `Default` (nötr değer) ile doldurur (`#[serde(default)]`); böylece TS tipi zorunlu alanlarla dürüst kalır ve `withStatusDefaults` silinir. Bu, `/api/status` Aşama 2(a)'da taşındığında olur.

Geçiş dönemi: Python'dan gelen (henüz taşınmamış) uçların tipleri.

- **Varsayılan: elle kalır.** Taşınmamış uçların tipleri `types.ts`'te bugünkü gibi elle durur; yeni iş yok (Python'a yatırım yok kuralıyla uyumlu).
- **Sıradaki aşamanın uçları için "önce sözleşme":** bir uç taşınmadan bir aşama önce Rust yapısı `cops-api`'ye yazılır ve TS tipi oradan üretilir (UI hemen üretilen tipe geçer). Python'un gerçek JSON'unun bu yapıya uyduğu bir sözleşme testiyle denetlenir: izole e2e Python örneğinden yanıt alınır, Rust testi `serde(deny_unknown_fields)` ile çözer; uymazsa test kırılır. Bu, taşımadan ÖNCE kaymayı yakalar ve taşıma anında UI tarafında sürpriz bırakmaz. Bu sözleşme testi Python koduna dokunmaz.
- Python'dan OpenAPI ya da tip üretmek için Python'a kod eklenmez (yatırım yasağı).

## 11. Riskler

1. **Python iş parçacığı modeli vekil arkasında:** `ThreadingHTTPServer` bağlantı başına iş parçacığı açıyor; Rust'ın Python'a bağlantı havuzu sınırsızsa Python'u iş parçacığıyla boğar, çok küçükse uzun süren istekler (WS, ses akışı, `/api/term/*` yoklamaları) havuzu tıkar. Önlem: WS ve akış yolları havuz dışı ayrı bağlantı; normal istekler için sınırlı havuz (değer ölçümle seçilir).
2. **İstemci IP'sinin kaybı:** giriş denemesi sınırı ve olay günlükleri `127.0.0.1` görür; bölüm 4'teki `X-Forwarded-For` + ön-kapı gizlisi Aşama 0'ın parçası olmazsa enterprise kaba kuvvet koruması fiilen kapanır.
3. **İki dilde aynı tablo:** `_ACTION_TABLE`, CSP metni, `HOST_ROUTED_PATHS`, kimlik kuralları geçiş boyunca iki yerde yaşar. Eşitlik testleri yoksa sessiz yetki farkı doğar.
4. **Uzun ömürlü bağlantılar ve yeniden başlatma:** Rust yeniden başlatması tüm WS'leri koparır (bugün Python'unki de koparıyor); `restart_drain` benzeri bir boşaltma Rust'ta da gerekir.
5. **`server_started_at` anlamı:** taşıma sonrası yanlış tasarlanırsa açık sekmeler yeni dist'i almaz ya da gereksiz yeniden yüklenir.
6. **Uzak hostlarda doğrulanmamış varsayımlar:** mimari (x86_64), dosya sistemi `noexec` olup olmadığı, port erişimi, `systemctl --user` yetkisi (bugün çalıştığı biliniyor), musl ikilinin DNS çözümü (musl çözücüsü glibc'den farklı davranır; `/etc/resolv.conf` arama alanları) doğrulanmadı.
7. **Paralel geliştirme çakışması:** Python'a "yalnız zorunlu hata düzeltmesi" kuralına rağmen Aşama 0 küçük Python değişiklikleri ister (iç port, `X-Forwarded-For`, iç `authz` ve bilet tüketme uçları, `cops front off`). Açık soru 1.
8. **Enterprise auth taşıması:** JWT/PAT/iptal mantığının Rust'ta yeniden yazımı güvenlik açısından en riskli parça; ayrı inceleme (review) turu gerekir (kapsam ve iki tur: `rust-auth-plan.md` §11).
9. **Kapsam kayması:** Aşama 2'de `web_hosts` (1654 satır, üç kademe, havuz, yedek URL'ler) taşınması tek başına büyük; alt dilimlere bölünmezse aşama uzar.

## 12. Açık sorular (sahibe) — HEPSİ CEVAPLANDI, belge ONAYLANDI (21 Kas 2026)

1. **Python'a geçiş için gereken küçük ekler "zorunlu" sayılır mı?** Seçenekler: (a) evet, yalnız şu dört ek: iç port drop-in'i, güvenilen `X-Forwarded-For` (ön-kapı gizlisiyle), iç `/api/_internal/authz` ve `/api/_internal/ws-ticket/consume`; (b) hayır, Rust kimliği baştan kendisi çözer (Aşama 1 öncesi enterprise auth Rust'a taşınır, Dalgıç gecikir). Öneri: (a).
   **KARAR (sahip, 21 Kas 2026): (a) seçildi: yalnız 4 geçiş eki.**
2. **Rust ikilisinin ve birimin adı:** (a) `copsd` / `copsd-ent`, birim `claudeops-front.service`; (b) ayrı bir proje adı (derbent, menzil, uzakgoz gibi). Öneri: (a), çekirdeğin parçası olduğu için ayrı ad gerekmiyor.
   **KARAR (sahip, 21 Kas 2026): (a) seçildi: `copsd`/`copsd-ent`, `claudeops-front.service`.**
3. **Çok kullanıcıda iç kimlik sorusunun önbelleği:** (a) önbellek yok (her Rust yerel isteği bir loopback çağrısı); (b) 2 sn (iptal en çok 2 sn gecikir). Öneri: (a) Aşama 1'de (yalnız Dalgıç, düşük trafik), (b) Aşama 2 öncesi ölçümle yeniden bakılır.
   **KARAR (sahip, 21 Kas 2026): (a) seçildi: Aşama 1'de kimlik önbelleği yok.**
4. **Uzak hosta ikili aktarımı:** (a) panelin `/api/files/upload` ucu + sha256; (b) GitLab/GitHub release + uzakta indirme; (c) uzakta derleme. Öneri: (a).
   **KARAR (sahip, 21 Kas 2026): (a) seçildi: `/api/files/upload` + sha256.**
5. **Bütçeler (bölüm 7) onayı:** (a) tablodaki değerler; (b) sahip başka eşik verir. Öneri: (a), ilk ölçümden sonra bir kez gözden geçirilir.
   **KARAR (sahip, 21 Kas 2026): (a) seçildi: bölüm 7 bütçeleri.**
6. **derbent ile ortak crate:** (a) şimdilik yok, yalnız kural/test kalıbı kopyalanır; (b) hemen `proxy-common` crate'i çıkarılır. Öneri: (a); iki tarafta da kullanılan gerçek kod belirince (b).
   **KARAR (sahip, 21 Kas 2026): (a) seçildi: ortak crate şimdilik yok.**
7. **Enterprise'ın çekirdeğe bağımlılık biçimi:** (a) git bağımlılığı + sürüm etiketi (enterprise belirli bir çekirdek sürümüne kilitlenir); (b) her zaman `[patch]` ile yerel yol (tek geliştirici akışı, kilit yok). Öneri: geliştirmede (b), dağıtılan ikilide (a).
   **KARAR (sahip, 21 Kas 2026): Seçildi: geliştirmede `[patch]` yerel yol, dağıtımda git + sürüm etiketi.**
8. **Bu belgenin yeri:** TODO maddesi "-prv" diyor, oysa `docs/` altındaki diğer planlar (ör. `derbent-integration-plan.md`) public repoda izleniyor. (a) public `docs/`; (b) yalnız `-prv`. Öneri: (b), içinde iç port, gizli dosya yolları ve uzak host yolları geçtiği için.
   **KARAR (sahip, 21 Kas 2026): (b) seçildi: belge yalnız -prv.**

## 13. Tahmini dilimler

Tahmindir, ölçüm değil; birim "odaklı çalışma günü" (bir oturumun bir günlük işi).

| Dilim | İçerik | Tahmin |
|---|---|---|
| D0 | `rust/` workspace, `cops-proxy` (HTTP + WS + akış), başlık kuralları, statik `/assets`, birim + drop-in, `cops front off`, Python `X-Forwarded-For` | 3-4 gün |
| D0-ölçüm | ölçüm betiği, önce-sonra, izole e2e Rust önde | 1-2 gün |
| D1 | `cops-api` + ts-rs + build denetimi; `cops-auth` tek kullanıcı; iç `authz` ucu; Dalgıç API Rust'ta (`copsd-ent`) | 4-5 gün |
| D1b | çok kullanıcılı auth, dilim A1-A6b ve review R1/R2 (`rust-auth-plan.md`) | yaklaşık 22,5 gün (tahmin) |
| D2a | `/api/status` + `/ws` + K3 süzgeci + `/proc` taraması + uzak birleştirme önbelleği; `statusDefaults.ts` silinir | 6-8 gün |
| D2b-c | terminal okuma/yazma, `/ws/term`, bilet deposu | 5-7 gün |
| D-uzak | musl derleme, aktarım, ulak_31 ve yuhem kurulumu, sürüm rozeti | 2-3 gün |
| D3 | kalan uçlar + auth A7 (sahiplik, kota, fwd) | belirsiz; uç envanteri çıkarılmadan tahmin verilmez (web.py 6685 satır) |
| D4 | değnekçi | belirsiz; D3 sonrası tahmin |

Bir sonraki somut adım (onay sonrası): D0'dan önce `web.py`/`web_*.py` uç envanteri (yol, yöntem, eylem, durum sahibi, akış/WS mi) tablo olarak çıkarılır; D3/D4 tahmini bu envanterle verilir.

## Ek (26 Kas 2026, sahip q20261126_140456_8f77): reviewer koşucusu
Reviewer koşucusu Rust'a taşınırken `--usage-log` ile koşu başına durum çıktısı (TBD#357) birlikte taşınır; eksikse Rust'ta eklenir.
