# `cops-ep-diag`: tanı uçları Rust'ta (15 Ara, rstmux, T1)

`POST /api/diag/spawn-test` (`web._diag_spawn_test`) ve `POST /api/diag/restart-gt` (`web._diag_restart_gt`). rsprov'a göre T1 izi (cops, 15 Ara): GERÇEK terminal açmadan, sahte kapıyla.

## Yapı
- `cops-ep-diag/src/lib.rs`: `do_spawn_test`, `do_restart_gt`, `DiagHook::{spawn_test,restart_gt}`, `DiagGate` sınırı (`run`, `sleep`, `token_hex4`, `find_gnome_terminal_server`, `kill_session`, `diag_log`, `wake`), `gnome_terminal_argv`, `xdotool_argv`.
- YEREL-only (`web_hosts` başlık notu: `diag/*` host-routed DEĞİL): gövdedeki `host` yok sayılır. Python'a bırakılanlar: gövde nesne değil/bozuk, imzalı iletim başlığı. Boş gövde `{}` sayılır.
- `spawn-test`: `ok = window_found && stderr == ""`; `gnome-terminal` yok -> `detail` (tr/en); 6 sn zaman aşımı -> `detail`; ardından 1,5 sn bekleme ve `xdotool search --name <başlık>` (istisna = bulunamadı). Günlük kaydı `spawn_test` (stderr 500 karaktere kesilir). `/ws` uyandırması YOK (Python `_json`).
- `restart-gt`: sunucu yoksa `{"ok": false, "error": ..., "code": "gt_not_found"}` (HTTP 200); varsa `kill_session(pid, grace=5.0)` sonucu `result` olarak aynen yanıta girer, günlük `gt_restart`, ve başarıda `/ws` uyandırması (`_json_notify`). Açık TÜM gnome-terminal pencerelerini kapatır, tmux oturumları etkilenmez.

## Parite
`tests/diag_parity.rs`: Python'un GERÇEK `_diag_spawn_test/_diag_restart_gt` işlevleri (`subprocess.run`, `time.sleep`, `secrets.token_hex`, `_find_gnome_terminal_server`, `kill_session`, `diag_log` yamalı; hiçbir pencere açılmaz, hiçbir süreç öldürülmez) 7 senaryo x tr/en x 2 uç: yanıt bayt bayt + çalıştırılan komut satırları (argv ve zaman aşımı) + bekleme + günlük kayıtları (olay + alanlar) + `kill_session` argümanları SIRAYLA eşit; uyandırma sayısı (yalnız `restart-gt` başarısı). Mutasyon (`ok = found`) testi kırdı, geri alındı.

## BAĞ YOK (copsdev)
1. `DiagGate` üretim uygulaması: `run` = `std::process::Command` + zaman aşımı (stdout/stderr yakalanır), `find_gnome_terminal_server` = bu kullanıcının sürecinde komut satırında `gnome-terminal-server` geçen ilk süreç (uid ÖNCE, başkasının cmdline'ı okunmaz, TBD#365), `kill_session` = YALNIZ kill.py yolu (`web._stop` kuralı: PID/süreç ağacıyla öldürme yasak; kill.py'nin Rust karşılığı ya da panel iç ucu), `diag_log` = `cops-ep-status` tanı günlüğü yazıcısı, `wake` = `/ws` uyandırması.
2. `copsd/src/routes.rs`: durum dizininde `cops_ep_diag::ACTIVATION_FILE` (`front_diag_local`) varsa tek kullanıcıda iki kanca kaydı: `table.post(SPAWN_TEST_PATH, Arc::new(DiagHook::spawn_test(gate.clone())))` ve `RESTART_GT_PATH` için `DiagHook::restart_gt(gate)`. Yetki `cops-auth` tablosunda mevcut. Canlıdan önce `spawn-test`i masaüstü oturumunda elle dene (`DISPLAY` copsd ortamında olmalı); `restart-gt` YIKICIDIR (açık tüm terminal pencerelerini kapatır): canlıda yalnız sahip onayıyla dene.
