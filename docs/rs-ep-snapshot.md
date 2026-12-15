# cops-ep-snapshot: `POST /api/snapshot/save` ve `/api/snapshot/resume`

> **KARAR (15 Ara 2026, birlestirme, copsdev):** `POST /api/snapshot/save` VE `/api/snapshot/resume` icin canli yol **rs/prov** uygulamasidir
> (`cops-ep-session` `save.rs`/resume, `copsd/src/session_hook.rs`, anahtarlar `front_snapshot_save` ve `front_snapshot_resume`;
> gercek ikiliyle `copsd/tests/snapshot_save_e2e.rs` ve `snapshot_resume_e2e.rs`). Bu crate (`cops-ep-snapshot`, anahtar `front_snapshot_local`)
> copsd'ye BAGLANMAZ ve rota eklenmez: tek rota, tek anahtar. Crate calisma alaninda ve testleriyle kalir (kehanetli parite vektorleri
> degerli); ayri bir kok-neden gerekmedikce silinmez. Bu belgedeki "Baglama listesi" bu yuzden UYGULANMAZ.


`/api/snapshot/list` rs/state'te (`cops-ep-status::snaplist`), burada DEĞİL. Anahtar `front_snapshot_local` (durum dizininde dosya varsa, açılışta bakılır; varsayılan KAPALI).

**Kalıp:** Rust yalnız BAŞARI yolunu cevaplar, dış dünya `SnapshotGate` trait'inde (test sahtesi hiçbir şey başlatmaz). Geçmiş `StateDocs` (`snapshots` belgesi, db-hazır) üstünden, yazım `snapshots.json.lock` altında, en çok 50 kayıt, yazılan kayıtta `mirrors` `normalize_mirrors` gibi tekil+sıralı.

**Python'a bırakılanlar (`None`):** gövde nesne değil, imzalı iletim (`x-cops-fwd*`), bozuk/liste olmayan `snapshots.json` (Python ham dosyayı yedekleyip yazar; Rust dokunmaz), eski `last_snapshot.json` göçü, `saved_at` sayı değil, bulunamayan kayıt (`snapshot_not_found`), boş kayıt (`no_snapshot`), `sessions` liste değil, girdi alanlarında dize olmayan değer (Python `str()` yorumu), `mirrors` liste değil. Doğrulamalar yan etkiden ÖNCE (başlatma/kayıt yok).

**Parite** (`tests/parity.rs`): Python'un GERÇEK `web._snapshot_save/_snapshot_resume` ve `snapshot.save_snapshot(kind="closing")` işlevleri (dış dünya yamalı, çağrılar günlüğe) ile aynı senaryolar: yanıt gövdesi + anahtar sırası, dış dünya çağrı günlüğü (`start/register/record/activate/mirror/sleep`) ve sonuçta `snapshots.json` bayt bayt. Senaryolar: karışık filo (canlı jsonl modeli, jsonl adı uyumsuz, claude olmayan, mirror tekilleştirme, yerel mirror elenir, `h:a:b`), boş filo/dosya yok, 55 eski kayıt (budama), mirror taraması hatası, closing aynı/farklı/kopya, resume (son kayıt, `saved_at`, `hidden`, `lang=en`, `port`, zaten çalışıyor, `superseded`, blueprint çıkarımı, `diag` öneki, bilinmeyen cli, kayıt hatası, etkinleştirme, başlatma hatası, boş ad, null alanlar, mirror açıldı/zaten açık/hata/gizli + 0.3 sn aralık). Mutasyon (`gap = true` kaldırıldı: aralık uykusu) testi kırdı.

## Bağlama listesi (copsd, copsdev)
- `SaveHook::new(docs, gate, port)` / `ResumeHook::new(docs, gate, port)`; `table.post(SAVE_PATH|RESUME_PATH, ...)`, yalnız tek kullanıcıda.
- `port` = PANELİN kamuya açık portu (Python'da `self.server.server_address[1]`; Rust önde olduğundan 28765 değil 8765 olmalı, mirror penceresi oraya bağlanır).
- `SnapshotGate` üretim uygulaması: `sessions` (= `find_sessions`, `cops-procscan`), `live_model_effort` (claude `<sid>.jsonl` TAM eşleşme, `last_assistant_model/effort`), `running_mirrors`, `fleet_state` (`_fleet_status`), `instance_exists`, `infer_blueprint` (`cops_state::instances::infer_blueprint` + `_blueprint_cwds`), `known_cli` (PROVIDERS), `record_instance` (`Instances::record`, `origin="snapshot"`), `register_project`, `activate` (MODELS_TSV + ROSTER_TSV, `_roster_lock`), `start` (yalnız mevcut `_start` yolu; kill/spawn kuralı), `open_mirror` (`cops-ep-term` mirror-window), `sleep`, `after_ok` (`authz.emit_event` + `/ws` uyandırması).
- Geri dönüş: anahtar dosyasını sil + SIGHUP (ya da `front_force_proxy`).
