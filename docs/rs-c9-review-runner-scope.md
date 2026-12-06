# C9: review koşucusu, kapsam notu (dalga 3)

Durum: kapsam, kod yok. Dal `rs/stew`, 6 Ara 2026. Plan: `docs/rust-wave3-plan.md` C9, S9. Satırlar `3df0afff`.

## Yazan uçlar ve girişler

- POST (`web_steward.POST_PATHS` 9372-9383): `review/run`, `review/cancel`, `review/verify`, `review/pool` (M: `_JOBS`,
  `cancel_all`, `_killpg`), `review/where` ve `review/export` (X: proje `TODO.md`/`TOBEDECIDED.md`/`RTODO.md`/`RTBD.md`,
  uzakta `files/write`). `review/finding|bulk|lesson` C4'te (D), `review/exclude` ayar ailesi (A). Planda geçen
  `review/adopt` adlı bir POST yok; "adopt" restart sonrası süreç sahiplenmesidir (`recover_on_start` 1782, `AdoptedProc` 1067).
- Döngü girişi: `web_steward._tick_round_inner` 5995-6007 (reviewer kolu: `review_tick` 2261, `_mark_reviewer_tick`,
  `auto_review_verify` 9064, kapalıda `review_disable` 2169). Uzak sürücü `RemoteReviewDriver` `web_steward.py` 9162
  (`set_remote_driver` 9367): uzakta `/api/register`, `/api/start`, `/api/term/input`, `/api/term/chat`, `/api/files/write`,
  `/api/stop` çağırır.

## İş parçacıkları ve bellek durumu (`web_review.py`)

- `review-<key>` (`run_job` 1489, başlatma 1653), `review-adopt-<key>` 1758, `review-hb-<key>` 1171 (kalp atışı),
  `review-follow-{out,err}-<key>` 1225, `review-pump-<nm>-<key>` 1240, self doğrulama 3059 (`_self_verify_run`, `claude -p`
  Sonnet), uzak doğrulama 3244 (`_remote_verify_run`).
- Bellek: `_REVIEW_LOCK` 104, `_JOBS`/`_JOBS_LOCK` 105-106, `_SLOT_LOCK`/`_ACTIVE` 109-110 (yuvalar), `_SWEEPING` 111,
  `_RECOVERED` 1837, `_BACKLOG_CACHE` 1855, `_COPY_FAIL` 1887, `_SWEPT_AT` 2020, `_SELF_VERIFY` + `_RESERVED` + kilit
  2881-2883, `_HELD_SENSITIVE_NOTIFIED` 3288, `_STORE_DENIED` 3435. Süreçler `_DETACH_SH` 1037 ile bağımsız başlar;
  restart'ta `recover_on_start` sahiplenir, `recover_self_verify` 3072 canlı thread'i olmayan `verify_sent`i `new`e çevirir.

## Hazır olan (`cops-review-core`, saf) ve G/Ç'de kalan

- Hazır: planlayıcı (`planner.rs`), istemler, bulgu ayrıştırma (`parse.rs`), durum makinesi (`flow.rs`), depolar
  (`store.rs`: `review_pool.json`, `review_history.json`, `findings.json`), dışa aktarım metni (`export.rs`), sınırlar
  (`limits.rs`), kullanım günlüğü ayrıştırma (`usage.rs`), `redact.rs`, agy model kuralı. Crate açıkça "koşucu yok" der
  (`lib.rs` 1-3); eşleme `docs/rs-rev.md`.
- G/Ç'de yazılacak: süreç başlatma/izleme/kalp atışı/pompa, yuva kipi ve `evren_scale` ölçekleyici (yalnız kota okunamazsa
  elle `review_slots`), `--usage-log` (TBD#357), `_killpg` iptali, restart sahiplenmesi, self/uzak doğrulama, dışa
  aktarımın proje dosyasına ve git'e yazımı, `RemoteReviewDriver`, `review_tick` döngüsü (C8 zamanlayıcısıyla aynı
  kalıp ama reviewer kimlikleri C8 kilidinin DIŞINDA, C9'un kendi devri).

## Bağımlılıklar

- C5b: plan böyle diyor; ancak yerel koşucu tmux oturumu AÇMAZ (`review_tick` docstring 2263: "Oturum AÇMAZ", süreç
  `popen`le). C5b gerçekten yalnız uzak sürücü için gerekir ve o da uzak panelin `/api/start`ını çağırır (yerel C5b değil).
  Öneri: bağımlılık "yerel kol için yok, uzak kol için B3b uzak POST" diye düzeltilsin (DOĞRULANDI 7 Ara, `web_review.run_job` 1489-1660: uzak kol 1519-1525 `RemoteReviewProc` ile uzak ucli oturumu
  (G/Ç `review_remote_run.py` sürücüsünde: `/api/start`, `term/input`, `term/chat`); yerel ucli kolu 1526-1598 `evren_argv` ile
  `popen`, ayrıca agy 1621, claude 1600, codex ve copilot kolları da yalnız `popen`. Yerel koşuda tmux/oturum açma YOK).
- C6c: ucli alt süreci ve ucli istemcisi (anahtar `byok.ucli`, `ucli_key_<hizmet>`). C4 (D sınıfı bulgu uçları) önce.

## Kurallar

- Reviewer `claude=0`: `review_slots`ta claude yuvası 0 kalır (claude yuvası Fable koşar; 30 Kas'ta haftalık Fable
  sayacını yedi). Rust ayrıştırıcısı varsayılanı ASLA 0'dan büyük yapmaz; parite vakası.
- Doğrulama `review_verify_mode=self` (salt-okunur `claude -p` Sonnet); servis restart'ı süren doğrulamayı öldürür.
- Devir yalnız AÇIK KOŞU YOKKEN: `_JOBS` boş, `findings.json`da `verify_sent` yok, `review_history` `running` çift yok,
  uzak `rvw_<proje>` oturumu yok. Devir birimi reviewer kimliği; C8'deki bayrak + `.engine.lock` kalıbı aynen.

## Kabul ölçütü

- Koşu sözleşmesi kuru koşusu: sahte ucli/agy/codex/`claude -p` ikilileriyle her mod için başlatma, kalp atışı, çıktı
  izleme, rapor ayrıştırma, `findings` geçişleri, iptal, restart sahiplenmesi; Python'la çağrı günlüğü ve yazılan
  belgeler bayt bayt (files/dual/db).
- Dışa aktarım: geçici git deposunda `TODO.md`/`TOBEDECIDED.md` yazımı Python'la aynı; uzak kol sahte `files/write` ile.
- Canlı: bir reviewer kimliği 7 gün temiz; geri dönüş `/api/steward/review/` önekinde force_proxy (yalnız açık koşu yokken).
