# rs/cli (İz T6: Rust `cops` CLI)

**Durum (26 Kas 2026 gece): BİRLEŞTİRMEYE HAZIR** (kod + eşlik tablosu + ders listesi). **py/ değişti** ("Python hatası?"
1-8 Python'da düzeltildi): birleşince web restart + uzak deploy (yuhem, ulak_31) gerekir. Canlıda `cops-rs` kullanılmadan ÖNCE `bin/cops-py` kurulumu gerekir (bkz. Bilinen açıklar); `list`/`ls` `cops-procscan`e bağlandı (27 Kas, aşağıda "`list`").

## Doğrulama (26 Kas gece, "Python hatası?" 1-8 sonrası)

`cargo test -p cops-cli`: birim 68, `argparse_parity` 1, `e2e_bin` 7, `py_parity` 13 = 89 geçti 0 kaldı (birim testlerin son
3'ü eklendikten sonra yalnız `--lib` yeniden koşuldu); `cargo clippy -p cops-cli --all-targets -- -D warnings` ve
`cargo fmt -p cops-cli --check` temiz. Python tam paket (`cd py && python3 -m unittest discover -s tests`) 5716 test OK
(23 atlandı); son test eki (`test_off_falls_back_to_front_listen_when_web_unit_is_missing`) sonrası `test_front*.py` 69 OK.
Testler yalıtık HOME/CLAUDEOPS_DIR ve sahte systemctl ile; canlı birimlere ve `front.secret`e dokunulmadı. Önceki koşu
(`22348088`): `cargo test -p cops-cli` 80, workspace 225.

## Crate (`rust/crates/cops-cli`, ikili `cops-rs`)

| dosya | içerik |
|---|---|
| `src/lib.rs` | yönlendirme: `front`, `list`/`ls`, `self` Rust; gerisi Python'a |
| `src/delegate.rs` | Python CLI'ı bulma (`COPS_PY`, ikilinin ataları, `<durum dizini>/bin/cops-py`), özyineleme koruması, `exec`, çıkış 125 |
| `src/argp.rs`, `src/pyenv.rs` | argparse biçimleri (taklit edilmeyen devredilir), Python yol kuralları |
| `src/front/` | `front status|on|off [--apply]`, TBD#371/4 (a) adres ayrıştırma, (b) yabancı porta vekillik, (c) geri alma; gizli üretimi |
| `src/selfcmd.rs` | `self` |
| `src/list.rs` | `list`/`ls`: tarama ve çıktı `cops-procscan`den; şüpheli taramada devir (`delegate_reason`) |

## İşlevce eşlik tablosu

Taban `22348088`; Python satırları "Python hatası?" 1-8 düzeltmelerinden sonraki koddan (`f2d1fc02` + belge commit'inin
test eki). Python yolları depo köküne, Rust yolları `rust/crates/cops-cli/` altına görelidir (başka crate adıyla
yazılır). Satır numaraları Python'da `ast`, bash'te `grep` ile alındı. Durum: `karşılandı` = Rust karşılığı var ve adı verilen
test sınıyor (bilinçli fark hücrede); `kapsam dışı` = neden ve iz; `EKSİK` = karşılık ya da onu sınayan test yok. Eşlik
koddan okunarak yazıldı; testler bu tablo için yeniden koşulmadı (koşu kaydı "Doğrulama").

### `py/claudeops/front.py`

| Python adı (satır) | Rust karşılığı | Rust testi | durum |
|---|---|---|---|
| `LOOPBACK` (18) | `cops-cli` kullanmıyor; `cops-proxy` `src/front.rs` `LOOPBACK` (docs/rs-gate-eslik.md 1.1) | `cops-proxy`: `trusted_front_needs_secret_loopback_and_exact_header` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `secret_path` (21) | `src/front/secret.rs` `secret_path` | `paths_follow_python_pathlib`, `applied_unit_passes_the_secret_state_dir` | karşılandı |
| `read_secret` (25) | `src/front/secret.rs` `read_secret` (dosya kuralı `cops-proxy` `read_secret_file`) | `env_is_ignored_for_the_file_but_wins_for_reading`, `creates_0600_stable_and_replaces_leaked_or_corrupt`, `parity_front_status_variants` | karşılandı |
| `_file_secret` (33) | `src/front/secret.rs` `file_value` (`cops-proxy` `read_secret_file`) | `env_is_ignored_for_the_file_but_wins_for_reading`, `secret_lock_contract_with_python` | karşılandı |
| `ensure_secret` (45) | `src/front/secret.rs` `ensure_secret_file` (ortam yok sayılır, iki tarafta aynı; fark: kilit süreli, `fsync`) | `creates_0600_stable_and_replaces_leaked_or_corrupt`, `concurrent_threads_agree_on_disk_value`, `lock_wait_is_bounded`, `secret_lock_contract_with_python` | karşılandı |
| `trusted_front` (72) | `cops-cli` kullanmıyor; `cops-proxy` `FrontSecret::trusted` (rs-gate 1.1) | `cops-proxy`: `trusted_front_needs_secret_loopback_and_exact_header` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `internal_authz` (83) | yok (rs-gate 1.1: karar Python'da) | yok | kapsam dışı: iç uç Python'da, T9 |
| `internal_authz._H` (97) | yok | yok | kapsam dışı: `internal_authz` iç yardımcısı, T9 |
| `internal_authz._H.get` (98) | yok | yok | kapsam dışı: `internal_authz` iç yardımcısı, T9 |
| `ws_ticket_consume` (133) | yok (rs-gate 1.1: bilet deposu Python'da) | yok | kapsam dışı: T2 |

### `py/claudeops/commands/front_cmd.py`

| Python adı (satır) | Rust karşılığı | Rust testi | durum |
|---|---|---|---|
| `UNIT_DIR` (30) | `src/front/mod.rs` `Paths.unit_dir` | `paths_follow_python_pathlib` | karşılandı |
| `FRONT_UNIT` (31) | `Paths.front_unit` | `parity_front_status_variants`, `parity_front_on_plans` | karşılandı |
| `WEB_UNIT` (32) | `Paths.web_unit` | `parity_front_on_plans` | karşılandı |
| `DROPIN` (33) | `Paths.dropin` | `parity_front_status_variants`, `parity_front_on_plans` | karşılandı |
| `DEFAULT_BIN` (34) | `Paths.default_bin` | `paths_follow_python_pathlib`, `parity_front_status_variants` (`--bin`siz koşu) | karşılandı |
| `DEFAULT_LISTEN` (35) | `src/front/mod.rs` `DEFAULT_LISTEN` | `default_addresses_match_python_front_cmd` | karşılandı |
| `DEFAULT_INTERNAL` (36) | `src/front/mod.rs` `DEFAULT_INTERNAL` | `default_addresses_match_python_front_cmd` | karşılandı |
| `FRONT_UNIT_TEMPLATE` (38) | `src/front/mod.rs` `FRONT_UNIT_TEMPLATE` | `unit_template_has_no_secret_and_passes_state_dir_quoted` | karşılandı |
| `register` (53) | `src/argp.rs` `parse_front`, `FrontArgs`, `OPTS`; `src/lib.rs` `route` (yardım ve hata Python'a devredilir) | `rust_parse_agrees_with_python_argparse`, `accepted_forms`, `errors_and_help_are_delegated`, `routing`, `parity_delegated_commands_and_argparse_errors` | karşılandı |
| `_sd_quote` (63) | `src/front/mod.rs` `sd_quote` | `unit_template_has_no_secret_and_passes_state_dir_quoted`, `bin_and_dist_with_spaces_are_quoted` | karşılandı |
| `_sd_quote_if_needed` (68) | `src/front/mod.rs` `sd_quote_if_needed` | `bin_and_dist_with_spaces_are_quoted` | karşılandı |
| `_unit_text` (73) | `src/front/mod.rs` `unit_text` | `unit_template_has_no_secret_and_passes_state_dir_quoted`, `bin_and_dist_with_spaces_are_quoted` | karşılandı |
| `web_execstart` (80) | `src/front/mod.rs` `web_execstart` | `execstart_patch` | karşılandı |
| `_EXECSTART_RE` (81) | `execstart_value` (regex yerine satır bölme + boşluk/sekme kırpma + `strip_prefix`, `py_strip`) | `execstart_patch` (ilk satır, `\r`, girinti, `=` çevresi boşluk, yorum), `on_sees_spaced_and_indented_execstart` | karşılandı |
| `with_internal_port` (85) | `src/front/mod.rs` `with_internal_port` | `execstart_patch` | karşılandı |
| `dropin_text` (96) | `src/front/mod.rs` `dropin_text` | `dropin_resets_execstart`, `applied_unit_passes_the_secret_state_dir` | karşılandı |
| `_rdbg` (100) | std `Debug` (`{:?}`) biçimi (hata metinlerinde) | `parity_bad_addresses_are_blockers_on_both_sides`, `parity_control_characters_in_bin_block` | karşılandı |
| `_parse_port` (115) | `src/front/net.rs` `parse_port` | `listen_and_internal_parsing` | karşılandı |
| `_parse_listen` (124) | `src/front/net.rs` `parse_listen` | `listen_and_internal_parsing`, `parity_bad_addresses_are_blockers_on_both_sides` | karşılandı |
| `_parse_internal` (150) | `src/front/net.rs` `parse_internal` | `listen_and_internal_parsing`, `fix_a_bad_internal_addresses_are_blockers_not_crashes`, `parity_bad_addresses_are_blockers_on_both_sides` | karşılandı |
| `_fmt` (158) | std `SocketAddr` `Display` | `fix_c_off_web_not_back_outside_is_rolled_back`, `fix_c_off_port_not_released_stops_before_touching_web` | karşılandı |
| `port_busy` (164) | `src/front/net.rs` `Net::busy` / `RealNet` | `parity_front_status_variants`, `parity_front_on_plans`, `fix_a_status_reports_bad_address_without_crashing` | karşılandı |
| `FRONT_UNIT_NAME` (171) | `src/front/net.rs` `FRONT_UNIT_NAME` | `fake_proc_tree_unit_detection` | karşılandı |
| `WEB_UNIT_NAME` (172) | `src/front/net.rs` `WEB_UNIT_NAME` | `fake_proc_tree_unit_detection` | karşılandı |
| `_PROC` (173) | `RealNet.proc_root` (`src/main.rs` `/proc`) | `fake_proc_tree_unit_detection` | karşılandı |
| `_hex_addr` (176) | `src/front/net.rs` `parse_hex_addr` | `proc_net_hex_addresses` | karşılandı |
| `_canon` (194) | std `IpAddr::to_canonical` (`accepts` içinde) | `proc_net_hex_addresses` | karşılandı |
| `_accepts` (198) | `src/front/net.rs` `accepts` | `proc_net_hex_addresses` | karşılandı |
| `_unit_of` (204) | `src/front/net.rs` `unit_of` | `fake_proc_tree_unit_detection` | karşılandı |
| `_unit_of._path_of` (216) | `unit_of` içindeki `path_of` kapanışı | `fake_proc_tree_unit_detection` | karşılandı |
| `_port_owner` (233) | `src/front/net.rs` `port_owner`, `PortOwner`, `Net::owner` | `real_listener_is_found_with_our_pid`, `fake_proc_tree_unit_detection`, `parity_foreign_internal_port_blocks_on_both_sides` | karşılandı |
| `_is_unit` (292) | `PortOwner::is_unit` | `fake_proc_tree_unit_detection` | karşılandı |
| `_describe` (297) | `PortOwner::describe` | `fix_b_foreign_process_on_internal_port_blocks_even_with_dropin`, `parity_foreign_internal_port_blocks_on_both_sides` | karşılandı |
| `plan_on` (307) | `src/front/mod.rs` `plan_on` (`Plan.steps`, `Plan.blockers`) | `plan_blockers`, `parity_front_on_plans` | karşılandı |
| `_plan_on` (313) | `src/front/mod.rs` `plan_on`, `Plan` (aynı engel sırası ve metni) | `plan_blockers`, `internal_busy_without_dropin_keeps_python_blocker`, `fix_a_bad_listen_is_a_blocker_and_ipv6_listen_is_fine`, `fix_b_foreign_process_on_internal_port_blocks_even_with_dropin`, `relative_bin_is_a_blocker`, `non_executable_bin_is_a_blocker`, `control_characters_in_paths_block`, `unreadable_web_unit_is_a_blocker`, `parity_relative_or_non_executable_bin_is_a_blocker` | karşılandı |
| `_TIMING` (367) | `src/front/mod.rs` `Timing` (`lock` yok: Python kilidi süresiz, sapma) | `fix_c_front_not_listening_is_rolled_back` (testte `fast()`) | karşılandı |
| `_ScError` (370) | `Systemctl::run` `Err` | `unknown_front_state_changes_nothing` | karşılandı |
| `_sc` (374) | `src/front/systemctl.rs` `Systemctl`, `RealSystemctl` | `on_apply_with_failing_systemctl_rolls_back_files`, `parity_apply_rollback_on_systemctl_failure` | karşılandı |
| `_show` (383) | `src/front/systemctl.rs` `show` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `_run_sc` (387) | `src/front/mod.rs` `run_sc` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `_unit_paths` | `src/front/systemctl.rs` `Systemctl::unit_paths`, `parse_unit_paths`, `UnitPaths` | `show_output_is_parsed`, `unit_query_error_blocks_on_but_not_off` | karşılandı |
| `_read_web_unit` (396) | `src/front/mod.rs` `read_web_unit` | `unreadable_web_unit_is_a_blocker`, `on_reads_main_unit_outside_user_dir_and_skips_deleted_dropin` | karşılandı |
| `_snapshot` (410) | `src/front/fsx.rs` `snapshot`, `Prev` | `write_snapshot_restore_roundtrip` | karşılandı |
| `_atomic_write` (424) | `src/front/fsx.rs` `atomic_write` | `write_snapshot_restore_roundtrip`, `failed_write_leaves_no_temp_and_keeps_target` | karşılandı |
| `_restore` (459) | `src/front/fsx.rs` `restore` | `write_snapshot_restore_roundtrip` | karşılandı |
| `_Undo` (475) | `src/front/mod.rs` `Undo` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `_Undo.__init__` (478) | `Undo::new` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `_Undo.file` (482) | `Undo::file` | `fix_c_write_failure_restores_files_without_systemctl` | karşılandı |
| `_Undo.sc` (494) | `Undo::sc` | `fix_c_reapply_failure_restores_previous_unit_and_restarts_old_front` | karşılandı |
| `_Undo.front_stop` (507) | `Undo::front_stop` | `fix_c_on_rollback_keeps_previous_enablement` | karşılandı |
| `_Undo.front_back` (514) | `Undo::front_back` | `fix_c_off_disable_failure_changes_nothing`, `fix_c_off_disable_failure_keeps_stopped_front_stopped` | karşılandı |
| `_Undo.report` (524) | `Undo::report` | `on_apply_with_failing_systemctl_rolls_back_files`, `parity_apply_rollback_on_systemctl_failure` | karşılandı |
| `_wait_for` (534) | `src/front/mod.rs` `wait_for` | `fix_c_front_not_listening_is_rolled_back` | karşılandı |
| `_front_state` (544) | `src/front/mod.rs` `front_state`, `UnitState` | `unknown_front_state_changes_nothing` | karşılandı |
| `_front_listen` (551) | `src/front/mod.rs` `front_listen` | `off_falls_back_to_front_listen_when_web_unit_is_missing` | karşılandı |
| `_WEB_LONG_OPTS` (569) | `src/front/mod.rs` `WEB_LONG_OPTS` | `web_addr_resolves_argparse_abbreviations` | karşılandı |
| `_effective_execstart` (572) | `src/front/mod.rs` `effective_execstart` | `web_addr_last_execstart_wins_and_empty_resets` | karşılandı |
| `regex ^ExecStart=(.*)$` (575) | `effective_execstart` (satır bölme + `strip_prefix`) | `web_addr_last_execstart_wins_and_empty_resets` | karşılandı |
| `_overrides_user_dir`, `_web_dropin_files` | `src/front/mod.rs` `overrides_user_dir`, `web_dropin_files` | `on_blocks_later_outside_dropin`, `on_uses_earlier_outside_dropin_as_base`, `user_dropin_shadows_same_name_outside_but_not_control_dir`, `front_conf_elsewhere_blocks_only_when_it_wins` | karşılandı |
| `_web_dropins` (580) | `src/front/mod.rs` `web_dropins` | `off_follows_overriding_dropins_in_name_order`, `off_falls_back_on_unreadable_dropin`, `off_reads_outside_dropin_address` | karşılandı |
| `_web_addr` (599) | `src/front/mod.rs` `web_addr` | `web_addr_follows_web_unit_flags`, `off_verifies_web_on_its_own_port_when_front_listen_differs` | karşılandı |
| `run` (643) | `src/front/mod.rs` `run`, `status`; `src/main.rs` `run_front` | `parity_front_status_variants`, `fix_a_status_reports_bad_address_without_crashing`, `parity_bad_addresses_are_blockers_on_both_sides` | karşılandı |
| `_on` (664) | `src/front/mod.rs` `on` | `plan_only_changes_nothing`, `applied_unit_passes_the_secret_state_dir`, `fix_b_our_web_on_internal_port_is_a_reapply`, `fix_c_on_rolls_back_at_every_systemctl_step`, `on_restarts_an_already_running_front_so_the_new_unit_applies`, `parity_apply_rollback_on_systemctl_failure`, `parity_on_restarts_running_front_then_rolls_back_unverified` | karşılandı |
| `_on.ok` (729) | `on` içindeki `ok` kapanışı | `fix_c_front_not_listening_is_rolled_back`, `fix_c_on_web_not_on_internal_is_rolled_back` | karşılandı |
| `_off` (766) | `src/front/mod.rs` `off` | `off_success_sequence_matches_python_and_verifies_web`, `off_without_front_unit_ignores_disable_error_like_python`, `fix_c_off_web_restart_failure_returns_to_front`, `parity_apply_rollback_on_systemctl_failure` | karşılandı |
| `_off.freed` (807) | `off` içindeki `wait_for` kapanışı | `fix_c_off_port_not_released_stops_before_touching_web` | karşılandı |
| `_off.full_undo` (817) | `off` içindeki `full_undo` kapanışı | `fix_c_off_web_restart_failure_returns_to_front`, `fix_c_off_web_not_back_outside_is_rolled_back` | karşılandı |

İçe aktarılan sabitler (bu modüllerin adı değil, sayıma girmez): `DIST_DIR` -> `dist_dir` (`dist_dir_resolves_from_python_repo`,
`parity_front_on_plans`); `HOME`, `CLAUDEOPS_DIR` -> `src/pyenv.rs` `Roots` (`roots_follow_paths_py`).

### `py/claudeops/paths.py` (yalnız "Python hatası?" 8 satırı)

| Python adı (satır) | Rust karşılığı | Rust testi | durum |
|---|---|---|---|
| göreli `CLAUDEOPS_DIR` reddi (49) | `src/pyenv.rs` `Roots::check_absolute` (aynı metin; Rust `cops-rs: ` önekli) | `roots_follow_paths_py`, `parity_relative_state_dir_is_refused` | karşılandı |

### `self` (bash `claudeops`; Python'da yok)

| bash adı (satır) | Rust karşılığı | Rust testi | durum |
|---|---|---|---|
| `SESS_DIR` (17) | `src/main.rs` `run_self`: `Roots::claude_dir()/sessions` -> `SelfCfg.sessions_dir` | `parity_self_with_bash_claudeops` (`/tmp/claudeops` yoksa atlanır) | karşılandı |
| `find_self_claude_pid` (55), oturum kimliği dalı | `src/selfcmd.rs` `find_self_pid` (fark: canlı olmayan ya da başka uid'in pid'i atlanır) | `session_id_match_prints_bash_layout`, `stale_dead_pid_record_is_skipped_for_live_one`, `parity_self_with_bash_claudeops` | karşılandı |
| `find_self_claude_pid` (55), ata zinciri dalı | `find_self_pid` (`comm`, `ppid`; `ps` yerine `/proc`, 64 adım) | `ancestor_walk_finds_claude_and_is_bounded`, `parity_self_with_bash_claudeops` | karşılandı |
| `cmd_self` (1875) | `src/selfcmd.rs` `run` (`py_str`, `truthy`; Python dökümü yerine tek satır hata) | `session_id_match_prints_bash_layout`, `ancestor_walk_finds_claude_and_is_bounded`, `missing_field_and_bad_bridge_fail_after_partial_output`, `python_str_and_repr`, `parity_self_with_bash_claudeops` | karşılandı |
| dağıtıcı `self) cmd_self` (2273) | `src/lib.rs` `route` -> `Route::SelfCmd` | `routing` | karşılandı |
| betik girişi (`set -u`, `mkdir -p /tmp/claudeops`, `PATH` eki) | yok | yok | kapsam dışı: `cmd_self`in parçası değil, silinecek bash aracının genel hazırlığı (TBD#12) |

27 Kas: noktalı `*.json` atlanır ve metin `pid` kabul edilir (bash gibi; `parity_self_dot_files_string_pid_and_order`, aynı
test iki dosyada aynı oturum kimliğinde seçilen kaydı da karşılaştırır). Sıralama bash'te yerel ayara, Rust'ta bayt
sırasına göredir. BİLİNEN FARK: bir pid ötekinin ön ekiyse (`en_US`: `123.json` < `12.json`; bayt: tersi) ve iki dosya
aynı oturum kimliğini taşıyorsa farklı kayıt seçilir; test bu pid ilişkisinde karşılaştırmayı atlar.
UTF-8 olmayan `CLAUDEOPS_FRONT_SECRET` iki tarafta da dolu sayılır (`parity_front_status_non_utf8_env_secret_counts_as_set`).

### `list` / `ls`

| Python adı (satır) | Rust karşılığı | Rust testi | durum |
|---|---|---|---|
| `register` (`commands/ls.py` 11) | `src/argp.rs` `parse_list`, `ListArgs` (taklit edilmeyen biçim devredilir) | `rust_list_parse_never_accepts_more_than_python`, `unusual_list_arguments_are_delegated` | karşılandı |
| `run` (`commands/ls.py` 19) | `src/list.rs` `run` + `cops_procscan::list::render` | `list_is_answered_without_python_and_matches_python_bytes` | karşılandı |
| `_s` (`tests/test_ls_json.py` 13) | `cops-procscan` `list.rs` test yardımcısı `sessions` | `json_is_sorted_valid_and_has_no_table` | karşılandı |
| `LsJson` (17) | `cops-procscan` `list.rs` testleri | `json_is_sorted_valid_and_has_no_table`, `table_matches_python_layout` | karşılandı |
| `LsJson.run_ls` (18) | `render` doğrudan çağrılır | `json_is_sorted_valid_and_has_no_table` | karşılandı |
| `LsJson.test_json_is_sorted_valid_and_has_no_table` (27) | aynı | `json_is_sorted_valid_and_has_no_table` | karşılandı |
| `LsJson.test_table_unchanged_without_flag` (34) | aynı | `table_matches_python_layout` | karşılandı |

Devir koşulları (hiçbir çıktı yazılmadan aynı argv Python'a; `list` Rust'ta hiçbir şey yazmaz):

| koşul | neden | test |
|---|---|---|
| `Scan.agy_learned` boş değil (`--base` süzgecinden bağımsız) | Python keşifte `agy_sids`e yazar | `learned_agy_mapping_is_delegated_so_python_records_it` |
| `diag.agy_files_unreadable > 0` | Python `db` kipinde DB'den okur; eşleme belirsiz | `unreadable_agy_mirror_is_delegated` |
| `diag.proc_root_error` | "oturum yok" değil "bilinmiyor" | `unreadable_proc_root_is_delegated_not_reported_empty`, `every_doubt_delegates_and_clean_scan_does_not` |
| `diag.session_files_invalid > 0` | serde `NaN`/`Infinity` okumaz | `invalid_session_file_is_delegated` |
| `db` kipinde `agy_sids`: DB okunamıyor ya da dosya aynası belgeyle aynı değil (`list::agy_mirror_reason`) | doğruluk kaynağı DB; Python okur, gerekirse içe aktarır | `db_backend_answers_only_when_agy_mirror_matches_db` |
| satırın adında, cwd'sinde ya da modelinde U+FFFD | UTF-8 olmayan argv/yol kayıpla okunmuş | `replacement_char_in_row_is_delegated` |
| `Roots::from_env` hatası, göreli `HOME`/`CLAUDEOPS_DIR`, `Config::from_env` `None` | Python kök kuralı farklı | `bad_roots_are_delegated` |

27 Kas doğrulaması: yerel cevap testi uygulamadan önce kırmızıydı (çıkış 125); `delegate_reason`in her koşulu ve
`check_absolute` tek tek geri alınınca ilgili test kırıldı. Canlı filoda (`list --no-cpu`, `--json`; Rust/Python/Rust)
çıktı bayt bayt aynı; CPU ölçümlü `--json` `cpu` satırları dışında aynı. `cargo test -p cops-cli` 101 geçti, clippy temiz.
`tests/list_bin.rs` gerçek `/proc`u tarar (sahte süreçler canlı filoda kısa süre görünür), testleri kendi içinde sıralıdır.

27 Kas (db kipi devri): yeni test uygulamadan önce kırmızıydı ("DB yok" durumunda yerelde cevaplandı). Canlı filoda
(`db` kipi) `list --no-cpu --json` yerelde cevaplandı, Python/Rust/Python çıktısı aynı. `cargo test -p cops-cli` geçti,
clippy temiz. Karşılaştırma sırasında ayna yazılırsa en kötü sonuç gereksiz devirdir.

27 Kas (salt okunur DB, tek CPU beklemesi): `db` kipi denetimi DB'yi salt okunur açar
(`StateDocs::read_only_store`, `Store::open_read_only`); CPU ölçülecekse önce ölçümsüz tarama yapılır, devir belliyse
bekleme olmaz (yalnız ikinci taramada çıkan kuşkuda iki bekleme kalır). Testler uygulamadan önce kırmızıydı:
`doubtful_scan_is_delegated_without_cpu_wait`, `clean_scan_is_measured_and_rechecked`,
`mirror_check_does_not_write_the_database`; ayrıca `read_only_store_reads_wal_and_never_writes`. Canlı filoda
`list --no-cpu --json` Python/Rust/Python bayt bayt aynı; workspace testleri 1012/0, clippy temiz.

### Python testleri: `py/tests/test_front_cmd.py`

| Python adı (satır) | Rust karşılığı / neden | Rust testi | durum |
|---|---|---|---|
| `LIVE` (8) | `src/front/tests.rs` `LIVE` | `execstart_patch` | karşılandı |
| `NEW` (9) | `src/front/tests.rs` `NEW` | `execstart_patch` | karşılandı |
| `T` (12) | `src/front/tests.rs` (modül) | alttaki satırlar | karşılandı |
| `T.test_execstart_patch` (13) | aynı vektörler | `execstart_patch` | karşılandı |
| `T.test_dropin_resets_execstart` (19) | aynı | `dropin_resets_execstart` | karşılandı |
| `T.test_plan_blockers` (23) | aynı iki engel, adım sayısı çıktıdan | `plan_blockers` | karşılandı |
| `T.test_unit_template_has_no_secret` (30) | `unit_text` üzerinden | `unit_template_has_no_secret_and_passes_state_dir_quoted` | karşılandı |
| `T.test_applied_unit_passes_the_secret_state_dir` (35) | uygulama + gizli yeri bir testte, tırnaklı `--state-dir` satırı ötekinde | `applied_unit_passes_the_secret_state_dir`, `unit_template_has_no_secret_and_passes_state_dir_quoted` | karşılandı |

### Python testleri: `py/tests/test_front_internal.py`

| Python adı (satır) | Rust karşılığı / neden | Rust testi | durum |
|---|---|---|---|
| `Secret` (8) | `src/front/secret.rs` testleri | alttaki satırlar | karşılandı |
| `Secret.setUp` (9) | her testte geçici dizin, ortam değeri parametre | `creates_0600_stable_and_replaces_leaked_or_corrupt` | karşılandı |
| `Secret.test_secret_follows_state_dir` (16) | `secret_path` | `paths_follow_python_pathlib`, `applied_unit_passes_the_secret_state_dir` | karşılandı |
| `Secret.test_ensure_creates_0600_and_is_stable` (21) | `ensure_secret_file` | `creates_0600_stable_and_replaces_leaked_or_corrupt` | karşılandı |
| `Secret.test_loose_permissions_are_not_trusted` (28) | `read_secret` | `parity_front_status_variants` (0644 = `gizli: YOK`) | karşılandı |
| `Secret.test_leaked_secret_is_replaced_not_reused` (33) | `ensure_secret_file` | `creates_0600_stable_and_replaces_leaked_or_corrupt`, `secret_lock_contract_with_python` | karşılandı |
| `Secret.test_empty_or_corrupt_file_is_replaced` (41) | aynı üç bozuk içerik | `creates_0600_stable_and_replaces_leaked_or_corrupt` | karşılandı |
| `Secret.test_concurrent_ensure_returns_the_value_on_disk` (50) | 8 iş parçacığı; artık dosya denetimi sıralı testte | `concurrent_threads_agree_on_disk_value`, `creates_0600_stable_and_replaces_leaked_or_corrupt` | karşılandı |
| `Secret.test_concurrent_ensure_returns_the_value_on_disk.go` (56) | iş parçacığı gövdesi | `concurrent_threads_agree_on_disk_value` | karşılandı |
| `Secret.test_non_utf8_file_means_no_secret` (69) | okuma kuralı `cops-proxy`de; `trusted_front` yarısı CLI'da yok | `cops-proxy`: `file_secret_follows_changes_and_fails_closed`; `creates_0600_stable_and_replaces_leaked_or_corrupt` | karşılandı |
| `Secret.test_env_wins_and_missing_is_empty` (76) | `read_secret` | `env_is_ignored_for_the_file_but_wins_for_reading` | karşılandı |
| `Secret.test_trusted_front` (81) | CLI'da yok (rs-gate bölüm 2) | `cops-proxy`: `trusted_front_needs_secret_loopback_and_exact_header` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `Authz` (88) | iç uç | yok | kapsam dışı: T9 |
| `Authz.tearDown` (89) | Python kanca sıfırlaması | yok | kapsam dışı: T9 |
| `Authz.test_legacy_token_via_query_and_bearer` (92) | iç uç (rs-gate: yalnız token kuralı `cops-auth`ta) | `cops-auth`: `query_and_bearer_accept_empty_token_is_closed_non_ascii_rejected` | kapsam dışı: T9 |
| `Authz.test_empty_token_fails_closed` (100) | iç uç (aynı) | `cops-auth`: `query_and_bearer_accept_empty_token_is_closed_non_ascii_rejected` | kapsam dışı: T9 |
| `Authz.test_authenticator_and_authorizer_are_used` (104) | iç uç | `cops-proxy`: `authorization_failures_are_403_and_audited` (yalnız `Gate`) | kapsam dışı: T9 |
| `Authz.test_authenticator_and_authorizer_are_used.auth` (106) | test kancası | yok | kapsam dışı: T9 |
| `Authz.test_resource_steward_reaches_authorizer` (120) | iç uç | yok | kapsam dışı: T9 |
| `Authz.test_ws_ticket_fallback_for_ws_paths` (135) | iç uç | yok | kapsam dışı: T9 |
| `Ticket` (142) | bilet deposu | yok | kapsam dışı: T2 |
| `Ticket.test_consume_once_bound_and_unbound` (143) | bilet deposu | yok | kapsam dışı: T2 |
| `Ticket.test_expired` (153) | bilet deposu | yok | kapsam dışı: T2 |
| `Wiring` (159) | `web.py` kaynak sırası | yok | kapsam dışı: T9 |
| `Wiring.test_internal_branch_guarded_before_auth` (160) | dış engel `cops-proxy`de | `cops-proxy`: `internal_paths_are_never_forwarded` | kapsam dışı: T9 |
| `CspParity` (171) | `cops-proxy` `CSP` sabiti (rs-gate bölüm 2) | yok | kapsam dışı: rs/gate'in parite testi, iz yok |
| `CspParity.test_rust_csp_equals_python_csp` (172) | Python testi Rust sabitini okur | yok | kapsam dışı: rs/gate, iz yok |
| `regex pub const CSP: &str = "([^"]+)"` (176) | `CspParity` içi | yok | kapsam dışı: rs/gate, iz yok |
| `regex "([^"]*)"` (179) | `CspParity` içi | yok | kapsam dışı: rs/gate, iz yok |

### Python testleri: `py/tests/test_front_xff.py`

`trusted_forwarded_ip` (`web.py`) CLI'da kullanılmaz; karşılığı `cops-proxy` `trusted_client_ip` (rs-gate bölüm 2).

| Python adı (satır) | Rust karşılığı / neden | Rust testi | durum |
|---|---|---|---|
| `H` (5) | başlık sahtesi | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `H.get` (6) | başlık sahtesi | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `XFF` (10) | vektör sınıfı | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `XFF.test_no_secret_ignores_header` (11) | aynı vektör | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `XFF.test_wrong_or_missing_secret` (14) | aynı vektör | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `XFF.test_non_loopback_peer_never_trusted` (18) | aynı vektör | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `XFF.test_tunnel_client_ip_only_from_loopback` (21) | aynı vektör | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |
| `XFF.test_route_request_uses_trusted_ip` (30) | eklenti `RouteRequest` | yok | kapsam dışı: eklenti yolları Python'da, T9 |
| `XFF.test_route_request_uses_trusted_ip.Fake` (33) | test sahtesi | yok | kapsam dışı: T9 |
| `XFF.test_route_request_uses_trusted_ip.Fake.path` (34) | test sahtesi | yok | kapsam dışı: T9 |
| `XFF.test_route_request_uses_trusted_ip.Fake.client_address` (34) | test sahtesi | yok | kapsam dışı: T9 |
| `XFF.test_route_request_uses_trusted_ip.Fake._client_ip` (36) | test sahtesi | yok | kapsam dışı: T9 |
| `XFF.test_valid_secret_uses_last_xff` (40) | aynı vektör | `cops-proxy`: `trusted_client_ip_matches_python_test_front_xff` | kapsam dışı: CLI kullanmaz, rs/gate'te |

### Python testleri: `py/tests/test_front_pyfix.py` ("Python hatası?" 1-8)

| Python adı (satır) | Rust karşılığı / neden | Rust testi | durum |
|---|---|---|---|
| `LIVE` (12) | `src/front/tests.rs` `LIVE` | `execstart_patch` | karşılandı |
| `L` (13) | `src/front/tests.rs` `L` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `I` (13) | `src/front/tests.rs` `I` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `REAL_OWNER` (14) | gerçek `net::port_owner` çağrısı | `real_listener_is_found_with_our_pid` | karşılandı |
| `World` (17) | `src/front/tests.rs` `World`, `Fake` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `World.__init__` (20) | `World` `Default` | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `World.busy` (30) | `impl Net for Fake` `busy` | `internal_busy_without_dropin_keeps_python_blocker` | karşılandı |
| `World.owner` (33) | `impl Net for Fake` `owner` | `fix_b_foreign_process_on_internal_port_blocks_even_with_dropin` | karşılandı |
| `World.sc` (36) | `impl Systemctl for Fake` `run` | `unknown_front_state_changes_nothing` | karşılandı |
| `unit` (53) | `src/front/tests.rs` `unit` | `fix_b_our_web_on_internal_port_is_a_reapply` | karşılandı |
| `Env` (57) | `src/front/tests.rs` `Env`, `env` | alttaki satırlar | karşılandı |
| `Env.setUp` (58) | `env`, `fast` | `plan_only_changes_nothing` | karşılandı |
| `Env.run_front` (79) | `Env::run` | `plan_only_changes_nothing` | karşılandı |
| `Env.web_outside` (87) | `Env::web_outside` | `applied_unit_passes_the_secret_state_dir` | karşılandı |
| `Env.front_on` (94) | `Env::front_on` | `fix_b_our_web_on_internal_port_is_a_reapply` | karşılandı |
| `P1Addresses` (108) | (a) testleri | alttaki satırlar | karşılandı |
| `P1Addresses.test_bad_internal_addresses_are_blockers_not_crashes` (111) | aynı vektörler | `fix_a_bad_internal_addresses_are_blockers_not_crashes`, `bad_internal_is_blocked_before_any_side_effect` | karşılandı |
| `P1Addresses.test_bad_listen_is_a_blocker_and_ipv6_listen_is_fine` (120) | aynı | `fix_a_bad_listen_is_a_blocker_and_ipv6_listen_is_fine` | karşılandı |
| `P1Addresses.test_status_reports_bad_address_without_crashing` (130) | aynı | `fix_a_status_reports_bad_address_without_crashing` | karşılandı |
| `P1Addresses.test_parse_rules_match_rust` (136) | aynı vektörler | `listen_and_internal_parsing`, `parity_bad_addresses_are_blockers_on_both_sides` | karşılandı |
| `P2ForeignInternalPort` (152) | (b) testleri | alttaki satırlar | karşılandı |
| `P2ForeignInternalPort.test_foreign_process_on_internal_port_blocks_even_with_dropin` (155) | aynı | `fix_b_foreign_process_on_internal_port_blocks_even_with_dropin`, `parity_foreign_internal_port_blocks_on_both_sides` | karşılandı |
| `P2ForeignInternalPort.test_our_web_on_internal_port_is_a_reapply` (171) | aynı | `fix_b_our_web_on_internal_port_is_a_reapply` | karşılandı |
| `P2ForeignInternalPort.test_real_listener_is_found_with_our_pid` (178) | aynı | `real_listener_is_found_with_our_pid` | karşılandı |
| `P2ForeignInternalPort.test_fake_proc_tree_unit_detection` (189) | aynı sahte `/proc` | `fake_proc_tree_unit_detection` | karşılandı |
| `P5RelativeBin` (222) | ikili engelleri | alttaki satırlar | karşılandı |
| `P5RelativeBin.test_relative_bin_is_a_blocker` (225) | aynı | `relative_bin_is_a_blocker`, `parity_relative_or_non_executable_bin_is_a_blocker` | karşılandı |
| `P5RelativeBin.test_non_executable_bin_is_a_blocker` (236) | aynı | `non_executable_bin_is_a_blocker`, `parity_relative_or_non_executable_bin_is_a_blocker` | karşılandı |
| `P6Quoting` (245) | tırnak ve denetim karakteri | alttaki satırlar | karşılandı |
| `P6Quoting.test_bin_and_dist_with_spaces_are_quoted` (248) | aynı | `bin_and_dist_with_spaces_are_quoted` | karşılandı |
| `P6Quoting.test_applied_unit_with_spaced_bin_has_one_execstart_word` (257) | `unit_text` üzerinden | `bin_and_dist_with_spaces_are_quoted` | karşılandı |
| `P6Quoting.test_control_characters_in_paths_block` (266) | aynı | `control_characters_in_paths_block`, `parity_control_characters_in_bin_block` | karşılandı |
| `P7SecretEnv` (279) | gizli testleri | alttaki satırlar | karşılandı |
| `P7SecretEnv.test_env_does_not_prevent_the_file` (283) | `ensure_secret_file`, `read_secret` | `env_is_ignored_for_the_file_but_wins_for_reading`, `secret_lock_contract_with_python` | karşılandı |
| `P7SecretEnv.test_front_on_writes_the_file_even_with_env` (293) | `on` gizliyi ortamdan bağımsız üretir | `applied_unit_passes_the_secret_state_dir` | karşılandı |
| `P8RelativeStateDir` (300) | kök denetimi | alttaki satırlar | karşılandı |
| `P8RelativeStateDir.PY` (304) | `tests/common` `repo` | `parity_relative_state_dir_is_refused` | karşılandı |
| `P8RelativeStateDir._env` (306) | `Sandbox::cmd` | `parity_relative_state_dir_is_refused` | karşılandı |
| `P8RelativeStateDir.test_relative_state_dir_is_refused_before_anything_is_written` (311) | `Roots::check_absolute` | `roots_follow_paths_py`, `parity_relative_state_dir_is_refused` | karşılandı |
| `P8RelativeStateDir.test_absolute_state_dir_still_works` (325) | `Roots::from_values` | `roots_follow_paths_py` | karşılandı |
| `P3Rollback` (333) | (c) testleri | alttaki satırlar | karşılandı |
| `P3Rollback.test_applied_on_succeeds_and_verifies` (337) | aynı | `applied_unit_passes_the_secret_state_dir` | karşılandı |
| `P3Rollback.test_on_rolls_back_at_every_systemctl_step` (348) | aynı | `fix_c_on_rolls_back_at_every_systemctl_step` | karşılandı |
| `P3Rollback.test_front_not_listening_is_rolled_back` (365) | aynı | `fix_c_front_not_listening_is_rolled_back` | karşılandı |
| `P3Rollback.test_on_web_not_on_internal_is_rolled_back` (377) | aynı | `fix_c_on_web_not_on_internal_is_rolled_back` | karşılandı |
| `P3Rollback.test_reapply_failure_restores_previous_unit_and_restarts_old_front` (386) | aynı | `fix_c_reapply_failure_restores_previous_unit_and_restarts_old_front` | karşılandı |
| `P3Rollback.test_write_failure_restores_files_without_systemctl` (396) | aynı | `fix_c_write_failure_restores_files_without_systemctl` | karşılandı |
| `P3Rollback.test_on_listen_change_failure_restarts_old_front_instead_of_stopping_it` (411) | aynı | `fix_c_on_listen_change_failure_restarts_old_front_instead_of_stopping_it` | karşılandı |
| `P3Rollback.test_on_rollback_keeps_previous_enablement` (423) | aynı | `fix_c_on_rollback_keeps_previous_enablement` | karşılandı |
| `P3Rollback.test_unknown_front_state_changes_nothing` (439) | aynı | `unknown_front_state_changes_nothing` | karşılandı |
| `P3Rollback.test_unreadable_web_unit_is_a_blocker` (452) | aynı | `unreadable_web_unit_is_a_blocker` | karşılandı |
| `P3Rollback.test_off_success_sequence_and_verifies_web` (459) | aynı | `off_success_sequence_matches_python_and_verifies_web` | karşılandı |
| `P3Rollback.test_off_disable_failure_changes_nothing` (468) | aynı | `fix_c_off_disable_failure_changes_nothing`, `parity_apply_rollback_on_systemctl_failure` | karşılandı |
| `P3Rollback.test_off_disable_failure_keeps_stopped_front_stopped` (477) | aynı | `fix_c_off_disable_failure_keeps_stopped_front_stopped` | karşılandı |
| `P3Rollback.test_off_web_restart_failure_returns_to_front` (486) | aynı | `fix_c_off_web_restart_failure_returns_to_front`, `parity_apply_rollback_on_systemctl_failure` | karşılandı |
| `P3Rollback.test_off_web_not_back_outside_is_rolled_back` (497) | aynı | `fix_c_off_web_not_back_outside_is_rolled_back` | karşılandı |
| `P3Rollback.test_off_port_not_released_stops_before_touching_web` (506) | aynı | `fix_c_off_port_not_released_stops_before_touching_web` | karşılandı |
| `P3Rollback.test_off_without_front_unit_ignores_disable_error` (515) | aynı | `off_without_front_unit_ignores_disable_error_like_python` | karşılandı |
| `P3Rollback.test_off_verifies_web_on_its_own_port_when_front_listen_differs` (522) | aynı | `off_verifies_web_on_its_own_port_when_front_listen_differs` | karşılandı |
| `P3Rollback.test_off_falls_back_to_front_listen_when_web_unit_is_missing` (534) | aynı | `off_falls_back_to_front_listen_when_web_unit_is_missing` | karşılandı |
| `P3Rollback.test_web_addr_follows_web_unit_flags` (547) | aynı vektörler | `web_addr_follows_web_unit_flags` | karşılandı |
| `P3Rollback.test_atomic_write_snapshot_restore_roundtrip` (555) | `fsx` testleri | `write_snapshot_restore_roundtrip`, `failed_write_leaves_no_temp_and_keeps_target` | karşılandı |
| `P10WebAddrAbbrevAndDropins` (574) | web adresi: kısaltma ve drop-in | alttaki satırlar | karşılandı |
| `P10WebAddrAbbrevAndDropins.addr` (577) | test içi `a` kapanışı | `web_addr_resolves_argparse_abbreviations` | karşılandı |
| `P10WebAddrAbbrevAndDropins.test_argparse_abbreviations` (581) | aynı | `web_addr_resolves_argparse_abbreviations` | karşılandı |
| `P10WebAddrAbbrevAndDropins.test_option_list_matches_web_parser` (588) | Python seçicisiyle liste eşitliği; Rust listesi aynı sabit | yok | kapsam dışı: argparse yalnız Python'da, Rust sabiti `web_addr_resolves_argparse_abbreviations` ile sınanır |
| `P10WebAddrAbbrevAndDropins.test_last_execstart_wins_and_empty_resets` (597) | aynı | `web_addr_last_execstart_wins_and_empty_resets` | karşılandı |
| `P10WebAddrAbbrevAndDropins.off_with` (601) | `src/front/tests.rs` `off_with_dropins` | `off_follows_overriding_dropins_in_name_order` | karşılandı |
| `P10WebAddrAbbrevAndDropins.test_off_follows_overriding_dropins_in_name_order` (613) | aynı | `off_follows_overriding_dropins_in_name_order` | karşılandı |
| `P10WebAddrAbbrevAndDropins.test_off_ignores_front_dropin_and_falls_back_on_unreadable_dropin` (618) | aynı (`front.conf` yok sayımı: `front_on` onu yazar) | `off_falls_back_on_unreadable_dropin` | karşılandı |
| `P9SlowWebAndSymlinkUnits` (623) | yavaş web açılışı + sembolik bağlı birim | alttaki satırlar | karşılandı |
| `P9SlowWebAndSymlinkUnits.test_slow_web_restart_is_waited_with_web_up` (626) | aynı (`World.slow`, `Env::run_timed`) | `slow_web_restart_is_waited_with_web_up` | karşılandı |
| `P9SlowWebAndSymlinkUnits.test_slow_web_restart_is_waited_with_web_up.slow` (630) | `impl Net for Fake` `owner` (`slow` alanı) | `slow_web_restart_is_waited_with_web_up` | karşılandı |
| `P9SlowWebAndSymlinkUnits._link` (640) | `src/front/tests.rs` `link` | `on_refuses_symlinked_unit_files` | karşılandı |
| `P9SlowWebAndSymlinkUnits.test_on_refuses_symlinked_unit_files` (649) | aynı | `on_refuses_symlinked_unit_files` | karşılandı |
| `P9SlowWebAndSymlinkUnits.test_off_rollback_restores_symlink` (660) | aynı | `off_rollback_restores_symlink` | karşılandı |
| `P4RestartRunningFront` (672) | çalışan ön kapı | alttaki satırlar | karşılandı |
| `P4RestartRunningFront.test_on_restarts_an_already_running_front_so_the_new_unit_applies` (675) | aynı | `on_restarts_an_already_running_front_so_the_new_unit_applies` | karşılandı |
| `P4RestartRunningFront.test_restart_failure_is_rolled_back_with_old_unit` (683) | geri almada eski birimle `restart` | `parity_on_restarts_running_front_then_rolls_back_unverified`, `fix_c_on_listen_change_failure_restarts_old_front_instead_of_stopping_it` | karşılandı |

### Sayım ve denetim

| satır kümesi | toplam | karşılandı | kapsam dışı | EKSİK |
|---|---|---|---|---|
| `ast` öğeleri (`front.py` 10, `front_cmd.py` 65, `test_front_cmd.py` 8, `test_front_internal.py` 29, `test_front_xff.py` 13, `test_front_pyfix.py` 79) | 204 | 166 | 38 | 0 |
| `paths.py` (yalnız değişen satır) | 1 | 1 | 0 | 0 |
| `self` (bash) | 6 | 5 | 1 | 0 |
| `list` (`ls.py` 2, `test_ls_json.py` 5) | 7 | 7 | 0 | 0 |
| **toplam** | **218** | **179** | **39** | **0** |

27 Kas kapı notu düzeltmesinden sonra `front_cmd.py` ve `test_front_pyfix.py` satır numaraları `ast` ile yenilendi, yeni
`P9` satırları eklendi (186 -> 192). Küçük maddelerden sonra 4 `front_cmd.py` ve 8 `P10` satırı eklendi (192 -> 204).

`ast` öğesi = işlev, sınıf, metot, iç içe tanım, modül/sınıf düzeyi atama ve sabit metinli `re.*` çağrısı. Denetim betiği
(oturum scratchpad'inde, repoya girmedi): 186 öğenin her biri ad ve satır numarasıyla kendi dosyasının tablosunda bulundu
(eksik 0, fazla 0); `ls.py` adları ve bash adları tabloda; "Rust testi" sütunundaki her ad `rust/crates` altında `#[test]` /
`#[tokio::test]` olarak bulundu.

## Küçük maddeler (27 Kas)

| madde | davranış | Python testi | Rust testi |
|---|---|---|---|
| `--version` (ders H11) | stderr'e `cops-rs <GIT_SHA>`; stdout ve çıkış kodu Python'unki. SHA `copsd/build.rs` ile | yok (yalnız Rust) | `version_reports_binary_git_sha_without_changing_python_stdout` |
| web adresi: argparse kısaltmaları | `--po`, `--ho=` çözülür; belirsiz (`--p`, `--h`) adres bilinmiyor (ön kapı `--listen`ine düşer) | `P10WebAddrAbbrevAndDropins` | `web_addr_resolves_argparse_abbreviations` |
| web adresi: drop-in'ler | `front.conf` dışındakiler ad sırasıyla; son `ExecStart=` kazanır, boş atama sıfırlar; okunamayan drop-in = adres bilinmiyor | `P10WebAddrAbbrevAndDropins` | `off_follows_overriding_dropins_in_name_order`, `off_falls_back_on_unreadable_dropin`, `web_addr_last_execstart_wins_and_empty_resets` |
| `on` temel komutu | birim + adı `front.conf`tan önce gelen drop-in'lerin geçerli `ExecStart=`ı; sonraki drop-in `ExecStart=` atıyorsa ya da biri okunamıyorsa ENGEL | `P11OnUsesEffectiveExecStart` | `on_builds_front_dropin_from_earlier_dropin_override`, `on_blocks_late_override_empty_execstart_and_unreadable_dropin`, `on_allows_late_dropin_without_execstart` |

## Kapı notu düzeltmeleri (27 Kas, iki tarafta; TBD#396)

| # | hata | Python testi | Rust testi |
|---|---|---|---|
| 9 | `on`: web yeniden başlatılırken de yalnız `front_up` (15 sn) bekleniyordu; yavaş açılış gereksiz geri alma yapardı. Artık `max(front_up, web_up)` | `P9SlowWebAndSymlinkUnits.test_slow_web_restart_is_waited_with_web_up` | `slow_web_restart_is_waited_with_web_up` |
| 10 | sembolik bağlı birim dosyası atomik yazımda düz dosyaya dönüyordu. `on` ENGEL; `off` geri alması bağı bağ olarak kurar | `test_on_refuses_symlinked_unit_files`, `test_off_rollback_restores_symlink` | `on_refuses_symlinked_unit_files`, `off_rollback_restores_symlink` |

## Gözden geçirme düzeltmeleri

| commit | hata | test |
|---|---|---|
| `37b7cd5f` | cgroup v1/hibritte her süreç `user@<uid>.service` sayılıyordu | `fake_proc_tree_unit_detection` |
| `6a66373b` | geri alma önceki birim durumunu port sahibinden okuyordu (`on` eski ön kapıyı kapatabiliyor, `off` durmuş olanı açıyordu) | `fix_c_on_listen_change_failure_restarts_old_front_instead_of_stopping_it`, `fix_c_on_rollback_keeps_previous_enablement`, `fix_c_off_disable_failure_keeps_stopped_front_stopped`, `unknown_front_state_changes_nothing` |
| `6a66373b` | `off` web'i ön kapının `--listen` adresinde bekliyordu | `off_verifies_web_on_its_own_port_when_front_listen_differs`, `web_addr_follows_web_unit_flags` |
| `6a66373b` | `on` web'in iç porta geçtiğini doğrulamıyordu | `fix_c_on_web_not_on_internal_is_rolled_back` |
| `6a66373b` | çalışan ön kapı yeni birimle yeniden başlamıyordu | `on_restarts_an_already_running_front_so_the_new_unit_applies` |
| `6a66373b` | göreli `--bin` birime göreli yazılıyordu; stdout flush hatası yutuluyordu | `relative_bin_is_a_blocker` |
| `81e5bc7f` | `COPS_RS_DEPTH` uzun ömürlü süreçlere sızıp birikiyordu (`<n>:<pid>`) | `depth_counts_only_in_own_lineage`, `leaked_depth_from_other_lineage_is_ignored` |
| `22348088` | gizli kilidi için iki dilli test yoktu; argparse kâhini belgesi | `secret_lock_contract_with_python` |

TBD#371/4: (a) `listen_and_internal_parsing`, `fix_a_*`, `bad_internal_is_blocked_before_any_side_effect`; (b) `fix_b_*`;
(c) `fix_c_*`, `on_apply_with_failing_systemctl_rolls_back_files`.

## Bilinen açıklar

- `cops-rs` ve `bin/cops-py` kurulumu: `scripts/cops-rs-install.sh` (elle koşulur; `service install` çağırmaz).
- `web_addr` yalnız kullanıcı birim dizinindeki drop-in'leri okur (`/etc/systemd/user`, `service.d` genel drop-in'leri değil);
  `front on` ve `off` aynı kaynağı okur; genel dizinlerdeki bir ezme `on`da iç port doğrulamasına takılıp geri alınır.
- py/ değişti (`front_cmd.py`, `front.py`, `paths.py`): birleşince `systemctl --user restart claudeops-web.service` + uzak deploy
  (yuhem, ulak_31; CLAUDE.md "Federasyon"). `paths.py` her süreçte yüklenir: göreli `CLAUDEOPS_DIR` artık açılışta hata.

## Bilinçli sapmalar

"Python hatası?" 1-8 Python'da düzeltildikten sonra kalanlar:

- Gizli: kilit 30 sn ile sınırlı (Python süresiz bekler); dosya + dizin `fsync`; 64 KiB üstü dosya kullanılamaz (okuma kuralı
  `cops-proxy`de).
- Göreli `HOME` Rust'ta açık hata (Python `py/cops`un `cd py/` adımıyla `py/`ye göre çözer; görev kapsamı dışında bırakıldı);
  göreli `--bin` `status`ta çağıranın dizinine göre (Python `py/`ye göre; yalnız "ikili: var/YOK" satırı).
- Hata metinlerinin içindeki işletim sistemi hata metni dile göre farklı (`io::Error` / `OSError`); `{:?}` taklidi (`_rdbg`)
  yazdırılamaz karakteri Unicode kategorisiyle seçer (Rust'ın tablosunun yaklaşığı).
- `self` Rust'ta (karşılığı bash `cmd_self`, Python'da yok); kendi uid'imizde canlı olmayan pid kaydı atlanır.
- `front on` planı Python deposunu bulamazsa 125.

## Python hatası? (sahip sorusu TBD#393; 1-8 Python'da düzeltildi, iki taraf aynı davranır)

Python testleri `py/tests/test_front_pyfix.py`; Rust eşlik testleri `tests/py_parity.rs` (aynı girdiyle iki taraf, aynı
stdout/stderr/çıkış kodu ve systemctl sırası).

| # | hata | fix commit'i | Python testi | Rust eşliği |
|---|---|---|---|---|
| 1 | `front_cmd.py`: `--internal 28765` bozuk birim yazar; sayı olmayan port döküm verir; `[::1]` hata | `b754e820` | `P1Addresses` (4 test) | `parity_bad_addresses_are_blockers_on_both_sides` |
| 2 | drop-in varken yabancı süreç iç portta ise ön kapı ona vekil olur | `ec557213` | `P2ForeignInternalPort` (4 test) | `parity_foreign_internal_port_blocks_on_both_sides` (eski `fix_b_diverges_from_python_on_foreign_internal_port`) |
| 3 | geri alma yok; `off` `disable --now` sonucunu yok sayıyor (ek: atomik yazım, doğrulama, okunamayan web birimi engel) | `f25c78cb` | `P3Rollback` (21 test), `test_front_cmd.T.test_applied_unit_passes_the_secret_state_dir` (sahte port sahibi) | `parity_apply_rollback_on_systemctl_failure` |
| 4 | çalışan ön kapıda yalnız `enable --now`; değişen birim uygulanmaz | `f2d1fc02` | `P4RestartRunningFront` (2 test) | `parity_on_restarts_running_front_then_rolls_back_unverified` |
| 5 | göreli `--bin` birime göreli yazılır, systemd reddeder (ek: çalıştırılamaz ikili engel) | `026b2045` | `P5RelativeBin` (2 test) | `parity_relative_or_non_executable_bin_is_a_blocker` |
| 6 | `bin`/`dist` tırnaksız; boşluklu yol ExecStart'ı böler (ek: denetim karakterli yol engel) | `5a4f67f5` | `P6Quoting` (3 test) | `parity_control_characters_in_bin_block` |
| 7 | `front.py`: `CLAUDEOPS_FRONT_SECRET` doluyken `ensure_secret` dosya üretmez | `9ca1bcb9` | `P7SecretEnv` (2 test) | `secret_lock_contract_with_python` (4. adım) |
| 8 | `paths.py` + `py/cops`: göreli `CLAUDEOPS_DIR` `py/` altına çözülür; artık `paths.py` açık hata (`SystemExit`, hiçbir şey yazılmadan; yalnız ortam değeri, göreli `HOME` dokunulmadı); canlı birimlerde, çalışan süreçlerde ve testlerde göreli değer yok (grep + `/proc/<pid>/environ`) | `3e7eb872` | `P8RelativeStateDir` (2 test) | `parity_relative_state_dir_is_refused`, `roots_follow_paths_py` (Rust metni Python'unkiyle eşitlendi) |
| 9 | bash `claudeops:57-66` (silinecek araç): `self` ölü pid'li bayat kaydı seçebilir | düzeltilmedi (TBD#12) | yok | yok |

Commit sırası 1, 2, 5, 6, 7, 8, 3, 4 (3'ün doğrulaması 2'nin port sahibi taramasını kullanır). Her testin önceki kodda
kırıldığı denendi (1, 4, 5, 6, 7, 8: davranış farkı; 2, 3: yeni yardımcılar yokken test modülü/`setUp` kırılır; 2'nin davranış
farkı eski `fix_b_diverges_*` testinin "Python 0 döner" iddiasıyla belgeli). Rust ürün kodunda yalnız `Roots::check_absolute`
metni değişti (Python artık çözmüyor); gerisi belge yorumu ve test.

## Ders listesi (bölüm 3) karşılığı

| madde | karşılık |
|---|---|
| 1 (H7) | cgroup ile tam birim adı: `fake_proc_tree_unit_detection`, `real_listener_is_found_with_our_pid`; `state_dir_link_and_self_loop_is_refused` |
| 2 (H2) | `write_snapshot_restore_roundtrip`, `failed_write_leaves_no_temp_and_keeps_target`, `concurrent_threads_agree_on_disk_value`, `secret_lock_contract_with_python` |
| 3 (H9/H10/H13) | `unknown_front_state_changes_nothing`; okunamayan dinleyici "bizim değil" (`fix_b_*`) |
| 4 (H9) | `fix_c_front_not_listening_is_rolled_back`, `fix_c_on_web_not_on_internal_is_rolled_back`, `fix_c_off_web_not_back_outside_is_rolled_back` |
| 5 | kalan `let _` yalnız geçici dosya temizliği; `unwrap/expect/panic` crate düzeyinde `deny` |
| 6 (H3) | önbellek yok, her çağrıda okunur |
| 7 (H8) | `lock_wait_is_bounded`; `wait_for` süreli, ata zinciri 64 adım |
| 8 (H4) | sahte systemctl ile sabit çıkış kodları |
| 9 (H1) | `exec`/`status()` bekler; uzun ömürlü süreç yok |
| 10 (H5) | adres ayrıştırma testleri, `depth_guard_and_argv_are_exact` |
| 11, 12 (H6/H14) | `rust_parse_agrees_with_python_argparse`, `parity_*`, `paths_follow_python_pathlib` |
| 13 (H12) | gizli yazdırılmaz; `unit_template_has_no_secret_and_passes_state_dir_quoted` |
| 14 (H17) | `control_characters_in_paths_block`, `relative_bin_is_a_blocker` |
| 15, 16, 18 | vekil/WS, route tablosu, uzak host yok: uygulanamaz |
| 17 (H16) | e2e `Sandbox` (`env_clear`, geçici HOME/CLAUDEOPS_DIR, sahte systemctl) |
| 19 (H11) | `--version` stderr'de GIT_SHA: `version_reports_binary_git_sha_without_changing_python_stdout` |
| 20 (H21) | `plan_only_changes_nothing`, `parity_front_on_plans` |

`rust/Cargo.lock` commit'siz (izin verilen yollar dışında; `cargo build` yeniden üretir).

## CLI-1 (dalga 3, rs/proc; plan `docs/rust-cli-inventory.md`)

Salt okur komutlar `Route::Simple` ile Rust'a geçer; Rust "kesin" bilmediği her durumda `delegate` (Python aynı argv ile kendi kararını verir).

| Python | Rust | test | durum |
|---|---|---|---|
| `commands/config.py` + `config.validate_config` | `src/config_cmd.rs` | birim 3, `cli1_parity::parity_config` (yok/geçerli/6 bozuk biçim/`-h`) | karşılandı: yalnız `not_found` ve geçerli JSON Rust'ta; bozuk/okunamayan Python'a (serde_json Python'dan SIKI, JSONDecodeError metni Python'un) |
| `commands/usage.py` varsayılan kip | `src/usage_cmd.rs` (`cops_procscan::usage`) | birim 4, `usage_bin` (Python ile bayt eşitliği: tablo, `--json`, `--top`, alt ajan, bozuk satır, transkripti olmayan oturum) | karşılandı; `--day`/`--account`, tanınmayan argüman, claude oturumunda sid yok, `--json`da birden çok model ailesi Python'a devredilir |
| `commands/cache.py` + `cache_report.py` | `src/cache_cmd.rs` | birim 3, `cli1_parity::parity_cache` (10 argüman biçimi, geçiş/soğuk/alt ajan/sentetik/yinelenen yanıt, NaN ve tanınmayan argüman devri) | karşılandı; zaman damgası yalnız `YYYY-MM-DDTHH:MM:SS[.fff[fff]]Z`, aksi (ve NaN/vekil, dizgi olmayan model/requestId, UTF-8 olmayan ad) Python'a |
| `commands/ucli_cost_cmd.py` + `ucli_cost.rate_by_session`/`per_session_usd` | `src/ucli_cost_cmd.rs` (fiyat/satır `cops-review-core::report::usage_cost_usd`) | birim 2, `cli1_parity::parity_ucli_cost` (iki dizin, aynı ad toplanır, eski mtime, `--window` 0/1.5/10, `--json`/`--by-session`, boş sözlükte JSON `0`, durum dizini = ortak dizin, dizin yok, bozuk satır devri) | karşılandı; bozuk/atlanan kayıt görülürse (Python bunu `diag.log`a yazar) komut Python'a devredilir; `--window` yalnız düz ondalık (`=`, kısaltma, negatif, üstel devir); ortak ya da durum dizini yoksa devir |
| `commands/routing.py` `show` | `src/routing_cmd.rs` | birim 2, `cli1_parity::parity_routing_show` (21 `settings.json` biçimi: yok/boş/override/yalnız boşluk/`\r\n`/ters sırayla anahtar/BOM/NaN/vekil, dizin, yanlış tür) | karşılandı; `sync` Python'da; bozuk/nesne olmayan/okunamayan `settings.json`, metin olmayan değer, 4000+ basamaklı sayı, UTF-8 olmayan paketlenmiş dosya devir. Paketlenmiş yol = başlatıcının gerçek yolu `/claudeops/data/routing.md` |
| `commands/db_cmd.py` `status`/`export` | `src/db_cmd.rs` (`cops_state::Store::open_read_only`, `fsutil::atomic_write_json`) | birim 2, `cli1_parity::parity_db_status_export` (Python'la tohumlanmış DB; durum çıktısı bayt eşit, dışa aktarım dosyası `exported` dışında bayt eşit + 0600, varsayılan yol, göreli `--out`, `CLAUDEOPS_DB_URL`) | karşılandı; DB yok/şema != 2 (Python oluşturur/göç eder), `--drift`, `import`, `migrate-to-pg`, `materialize`, göreli `--out`, dolu `CLAUDEOPS_DB_URL`, sıra dışı tsv adı devir |
| `commands/stuck.py` + `stuck.find_stuck` (yalnız listeleme) | `src/stuck_cmd.rs` (`cops-procscan` tarama/`open_files`, `cops-providers` `session_waiting`/`own_conversation`/`screen_busy`/`last_message_role`, `cops-tmux` yalnız `capture-pane`) | birim 3, `tests/stuck.rs` 10 (sahte `/proc` + sahte `tmux`; Python tarafı `tests/py_stuck_oracle.py`: aynı sahte ağaçta bayt eşitliği ve çıkış kodu; hiçbir dosya yazılmaz; `--recover` argv aynen Python'a) | karşılandı; `--recover`, `--dry-run`, `--display`, `--grace`, yardım, tanınmayan biçim, `list` ile aynı kuşkulu tarama ve kayıplı sid devredilir; `ucli_state_dir` ayarı `settings.json` dosyasından okunur (db kipinde ayna) |

## CLI-4 (`memory-backup`; plan `docs/rust-cli-inventory.md` §3 madde 4)

| Python | Rust | test | durum |
|---|---|---|---|
| `commands/memory_backup.py` `run` (-prv kipi) + `run_prv` + `render_prv` + `public_marks` | `src/memory_backup_cmd.rs` (çekirdek `cops-periodic::memory_prv`: `run_prv`, `render_prv`, `Ctx`, `RealSys`, `marks_from_json`; yönlendirme `Simple::MemoryBackup`) | birim 2 (`accepted_forms`, `everything_else_is_delegated`) + `lib.rs` `routing`; `tests/memory_backup.rs` 6: Python ile aynı sahte dünya (geçici HOME/CLAUDEOPS_DIR/projeler, `roster.tsv`, yerel bare uzaklar, PATH'te sahte `gh`/`glab`/`git` yönlendirici, `GIT_CONFIG_GLOBAL=/dev/null`, sabit tarih): plan çıktısı ve çıkış kodu bayt eşit (varsayılan, `--dry-run`, `--only`, `--only=`, boş `--only`, gh sorgusu başarısız, görünürlük private, `--apply --dry-run` iki sıra), `--apply` sonrası proje ağacı/exclude/`-prv` gitdir log + uzak ağaç ve HASH eşit, ikinci `--apply` "değişiklik yok", bozuk ayar devri, Rust kipleri Python'suz koşar (`COPS_PY` geçersiz) | karşılandı |

- Rust: varsayılan plan, `--dry-run`, `--apply` (`--dry-run` ile birlikteyse dry-run kazanır), `--only AD,AD` / `--only=AD,AD` (yalnız TAM yazılmış seçenek adı; son değer kazanır). Çıktı = `render_prv` + `\n`, çıkış 1 (HATA sayısı > 0) / 0.
- `--apply` önce yan etkisiz plan turu koşar: `memory_prv` `Unsupported` verirse hiçbir şey yazılmadan Python'a devredilir.
- Python'a devir (argv aynen): `--mark-public`, `--unmark-public` (ayar yazar), `--legacy-repo`, `-h/--help`, kısaltılmış seçenek (`--app`, `--dry`, `--o`), konumsal/tanınmayan her biçim, `--only` eksik/`-` ile başlayan/kontrol karakterli değer, `settings.json` okunamayan/bozuk/tanınmayan `memory_prv_public` (kayan nokta, liste), `memory_prv`nin `Unsupported` döndürdüğü her durum (okunamayan roster/kaynak, UTF-8 olmayan roster).

### CLI-4 devam: `cleanup-backups` (yalnız salt okunur dry-run)

| Python | Rust | test | durum |
|---|---|---|---|
| `commands/cleanup_backups.py` `plan` + `_is_live` + `run` (dry-run) | `src/cleanup_backups_cmd.rs` (`Simple::CleanupBackups`; Rust hiçbir şey yazmaz/silmez) | birim 2 (`accepted_forms`, `everything_else_is_delegated`) + `lib.rs` `routing`; `tests/cleanup_backups.rs` 5: sahte `backups/` (eski/yeni girdi, `chat-mirror`/`.sh`/`.py`, `.tar.gz`, sembolik/bozuk bağ, derin ağaçta yeni dosya, 20000 (canlı değil) ve 20001 (canlı) dosyalı ağaç, eşit mtime, keep 0/1/2/5/1000/-3/007/son değer kazanır, backups yok/boş/dizin değil) Python ile stdout+stderr+çıkış kodu bayt eşit, Rust koşusu ağacı değiştirmez, `--apply` Python'a gider, dry-run Python'suz koşar | karşılandı |

- Rust: `cleanup-backups [--keep N | --keep=N]` (N = isteğe bağlı `-` + en çok 9 ASCII rakam; son değer kazanır). Çıktı: başlık, `[dry-run] <ad>` satırları, "uygulamak için --apply"; çıkış 0.
- Python'a devir (argv aynen): `--apply` (arşivler + siler; KASITLI taşınmaz), `-h/--help`, kısaltılmış seçenek (`--ap`, `--kee`), `--keep` değeri bu biçim dışı (`+5`, ` 5`, `5_0`, unicode rakam, ondalık, 10+ hane), eksik değer, tanınmayan her argüman, UTF-8 olmayan dosya adı, listeleme ortasında okuma hatası.
- Dikkat: gerçek ağ/`gh`/`glab` kullanır (Python gibi); `cops-rs` canlıya kurulmaz, `cops` yerine konmaz. `cops-cli` `periodic_cmd.rs`: `ExecError::Unsupported` kolu eklendi (derleme düzeltmesi).

### CLI-2/label (yalnız salt okunur kipler)

| Python | Rust | test | durum |
|---|---|---|---|
| `commands/label_cmd.py` `run` (okuma kolları) + `labels.py` `_read_raw`/`definitions`/`assignments`/`labels_of`/`find`/`key_for`/`valid_name`/`SYSTEM` | `src/label_cmd.rs` (`Simple::Label`; Rust hiçbir şey yazmaz) | birim 4 (`accepted_forms`, `everything_else_is_delegated`, `key_for_matches_regex`, `names_and_colors`) + 1 (`json_edge_cases`) + `lib.rs` `routing`; `tests/label.rs` 7: sahte `labels.json` varyantları (yok, boş, bozuk, nesne olmayan kök, yanlış tür, geçersiz ad/renk, sistem etiketi `defs`te, boş liste, Türkçe/emoji desc, 200+ karakter desc, 24+ etiket, CRLF) Python ile stdout+stderr+çıkış kodu bayt eşit, dosya değişmez; devredilen JSON bozuklukları ve kullanım hataları Python ile eşit; yazma kipleri Python'suz çalıştırılınca devir hatası verir ve dosya değişmez | karşılandı |

- Rust: `label`, `label NAME` (`key_for`; yoksa "(etiket yok)"), `label --find ETİKET` (yoksa "(etiket yok: X)", çıkış 1), `label defs`.
- Python'a devir (argv aynen): `NAME +x -y`, `defs add`, `defs rm`, kullanım hataları, `-h/--help`, `-` ile başlayan/boş/ASCII dışı/denetim karakterli ad, `--find=`, kısaltmalar, fazladan argüman; `labels.json` UTF-8 olmayan, BOM'lu, NaN/Infinity, derinliği >100, yinelenen anahtarlı, yalnız-vekil kaçışlı, >1000 karakterli sayılı, `desc`i dize/null/yok dışı, okunamayan (dizin vb.). Dosya yok ya da kesin geçersiz JSON/nesne olmayan kök = boş depo (Python gibi).

### CLI-2/steward dilim A (yalnız salt okunur: `questions`, `ideas`, `log`, `persona`, `dry-report`)

| Python | Rust | test | durum |
|---|---|---|---|
| `commands/steward.py` `cmd_questions`/`cmd_ideas`/`cmd_log`/`cmd_persona`/`cmd_dry_report` + `steward.py` `load_questions`/`load_ideas`/`tail_log`/`dry_report`/`persona_text` | `src/steward_cmd.rs` (`Simple::Steward`; okuyucular `cops-ep-steward` `lists`/`log`/`store`, metin `cops-steward-core` `report`/`prompts`; Rust hiçbir şey yazmaz) | birim 4 (`accepted_forms`, `everything_else_is_delegated`, `ago_units`, `padding_counts_code_points`) + `lib.rs` `routing`; `tests/steward_read.rs` 14: yok/boş/normal/çok kayıt/Türkçe-emoji/bozuk-BOM-UTF-8 olmayan-NaN-büyük sayı-vekil-tür uyuşmazlığı belgeleri, dosya/dual/db kipi (db'de dosya farklı/bozuk/yok), `-n` ve `--hours` biçimleri, TZ (Istanbul/UTC/New_York/Kolkata), `lang` en/fr, persona override/paketli, `COPS_STEWARD`, `-s`, yazan alt komutlar: Python ile stdout+stderr+çıkış kodu bayt eşit, durum dizini değişmez, Python'suz koşuda Rust işledi ya da 125 ile devretti | karşılandı |

- Rust: `steward questions [--all]`, `ideas [--all]`, `log [-n N]` (N 1..=500), `persona`, `dry-report [--hours H]` (H `rakam{1,6}[.rakam{1,6}]`); yalnız `default` kimliği. `persona` paketli `data/steward.md`yi yalnız override boşken, `routing show` gibi `COPS_PY` ağacından çözer (çözülemezse devir).
- Python'a devir (argv aynen): `-s/--steward` (çoklu değnekçi), `-h/--help`, kısaltmalar (`--al`, `--hour`), `-n` değeri 1..=500 dışı ya da ASCII rakam dışı (`0`, `-3`, `+3`, `5_0`, `٣`), `--hours` değeri bu biçim dışı (`1e3`, `.5`, `5.`, `--hours=5`), öteki alt komutlar (yazanlar dahil: answer, ask, idea, directive...; `summary`, `status`, `projects`, `cards`, `list` dilim A dışı), `COPS_STEWARD` ya da `CLAUDEOPS_DB_URL` dolu, `settings.json` okunamayan/UTF-8 olmayan/BOM'lu/bozuk/nesne olmayan/vekilli, durum belgesi bozuk (BOM, UTF-8 değil, NaN/Infinity, `i64` dışı sayı, vekil, zorunlu alanı eksik kayıt, açılamayan DB, dual kipte bozuk ayna), alan türü Python biçimlemesinden farklı çıkabilecek kayıt (kimlik/metin/durum dize değil, `created_at` dize/bool/1e12 üstü, `options` dize/sözlük/dize olmayan öğe, `answer`/`reason` dize olmayan doğru-benzeri, `ts`/`event` dize değil ya da `event` yok), `log.jsonl` içinde JSON olmayan satır (Rust ayrıştıramazsa karar Python'un; geçersiz UTF-8 satır Rust'ta da atlanır), 64 MiB üstü günlük, `steward_persona_text` metin olmayan doğru-benzeri, paketli persona UTF-8 değil.
- Bilinçli sapma yok; `_ago` gerçek saatle (test sabitleri birim sınırından uzak). Dikkat: `cops-cli` artık `cops-steward-core`a bağlı: serde_json `preserve_order` `cargo build -p copsd -p cops-cli` gibi BİRLEŞİK derlemede copsd'ye yayılır (docs/rs-b0.md R1; `--workspace` derlemesinde zaten var); canlı copsd'yi ayrı derleyin. `cops-rs` canlıya kurulmaz, `cops` yerine konmaz.
- Eksik: `steward brain|summary|exclude-check|status` (dilim E; `list|projects|cards|quota status` dilim B'de), `-s SID` çoklu değnekçi (kimlik doğrulaması `settings.json` `steward_ids` + `resolve_sid` metinleri Rust'ta taşınmadı).

### CLI-2/steward dilim B (yalnız salt okunur: `list`, `projects [--phase X]`, `cards [NAME]`, `quota status`)

| Python | Rust | test | durum |
|---|---|---|---|
| `commands/steward.py` `cmd_list`/`cmd_projects`/`cmd_cards`/`cmd_quota` (status kolu) + `steward.py` `load_projects`/`load_cards`/`load_card`/`ownership_index`/`card_one_liner`/`card_lines` + `settings.py` `steward_ids`/`steward_config` | `src/steward_cmd_b.rs` (`steward_cmd::parse`/`run` üzerinden; `run` artık `(metin, çıkış kodu)` döner; Rust hiçbir şey yazmaz, alt süreç başlatmaz; `projects.json` okuyucusu bu dosyada, Python normalizasyonu birebir) | `tests/steward_list.rs` 13 + `steward_cmd.rs` birim: yok/boş/kök liste, çok proje (geçersiz faz/ad, `only_task` türleri, uzak host, Türkçe, uzun hedef), faz süzgeci, kartlı/kartsız, kart dizini (geçersiz ad, nesne olmayan, boş, stale/ham, 90+ karakter), `cards NAME` (JSON `indent=2`, kaçışlar, iç içe, kartsız = çıkış 1), çok kimlik + sahiplik çakışması (diskte kimlik, reviewer, `services.json`), `quota status` (ayar yok/boş/dolu, belge yok/null/eksik alan/uç değerler, TZ Istanbul/UTC/New_York/Kolkata), dosya/dual/db/bilinmeyen kip (db'de dosya farklı/bozuk/yok), tuhaf türler ve bozuk belgeler Python'a, Python'suz koşu; stdout+stderr+çıkış kodu Python ile bayt eşit, durum dizini değişmez | karşılandı |

- Rust: `steward list`, `projects`, `projects --phase {idea|planning|planned|paused|done}`, `cards`, `cards NAME` (NAME `valid_name`), `quota status`. Yalnız `default` kimliği (`-s` yok); `list` tüm kimlikleri gösterir.
- Python'a devir (argv aynen): `-s/--steward`, `COPS_STEWARD`/`CLAUDEOPS_DB_URL` dolu, `-h`, kısaltmalar (`proj`, `--ph`), `--phase=X`, geçersiz faz, ek argüman (`list x`, `quota status x`, `quota status --confirm`), `cards --refresh` (API yazar), `cards` geçersiz ad (`../a`, büyük harf), `quota` argümansız/`check`/`mode`/`limit`/`shutdown`/`final`/`poll`/`day`/`budget` (süreç koşar ya da ayar yazar), `settings.json` okunamayan/bozuk, bozuk/BOM/UTF-8 olmayan/NaN/`i64` dışı/vekilli belge (Python kanıt yedeği yazar), `services.json` bozuk, dizin olan `cards/x.json`, proje alanı türü uyuşmazlığı (`priority`/`cadence_minutes` tam sayı değil ya da bool, `last_visit` sayı değil ya da 1e12 üstü, `goal` dize değil, `host` dize değil), kart `next_step` dize değil, `updated_at` sayı değil/sonlu değil, `quota` belgesi nesne değil ya da `at`/`usage`/`decision` türü tuhaf, `stopped`/`week_pct` liste/sözlük, `steward_quota` nesne değil.
- Bilinçli sapma yok; `_ago`/"N dk önce" gerçek saatle. Sahiplik çakışması Python gibi dosyanın VARLIĞINA bakar (db kipinde dosya yoksa o kimlik boş sayılır), sayım (`PROJE`) db'den. `quota status` yerel saat (TZ) `chrono::Local`.
- Eksik: `steward brain status`, `status`/`summary`/`exclude-check` (dilim E), `-s SID`, `cards --refresh`, `quota check|mode|...` (yazan/süreç koşan).

### CLI-2/steward dilim E1 (yalnız salt okunur: `brain [status]`, `summary [--date D] [--lang L]`)

| Python | Rust | test | durum |
|---|---|---|---|
| `commands/steward.py` `cmd_api` brain `status` kolu (`_project_running` = `find_sessions(measure_cpu=False)`) + `cmd_summary` + `steward.py` `summary_text`/`daily_summary`/`log_entries_for_date` + `periodic.orphan_summary` | `src/steward_cmd_e.rs` (`steward_cmd::parse`/`run` üzerinden; `run` artık `brain_running` kancası da alır; süreç taraması `cops-procscan` `find_sessions(CpuMode::Skip)` + `list::delegate_reason` + agy aynası denetimi; metin `cops-steward-core` `report::summary_text`, kayıt okuma `from_dict`; Rust hiçbir şey yazmaz, alt süreç başlatmaz) | birim 3 (`strict_dates`, `summary_args`, `day_entry_guards`) + `steward_cmd` birimleri; `tests/steward_e.rs` 16: summary (belge yok/boş/yanlış kök, zengin gün tr/en, katlanmış `ticks`, garip sayılar, `periodic_state.json` varyantları, günlük varyantları (geçersiz UTF-8, CR/CRLF, 40 karakter sonrası `ts`, dizin), dosya/db/dual kip, `state.json` değerleri, bugün (TZ Istanbul/Kolkata/UTC/New_York), devredilenler), brain (sahte `/proc` + `py_brain_oracle.py` ile var/yok/çok/ön ek/ayar varyantları; ikili + gerçek `/proc`'ta yalnız olmayan adla); stdout+stderr+çıkış kodu Python ile bayt eşit, durum dizini değişmez, Python'suz koşuda Rust işledi ya da 125 ile devretti | karşılandı |

- Rust: `steward brain`, `steward brain status`; `steward summary`, `summary --date YYYY-MM-DD` (katı: 4 haneli yıl 1000-9999, takvimde geçerli), `--lang tr|en`, ikisi her sırada ve en çok birer kez. Yalnız `default` kimliği. "Bugün" `chrono` yerel saatiyle (Python `time.strftime` gibi; TZ ortamını izler).
- Python'a devir (argv aynen): `brain start|stop` (POST), `brain --port`, `brain` kısaltmaları/`-h`, `summary --save` (yazar), geçersiz/boş/takvimde olmayan `--date` (Python `hata: --date YYYY-MM-DD olmalı` + çıkış 1 verir), `--date=`/`--lang=`, `--lang` tr/en dışı, kısaltmalar, yinelenen seçenek, `-s/--steward`, `COPS_STEWARD`/`CLAUDEOPS_DB_URL` dolu, `settings.json` okunamayan/bozuk/BOM/UTF-8 değil/nesne değil, `steward` bloğunda dize olmayan `brain_name|cli|model|effort`, bozuk/`i64` dışı sayılı/dual kipte bozuk ayna belgeler, zorunlu alanı eksik ya da türü uyuşmayan soru/fikir kaydı, günlükte gün satırı ayrıştırılamayan ya da 17+ haneli sayılı kayıt, gün kaydında kesirli/dizi/nesne `name|id|project|mode|reason|kind|question|answer|trigger|event|ts|error` ya da kesirli `n|manual|errors` ya da dize olmayan öğeli `files`, boş/bozuk/BOM'lu `periodic_state.json` (Python `{}` sayar, Rust devreder; yok/dizin/UTF-8 değil `{}` sayılır), 64 MiB üstü günlük, süreç taramasında kuşku (ayrıştırılamayan oturum kaydı, okunamayan `/proc`, agy eşlemesi, kayıplı karakterli ad).
- `periodic_state.json` okuyucusu `steward_cmd_e.rs` içinde küçük ve ayrı (`cops-ep-status::orphan_summary` var ama ağır `tokio`/uç bağımlılığı ve Python'dan farklı hata anlamlarıyla önbellekli akış okuyucusu; çoğaltma bilerek, 10 satır).
- Bilinçli sapma yok. `exclude-check`, `status`, `-s SID` ve yazan `--save`/`brain start|stop` dilim E1 dışı. `cops-rs` canlıya kurulmaz.

## `chat-mirror` (8 Ara, TBD#509 (b); yalnız Rust'ta)
- `cops-rs chat-mirror gdrive:chat-mirror`: gece sohbet yedeği, yerel kopya tutmadan. `chat_sources.default_sources()` + `.ucli/chat` kökleri; seçim `rsync` kuru çalıştırmasıyla (aynı filtreler), `last_ok` damgasından yeni (ctime) düz dosyalar `<uzak>/<makine>/live/` altına `rclone copy` (uzakta silme yok). Adım düşerse damga ilerlemez, çıkış 1. Günlük/damga: `~/.claude/claudeops/backups/chat-mirror/{mirror.log,last_ok}`.
- Canlıya bağlama birim üzerine yazmayla: `~/.config/systemd/user/claudeops-chat-mirror.service.d/drive.conf` (`ExecStart=` boş satır + `ExecStart=%h/.claude/claudeops/bin/cops-rs chat-mirror gdrive:chat-mirror`), sonra `daemon-reload`. Geri dönüş: dosyayı sil, `daemon-reload` (yerel `rsync` betiği döner). `chat_sources.toml` üzerine yazması burada okunmaz.
- 8 Ara'ya kadarki yerel ayna `gdrive:chat-mirror/483-LNX/snapshot-20261208/<üst dizin>.tar.zst` (yanında dosya başına boyut+sha256 listesi `*.verified.json`; kimlik/ayar dosyaları alınmadı). Geri alma: `rclone cat <arşiv> | zstd -dc | tar -x -C <boş dizin>`.

## CLI-2 envanteri (steward salt okur, ucli-push, periodic yazan)
Yalnız envanter + öneri (12 Ara, rs/proc; kod yok). Kaynak: `py/claudeops/commands/{steward,ucli_push,periodic_cmd,mcp_queue}.py`, `periodic.py`, `steward.py` (çekirdek), Rust tarafı `cops-ep-steward`, `cops-ep-periodic`, `cops-periodic`, `cops-cli`. Hiçbir komut çalıştırılmadı; `~/.claude` okunmadı.

**Planın varsayımı çürüdü:** `docs/rust-cli-inventory.md` §3 madde 2 bu komutları "B sınıfı ince API istemcisi" sayıyordu. Kodda ise `steward` salt okur alt komutlarının HİÇBİRİ (status ve brain status'ın küçük birer parçası hariç) HTTP çağırmaz: durum belgesini/DB'yi doğrudan okurlar. `periodic add|rm|set|run` de API değil, `periodic.py`yi doğrudan çağırır (`periodic.json` + `periodic_state.json`). Gerçek API istemcisi yalnız `ucli-push` (ve `steward cards --refresh`, `status` içindeki uzak sağlık satırı). Bu yüzden "ortak HTTP istemcisi" ilk dilim için ŞART DEĞİL.

### Tablo
Yol/yöntem sütunu: "belge" = doğrudan dosya/DB okuması (`steward._load_json` -> `statedocs.read_json` ya da dosya). Çıktı hep Türkçe düz metin (aksi belirtilmedikçe); çıkış kodu 0, belirtilen hariç.

| Komut | (1) Kaynak | (2) Çıktı | (3) İlgili panel ucu | (4) Parite/test |
|---|---|---|---|---|
| `steward list` | belge: `settings.json` `steward_ids()` + `steward_config` + `load_projects` (sayı) + `ownership_index` | tablo `ID AÇIK MOD PROJE BEYİN LABEL`, çakışma varsa "uyarı: sahiplik çakışması" satırı | yok | yalıtık `CLAUDEOPS_DIR` yeter; `resolve_sid` `list`te kimlik doğrulamaz |
| `steward projects [--phase]` | belge: `projects.json` (db kipinde `statedocs`), `cards/` | `NAME PHASE [HOST] P CAD VISIT NEXT/GOAL`; HOST sütunu yalnız uzak proje varsa; `_ago` (sn/dk/s/g) ZAMANA BAĞLI | yok (panelde `/api/status`) | `_ago` için sabit saat gerekir (enjekte `now`); `card_one_liner` Rust'ta var (`cops-steward-core::cards`) |
| `steward cards [NAME]` | belge: `cards/*.json`, `projects.json`; `--refresh` = API YAZAN (`POST /api/steward/cards/refresh`) | liste tablosu + "kartı olmayan aktif proje"; `NAME` = `card_lines` + ham JSON; kart yoksa çıkış 1 | `GET /api/steward/card` **Rust** (`cops-ep-steward::lists::card`); refresh POST Python | `card_lines` Rust'ta (`prompts.rs`); `--refresh` ayrı dilim |
| `steward questions [--all]` | belge: `questions.json` (`load_questions`/`open_questions`) | `question_head` + seçenekler + `→ cevap`; "soru yok" | `GET /api/steward/questions` **Rust** (`lists::questions`) | `Question` alan listesi Rust'ta (`lists.rs` `QUESTION`); `_ago` zamana bağlı |
| `steward ideas [--all]` | belge: `ideas.json` | `[id] durum proje metin[:140] (neden: ...)`; "fikir yok" | `GET /api/steward/ideas` **Rust** | `IDEA` alan listesi Rust'ta |
| `steward log [-n N]` | belge: `log.jsonl` son N satır (`tail_log`: bozuk satır atlanır) | `ts  olay(16) json(artı alanlar)`, `ensure_ascii=False` | `GET /api/steward/log` **Rust** (`log.rs`) | JSON serileştirme sırası/kaçış Python ile aynı olmalı (`cops_state::Json`/pycompat var) |
| `steward summary [--date --lang --save]` | belge: `log.jsonl`, soru/fikir/state + `periodic.orphan_summary()` (`periodic_state.json`); `--save` YAZAR (`steward/daily/<tarih>.md`) | `daily_summary` metni (tr/en) + `--save`te `→ yol`; geçersiz `--date` çıkış 1 | yok (motor aynı metni günde bir yazar) | `summary_text` Rust'ta (`report.rs`); bugünün tarihi ve zaman dilimi (`time.strftime` yerel) enjekte edilmeli; `--save` ilk dilime ALINMAZ (yazar) |
| `steward dry-report [--hours]` | belge: `log.jsonl` | `dry_report_text` (tr/en, `cfg.lang`) | yok | `dry_report`/`dry_report_text` Rust'ta (`report.rs`) |
| `steward persona` | `settings.json` `steward_persona_text` (default) ya da kimlik bloğu; yoksa paketlenmiş `data/steward.md` | düz metin | yok | `persona_text` Rust'ta (`prompts.rs`); paketlenmiş dosya yolu `routing show` ile aynı kalıp (başlatıcının yolu) |
| `steward exclude-check` | belge: `projects.json` + `instances` (cwd) + her projenin `.git/info/exclude`/`git ls-files` (alt süreç `git`) | `exclude_check.format_report`; sorun varsa çıkış 1 | yok | `exclude_check` Rust'ta YOK (doğrulanmadı: Rust karşılığı aranmadı, `grep` boş); `git` alt süreci sahte `git` ile test edilir |
| `steward status` (varsayılan: alt komutsuz `steward`) | ağırlıklı belge: ayar, projeler, kartlar, sorular, fikirler, state, `log` son 3000 satır (24 sa sonuç), `steward_jobs` (iş kuyruğu), sahiplik çakışması, `ucli_freshness`/`uzakgoz_freshness` (`bin/*.info` + `git` alt süreci); **TEK API çağrısı**: uzak proje varsa `GET /api/steward/state` (uzak host sağlığı; panel yanıtsızsa "bilinmiyor (panel yanıt vermedi)") | ~15 satır; çoğu `_ago`/saate bağlı | `/api/steward/state` panelde (Rust'ta olduğu doğrulanmadı: `Endpoint` listesinde YOK, Python) | EN ZOR: çok çekirdek işlevi (`loop_paused`, `api_error_brief`, `outcome` sayımı, freshness). Uzak proje yoksa API'ye hiç gitmez: bu kol sahte sunucusuz test edilir |
| `steward brain [status]` | `cmd_api` içinde `status` kolu: ayar + `find_sessions(measure_cpu=False)` (süreç taraması; `cops-procscan` Rust'ta). `start/stop` = POST (yazan, kapsam dışı) | tek satır "beyin NAME: çalışıyor/çalışmıyor (cli model effort); başlatmak için: ..." | yok | `-s` ile kimlik; `_project_running` tam ad eşleşmesi; süreç taramasını `cops-rs list` tabanıyla paylaşır; argümansız `brain` = status (eskiden başlatıyordu, düzeltildi) |
| `steward quota [status]` | `settings.json` `steward_quota` + belge `steward/quota` (DB_READY); `check` = `claude -p /usage` KOŞAR (kapsam dışı), `mode/limit/...` YAZAR (kapsam dışı) | "kota bekçisi: {json}" + "son başarılı okuma: ... (N dk önce) ..." ya da "son okuma yok (servis henüz okumadı)" | `GET /api/steward/quota` **Rust** (`quota.rs`) | yalnız argümansız/`status` kolu; `quota_action` varsayılanı doğrulanmadı (argparse: `py_argparse_oracle` ile ölç) |
| `ucli-push HOST --session S [--dir --filename --binary --port --dry-run]` | **API istemcisi**: `POST /api/files/upload?name&host&filename&overwrite=0[&path]` (gövde = ikili akışı, `Content-Length`, `octet-stream`) + `GET /api/files/download?name&host&path` (sha256 doğrulama). Token `CLAUDEOPS_DIR/web.token`, `Authorization: Bearer`. Yerel ikili `ucli_client.resolve_binary()` (ayar `provider_bin.ucli` > `UCLI_BIN` > `bin/ucli` > PATH > kardeş proje build) | JSON `indent=2`, `ensure_ascii=False`; `ok:false` çıkış 1; `--dry-run` yalnız plan (yerel sha256/boyut, ağ yok) | upload: yerel dal **Rust** olabilir (`cops-ep-files` `upload.rs`, `front_files_upload` etkinleştirme dosyası varsa; uzak `host=` dalı Python); download: `GET /api/files/download` Rust'ta yalnız etkinleştirme dosyasıyla (`routes.rs` ~553); `--port` varsayılanı 8765 = copsd | Canlıya dokunur: gerçek test için sahte HTTP sunucusu (loopback) şart; `--dry-run` sunucusuz test edilir; `py/tests/test_ucli_push.py` Python tarafı var |
| `periodic add ID [--kind] ALAN=DEĞER...` | **belge, API DEĞİL**: `periodic.add_custom` -> `periodic.json` (`file_lock`, `atomic_write_json` 0600). Servis çalışıyorsa 60 sn içinde alır | JSON (eklenen yapılandırma), hata: `hata: ...` + çıkış 1 | `POST /api/periodic` `add` **Rust** (`cops-ep-periodic`, `front_periodic_local` dosyasıyla) | AYAR MANTIĞI Rust'ta HAZIR: `cops-periodic::config::{add_custom,set_config}` (saf; bayt-parite `post_matches_python_bytes`, 4 tohum x 47 gövde). CLI yalnız `_kv` ayrıştırma + dosya yazımı ekler |
| `periodic set ID ALAN=DEĞER...` | aynı (`periodic.set_config`); devirli işte (`orphan_watch` vb.) `enabled` doğruluk kaynağı Rust kaydı (`periodic.db` `owner`) | JSON (yeni yapılandırma) | `POST /api/periodic` `set` **Rust** | `_kv` sayısal alanlar (`interval_hours` ... `remote_tgz_keep`) ve `{`/`[` ile başlayan JSON değer kuralı birebir; Rust `Fail::Pass` kuralı (`float("1e3")` vb.) CLI'de Python'a devir demek |
| `periodic rm ID` | `periodic.remove_custom` -> `periodic.json` | "silindi" / "yok ya da yerleşik" (çıkış 1) | `POST /api/periodic` `remove` **Rust** | yalnız kullanıcı tanımlı iş |
| `periodic run ID [--apply]` | **belge + yürütme, API DEĞİL**: `periodic.run_job` işi CLI sürecinde KOŞAR (`--apply` yoksa plan) | JSON (`run_job` sonucu) | `POST /api/periodic` `run` **Python'a gider** (Rust `Pass`) | `run`ı taşımak iş yürütücülerini taşımak demek (C7: yalnız `orphan_watch` + 5 iş READY; geri kalanı Unsupported). **CLI-2 dışı**, C7 ile |

### Betik/cron ayrıştırması (2)
- Repoda `cops steward ...` çıktısını ayrıştıran betik/kod bulunmadı: `scripts/` içinde yalnız kurulum betikleri `py/cops` anar; `steward.py` ve `web_steward.py` içindeki `py/cops steward ...` geçişleri komut İPUCU metinleridir (`_answer_hint`, `owned clear`, `log`). `py/tests`/`data` taraması da ayrıştıran kullanım göstermedi. Doğrulanmadı: `~/.claude/claudeops/periodic_prompts/*.txt` (`cops_tour`, `cops_ho`, `buweb`, `kultur`) ve proje oturumlarının hafıza/CLAUDE.md'leri bu çıktıları OKUYUP yorumluyor olabilir (içerikleri açılmadı); metni insan/model okur, makine ayrıştırması değil. Yine de çıktı bayt eşit kalmalı (planın §4 kuralı).
- Çıkış kodu sözleşmesi: `status/projects/list/questions/ideas/log/persona/dry-report` hep 0; `cards NAME` kartsız 1; `summary` geçersiz tarih 1; `exclude-check` sorun varsa 1; `ucli-push` `ok:false` 1; `periodic` hata 1. Hata metni stdout'a gider (`periodic`, `summary`: `print`), `steward quota` hataları stderr.
- `-s/--steward SID` (`resolve_sid`): yoksa `COPS_STEWARD` ortamı, yoksa `default`; geçersiz biçim (`^[a-z]{2,16}$` dışı) ya da `settings.json`ta tanımsız kimlik `hata: ...` + çıkış 1 (sessizce default'a DÜŞMEZ). `list/create/remove/transfer/service` kimliği kullanmaz. `-s` `steward`'dan SONRA, alt komuttan ÖNCE gelir. `COPS_NAME` yalnız `answer` yolunda (`_answer_by`/`--on-behalf`) okunur: bu dilimdeki komutlarda etkisi yok (doğrulanmadı: `_in_claude_session` ve `answered_by` okuyan yalnız yazan alt komutlar; bu envanterde `COPS_NAME` geçen salt okur kol bulunmadı).

### Ortak HTTP istemcisi gereksinimleri (4)
Yalnız `ucli-push` (ve sonraki `cards --refresh`, `status` uzak sağlık satırı, CLI-3 yazan komutlar) ister. Python karşılığı `mcp_queue._api/_read_token` (loopback `http://127.0.0.1:<port>`, `Authorization: Bearer`, varsayılan `--port 8765`, zaman aşımı 15 sn; direktifte 60 sn + 3 deneme `_did` ile).
- Token yalnız `CLAUDEOPS_DIR/web.token` dosyasından (boşsa/okunamazsa Python metinleri: `cannot read ...`, `... is empty`); argv'ye, ortama, günlüğe, hata metnine girmez. Python hata metinleri (`HTTP <kod> from claudeops panel: <300 karakter>`, `cannot reach claudeops panel on 127.0.0.1:<port> (...)`, `bad response from claudeops panel`) çıktıya girdiği için aynen taşınır.
- Çok kullanıcılı makine: durum dizini `$HOME` altından türediği için `web.token` kullanıcıya özgüdür; Python'da ayrıca `whoami` süzgeci YOK (kod okundu). Rust istemci "dosyanın sahibi geçerli kullanıcı mı" denetimini (uid) ekleyebilir; `cops_proxy::upstream_guard` (`Guard::connect`) CLAUDE.md kuralı gereği loopback'e kimlik bilgisi gönderen her yeni bağlantıda ZORUNLU: portu başka hesap dinliyorsa bayt gitmez. Python yolunda bu denetim yok (bilinçli fark; `docs/rs-cli.md` "Bilinçli sapmalar" bölümüne eklenmeli).
- Çoklu değnekçi: `_api` gövdeye `steward=<sid>` ekler (yalnız `sid != default` ve gövde sözlükse), GET'te `?steward=<sid>` sorgusu; `default`ta gövde kimliksiz (bayt parite).
- Bağımlılık: `cops-cli` şu an HTTP kütüphanesi İÇERMEZ (`Cargo.toml`: libc, serde_json + iç crate'ler). Loopback HTTP/1.1 için `std::net::TcpStream` yeter (akışlı gövde + `Content-Length`; ikinci bağımlılık gerekmez); karar sahibe/rsproc'ta: `reqwest`/`ureq` eklemek ikili boyutunu ve derleme süresini büyütür.
- Parite testi: sahte loopback HTTP sunucusu (test içinde `TcpListener`), `CLAUDEOPS_DIR` yalıtık geçici dizin, token sahte dosya; sunucu gelen yöntem/yol/başlık/gövde sha256'sını kaydeder, Python ve Rust'a aynı yanıtı verir; çıktı ve çıkış kodu bayt eşit. Canlı panele hiç gidilmez.

### Parite/test zorluğu (4) özet
- **Kolay (yalıtık HOME + `CLAUDEOPS_DIR` yeter, sunucu yok):** `list`, `persona`, `dry-report`, `ideas`, `questions`, `log`, `projects`, `cards` (liste/NAME), `quota status`, `periodic add|set|rm`. Kalıp: `tests/label.rs` (belge varyantları, bozuk/yok/BOM) + `tests/common` `Sandbox`; Python tarafı `py/cops` aynı yalıtık ortamda.
- **Zamana bağlı (`_ago`, `time.strftime`, "N dk önce"):** Python tarafı çıktıyı ayrıştırıp `\d+(sn|dk|s|g)` kalıbını normalize etmeli ya da testte belge zaman damgaları "şimdi - sabit" yazılıp çıktı eşleştirilmeli; saat enjeksiyonu (`now`) `cops-steward-core`'da zaten var, CLI'de gerçek saat kullanılır.
- **Zor:** `status` (freshness `git` alt süreci, uzak sağlık API'si), `exclude-check` (`git`), `summary` (`orphan_summary`, tarih), `brain status` (süreç taraması: sahte `/proc` kalıbı `tests/stuck.rs`'te var).
- Bozuk/okunamayan belge ve alan türü uyuşmazlığı: Rust "kesin" bilmezse `delegate` (CLI-1 kalıbı); `lists.rs` zaten `None = Python'a bırak` kuralıyla yazıldı, aynı kural CLI'de de geçer.
- Çok işlevli belge depo: `settings.json` `store_backend` db ise `steward/*` belgelerin doğruluk kaynağı DB (`statedocs`), dosya AYNA; Rust'ta `cops_state::StateDocs::into_read_only` var ve `cops-ep-steward::store` bunu kullanıyor: CLI aynı okuyucuyu kullanmalı (dosyaya doğrudan gitmek db kipinde bayat/bozuk veri okur).

### Öneri (5)
**Sıra**
1. **Dilim A (ilk): `steward questions`, `ideas`, `log`, `persona`, `dry-report`** (5 komut). Hepsi belge okuması, API'siz; panelde karşılığı Rust'ta olan üçü (`questions`, `ideas`, `log`) için okuyucu ve alan listeleri HAZIR (`cops-ep-steward`), `dry-report`/`persona` için saf işlev `cops-steward-core`'da HAZIR. Yeni mantık: argparse kabuğu (`-s`, `COPS_STEWARD`, `resolve_sid` hata metinleri), satır biçimleme (`question_head`, `ideas` satırı, `log` satırı), `_ago`. Risk en düşük: yazmaz, ağ yok, betik ayrıştırması bulunmadı.
2. Dilim B: `steward list`, `projects`, `cards` (NAME + liste), `quota status`, `brain status`. `projects.json` okuyucusu (`load_projects` normalizasyonu: `phase` varsayılanı, `host`, `only_task`) `cops-ep-steward` dışında YOK: yazılacak tek yeni okuyucu bu.
3. Dilim C: `periodic add|set|rm` (Rust ayar çekirdeği hazır; yeni iş: `_kv` ayrıştırma, `periodic.json` kilitli yazım `file_lock` ile AYNI `.lock` dosyası, hata metinleri). Devirli iş ve `Fail::Pass` kolları Python'a devreder. `periodic run` CLI-2'den ÇIKARILIR (C7).
4. Dilim D: ortak loopback HTTP istemcisi + `ucli-push` (+ `steward cards --refresh`). Önkoşul: istemci tasarımı (yukarıda) ve sahte sunucu test altyapısı; `ucli_client.resolve_binary` Rust'ta YOK (ayar + env + PATH + kardeş build sırası taşınmalı ya da `--binary` verilmeyince devir).
5. Dilim E: `steward status` (en büyük), `summary` (yalnız yazmayan kol), `exclude-check`.

**İlk dilim = A.** Gerekçe: en küçük (5 komut, ~1-1,5 gün tahmini, ölçüm değil), en çok değer (değnekçi/cops oturumlarının en sık okuduğu komutlar: `questions`, `log`, `summary` ailesi; sıklık taraması yapılmadı, "doğrulanmadı"), en düşük risk (yazma yok, ağ yok, Rust çekirdeği hazır), ve ortak HTTP istemcisini gerektirmez, böylece istemci tasarımı sahip kararı beklemeden yürür. Kapsam: `lib.rs` `Route` + `steward_cmd.rs` (argüman ayrıştırma: `[-s SID] questions [--all]`, `ideas [--all]`, `log [-n N]`, `persona`, `dry-report [--hours H]`; bilinmeyen biçim `delegate`), `tests/steward_read.rs` (yalıtık `CLAUDEOPS_DIR`, belge varyantları: yok/boş/bozuk/BOM/yanlış tür/db kipi, `-s` geçersiz/tanımsız, `COPS_STEWARD`), Python ile bayt eşitliği (stdout+stderr+çıkış). `steward summary` dilim A'ya ALINMAZ (tarih/`orphan_summary`/`--save`).

**Açık sorular (sahibe değil, uygulayıcıya; doğrulanmadı)**
- `statedocs.backend()` db kipinde Rust okuyucunun görmesi gereken durum (dosya ayna olduğu için yazılan en son değer DB'dedir): `cops-ep-steward::store` kalıbı kullanılmalı.
- Python `steward` alt komutları `argparse` ile kısaltma kabul eder (`-n` yerine `--n`...): kısaltmalar `delegate` (CLI-1 kuralı).
- `COPS_STEWARD` hem `-s` yokken geçerli kimliği belirler hem sunucuya iletilmez; Rust'ta `std::env::var` değeri `strip()` + boş = default olmalı (`resolve_sid` `.strip()` kullanır).

## CLI-2/periodic dilim C: `periodic add|set|rm` Rust'ta (YAZAR; canlıya kurulmaz)
Kod `rust/crates/cops-cli/src/periodic_cmd.rs` (`parse`, `write_cmd`, `kv_parse`), yönlendirme `main.rs` (`None` = Python'a devir). Ayar mantığı `cops-periodic::config` (değişmedi).
- **Rust'ta işlenen kipler:** `add ID [ALAN=DEĞER...]`, `add ID --kind command|prompt` (kv YOK; argparse `nargs="*"` kuyruğu: `--kind K` sonrasına kv gelirse Python "unrecognized arguments" verir), `set ID ALAN=DEĞER...` (en az 1), `rm ID`. Çıktı (JSON `indent=2` / `silindi` / `yok ya da yerleşik` / `hata: ...`), çıkış kodu ve `periodic.json` baytları Python ile eşit; dosya 0600.
- **Kilit/yazım:** Python `file_lock(periodic.json)` ile AYNI `periodic.json.lock` flock'u (`cops_state::fsutil::FileLock`, 30 sn, `O_NOFOLLOW`), oku-değiştir-yaz kilit altında, `atomic_write_json` (tmp + fsync + rename, 0600). Kilit açıkken Python ile eşzamanlı ekleme/silme testli (veri kaybı yok).
- **Devredilen (aynı argv Python'a, dosyaya yazılmaz):** `Fail::Pass` kolları (`float("1e3")` vb. sayı yazımları: yalnız sade ondalık, en çok 15 hane Rust'ta; `str(liste)`, dict olmayan alanlar, repr kaçışlı `KeyError` metni), bozuk `periodic.json`, `{`/`[` ile başlayan değerde Rust ayrıştırıcısının kesin bilmediği JSON (NaN/Infinity, büyük sayı, tek başına vekil `\ud800`), `-` ile başlayan her argüman (`--kind=x`, `-h`, kısaltmalar), `kv ... --kind K` ve `--kind K kv...` biçimi, geçersiz `--kind` değeri, `periodic.db`de HERHANGİ bir `owner` kaydı varken `set` (devirli iş: Rust kaydı doğruluk kaynağı), `run`.
- **Python ile farkı bilerek korunan davranış:** Python CLI `set`i devirli işte yalnız dosyaya yazar (periodic.db'ye dokunmaz); Rust bu durumda zaten devreder, böylece ikisi aynı davranır.
- Testler: `tests/periodic_write.rs` (6): iki ayrı yalıtık dünya (Python, Rust), 40+ adımlık add/set/rm zinciri (Rust'ta `COPS_PY` geçersiz: devir olsaydı kırılırdı), mevcut dosya varyantları, devredilen biçimler, devirli iş, JSON değerleri, Python ile eşzamanlı yazım.

## `steward service list`, `jobs list|show` Rust'ta (13 Ara, rstmux20261213)
Modül `cops-cli/src/steward_cmd_jobs.rs` (ayrı; `steward_cmd.rs`te yalnız ayrıştırma + dağıtım satırı). Salt okur: `steward/services.json` ve `<kimlik>/jobs.json`; varaka'ya istek YOK, yazma YOK. Testler `tests/steward_jobs.rs` (Python ile bayt parite: stdout, stderr, çıkış kodu, durum dizini değişmez; Python'suz koşu).
**`jobs kinds [--service S] [--kind K]` Rust'ta (14 Ara, rstmux, `steward_cmd_kinds.rs`):** tek salt-okuma `GET <url>/api/jobs/kinds`, yalnız düz `http://` + loopback ana bilgisayar (`127.0.0.1`/`localhost`/`[::1]`), `cops_loopback::Client` (token yalnız dosyadan, `upstream_guard` dinleyiciyi doğrular, yönlendirme izlenmez). `parse_kinds`/`format_kinds`/`closest_kinds` (difflib `SequenceMatcher` portu) Python ile bayt bayt parite (sahte sunucu, `tests/steward_jobs.rs::kinds`, istek yolu + Authorization da eşit). Kasıtlı fark: dinleyici başka hesabınsa token gitmeden `hata: <ad>: dinleyici doğrulanamadı`. Python'a devir (istek öncesi bayt gitmez; sonrakiler aynı GET'in yinelenmesi): loopback dışı/https url, token dosyası sorunu, bağlantı/zaman aşımı/protokol hatası, gövde > 4 MiB, serde'nin çözemediği JSON (`NaN`, 18+ basamaklı sayı), `params` nesne değil, `requires` dizi/dize/nesne değil, 200+ karakterli tür adı (difflib `autojunk`). Başlık farkı: `Accept: */*`, `Host` = çözülen adres.

Python'a devir: `jobs poll|ack`, `service add|rm` (yazar), kısaltmalar, yinelenen/boş seçenek, bozuk belge, tür uyuşmayan alan (`created_at` dize, ondalıklı kimlik, `url` dize değil...), `~kullanıcı` token yolu, `HOME` yok.
