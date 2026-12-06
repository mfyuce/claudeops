# Çok kullanıcılı kimlik doğrulamanın Rust'a taşınması: plan (İLK TASLAK, 25 Kas 2026)

Durum: TASLAK (ilk taslak Opus alt ajanı; copsdev 25 Kas gece gözlem 1, 2, 3, 4 ve §1.3 iddialarını kodda doğruladı, diğer satır kanıtları yeniden denetlenmedi). Açık sorular TOBEDECIDED #319 ve #320. Yer önerisi: `docs/rust-auth-plan.md` (-prv; TODO.md:4 maddesi böyle diyor). Bu belge `docs/rust-strangler-plan.md`'nin (bundan sonra "strangler planı") eki; onaylanınca strangler planının §4, §8, §11 ve §13'ü buna göre güncellenir (bkz. bölüm 15).

Sahip kararı (25 Kas 2026, TODO.md:4 ve :2988): çok kullanıcılı auth ÖNE ALINDI. Strangler planında D3'ten çıkar, D1'den hemen sonra gelir. Yeni geliştirme Rust'ta; Python'a yalnız hata düzeltmesi (geçiş için zorunlu ince kanca ancak sahip onaylı TBD ile). `ent_multi_user` canlıda KAPALI kalır, açma kararı sahipte. Ayrı güvenlik review turu ZORUNLU (strangler planı risk #8).

## 0. Dayanak, kısaltmalar, yöntem

- `CORE/` = `claudeops-wt-revdev` (güncel çekirdek kodu, `c34395e`). `ENT/` = `claudeops-enterprise` (`e823967`). `DOCS/` = `claudeops/docs` (`4ea9b89`).
- Bütün satır numaraları bu commit'lerden okundu. Veri biçimleri YALNIZ koddan ve test sahtelerinden çıkarıldı; canlı `~/.claude/claudeops` altındaki hiçbir dosya (token, `auth_*.json`, ayarlar, `.env*`) açılmadı. Bu yüzden canlıdaki `store_backend` kipi ve canlı `ent_multi_user` bayrağının değeri **doğrulanmadı** (bayrak için sahip beyanı esas).
- "Doğrulanmadı" = bu turda kodla ya da çalıştırarak karşılaştırılmadı.
- Birim tahminleri strangler planı §13 ile aynı: "odaklı çalışma günü".

## 1. Bugünkü durum

### 1.1 Python enterprise `auth/` modülleri (toplam 1749 satır)

| Modül | Satır | Ne yapıyor | Kanıt |
|---|---|---|---|
| `jwt.py` | 61 | Elle yazılmış HS256 JWT. Sır `auth_secret` dosyası; 32 bayttan kısaysa YENİDEN ÜRETİP ÜZERİNE YAZAR. `exp` zorunlu, yalnız `alg == HS256` kabul | `ENT/claudeops_enterprise/auth/jwt.py:13` (TTL 12 sa), `:24-37` (`load_secret`), `:40-44` (`encode`), `:47-61` (`decode`) |
| `passwords.py` | 42 | scrypt N=2^14, r=8, p=1, 16 bayt tuz, 32 bayt özet, biçim `scrypt$n$r$p$tuz_hex$ozet_hex`; uzunluk 10..256 karakter; bilinmeyen kullanıcıda sahte doğrulama | `passwords.py:8-10`, `:13-18`, `:21-31`, `:37-42` |
| `pats.py` | 99 | PAT `cpu_<8 hex>_<sır>`; yalnız SHA-256 hex özeti saklanır; süre (`expires`), iptal = kaydı silmek | `pats.py:15-17`, `:20-21`, `:39-50`, `:84-95` |
| `revocation.py` | 77 | `jti` iptali: Bloom (m=2^20 bit, k=7), iki nesil, silme yok; belgeye base64 kalıcı | `revocation.py:13-25`, `:31-72` |
| `ratelimit.py` | 37 | Bellekte kayan pencere: 300 sn'de 5 BAŞARISIZ deneme; 10000 anahtar sınırı | `ratelimit.py:9-37` |
| `users.py` | 160 | Kullanıcı deposu (tek belge `auth/users`), roller `admin/user/viewer`, `epoch` (parola/rol/devre dışı değişince artar), son admin ve kendine işlem korumaları, koltuk kancası | `users.py:14-16`, `:68-83`, `:100-120`, `:127-160` |
| `service.py` | 449 | `AuthService`: authenticator (K1), authorizer (K2), durum süzgeci (K3), denetim (K9), spawn kancası, sahiplik, `host_acl`, `/api/auth/*` uçları | `service.py:179-201`, `:204-233`, `:236-253`, `:273-297`, `:300-326`, `:394-436` |
| `provider_dirs.py` | 60 | Kullanıcı başına sağlayıcı dizini + `SpawnRefused` | `provider_dirs.py:18-23` (dosya içi satır) |
| `quota.py` | 225 | Kota sınırları belgesi + `QuotaGuard` (başlatma kapısı) | `quota.py:10`, `:98-225` |
| `quota_meter.py` | 351 | Kullanıcı dizinlerini 60 sn'de bir tarayan ölçer; günlük defter | `quota_meter.py:16-19`, `:277-326` |
| `cli.py` | 159 | `cops ent user add|passwd|disable|...` (doğrudan depoya YAZAR) | `cli.py:35-60` |
| `login_page.py` | 27 | Giriş sayfası HTML/CSS/JS sabitleri | `login_page.py:3`, `:15`, `:19` |

Auth'a bağlı ama `auth/` dışında: `admin/audit.py` (denetim JSONL, 90 gün kırpma; `ENT/claudeops_enterprise/admin/audit.py:17-37`, `:66-`), `admin/api.py` (kullanıcı/PAT/kota/host yönetim uçları; `:116-124`), `account/api.py` (kendi hesabı), `fwd/` (imzalı kimlik iletimi; `fwd/wire.py:78-105` authenticator sarmalı), `license/` (koltuk kapısı; `license/runtime.py:204-210`).

Kayıt sırası (`ENT/claudeops_enterprise/__init__.py`): çok kullanıcı yalnız lisans `multi_user` grubu VE `ent_multi_user` bayrağı açıksa kaydolur (`:47-49`, `:218-225`, `:251`). `_register_multi_user` (`:246-309`): `register_doc_prefix("auth/")` (`:263`), `/api/auth/` açık rota (`:264`), yönetim rotaları (`:280-293`), denetim (`:301-302`), süzgeç ve authorizer (`:303-304`), en son fwd sarmalı ile authenticator (`:305-309`).

### 1.2 Veri nerede (kodla doğrulandı)

Hepsi çekirdek `statedocs` üzerinden JSON belge; **ayrı DB tablosu ve göç YOK**. Kanıt: ENT'te `CREATE TABLE` yalnız `crates/dalgic`, `crates/danis` göçlerinde ve `notes/store.py`'de (grep); `ENT/docs/DEPLOY.md:41` "KAPSAM DISI: auth/kota/fwd dosya depolari"; `DOCS/postgres-envanter.md:15-16`.

| Belge adı | Dosya aynası (`CLAUDEOPS_DIR` altında, 0600) | Yazan | Kanıt |
|---|---|---|---|
| `auth/users` | `auth_users.json` | users.py (panel, CLI, parola değişimi) | `users.py:16`, `:44`, `:52-55` |
| `auth/pats` | `auth_pats.json` | pats.py | `pats.py:15`, `:26`, `:37-40` |
| `auth/revocation` | `auth_revocation.json` | RevocationStore (çıkış, parola değişimi, NESİL DÖNÜŞÜNDE OKUMA YOLUNDAN DA) | `service.py:52-53`, `revocation.py:54-61`, `:69-72` |
| `auth/ownership` | `auth_ownership.json` | `on_event`, atamalar | `service.py:22`, `:67-111` |
| `auth/host_acl` | `auth_host_acl.json` | yönetim | `service.py:114-127` |
| `auth/quota_limits` | `auth_quota_limits.json` | yönetim | `quota.py:10` |
| `auth/quota_usage` | `auth_quota_usage.json` | ölçer iş parçacığı (60 sn) | `quota_meter.py:16`, `:322-324` |
| (sır) | `auth_secret` | jwt.py ilk kullanımda | `service.py:47`, `jwt.py:24-37` |
| (günlük) | `auth_audit.jsonl` + `log` akışı `auth_audit` | audit.py | `audit.py:19`, `:34` |
| (bellek) | ratelimit sayaçları, WS biletleri | yok (kalıcı değil) | `ratelimit.py:11`, `CORE/py/claudeops/ws_ticket.py:33` |

`statedocs` kipleri: `files` (varsayılan, yalnız dosya), `dual` (dosya doğruluk kaynağı, DB gölge), `db` (DB tek kaynak; yalnız `DB_READY` ya da `register_doc_prefix` ile kayıtlı önekler) (`CORE/py/claudeops/statedocs.py:1-8`, `:23-42`, `:47-64`, `:130-216`). DB'de belge = çekirdek `docs(name, body, version, updated)` tablosunun bir satırı (`CORE/py/claudeops/store.py:24-29`). Canlıdaki kip doğrulanmadı.

### 1.3 copsd çok kullanıcıda kimliği nasıl soruyor (DÜZELTME)

TODO.md:2988'deki "copsd çok kullanıcıda kimliği Python'a soruyor (/api/_internal/authz)" ifadesi koda göre **yalnız yarı doğru**:

- Python tarafı VAR: `CORE/py/claudeops/commands/web.py:5990-6017` iç uç dalı (loopback + `front.secret` değilse 404), `CORE/py/claudeops/front.py:68-114` `internal_authz` (girdi: yöntem, yol, sorgu, `cookie`/`authorization`, `client_ip`, kaynak; çıktı: `authenticated`, `principal`, `allowed`, `action`), `:117-125` bilet tüketme.
- Rust tarafında ÇAĞIRAN YOK: `rust/crates` içinde `_internal` yalnız dışarıdan aktarımı engelleyen kodda (`CORE/rust/crates/cops-proxy/src/lib.rs:564-575`) ve testte (`cops-proxy/tests/drop_in.rs:136-149`) geçiyor. `cops-auth` başlığı açıkça "Çok kullanıcı kipi BURADA YOK" diyor (`cops-auth/src/lib.rs:1-3`).
- Sonuç: copsd'nin bugünkü yerel uçları (`GET /api/steward/questions`, metrik uçları, uygulama mount'ları) YALNIZ `web.token` / `cops_ext` kabul ediyor (`copsd/src/main.rs:77-99`, `:153-168`, `:169-200`; `cops-proxy/src/lib.rs:507-541`). Çok kullanıcı açıkken çerezli kullanıcı bu uçlarda 401 alır (güvenli taraf). Diğer her şey Python'a vekillenir ve kimliği Python çözer.
- `copsd-ent` ikilisi ve `cops-api` crate'i HENÜZ YOK (`CORE/rust/Cargo.toml:3` üyeleri; `ENT/Cargo.toml` üyeleri yalnız `dalgic`, `danis`). Yani D1 tamamlanmadı.
- copsd axum DEĞİL, düz hyper (`cops-proxy/Cargo.toml`); strangler planı §1'deki axum seçimi henüz uygulanmadı. Trait'ler çerçeveden bağımsız tasarlanır.

### 1.4 Bu turda bulunan ve plana etki eden gözlemler

1. **Giriş hız sınırının IP'si bugün hep 127.0.0.1.** `login` anahtarı `req.client_addr` (`service.py:396`, `:332`); bu alan ham soket eşi (`CORE/py/claudeops/extensions.py:229`), güvenilen `X-Forwarded-For` (`web.py:4780-4789`, `:5445-5449`) DEĞİL. copsd önündeyken herkes aynı anahtarı paylaşır: 5 yanlış deneme `127.0.0.1|*` anahtarını 5 dk kilitler, yani herkesin girişi kapanır (strangler planı risk #2'nin gerçekleşmiş hali). Tünel de localhost'tan geldiği için (strangler planı §3) copsd kaldırılsa da aynı.
2. **`cops_t` çerezi iki yerde farklı seçiliyor.** Kimlik doğrulama `_request_view` sözlüğünden okur (aynı adlı çerezlerde SONUNCU kazanır, `web.py:4951-4961`); çıkış/parola/`me` `_cookie_of` ile İLKİNİ alır (`service.py:439-444`). İki `cops_t` taşıyan istekte çıkış başka jetonu iptal edebilir.
3. **Devre dışı kullanıcıda zamanlama farkı.** `good = bool(u) and not u.get("disabled") and verify(...)` (`service.py:336`): devre dışı kullanıcıda scrypt hiç çalışmaz, bilinmeyen kullanıcıda sahte doğrulama çalışır. Yanıt süresinden "hesap var ama kapalı" anlaşılabilir.
4. **Python iptal filtresi belleğe yalnız açılışta yüklenir** (`revocation.py:40-47`) ve nesil dönüşünde OKUMA yolundan belgeyi yazar (`:54-61`, `:69-72`). Başka bir süreç (Rust) belgeye iptal eklerse Python yeniden başlayana kadar görmez ve dönüşte üzerine yazabilir.
5. **`load_secret` sır dosyası 32 bayttan kısaysa sessizce yenisini yazar** (`jwt.py:28-37`): tüm çerezler düşer. Rust bu dosyaya asla yazmamalı.
6. **Parola değişimi PAT'leri düşürmez** (PAT doğrulaması `epoch`'a bakmaz, `service.py:184-190`); devre dışı bırakma düşürür (`:188`).
7. **Belge bayatlığı:** `ENT/docs/SIGNED-IDENTITY-FORWARDING.md:3` "TASARIM, kod yok" diyor, oysa `fwd/core.py` ve `fwd/wire.py` var ve `_register_multi_user` onu kullanıyor. Strangler planı §4 (satır 121) iç uç için "Aşama 4", §8 (satır 197) "Aşama 3" diyor.

GÜNCELLEME (25 Kas gece): gözlem 1, 2, 3 Python'da düzeltildi (çekirdek `5b11899`, enterprise `2d20bc7`): güvenilen istemci IP'si; her yolda SONUNCU `cops_t`, çıkış hepsini iptal eder; devre dışı/olmayan hesapta aynı scrypt sayısı. Bozuk iptal belgesi artık kapalı kalır (enterprise `ae3137c`, §6.4). A2 bitti (`8e21102`, `d0f61de`, TBD#323).

A3 bitti (26 Kas, `5b29a67`): §3-§5 taslağından sapmalar TBD#325 (`shape`/`extra` sütunları, `db` kipinde de red, ikinci PG kilidi, ayrı ikili).

A4 bitti (26 Kas; A4a `2811e53`, A4b çekirdek `1d56ef3` + enterprise `659e30a`/`253b2da`): D1 iskeleti de açıldı (`crates/copsd-ent`, ayrı çalışma alanı, TBD#327); iç authz istemcisi yalnız `shadow` kipinde, yalnız GET yerel uçlarında.

## 2. Hedef mimari ve crate yeri

GÜNCELLEME (26 Kas, sahip kararı TBD#320): oturum iptalinin A6'dan itibaren doğruluk kaynağı Redis'tir (§6.4b). Bloom yalnız A4-A5 geçiş döneminde (yazar Python iken) okunur, A6'da kalkar.

Kural (strangler planı §2): bağımlılık tek yönlü, enterprise -> çekirdek; çekirdek enterprise'ı import etmez.

```
claudeops/rust/crates/cops-auth      (OSS, bağımlılıksız kalır)
  + Principal, Kind, Resource, RequestView, ACTION_TABLE + action_for, resources_from
  + trait Authenticator, Authorizer, AuditSink   (StatusFilter: cops-api ile, D2a'da)
claudeops/rust/crates/cops-proxy     (OSS)
  + Gate: fail-closed sarmalayıcı, yerel uçlarda kimlik+yetki, isteğe bağlı ön süzgeç kancası
claudeops-enterprise/crates/cops-ent-auth   (YENİ, private)
  jwt, scrypt, pat, bloom, ratelimit, cookie  (saf, G/Ç yok)
  store: trait AuthStore + SqlStore (sqlx Any: SQLite/PG) + LegacyStore (statedocs okur) + MemStore (test)
  mirror: LegacyMirror (statedocs uyumlu ayna yazıcı)
  service: MultiUserAuthenticator, MultiUserAuthorizer, Audit, (ileride) StatusFilter
  routes: /api/auth/*, /api/enterprise/admin/users|pats/, /api/enterprise/self/
  migrations/0001_init.sql, 0002_ownership_quota.sql
claudeops-enterprise/crates/copsd-ent       (D1'in ürünü; yoksa A4 iskeleti açar)
  cops-ent-auth'u cops-proxy'ye trait nesneleri olarak takar; `copsd-ent auth import|export|user ...` alt komutları
```

Bayrak (yeni, `ent_*` kalıbında, durum dizininde dosya): `ent_auth_rust` = `off | shadow | on`. Varsayılan `off`. `ent_multi_user` kapalıyken hiçbir değerin etkisi yoktur (copsd-ent bugünkü tek kullanıcı davranışında kalır).

## 3. Veri modeli

### 3.1 Tablolar ve gerekçe

| Tablo | Gerekli mi | Gerekçe |
|---|---|---|
| `auth_users` | EVET | Asıl kimlik deposu. Python kaydının tüm alanları + bilinmeyen alanlar için `extra` (kayıpsız gidiş-dönüş). |
| `auth_pats` | EVET | PAT doğrulaması. Kullanıcıya yabancı anahtar YOK: Python, olmayan kullanıcıya ait PAT kaydını tutabiliyor (doğrulamada reddeder, `service.py:187-189`); içe alma bunları reddetmemeli, raporlamalı. |
| `auth_revoked` | EVET (yalnız DB yedeği) | Kesin iptal: `jti` + `exp`; Redis yapılandırılmayan tek makine/test için (§6.4b). Eski `auth_revocation` (Bloom satırı) A6'da kullanılmaz; göç dosyası değiştirilmez, yeni göç ekler. |
| `sessions` (giriş oturumları) | HAYIR | JWT durumsuz; iptal = `epoch` + `jti` iptal listesi. Giriş oturumu tablosu yeni bir özellik ("aktif oturumlarım", tek tek çıkış) olur, taşıma değil; bit uyumunu da bozmaz ama gerekmez. Python'daki "sessions" kavramı tmux oturum sahipliğidir, `auth_owner` tablosuna gider. İstenirse ayrı karar. |
| `auth_audit` | EVET | Rust'ın verdiği kararlar ve yönetim işlemleri. JSONL de yazılmaya devam eder (yönetim ekranı oradan okuyor, `admin/api.py:74`). |
| `auth_host_acl`, `auth_owner`, `auth_viewer` | EVET ama A7'de | Yazanları (oturum yaşam döngüsü olayları, yönetim) D3'e kadar Python'da. O zamana dek Rust bunları `LegacyStore` ile SALT OKUR. |
| `auth_quota_limit`, `auth_quota_usage`, `auth_quota_cursor` | EVET ama A7'de | Yazan ölçer ve spawn kancası Python'da; spawn taşınınca. |
| `auth_meta` | EVET | İçe alma kaydı, ayna imzaları, şema notları. |
| ratelimit | HAYIR | Bugün bellekte (`ratelimit.py:11`); tek süreç için yeterli. Çok örnekli dağıtım gelirse ayrı tablo. Rust yeniden başlatması sayaçları sıfırlar (bugünkü Python ile aynı). |

### 3.2 Şema kuralları (dalgic kalıbı, `ENT/crates/dalgic/migrations/0001_init.sql:1`)

- SQLite ve Postgres'te AYNI SQL; `sqlx::migrate!` ile ilk açılışta. Otomatik artan kimlik yok (taşınabilirlik), BLOB/BYTEA yok (Bloom bitleri base64 TEXT, Python belgesiyle aynı).
- Tüm tam sayılar `BIGINT` (sqlx `Any` sürücüsü PG `int4`'ü `i64`'e çözmez; dalgic bu yüzden yalnız TEXT/BIGINT kullanıyor). Mantıksal değer `BIGINT 0/1`.
- Zaman: `DOUBLE PRECISION` epoch saniye (Python `time.time()` değerleriyle kayıpsız; `postgres-envanter.md` #14 önerisi). sqlx `Any` ile `f64` çözümünün iki arka uçta çalıştığı **doğrulanmadı**; A3'te test edilir, olmazsa Python `repr` metni olarak TEXT.
- Postgres'te ayrı şema `cops_auth` (dalgic ve auth aynı veritabanını kullanırsa ikisinin `_sqlx_migrations` tablosu çakışır: ikisinde de `0001` var). Bağlantı `search_path=cops_auth`; URL `options` parametresinin sqlx `Any` ile geçtiği **doğrulanmadı**, olmazsa ayrı veritabanı.
- SQLite dosyası `<CLAUDEOPS_DIR>/auth.db`, 0600 (`-wal`, `-shm` dahil; dalgic `store.rs:115-135` kalıbı). URL ortamı `CLAUDEOPS_AUTH_DB_URL`.

### 3.3 Göç SQL'i (taslak)

`crates/cops-ent-auth/migrations/0001_init.sql` (A3'te):

```sql
-- cops-ent-auth: SQLite ve Postgres'te AYNI SQL. Zaman epoch saniye DOUBLE PRECISION, tam sayılar BIGINT, mantıksal 0/1.
CREATE TABLE auth_users (
    uid         TEXT PRIMARY KEY,                  -- ^[a-z0-9][a-z0-9._-]{1,31}$ (users.py:15), kodda denetlenir
    display     TEXT NOT NULL DEFAULT '',
    roles       TEXT NOT NULL,                     -- JSON dizi, Python sırası korunur; öğeler admin|user|viewer
    disabled    BIGINT NOT NULL DEFAULT 0,
    pw          TEXT NOT NULL,                     -- scrypt$N$r$p$tuz_hex$ozet_hex AYNEN
    epoch       BIGINT NOT NULL DEFAULT 1,
    created     DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    must_change BIGINT NOT NULL DEFAULT 0,
    extra       TEXT NOT NULL DEFAULT '{}',        -- tanınmayan alanlar (kayıpsız dışa aktarma için)
    row_version BIGINT NOT NULL DEFAULT 1          -- iyimser eşzamanlılık (CAS)
);

CREATE TABLE auth_pats (
    id        TEXT PRIMARY KEY,                    -- 8 küçük hex
    uid       TEXT NOT NULL,                       -- yabancı anahtar YOK (bkz. 3.1)
    label     TEXT NOT NULL DEFAULT '',
    hash      TEXT NOT NULL,                       -- sha256(sır UTF-8) küçük hex
    created   DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    last_used DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    expires   DOUBLE PRECISION NOT NULL DEFAULT 0.0,   -- 0 = süresiz
    extra     TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX auth_pats_uid ON auth_pats(uid);

CREATE TABLE auth_revocation (
    id          BIGINT PRIMARY KEY CHECK (id = 1),
    m_bits      BIGINT NOT NULL,
    k           BIGINT NOT NULL,
    started     DOUBLE PRECISION NOT NULL,
    cur         TEXT NOT NULL,                     -- base64 (standart alfabe, Python base64.b64encode)
    prev        TEXT NOT NULL,
    floor       BIGINT NOT NULL DEFAULT 0,         -- 0 = taban yok; iat < floor iptal (§6.4)
    row_version BIGINT NOT NULL DEFAULT 1
);

CREATE TABLE auth_audit (
    id     TEXT PRIMARY KEY,                       -- ts_ms 16 hex + 8 bayt rastgele hex
    ts     DOUBLE PRECISION NOT NULL,
    actor  TEXT NOT NULL,
    op     TEXT NOT NULL,
    target TEXT NOT NULL DEFAULT '',
    status BIGINT NOT NULL,
    ip     TEXT NOT NULL DEFAULT '',
    src    TEXT NOT NULL DEFAULT 'rust'            -- rust | import
);
CREATE INDEX auth_audit_ts ON auth_audit(ts);
CREATE INDEX auth_audit_actor_ts ON auth_audit(actor, ts);

CREATE TABLE auth_meta (
    k TEXT PRIMARY KEY,
    v TEXT NOT NULL
);
```

Açık soru 2'de (b) seçilirse aynı göçe eklenir:

```sql
CREATE TABLE auth_revoked_jti (
    jti        TEXT PRIMARY KEY,
    exp        BIGINT NOT NULL,                    -- JWT exp; exp < now olan satır silinebilir
    revoked_at DOUBLE PRECISION NOT NULL
);
CREATE INDEX auth_revoked_jti_exp ON auth_revoked_jti(exp);
```

`0002_ownership_quota.sql` (A7'de, yazanlar Rust'a geçerken):

```sql
CREATE TABLE auth_owner (
    kind TEXT NOT NULL CHECK (kind IN ('session', 'project', 'steward')),
    key  TEXT NOT NULL,                            -- session: "<host|local>/<ad>", project: proje adı, steward: kimlik
    uid  TEXT NOT NULL,
    PRIMARY KEY (kind, key)
);
CREATE TABLE auth_viewer (
    key TEXT NOT NULL,                             -- "<host|local>/<ad>"
    uid TEXT NOT NULL,
    seq BIGINT NOT NULL,                           -- Python liste sırası (set_viewer ekleme sırası)
    PRIMARY KEY (key, uid)
);
CREATE TABLE auth_host_acl (
    host TEXT NOT NULL,
    uid  TEXT NOT NULL,
    PRIMARY KEY (host, uid)                        -- dışa aktarma sıralı (Python sorted, service.py:122)
);
CREATE TABLE auth_quota_limit (
    scope TEXT NOT NULL,                           -- '' = varsayılanlar, aksi uid
    unit  TEXT NOT NULL CHECK (unit IN ('sessions', 'usd_day', 'tokens_day')),
    value TEXT NOT NULL,                           -- JSON skaler: null | tam sayı | ondalık (Python tip ayrımı korunur)
    PRIMARY KEY (scope, unit)
);
CREATE TABLE auth_quota_usage (
    day        TEXT NOT NULL,                      -- YYYY-MM-DD yerel saat (quota_meter.py day_of)
    uid        TEXT NOT NULL,
    cli        TEXT NOT NULL,                      -- claude | codex | ucli | '' (= geçmiş günlerin toplamı)
    tokens     BIGINT NOT NULL DEFAULT 0,
    cache_read BIGINT NOT NULL DEFAULT 0,
    usd        DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    PRIMARY KEY (day, uid, cli)
);
CREATE TABLE auth_quota_cursor (
    day        TEXT NOT NULL,
    sess       TEXT NOT NULL,                      -- ucli oturum adı
    tokens     DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    cache_read DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    usd        DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    PRIMARY KEY (day, sess)
);
```

## 4. `AuthStore` trait'i (enterprise, `cops-ent-auth::store`)

```rust
#[async_trait::async_trait]
pub trait AuthStore: Send + Sync {
    async fn user(&self, uid: &str) -> Result<Option<UserRec>, StoreError>;
    async fn users(&self) -> Result<Vec<UserRec>, StoreError>;
    /// Kilitli okuma-değiştirme-yazma: `f` kayıtları görür ve değiştirir; son admin/koltuk sayımı AYNI işlemde.
    async fn mutate_users(&self, f: Box<dyn FnOnce(&mut UsersTx) -> Result<(), StoreError> + Send>) -> Result<(), StoreError>;
    async fn pat(&self, id: &str) -> Result<Option<PatRec>, StoreError>;
    async fn pats(&self, uid: Option<&str>) -> Result<Vec<PatRec>, StoreError>;
    async fn put_pat(&self, p: &PatRec) -> Result<(), StoreError>;
    async fn delete_pat(&self, id: &str) -> Result<bool, StoreError>;
    async fn delete_user_pats(&self, uid: &str) -> Result<u64, StoreError>;
    async fn revocation(&self) -> Result<RevocationState, StoreError>;
    async fn put_revocation(&self, r: &RevocationState, expect_row_version: i64) -> Result<(), StoreError>;
    async fn append_audit(&self, row: &AuditRow) -> Result<(), StoreError>;
    // A7'ye kadar LegacyStore'dan salt okunur:
    async fn ownership(&self) -> Result<Ownership, StoreError>;
    async fn host_acl(&self) -> Result<BTreeMap<String, Vec<String>>, StoreError>;
    /// Değişiklik imzası (dosyada mtime+boyut, DB'de satır sürümü): önbellek yok, her kararda ucuz denetim.
    async fn change_sig(&self, what: Doc) -> Result<u64, StoreError>;
}
```

Gerçekleştirmeler:

- `SqlStore`: sqlx `Any`, SQLite tek bağlantı (dalgic `store.rs:126-127` kalıbı, süreç içi sıralama), PG havuz + `mutate_users` içinde `pg_advisory_xact_lock(726003)` (çekirdek 726001/726002 kullanıyor, `DEPLOY.md:67`). Süreçler arası (CLI) güvenlik: `row_version` CAS.
- `LegacyStore`: statedocs'un üç kipini birebir taklit eden SALT OKUR depo (kip: `CLAUDEOPS_STORE_BACKEND`, yoksa `settings.json` `store_backend`, yoksa `files`; `statedocs.py:23-42`). Yazma çağrıları `StoreError::ReadOnly`. A4-A5'te asıl depo budur.
- `MirroredStore<SqlStore>`: A6'dan itibaren; her başarılı yazımdan SONRA ilgili belgeyi `LegacyMirror` ile yazar (bkz. 5.3).
- `MemStore`: birim testleri ve altın vektörler.

## 5. JSON'dan tek seferlik içe alma ve geri dönüş

### 5.1 Komut

`copsd-ent auth import --from-legacy [--dry-run] [--replace] [--dir <CLAUDEOPS_DIR>] [--db-url ...]`

Adımlar:

1. **Ön koşullar:** `auth_secret` var, 0600, en az 32 bayt (yoksa REDDET; Rust sırrı asla üretmez). Hedef tablolar boş (değilse `--replace` olmadan REDDET; `cops db migrate-to-pg` kuralıyla aynı, `DEPLOY.md:57`). Panel yazarı durmuş olmalı: `ent_auth_rust` `on` değil ve (Açık soru 1 (a) seçilirse) Python yazarları kilitli.
2. **Okuma:** `LegacyStore` ile (kip doğru seçilir; `dual` kipinde dosya, `db` kipinde DB satırı). Her belgenin kaynağı (dosya/DB) ve sha256'sı raporlanır; `dual` kipte dosya ile DB satırı farklıysa REDDET ve farkı göster.
3. **Doğrulama (hepsi sert hata):** uid düzenli ifadesi; roller boş olmayan ve `ROLES` alt kümesi; `pw` ayrıştırılır (`scrypt`, N ikinin kuvveti, `128*N*r <= 64 MiB`, tuz ve özet hex); `epoch` >= 1 tam sayı; PAT kimliği 8 küçük hex, `hash` 64 küçük hex, `expires` >= 0; Bloom `m` 8'in katı, `len(base64çöz(cur)) == m/8`, `k` 1..8. Uyarı (hata değil): sahipsiz PAT, `must_change` ile devre dışı birlikte, tanınmayan alanlar (`extra`'ya gider).
4. **Yedek:** `backups/auth-import-<UTC zaman>.json.gz` (0600): okunan tüm `auth/*` belgeleri + kaynak imzaları; SQLite hedef doluysa (`--replace`) önce `auth.db` `.backup` kopyası. Yedek yolu yazdırılır, içerik ASLA yazdırılmaz (parola özetleri, PAT özetleri).
5. **Kuru çalıştırma (`--dry-run`):** hiçbir yazım yok; tablo başına satır sayısı, kanonik JSON sha256'sı, uyarı listesi, "uygulanırsa" özeti.
6. **Uygulama:** tek işlem içinde ekleme; işlem içinde `export` ile kanonik JSON yeniden üretilir ve kaynakla karşılaştırılır (anahtar sırası bağımsız, sayı tipi ve değeri birebir); fark varsa İŞLEM GERİ ALINIR. Başarıda `auth_meta` `import.at`, `import.source_sha`, `import.backup` yazılır.

### 5.2 Dışa aktarma

`copsd-ent auth export --to-legacy [--verify] [--dry-run]`: DB'den `auth/*` belgelerini Python biçiminde üretir ve `LegacyMirror` ile yazar; `--verify` yazdıktan sonra `LegacyStore` ile geri okuyup karşılaştırır. Geri dönüşün zorunlu adımıdır (bölüm 10).

### 5.3 Geri dönüşte Python'un güncel veriyi görmesi: KARAR = sürekli ayna + zorunlu son dışa aktarma

Seçenekler:

| Seçenek | Artı | Eksi |
|---|---|---|
| (a) Yalnız geri dönüşte dışa aktarma | basit | adım unutulursa devre dışı bırakılmış kullanıcı ve iptal edilmiş PAT yeniden geçerli olur (güvenlik açığı); Python bu arada kullanıcı listesini (spawn kancası, kota ölçer, lisans koltuk sayımı) bayat görür |
| (b) Çift doğruluk kaynağı (iki yazar) | anında tutarlı | yarış, birleştirme; reddedildi |
| (c) **DB tek doğruluk kaynağı + her yazımdan sonra senkron ayna + geri dönüşte `export --verify` (SEÇİLEN)** | Python hiç değişmeden güncel kullanıcı/PAT verisini okur (bugünkü okuyucuları her çağrıda belgeyi okuyor: `users.py:57-60`, `pats.py:187-192`); Rust'ın ürettiği JWT'leri Python da doğrular; geri dönüş anlık | ayna yazımı ek iş; `auth/revocation` aynasına Python da yazar (gözlem 4), bu yüzden geri dönüşte son dışa aktarma ZORUNLU |

Ayna kuralları: önce DB işlemi kesinleşir, sonra ayna. Ayna, statedocs `write_json` davranışını taklit eder: dosya atomik (geçici dosya + `rename`, 0600) VE çekirdek kipi `files` değilse çekirdek DB'sinde `docs` satırı (`version = version + 1`). Ayna hatası: işlem DB'de kalır, yanıt 500 değil 200 olur ama `auth_mirror_failed` tanı kaydı yazılır ve 5 sn'de bir mutabakat görevi aynayı DB'den yeniden yazar; ayna 60 sn'den uzun bayatsa `/api/front/stats` alarmı. Mutabakat görevi aynı zamanda Python'un `auth/revocation` aynasına yaptığı nesil dönüşü yazımını (gözlem 4) DB'den ezer.

Bakım görevi (uygulandı `c5530fa`, TBD#342): yazma kipinde 5 sn'de bir mutabakat + iptal deposu `check()`; yabancı ayna ya da politika hatası kilitli kapanır (anahtar yeniden açılınca denetlenir), erişilemezlik geçici kapanır; bekçi 30 sn, bayat ayna alarmı 60 sn. `/api/front/stats` alarmı henüz yok.

## 6. Bit uyumu (koddan çıkarılan kesin değerler)

Hedef: mevcut çerezler ve PAT'ler geçişte geçerli kalır; Rust'ın ürettiği jetonları Python da doğrular (ayna dönemi ve geri dönüş için şart).

### 6.1 JWT

- Başlık AYNEN `{"alg":"HS256","typ":"JWT"}` (ayırıcı `,` ve `:`, boşluksuz); base64url, dolgu YOK (`jwt.py:16-17`, `:41`). Sabit başlık parçası: `eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9`.
- Claim'ler ve SIRASI: `{"sub":uid,"jti":32 hex,"iat":int,"exp":int,"ep":int}` (`service.py:349`); `json.dumps` varsayılanı `ensure_ascii=True` (uid ASCII olduğundan fark yaratmaz). Rust elle biçimlendirir (serde sıralaması güvenilmez).
- `jti` = `secrets.token_hex(16)` (`service.py:348`). `exp = int(now + ttl)`, `ttl = 43200` (`jwt.py:13`). `iat = int(now)`.
- İmza: HMAC-SHA256, anahtar = `auth_secret` dosya içeriğinin `strip()` edilmiş BAYTLARI (64 karakter hex METNİ; hex çözülmez) (`jwt.py:27`, `:32`). İmzalanan = `"<başlık>.<gövde>"` ASCII.
- Doğrulama sırası: `split(".")` tam 3 parça; başlıkta `alg == "HS256"` (typ bakılmaz); imza sabit zamanlı; gövde JSON nesne; `float(exp) <= now` ise RED (eşitlikte RED; `jwt.py:57`). `nbf`, `iss`, `aud` yok.
- Kimlik doğrulamada ek denetimler: `jti` ve `sub` boş değil, `jti` iptal listesinde değil, kullanıcı var, devre dışı değil, `int(user.epoch) == int(claims.ep)` (`service.py:195-200`).
- Bilinen gevşeklik farkları (Rust daha sıkı, güvenli taraf): Python `urlsafe_b64decode` alfabe dışı karakterleri yutar; Python `exp` için sayısal metin kabul eder. İkisi de ancak SIRRA sahip biri tarafından imzalanmış jetonda ortaya çıkar (imza önce denetlenir), yani yalnız bizim ürettiğimiz jetonlar önemli. Vektörlerde "bilinen fark" olarak işaretlenir.
- Çerez: `cops_t=<jwt>; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200` + `ent_cookie_secure` `off` değilse `; Secure` (`service.py:390-391`, `ENT/claudeops_enterprise/__init__.py:228-236`). Çıkış: değer boş, `Max-Age=0`.

### 6.2 scrypt

- `N=16384, r=8, p=1`, `dklen=32`, tuz `secrets.token_bytes(16)`, parola UTF-8, `maxmem=64 MiB` (`passwords.py:8`, `:16-17`).
- Saklama: `scrypt$16384$8$1$<tuz 32 hex>$<özet 64 hex>` (`passwords.py:18`).
- Doğrulama: alanlardan `n,r,p` okunur, `dklen = len(özet_hex)/2`; N ikinin kuvveti değilse ya da bellek 64 MiB'ı aşarsa `False`; karşılaştırma HEX METİN üzerinde sabit zamanlı (`passwords.py:21-31`).
- Uzunluk kuralı KARAKTER (Unicode kod noktası) sayısıyla, bayt değil: üretimde 10..256, doğrulamada > 256 ise `False` (`passwords.py:9-10`, `:14`, `:26`). Rust `chars().count()` kullanır. Unicode normalleştirme YAPILMAZ (Python yapmıyor).
- Olmayan ve devre dışı hesapta sahte doğrulama TAM parolayla (`dummy_verify`, `2d20bc7`); 256 karakterden uzun parolada hiçbir yolda scrypt çalışmaz. Rust `password::verify_or_dummy`. Rust daha sıkı: `p <= 16`, özet 16..64 bayt (TBD#323).
- Rust'ta scrypt `spawn_blocking` içinde ve eşzamanlılık semaforuyla (öneri 4; 4 x 16 MiB): bellek tüketme saldırısına karşı (A5'te). Python'da sınır yok.

### 6.3 PAT

- Biçim: `^cpu_([0-9a-f]{8})_([A-Za-z0-9_-]{40,64})$` (`pats.py:17`). Üretim: kimlik `token_hex(4)`, sır `token_urlsafe(32)` (43 karakter) (`pats.py:46`, `:50`).
- Özet: `sha256(sır.encode())` küçük hex; karşılaştırma hex metinde sabit zamanlı (`pats.py:20-21`, `:93`).
- Süre: `expires` 0 = süresiz; `now > expires` ise RED (eşitlikte GEÇERLİ; `pats.py:94-96`).
- Başlık: yalnız `Authorization: Bearer cpu_` (büyük/küçük harf duyarlı); `a[7:].strip()` (`service.py:183-185`). Bearer `cpu_` ile başlıyor ama geçersizse çereze DÜŞÜLMEZ, doğrudan `None` (`service.py:188-189`). Principal `ticket_id = "pat:" + id`.
- Python `re` `$`'ı sondaki satır sonundan önce de eşleştirir; `strip()` sonrası fark yok, Rust tam eşleşme.

### 6.4 İptal (Bloom; yalnız A4-A5 geçiş dönemi)

- İndeks: `d = sha256(b"cops-bloom:" + jti UTF-8)`; `i = 0..k-1` için `int.from_bytes(d[4i:4i+4], "big") % m`; bit `bits[idx // 8] |= 1 << (idx % 8)` (`revocation.py:18-25`). `m = 2^20`, `k = 7` (`:14`).
- Belge: `{"m","k","started","cur","prev"}`, bitler standart base64 (`revocation.py:49-52`).
- Nesil: `yaş = now - started`; `yaş >= 2*max_age` ise iki nesil de sıfırlanır; `yaş >= max_age` ise `prev = cur`, `cur = boş`; `max_age = ttl = 43200` (`revocation.py:54-61`, `service.py:52`). Dönüş hem `add` hem `contains` çağrısında denenir ve kalıcı yazılır.
- Taban (`ae3137c`): belge VAR ama okunamıyor/biçimi, `m` ya da `k` yanlış: boş filtre + `floor = int(now) + 1` yazılır; `iat < floor` (ya da `iat` tam sayı değil) iptal; yeni jeton `iat = max(int(now), floor)`. `floor` belgede yalnız > 0 iken bulunur. Belge HİÇ yoksa taban yok. Rust: `Revocation::reset_corrupt`, "yok / bozuk" ayrımı depo katmanında (A3).
- `contains = cur ∪ prev`. `add(jti, exp)` `exp`'i kullanmaz.
- Rust bu algoritmayı yalnız yazar Python iken (A4-A5) uygular. A6'dan itibaren §6.4b geçerlidir.

### 6.4b İptal deposu (A6'dan itibaren; KARAR TBD#320: Redis)

Tek trait, iki gerçekleştirme (`cops-ent-auth::revoke`): `revoke(jti, exp)` ve `is_revoked(jti, iat)`; ikisi de `Result` döner.

- Seçim AÇIK ayardır: `ent_auth_revocation` = `redis | db`. Yoksa ya da tanınmıyorsa çok kullanıcılı yazma kipi açılmaz. Redis seçiliyken hata olursa DB'ye SESSİZCE düşülmez (iki depo ayrışır, iptal kaybolur).
- Redis anahtarları: `cops:<kurulum>:rev:j:<jti>` (değer `1`, `EXAT exp`: TTL = jetonun kalan ömrü) ve `cops:<kurulum>:rev:floor` (süresiz tam sayı). Denetim tek boru hattında `EXISTS` + `GET floor`.
- Taban: `iat < floor` ya da `iat` tam sayı değil = iptal (bugünkü kural). `floor` anahtarı YOKSA depo boşaltılmış ya da verisi kaybolmuş sayılır: `SET floor <now+1> NX`, önceki tüm oturumlar yeniden giriş yapar. İlk kurulum aynı yoldan geçer.
- Tahliye: `maxmemory_policy` `noeviction` olmalı (`volatile-*` süreli anahtarları, yani iptalleri sessizce siler; `floor` bunu yakalamaz). Açılışta `INFO memory` ile denetlenir; farklıysa ya da okunamıyorsa yazma kipi açılmaz.
- Kalıcılık: AOF önerilir. Asenkron kopyaya geçişte ya da `everysec` penceresinde son iptaller kaybolabilir (kabul edilen risk, R2'de bakılır).
- Erişilemezse KAPALI: `cops_t` doğrulanamaz (yerel uçta 401, ön süzgeç çerezi siler); çıkış ve parola değişimi 503 döner, başarılı gibi görünmez. `web.token` ve PAT etkilenmez (PAT iptali = kayıt silme). Redis süre sınırı Gate'in 2 sn sınırının altında olmalı (öneri 300 ms).
- Bağlantı adresi `CLAUDEOPS_REDIS_URL` ya da `<durum dizini>/redis_url` (0600); günlüğe ve tanıya yazılmaz; uzak sunucuda `rediss://`.
- DB yedeği: `auth_revoked(jti TEXT PRIMARY KEY, exp BIGINT)` + `auth_meta`'da `floor`; süresi geçen satır yazımda silinir. Yalnız tek makine, geliştirme ve test.
- Geçiş (A6 ilk açılış): Bloom'dan `jti` listesi çıkarılamaz, bu yüzden `floor = now+1` (herkes bir kez yeniden giriş yapar; canlıda çok kullanıcı kapalı).
- Testler: trait sözleşme testi iki gerçekleştirmede aynı; Redis testi geçici örnekle (yoksa atlanır ve atlandığı yazılır).

### 6.5 Hız sınırı

- Giriş: anahtarlar `"<ip>|<uid>"` ve `"<ip>|*"`; ikisinden biri engelliyse 429. Başarısızlıkta İKİSİNE de `fail`, başarıda yalnız `"<ip>|<uid>"` temizlenir (`service.py:332-343`). `uid = username.strip().lower()`.
- Parola değişimi: `"pw|<ip>|<uid>"` (`service.py:369`).
- Pencere 300 sn, sınır 5, `blocked = len(pencere içi) >= 5`; anahtar sayısı 10000'i aşarsa en eski eklenen atılır (`ratelimit.py:10`, `:24-33`).
- IP kaynağı (`5b11899`; Rust `client_ip::trusted_client_ip`): eş loopback metni değilse eş; ön kapı gizlisi eşleşirse `X-Forwarded-For` son parçası; sonuç hâlâ loopback ise geçerli `Cf-Connecting-IP` (TBD#321). Aşağıdaki `ent_trusted_proxy` önerisi GEÇERSİZ.

### 6.6 Giriş API'si (Rust birebir üretir)

- `POST /api/auth/login`: `Content-Type` ilk parçası küçük harfle `application/json` değilse 415 `{"ok":false,"error":"json required"}`; gövde 8192 baytı aşarsa ya da JSON değilse 400 `{"ok":false,"error":"invalid JSON"}` (aşımda `RouteRequest.body` `ValueError` atar, `extensions.py:235-242`, bağlantı kapatılır); 429 `{"ok":false,"error":"too many attempts"}`; 401 `{"ok":false,"error":"invalid credentials"}`; 200 `{"ok":true,"uid","roles","must_change"}` + çerez; `Cache-Control: no-store` (`service.py:403-412`, `:329-344`).
- `POST /api/auth/password`, `POST /api/auth/logout`, `GET /api/auth/me`, `GET /api/auth/page|login.css|login.js` (`service.py:397-436`); statik sayfa CSP metni birebir (`service.py:447-449`). JSON gövde anahtar sırası Python `json.dumps` sırası.
- Çerez seçimi (`2d20bc7`): her yolda SONUNCU `cops_t`; `logout` başlıktaki TÜM geçerli `cops_t` jetonlarını iptal eder.
- `Cookie` ve `Authorization` için yalnız İLK başlık satırı (Python `headers.get`).

### 6.7 Rust crate seçenekleri

| İş | Seçim | Alternatif ve neden değil |
|---|---|---|
| JWT | elle (~80 satır) + `hmac` 0.12 + `sha2` 0.10 + `base64` 0.22 + `subtle` 2 | `jsonwebtoken`: `exp` kenarında farklı (varsayılan tolerans, eşitlikte kabul), claim sırası denetlenemez, ek kripto arka ucu çeker. Python da elle yazılmış; birebir kural için elle daha güvenli. |
| scrypt | `scrypt` (RustCrypto), `default-features = false`, ham `scrypt::scrypt` + `Params::new(log_n, r, p, len)` | `password-hash` PHC biçimi bizim biçimle uyumsuz. API ayrıntısı sürüme göre **doğrulanmadı**. |
| Sabit zamanlı | `subtle::ConstantTimeEq` | `cops-auth`'taki `ct_eq` çekirdekte kalır |
| Rastgele | `getrandom` (OS) | `rand` gereksiz ağırlık |
| Lisans koltuk kapısı | `ed25519-dalek` 2 (A6a) | Python'a sormak yeni Python kodu ister |
| DB | `sqlx` 0.8 `any,sqlite,postgres,migrate` (dalgic ile aynı) | `rusqlite`: PG yok |
| Async trait | `async-trait` (yalnız enterprise) | çekirdek `cops-auth` bağımlılıksız kalır (`Pin<Box<dyn Future>>`) |

## 7. copsd trait'leri, fail-closed, iç uçların kalkış sırası

### 7.1 Çekirdek (`cops-auth`, OSS, bağımlılıksız) imzalar

```rust
pub enum Kind { Human, Agent, Legacy }
pub struct Principal { pub uid: String, pub roles: Vec<String>, pub kind: Kind, pub ticket_id: String }
pub const LEGACY_UID: &str = "owner";                     // authz.py:32
pub struct Resource { pub kind: String, pub host: String, pub name: String, pub cwd: String, pub steward: String } // authz.py:35-41
pub struct RequestView {
    pub method: String,
    pub path: String,
    pub raw_query: String,
    pub headers: Vec<(String, String)>,                  // küçük harf ad; `header()` İLK değeri döner
    pub client_ip: std::net::IpAddr,
    pub peer_loopback: bool,
}
pub type BoxFut<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;
pub enum AuthError { Unavailable(String), Internal(String) }

pub trait Authenticator: Send + Sync {
    /// Ok(None) = kimlik yok (401). Err = arka uç hatası (401 + tanı). Asla "varsayılan principal" uydurmaz.
    fn authenticate<'a>(&'a self, req: &'a RequestView) -> BoxFut<'a, Result<Option<Principal>, AuthError>>;
}
pub trait Authorizer: Send + Sync {
    /// Ok(false) ya da Err = 403.
    fn authorize<'a>(&'a self, p: &'a Principal, action: &'a str, res: &'a Resource) -> BoxFut<'a, Result<bool, AuthError>>;
}
pub trait AuditSink: Send + Sync {
    /// Engellemez, kararı değiştirmez; hatayı kendisi tanıya yazar.
    fn record(&self, p: &Principal, action: &str, res: &Resource, status: u16);
}
pub fn action_for(method: &str, path: &str) -> &'static str;          // authz.py:59-164 ile birebir
pub fn resources_from(path: &str, query: &str, body: Option<&[u8]>) -> Vec<Resource>;  // authz.py:382-426
```

`StatusFilter` (`/api/status` D2a'da taşınırken, `cops-api` içinde, serde ile):

```rust
pub trait StatusFilter: Send + Sync {
    /// Err = BOŞ görünüm {"sessions": []} (authz.py:322- ile aynı).
    fn filter(&self, p: &Principal, payload: serde_json::Value) -> Result<serde_json::Value, AuthError>;
}
```

Eklenti uç eylemleri (`register_action`, `authz.py:137-143`) Rust'ta `api_route(prefix, action, ...)` kaydıyla gelir (strangler planı §5).

### 7.2 Fail-closed kuralları (`cops-proxy::Gate`)

1. Authenticator kayıtlı değil: bugünkü `cops_auth::Token` yolu (tek kullanıcı), davranış bir bayt değişmez.
2. `authenticate` Err ya da Ok(None): 401 (yerel ucun bugünkü 401 biçimi) + tanı `authz_authenticator_failed`.
3. `authorize` Err ya da false: 403 `{"ok":false,"error":"forbidden"}` (`web.py:4987`).
4. Panik ya da 2 sn'yi aşan karar: RED (görev `JoinError`/zaman aşımı = 401 ya da 403). Python'da zaman aşımı yoktu; yeni kural, yalnız reddi artırır.
5. Her karar (200/403) `AuditSink`'lere gider; sink hatası kararı değiştirmez (`authz.py:297-302` ile aynı).
6. DB erişilemez: `web.token` eski yolu (acil durum aktörü `[web.token]`, `service.py:32`) depo GEREKTİRMEDİĞİ için önce denenir ve çalışmaya devam eder; diğer her kimlik 401. Bu, Python'daki sırayla aynı (`service.py:181-182`).
7. Kayıt anında ve açılışta: `ent_multi_user` açık + `ent_auth_rust` `on` ama `auth_secret` okunamıyor ya da depo açılamıyor: copsd-ent çok kullanıcı kipini AÇMAZ, yerel uçlarda yalnız `web.token` kabul edilir, vekillenen istekler Python'a gider; tanıya ve `/api/front/stats`'a yazılır (kilitlenme değil, güvenli düşüş).

   Güncelleme (26 Kas, R2 bulgu 1-2, `00ae9c4`): A6 yazma kipinde (`ent_auth_rust=on` + `ent_auth_rust_write=on`) güvenli düşüş KAPALI yöndür: Python Rust'ın iptallerini ve tabanını görmediği için yazma tarafı kurulamazsa ön süzgeç tüm `cops_t` ve `Bearer cpu_` kimliğini siler, yerel uç yalnız `web.token`, `/api/auth/*` ve yönetim uçları 503. Kimliği Python'a sorulan yollarda (`X-Cops-Fwd*`, `ent_fwd_mode != off`, `ent_auth_force_proxy`) Python'a yalnız Rust'ın geçerli saydığı kimlik bilgisi gider; dönen principal'ın bileti `jti` ise Rust iptal deposunda ayrıca denetlenir. Lisansın `multi_user` hakkı kurulumu engellemez: iptal denetimi sürer; hak yoksa (2 sn'de bir okunur) yazma uçları 503, Rust yerel uç yalnız `web.token`.


### 7.3 Ön süzgeç (vekillenen istekler, A5'ten)

Rust, Python'a aktarmadan önce istekteki çok kullanıcı kimlik bilgisini kendisi doğrular:

- `Authorization: Bearer cpu_...` Rust'ta geçersizse `Authorization` başlığı SİLİNİR.
- Python'un kullanacağı `cops_t` (sonuncu) Rust'ta geçersizse (imza, süre, iptal, epoch, devre dışı) TÜM `cops_t` parçaları `Cookie`'den silinir.
- `?token=`, `web.token` Bearer'ı, `X-Cops-Fwd*`, diğer çerezler DOKUNULMADAN geçer.
- 401 dönülmez, silinir: Python kendi yanıt biçimini (HTML 401 sayfası, JSON 401, açık giriş sayfası) korur; süresi dolmuş çerezle giriş sayfası açılabilmeli.
- Etki: geçerli karar = Python VE Rust. Python'un bellekteki iptal filtresinin bayatlığı (gözlem 4) böylece kapanır, Python'a kod eklenmez.

### 7.4 İç uçların kalkış sırası ve tek yazar matrisi

| Aşama | Rust yerel uçlarında kimlik | Vekillenen isteklerde kimlik | `/api/_internal/authz` | `/api/_internal/ws-ticket/consume` |
|---|---|---|---|---|
| Bugün | yalnız `web.token` | Python | var, çağıran yok | var, çağıran yok |
| D1 | çok kullanıcıda Python'a sorar (önbelleksiz, karar 3a) | Python | kullanılır | kullanılmaz |
| A4 (`shadow`) | Python cevabı geçerli; Rust paralel hesaplar, farkı yazar | Python | kullanılır | kullanılmaz |
| A5 (`on`, okuma) | Rust karar verir; `X-Cops-Fwd` varsa ya da `ent_fwd_mode != off` ise Python'a sorar | Rust ön süzgeç + Python | yalnız fwd | kullanılmaz |
| A6 (`on`, yazma) | Rust; `/api/auth/*` ve kullanıcı/PAT yönetimi Rust | Rust ön süzgeç (iptal Redis'ten) + Python (kullanıcı/PAT aynadan okur; iptali GÖRMEZ) | yalnız fwd | kullanılmaz |
| D2b (WS biletleri Rust'a) | Rust | aynı | yalnız fwd | Rust `/ws/term` bilet deposuna geçince KALKAR |
| A7 (D3 ile) | Rust (fwd doğrulayıcı Rust'ta) | Python uçları azaldıkça Rust | KALKAR | kalkmış |

Veri başına tek yazar (çakışma olmaması için her an tek yazar):

| Veri | Bugün | A4-A5 | A6 | A7 |
|---|---|---|---|---|
| kullanıcılar | Python | Python (Rust okur) | Rust (+ayna) | Rust |
| PAT | Python | Python (Rust okur) | Rust (+ayna) | Rust |
| iptal | Python | Python (Rust her kararda değişiklik imzasına bakar) | Rust (Redis; Python belgesine ayna YOK) | Rust |
| sahiplik, izleyici, değnekçi, proje | Python | Python | Python | Rust |
| `host_acl` | Python | Python | Python | Rust |
| kota sınırı ve ölçüm | Python | Python | Python | Rust (spawn taşınınca) |
| denetim | Python (JSONL) | Python + Rust (JSONL'e ekleme + Rust tablosu) | aynı | Rust |
| `auth_secret` | Python ilk üretim | salt okunur | salt okunur | Rust (döndürme komutu) |

Python CLI'ı (`cops ent user ...`, `cli.py`) A6'da ikinci yazar olur: Açık soru 1.

### 7.5 Python uçları kimliği nasıl alır: KARAR = kendisi doğrulamaya devam eder

Python, Python kaldırılana kadar bugünkü `AuthService` ile kendisi doğrular; kullanıcı ve PAT verisi aynadan gelir, Rust'ın ürettiği JWT bit uyumlu olduğu için Python onu kabul eder. A6'dan itibaren iptali yalnız Rust ön süzgeci uygular (Python Redis okumaz, Python'a kod eklenmez). Sonuç: Python iç portuna doğrudan (loopback) gelen istek iptalli jetonla kabul edilebilir; R2 bunu değerlendirir (ön süzgeç atlanamazlığı artık iptalin TEK güvencesi). R1 bulgu 5 bu yüzden A6 ön koşuludur.

Reddedilen alternatif: Rust'ın imzalı principal başlığı (`X-Cops-Principal` + `front.secret` HMAC) basması ve Python'un buna güvenmesi. Python değişikliği ister ve `front.secret` sızıntısını "istediği kimliğe bürünme"ye büyütür (bugün sızıntı yalnız IP sahteleme ve iç uçlara erişim verir).

## 8. Eşitlik testleri (Python ile Rust aynı girdiye aynı karar)

### 8.1 Altın vektörler

Yer ve commit kuralı:

| Ne | Repo ve yol | Commit |
|---|---|---|
| Eylem tablosu dökümü (`_ACTION_TABLE`, `action_for`, `resources_from` örnekleri) | çekirdek: `py/tests/test_authz_vectors.py` üretir/denetler, `rust/crates/cops-auth/tests/data/authz_vectors.json`, Rust `cops-auth/tests/authz_vectors.rs` | Python ve JSON `test:` commit'i; Rust testi Rust `feat` commit'inde |
| Auth vektörleri | enterprise: `tests/golden/gen_auth_vectors.py` (deterministik: sabit sır, sabit tuz, sabit saat), `tests/golden/auth_vectors.json`, `tests/test_auth_golden.py` (Python hâlâ aynı çıktıyı üretiyor mu), Rust `crates/cops-ent-auth/tests/golden.rs` | Python ve JSON `test:`; Rust `feat` |

Kural: `feat` commit'ine Python dosyası GİRMEZ. Python tarafında bulunan hata `fix:` commit'iyle ve AYNI commit'te vektör güncellemesiyle düzelir (vektör Python davranışını izler). Çekirdek repo public: vektörlerde yalnız test sırları.

Vektör kapsamı (her biri `girdi -> beklenen` ve `bilinen_fark` bayrağı):

- JWT: sabit claim'lerle TAM jeton metni; `exp == now` RED, `exp == now+1` KABUL; `alg` `none`/`HS512`/eksik; imza bir bayt değişik; gövde değişik; 2 ve 4 parça; claim'ler dizi; `ep` uyuşmaz; `jti` iptal.
- scrypt: sabit tuzla bilinen özet; yanlış parola; N=3 (ikinin kuvveti değil); dev N; özet bir hex eksik (`dklen` 31); 256 ve 257 karakter (çok baytlı karakterlerle); NFC/NFD ayrı parola.
- PAT: 7/8/9 hex; büyük harf hex; sır 39/40/64/65; `+` karakteri; `expires == now` KABUL, `now+ε` sonrası RED; sahipsiz PAT; devre dışı kullanıcı.
- Bloom: verilen `jti` için 7 bit indeksi; Python'un ürettiği belgeyi yükleyip `contains`; nesil sınırları (`max_age`, `2*max_age`).
- Hız sınırı: olay dizileri (5. hatada engel, başarı yalnız `ip|uid` temizler, `ip|*` ayrı, 300 sn sınırı).
- `authenticate` öncelik matrisi: sorgu token'ı, eski Bearer, `cpu_` geçersiz + geçerli çerez (= RED), iki `cops_t` (sonuncu), ASCII olmayan aday.
- `authorize` matrisi: tüm `ACTIONS` x {admin, user, viewer, legacy} x kaynak türleri x {kendi, başkası, sahipsiz, uzak host atanmış/atanmamış, `must_change`} (`RulesTest` vakaları, `ENT/tests/test_auth.py:90-165`, tabanı).
- `filter_status` girdi/çıktı çiftleri (`STATUS_HIDE`, `restricted`, `owner` rozeti, `quota_warn`).
- Giriş uçları: durum + gövde + `Set-Cookie` metni (Secure açık/kapalı).
- Denetim: hangi kararın satır ürettiği (sessiz kümeler, acil durum 10 dk aralığı).

Bilinen farklar (Rust daha sıkı, vektörde işaretli): Python `urlsafe_b64decode` gevşekliği; `parse_qs` kodlanmış anahtarı çözer (`tok%65n=` Python'da `token`), `cops_auth::query_param` çözmez (`cops-auth/src/lib.rs:65-71`).

### 8.2 Diferansiyel (gölge) test

A4'te izole e2e düzeninde (ayrı `CLAUDEOPS_DIR`, port 8790 kalıbı, `ent_multi_user=on` YALNIZ izole dizinde): copsd-ent `shadow` kipinde her yerel uç kararında Python `/api/_internal/authz` cevabını kullanır, kendi kararını da hesaplar, fark varsa `auth_shadow_mismatch` (istek kimliği, eylem, iki karar; sır yok). Betik `ENT/tests/e2e/run_auth_shadow.py` (`test:`), mevcut `run_a3.py`, `run_admin.py`, `run_fwd.py` senaryolarını Rust önde koşar. Çıkış ölçütü: fark sayacı 0.

## 9. Dilimler (bağımlılık sırasıyla)

Her dilim ayrı dal ve ayrı birleştirme; her biri tek başına teslim edilebilir ve `ent_multi_user` canlıda kapalıyken canlıya etkisizdir.

| Dilim | İçerik | Bağımlılık | Çıkış ölçütü | Tahmin |
|---|---|---|---|---|
| A0 | Bu planın onayı; strangler planı §4/§8/§11/§13 güncellemesi | yok | sahip onayı | 0,5 gün |
| A1 | Çekirdek `cops-auth`: `Principal/Resource/RequestView`, `action_for`, `resources_from`, trait'ler; `cops-proxy::Gate` fail-closed sarmalayıcı (henüz hiçbir uçta açık değil) | yok (D1'den bağımsız başlayabilir) | eylem tablosu vektörleri iki dilde geçer; Gate testleri: Err=401, false=403, panik/zaman aşımı=RED, sink hatası kararı değiştirmez; mevcut copsd testleri değişmeden geçer | 2 gün |
| A2 | `cops-ent-auth` saf ilkeller: jwt, scrypt, pat, bloom, ratelimit, cookie; altın vektör üreticisi (`test:`) | A1 tipleri | tüm auth vektörleri Rust'ta geçer; `cargo test` G/Ç'siz; Python vektör testi yeşil | 3 gün |
| A3 | `AuthStore` + `SqlStore` (SQLite ve PG) + `LegacyStore` (statedocs üç kip) + `LegacyMirror` + `import`/`export` komutları | A2 | fikstürlerle `import --dry-run`, `import`, `export --verify` gidiş-dönüşü kayıpsız; dolu hedefte red; `dual` farkında red; PG testi `scripts/test-pg.sh` kalıbında geçici kapsayıcıyla (yoksa atlanır, sahipte kurulum); dosya izinleri 0600 testi | 4 gün |
| A4 | copsd-ent'te `MultiUserAuthenticator/Authorizer/Audit` (`LegacyStore` üstünde, salt okunur), `shadow` kipi, gölge e2e | A3 + D1 (copsd-ent iskeleti ve iç authz istemcisi; yoksa bu dilim iskeleti açar, +1 gün) | gölge e2e fark sayacı 0; canlıda `ent_auth_rust=off` | 3 gün |
| A5 | `on` kipi (okuma): Rust yerel uçlarında Rust karar verir; ön süzgeç; fwd varsa Python'a sorar; değişiklik imzasıyla önbelleksiz okuma | A4 | e2e: Python'dan çıkış yapılan jeton Python yeniden başlamadan hem Rust ucunda hem vekillenen uçta RED; devre dışı bırakılan kullanıcı anında RED; `force_proxy` ile uç bazında geri alma çalışır | 2 gün |
| R1 | **Güvenlik review turu 1** (bölüm 11, A1-A5 kapsamı) | A5 | bulguların hepsi kapandı ya da sahip kabul etti | 1 gün |
| A6a | Lisans doğrulamasının Rust'a taşınması (koltuk kapısı için; ed25519, `license/verify.py` + `fmt.py` vektörleri) | A2 | lisans vektörleri iki dilde aynı; `seat_guard` eşitliği | 2 gün |
| A6r | İptal deposu: trait + Redis + DB yedeği + ayar/açılış denetimleri (§6.4b) | R1 | iki gerçekleştirmede sözleşme testi; erişilemez/`floor` yok/tahliye politikası yanlış durumlarında kapalı | 2 gün |
| A6b | Yazma: `/api/auth/*`, `/api/enterprise/admin/users/`, `/api/enterprise/admin/pats/`, `/api/enterprise/self/` Rust'ta; `SqlStore` doğruluk kaynağı; sürekli ayna (kullanıcı, PAT) + mutabakat; `copsd-ent auth user ...` CLI; Açık soru 1'in sonucu | R1, A6a, A6r | enterprise e2e (`run_a3`, `run_admin`, lisans e2e) Rust önde geçer; geri dönüş provası (bölüm 10) eksiksiz: kullanıcı, PAT, epoch korunur, oturumlar yeniden giriş ister; Python yeniden başlatılınca Rust'ın ürettiği çerez hâlâ geçerli | 4 gün |
| R2 | **Güvenlik review turu 2** (yazma yolları, içe alma, ayna, lisans) | A6b | aynı | 1 gün |
| A7 | Sahiplik, `host_acl`, kota, denetim görünümü, fwd doğrulayıcı Rust'a; `0002` göçü; iç uçların kaldırılması | D3 (oturum yaşam döngüsü), D2b (WS biletleri) | vekil fallback'te auth kaynaklı Python çağrısı 0; iç uçlar silinmiş | belirsiz; D3 envanteriyle verilir |

**A7 spawn kancası şartları** (TODO'dan taşındı, 29 Kas; `ca8c06f3` kalanı, TBD#349 (a), TBD#416 S3). Python karşılığı
`auth/service.py::{spawn_hook, _unattended_owner}`; Rust'ta henüz yalnız arayüz var (`cops-providers::hooks::SpawnHooks`).
- `_unattended_owner` kuralı korunur: kimliksiz spawn'da sahiplik doğrulanamıyorsa (belge, `sessions` bölümü, kayıt bozuk
  ya da sahip tanınan kullanıcı değil) ret.
- `users` belgesi bozuksa admin sahipli oturum da kimliksiz açılmaz (test: enterprise `9b388a3`).
- Belge/bölüm bozukluğu ile tek kayıt bozukluğu AYRI neden kodu döner (Python'da ikisi de `ownership_corrupt`; panel
  iletisi `spawnRefused.ts` buna göre ayrılır: tek kaydı yeniden atama onarır, belge elle onarılır).
- Kuru koşuda retler aynıdır, kanca hiçbir şey yazmaz (enterprise `b2779d1`, `tests/test_spawn_dry_run.py`).

A0-R2 toplamı: yaklaşık 24,5 gün (tahmin, ölçüm değil). Canlıda açma (`ent_multi_user=on` ve `ent_auth_rust=on`) bu dilimlerin hiçbirinin parçası DEĞİL; sahip kararı.

## 10. Geri dönüş

- **Uç bazında:** strangler planı §9 `force_proxy` listesi; A5'te Rust yerel uçlarının kararı Python'a geri verilebilir.
- **A4-A5 (`shadow`/`on`, okuma):** `echo off > <dir>/ent_auth_rust` (copsd-ent bayrağı 2 sn'de okur, `fwd/wire.py:33-46` `_Flag` kalıbı). Python zaten tek yazar; veri işi yok.
- **A6 (yazma) sonrası, sıra ZORUNLU:**
  1. `ent_auth_rust=off` (Rust yazma uçları vekile döner; Python'un `/api/auth/*` ve yönetim rotaları zaten kayıtlı, hemen cevaplar).
  2. `copsd-ent auth export --to-legacy --verify` (aynayı DB'den yeniden yazar; `auth/revocation` belgesini boş filtre + `floor = now+1` olarak yazar, çünkü Python Redis okumaz: herkes bir kez yeniden giriş yapar, iptalli jeton dirilmez. Bozuk belge kuralındaki mevcut `floor` mekanizması, yeni Python kodu yok. Fark varsa durur).
  3. `systemctl --user restart claudeops-web.service` (Python iptal belgesini ve tabanı yeniden yükler; gözlem 4).
  4. Doğrulama: izole olmayan ortamda yalnız `GET /api/auth/me` ve yönetim kullanıcı listesi (canlı açık değilse gerekmez).
- **Yeniden ileri:** geri dönüş sonrası Python'a yazılan veri DB'de yoktur; ileri dönüş = `import --replace` (kuru çalıştırma farkı gözden geçirilerek).
- **Tam geri:** copsd-ent'i durdur, `cops front off` (strangler planı §9).

Güncelleme (26 Kas, A6b-3, `0f5fa92`, TBD#340): adım 2'deki iptal tabanı `export --to-legacy`nin VARSAYILANIDIR (`--keep-revocation` eski davranış); prova `copsd-ent/tests/rollback.rs` + `tests/test_auth_rollback.py`. Yalnız `ent_auth_rust_write=off` yapıp `on` bırakmak geri dönüş DEĞİLDİR (Rust'ta iptal edilen jeton dirilir). `self/quota` A7'ye dek Python'da (§7.4 istisnası).

Güncelleme (26 Kas, R2 bulgu 3-4, `00ae9c4`): Rust iptal deposuna ilk yazımdan (ve her ayna hatasında) önce `<dir>/ent_auth_rust_export_pending` (0600) işareti kurulur. İşaret varken `on` + yazma kapalı kipte `cops_t` kabul edilmez (yerel uç ve ön süzgeç), yalnız `web.token` ve PAT; işareti yalnız `export --to-legacy` (`--keep-revocation` OLMADAN, doğrulama geçince) kaldırır. Sıra değişmedi. Yeniden ileri: yazma anahtarı her açıldığında Python aynası `Check` ile denetlenir; yabancı yazım varsa yazma tarafı açılmaz. Prosedür: `ent_auth_rust=off`, `import --from-legacy --replace --dry-run` farkı okunur, `import --replace`, sonra anahtarlar.

Güncelleme (26 Kas, `d28ce1a`, TBD#353): yazma tarafı her açıldığında (kurulum ve anahtarın yeniden açılışı) Python `auth/revocation` belgesi `auth_meta` `rev.python.seen` özetiyle karşılaştırılır; yeni bit, büyüyen taban, kayıt yokluğu, kayıp ya da bozuk belge Rust tabanını `max(now+1, taban+1)` yapar. İlk canlı açılışta herkes bir kez yeniden giriş yapar.

## 11. Güvenlik review turu: kapsam listesi

İki tur (R1, R2), ayrı bağlamda, uygulayandan farklı ajan; çıktı `docs/review/rust-auth-R1.md` ve `-R2.md` (-prv). Kapsam:

1. JWT: `alg` karışıklığı, `exp` sınırı, sırrın okunması (0600 denetimi, asla üretmeme/yazmama), sabit zamanlı karşılaştırma, base64 katılığı, claim tip denetimi.
2. scrypt: parametre sınırları (bellek), eşzamanlılık semaforu, sahte doğrulama ve devre dışı kullanıcı zamanlaması (gözlem 3), karakter sayımı.
3. PAT: ayrıştırma, sabit zamanlı özet karşılaştırması, süre sınırı, sahipsiz PAT, parola değişiminin PAT'leri düşürmemesi (gözlem 6: politika olarak kabul mü).
4. İptal: Redis/DB sözleşmesi, `floor` yokluğu ve veri kaybı, tahliye ve kalıcılık ayarı, erişilemezken kapalı kalma, Python iç portundan atlatma, geri dönüşte taban yazımı; geçiş döneminde Bloom indeks eşitliği ve nesil dönüşü.
5. Hız sınırı: IP kaynağı ve tünel arkasında küresel kilit (gözlem 1), `ent_trusted_proxy` başlık güveni, bellek sınırı, yeniden başlatmada sıfırlanma.
6. Çerez: iki `cops_t` (gözlem 2), `Secure` kararı (`ent_cookie_secure`, `client_https`), `SameSite`, CSRF (415 kuralı; `Origin` denetimi yok).
7. Ön süzgeç: atlatılamazlık (birden çok `Cookie`/`Authorization` satırı, başlık adı büyük/küçük harf, katlanmış başlıklar), eski token'la etkileşim.
8. Fail-closed: panik, zaman aşımı, DB yok, depo hatası; acil durum `web.token` yolunun bilinçli açık kalması.
9. İç uçlar: `/api/_internal/*`'ın dışarıdan aktarılmaması (mevcut test), `front.secret` işleme, fwd için Python'a devir doğruluğu, internal authz'nin `body_fn` taşımaması (gövde bağlı fwd'de RED).
10. İçe alma/dışa aktarma: yedek izinleri, stdout/günlükte sır olmaması, kuru çalıştırmanın gerçekten yazmaması, işlem atomikliği, dolu hedefte red.
11. Ayna yazıcı: atomik yazım, 0600, durum dizininde sembolik bağ saldırısı, `docs` satırı tutarlılığı.
12. Yönetim işlemleri: son admin, kendine işlem, koltuk kapısı (Rust lisans doğrulaması), her değişiklikte `epoch` artışı, ilk parolanın yalnız bir kez dönmesi.
13. Denetim: Python ile aynı kararların satır üretmesi; JSONL kırpma yarışı (Python `_prune_locked` dosyayı yeniden yazarken Rust eklemesi kaybolabilir); denetimde sır yok.
14. SQL: parametreli sorgular, göç sırası, PG şema yalıtımı, `auth.db` izinleri.
15. Tedarik zinciri: crate sürümleri ve lisansları (`cargo audit`/`cargo deny` varlığı doğrulanmadı).
16. Günlük: token, çerez, `Authorization` asla yazılmaz (strangler planı §4 kuralı).

## 12. Riskler

1. **Sessiz yetki farkı** (iki dilde aynı kurallar): önlem altın vektörler + gölge kip + A5'te AND kararı (ön süzgeç).
2. **Ayna/iki yazar:** Python CLI ve Python'un iptal dönüşü yazımı; önlem tek yazar matrisi, mutabakat, Açık soru 1.
3. **Geri dönüşte iptal kaybı:** son dışa aktarma atlanırsa 12 saate kadar iptal edilmiş jeton geçerli olur; önlem bölüm 10 sırası, `cops front off` betiğine dışa aktarmanın gömülmesi.
3b. **Redis işletimi:** yeni bağımlılık; kesintisi tüm çerezli oturumları durdurur (bilinçli, kapalı kalma). Tahliye/kalıcılık ayarı yanlışsa iptal kaybı (§6.4b denetimleri).
4. **Tünel arkasında giriş kilidi** (gözlem 1): bugün de var; bit uyumu gereği Rust da aynı davranır, düzeltme bayrağı ve review.
5. **D1 bitmedi:** copsd-ent ve iç authz istemcisi yok; A4 bunları beklerse kayar. Önlem: A1-A3 D1'den bağımsız; A4 gerekirse iskeleti kendisi açar.
6. **sqlx `Any` ve tipler:** `f64` ve PG şema ayarı doğrulanmadı; önlem A3'te iki arka uçlu test, geri planlar (TEXT zaman, ayrı veritabanı).
7. **Canlı kipin bilinmemesi:** `store_backend` canlıda doğrulanmadı; `LegacyStore` yanlış kaynaktan okursa bayat veri. Önlem: üç kip de test; içe almada kaynak ve `dual` farkı raporu.
8. **scrypt bellek baskısı:** Rust'ta çok sayıda eşzamanlı giriş; önlem semafor.
9. **Lisans taşıması kapsamı büyütür:** A6a; ertelenirse kullanıcı oluşturma Rust'ta koltuk kapısız kalır, bu kabul edilemez (A6b A6a'yı bekler).
10. **Python'a yatırım yasağıyla çatışma:** Açık soru 1 dışında Python değişikliği planlanmadı; gözlem 2-3 gibi hatalar Python'da düzeltilirse `fix:` commit'i ve vektör güncellemesi aynı anda.

## 13. Sorulan ve CEVAPLANAN sorular

KARARLAR (sahip, 26 Kas): Soru 1 = (a), TBD#319 (A6b ile birlikte, yazma kipiyle). Soru 2 = (c) Redis, merkezi depo, Bloom kalkar, tek makine/test için DB yedeği, TBD#320 (§6.4b). Aşağıdaki metin sorunun ilk hâlidir.

### Soru 1: A6'da Python tarafındaki yazarlar nasıl durdurulsun?

Bağlam: A6'dan sonra kullanıcı ve PAT verisinin doğruluk kaynağı Rust'ın veritabanı olur; Python yalnız aynayı okur. Ama Python CLI'ı (`python3 -m claudeops_enterprise.auth.cli user add|passwd|disable|...`, `cli.py:35-60`) aynaya doğrudan yazmaya devam eder ve bu yazım Rust'ın veritabanına geçmez (sonraki mutabakatta ezilir). Örnek: CLI ile devre dışı bırakılan kullanıcı birkaç saniye sonra yeniden etkin olur.

- (a) **Sahip onaylı ince Python kancası** (enterprise, yaklaşık 15 satır): `ent_auth_rust=on` iken Python CLI ve Python yönetim yazma uçları "bu kurulumda `copsd-ent auth user ...` kullanın" diyerek REDDEDER. Sonuç: ikinci yazar yapısal olarak kalkar; Python'a küçük bir değişiklik girer (TBD ile).
- (b) Python'a dokunmadan: Rust aynada kendisinin yazmadığı değişikliği (imza farkı) algılar, alarm verir ve çok kullanıcı kimlik doğrulamasını KAPATIR (yalnız `web.token`). Sonuç: veri bozulmaz ama yanlış komut tüm kullanıcıları dışarıda bırakır.
- (c) Yalnız işletim kuralı ve belge ("A6'dan sonra Python CLI kullanılmaz"). Sonuç: insan hatasına açık; güvenlik açığına dönüşebilir.

Öneri: (a). Gerekçe: sorun güvenlikle ilgili (devre dışı kullanıcının geri gelmesi) ve en küçük Python değişikliği yapısal çözüm veriyor.

### Soru 2: İptal için 13 Kas kararı (Bloom, iki nesil) Rust'ta da doğruluk kaynağı mı kalsın?

Bağlam: 13 Kas kararı iptali `jti` Bloom filtresiyle (silme yok, iki nesil, yanlış pozitif = kullanıcı yeniden giriş yapar) tanımladı; gerekçesi Redis/bellek odaklıydı. Rust tarafında zaten SQL veritabanı var.

- (a) **Bloom aynen kalır**, Rust Python'un algoritmasını birebir uygular. Sonuç: en az değişiklik; yanlış pozitif devam eder; tüm durum her iptalde yaklaşık 350 KB'lık tek satır olarak yeniden yazılır.
- (b) **Rust'ta kesin tablo** (`auth_revoked_jti(jti, exp)`): yanlış pozitif yok, süresi geçmiş satır silinir, Postgres'te çok örnekli dağıtımda doğal; Python aynası için Bloom bu tablodan aynı algoritmayla türetilir (geçiş ve geri dönüş bozulmaz). Sonuç: 13 Kas kararından sapma; küçük ek kod (türetme).
- (c) Redis Bloom (13 Kas (a) seçeneği). Sonuç: yeni bağımlılık ve işletim yükü; bugün Redis yapılandırılmamış (`revocation.py` başlığı, TBD#188).

Öneri: (b). Gerekçe: Bloom'un kazancı (sabit bellek) DB varken anlamını yitiriyor; kesin tablo yanlış pozitifi ve "silme yok" kısıtını kaldırıyor, uyumluluk türetilmiş Bloom aynasıyla korunuyor.

## 14. Bu taslakta verilen teknik kararlar (gerekçeleri ilgili bölümde)

1. Yeni enterprise crate `cops-ent-auth`; çekirdek trait'ler bağımlılıksız `cops-auth`'ta (bölüm 2, 7.1).
2. Ayrı `auth.db` / PG'de `cops_auth` şeması; tüm tam sayılar BIGINT; zaman DOUBLE PRECISION (3.2).
3. Giriş oturumu tablosu yok; ratelimit tablosu yok (3.1).
4. Sahiplik/kota/`host_acl` tabloları A7'ye; o zamana dek salt okunur `LegacyStore` (3.1, 7.4).
5. Geri dönüş için sürekli senkron ayna + zorunlu `export --verify` (5.3).
6. Python uçları kendi doğrulamasını sürdürür; imzalı principal başlığı yok (7.5).
7. Ön süzgeç 401 değil kimlik bilgisini siler (7.3).
8. JWT elle; scrypt RustCrypto; eşzamanlılık semaforu (6.7, 6.2).
9. Devre dışı kullanıcı zamanlama farkı Rust'ta kapatılır (6.2); iki çerez davranışı Python'da düzeltildi, Rust aynısı (6.6).
10. `ent_trusted_proxy` bayrağı YOK; çekirdek güvenilen IP kuralı (6.5, TBD#321).
11. fwd doğrulaması A7'ye kadar Python'a devredilir (7.4).
12. Fail-closed'a 2 sn zaman aşımı eklenir (7.2).
13. İptal deposu açık ayarla seçilir, sessiz yedek yok; `floor` anahtarı yoksa herkes yeniden giriş yapar; `noeviction` şart (6.4b).

## 15. `rust-strangler-plan.md`'de güncellenecek yerler

- §4 satır 121: "Auth tamamen Rust'a taşınınca (Aşama 4)" -> bu planın A5-A7'si; iç authz ucu A7'de kalkar.
- §8 Aşama 3 (satır 197): "Enterprise auth ... bu aşamada" cümlesi çıkar; yeni "Aşama 1b: çok kullanıcılı auth (rust-auth-plan.md)" Aşama 1'in hemen ardına girer.
- §11 risk 8: bu plana bağlantı ve R1/R2 turları.
- §13: D1 ile D2a arasına "D1b (A1-R2), yaklaşık 22,5 gün" satırı; D3 satırından "+ enterprise auth Rust'ta" çıkar, yerine "A7 (sahiplik/kota/fwd)".
- §1: copsd'nin bugün düz hyper olduğu notu (axum seçimi henüz uygulanmadı).
- Ayrıca `ENT/docs/SIGNED-IDENTITY-FORWARDING.md:3` ve strangler planı §4 satır 116'daki "TASARIM, kod yok" ifadeleri bayat (fwd kodu var).
