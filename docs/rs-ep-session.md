# rs-ep-session: C5b açılış + C5c kapatma (tasarım + kırmızı testler; bağ YOK)

Dal `rs/prov`, 6 Ara 2026. Plan: `docs/rust-wave3-plan.md` C5b/C5c (onay TBD#486 S5, S6). Salt kod okuması; Rust davranışı yok.
İskelet crate `rust/crates/cops-ep-session` (planlayıcı, her işlev `implemented=false`), testler `tests/parity_session.rs` + `tests/probe.py`.
Bağımlılık: C0 + C3 + C5a'nın 7 gün temiz çalışması (plan). Bu belge bağlamayı BAŞLATMAZ.

## 1. Yaklaşım: planlayıcı + uygulayıcı ayrımı

Python'daki uçlar karar ile yan etkiyi iç içe yapar (`_start`: çözüm, model/effort seçimi, spawn, güven diyaloğu, bekleme, `mark_started`).
Rust'ta iki katman: (a) **planlayıcı** (bu crate, saf; dosya yazımı hariç) kararı ve yapılacak çağrıların SIRALI listesini (`Call::{Spawn, Kill,
ParentClosed}`) üretir; (b) **uygulayıcı** (cops-providers + copsd; bu belgenin DIŞI) çağrıları yapar. Parite ölçüsü Y6: iki dilde aynı istek
dizisi için aynı çağrı günlüğü, bayt bayt. Python kehaneti (`probe.py`) gerçek `web._start/_stop/_close_project/_retire` işlevlerini koşar;
`spawn_session`, `kill_session_and_parent`, `guard_lock`, `_wait_stable`, `_died_within`, güven diyaloğu ve tarama yamalıdır; çağrılar günlüğe düşer.

## 2. Kapsam ve vektörler (25)

| Uç | Python | Vektörler |
|---|---|---|
| `/api/start` | `_start` | ok, `fresh`+`hidden`+model/mode/effort, cli değişince varsayılan model, kapalı/emekli/kayıtsız `not_active`, zaten çalışıyor, adaş çalışırken tam ad açılır, en |
| `/api/stop` (düz kol) | `_stop` | çalışmıyor, tam ad, tek taban adı, belirsiz (iki taban), tam ad + adaş (YALNIZ tam ad ölür), `exact` taban reddi, `exact` tam ad |
| `/api/close` | `_close_project` | çalışan (öldür + `models.tsv` yorumu), durmuş, zaten kapalı, emekli, tanımsız, belirsiz |
| `/api/retire` süreç kolu | `_retire` | çalışan, belirsiz, zaten emekli |

Test durumu (6 Ara 20:xx): `session_plans_match_python` YEŞİL (25/25 vektör, yanıt + ÇAĞRI SIRASI + roster/models bayt bayt Python ile eşit; `#[ignore]` kalktı),
`oracle_vectors_pin_python_behaviour` ve `oracle_kills_only_resolved_targets` YEŞİL. `plan_start/stop/close/retire` yazıldı; copsd'ye BAĞLI DEĞİL.
Hedef çözümü `cops-ep-term::resolve::find_for_action_with` (kopya yok; `ScanProbe` yalnız tarama + `instances.json` kaydı verir).
`Ctx` yeni alanlar: `display` (detect_display), `resolved_model` (resolved_model_for). Sınanmayan: kayıtlı instance kolu (`_stop_instance`, kodda var, vektörü yok),
`cli_opts`, çok kullanıcı kipi (`base_fallback=false` çağıranda ayrı bağlanmalı), çalışırken `_recheck_targets` yarışı (uygulayıcıda).

## 3. Hedef çözümü: yeniden yazma, ortak kullan

`web._find_running_for_action` (exact > unique_base > ambiguous > none; kayıtlı instance adı taban düşüşünden ÇIKAR; çok kullanıcıda yalnız tam ad)
Rust'ta zaten `cops-ep-term::resolve::find_for_action` olarak var (dalga 2, `Probe` kancalı). C5c yeni kopya YAZMAZ: ya o işlev bu crate'e
bağımlılıkla çağrılır ya da ortak crate'e çıkarılır (kopya = iki yerde ayrışan öldürme kuralı). `_recheck_targets` (kilit İÇİNDE yeniden çözüm,
`exact` ve belirsizleşme `None`) uygulayıcıda kilit altında çağrılır; planlayıcı iki çözümü (kilit öncesi/içi) ayrı girdi olarak alır. Bu belge
o çıkarmayı yapmaz.

## 4. Kapsam DIŞI (vektörlerde yok; bağlamadan önce eklenmeli)

- `/api/handover`, `/api/compact`, `/api/stop` `ho:true` kolu ve `human_stop_with_ho`, `ho-stop-<ad>` iş parçacığı (web.py 2509), `_stop_with_handover`: tmux
  yazımı, bekleme, 900 sn zaman aşımı, yeniden isteme. Python'da kalır ya da ayrı tasarım (Y6 kuru koşu: özel tmux soketi).
- `_new_chat`, `_adopt` (kill + yeniden açma), `_reactivate_and_start`, snapshot/resume (W99): C5b'nin kalanı; `_adopt` eski oturumu ÖLDÜRÜR, `_new_chat`
  ad üretir (`_NEW_CHAT_NAME_LOCK`). Vektörleri bu belgede yok.
- Güven diyaloğu (`trust_dialog.handle`), `ucli_cost` payı/`release`, `archive_session_files`, `inst_mod.mark_started`, `diag_log` çiftleri: uygulayıcı.
- Zaman: `_wait_stable` 5 sn kesintisiz, `EARLY_DEATH_SECONDS`, `GUARD_LOCK_ACQUIRE_TIMEOUT` 60 sn, `KILL_GRACE_SECONDS`: uygulayıcıda; sahte saatle sınanır.
- Enterprise: `SpawnRefused` 403 `spawn_refused`, kota (`QuotaGuard`), K5 olay sırası (`created/closed` yanıttan ÖNCE), uzak `host` dalları (Python'da, TBD#483/1).

## 5. Güvenlik ilkeleri (sahip kuralı, CLAUDE.md "Kill/Spawn")

- Öldürme YALNIZ `kill_session_and_parent` karşılığı (SIGTERM + 10 sn); `pkill` ve süreç ağacı yok; hedef tam ad ya da TEK taban eşleşmesi; belirsiz = HİÇBİR şey.
- `exact` (uzak değnekçi) tam ad değilse `no_exact_match`, taban düşüşü yok.
- Yarım kalan açılış yetim bırakmaz: uygulayıcı her adımı günlükler, hata yolunda Python'un temizlediğini temizler (`ucli_cost.release`, arşivlenen ucli dosyaları).

## 6. Geri dönüş ve onay

Alt adım başına `front_force_proxy` öneki + SIGHUP (C5b: `/api/start,/api/new-chat,/api/adopt`; C5c: `/api/stop,/api/close,/api/handover,/api/compact`).
Sahibe görünür: EVET (S5, S6). C5b ve C5c için C5a 7 gün temiz olmadan bağlanmaz.

## 7. İkinci kısım (6 Ara): handover, compact, new-chat, adopt planlayıcıları

`plan_handover(ctx, body, extra)`, `plan_compact`, `plan_new_chat`, `plan_adopt` (`src/ops.rs`); `session_plans_match_python` 25 + 29 = 54 vektör YEŞİL
(handover 10, compact 5, new-chat 5, adopt 7 + önceki 25 + 2). Yeni `Call::SendKeys{name,text}` (`text` = `provider.prepare_input(mesaj)`; ucli boşlukları tek aralığa indirir).
`Proc` + `sid`, `model`; `Ctx` + `today`, `tmux_backed`, `has_conversation`, `open_dialog`, `compact_command`, `has_jsonl`, `first_permission_mode`, `prepare_input`, `handover_message`
(hepsi sağlayıcı/ortam bilgisi çağırandan; planlayıcı saf). Kayıt yazımları planlayıcıda: new-chat `Instances::record(origin new_chat)`, adopt (açılış başarılı varsayımıyla)
instance `origin adopt` ya da iki TSV satırı. `created_at` karşılaştırmada sıfırlanır.
Uygulayıcıya kalan: `apply_handover_downgrades` (`downgrade.blocked`), `tmux_submit_pending`, `dismiss_stray_dialog`, compact bekleme (180 sn), adopt kuru-çalıştırma sonrası komut
kurulumu (`preview_only`), öldürme sonrası 6 sn bekleme + `_recheck_targets`, açılış doğrulaması; new-chat açılış başarısızsa `forget_instance`; adopt açılış başarısızsa kaydı YAZMA
(planlayıcı kaydı önden yazıyor: uygulayıcı planı çağrılardan SONRA kesinleştirecek şekilde bölmeli ya da kaydı geri almalı: bağlama öncesi karar).
Sınanmadı: kayıtlı-instance kaynaklı new-chat (`_new_chat_source` instance kolu, kodda var), türev adlı blueprint çıkarımı, `cli_opts`, `resolved_model` sağlayıcı yenilemesi, çok kullanıcı kipi.
