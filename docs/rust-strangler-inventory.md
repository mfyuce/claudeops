# web.py / web_*.py uç envanteri (rust-strangler-plan.md bölüm 13 ilk adım)

Tarih: 21 Kas 2026 (ilk çıkarım), 26 Kas 2026 (W0-d sınıflama, koddan yeniden doğrulandı). Kaynak: `py/claudeops/commands/web.py` (şimdi 6983 satır) `_do_get_inner` (5478) ve `_do_post_inner` (5999) içindeki `path == / in / startswith` karşılaştırmaları; `web_steward.py` (8797 satır) alt yönlendirmesi `http_get` (8021, `_GET_PATHS` 8017) ve `POST_PATHS` (8739). 21 Kas tablosundaki satır numaraları bayattı (web.py ~265 satır büyümüş, `/api/reactivate`, `/api/ucli/metrics*`, `/api/ucli/compare`, `/api/uzakgoz/freshness`, `/api/settings/byok`, `/api/_internal/*`, `/api/agents/*` eklenmiş/atlanmıştı); tablolar bu turda her satır işleyici gövdesi okunarak YENİDEN yazıldı. Yol-ailesi özeti (aşağıda) 21 Kas ilk çıkarımıdır, güncel sayılar "Özet" bölümündedir. Genişletme uçları (`extensions.match_route`, enterprise `register_route`) çalışma zamanında kaydolur, bu tabloda yok; enterprise tarafı ayrı listelenir. Hücrede `?` = koddan tam doğrulanmayan tahmin.

## Sayılar
- web.py GET kolu + POST kolu (26 Kas, koddan): 118 mantıksal uç satırı (GET 48 + POST 70; `/api/steward/*` önek satırları ayrı, aşağıda açıldı; `/api/stop` iki satır: `ho:true` kolu ve düz kol). 21 Kas sayısı 118 "karşılaştırma"ydı, tesadüfen aynı; içerik farklı.
- web_steward.py `/api/steward/*`: 26 GET (`_GET_PATHS`) + 41 POST (`POST_PATHS`).
- Toplam sınıflanan uç: 185 satır (118 + 26 + 41).
- Dosya boyutları (26 Kas): web.py 6983, web_steward.py 8797, web_review.py 3687, web_hosts.py 1760, web_orch.py 830, web_ws.py 675, web_grpc.py 430, web_agents.py 389, web_term_lite.py 145, web_static.py 51.

## Yol ailesi özeti (21 Kas ilk çıkarım, bayat; güncel: "Özet" bölümü)
| Yöntem | Aile | Eşleşme sayısı |
|---|---|---|
| GET | `/api/ucli` | 6 |
| GET | `/ws` | 5 |
| GET | `/api/io` | 3 |
| GET | `/api/term` | 3 |
| GET | `/api/files` | 3 |
| GET | `/api/audio` | 2 |
| GET | `/desktop` | 2 |
| GET | `/api/ui` | 2 |
| GET | `/api/orch` | 2 |
| GET | `/api/session` | 2 |
| GET | `/assets` | 1 |
| GET | `/q` | 1 |
| GET | `/readfile` | 1 |
| GET | `/api/agents` | 1 |
| GET | `/` | 1 |
| GET | `/api/status` | 1 |
| GET | `/v` | 1 |
| GET | `/api/stop` | 1 |
| GET | `/api/steward` | 1 |
| GET | `/api/hosts` | 1 |
| GET | `/api/cli` | 1 |
| GET | `/api/diag` | 1 |
| GET | `/api/periodic` | 1 |
| GET | `/api/chat-backup` | 1 |
| GET | `/api/instances` | 1 |
| POST | `/api/term` | 10 |
| POST | `/api/files` | 8 |
| POST | `/api/agents` | 5 |
| POST | `/v` | 4 |
| POST | `/api/orch` | 4 |
| POST | `/api/ucli` | 4 |
| POST | `/api/diag` | 3 |
| POST | `/api/session` | 3 |
| POST | `/api/hosts` | 3 |
| POST | `/api/snapshot` | 3 |
| POST | `/api/ws-ticket` | 2 |
| POST | `/api/labels` | 2 |
| POST | `/api/periodic` | 2 |
| POST | `/api/steward` | 2 |
| POST | `/api/stop` | 2 |
| POST | `/api/desktop` | 2 |
| POST | `/q` | 1 |
| POST | `/api/vscode` | 1 |
| POST | `/api/io` | 1 |
| POST | `/api/layout` | 1 |
| POST | `/api/settings` | 1 |
| POST | `/api/usage` | 1 |
| POST | `/api/context` | 1 |
| POST | `/api/live-model` | 1 |
| POST | `/api/live-effort` | 1 |
| POST | `/api/cli` | 1 |
| POST | `/api/chat-backup` | 1 |
| POST | `/api/new-chat` | 1 |
| POST | `/api/register` | 1 |
| POST | `/api/edit` | 1 |
| POST | `/api/adopt` | 1 |
| POST | `/api/instances` | 1 |
| POST | `/api/start` | 1 |
| POST | `/api/retire` | 1 |
| POST | `/api/close` | 1 |
| POST | `/api/handover` | 1 |
| POST | `/api/compact` | 1 |

## web.py uç tablosu (sınıflanmış, 26 Kas)
Okuma kılavuzu: sütun tanımları ve kısaltmalar aşağıda "Sınıflama anahtarı" bölümünde. `W1..W118` numaraları bu belgede sabit başvuru içindir. Kod yeri `dispatch satırı → işleyici`; web.py satırları 26 Kas ana checkout'a göredir (kaydığında `grep -n` ile yeniden bul). `/api/steward/*` önekinin kendisi (GET 5642, POST 6227) iki ayrı tabloda açıldı (SG*/SP*).

| # | Yöntem | Yol | Durum sahibi | Akış/WS | Enterprise kancası (`_gate` dışı) | İz | Kod yeri |
|---|---|---|---|---|---|---|---|
| W1 | GET | `/assets/*, /favicon.svg` | dosya (py/webui/dist) | hayır | — (kimliksiz; kasıtlı) | T1? | web.py:5487 → `_serve_static` web.py:5182 |
| W2 | GET | `/q/<id>?k=` | SQLite (steward/ soru belgesi) | hayır | `access_check` (`authz.check steward.answer`, çok kullanıcı) VEYA soru anahtarı `?k=`; genel `_gate`ten ÖNCE döner | T10 | web.py:5491 → `_question_page` web.py:5895 → web_steward.py:6330 |
| W3 | GET | `/readfile/<bilet>/<ad>` | dosya (proje dosyası) + uzak host (bilet uzak dosyaysa proxy) | hayır (tek dosya gövdesi) | bilet: `read_ticket.verify` HMAC; kimliksiz; imza (uzak) | T3 | web.py:5496 → `_handle_files_download` web.py:5215; read_ticket.py:37 |
| W4 | GET | `/api/agents/models` | dosya (ucli_agents kayıt dosyası) + ayar | hayır | agent (`_agents_caller` Bearer ajan token'ı) + K2 `agents.use` ayrı çağrı | T7 | web.py:5510 → web_agents.py:163 `handle_get` |
| W5 | GET | `/api/agents/status` | dosya (ucli_agents.json + oturum status dosyası) + /proc | hayır | agent (Bearer) | T7 | web.py:5510 → web_agents.py:163 `handle_get` |
| W6 | GET | `/api/agents/result` | dosya (ucli_agents.json + ucli oturum geçmişi) | hayır | agent (Bearer) | T7 | web.py:5510 → web_agents.py:163 `handle_get` |
| W7 | GET | `/` | dosya (webui dist index.html) | hayır | —; çok kullanıcıda 401 yerine 302 `/api/auth/page` (`_unauthorized` 5157) | T1? | web.py:5536 → `_serve_static` web.py:5182 |
| W8 | GET | `/ws` | bellek (WS istemci listesi) + /proc + tmux + SQLite/dosya (`_status_payload` kaynakları) | EVET (WS yayın) | K1 bilet (`ws_ticket.consume_principal`) + K3 `filter_status` (web_ws.py:417) | T1 | web.py:5540 → web_ws.py:378 `handle_ws`; payload web.py:1740 |
| W9 | GET | `/ws/term` | tmux (capture-pane döngüsü) + uzak host (3 kademe REST/WS/gRPC) | EVET (WS push) | K1 bilet; `_gate` term.read; imza (uzak WS `_ws_signed_kw`) | T2 | web.py:5572 → web_ws.py:649 `handle_ws_term`; `_term_fetch_fn` |
| W10 | GET | `/ws/desktop` | ayrı süreç (uzakgoz daemon, loopback) | EVET (ham bayt vekili) | — (`desktop.use` yalnız `_gate`) | T7 | web.py:5565 → `_proxy_desktop_ws` web.py:4660 |
| W11 | GET | `/api/audio/state` | bellek (yakalama alt süreci durumu) | hayır | — | T3 | web.py:5553 → audio_stream.py:42 `status` |
| W12 | GET | `/api/audio/live.mp3` | alt süreç (parec | ffmpeg boru hattı) | EVET (MP3 akışı) | — | T3 | web.py:5556 → audio_stream.py:74 `stream` |
| W13 | GET | `/desktop/viewer.js` | ayrı süreç (uzakgoz daemon `/viewer.js`) | hayır | — | T7 | web.py:5559 → `_serve_desktop_viewer` web.py:4636 |
| W14 | GET | `/desktop/gestures.js` | ayrı süreç (uzakgoz daemon) | hayır | — | T7 | web.py:5562 → `_serve_desktop_viewer` web.py:4636 |
| W15 | GET | `/api/ui/extensions` | bellek (kayıtlı UI uzantıları) | hayır | K10 `extensions.ui_extensions(roles)` (rol süzgeci) | T9? | web.py:5603 → extensions.py (`ui_extensions`) |
| W16 | GET | `/api/ui/ext/<id>/<yol>` | dosya (uzantı paketi dosyası) | hayır | K10 `ui_extension_file(roles)` | T9? | web.py:5607 → extensions.py (`ui_extension_file`) |
| W17 | GET | `/api/status` | /proc + tmux + SQLite (instances, snapshots) + dosya (roster/models/settings) + bellek (önbellekler, uzak host poller) + uzak host (önbellekten) | hayır (WS'in HTTP ikizi) | K3 `authz.filter_status`; `authz.status_extras` (fwd ilanı); `extensions.routes()` | T1 | web.py:5622 → `_status_payload` web.py:1740 |
| W18 | GET | `/v1/models` | /proc + dosya (roster) | hayır | — | T7 | web.py:5624 → `_v1_models` web.py:4425 |
| W19 | GET | `/api/stop/status` | bellek (`_HO_STOP_JOBS`) | hayır | — | T4 | web.py:5629 → `_ho_stop_status` web.py:2368 |
| W20 | GET | `/api/orch/runs` | SQLite (orchestration/ belgeleri; dosya ayna) | hayır | — | T7 | web.py:5634 → web_orch.py:800 `http_runs` |
| W21 | GET | `/api/orch/run?id=` | SQLite (orchestration/runs/<id>) | hayır | — | T7 | web.py:5638 → web_orch.py:804 `http_run` |
| W22 | GET | `/api/hosts` | SQLite (hosts belgesi) + bellek (poller önbelleği, tier, host_probe) | hayır | — | T5 | web.py:5646 (satır içi); `list_hosts_public` hosts.py |
| W23 | GET | `/api/cli/status` | dosya (CLI ikilileri: PATH/npm) + uzak host (host≠local) | hayır | imza (uzak) | T7? | web.py:5667 → cli_install.py:84 `all_cli_status` |
| W24 | GET | `/api/diag/log` | dosya (diag.log) | hayır | — | T1 | web.py:5676 → `diag_log_tail` |
| W25 | GET | `/api/periodic` | dosya (periodic durum/yapılandırma JSON) | hayır | — | T1 | web.py:5678 → periodic.py:1357 `overview` |
| W26 | GET | `/api/ucli/service-models?service=` | dış servis (ağ, BYOK anahtarıyla) + dosya (settings.json byok) + bellek (önbellek) | hayır | — | T7 | web.py:5680 → ucli_session_opts.py:450 `service_models` |
| W27 | GET | `/api/ucli/approvals` | dosya (ucli_approval dizin+indeks) | hayır | uid: yanıt `principal.uid`'ye göre süzülür (admin/legacy hepsini görür); `action_for` GET istisnası `status.read` | T7 | web.py:5687 → ucli_approval.py:98 `list_runs` |
| W28 | GET | `/api/chat-backup` | dosya (systemd timer/birim durumu) | hayır | — | T7? | web.py:5692 → chat_backup.py:71 `status` |
| W29 | GET | `/api/ucli/checks-mode?name=` | SQLite (instances) + dosya (oturum mod dosyası) + uzak host (host≠local) | hayır | imza (uzak) | T7 | web.py:5695 (satır içi) → ucli_checks.py:216 `get_mode` |
| W30 | GET | `/api/ucli/checks` | dosya (check kayıt dosyası) + uzak host | hayır | imza (uzak) | T7 | web.py:5712 → ucli_checks.py:53 `load_registry` |
| W31 | GET | `/api/ucli/metrics` | SQLite (ucli_metrics.db, ayrı) + uzak host | hayır | imza (uzak) | T7 | web.py:5722 → ucli_metrics.py:161 `api_get` |
| W32 | GET | `/api/ucli/metrics/sessions` | SQLite (ucli_metrics.db, ayrı) + uzak host | hayır | imza (uzak) | T7 | web.py:5722 → ucli_metrics.py:161 `api_get` |
| W33 | GET | `/api/ucli/compare` | dosya (ucli_usage/*.jsonl günlükleri) + SQLite (ucli_metrics.db) + uzak host | hayır | imza (uzak) | T7 | web.py:5732 → ucli_compare.py:143 `api_get` |
| W34 | GET | `/api/ucli/freshness` | dosya (git/ikili sürüm okuma; alt süreç `git`) | hayır | — | T7 | web.py:5742 → ucli_freshness.py:33 `freshness` |
| W35 | GET | `/api/uzakgoz/freshness` | dosya (git/ikili sürüm okuma) | hayır | — | T7 | web.py:5745 → ucli_freshness.py:65 `uzakgoz_freshness` |
| W36 | GET | `/api/ucli/instructions-check?cwd=` | dosya (proje yönerge dosyaları) | hayır | — | T7 | web.py:5748 → providers/ucli_provider.py:543 `instructions_check` |
| W37 | GET | `/api/io/providers` | bellek (IO_PROVIDERS kaydı) | hayır | — | T7? | web.py:5751 → `_io_providers_meta` web.py:1292 |
| W38 | GET | `/api/io/sessions` | dosya (sağlayıcı oturum dosyaları) | hayır | — | T7? | web.py:5753 → `_io_sessions` web.py:1328 |
| W39 | GET | `/api/io/history` | dosya (sağlayıcı konuşma dosyası) | hayır | — | T7? | web.py:5759 → `_io_history` web.py:1340 |
| W40 | GET | `/api/instances` | SQLite (instances; statedocs DB_READY) + SQLite/dosya (steward rozeti) + /proc; uzak host (host≠local) | hayır | imza (uzak) | T1 | web.py:5766 → `_instances_list` web.py:4325 |
| W41 | GET | `/api/term/output` | tmux (capture-pane 2000 satır + boyut + maskeli-giriş denetimi) + /proc + uzak host | hayır (200 ms yoklama; WS ikizi `/ws/term`) | imza (uzak) | T2 | web.py:5779 → `_term_output` web.py:2664 |
| W42 | GET | `/api/session/graphical` | OS (loginctl/who: masaüstü oturumu durumu) + uzak host | hayır | imza (uzak) | T7? | web.py:5800 → graphical_session.py:65 `status` |
| W43 | GET | `/api/session/facts?names=` | /proc + dosya (sağlayıcı transkripti) + uzak host | hayır | imza (uzak); uzak değnekçi yetenek yoklaması | T1? | web.py:5808 → `_session_facts` web.py:2955 |
| W44 | GET | `/api/term/history` | tmux (scrollback aralığı) + uzak host | hayır | imza (uzak) | T2 | web.py:5817 → `_term_history` web.py:2699 |
| W45 | GET | `/api/term/chat` | dosya (sağlayıcı transkripti jsonl) + /proc + uzak host | hayır (2,5 sn yoklama) | imza (uzak) | T2 | web.py:5836 → `_term_chat` web.py:3010 |
| W46 | GET | `/api/files/list` | dosya (proje dizini) + SQLite (instances; cwd çözümü) + /proc + uzak host | hayır | imza (uzak) | T3 | web.py:5855 → `_files_list` web.py:2514; files.py:87 `list_dir` |
| W47 | GET | `/api/files/read` | dosya + /proc + uzak host | hayır | imza (uzak) | T3 | web.py:5872 → `_files_read` web.py:2524; files.py:397 `read_text` |
| W48 | GET | `/api/files/download` | dosya + uzak host (`proxy_get_raw`) | hayır (tek gövde; büyük dosya `read_bytes`) | imza (uzak, raw) | T3 | web.py:5889 → `_handle_files_download` web.py:5215 |
| W49 | POST | `/q/<id>` | SQLite (steward/ soru belgesi) + dosya (cevap proje TBD'sine yazılır) + uzak host (uzak proje) | hayır | `access_check` / `?k=` (GET ile aynı); form gövdesi 16 KiB (`MAX_FORM_BYTES`); genel `_gate`ten ÖNCE | T10 | web.py:6001 → `_question_page` web.py:5895 → web_steward.py:6330 |
| W50 | POST | `/api/_internal/authz` | bellek (ws_ticket/token) — kimlik yok | hayır | front: yalnız loopback + `X-Cops-Front` gizlisi (`front_mod.trusted_front`); dışarıdan 404 | T9? | web.py:6035 → front.py:68 `internal_authz` |
| W51 | POST | `/api/_internal/ws-ticket/consume` | bellek (`ws_ticket._TICKETS`) | hayır | front (aynı); WS bileti tüketir | T9? | web.py:6037 → front.py:118 `ws_ticket_consume` |
| W52 | POST | `/api/ws-ticket` | bellek (`ws_ticket._TICKETS/_BOUND`, 30 sn TTL) | hayır | bilet: `ws_ticket.issue(principal)` bileti kimliğe bağlar (çok kullanıcıda) | T2 | web.py:6071 → ws_ticket.py:21 `issue` |
| W53 | POST | `/api/files/ticket` | dosya + uzak host + bellek (HMAC anahtarı web.token) | hayır | ext-çerez: yanıt `cops_ext` çerezi verir (çok kullanıcıda yalnız admin); `_gate` gövde okununca kendi içinde | T3 | web.py:6075 → `_files_ticket` web.py:5322 |
| W54 | POST | `/api/files/upload` | dosya (parça parça disk yazımı) + uzak host (`proxy_post_raw` uçtan uca akış) | EVET (ham gövde akışı; keep-alive kapatılır) | imza (uzak, raw); `_gate` gövdesiz (sorgu kaynağı) | T3 | web.py:6078 → `_handle_files_upload` web.py:5380 |
| W55 | POST | `/api/labels` | dosya (labels.json; statedocs DIŞI) | hayır | — (ajan token'ı 403) | T7? | web.py:6087 → labels.py:210 `api_action` |
| W56 | POST | `/api/periodic` | dosya (periodic yapılandırma/durum JSON) | hayır | — (ajan token'ı 403) | T7 | web.py:6107 → periodic.py:1382 `api_action` |
| W57 | POST | `/v1/chat/completions` | tmux (girdi enjekte) + dosya (transkript yoklama) + /proc; çağrı BLOKLAR | kısmen (SSE parçaları ÖNCEDEN hazır tek yazım; gerçek akış yok) | — | T7 | web.py:6182 → `_v1_chat_completion` web.py:4496; `_sse_chunks` web.py:5037 |
| W58 | POST | `/api/agents/start` | dosya (ucli_agents.json) + tmux/süreç (yeni ucli oturumu) + SQLite (instances) | hayır | agent (Bearer ajan token'ı) + spawn + child (`emit_child`: sahiplik üst oturumdan çocuğa) | T7 | web.py:6201 → web_agents.py:190 `handle_post` → :224 `_start`; web_agents.py:273 |
| W59 | POST | `/api/agents/send` | tmux (term input) + dosya (ucli_agents.json) | hayır | agent (Bearer) | T7 | web.py:6201 → web_agents.py:195 |
| W60 | POST | `/api/agents/stop` | kill.py (süreç) + dosya (ucli_agents.json) | hayır | agent (Bearer) | T7 | web.py:6201 → web_agents.py:210 |
| W61 | POST | `/api/orch/start` | SQLite (orchestration/) + tmux (katılımcı oturumlara istem) + uzak host + iş parçacığı | hayır (arka plan koşusu; `/api/orch/run` yoklanır) | — | T7 | web.py:6208 → web_orch.py:764 `http_start` |
| W62 | POST | `/api/orch/cancel` | SQLite (orchestration/) + bellek (koşu iş parçacığı) | hayır | — | T7 | web.py:6211 → web_orch.py:782 `http_cancel` |
| W63 | POST | `/api/orch/draft` | SQLite (orchestration/draft) | hayır | — | T7 | web.py:6214 → web_orch.py:792 `http_draft` |
| W64 | POST | `/api/orch/result` | SQLite (orchestration/runs/<id>) | hayır | — (MCP `cops_result_push` katılımcı bildirimi; `_json` düz, notify yok) | T7 | web.py:6217 → web_orch.py:811 `http_result` |
| W65 | POST | `/api/stop (ho:true)` | bellek (`_HO_STOP_JOBS`) + iş parçacığı → tmux (devir istemi) + kill.py + uzak host | hayır (arka plan işi, `/api/stop/status` yoklanır) | K5 (iş parçacığı sonunda `emit_event`; `bind_principal` taşınır, web.py:2320) + imza (uzak) | T4 | web.py:6243 → `_ho_stop_begin` web.py:2352 → `_ho_stop_run` |
| W66 | POST | `/api/diag/spawn-test` | alt süreç (gnome-terminal --window) | hayır | — | T1 | web.py:6265 → `_diag_spawn_test` web.py:1191 |
| W67 | POST | `/api/diag/restart-gt` | kill.py (gnome-terminal-server süreci) | hayır | — | T1? | web.py:6269 → `_diag_restart_gt` web.py:1225 |
| W68 | POST | `/api/desktop/start` | ayrı süreç (uzakgoz daemon) + dosya (PID/token/port) | hayır | — | T7 | web.py:6273 → remote_desktop.py:281 `start` |
| W69 | POST | `/api/desktop/stop` | ayrı süreç (uzakgoz daemon) + dosya | hayır | — | T7 | web.py:6277 → remote_desktop.py:376 `stop` |
| W70 | POST | `/api/files/validate` | dosya + /proc + uzak host | hayır | imza (uzak) | T3 | web.py:6281 → `_files_validate` web.py:2535 |
| W71 | POST | `/api/files/delete` | dosya (silme) + uzak host | hayır | imza (uzak) | T3 | web.py:6290 → `_files_delete` web.py:2562 |
| W72 | POST | `/api/files/rename` | dosya + uzak host | hayır | imza (uzak) | T3 | web.py:6303 → `_files_rename` web.py:2572 |
| W73 | POST | `/api/files/mkdir` | dosya + uzak host | hayır | imza (uzak) | T3 | web.py:6320 → `_files_mkdir` web.py:2582 |
| W74 | POST | `/api/files/write` | dosya (yazım; `create` bayrağı) + uzak host | hayır | imza (uzak) | T3 | web.py:6334 → `_files_write` web.py:2592 |
| W75 | POST | `/api/vscode/open` | dosya (yol çözümü) + alt süreç (`code`, X11 penceresi) | hayır | — | T3? | web.py:6351 → `_vscode_open` web.py:2622 |
| W76 | POST | `/api/diag/ask` | SQLite (instances) + dosya (roster) + tmux (yeni sohbet oturumu) | hayır | spawn (`_new_chat` → `spawn_session`) | T4? | web.py:6359 → `_diag_ask` web.py:1240 |
| W77 | POST | `/api/io/ask` | alt süreç (tmux'suz CLI tek atım) + dosya (sağlayıcı konuşma dosyası) | hayır (senkron, uzun sürebilir) | — | T7? | web.py:6367 → `_io_ask` web.py:1302 |
| W78 | POST | `/api/layout` | X11 (wmctrl/xdotool pencere yerleşimi) | hayır | — | T7? | web.py:6378 → `_run_layout` web.py:1356 |
| W79 | POST | `/api/settings` | dosya (settings.json) | hayır | — (`_json_notify` → WS yayını) | T7 | web.py:6391 → `_save_settings` web.py:2042; settings.py:304 |
| W80 | POST | `/api/settings/byok` | dosya (settings.json byok sırları) + uzak host (tek alan, yalnız https/loopback) | hayır | imza (uzak); sır gövdesi (`SECRET_BODY_PATHS`) | T7 | web.py:6396 → `_settings_byok` web.py:2070 |
| W81 | POST | `/api/usage` | tmux (cops-usage-* geçici tmux sunucusu veya canlı oturum, `/usage`) + dosya (usage_state.json) + uzak host | hayır (uzun sürebilir; `cached:true` yalnız okur) | imza (uzak) | T7 | web.py:6401 → `usage_refresh` web.py:3773 / `usage_cached_view` web.py:3788 |
| W82 | POST | `/api/context` | tmux (`/context` enjekte, busy/masked elenir) + uzak host | hayır | imza (uzak) | T4 | web.py:6409 → `_context` web.py:3825 |
| W83 | POST | `/api/live-model` | dosya (transkript jsonl kuyruk okuması) + /proc + uzak host | hayır | imza (uzak) | T4 | web.py:6421 → `_live_model` web.py:3889 |
| W84 | POST | `/api/session/lock` | OS (loginctl lock-session) | hayır | — (yalnız insan; ajan token'ı/actor≠human 403; diag.log denetim) | T7? | web.py:6431 → `_session_lock` web.py:5302; graphical_session.py:117 |
| W85 | POST | `/api/session/unlock` | OS (loginctl unlock-session) | hayır | — (aynı; `unlock_disabled` 403) | T7? | web.py:6431 → `_session_lock` web.py:5302 |
| W86 | POST | `/api/session/activate` | OS (grafik oturum öne alma) + uzak host | hayır | imza (uzak) | T7? | web.py:6435 → graphical_session.py:95 `activate` |
| W87 | POST | `/api/live-effort` | dosya (transkript) + /proc + uzak host | hayır | imza (uzak) | T4 | web.py:6444 → `_live_effort` web.py:3915 |
| W88 | POST | `/api/hosts` | SQLite (hosts belgesi; dosya ayna) | hayır | — | T5 | web.py:6453 → hosts.py:308 `save_host` |
| W89 | POST | `/api/hosts/remove` | SQLite (hosts) | hayır | — | T5 | web.py:6464 → hosts.py:409 `remove_host` |
| W90 | POST | `/api/cli/install` | alt süreç (npm install, ≤300 sn) + uzak host | hayır (senkron uzun) | imza (uzak) | T7? | web.py:6468 → cli_install.py:234 `install_cli` |
| W91 | POST | `/api/hosts/test` | uzak host (taze probe) + bellek (poller önbelleği) | hayır | — | T5 | web.py:6477 → web_hosts.py:949 `test_now` |
| W92 | POST | `/api/snapshot/save` | SQLite (snapshots; DB_READY) + /proc + tmux (mirror penceresi taraması) | hayır | — | T3 | web.py:6502 → `_snapshot_save` web.py:4160 |
| W93 | POST | `/api/snapshot/list` | SQLite (snapshots) | hayır | — | T3 | web.py:6506 → `_snapshot_list` web.py:4188 |
| W94 | POST | `/api/ucli/approvals` | dosya (ucli_approval) + iş parçacığı → alt süreç (ucli sürdürme) | hayır (arka plan sürdürme) | uid: `resources_from` özel (koşu→oturum); `_gate` gövdeden | T7 | web.py:6510 → ucli_approval.py:187 `answer`; ucli_client `ucli_resume_approval` |
| W95 | POST | `/api/chat-backup` | alt süreç (systemctl --user timer kur / yedek koştur) | hayır | — | T7? | web.py:6528 → chat_backup.py:81 `install`, :98 `run_now` |
| W96 | POST | `/api/ucli/checks` | dosya (check kaydı, 0600 atomik) + alt süreç (`ucli checks validate`) + uzak host | hayır | imza (uzak); denetim (audit) | T7 | web.py:6535 → ucli_checks.py:159 `replace_checks`, :166 `delete_check` |
| W97 | POST | `/api/ucli/checks-mode` | dosya (oturum mod dosyası + audit.jsonl) + SQLite (instances) + uzak host | hayır | uid (`principal.uid` denetime) + `_client_ip` (front XFF) + imza (uzak) | T7 | web.py:6550 → ucli_checks.py:182 `set_mode` |
| W98 | POST | `/api/ucli/ask` | dosya (<ucli_ask>/<oturum> soru/cevap kanalı) | hayır | — | T7 | web.py:6567 → ucli_ask.py:38 `pending`, :52 `answer` |
| W99 | POST | `/api/snapshot/resume` | SQLite (snapshots) + SQLite (instances) + tmux (oturum aç) + alt süreç (mirror pencereleri) | hayır (toplu başlatma; uzun) | spawn (çoklu `_start`/`spawn_session`); `_json_notify` WS yayını | T3 (T4 bağı) | web.py:6581 → `_snapshot_resume` web.py:4233 (`_start` çağrısı 4297) |
| W100 | POST | `/api/new-chat` | dosya (roster/models) + SQLite (instances) + tmux (yeni oturum) + uzak host | hayır | spawn + K5 (`created`; yanıttaki gerçek ad) + imza (uzak) | T4 | web.py:6593 → `_new_chat` web.py:923 |
| W101 | POST | `/api/register` | dosya (roster.tsv) + SQLite (instances) | hayır | K5 (`created`) + imza (uzak) | T4 | web.py:6609 → `_register_project` web.py:780 |
| W102 | POST | `/api/edit` | dosya (roster.tsv) + SQLite (instances blueprint adı) | hayır | K5 (`renamed`) + imza (uzak) | T4 | web.py:6619 → `_edit_project` web.py:817 |
| W103 | POST | `/api/adopt` | tmux/süreç (yeniden başlatma) + SQLite (instances) + kill.py | hayır | spawn + K5 (`adopted`; yanıttaki `new_name`) + imza (uzak) | T4 | web.py:6630 → `_adopt` web.py:3935 |
| W104 | POST | `/api/term/input` | tmux (send-keys) + bellek (`term_dedup` input_id) + uzak host | hayır | imza (uzak) | T2 | web.py:6653 → `_term_input` web.py:2786; dedup web.py:6646 |
| W105 | POST | `/api/term/key` | tmux (özel tuş) + bellek (`term_dedup`) + uzak host | hayır | imza (uzak) | T2 | web.py:6661 → `_term_key` web.py:2818 |
| W106 | POST | `/api/term/resize` | tmux (resize-window; bağlı istemci varsa reddeder) + uzak host | hayır | imza (uzak) | T2 | web.py:6669 → `_term_resize` web.py:2797 |
| W107 | POST | `/api/term/raw` | tmux (ham bayt) + bellek (`term_dedup`) + uzak host | hayır | imza (uzak) | T2 | web.py:6677 → `_term_raw` web.py:2839 |
| W108 | POST | `/api/term/set-mode` | tmux (Shift+Tab döngüsü, her basıştan sonra pane okunur) + uzak host | hayır | imza (uzak) | T2 | web.py:6685 → `_term_set_mode` web.py:2908 |
| W109 | POST | `/api/term/open-window` | alt süreç (gnome-terminal tmux client) + X11 + uzak host | hayır | imza (uzak); `_json_notify` WS yayını | T2 | web.py:6693 → `_open_window` web.py:3069 |
| W110 | POST | `/api/term/mirror-window` | alt süreç (`cops watch` penceresi) + X11 + /proc; YEREL-only (uzağa yönlenmez) | hayır | — | T2 | web.py:6701 → `_open_mirror_window` web.py:3100 |
| W111 | POST | `/api/instances/forget` | SQLite (instances) | hayır | imza (uzak) | T1 | web.py:6712 → `_instance_forget` web.py:4344 |
| W112 | POST | `/api/start` | tmux/alt süreç (gnome-terminal+tmux, `spawn_session`) + dosya (roster/models) + SQLite (instances) + uzak host | hayır (senkron; uzun olabilir) | spawn (`authz.spawn_env`, `SpawnRefused` → 403 `spawn_refused`) + imza (uzak) | T4 | web.py:6724 → `_start` web.py:2086 (spawn_session 2136) |
| W113 | POST | `/api/stop` | kill.py (SIGTERM→SIGKILL) + tmux + SQLite/dosya (steward `human_stop_with_ho`: devir) + uzak host | hayır | K5 (`closed`) + imza (uzak) | T4 | web.py:6735 → `_stop` web.py:2186; `web_steward.human_stop_with_ho` web_steward.py:7466 |
| W114 | POST | `/api/retire` | kill.py + dosya (roster) + SQLite (instances) + uzak host | hayır | K5 (`retired`) + imza (uzak) | T4 | web.py:6742 → `_retire` web.py:3162 |
| W115 | POST | `/api/close` | kill.py + dosya (roster.tsv `# CLOSED`) + SQLite (instances) + uzak host | hayır | K5 (`closed`) + imza (uzak) | T4 | web.py:6744 → `_close_project` web.py:3193 |
| W116 | POST | `/api/handover` | tmux (devir istemi enjekte, model düşürme) + SQLite/dosya (steward soru notu) + uzak host | hayır | imza (uzak) | T4 | web.py:6746 → `_handover` web.py:3252 |
| W117 | POST | `/api/compact` | tmux (`/compact` enjekte) + uzak host | hayır | imza (uzak) | T4 | web.py:6748 → `_compact` web.py:3349 |
| W118 | POST | `/api/reactivate` | dosya (roster) + SQLite (snapshots/instances) + tmux (`_start`) + uzak host | hayır | spawn + K5 (`reactivated`) + imza (uzak); GET/POST tablosunda ESKİ envanterde yoktu | T4 | web.py:6750 (`else` kolu) → `_reactivate_and_start` web.py:4055 |

## web_steward.py alt yönlendirme (`/api/steward/*`, sınıflanmış, 26 Kas)
Yönlendirme: web.py GET 5642 → `web_steward.http_get` (web_steward.py:8021; `_GET_PATHS` dışı yol `None` = 404); POST 6227 → `http_post` (web_steward.py:8784; `POST_PATHS` 8739; sonuç `_json_notify` ile döner, her istekten sonra `invalidate_summary`). Kimlik seçimi: `?steward=<sid>` ya da gövde `steward` alanı (`_ctx_for` 7929; bilinmeyen kimlik `unknown steward`, `default`a DÜŞMEZ). Kapı kaynağı bu yollarda `Resource(kind="steward")` (`authz.resources_from`), oturum/host değil. Durum sahibi notu: `steward/` önekli belgeler (`projects`, `questions`, `ideas`, `state`, `jobs`, `quota`, `findings`, ...) `statedocs.DB_READY_PREFIXES` gereği canlıda SQLite doğruluk kaynağıdır (dosya ayna, elle düzenleme OKUNMAZ); `log.jsonl`, `daily/`, `workspace/tours/`, `reviews/` düz dosyadır.

### GET (26)
| # | Yöntem | Yol (`/api/steward/` altı) | Durum sahibi | Akış/WS | Enterprise kancası (`_gate` dışı) | İz | Kod yeri |
|---|---|---|---|---|---|---|---|
| SG1 | GET | `list` | bellek (kimlik başına özet önbelleği) + SQLite (steward/ belgeleri) + dosya (settings.json) | hayır | — | T10 | web_steward.py:8027 → `http_list` web_steward.py:5621 |
| SG2 | GET | `services` | SQLite (steward/ servis kaydı) + dosya (iş kayıtları) | hayır | — | T10 | web_steward.py:8029 → `http_services` web_steward.py:8174 |
| SG3 | GET | `quota` | SQLite (steward/quota belgesi) + dosya (settings.json) | hayır | — | T10 | web_steward.py:8031 → `http_quota` web_steward.py:7641 |
| SG4 | GET | `directive/status` | bellek (`_DELIVERIES`) + dosya (teslim kaydı, proje TODO.md) | hayır | — | T10 | web_steward.py:8033 → `http_directive_status` web_steward.py:7121 |
| SG5 | GET | `review/runs` | SQLite (steward/ review geçmişi, tüm reviewer kimlikleri) + dosya (reviews/) | hayır | — | T8 | web_steward.py:8035 → `http_review_runs` web_steward.py:8257 |
| SG6 | GET | `review/state` | SQLite (steward/ review havuzu/geçmiş) + bellek (yuva/koşu) | hayır | — | T8 | web_steward.py:8041 → `http_review_state` web_steward.py:8242; web_review.py `review_state` |
| SG7 | GET | `review/file` | dosya (reviews/<proje>/<mode>/<model>/<ts>.md) | hayır | — | T8 | web_steward.py:8043 → `http_review_file` web_steward.py:8247 |
| SG8 | GET | `review/live` | dosya (canlı .io.jsonl ofseti) + bellek | hayır (ofsetli yoklama) | — | T8 | web_steward.py:8045 → `http_review_live` web_steward.py:8252 |
| SG9 | GET | `review/chat` | dosya (reviews/ .io.jsonl) | hayır | — | T8 | web_steward.py:8047 → `http_review_chat` web_steward.py:8270 |
| SG10 | GET | `review/io` | dosya (.io.jsonl, ofsetli) | hayır (ofsetli yoklama) | — | T8 | web_steward.py:8049 → `http_review_io` web_steward.py:8275 |
| SG11 | GET | `review/findings` | SQLite (steward/ findings.json belgesi) | hayır | — | T8 | web_steward.py:8051 → `http_review_findings` web_steward.py:8280 |
| SG12 | GET | `review/lessons` | dosya (ucli-lessons.md, reviewer çalışma alanı) + SQLite (alıcı kimlik state'leri) | hayır | — | T8 | web_steward.py:8053 → `http_review_lessons` web_steward.py:8285 |
| SG13 | GET | `review/models` | SQLite (steward/ review geçmişi) + settings | hayır | — | T8 | web_steward.py:8055 → `http_review_models` web_steward.py:8485 |
| SG14 | GET | `digests` | dosya (daily/<tarih>.md, workspace/tours/) | hayır | — | T10 | web_steward.py:8057 → `http_digests` web_steward.py:7960 |
| SG15 | GET | `digest/file` | dosya (günlük özet / tur dosyası) | hayır | — | T10 | web_steward.py:8059 → `http_digest_file` web_steward.py:7996 |
| SG16 | GET | `state` | SQLite (steward/ projects, questions, ideas, state) + /proc + bellek (idle_why, recent) + uzak host (önbellek) | hayır (panel `data.steward` WS dilimiyle tetiklenir) | — | T10 | web_steward.py:8061 → `http_state` web_steward.py:5647 |
| SG17 | GET | `projects` | SQLite (steward/projects) + dosya (cards) | hayır | — | T10 | web_steward.py:8063 → `http_projects` web_steward.py:5711 |
| SG18 | GET | `questions` | SQLite (steward/questions) | hayır | — (Rust'ta ZATEN: `cops-local`, salt okunur, `copsd`) | T10 | web_steward.py:8065 → `http_questions` web_steward.py:5716 |
| SG19 | GET | `ideas` | SQLite (steward/ideas) | hayır | — | T10 | web_steward.py:8067 → `http_ideas` web_steward.py:5725 |
| SG20 | GET | `log` | dosya (steward log.jsonl kuyruk okuma) | hayır | — | T10 | web_steward.py:8069 → `http_log` web_steward.py:5887 |
| SG21 | GET | `context` | dosya (proje klasörü, git) + /proc + SQLite (projects) + uzak host (uzak projede `files/read`) | hayır | — | T10 | web_steward.py:8074 → `http_context` web_steward.py:5904 |
| SG22 | GET | `summary` | dosya (daily/<tarih>.md) + dosya (log.jsonl) + SQLite (state/soru/fikir) | hayır | — | T10 | web_steward.py:8076 → `http_summary` web_steward.py:3267 |
| SG23 | GET | `jobs` | SQLite (steward/jobs) + dış servis (varaka HTTP; `kinds`/`refresh`) | hayır | — | T10 | web_steward.py:8078 → `http_jobs` web_steward.py:7892 |
| SG24 | GET | `cards` | dosya/SQLite (steward/cards/*.json; `listdir` ayna) + bellek (`_CARD_LOCK`) | hayır | — | T10 | web_steward.py:8081 → `http_cards` web_steward.py:7765 |
| SG25 | GET | `card` | dosya/SQLite (steward/cards/<ad>.json) | hayır | — | T10 | web_steward.py:8083 → `http_card` web_steward.py:7773 |
| SG26 | GET | `file` | dosya (proje dosyası, güvenli yol) + uzak host (`files/read`) | hayır | — | T10 | web_steward.py:8085 → `http_file` web_steward.py:5950 |

### POST (41)
| # | Yöntem | Yol (`/api/steward/` altı) | Durum sahibi | Akış/WS | Enterprise kancası (`_gate` dışı) | İz | Kod yeri |
|---|---|---|---|---|---|---|---|
| SP1 | POST | `loop-reset` | bellek (döngü koruması) + SQLite (steward/state) | hayır | — (yalnız insan) | T10 | web_steward.py:8740 → `http_loop_reset` web_steward.py:7707 |
| SP2 | POST | `review/pool` | SQLite (steward/ review_pool) | hayır | — | T8 | web_steward.py:8741 → `http_review_pool` web_steward.py:8319 |
| SP3 | POST | `review/where` | SQLite/dosya (review `where` ayarı, `web_review.set_where`) ? | hayır | — (yalnız insan) | T8 | web_steward.py:8742 → `http_review_where` web_steward.py:8332 |
| SP4 | POST | `review/run` | alt süreç (ucli chat / agy / claude -p; ayrık) + dosya (reviews/) + SQLite (history/findings) + uzak host (RemoteReviewDriver) | hayır (arka plan koşusu; `review/live` yoklanır) | register_lens (reviewer merceği kaydı, `review.py:479`; enterprise ekler) | T8 | web_steward.py:8743 → `http_review_run` web_steward.py:8339 |
| SP5 | POST | `review/cancel` | bellek (koşu) + alt süreç | hayır | — | T8 | web_steward.py:8744 → `http_review_cancel` web_steward.py:8352 |
| SP6 | POST | `review/verify` | alt süreç (salt-okunur `claude -p` Sonnet, `self_verify`) veya proje oturumu (tmux) | hayır (arka plan) | — | T8 | web_steward.py:8745 → `http_review_verify` web_steward.py:8393 |
| SP7 | POST | `review/finding` | SQLite (steward/findings) | hayır | — | T8 | web_steward.py:8746 → `http_review_finding` web_steward.py:8475 |
| SP8 | POST | `review/bulk` | SQLite (steward/findings) | hayır | — (yalnız insan) | T8 | web_steward.py:8747 → `http_review_bulk` web_steward.py:8514 |
| SP9 | POST | `review/exclude` | SQLite (steward/ ayar/ review_history) + settings | hayır | — | T8 | web_steward.py:8748 → `http_review_exclude` web_steward.py:8495 |
| SP10 | POST | `review/export` | dosya (proje TODO.md/TOBEDECIDED.md/RTODO.md yazımı, ayrıca git) + uzak host (`files/write`) | hayır | — | T8 | web_steward.py:8749 → `http_review_export` web_steward.py:8529 |
| SP11 | POST | `review/lesson` | dosya (ucli-lessons.md) + SQLite (state) | hayır | — | T8 | web_steward.py:8750 → `http_review_lesson` web_steward.py:8300 |
| SP12 | POST | `service/add` | SQLite (steward/ servis kaydı) | hayır | — (yalnız insan; token dosya yolu) | T10 | web_steward.py:8751 → `http_service_add` web_steward.py:8191 |
| SP13 | POST | `service/rm` | SQLite (steward/ servis kaydı) | hayır | — | T10 | web_steward.py:8752 → `http_service_rm` web_steward.py:8205 |
| SP14 | POST | `job/ack` | SQLite (steward/jobs) | hayır | — | T10 | web_steward.py:8753 → `http_job_ack` web_steward.py:8222 |
| SP15 | POST | `identity/create` | dosya (settings.json stewards + dizin) | hayır | — (yalnız insan; çok kullanıcıda '1 değnekçi/kullanıcı' enterprise tarafında) | T10 | web_steward.py:8754 → `http_identity_create` web_steward.py:8098 |
| SP16 | POST | `identity/remove` | dosya (settings.json) + dosya (steward dizini → `.removed/`) | hayır | — (yalnız insan) | T10 | web_steward.py:8755 → `http_identity_remove` web_steward.py:8121 |
| SP17 | POST | `identity/transfer` | SQLite (steward/ projects, iki kimlik) + /proc | hayır | — | T10 | web_steward.py:8756 → `http_identity_transfer` web_steward.py:8152 |
| SP18 | POST | `project` | SQLite (steward/projects) + dosya (roster/models) + uzak host (host alanı) | hayır | — | T10 | web_steward.py:8757 → `http_project_upsert` web_steward.py:6010 |
| SP19 | POST | `project/remove` | SQLite (steward/projects) | hayır | — (yalnız insan) | T10 | web_steward.py:8758 → `http_project_remove` web_steward.py:6106 |
| SP20 | POST | `register` | dosya (yeni proje klasörü, git init, GOAL.md) + dosya (roster) + SQLite (steward/projects) + uzak host | hayır | — (`_register_project` doğrudan çağrılır; yol `EVENT_PATHS`te olmadığından K5 `created` olayı ÇIKMAZ) | T10 | web_steward.py:8759 → `http_register` web_steward.py:6174 |
| SP21 | POST | `ask` | SQLite (steward/questions) + dış ağ (ntfy bildirimi, `/q/` bağlantısı) | hayır | — | T10 | web_steward.py:8760 → `http_ask` web_steward.py:6281 |
| SP22 | POST | `answer` | SQLite (steward/questions) + dosya (cevap projenin TBD/TODO'suna) + uzak host (uzak proje) + tmux (teslim) | hayır | ans-gate (`extensions.answer_gate`, yalnız beyin cevabında `ask_gate≠off`: `_brain_ask_answer` web_steward.py:6766, kapı enterprise `danis`) | T10 | web_steward.py:8761 → `http_answer` web_steward.py:6835 |
| SP23 | POST | `idea` | SQLite (steward/ideas) | hayır | — | T10 | web_steward.py:8762 → `http_idea` web_steward.py:6884 |
| SP24 | POST | `idea/export` | dosya (proje TODO.md/TBD yazımı) + SQLite (ideas) | hayır | — | T10 | web_steward.py:8763 → `http_idea_export` web_steward.py:5822 |
| SP25 | POST | `note` | SQLite (steward/projects.notes) | hayır | — | T10 | web_steward.py:8764 → `http_note` web_steward.py:6903 |
| SP26 | POST | `directive` | tmux (yerel: `_send_verified` pane okuma/yeniden gönderme) + uzak host (`/api/term/input` exact) + bellek (`_DELIVERIES`) + SQLite (state) | hayır | — | T10 | web_steward.py:8765 → `http_directive` web_steward.py:7288 |
| SP27 | POST | `restart` | tmux/alt süreç (yerel `_start` çağrısı) + uzak host (`/api/start`) + SQLite (state) | hayır | spawn (`_start` → `spawn_session`; `SpawnRefused` web.py do_POST'ta yakalanır) | T10 | web_steward.py:8766 → `http_restart` web_steward.py:7371 |
| SP28 | POST | `stop` | kill.py + tmux (devir) + SQLite (state) + uzak host (`_remote_stop`) | hayır | — | T10 | web_steward.py:8767 → `http_stop` web_steward.py:7414 |
| SP29 | POST | `handover` | tmux (devir istemi) + SQLite (state.ho_pending) + uzak host | hayır | — | T10 | web_steward.py:8768 → `http_handover` web_steward.py:7485 |
| SP30 | POST | `skip` | SQLite (steward/state) | hayır | — | T10 | web_steward.py:8769 → `http_skip` web_steward.py:7509 |
| SP31 | POST | `cards/refresh` | alt süreç (kart üretimi `claude -p`, haiku) + SQLite/dosya (cards) + bellek (`_CARD_LOCK`) | hayır (arka plan) | — | T10 | web_steward.py:8770 → `http_cards_refresh` web_steward.py:7782 |
| SP32 | POST | `job/submit` | dış servis (varaka HTTP) + SQLite (steward/jobs) | hayır | — | T10 | web_steward.py:8771 → `http_job_submit` web_steward.py:7813 |
| SP33 | POST | `brain` | tmux/alt süreç (beyin oturumu aç/kapat: `brain_start/stop`) + dosya (beyin CLAUDE.md) | hayır | spawn (beyin oturumu `spawn_session`) | T10 | web_steward.py:8772 → `http_brain` web_steward.py:7758 |
| SP34 | POST | `config` | dosya (settings.json `steward`/`stewards.<sid>`) | hayır | — (dar alan listesi `UI_CONFIG_INT`) | T10 | web_steward.py:8773 → `http_config` web_steward.py:7573 |
| SP35 | POST | `quota` | dosya (settings.json steward_quota) + SQLite (steward/quota) | hayır | — (yalnız insan) | T10 | web_steward.py:8774 → `http_quota_set` web_steward.py:7656 |
| SP36 | POST | `enable` | dosya (settings.json steward.enabled) | hayır | — | T10 | web_steward.py:8775 → `http_enable` web_steward.py:7729 |
| SP37 | POST | `up` | dosya (settings.json) + dosya (models.tsv `# CLOSED` geri alma) + tmux (beyin) | hayır | spawn (beyin) — yalnız insan | T10 | web_steward.py:8776 → `http_up` web_steward.py:7741 |
| SP38 | POST | `shutdown` | SQLite (steward/state.shutdown) + arka plan iş parçacığı (devir+kapatma zinciri) + tmux/kill.py | hayır (arka plan; `shutdown --status`) | — (beyin reddedilir) | T10 | web_steward.py:8777 → `http_shutdown` web_steward.py:4974 |
| SP39 | POST | `panic` | dosya (steward/PANIC işareti) | hayır | — (yalnız insan) | T10 | web_steward.py:8778 → `http_panic` web_steward.py:7003 |
| SP40 | POST | `tick` | motor turu: SQLite (steward/state) + /proc + tmux + kill.py + uzak host + dış ağ (ntfy) | hayır (senkron tek tur) | spawn (tur içinde oturum açma) | T10 | web_steward.py:8779 → `tick_once` web_steward.py:4595 |
| SP41 | POST | `tour` | alt süreç (beyne uzun tur istemi) + dosya (workspace/tours/) + tmux (beyin oturumu) | hayır | — | T10 | web_steward.py:8780 → `run_tour` web_steward.py:3118 |

## Sınıflama anahtarı (26 Kas, W0-d)
Sütunlar: **Durum sahibi** = uç yanıtını/yan etkisini belirleyen kalıcı ya da canlı durum; birden çoksa hepsi yazıldı (sıra baskın olandan). Değerler: `bellek` (Python süreç belleği: önbellek, bilet, iş tablosu; Rust'ta süreç içi yeniden kurulmalı), `SQLite` (`claudeops.db` docs tablosu ya da ayrı db; `statedocs`), `dosya` (düz dosya: roster.tsv, settings.json, transkript jsonl, proje dosyası), `tmux`, `/proc` (`find_sessions` süreç taraması), `uzak host` (host≠local ise `web_hosts` proxy), `alt süreç`/`kill.py`/`OS`/`X11` (dışarıya çıkan yan etki). **Akış/WS** = WS ya da ham bayt/uzun gövde akışı mı (kısmen = SSE biçimi ama parçalar önceden hazır). **Enterprise kancası** = authz `_gate` DIŞINDA satıra özgü kanca; `—` yalnız `_gate`. **İz** = `rust-sprint-plan.md` T1..T10; `?` = planın listesinde adı geçmeyen uç için en yakın iz tahmini.

Kanca kısaltmaları: `K3` = `authz.filter_status` (yanıt rol süzgeci); `K5` = `authz.emit_event` (`_json_notify` yolu, `EVENT_PATHS`: register, new-chat, close, stop, retire, adopt, edit, reactivate; olay YANITTAN ÖNCE yayılır, web.py:5100); `spawn` = `authz.spawn_env`/`SpawnRefused` (spawn.py:232; kullanıcı başına sağlayıcı dizini, kota, 403 `spawn_refused`); `imza` = giden imzalı kimlik iletimi (`web_hosts._signed_headers`, `authz.outbound_headers`; host≠local satırlarında); `bilet` = `ws_ticket` bilet kimliğe bağlı (K1); `uid` = yanıt/denetim `principal.uid`'ye göre; `agent` = `_agents_caller` (Bearer ajan token'ı, K1 insan ya da ajan); `K10` = UI uzantısı; `front` = copsd gizli + loopback (`front_mod.trusted_front`); `ans-gate` = `extensions.answer_gate`; `register_lens` = reviewer merceği kaydı; `access_check` = `/q/` çok kullanıcı kimlik+eylem kontrolü.

Satır dışı, HER yolu kesen davranışlar (satırlarda ayrıca yazılmadı):
- `extensions.match_route` (enterprise/eklenti `register_route`/`register_api_route`) GET'te 5520, POST'ta 6042'de kimlik kontrolünden ÖNCE çalışır; eşleşen yol Python çekirdek tablosuna hiç inmez (`_ext_dispatch` 5114: `public`, `api` K12, çok kullanıcı admin, `cops_ext` çerezi kolları). Rust yönlendirmede aynı öncelik şart.
- GENEL kimlik+`_gate` kapısından ÖNCE dönen erken yollar: `/assets/*` + `/favicon.svg` (kimliksiz), `/q/*` (GET 5491, POST 6001; kendi yetkisi), `/readfile/*` (bilet), `/api/agents/*` GET (5510; `_agents_caller`), `/api/_internal/*` POST (6014; front gizlisi).
- POST gövde kapısı sırası: `_gate` gövde ayrıştıktan SONRA (6175), yalnız `/api/ws-ticket`, `/api/files/upload`, `/api/labels`, `/api/periodic` gövdesiz kapıdan geçer (6069), `/api/files/ticket` kendi içinde kapılar. Bilinmeyen POST yolu allowlist ile 404 (6124); `/api/reactivate` ve `/api/settings/byok` bu listede, ESKİ envanterde yoktu.
- `_json_notify` (web.py:5090): `ok:true` dönen mutasyonlarda `web_ws.notify_status_changed()` (WS anında yayın). HOST_ROUTED_PATHS (web_hosts.py:65, 32 yol) host≠local ise 6258'de proxy edilir (`proxy_term_action`), yerel dallar çalışmaz; GET tarafı `GET_HOST_ROUTED_PATHS` (web_hosts.py:90, 14 yol).
- Keep-alive kuralı (CLAUDE.md): gövdeyi `rfile`dan doğrudan okuyan uçlar (`/q/` POST, `/api/files/upload`, `/api/files/ticket`, `/api/labels`, `/api/periodic`, `/api/_internal/*`) `_body_pending`/`close_connection` sözleşmesine uymak zorunda.

## Özet (26 Kas)
İz başına uç sayısı (185 satır; `T3 (T4 bağı)` ve `T1?` gibi `?` tahminli satırlar en yakın izde sayıldı, tahminli satır 24). **T6 için HTTP ucu yok** (cops CLI ikilisi, uç tablosunda görünmez). Salt-okuma GET = akış olmayan GET (74 GET − 4 akış: `/ws`, `/ws/term`, `/ws/desktop`, `/api/audio/live.mp3`); "kolay aday" = bunların yalnız dosya/SQLite/bellek okuyanları (tmux, `/proc`, uzak host, alt süreç, dış servis YOK).

| İz | Uç | GET | POST | Salt-okuma GET | Kolay aday (yalnız dosya/SQLite/bellek) | Not |
|---|---|---|---|---|---|---|
| T1 durum | 11 | 8 | 3 | 7 | 4 | `/api/status`, `/ws` burada; `/` ve `/assets` `T1?` |
| T2 terminal | 12 | 4 | 8 | 3 | 0 | hepsi tmux; W9 `/ws/term`, W41 output, W104-W108 yazan uçlar |
| T3 dosya | 17 | 6 | 11 | 5 | 1 | files, snapshot (4 uç), audio, readfile; snapshot/resume spawn eder (T4 bağı) |
| T4 oturum | 17 | 1 | 16 | 1 | 1 | start/stop/retire/close/handover/compact/adopt/register/edit/new-chat/reactivate/context/live-* |
| T5 federasyon | 4 | 1 | 3 | 1 | 1 | `/api/hosts*`; asıl yük `web_hosts` içinde (proxy, poller, imza), uç sayısı küçük |
| T6 CLI | 0 | 0 | 0 | 0 | 0 | HTTP ucu yok |
| T7 periyodik/ayar/ucli/agent/orch/v1/desktop | 51 | 25 | 26 | 24 | 11 | en geniş çanta: ucli 13, agents 6, orch 6, io 4, session (graphical/lock/unlock/activate) 4, desktop 5 (start/stop, ws, 2 js), v1 2, cli 2, chat-backup 2, settings 2, usage, layout, labels, periodic POST, uzakgoz |
| T8 reviewer | 19 | 9 | 10 | 9 | 9 | `/api/steward/review/*`; tamamı SQLite/dosya okuyan GET'ler kolay |
| T9 enterprise/auth | 4 | 2 | 2 | 2 | 2 | `/api/ui/*` (K10) ve `/api/_internal/*` (front); asıl T9 işi enterprise Python, uç tablosu dışı |
| T10 değnekçi | 50 | 18 | 32 | 18 | 14 | `/api/steward/*` (reviewer hariç) + `/q/*`; GET'lerin çoğu SQLite okur |
| **Toplam** | **185** | **74** | **111** | **70** | **43** | |

Dağılımlar (satır sayısı, bir satır birden çok sahibe yazılabildiği için toplam 185'i aşar): dosya 106, SQLite 83, uzak host 65, tmux 40, bellek 28, `/proc` 20, alt süreç 20, kill.py 10. Kanca: `imza` 51 satır (host-routed), `spawn` 11, `K5` 9, `agent` 6, `bilet` 5, `uid` 3, `access_check` 2, `K3` 2, `K10` 2, `front` 2, `ext-çerez` 1, `emit_child` 1, `register_lens` 1, `ans-gate` 1; yalnız `_gate` olan satır 108.

Bulgular/tuzaklar (koddan):
- `/api/steward/questions` (SG18) Rust'ta ZATEN `cops-local` ile yerel cevaplanıyor (salt SQLite okuma): parite koşucusunun ilk referans ucu.
- `/api/steward/register` (SP20) `_register_project`'i doğrudan çağırır; yol `EVENT_PATHS`'te olmadığından K5 `created` olayı ÇIKMAZ (çok kullanıcıda sahiplik belgesi güncellenmez olabilir; `?`, test edilmedi).
- `/api/stop` iki satır (W65 `ho:true` arka plan işi, W113 düz kol); aynı yola iki ayrı sözleşme, Rust'ta tek işleyicide dallanmalı. `exact`+`ho` birlikte serbest, `force`+`ho` 400.
- SSE (`/v1/chat/completions`) gerçek akış DEĞİL: parçalar önceden hazırlanıp tek yazım (web.py:5037); Rust'ta ilk sürümde aynı davranış korunabilir.
- `/api/steward/jobs?refresh=1` (SG23) GET olmasına rağmen varaka'yı yoklar ve iş durumunu yazar (salt okuma sayılmaz; tabloda sayıldı, dikkat).
- Çoğu uzak host akışı `web_hosts` proxy'sinde toplanır: 51 satırda `imza` var; T5 bitmeden T2/T3/T4'ün `host≠local` kolu Rust'ta çalışmaz.

### En riskli 10 uç (neden)
1. **W17 `/api/status` + W8 `/ws` (T1):** her istemcinin ana veri kaynağı; tek yanıt ~40 kaynaktan derlenir (`/proc` taraması, tmux, SQLite, dosya, poller önbellekleri, bellek önbellekleri), K3 rol süzgeci ve WS yayın döngüsü var; soğuk ~4-8 sn / sıcak ~1 sn (web.py:6966 notu). JSON parite yüzeyi en geniş; yanlış süzgeç çok kullanıcıda yetki sızıntısı olur.
2. **W112 `/api/start` (+W100 new-chat, W103 adopt, W118 reactivate, W99 snapshot/resume) (T4):** `spawn_session` (gnome-terminal + tmux), roster/instances yazımı, trust dialog, spawn kancası + `SpawnRefused`, uzak host proxy; yarım kalan spawn yetim süreç/oturum bırakır; canlı filoyu doğrudan etkiler.
3. **W65/W113 `/api/stop` (T4):** `kill.py` semantiği (PID/süreç-ağacıyla öldürme YASAK), arka plan devir işi + `bind_principal` taşıma, `human_stop_with_ho` (sahip kuralı: kapatırken ho), K5 `closed`; yanlış ad eşleşmesi (`exact`, ön ek) yanlış oturumu öldürür.
4. **W104/W105/W107/W108 `/api/term/input|key|raw|set-mode` (T2):** tmux send-keys; `pane_is_masked_input`, `;` ile biten argv, `_exact()`, copy-mode'a sokmama kuralları, `term_dedup` bellek tablosu (çift teslim engeli); yanlış oturuma tuş = veri kaybı/güvenlik.
5. **W9 `/ws/term` + W41 `/api/term/output` (T2):** WS çerçeveleme + yazıcı iş parçacığı, 3 kademe uzak aktarım (REST/WS/gRPC), `interval`/`viewport`/`lite`, `strip_ansi`, 200 ms yoklama maliyeti (perf kuralı `_TERM_OUTPUT_RESOLVE_TTL`).
6. **SP26/SP27/SP28/SP29/SP40 değnekçi `directive|restart|stop|handover|tick` (T10):** canlı filoyu yöneten motor; `_send_verified` pane okuma/yeniden gönderme, devre kesici, `loop_guard`, kimlik başına kilitler, uzak `remote_actions` kapıları; Python'a yeni özellik yok kuralı yüzünden en sona kalır (T10).
7. **W57 `/v1/chat/completions` (T7):** senkron BLOKLAYAN tmux konuşması (girdi enjekte + transkript yoklama), OpenAI hata biçimi (`_v1_error`), uzun istek bir iş parçacığı tutar; tmux+transkript+snapshot birlikte.
8. **W54 `/api/files/upload` (+W48 download, W3 readfile) (T3):** ham gövde akışı, `rfile` doğrudan okuma, keep-alive/`close_connection` sözleşmesi, uçtan uca uzak akış (`proxy_post_raw`), yol güvenliği; istek gövdesi hatası bağlantıyı bozar (CLAUDE.md Keep-alive kuralı).
9. **W50/W51 `/api/_internal/authz|ws-ticket/consume` + W52 `/api/ws-ticket` (T9?/T2):** güvenlik kapısı ve bilet deposu iki süreçte (Python `ws_ticket._TICKETS` + copsd) tutarlı kalmalı; yanlış = ya herkes içeri ya kimse; auth Rust planı (A1-A6b) ile örtüşür.
10. **SP4 `review/run` + SP6 `review/verify` (T8):** ayrık alt süreçler (ucli/agy/`claude -p`), koşu servis restart'ında ölür (self_verify iş parçacığı 900 sn, `recover_self_verify`), `RemoteReviewDriver` uzak oturum açar, dışa aktarımda proje TODO/TBD dosyasına yazar; kısmi hata yönetimi pahalı.

## D3/D4 için ön gözlem (tahmin DEĞİL)
- Terminal/WS yolları (`/ws`, `/ws/term`) D2b-c kapsamında zaten ayrı; geri kalan HTTP uçları sayısı yukarıdaki tabloda.
- `web_steward.py` tek başına web.py'den büyük; D4 tahmini bu dosyanın iç yapısı ayrıca çıkarılınca verilir.
