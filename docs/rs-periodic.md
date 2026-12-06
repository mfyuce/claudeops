# rs-periodic: C7 periyodik işler Rust zamanlayıcıya (dilim 1: saf zamanlama çekirdeği)

Dal `rs/proc`. Kod `rust/crates/cops-periodic` (`schedule.rs`). CANLI ETKİSİ YOK: hiçbir yerden çağrılmıyor.

## Bu dilim
Python `periodic.py` `parse_cron`, `cron_match`, `cron_due`, `is_due` (+ `_hot_hours`, `_is_on`) Rust'ta, saf ve enjekte saatli
(`now` epoch, `Env.disk_used_pct`). Python'un `float(...)`/`int(...)`/`str(...)` yorumunun Rust'ın bilmediği biçimleri
`Unsupported` verir (çağıran Python'a bırakır; Python orada çoğu kez istisna fırlatır). DST boşluğu/belirsizliği de `Unsupported`.

Parite (`tests/parity.rs`): tek Python süreci, sabit tohumlu 10 000 rastgele girdi (cron ve is_due), üç saat dilimi
(`Europe/Istanbul`, `UTC`, `America/New_York`). Kural: Rust `Ok` ise Python ile aynı; Python istisna verirse Rust `Err`.
Test kendini sınar: `RETRY_MAX` ya da gün/haftagünü kuralı bozulunca kırmızı (elle denendi).

## Sıradaki dilimler (plan `docs/rust-wave3-plan.md` C7)
1. DONE (dilim 2, `state.rs`): `periodic.db` (WAL, 0600, `user_version` göçü) `job_state(name, entry_json, updated)`; `put` yalnız o işin satırını yazar (Python `_save_job_state` sözleşmesi); `import_python_once` `periodic_state.json`'u BİR KEZ alır (işaret `meta.imported_py`, var olan Rust satırını ezmez, bilinmeyen alanları korur, dosya yok/bozuksa işaret koymaz). Henüz çağrılmıyor, canlı etkisi yok.
2. `/api/periodic` GET+POST Rust'a (panel tek doğruyu Rust'tan okusun; yazan uç, C0 kancası). Python `JOBS` bilgisi derleme sabiti +
   parite (iş varsayılanlarını kopyalamak parite riski: `periodic list` buna bağlı).
3. Yan etkisiz dörtlü, iş başına devir: `orphan_watch` (`cops-procscan` Rust'ta var), `host_probe`, `model_watch`, `usage_refresh`.
   Devir = Python'da işi `enabled=false` + Rust'ın kendi kaydında açık (Y3). İki zamanlayıcı aynı dakikada aynı işi koşmasın (Y1).
4. Git yazanlar (`chat_backup`, `memory_prv`), en son `disk_clean`.
