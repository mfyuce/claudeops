# rs-ep-status: `/api/status` + `/ws` Rust'a (D2a hazırlığı)

Dal `rs/state`, taban `main` `3cd02f98`. Canlıya alınmadı, kod henüz yok. Alan alan döküm salt kod okumasıdır;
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
| D2a-3 | Python dilimi + `GET /api/status` yerel cevap (`front_force_proxy` ile geri alınır) | gövde aynı | sahip onayı |
| D2a-4 | uzak birleştirme: poller'ın tek sahibi copsd (plandaki B3b) | **görünür**, uzak yoklama sahibi değişir | STEWARD-ASK |
| D2a-5 | `/ws` yayını Rust'ta | **görünür**, sekmeler yeniden bağlanır | STEWARD-ASK |

D2a-3, uzak satırlar için dilimde Python'un birleştirdiği `hosts` ve uzak satırları da taşıyabilir; D2a-4 bundan bağımsız
ertelenebilir. Çok kullanıcı açıkken (`ent_multi_user`) K3 Rust'a yazılana dek `/api/status` Python'da kalır.

## 4. Yazma yan etkileri (R2: tek yazar Python)

D2a-3'te Rust yazmaz. Python yayını ve tick'i sürdüğü sürece yazmalar orada olur; panel yalnız copsd'den okurken ve tick
kapalıyken (`ctx push`, `agy_sids`) seyrekleşir. D2a-3 kabulünde bu ayrıca denenir.
