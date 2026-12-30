"""`web` — yerel kontrol paneli: fleet durumunu göster, tek tek başlat/durdur.

Kullanıcı isteği: "hepsini açmam ama gerektiğinde web'den başlatırım, görürüm" +
seçenekli başlatma (model/permission-mode/effort/fresh) + tünelden (cf tunnel)
uzaktan erişim. Bu yüzden mass-start YOK — sadece roster'ı listele + her
satırda Start (seçeneklerle) / Stop.

Auth: token zorunlu (query param `?token=...`, sayfa + tüm /api/* istekleri).
Sebep: localhost-only için önemsizdi, ama tünelle internete açılabildiği için
(kullanıcı: "cf tunnel ile web'e ulaşırım") token ŞART — token yoksa herkes
fleet'i başlatıp durdurabilir. Token ~/.claude/claudeops/web.token'da persist
edilir (ilk çalıştırmada random üretilir, chmod 600).

TEK-KULLANICI ARAÇ (TOBEDECIDED#23, 2026-09-10 karar: kapsam GENEL — sadece
claude değil, hangi provider olursa olsun): token bir "paylaşım" mekanizması
DEĞİL — onu bilen HERKES panele/`/v1/*`'e girip session'larını (dolayısıyla
arkalarındaki provider hesabını) tam sürebilir. Çoğu provider'ın kullanım
şartları tek-kullanıcı hesabın fiilen çok-kullanıcılı bir servise
dönüşmesine izin vermeyebilir — token'ı KİMSEYLE paylaşma, tünel URL'ini
public duyurma (bkz. `run()`'ın startup uyarısı + README'nin tepesindeki not).

Start = spawn_session(force_new=<UI seçimi>) — varsayılan resume (--new değil).
Stop = kill_session_and_parent(grace=KILL_GRACE_SECONDS) — aynı 10s
truncation-safe kural ([[claude-2183-conversation-truncation]]) + parent bash'i
de öldürür (orphan terminal bırakmaz, TODO-b kök sebep fix).
"""
from __future__ import annotations
import contextlib
import datetime
import faulthandler
import ipaddress
import dataclasses
import json
import mimetypes
import os
import platform
import re
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import shlex
import time
import urllib.request
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs, quote

import psutil

from ..atomic_json import LockError, file_lock
from ..config import validate_config
from ..diaglog import diag_log, diag_log_tail, diag_log_recent_fallback_count
from ..envnames import is_safe_env_name
from .. import dist_check as _dist_check
from .. import token_prev
from .. import extensions, read_ticket, term_dedup, tunnel_proto, usage_poll, ws_ticket
from ..discovery import find_sessions, duplicates
from ..guard import guard_lock
from ..send_gate import pane_refusal, send_lock
from ..handover import (HANDOVER_MSG_DEFAULT, HANDOVER_MSG_DEFAULT_EN, HandoverDowngrade, apply_handover_downgrades,
                        _defers_first_prompt, _send_first_prompt, open_dialog_reason)
from ..hosts import LOCAL_HOST_NAME, get_host, save_host, remove_host, list_hosts_public
from .. import build_info
from .. import authz
from .. import host_probe
from ..io_providers import IO_PROVIDERS, IoProviderError, get_io_provider
from ..kill import kill_session, kill_session_and_parent, scanned_at, KILL_GRACE_SECONDS
from ..needs_ho import needs_ho
from .. import ucli_cost
from .. import graphical_session
from .. import labels as labels_mod
from .. import cli_install
from .. import files as files_mod
from .. import mirrors
from .. import instances as inst_mod
from .. import model_freshness
from .. import periodic
from .. import audio_stream
from .. import remote_desktop
from .. import trust_dialog
from ..review import redact_secrets
from .. import routing as routing_mod
from ..session import Session
from ..paths import CLAUDEOPS_DIR, MODELS_TSV, REPO_DIR, ROSTER_TSV, ensure_private_state_dir
from ..settings import (normalize_ucli_services, default_effort_for, default_model_for, load_settings, resolved_model_for, save_settings,
                        ucli_usage_warn_thresholds)
from .. import ucli_client
from ..ucli_client import quota_equivalent_tokens, usage_warn_level
from ..snapshot import save_snapshot, load_latest_snapshot, get_snapshot, list_snapshots, normalize_mirrors
from ..spawn import spawn_session, detect_display, open_window, open_mirror_window
from ..providers.claude_provider import jsonl_path_for, last_assistant_model, last_assistant_effort
from ..providers import PROVIDERS, DEFAULT_CLI, CliProvider, get_provider
from ..providers.base import conversation_ambiguous
from .. import turns
from ..discovery import terminal_lost as _terminal_lost, idle_spin as _idle_spin
from ..tmux_backend import (
    HostPane, PaneTarget, tmux_host_pane, _PANES_TTL,
    is_tmux_backed, tmux_has_session, tmux_capture, tmux_capture_range, tmux_client_count, tmux_send_keys, tmux_submit_pending, tmux_send_raw,
    tmux_send_special_key, tmux_resize_window, tmux_release_size, tmux_pane_size, tmux_pane_snapshot, pane_is_masked_input, tty_is_masked,
    ALLOWED_SPECIAL_KEYS, strip_ansi,
)
from .web_static import DIST_DIR, resolve_static_path
from . import web_grpc
from . import web_hosts
from . import web_agents
from .. import ucli_agents
from . import web_orch
from .. import model_usage
from .. import session_usage
from . import web_steward
from . import web_term_lite
from . import web_ws

DEFAULT_PORT = 8765
DEFAULT_HOST = "127.0.0.1"
TOKEN_FILE = os.path.join(CLAUDEOPS_DIR, "web.token")
TUNNEL_LOG = os.path.join(CLAUDEOPS_DIR, "tunnel.log")
_TUNNEL_REGISTERED = "Registered tunnel connection"
_TUNNEL_URL_RE = re.compile(r"https://[a-zA-Z0-9.-]+\.trycloudflare\.com")

# [[spawn-zombie-child-degrades-web-server]] — bu process'in kendi yaşı ("Tanı"
# sekmesinde gösterilir) iki bilinen sessiz-spawn-başarısızlığı sebebinden biri.
_WEB_PROC_START_MONO = time.monotonic()
# Client'ın "sunucu benim yüklediğimden FARKLI bir process mi" (yeni deploy sonrası
# restart) tespiti için — wall-clock, monotonic'in aksine YENİDEN BAŞLATILAN bir
# process'in DEĞERİ öncekiyle basitçe karşılaştırılabilir bir sayı olsun diye.
# 2026-08-31, kullanıcı: "yenilenince de auto refresh" — deploy sonrası açık kalan
# sekmeler manuel yenilemeye gerek kalmadan yeni sürümü göstersin (useStatus.ts).
_WEB_PROC_START_EPOCH = time.time()

# Model/permission-mode/effort seçenekleri artık HER provider kendi
# model_choices()/permission_modes()/effort_levels()'ından geliyor — burada
# sabit bir liste/`if cli==...` YOK, bkz. _status_payload()'daki "cli_options".

# API hata mesajları TR/EN — panel dili EN'de olsa da backend hataları hep TR geliyordu
# (2026-08-25, kullanıcı: "uyarılar tr geliyor hep, ing seçilsin seçilmesin gibi"). do_POST
# artık `lang` alanını her isteğin body'sinden okuyup ilgili fonksiyona geçiyor; frontend her
# fetch çağrısına `lang: LANG` ekliyor.
ERR = {
    "invalid_name": {"tr": "geçersiz isim — küçük harf ile başlamalı, sadece a-z 0-9 _ içerebilir",
                      "en": "invalid name — must start with a lowercase letter, only a-z 0-9 _ allowed"},
    "already_registered": {"tr": "{name}: zaten kayıtlı (aktif/kapalı/emekli)",
                            "en": "{name}: already registered (active/closed/retired)"},
    "conflicts_running": {"tr": "{name}: çalışan '{other}' session'ıyla çakışıyor "
                                 "(tarih-suffix'li isimler taban isme indirgenir: {other} → {name}) — "
                                 "farklı bir isim seçin ya da önce o session'ı devral/yeniden adlandırın",
                           "en": "{name}: conflicts with running session '{other}' "
                                 "(date-suffixed names reduce to their base: {other} → {name}) — "
                                 "pick a different name, or adopt/rename that session first"},
    "dir_not_found": {"tr": "{cwd}: dizin bulunamadı", "en": "{cwd}: directory not found"},
    "cwd_bad_chars": {"tr": "cwd geçersiz karakter içeriyor", "en": "cwd contains invalid characters"},
    "model_bad_chars": {"tr": "model geçersiz karakter içeriyor", "en": "model contains invalid characters"},
    "base_not_in_roster": {"tr": "{base}: roster'da yok — önce ana ismi ekleyin",
                            "en": "{base}: not in roster — register the base name first"},
    "newchat_start_failed": {"tr": "{new_name}: instance olarak kaydedildi ama başlatılamadı "
                                    "(gnome-terminal/DISPLAY sorunu olabilir) — Geçmiş sekmesinden 'Devam ettir' ile "
                                    "tekrar deneyin — kind={kind}",
                              "en": "{new_name}: recorded as an instance but failed to start "
                                    "(could be a gnome-terminal/DISPLAY issue) — retry with 'Resume' in the History "
                                    "tab — kind={kind}"},
    "diag_question_not_sent": {"tr": "{name}: oturum açıldı ama soru gitmedi ({reason}) — terminalini açıp ekrandaki "
                                     "diyaloğu geçin, soruyu elle yazın",
                               "en": "{name}: the session is open but the question was not sent ({reason}) — open its "
                                     "terminal, clear any dialog and type the question by hand"},
    "unknown_instance": {"tr": "{name}: instance kaydında yok", "en": "{name}: not in the instance registry"},
    "forget_running": {"tr": "{name}: çalışıyor — önce durdurun, sonra unutun",
                        "en": "{name}: running — stop it first, then forget it"},
    "missing_deps": {"tr": "eksik bağımlılık: {missing} — Ubuntu/Debian'da kurmak için: sudo apt install -y {missing}",
                      "en": "missing dependency: {missing} — install on Ubuntu/Debian with: sudo apt install -y {missing}"},
    "screen_locked_layout": {"tr": "ekran KİLİTLİ — layout kilitli ekranda bozuk çalışır (Mutter). "
                                    "Önce ekranın kilidini açın, sonra tekrar deneyin.",
                              "en": "screen is LOCKED — layout misbehaves on a locked screen (Mutter). "
                                    "Unlock the screen first, then retry."},
    "no_x11": {"tr": "X11 display bulunamadı (Wayland'da çalışmaz)",
               "en": "X11 display not found (doesn't work on Wayland)"},
    "resize_attached": {"tr": "{name}: oturuma bağlı bir terminal istemcisi var; boyutu onun penceresi belirler, mirror boyutlandırmaz",
                         "en": "{name}: a terminal client is attached; its window decides the size, the mirror will not resize"},
    "resize_bad_size": {"tr": "{name}: geçersiz boyut (sütun 20-500, satır 5-200)",
                         "en": "{name}: invalid size (columns 20-500, rows 5-200)"},
    "mirror_local": {"tr": "{name}: yerel session'ın zaten kendi terminal penceresi var (mirror yalnız uzak host "
                            "session'ları içindir); penceresi yoksa \"pencere aç\" kullanın",
                      "en": "{name}: a local session already has its own terminal window (mirror is for remote-host "
                            "sessions only); if it has none, use \"open window\""},
    "mirror_bad_target": {"tr": "{name}: geçersiz host/ad (harf, rakam, _ . - dışında karakter var)",
                           "en": "{name}: invalid host/name (characters other than letters, digits, _ . -)"},
    "mirror_launch_failed": {"tr": "{name}: mirror penceresi açılamadı (gnome-terminal/DISPLAY sorunu olabilir)",
                              "en": "{name}: couldn't open the mirror window (could be a gnome-terminal/DISPLAY issue)"},
    "not_active": {"tr": "{name}: roster/models.tsv'de aktif değil",
                    "en": "{name}: not active in roster/models.tsv"},
    "already_running": {"tr": "{name}: zaten çalışıyor", "en": "{name}: already running"},
    "start_no_proc": {"tr": "{name}: başlatma denendi ama proc görünmedi "
                             "(gnome-terminal/DISPLAY/kilit ekranı sorunu olabilir, tekrar deneyin) — kind={kind}",
                       "en": "{name}: start attempted but no process appeared "
                             "(could be gnome-terminal/DISPLAY, retry) — kind={kind}"},
    "start_died_early": {"tr": "{name}: başlatma BAŞARISIZ, oturum {secs} sn içinde öldü (ör. 'bu klasöre güveniyor musun?' "
                                "diyaloğu, bozuk ~/.claude.json ya da çökme); pane/diag.log'a bak — kind={kind}",
                          "en": "{name}: start FAILED, the session died within {secs}s (e.g. folder-trust dialog, broken "
                                "~/.claude.json or a crash); check the pane/diag.log — kind={kind}"},
    "start_trust_unregistered": {"tr": "{name}: klasör için güven diyaloğu çıktı ama klasör kayıtlı değil; "
                                       "otomatik 'Yes' seçilmedi, sahibe sor",
                                 "en": "{name}: folder-trust dialog appeared but the folder isn't registered; "
                                       "not auto-accepted, ask the owner"},
    "not_running": {"tr": "{name}: çalışmıyor", "en": "{name}: not running"},
    "ambiguous_name": {"tr": "{name}: birden fazla çalışan session bu isme indirgeniyor ({candidates}) — "
                              "hangisi hedeflenecek belirsiz, tam ismini kullanın",
                        "en": "{name}: more than one running session reduces to this name ({candidates}) — "
                              "ambiguous which one to target, use the exact name"},
    "unknown_host": {"tr": "{name}: kayıtlı bir uzak host değil", "en": "{name}: not a registered remote host"},
    "undefined": {"tr": "{name}: tanımsız", "en": "{name}: undefined"},
    "already_retired": {"tr": "{name}: zaten emekli", "en": "{name}: already retired"},
    "already_closed": {"tr": "{name}: zaten devre dışı", "en": "{name}: already disabled"},
    "retired_needs_reactivate": {"tr": "{name}: emekli — önce 'tekrar işe al', sonra kapatın",
                                  "en": "{name}: retired — reactivate first, then close"},
    "handover_reopen_failed": {"tr": "{name}: kapatıldı ama yeniden açılamadı "
                                      "(gnome-terminal/DISPLAY/kilit ekranı sorunu olabilir) — kind={kind}",
                                "en": "{name}: closed but couldn't reopen "
                                      "(could be a gnome-terminal/DISPLAY issue) — kind={kind}"},
    "name_in_use": {"tr": "{new_name}: zaten kullanılıyor (roster'da, instance kaydında ya da çalışıyor)",
                     "en": "{new_name}: already in use (in roster, in the instance registry, or currently running)"},
    "adopt_reopen_failed": {"tr": "{old_name}: kapatıldı ama '{new_name}' olarak yeniden açılamadı "
                                   "(gnome-terminal/DISPLAY/kilit ekranı sorunu olabilir) — kind={kind}",
                             "en": "{old_name}: closed but couldn't reopen as '{new_name}' "
                                   "(could be a gnome-terminal/DISPLAY issue) — kind={kind}"},
    "already_active": {"tr": "{name}: zaten aktif", "en": "{name}: already active"},
    "invalid_json": {"tr": "geçersiz JSON", "en": "invalid JSON"},
    "base_required": {"tr": "base gerekli", "en": "base is required"},
    "name_required": {"tr": "name gerekli", "en": "name is required"},
    "not_tmux_backed": {"tr": "{name}: tmux-backed değil (eski/bare session) — "
                              "terminal görünümü için handover/devral ile yeniden açın",
                         "en": "{name}: not tmux-backed (old/bare session) — "
                               "handover/adopt it to get a terminal view"},
    "no_conversation": {"tr": "{name}: bu CLI'nin (ör. düz shell) sürdürdüğü bir konuşma yok — "
                              "enjekte edilecek bir yanıt beklenmiyor",
                         "en": "{name}: this CLI (e.g. a plain shell) has no conversation to inject into"},
    "term_session_gone": {"tr": "{name}: tmux session artık yok (kapanmış olabilir)",
                           "en": "{name}: tmux session no longer exists (may have closed)"},
    "nested_not_foreground": {"tr": "{name}: {session} içinde ön planda değil (askıda ya da arka planda); yazılan kabukta çalışırdı, gönderilmedi",
                              "en": "{name}: not in the foreground inside {session} (suspended or background); the text would run in the shell, not sent"},
    "nested_unsupported": {"tr": "{name}: {session} içinde elle açılmış; bu eylem desteklenmiyor (terminalden elle yapın)",
                           "en": "{name}: started by hand inside {session}; this action is not supported (do it from the terminal)"},
    "term_mask_blocked": {"tr": "{name}: pane parola bekliyor olabilir (durum kesin değil), otomatik gönderim yapılmadı",
                           "en": "{name}: the pane may be waiting for a password (state not certain), automatic send skipped"},
    "invalid_key": {"tr": "geçersiz tuş", "en": "invalid key"},
    "invalid_range": {"tr": "geçersiz satır aralığı", "en": "invalid line range"},
    "window_already_attached": {"tr": "{name}: zaten bağlı {count} pencere var — ikincisi yeni bir session AÇMAZ, "
                                       "aynı ekranı aynalar (tmux pane'i istemcilere göre yeniden boyutlandırır). "
                                       "Pencereyi bulamıyorsanız önce masaüstlerine bakın; yine de istiyorsanız "
                                       "istek `force` ile gönderilmeli",
                                "en": "{name}: {count} window(s) already attached — a second one does NOT open a new "
                                      "session, it mirrors the same screen (and tmux resizes the pane to fit the "
                                      "clients). Check your other desktops first; send the request with `force` if "
                                      "you really want another one"},
    "term_raw_too_long": {"tr": "canlı yazma: tek seferde en fazla {limit} karakter gönderilebilir",
                           "en": "live typing: at most {limit} characters can be sent at once"},
    "mode_cycle_unsupported": {"tr": "{name}: {cli} CLI'ında canlı izin-modu değiştirme yok "
                                      "(Shift+Tab döngüsü sadece claude'da tanımlı)",
                               "en": "{name}: the {cli} CLI has no live permission-mode switching "
                                     "(the Shift+Tab cycle is only defined for claude)"},
    "mode_not_cyclable": {"tr": "{mode}: Shift+Tab döngüsüyle hedeflenemez (canlıyken sadece şunlar: {modes}) — "
                                 "diğer modlar için session'ı o modla yeniden başlatın",
                          "en": "{mode}: not reachable via the Shift+Tab cycle (live-changeable ones: {modes}) — "
                                "for other modes, restart the session with that mode"},
    "mode_cycle_unreachable": {"tr": "{name}: {mode} bu session'ın Shift+Tab döngüsünde yok — tam tur atıldı, "
                                      "başlangıç moduna ({current}) geri dönüldü, hiçbir şey değişmedi",
                               "en": "{name}: {mode} isn't in this session's Shift+Tab cycle — went a full loop and "
                                     "came back to the starting mode ({current}), nothing changed"},
    "mode_cycle_failed": {"tr": "{name}: {mode} moduna ulaşılamadı (şu an: {current}) — CLI'nin döngüsü bu "
                                 "session için farklı olabilir, terminalden elle Shift+Tab deneyin",
                           "en": "{name}: couldn't reach {mode} mode (currently: {current}) — this session's "
                                 "cycle may differ, try Shift+Tab manually from the terminal"},
    "gt_not_found": {"tr": "gnome-terminal-server çalışmıyor (zaten kapalı) — bir sonraki spawn otomatik açacak",
                      "en": "gnome-terminal-server isn't running (already down) — the next spawn will start it automatically"},
    "compact_unsupported_cli": {"tr": "{name}: compact şu an sadece claude CLI için destekleniyor",
                                 "en": "{name}: compact is currently only supported for the claude CLI"},
    "compact_no_jsonl": {"tr": "{name}: sıkıştıracak bir konuşma bulunamadı (jsonl yok)",
                          "en": "{name}: no conversation found to compact (no jsonl)"},
    "compact_send_failed": {"tr": "{name}: compact komutu gönderilemedi (tmux session gitmiş olabilir)",
                             "en": "{name}: failed to send the compact command (tmux session may be gone)"},
    "question_open": {"tr": "{name}: oturum bir diyalogda cevap bekliyor; mesaj diyaloğa yazılacağı için gönderilmedi. "
                            "Önce soruyu cevaplayın ya da kapatın.",
                      "en": "{name}: the session is waiting on a dialog; the message would be typed into it, so it "
                            "was not sent. Answer or dismiss the dialog first."},
    "secret_prompt": {"tr": "{name}: pane gizli girdi (parola) bekliyor; hiçbir şey yazılmadı.",
                      "en": "{name}: the pane is waiting for secret (password) input; nothing was typed."},
    "input_draft": {"tr": "{name}: giriş kutusunda gönderilmemiş yazılı metin var; komut ona ekleneceği için gönderilmedi. "
                          "Önce gönderin ya da silin.",
                    "en": "{name}: the input box holds a typed, unsent draft; the command would be appended to it, so it "
                          "was not sent. Submit or clear it first."},
    "send_busy": {"tr": "{name}: bu oturuma şu an başka bir compact/handover yazıyor; ikinci kez gönderilmedi.",
                  "en": "{name}: another compact/handover is already running for this session; nothing was sent."},
    "handover_send_failed": {"tr": "{name}: wrap-up mesajı gönderilemedi (tmux session gitmiş olabilir)",
                              "en": "{name}: failed to send the wrap-up message (tmux session may be gone)"},
    "handover_switch_blocked": {"tr": "{name}: model/effort geçişi güvenli bitmedi ({reason}); ekranda diyalog ya da "
                                      "yazılı taslak olabilir, wrap-up mesajı GÖNDERİLMEDİ (terminalden kontrol edin)",
                                 "en": "{name}: the model/effort switch did not finish safely ({reason}); a dialog or "
                                       "a typed draft may be on screen, the wrap-up message was NOT sent (check the "
                                       "terminal)"},
    "compact_timeout": {"tr": "{name}: compact {timeout:.0f}s içinde tamamlanmadı — session meşgul/kuyrukta "
                               "kalmış olabilir, birazdan kendiliğinden bitebilir, terminalden kontrol edin",
                         "en": "{name}: compact didn't finish within {timeout:.0f}s — the session may still be "
                               "busy/queued and finish on its own shortly, check its terminal"},
    "invalid_theme": {"tr": "geçersiz tema — system/light/dark olmalı",
                       "en": "invalid theme — must be system/light/dark"},
    "invalid_tunnel_protocol": {"tr": "geçersiz tünel protokolü, auto/http2/quic olmalı",
                                "en": "invalid tunnel protocol, must be auto/http2/quic"},
    "path_required": {"tr": "path gerekli", "en": "path is required"},
    "files_no_roots": {"tr": "{name}: bu session için erişilebilir bir klasör bulunamadı",
                        "en": "{name}: no accessible folder found for this session"},
    "files_forbidden": {"tr": "{name}: bu yol izin verilen klasörlerin dışında",
                         "en": "{name}: that path is outside the allowed folders"},
    "files_not_found": {"tr": "{name}: yol bulunamadı", "en": "{name}: path not found"},
    "files_too_large": {"tr": "{name}: dosya indirme sınırını aşıyor (>{limit_mb:.0f}MB)",
                         "en": "{name}: file exceeds the download size limit (>{limit_mb:.0f}MB)"},
    "filename_required": {"tr": "filename gerekli", "en": "filename is required"},
    "files_empty_upload": {"tr": "gönderilen dosya boş", "en": "uploaded file is empty"},
    "files_upload_incomplete": {"tr": "{name}: '{filename}' eksik geldi (bağlantı koptu), kaydedilmedi",
                                 "en": "{name}: '{filename}' arrived incomplete (connection dropped), not saved"},
    "files_upload_too_large": {"tr": "{name}: dosya yükleme sınırını aşıyor (>{limit_mb:.0f}MB)",
                                "en": "{name}: file exceeds the upload size limit (>{limit_mb:.0f}MB)"},
    "files_bad_filename": {"tr": "{name}: geçersiz ad", "en": "{name}: invalid name"},
    "files_exists": {"tr": "{name}: '{filename}' zaten var (üzerine yazmak için overwrite gönderin)",
                      "en": "{name}: '{filename}' already exists (send overwrite to replace it)"},
    "files_is_root": {"tr": "{name}: kök klasörün kendisi silinemez/adı değiştirilemez",
                       "en": "{name}: the root folder itself can't be deleted or renamed"},
    "files_target_exists": {"tr": "{name}: '{filename}' zaten var", "en": "{name}: '{filename}' already exists"},
    "files_io_error": {"tr": "{name}: {detail}", "en": "{name}: {detail}"},
    "files_bad_encoding": {"tr": "{name}: dosya UTF-8 değil ya da içerik geçersiz karakter taşıyor, kaydedilmedi (veri kaybı önlendi)",
                           "en": "{name}: file is not UTF-8 or content has invalid characters; not saved (prevents data loss)"},
    "new_name_required": {"tr": "new_name gerekli", "en": "new_name is required"},
    "folder_name_required": {"tr": "folder_name gerekli", "en": "folder_name is required"},
    "content_required": {"tr": "content gerekli", "en": "content is required"},
    "vscode_not_found": {"tr": "VS Code CLI (`code`) bu makinede bulunamadı",
                          "en": "VS Code CLI (`code`) not found on this machine"},
    "not_registered": {"tr": "{name}: roster'da kayıtlı değil", "en": "{name}: not in the roster"},
    "edit_while_running": {"tr": "{name}: çalışırken düzenlenemez — önce durdurun, sonra tekrar deneyin",
                            "en": "{name}: can't edit while running — stop it first, then try again"},
    "edit_warn_dir_not_found": {"tr": "'{cwd}' şu an mevcut değil — session bu klasörde başlatılmaya çalışıldığında başarısız olur",
                                 "en": "'{cwd}' doesn't exist yet — starting the session will fail until it does"},
    "edit_warn_orphans_history": {"tr": "eski klasörde ('{cwd}') gerçek bir konuşma geçmişi var — klasörü değiştirmek onu TAŞIMAZ, "
                                         "yeni klasörde sıfırdan başlar ve eski geçmiş bu proje adından bir daha erişilemez olur",
                                   "en": "the old folder ('{cwd}') has real conversation history — changing the folder does NOT move it, "
                                         "the new folder starts fresh and the old history becomes unreachable from this project name"},
    "no_snapshot": {"tr": "kaydedilmiş bir snapshot yok — önce 'Snapshot kaydet'e basın",
                     "en": "no saved snapshot yet — click 'Save snapshot' first"},
    "snapshot_not_found": {"tr": "bu snapshot artık geçmişte yok (silinmiş/budanmış olabilir)",
                            "en": "that snapshot is no longer in history (may have been pruned)"},
}


def _content_disposition(filename: str) -> str:
    """RFC 6266 indirme başlığı: filename= yalnız yazdırılabilir ASCII (başlık Latin-1 kodlanır; ş/ğ/ı güvenle `_`
    olur, bağlantı kopmaz), gerçek ad filename*=UTF-8'' ile yüzde-kodlu."""
    ascii_name = "".join(c if (32 <= ord(c) < 127 and c not in '"\\') else "_" for c in filename) or "download"
    return f'attachment; filename="{ascii_name}"; filename*=UTF-8\'\'{quote(filename)}'


def _err(lang: str, key: str, **kwargs) -> dict:
    tpl = ERR[key]["en" if lang == "en" else "tr"]
    return {"ok": False, "error": tpl.format(**kwargs), "code": key}   # code: makine-okur (TODO 1177), metin yerelleşebilir


def _msg(lang: str, key: str, **kwargs) -> str:
    """`_err()` ile AYNI şablon katalogunu (ERR) kullanan, ama `ok:False`
    sarmalamayan düz metin — engellemeyen/bilgilendirici uyarılar için
    (ör. `_edit_project()`'in `warnings` listesi)."""
    tpl = ERR[key]["en" if lang == "en" else "tr"]
    return tpl.format(**kwargs)


def _load_or_create_token() -> str:
    # 2026-10-07 (ucli review _7#L2): only the CREATE path below ever applied
    # 0600 — an EXISTING token file was trusted as-is, so one left
    # world-readable (a manual copy, an old backup, `tar` extracted with a
    # permissive umask) or swapped for a symlink would go unnoticed forever.
    # Checked every load (cheap, one lstat) rather than only once, so a file
    # that regresses to loose permissions later self-heals on the next read.
    try:
        if os.path.islink(TOKEN_FILE):
            diag_log("token_file_is_symlink", path=str(TOKEN_FILE))
        else:
            mode = os.stat(TOKEN_FILE).st_mode & 0o777
            if mode != 0o600:
                diag_log("token_file_mode_fixed", path=str(TOKEN_FILE), was=oct(mode))
                os.chmod(TOKEN_FILE, 0o600)
    except FileNotFoundError:
        pass
    os.makedirs(CLAUDEOPS_DIR, exist_ok=True)
    # kilit: ikinci üretici, ilkinin açtığı henüz boş dosyayı "bayat" sanıp silmesin (iki farklı token)
    with file_lock(TOKEN_FILE):
        try:
            with open(TOKEN_FILE, encoding="utf-8") as f:
                tok = f.read().strip()
                if tok:
                    return tok
        except FileNotFoundError:
            pass
        try:    # review R-10: boş/yarım token dosyası O_EXCL'i FileExistsError ile kırıp paneli kalıcı açılamaz yapıyordu
            if os.path.isfile(TOKEN_FILE) and not os.path.islink(TOKEN_FILE) and os.path.getsize(TOKEN_FILE) == 0:
                os.unlink(TOKEN_FILE)
                diag_log("token_file_empty_recreated", path=str(TOKEN_FILE))
        except OSError:
            pass
        tok = secrets.token_hex(24)
        # review R-3: O_NOFOLLOW + O_EXCL, so a (dangling) symlink planted at TOKEN_FILE is never written through
        fd = os.open(TOKEN_FILE, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
        with os.fdopen(fd, "w") as f:
            f.write(tok)
        return tok


_CLOUDFLARED_API = "https://api.github.com/repos/cloudflare/cloudflared/releases/latest"


def _cloudflared_asset(release: Any, arch: str) -> Optional[Tuple[str, str]]:
    """SAF: GitHub release JSON'undan `cloudflared-linux-<arch>` varlığının (indirme URL'si, sha256 hex) çifti; özet (`digest`
    alanı, `sha256:<hex>`) yoksa/biçimsizse None: doğrulanamayan ikili İNDİRİLMEZ (fail closed)."""
    import re as _re
    for a in (release.get("assets") or []) if isinstance(release, dict) else []:
        if isinstance(a, dict) and a.get("name") == f"cloudflared-linux-{arch}":
            m = _re.fullmatch(r"sha256:([0-9a-fA-F]{64})", str(a.get("digest") or ""))
            url = str(a.get("browser_download_url") or "")
            if m and url.startswith("https://github.com/cloudflare/cloudflared/releases/download/"):
                return url, m.group(1).lower()
    return None


def _sha256_file(path: str) -> str:
    import hashlib as _hl
    h = _hl.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _ensure_cloudflared() -> Optional[str]:
    """cloudflared'ı PATH'te bul; yoksa ~/.local/bin'e resmi binary'yi indir (Linux only —
    claudeops zaten gnome-terminal'e bağımlı, Mac/Windows kapsam dışı).

    Returns: çözümlenmiş binary yolu, ya da indirilemezse None.
    """
    found = shutil.which("cloudflared")
    if found:
        return found

    machine = platform.machine().lower()
    arch = {"x86_64": "amd64", "amd64": "amd64", "aarch64": "arm64", "arm64": "arm64"}.get(machine)
    if platform.system() != "Linux" or not arch:
        print(f"✗ cloudflared otomatik kurulamıyor ({platform.system()}/{machine}) — elle kurun: "
              "https://github.com/cloudflare/cloudflared/releases")
        return None

    dest_dir = os.path.expanduser("~/.local/bin")
    dest = os.path.join(dest_dir, "cloudflared")
    try:
        with urllib.request.urlopen(_CLOUDFLARED_API, timeout=20) as r:
            asset = _cloudflared_asset(json.loads(r.read().decode("utf-8")), arch)
    except Exception as e:
        print(f"✗ cloudflared sürüm bilgisi alınamadı ({e}) — elle kurun: https://github.com/cloudflare/cloudflared/releases")
        return None
    if asset is None:
        print("✗ cloudflared sürümünde sha256 özeti yok: doğrulanamayan ikili indirilmez — elle kurun: "
              "https://github.com/cloudflare/cloudflared/releases")
        return None
    url, want = asset
    print(f"cloudflared bulunamadı — indiriliyor: {url}")
    try:
        os.makedirs(dest_dir, exist_ok=True)
        # review R-6: indir -> sha256 + ELF/boyut kontrolü -> atomik rename; yarım/bozuk indirme mevcut dosyanın üstüne yazmaz
        tmp = f"{dest}.{os.getpid()}-{os.urandom(4).hex()}.part"      # tahmin edilemez ad: yerleştirilmiş symlink/eski yarım dosya yazılmaz
        try:
            urllib.request.urlretrieve(url, tmp)
            if _sha256_file(tmp) != want:
                raise RuntimeError("sha256 özeti uyuşmuyor (indirme bozuk ya da değiştirilmiş)")
            with open(tmp, "rb") as f:
                magic = f.read(4)
            if magic != b"\x7fELF" or os.path.getsize(tmp) < 1_000_000:
                raise RuntimeError("indirilen dosya geçerli bir çalıştırılabilir değil")
            os.chmod(tmp, 0o755)
            os.replace(tmp, dest)
        finally:
            if os.path.exists(tmp):
                os.unlink(tmp)
        print(f"✓ cloudflared kuruldu: {dest}")
        return dest
    except Exception as e:
        print(f"✗ cloudflared indirilemedi ({e}) — elle kurun: https://github.com/cloudflare/cloudflared/releases")
        return None


def _start_tunnel(port: int, cloudflared_path: str = "cloudflared", timeout: float = 20.0):
    """cloudflared quick tunnel başlat (login gerekmez, URL her seferinde random).

    Returns (proc, url_or_None). Süreç kalıcıdır — çağıran server_close/finally'de
    terminate etmeli, yoksa cloudflared orphan kalır.
    """
    os.makedirs(CLAUDEOPS_DIR, exist_ok=True)
    log_f = open(TUNNEL_LOG, "w")
    proc = subprocess.Popen(
        [cloudflared_path, "tunnel", "--url", f"http://127.0.0.1:{port}"],
        stdout=log_f, stderr=subprocess.STDOUT,
    )
    deadline = time.monotonic() + timeout
    url = None
    while time.monotonic() < deadline:
        try:
            with open(TUNNEL_LOG) as f:
                text = f.read()
            m = _TUNNEL_URL_RE.search(text)
            # URL api.trycloudflare.com'dan gelir; edge'e (7844) gerçek bağlantı "Registered tunnel connection" ile belli olur.
            # Yalnız URL'e güvenmek çıkış ağı 7844'ü kesen ortamda ölü URL (Error 1033) verir.
            if m and _TUNNEL_REGISTERED in text:
                url = m.group(0)
                break
        except FileNotFoundError:
            pass
        if proc.poll() is not None:
            break  # cloudflared erken çıktı — muhtemelen hata
        time.sleep(0.5)
    return proc, url


def _tunnel_failure(proc, url) -> str:
    """TBD#62 (SAF): tünel kullanılabilir mi? "" = evet; aksi halde kısa hata metni (URL yok / cloudflared çıktı)."""
    if proc is not None and proc.poll() is not None:
        return f"cloudflared çıktı (kod {proc.returncode})"
    if not url:
        return "tünel URL'i alınamadı ya da cloudflared edge'e bağlanamadı (çıkış ağı 7844'e izin vermiyor olabilir)"
    return ""


def _find_running(name: str) -> list:
    """Tam isim VEYA base eşleşmesiyle çalışan session'ları bul — sadece salt-okunur
    metadata çözümlemesi için (`_files_resolve`: aynı base'i paylaşanların cwd/cli'si
    aynı). Yıkıcı/tekil-hedefli çağrılar `_find_running_for_action` kullanmalı;
    "zaten çalışıyor"/"açıldı mı" soruları ise TAM isme bakar (`_start`, `_wait_stable`).
    """
    return [s for s in find_sessions(measure_cpu=False) if s.name == name or s.base == name]


def _recheck_targets(name: str, exact: bool = False) -> Optional[list]:
    """Kilit İÇİNDE hedefi YENİDEN çözer (TODO 1005, gpt-6 R06): hedef `guard_lock` öncesi çözülüyor, bekleme sırasında oturum
    kapanıp pid yeniden kullanılmış/başka oturum açılmış olabilir. `find_sessions()` canlı /proc taramasıdır, bu yüzden isimle
    yeniden çözmek yeter. Dönen: o ANKİ gerçek hedef listesi (boş olabilir: zaten gitti); belirsizleştiyse (ya da `exact`
    isteniyor ama tam eşleşme yok) None: çağıran HİÇBİR ŞEY öldürmez."""
    kind, now = _find_running_for_action(name)
    if kind == "ambiguous" or (exact and kind != "exact"):
        return None
    return list(now or [])


_SCAN_LOCK = threading.Lock()
_scan_last: Optional[tuple] = None  # (taramanın başladığı monotonic an, find_sessions sonucu)


def _shared_find_sessions(since: float) -> list:
    """`find_sessions(measure_cpu=False)` tek-uçuş (R-B2a-4): `since`ten SONRA başlamış bir tarama varsa onun sonucu (çağıranın
    kendi taramasıyla aynı tazelik), yoksa kilit altında yeni tarama. Soğuk önbellekte eşzamanlı N çözüm tek tarama yapar;
    sıralı çağrılar ayrı tarar. Liste paylaşılır: çağıran DEĞİŞTİRMEZ (yalnız süzer)."""
    global _scan_last
    with _SCAN_LOCK:
        last = _scan_last
        if last is not None and last[0] > since:
            return last[1]
        started = time.monotonic()
        sessions = find_sessions(measure_cpu=False)
        _scan_last = (started, sessions)
        return sessions


def _find_running_for_action(name: str, cli: Optional[str] = None) -> tuple:
    """`_find_running`'in TEKİL-HEDEFLİ/yıkıcı çağrılar (stop/retire/close/
    handover/compact/adopt/terminal-routing) için güvenli hâli.

    KRİTİK CANLI OLAY (2026-09-14): `_find_running`'in base-fallback'i
    (yukarıdaki docstring — `hc58`+`hc` gibi geçiş durumlarında BİLEREK var)
    bu çağırıcılarda YANLIŞ araç oldu — bir session'ı ("cops") kapatmak, base'i
    AYNI "cops"a indirgenen BAMBAŞKA canlı bir session'ı ("cops20260914_1",
    tarih+çakışma suffix'i, o an açık bir konuşmanın kendisi) da öldürdü.
    Coexistence-suffix (aynı base'i BİLEREK aynı anda YAŞATMAK için var) ile
    base-collapsing (aynı base'i AYNI proje SAYMAK için var) burada doğrudan
    çelişiyordu — ikisi birlikte yaşarken birini hedeflemek ikisini de hedef
    seçiyordu.

    Fark: ÖNCE tam-isim eşleşmesi denenir (varsa TEK doğru cevap budur, base'e
    hiç bakılmaz). Tam eşleşme yoksa base'e düşülür — AMA birden fazla canlı
    proc AYNI base'e düşüyorsa (asıl belirsizlik) sessizce hepsini/birini
    seçmek yerine "ambiguous" döner, çağıran kullanıcıya tam isim sorar.

    Returns: (kind, sessions) — kind: "exact" | "unique_base" | "ambiguous" | "none".
    "ambiguous" hariç HER zaman `sessions` güvenle hedeflenebilir (tam liste,
    tek bir proje/başka bir session'ı KARIŞTIRMADAN).

    2026-10-06 (K-03, TODO.md): "unique_base" dalının KENDİSİ hâlâ eksikti —
    tam isim eşleşmesi yoksa VE base'e TEK bir proc düşüyorsa, o proc exact
    ile AYNI şekilde hedeflenebiliyordu, 2026-09-15 fix'i sadece 2+ eşleşmeyi
    ("ambiguous") kapatmıştı. Canlı olay (2026-09-14): blueprint `cops`
    durmuş/Registered'ken, KAYITLI bir instance olan `cops20260914_1` (açık
    bir konuşma) tek canlı proc olduğu için "cops"u hedefleyen bir aksiyon
    (Kapat/Emekli/Stop/Handover/Compact) ONU kill'e taşıdı. Fix: base-adayı
    `s`'nin KENDİ (tam) adı `instances.json`'da KAYITLIYSA (kendi ayrı
    coexistence-suffix'li kimliği varsa) base-fallback'ten ÇIKAR — sadece
    hiç kayıtlı olmayan/legacy proc'lar (ör. `hc58`, suffix sistemi
    2026-06-28'de kaldırılmadan kalma) base-fallback'ten bulunabilsin."""
    sessions = _shared_find_sessions(time.monotonic())
    if cli:
        sessions = [s for s in sessions if s.cli == cli]
    exact = [s for s in sessions if s.name == name]
    if exact:
        return "exact", exact
    # Çok kullanıcı (authorizer kayıtlı): yetki İSTEKTEKİ ada verilir; taban ad geri düşüşü `x`in sahibine kayıtsız `x7`yi
    # açardı. Yalnız tam ad (kapalı yön); belirsizlik hatası da aday adları sızdırmasın diye "none".
    from .. import authz as _az
    if _az.has_authorizer():
        return "none", []
    base_matches = [
        s for s in sessions
        if s.base == name and inst_mod.get_instance(s.name) is None
    ]
    if len(base_matches) > 1:
        return "ambiguous", base_matches
    if base_matches:
        return "unique_base", base_matches
    return "none", []


# saniye — bir kere "çalışıyor" görülmek YETMEZ, o kadar süre KESİNTİSİZ ayakta
# kalmalı sayılsın. 2026-08-27 saseppr'da canlı bulundu: eski kod tek bir anlık
# görüşü "opened=True" sayıyordu — resume-guard hatasıyla saniyeler içinde ölen
# bir proc'u (bkz. [[resume-deferred-tool-marker]]) YANLIŞLIKLA başarı sayabilirdi
# (poll aralığı 1s'yle tam çakışırsa). Kullanıcı: "açıldı 5sn durmadan gitti ise
# yine hata desin."
STABLE_SECONDS = 5.0


def _wait_stable(name: str, timeout: float, stable_for: float = STABLE_SECONDS) -> bool:
    """`name` `timeout` saniye içinde belirip en az `stable_for` saniye KESİNTİSİZ
    çalışır durumda kalırsa True. Görünüp kaybolmayı (flash-then-die) sıfırlar,
    hiç kaybolmadan sonuna kadar giderse de True döner (deadline erken kesmesin)."""
    deadline = time.monotonic() + timeout
    first_seen = None
    while True:
        now = time.monotonic()
        # Tam isim: base'e bakılsaydı blueprint açılırken çalışan kendi instance'ı
        # (cops20260918) "cops açıldı" sayılırdı.
        if any(s.name == name for s in find_sessions(measure_cpu=False)):
            if first_seen is None:
                first_seen = now
            elif now - first_seen >= stable_for:
                return True
        else:
            first_seen = None
        if now >= deadline:
            return False
        time.sleep(1.0)


EARLY_DEATH_SECONDS = 10.0


def _died_within(name: str, seconds: float) -> bool:
    """Oturum `seconds` sn içinde kaybolursa True (sessiz ölüm; `_wait_stable` bir kez görüp saymıştı)."""
    deadline = time.monotonic() + max(0.0, seconds)
    while time.monotonic() < deadline:
        if not any(s.name == name for s in find_sessions(measure_cpu=False)):
            return True
        time.sleep(1.0)
    return not any(s.name == name for s in find_sessions(measure_cpu=False))


def _read_tsv_raw(path: str) -> list:
    """path'i YORUM DAHİL satır listesi olarak oku: [{"name","rest":[...],"active":bool}].

    models.tsv/roster.tsv'de kapalı/emekli girdiler `#isim\\t...` şeklinde yorumlanır
    (guard/roster.py bunları hiç görmez) — retire/reactivate için ham erişim gerekiyor.
    """
    rows = []
    from .. import statedocs
    statedocs.shadow_tsv(path)                 # elle/bash düzenlemeler dahil değişince DB gölgesi eşitlenir
    try:
        with open(path, encoding="utf-8") as f:
            lines = f.readlines()
    except FileNotFoundError:
        return rows
    for line in lines:
        core = line.rstrip("\n")
        stripped = core.strip()
        if not stripped:
            continue
        active = not stripped.startswith("#")
        bare = stripped[1:] if not active else stripped
        parts = bare.strip().split("\t")
        if not parts or not parts[0]:
            continue
        rows.append({"name": parts[0], "rest": parts[1:], "active": active})
    return rows


def _fleet_status() -> dict:
    """İsim → {"cwd","model","state"} — state: active / closed (KAPALI) / retired (EMEKLİ).

    KAPALI  = roster.tsv'de aktif ama models.tsv'de yorumlu (guard açmaz, cwd hâlâ bilinir).
    EMEKLİ  = ikisinde de yorumlu (eski suffix-döneminden tam çıkarılmış isimler).
    """
    # DATA-04: yinelenen adda İLK satır geçer (eskiden dict son satırı alıyordu; `_toggle_comment`/`_replace_tsv_line`
    # ilkini değiştirdiği için retire/close/reactivate sessizce etkisiz kalabiliyordu)
    models_raw = _first_rows(_read_tsv_raw(MODELS_TSV))
    roster_raw = _first_rows(_read_tsv_raw(ROSTER_TSV))

    result = {}
    for name, mrow in models_raw.items():
        rrow = roster_raw.get(name)
        if rrow is None:
            continue  # cwd bilinmiyor — gösterilemez
        cwd = rrow["rest"][0] if rrow["rest"] else ""
        # roster.tsv'ye elle/register edilirken trailing slash'lı girilmiş olabilir
        # (`.../XX_rust_unified_cli_design/`); canlı bir instance'ın cwd'si ise
        # `find_sessions()`'ın `os.readlink(/proc/pid/cwd)`'inden gelir ve trailing
        # slash HİÇBİR ZAMAN taşımaz. Aynı gerçek dizin iki FARKLI string olarak
        # panele gidiyordu — Running tab'ın `groupByCwd`'i (webui, saf string eşitliği)
        # blueprint'in kendi satırını instance'larından AYRI bir "klasör" grubuna
        # düşürüyordu (canlı bulundu, 2026-09-19: "rustagentppr" ve
        # "rustagentppr20260919"/"_1" aynı dizinde ama Running'de iki ayrı grup
        # gibi görünüyordu). Tek kaynakta normalize etmek (`os.path.normpath`,
        # dosyaya DOKUNMUYOR, sadece string) bu fonksiyonun HER çağıranını düzeltir.
        if cwd:
            cwd = os.path.normpath(cwd)
        model = mrow["rest"][0] if mrow["rest"] else ""
        cli = rrow["rest"][2] if len(rrow["rest"]) >= 3 and rrow["rest"][2] in PROVIDERS else DEFAULT_CLI
        if mrow["active"] and rrow["active"]:
            state = "active"
        elif not mrow["active"] and not rrow["active"]:
            state = "retired"
        else:
            state = "closed"
        result[name] = {"cwd": cwd, "model": model, "cli": cli, "state": state}
    return result


def _all_known_names() -> set:
    """roster.tsv'deki (aktif/kapalı/emekli FARK ETMEZ) TÜM isimler + şu an çalışan
    TÜM proc isimleri/base'leri — yeni chat ismi üretirken çakışma kontrolü için."""
    names = {r["name"] for r in _read_tsv_raw(ROSTER_TSV) if r["name"] != "name"}
    names |= set(inst_mod.view_instances())
    for s in find_sessions(measure_cpu=False):
        names.add(s.name)
        names.add(s.base)
    return names


def _generate_new_chat_name(base: str) -> str:
    """`<base><bugünün tarihi>`, çakışırsa `_1`, `_2`... ekler.

    Kullanıcının kendi elle-açma alışkanlığıyla aynı desen (trino20260823,
    mo20260813_1 gibi — ListAgents'ta görülen). Fark: burada OTOMATİK üretilip
    roster.tsv'ye de kaydediliyor → artık invisible/unmanaged kalmıyor.
    """
    date_suffix = datetime.date.today().strftime("%Y%m%d")
    known = _all_known_names()
    candidate = f"{base}{date_suffix}"
    if candidate not in known:
        return candidate
    i = 1
    while f"{candidate}_{i}" in known:
        i += 1
    return f"{candidate}_{i}"


def _atomic_write_text(path: str, content: str) -> None:
    """`roster.tsv`/`models.tsv` gibi kritik config dosyalarını YARIM/bozuk
    yazımdan korur (VERİ KAYBI RİSKİ, 2026-09-14 fix — bkz. TODO.md): eskiden
    her çağıran kendi `open(path, "w")`'unu doğrudan yapıyordu, bu TRUNCATE-
    ÖNCE-YAZ deseni `ThreadingHTTPServer` altında eşzamanlı iki istek ya da
    yazma ortasında kesilen bir process karşısında dosyayı bozuk/yarım
    bırakabilirdi. Geçici dosyaya aynı dizinde yazıp `os.replace` ile atomik
    taşır (POSIX'te `rename(2)` — ya eski içerik ya yeni içerik görülür,
    ARADA hiçbir okuyucu yarım dosya görmez)."""
    d = os.path.dirname(path) or "."
    fd, tmp_path = tempfile.mkstemp(dir=d, prefix=".tmp-", suffix=".tsv")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(content)
            f.flush()
            os.fsync(f.fileno())            # replace'ten ÖNCE kalıcı: güç kesilirse boş/yarım roster/models kalmasın (review cops 9 Kas)
        os.replace(tmp_path, path)
        try:                                 # rename'in kendisi de kalıcı olsun (dizin girdisi)
            dfd = os.open(d, os.O_RDONLY)
            try:
                os.fsync(dfd)
            finally:
                os.close(dfd)
        except OSError:
            pass
    except BaseException:
        try:
            os.unlink(tmp_path)
        except OSError:
            pass
        raise
    from .. import statedocs
    statedocs.shadow_tsv(path, force=True)     # SQLite gölge kopya (dosya doğruluk kaynağı)


def _first_rows(rows: list) -> dict:
    """{ad: satır}, yinelenen adda İLK satır (yazıcılar `_toggle_comment`/`_replace_tsv_line` ile aynı kural)."""
    out: dict = {}
    for r in rows:
        if r["name"] != "name":
            out.setdefault(r["name"], r)
    return out


def _append_tsv_line(path: str, fields: list) -> None:
    """path'e yeni bir satır ekle (trailing-newline güvenli), `_roster_lock` altında (oku-ekle-yaz kaybolmasın)."""
    with _roster_lock(path):
        _append_tsv_line_unlocked(path, fields)


def _append_tsv_line_unlocked(path: str, fields: list) -> None:
    try:
        with open(path, encoding="utf-8") as f:
            content = f.read()
    except FileNotFoundError:
        content = ""
    if content and not content.endswith("\n"):
        content += "\n"
    content += "\t".join(fields) + "\n"
    _atomic_write_text(path, content)


_NAME_VALID_RE = re.compile(r"^[a-z][a-z0-9_]*$")


def _tsv_unsafe(value: str) -> bool:
    """roster.tsv/models.tsv alanında sekme ya da satır sonu: sahte satır/sütun yazar (TBD#374 S3)."""
    return any(c in value for c in "\t\n\r")


def _register_project(name: str, cwd: str, model: str = "", cli: str = "", lang: str = "tr") -> dict:
    """UI'den yeni proje kaydı — roster.tsv+models.tsv'ye ekler, SPAWN ETMEZ.

    Sonra normal "+ Ekle" listesinden başlatılır (mevcut trino/oiso/line elle-ekleme
    akışının UI karşılığı).
    """
    name = name.strip()
    if not _NAME_VALID_RE.match(name):
        return _err(lang, "invalid_name")
    # Çakışma kaynağını AYIRT ET (2026-08-25): "cops" kaydı, o an çalışan
    # "cops20260824" yüzünden reddedilmişti (Session.base tarih-suffix'i indirger)
    # ama genel "zaten kayıtlı (aktif/kapalı/emekli)" mesajı kullanıcıyı roster'da
    # olmayan bir kaydı aramaya yolladı. Roster-çakışması ile çalışan-proc
    # çakışması artık ayrı mesajlar.
    roster_names = {r["name"] for r in _read_tsv_raw(ROSTER_TSV) if r["name"] != "name"}
    if name in roster_names:
        return _err(lang, "already_registered", name=name)
    if inst_mod.get_instance(name) is not None:
        return _err(lang, "name_in_use", new_name=name)
    for s in find_sessions(measure_cpu=False):
        if name in (s.name, s.base):
            return _err(lang, "conflicts_running", name=name, other=s.name)
    cwd = os.path.expanduser(cwd.strip())
    if not cwd or not os.path.isdir(cwd):
        return _err(lang, "dir_not_found", cwd=cwd or ("(boş)" if lang != "en" else "(empty)"))
    if _tsv_unsafe(cwd):
        return _err(lang, "cwd_bad_chars")
    chosen_cli = cli.strip() if cli.strip() in PROVIDERS else DEFAULT_CLI
    chosen_model = model.strip() or default_model_for(get_provider(chosen_cli))
    if _tsv_unsafe(chosen_model):
        return _err(lang, "model_bad_chars")
    with _roster_lock(ROSTER_TSV):      # denetim + iki ekleme tek kilitte: eşzamanlı iki kayıt aynı adı iki kez yazmasın
        if any(r["name"] == name for r in _read_tsv_raw(ROSTER_TSV)):
            return _err(lang, "already_registered", name=name)
        _append_tsv_line(ROSTER_TSV, [name, cwd, chosen_model, chosen_cli])
        _append_tsv_line(MODELS_TSV, [name, chosen_model])
    return {"ok": True}


def _edit_project(name: str, new_name: str, new_cwd: str, new_model: str = "",
                   new_cli: str = "", lang: str = "tr") -> dict:
    """Kayıtlı (DURMUŞ) bir projenin isim/klasör/model'ini roster.tsv+models.tsv'de
    YERİNDE değiştirir (aktif/kapalı/emekli `#` durumu KORUNUR, `_replace_tsv_line`).

    Kullanıcı kararı (2026-09-08): proje ÇALIŞIYORSA reddedilir — canlı process'in
    cwd/isim'i kill+respawn olmadan değişemez, önce durdursun. İsim için
    `_register_project` ile AYNI yapısal kontroller (geçerlilik + çakışma —
    uniqueness sistem genelinde `(host,name)` kimliğinin temeli, esnetilemez).
    Klasör için YAPISAL bir kısıt YOK — "ne isterse yapsın" — sadece olmayan
    klasör ya da eski klasördeki artık erişilemez hale gelecek konuşma geçmişi
    (provider-agnostic `resolve_resume_id()` ile tespit) `warnings` listesinde
    dönüyor, kaydı ENGELLEMİYOR."""
    name = name.strip()
    roster_rows = {r["name"]: r for r in _read_tsv_raw(ROSTER_TSV) if r["name"] != "name"}
    old = roster_rows.get(name)
    if old is None:
        return _err(lang, "not_registered", name=name)
    for s in find_sessions(measure_cpu=False):
        if name in (s.name, s.base):
            return _err(lang, "edit_while_running", name=name)

    new_name = new_name.strip()
    if not _NAME_VALID_RE.match(new_name):
        return _err(lang, "invalid_name")
    if new_name != name:
        if new_name in roster_rows:
            return _err(lang, "already_registered", name=new_name)
        if inst_mod.get_instance(new_name) is not None:
            return _err(lang, "name_in_use", new_name=new_name)
        for s in find_sessions(measure_cpu=False):
            if new_name in (s.name, s.base):
                return _err(lang, "conflicts_running", name=new_name, other=s.name)

    new_cwd = os.path.expanduser(new_cwd.strip())
    if not new_cwd:
        return _err(lang, "dir_not_found", cwd="(boş)" if lang != "en" else "(empty)")
    if _tsv_unsafe(new_cwd):
        return _err(lang, "cwd_bad_chars")

    old_cwd = old["rest"][0] if old["rest"] else ""
    old_cli = old["rest"][2] if len(old["rest"]) >= 3 and old["rest"][2] in PROVIDERS else DEFAULT_CLI
    chosen_cli = new_cli.strip() if new_cli.strip() in PROVIDERS else old_cli
    chosen_model = new_model.strip() or default_model_for(get_provider(chosen_cli))
    if _tsv_unsafe(chosen_model):
        return _err(lang, "model_bad_chars")

    warnings = []
    if not os.path.isdir(new_cwd):
        warnings.append(_msg(lang, "edit_warn_dir_not_found", cwd=new_cwd))
    if new_cwd != old_cwd:
        try:
            has_history = bool(get_provider(old_cli).resolve_resume_id(old_cwd))
        except Exception:
            has_history = False
        if has_history:
            warnings.append(_msg(lang, "edit_warn_orphans_history", cwd=old_cwd))

    with _roster_lock(ROSTER_TSV):      # iki TSV tek kritik bölgede (WEB-08)
        # Yukarıdaki denetim kilitsizdi: arada başka kayıt/düzenleme `new_name`i almış ya da `name`i değiştirmiş olabilir (W5)
        names = {r["name"] for r in _read_tsv_raw(ROSTER_TSV)}
        if name not in names:
            return _err(lang, "not_registered", name=name)
        if new_name != name:
            if new_name in names:
                return _err(lang, "already_registered", name=new_name)
            # roster'dan ÖNCE: burada hata (kilit meşgul, bozuk belge) olursa hiçbir şey değişmemiş olur;
            # sonraki TSV yazımı düşerse yeniden deneme tutarlı hâle getirir
            inst_mod.rename_blueprint(name, new_name)
        _replace_tsv_line(ROSTER_TSV, name, [new_name, new_cwd, chosen_model, chosen_cli])
        _replace_tsv_line(MODELS_TSV, name, [new_name, chosen_model])
    return {"ok": True, "name": new_name, "warnings": warnings}


def _blueprint_cwds(fleet: dict) -> Dict[str, str]:
    """Blueprint adayı roster satırları (tarihli/türev isimli eski instance satırları hariç)."""
    return {n: i["cwd"] for n, i in fleet.items() if not inst_mod.DERIVED_NAME_RE.match(n)}


def _host_from_qs(qs: dict) -> str:
    """Sorgu dizgesinden `host` (boş/yok = yerel host). 12 uçta tekrarlanan çözümleme tek yerde."""
    return (qs.get("host") or [LOCAL_HOST_NAME])[0].strip() or LOCAL_HOST_NAME


def _host_from_body(data: dict) -> str:
    """JSON gövdesinden `host` (boş/yok = yerel host)."""
    return str(data.get("host") or LOCAL_HOST_NAME).strip() or LOCAL_HOST_NAME


def _new_chat_source(name: str, fleet: dict) -> Optional[tuple]:
    """(blueprint|None, önek, cwd, cli, model) — yeni sohbetin neyden türeyeceği.

    Bir instance satırından tıklanırsa onun blueprint'inden türer; tarihi olduğu gibi
    soneke eklemek kendi üstüne katlanırdı ("saseppr20260827_120260827", 2026-08-27)."""
    rec = None if name in fleet else inst_mod.get_instance(name)
    if rec is not None:
        bp = rec.get("blueprint")
        info = fleet.get(bp) if bp else None
        if info:
            return bp, bp, info["cwd"], info["cli"], info["model"]
        return bp, Session(name=name, pid=0).base or name, rec["cwd"], rec["cli"], rec["model"]
    info = fleet.get(name)
    if info is None:
        return None
    if inst_mod.DERIVED_NAME_RE.match(name):
        bp = inst_mod.infer_blueprint(name, info["cwd"], _blueprint_cwds(fleet))
        if bp:
            b = fleet[bp]
            return bp, bp, b["cwd"], b["cli"], b["model"]
        return None, Session(name=name, pid=0).base or name, info["cwd"], info["cli"], info["model"]
    return name, name, info["cwd"], info["cli"], info["model"]


_NEW_CHAT_NAME_LOCK = threading.Lock()     # ad üretimi + instance kaydı tek adım (eşzamanlı iki new-chat aynı adı seçmesin)


def _new_chat(base: str, model: str = "", permission_mode: str = "", effort: str = "",
              cli: str = "", lang: str = "tr", cli_opts: Optional[dict] = None) -> dict:
    """`base`'in blueprint'inden YENİ, otomatik-isimli (tarih[+_N]) bir instance başlat.

    Var olan session'lara DOKUNMAZ. Roster'a satır YAZMAZ — instance kaydına girer,
    durdurulunca Kayıtlı'ya değil Geçmiş'e düşer."""
    src = _new_chat_source(base, _fleet_status())
    if src is None:
        return _err(lang, "base_not_in_roster", base=base)
    blueprint, prefix, cwd, src_cli, src_model = src
    chosen_cli = cli.strip() if cli.strip() in PROVIDERS else src_cli
    # bkz. _start()'taki aynı fix'in yorumu — cli değiştiyse eski model
    # yanlış provider'ın modeli olur, yeni cli'nin kendi varsayılanına düşülmeli.
    chosen_model = model.strip() or (resolved_model_for(get_provider(chosen_cli), src_model) if chosen_cli == src_cli
                                      else default_model_for(get_provider(chosen_cli)))
    clean_opts: dict = {}
    if cli_opts:   # bkz. _start(): kabul etmeyen provider / geçersiz seçenek = reddet, instance kaydı AÇILMADAN
        prov = get_provider(chosen_cli)
        if not getattr(prov, "accepts_cli_opts", False):
            return {"ok": False, "error": f"{chosen_cli}: başlatma seçeneği desteklenmiyor"}
        clean_opts, opt_err = prov.validate_cli_opts(cli_opts)
        if opt_err:
            return {"ok": False, "error": opt_err}
    chosen_mode = permission_mode.strip() or "auto"
    chosen_effort = effort.strip() or default_effort_for(get_provider(chosen_cli))
    with _NEW_CHAT_NAME_LOCK:
        new_name = _generate_new_chat_name(prefix)
        inst_mod.record_instance(new_name, blueprint=blueprint, cwd=cwd, cli=chosen_cli, model=chosen_model,
                                 permission_mode=chosen_mode, effort=chosen_effort, origin="new_chat",
                                 **({"cli_opts": clean_opts} if clean_opts else {}))
    spawned = False
    try:
        with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
            kind = spawn_session(
                name=new_name,
                cwd=cwd,
                model=chosen_model,
                display=detect_display(),
                permission_mode=chosen_mode,
                effort=chosen_effort,
                force_new=True,
                cli=chosen_cli,
                cli_opts=clean_opts or None,
            )
            spawned = True
            opened = _wait_stable(new_name, timeout=HANDOVER_PROC_WAIT_SECONDS)
    except TimeoutError as e:
        if not spawned:   # kilit alınamadı: süreç hiç başlamadı, kayıt geride KALMASIN (spawn sonrası zaman aşımında süreç yetim kalmasın diye kayıt korunur)
            inst_mod.forget_instance(new_name)
        return {"ok": False, "error": str(e)}
    except ValueError as e:   # ör. seçilen hizmetin anahtarı yok: spawn reddedildi, instance kaydı geride KALMASIN
        inst_mod.forget_instance(new_name)
        return ucli_cost.refusal(e)
    except Exception as e:   # beklenmeyen hata (ör. OSError): spawn başlamadıysa kayıt geride KALMASIN
        if not spawned:
            inst_mod.forget_instance(new_name)
        return {"ok": False, "error": f"{type(e).__name__}: {e}"}
    if not opened:
        return _err(lang, "newchat_start_failed", new_name=new_name, kind=kind)
    return {"ok": True, "name": new_name, "kind": kind}


def _roster_lock(path: str):
    """WEB-08: roster.tsv/models.tsv oku-değiştir-yaz bölgesi `<dir>/roster.lock` altında (`atomic_json.roster_lock`:
    `cops close`/`migrate-instances` ile AYNI kilit, yeniden girilebilir)."""
    from ..atomic_json import roster_lock
    return roster_lock(path)


def _toggle_comment(path: str, name: str, want_active: bool) -> bool:
    """path'te `name` girdisinin satırını bul, want_active'e göre baştaki '#' ekle/kaldır.

    Satır bulunup değiştirildiyse True. Diğer satırlara/whitespace'e dokunmaz.
    """
    with _roster_lock(path):
        return _toggle_comment_unlocked(path, name, want_active)


def _find_tsv_line(lines: list, name: str):
    """Ortak satır bulucu (review R-2: iki kopya vardı): ilk alanı `name` olan ilk satır -> (indeks, yorumlu mu, `#`siz satır) ya da None.
    NOT: `close.py` (`comment_out_models`) BİLEREK ayrı bir biçim yazar (`#<satır>\t# CLOSED` işareti: panelin duraklat/emekli
    yorumundan ayırt etmek için, `is_closed_in_models`/`uncomment_models` bu işarete dayanır); iki biçim birleştirilmez."""
    for i, line in enumerate(lines):
        core = line.rstrip("\n")
        is_commented = core.startswith("#")
        bare = core[1:] if is_commented else core
        if bare.strip().split("\t", 1)[0] == name:
            return i, is_commented, bare
    return None


def _toggle_comment_unlocked(path: str, name: str, want_active: bool) -> bool:
    try:
        with open(path, encoding="utf-8") as f:
            lines = f.readlines()
    except FileNotFoundError:
        return False
    hit = _find_tsv_line(lines, name)
    if hit is None:
        return False
    i, _was_commented, bare = hit
    lines[i] = (bare if want_active else "#" + bare) + "\n"
    _atomic_write_text(path, "".join(lines))
    return True


def _replace_tsv_line(path: str, name: str, fields: list) -> bool:
    """`_toggle_comment()` ile AYNI find-by-first-field deseni, ama `#` durumunu
    değiştirmek yerine satırın ALANLARINI `fields` ile değiştirir (aktif/kapalı/emekli
    durumu KORUNUR). `fields[0]` eskisinden FARKLI olabilir — bu, tek bir çağrıda
    rename'i de kapsar (satır hâlâ ESKİ `name`'e göre bulunur, sadece içeriği değişir)."""
    with _roster_lock(path):
        return _replace_tsv_line_unlocked(path, name, fields)


def _replace_tsv_line_unlocked(path: str, name: str, fields: list) -> bool:
    try:
        with open(path, encoding="utf-8") as f:
            lines = f.readlines()
    except FileNotFoundError:
        return False
    hit = _find_tsv_line(lines, name)
    if hit is None:
        return False
    i, is_commented, _bare = hit
    new_core = "\t".join(fields)
    lines[i] = ("#" + new_core if is_commented else new_core) + "\n"
    _atomic_write_text(path, "".join(lines))
    return True


LAYOUT_DEPS = ["wmctrl", "xdotool"]


def _missing_layout_deps() -> list:
    return [d for d in LAYOUT_DEPS if shutil.which(d) is None]


def _screen_locked() -> Optional[bool]:
    """loginctl LockedHint kontrolü. True=kilitli, False=unlocked, None=belirlenemedi.

    [[layout-needs-unlocked-screen]] — kilitli ekranda Mutter pencere-move BOZUK
    (sola yığılma, xdotool red, wmctrl 2×-offset) — SAATLERCE kaybettirilmiş bir ders.
    Web'den (telefondan tünelle) layout tetiklenebildiği için bu artık otomatik kontrol
    ŞART (TODO'da elle-doğrula notuydu, web bunu code'a taşıyor).

    2026-09-14 canlı bug: `awk '{print $1; exit}'` `loginctl list-sessions`'ın
    İLK SATIRINI (herhangi bir kullanıcı/seat filtresi olmadan) alıyordu — bu
    makine ÇOK-KULLANICILI (ikinci bir hesap, `ahmet`, ayrı bir X11 seat'te
    login olmuş durumda) ve `list-sessions`'ın sırası bu ikinci kullanıcının
    KİLİTLİ session'ını fatihyuce'nin kendi AÇIK/aktif session'ından ÖNCE
    listeliyordu — layout, fatihyuce'nin ekranı hiç kilitli olmamasına rağmen
    "kilitli" sanıp reddediyordu (canlı doğrulandı: `loginctl show-session`
    ile session 4 (`fatihyuce`, tty2) `LockedHint=no`/`Active=yes` iken,
    session 1445 (`ahmet`, tty3) `LockedHint=yes` — eski kod ikincisini
    yakalıyordu). Fix: satırı KULLANICI ADINA göre süz (`whoami` — bu süreç
    HER ZAMAN hesap sahibi olarak çalışıyor, [[co-ulaksec-guard-yes-ho-no]]'nun
    tek-kullanıcı varsayımıyla AYNI), pozisyonel "ilk satır" varsayımı YOK."""
    try:
        out = subprocess.run(
            ["bash", "-c",
             "loginctl show-session "
             "$(loginctl --no-legend list-sessions | awk -v u=\"$(whoami)\" '$3==u {print $1; exit}') "
             "-p LockedHint"],
            capture_output=True, text=True, timeout=5,
        )
        if "LockedHint=yes" in out.stdout:
            return True
        if "LockedHint=no" in out.stdout:
            return False
    except Exception:
        pass
    return None


# ── Tanı (diagnostics) — [[spawn-zombie-child-degrades-web-server]] ─────────
# İki BAĞIMSIZ sessiz-spawn-başarısızlığı kaynağı canlı doğrulandı (2026-08-27):
# (a) bu web process'in kendi yaşı, (b) gnome-terminal-server'ın kendi yaşı
# (D-Bus-activated, TÜM `gnome-terminal` çağrılarının konuştuğu tek paylaşımlı
# server — spawn_session()'daki Popen bunu DEVNULL'a gizliyor, panelde sadece
# sessiz "start_no_proc" görünüyor). Bu sekme ikisini de görünür kılıp ikinci
# sebebi (a) sistem/hesaplama pahalı OLMAYAN pasif metriklerle (her /api/status
# poll'unda) ve (b) gerçek bir pencere açıp DEVNULL'suz hatayı yakalayan, SADECE
# tıklanınca çalışan aktif bir test'le ayırt eder.

# 2026-08-28: spawn.py artık gnome-terminal'i FALLBACK_RETRY_COUNT kez tekrar
# deniyor — tek bir fallback artık "ara sıra" bir flake sayılır (retry çoğunu
# sessizce yutar). Ama KISA sürede ARKA ARKAYA birden fazla tam-fallback (retry'lar
# DAHİL hepsi başarısız oldu demek) gnome-terminal-server'ın o an gerçekten
# sorunlu olduğuna işaret eder — kullanıcıya restart ÖNER (asla otomatik yapma,
# TÜM açık pencereleri kapatan yıkıcı bir işlem).
FALLBACK_ALERT_THRESHOLD = 2
FALLBACK_ALERT_WINDOW_MINUTES = 15.0


def _find_gnome_terminal_server() -> Optional[psutil.Process]:
    me = os.getuid()
    for p in psutil.process_iter(["pid", "uids"]):
        # review R-15 + TBD#365 birleştirme kapısı: uid ÖNCE; başka kullanıcının cmdline'ı hiç okunmaz
        try:
            uids = p.info.get("uids")
            if uids is None or uids.real != me:
                continue
            cmdline = p.cmdline() or []
        except (psutil.NoSuchProcess, psutil.AccessDenied, psutil.ZombieProcess, AttributeError):
            continue
        if any("gnome-terminal-server" in part for part in cmdline):
            return p
    return None


def _diag_skipped() -> Dict[str, int]:
    """`diag.skipped`: süreç içi sayaçların birleşimi (sıfır olanlar yok)."""
    skipped: Dict[str, int] = {}
    try:
        from .. import discovery as _disc, needs_ho as _nho, session_usage as _su
        for counter in (_disc._skipped, _nho._skipped, _su._skipped):
            # `dict(counter)`: kopya üzerinde dolaş; arka plan iplikleri sayaca yeni anahtar eklerken `items()` düşerdi.
            skipped.update({k: int(v) for k, v in dict(counter).items() if v})
    except Exception:
        skipped = {}
    return skipped


def _status_slice(running: set, open_mirrors: set) -> dict:
    """`GET /api/_internal/status-slice` (TBD#477): `/api/status`ın YALNIZ bu sürecin belleğinde olan alanları; gerisini Rust ön
    kapı kendisi kurar. `running`: çağıranın taramasındaki canlı oturum adları; `open_mirrors`: açık mirror pencerelerinin
    `host:ad` kümesi. `remote`: `merge_status`ın boş yerel yüke uygulanmışı (yalnız poller önbelleği, ağ yok). Yetki
    kancası/durum süzgeci takılıysa ya da uzak kısım üretilemezse `ok: false` (ön kapı isteğin tamamını Python'a vekiller)."""
    if authz.customized() or authz.has_status_filter():
        return {"ok": False, "reason": "authz"}
    try:
        remote = web_hosts.merge_status({"sessions": [], "closed": [], "retired": []}, open_mirrors=open_mirrors)
    except Exception as e:      # noqa: BLE001
        diag_log("status_slice_remote_failed", error=f"{type(e).__name__}: {e}"[:200])
        return {"ok": False, "reason": "hosts"}
    return {
        "ok": True,
        "server_started_at": _WEB_PROC_START_EPOCH,
        "ext_routes": extensions.routes(),
        "extras": authz.status_extras(),
        "build": build_info.info(),
        "orch_active": web_orch.active_summary(),
        "steward": web_steward.summary(running_names=running),
        "stewards": web_steward.stewards_summary(running_names=running),
        "diag": {"skipped": _diag_skipped(), "web_pid": os.getpid(),
                 "web_uptime_seconds": round(time.monotonic() - _WEB_PROC_START_MONO)},
        "remote": remote,
    }


def _diag_status(live: Optional[list] = None) -> dict:
    """Her /api/status poll'unda (4s) çalışır — subprocess'ler ucuz/hızlı (wmctrl
    tek çağrı, /proc taramalar), aktif spawn-test/restart gibi pencere AÇMAZ.

    `live`: çağıranın ZATEN ölçtüğü `find_sessions(measure_cpu=True)` sonucu (`_status_payload`); verilirse burada iki tarama daha
    (biri 0,3 sn CPU örneklemeli) YAPILMAZ: /api/status ~0,9 sn -> ~0,3 sn (profil: time.sleep 0,6 sn, find_sessions x3)."""
    gt = _find_gnome_terminal_server()
    gt_info = None
    if gt is not None:
        try:
            gt_info = {"pid": gt.pid, "uptime_seconds": round(time.time() - gt.create_time())}
        except psutil.NoSuchProcess:
            gt_info = None

    # "windowless" = tmux-backed ama hiçbir terminal istemcisi bağlı DEĞİL — ya
    # spawn.py'nin fallback'ı devrede (gnome-terminal o an bozuktu) ya da
    # pencere sonradan kapandı/kayboldu.
    #
    # Kaynak tmux'un KENDİ istemci listesi (`list-clients`), pencere BAŞLIKLARI
    # değil (2026-09-07 kullanıcı raporu: "biraz önce açtığım tüm pencereler
    # pencereli olduğu halde windowless görüyor" — ve o yanlış uyarıya uyup
    # "pencere aç"a basınca session'ın zaten bağlı penceresinin YANINA ikinci
    # bir istemci bağlanıyor, aynı pane iki pencerede aynalanıyor). Başlık
    # eşleştirmesi doğası gereği kırılgan: pencere yeni açılmışken başlık henüz
    # gelmemiş olabiliyor, CLI'ın TUI'si başlığı eski bir adda bırakabiliyor
    # ([[stale-tui-title-cross-suffix-resume]], layout'ta da aynı sorun var,
    # TODO #46) — ikisi de "penceresi VAR ama başlığı tutmuyor" demek.
    # None = bilinmiyor (tmux yok/hata), boş liste ile karıştırılmamalı.
    windowless = None
    try:
        rows = [(s.name, tmux_client_count(s.name)) for s in (live if live is not None else find_sessions(measure_cpu=False))
                if is_tmux_backed(s.pid)]
        windowless = [n for n, c in rows if c == 0]
    except Exception:
        windowless = None

    orphans = None
    try:
        from ..discovery import orphan_report
        orphans = orphan_report(live if live is not None else find_sessions(measure_cpu=True), is_tmux_backed, time.time())
    except Exception:
        orphans = None

    # Süreç taramasının atladığı bozuk kayıtlar (TBD#365): süreç ömrü boyunca birikir, log'a yazılmaz; yalnız bu yükte (`diag.skipped`) görünür, panel göstermez.
    # Anahtarlar modüller arasında çakışmaz (discovery.session_file, needs_ho.transcript_*, session_usage.usage_*).
    skipped = _diag_skipped()

    recent_fallbacks = diag_log_recent_fallback_count(FALLBACK_ALERT_WINDOW_MINUTES)
    return {
        "orphans": orphans,
        "skipped": skipped,
        "web_pid": os.getpid(),
        "web_uptime_seconds": round(time.monotonic() - _WEB_PROC_START_MONO),
        "gt": gt_info,
        "windowless": windowless,
        "recent_fallback_count": recent_fallbacks,
        "fallback_alert": recent_fallbacks >= FALLBACK_ALERT_THRESHOLD,
        "fallback_alert_window_minutes": FALLBACK_ALERT_WINDOW_MINUTES,
        "dist": _dist_check.check_dist(),
    }


def _diag_spawn_test(lang: str = "tr") -> dict:
    """gnome-terminal'i ÇIPLAK dene (spawn.py'nin DEVNULL'u YOK) — gerçek hatayı
    yakala. `bash -c "sleep 2"` kendi kendine kapanır, temizlik gerekmez."""
    title = f"cops-diag-{secrets.token_hex(4)}"
    try:
        proc = subprocess.run(
            ["gnome-terminal", "--window", f"--title={title}", "--", "bash", "-c", "sleep 2"],
            capture_output=True, text=True, timeout=6,
        )
    except FileNotFoundError:
        diag_log("spawn_test", ok=False, detail="gnome-terminal not installed")
        return {"ok": False, "stderr": "", "window_found": False,
                "detail": {"tr": "gnome-terminal kurulu değil", "en": "gnome-terminal is not installed"}[lang]}
    except subprocess.TimeoutExpired:
        diag_log("spawn_test", ok=False, detail="gnome-terminal hung >6s")
        return {"ok": False, "stderr": "", "window_found": False,
                "detail": {"tr": "gnome-terminal 6s içinde dönmedi (hang)",
                            "en": "gnome-terminal didn't return within 6s (hung)"}[lang]}

    stderr = (proc.stderr or "").strip()
    time.sleep(1.5)  # pencerenin xdotool'a görünmesi için kısa bekleme
    found = False
    try:
        r = subprocess.run(["xdotool", "search", "--name", title],
                            capture_output=True, text=True, timeout=5)
        found = bool(r.stdout.strip())
    except (FileNotFoundError, subprocess.TimeoutExpired):
        pass

    ok = found and not stderr
    diag_log("spawn_test", ok=ok, window_found=found, stderr=stderr[:500])
    return {"ok": ok, "stderr": stderr, "window_found": found}


def _diag_restart_gt(lang: str = "tr") -> dict:
    """gnome-terminal-server'ı öldür — D-Bus-activated, bir sonraki `gnome-terminal`
    çağrısında OTOMATİK yeniden doğuyor (elle başlatma gerekmez). Açık TÜM
    gnome-terminal pencerelerini kapatır (fleet + varsa ilgisiz başkaları) —
    altındaki tmux session'lar/claude process'leri ETKİLENMEZ (tmux server ayrı,
    bağımsız yaşıyor)."""
    gt = _find_gnome_terminal_server()
    if gt is None:
        return _err(lang, "gt_not_found")
    pid = gt.pid
    result = kill_session(pid, grace=5.0)
    diag_log("gt_restart", pid=pid, result=result)
    return {"ok": True, "result": result, "pid": pid}


_DIAG_PROMPT_READY_SECONDS = 30.0       # sorunun yazılacağı boş giriş kutusunu bekleme sınırı (istek bu kadar uzayabilir)


def _diag_ask(cli: str, extra_question: str = "", lang: str = "tr") -> dict:
    """Diag bulgusunu, kullanıcının seçtiği desteklenen CLI ile YENİ bir fleet
    session'ında sor — blueprint'siz bir instance olarak kaydedilir, "Terminal"
    view'ından takip edilir (2026-08-27 kullanıcı isteği: kayıt-dışı bir sohbet
    kutusu DEĞİL, gerçek bir CLI/terminal).

    claude'da soru komut satırına girmez (C5): oturum promptsuz açılır, kilit bırakıldıktan sonra hazır giriş kutusuna
    yazılır; yazılamazsa oturum açık kalır ve `diag_question_not_sent` döner."""
    chosen_cli = cli.strip() if cli.strip() in PROVIDERS else DEFAULT_CLI
    provider = get_provider(chosen_cli)
    new_name = _generate_new_chat_name("diag")
    model = default_model_for(provider)

    status = _diag_status()
    lines = ["claudeops fleet spawn diagnostic — aşağıdaki canlı durumu incele, "
             "olası kök sebebi ve varsa somut bir fix öner:", ""]
    lines.append(f"- web sunucu: pid={status['web_pid']} uptime={status['web_uptime_seconds']}s")
    if status["gt"]:
        lines.append(f"- gnome-terminal-server: pid={status['gt']['pid']} uptime={status['gt']['uptime_seconds']}s")
    else:
        lines.append("- gnome-terminal-server: çalışmıyor")
    if status.get("windowless"):
        lines.append(f"- şu an penceresiz (tmux-fallback) çalışan session'lar: {', '.join(status['windowless'])}")
    recent = diag_log_tail(10)
    if recent:
        lines.append("- son diag-log kayıtları:")
        lines.extend(f"  {r}" for r in recent)
    lines.append("")
    lines.append(("Kullanıcının sorusu: " + extra_question.strip()) if extra_question.strip()
                  else "Kullanıcı ek bir soru yazmadı — genel bir teşhis/özet yeterli.")
    prompt = "\n".join(lines)

    deferred = _defers_first_prompt(chosen_cli)
    mode, effort = provider.permission_modes()[0], default_effort_for(provider)
    inst_mod.record_instance(new_name, blueprint=None, cwd=REPO_DIR, cli=chosen_cli, model=model,
                             permission_mode=mode, effort=effort, origin="diag")
    try:
        with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
            kind = spawn_session(
                name=new_name, cwd=REPO_DIR, model=model, display=detect_display(),
                permission_mode=mode,
                effort=effort,
                force_new=True, prompt=None if deferred else prompt, cli=chosen_cli,
            )
            opened = _wait_stable(new_name, timeout=HANDOVER_PROC_WAIT_SECONDS)
    except TimeoutError as e:
        return {"ok": False, "error": str(e)}
    except ValueError as e:   # ör. hizmet anahtarı/tavan: spawn reddedildi, instance kaydı geride KALMASIN, 500 değil temiz hata
        inst_mod.forget_instance(new_name)
        return ucli_cost.refusal(e)
    if not opened:
        return _err(lang, "newchat_start_failed", new_name=new_name, kind=kind)
    if deferred:
        reason = _send_first_prompt(new_name, chosen_cli, prompt, _DIAG_PROMPT_READY_SECONDS)
        if reason:
            return _err(lang, "diag_question_not_sent", name=new_name, reason=reason)
    diag_log("ask", name=new_name, cli=chosen_cli)
    return {"ok": True, "name": new_name, "kind": kind}


def _io_providers_meta() -> dict:
    """`IO_PROVIDERS` registry'sinin form-alanlarını UI'nin OTOMATİK form
    çizmesi için düzleştir — yeni bir tmux'suz provider eklendiğinde
    frontend'e HİÇ dokunmadan panelde belirir (bkz. io_providers/base.py)."""
    return {"ok": True, "providers": {
        name: {"fields": [vars(f) for f in p.form_fields()]}
        for name, p in IO_PROVIDERS.items()
    }}


def _io_ask(provider: str, cwd: str, session: str, prompt: str, fields: dict) -> dict:
    """Genel tmux'suz-provider soru-cevap — `_diag_ask`'ın aksine fleet
    session AÇMAZ (bkz. io_providers/base.py). `cwd` ZORUNLU ve çağıranın
    verdiği GERÇEK proje dizini — sabit bir varsayılan (ör. REPO_DIR) YOK,
    2026-09-23: kullanıcı "birden çok projede session açabilecek miyim"
    dedi, tek-proje kısıtlaması kaldırıldı."""
    io_provider = get_io_provider(provider)
    if io_provider is None:
        return {"ok": False, "error": f"bilinmeyen provider: {provider!r}"}
    cwd = cwd.strip()
    if not cwd or not os.path.isdir(cwd):
        return {"ok": False, "error": f"geçersiz dizin: {cwd!r}"}
    prompt = prompt.strip()
    if not prompt:
        return {"ok": False, "error": "prompt boş olamaz"}
    if session.strip() and any(s.cli == provider and s.name == session.strip() for s in find_sessions(measure_cpu=False)):
        # PROC-07: aynı adlı CANLI filo oturumu (`--repl`) aynı konuşma dosyasına yazıyor: tek atımlık soru onu bozardı
        return {"ok": False, "error": f"{session.strip()!r} adlı canlı {provider} oturumu çalışıyor; başka bir ad seçin"}
    try:
        answer = io_provider.ask(cwd, session.strip(), prompt,
                                  {k: str(v) for k, v in fields.items()})
    except IoProviderError as e:
        return {"ok": False, "error": str(e)}
    return {"ok": True, **answer}


def _io_sessions(provider: str, cwd: str) -> dict:
    """`cwd`de bu provider için var olan session isimleri — UI'nin "buradan
    devam et" listesi için (en son kullanılan ilk, bkz. `list_sessions`)."""
    io_provider = get_io_provider(provider)
    if io_provider is None:
        return {"ok": False, "error": f"bilinmeyen provider: {provider!r}"}
    cwd = cwd.strip()
    if not cwd or not os.path.isdir(cwd):
        return {"ok": False, "error": f"geçersiz dizin: {cwd!r}"}
    return {"ok": True, "sessions": io_provider.list_sessions(cwd)}


def _io_history(provider: str, cwd: str, session: str) -> dict:
    """Var olan bir session'ın geçmiş turları — kullanıcı "devam et" derken
    yeni prompt kutusunun ÜSTÜNDE göstermek için (`CliProvider.full_history`
    ile aynı `{"role","text"}` sözleşmesi)."""
    io_provider = get_io_provider(provider)
    if io_provider is None:
        return {"ok": False, "error": f"bilinmeyen provider: {provider!r}"}
    cwd = cwd.strip()
    if not cwd or not os.path.isdir(cwd):
        return {"ok": False, "error": f"geçersiz dizin: {cwd!r}"}
    turns = io_provider.history(cwd, session.strip())
    if turns is None:
        return {"ok": False, "error": "geçmiş okunamadı (bozuk dosya)"}
    return {"ok": True, "turns": turns}


def _run_layout(pin: str, groups: list, claude_only: bool = True,
                 screen_y: Optional[int] = None, dry_run: bool = False, lang: str = "tr") -> dict:
    missing = _missing_layout_deps()
    if missing:
        return _err(lang, "missing_deps", missing=", ".join(missing))
    if _screen_locked():
        return _err(lang, "screen_locked_layout")

    display = detect_display()
    if not os.environ.get("DISPLAY") and not display:
        return _err(lang, "no_x11")

    from ..layout import GRID, _get_screen, _list_windows, build_layout_plan, apply_layout

    pinned = [n.strip() for n in pin.split(",") if n.strip()] if pin else []
    group_lists = [[b.strip() for b in g.split(",") if b.strip()] for g in groups if g.strip()]
    grid = load_settings().get("layout_grid") or GRID
    reserve = load_settings().get("layout_reserve") or 0

    windows = _list_windows(display)
    screen = _get_screen(display, screen_y=screen_y, grid=grid)
    # `cops watch` mirror pencereleri başlığı TAM `host:ad` yapar; onlar da tanınsın (TBD#74 Faz 2).
    known_names = ({s.name for s in find_sessions(measure_cpu=False)} | set(mirrors.running_mirrors())
                   if claude_only else None)
    plan, name_to_wid = build_layout_plan(
        windows=windows, screen=screen, pinned_names=pinned,
        groups=group_lists, claude_only=claude_only, known_names=known_names, reserve=reserve,
    )

    assignments = []
    for wid, ws, x, y in plan.assignments:
        title = windows.get(wid, wid)
        name = next((n for n, w in name_to_wid.items() if w == wid), title)
        assignments.append({"name": name, "ws": ws, "x": x, "y": y})

    failed_wids: list = []
    if not dry_run:
        failed_wids = apply_layout(plan, display=display)

    return {"ok": True, "total": plan.total, "skipped": plan.skipped,
            "assignments": assignments, "applied": not dry_run,
            "failed": len(failed_wids)}


_NEEDSHO_CACHE: dict = {}  # name -> (expires_monotonic, bool)
_NEEDSHO_TTL = 30.0


def _needs_ho_cached(s) -> Optional[bool]:
    """Çalışan session için needs_ho — git-subprocess maliyetli, 30s cache'li.

    Kullanıcı isteği (2026-08-25): 'needs ho kontrolü tabloda olsun'. Hata
    durumunda None (UI '?' gösterir), False'la karıştırma.
    """
    now = time.monotonic()
    hit = _NEEDSHO_CACHE.get(s.name)
    if hit and hit[0] > now:
        return hit[1]
    try:
        val = needs_ho(s.sid or "", s.cwd, jsonl_path_for(s.cwd, s.sid))
    except Exception:
        val = None
    _NEEDSHO_CACHE[s.name] = (now + _NEEDSHO_TTL, val)
    return val


_BUSY_CACHE: dict = {}  # name -> (expires_monotonic, bool | None)
# needs_ho'nun 30s'inden ÇOK daha kısa: busy/idle SANİYELER içinde değişir,
# kullanıcı satırın bunu "canlı" yansıtmasını bekler (2026-08-28 istek: "eger
# cli de is varsa calisior gorunsun yoksa calsmiyor gibi"). Yine de HER
# poll'da tmux capture-pane koşmasın diye kısa bir TTL var.
_BUSY_TTL = 2.0


def _is_busy_cached(s) -> Optional[bool]:
    """Çalışan session GERÇEKTEN bir tur işliyor mu (thinking/tool-çalışırken) —
    `cpu%` güvenilir bir sinyal DEĞİL (API yanıtı beklerken network-bound,
    CPU düşük kalabilir, bkz. TODO). `provider.busy_status_pattern()` yoksa
    (bu CLI'da böyle bir sinyal tanımlanmamış) veya session tmux-backed
    değilse (canlı capture imkânsız) None — needs_ho'daki AYNI "bilinmiyor ≠
    False" sözleşmesi, UI '?' gösterir.

    ÖNCE `provider.live_busy()` denenir (2026-10-04, ucli'nin `--status-file`'ı
    için eklendi) — yapılandırılmış bir kaynaktan (dosya/IPC) geliyorsa
    pane-capture/regex hiç gerekmez, tmux-backed şartı da bu yolda YOK."""
    provider = get_provider(s.cli)
    live = provider.live_busy(s.cwd, s.sid)
    if live is not None:
        return live
    if not is_tmux_backed(s.pid):
        return None
    pattern = provider.busy_status_pattern()
    if not pattern:
        return None
    now = time.monotonic()
    hit = _BUSY_CACHE.get(s.name)
    if hit and hit[0] > now:
        return hit[1]
    # `lines=8` (durum çubuğu her zaman ekranın en altında) `_detect_mode_in_text`'in
    # 2000-satırlık capture'ının aksine zaten dar — eski/kaydırılmış bir eşleşme
    # riski yok, ekstra tail-filtreleme gerekmiyor.
    text = tmux_capture(s.name, lines=8)
    val = bool(re.search(pattern, strip_ansi(text))) if text is not None else None
    _BUSY_CACHE[s.name] = (now + _BUSY_TTL, val)
    return val


def _live_usage(s) -> Optional[Dict[str, int]]:
    """Çalışan session'ın süreç-boyu token/istek sayaçları (`provider.live_usage`, bugün yalnız
    ucli'nin durum dosyası): None = bu CLI'da sayaç yok ya da okunamadı, UI rozet göstermez.
    Önbelleksiz: küçük bir JSON dosyası, ve yalnız sayacı olan provider dosyaya dokunur
    (`live_busy`in ucli yolu AYNI dosyayı zaten her tick okuyor). Asla fırlatmaz.

    Sayaç varsa iki alan eklenir (2026-10-17): `quota_tokens` (Evren KOTA EŞDEĞERİ: önbellekli girdi %3 sayılır,
    rozetin ham toplamı değil) ve `warn` (0/1/2: `ucli_usage_warn` eşikleriyle amber/kırmızı). Yalnız renk, durdurma YOK."""
    try:
        usage = get_provider(s.cli).live_usage(s.cwd, s.sid)
    except Exception:
        return None
    if not usage or "prompt_tokens" not in usage:
        return usage
    try:
        amber, red = ucli_usage_warn_thresholds()
        quota = quota_equivalent_tokens(usage)
        return {**usage, "quota_tokens": quota, "warn": usage_warn_level(quota, amber, red)}
    except Exception:
        return usage


def _live_failed_turns(s) -> Optional[Dict[str, Any]]:
    """Hatayla ölen tur kayıtları (`provider.live_failed_turns`, bugün yalnız ucli): None = kayıt yok/okunamadı → rozet yok.
    Küçük bir dizin listesi; asla fırlatmaz."""
    try:
        return get_provider(s.cli).live_failed_turns(s.cwd, s.sid)
    except Exception:
        return None


# `waiting_response` süresinin amber/kırmızı kademeleri (sn). ucli'nin istek zaman aşımı 600 sn (claudeops
# `--request-timeout-secs 600` geçirir): kırmızı = "zaman aşımı yaklaşıyor ya da geçti". Akışsız oturumda yavaş ama
# çalışan bir çağrı ile asılı bir bağlantı AYNI görünür (ikisi de tek parça yanıt bekler), bu yüzden eşikler cömert.
_PHASE_WAIT_AMBER_SECS = 300
_PHASE_WAIT_RED_SECS = 600
# `thinking`/`writing` (akışlı yanıt) sırasında son bayttan beri geçen süre (sn): ucli akış ilerledikçe durum dosyasını
# en çok 2 sn'de bir yazar, yani normal akışta bu birkaç saniyeyi geçmez. Akış donarsa (bağlantı kopması/asılması)
# `since_unix` durmaz ama dosya yazımı durur: rozet yeşil kalıp "ilerliyor" demesin diye bu süre amber/kırmızıya çevirir.
_PHASE_STALL_AMBER_SECS = 60
_PHASE_STALL_RED_SECS = 180


def _live_phase(s) -> Optional[Dict[str, Any]]:
    """Çalışan session'ın model çağrısı AŞAMASI (`provider.live_phase`, bugün yalnız ucli'nin durum dosyası): None = bu CLI'da
    aşama yok, çağrı sürmüyor ya da okunamadı, UI rozet göstermez. Eklenen alanlar: `elapsed` (aşamanın başından beri sn,
    SUNUCU saatiyle: tarayıcının saati başka olabilir; `since_unix` yoksa None), `idle` (durum dosyasının son yazımından beri
    sn; bilinmiyorsa None) ve `warn` (0/1/2: yeniden deneme ve kota beklemesi amber, yanıt beklemesi `_PHASE_WAIT_*`
    eşiklerinde, akış sessizliği `_PHASE_STALL_*` eşiklerinde amber/kırmızı). Yalnız renk, durdurma YOK. Asla fırlatmaz."""
    try:
        phase = get_provider(s.cli).live_phase(s.cwd, s.sid)
    except Exception:
        return None
    if not phase:
        return None
    try:
        phase = dict(phase)
        now = time.time()
        since = phase.get("since_unix")
        elapsed = max(0, int(now - since)) if since else None
        last = phase.pop("last_unix", None)
        idle = max(0, int(now - last)) if last else None
        name = phase.get("name")
        warn = 0
        if name in ("retry_backoff", "rate_limited"):
            warn = 1
        elif name == "waiting_response" and elapsed is not None:
            warn = 2 if elapsed >= _PHASE_WAIT_RED_SECS else 1 if elapsed >= _PHASE_WAIT_AMBER_SECS else 0
        elif name in ("thinking", "writing") and idle is not None:
            warn = 2 if idle >= _PHASE_STALL_RED_SECS else 1 if idle >= _PHASE_STALL_AMBER_SECS else 0
        return {**phase, "elapsed": elapsed, "idle": idle, "warn": warn}
    except Exception:
        return phase


_CACHEINFO_CACHE: dict = {}  # (name, pid) -> (expires_monotonic, last_request_epoch | None, ttl_seconds)
_CACHEINFO_TTL = 20.0


def _cache_info_cached(s) -> Optional[Dict[str, int]]:
    """Çalışan session'ın istem önbelleği ömrü: {"age": son GERÇEK model isteğinden bu yana sn, "ttl": önbellek ömrü sn}
    ya da None (bu CLI'nın önbellek ömrü yok ya da eşleşen transkript bulunamadı: UI rozet göstermez, "soğuk" DEĞİL).
    YALNIZ izleme (TBD#87 öneri A): hiçbir karara bağlanmaz. `handover.prompt_cache_is_warm`la AYNI yoklama
    (`last_request_epoch`: yalnız tam eşleşen transkript, sondan okur, tüm dosyayı taramaz). Yoklama sonucu (istek
    zamanı) 20 sn önbellekli, `age` her yanıtta yeniden hesaplanır. Asla fırlatmaz."""
    now = time.monotonic()
    key = (s.name, s.pid)
    hit = _CACHEINFO_CACHE.get(key)
    if not hit or hit[0] <= now:
        last, ttl = None, 0
        try:
            provider = get_provider(s.cli)
            ttl = int(provider.prompt_cache_ttl_seconds() or 0)
            if ttl:
                last = provider.last_request_epoch(s.cwd, s.sid, s.pid)
        except Exception:
            last = None
        if len(_CACHEINFO_CACHE) > 256:   # emekli oturumların (ad, pid) anahtarları birikmesin
            # `list(...)`: sunucu iş parçacıklı, başka bir istek sözlüğe yazarken CANLI gezmek RuntimeError verirdi
            for k, v in list(_CACHEINFO_CACHE.items()):
                if v[0] <= now:
                    _CACHEINFO_CACHE.pop(k, None)
        hit = _CACHEINFO_CACHE[key] = (now + _CACHEINFO_TTL, last, ttl)
    _, last, ttl = hit
    if last is None or not ttl:
        return None
    return {"age": max(0, int(time.time() - last)), "ttl": ttl}


_CTXINFO_CACHE: dict = {}  # (name, pid) -> (expires_monotonic, tokens | None, warn)


def _context_info_cached(s) -> Optional[Dict[str, int]]:
    """Çalışan oturumun bağlam boyutu: {"tokens": son turun girdi+cache token'ı (claude: transkript; diğerleri:
    `CliProvider.live_context`), "warn": değnekçinin handover eşiği (`steward.context_warn_tokens`, 0 = kapalı)} ya da
    None (shell / kaynak yok / henüz tur yok: UI rozet göstermez, "0" DEĞİL). YALNIZ izleme; sonuç 20 sn önbellekli. Asla fırlatmaz."""
    if s.cli == "shell":
        return None
    now = time.monotonic()
    key = (s.name, s.pid)
    hit = _CTXINFO_CACHE.get(key)
    if not hit or hit[0] <= now:
        tokens, warn = None, 0
        try:
            if s.cli == "claude":
                tokens = web_steward.context_tokens_for(s.cwd, s.sid)
            else:      # tmux-pane CLI'lar (codex/copilot; agy/ucli bilinmiyor = None): sağlayıcının kendi kancası
                tokens = get_provider(s.cli).live_context(s.cwd, s.sid)
            from ..settings import steward_config
            from ..steward import context_threshold
            warn = int(context_threshold(steward_config(), s.model or "") or 0)
        except Exception:
            tokens = None
        if len(_CTXINFO_CACHE) > 256:
            for k, v in list(_CTXINFO_CACHE.items()):
                if v[0] <= now:
                    _CTXINFO_CACHE.pop(k, None)
        hit = _CTXINFO_CACHE[key] = (now + _CACHEINFO_TTL, tokens, warn)
        try:    # yerel tmux pencere şeridi (`tmux-strip.conf` @cops_ctx): yalnız önbellek yenilenince (20 sn), uzak satırlara dokunmaz
            from .. import tmux_backend as _tb
            if is_tmux_backed(s.pid):
                _tb.push_ctx(s.name, s.pid, _tb.ctx_label(tokens, warn))
        except Exception:
            pass
    _, tokens, warn = hit
    if not tokens:
        return None
    return {"tokens": int(tokens), "warn": warn}


def _usage_total(s) -> Optional[Dict[str, Any]]:
    """Çalışan claude oturumunun KÜMÜLATİF token harcaması (`session_usage`: ana oturum + alt ajanlar ayrı toplam, aile
    kırılımı) ya da None (claude değil / transkript yok / hesap henüz ilk kez sürüyor: UI rozet göstermez). Hesap ARKA
    PLAN thread'inde, `/api/status` hiç beklemez. YALNIZ izleme. Codex/agy/copilot için sayaç yok (bilinmiyor). Asla fırlatmaz."""
    if s.cli != "claude" or not s.sid:
        return None
    try:
        path = jsonl_path_for(s.cwd, s.sid)
        return session_usage.cached_usage_for_path(path) if path else None
    except Exception:
        return None


_HISTORY_CACHE: dict = {}  # name -> (expires_monotonic, int | None)
# `_needs_ho_cached`'in 30s'iyle AYNI (busy'nin 2s'inden ÇOK daha uzun kalabilir) —
# tmux scrollback boyutu saniyeler içinde önemli ölçüde değişmez, ana tabloda HER
# session için ekstra bir `list-panes` çağrısı gerektirdiğinden (2026-09-15,
# "1900-2000 olanları seç" butonu için eklendi) kısa bir TTL'e gerek yok.
_HISTORY_TTL = 30.0


def _history_size_cached(s) -> Optional[int]:
    """Ana tablodaki her satır için pane'in gerçek tmux scrollback boyutu —
    `TerminalView.tsx`'in Terminal modal'ı içindeki AYNI `tmux_pane_size()`'ın
    (`#{history_size}`) 30s-cache'li hâli, bulk-select butonunun (2026-09-15,
    kullanıcı: "1900-2000 olanları... seç butonu") tüm satırlara karşı
    çalışabilmesi için. tmux-backed değilse (capture imkânsız) None."""
    if not is_tmux_backed(s.pid):
        return None
    now = time.monotonic()
    hit = _HISTORY_CACHE.get(s.name)
    if hit and hit[0] > now:
        return hit[1]
    size = tmux_pane_size(s.name)
    val = size[2] if size else None
    _HISTORY_CACHE[s.name] = (now + _HISTORY_TTL, val)
    return val


# ── Canlı model/effort (tablo) ───────────────────────────────────────────────
# `live_model`/`live_effort` eskiden session'ın proc cmdline'ındaki SPAWN-ANI değerdi:
# terminalde ya da canlı değiştiriciyle yapılan `/model` hiç yansımıyor, tablo (ör.
# vc20261008) haiku gösterirken süreç saatlerdir sonnet-5-5 ile tur atıyordu
# (TODO.md 2026-10-09). Gerçek kaynak session'ın KENDİ jsonl'ı, ama: (1) YALNIZ bu süreç
# başladıktan sonra yazılmış satırlar sayılır — resume'da jsonl'ın son turu ÖNCEKİ
# sürecinki (`last_assistant_*`'in `since`'i); (2) yalnız `<sid>.jsonl` TAM eşleşirse
# (`jsonl_path_for`'un "cwd'deki en son dosya" fallback'i başka session'ınkini
# gösterebilir); (3) `_status_payload` ~2 sn'de bir koşuyor, dosya değişmediyse
# (yol, mtime_ns, boyut) yeniden okunmaz.
_LIVE_VALUES_CACHE: dict = {}  # pid -> ((jsonl, mtime_ns, size), model | None, effort | None)


def _process_started_at(pid: int) -> Optional[float]:
    try:
        return psutil.Process(pid).create_time()
    except Exception:
        return None


_UCLI_FLAGS_CACHE: dict = {}  # pid -> özet dict (süreç cmdline'ı ömür boyu değişmez)


def _ucli_flags(s) -> Optional[dict]:
    """Çalışan ucli oturumunun cmdline'ından panel rozetleri için özet: `write` (--allow-edit), `exec`
    (--allow-exec*), `max_cost_usd` (--max-cost-usd); durum dosyası araç listesini bildiriyorsa `tools` (her çağrıda
    okunur, bilinmiyorsa anahtar yok). ucli değilse/okunamazsa None. Asla fırlatmaz."""
    if s is None or s.cli != "ucli":
        return None
    hit = _UCLI_FLAGS_CACHE.get(s.pid)
    if hit is not None:
        return _with_ucli_tools(s, hit)
    try:
        cmd = psutil.Process(s.pid).cmdline()
    except Exception:
        return None
    cost = None
    for i, tok in enumerate(cmd):
        if tok == "--max-cost-usd" and i + 1 < len(cmd):
            try:
                cost = float(cmd[i + 1])
            except ValueError:
                cost = None
    out = {"write": "--allow-edit" in cmd,
           "exec": any(t.startswith("--allow-exec") for t in cmd),
           "max_cost_usd": cost,
           "ask": "--ask-dir" in cmd,
           "checks": "--allow-checks" in cmd}
    _UCLI_FLAGS_CACHE[s.pid] = out
    return _with_ucli_tools(s, out)


def _with_ucli_tools(s, flags: dict) -> dict:
    try:
        tools = get_provider(s.cli).live_tools(s.cwd, s.sid)
    except Exception:
        tools = None
    return flags if tools is None else {**flags, "tools": tools}


def _live_model_effort(s) -> tuple:
    """Çalışan session'ın (model, effort)'u: claude için jsonl'daki CANLI değer (yukarıdaki
    üç kural), belirlenemezse (claude değil, sid/jsonl yok, bu süreç henüz assistant turu
    yazmadı, okuma hatası) cmdline'daki spawn-anı değer. Asla fırlatmaz."""
    fallback = (s.model, s.effort)
    if s.cli != "claude" or not s.sid:
        return fallback
    try:
        jsonl = jsonl_path_for(s.cwd, s.sid)
        if jsonl is None or jsonl.name != f"{s.sid}.jsonl":
            return fallback
        st = os.stat(jsonl)
        key = (str(jsonl), st.st_mtime_ns, st.st_size)
        hit = _LIVE_VALUES_CACHE.get(s.pid)
        if hit is not None and hit[0] == key:
            model, effort = hit[1], hit[2]
        else:
            since = _process_started_at(s.pid)
            if since is None:
                return fallback  # süreç başlangıcı bilinmeden eski-süreç satırından ayıramayız
            model = last_assistant_model(jsonl, since=since)
            effort = last_assistant_effort(jsonl, since=since)
            _LIVE_VALUES_CACHE[s.pid] = (key, model, effort)
        return (model or s.model, effort or s.effort)
    except Exception:
        return fallback


def _status_payload() -> dict:
    fleet = _fleet_status()
    # Açık `cops watch` mirror pencereleri fleet taramasının AYNI turunda toplanır (ayrı bir
    # `mirrors.running_mirrors()` taraması tick'e ~34 ms eklerdi, bkz. `mirrors.note_mirror`).
    open_mirrors: Dict[str, List[int]] = {}
    all_live = find_sessions(measure_cpu=True, mirrors_out=open_mirrors)
    dups = duplicates(all_live)
    ok, config_code, config_detail = validate_config()

    # Canlı proc → roster satırı eşleme: önce TAM isim, sonra base (2026-08-26).
    # Eski hali sadece base-keyed dict'ti; iki sorunu vardı: (1) tam-isim satırı
    # olan proc (sase20260826) base satırını (sase) "running" gösteriyordu, kendi
    # satırı "durmuş" görünüyordu; (2) base satırı yeniden adlandırılınca
    # (sase→saseppr) canlı proc panelde tamamen GÖRÜNMEZ kalıyordu. Ayrıca
    # base-dict aynı base'in ikinci proc'unu yuttuğu için duplicates() hiç
    # tetiklenemiyordu — artık tüm canlı liste üzerinden sayılıyor.
    active_names = {n for n, i in fleet.items() if i["state"] == "active"}
    registry = inst_mod.view_instances()
    assigned = {}
    for s in all_live:
        if s.name in active_names:
            assigned[s.name] = s
    # Base-fallback sadece kayıtsız eski proc'lar için; kayıtlı instance kendi satırında görünür.
    for s in all_live:
        if (s.name not in active_names and s.name not in registry
                and s.base in active_names and s.base not in assigned):
            assigned[s.base] = s
    assigned_pids = {s.pid for s in assigned.values()}

    sessions, closed, retired = [], [], []
    # Sıralama anahtarı: `settings.fleet_sort` — "name" (varsayılan) ya da
    # "cwd". 2026-09-21'de "ana sıralama cwd'ye göre" karara bağlanmıştı
    # (TODO.md #1), AMA 2026-09-23'te aynı gün İKİ ayrı canlı şikayet geldi:
    # önce case-sensitivity bug'ı (Marwan/UU_ örnekleri — .lower() ile
    # düzeldi), sonra kullanıcı ekranda gördüğü KISA İSİMLERİN (path DEĞİL)
    # alfabetik olmasını istediğini netleştirdi ("sıralama hala böyle" —
    # case-insensitive path-sort teknik olarak doğruydu ama isimle path
    # örtüşmediği için (ör. "line" klasörü "NN_lineart...", "urartian"
    # "U_urartian...") göze hâlâ karışık görünüyordu). Karar tersine
    # çevrilmedi, KONFİGÜRE EDİLEBİLİR yapıldı — varsayılan artık "name",
    # "cwd" Ayarlar > Genel'den seçilebiliyor (aynı cwd'deki session'ları
    # yan yana tutmak isteyenler için). `.lower()`: case-sensitive string
    # sort ASCII'de TÜM büyük harfleri küçük harflerden önce sıralar (tek
    # bir "Marwan/" gibi büyük-harfli klasör adı gerçek harfi ne olursa
    # olsun tüm küçük-harfli kardeşlerinin önüne atlar) — bu her iki mod
    # için de geçerli bir düzeltme, sadece hangi alanın ÖNCE geldiğini
    # değiştiriyoruz. Bu döngü closed/retired'ın TEK kaynağı, ikisi de
    # burada zaten sıralı çıkıyor. `sessions` ise İKİNCİ bir kaynaktan daha
    # besleniyor (aşağıda `all_live` üzerinden eklenen kayıtsız/instance
    # proc'lar — 2026-09-22 canlı bulundu: registered instance'lar
    # (luwian20260917 vb.) bu döngüden hiç geçmiyor, `find_sessions()`'ın
    # ham tarama sırasıyla panelin en altına DEĞİL, ARAYA sırasız
    # düşüyordu), o yüzden `sessions` aşağıda ikinci döngüden sonra AYRICA
    # sort ediliyor.
    fleet_sort = load_settings().get("fleet_sort") or "name"

    def _fleet_row_key(n: str) -> tuple:
        cwd, nm = fleet[n]["cwd"].lower(), n.lower()
        return (cwd, nm) if fleet_sort == "cwd" else (nm, cwd)

    for name in sorted(fleet, key=_fleet_row_key):
        info = fleet[name]
        if info["state"] == "retired":
            retired.append({"name": name, "cwd": info["cwd"], "model": info["model"], "cli": info["cli"],
                             "host": LOCAL_HOST_NAME})
            continue
        if info["state"] == "closed":
            closed.append({"name": name, "cwd": info["cwd"], "model": info["model"], "cli": info["cli"],
                            "host": LOCAL_HOST_NAME})
            continue
        s = assigned.get(name)
        live_model, live_effort = _live_model_effort(s) if s else (None, None)
        sessions.append({
            "name": name,
            "model": info["model"],
            "cwd": info["cwd"],
            # `info["cli"]` (roster.tsv'nin KAYITLI değeri) DEĞİL, çalışıyorsa
            # `s.cli` (proc-scan'in canlı tespiti) — 2026-09-13 canlı bug:
            # "Start"tan roster'dakinden FARKLI bir cli seçilip başlatılınca
            # (`_start()`'ın `chosen_cli` override'ı) roster.tsv'nin 4. kolonu
            # GÜNCELLENMİYOR, bu satır hep info["cli"]'ye bakınca panel session
            # GERÇEKTEN codex çalışırken "claude" gösteriyordu (canlı örnek:
            # rustagentppr — roster "claude" diyor, proc `codex --model
            # gpt-6-astra` çalıştırıyor, `find_sessions()` doğru "codex"
            # döndürüyor ama bu satır onu hiç kullanmıyordu). `model`/`live_model`
            # ayrımıyla KARIŞTIRILMAMALI: model kasıtlı olarak roster'ın "bir
            # sonraki başlatmada kullanılacak" değerini gösteriyor (ayrı bir
            # `live_model` alanı var), ama `cli` provider-spesifik TÜM UI'ın
            # (mode/model seçenekleri, terminal parse'ı) dayandığı tek alan —
            # yanlış olması kozmetik değil, session'a YANLIŞ provider'ın
            # arayüzünü gösterir. Çalışmıyorsa (s=None) roster'ın kaydı zaten
            # TEK kaynak (bir sonraki başlatmada kullanılacak olan).
            "cli": s.cli if s else info["cli"],
            "running": s is not None,
            "pid": s.pid if s else None,
            "cpu": round(s.cpu, 1) if s else None,
            "kind": ("fresh" if s.is_fresh else "resume") if s else None,
            "needs_ho": _needs_ho_cached(s) if s else None,
            "busy": _is_busy_cached(s) if s else None,
            "usage": _live_usage(s) if s else None,
            "phase": _live_phase(s) if s else None,
            "failed_turns": _live_failed_turns(s) if s else None,
            "cache": _cache_info_cached(s) if s else None,
            "context": _context_info_cached(s) if s else None,
            "usage_total": _usage_total(s) if s else None,
            "history_size": _history_size_cached(s) if s else None,
            "registered": True,
            "instance": False,
            "blueprint": name,
            "tmux": is_tmux_backed(s.pid) if s else False,
            **_inside_row(s),
            "host": LOCAL_HOST_NAME,
            # `model` roster/models.tsv'nin KAYITLI değeri (durmuş satırlarda da
            # dolu, "bir sonraki başlatmada bu kullanılacak" anlamında). Bunlar ise
            # ÇALIŞAN session'ın GERÇEKTE kullandığı değer (`_live_model_effort`:
            # claude için jsonl'daki canlı değer, yoksa cmdline'daki spawn-anı değer)
            # — ikisi ayrışabiliyor: panelden tek seferlik bir modelle başlatmak
            # models.tsv'yi DEĞİŞTİRMİYOR, terminalde `/model` yazmak cmdline'ı.
            # Çalışmıyorsa/bilinmiyorsa None.
            "live_model": live_model,
            "live_effort": live_effort,
            "ucli_flags": _ucli_flags(s),
            **web_steward.waiting_row_fields(s),
        })

    # Hiçbir AKTİF roster satırına bağlanamayan canlı session'lar (elle açılmış
    # ad-hoc bir şey, ya da adı sadece kapalı/emekli bir satıra denk gelen proc) —
    # "kayıtsız" olarak göster; hiçbir canlı proc panelde görünmez kalmasın.
    # instances.json'daki instance'lar da buradan, kayıtlı (registered+instance) olarak gelir.
    for s in all_live:
        if s.pid in assigned_pids:
            continue
        rec = registry.get(s.name)
        live_model, live_effort = _live_model_effort(s)
        sessions.append({
            "name": s.name,
            "model": (rec.get("model") if rec else None) or s.model or "?",
            "cwd": s.cwd,
            "cli": s.cli,
            "running": True,
            "pid": s.pid,
            "cpu": round(s.cpu, 1),
            "kind": "fresh" if s.is_fresh else "resume",
            "needs_ho": _needs_ho_cached(s),
            "busy": _is_busy_cached(s),
            "usage": _live_usage(s),
            "phase": _live_phase(s),
            "failed_turns": _live_failed_turns(s),
            "cache": _cache_info_cached(s),
            "context": _context_info_cached(s),
            "usage_total": _usage_total(s),
            "history_size": _history_size_cached(s),
            "registered": rec is not None,
            "instance": rec is not None,
            "blueprint": rec.get("blueprint") if rec else None,
            "tmux": is_tmux_backed(s.pid),
            **_inside_row(s),
            "no_terminal": (not is_tmux_backed(s.pid)) and _terminal_lost(s.pid),
            "idle_spin": _idle_spin(s.pid, s.cpu, is_tmux_backed(s.pid)),
            "host": LOCAL_HOST_NAME,
            "live_model": live_model,
            "live_effort": live_effort,
            "ucli_flags": _ucli_flags(s),
            **web_steward.waiting_row_fields(s),
        })

    live_pids = {s.pid for s in all_live}
    for dead_pid in [p for p in _UCLI_FLAGS_CACHE if p not in live_pids]:
        _UCLI_FLAGS_CACHE.pop(dead_pid, None)
    for dead_pid in [p for p in _LIVE_VALUES_CACHE if p not in live_pids]:
        _LIVE_VALUES_CACHE.pop(dead_pid, None)

    def _session_key(s: dict) -> tuple:
        cwd, nm = s["cwd"].lower(), s["name"].lower()
        return (cwd, nm) if fleet_sort == "cwd" else (nm, cwd)

    sessions.sort(key=_session_key)
    for _rows in (sessions, closed, retired):      # proje etiketleri (labels.py): yalnız yerel satırlar; blueprint/ad anahtarı
        labels_mod.attach(_rows)

    payload = {
        "config_ok": ok,
        "config_code": config_code,
        "config_detail": config_detail,
        "dups": dups,
        "sessions": sessions,
        "closed": closed,
        "retired": retired,
        "label_defs": labels_mod.definitions(),
        "label_assign": labels_mod.assignments(),
        "cli_list": list(PROVIDERS.keys()),
        "cli_options": {
            name: {
                "models": p.model_choices(),
                "permission_modes": p.permission_modes(),
                "effort_levels": p.effort_levels(),
                # Yeni oturum formunun ön-dolu değerleri (Ayarlar > varsayılan, yoksa provider tercihi).
                # Uzak (gRPC) satırlar bu alanları taşımaz: panel `models[0]`/son seviyeye düşer.
                "default_model": default_model_for(p),
                "default_effort": default_effort_for(p),
                "default_permission_mode": p.default_permission_mode(),
                # permission_modes()'ın DAR alt kümesi: session çalışırken
                # (Shift+Tab ile) gerçekten değiştirilebilenler. Boş liste →
                # panel Terminal'de mod seçicisini hiç göstermez.
                "cyclable_modes": p.cyclable_modes(),
            }
            for name, p in PROVIDERS.items()
        },
        "layout_missing_deps": _missing_layout_deps(),
        "diag": _diag_status(all_live),
        "server_started_at": _WEB_PROC_START_EPOCH,
        # Salt-okunur — `py/cops service install --label` (varsa) tarafından yazılan
        # tunnel URL/label dosyaları. service.py'yi İMPORT ETMİYORUZ (o modül tunnel.log'u
        # da web.py'den bağımsız kendi tarafında tanımlıyor, aynı hafif-tekrar deseni) —
        # sadece dosya yoksa None, hiçbir zaman hata.
        "tunnel": _tunnel_info(),
        # TODO L85 (2026-09-01, kullanıcı): "Handover textini o an hangi dil
        # seçili ise o dilde göster, oradan copy paste yaparız, ayrı cli
        # açmadan." _handover() zaten bu iki sabitten `lang`'a göre birini
        # seçip gönderiyor (yukarıda) — burada ikisini de dönüp seçimi
        # frontend'e bırakıyoruz (payload'ın geri kalanıyla aynı desen:
        # backend ham veri, React yerelleştirir).
        "handover_msg": {"tr": HANDOVER_MSG_DEFAULT, "en": HANDOVER_MSG_DEFAULT_EN},
        # TODO L73 (2026-09-02, kullanıcı kararı: sunucu-taraflı ~/.claude/claudeops/
        # settings.json — roster.tsv/models.tsv'yle aynı desen, tüm cihaz/tarayıcılardan
        # aynı görünür). Her /api/status poll'unda taze okunuyor — /api/settings'e yapılan
        # bir POST'un notify_status_changed() ile diğer açık tab'lara ANINDA yansıması için.
        "settings": _redact_settings_for_wire(load_settings()),
        # 2026-09-04, "Uzak Masaüstü" sekmesi: remote_desktop.py'nin daemon
        # lifecycle durumu — diğer açık tab/cihazlar da (WS push ile) canlı
        # görsün diye buraya eklendi, ayrı bir polling endpoint'i değil.
        "remote_desktop": remote_desktop.status(),
        "ext_routes": extensions.routes(),     # eklenti yol önekleri (panel eklenti sekmelerini bununla gösterir)
        # Claude hizmetli ucli oturumlarının bugünkü $ toplamı + günlük tavan (Ayarlar > ucli_cost); ucli_cost.state() 30 sn önbellekli
        "ucli_cost": ucli_cost.state(),
        "orphan_watch": periodic.orphan_summary(),    # sahipsiz kaynak denetimi (sahip 20 Kas): sahipsiz tmux sunucusu/CLI süreci sayısı
        **authz.status_extras(),                   # eklenti ilanları (ör. `fwd`: imzalı kimlik iletimi); kanca yoksa boş
        "disk_clean": periodic.disk_summary(),     # disk %, son temizlik koşusu (sahip 20 Kas); Hostlar'da host başına gösterilir
        "build": build_info.info(),     # çalışan commit / diskteki commit / stale (merge sonrası restart yapıldı mı)
        # TOBEDECIDED#15 Phase 1 — HAFİF görünüm (2s WS/poll cadence'ine
        # biniyor, tam sonuç metni YOK): taslak kadro + aktif run özeti +
        # son birkaç run. Local-only, `web_hosts.merge_status`'a hiç girmez.
        "orch": {"draft": web_orch.get_draft(), "active": web_orch.active_summary(),
                 "recent": web_orch.list_runs(5)},
        # Değnekçi (2026-10-19) — `orch` gibi HAFİF, local-only özet (5 sn önbellekli; canlı liste
        # bu turun kendi taramasından verilir, ikinci bir proc taraması yapılmaz).
        "steward": web_steward.summary(running_names={s.name for s in all_live}),
        # Çoklu değnekçi (P6): kimlik başına hafif özet listesi; `steward` (default) alanı yukarıda AYNEN durur.
        "stewards": web_steward.stewards_summary(running_names={s.name for s in all_live}),
        # Model bazlı token özeti (son 60 dk; YALNIZ izleme, arka planda yenilenir; ilk çağrıda None = UI gizler).
        "model_usage": model_usage.summary(),
        "usage_state": _usage_state_slice(),
        # 2026-09-17, "son snapshot" — bkz. aşağıdaki "Fleet snapshot" bölümü.
        # `orch` gibi local-only, `web_hosts.merge_status`'a hiç girmez (bu
        # makinenin KENDİ fleet'inin anlık görüntüsü, uzak host'unkiyle
        # karışmamalı).
        "snapshot": _snapshot_info(),
    }
    # Uzak host'ların sessions/closed/retired'ini merge eder + "hosts" ekler —
    # SADECE web_hosts'un arka-plan poller cache'ini okur, asla burada network'e
    # gitmez (bkz. web_hosts.py modül docstring'i — neden burada fan-out YAPILMADIĞI).
    # `open_mirrors`: uzak satırlara `mirror_open` (masaüstünde pencere açık mı) damgası.
    return web_hosts.merge_status(payload, open_mirrors=open_mirrors)


def _tunnel_info() -> dict:
    def _read(fname: str) -> Optional[str]:
        try:
            return (Path(CLAUDEOPS_DIR) / fname).read_text(encoding="utf-8").strip() or None
        except (OSError, UnicodeDecodeError):      # UTF-8 olmayan dosya /api/status'u düşürmesin (D2a-1)
            return None
    return {"url": _read("tunnel_url.txt"), "label": _read("tunnel_label.txt")}


def _snapshot_info() -> dict:
    """`/api/status` payload'ının "snapshot" alanı — sadece EN SON kaydın
    meta'sı (ne zaman, kaç session, elle mi kapanışta mı), tam geçmiş listesi
    `/api/snapshot/list`'in işi (bkz. aşağıdaki "Fleet snapshot" bölümü) —
    Settings panelinin özet satırı için o kadarı gereksiz büyük."""
    snap = load_latest_snapshot()
    sessions, mirrors = snap.get("sessions"), snap.get("mirrors")     # elle bozulmuş (sayı/dize) alan /api/status'u düşürmesin
    return {"saved_at": snap.get("saved_at"), "kind": snap.get("kind"),
            "count": len(sessions) if isinstance(sessions, list) else 0,
            "mirrors": len(normalize_mirrors(mirrors)) if isinstance(mirrors, list) else 0}


_VALID_THEMES = ("system", "light", "dark")


_URL_USERINFO_RE = re.compile(r"^([A-Za-z][A-Za-z0-9+.-]*://)[^/?#]*@")


def _strip_url_userinfo(value: Any) -> Any:
    """`https://kullanıcı:parola@host/x` -> `https://host/x` (tarayıcıya parola gitmesin); dize değilse olduğu gibi."""
    return _URL_USERINFO_RE.sub(r"\1", value) if isinstance(value, str) else value


def _redact_settings_for_wire(settings: dict) -> dict:
    """`load_settings()`'in ham çıktısı hem `_status_payload()`'a (her ~2-3sn
    poll/WS push) hem `_save_settings()`'in cevabına gidiyor — `byok` alanı
    (2026-09-24, Ayarlar'a BYOK alanı eklenince) GERÇEK SIR değerleri taşıyor,
    bunları tarayıcıya (devtools/network sekmesi, WS trafiği) hiç göndermiyoruz,
    sadece "bu ENV_VAR ayarlı mı" (bool) — `/api/hosts`'un `has_token` alanıyla
    AYNI desen. Diğer TÜM ayarlar (theme/default_model/provider_bin/...) sır
    değil, olduğu gibi geçer — burada SADECE `byok`'a dokunuluyor."""
    out = dict(settings)
    out["ucli_services"] = [dict(d, endpoint=_strip_url_userinfo(d.get("endpoint")))
                            for d in normalize_ucli_services(out.get("ucli_services"))]     # UI'ya HER ZAMAN doğrulanmış/yerleşik-doldurulmuş liste; uç noktadaki kullanıcı:parola@ atılır
    if "ucli_endpoint" in out:
        out["ucli_endpoint"] = _strip_url_userinfo(out["ucli_endpoint"])
    stewards = out.get("stewards")
    if isinstance(stewards, dict):                  # ntfy topic'i parola gibi (bilen herkes okur/yazar): yalnız "ayarlı mı"
        out["stewards"] = {sid: ({**{k: v for k, v in cfg.items() if k != "ntfy_topic"}, "ntfy_topic_set": bool(cfg.get("ntfy_topic"))}
                                 if isinstance(cfg, dict) and "ntfy_topic" in cfg else cfg) for sid, cfg in stewards.items()}
    byok = out.get("byok")
    if isinstance(byok, dict):
        out["byok"] = {
            str(cli): {str(env): bool(val) for env, val in envs.items()}
            for cli, envs in byok.items() if isinstance(envs, dict)
        }
    return out


def _save_settings(patch: dict, lang: str = "tr") -> dict:
    """`/api/settings` — kısmi patch alır (gönderilmeyen anahtarlar dokunulmadan
    kalır, bkz. `settings.save_settings`'in merge mantığı). Tek doğrulama: tema
    3 değerden biri olmalı (geri kalanı — handover_effort/default_model — geçersiz
    bir değer sadece "otomatiğe düş" anlamına gelir, sert bir hata değil)."""
    theme = patch.get("theme")
    if theme is not None and theme not in _VALID_THEMES:
        return _err(lang, "invalid_theme")
    if "usage_mode" in patch and str(patch.get("usage_mode") or "").strip().lower() not in usage_poll.MODES:
        return {"ok": False, "error": "usage_mode must be tek or tick"}
    if "tunnel_protocol" in patch and str(patch.get("tunnel_protocol") or "").strip().lower() not in tunnel_proto.VALID:
        return _err(lang, "invalid_tunnel_protocol")
    new = save_settings(patch)
    tunnel_note = tunnel_proto.apply(patch["tunnel_protocol"]) if "tunnel_protocol" in patch else None
    if "ucli_cost" in patch:
        ucli_cost.invalidate()   # 30 sn önbellek: tavan/cache_ttl değişince panel hemen yeni değeri göstersin
    routing_sync = None
    if "routing_guidance" in patch or "routing_guidance_text" in patch:
        # Claude her açılışta dosyadan okur (ek iş yok); codex'in küresel AGENTS.md bloğu burada tazelenir.
        routing_sync = routing_mod.sync_global_files()
    out = {"ok": True, "settings": _redact_settings_for_wire(new)}
    if tunnel_note is not None:
        out["tunnel"] = tunnel_note
    if routing_sync is not None:
        out["routing_sync"] = routing_sync
    return out


def _settings_byok(data: dict) -> dict:
    """`/api/settings/byok`: TEK BYOK alanı (`byok[cli][env]`). `value` yoksa yalnız durum ("ayarlı mı" bool'ları), boş string
    anahtarı siler (`save_settings` kuralı). Değer yanıta ve günlüğe girmez. Uzak hosta yazmanın tek yolu budur (host-routed)."""
    if "value" not in data:
        return {"ok": True, "byok": _redact_settings_for_wire(load_settings()).get("byok") or {}}
    cli, env, value = data.get("cli"), data.get("env"), data.get("value")
    if not isinstance(cli, str) or cli not in PROVIDERS:
        return {"ok": False, "error": "unknown cli"}
    if not is_safe_env_name(env):
        return {"ok": False, "error": "invalid env name"}
    if not isinstance(value, str) or any(c in value for c in "\r\n\0"):
        return {"ok": False, "error": "value must be a single-line string"}
    new = save_settings({"byok": {cli: {env: value}}})
    return {"ok": True, "byok": _redact_settings_for_wire(new).get("byok") or {}}


def _with_ucli_error(out: dict, cli: str, name: str) -> dict:
    """Açılışta ölen ucli'nin pane'deki (CLI çıkınca `exec bash`le açık kalır) son `error:` satırını yanıta ekler.
    Yalnız o satır, maskelenmiş ve kısaltılmış; pane okunamaz ya da satır yoksa yanıt değişmez. Fırlatmaz."""
    if cli != "ucli":
        return out
    try:
        text = strip_ansi(tmux_capture(name, lines=40, join=True) or "")
        hits = [ln.strip() for ln in text.splitlines() if ln.strip().lower().startswith("error:")]
        if hits:
            line = redact_secrets(hits[-1])[:300]      # maske kısaltmadan ÖNCE: yarım kalan sır desene uymaz
            diag_log("ucli_start_error", name=name, error=line)
            out["error"] = f"{out['error']} | ucli: {line}"
    except Exception:      # noqa: BLE001  tanı eki başlatma yanıtını bozamaz
        pass
    return out


def _start(name: str, model: str = "", permission_mode: str = "", effort: str = "", fresh: bool = False,
           cli: str = "", hidden: bool = False, lang: str = "tr", cli_opts: Optional[dict] = None) -> dict:
    """Aktif bir blueprint'i ya da (Geçmiş'ten) durmuş bir instance'ı başlat/devam ettir."""
    fleet = _fleet_status()
    info = fleet.get(name)
    rec = None if info else inst_mod.get_instance(name)
    if rec is None and (not info or info["state"] != "active"):
        return _err(lang, "not_active", name=name)
    src = info or rec
    chosen_cli = cli.strip() if cli.strip() in PROVIDERS else src["cli"]
    # Tam isim, cli'dan bağımsız: blueprint'in kendi instance'larıyla yan yana açılabilmesi
    # için base'e bakılmaz; aynı isimli ikinci spawn ise `tmux new-session -A` yüzünden
    # yeni session açmaz, var olana bağlanırdı.
    if any(s.name == name for s in find_sessions(measure_cpu=False)):
        return _err(lang, "already_running", name=name)
    # src["model"] eski cli'nin modeli — kullanıcı cli'yi DEĞİŞTİRİP model alanını
    # boş bırakırsa (react: useState("") "kullan varsayılanı" anlamına gelir) burada
    # YANLIŞ cli'nin modeliyle spawn oluyordu (ör. codex'e geçip boş bırakınca "codex
    # --model claude-sonnet-5" gibi geçersiz bir çağrı — canlı kullanıcı raporu,
    # 2026-09-01). cli değişmediyse eski davranış (src["model"]) aynen korunur.
    fallback_model = (resolved_model_for(get_provider(chosen_cli), src["model"]) if chosen_cli == src["cli"]
                      else default_model_for(get_provider(chosen_cli)))
    chosen_model = model.strip() or fallback_model
    # Başlat penceresi seçenekleri (hizmet, exec): YALNIZ kabul eden provider'a ve spawn'dan ÖNCE doğrulanır;
    # geçersiz/desteklenmeyen seçenek sessizce atlanmaz, başlatma reddedilir. Blueprint'e kalıcı YAZILMAZ.
    clean_opts: dict = {}
    if cli_opts:
        prov = get_provider(chosen_cli)
        if not getattr(prov, "accepts_cli_opts", False):
            return {"ok": False, "error": f"{chosen_cli}: başlatma seçeneği desteklenmiyor"}
        clean_opts, opt_err = prov.validate_cli_opts(cli_opts)
        if opt_err:
            return {"ok": False, "error": opt_err}
    chosen_mode = permission_mode.strip() or (rec or {}).get("permission_mode") or "auto"
    chosen_effort = effort.strip() or (rec or {}).get("effort") or default_effort_for(get_provider(chosen_cli))
    # TODO.md 2026-09-30: "restart fresh" servis'i bazen traceback'siz çökertiyor —
    # bugün temiz bir start hiçbir diag_log bırakmıyordu (diag_log sadece fallback/hata
    # olaylarını yazar), yani çökme TAM bu sırada olursa hangi isimdeki hangi işlemin
    # yarıda kaldığına dair İZ yoktu. begin/end çifti best-effort (diag_log kendi
    # exception'ını yutar) — normal akışı hiç etkilemez, sadece bir sonraki olayda
    # "son görülen: start_begin, eşleşen start_end yok" gibi bir kanıt bırakır.
    diag_log("start_begin", name=name, fresh=bool(fresh), cli=chosen_cli, model=chosen_model)
    died = False
    if fresh and chosen_cli == "ucli" and _find_running_for_action(name)[0] != "exact":
        # ucli'de "yeni konuşma" = `--session <ad>` geçmişi yok: eski dosyalar arşive taşınır (ad aynı kalır, okuyucular bozulmaz)
        moved = ucli_client.archive_session_files(src["cwd"], name)
        if moved:
            diag_log("ucli_fresh_archived", name=name, files=len(moved))
    try:
        with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
            kind = spawn_session(
                name=name,
                cwd=src["cwd"],
                model=chosen_model,
                display=detect_display(),
                permission_mode=chosen_mode,
                effort=chosen_effort,
                force_new=bool(fresh),
                cli=chosen_cli,
                hidden=hidden,
                cli_opts=clean_opts or None,
            )
            t_spawn = time.monotonic()
            trust = "none"
            if chosen_cli == "claude":     # güven diyaloğu yalnız Claude'a özgü; kayıtlı (roster/instance) klasörde Yes seçilir
                trust = trust_dialog.handle(
                    name, registered=bool(src.get("cwd")), capture=tmux_capture, send_key=tmux_send_special_key,
                    send_raw=tmux_send_raw, strip=strip_ansi, log=diag_log,
                    alive=lambda: any(s.name == name for s in find_sessions(measure_cpu=False)))
            opened = _wait_stable(name, timeout=HANDOVER_PROC_WAIT_SECONDS)
            if opened:                      # "opened:true" sonra kaybolan oturum (sessiz ölüm): EARLY_DEATH_SECONDS içinde izle
                died = _died_within(name, EARLY_DEATH_SECONDS - (time.monotonic() - t_spawn))
                if died:
                    opened = False
    except TimeoutError as e:
        return {"ok": False, "error": str(e)}
    except ValueError as e:   # ör. seçilen hizmetin anahtarı yok: spawn REDDEDİLİR
        diag_log("start_refused", name=name, cli=chosen_cli, reason=str(e)[:200])
        ucli_cost.release(name)
        return ucli_cost.refusal(e)
    diag_log("start_end", name=name, kind=kind, opened=opened, trust=trust)
    if trust == "unregistered":
        ucli_cost.release(name)     # TBD#490: hata yolunda başlatma payı geri verilir (Rust apply_start ile aynı)
        return _err(lang, "start_trust_unregistered", name=name)
    if not opened and died:
        diag_log("start_failed", name=name, reason="died_early", secs=EARLY_DEATH_SECONDS, trust=trust)
        ucli_cost.release(name)     # ucli başlatma payı (günlük tavan rezervasyonu) TTL'i (120 sn) beklemesin; ucli dışı = no-op
        return _with_ucli_error(_err(lang, "start_died_early", name=name, kind=kind, secs=int(EARLY_DEATH_SECONDS)),
                                chosen_cli, name)
    if not opened:
        ucli_cost.release(name)
        return _with_ucli_error(_err(lang, "start_no_proc", name=name, kind=kind), chosen_cli, name)
    if rec is not None:
        inst_mod.mark_started(name, cli=chosen_cli, model=chosen_model,
                              permission_mode=chosen_mode, effort=chosen_effort,
                              **({"cli_opts": clean_opts} if clean_opts else {}))
    return {"ok": True, "kind": kind}


NO_EXACT_MATCH = {"ok": False, "error": "no_exact_match"}


def _spare_hosts(procs: list) -> list:
    """Aynı adda hem kabuk hem içinde elle açılmış CLI varsa Durdur YALNIZ içeridekini kapatır (kabuk yaşar; ikinci Durdur
    kabuğu kapatır)."""
    if len(procs) < 2:
        return procs
    hosts = [(p, tmux_host_pane(p.pid, p.name)) for p in procs]
    nested_in = {h.session for _, h in hosts if h}
    return [p for p, h in hosts if h or p.name not in nested_in]


def _stop(name: str, lang: str = "tr", exact: bool = False) -> dict:
    """`exact=True` (uzak değnekçi, A2): YALNIZ tam ad eşleşmesi; yoksa unique_base'e DÜŞMEZ, `no_exact_match`."""
    kind, procs = _find_running_for_action(name)
    if exact and kind != "exact":
        return dict(NO_EXACT_MATCH)
    if kind == "none":
        return _err(lang, "not_running", name=name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    # bkz. _start()'daki aynı desenin yorumu — TODO.md 2026-09-30 crash izleme
    diag_log("stop_begin", name=name, pids=[s.pid for s in procs])
    try:
        with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
            procs_now = _recheck_targets(name, exact)
            if procs_now is None:
                return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
            procs = _spare_hosts(procs_now)
            results = [kill_session_and_parent(s.pid, grace=KILL_GRACE_SECONDS, name=s.name, create_time=scanned_at(s)) for s in procs]
    except TimeoutError as e:
        return {"ok": False, "error": str(e)}
    diag_log("stop_end", name=name, results=results)
    for s in procs:
        web_agents.parent_closed(s.name, _AGENT_OPS)    # ucli üst oturum kapandıysa çocuk ajanları da kapat (asla fırlatmaz)
    return {"ok": True, "result": results}


# Panel "devir + kapat" (force'suz /api/stop): düğmenin dediğini HER oturumda yapar (değnekçi kapalı/observe, kayıtsız ya da
# uzak oturum dahil): devir mesajı -> READY FOR HANDOVER -> kapat. Devir alınamazsa/zaman aşımında KAPATMAZ, hata döner
# (arayüz "kapat"ı önerir). `human_stop_with_ho` (kayıtlı proje + değnekçi act) kendi motor yolunu korur; bu yalnız onun None döndüğü yer.
HO_STOP_TIMEOUT_SECONDS = 900.0     # üst sınır: uzun devirler 5 dk'yı aşıyor (mo 14 Kas 7 dk 44 sn); bekleme READY görününce biter
HO_STOP_REASK_FRACTION = 2 / 3      # bu orandan sonra READY yoksa devir BİR kez yeniden istenir (done 14 Kas: başka işle cevap verdi)
HO_STOP_POLL_SECONDS = 2.0
HO_STOP_REPOLL_SECONDS = 15.0       # uzak durum bayatsa poller önbelleği bu kadar daha yoklanır (poll 3 sn; ağa gitmez)


def _ho_stop_fail(lang: str, why: str, code: str) -> dict:
    tr = {"handover_failed": "Devir mesajı gönderilemedi; oturum KAPATILMADI. Devirsiz kapatmak için \"kapat\" düğmesini kullanın.",
          "handover_timeout": "Devir zamanında tamamlanmadı (READY FOR HANDOVER görünmedi); oturum KAPATILMADI. Devirsiz kapatmak için \"kapat\" düğmesini kullanın.",
          "handover_unreadable": "Oturumun son yanıtı okunamadı, devir doğrulanamaz; oturum KAPATILMADI. Devirsiz kapatmak için \"kapat\" düğmesini kullanın.",
          "ambiguous_sessions": "Uzak makinede aynı adlı birden çok çalışan oturum var, hedef belirsiz; oturum KAPATILMADI. Önce adaş oturumlardan birini o makinede kapatın."}
    en = {"handover_failed": "Could not send the handover message; session NOT closed. Use the \"close\" button to close without a handover.",
          "handover_timeout": "Handover did not finish in time (no READY FOR HANDOVER); session NOT closed. Use the \"close\" button to close without a handover.",
          "handover_unreadable": "The session's last reply could not be read, so the handover cannot be verified; session NOT closed. Use the \"close\" button to close without a handover.",
          "ambiguous_sessions": "More than one running session has this name on the remote host, so the target is ambiguous; session NOT closed. Close one of the twins on that host first."}
    msg = (en if lang == "en" else tr)[code]
    out = {"ok": False, "error": msg + (f" ({why})" if why else ""), "code": code}
    if code != "ambiguous_sessions":      # adaşta devirsiz kapatma önerilmez: hedef yine belirsiz
        out["suggest"] = "force"
    return out


def _remote_stop_row(host: str, name: str) -> Tuple[str, Optional[dict]]:
    """Devirli uzak durdurmanın hedef denetimi: ("", satır ya da None) ya da (hata kodu, None). Aynı adlı iki çalışan satır
    `ambiguous_sessions` (beklemeden); durum bayatsa `HO_STOP_REPOLL_SECONDS` boyunca yeniden yoklanır, sonra
    `handover_unreadable`."""
    deadline = time.monotonic() + HO_STOP_REPOLL_SECONDS
    while True:
        fresh, row = web_steward._remote_running_row(host, name)
        if fresh:
            return "", row
        rows = web_steward._remote_rows(host)
        if rows is not None and len(web_steward._remote_named_rows(rows, name)) > 1:
            return "ambiguous_sessions", None
        left = deadline - time.monotonic()
        if left <= 0:
            return "handover_unreadable", None
        time.sleep(min(HO_STOP_POLL_SECONDS, left))


def _stop_with_handover(name: str, lang: str = "tr", timeout: float = HO_STOP_TIMEOUT_SECONDS, exact: bool = False) -> Optional[dict]:
    """YEREL oturum: devir mesajı, READY FOR HANDOVER görününce kapat. None = devir uygulanamaz (çalışmıyor/belirsiz/konuşmasız
    ya da tmux'suz oturum): çağıran düz `_stop`a düşer (o zaten doğru hatayı verir). Devir alınamazsa kapatmaz."""
    kind, procs = _find_running_for_action(name)
    if kind not in ("exact", "unique_base") or not procs:
        return None
    if exact and kind != "exact":      # tam ad istendi: ön ek/unique_base eşleşmesi başka oturumu devrederdi; düz `_stop(exact)` no_exact_match der
        return None
    s = procs[0]
    provider = get_provider(s.cli)
    if not provider.has_conversation() or not is_tmux_backed(s.pid):
        return None
    baseline = provider.last_exchange(s.cwd, s.sid)
    if baseline is None:
        return _ho_stop_fail(lang, "", "handover_unreadable")
    baseline_marker = turns.reply_marker(provider, s.cwd, s.sid)
    live_snapshot = provider.snapshot_for_live_sid(s.cwd) if s.sid is None else None    # gönderimden ÖNCE
    res = _handover(s.name, lang=lang, exact=True)
    if not res.get("ok"):
        return _ho_stop_fail(lang, str(res.get("error") or ""), "handover_failed")
    first = timeout * HO_STOP_REASK_FRACTION
    # `sent` bilerek verilmez: devir metni kardeş oturuma da gitmiş olabilir ve yanlış eşleme oturumu kapatır.
    report: Dict[str, bool] = {}
    reply = turns.wait_for_reply(s, provider, baseline, live_snapshot, timeout=first, poll=HO_STOP_POLL_SECONDS,
                                 stable_polls=2, require_marker="READY FOR HANDOVER", cancel=None,
                                 baseline_marker=baseline_marker, report=report)
    if reply is None:
        diag_log("ho_stop_reask", name=s.name)
        res2 = _handover(s.name, lang=lang, exact=True)
        if res2.get("ok"):
            reply = turns.wait_for_reply(s, provider, baseline, live_snapshot, timeout=max(timeout - first, 1.0), poll=HO_STOP_POLL_SECONDS,
                                         stable_polls=2, require_marker="READY FOR HANDOVER", cancel=None,
                                         baseline_marker=baseline_marker, report=report)
    if reply is None:
        diag_log("ho_stop_timeout", name=s.name)
        why = turns.SID_SHARED["en" if lang == "en" else "tr"] if report.get("sid_shared") else ""
        return _ho_stop_fail(lang, why, "handover_timeout")
    diag_log("ho_stop_ready", name=s.name)
    out = _stop(s.name, lang=lang, exact=True)
    return dict(out, handover=True) if isinstance(out, dict) else out


def _remote_stop_with_handover(host: str, name: str, lang: str = "tr", timeout: float = HO_STOP_TIMEOUT_SECONDS) -> Optional[dict]:
    """UZAK oturum (tam adı çalışan satır): uzak `/api/handover` -> `/api/term/chat` ile READY FOR HANDOVER -> uzak
    `/api/stop` `force`+`exact` (devir zaten alındı). None = devir uygulanamaz (çalışan satır yok ya da konuşmasız): çağıran
    tam adlı düz durdurmaya düşer. Host durumu OKUNAMAZSA "uygulanamaz" sayılmaz: devir doğrulanamaz, kapatmaz."""
    code, row = _remote_stop_row(host, name)
    if code:
        diag_log("ho_stop_remote_unreadable", name=name, host=host, step="status", code=code)
        return _ho_stop_fail(lang, "", code)
    provider = None if row is None else get_provider(str(row.get("cli") or DEFAULT_CLI))
    if provider is None or not provider.has_conversation():
        diag_log("ho_stop_remote_skip", name=name, host=host, reason="no_running_row" if row is None else "no_conversation")
        return None
    baseline = web_orch._fetch_exchange(host, name, "", None, provider)
    if baseline is None:
        diag_log("ho_stop_remote_unreadable", name=name, host=host, step="exchange")
        return _ho_stop_fail(lang, "", "handover_unreadable")
    res, _status = web_hosts.proxy_action("/api/handover", host, {"name": name, "exact": True, "lang": lang})
    if not res.get("ok"):
        diag_log("ho_stop_send_failed", name=name, host=host, error=str(res.get("error") or ""))
        return _ho_stop_fail(lang, str(res.get("error") or ""), "handover_failed")
    diag_log("ho_stop_sent", name=name, host=host)
    first = timeout * HO_STOP_REASK_FRACTION
    reply = web_orch._wait_for_reply_remote(host, name, provider, baseline, timeout=first, poll=HO_STOP_POLL_SECONDS,
                                            stable_polls=2, require_marker="READY FOR HANDOVER", cancel=threading.Event(),
                                            push_check=None)
    # Bekleme uzundur: sonradan ikinci adaş çıktıysa ya da host okunamıyorsa istek de `/api/stop` da GİTMEZ (TBD#372).
    if reply is None:
        code = _remote_stop_row(host, name)[0]
        if code:
            diag_log("ho_stop_remote_unreadable", name=name, host=host, step="reask", code=code)
            return _ho_stop_fail(lang, "", code)
        diag_log("ho_stop_reask", name=name, host=host)
        res2, _s2 = web_hosts.proxy_action("/api/handover", host, {"name": name, "exact": True, "lang": lang})
        if res2.get("ok"):
            reply = web_orch._wait_for_reply_remote(host, name, provider, baseline, timeout=max(timeout - first, 1.0), poll=HO_STOP_POLL_SECONDS,
                                                    stable_polls=2, require_marker="READY FOR HANDOVER", cancel=threading.Event(),
                                                    push_check=None)
    if reply is None:
        diag_log("ho_stop_timeout", name=name, host=host)
        return _ho_stop_fail(lang, "", "handover_timeout")
    code = _remote_stop_row(host, name)[0]
    if code:
        diag_log("ho_stop_remote_unreadable", name=name, host=host, step="stop", code=code)
        return _ho_stop_fail(lang, "", code)
    out, _status = web_hosts.proxy_action("/api/stop", host, {"name": name, "lang": lang, "force": True, "exact": True})
    return dict(out, handover=True) if isinstance(out, dict) else out


# "devir + kapat" arka plan işleri: HTTP isteği uzun (devir ~2 dk) açık kalmaz (Cloudflare quick tunnel ~100 sn'de 524 verir ve
# oturum arkadan yine kapanırdı); {ok,pending} hemen döner, panel `/api/stop/status` yoklar. İş parçacığı daemon: servis
# yeniden başlarsa yarım iş SESSİZCE biter ve kapatma HİÇ yapılmaz (kapatma yalnız READY FOR HANDOVER SONRASI iş parçacığında).
_HO_STOP_JOBS: Dict[str, dict] = {}
_HO_STOP_LOCK = threading.Lock()
_HO_STOP_KEEP_SECONDS = 3600.0


def _ho_stop_key(host: str, name: str) -> str:
    return f"{host}:{name}"


def _ho_stop_run(key: str, host: str, name: str, lang: str, exact: bool = False, principal: Any = None) -> None:
    from .. import authz
    authz.bind_principal(principal)      # istek dışı iş parçacığı: giden kimlik imzası ve K5 olayı isteği yapanı taşısın
    try:
        if host == LOCAL_HOST_NAME:
            res = None if exact else web_steward.human_stop_with_ho(name)    # kayıtlı proje + değnekçi act: motor kendi devir/kapatma yolu (ad/proje çözer: exact'ta atlanır)
            if res is None:
                res = _stop_with_handover(name, lang=lang, exact=exact)
            if res is None:                                      # devredilecek konuşma yok / çalışmıyor: düz kapat (doğru hatayı verir)
                res = _stop(name, lang=lang, exact=exact)
        else:
            res = _remote_stop_with_handover(host, name, lang=lang)
            if res is None:      # devirsiz düz durdurma YALNIZ tam adla: uzak unique_base başka bir oturumu devirsiz kapatmasın
                res, _status = web_hosts.proxy_action("/api/stop", host, {"name": name, "lang": lang, "exact": True})
    except Exception as e:
        diag_log("ho_stop_job_error", name=name, host=host, error=repr(e))
        res = {"ok": False, "error": f"{type(e).__name__}: {e}", "code": "handover_failed", "suggest": "force"}
    if not isinstance(res, dict):
        res = {"ok": False, "error": "unexpected result"}
    diag_log("ho_stop_done", name=name, host=host, ok=bool(res.get("ok")), handover=bool(res.get("handover")),
             code=str(res.get("code") or ""))
    with _HO_STOP_LOCK:
        job = _HO_STOP_JOBS.get(key)
        if job is not None:
            job.update(state="ok" if res.get("ok") else "error", result=res, finished=time.time())
    if res.get("ok"):
        authz.emit_event("/api/stop", host, name, principal)      # K5: düz /api/stop ile aynı sahiplik kapatma olayı
    authz.bind_principal(None)
    try:
        web_ws.notify_status_changed()
    except Exception:
        pass


def _ho_stop_begin(host: str, name: str, lang: str = "tr", exact: bool = False, principal: Any = None) -> dict:
    if not name:
        return {"ok": False, "error": "name required"}
    key = _ho_stop_key(host, name)
    now = time.time()
    with _HO_STOP_LOCK:
        for k in [k for k, j in _HO_STOP_JOBS.items() if j.get("state") != "pending" and now - float(j.get("finished") or 0) > _HO_STOP_KEEP_SECONDS]:
            _HO_STOP_JOBS.pop(k, None)
        cur = _HO_STOP_JOBS.get(key)
        if cur is not None and cur.get("state") == "pending":
            return {"ok": True, "pending": True, "name": name, "host": host, "already": True}     # aynı oturuma ikinci devir gitmez
        _HO_STOP_JOBS[key] = {"state": "pending", "started": now}
    threading.Thread(target=_ho_stop_run, args=(key, host, name, lang, exact, principal), daemon=True, name=f"ho-stop-{name}").start()
    return {"ok": True, "pending": True, "name": name, "host": host}


def _ho_stop_status(host: str, name: str) -> dict:
    with _HO_STOP_LOCK:
        job = _HO_STOP_JOBS.get(_ho_stop_key(host, name))
        job = dict(job) if job else None
    if job is None:
        return {"ok": True, "state": "none"}          # hiç başlamadı ya da servis yeniden başladı (iş kayboldu, kapatma yapılmadı)
    out = {"ok": True, "state": job["state"], "started": job.get("started")}
    if "result" in job:
        out["result"] = job["result"]
    return out


class _AgentOps:
    """`web_agents`'in filo eylemleri (enjekte edilir: web_agents web.py'yi içe aktarmaz, testte gerçek spawn yok). Çocuk
    ajanlar HER ZAMAN tam adla ve penceresiz (`hidden`) açılır/durdurulur: `_start(fresh=True)` / `_stop(exact=True)`."""

    def sessions(self):
        return find_sessions(measure_cpu=False)

    def name_taken(self, name: str) -> bool:
        return inst_mod.get_instance(name) is not None or any(s.name == name for s in find_sessions(measure_cpu=False))

    def register(self, name: str, cwd: str, model: str, permission_mode: str, effort: str) -> None:
        inst_mod.record_instance(name, blueprint=None, cwd=cwd, cli="ucli", model=model,
                                 permission_mode=permission_mode, effort=effort, origin="agent")

    def forget(self, name: str) -> None:
        inst_mod.forget_instance(name)

    def start(self, name: str, model: str, permission_mode: str, effort: str, cli_opts: dict) -> dict:
        return _start(name, model=model, permission_mode=permission_mode, effort=effort, fresh=True, cli="ucli",
                      hidden=True, cli_opts=cli_opts)

    def stop(self, name: str) -> dict:
        return _stop(name, exact=True)

    def send(self, name: str, text: str) -> dict:
        return _term_input(name, text, exact=True, auto=True)


_AGENT_OPS = _AgentOps()


def _host_of(s) -> Optional[HostPane]:
    host = getattr(s, "host_pane", None)
    return host if isinstance(host, HostPane) else None


def _tmux_target(s) -> str:
    """Terminal işlemlerinin tmux hedefi: oturum adı, ya da (shell içinde elle açılan CLI) sürecin pane'i."""
    host = _host_of(s)
    return PaneTarget(host.pane_id) if host else s.name


def _inside_of(pid: int, name: str, max_age: float = 0.0) -> Optional[str]:
    """Süreç başka bir oturumun pane'indeyse o oturumun adı (panel: "shell_x içinde"), değilse None."""
    host = tmux_host_pane(pid, name, max_age=max_age)
    return host.session if host else None


def _inside_row(s) -> Dict[str, str]:
    """Durum satırının `inside` alanı; yalnız içeride açılmış CLI'de var."""
    inside = _inside_of(s.pid, s.name, max_age=_PANES_TTL) if s and is_tmux_backed(s.pid) else None
    return {"inside": inside} if inside else {}


def _not_foreground(s, name: str, lang: str) -> Optional[dict]:
    """İçerideki CLI ön planda değilse (Ctrl-Z, arka plan) yazılan her şey KABUKTA çalışırdı: reddet."""
    host = _host_of(s)
    if host is None or host.foreground:
        return None
    return dict(_err(lang, "nested_not_foreground", name=name, session=s.host_pane.session), code="nested_not_foreground")


def _nested_refusal(s, lang: str) -> Optional[dict]:
    """Devir/compact/motor gönderimi gibi ad-hedefli eylemler içerideki CLI'de yapılmaz (kabuğa ya da başka oturuma yazardı)."""
    pid = getattr(s, "pid", None)
    inside = _inside_of(pid, s.name) if pid else None
    if inside is None:
        return None
    return dict(_err(lang, "nested_unsupported", name=s.name, session=inside), code="nested_unsupported")


def _term_resolve(name: str, lang: str = "tr", exact: bool = False):
    """Terminal endpoint'lerinin ortak çözümlemesi: name → tek, canlı, tmux-backed
    Session, yoksa (None, err-dict) döner.

    2026-09-14 fix: eskiden `_find_running` kullanıyordu ve birden fazla aynı-
    base eşleşme varsa SESSİZCE `procs[0]`'ı (sıralamaya bağlı, rastgele
    hangisi) seçiyordu — input/output YANLIŞ session'a gidebilirdi (kill değil
    ama fark edilmesi zor bir yanlış-yönlendirme). `_find_running_for_action`
    artık bu belirsizliği açıkça reddediyor."""
    kind, procs = _find_running_for_action(name)
    if exact and kind != "exact":      # uzak değnekçi (A2): unique_base'e düşme
        return None, dict(NO_EXACT_MATCH)
    if kind == "none":
        return None, _err(lang, "not_running", name=name)
    if kind == "ambiguous":
        return None, _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    # Aynı adda kabuk satırı da varsa oturumun sahibi (içeride olmayan) kazanır.
    hosts = [(p, tmux_host_pane(p.pid, p.name)) for p in procs]
    s, host = next((h for h in hosts if h[1] is None), hosts[0])
    if host is not None:      # shell içinde elle açılan CLI: hedef o pane (28 Ara)
        return dataclasses.replace(s, host_pane=host), None
    if not is_tmux_backed(s.pid):
        return None, _err(lang, "not_tmux_backed", name=name)
    if not tmux_has_session(s.name):
        return None, _err(lang, "term_session_gone", name=name)
    return s, None


# `_term_output`'a ÖZEL, ucuz çözümleme yolu (2026-09-16, kullanıcı: "hala
# bizden kaynaklı gecikmeler var... lokalde bile hissedilebiliyor" —
# terminal popup'ın xterm-preload'dan SONRA da hâlâ yavaş hissettirmesi
# üzerine ölçüldü). `_term_resolve`'un `find_sessions()`'ı — bu makinede
# ~35ms, 700+ proc'u TÜM sistem genelinde tarayan bir psutil taraması —
# `/ws/term`'ün poll döngüsünde HER tick'te (200ms'de bir, açık her
# terminal için ayrı ayrı) tekrar çalışıyordu. Gereksizdi: `tmux_capture`/
# `tmux_pane_size`/`pane_is_masked_input` (hemen altta, `_term_output`)
# ZATEN isim-bazlı — tmux session'ı yaşadığı sürece İÇİNDE HANGİ PID
# çalışıyor olursa olsun doğru cevabı verirler, dolayısıyla PID-seviyesi
# kimliği her tick'te tazelemenin gerçek bir karşılığı yok. Kısa bir TTL'le
# son çözümleme cache'leniyor; tam `_term_resolve` (ambiguous/
# is_tmux_backed dahil) sadece cache boşken/süresi geçmişken çalışır.
# Mutasyon uç noktaları (`_term_input` vb.) bu cache'i KULLANMIYOR — onlar
# tek-atım kullanıcı aksiyonu, her seferinde tam/taze doğrulama ucuz
# olmasa da daha değerli.
#
# 2026-10-13: 2 sn ÇOK kısaydı. Önbellek her dolduğunda tam sistem taraması BU oturum için yeniden
# koşuyor ve maliyeti yoklama sıklığından BAĞIMSIZ: oturum başına 0,5 tarama/sn (node_b'de 1746 süreç: 69 ms,
# node_a'de 1080 süreç: 106 ms, ölçüldü; tarama GIL'i uzun tutuyor). 17 mirror node_a panelini %148, 7 mirror node_b
# panelini %211 CPU'ya çıkardı; tick'ler TTL'den uzun sürmeye başlayınca HER tick tarama yapıp kendini besledi
# (sürekli değişen pane'de kare aralığı 3,2 sn, `interval=1` bile etkisizdi). İzole yeniden üretimde (17 oturum) yalnız
# bu sabit 2 → 30: panel CPU %181 → %14, kare aralığı 2,6 → 1,0 sn. 30 sn güvenli: `_term_output` yalnız `s.name`
# (tmux oturum adı) ve `s.cli` (mod deseni) kullanır, ikisi oturum yaşadıkça sabit; tmux oturumu giderse capture None
# döner ve önbellek ANINDA düşer (`_term_output`), yani respawn bir sonraki tick'te bulunur. Hatalı çözümleme
# önbelleğe girmez (yukarıdaki dal) ve cache'i zehirlemez.
_TERM_OUTPUT_RESOLVE_TTL = 30.0  # saniye
_term_output_resolve_cache: Dict[str, tuple] = {}  # name -> (Session, resolved_at)


def _term_resolve_for_output(name: str, lang: str = "tr"):
    cached = _term_output_resolve_cache.get(name)
    now = time.monotonic()
    if cached is not None and (now - cached[1]) < _TERM_OUTPUT_RESOLVE_TTL:
        return cached[0], None
    s, err = _term_resolve(name, lang)
    if err:
        _term_output_resolve_cache.pop(name, None)
        return None, err
    _term_output_resolve_cache[name] = (s, now)
    return s, None


_MAX_VALIDATE_CANDIDATES = 20  # bir terminal-metni taramasından gelen aday listesini sınırla — her aday bir stat() çağrısı, sınırsız liste kabul etmeye gerek yok
_UPLOAD_CHUNK = 1024 * 1024  # _handle_files_upload'ın yerel yazma döngüsü bunun katları halinde okur/yazar — tüm dosya tek seferde belleğe alınmasın diye
_DOWNLOAD_CHUNK = 1024 * 1024  # indirme de aynı: dosya parça parça akar


def _files_resolve(name: str, lang: str = "tr"):
    """Dosya-gezgini endpoint'lerinin ortak çözümlemesi: name → Session (canlı
    ise gerçek proc, değilse roster'dan sentetik). `_term_resolve`'dan farkı:
    tmux-backed olması GEREKMEZ — dosya listeleme/indirme bir pty'e değil,
    sadece cwd/cli bilgisine ihtiyaç duyar (proc-presence yeterli,
    [[TODO-k]]'nın aynı kriteri).

    2026-09-14: durmuş (Devre Dışı/Emekli dahil) bir roster kaydı için de
    çalışır — `pid=0` sentetik `Session` (bu dosyada zaten `Session(name=base,
    pid=0)` deseni var, ör. `_generate_new_chat_name`'in kullandığı). Aşağıdaki
    `files_mod.list_dir`/`read_text`/`validate_candidates` SADECE `s.cwd`/
    `s.cli`'ye bakıyor, `s.pid`'e hiç dokunmuyor — canlı doğrulandı (kod
    okuması + gerçek bir kapalı roster girdisine karşı test)."""
    # TBD#56: önce tam ad, sonra TEKİL base; 2+ aday sessizce ilkini seçmez (belirsiz hata). Okuma/yazma/yükleme aynı yoldan.
    kind, procs = _find_running_for_action(name)
    if kind == "ambiguous":
        e = _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
        e["code"] = "ambiguous_name"
        return None, e
    if procs:
        return procs[0], None
    info = _fleet_status().get(name) or inst_mod.get_instance(name)
    if info:
        return Session(name=name, pid=0, cwd=info["cwd"], cli=info["cli"]), None
    return None, _err(lang, "not_running", name=name)


def _files_resolve_status(err: dict) -> int:
    """TBD#56: `_files_resolve` hatası için HTTP durumu: belirsiz ad (2+ aday) 409, diğerleri 404."""
    return 409 if isinstance(err, dict) and err.get("code") == "ambiguous_name" else 404


def _files_list(name: str, path: Optional[str], lang: str = "tr") -> dict:
    s, err = _files_resolve(name, lang)
    if err:
        return err
    result = files_mod.list_dir(s, path)
    if result["ok"]:
        return result
    return _err(lang, f"files_{result['error']}", name=name)


def _files_read(name: str, path: str, lang: str = "tr") -> dict:
    s, err = _files_resolve(name, lang)
    if err:
        return err
    text, code = files_mod.read_text(s, path)
    if code:
        limit_mb = files_mod.MAX_VIEW_BYTES / (1024 * 1024)
        return _err(lang, f"files_{code}", name=name, limit_mb=limit_mb)
    return {"ok": True, "text": text}


def _files_validate(name: str, paths: list, lang: str = "tr") -> dict:
    s, err = _files_resolve(name, lang)
    if err:
        return err
    if not isinstance(paths, list):
        return {"ok": True, "valid": []}
    candidates = [p for p in paths if isinstance(p, str)][:_MAX_VALIDATE_CANDIDATES]
    return {"ok": True, "valid": files_mod.validate_candidates(s, candidates)}


# `files.py` hata kodu -> HTTP durumu: indirme, bilet, yükleme ve değiştirme uçlarının TEK eşlemesi. Listede olmayan 400.
_FILES_ERR_STATUS = {"forbidden": 403, "is_root": 400, "not_found": 404, "bad_filename": 400, "exists": 409,
                     "too_large": 413, "io_error": 500}


def _files_err_status(code: str) -> int:
    return _FILES_ERR_STATUS.get(code, 400)


def _files_mutation_err(lang: str, name: str, target: str, result: dict) -> dict:
    """`delete_path`/`rename_path`/`make_folder`'ın dict-hata kodlarını
    (`files.py` katmanı) `files_<kod>` ERR şablonlarına çeviren TEK yer —
    üç `_files_*` wrapper'ının da tekrarlamaması için. `target`, hata
    mesajındaki `{filename}` yer tutucusuna geçen isim (silinen/yeniden
    adlandırılan/oluşturulan şeyin adı)."""
    code = result["error"]
    status = _files_err_status(code)
    # "exists" için upload'ın files_exists'i DEĞİL — o "overwrite gönderin"
    # ipucu taşıyor, ama delete/rename/mkdir'de overwrite diye bir kavram
    # yok (mkdir'de anlamsız, rename'de ayrı bir isim seçmek gerekiyor).
    key = "files_target_exists" if code == "exists" else f"files_{code}"
    err = _err(lang, key, name=name, filename=target, detail=result.get("detail", ""))
    return err, status


def _files_delete(name: str, path: str, lang: str = "tr") -> Tuple[dict, int]:
    s, err = _files_resolve(name, lang)
    if err:
        return err, _files_resolve_status(err)
    result = files_mod.delete_path(s, path)
    if not result["ok"]:
        return _files_mutation_err(lang, name, os.path.basename(path.rstrip("/")), result)
    return result, 200


def _files_rename(name: str, path: str, new_name: str, lang: str = "tr") -> Tuple[dict, int]:
    s, err = _files_resolve(name, lang)
    if err:
        return err, _files_resolve_status(err)
    result = files_mod.rename_path(s, path, new_name)
    if not result["ok"]:
        return _files_mutation_err(lang, name, new_name, result)
    return result, 200


def _files_mkdir(name: str, dir_path: Optional[str], folder_name: str, lang: str = "tr") -> Tuple[dict, int]:
    s, err = _files_resolve(name, lang)
    if err:
        return err, _files_resolve_status(err)
    result = files_mod.make_folder(s, dir_path, folder_name)
    if not result["ok"]:
        return _files_mutation_err(lang, name, folder_name, result)
    return result, 200


def _files_write(name: str, path: str, content: str, lang: str = "tr", create: bool = False) -> Tuple[dict, int]:
    """`read_text`/`_files_read`'in yazma karşılığı. `too_large`, diğer
    mutasyonların ("exists"/"bad_filename" vb.) hiçbirinde olmayan bir
    `limit_mb` yer tutucusu taşıyor — `_files_mutation_err`'ün paylaşılan
    tablosundan GEÇMİYOR (o `limit_mb` vermiyor), `_files_read`'in zaten
    kullandığı aynı özel-durumla burada da ele alınıyor."""
    s, err = _files_resolve(name, lang)
    if err:
        return err, _files_resolve_status(err)
    result = files_mod.write_text(s, path, content, create=create)
    if result["ok"]:
        return result, 200
    if result["error"] == "too_large":
        limit_mb = files_mod.MAX_VIEW_BYTES / (1024 * 1024)
        return _err(lang, "files_too_large", name=name, limit_mb=limit_mb), 413
    return _files_mutation_err(lang, name, os.path.basename(path.rstrip("/")), result)


def _open_in_vscode(target: str) -> None:
    """Fire-and-forget, `_launch_gnome_terminal`'daki AYNI desen (`spawn.py`) —
    `-n`/`--new-window` her zaman AYRI bir pencere açar (kullanıcı: "ayrı
    pencerede açsa"). `.wait()` senkron çağrılmıyor (VS Code kendi window'unu
    yönetir, HTTP isteğini bloklamamalı); global SIGCHLD=SIG_IGN YERİNE sadece
    BU child'ı arka planda reap eden bir daemon thread — aksi halde uzun
    yaşayan `py/cops web`'de zombie birikir (aynı ders, spawn.py'nin gnome-
    terminal çağrısıyla)."""
    proc = subprocess.Popen(["code", "-n", target], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    threading.Thread(target=proc.wait, daemon=True).start()


def _vscode_open(name: str, path: Optional[str], lang: str = "tr") -> dict:
    """Sadece fiziksel olarak makinenin başındaysan (ya da Uzak Masaüstü'yle o
    pencereyi görebiliyorsan) işe yarar — VS Code gerçek bir X11 penceresi
    açar, panelin kendisinden görüntülenemez/kontrol edilemez (bilerek, TODO.md).
    `path` verilmezse session'ın proje kökü (tüm proje) açılır."""
    s, err = _files_resolve(name, lang)
    if err:
        return err
    real, code = files_mod.resolve_path(s, path)
    if code:
        return _err(lang, f"files_{code}", name=name)
    if not shutil.which("code"):
        return _err(lang, "vscode_not_found")
    _open_in_vscode(real)
    return {"ok": True}


def _term_output_viewport(s, name: str, lang: str) -> Optional[dict]:
    """Mirror görüntüleyicinin kare türü (`viewport=1`, TBD#80 A): yalnız GÖRÜNÜR ekran, TEK tmux süreci.

    `_term_output` + `web_term_lite.to_lite` ile aynı alanlar ama 3 tmux süreci ve 2000 satırlık capture yerine
    1 süreç ve görünür ekran (tick başına ~29 ms → ~5 ms toplam CPU, ölçüm TODO.md 2026-10-13).

    `text` canlı filoda (40 oturum, 2026-10-13) 37'sinde eski lite karesiyle BİREBİR aynı; kalan 3'ünde yalnız
    İLK satırın başındaki SGR geçişi farklı (başka hiçbir satır değil). Sebep: tam capture'da o geçiş, kırpılan
    üst satırın bitiş rengine göre üretilir (üst satır gri bitip bu satır gri başlıyorsa SGR hiç basılmaz), görünür
    capture ise boş durumdan başlar ve ilk hücrenin rengini açıkça yazar. Doğru olan görünür capture'dır (tek
    satırlık capture ile aynı çıktı), yani eski lite kırpma o ilk hücreyi varsayılan renkte gösterebilirdi.
    Diğer fark: `urls`/`paths` boş (kayan giriş URL'si şeridi tarayıcı arayüzünün lite yolunda kalır; mirror
    görüntüleyici bu alanları hiç okumaz) ve `mode` yalnız görünür ekrandan okunur.

    Tek çağrı başarısızsa None: çağıran sıradan yola düşer, yani bu yol saf bir hızlandırmadır, bir tmux sürümünde
    çalışmazsa kare yine eskisi gibi gelir (oturum gerçekten yoksa hata mesajı da eskisiyle aynıdır)."""
    snap = tmux_pane_snapshot(_tmux_target(s))
    if snap is None:
        return None
    (cols, rows, hist, alt, tty), text = snap
    return {"ok": True, "text": web_term_lite.viewport_text(text, rows), "cols": cols, "rows": rows,
            "history_size": hist, "alternate_screen": alt, "masked": bool(tty_is_masked(tty)),
            "mode": _detect_mode_in_text(text, get_provider(s.cli)), "lite": True, "urls": [], "paths": []}


def _term_output(name: str, lang: str = "tr", viewport: bool = False) -> dict:
    s, err = _term_resolve_for_output(name, lang)
    if err:
        return err
    if viewport:
        frame = _term_output_viewport(s, name, lang)
        if frame is not None:
            return frame
    target = _tmux_target(s)
    text = tmux_capture(target, lines=2000)
    if text is None:
        _term_output_resolve_cache.pop(name, None)  # respawn/gone — sıradaki tick taze çözümlesin
        return _err(lang, "term_session_gone", name=name)
    size = tmux_pane_size(target)
    masked = pane_is_masked_input(target)
    # `mode`/`masked` ikisi de bu ZATEN çekilmiş metne/pane'e biniyor — 200ms'lik
    # poll'a ek bir tmux çağrısı EKLEMİYORLAR. mode None = bu CLI'da canlı izin
    # modu diye bir şey yok (panel seçiciyi hiç göstermez). `history_size` de
    # AYNI `tmux_pane_size` çağrısına biniyor (2026-09-14, TODO.md'nin "terminalde
    # kaç satır olduğu gösterilsin" maddesi) — pane'in gerçek scrollback boyutu,
    # `HISTORY_LIMIT`'e (2000) yaklaşınca frontend'in vurgulaması için. `alternate_screen`
    # (2026-09-29) AYNI biniş: pane alternate-screen'deyken (Claude/agy/codex'in normal
    # interaktif TUI modu) `history_size` YAPISAL olarak ~0'da donar — frontend bunu
    # görüp sayaç yerine nötr bir gösterim kullanabilsin diye ayrıca taşınıyor.
    return {"ok": True, "text": text, "cols": size[0] if size else None,
            "rows": size[1] if size else None, "history_size": size[2] if size else None,
            "alternate_screen": size[3] if size else None,
            "masked": bool(masked), "mode": _detect_mode_in_text(text, get_provider(s.cli))}


# Tek bir geçmiş isteğinin döndürebileceği en çok satır. Görüntüleyici sayfayı kendisi parçalar (3 ekran boyu);
# sınır, kazara/hatalı bir istemcinin tam 2000 satırı (200-350 KB) bu uçtan çekmesini engeller: tam geçmiş için
# zaten `/api/term/output` var.
TERM_HISTORY_MAX_LINES = 500


def _term_history(name: str, start: int, end: int, lang: str = "tr") -> dict:
    """Pane'in geçmişinden (scrollback) küçük bir aralık: `cops watch` mirror'ının geçmişte kaydırması (TBD#79).

    `start`/`end` tmux'un satır numaralarıdır (0 = görünür alanın ilk satırı, negatifler scrollback, -1 en yeni
    geçmiş satırı). Aralık pane'in gerçek sınırlarına (`-history_size` … `rows-1`) kırpılır ve `TERM_HISTORY_MAX_LINES`
    ile sınırlanır; dönen `start`/`end` GERÇEKTEN yakalanan aralıktır. `history_size` de döner: geçmiş büyüdükçe
    (yeni çıktı) satır numaraları kayar, istemci bu değerle kendi önbelleğini hizalar. `text` satırları "\n" ile
    ayırır (sondaki newline yok); alternate-screen'de (`alternate_screen`) geçmiş yoktur, yalnız görünür alan gelir.
    Çözümleme `_term_output` ile AYNI önbellekli yolu kullanır (tam sistem taraması yok)."""
    if end < start:
        return _err(lang, "invalid_range")
    s, err = _term_resolve_for_output(name, lang)
    if err:
        return err
    target = _tmux_target(s)
    size = tmux_pane_size(target)
    if size is None:
        _term_output_resolve_cache.pop(name, None)
        return _err(lang, "term_session_gone", name=name)
    cols, rows, hist, alt = size
    start, end = max(start, -hist), min(end, rows - 1)
    if end < start:
        return _err(lang, "invalid_range")
    end = min(end, start + TERM_HISTORY_MAX_LINES - 1)
    text = tmux_capture_range(target, start, end)
    if text is None:
        _term_output_resolve_cache.pop(name, None)
        return _err(lang, "term_session_gone", name=name)
    return {"ok": True, "text": text[:-1] if text.endswith("\n") else text, "start": start, "end": end,
            "history_size": hist, "rows": rows, "cols": cols, "alternate_screen": bool(alt)}


def _term_remote_query(name: str, lang: str, lite: bool, viewport: bool = False) -> Dict[str, str]:
    """Uzak host'un `/api/term/output`'una giden sorgu. `lite` yalnız istenirse eklenir:
    `lite`'ı bilmeyen eski bir host parametreyi yok sayıp tam kare döner, onu `to_lite`
    yerelde kırpar (bkz. `_term_fetch_fn`)."""
    query = {"name": name, "lang": lang}
    if lite:
        query["lite"] = "1"
    if viewport:
        query["viewport"] = "1"  # `viewport`ı bilmeyen eski host yok sayar, sıradan lite/tam kare yollar
    return query


def _term_fetch_fn(host: str, name: str, lang: str, lite: bool,
                   interval: Optional[float] = None, viewport: bool = False) -> Callable[[], dict]:
    """`/ws/term`'ün her tick'te çağırdığı kare kaynağı: yerel `_term_output`, REST-proxy ya da
    relay (ws/grpc tier). `lite` ise kaynak ne olursa olsun `to_lite` ile sarılır, böylece
    yerel, REST-proxy ve relay kaynaklı kareler AYNI dönüşümden geçer.

    `lite` uzak host'a da iletilir (2026-10-12): host↔host hop da küçük kare taşır. Sarmalayıcı
    yine de durur, çünkü (a) `lite`'ı bilmeyen eski bir host tam kare yollar, (b) gRPC tier'i
    `lite`'ı taşıyamaz; `lite:true` gelen kare `to_lite`'tan AYNEN geçer, yani çift kırpma
    olmaz. `memo` bağlantıya özel.

    `interval` (2026-10-13, `web_ws.parse_term_interval`): yalnız relay'e iletilir, relay onu uzak
    host'un `/ws/term`'ine taşır (uzak yoklama seyrekleşir). Yalnız verilirse iletilir: eski
    imzayla çağrı ve `interval`'ı bilmeyen eski bir uzak host aynen çalışır."""
    if host != LOCAL_HOST_NAME and web_hosts.get_tier(host) != "rest":
        relay_extra = {"interval": interval} if interval is not None else {}
        if viewport:
            relay_extra["viewport"] = True
        fetch_fn = web_hosts.term_output_relay(host, name, lang, lite=lite, **relay_extra)
    elif host != LOCAL_HOST_NAME:
        query = _term_remote_query(name, lang, lite, viewport)
        fetch_fn = lambda: web_hosts.proxy_get("/api/term/output", host, query)[0]
    elif viewport:
        fetch_fn = lambda: _term_output(name, lang=lang, viewport=True)
    else:
        fetch_fn = lambda: _term_output(name, lang=lang)
    if lite:
        fetch_fn = (lambda inner, memo: lambda: web_term_lite.to_lite(inner(), memo))(fetch_fn, {})
    return fetch_fn


def _term_loop_seconds(host: str, interval: Optional[float]) -> Optional[float]:
    """Bu bağlantının YEREL poll döngüsünün aralığı (`web_ws.handle_ws_term(poll_seconds=...)`).
    Relay'li (ws/grpc) uzak host'ta döngü yalnız bellekteki son kareyi okur (ucuz); `interval` uzak
    hop'a gider (`_term_fetch_fn`) ve burada varsayılan kalır ki kare yerelde ek gecikmeyle gelmesin.
    Yerel session'da ve REST-tier host'ta her tick gerçek iş (tmux / HTTP) olduğundan aralık döngünün
    kendisine uygulanır."""
    if interval is None:
        return None
    if host != LOCAL_HOST_NAME and web_hosts.get_tier(host) != "rest":
        return None
    return interval


def _term_input(name: str, text: str, lang: str = "tr", exact: bool = False, auto: bool = False) -> dict:
    """`auto`: metni insan değil motor yolluyor (değnekçi, orkestrasyon, ajan): parola durumu "gizli girdi yok" diye
    KESİN değilse gönderilmez (TBD#367). `auto` yoksa insanın panelden yazdığı girdidir (parola yazmak meşru)."""
    if len(text or "") > MAX_TERM_INPUT_CHARS:     # /api/term/raw gibi sınır: dev gövde tmux çağrısını ve istek thread'ini dakikalarca tutmasın
        return {"ok": False, "error": f"text too long (max {MAX_TERM_INPUT_CHARS} chars)", "code": "too_long"}
    s, err = _term_resolve(name, lang, exact=True) if exact else _term_resolve(name, lang)
    if err:
        return err
    refused = (_nested_refusal(s, lang) if auto else None) or _not_foreground(s, name, lang)
    if refused:
        return refused
    target = _tmux_target(s)
    _prov = get_provider(s.cli)
    if auto:     # ikinci yoklama `tmux_send_keys`te (gönderime en yakın an); bu ilki çağırana nedeni söyler
        masked = pane_is_masked_input(target)
        if masked is not False:
            diag_log("send_refused_mask", name=s.name, state="masked" if masked else "unknown", via="term_input")
            return dict(_err(lang, "term_mask_blocked", name=name), code="mask_blocked")
        blocked = open_dialog_reason(s.cli, getattr(s, "cwd", ""), getattr(s, "sid", None), getattr(s, "pid", None),
                                     strict=True)      # okunamıyorsa KAPALI (F9-10)
        if blocked:      # motor metni açık diyaloğa cevap olurdu
            diag_log("send_refused_dialog", name=s.name, reason=blocked, via="term_input")
            return dict(_err(lang, "question_open", name=name), code="question_open")
    guard = {} if auto else {"guard": False}
    ok = tmux_send_keys(target, _prov.prepare_input(text), settle_delay=_prov.input_settle_delay(), **guard)
    if ok:
        web_ws.notify_term_activity(name)
    return {"ok": True} if ok else _err(lang, "term_session_gone", name=name)


def _term_resize(name: str, cols: int, rows: int, release: bool = False, lang: str = "tr") -> dict:
    """Mirror penceresinin boyutunu oturumun pane'ine uygular (2026-10-19, kullanıcı: "uzak da büyüsün"). `release`:
    elle boyutu geri al (mirror kapanırken). Oturuma bağlı BAŞKA bir terminal istemcisi varsa (`open-window`) REDDEDER:
    tmux o durumda boyutu istemcinin penceresine göre belirler ve `resize-window` onun görünümünü bozardı."""
    s, err = _term_resolve(name, lang)
    if err:
        return err
    target = _tmux_target(s)
    if release:
        return {"ok": True, "released": tmux_release_size(target)}
    if not (isinstance(cols, int) and isinstance(rows, int) and not isinstance(cols, bool) and not isinstance(rows, bool)
            and 20 <= cols <= 500 and 5 <= rows <= 200):
        return _err(lang, "resize_bad_size", name=name)
    clients = tmux_client_count(target)
    if clients is None or clients > 0:
        return _err(lang, "resize_attached", name=name)
    if not tmux_resize_window(target, cols, rows):
        return _err(lang, "term_session_gone", name=name)
    web_ws.notify_term_activity(name)
    return {"ok": True, "cols": cols, "rows": rows}


def _term_key(name: str, key: str, lang: str = "tr") -> dict:
    if key not in ALLOWED_SPECIAL_KEYS:
        return _err(lang, "invalid_key")
    s, err = _term_resolve(name, lang)
    if err:
        return err
    refused = _not_foreground(s, name, lang)
    if refused:
        return refused
    ok = tmux_send_special_key(_tmux_target(s), key)
    if ok:
        web_ws.notify_term_activity(name)
    return {"ok": True} if ok else _err(lang, "term_session_gone", name=name)


# Tek bir canlı-yazma isteğinin taşıyabileceği en fazla karakter. Normal
# yazımda 1-2 karakter, yapıştırmada bir blok gelir — frontend zaten kendi
# tamponunu her ~25ms'de boşaltıyor, yani bu sınıra ancak GERÇEKTEN büyük bir
# yapıştırma çarpar. Amacı pane'i korumak değil (aynı metin komut kutusundan
# da gönderilebilirdi), kazara/hatalı bir istemcinin megabaytlık bir gövdeyi
# tmux tamponuna ve pane'e akıtmasını engellemek.
MAX_TERM_RAW_CHARS = 8192
MAX_TERM_INPUT_CHARS = 262144   # 256 KiB: büyük yapıştırmalar serbest, MB'lık gövde değil


def _term_raw(name: str, data: str, lang: str = "tr") -> dict:
    """Terminal görünümünün "canlı yazma" modu (2026-09-08, kullanıcı: "neden
    direk terminale yazamiyorum da text box a yazmaya mecbur kaliorum") —
    xterm.js'in `onData` callback'inden gelen ham tuş verisini pane'e olduğu
    gibi iletir.

    `/api/term/key`'in (sabit `ALLOWED_SPECIAL_KEYS` listesi) aksine keyfi
    kontrol dizilerine izin verir; `/api/term/input`'un aksine sonuna Enter
    EKLEMEZ. Yeni bir yetki açmıyor — aynı pane'e aynı metni göndermenin
    zaten iki yolu vardı, bu üçüncüsü sadece "tuş tuş" olanı."""
    if not data:
        return {"ok": True}
    if len(data) > MAX_TERM_RAW_CHARS:
        return _err(lang, "term_raw_too_long", limit=MAX_TERM_RAW_CHARS)
    s, err = _term_resolve(name, lang)
    if err:
        return err
    refused = _not_foreground(s, name, lang)
    if refused:
        return refused
    ok = tmux_send_raw(_tmux_target(s), data)
    if ok:
        web_ws.notify_term_activity(name)
    return {"ok": True} if ok else _err(lang, "term_session_gone", name=name)


_MODE_CYCLE_MAX_PRESSES = 8  # döngü uzunluğundan (≤4 bilinen mod) cömert marj
_MODE_CYCLE_POLL_DELAY = 0.6  # BTab sonrası TUI'nin yeniden çizilmesini bekle
# provider adı → {mod: derlenmiş regex}. Desenlerin KENDİSİ provider'ın
# (`mode_status_patterns()`), derleme sadece burada — `_term_output` her 200ms'de
# bir çağrıldığı için her seferinde yeniden derlemeye gerek yok.
_MODE_PATTERN_CACHE: Dict[str, Dict[str, "re.Pattern"]] = {}


def _mode_patterns(provider) -> Dict[str, "re.Pattern"]:
    cached = _MODE_PATTERN_CACHE.get(provider.name)
    if cached is None:
        cached = {m: re.compile(pat, re.IGNORECASE) for m, pat in provider.mode_status_patterns().items()}
        _MODE_PATTERN_CACHE[provider.name] = cached
    return cached


def _detect_mode_in_text(text: str, provider) -> Optional[str]:
    """Durum çubuğundan aktif izin modunu okur — TÜM capture'da değil (eski,
    kaydırılmış bir 'plan mode on' metnine yanlışlıkla yakalanmasın diye),
    sadece en sondaki birkaç DOLU satırda arar. None döner ↔ ya bu CLI'da canlı
    mod kavramı yok (provider hiç desen tanımlamamış) ya da o an ekranda hiçbir
    mod metni görünmüyor (TUI henüz açılıyor, ekran başka bir şeyle dolu) —
    HİÇBİRİ "şu modda" diye YORUMLANMAZ; bir mod varsayıp yanlış göstermektense
    "bilinmiyor" demek doğru (eski kod burada "default" varsayıyordu)."""
    patterns = _mode_patterns(provider)
    if not patterns:
        return None
    tail_lines = [ln for ln in strip_ansi(text).splitlines() if ln.strip()][-8:]
    tail = "\n".join(tail_lines)
    for mode, pattern in patterns.items():
        if pattern.search(tail):
            return mode
    return None


def _detect_current_mode(name: str, provider) -> Optional[str]:
    """`_detect_mode_in_text`'in kendi capture'ını çeken hâli — `_term_set_mode`'un
    döngüsü için (orada elde hazır bir metin yok). `_term_output` bu yolu KULLANMAZ,
    zaten çektiği metni doğrudan `_detect_mode_in_text`'e verir (200ms'lik poll'a
    ikinci bir `capture-pane` eklememek için)."""
    text = tmux_capture(name, lines=2000)
    if text is None:
        return None
    return _detect_mode_in_text(text, provider)


def _term_set_mode(name: str, target_mode: str, lang: str = "tr") -> dict:
    """Çalışan bir session'ın izin modunu Shift+Tab (`BTab`) döngüsüyle
    hedeflenen moda getirir — claude CLI'nin izin modunu doğrudan set eden bir
    slash komutu YOK (claude-code-guide ajanının resmi dokümandan doğrulaması,
    2026-09-07), TEK resmi/önerilen canlı-değiştirme yolu bu tuş döngüsü.
    Sabit bir döngü SIRASI/uzunluğu VARSAYMAZ — her basıştan sonra durumu
    yeniden okuyup hedefe ulaşılıp ulaşılmadığını kontrol eder (uyarlanabilir,
    session'a göre değişebilecek döngü kompozisyonuna dayanıklı).

    Döngü listesi provider'dan gelir: boşsa (claude dışındaki CLI'lar) İSTEK
    BAŞTAN REDDEDİLİR — eskiden bu yol, mod diye bir kavramı olmayan bir TUI'ye
    de 8 kez Shift+Tab basıp ne olduğu belirsiz bir şey tetikleyebilirdi."""
    s, err = _term_resolve(name, lang)
    if err:
        return err
    provider = get_provider(s.cli)
    cyclable = provider.cyclable_modes()
    if not cyclable:
        return _err(lang, "mode_cycle_unsupported", name=name, cli=s.cli)
    if target_mode not in cyclable:
        return _err(lang, "mode_not_cyclable", name=name, mode=target_mode, modes="/".join(cyclable))
    refused = _not_foreground(s, name, lang)
    if refused:
        return refused
    target = _tmux_target(s)
    start_mode = _detect_current_mode(target, provider)
    if start_mode == target_mode:
        return {"ok": True, "mode": start_mode, "presses": 0}
    current = start_mode
    for i in range(_MODE_CYCLE_MAX_PRESSES):
        if not tmux_send_special_key(target, "BTab"):
            return _err(lang, "term_session_gone", name=name)
        time.sleep(_MODE_CYCLE_POLL_DELAY)
        current = _detect_current_mode(target, provider)
        if current == target_mode:
            return {"ok": True, "mode": current, "presses": i + 1}
        if start_mode is not None and current == start_mode:
            # Tam tur atıldı: hedef bu session'ın döngüsünde YOK. Kritik olan
            # şu an BAŞLANGIÇ modunda olmamız — hiçbir şey değişmedi. (Eskiden
            # burada kör kör 8 kez basılıyordu: 3'lük bir döngüde bu, session'ı
            # istenmeyen bir moda taşıyıp üstüne "başarısız" demek demekti.)
            return _err(lang, "mode_cycle_unreachable", name=name, mode=target_mode, current=current)
    return _err(lang, "mode_cycle_failed", name=name, mode=target_mode, current=current or "?")


SESSION_FACTS_API = 1
SESSION_FACTS_CAPABILITIES = ["exact_target", "session_facts", "resume_context"]
SESSION_FACTS_MAX_NAMES = 50
SESSION_FACTS_TEXT_MAX = 20000


def _session_facts(names: List[str]) -> dict:
    """`GET /api/session/facts?names=a,b` (uzak değnekçi, A2): salt okur, TAM ad eşleşmesi. Ad başına yaş (saniye,
    saat kayması yok), alt ajan, bağlam token'ı, son asistan metni; çalışmayan ad için `running: false` ve boş değerler.
    Üst düzey `api` + `capabilities` yerel istemcinin yetenek yoklaması içindir (eski host bu uca 404 verir)."""
    live = {s.name: s for s in find_sessions(measure_cpu=False)}
    out: Dict[str, Any] = {}
    for name in names[:SESSION_FACTS_MAX_NAMES]:
        s = live.get(name)
        if s is None:
            out[name] = {"running": False, "started_age_s": None, "subagent_active": False,
                         "context_tokens": None, "last_assistant": "", "sid_known": False,
                         "resume_context_tokens": web_steward.resume_context_tokens(name)}   # durmuş oturum: sonraki --resume bağlamı (TBD#123)
            continue
        started = _process_started_at(s.pid)
        tokens, sub, text, warn = None, False, "", 0
        unknown = conversation_ambiguous(s, live.values())      # kardeş oturumun metni/bağlamı bu oturumunki diye verilmez
        if s.cli == "claude":
            try:
                tokens = web_steward.context_tokens_for(s.cwd, s.sid)
            except Exception:
                tokens = None
            try:
                from ..settings import steward_config
                from ..steward import context_threshold
                warn = int(context_threshold(steward_config(), s.model or "") or 0)
            except Exception:
                warn = 0
        elif s.cli != "shell":
            # claude dışı tmux-pane CLI'lar (codex/copilot): sağlayıcının kendi `live_context` kancası; satır rozeti
            # (`_context_info_cached`) bunu zaten kullanıyordu, terminal başlığı + `cops watch` çubuğu kullanmıyordu.
            try:
                tokens = None if unknown else get_provider(s.cli).live_context(s.cwd, s.sid)
            except Exception:
                tokens = None
            try:
                from ..settings import steward_config
                from ..steward import context_threshold
                warn = int(context_threshold(steward_config(), s.model or "") or 0)
            except Exception:
                warn = 0
        if s.cli != "shell":       # arka plan işi her CLI'da sağlayıcıya sorulur (codex arka plan terminali/alt ajan dahil)
            try:
                sub = bool(web_steward.subagent_active_for(s.cwd, s.sid, name=s.name, cli=s.cli))
            except Exception:
                sub = False
        try:
            text = "" if unknown else str((get_provider(s.cli).last_exchange(s.cwd, s.sid) or {}).get("assistant") or "")
        except Exception:
            text = ""
        question_open, owner_at, waiting_for, waiting_since = web_steward.owner_dialog_for(s.cwd, s.sid, s.cli, s.pid)
        out[name] = {"running": True, "question_open": question_open,
                     "owner_input_age_s": max(0.0, time.time() - owner_at) if owner_at else None,
                     "waiting_for": waiting_for,
                     "waiting_age_s": max(0.0, time.time() - waiting_since) if waiting_since else None,
                     "started_age_s": max(0.0, time.time() - started) if started else None,
                     "subagent_active": sub, "shell_only_stale": web_steward._shell_only_stale(s.cli, s.sid),
                     "context_tokens": tokens,
                     "context_warn": warn, "last_assistant": text[:SESSION_FACTS_TEXT_MAX], "sid_known": bool(s.sid)}
    return {"ok": True, "api": SESSION_FACTS_API, "capabilities": list(SESSION_FACTS_CAPABILITIES), "sessions": out}


def _term_chat(name: str, lang: str = "tr", mode: str = "last", since: int = 0) -> dict:
    """Terminal popup'ının 'Sohbet' sekmesi: capture-pane/ANSI yerine provider'ın
    kendi transcript'inden (jsonl vb.) STRUCTURED metin döndürür — xterm.js'in
    mobilde scroll/render sorunlarını tamamen bypass eder. Desteklemeyen
    provider'lar (agy/shell, henüz) için supported:false döner, hata değil —
    panel bunu "henüz yok" olarak gösterir.

    `mode="last"` (varsayılan): son user+assistant çifti (eski davranış, aynen).
    `mode="full"` (2026-09-01, kullanıcı isteği): TÜM konuşma geçmişi, sırayla
    [{"role":"user"|"assistant","text":...}, ...] — `last_exchange`'le AYNI
    destekleniyor/desteklenmiyor sözleşmesi (`full_history` None → supported:False).

    `since` (2026-09-17, kullanıcı: "chat bilgisini alirken full almama lazim...
    once ust alindi ise bir daha ustu almamalisin sadece kalanlari almalisin") —
    `mode="full"`'da: client'ın ZATEN sahip olduğu mesaj sayısı. `ChatView.tsx`
    her ~2.5s'de bir poll ediyor (`CHAT_POLL_INTERVAL_MS`) — `since` olmadan her
    poll TÜM geçmişi (uzun bir konuşmada potansiyel binlerce mesaj) yeniden
    ağdan gönderiyordu, halbuki jsonl append-only olduğu için ÇOĞU poll'da HİÇBİR
    ŞEY değişmiyor. Artık sadece `since`'ten SONRAKİ mesajlar dönüyor + her zaman
    `total` (client'ın bir SONRAKİ `since`'i hesaplaması için). `since`, mevcut
    `total`'dan BÜYÜKSE (konuşma resetlenmiş/handover ile yeni sid'e geçilmiş —
    jsonl KÜÇÜLMÜŞ demektir) 0'a clamp edilip TAM liste dönülür; client bunu ayrı
    bir bayrağa gerek KALMADAN `messages.length === total` kontrolüyle ayırt edip
    (eşitse tam liste geldi demektir → replace, değilse → append) kendini
    yeniden-eşitliyor (bkz. `ChatView.tsx`).

    2026-09-14: `_term_resolve` (canlı+tmux-backed ŞART) DEĞİL, `_files_resolve`
    kullanıyor — sohbet geçmişi `provider.last_exchange`/`full_history` üzerinden
    DİSKTEKİ transcript'ten okunuyor (bkz. o metodların kendi sözleşmesi), pty'e
    hiç ihtiyaç yok. Bu, durmuş/Devre Dışı/Emekli bir session'ın "son mesajları"
    salt-okunur görüntülemeyi (terminal olmadan) mümkün kılıyor — `_files_resolve`
    zaten roster-fallback'ini yapıyor, burada tekrar yazmaya gerek yok.

    2026-10-14 (kullanıcı: "history de goruntule de chat gorunmuyor"): o roster/instance
    fallback'i `pid=0` bir `Session` kurar ve `sid` taşımaz; `sid=None` "cwd'deki EN YENİ
    konuşma" demek, bir blueprint'in tarihli instance'ları ise AYNI cwd'yi paylaşır → Geçmiş'te
    "görüntüle" başka bir konuşmayı, çoğu zaman yeni açılmış boş bir stub'ı gösteriyordu
    ("Sen: (boş) / Asistan: (boş)"). Durmuş session'ın konuşması artık ADINDAN çözülür
    (`CliProvider.sid_for_stopped_session`); adından bulunamazsa eski davranış."""
    s, err = _files_resolve(name, lang)
    if err:
        return err
    provider = get_provider(s.cli)
    sid = s.sid
    if s.pid == 0 and sid is None:
        sid = provider.sid_for_stopped_session(s.cwd, s.name)
    if mode == "full":
        messages = provider.full_history(s.cwd, sid)
        if messages is None:
            return {"ok": True, "supported": False}
        total = len(messages)
        start = since if 0 <= since <= total else 0
        return {"ok": True, "supported": True, "messages": messages[start:], "total": total}
    exchange = provider.last_exchange(s.cwd, sid)
    if exchange is None:
        return {"ok": True, "supported": False}
    return {"ok": True, "supported": True, "user": exchange["user"], "assistant": exchange["assistant"]}


def _open_window(name: str, lang: str = "tr", force: bool = False) -> dict:
    """Windowless (tmux-only) kalmış bir session'a YENİ bir gnome-terminal penceresi
    bağlar — CLI'ı yeniden başlatmadan. `_diag_status()`'un `windowless` listesindeki
    satırlara panelde tek-tık telafi butonu için (2026-08-28)."""
    s, err = _term_resolve(name, lang)
    if err:
        return err
    # Zaten bağlı bir istemci varsa İKİNCİ bir pencere açmak session'ı
    # "çoğaltmaz", aynı pane'i aynalar — iki pencere aynı ekranı gösterir, tmux
    # pane boyutunu istemcilere göre yeniden ayarlar ve kullanıcı hangisinin
    # "gerçek" olduğunu bilemez (2026-09-07 canlı raporun ikinci yarısı tam
    # buydu). Yanlış bir windowless tespiti düzeltildi ama buton yine de bir
    # yarışta/eski veriyle basılabilir — asıl koruma burada, `force` ile
    # bilerek istenirse yine mümkün.
    host = _host_of(s)
    session = host.session if host else s.name     # içerideki CLI: barındıran oturumun penceresi
    if not force:
        clients = tmux_client_count(session)
        if clients:
            return _err(lang, "window_already_attached", name=name, count=clients)
    ok = open_window(session, s.cwd, display=detect_display())
    return {"ok": True} if ok else _err(lang, "term_session_gone", name=name)


_MIRROR_ARG_RE = re.compile(r"^[A-Za-z0-9_][A-Za-z0-9_.\-]*$")


def _x11_display_ok(display: str) -> bool:
    """`:N[.S]` biçimli bir display için X soketi var mı; başka biçim (uzak display) sorgulanamaz, geçer."""
    m = re.fullmatch(r":(\d+)(?:\.\d+)?", display or "")
    return True if m is None else os.path.exists(f"/tmp/.X11-unix/X{m.group(1)}")


def _open_mirror_window(name: str, host: str, port: int, lang: str = "tr", force: bool = False,
                        require_running: bool = True, focus: bool = True) -> dict:
    """UZAK bir session'ın terminalini BU makinenin masaüstünde `cops watch` penceresi olarak açar
    (TBD#74 Faz 2, panelde uzak satırın "masaüstüne aç" düğmesi).

    `_open_window`dan farkı: o, session'ın KENDİ makinesinde (host-routed, `HOST_ROUTED_PATHS`) bir
    tmux client penceresi açar; uzak bir session için bu uzak makinenin masaüstüne düşerdi. Bu route
    BİLEREK yerel-only (`HOST_ROUTED_PATHS`'a EKLENMEZ, aksi halde `host` alanı isteği uzak host'a
    proxy'ler ve pencere orada açılırdı); `host` burada yönlendirme hedefi değil, session'ın host'u.

    Doğrulama: host kayıtlı olmalı ve session o host'un SON bilinen durumunda (poller önbelleği, ağ
    çağrısı yok) çalışan + tmux-backed görünmeli; isim/host yalnız `[A-Za-z0-9_.-]` (argv'ye girer).
    Zaten açık bir mirror varsa (süreç taraması) ikincisi AÇILMAZ, mevcut pencere öne getirilir
    (`force` ile bilerek ikinci açılabilir).

    `require_running=False` + `focus=False`: snapshot geri yüklemesi (`_snapshot_resume`). Uzak
    session henüz çalışmıyor olabilir (yerel snapshot uzak session'ı BAŞLATMAZ); görüntüleyici
    "bekliyor" durumunda onu bekler, o yüzden varlık kontrolü atlanır (host kayıtlı mı, karakter
    kümesi, X11 yine denetlenir). Toplu geri yüklemede açık pencereleri öne getirmek gürültü olur.

    Önbellekte aynı adlı iki ÇALIŞAN satır varsa hedef belirsizdir: iki durumda da (`force` dahil) pencere
    açılmaz ya da öne getirilmez (`ambiguous_name`, TBD#380)."""
    if not host or host == LOCAL_HOST_NAME:
        return _err(lang, "mirror_local", name=name)
    if not (_MIRROR_ARG_RE.match(name) and _MIRROR_ARG_RE.match(host)):
        return _err(lang, "mirror_bad_target", name=f"{host}:{name}")
    if get_host(host) is None:
        return _err(lang, "unknown_host", name=host)
    rows = (web_hosts.get_cached(host) or {}).get("sessions") or []
    hits = [r for r in rows if isinstance(r, dict) and r.get("name") == name and r.get("running")]
    if len(hits) > 1:
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join([f"{host}:{name}"] * len(hits)))
    if require_running:
        if not hits:
            return _err(lang, "not_running", name=name)
        if not hits[0].get("tmux"):
            return _err(lang, "not_tmux_backed", name=name)
    display = detect_display()
    if not _x11_display_ok(display):
        return _err(lang, "no_x11")
    spec = f"{host}:{name}"
    if mirrors.running_mirrors().get(spec) and not force:
        return {"ok": True, "already_open": True, "focused": mirrors.focus_window(spec, display) if focus else False}
    if not open_mirror_window(host, name, port, display=display):
        return _err(lang, "mirror_launch_failed", name=spec)
    return {"ok": True, "already_open": False}


def _stop_instance(name: str, lang: str = "tr") -> dict:
    """Instance'ın kapalı/emekli hâli yok: Kapat/Emekli = durdur (durmuşsa no-op)."""
    kind, procs = _find_running_for_action(name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    if procs:
        try:
            with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
                procs_now = _recheck_targets(name)
                if procs_now is None:
                    return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
                procs = procs_now
                for s in procs:
                    kill_session_and_parent(s.pid, grace=KILL_GRACE_SECONDS, name=s.name, create_time=scanned_at(s))
        except TimeoutError as e:
            return {"ok": False, "error": str(e)}
        for s in procs:     # kilit dışında: çocuk durdurma aynı kilidi alır
            web_agents.parent_closed(s.name, _AGENT_OPS)
    return {"ok": True, "instance": True}


def _retire(name: str, lang: str = "tr") -> dict:
    fleet = _fleet_status()
    info = fleet.get(name)
    if not info and inst_mod.get_instance(name) is not None:
        return _stop_instance(name, lang)
    if not info:
        return _err(lang, "undefined", name=name)
    if info["state"] == "retired":
        return _err(lang, "already_retired", name=name)
    kind, procs = _find_running_for_action(name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    if procs:
        try:
            with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
                procs_now = _recheck_targets(name)
                if procs_now is None:
                    return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
                procs = procs_now
                for s in procs:
                    kill_session_and_parent(s.pid, grace=KILL_GRACE_SECONDS, name=s.name, create_time=scanned_at(s))
        except TimeoutError as e:
            return {"ok": False, "error": str(e)}
        for s in procs:
            web_agents.parent_closed(s.name, _AGENT_OPS)
    with _roster_lock(ROSTER_TSV):      # iki TSV tek kritik bölgede (WEB-08)
        _toggle_comment(MODELS_TSV, name, want_active=False)
        _toggle_comment(ROSTER_TSV, name, want_active=False)
    return {"ok": True}


def _close_project(name: str, lang: str = "tr") -> dict:
    """Hafif kapat: sadece models.tsv yorumla (roster.tsv AKTİF kalır, cwd hatırlanır).

    Emekli'den fark: roster.tsv dokunulmaz — "geçici durduruldu, sonra bakılacak"
    (carla/mecdtfl'nin haziran'daki "KAPALI, revizyon bekler" kullanımıyla aynı).
    py/cops close CLI komutuyla aynı mekanizma, web panelinden erişim.
    """
    fleet = _fleet_status()
    info = fleet.get(name)
    if not info and inst_mod.get_instance(name) is not None:
        return _stop_instance(name, lang)
    if not info:
        return _err(lang, "undefined", name=name)
    if info["state"] == "closed":
        return _err(lang, "already_closed", name=name)
    if info["state"] == "retired":
        return _err(lang, "retired_needs_reactivate", name=name)
    # 2026-09-14 KRİTİK FIX: eskiden `_find_running` (base-fallback) kullanıyordu
    # — bu isim base'i AYNI olan BAMBAŞKA canlı bir session'ı da (ör. tarih+
    # çakışma suffix'li bir "aynı isimde YENİ session") yakalayıp onu da
    # öldürüyordu (canlı olay: "cops" kapatılırken "cops20260914_1" da gitti).
    kind, procs = _find_running_for_action(name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    if procs:
        try:
            with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
                procs_now = _recheck_targets(name)
                if procs_now is None:
                    return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
                procs = procs_now
                for s in procs:
                    kill_session_and_parent(s.pid, grace=KILL_GRACE_SECONDS, name=s.name, create_time=scanned_at(s))
        except TimeoutError as e:
            return {"ok": False, "error": str(e)}
        for s in procs:
            web_agents.parent_closed(s.name, _AGENT_OPS)
    _toggle_comment(MODELS_TSV, name, want_active=False)
    return {"ok": True}


HANDOVER_KILL_SETTLE_SECONDS = 6.0
HANDOVER_PROC_WAIT_SECONDS = 25.0

# guard_lock() ACQUIRE etmek için bekleme süresi — spawn+kill yapan HER handler'ın
# ortak sabiti (aşağıdaki 8 `with guard_lock(timeout=...)` çağrısının hepsi bunu
# kullanır). Kilidi TUTMA süresi (kill grace ~10s + HANDOVER_KILL_SETTLE_SECONDS 6s
# + spawn + HANDOVER_PROC_WAIT_SECONDS 25s = worst-case ~45-50s+, bkz. _handover)
# eskiden 5.0s'lik bir ACQUIRE timeout'uyla KIYASLANAMAYACAK kadar uzundu — bulk
# handover'da item 1 hâlâ kilidi tutarken item 2 sadece 5s bekleyip TimeoutError
# alıyordu (item 1 BAŞARIYLA bitmiş olsa bile, sadece HTTP yanıtı istemciye zamanında
# ulaşmamıştı) → "ilk item yapıldı, diğerleri hiç dokunulmadan hata verdi" (canlı
# bulundu, 2026-08-31, 4'lü bulk handover, main'de düzeltildi + buraya port edildi).
# Worst-case'in güvenle üstünde tek bir ortak değer — istemci taraf zaten her item
# için ayrı ayrı ilerleme/hata gösteriyor, sırada bekleyen bir item için birkaç
# saniye yerine biraz daha uzun beklemek zararsız.
GUARD_LOCK_ACQUIRE_TIMEOUT = 60.0


def _handover(name: str, lang: str = "tr", exact: bool = False, extra: str = "") -> dict:
    """Wrap-up mesajını CANLI session'a enjekte eder — py/cops handover'ın TEK-session
    web karşılığı. kill/respawn YOK.

    2026-09-04 REWRITE (kullanıcı: "ho için ama fazladan bir ekran açıyorsun...
    sadece ho gonder yeter") — `_compact()`'in AYNI turdaki rewrite'ıyla AYNI
    mekanizma+gerekçe (bkz. o docstring + `handover.py`'nin modül docstring'i,
    ikisi de canlı doğrulandı). needs_ho/batch YOK (kullanıcı elle, bilerek
    tetikliyor) — sadece mesajı gönder. Roster GEREKMEZ — kayıtlı değilse proc
    `_find_running`'den bulunur. guard_lock/kill_settle/proc-presence-doğrulama'nın
    HİÇBİRİ kalmadı — hepsi kill-ile-respawn arası bir pencereyi/riski korumak
    içindi, session hiç ölmediği için o pencere yok.

    Aynı gün ikinci bir istek eklendi: "handover komutu öncesi model sonnet'e
    ve sonrası eski modele" — `handover.py`'nin `handover_faz1()`'iyle AYNI
    mantık/kod yolu (`provider.handover_model_downgrade`/`apply_live_model_switch`).

    2026-09-11 GÜNCELLEME: restore ("sonrası eski modele") adımı KALDIRILDI —
    bkz. `handover.py`'nin `handover_faz1()` içindeki 2026-09-11 yorumu. Kök
    sebep: `/model <ad>` session-scope değil, claude CLI'nin GLOBAL varsayılan
    modelini de değiştiriyor ("saved as your default for new sessions") — bir
    fable/opus session'ı restore etmek fleet'in varsayılanını (sonnet olması
    gerekirken) sessizce o modele kaydırıyordu. Artık sadece downgrade (ucuz
    modele geçiş) yapılıyor; session bir sonraki restart'ta `--model` (global'i
    kirletmeyen spawn-time yol) ile kendi gerçek modeline dönüyor.
    """
    kind, procs = _find_running_for_action(name)
    if exact and kind != "exact":      # uzak değnekçi (A2): unique_base'e düşme
        return dict(NO_EXACT_MATCH)
    if kind == "none":
        return _err(lang, "not_running", name=name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    # unique_base'te (`cli` -> tek canlı `cli20261023`) tmux oturumu/günlük HAM ada
    # değil çözülmüş oturum adına gider; ham ad yanlış/yok bir oturumu hedefler.
    name = procs[0].name
    refused = _nested_refusal(procs[0], lang)
    if refused:
        return refused
    if not is_tmux_backed(procs[0].pid):
        return _err(lang, "not_tmux_backed", name=name)
    provider = get_provider(procs[0].cli)
    # gpt-6 R09 (2026-10-03 review): `handover.py`'nin CLI yolu (Faz 1/2)
    # has_conversation()==False session'ları (örn. shell) ZATEN koruyor —
    # bu web ucu AYNI korumayı paylaşmıyordu, panelin toplu-handover butonu
    # bir shell pane'ine düz metin enjekte edebiliyordu (`_v1_eligible_sessions`/
    # `_v1_chat_completions`'ın AYNI üçlüden `has_conversation()` bacağıyla
    # tutarlı hale getirildi).
    # TBD#156 (5 Kas): kapı `wants_handover_wrapup` DEĞİL `has_conversation`: ucli wrap-up+kill/resume istemez (CLI toplu yolu
    # onu atlar) AMA değnekçi devri = oturuma devir notunu yazdırmak, sonra `fresh` yeniden açmak; ucli'ye de mesaj gitmeli.
    if not provider.has_conversation():
        return _err(lang, "no_conversation", name=name)
    message = HANDOVER_MSG_DEFAULT_EN if lang == "en" else HANDOVER_MSG_DEFAULT
    if extra:      # değnekçi: oturumun açık soruları (`steward.handover_questions_note`)
        message = message + "\n\n" + extra
    with send_lock(name) as got:      # eşzamanlı ikinci compact/handover yazmaz
        if not got:
            diag_log("send_refused_busy", name=name, op="handover")
            return _err(lang, "send_busy", name=name)
        return _handover_locked(name, lang, procs[0], provider, message)


def _handover_locked(name: str, lang: str, proc: Any, provider: CliProvider, message: str) -> dict:
    """`_handover`ın oturum kilidi altındaki kısmı: kapılar, model/effort düşürme, kapılar (yeniden), gönderim."""
    def _refusal() -> Optional[dict]:
        blocked = open_dialog_reason(proc.cli, proc.cwd, proc.sid, proc.pid, strict=True)
        if blocked:    # tuşlar diyaloğa yazılırdı (27 Kas)
            diag_log("handover_refused_dialog", name=name, reason=blocked)
            return _err(lang, "question_open", name=name)
        code = pane_refusal(name, proc.cli)      # ekranda diyalog / parola istemi / yazılı taslak
        if code:
            diag_log("send_refused_pane", name=name, op="handover", reason=code)
            return _err(lang, code, name=name)
        return None

    refused = _refusal()
    if refused:
        return refused
    diag_log("handover_start", name=name, sid=proc.sid)    # sid: sinyaller kaçarsa hangi transkripte bakıldığı

    # Model + effort düşürmesi `handover.apply_handover_downgrades`te, `handover_faz1`
    # (CLI yolu) ile TEK kopya. Orada: canlı (jsonl-doğrulanmış) model, sonra
    # ÖNBELLEK durumuna göre karar (TBD#87, 2026-10-16: sıcaksa model bırakılır,
    # soğuksa Sonnet'e düşülür, effort hep high), model'den SONRA effort (`/model`
    # effort'u yeni modele göre yeniden ayarlayabilir).
    downgrade = apply_handover_downgrades(provider, name, proc.cli, proc.cwd, proc.sid,
                                          proc.model, proc.effort, pid=proc.pid)
    if downgrade.blocked:      # TBD#399: diyalog/taslak varken mesaj YAZILMAZ; açık geçiş diyaloğu reddedilir
        provider.dismiss_stray_dialog(name)
        return _err(lang, "handover_switch_blocked", name=name, reason=downgrade.blocked)
    refused = _refusal()      # geçiş sürerken diyalog açılmış ya da sahip yazmaya başlamış olabilir
    if refused:
        if downgrade.model_to or downgrade.effort_to:
            provider.dismiss_stray_dialog(name)
        return refused

    payload = provider.prepare_input(message)
    sent = tmux_send_keys(name, payload, settle_delay=provider.input_settle_delay())

    if not sent or not tmux_submit_pending(name, payload):
        diag_log("handover_send_failed", name=name, pasted=bool(sent))
        return _err(lang, "handover_send_failed", name=name)
    # handover.py's handover_faz1() already does this (CLI batch path) — the
    # web panel's single-session handover never did (TODO.md 2026-10-06), so a
    # late "Switch model?" dialog from the downgrade above (or claude's own
    # unrelated suggestion) could sit unresolved after a web-triggered ho.
    # Short/bounded scan, same as the CLI path — never blocks past ~6s.
    provider.dismiss_stray_dialog(name)
    diag_log("handover_done", name=name)
    return {"ok": True}


# Canlı session'a enjekte edilen compact komutunun tamamlanmasını (jsonl'e yeni
# bir isCompactSummary düşmesini) en fazla bu kadar bekle — sınırsız uzayıp
# panelin "bitti" haberini sonsuza kadar geciktirmesin. bash cmd_compact'ın
# 300s'inden daha kısa (2026-09-02); 2026-09-04 rewrite'ından sonra da aynı
# değer korundu (busy bir session'daki /compact KUYRUĞA girip mevcut turn
# bitene kadar bekleyebilir — canlı doğrulandı, bkz. `_compact()` docstring'i).
COMPACT_TIMEOUT_SECONDS = 180.0
COMPACT_POLL_INTERVAL_SECONDS = 2.0


def _count_compact_summaries(jsonl: Path) -> int:
    """jsonl'deki `"isCompactSummary":true` girdi sayısı — `_compact()`'in
    tamamlanma sinyali (TUI'nin dönen/kırılgan spinner metnini parse etmek
    yerine yapısal bir dosya-içi işaret, bkz. `_compact()` docstring'i)."""
    try:
        return jsonl.read_text(encoding="utf-8", errors="ignore").count('"isCompactSummary":true')
    except OSError:
        return 0


def _compact(name: str, lang: str = "tr") -> dict:
    """`provider.compact_command()`'ı (bugün sadece claude'un `/compact`'ı) CANLI
    session'a `tmux_send_keys` ile enjekte eder — kill/respawn YOK.

    2026-09-04 REWRITE (kullanıcı: "artık tmux ile çalışıyoruz, kapatmadan
    compact olur gibi geliyor" — throwaway test session'larında CANLI
    doğrulandı, iki senaryo). Eski mekanizmanın (kill + headless `-p
    '/compact'` + resume, 2026-09-02) iki gerekçesi de artık geçersiz:
      (a) "aynı jsonl'e eşzamanlı iki process yazmasın diye kill şart"
          ([[claude-2183-conversation-truncation]] sınıfı risk) — ama
          `tmux_send_keys` AYRI bir process başlatmıyor, insan gibi AYNI canlı
          process'in pty'sine tuş basıyor; o risk sınıfı hiç yok.
      (b) "CLI-argümanı bir ilk mesajın slash-command mi düz metin mi
          işlendiği doğrulanmamıştı" — ama panelin "mesaj gönder" özelliği
          (Terminal view) ZATEN aynı `tmux_send_keys` yolunu kullanıyor,
          insan input'undan ayırt edilemez; slash-command olarak doğru
          işlendiği canlı doğrulandı.
    Canlı doğrulanan 2 senaryo (throwaway `compacttest0904`/`busycompact0904`,
    gerçek fleet'e dokunulmadan, iş bitince kill edildi):
      1. IDLE session'a enjekte edilince direkt çalışıyor ("⎿ Compacted").
      2. BUSY (bir turn ortasında) session'a enjekte edilince CLI onu
         OTOMATİK KUYRUĞA ALIYOR ("Press up to edit queued messages") —
         mevcut işi kesmiyor/bozmuyor, iş bitince kendiliğinden işleniyor.
         (Bu yüzden `COMPACT_TIMEOUT_SECONDS` cömert tutuldu — kuyrukta
         beklerken mevcut turn'ün süresi de bu pencereye dahil.)

    Kill/respawn gitmesiyle `guard_lock`'a da gerek KALMADI — `guard_lock`'un
    TEK amacı kill-ile-respawn arası "session hiç yok" penceresinde guard
    cron'un araya girip dup açmasını önlemekti (bkz. eski implementasyonun
    docstring'i); artık session hiç ölmüyor, öyle bir pencere yok. Pencere de
    HİÇ kapanmıyor/açılmıyor (2026-09-04'ün asıl sorusu tam buydu — compact
    için cevap: artık hayır).

    Sadece `provider.compact_command()` destekleyenler kullanabilir — bugün
    sadece `claude`. `resolve_resume_id`'nin claude-özel `find_latest_jsonl`'a
    dayanması da zaten aynı sınırlamayı taşıyor; başka bir provider gerçekten
    compact kazanırsa (kendi tmux-injection sözdizimiyle) O ZAMAN genellenir.
    """
    kind, procs = _find_running_for_action(name)
    if kind == "none":
        return _err(lang, "not_running", name=name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    name = procs[0].name      # unique_base: ham ad değil çözülmüş oturum (bkz. `_handover`)
    refused = _nested_refusal(procs[0], lang)
    if refused:
        return refused
    fleet = _fleet_status()
    info = fleet.get(name)
    chosen_cli = info["cli"] if info else procs[0].cli
    provider = get_provider(chosen_cli)
    command = provider.compact_command()
    if command is None:
        return _err(lang, "compact_unsupported_cli", name=name)
    cwd = info["cwd"] if info else procs[0].cwd

    with send_lock(name) as got:      # tamamlanana dek tutulur: kuyruktaki `/compact`ın üstüne ikincisi yazılmaz
        if not got:
            diag_log("send_refused_busy", name=name, op="compact")
            return _err(lang, "send_busy", name=name)
        return _compact_locked(name, lang, procs[0], chosen_cli, command, cwd)


def _compact_locked(name: str, lang: str, proc: Any, cli: str, command: str, cwd: str) -> dict:
    provider = get_provider(cli)
    # `find_latest_jsonl(cwd)` (mtime tahmini) DEĞİL: aynı cwd'yi paylaşan
    # başka bir session varken yanlış dosyayı izlemeye başlayıp 180s timeout'a
    # düşen COMPACT HATASI buradaydı (2026-09-14 fix, bkz. TODO.md). Bilinen
    # sid varsa `jsonl_path_for` TAM o dosyayı hedefler, yoksa aynı mtime
    # fallback'e düşer (davranış fresh/--new session'lar için değişmedi).
    jsonl = jsonl_path_for(cwd, proc.sid)
    if jsonl is None:
        diag_log("compact_no_jsonl", name=name)
        return _err(lang, "compact_no_jsonl", name=name)
    baseline = _count_compact_summaries(jsonl)

    blocked = open_dialog_reason(proc.cli, proc.cwd, proc.sid, proc.pid, strict=True)
    if blocked:
        diag_log("compact_refused_dialog", name=name, reason=blocked)
        return _err(lang, "question_open", name=name)
    code = pane_refusal(name, cli)      # ekranda diyalog / parola istemi / yazılı taslak
    if code:
        diag_log("send_refused_pane", name=name, op="compact", reason=code)
        return _err(lang, code, name=name)

    diag_log("compact_start", name=name)
    if not tmux_send_keys(name, command, settle_delay=provider.input_settle_delay()):
        diag_log("compact_send_failed", name=name)
        return _err(lang, "compact_send_failed", name=name)

    deadline = time.monotonic() + COMPACT_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        time.sleep(COMPACT_POLL_INTERVAL_SECONDS)
        if _count_compact_summaries(jsonl) > baseline:
            diag_log("compact_done", name=name)
            return {"ok": True}
    diag_log("compact_timeout", name=name)
    return _err(lang, "compact_timeout", name=name, timeout=COMPACT_TIMEOUT_SECONDS)


# `/usage`'ın çıktısı jsonl'e YAZILMIYOR (account/billing meta-verisi, bir
# konuşma turu DEĞİL) — `_compact()`'in yapısal "isCompactSummary" imzasının
# muadili yok, o yüzden burada sabit bir bekleme + pane-capture yeterli
# (`TerminalView`'in kendi 200ms poll'undan çok daha seyrek çağrılan, kullanıcı
# Ayarlar>Kullanım sekmesini AÇTIĞINDA tetiklenen bir aksiyon, sürekli poll
# EDİLMİYOR — bkz. `_usage_all()`'ın çağrıldığı yer).
USAGE_SETTLE_SECONDS = 3.0


USAGE_FRESH_TIMEOUT = 45.0


_USAGE_TRANSCRIPT_DIR = os.path.expanduser("~/.claude/projects/-tmp")      # `claude -p /usage` cwd=/tmp ile çalışır


def _prune_usage_transcripts(since: float, base: Optional[str] = None) -> int:
    """`claude -p /usage` her çağrıda küçük bir transkript bırakır (yerel komut: asistan turu YOK, maliyet 0; 18 Kas ölçüm). 5 dk aralıkla günde 288
    dosya olur ve chat_backup'a girer: YALNIZ `since` sonrası oluşan, küçük (<=20 KiB) ve yalnız `/usage` yerel komutunu içeren (asistan turu
    olmayan) dosyalar silinir. Silinen sayıyı döner; asla fırlatmaz."""
    d = base or _USAGE_TRANSCRIPT_DIR
    n = 0
    try:
        names = os.listdir(d)
    except OSError:
        return 0
    for fn in names:
        if not fn.endswith(".jsonl"):
            continue
        path = os.path.join(d, fn)
        try:
            st = os.stat(path)
            if st.st_mtime < since or st.st_size > 20 * 1024:
                continue
            with open(path, encoding="utf-8") as f:
                txt = f.read()
            if "<command-name>/usage</command-name>" in txt and '"type":"assistant"' not in txt and '"role":"assistant"' not in txt:
                os.remove(path)
                n += 1
        except OSError:
            continue
    return n


def _usage_fresh(provider) -> Optional[dict]:
    """Oturumsuz okuma: `provider.usage_fresh_argv()` kısa ömürlü süreç (model turu yok). Başarısızlıkta None (çağıran oturum
    yoluna düşer). CLAUDE* ortam değişkenleri süzülür (iç içe oturum işareti sızmasın), anahtar argv'ye girmez."""
    argv = provider.usage_fresh_argv()
    if not argv:
        return None
    import subprocess
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE_CODE", "CLAUDECODE"))}
    started = time.time() - 2.0
    try:
        r = subprocess.run(argv, capture_output=True, text=True, timeout=USAGE_FRESH_TIMEOUT, env=env, cwd="/tmp", stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired as e:      # giriş yapılmamış CLI OAuth kodu bekleyip zaman aşımına düşer
        return _usage_auth_row(provider, e.stdout, e.stderr)
    except (OSError, subprocess.SubprocessError):
        return None
    finally:
        if os.path.basename(argv[0]).startswith("claude"):
            _prune_usage_transcripts(started)
    entries = provider.parse_fresh_usage(strip_ansi(r.stdout or "")) if r.returncode == 0 else None
    if not entries:
        return _usage_auth_row(provider, r.stdout, r.stderr) if r.returncode != 0 else None
    return {"available": True, "checked_via": "fresh", "entries": entries}


def _usage_auth_row(provider, *outputs) -> Optional[dict]:
    """Başarısız oturumsuz okumanın çıktısı "giriş yok" diyorsa o satır, değilse None. Çıktı (OAuth adresi taşır) saklanmaz."""
    text = "\n".join(o.decode("utf-8", "replace") if isinstance(o, bytes) else (o or "") for o in outputs)
    return {"available": False, "reason": "auth_required"} if provider.usage_auth_missing(text) else None


_USAGE_TUI_TTL = 1800.0                  # TUI okuması ağır (~15 sn, tmux+CLI açılışı): 30 dk'da bir (sahip 19 Kas: "seyrek yeterli")
_USAGE_TUI_CACHE: Dict[str, tuple] = {}


def _usage_fresh_tui(provider, now: Optional[float] = None) -> Optional[dict]:
    """TTL'li sarmalayıcı: vade dolmadıysa son BAŞARILI okuma (periodic 5 dk'da bir çağırır); başarısız okuma son iyi değeri silmez."""
    now = time.time() if now is None else now
    hit = _USAGE_TUI_CACHE.get(provider.name)
    if hit and now - hit[0] < _USAGE_TUI_TTL:
        return hit[1]
    res = _usage_fresh_tui_run(provider)
    if res is not None:
        _USAGE_TUI_CACHE[provider.name] = (now, res)
        return res
    if hit and now - hit[0] < 2 * _USAGE_TUI_TTL:
        return {**hit[1], "stale_read": True}
    return None


_USAGE_BOX_CHARS = str.maketrans({c: " " for c in "│╭╮╰╯"})      # diyalog kutusu: seçenek satırı `│ ❯ 1. Yes │`
_USAGE_SOCK_PREFIX = "cops-usage-"
_USAGE_SOCK_MAX_AGE = 600.0      # bir okuma en çok ~45 sn sürer; 10 dk'dan eski soket yetimdir (panel okuma ortasında öldürüldü/yeniden başlatıldı)


def _usage_sock_dir() -> str:
    return f"/tmp/tmux-{os.getuid()}"


def _isolated_state() -> bool:
    """`CLAUDEOPS_DIR` varsayılan (`~/.claude/claudeops`) değilse bu panel izole/e2e/test'tir."""
    from ..paths import CLAUDEOPS_DIR as cd, CLAUDE_DIR as cl
    return os.path.realpath(cd) != os.path.realpath(os.path.join(cl, "claudeops"))


_USAGE_MENU_RE = re.compile(r"\u276f\s*\d+\.\s")


def _usage_menu_open(text: str) -> bool:
    """İmleç numaralı bir menüde (giriş yöntemi vb.): istem DEĞİL, komut/Enter yazılmaz."""
    return bool(_USAGE_MENU_RE.search(text))


def usage_tui_sweep(now: Optional[float] = None, sock_dir: Optional[str] = None) -> int:
    """Yetim `cops-usage-*` tmux sunucularını kapat + soket dosyalarını sil (sahip bug 20 Kas: panel restart'ı okuma ortasında `finally`yi
    atlatınca 19 Kas'tan 20 Kas'a açık kalan copilot sunucuları). Yetim = pid'i ölü ya da soket mtime'ı `_USAGE_SOCK_MAX_AGE`'den eski
    (şu an çalışan kendi okumamız taze, dokunulmaz). Kapatılan sayısı döner; asla fırlatmaz."""
    import subprocess
    t = time.time() if now is None else now
    d = sock_dir or _usage_sock_dir()
    n = 0
    try:
        names = [x for x in os.listdir(d) if x.startswith(_USAGE_SOCK_PREFIX)]
    except OSError:
        return 0
    for name in names:
        path = os.path.join(d, name)
        try:
            age = t - os.stat(path).st_mtime
        except OSError:
            continue
        try:
            pid = int(name.rsplit("-", 1)[1])
        except (ValueError, IndexError):
            pid = 0
        alive = False
        if pid and pid != os.getpid():
            try:
                os.kill(pid, 0)
                alive = True
            except PermissionError:
                alive = True
            except OSError:
                alive = False
            except OverflowError:       # gerçek bir pid değil: bizim açtığımız ad olamaz, dokunma
                continue
        elif pid == os.getpid():
            alive = True
        if alive and age < _USAGE_SOCK_MAX_AGE:
            continue
        if not os.path.islink(path):      # bağ başka bir sunucuya (filo) gidebilir: yalnız bağın kendisi silinir
            try:
                subprocess.run(["tmux", "-L", name, "kill-server"], capture_output=True, timeout=10)
            except (OSError, subprocess.SubprocessError):
                pass
        try:
            os.unlink(path)
        except OSError:
            pass
        n += 1
        diag_log("usage_tui_orphan_closed", sock=name, age=int(age), pid_alive=alive)
    return n


def _usage_fresh_tui_run(provider) -> Optional[dict]:
    """Oturumsuz okuma, TUI yolu: ayrı tmux soketinde geçici CLI (fleet'e/oturumlara dokunmaz), `/usage` yaz, ekranı oku, kapat.
    Başarısızlıkta None. Soket HER yolda kapatılır. CLI panelin KENDİ boş klasöründe (0700) açılır: güven diyaloğu çıkarsa
    yalnız "bu oturum için Yes" seçilir (`trust_dialog.handle`); diyalog açıkken ya da istem görünmeden komut YAZILMAZ
    (25 Kas node_a: `/tmp` güvenilir değildi, `/usage` diyaloğa gitip okuma hep düşüyordu)."""
    argv = provider.usage_fresh_tui_argv()
    cmd = provider.usage_command()
    if not argv or not cmd:
        return None
    if _isolated_state():       # izole/e2e/test paneli gerçek copilot/claude'a DOKUNMAZ (19 Kas yetim sunucuların kaynağı)
        return None
    import subprocess
    usage_tui_sweep()      # önceki (öldürülmüş panelden kalan) yetimleri topla
    sock = f"{_USAGE_SOCK_PREFIX}{provider.name}-{os.getpid()}"
    base = ["tmux", "-L", sock]
    if shutil.which("timeout"):      # panel okuma ortasında ölse bile CLI kendiliğinden biter, tek oturumluk sunucu da onunla gider
        argv = ["timeout", "90"] + list(argv)

    def _t(*a, timeout=10):
        return subprocess.run(base + list(a), capture_output=True, text=True, timeout=timeout)

    def _screen() -> str:
        return strip_ansi(_t("capture-pane", "-p", "-t", "0").stdout or "")
    def _dialog_screen(_name: str = "") -> str:
        return _screen().translate(_USAGE_BOX_CHARS)

    def _ready() -> bool:
        deadline = time.time() + 25
        while time.time() < deadline:
            res = trust_dialog.handle(sock, registered=True, capture=_dialog_screen,
                                      send_key=lambda _n, k: _t("send-keys", k), send_raw=lambda _n, k: _t("send-keys", "-l", k),
                                      strip=lambda s: s, log=diag_log, wait=10.0, step=0.5)
            if res == "unregistered":       # Yes seçilemedi: kör tuş yok
                return False
            text = _dialog_screen()
            if "❯" in text and not trust_dialog.is_trust_dialog(text) and not _usage_menu_open(text):
                return True
            time.sleep(0.5)
        return False
    try:
        from ..paths import CLAUDEOPS_DIR
        cwd = os.path.join(CLAUDEOPS_DIR, "usage-cwd")
        os.makedirs(cwd, mode=0o700, exist_ok=True)
        # `exec`: kabuk dash ise araya girip `timeout`u arka plan grubuna düşürüyor, CLI ilk okumada duruyordu
        r = _t("new-session", "-d", "-x", "200", "-y", "50", "-c", cwd, "exec " + shlex.join(argv))
        if r.returncode != 0 or not _ready():
            return None
        _t("send-keys", "-l", cmd)
        time.sleep(0.5)
        _t("send-keys", "Enter")
        entries = None
        deadline = time.time() + 15
        while time.time() < deadline and not entries:
            time.sleep(1.0)
            entries = provider.parse_fresh_usage(_screen())
        try:
            _t("send-keys", "-l", "/exit")
            _t("send-keys", "Enter")
        except (OSError, subprocess.SubprocessError):
            pass
    except (OSError, subprocess.SubprocessError):
        return None
    finally:
        try:
            subprocess.run(base + ["kill-server"], capture_output=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            pass
        try:        # kill-server sonrası soket dosyası kalabilir (pid'e özgü ad: birikmesin)
            os.unlink(f"/tmp/tmux-{os.getuid()}/{sock}")
        except OSError:
            pass
    if not entries:
        return None
    return {"available": True, "checked_via": "fresh_tui", "entries": entries}


# Oturumsuz/oturumlu kullanım yolu OLMAYAN sağlayıcıların "desteklenmiyor" yerine NEDENİ (18 Kas araştırması, kaynak ve deneme sonucu).
_NO_USAGE_NOTES = {
    "codex": {
        "tr": "codex 0.166: `codex exec` içinde /status ya da kota komutu yok (yalnız TUI); rollout `token_count.rate_limits` bu hesapta null; "
              "kullanım sınırı mesajı (yenilenme zamanı) yalnız bir koşu reddedilince çıkar: reviewer engelinde görünür.",
        "en": "codex 0.166: `codex exec` has no /status or quota command (TUI only); rollout `token_count.rate_limits` is null on this account; "
              "the usage limit message (with the reset time) only appears when a run is rejected: it shows up in the reviewer block.",
    },
    "ucli": {
        "tr": "ucli bir model hizmeti değil istemcidir: kota hizmete bağlıdır. Evren için `api:Evren` satırı (GET /v1/quota), Claude hizmeti için "
              "`api:Anthropic API` satırı (yerel --usage-log sayacı).",
        "en": "ucli is a client, not a model service: quota depends on the service. For Evren see the `api:Evren` row (GET /v1/quota), for the "
              "Claude service the `api:Anthropic API` row (local --usage-log counter).",
    },
}


def _no_usage_row(cli_name: str) -> dict:
    note = _NO_USAGE_NOTES.get(cli_name)
    if note is None:
        return {"supported": False}
    return {"supported": True, "available": False, "reason": "no_account_usage", "note": note["tr"]}


def _usage_localized(res: dict, lang: str) -> dict:
    """`/api/usage` yanıtındaki arka uç metinlerini istek diline çevirir (`usage_state` dilden bağımsız tek kopya tutar, TR yazılır):
    codex/ucli notu `_NO_USAGE_NOTES`ten, `api:*` satırları girdilerin `label_en`/`detail_en` alanlarından. Girdiyi DEĞİŞTİRMEZ."""
    if lang != "en":
        return res

    def _row(name: str, row: Any) -> Any:
        if not isinstance(row, dict):
            return row
        if name in _NO_USAGE_NOTES and row.get("reason") == "no_account_usage":
            row = {**row, "note": _NO_USAGE_NOTES[name]["en"]}
        if row.get("entries"):
            row = {**row, "entries": [{**e, "label": e.get("label_en", e.get("label")), "detail": e.get("detail_en", e.get("detail"))}
                                      if isinstance(e, dict) and "label_en" in e else e for e in row["entries"]]}
        return row
    return {**res, "providers": {name: _row(name, row) for name, row in (res.get("providers") or {}).items()}}


def _usage_all(only: Optional[set] = None) -> dict:
    """Ayarlar>Kullanım sekmesi için — HER provider'ı sırayla kontrol eder.

    Kapsam bilerek "hesap" seviyesinde: session-BAZLI bir aksiyon değil (bir
    `name` almıyor), bir provider için ŞU AN çalışan İLK tmux-backed session
    üzerinden sorar (kullanım/kota o CLI'nın hesabına ait, hangi session
    olduğu önemsiz). O provider'ın hiç çalışan session'ı yoksa şu an
    kontrol EDİLEMEZ (yeni bir session açmak sırf kontrol için gereksiz/
    müdahaleci olurdu) — `available:false, reason:"no_running_session"`.

    `usage_command()` None dönen provider'lar (2026-09-13 canlı doğrulandı:
    agy, codex — ikisinde de gerçek bir mekanizma BULUNAMADI, icat
    edilmedi) `supported:false` ile döner, `shell` zaten `PROVIDERS`'ta var
    ama `has_conversation()==False` olduğundan burada da anlamsız — yine de
    listelenir (`supported:false`, tutarlılık için, "gizlice atlanan" bir
    provider olmasın diye) `if cli=="shell"` YOK, sadece `usage_command()`
    None dönüyor olması yeterli ayrım."""
    out: Dict[str, dict] = {}
    api_box: Dict[str, dict] = {}
    api_thread: Optional[threading.Thread] = None
    if only is None or "api" in only:
        # API anahtarlı sağlayıcıların ağ okuması (Evren/Anthropic/OpenRouter/Groq) oturum okumalarıyla AYNI ANDA yürür: toplam
        # süre ~10 sn -> en yavaşın süresi (sahip 19 Kas: "ilk denemede 503"; uzun istek tünel/aracıda zaman aşımı riski).
        def _api_read() -> None:
            try:
                from .. import api_balance, settings as _st, ucli_cost as _uc
                api_box.update(api_balance.collect((_st.load_settings().get("byok") or {}).get("ucli") or {}, _uc.state()))
            except Exception as e:      # asla kullanım sekmesini düşürme; hata metnine anahtar girmez
                diag_log(f"usage api_balance: {type(e).__name__}")
        api_thread = threading.Thread(target=_api_read, daemon=True, name="usage-api-balance")
        api_thread.start()
    for cli_name, provider in PROVIDERS.items():
        if only is not None and cli_name not in only:
            continue        # `usage_mode: tick` yalnız vadesi gelenleri okur
        command = provider.usage_command()
        if command is None:
            out[cli_name] = _no_usage_row(cli_name)
            continue
        fresh = _usage_fresh(provider)
        if fresh is None:
            fresh = _usage_fresh_tui(provider)
        if fresh is not None:
            out[cli_name] = {"supported": True, **fresh}
            continue
        # P0 (23 Kas): CANLI oturuma /usage enjekte eden yedek yol KALDIRILDI (node_b'de fresh düşünce boştaki oturuma ayarlar
        # penceresi düşüyordu; eskiden de Escape görev kesiyor, masked'a metin karışıyordu). Oturumsuz okuma düşerse
        # yalnız "okunamadı" döner, hiçbir oturuma tmux_send_keys gitmez.
        argv = provider.usage_fresh_argv() or provider.usage_fresh_tui_argv()
        reason = "not_installed" if argv and not shutil.which(argv[0]) else "read_failed"
        out[cli_name] = {"supported": True, "available": False, "reason": reason}
    if api_thread is not None:
        api_thread.join(timeout=60)
        out.update(api_box)
    return {"ok": True, "providers": out}


def _usage_state_slice() -> dict:
    """/api/status dilimi: tek kaynak durumun özeti (bayat bayrağıyla); okuyucu kendi ölçmez. Asla fırlatmaz."""
    try:
        from .. import usage_state
        return usage_state.get()
    except Exception:
        return {"at": 0, "stale": True, "providers": {}}


def _usage_without_auth_backoff(only: Optional[set]) -> Tuple[Optional[set], list]:
    """Periyodik okuma (periodic/tick) için `(only, atlananlar)`: girişsiz CLI her turda açılmaz (`usage_state.auth_backoff`)."""
    from .. import usage_state
    names = set(only) if only is not None else set(PROVIDERS) | {"api"}
    skipped = names & usage_state.auth_backoff()
    return (names - skipped if skipped else only), sorted(skipped)


def usage_refresh(source: str = "panel") -> dict:
    """TEK okuma işi (periodic `usage_refresh` ve panelin "Kullanımı kontrol et" düğmesi): `_usage_all()` + `usage_state.set_all`. Asla fırlatmaz.
    Düğme her sağlayıcıyı hemen okur; `periodic` girişsiz olanları seyrek dener ve `auth_backoff` listesinde bildirir."""
    from .. import usage_state
    only, skipped = _usage_without_auth_backoff(None) if source == "periodic" else (None, [])
    res = _usage_all(only)
    if skipped:
        res["auth_backoff"] = skipped
    try:
        usage_state.set_all(res.get("providers") or {}, source=source)
    except Exception as e:      # yazma hatası kullanım sekmesini düşürmesin
        diag_log(f"usage_state yazılamadı: {type(e).__name__}")
    return res


def usage_cached_view() -> dict:
    """`POST /api/usage {cached:true}`: merkezi kaynaktan (`usage_state`, periodic `usage_refresh` yazar) OKUR, okuma YAPMAZ; yaşı taşır."""
    from .. import usage_state
    st = usage_state.get()
    return {"ok": True, "cached": True, "providers": st["providers"], "at": st["at"],
            "age_secs": st["age_secs"], "stale": st["stale"], "source": st["source"]}


def _usage_kinds() -> dict:
    """Ad -> açık oturum ister mi (tick'te 30 dk aralık). Oturumsuz yolu olan (claude, API anahtarlıları) hep vadeli."""
    kinds = {n: p.usage_fresh_argv() is None for n, p in PROVIDERS.items() if p.usage_command() is not None}
    kinds["api"] = False
    return kinds


def _usage_collect_store(only: Optional[set] = None) -> dict:
    """Değnekçi tick okuması (usage_mode=tick) de aynı tek kaynağa yazar."""
    from .. import usage_state
    res = _usage_all(_usage_without_auth_backoff(only)[0])
    try:
        usage_state.set_all(res.get("providers") or {}, source="tick")
    except Exception as e:
        diag_log(f"usage_state yazılamadı: {type(e).__name__}")
    return res


web_steward.set_usage_collector(_usage_collect_store, _usage_kinds)


# `/context`'in çıktısı da (`/usage` gibi) jsonl'e yazılmıyor — sabit bekleme +
# pane-capture yeterli. `/usage`'ın 3.0s'inden biraz daha kısa: `/context`
# hesaplaması yerel/anlık görünüyor (canlı doğrulandı, 2026-09-22 — komut
# gönderildikten 2s sonra alınan capture'da tüm çıktı, uzun MCP-tool
# dökümü dahil, zaten tamdı), ağ round-trip'i gerektiren `/usage`'ın aksine.
CONTEXT_SETTLE_SECONDS = 2.0


def _context(name: str, lang: str = "tr") -> dict:
    """`provider.context_command()`'ı (bugün sadece claude'un `/context`'i)
    Terminal penceresi AÇIK olan O TEK, İSİMLE hedeflenen session'a enjekte
    edip context-window doluluğunu döndürür — `_usage_all()`'ın (hesap-
    seviyesi, provider başına RASTGELE bir çalışan session seçer) DEĞİL,
    `_compact()`'in (tek, isimle hedeflenen session) deseni. 2026-09-22,
    kullanıcı: "terminal window info'ya context window ekleyelim" — `/usage`
    (hesabın 5h/haftalık kota/rate-limit'i) ile KARIŞTIRILMASIN, bu SADECE bu
    session'ın kendi konuşmasının token doluluğu.

    Busy/masked bir session KESİNLİKLE elenir — `_usage_all()`'ın 2026-09-14
    fix'iyle AYNI gerekçe (TODO.md): `context_needs_dismiss()` bugün False
    dönüyor (Escape gerekmiyor, canlı doğrulandı) ama busy bir session'a
    HERHANGİ bir metin enjekte etmek (`tmux_send_keys`'in kendisi) o an
    işlenen/kuyruktaki işe karışabilir — `_compact()`'in aksine "kuyruğa
    alınıp sorunsuz işlenir" burada canlı doğrulanmadı, o yüzden tedbirli
    davranılıyor."""
    kind, procs = _find_running_for_action(name)
    if kind == "none":
        return _err(lang, "not_running", name=name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=name, candidates=", ".join(s.name for s in procs))
    s = procs[0]
    fleet = _fleet_status()
    info = fleet.get(s.name)
    provider = get_provider(info["cli"] if info else s.cli)
    command = provider.context_command()
    if command is None:
        return {"ok": True, "available": False, "reason": "unsupported"}
    if not is_tmux_backed(s.pid):
        return {"ok": True, "available": False, "reason": "no_tmux"}
    if _inside_of(s.pid, s.name):
        return {"ok": True, "available": False, "reason": "nested"}
    if _is_busy_cached(s):
        return {"ok": True, "available": False, "reason": "busy"}
    masked = pane_is_masked_input(s.name)
    if masked:
        return {"ok": True, "available": False, "reason": "masked"}
    if masked is None:
        # TBD#367 (sahip, 26 Kas): parola durumu BİLİNMİYORSA (pty okunamadı, tmux cevap vermedi, oturum gitti)
        # otomatik enjeksiyon YOK (kapalı yön); gönderildi sayılmaz, neden ayrı döner.
        return {"ok": True, "available": False, "reason": "mask_unknown"}
    if not tmux_send_keys(s.name, command, settle_delay=provider.input_settle_delay()):
        return {"ok": True, "available": False, "reason": "send_failed"}
    time.sleep(CONTEXT_SETTLE_SECONDS)
    text = strip_ansi(tmux_capture(s.name) or "")
    if provider.context_needs_dismiss():
        tmux_send_special_key(s.name, "Escape")
    entries = provider.parse_context_text(text)
    if not entries:
        return {"ok": True, "available": False, "reason": "parse_failed"}
    return {"ok": True, "available": True, "entries": entries}


def _live_jsonl_for(name: str, lang: str = "tr"):
    """`_live_model`/`_live_effort` ortak girişi: (proc, jsonl, None) ya da (None, None, hata/`available:false` yanıtı)."""
    kind, procs = _find_running_for_action(name)
    if kind == "none":
        return None, None, _err(lang, "not_running", name=name)
    if kind == "ambiguous":
        return None, None, _err(lang, "ambiguous_name", name=name, candidates=", ".join(x.name for x in procs))
    s = procs[0]
    info = _fleet_status().get(s.name)
    if (info["cli"] if info else s.cli) != "claude":
        return None, None, {"ok": True, "available": False, "reason": "unsupported"}
    jsonl = jsonl_path_for(info["cwd"] if info else s.cwd, s.sid)
    if jsonl is None or not s.sid or jsonl.name != f"{s.sid}.jsonl":     # aynı klasördeki komşu oturumun transkriptine düşme
        return None, None, {"ok": True, "available": False, "reason": "no_jsonl"}
    return s, jsonl, None


def _live_model(name: str, lang: str = "tr") -> dict:
    """TODO.md 2026-09-17: Terminal→Bilgi sekmesindeki `live_model` spawn anındaki
    `--model` cmdline argümanından okunuyor, terminale DOĞRUDAN yazılan bir
    `/model` (claudeops'un kendi dropdown'ı kullanılmadan) hiçbir yerde
    yansımıyordu. jsonl'ın kendi `message.model`'i (her assistant turn'de
    GERÇEK kullanılan modeli taşır) doğrulanmış non-destructive kaynak.

    `_context()`'in aksine session'a HİÇBİR ŞEY enjekte etmez (salt dosya
    okuma) — bu yüzden busy/masked ayrımı yapmaya gerek yok, her durumda
    güvenle çağrılabilir. `_status_payload()`'ın her ~2-3sn'lik poll
    döngüsüne BİLEREK eklenmedi (20MB+ jsonl'da tail-read yine de bir I/O
    maliyeti taşır, bkz. `last_assistant_model`) — `_context()` gibi ayrı,
    istemcinin kendi kararıyla (Terminal→Bilgi açılınca) çağırdığı bir uç.

    Bugün sadece `claude` (jsonl formatı provider-özel, `_compact()`'in aynı
    `provider.compact_command() is None` deseniyle tutarlı bir "unsupported"
    dalı var)."""
    s, jsonl, err = _live_jsonl_for(name, lang)
    if err:
        return err
    model = last_assistant_model(jsonl, since=_process_started_at(s.pid))  # tablodaki `_live_model_effort` ile aynı kural: önceki sürecin satırı sayılmaz
    if not model:
        return {"ok": True, "available": False, "reason": "no_assistant_turn"}
    return {"ok": True, "available": True, "model": model}


def _live_effort(name: str, lang: str = "tr") -> dict:
    """`_live_model()`'in effort karşılığı — TODO.md 2026-10-07: panelin
    `session.live_effort`'u spawn anındaki `--effort` cmdline argümanından
    donuyor, terminale DOĞRUDAN yazılan bir `/effort` (claudeops'un kendi
    dropdown'ı kullanılmadan) hiçbir yerde yansımıyordu. `live_or_spawn_effort()`
    (claude_provider.py) BİLEREK kullanılmadı — o, bir fallback'in ZORUNLU
    olduğu karar noktaları (handover) için; burada `_live_model` gibi "canlı
    değer yoksa NEDEN yok" bilgisi daha değerli, sessizce fallback'e düşmek
    yerine `available:false` + `reason` dönüyor. Aynı sebeple `_status_payload()`
    poll döngüsüne eklenmedi (bkz. `_live_model` docstring'i) — Terminal→Bilgi
    açılınca ayrıca/bir-seferlik çağrılıyor."""
    s, jsonl, err = _live_jsonl_for(name, lang)
    if err:
        return err
    effort = last_assistant_effort(jsonl, since=_process_started_at(s.pid))  # bkz. `_live_model`
    if not effort:
        return {"ok": True, "available": False, "reason": "no_assistant_turn"}
    return {"ok": True, "available": True, "effort": effort}


def _adopt(old_name: str, new_name: str = "", model: str = "",
           permission_mode: str = "", effort: str = "", lang: str = "tr",
           cli_opts: Optional[dict] = None) -> dict:
    """claudeops'un AÇMADIĞI (kayıtsız/foreign) canlı bir session'ı devral.

    2026-08-25, kullanıcı: "açmadığı pencereleri de yönetme özelliği ekleyelim, istediğine
    remote eklesin istediğini rename etsin". Örnek: "cops" (bu chat'in kendisi) — bare
    `claude` proc'u, --remote-control HİÇ almamış ama claude 2.1.245 yine de kendi
    ~/.claude/sessions/<pid>.json'ına bridgeSessionId yazıyor (name/bridge kaydı flag'den
    bağımsız). claudeops'un normal kill+respawn'ı (handover/start) TAM OLARAK bu iş için
    var, tek fark: burada respawn AYRI, YENİ bir pencerede olur — "bu pencere geri geldi"
    DEĞİL, "bu pencere kapandı, başka bir pencere seçtiğiniz isimle açıldı" (UI bunu net
    uyarıyor, adoptWarn). new_name boşsa/old_name ile aynıysa sadece --remote-control
    EKLENMİŞ olur (isim değişmez). Başarılı respawn'dan sonra roster'a da upsert edilir
    (aksi halde bir sonraki oturumda yine "kayıtsız" görünür).
    """
    old_name = old_name.strip()
    new_name = (new_name or old_name).strip()
    # Sadece GERÇEK bir rename'de (yeni_ad ≠ eski_ad) formatı zorla — isim
    # değişmiyorsa bu zaten çalışan bir proc'un VAROLAN kimliği (adopt formu
    # "yeni ad" alanını old_name ile ön-dolduruyor, kullanıcı dokunmadan
    # "Devral"a basınca new_name==old_name gelir). O ismi kullanıcı seçmedi —
    # süreç zaten öyle başlamış (ör. claudeops DIŞINDA elle `-n wireguard-sampleos-61`
    # ile) — reddetmek "devral" özelliğini tam da var olma amacı olan durumda
    # (isim claudeops'un kendi kuralına uymuyor) kullanılmaz kılardı. Canlı bulundu
    # 2026-09-01: "wireguard-sampleos-61" adopt'ta invalid_name ile reddediliyordu.
    if new_name != old_name and not _NAME_VALID_RE.match(new_name):
        return _err(lang, "invalid_name")
    if _tsv_unsafe(model or ""):        # spawn'dan ÖNCE: roster.tsv/models.tsv'ye sahte satır yazdırmasın (TBD#374 S3, register/edit ile aynı denetim)
        return _err(lang, "model_bad_chars")
    kind, procs = _find_running_for_action(old_name)
    if kind == "none":
        return _err(lang, "not_running", name=old_name)
    if kind == "ambiguous":
        return _err(lang, "ambiguous_name", name=old_name, candidates=", ".join(s.name for s in procs))
    for s in procs:      # shell içinde elle açılmış: kapat+yeniden aç yok (claude ölür, `new-session -A` kabuğa bağlanırdı); HİÇBİR ŞEYE dokunmadan
        refused = _nested_refusal(s, lang)
        if refused:
            return refused
    if new_name != old_name and new_name in _all_known_names():
        return _err(lang, "name_in_use", new_name=new_name)
    cwd = procs[0].cwd
    # cli EĞİLMEZ/override edilmez — devralınan proc'un kimliği zaten hangi provider'ın
    # tanıdığıysa odur (bir claude proc'u "agy olarak devral" diye bir şey yok).
    chosen_cli = procs[0].cli
    provider = get_provider(chosen_cli)
    chosen_model = model.strip() or resolved_model_for(provider, procs[0].model)
    chosen_mode = permission_mode.strip() or provider.permission_modes()[0]
    chosen_effort = effort.strip() or default_effort_for(provider)
    if cli_opts:   # bkz. _start()/_new_chat(): kabul etmeyen provider / geçersiz seçenek = reddet, eski oturum ÖLDÜRÜLMEDEN (review R-1)
        if not getattr(provider, "accepts_cli_opts", False):
            return {"ok": False, "error": f"{chosen_cli}: başlatma seçeneği desteklenmiyor"}
        cli_opts, opt_err = provider.validate_cli_opts(cli_opts)
        if opt_err:
            return {"ok": False, "error": opt_err}
    opt_kwargs = {"cli_opts": cli_opts} if (cli_opts and getattr(provider, "accepts_cli_opts", False)) else {}
    # Ön-doğrulama (P4-VERDICT #32): komut kurulumu (anahtar yok, günlük tavan...) eski oturum ÖLDÜRÜLMEDEN denenir;
    # reddedilirse oturum ayakta kalır. Yalnız cli_opts kabul eden (ucli) provider; ValueError dışı hata spawn'a bırakılır.
    from ..ucli_agents import preview_only   # kuru ön-doğrulama çalışan oturumun ajan token'ını ezmesin
    try:
        if getattr(provider, "accepts_cli_opts", False):
            try:
                with preview_only():
                    provider.build_inner_command(cwd, chosen_model, chosen_mode, chosen_effort, "", "", new_name, extra_args=[], **opt_kwargs)
            except ValueError as e:
                diag_log("adopt_preflight_refused", old_name=old_name, new_name=new_name, cli=chosen_cli, reason=str(e)[:200])
                return ucli_cost.refusal(e)
            except Exception as e:  # noqa: BLE001 - ön kontrol en iyi çabadır
                diag_log("adopt_preflight_error", old_name=old_name, error=repr(e)[:200])
        try:    # TÜM provider'lar: spawn'ın kuru çalıştırması (komut kurulumu, ValueError = anahtar/tavan) eski oturum ÖLDÜRÜLMEDEN denenir (review P2)
            with preview_only():
                spawn_session(name=new_name, cwd=cwd, model=chosen_model, display=detect_display(), permission_mode=chosen_mode,
                              effort=chosen_effort, force_new=False, dry_run=True, cli=chosen_cli, **({"cli_opts": cli_opts} if cli_opts else {}))
        except ValueError as e:
            diag_log("adopt_preflight_refused", old_name=old_name, new_name=new_name, cli=chosen_cli, reason=str(e)[:200])
            return ucli_cost.refusal(e)
        except Exception as e:  # noqa: BLE001 - ön kontrol en iyi çabadır; asıl spawn kendi hatasını bildirir
            diag_log("adopt_preflight_error", old_name=old_name, error=repr(e)[:200])
    finally:
        ucli_cost.release(new_name)     # kuru çalıştırmada ayrılan günlük tavan payı geri verilir (asıl spawn yeniden ayırır)
    try:
        with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
            # hedef kilit öncesi çözülmüştü: bekleme sırasında oturum gitmiş/pid yeniden kullanılmış/belirsizleşmiş olabilir
            # (TODO 1005 deseni; `_adopt` 19 Kas triyajda eksik kalmıştı). Gitti ya da belirsiz: HİÇBİR ŞEY öldürülmez/açılmaz.
            procs_now = _recheck_targets(old_name)
            if procs_now is None:
                return _err(lang, "ambiguous_name", name=old_name, candidates=", ".join(s.name for s in procs))
            if not procs_now:
                return _err(lang, "not_running", name=old_name)
            procs = procs_now
            kill_results = [kill_session_and_parent(s.pid, grace=KILL_GRACE_SECONDS, name=s.name, create_time=scanned_at(s)) for s in procs]
            if HANDOVER_KILL_SETTLE_SECONDS > 0 and any(r != "already_dead" for r in kill_results):
                time.sleep(HANDOVER_KILL_SETTLE_SECONDS)
            kind = spawn_session(
                name=new_name,
                cwd=cwd,
                model=chosen_model,
                display=detect_display(),
                permission_mode=chosen_mode,
                effort=chosen_effort,
                force_new=False,
                cli=chosen_cli,
                **({"cli_opts": cli_opts} if cli_opts else {}),
            )
            reopened = _wait_stable(new_name, timeout=HANDOVER_PROC_WAIT_SECONDS)
    except TimeoutError as e:
        return {"ok": False, "error": str(e)}
    except ValueError as e:   # ör. hizmet anahtarı yok: spawn reddedildi (eski oturum kapanmış olabilir); 500 değil temiz hata
        diag_log("adopt_refused", old_name=old_name, new_name=new_name, cli=chosen_cli, reason=str(e)[:200])
        return ucli_cost.refusal(e)   # tavan reddiyse `code` da döner (arayüz "tavanı yükselt, tekrar dene" sunar)
    if not reopened:
        return _err(lang, "adopt_reopen_failed", old_name=old_name, new_name=new_name, kind=kind)
    fleet = _fleet_status()
    if new_name not in fleet and inst_mod.get_instance(new_name) is None:
        bp_cwds = _blueprint_cwds(fleet)
        bp = inst_mod.infer_blueprint(new_name, cwd, bp_cwds) if inst_mod.AUTO_NAME_RE.match(new_name) else None
        if bp and os.path.normpath(bp_cwds[bp]) == os.path.normpath(cwd):
            inst_mod.record_instance(new_name, blueprint=bp, cwd=cwd, cli=chosen_cli, model=chosen_model,
                                     permission_mode=chosen_mode, effort=chosen_effort, origin="adopt")
        else:
            with _roster_lock(ROSTER_TSV):
                _append_tsv_line(ROSTER_TSV, [new_name, cwd, chosen_model, chosen_cli])
                _append_tsv_line(MODELS_TSV, [new_name, chosen_model])
    return {"ok": True, "kind": kind, "new_name": new_name}


def _reactivate_and_start(name: str, lang: str = "tr") -> dict:
    fleet = _fleet_status()
    info = fleet.get(name)
    if not info:
        return _err(lang, "undefined", name=name)
    if info["state"] == "active":
        return _err(lang, "already_active", name=name)
    with _roster_lock(ROSTER_TSV):      # iki TSV tek kritik bölgede (WEB-08)
        _toggle_comment(MODELS_TSV, name, want_active=True)
        _toggle_comment(ROSTER_TSV, name, want_active=True)
    return _start(name, lang=lang)


# ══ Fleet snapshot (TODO.md 2026-09-16, genişletildi 2026-09-21) ═══════════
# Kullanıcı: "last running snapshot gibi bisi olmali... once save snapshot
# olur... makine baslayinca resume snapshot denir hepsini resume eder" —
# guard kasıtlı kapalı ([[feedback-manual-fleet-control]]) olduğu için reboot
# sonrası fleet'i geri açmak TAMAMEN kullanıcı-tetiklemeli 3 adım (kaydet →
# görüntüle → geri-yükle), [[reboot-recovery]]'nin otomatik jsonl-resume
# mekanizmasından AYRI. 2026-09-17 netleştirmeleri (kullanıcı): (1) her session
# kaydedildiği ANDAKİ GERÇEK model/permission-mode/effort/cli ile geri
# açılmalı — roster.tsv'nin "bir sonraki başlatmada kullanılacak" varsayılanı
# DEĞİL, `find_sessions()`'ın canlı proc cmdline'ından çıkardığı GERÇEK değer
# (`Session.model`/`.permission_mode`/`.effort` zaten bunu okur, bkz.
# discovery.py/providers/*.extract_info) — bu yüzden snapshot roster'a hiç
# bakmadan doğrudan bu alanları saklıyor. (2) pencereler varsayılan AÇIK,
# `hidden=True` istenirse tmux-arkaplanda (spawn_session'ın `hidden` param'ı,
# 2026-09-17) — sonradan normal "pencere aç" (`_open_window`) ile telafi
# edilebilir.
#
# 2026-09-21: kullanıcı elle snapshot almayı unutup bir sonraki bakışta son
# kaydın gerçek kapanış anını yansıtmadığını fark etti ("son snapshot farkli
# bir conf gosteriyor"). İki genişletme: (1) tek-kayıt modelinden GEÇMİŞE
# (`snapshot.py`'nin `snapshots.json` listesi, bkz. o dosyanın docstring'i)
# geçildi; (2) `run()`'a SIGTERM handler'ı eklendi — panel süreci HERHANGİ
# sebeple durunca (systemd stop/restart, gerçek shutdown, hepsi aynı sinyal)
# `_save_closing_snapshot()` fleet'i en son kayıtla karşılaştırıp SADECE
# farklıysa yeni bir "closing" girdisi ekliyor (aynıysa kullanıcının kuralı —
# "sorun yok" — uyarınca kopya yaratılmıyor). Bu, systemd unit dosyasına HİÇ
# dokunmadan çalışıyor: `KillMode=process` zaten SADECE bu ana PID'e SIGTERM
# gönderiyor (`commands/service.py`'nin docstring'i), fleet'in geri kalanı
# (tmux/gnome-terminal) handler çalıştığı anda hâlâ ayakta oluyor —
# `find_sessions()` gerçek/doğru anlık görüntüyü görebiliyor.


def _live_snapshot_entries() -> list:
    """Şu an çalışan TÜM session'ların (registered olsun olmasın — "çalışanları
    kaydet" literal) snapshot şekli — `_snapshot_save()` (elle) VE
    `_save_closing_snapshot()` (otomatik) AYNI listeyi üretsin diye ortak
    yardımcı.

    claude için `model`/`effort`, proc cmdline'ındaki SPAWN-ANI değer DEĞİL, session'ın
    kendi jsonl'ındaki CANLI değer (`last_assistant_model`/`_effort`, `_live_model()`'in
    aynı kaynağı): terminalde ya da panelin canlı değiştiricisiyle `/model` yapılmış bir
    session aksi halde resume'da ESKİ modelle başlıyordu (TODO.md 2026-10-09: 5.5'e
    geçirilenler sonnet 5 ile döndü). `live_or_spawn_*` BİLEREK kullanılmadı: onlar
    `jsonl_path_for`'un "sid yok/dosya yok → cwd'deki EN SON jsonl" mtime fallback'ine
    düşüyor, aynı cwd'yi paylaşan BAŞKA bir session'ın değerini yazabilir; kalıcı bir
    snapshot'a yanlış değer yazmak eski (argv) değerden kötü. Bu yüzden canlı değer
    yalnız `<sid>.jsonl` TAM eşleşirse alınır. Belirlenemezse (claude değil, sid/jsonl yok,
    henüz assistant turu yok) ya da okuma patlarsa argv değerine düşer —
    `_save_closing_snapshot` SIGTERM handler'ında koşuyor, kapanışı geciktirmemeli/bozmamalı."""
    entries = []
    for s in find_sessions(measure_cpu=False):
        model, effort = s.model, s.effort
        if s.cli == "claude" and s.sid:
            try:
                jsonl = jsonl_path_for(s.cwd, s.sid)
                if jsonl is not None and jsonl.name == f"{s.sid}.jsonl":
                    # `since` BİLEREK yok (tablodaki `_live_model_effort`'ten fark): resume
                    # sonrası ilk tura kadar jsonl'daki "son model" önceki sürecinki; snapshot
                    # için bu istenen davranış (konuşmanın en son kullandığı model, bayat
                    # bir kaydı kendiliğinden düzeltir), tablo için yanlış (süreç şu an
                    # cmdline'daki modelle konuşacak). İkisini "birleştirme".
                    model = last_assistant_model(jsonl) or model
                    effort = last_assistant_effort(jsonl) or effort
            except Exception:
                pass  # argv değerine düş (docstring)
        entries.append({"name": s.name, "cwd": s.cwd, "model": model, "permission_mode": s.permission_mode,
                        "effort": effort, "cli": s.cli})
    return entries


def _live_mirror_entries() -> list:
    """Şu an AÇIK `cops watch` mirror pencerelerinin snapshot şekli: `[{"host","name"}]` (TBD#74 Faz 3).
    Yalnız UZAK host'lar: `local:ad` görüntüleyicisi kullanıcının kendi terminalinde elle koşturduğu
    bir şeydir (yerel session'ın zaten gerçek penceresi var) ve panelin mirror route'u yerel hedefi
    reddeder, geri yüklenemezdi. BEST-EFFORT ([] döner): kapanış snapshot'ının SIGTERM handler'ında
    koşuyor, süreç taraması patlarsa session kaydı da kaybolmasın."""
    try:
        out = []
        for spec in mirrors.running_mirrors():
            host, _, name = spec.partition(":")
            if host and name and host != LOCAL_HOST_NAME:
                out.append({"host": host, "name": name})
        return sorted(out, key=lambda m: (m["host"], m["name"]))
    except Exception as e:
        # 689: boş dönüşün nedeni bilinmiyordu (istisna sessizce yutuluyordu) — artık iz bırakır
        try:
            diag_log("mirror_entries_failed", error=f"{type(e).__name__}: {e}"[:200])
        except Exception:
            pass
        return []


def _snapshot_save(lang: str = "tr") -> dict:
    """"Snapshot kaydet" düğmesi — HER ZAMAN yeni bir "manual" girdi ekler.
    Hiç canlı session yoksa da boş bir snapshot kaydedilir (kullanıcı bilerek
    "her şeyi kapattım" durumunu da kaydedebilmeli — burada bir hata/engel
    yok)."""
    entries = _live_snapshot_entries()
    mirror_entries = _live_mirror_entries()
    data = save_snapshot(entries, kind="manual", mirrors=mirror_entries)
    return {"ok": True, "saved_at": data["saved_at"], "count": len(entries), "mirrors": len(mirror_entries)}


def _save_closing_snapshot() -> None:
    """`run()`'ın SIGTERM handler'ından (ve Ctrl-C/`KeyboardInterrupt`
    dalından) çağrılır — panel şu an kapanıyorken fleet'in GERÇEK son hâlini
    yakalar. BEST-EFFORT: ps-tarama/disk-yazma her ne şekilde patlarsa
    patlasın sürecin kapanışını GECİKTİRMEMELİ/ENGELLEMEMELİ, o yüzden her şey
    yutulur. `kind="closing"` olduğu için `save_snapshot()` zaten son kayıtla
    aynıysa kendiliğinden no-op — burada AYRICA bir karşılaştırma gerekmiyor."""
    try:
        save_snapshot(_live_snapshot_entries(), kind="closing", mirrors=_live_mirror_entries())
    except Exception as e:
        # kapanış kaydı sessizce kaybolmasın: neden iz bırakır (kapanışı yine engellemez)
        try:
            diag_log("closing_snapshot_failed", error=f"{type(e).__name__}: {e}"[:200])
        except Exception:
            pass


def _snapshot_list() -> dict:
    """`/api/snapshot/list` — geçmişteki TÜM kayıtların meta'sı (ne zaman, kaç
    session, elle mi kapanış mı), en yeni önce. Tam session gövdesi YOK
    (`_snapshot_info()`'nun "gereksiz büyük" gerekçesiyle aynı) — bir satır
    seçilip "geri yükle" denince asıl gövde `_snapshot_resume`'a `saved_at`
    anahtarıyla gidiyor."""
    return {"ok": True, "snapshots": list_snapshots()}


# Geri yüklemede AÇILAN pencereler arası bekleme: kullanıcıda ~26 mirror penceresi açıkken hepsini aynı
# anda `gnome-terminal` istemcisi olarak başlatmak gnome-terminal-server'ı D-Bus üzerinden ani yüke
# sokar (spawn.py'nin "tek seferlik D-Bus flake'i" notları). Yalnız gerçekten pencere açılan adımlardan
# SONRA beklenir; açık/başarısız/gizli atlananlar bekletmez.
MIRROR_RESTORE_SPACING_SECONDS = 0.3


def _snapshot_resume_mirrors(entries: list, hidden: bool, port: int, lang: str) -> list:
    """Snapshot'taki mirror pencerelerini açar (TBD#74 Faz 3), session'lar başladıktan SONRA.
    Uzak session'ı BAŞLATMAZ (snapshot bu makinenin fleet'inin); yoksa pencere "bekliyor" durumunda
    bekler. `hidden` (pencere açmadan başlat) mirror'ı da atlar. Zaten açık pencere tekrar açılmaz.
    Biri başarısız olursa (host artık kayıtlı değil vb.) diğerleri yine açılır."""
    results = []
    gap_pending = False
    for m in entries:
        host, name = str(m.get("host") or "").strip(), str(m.get("name") or "").strip()
        if not host or not name:
            continue
        row = {"host": host, "name": name}
        if hidden:
            results.append({**row, "status": "skipped_hidden"})
            continue
        if gap_pending and MIRROR_RESTORE_SPACING_SECONDS > 0:
            time.sleep(MIRROR_RESTORE_SPACING_SECONDS)
        gap_pending = False
        r = _open_mirror_window(name, host, port, lang=lang, require_running=False, focus=False)
        if not r.get("ok"):
            results.append({**row, "status": "failed", "error": r.get("error")})
        elif r.get("already_open"):
            results.append({**row, "status": "already_open"})
        else:
            results.append({**row, "status": "opened"})
            gap_pending = True
    return results


def _snapshot_resume(saved_at: Optional[float] = None, hidden: bool = False, lang: str = "tr",
                     port: Optional[int] = None) -> dict:
    """Kaydedilmiş bir snapshot'taki (varsayılan: EN SON kayıt, `saved_at`
    verilirse geçmişten O belirli kayıt) her isim için: zaten çalışıyorsa
    atla; blueprint değilse ve instance kaydında da yoksa tarihli/türev
    isimleri instance olarak kaydet (roster'a YAZMA), diğerlerini
    `_register_project` ile blueprint olarak ekle; kapalı/emekli blueprint'i
    aktive et; sonra snapshot'ın kendi (kayıt anındaki GERÇEK)
    model/permission_mode/effort/cli alanlarıyla `_start` eder —
    [[add-session-to-fleet]]'in kanıtlanmış deseni. `_run_layout` gibi (aynı "N
    session için tek POST'ta sırayla işle" deseni) senkron — her `_start` zaten
    kendi `_wait_stable`'ıyla doğal olarak aralanır, ayrı bir throttle eklemeye
    gerek yok.

    TBD#74 Faz 3: snapshot'ın `mirrors` listesi (açık `cops watch` pencereleri) session'lar
    BAŞLADIKTAN sonra açılır (`_snapshot_resume_mirrors`); yalnız-mirror bir snapshot "boş"
    sayılmaz. `port` bu panelin portu (mirror penceresi aynı panele bağlanır), verilmezse varsayılan."""
    snap = get_snapshot(saved_at) if saved_at is not None else load_latest_snapshot()
    if snap is None:
        return _err(lang, "snapshot_not_found")
    entries = snap.get("sessions") or []
    mirror_entries = normalize_mirrors(snap.get("mirrors"))
    if not entries and not mirror_entries:
        return _err(lang, "no_snapshot")
    fleet = _fleet_status()
    _live = find_sessions(measure_cpu=False)
    live_names = {s.name for s in _live}
    live_cwd_names = [(s.name, str(s.cwd or "")) for s in _live]
    results = []
    for entry in entries:
        name = str(entry.get("name") or "").strip()
        if not name:
            continue
        if name in live_names:
            results.append({"name": name, "status": "already_running"})
            continue
        cwd = str(entry.get("cwd") or "")
        cli = str(entry.get("cli") or "")
        model = str(entry.get("model") or "")
        # 863: aynı türev taban + aynı cwd'de snapshot'tan SONRA açılmış canlı session varsa eski instance dirilmez
        _d = inst_mod.DERIVED_NAME_RE.match(name)
        if _d and cwd and any(lc == cwd and (inst_mod.DERIVED_NAME_RE.match(ln) or [None, None])[1] == _d.group(1)
                              for ln, lc in live_cwd_names):
            results.append({"name": name, "status": "already_running", "superseded": True})
            continue
        info = fleet.get(name)
        if info is None and inst_mod.get_instance(name) is None:
            derived = inst_mod.DERIVED_NAME_RE.match(name)
            if derived:
                bp = None if derived.group(1) == inst_mod.DIAG_PREFIX else \
                    inst_mod.infer_blueprint(name, cwd, _blueprint_cwds(fleet))
                inst_mod.record_instance(
                    name, blueprint=bp, cwd=cwd, cli=cli if cli in PROVIDERS else DEFAULT_CLI,
                    model=model, permission_mode=str(entry.get("permission_mode") or ""),
                    effort=str(entry.get("effort") or ""), origin="snapshot")
            else:
                reg = _register_project(name, cwd=cwd, model=model, cli=cli, lang=lang)
                if not reg.get("ok"):
                    results.append({"name": name, "status": "failed", "error": reg.get("error")})
                    continue
        elif info is not None and info["state"] != "active":
            with _roster_lock(ROSTER_TSV):      # iki TSV tek kritik bölgede (WEB-08)
                _toggle_comment(MODELS_TSV, name, want_active=True)
                _toggle_comment(ROSTER_TSV, name, want_active=True)
        r = _start(
            name,
            model=model,
            permission_mode=str(entry.get("permission_mode") or ""),
            effort=str(entry.get("effort") or ""),
            cli=cli,
            hidden=hidden,
            lang=lang,
        )
        if r.get("ok"):
            results.append({"name": name, "status": "started"})
        else:
            results.append({"name": name, "status": "failed", "error": r.get("error")})
    mirror_results = _snapshot_resume_mirrors(mirror_entries, hidden, port or DEFAULT_PORT, lang)
    return {
        "ok": True,
        "results": results,
        "started": sum(1 for r in results if r["status"] == "started"),
        "already_running": sum(1 for r in results if r["status"] == "already_running"),
        "failed": sum(1 for r in results if r["status"] == "failed"),
        "mirrors": mirror_results,
        "mirrors_opened": sum(1 for r in mirror_results if r["status"] == "opened"),
        "mirrors_already_open": sum(1 for r in mirror_results if r["status"] == "already_open"),
        "mirrors_failed": sum(1 for r in mirror_results if r["status"] == "failed"),
        "mirrors_skipped": sum(1 for r in mirror_results if r["status"] == "skipped_hidden"),
    }


def _instances_list() -> dict:
    """Geçmiş sekmesi: tüm instance kayıtları + şu an çalışıp çalışmadığı, en yeni önce."""
    live = {s.name for s in find_sessions(measure_cpu=False)}
    # `dict(rec, ...)` SIĞ kopya: iç içe değerler (`cli_opts` vb.) `view_instances` önbelleğinin KENDİSİ. Burada yalnız üst
    # düzey anahtar eklenir (`badge`/`title`); iç içe bir değeri değiştirecek kod önce `inst_mod.get_instance` ile kopyalasın.
    items = [dict(rec, name=name, running=name in live, host=LOCAL_HOST_NAME)
             for name, rec in inst_mod.view_instances().items() if not rec.get("forgotten")]
    items.sort(key=lambda r: r.get("last_started_at") or r.get("created_at") or 0, reverse=True)
    try:    # History rozeti (değnekçi beyni / yönetilen proje oturumu); yalnız ek bilgi, hata satırı bozmaz
        from .. import steward as _sw
        idx = _sw.ownership_index()
        for it in items:
            b = _sw.steward_badge(it["name"], idx)
            if b:
                it["badge"] = b
                it["title"] = b["title"]
    except Exception:
        pass
    return {"ok": True, "instances": items}


def _instance_forget(name: str, lang: str = "tr") -> dict:
    """Geçmiş'ten gizler (isim rezerve kalır); konuşma geçmişine (jsonl vb.) DOKUNMAZ."""
    rec = inst_mod.get_instance(name)
    if rec is None or rec.get("forgotten"):
        return _err(lang, "unknown_instance", name=name)
    if any(s.name == name for s in find_sessions(measure_cpu=False)):
        return _err(lang, "forget_running", name=name)
    inst_mod.forget_instance(name)
    return {"ok": True}


# ══ OpenAI-uyumlu katman (`/v1/*`) ══════════════════════════════════════════
# TOBEDECIDED #21 (2026-09-09, kullanıcı: "insanlar bizim apiye değilde open
# apiye alılıklar. boylece kendi max modelimizi openai ye uyumlu çalıştırma
# imkanı da") — OpenAI'nin API ŞEKLİNİ konuşan hazır araçlar (LangChain, aider,
# çeşitli sohbet UI'ları, agent SDK'ları) base_url'lerini buraya çevirip
# kullanıcının KENDİ çalışan claudeops fleet session'larını backend olarak
# kullanabilsin. Native `/api/*` yüzeyi HİÇ DEĞİŞMEDİ — bu onun YANINA eklenen,
# ince bir çeviri katmanı.
#
# v1 kapsamı BİLEREK dar: sadece `POST /v1/chat/completions` + `GET /v1/models`.
# YOK (ve bugün gerekmiyor): `/v1/completions`, embeddings, token-token
# akış (`stream:true` kabul edilir: tam yanıt TEK SSE delta'sında döner), uzak-host proxy'si (`web_hosts`), durmuş bir
# session'ı ilk istekte otomatik başlatma. Hepsi doğal birer devam adımı —
# ilgili yerlerde tek tek not düşüldü.
#
# ⚠ TEK-KULLANICI (TOBEDECIDED#23, bkz. Kapatılmış #23): bu katman panele
# erişen HERKESİN senin çalışan session'larını (dolayısıyla altındaki
# provider hesabını) sürmesini teknik olarak KOLAYLAŞTIRIR — Anthropic dahil
# çoğu provider'ın ToS'u tek-kullanıcı hesap paylaşımını yasaklıyor olabilir.
# #21'in ship kararı bu riski BİLEREK kabul etti; token-gate zaten var olan
# tek korumadır (üstte tarif edildi) — paylaşma.

# `model` = claudeops session ADI. Ayrı bir eşleme tablosu YOK: çağıran, kendi
# çalışan session'larından hangisiyle konuşacağını OpenAI'nin `model` alanına
# adını yazarak seçer ("co", "cops20260909"...), `GET /v1/models` de o an
# uygun olanları "model" listesi olarak döndürür. Bu, katmanı kullanışlı kılan
# şeyin ta kendisi: karşıdaki "model" durağan bir ağırlık dosyası değil, saatler/
# günlerdir çalışan, kendi hafızası olan CANLI bir asistan.
V1_OWNED_BY = "claudeops"  # `/v1/models` satırlarının `owned_by`'ı (OpenAI'de "openai")

# Enjekte edilen kullanıcı mesajının yanıtlanmasını en fazla ne kadar bekleyeceği
# (ve poll aralığı) artık BURADA tutulmuyor — `turns.wait_for_reply()`'nin
# `timeout`/`poll` varsayılanları hiç override edilmeden kullanılıyor (bkz.
# `turns.TIMEOUT_SECONDS`/`turns.POLL_INTERVAL_SECONDS`'ın kendi yorumu, tek
# kaynak orası). `COMPACT_TIMEOUT_SECONDS` (yukarıda) AYRI bir sabit — o
# `_compact()`'in kendi dosya-içi sayaç beklemesi için, bu ikisiyle karışmaz.


def _v1_error(message: str, err_type: str = "invalid_request_error") -> dict:
    """OpenAI'nin hata zarfı. Bu katman claudeops'un native `{"ok": False,
    "error": ...}` şeklini KULLANMAZ: gerçek OpenAI istemcileri (openai-python,
    LangChain, aider...) gövdeyi ayrıştırırken ÖZELLİKLE `error.message`'a
    bakar — native şekil onlarda "boş/anlamsız hata" olarak görünürdü."""
    return {"error": {"message": message, "type": err_type, "code": None}}


def _v1_eligible_sessions() -> list:
    """`/v1/models`'in listelediği session'lar. Uygunluk kriteri `/v1/chat/
    completions`'ınkiyle AYNI üçlü (o, listeye değil TEK bir ada baktığı için
    aynı üçlüyü `_term_resolve` + `has_conversation()` ile uygular):

      (a) ŞU AN çalışıyor  (durmuş bir session'ı bu katman BAŞLATMAZ — v1 kapsamı
          dışı, doğal bir devam adımı: ilk istekte otomatik `_start`),
      (b) tmux-backed      (`capture-pane`/`send-keys` SADECE orada mümkün —
          eski/çıplak bir session'a ne mesaj gönderilebilir ne durumu okunabilir),
      (c) provider'ı bir konuşma sürdürüyor (`has_conversation()`) — düz `shell`
          session'ında "asistan yanıtı" diye bir şey YOKTUR, elenir.

    `if cli == "shell"` YOK: eleme provider arayüzünden geçiyor (CLAUDE.md'nin
    provider-registry disiplini)."""
    out = []
    for s in find_sessions(measure_cpu=False):
        if not is_tmux_backed(s.pid) or _inside_of(s.pid, s.name, max_age=_PANES_TTL):
            continue
        if not get_provider(s.cli).has_conversation():
            continue
        out.append(s)
    return out


def _v1_models() -> dict:
    """`GET /v1/models` — uygun her session bir "model" satırı. İsme göre
    SIRALI (determinizm: aynı fleet aynı listeyi versin; `find_sessions`'ın
    proc-tarama sırası garantili değil). `created: 0` — OpenAI'de modelin
    yayın zamanı; burada karşılığı yok, uydurmak yerine sabit 0."""
    names = sorted({s.name for s in _v1_eligible_sessions()})
    return {"object": "list",
            "data": [{"id": n, "object": "model", "created": 0, "owned_by": V1_OWNED_BY} for n in names]}


def _v1_message_text(content) -> str:
    """OpenAI `content` iki şekilde gelebilir: düz string, ya da parça listesi
    ([{"type": "text", "text": ...}, ...] — çok-parçalı/vision istemciler).
    İkisi de kabul edilir; metin OLMAYAN parçalar (image_url vb.) atlanır —
    bir tmux pane'ine yazılabilecek tek şey metindir."""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(p["text"] for p in content
                          if isinstance(p, dict) and isinstance(p.get("text"), str))
    return ""


def _v1_last_user_text(messages: list) -> str:
    """BİLEREK "son user mesajı" — statelessness uyuşmazlığının kasıtlı çözümü.

    OpenAI'nin API'si STATELESS: istemci HER çağrıda TÜM geçmişi baştan yollar.
    claudeops session'ları tam TERSİ: pane'in içindeki CLI process'i konuşmayı
    ZATEN kendisi hatırlıyor (saatler/günlerdir çalışan tek bir konuşma). Bu
    yüzden gelen `messages` dizisinden SADECE son `"role": "user"` mesajı alınıp
    session'a yeni input olarak enjekte edilir; dizinin geri kalanı SESSİZCE YOK
    SAYILIR (o, session'ın zaten sahip olduğu varsayılan geçmiştir).

    Bu bir eksiklik/uyum kusuru DEĞİL, özelliğin ta kendisi: "zaten ısınmış,
    durum sahibi bir asistanı, stateless şekilli bir API'den adresleme". Spec'e
    harfiyen uymak (tüm geçmişi her seferinde yeniden oynatmak) hem imkânsız
    (canlı bir TUI'ye geçmiş "yüklenemez") hem de istenmeyen olurdu — session'ın
    KENDİ hafızasını her çağrıda çöpe atmak demekti."""
    for m in reversed(messages):
        if isinstance(m, dict) and m.get("role") == "user":
            return _v1_message_text(m.get("content")).strip()
    return ""


# `_v1_is_busy_now`/`_v1_wait_for_reply`'in gövdeleri 2026-09-09'da
# `turns.py`'ye TAŞINDI (`turns.is_busy_now`/`turns.wait_for_reply`) —
# TOBEDECIDED#15'in orkestrasyon motoru AYNI mekanizmaya ihtiyaç duyunca.
# Bu iki isim artık burada YOK, `_v1_chat_completion` doğrudan `turns.*`
# çağırıyor; davranış (varsayılan `stable_polls=2`, marker/cancel yok)
# BİREBİR AYNI kaldı.

# Session-adı → kilit — `_v1_chat_completion`'ın "aynı session'a AYNI ANDA iki
# istek gelirse ikisi de mesajını gönderir, iki bekleme döngüsü aynı 'bitti'
# sinyalini görüp AYNI metni döndürebilir" (kendi docstring'inin uzun süre
# kabul ettiği açık) burada kapatılıyor (Codex'in "Ek bulgular" tablosu +
# deepseek M6, bağımsız 2. kaynak). Kayıt asla temizlenmiyor — `guard_lock`/
# `atomic_json`'ın thread-id'li tmp-dosya deseniyle AYNI ruh: sınırlı, sabit
# sayıda session-adı için tutulan küçük bir sözlük, pratikte sızıntı değil.
_V1_SESSION_LOCKS: Dict[str, threading.Lock] = {}
_V1_SESSION_LOCKS_GUARD = threading.Lock()


def _v1_lock_for(name: str) -> threading.Lock:
    with _V1_SESSION_LOCKS_GUARD:
        lock = _V1_SESSION_LOCKS.get(name)
        if lock is None:
            lock = threading.Lock()
            _V1_SESSION_LOCKS[name] = lock
        return lock


def _v1_chat_completion(data) -> tuple:
    """`POST /v1/chat/completions` → (gövde, HTTP durum kodu).

    SADECE YEREL session'lar: `web_hosts`'un çoklu-makine proxy'sine BİLEREK
    bağlanmadı (v1 kapsamı) — uzak host desteği doğal bir devam adımı, burada
    yapılmadı.

    Session başına SERİLEŞTİRME: `_v1_lock_for(s.name)` ile aynı session'a
    AYNI ANDA gelen ikinci bir istek, birincinin tüm turu (baseline→gönder→
    bekle→dön) bitene kadar bekler — aksi halde ikisi de mesajını gönderir,
    iki bekleme döngüsü aynı "bitti" sinyalini görüp AYNI metni döndürebilirdi
    (2026-09-27 review, Codex + deepseek M6 bağımsız buldu). FARKLI
    session'lara giden istekler birbirini hiç beklemez (kilit isim-bazlı)."""
    if not isinstance(data, dict):
        return _v1_error("request body must be a JSON object"), 400

    # `stream:true` KABUL EDİLİR ama gerçek token-token akış YOK (TOBEDECIDED#42:
    # yanıt CLI'ın transkriptinden BİTMİŞ haliyle okunuyor, delta yok, pane'i
    # canlı kazımak kırılgan). Bunun yerine: aynen stream:false'daki gibi TAM
    # yanıt hazır olana kadar beklenir, sonra TEK delta chunk'ında + `[DONE]`
    # ile, ama DOĞRU SSE çerçevesiyle gönderilir (bkz. `_v1_stream_chunks`) —
    # sessizce düz JSON dönmek istemciyi SSE bekleyip asılı bırakırdı, bu daha
    # kötüsüydü; şimdi çerçeve doğru, sadece "daktilo etkisi" yok.
    want_stream = bool(data.get("stream"))

    model = str(data.get("model") or "").strip()
    if not model:
        return _v1_error("'model' is required — use the name of a running claudeops "
                          "session (see GET /v1/models)"), 400

    messages = data.get("messages")
    if not isinstance(messages, list) or not messages:
        return _v1_error("'messages' must be a non-empty array"), 400
    user_text = _v1_last_user_text(messages)
    if not user_text:
        return _v1_error("no message with role 'user' (with non-empty text content) in 'messages'"), 400

    # `_term_resolve` AYNEN yeniden kullanılıyor (isim → tek, canlı, tmux-backed
    # Session) — session arama mantığı burada tekrar YAZILMADI. `lang="en"`:
    # OpenAI-şekilli isteğin `lang` alanı yok ve bu yüzeyin izleyicisi panelin
    # Türkçe kullanıcısı değil, İngilizce hata metni bekleyen bir SDK/araç.
    s, err = _term_resolve(model, lang="en")
    if err:
        return _v1_error(f"{err.get('error') or model}. 'model' must name a running, tmux-backed "
                          "claudeops session (see GET /v1/models)"), 404
    provider = get_provider(s.cli)
    if not provider.has_conversation():
        return _v1_error(f"'{model}' has no conversation to talk to (its CLI is a plain shell) — "
                          "see GET /v1/models for addressable sessions"), 404

    # Baseline'dan yanıtın dönüşüne kadar TÜM turu bu session'ın kendi kilidiyle
    # seriyorluyoruz: aksi halde aynı session'a AYNI ANDA iki istek gelirse
    # (ThreadingHTTPServer istek-başına-thread) ikisi de kendi mesajını
    # gönderir, iki bekleme döngüsü aynı "bitti" sinyalini görüp AYNI metni
    # döndürebilirdi (Codex'in "Ek bulgular" tablosu + deepseek M6, bağımsız
    # 2. kaynak — fonksiyonun kendi eski docstring'i bunu bilinen bir sınırlama
    # olarak kabul ediyordu). Kilit SADECE bu session-adına özel — başka bir
    # session'a giden eşzamanlı bir istek hiç beklemez.
    with _v1_lock_for(s.name):
        # Baseline gönderimden ÖNCE: "yeni yanıt geldi mi" sorusunun tek referansı.
        # None = bu provider'ın okunabilir bir transcript'i yok → yanıtı hiçbir zaman
        # geri okuyamayız; mesajı GÖNDERMEDEN reddet (aksi halde kullanıcının mesajı
        # session'a düşer ama çağıran timeout alır).
        baseline = provider.last_exchange(s.cwd, s.sid)
        if baseline is None:
            return _v1_error(f"'{model}' runs a CLI whose transcript can't be read back, so its reply "
                              "can't be returned over this API"), 404

        # `s.sid` bilinmiyorsa (fresh/hiç resume edilmemiş session — 2026-09-09
        # canlı bulundu: agy'nin cwd→id cache'i tam olarak bu durumda session
        # ölene kadar boş kalıyor, `baseline` yukarıda YİNE de boş bir dict olarak
        # geldiği için 404 DEĞİL sessiz bir 504'e düşüyordu) mesajı göndermeden
        # ÖNCE ucuz bir "durum" yakala — provider desteklemiyorsa (claude)
        # None, davranış değişmez. `discover_live_sid()` ile eşleşen çift, bkz.
        # `_v1_wait_for_reply` docstring'i.
        live_snapshot = provider.snapshot_for_live_sid(s.cwd) if s.sid is None else None

        # Açık onay/soru diyaloğuna metin+Enter basmak vurgulu seçeneği KABUL edebilir; denetlenemiyorsa da basma.
        blocked = open_dialog_reason(s.cli, getattr(s, "cwd", ""), getattr(s, "sid", None),
                                     getattr(s, "pid", None), strict=True)
        if blocked:
            diag_log("send_refused_dialog", name=s.name, reason=blocked, via="v1")
            return _v1_error(f"session '{s.name}' is waiting on an open dialog (or it could not be checked: "
                              f"{blocked}); the message was NOT sent", "conflict_error"), 409

        baseline_marker = turns.reply_marker(provider, s.cwd, s.sid)    # gönderimden ÖNCE
        diag_log("v1_chat_start", name=s.name, chars=len(user_text))
        sent = provider.prepare_input(user_text)
        if not tmux_send_keys(s.name, sent, settle_delay=provider.input_settle_delay()):
            diag_log("v1_chat_send_failed", name=s.name)
            return _v1_error(f"failed to deliver the message to session '{s.name}'", "server_error"), 500

        report: Dict[str, bool] = {}
        reply = turns.wait_for_reply(s, provider, baseline, live_snapshot, baseline_marker=baseline_marker, sent=sent, report=report)
        if reply is None:
            diag_log("v1_chat_timeout", name=s.name)
            if report.get("sid_shared"):
                return _v1_error(f"'{model}' was sent the message, but {turns.SID_SHARED['en']} (waited "
                                  f"{turns.TIMEOUT_SECONDS:.0f}s). Read the reply in the session, or run the sessions in "
                                  "separate folders.", "timeout_error"), 504
            return _v1_error(
                f"'{model}' did not finish a reply within {turns.TIMEOUT_SECONDS:.0f}s. The message WAS "
                "delivered and may still be processing — check the session, or read the result later.",
                "timeout_error"), 504
        diag_log("v1_chat_done", name=s.name, chars=len(reply))
        if want_stream:
            # `result`'ın LİSTE olması dispatcher için "bunu `_sse_chunks` ile yaz"
            # sinyali (dict = tek JSON gövde, liste = SSE chunk dizisi) — bkz.
            # `do_POST`'taki `/v1/chat/completions` dalı.
            return _v1_stream_chunks(model, reply), 200
        return {
            "id": "chatcmpl-" + secrets.token_hex(12),
            "object": "chat.completion",
            "created": int(time.time()),
            "model": model,  # çağıranın YAZDIĞI ad (base-eşleşmede `s.name`den farklı olabilir)
            "choices": [{"index": 0, "message": {"role": "assistant", "content": reply}, "finish_reason": "stop"}],
            # Gerçek token sayıları burada UCUZA elde edilemiyor: sayan taraf pane'in
            # içindeki CLI ve bize o sayıyı veren bir arayüz yok. Sıfır bırakmak,
            # sahte-hassas bir tahmin uydurmaktan iyidir (istemciler alanın VARLIĞINI
            # bekler, doğruluğuna genelde bağımlı değildir).
            "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0},
        }, 200


def _v1_stream_chunks(model: str, reply: str) -> list:
    """`stream:true` için TAM cevabı `chat.completion.chunk` çerçevesinde TEK
    delta'da paketler (+ kapatan boş-delta/`finish_reason:"stop"` chunk'ı) —
    istemci AYNI toplam süre kadar bekler (gerçek token-token akış YOK,
    `_v1_chat_completion`'ın stream-kabul yorumuna bkz.), sadece protokol
    çerçevesi (SSE `data: ...` + `[DONE]`) doğru olur."""
    chat_id = "chatcmpl-" + secrets.token_hex(12)
    created = int(time.time())
    return [
        {"id": chat_id, "object": "chat.completion.chunk", "created": created, "model": model,
         "choices": [{"index": 0, "delta": {"role": "assistant", "content": reply}, "finish_reason": None}]},
        {"id": chat_id, "object": "chat.completion.chunk", "created": created, "model": model,
         "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]},
    ]


_TICKET_TEXT_EXTS = {".html", ".htm", ".xhtml", ".svg", ".xml", ".js", ".mjs", ".css", ".json", ".md", ".markdown", ".tex", ".txt", ".py"}


def _ticket_file_headers(filename: str, image_ok: bool = False) -> Dict[str, str]:
    """Bilet kipi yanıt başlıkları: tarayıcıda ETKİN içerik türleri (html/svg/xml/js...) düz metin; `sandbox` CSP; inline; önbellek yok."""
    ext = os.path.splitext(filename)[1].lower()
    ctype = mimetypes.guess_type(filename)[0] or "application/octet-stream"
    if ext == ".svg" and image_ok:
        ctype = "image/svg+xml"
    elif ext in _TICKET_TEXT_EXTS or ctype.startswith("text/") or ctype in ("application/json", "application/javascript", "image/svg+xml", "application/xml"):
        ctype = "text/plain; charset=utf-8"
    return {"Content-Type": ctype, "Content-Disposition": "inline", "Content-Security-Policy": "sandbox", "X-Content-Type-Options": "nosniff",
            "Cache-Control": "no-store", "Referrer-Policy": "no-referrer"}


def _shown_url(base: str, token: str, stream=None) -> str:
    """Açılışta basılan panel adresi. Token yalnız terminale: servis günlüğüne/dosyaya yazılmaz."""
    if (stream or sys.stdout).isatty():
        return f"{base}/?token={token}"
    return f"{base}/?token=<{TOKEN_FILE} içeriği>"


def _remote_download_headers(filename: str) -> Dict[str, str]:
    """Uzak host indirmesi: gövde panelin kökeninde sunulur, bu yüzden türü/dispozisyonu uzak taraf SEÇEMEZ."""
    return {"Content-Type": "application/octet-stream", "Content-Disposition": _content_disposition(filename or "download"),
            "Content-Security-Policy": "sandbox", "X-Content-Type-Options": "nosniff"}


def _serve_desktop_viewer(handler: "_Handler", asset: str = "viewer.js") -> None:
    """`/desktop/viewer.js` — uzakgoz daemon'unun `/viewer.js` dosyasını (tarayıcı tarafı tek kaynak) panele sunar.
    Daemon yalnız 127.0.0.1'e bağlı; token kontrolü `do_GET`'teki `_authorized()` ile burada (çağrıdan önce) yapılır."""
    import urllib.request
    port = remote_desktop.current_port()
    token = remote_desktop.current_token()
    if port is None or not token:
        handler._json({"ok": False, "error": "remote desktop daemon calismiyor"}, status=503)
        return
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}" + remote_desktop.rewrite_path_with_token("/" + asset, token), timeout=5.0) as r:
            body = r.read(2_000_000)
    except OSError as e:
        diag_log("desktop_viewer_unreachable", error=str(e), asset=asset)
        handler._json({"ok": False, "error": f"{asset} alinamadi"}, status=502)
        return
    handler.send_response(200)
    handler.send_header("Content-Type", "text/javascript; charset=utf-8")
    handler.send_header("Cache-Control", "no-store")
    handler.send_header("Content-Length", str(len(body)))
    handler.end_headers()
    handler.wfile.write(body)


def _proxy_desktop_ws(handler: "_Handler") -> None:
    """`/ws/desktop` — `remote_desktop`'un Rust daemon'ına RAW BYTE proxy.

    `web_ws.py`'nin JSON-broadcast WS'inden BİLEREK TAMAMEN AYRI bir mekanizma:
    o modül `websockets.server.ServerProtocol` ile WS FRAMING'İ Python
    tarafında anlıyor/üretiyor (JSON status diff'lemek için buna ihtiyacı
    var). Burada buna hiç gerek yok — Rust daemon zaten kendi TAM WebSocket
    sunucusu (`tungstenite::accept`); Python'un tek işi, tarayıcının ORİJİNAL
    HTTP upgrade isteğini (method/path/header'lar, zaten `BaseHTTPRequestHandler.
    parse_request()` tarafından ayrıştırılmış durumda) OLDUĞU GİBİ backend'e
    ilet, sonra iki soket arasında ham bayt pompalamaya geç. Backend'in 101
    yanıtı (ve sonrasındaki TÜM WS frame'leri — video + ileride eklenirse
    input) bu boru üzerinden DEĞİŞTİRİLMEDEN akar; tarayıcı doğrudan
    bağlanmışçasına davranır.

    Auth burada olur (bu fonksiyon `do_GET`'in `_authorized()` KONTROLÜNDEN
    GEÇMİŞ bir istek için çağrılır) — backend'in (`remote_desktop`'un Rust
    daemon'ı) token/header ayrıştırmayı hiç bilmesine gerek yok, sadece
    127.0.0.1'e bağlı, dışarıdan zaten erişilemez.

    `handler.rfile.read1()` (`handler.connection.recv()` DEĞİL) client
    tarafını okumak için — `web_ws.py`'nin kendi docstring'indeki AYNI ders:
    `rfile` handshake sırasında soketten önceden okumuş olabilir, ham
    `recv()`'e geçmek o buffer'daki baytları (erken gönderilmiş ilk WS
    frame'i gibi) sessizce kaybedebilirdi.
    """
    port = remote_desktop.current_port()
    token = remote_desktop.current_token()
    if port is None or not token:
        handler.send_response(503)
        handler.send_header("Content-Type", "text/plain; charset=utf-8")
        body = b"remote desktop daemon calismiyor - once /api/desktop/start"
        handler.send_header("Content-Length", str(len(body)))
        handler.end_headers()
        handler.wfile.write(body)
        return

    handler.close_connection = True
    try:
        backend = socket.create_connection(("127.0.0.1", port), timeout=5.0)
        backend.settimeout(None)   # 5 sn yalnız bağlanma için; boşta yayın kopmasın
        remote_desktop.enable_keepalive(backend)               # yarı açık TCP (NAT değişimi) askıda iş parçacığı bırakmasın
        remote_desktop.enable_keepalive(handler.connection)
    except OSError as e:
        diag_log("desktop_ws_backend_unreachable", error=str(e))
        handler.send_response(502)
        handler.end_headers()
        return

    try:
        request_lines = [f"{handler.command} {remote_desktop.rewrite_path_with_token(handler.path, token)} HTTP/1.1\r\n"]
        for k, v in handler.headers.items():
            if k.lower() in ("authorization", "cookie", "origin", "host", "x-cops-front"):
                continue    # panel kimlik bilgisi daemon'a ulaşmasın; Origin düşer, Host aşağıda yeniden yazılır (daemon Origin/Host denetimi)
            request_lines.append(f"{k}: {v}\r\n")
        request_lines.append(f"Host: 127.0.0.1:{port}\r\n")
        request_lines.append("\r\n")
        backend.sendall("".join(request_lines).encode("iso-8859-1"))

        def pump_backend_to_client() -> None:
            try:
                while True:
                    data = backend.recv(65536)
                    if not data:
                        break
                    handler.wfile.write(data)
            except (BrokenPipeError, ConnectionResetError, OSError):
                pass
            finally:
                try:
                    backend.shutdown(socket.SHUT_RD)
                except OSError:
                    pass
                try:   # arka uç kapandı: istemci tarafındaki bloklu read1() dönsün, thread askıda kalmasın
                    handler.connection.shutdown(socket.SHUT_RD)
                except OSError:
                    pass

        reader = threading.Thread(target=pump_backend_to_client, daemon=True, name="desktop-ws-b2c")
        reader.start()
        try:
            while True:
                data = handler.rfile.read1(65536)
                if not data:
                    break
                backend.sendall(data)
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass
        finally:
            try:
                backend.shutdown(socket.SHUT_WR)
            except OSError:
                pass
        reader.join(timeout=2.0)
    finally:
        backend.close()


# TOBEDECIDED#54 (2026-09-27 security review, Codex F09): `do_POST`'un genel
# JSON-body okuma satırı `Content-Length`'i hiç doğrulamadan `self.rfile.read(length)`'e
# veriyordu — negatif bir değer (`Content-Length: -1`) `int()`'ten sağ çıkıp
# `read(-1)`'e düşüyor, bu da soket EOF'a kadar SINIRSIZ okumaya denk geliyor
# (GERÇEK deneyle doğrulandı) — bağlantıyı açık bırakan bir istemci o thread'i
# sonsuza dek bloke eder. Ayrı bir upload yolu (`_handle_files_upload`) zaten
# `length<=0`/`>MAX_UPLOAD_BYTES` kontrolü yapıyordu, bu genel yol yapmıyordu.
# Bu API'nin JSON gövdeleri (settings patch, orkestrasyon taslağı metni vb.)
# hepsi küçük — 200MB'lık dosya-yükleme sınırıyla (`files.MAX_UPLOAD_BYTES`,
# AYRI/binary bir yol) KARIŞTIRILMASIN, çok daha küçük bir üst sınır yeterli.
#
# BİLEREK yapılmayan (aynı TBD maddesinin diğer yarısı): genel bir bağlantı-
# başına soket `timeout`'u EKLEMEDİM — `_proxy_desktop_ws`'in `handler.rfile.
# read1()` kullanan uzun-ömürlü ekran-paylaşım pompası TAM [[web-ws-dirty-
# connection-leak-fix]]'in bulduğu tuzağa (bir kez timeout yiyen bir
# `io.BufferedReader`'ın KALICI olarak bozulması) açık — o path önce
# `web_ws.py`'nin fix'indeki gibi `read1()`'den raw `connection.recv()`'e
# geçirilmeden bir soket timeout'u eklemek ekran paylaşımını sessizce
# kırabilirdi. Ayrı bir iş olarak TODO.md'ye not düşüldü.
MAX_JSON_BODY_BYTES = 2 * 1024 * 1024  # 2MB — bu API'nin JSON gövdeleri için cömert


UNAUTHORIZED_HTML = (
    b"<!doctype html><meta charset=utf-8><body style='font:14px monospace;padding:2rem'>"
    b"401 &mdash; token eksik/yanlis. URL'ye <code>?token=...</code> ekleyin.<br>"
    b"401 &mdash; token missing/invalid. Add <code>?token=...</code> to the URL.</body>"
)


class _BodyTimeout(Exception):
    """POST gövdesi zamanında/tam gelmedi."""


from .. import front as front_mod  # noqa: E402


def trusted_forwarded_ip(peer: str, headers, secret: str) -> str:
    """Saf yardımcı (test edilebilir): güvenilen istemci IP çözümü, bkz. `_Handler._client_ip`."""
    loopback = ("127.0.0.1", "::1")
    if peer not in loopback:
        return peer
    ip = peer
    import hmac
    got = headers.get("X-Cops-Front") or ""
    if secret and hmac.compare_digest(got.encode(), secret.encode()):
        xff = (headers.get("X-Forwarded-For") or "").split(",")[-1].strip()  # ön kapı kendi eşini SONA ekler/ezer: son değer güvenilir
        ip = xff or peer
    if ip in loopback:      # aynı makinedeki tünel (cloudflared): gerçek istemci Cf-Connecting-IP'de; copsd uzak eşten gelen bu başlığı siler
        try:
            ip = str(ipaddress.ip_address((headers.get("Cf-Connecting-IP") or "").strip()))
        except ValueError:
            pass
    return ip


class _Handler(BaseHTTPRequestHandler):
    server_version = "claudeops-web/1"
    # HTTP/1.0 (stdlib varsayılanı) her istekte yeni TCP+TLS-yok-ama-yine-de
    # 3-way-handshake demekti — 200ms'lik terminal poll'u (useTerminalOutput)
    # için ölçülebilir bir maliyet. 1.1 = keep-alive varsayılan AÇIK; bunun
    # güvenli olması için HER yanıtın doğru `Content-Length` taşıması ŞART
    # (aksi halde client "yanıt nerede bitiyor" bilemez, hang eder) — `_json`/
    # `_serve_static`/`_unauthorized` zaten hepsi elle `Content-Length` set
    # ediyor (doğrulandı, değiştirilmedi). `/ws` şubesi
    # (web_ws.handle_ws) kendi soketini WS'e yükseltip `close_connection =
    # True` set ediyor — keep-alive'ın WS handshake'ini bir sonraki "normal"
    # HTTP isteği sanıp karıştırma riski YOK.
    protocol_version = "HTTP/1.1"
    token = ""  # run() içinde atanır
    BODY_READ_TIMEOUT = 60.0     # sahip 14 Kas (TBD): POST gövde okuması için; YALNIZ okuma süresince (WS/tünel/boşta bağlantılar etkilenmez)
    HEADER_READ_TIMEOUT = 15.0   # TBD#54: istek satırı + başlık okuma fazı (slowloris); başlık bitince eski değere dönülür
    DRAIN_MAX_BYTES = 64 * 1024  # yanıt öncesi atılacak okunmamış gövde sınırı; büyüğünde bağlantı kapatılır
    DRAIN_TIMEOUT = 5.0          # boşaltmanın TOPLAM süresi (kimliksiz istek thread tutamasın)
    _body_pending = 0            # bu isteğin soketten henüz okunmamış gövde baytı; -1 = uzunluk bilinmiyor

    _response_started = False    # bu istekte yanıt satırı yazıldı mı (`send_response`)

    def send_response(self, code, message=None):
        self._response_started = True
        super().send_response(code, message)

    def handle_one_request(self):
        self._body_pending = 0
        self._response_started = False
        try:
            self._body_timeout = self.connection.gettimeout()
            self.connection.settimeout(self.HEADER_READ_TIMEOUT)
        except Exception:
            self._body_timeout = None
        super().handle_one_request()

    def parse_request(self):
        ok = super().parse_request()      # başlıklar burada okunur
        try:
            self.connection.settimeout(getattr(self, "_body_timeout", None))
        except Exception:
            pass
        if ok:
            self._body_pending = self._declared_body_length()
        return ok

    def _declared_body_length(self) -> int:
        """Başlıkların bildirdiği gövde boyu; chunked / geçersiz / çelişkili uzunluk = -1 (sınır bilinmiyor)."""
        if self.headers.get("Transfer-Encoding"):
            return -1
        values = {v.strip() for v in (self.headers.get_all("Content-Length") or [])}
        if not values:
            return 0
        v = values.pop()
        return int(v) if not values and v.isascii() and v.isdigit() else -1

    def _drain_body(self) -> bool:
        """Erken ret (404/401/403...) gövdeyi okumadan yanıt verirse keep-alive'da kalan bayt sonraki isteğin başı sanılır
        (canlı 25 Kas: panelde `bad response (not JSON)`). Küçük gövde atılır (True); yapılamıyorsa False -> bağlantı kapanır."""
        left, self._body_pending = self._body_pending, 0
        if left < 0 or left > self.DRAIN_MAX_BYTES:
            return False
        deadline = time.monotonic() + self.DRAIN_TIMEOUT
        with self._body_timeout_ctx():
            try:
                while left:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        return False
                    with contextlib.suppress(Exception):
                        self.connection.settimeout(remaining)
                    chunk = self.rfile.read1(left)
                    if not chunk:
                        return False
                    left -= len(chunk)
            except OSError:
                return False
        return True

    def log_message(self, fmt, *a):
        pass  # stdout'u kirletme — sessiz

    def end_headers(self):
        # Standart sertleştirme header'ları — HİÇBİR yanıtta yoktu (Antigravity
        # SEC-10). Tek noktadan (her `send_response(...)...end_headers()` zaten
        # buradan geçiyor) TÜM yollara uygulanır — `_json`/`_serve_static`/
        # `_unauthorized`/upload/download hepsi dahil.
        #
        # CSP: `py/webui/dist/index.html` TEK bir kendi-origin'inden `<script
        # type=module>` + TEK bir kendi-origin'inden `<link rel=stylesheet>`
        # içeriyor (Vite build'i doğrulandı) — harici script/font/CDN referansı
        # YOK, css-in-js kütüphanesi (styled-components/emotion) YOK. React'in
        # kendi `style={{...}}` prop'u DOM'a CSSOM property-atamasıyla uygulanır
        # (`el.style.x = ...`), bir `style="..."` HTML attribute'u YAZMAZ — CSP
        # `style-src` bunu kısıtlamaz. Yine de `style-src`e `'unsafe-inline'`
        # BİLEREK eklendi (savunma-derinliği tarafında en ucuz taviz): asıl
        # değerli sınır `script-src 'self'` (inline `<script>` enjeksiyonunu VE
        # harici script yüklemeyi engeller) — bunu gevşetmedik. `img-src`e
        # `blob:` savunma amaçlı açık: Uzak Masaüstü kareleri WS'ten `Blob` gelir
        # (uzakgoz `viewer.js` şu an `createImageBitmap`+canvas kullanıyor, eski
        # sürüm `createObjectURL` ile `<img>`e basıyordu). `viewer.js` aynı
        # origin'den (`/desktop/viewer.js`) dinamik `import()` ile yüklenir, ses
        # `/api/audio/live.mp3` (media-src = default-src 'self'). `connect-src` SADECE `'self'` — `ws:`/`wss:` şema-joker'leri
        # İLK sürümde vardı ama 2026-09-28 code-review'ı bunun gereksiz geniş
        # olduğunu buldu: bir CSP kaynağında sadece şema verilip host
        # verilmezse O ŞEMADAKİ HERHANGİ bir host'a izin verilmiş olur —
        # frontend'deki `new WebSocket(...)` çağrılarının ÜÇÜ DE (`useStatus.ts`/
        # `useTermOutput.ts`/`DesktopTab.tsx`) `location.host`'tan URL kuruyor
        # (uzak-host federasyonu TARAYICI DEĞİL, sunucu tarafında proxy'leniyor
        # — `host=` query param'ıyla), yani `'self'` tek başına zaten tüm meşru
        # kullanımı kapsıyor; şema-joker'leri sadece gelecekteki bir XSS'in
        # keyfi bir `wss://` adresine veri sızdırmasını `script-src 'self'`in
        # engellemeye çalıştığı SINIFTAN bir delik olarak açık bırakıyordu.
        # Tek geçit: her yanıt buradan geçer, gövdeyi okumadan dönen HER dal kapsanır. `close_connection` zaten True ise
        # (yükleme akışı, aşırı büyük gövde) dokunulmaz.
        if self._body_pending and not getattr(self, "close_connection", True) and not self._drain_body():
            self.send_header("Connection", "close")      # `send_header` close_connection'ı da True yapar
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        if not getattr(self, "_ext_own_csp", False):     # eklenti yolu (`RouteRequest.send`) kendi CSP/XFO'sunu koyduysa ikinci (kesişen) CSP EKLENMEZ
            self.send_header("X-Frame-Options", "DENY")
            self.send_header(
                "Content-Security-Policy",
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; "
                "img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; "
                "frame-ancestors 'none'",
            )
        super().end_headers()

    def _authorized(self) -> bool:
        """Token İKİ yoldan gelebilir — ikisi de AYNI `self.token`'a, AYNI
        `secrets.compare_digest` ile (sabit-zamanlı) bakar; ikinci bir auth
        mekanizması/anahtarı YOK:

          1. `?token=...` query param — panelin ve native `/api/*` yüzeyinin
             HER ZAMANKİ yolu, aynen korundu. Tarayıcı üst-seviye navigasyonu
             query taşıyabilir, header taşıyamaz — bu yol vazgeçilmez.
          2. `Authorization: Bearer <token>` header — OpenAI-uyumlu katman
             (`/v1/*`, TOBEDECIDED #21) için ŞART: gerçek OpenAI istemcileri
             (openai-python, LangChain, aider...) API anahtarını HER ZAMAN bu
             header'la yollar ve anahtarı bir URL query string'ine koyacak
             şekilde yapılandırılamazlar — bu yol olmadan katman gerçek
             istemcilerce KULLANILAMAZ olurdu. `/v1/*`'a özel değil (ayrı bir
             kod yolu açmamak için tüm istekler için geçerli), sadece oradaki
             ihtiyaçtan doğdu.

        `compare_digest` str yolunda SADECE ASCII kabul eder; ASCII olmayan bir
        aday (yanlış yapıştırılmış bir anahtar, latin-1 çözülen bir header)
        TypeError fırlatır. Bizim token'ımız her zaman hex (`secrets.token_hex`)
        yani böyle bir aday ZATEN eşleşemez — 500 yerine düz "yetkisiz" doğru
        cevap."""
        if not self.token:          # token atanmamış/boş: fail-CLOSED (boş aday boş token'la eşleşip kapıyı açmasın; review cops)
            return False
        qs = parse_qs(urlparse(self.path).query)
        candidates = [(qs.get("token") or [""])[0]]
        auth = self.headers.get("Authorization") or ""
        if auth.startswith("Bearer "):
            candidates.append(auth[len("Bearer "):].strip())
        for given in candidates:
            try:
                if secrets.compare_digest(given, self.token):
                    return True
            except TypeError:
                continue
            if token_prev.matches(given, TOKEN_FILE, self.token):      # `web.token.prev` geçiş süresi (cops-auth ile aynı kurallar)
                return True
        return False

    def _request_view(self):
        from .. import authz
        qs = parse_qs(urlparse(self.path).query)
        cookies: Dict[str, str] = {}
        for part in (self.headers.get("Cookie") or "").split(";"):
            k, _, v = part.strip().partition("=")
            if k:
                cookies[k] = v
        addr = self._client_ip()
        return authz.RequestView(method=self.command or "", path=urlparse(self.path).path, query={k: v[0] for k, v in qs.items()},
                                 headers=self.headers, cookies=cookies, client_addr=addr, body_fn=self._peek_body)

    def _principal(self):
        """İstek kimliği: eklenti authenticator'ı (K1) kayıtlıysa o çözer (None = 401), değilse bugünkü `web.token` -> LEGACY.
        Sonuç `self._cur_principal`'a konur (WS durum süzgeci okur)."""
        from .. import authz
        if authz.has_authenticator():
            view = self._request_view()
            p = authz.authenticate(view)
            if p is None and view.path in ("/ws", "/ws/term") and view.query.get("ticket"):
                p = ws_ticket.consume_principal(view.query["ticket"])      # çerezsiz WS: bilet, alındığı kimliğe bağlıdır (30 sn, tek kullanım)
        else:
            p = authz.LEGACY if self._authorized() else None
        self._cur_principal = p
        authz.bind_principal(p)      # spawn kancası (kullanıcı başına sağlayıcı dizini) bu iş parçacığından okur
        return p

    def _gate(self, method: str, path: str, data: Optional[dict] = None) -> bool:
        """K2 kapısı: authorizer kayıtlı DEĞİLSE hiçbir ek iş yapmaz (çekirdek davranışı aynı). Kayıtlıysa eylem + kaynak
        (oturum adı/host: sorgu ya da gövdeden) ile sorar; red = 403. WS el sıkışması da buradan geçer."""
        from .. import authz
        if not authz.has_authorizer():
            return True
        p = getattr(self, "_cur_principal", None)
        action = authz.action_for(method, path)
        if all(authz.check(p, action, res) for res in authz.resources_from(path, parse_qs(urlparse(self.path).query), data)):
            return True
        self._json({"ok": False, "error": "forbidden"}, status=403)
        return False

    def _authorized_ws(self) -> bool:
        """WS el sıkışması: tek kullanımlık `?ticket=` (bkz. `ws_ticket`) YA DA eski kalıcı token (geriye uyumlu)."""
        qs = parse_qs(urlparse(self.path).query)
        if ws_ticket.consume((qs.get("ticket") or [""])[0]):
            return True
        return self._authorized()

    def _agents_caller(self):
        """`/api/agents/*` çağıranı: panel token'ı -> ("human", ""); `Authorization: Bearer <ajan token'ı>` -> ("agent", <üst
        oturum>); ikisi de değilse None (401). Ajan token'ı YALNIZ bu yollarda ve yalnız Bearer başlığıyla kabul edilir
        (URL'ye/loga düşmesin); başka hiçbir uçta `_authorized()` onu tanımaz."""
        from .. import authz as _az
        if _az.has_authenticator() and self._principal() is not None:
            return ("human", "")        # çok kullanıcı: çerezli insan (yetki GET/POST'ta `_gate` ile, eylem agents.use)
        if self._authorized():
            return ("human", "")
        auth = self.headers.get("Authorization") or ""
        if auth.startswith("Bearer "):
            parent = ucli_agents.parent_for_token(auth[len("Bearer "):].strip())
            if parent:
                return ("agent", parent)
        return None

    def _agents_reply(self, reply):
        body, status = reply
        self._json(body, status=status)

    def _sse_chunks(self, chunks: list, status=200):
        """`/v1/chat/completions`'ın `stream:true` yanıtı — `chat.completion.chunk`
        dizisini OpenAI'nin SSE çerçevesiyle (`data: ...\\n\\n`, kapanışta
        `data: [DONE]\\n\\n`) yaz. Chunk'ların HEPSİ `_v1_stream_chunks`'tan
        ÖNCEDEN hazır geliyor (gerçek zamanlı parça-parça yazım YOK) — bu
        yüzden `_json` gibi TEK `wfile.write()` + tam `Content-Length` yeterli,
        chunked transfer-encoding'e gerek yok."""
        body = "".join(f"data: {json.dumps(c)}\n\n" for c in chunks)
        body += "data: [DONE]\n\n"
        body = body.encode("utf-8")
        try:
            self.send_response(status)
            self.send_header("Content-Type", "text/event-stream; charset=utf-8")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError, OSError) as e:
            diag_log("response_write_failed", path=urlparse(self.path).path, error=str(e))

    @staticmethod
    def _term_dedup_result(path, data, result):
        """Yazım başarısızsa `input_id` kaydını bırak (yeniden deneme gerçekten yazabilsin); sonucu aynen döner."""
        iid = term_dedup.valid_id(data.get("input_id"))
        nm = str(data.get("name", "")).strip()
        if iid and nm and not (isinstance(result, dict) and result.get("ok") is True):
            term_dedup.release(path, nm, iid)
        return result

    def _json(self, obj, status=200):
        body = json.dumps(obj).encode("utf-8")
        try:
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError, OSError) as e:
            # TODO L9 residual concern (bulk-handover: "sadece ilki başarılı
            # oluyor, kalanı hataya düşüyor" — two BrokenPipeErrors seen live
            # 2026-08-31 that the guard_lock-timeout fix alone didn't
            # explain): if THIS connection died mid-write (tab closed /
            # navigated away / bulk-loop's fetch already moved on) after the
            # underlying action already succeeded server-side, this used to
            # propagate straight out of do_POST — aborting BEFORE
            # `_json_notify()`'s `notify_status_changed()` call below runs,
            # so no other open tab got the WS push either even though fleet
            # state was fine. Swallow + log instead of crashing the request:
            # the caller that made THIS specific call never sees a response
            # either way, but every other caller of `_json_notify` still
            # gets to run its notify. Best-effort (diag_log never raises).
            diag_log("response_write_failed", path=urlparse(self.path).path, error=str(e))

    def _json_notify(self, result: dict, status=200):
        """`_json()` + mutasyon `ok: True` dönmüşse `web_ws.notify_status_changed()`.
        Plan: notify SADECE do_POST'tan (aksiyon fonksiyonlarının İÇİNDEN
        değil) ve SADECE listelenen route'lardan (start/stop/retire/close/
        handover/compact/adopt/reactivate/new-chat/register/open-window/
        settings/diag-restart-gt/snapshot-save/snapshot-resume) — bu
        route'ların do_POST dispatch'i bu helper'ı kullanır, geri kalanı
        (layout/term-input/term-key/diag-spawn-test/diag-ask gibi) düz
        `_json()` kullanmaya devam eder."""
        if result.get("ok"):
            # K5 olayı (sahiplik belgesi) YANITTAN ÖNCE: istemci yanıtı alınca hemen ardından gelen start/stop sahibi tanımalı
            # (önce yanıt, sonra olay yarışı: register'dan hemen sonraki start 403 alıyordu, izole e2e 15 Kas).
            data = getattr(self, "_cur_data", None) or {}
            from .. import authz
            _ep = urlparse(self.path).path
            _ev_name = str(data.get("name") or "")
            if _ep in ("/api/new-chat", "/api/adopt"):
                # yeni oturumun GERÇEK adı yanıttadır (new-chat: `name`, adopt: `new_name`); istekteki `name` yok (new-chat) ya da eski addır (adopt)
                _ev_name = str(result.get("name") or result.get("new_name") or _ev_name)
            authz.emit_event(_ep, str(data.get("host") or ""), _ev_name, getattr(self, "_cur_principal", None))
        self._json(result, status=status)
        if result.get("ok"):
            web_ws.notify_status_changed()

    def _ext_dispatch(self, method: str, route: Dict[str, Any]) -> None:
        """Eklenti yolu (`extensions.register_route`): yetki = panel token'ı (`?token=`/Bearer) YA DA token'la girişte verilen
        oturum çerezi (alt kaynaklar, service worker ve fetch token taşıyamaz). Çerez yalnız eklenti yollarını açar, `/api/*`i DEĞİL.
        Yazan (POST) istekte çerez yetmez: token YA DA özel başlık `X-Cops-Ext: 1` (çapraz kökende ön-uçuş ister) gerekir."""
        path = urlparse(self.path).path
        from .. import authz as _az
        if route.get("public"):         # K4 giriş ucu (`/api/auth/`): kimlik doğrulamanın kendisi, panel kimliği aranmaz
            extensions.dispatch(route, extensions.RouteRequest(self, method, path))
            return
        if route.get("api"):            # K12 `/api/enterprise/...`: kimlik (K1 ya da web.token; `cops_ext` çerezi YOK) + eylem kapısı + denetim
            if self._principal() is None:
                self._unauthorized()
                return
            if not self._gate(method, path):
                return
            if method not in ("GET", "HEAD") and (self.headers.get("Content-Type") or "").split(";")[0].strip().lower() != "application/json":
                self._json({"ok": False, "error": "json required"}, status=415)      # CSRF: form-post basit isteği reddedilir
                return
            extensions.dispatch(route, extensions.RouteRequest(self, method, path))
            return
        if _az.has_authenticator():     # çok kullanıcı modu: eklenti sekmeleri (reader/readlist...) yalnız admin
            pr = self._principal()
            if pr is None:
                self._unauthorized()
                return
            if not pr.has_role("admin"):
                self._json({"ok": False, "error": "forbidden"}, status=403)
                return
            extensions.dispatch(route, extensions.RouteRequest(self, method, path))
            return
        by_token = self._authorized()
        by_cookie = (extensions.cookie_ok(self.headers.get("Cookie") or "", self.token)
                     or token_prev.cookie_matches(self.headers.get("Cookie") or "", TOKEN_FILE, self.token, extensions.COOKIE_NAME))
        if not (by_token or by_cookie):
            self._unauthorized()
            return
        if method not in ("GET", "HEAD") and not by_token and self.headers.get("X-Cops-Ext") != "1":
            self._json({"ok": False, "error": "missing X-Cops-Ext header"}, status=403)
            return
        extra: Dict[str, str] = {}
        if by_token and not by_cookie:
            extra["Set-Cookie"] = extensions.set_cookie_header(self.token, self.headers)
        extensions.dispatch(route, extensions.RouteRequest(self, method, path, extra))

    def _unauthorized(self):
        # `/v1/*` (OpenAI-uyumlu katman) HTML DEĞİL JSON almalı: bir OpenAI
        # istemcisi 401 gövdesini de `error.message` diye ayrıştırır, HTML
        # sayfası orada "boş hata"ya dönüşür. Panelin kendi 401'i (tarayıcıda
        # AÇILAN bir sayfa) aynen HTML kalıyor — kullanıcıya ne yapacağını
        # anlatan tek şey o.
        if urlparse(self.path).path.startswith("/v1/"):
            self._json(_v1_error("missing or invalid token — send it as "
                                  "'Authorization: Bearer <token>' (or ?token=...)",
                                  "invalid_request_error"), status=401)
            return
        from .. import authz as _az
        if _az.has_authenticator() and self.command == "GET" and "text/html" in (self.headers.get("Accept") or "") \
                and urlparse(self.path).path == "/":
            self.send_response(302)         # çok kullanıcı modu: tarayıcı panel kökünde giriş sayfasına yönlenir (eklenti `/api/auth/page`)
            self.send_header("Location", "/api/auth/page")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.send_response(401)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(UNAUTHORIZED_HTML)))
        self.end_headers()
        self.wfile.write(UNAUTHORIZED_HTML)

    def _serve_static(self, path: str) -> bool:
        """`resolve_static_path(path)` bulursa dosyayı yollar (True); bulamazsa
        hiçbir şey yazmaz (caller 404 kararını kendi verir)."""
        fpath = resolve_static_path(path)
        if fpath is None:
            return False
        ctype, _ = mimetypes.guess_type(str(fpath))
        ctype = ctype or "application/octet-stream"
        if ctype.startswith("text/") or ctype in ("application/javascript", "application/json", "image/svg+xml"):
            ctype += "; charset=utf-8"
        body = fpath.read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        # Vite'ın content-hash'li dosyaları (`/assets/*`) SONSUZA KADAR güvenle
        # cache'lenebilir (içerik değişirse dosya ADI da değişir) — ama
        # `index.html` (hash'siz, sabit ad) ASLA cache'lenmemeli: aksi halde bir
        # redeploy sonrası tarayıcı önbellekteki ESKİ `index.html`'i sunmaya
        # devam eder, o index.html'in referans verdiği (yeni build'de artık
        # SİLİNMİŞ, farklı hash'li dosyayla değişmiş) eski JS/CSS 404 döner ve
        # sayfa hiç açılmaz — önceden HİÇBİR Cache-Control header'ı yoktu, yani
        # tarayıcının kendi (validator'sız, öngörülemeyen) heuristik cache
        # davranışına kalmıştı. Canlı bulundu (2026-09-02, kullanıcı: "ana
        # sayfa açılırken bir hata var, tüm sayfa gizleniyor") — bu oturumdaki
        # ardışık iki restart arasında yakalanan bir sekmede tam bu senaryo.
        if fpath.is_relative_to(DIST_DIR / "assets"):
            self.send_header("Cache-Control", "public, max-age=31536000, immutable")
        else:
            self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        self.wfile.write(body)
        return True

    def _handle_files_download(self, params: Optional[Dict[str, str]] = None):
        """`/api/files/download` — `_json()`/`_serve_static()`'ten AYRI: hem
        dinamik/kullanıcı-seçtiği bir yolu servis ediyor (public bundle değil,
        auth zaten `do_GET`'in başında geçildi) hem `Content-Disposition:
        attachment` taşıyor (tarayıcı sekmede AÇMAK yerine İNDİRSİN diye —
        `_serve_static`'in webui bundle'ı içindir, burada dosya adı/tipi
        keyfi). Yerel dosya `_DOWNLOAD_CHUNK`'lık parçalarla akar (tamamı belleğe
        alınmaz); büyük-dosya reddi `files_mod.resolve_download`'ın
        `MAX_DOWNLOAD_BYTES` kontrolünde, açmadan ÖNCE."""
        # `params` (bilet kipi, `/readfile/`): yetki bilette; yanıt İNLİNE + güvenli tür (html/svg düz metin), `sandbox` CSP
        # (panelin kendi kökeninde proje dosyası betik çalıştıramaz), uzak yanıtın başlıkları yerine kendi başlıklarımız.
        ticket_mode = params is not None
        qs = {k: [v] for k, v in params.items()} if params is not None else parse_qs(urlparse(self.path).query)
        name = (qs.get("name") or [""])[0].strip()
        lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
        fpath = (qs.get("path") or [""])[0].strip()
        host = _host_from_qs(qs)
        if not name:
            self._json(_err(lang, "name_required"), status=400)
            return
        if not fpath:
            self._json(_err(lang, "path_required"), status=400)
            return
        if host != LOCAL_HOST_NAME:
            body, status, _, err_msg = web_hosts.proxy_get_raw(
                web_hosts.FILE_DOWNLOAD_PATH, host, {"name": name, "lang": lang, "path": fpath}
            )
            if err_msg is not None:
                self._json({"ok": False, "error": err_msg}, status=502)
                return
            try:
                self.send_response(status)
                own = _ticket_file_headers(os.path.basename(fpath), image_ok=(qs.get("img") or [""])[0] == "1") \
                    if ticket_mode else _remote_download_headers(os.path.basename(fpath))
                for hk, hv in own.items():
                    self.send_header(hk, hv)
                self.send_header("Content-Length", str(len(body or b"")))
                self._ext_own_csp = ticket_mode    # bilet kipi kendi CSP'sini (sandbox) koydu: ikinci/çelişen CSP+XFO eklenmez
                self.end_headers()
                self.wfile.write(body or b"")
            except (BrokenPipeError, ConnectionResetError, OSError) as e:
                diag_log("response_write_failed", path="/api/files/download", error=str(e))
            finally:
                self._ext_own_csp = False    # keep-alive: bayrak sonraki isteğe sızmasın
            return
        s, err = _files_resolve(name, lang)
        if err:
            self._json(err, status=_files_resolve_status(err))
            return
        real, code = files_mod.resolve_download(s, fpath)
        if not code:
            src, code = files_mod.open_resolved(real)
            if code:
                diag_log("files_download_read_failed", path=real, error=code)
        if code:
            limit_mb = files_mod.MAX_DOWNLOAD_BYTES / (1024 * 1024)
            self._json(_err(lang, f"files_{code}", name=name, limit_mb=limit_mb), status=_files_err_status(code))
            return
        ctype, _ = mimetypes.guess_type(real)
        ctype = ctype or "application/octet-stream"
        filename = os.path.basename(real)
        # RFC 6266: ASCII fallback (tırnak/CR/LF temizlenmiş, eski tarayıcılar
        # için) + UTF-8 filename* (bu ortamda sık olan Türkçe dosya adları için
        # ŞART — salt ASCII filename= onları ya kırpardı ya bozardı).
        disposition = _content_disposition(filename)
        try:
            size = os.fstat(src.fileno()).st_size
            self.send_response(200)
            if ticket_mode:
                for hk, hv in _ticket_file_headers(filename, image_ok=(qs.get("img") or [""])[0] == "1").items():
                    self.send_header(hk, hv)
            else:
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Disposition", disposition)
            self.send_header("Content-Length", str(size))
            self._ext_own_csp = ticket_mode
            self.end_headers()
            left = size                      # ilan edilen uzunluktan FAZLA yazma: keep-alive'da sonraki yanıtı bozar
            while left > 0:
                chunk = src.read(min(_DOWNLOAD_CHUNK, left))
                if not chunk:                # dosya akarken kısaldı: istemci eksik gövdeyi ancak kapanışla anlar
                    self.close_connection = True
                    diag_log("files_download_truncated", path=real, missing=left)
                    break
                self.wfile.write(chunk)
                left -= len(chunk)
        except (BrokenPipeError, ConnectionResetError, OSError) as e:
            self.close_connection = True     # yarım yanıt: bağlantı yeniden kullanılamaz
            diag_log("response_write_failed", path=urlparse(self.path).path, error=str(e))
        finally:
            src.close()
            self._ext_own_csp = False

    def _session_lock(self, action: str, data: dict) -> None:
        """`/api/session/lock|unlock` (POST): kendi grafik oturumumuzu kilitle/aç (`graphical_session.set_lock`). Yalnız YEREL host
        (`HOST_ROUTED_PATHS`'ta DEĞİL; `host` alanı yerel dışıysa 400), `confirm:true` ŞART. Kendini insan dışı bildiren `actor` ya da
        ajan token'ı 403 alır, ama bu "yalnız insan" denetimi DEĞİLDİR: `actor` (yoksa "human") ve `confirm` çağıranın beyanıdır,
        panel token'ını tutan HERKES kilidi açabilir. Her çağrı olay günlüğüne (diag.log: ne zaman/IP/sonuç; `actor` doğrulanmış kimlik
        değildir)."""
        host = _host_from_body(data)
        actor = str(data.get("actor") or "human").strip() or "human"
        ip = self._client_ip()
        if host != LOCAL_HOST_NAME:
            self._json({"ok": False, "error": "local_only"}, status=400)
            return
        auth = self.headers.get("Authorization") or ""
        if actor != "human" or (auth.startswith("Bearer ") and ucli_agents.parent_for_token(auth[len("Bearer "):].strip())):
            diag_log("session_lock_refused", action=action, actor=actor, ip=ip)
            self._json({"ok": False, "error": "human_only"}, status=403)
            return
        res = graphical_session.set_lock(action, confirm=bool(data.get("confirm")))
        diag_log("session_lock", action=action, actor="human", ip=ip, ok=res.get("ok"), already=res.get("already"),
                 need_confirm=res.get("need_confirm"), error=res.get("error"), origin=(self.headers.get("Origin") or "")[:80])
        self._json(res, status=403 if res.get("error") == "unlock_disabled" else 200)

    def _files_ticket(self):
        """`/api/files/ticket` (POST, token ŞART): {name, path, host?, lang?} -> {ok, url: "/readfile/<bilet>/<ad>"}. Yerel dosya hemen doğrulanır
        (yok/yasak/büyük = hata, bilet verilmez); uzak host dosyası okuma anında proxy'lenir. Yanıt, eklenti oturum çerezini de verir
        (yeni sekmede `/reader/` açılırken token URL'e girmesin); çok kullanıcılı kipte yalnız admin'e (çerez `web.token`'dan
        türer, copsd uygulama mount'larını tek başına açar)."""
        try:
            length = int(self.headers.get("Content-Length", 0) or 0)
        except ValueError:
            length = -1
        if length < 0 or length > 8192:
            self.close_connection = True
            self._json({"ok": False, "error": "invalid body"}, status=400)
            return
        try:
            data = json.loads(self._read_body(length) or b"{}") if length else {}
        except ValueError:
            data = {}
        if not isinstance(data, dict):
            data = {}
        name = str(data.get("name") or "").strip()
        fpath = str(data.get("path") or "").strip()
        host = _host_from_body(data)
        lang = "en" if data.get("lang") == "en" else "tr"
        if not self._gate("POST", "/api/files/ticket", data):      # K2: gövdedeki oturum/host kaynağı
            return
        if not name:
            self._json(_err(lang, "name_required"), status=400)
            return
        if not fpath:
            self._json(_err(lang, "path_required"), status=400)
            return
        if host == LOCAL_HOST_NAME:
            s, err = _files_resolve(name, lang)
            if err:
                self._json(err, status=_files_resolve_status(err))
                return
            real, code = files_mod.resolve_download(s, fpath)
            if code:
                limit_mb = files_mod.MAX_DOWNLOAD_BYTES / (1024 * 1024)
                self._json(_err(lang, f"files_{code}", name=name, limit_mb=limit_mb), status=_files_err_status(code))
                return
        from .. import authz as _az
        pr = getattr(self, "_cur_principal", None)
        tk = read_ticket.issue(self.token, name, fpath, host,
                               principal=pr if _az.has_authorizer() or _az.has_outbound_signer() else None)
        body = json.dumps({"ok": True, "url": f"/readfile/{tk}/{quote(os.path.basename(fpath), safe='')}",
                           "ttl": read_ticket.TTL_SECONDS}).encode("utf-8")
        try:
            self.send_response(200)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            if not _az.has_authenticator() or (pr is not None and pr.has_role("admin")):
                self.send_header("Set-Cookie", extensions.set_cookie_header(self.token, self.headers))
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError, OSError) as e:
            diag_log("response_write_failed", path="/api/files/ticket", error=str(e))

    def _handle_files_upload(self):
        """`/api/files/upload` (POST) — `_handle_files_download`'ın YAZMA
        kardeşi. `do_POST`'un genel JSON-body okuma/dispatch zincirine HİÇ
        girmez (`do_POST`'un en başında özel-durum olarak yakalanır) çünkü
        gövde JSON değil ham dosya baytları — `name`/`path` (hedef dizin)/
        `filename`/`host`/`overwrite` query-string'te, `_files_list`/
        `_files_download` ile AYNI desen. Yerelde `_UPLOAD_CHUNK`'lık
        parçalar halinde DOĞRUDAN diske yazılır (tüm dosya tek seferde
        belleğe alınmaz); host uzaksa `web_hosts.proxy_post_raw()`
        `self.rfile`'ı UÇTAN UCA stream'ler — hiçbir aşamada tüm dosya bir
        bytes nesnesi olarak belleğe alınmıyor.

        Bağlantı her durumda kapatılır (`close_connection = True`): erken-ret
        yollarında (name/filename eksik, dosya çok büyük) gövde hiç
        okunmadığı için keep-alive'da bırakmak sıradaki isteğin çerçevesini
        bozar — upload zaten poll gibi sık tekrarlanan bir yol değil, ekstra
        bir TCP handshake'in maliyeti ihmal edilebilir."""
        self.close_connection = True
        qs = parse_qs(urlparse(self.path).query)
        name = (qs.get("name") or [""])[0].strip()
        lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
        dir_path = (qs.get("path") or [""])[0].strip() or None
        filename = (qs.get("filename") or [""])[0].strip()
        overwrite = (qs.get("overwrite") or [""])[0] == "1"
        host = _host_from_qs(qs)

        if not name:
            self._json(_err(lang, "name_required"), status=400)
            return
        if not filename:
            self._json(_err(lang, "filename_required"), status=400)
            return
        try:
            length = int(self.headers.get("Content-Length") or 0)
        except ValueError:
            length = 0
        if length <= 0:
            self._json(_err(lang, "files_empty_upload"), status=400)
            return
        if length > files_mod.MAX_UPLOAD_BYTES:
            limit_mb = files_mod.MAX_UPLOAD_BYTES / (1024 * 1024)
            self._json(_err(lang, "files_upload_too_large", name=name, limit_mb=limit_mb), status=413)
            return

        if host != LOCAL_HOST_NAME:
            content_type = self.headers.get("Content-Type") or "application/octet-stream"
            query = {"name": name, "lang": lang, "filename": filename,
                      "overwrite": "1" if overwrite else "0"}
            if dir_path:
                query["path"] = dir_path
            with self._body_timeout_ctx():      # sessizce kopan istemci iş parçacığını süresiz tutmasın
                result, status = web_hosts.proxy_post_raw(
                    web_hosts.FILE_UPLOAD_PATH, host, query, self.rfile, length, content_type,
                )
            self._json(result, status=status)
            return

        s, err = _files_resolve(name, lang)
        if err:
            self._json(err, status=_files_resolve_status(err))
            return
        dest, code = files_mod.resolve_upload_target(s, dir_path, filename, overwrite=overwrite)
        if code:
            self._json(_err(lang, f"files_{code}", name=name, filename=filename), status=_files_err_status(code))
            return
        with self._body_timeout_ctx():
            werr = files_mod.write_upload(dest, self.rfile, length, _UPLOAD_CHUNK, overwrite=overwrite)
        if werr == "exists":
            self._json(_err(lang, "files_exists", name=name, filename=filename), status=409)
            return
        if werr == "incomplete":
            self._json(_err(lang, "files_upload_incomplete", name=name, filename=filename), status=400)
            return
        if werr:        # diğer dosya uçlarıyla tutarlı: kalıcı hata kodu + yerelleştirilmiş şablon (eskiden ham istisna metni, 200)
            self._json(_err(lang, "files_io_error", name=name, detail=str(werr)), status=500)
            return
        self._json({"ok": True, "path": dest}, status=200)

    def _lock_busy(self, event: str, e: LockError) -> None:
        """Durum dosyası kilidi alınamadı: hiçbir şey yazılmadı, istemci yeniden deneyebilir (503, bağlantı kapanır)."""
        diag_log(event, path=urlparse(self.path).path, error=str(e)[:200])
        self.close_connection = True
        try:
            self._json({"ok": False, "error": "state file is locked, retry"}, status=503)
        except Exception:
            pass

    def _internal_error(self, event: str, e: Exception) -> None:
        """Beklenmeyen sunucu hatası: 500 + günlükte hatanın yeri. Yanıt başlamışsa (akış/WS) ikinci yanıt yazılmaz,
        yalnız bağlantı kapanır."""
        tb = e.__traceback__
        while tb is not None and tb.tb_next is not None:
            tb = tb.tb_next
        where = f"{os.path.basename(tb.tb_frame.f_code.co_filename)}:{tb.tb_lineno}" if tb is not None else ""
        diag_log(event, path=urlparse(self.path).path, where=where, error=f"{type(e).__name__}: {e}"[:200])
        self.close_connection = True
        if self._response_started:
            return
        try:
            self._json({"ok": False, "error": "internal error"}, status=500)
        except Exception:
            pass

    def do_GET(self):
        from .. import authz as _az
        try:
            self._do_get_inner()
        except _az.SpawnRefused as e:
            self._spawn_refused(e)
        except LockError as e:
            self._lock_busy("get_lock_busy", e)
        except (TypeError, ValueError, AttributeError, KeyError) as e:
            self._internal_error("get_internal_error", e)
        finally:
            _az.bind_principal(None)        # keep-alive: kimlik sonraki isteğe/iş parçacığına sızmasın

    def _client_ip(self) -> str:
        """İstemci IP'si; iletilen başlıklara YALNIZ bağlantı loopback'ten gelirse bakılır. Rust ön kapının (copsd) `X-Forwarded-For`u
        `X-Cops-Front` gizlisi (`CLAUDEOPS_FRONT_SECRET`) eşleşirse, ardından sonuç hâlâ loopback ise tünelin `Cf-Connecting-IP`si;
        aksi halde soket eşi (uzak eşin sahte başlığı etkisiz)."""
        peer = str(self.client_address[0]) if getattr(self, "client_address", None) else ""
        return trusted_forwarded_ip(peer, self.headers, front_mod.read_secret())

    def _spawn_refused(self, e) -> None:
        self._json({"ok": False, "error": "spawn_refused", "reason": e.reason, "detail": e.detail}, status=403)

    def _do_get_inner(self):
        path = urlparse(self.path).path
        if path == "/api/_internal/status-slice":
            # `do_POST`taki iç uçlarla aynı kural: kimlik yok, yalnız loopback + ön kapı gizlisi; aksi 404
            peer = str(self.client_address[0]) if getattr(self, "client_address", None) else ""
            if not front_mod.trusted_front(peer, self.headers):
                self._json({"error": "not found"}, status=404)
                return
            q = parse_qs(urlparse(self.path).query)
            self._json(_status_slice(set(q.get("running", [])), set(q.get("mirror", []))))
            return
        # /assets/* (ve /favicon.svg) token KONTROLÜ OLMADAN erişilebilir olmak
        # ZORUNDA: tarayıcı <script src>/<link> sub-resource isteklerine ?token=
        # ekleyemez (sadece üst-seviye navigasyon URL'i query string taşır) — bu
        # carve-out yoksa build edilmiş app "/" token'la yüklenir ama JS/CSS/favicon
        # 401 alır (favicon: sayfa yüklemesi başına konsolda kozmetik hata).
        # Güvenlik regresyonu değil: bundle'da sır yok (public MIT repo), gerçek
        # fleet verisi sadece /api/* ve /ws'de, ikisi de auth'lu kalıyor.
        if path.startswith("/assets/") or path == "/favicon.svg":
            if not self._serve_static(path):
                self._json({"error": "not found"}, status=404)
            return
        if path.startswith("/q/"):
            # Değnekçi soru sayfası (faz 3): kendi yetkisi var — panel token'ı YA DA sorunun özel anahtarı
            # (`?k=`, ntfy bağlantısında token taşınmasın diye). `_authorized()` burada yalnız "token var mı" sorar.
            self._question_page(None)
            return
        if path.startswith("/readfile/"):
            # Kısa ömürlü imzalı OKUMA bileti (panel "Reader'da oku"): yetki bilette (HMAC+süre), token/çerez gerekmez; tek dosya, yalnız okuma.
            parts = path[len("/readfile/"):].split("/", 1)
            tk = read_ticket.verify(self.token, parts[0])
            if tk is None:
                self._json({"error": "not found"}, status=404)       # geçersiz/süresi dolmuş: ayrıntı verilmez
                return
            # Dizin kapsamı: belge adı VEYA belge dizini altındaki resim (`read_ticket.resolve_url_path`); başka her şey 404
            target = read_ticket.resolve_url_path(tk["path"], parts[1] if len(parts) > 1 else os.path.basename(tk["path"]))
            if target is None:
                self._json({"error": "not found"}, status=404)
                return
            pr = tk.pop("principal", None)
            if pr is not None:      # çok kullanıcılı kip: bileti alanın yetkisi yeniden sorulur, uzak istek onun kimliğiyle imzalanır
                from .. import authz as _az_r
                self._cur_principal = pr
                _az_r.bind_principal(pr)      # `do_GET` sonunda çözülür
                if not self._gate("GET", web_hosts.FILE_DOWNLOAD_PATH, {
                        "name": tk["name"], "host": "" if tk["host"] == LOCAL_HOST_NAME else tk["host"]}):
                    return
            self._handle_files_download(params=dict(tk, path=target, **({"img": "1"} if target != tk["path"] else {})))
            return
        if path.startswith("/api/agents/"):
            caller = self._agents_caller()
            if caller is None:
                self._json({"ok": False, "error": "missing or invalid token"}, status=401)
                return
            from .. import authz as _az_g
            if _az_g.has_authenticator() and getattr(self, "_cur_principal", None) is not None and not self._gate("GET", path):
                return      # K2: çerezli insan GET'te de agents.use kapısından geçer (bu dal genel kapıdan önce döndüğü için)
            self._agents_reply(web_agents.handle_get(path, parse_qs(urlparse(self.path).query), caller, _AGENT_OPS))
            return
        _route = extensions.match_route("GET", path)
        if _route is not None:
            self._ext_dispatch("GET", _route)
            return
        from .. import authz as _az
        if _az.has_authenticator():
            if self._principal() is None:
                self._unauthorized()
                return
        elif not (self._authorized_ws() if path in ("/ws", "/ws/term") else self._authorized()):
            self._unauthorized()
            return
        else:
            self._cur_principal = _az.LEGACY
        if not self._gate("GET", path):
            return
        if path == "/":
            if not self._serve_static("/"):
                self._json({"error": "not found"}, status=404)
            return
        elif path == "/ws":
            # web_ws.handle_ws kendi response'unu (101 ya da red) doğrudan
            # handler.wfile'a yazar — burada _json/send_response YOK, aksi
            # halde WS handshake baytlarının üstüne normal HTTP baytları
            # biner (bozuk response). Fonksiyon dönene kadar (bağlantı
            # kapanana kadar) bloklar; do_GET bu thread'in kendisi zaten
            # (ThreadingHTTPServer: connection-başına-thread) — bu thread
            # aynı zamanda bağlantının WRITER'ı olur (web_ws.py'nin kendi
            # docstring'inde detay). _status_payload burada geçiliyor ki
            # web_ws.py web.py'nin business logic'ine geri-import ETMESİN
            # (plan: "diff additive kalsın").
            self._response_started = True      # soket WS: HTTP hata yanıtı yazılmaz
            web_ws.handle_ws(self, _status_payload)
            return
        elif path == "/api/audio/state":
            self._json(audio_stream.status())
            return
        elif path == "/api/audio/live.mp3":
            audio_stream.stream(self)       # yerel çıkış sesi MP3 akışı (Masaüstü sekmesi "Ses"); kendi yanıtını yazar
            return
        elif path == "/desktop/viewer.js":
            _serve_desktop_viewer(self)
            return
        elif path == "/desktop/gestures.js":
            _serve_desktop_viewer(self, "gestures.js")
            return
        elif path == "/ws/desktop":
            # `web_ws.py`'nin JSON-broadcast WS'inden TAMAMEN AYRI bir yol —
            # burada Python WS framing'e hiç dokunmuyor, sadece raw byte
            # proxy'liyor (bkz. `_proxy_desktop_ws` docstring'i). Aynı sebep:
            # kendi response'unu (101/hata) doğrudan yazıyor.
            self._response_started = True      # soket WS: HTTP hata yanıtı yazılmaz
            _proxy_desktop_ws(self)
            return
        elif path == "/ws/term":
            # `/api/term/output`'un AYNI name/lang/host çözümlemesi (satır
            # ~2568) — tek fark local/remote seçimine göre hangi `fetch_fn`'in
            # `web_ws.handle_ws_term`'e geçirileceği: `web_ws.py` local/remote
            # (ya da tier) ayrımını hiç bilmiyor (business-logic'e geri-import
            # ETMEME ilkesi, `handle_ws`'in `status_payload_fn` enjeksiyonuyla
            # aynı desen). Remote için 3 tier (2026-09-16, kullanıcı: "grpc,
            # desteklenmezse websocket, desteklenmezse poll"): `web_hosts.
            # get_tier()` "rest"se BUGÜNKÜ REST-proxy closure'ı DEĞİŞMEDEN
            # kalıyor; "ws"/"grpc"se `web_hosts.term_output_relay()` — local↔
            # remote hop'u o zaman da REST/WS/gRPC'den hangisiyse odur, burada
            # DEĞİŞEN tek şey browser↔local hop'unun HER ZAMAN push olması.
            qs = parse_qs(urlparse(self.path).query)
            name = (qs.get("name") or [""])[0].strip()
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            host = _host_from_qs(qs)
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            # Kaynak seçimi + `lite` sarmalayıcısı (ve `lite`'ın uzak host'a iletilmesi)
            # `_term_fetch_fn`'de, testli.
            lite = (qs.get("lite") or [""])[0] == "1"
            # `interval` (sn, >0,2): salt-izleyen mirror'ın seyrek yoklaması (TODO.md 2026-10-13 (2):
            # her yoklama uzak host'ta 3 tmux alt süreci + 2000 satırlık capture). Yok/geçersiz/0,2 ve
            # altı → None, yani eski davranış. Oturuma girdi yazılınca döngü uyanır (`name` ile eşleşir).
            interval = web_ws.parse_term_interval((qs.get("interval") or [""])[0])
            # `viewport=1`: mirror görüntüleyici yalnız görünür ekranı ister (tek tmux süreci, `urls`/`paths` boş).
            viewport = (qs.get("viewport") or [""])[0] == "1"
            self._response_started = True      # soket WS: HTTP hata yanıtı yazılmaz
            web_ws.handle_ws_term(self, _term_fetch_fn(host, name, lang, lite, interval=interval, viewport=viewport),
                                  poll_seconds=_term_loop_seconds(host, interval), name=name)
            return
        elif path == "/api/ui/extensions":
            pr = getattr(self, "_cur_principal", None)
            self._json({"ok": True, "api": extensions.UI_EXTENSION_API,
                        "extensions": extensions.ui_extensions(None if pr is None or pr.kind == "legacy" else pr.roles)})
        elif path.startswith("/api/ui/ext/"):
            pr = getattr(self, "_cur_principal", None)
            ext_id, _, rel = path[len("/api/ui/ext/"):].partition("/")
            real = extensions.ui_extension_file(ext_id, rel, None if pr is None or pr.kind == "legacy" else pr.roles)
            if real is None:
                self._json({"error": "not found"}, status=404)
            else:
                ctype = mimetypes.guess_type(real)[0] or "application/octet-stream"
                body = Path(real).read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", ctype + ("; charset=utf-8" if ctype.startswith("text/") or "javascript" in ctype else ""))
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", "no-cache")
                self.end_headers()
                self.wfile.write(body)
        elif path == "/api/status":
            self._json(_az.filter_status(getattr(self, "_cur_principal", None), _status_payload()))
        elif path == "/v1/models":
            # OpenAI-uyumlu katman (TOBEDECIDED #21) — "model" = adreslenebilir
            # canlı session adı. Auth yukarıda ZATEN geçildi (query-param ya da
            # yeni `Authorization: Bearer` yolu, bkz. `_authorized`).
            self._json(_v1_models())
        elif path == "/api/stop/status":
            # "devir + kapat" arka plan işinin durumu (yerel-only, host-routed DEĞİL: iş bu sunucuda yürür)
            qs = parse_qs(urlparse(self.path).query)
            self._json(_ho_stop_status(_host_from_qs(qs),
                                       str((qs.get("name") or [""])[0]).strip()))
        elif path == "/api/orch/runs":
            # TOBEDECIDED#15 Phase 1 — local-only (host-routed'a eklenmedi,
            # /v1/* ile AYNI ilke), yeni-eskiye sıralı son 20 run özeti.
            self._json(web_orch.http_runs())
        elif path == "/api/orch/run":
            qs = parse_qs(urlparse(self.path).query)
            run_id = (qs.get("id") or [""])[0].strip()
            self._json(web_orch.http_run(run_id))
        elif path.startswith("/api/steward/"):
            # Değnekçi (2026-10-19) — `/api/orch/*` ile AYNI ilke: local-only, host-routed DEĞİL.
            result = web_steward.http_get(path, parse_qs(urlparse(self.path).query))
            self._json(result if result is not None else {"error": "not found"}, status=200 if result is not None else 404)
        elif path == "/api/hosts":
            # Settings/Hosts UI için — /api/status'un yalın "hosts" alanından
            # (badge/routing) farklı, base_url/has_token de taşıyan tam liste.
            rows = []
            for h in list_hosts_public():
                cached = web_hosts.get_cached(h["name"])
                rows.append({
                    **h,
                    "ok": cached["ok"] if cached else False,
                    "error": (cached.get("error") if cached else "not polled yet"),
                    "tier": web_hosts.get_tier(h["name"]),  # capability prober'ın son bildiği "rest"|"ws"|"grpc"
                    "build_running": (cached.get("build_running") if cached else None),
                    "build_diff": bool(cached and cached.get("build_running") and build_info.RUNNING
                                       and not str(build_info.RUNNING).startswith(cached["build_running"][:12])
                                       and not cached["build_running"].startswith(str(build_info.RUNNING)[:12])),  # uzak ile yerel çalışan commit farklı (imzalı iletimde iki taraf aynı sürüm olmalı)
                    "fwd": (cached.get("fwd") if cached else None),  # uzak host imzali kimlik iletimi ilani (mode, kids, saat farki)
                    "orphan_watch": (cached.get("orphan_watch") if cached else None),  # uzak host'un sahipsiz kaynak sayıları
                    "disk_clean": (cached.get("disk_clean") if cached else None),  # uzak host'un disk %'si + son temizlik (periodic disk_clean)
                    "probe": host_probe.public_view(h["name"]),  # adres yoklaması (periodic `host_probe`): ms, ort., hata sayısı
                })
            self._json({"ok": True, "hosts": rows})
        elif path == "/api/cli/status":
            qs = parse_qs(urlparse(self.path).query)
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            host = _host_from_qs(qs)
            if host != LOCAL_HOST_NAME:
                result, status = web_hosts.proxy_get(path, host, {"lang": lang})
                self._json(result, status=status)
                return
            self._json({"ok": True, "clis": cli_install.all_cli_status()})
        elif path == "/api/diag/log":
            self._json({"lines": diag_log_tail(30)})
        elif path == "/api/periodic":
            ov = periodic.overview()
            self._json(ov, status=200 if ov["ok"] else 500)     # ayar bozuk: panel boş liste değil hata gösterir
        elif path == "/api/ucli/service-models":
            from .. import ucli_session_opts as _uso
            from ..settings import byok_env_for as _byok
            svc = (parse_qs(urlparse(self.path).query).get("service") or [""])[0]
            env = _uso.services().get(svc, ("", "", ""))[2]
            self._json({"ok": True, "service": svc,
                        "models": _uso.service_models(svc, (_byok("ucli").get(env, "") if env else "").strip())})
        elif path == "/api/ucli/approvals":
            from .. import ucli_approval as _ua
            p = getattr(self, "_cur_principal", None)
            seeall = p is None or getattr(p, "kind", "") == "legacy" or p.has_role("admin")
            self._json({"ok": True, "runs": _ua.list_runs(uid=getattr(p, "uid", ""), all_users=seeall)})
        elif path == "/api/chat-backup":
            from .. import chat_backup as _cb
            self._json({"ok": True, **_cb.status()})
        elif path == "/api/ucli/checks-mode":
            from .. import ucli_checks as _ck
            from ..ucli_client import state_dir_for as _sdf
            _qs = parse_qs(urlparse(self.path).query)
            nm = (_qs.get("name") or [""])[0]
            _host = _host_from_qs(_qs)
            if _host != LOCAL_HOST_NAME:        # uzak hostun kendi oturumu/state-dir'i (TBD#264)
                result, status = web_hosts.proxy_get(path, _host, {"name": nm}, dedup=False)
                self._json(result, status=status)
                return
            inst = inst_mod.get_instance(nm) or {}
            co = (inst.get("cli_opts") or {}).get("ucli_checks") or {}
            if not co:
                self._json({"ok": True, "enabled": False})
            else:
                self._json({"ok": True, "enabled": True, "max": str(co.get("max") or co.get("mode") or "restricted"),
                            **_ck.get_mode(_sdf(str(inst.get("cwd") or "")), nm)})
        elif path == "/api/ucli/checks":
            from .. import ucli_checks as _ck
            _host = _host_from_qs(parse_qs(urlparse(self.path).query))
            if _host != LOCAL_HOST_NAME:        # uzak hostun kendi kayıt dosyası (TBD#264)
                result, status = web_hosts.proxy_get(path, _host, {}, dedup=False)
                self._json(result, status=status)
                return
            data, err = _ck.load_registry()
            self._json({"ok": not err or "kaydı yok" in err, "checks": data.get("check", []), "error": "" if "kaydı yok" in err else err,
                        "templates": _ck.TEMPLATES})
        elif path in ("/api/ucli/metrics", "/api/ucli/metrics/sessions"):
            from .. import ucli_metrics as _um
            _qs = parse_qs(urlparse(self.path).query)
            _host = _host_from_qs(_qs)
            if _host != LOCAL_HOST_NAME:        # uzak hostun kendi metrik DB'si
                _fw = {k: (_qs.get(k) or [""])[0] for k in ("name", "since", "limit") if _qs.get(k)}
                result, status = web_hosts.proxy_get(path, _host, _fw, dedup=False)
                self._json(result, status=status)
                return
            self._json(_um.api_get(path, _qs))
        elif path == "/api/ucli/compare":      # oturum/model bazında maliyet + kaynak tablosu (TODO 30 (d)); salt okuma
            from .. import ucli_compare as _cmp
            _qs = parse_qs(urlparse(self.path).query)
            _host = _host_from_qs(_qs)
            if _host != LOCAL_HOST_NAME:        # uzak hostun kendi günlükleri ve metrik DB'si
                _fw = {k: (_qs.get(k) or [""])[0] for k in ("since",) if _qs.get(k)}
                result, status = web_hosts.proxy_get(path, _host, _fw, dedup=False)
                self._json(result, status=status)
                return
            self._json(_cmp.api_get(path, _qs))
        elif path == "/api/ucli/instructions-check":
            from ..providers.ucli_provider import instructions_check as _ic
            self._json(_ic((parse_qs(urlparse(self.path).query).get("cwd") or [""])[0]))
        elif path == "/api/io/providers":
            self._json(_io_providers_meta())
        elif path == "/api/io/sessions":
            qs = parse_qs(urlparse(self.path).query)
            self._json(_io_sessions(
                provider=(qs.get("provider") or [""])[0],
                cwd=(qs.get("cwd") or [""])[0],
            ))
        elif path == "/api/io/history":
            qs = parse_qs(urlparse(self.path).query)
            self._json(_io_history(
                provider=(qs.get("provider") or [""])[0],
                cwd=(qs.get("cwd") or [""])[0],
                session=(qs.get("session") or [""])[0],
            ))
        elif path == "/api/instances":
            qs = parse_qs(urlparse(self.path).query)
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            host = _host_from_qs(qs)
            if host != LOCAL_HOST_NAME:
                result, status = web_hosts.proxy_get(path, host, {"lang": lang})
                # Uzak host kendi kayıtlarını "local" etiketler; aksiyonlar doğru host'a gitsin.
                for item in result.get("instances") or []:
                    if isinstance(item, dict):
                        item["host"] = host
                self._json(result, status=status)
                return
            self._json(_instances_list())
        elif path == "/api/term/output":
            qs = parse_qs(urlparse(self.path).query)
            name = (qs.get("name") or [""])[0].strip()
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            host = _host_from_qs(qs)
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            # `lite=1`: yalnız görünür satırlar + sunucuda çıkarılmış URL/yol listesi (bkz.
            # `web_term_lite`). Parametresiz çağrı TAM kare döner: ön yüz scrollback'i
            # kaydırınca bu yoldan bir kez çeker, eski istemciler de aynen çalışır.
            lite = (qs.get("lite") or [""])[0] == "1"
            viewport = (qs.get("viewport") or [""])[0] == "1"  # bkz. `_term_output_viewport`
            if host != LOCAL_HOST_NAME:
                # `lite` uzak host'a da gider (host↔host hop küçülür); eski host yok sayarsa
                # `to_lite` yerelde kırpar, `lite:true` gelen kare aynen geçer.
                result, status = web_hosts.proxy_get(path, host, _term_remote_query(name, lang, lite, viewport))
                self._json(web_term_lite.to_lite(result) if lite else result, status=status)
                return
            result = _term_output(name, lang=lang, viewport=viewport)
            self._json(web_term_lite.to_lite(result) if lite else result)
        elif path == "/api/session/graphical":
            qs = parse_qs(urlparse(self.path).query)
            host = _host_from_qs(qs)
            if host != LOCAL_HOST_NAME:
                result, status = web_hosts.proxy_get(path, host, {}, dedup=False)
                self._json(result, status=status)
                return
            self._json(graphical_session.status())
        elif path == "/api/session/facts":
            qs = parse_qs(urlparse(self.path).query)
            names = [n.strip() for n in (qs.get("names") or [""])[0].split(",") if n.strip()]
            host = _host_from_qs(qs)
            if host != LOCAL_HOST_NAME:
                result, status = web_hosts.proxy_get(path, host, {"names": ",".join(names)}, dedup=False)
                self._json(result, status=status)
                return
            self._json(_session_facts(names))
        elif path == "/api/term/history":
            qs = parse_qs(urlparse(self.path).query)
            name = (qs.get("name") or [""])[0].strip()
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            host = _host_from_qs(qs)
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            try:
                start, end = int((qs.get("start") or [""])[0]), int((qs.get("end") or [""])[0])
            except ValueError:
                self._json(_err(lang, "invalid_range"), status=400)
                return
            if host != LOCAL_HOST_NAME:
                result, status = web_hosts.proxy_get(path, host, {"name": name, "lang": lang,
                                                                  "start": str(start), "end": str(end)}, dedup=False)
                self._json(result, status=status)
                return
            self._json(_term_history(name, start, end, lang=lang))
        elif path == "/api/term/chat":
            qs = parse_qs(urlparse(self.path).query)
            name = (qs.get("name") or [""])[0].strip()
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            mode = "full" if (qs.get("mode") or [""])[0] == "full" else "last"
            host = _host_from_qs(qs)
            try:
                since = int((qs.get("since") or ["0"])[0])
            except ValueError:
                since = 0
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            if host != LOCAL_HOST_NAME:
                result, status = web_hosts.proxy_get(
                    path, host, {"name": name, "lang": lang, "mode": mode, "since": str(since)}, dedup=False)   # `since` her çağrıda farklı: dedup önbelleğini şişirmesin
                self._json(result, status=status)
                return
            self._json(_term_chat(name, lang=lang, mode=mode, since=since))
        elif path == "/api/files/list":
            qs = parse_qs(urlparse(self.path).query)
            name = (qs.get("name") or [""])[0].strip()
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            fpath = (qs.get("path") or [""])[0].strip() or None
            host = _host_from_qs(qs)
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            if host != LOCAL_HOST_NAME:
                q = {"name": name, "lang": lang}
                if fpath:
                    q["path"] = fpath
                result, status = web_hosts.proxy_get(path, host, q, dedup=False)    # yola göre benzersiz URL: önbelleği şişirmesin
                self._json(result, status=status)
                return
            self._json(_files_list(name, fpath, lang=lang))
        elif path == "/api/files/read":
            qs = parse_qs(urlparse(self.path).query)
            name = (qs.get("name") or [""])[0].strip()
            lang = "en" if (qs.get("lang") or [""])[0] == "en" else "tr"
            fpath = (qs.get("path") or [""])[0].strip()
            host = _host_from_qs(qs)
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            if not fpath:
                self._json(_err(lang, "path_required"), status=400)
                return
            if host != LOCAL_HOST_NAME:
                result, status = web_hosts.proxy_get(path, host, {"name": name, "lang": lang, "path": fpath}, dedup=False)
                self._json(result, status=status)
                return
            self._json(_files_read(name, fpath, lang=lang))
        elif path == "/api/files/download":
            self._handle_files_download()
        else:
            if not self._serve_static(path):
                self._json({"error": "not found"}, status=404)

    def _question_page(self, form: Optional[Dict[str, Any]]) -> None:
        """`/q/<id>` GET (form=None) / POST (`application/x-www-form-urlencoded`, `answer`). HTML, önbelleksiz."""
        parsed = urlparse(self.path)
        qid = parsed.path[len("/q/"):].strip("/")
        qs = parse_qs(parsed.query)
        key = (qs.get("k") or [""])[0]
        sid = (qs.get("s") or [""])[0]    # çoklu değnekçi: soru o kimliğin deposunda aranır (yoksa tüm kimliklerde)
        from .. import authz
        if authz.has_authenticator():
            pr = self._principal()
            check = (lambda project, qsid: authz.check(pr, "steward.answer", authz.Resource(kind="project", name=project, steward=qsid))) \
                if pr is not None else None
            status, html_text = web_steward.http_question_page(qid, key, False, form, sid, access_check=check)
        else:
            status, html_text = web_steward.http_question_page(qid, key, self._authorized(), form, sid)
        body = html_text.encode("utf-8")
        try:
            self.send_response(status)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError, OSError) as e:
            diag_log("response_write_failed", path=parsed.path, error=str(e))

    @contextlib.contextmanager
    def _body_timeout_ctx(self):
        """POST gövde okuması için soket zaman aşımı (kimlik doğrulama öncesi thread tüketimi / yavaş gövde); önceki değer geri konur."""
        try:
            old = self.connection.gettimeout()
            self.connection.settimeout(self.BODY_READ_TIMEOUT)
        except Exception:
            yield
            return
        try:
            yield
        finally:
            try:
                self.connection.settimeout(old)
            except Exception:
                pass

    _PEEK_BODY_MAX = 4 * 1024 * 1024      # imzalı kimlik iletimi gövde bağlama sınırı (daha büyük gövde "stream" imzalanır)

    def _peek_body(self) -> Optional[bytes]:
        """Authenticator'ın istediği gövde (yalnız geçerli imzadan SONRA çağrılır): okunur ve `_read_body` aynı isteğe aynen verir.
        İsteğin gövdesi yok/okunamaz/çok büyükse None. Önbellek istek satırı nesnesine bağlı (keep-alive'da önceki isteğin gövdesi sızmaz)."""
        c = getattr(self, "_body_cache", None)
        if c is not None and c[0] is self.raw_requestline:
            return c[1]
        try:
            n = int(self.headers.get("Content-Length") or 0)
        except ValueError:
            return None
        if n < 0 or n > self._PEEK_BODY_MAX:
            return None
        data = self._read_body_raw(n) if n else b""
        self._body_cache = (self.raw_requestline, data)
        return data

    def _read_body(self, length: int) -> bytes:
        c = getattr(self, "_body_cache", None)
        if c is not None and c[0] is self.raw_requestline and len(c[1]) == length:
            self._body_cache = None
            return c[1]
        return self._read_body_raw(length)

    def _read_body_raw(self, length: int) -> bytes:
        """`length` bayt gövde; zaman aşımı/kopma/eksik gövde `_BodyTimeout` (do_POST 408 + bağlantı kapatma)."""
        with self._body_timeout_ctx():
            try:
                data = self.rfile.read(length)
            except (socket.timeout, TimeoutError, OSError) as e:
                raise _BodyTimeout(str(e)) from e
        if len(data) < length:
            raise _BodyTimeout("short body")
        if getattr(self, "_body_pending", 0) > 0:
            self._body_pending = max(0, self._body_pending - len(data))
        return data

    def do_POST(self):
        from .. import authz as _az
        try:
            self._do_post_inner()
        except _az.SpawnRefused as e:
            self._spawn_refused(e)
        except LockError as e:
            self._lock_busy("post_lock_busy", e)
        except KeyError as e:       # gövde alanları `.get` ile okunur: KeyError istemcinin değil sunucunun hatası (W7)
            self._internal_error("post_internal_error", e)
        except (TypeError, ValueError, AttributeError) as e:
            # review R-13: tip doğrulaması olmayan gövde alanı yakalanmamış istisnayla bağlantıyı düşürmesin
            diag_log("post_bad_body", path=urlparse(self.path).path, error=f"{type(e).__name__}: {e}"[:200])
            self.close_connection = True
            try:
                self._json({"ok": False, "error": "bad request body"}, status=400)
            except Exception:
                pass
        except _BodyTimeout:
            self.close_connection = True
            try:
                self._json({"ok": False, "error": "request body timeout"}, status=408)
            except Exception:
                pass
        finally:
            _az.bind_principal(None)

    def _do_post_inner(self):
        path = urlparse(self.path).path
        if path.startswith("/q/"):
            try:
                length = int(self.headers.get("Content-Length", 0) or 0)
            except ValueError:
                length = -1
            if length < 0 or length > web_steward.MAX_FORM_BYTES:
                self.close_connection = True      # gövde okunmadı: keep-alive'da artık bayt sonraki isteğin başı sanılır (review R-1)
                self._json({"ok": False, "error": "invalid or oversized form"}, status=400)
                return
            raw = self._read_body(length) if length else b""
            form = {k: v[0] for k, v in parse_qs(raw.decode("utf-8", "replace"), keep_blank_values=True).items()}
            self._question_page(form)
            return
        if path.startswith("/api/_internal/"):
            # Rust ön kapının iç uçları: kimlik YOK, yalnız loopback + ön kapı gizlisi (`front.secret`); aksi 404 (uç varlığı sızmaz)
            peer = str(self.client_address[0]) if getattr(self, "client_address", None) else ""
            if not front_mod.trusted_front(peer, self.headers):
                self._json({"error": "not found"}, status=404)
                return
            try:
                length = int(self.headers.get("Content-Length", 0) or 0)
            except ValueError:
                length = -1
            if length < 0 or length > 65536:
                self.close_connection = True
                self._json({"ok": False, "error": "invalid or oversized body"}, status=400)
                return
            try:
                body = json.loads(self._read_body(length).decode("utf-8") or "{}") if length else {}
            except ValueError:
                body = None
            if not isinstance(body, dict):
                self._json({"ok": False, "error": "bad json"}, status=400)
                return
            if path == "/api/_internal/authz":
                self._json(front_mod.internal_authz(body, self.token))
            elif path == "/api/_internal/ws-ticket/consume":
                self._json(front_mod.ws_ticket_consume(body))
            else:
                self._json({"error": "not found"}, status=404)
            return
        _route = extensions.match_route("POST", path)
        if _route is not None:
            self._ext_dispatch("POST", _route)
            return
        from .. import authz as _az
        agents_caller = self._agents_caller() if path.startswith("/api/agents/") else None
        # Ajan token'ı (Bearer, üst oturuma bağlı) çok kullanıcı kipinde de geçerlidir: `_principal()` yalnız çerezli insanı çözer,
        # eskiden geçerli ajan token'ı da burada 401 alıyordu (GET kolu `_agents_caller`ı zaten kullanıyordu).
        agent_call = agents_caller is not None and agents_caller[0] == "agent"
        if _az.has_authenticator():
            if self._principal() is None and not agent_call:
                if path.startswith("/api/agents/"):
                    self._json({"ok": False, "error": "missing or invalid token"}, status=401)
                else:
                    self._unauthorized()
                return
        elif agents_caller is None and not self._authorized():
            if path.startswith("/api/agents/"):
                self._json({"ok": False, "error": "missing or invalid token"}, status=401)
            else:
                self._unauthorized()
            return
        else:
            self._cur_principal = _az.LEGACY
        # K2 kapısı POST'ta TEK kez, kaynağın (oturum/host/değnekçi) bilindiği yerde çalışır: gövde okunmadan çağrılırsa kaynak
        # `global` görünür ve kullanıcının kendi oturumuna yazması bile reddedilirdi. Gövdeyi kendisi okuyan uçlar burada (sorgu
        # tabanlı kaynak), `/api/files/ticket` kendi içinde, geri kalan her şey gövde ayrıştırıldıktan sonra kapıdan geçer.
        if path in ("/api/ws-ticket", "/api/files/upload", "/api/labels", "/api/periodic") and not self._gate("POST", path):
            return
        if path == "/api/ws-ticket":
            self._json({"ok": True, "ticket": ws_ticket.issue(principal=getattr(self, "_cur_principal", None) if _az.has_authenticator() else None),
                        "ttl": int(ws_ticket.TTL_SECONDS)})
            return
        if path == "/api/files/ticket":
            self._files_ticket()
            return
        if path == "/api/files/upload":
            # `_handle_files_download`'ın (do_GET'te) AYNI istisnası: gövde
            # JSON değil ham dosya baytları, aşağıdaki genel allowlist +
            # `self.rfile.read(length)` + `json.loads(...)` zincirine HİÇ
            # girmemeli (hem yanlış-negatif JSON-parse hatası verir hem de
            # streaming'in tüm amacını — dosyayı tek seferde belleğe almamak
            # — baştan geçersiz kılardı).
            self._handle_files_upload()
            return
        if path == "/api/labels":
            # Proje etiketleri: YALNIZ insan (ajan token'ı 403), YEREL depo (`HOST_ROUTED_PATHS`'a EKLENMEZ: `host` alanı yok sayılır).
            if agents_caller is not None:
                self._json({"ok": False, "error": "forbidden"}, status=403)
                return
            try:
                length = int(self.headers.get("Content-Length", 0) or 0)
                if length > MAX_JSON_BODY_BYTES or length < 0:
                    self.close_connection = True    # gövde okunmadan bırakılırsa keep-alive akışı bozulur: bağlantıyı kapat
                    self._json({"ok": False, "error": "payload too large"}, status=413)
                    return
                data = json.loads(self._read_body(length).decode("utf-8")) if length > 0 else {}
            except (ValueError, UnicodeDecodeError):
                self._json({"ok": False, "error": "invalid JSON"}, status=400)
                return
            res = labels_mod.api_action(data if isinstance(data, dict) else {})
            if res.get("ok"):
                web_ws.notify_status_changed()
            self._json(res, status=200 if res.get("ok") else 400)
            return
        if path == "/api/periodic":
            if agents_caller is not None:
                self._json({"ok": False, "error": "forbidden"}, status=403)
                return
            try:
                length = int(self.headers.get("Content-Length", 0) or 0)
                if length > MAX_JSON_BODY_BYTES or length < 0:
                    self.close_connection = True    # gövde okunmadan bırakılırsa keep-alive akışı bozulur: bağlantıyı kapat
                    self._json({"ok": False, "error": "payload too large"}, status=413)
                    return
                data = json.loads(self._read_body(length).decode("utf-8")) if length > 0 else {}
            except (ValueError, UnicodeDecodeError):
                self._json({"ok": False, "error": "invalid JSON"}, status=400)
                return
            res = periodic.api_action(data if isinstance(data, dict) else {})
            self._json(res, status=200 if res.get("ok") else 400)
            return
        if not path.startswith("/api/steward/") and path not in ("/api/start", "/api/stop", "/api/retire", "/api/reactivate",
                         "/api/new-chat", "/api/layout", "/api/register", "/api/edit", "/api/close",
                         "/api/handover", "/api/compact", "/api/adopt", "/api/term/input", "/api/term/key",
                         "/api/term/raw", "/api/term/resize", "/api/term/set-mode",
                         "/api/term/open-window", "/api/term/mirror-window", "/api/settings", "/api/settings/byok", "/api/usage", "/api/context", "/api/live-model",
                         "/api/live-effort", "/api/session/activate", "/api/session/lock", "/api/session/unlock",
                         "/api/diag/spawn-test", "/api/diag/restart-gt", "/api/diag/ask", "/api/io/ask",
                         "/api/desktop/start", "/api/desktop/stop", "/api/files/validate",
                         "/api/files/delete", "/api/files/rename", "/api/files/mkdir", "/api/files/write",
                         "/api/vscode/open", "/api/hosts", "/api/hosts/remove", "/api/hosts/test",
                         "/api/orch/start", "/api/orch/cancel", "/api/orch/draft", "/api/orch/result",
                         "/api/snapshot/save", "/api/snapshot/resume", "/api/snapshot/list", "/api/instances/forget",
                         "/api/cli/install",
                         "/api/ucli/ask", "/api/ucli/approvals", "/api/ucli/checks", "/api/ucli/checks-mode", "/api/chat-backup",
                         "/api/agents/start", "/api/agents/send", "/api/agents/stop",
                         "/v1/chat/completions"):
            self._json({"error": "not found"}, status=404)
            return
        try:
            length = int(self.headers.get("Content-Length", 0) or 0)
        except ValueError:
            length = -1
        if length < 0 or length > MAX_JSON_BODY_BYTES:
            self.close_connection = True          # gövde okunmadı (review R-1): bağlantıyı kapat, yoksa gövde sonraki istek diye ayrıştırılır
            if path.startswith("/v1/"):
                self._json(_v1_error("missing/invalid/oversized Content-Length"), status=400)
                return
            # lang bilinemiyor (body hiç okunmadı) — iki dilde birden göster,
            # üstteki JSONDecodeError dalıyla AYNI gerekçe/desen.
            self._json({"ok": False, "error": "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body"}, status=400)
            return
        raw = self._read_body(length) if length else b"{}"
        try:
            data = json.loads(raw or b"{}")
        except ValueError:      # JSONDecodeError + UnicodeDecodeError (bozuk UTF-8 gövde 500 olmasın)
            if path.startswith("/v1/"):
                # OpenAI-uyumlu katman native `ok:False` şeklini KULLANMAZ —
                # istemciler `error.message`'a bakar (bkz. `_v1_error`).
                self._json(_v1_error("request body is not valid JSON"), status=400)
                return
            # lang bilinemiyor (body hiç parse edilemedi) — iki dilde birden göster
            self._json({"ok": False, "error": "geçersiz JSON / invalid JSON"}, status=400)
            return
        if not isinstance(data, dict):      # `[]`/`null`/sayı: aşağıdaki data.get(...) AttributeError -> 500 olurdu
            if path.startswith("/v1/"):
                self._json(_v1_error("request body must be a JSON object"), status=400)
            else:
                self._json({"ok": False, "error": "JSON gövde bir nesne olmalı / JSON body must be an object"}, status=400)
            return
        self._cur_data = data
        # K2: ajan token'lı çağrıda principal yok; yetki üst oturum kapsamıyla `web_agents`'ta (yalnız kendi çocukları) uygulanır.
        if not (agent_call and path.startswith("/api/agents/")) and not self._gate("POST", path, data):
            return
        # OpenAI-uyumlu katman (TOBEDECIDED #21) — host-routing bloğundan ÖNCE ve
        # ondan BAĞIMSIZ: `/v1/*` BİLEREK sadece YEREL session'lara bakar
        # (`web_hosts.HOST_ROUTED_PATHS`'a eklenmedi). Uzak-host desteği doğal bir
        # devam adımı, v1'de yapılmadı. `lang` alanı da yok — bu yüzeyin hataları
        # `_v1_error` üzerinden İngilizce (bkz. `_v1_chat_completion`).
        if path == "/v1/chat/completions":
            result, status = _v1_chat_completion(data)
            # liste = `_v1_stream_chunks`'ın SSE chunk dizisi (stream:true başarı
            # yolu); dict = tek JSON gövde (stream:false VEYA her hata yolu —
            # `_v1_error` her zaman dict döner, akış hiç başlamadan biten bir
            # istek OpenAI'de de düz JSON hata alır).
            if isinstance(result, list):
                self._sse_chunks(result, status=status)
            else:
                self._json(result, status=status)
            return

        # TOBEDECIDED#15 Phase 1 — `/v1/*` ile AYNI ilke: host-routing
        # bloğundan ÖNCE ve ondan BAĞIMSIZ, BİLEREK sadece YEREL session'lara
        # bakar (`web_hosts.HOST_ROUTED_PATHS`'a eklenmedi — uzak-host desteği
        # TOBEDECIDED#20, burada yapılmadı). Henüz TR/EN yerelleştirilmedi
        # (tüketen bir frontend yok, backend-only geçiş).
        # ucli alt ajanları (2026-11-04): `/v1/*` ile AYNI ilke — host-routing'den ÖNCE/bağımsız, BİLEREK yalnız YEREL
        # (`web_hosts.HOST_ROUTED_PATHS`'a EKLENMEZ). Kimlik `_agents_caller`: panel token'ı (insan) ya da ajan token'ı.
        if path.startswith("/api/agents/"):
            reply = web_agents.handle_post(path, data, agents_caller, _AGENT_OPS)
            self._agents_reply(reply)
            if reply[0].get("ok"):
                web_ws.notify_status_changed()      # filoya çocuk oturum eklendi/çıkarıldı
            return

        if path == "/api/orch/start":
            self._json_notify(web_orch.http_start(data))
            return
        if path == "/api/orch/cancel":
            self._json_notify(web_orch.http_cancel(data))
            return
        if path == "/api/orch/draft":
            self._json_notify(web_orch.http_draft(data))
            return
        if path == "/api/orch/result":
            # Phase 3 (MCP `cops_result_push`) — `/api/orch/*`'in geri kalanıyla
            # AYNI ilke: host-routing'den ÖNCE/bağımsız, sadece yerel run'lara
            # bakar. `_json_notify` DEĞİL düz `_json`: bu bir katılımcının
            # (insan değil) arka-plan bildirimi, WS'e ayrı bir "notify" gerekmiyor
            # — `_run_turn` zaten tur bitince normal `_save_progress` yoluyla
            # `notify_status_changed()`'i tetikleyecek.
            self._json(web_orch.http_result(data))
            return

        if path.startswith("/api/steward/"):
            # Değnekçi (2026-10-19) — `/api/orch/*` ile AYNI ilke: host-routing'den ÖNCE/bağımsız,
            # sadece yerel filo. Mutasyonların çoğu fleet'i değiştirir → `_json_notify`.
            result = web_steward.http_post(path, data, parse_qs(urlparse(self.path).query))
            if result is None:
                self._json({"error": "not found"}, status=404)
            else:
                self._json_notify(result)
            return

        lang = "en" if data.get("lang") == "en" else "tr"

        # Panel "devir + kapat" (BulkBar `stop`, açık `ho:true` alanı): arka plan işi, hemen {ok,pending}. Alan yoksa (OptionsRow
        # restart/reset, window_actions, cops kill, dış çağıranlar) /api/stop ESKİ davranışla aşağıda çalışır.
        # Açık `ho:true` ASLA sessizce yok sayılmaz (canlı hata: `exact:true` ile gelen istek devirsiz düz durdurmaya düştü, danisppr
        # devirsiz kapandı): `exact` devri engellemez (YEREL oturumda yalnız tam ad eşleşir), `force` ile birlikte çelişkidir -> 400.
        if path == "/api/stop" and data.get("ho") is True:
            if data.get("force") is True:
                self._json({"ok": False, "error": "ho:true and force:true contradict each other (handover vs. close without handover)",
                            "code": "ho_force_conflict"}, status=400)
                return
            ho_host = _host_from_body(data)
            self._json(_ho_stop_begin(ho_host, str(data.get("name") or "").strip(), lang, exact=data.get("exact") is True,
                                      principal=getattr(self, "_cur_principal", None)))
            return

        # Host-routing: 13 session-scoped route (bkz. web_hosts.HOST_ROUTED_PATHS) için
        # body'de host!=local varsa isteği o host'a proxy'le, aşağıdaki mevcut dispatch
        # zincirine HİÇ girme. host alanı yoksa/eskiyse (host==local) davranış birebir
        # aşağıdaki gibi devam eder — bu blok SADECE ek bir erken-çıkış, mevcut hiçbir
        # dal DEĞİŞMEDİ.
        if path in web_hosts.HOST_ROUTED_PATHS:
            host = _host_from_body(data)
            if host != LOCAL_HOST_NAME:
                result, proxy_status = web_hosts.proxy_term_action(path, host, data)
                self._json_notify(result, status=proxy_status)
                return

        if path == "/api/diag/spawn-test":
            self._json(_diag_spawn_test(lang=lang))
            return

        if path == "/api/diag/restart-gt":
            self._json_notify(_diag_restart_gt(lang=lang))
            return

        if path == "/api/desktop/start":
            self._json_notify(remote_desktop.start())
            return

        if path == "/api/desktop/stop":
            self._json_notify(remote_desktop.stop())
            return

        if path == "/api/files/validate":
            name = (data.get("name") or "").strip()
            paths = data.get("paths") or []
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_files_validate(name, paths, lang=lang))
            return

        if path == "/api/files/delete":
            name = (data.get("name") or "").strip()
            fpath = (data.get("path") or "").strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            if not fpath:
                self._json(_err(lang, "path_required"), status=400)
                return
            result, status = _files_delete(name, fpath, lang=lang)
            self._json(result, status=status)
            return

        if path == "/api/files/rename":
            name = (data.get("name") or "").strip()
            fpath = (data.get("path") or "").strip()
            new_name = (data.get("new_name") or "").strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            if not fpath:
                self._json(_err(lang, "path_required"), status=400)
                return
            if not new_name:
                self._json(_err(lang, "new_name_required"), status=400)
                return
            result, status = _files_rename(name, fpath, new_name, lang=lang)
            self._json(result, status=status)
            return

        if path == "/api/files/mkdir":
            name = (data.get("name") or "").strip()
            dir_path = (data.get("path") or "").strip() or None
            folder_name = (data.get("folder_name") or "").strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            if not folder_name:
                self._json(_err(lang, "folder_name_required"), status=400)
                return
            result, status = _files_mkdir(name, dir_path, folder_name, lang=lang)
            self._json(result, status=status)
            return

        if path == "/api/files/write":
            name = (data.get("name") or "").strip()
            fpath = (data.get("path") or "").strip()
            content = data.get("content")
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            if not fpath:
                self._json(_err(lang, "path_required"), status=400)
                return
            if not isinstance(content, str):
                self._json(_err(lang, "content_required"), status=400)
                return
            result, status = _files_write(name, fpath, content, lang=lang, create=data.get("create") is True)
            self._json(result, status=status)
            return

        if path == "/api/vscode/open":
            name = (data.get("name") or "").strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_vscode_open(name, data.get("path") or None, lang=lang))
            return

        if path == "/api/diag/ask":
            self._json(_diag_ask(
                cli=str(data.get("cli", "")),
                extra_question=str(data.get("extra_question", "")),
                lang=lang,
            ))
            return

        if path == "/api/io/ask":
            fields = data.get("fields") or {}
            self._json(_io_ask(
                provider=str(data.get("provider", "")),
                cwd=str(data.get("cwd", "")),
                session=str(data.get("session", "")),
                prompt=str(data.get("prompt", "")),
                fields=fields if isinstance(fields, dict) else {},
            ))
            return

        if path == "/api/layout":
            groups = data.get("groups", [])
            if not isinstance(groups, list):
                groups = [str(groups)]
            self._json(_run_layout(
                pin=str(data.get("pin", "")),
                groups=[str(g) for g in groups],
                claude_only=bool(data.get("claude_only", True)),
                dry_run=bool(data.get("dry_run", False)),
                lang=lang,
            ))
            return

        if path == "/api/settings":
            patch = {k: v for k, v in data.items() if k != "lang"}
            self._json_notify(_save_settings(patch, lang=lang))
            return

        if path == "/api/settings/byok":
            res = _settings_byok(data)
            (self._json_notify if "value" in data else self._json)(res)
            return

        if path == "/api/usage":
            # İsim GEREKMEZ — hesap-seviyesinde, provider başına ilk uygun
            # çalışan session'ı kendisi bulur (bkz. `_usage_all()`'ın docstring'i).
            # `host` != local ise istek yukarıdaki host-routing bloğunda o hosta gider (tek host, toplam yok).
            view = usage_cached_view() if data.get("cached") is True else usage_refresh(source="panel")
            self._json(_usage_localized(view, lang))
            return

        if path == "/api/context":
            # `/api/usage`'ın aksine İSİM GEREKİR — bu, Terminal penceresi
            # açık olan O TEK session'ın kendi context'i (bkz. `_context()`'in
            # docstring'i). Fleet state'i DEĞİŞTİRMEDİĞİ için (compact/start/
            # stop gibi) `_json_notify` DEĞİL, `/api/usage` ile aynı düz `_json`.
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_context(name, lang=lang))
            return

        if path == "/api/live-model":
            # `/api/context`'in AYNI deseni: isim gerekir, fleet state'i
            # değiştirmez → düz `_json`, `_json_notify` değil.
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_live_model(name, lang=lang))
            return

        if path in ("/api/session/lock", "/api/session/unlock"):
            self._session_lock(path.rsplit("/", 1)[1], data)
            return

        if path == "/api/session/activate":
            # Kendi grafik oturumumuzu öne al (`graphical_session.activate`): oturum YALNIZ whoami'den, istemci girdisi argv'de
            # YOK, kilit AÇILMAZ, başka kullanıcı aktifse `confirm:true` ister. `host` alanı HOST_ROUTED_PATHS ile uzağa yönlenir.
            res = graphical_session.activate(confirm=bool(data.get("confirm")))
            diag_log("session_activate", ok=res.get("ok"), already=res.get("already"), need_confirm=res.get("need_confirm"),
                     active_user=res.get("active_user"), confirm=bool(data.get("confirm")))
            self._json(res)
            return

        if path == "/api/live-effort":
            # `/api/live-model`'in AYNI deseni.
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_live_effort(name, lang=lang))
            return

        if path == "/api/hosts":
            self._json_notify(save_host(
                name=str(data.get("name", "")),
                base_url=str(data.get("base_url", "")),
                token=str(data.get("token", "")),
                grpc_url=str(data.get("grpc_url", "")),
                extra_urls=str(data.get("extra_urls", "")),
                lang=lang,
            ))
            return

        if path == "/api/hosts/remove":
            self._json_notify(remove_host(str(data.get("name", "")), lang=lang))
            return

        if path == "/api/cli/install":
            # Senkron -- npm install tipik olarak birkaç saniye sürer, 300sn'lik
            # üst sınır sadece kopuk bir ağ/npm registry sorununa karşı güvenlik
            # supabı (cli_install.py). Ayrı bir arka-plan job/polling sistemi
            # BİLEREK eklenmedi -- bu boyuttaki bir aksiyon için erken bir
            # karmaşıklık olurdu.
            self._json_notify(cli_install.install_cli(str(data.get("cli", "")), lang=lang))
            return

        if path == "/api/hosts/test":
            # Arka plan poller'ının 3sn'lik turunu (ya da yeni eklenmiş bir
            # host için hiç poll edilmemiş olmayı) beklemeden HEMEN test eder
            # — Hosts UI'ının "şimdi test et" düğmesi + host ekleme akışının
            # ardından çağrılır. `ThreadingHTTPServer` sayesinde bu isteğin
            # kendi thread'inde (ağ timeout'u kadar, STATUS_TIMEOUT_SECONDS)
            # bloklanması diğer istekleri/arka plan poller'ı ETKİLEMEZ.
            name = str(data.get("name", ""))
            result = web_hosts.test_now(name)
            if result is None:
                self._json(_err(lang, "unknown_host", name=name), status=400)
                return
            # `ok` burada "istek başarıyla çalıştı mı" demek, "host şu an
            # erişilebilir mi" DEĞİL (o `host_ok`) — `fetch_remote_status` hiç
            # raise ETMEDİĞİ için test HER ZAMAN "başarıyla çalışır", host'un
            # o an offline çıkması bunu başarısız bir istek yapmaz. Bu ayrım
            # önemli çünkü `_json_notify` broadcaster'ı SADECE `ok:true`
            # dönünce uyandırıyor — host online→offline geçişini de diğer
            # sekmelere anında itmek istiyoruz, sadece offline→online'ı değil.
            self._json_notify({
                "ok": True, "host_ok": result["ok"], "error": result.get("error"),
                "tier": result.get("tier"),  # test_now()'un hysteresis-BYPASS eden taze probe'u
            })
            return

        if path == "/api/snapshot/save":
            self._json_notify(_snapshot_save(lang=lang))
            return

        if path == "/api/snapshot/list":
            self._json(_snapshot_list())
            return

        if path == "/api/ucli/approvals":
            # {run_key, id, decision, edited_arguments?, note?}: cevabı yazar, sürdürmeyi ARKA PLANDA başlatır (docs/ucli-approval-design.md)
            from .. import ucli_approval as _ua
            from .. import ucli_client as _uc
            rk = str(data.get("run_key") or "")
            rec = _ua.get(rk)
            if rec is None or rec.get("state") != "suspended":
                self._json({"ok": False, "error": "run is not suspended"}, status=409)
                return
            aid = str(data.get("id") or "")
            ok, err = _ua.answer(rk, aid, str(data.get("decision") or ""), data.get("edited_arguments"), str(data.get("note") or ""))
            if not ok:
                self._json({"ok": False, "error": err}, status=409 if "pending" in err or "expired" in err else 400)
                return
            threading.Thread(target=_uc.ucli_resume_approval, args=(rk, aid), daemon=True, name=f"ucli-resume-{rk}").start()
            self._json({"ok": True, "state": "resuming"})
            return

        if path == "/api/chat-backup":
            from .. import chat_backup as _cb
            act = str(data.get("action") or "")
            res = _cb.install() if act == "install" else _cb.run_now() if act == "run" else {"ok": False, "error": "action install|run"}
            self._json(res)     # 200 + ok:false (arayüz manual_command'ı gösterir)
            return

        if path == "/api/ucli/checks":
            # {check:[...]} kaydı değiştirir; {delete: ad} bir kontrolü siler (admin.config; biçim ön denetimi, 0600 atomik yazım)
            from .. import ucli_checks as _ck
            from ..ucli_client import resolve_binary as _rb
            try:
                _bin = _rb()
            except Exception:
                _bin = ""
            _warn: List[str] = []       # kayıt ucli doğrulaması koşmadan yazıldıysa neden
            if data.get("delete"):
                ok, err = _ck.delete_check(str(data["delete"]), binary=_bin, warn=_warn)
            else:
                ok, err = _ck.replace_checks(data.get("check"), binary=_bin, warn=_warn)
            res = {"ok": ok, "error": err}
            if ok:
                res.update(validated=not _warn, warning="; ".join(_warn))
            self._json(res, status=200 if ok else 400)
            return

        if path == "/api/ucli/checks-mode":
            # {name, mode, confirm?}: çalışan oturumun mod dosyasını yazar (daraltma onaysız, genişletme confirm, tavan 409)
            from .. import ucli_checks as _ck
            from ..ucli_client import state_dir_for as _sdf
            inst = inst_mod.get_instance(str(data.get("name") or "")) or {}
            co = (inst.get("cli_opts") or {}).get("ucli_checks") or {}
            if not inst or not co:
                self._json({"ok": False, "error": "oturum kontrollerle açılmadı (ucli_checks yok)"}, status=409)
                return
            p = getattr(self, "_cur_principal", None)
            code, res = _ck.set_mode(_sdf(str(inst.get("cwd") or "")), str(data["name"]), str(data.get("mode") or ""),
                                     str(co.get("max") or co.get("mode") or "restricted"), confirm=bool(data.get("confirm")),
                                     user=str(getattr(p, "uid", "") or "panel"),
                                     ip=self._client_ip())
            self._json(res, status=code)
            return

        if path == "/api/ucli/ask":
            # {name}: bekleyen soru; {name, id, text}: cevapla. Oturum çalışma kökü dışındaki dosya kanalı (ucli_ask.py).
            from .. import ucli_ask
            nm = str(data.get("name", ""))
            try:
                if "id" not in data:
                    self._json({"ok": True, "question": ucli_ask.pending(nm)})
                else:
                    ok, err = ucli_ask.answer(nm, int(data.get("id")), str(data.get("text", "")))
                    self._json({"ok": ok, **({} if ok else {"error": err})}, status=200 if ok else 409)
            except (ValueError, TypeError):
                self._json({"ok": False, "error": "invalid name or id"}, status=400)
            return

        if path == "/api/snapshot/resume":
            saved_at = data.get("saved_at")
            try:
                saved_at = float(saved_at) if saved_at is not None else None
            except (TypeError, ValueError):     # review R-8: sayısal olmayan saved_at bağlantıyı düşürüyordu
                self._json({"ok": False, "error": "saved_at must be a number"}, status=400)
                return
            self._json_notify(_snapshot_resume(
                saved_at=saved_at,
                hidden=bool(data.get("hidden", False)), lang=lang, port=self.server.server_address[1]))
            return

        if path == "/api/new-chat":
            base = str(data.get("base", "")).strip()
            if not base:
                self._json(_err(lang, "base_required"), status=400)
                return
            self._json_notify(_new_chat(
                base,
                model=str(data.get("model", "")),
                permission_mode=str(data.get("permission_mode", "")),
                effort=str(data.get("effort", "")),
                cli=str(data.get("cli", "")),
                lang=lang,
                cli_opts=data.get("cli_opts") if isinstance(data.get("cli_opts"), dict) else None,
            ))
            return

        if path == "/api/register":
            self._json_notify(_register_project(
                name=str(data.get("name", "")),
                cwd=str(data.get("cwd", "")),
                model=str(data.get("model", "")),
                cli=str(data.get("cli", "")),
                lang=lang,
            ))
            return

        if path == "/api/edit":
            self._json_notify(_edit_project(
                name=str(data.get("name", "")),
                new_name=str(data.get("new_name", "")),
                new_cwd=str(data.get("new_cwd", "")),
                new_model=str(data.get("new_model", "")),
                new_cli=str(data.get("new_cli", "")),
                lang=lang,
            ))
            return

        if path == "/api/adopt":
            old_name = str(data.get("name", "")).strip()
            if not old_name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json_notify(_adopt(
                old_name,
                new_name=str(data.get("new_name", "")),
                model=str(data.get("model", "")),
                permission_mode=str(data.get("permission_mode", "")),
                effort=str(data.get("effort", "")),
                lang=lang,
                cli_opts=data.get("cli_opts") if isinstance(data.get("cli_opts"), dict) else None,
            ))
            return

        if path in ("/api/term/input", "/api/term/key", "/api/term/raw"):
            _iid = term_dedup.valid_id(data.get("input_id"))
            _nm = str(data.get("name", "")).strip()
            if _iid and _nm and not term_dedup.claim(path, _nm, _iid):
                self._json({"ok": True, "dup": True})      # yeniden teslim: ilk istek zaten yazdı, çift yazma yok
                return

        if path == "/api/term/input":
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(self._term_dedup_result(path, data, _term_input(name, text=str(data.get("text", "")), lang=lang, exact=data.get("exact") is True,
                                                                   auto=data.get("auto") is True)))
            return

        if path == "/api/term/key":
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(self._term_dedup_result(path, data, _term_key(name, key=str(data.get("key", "")), lang=lang)))
            return

        if path == "/api/term/resize":
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_term_resize(name, data.get("cols"), data.get("rows"), release=bool(data.get("release")), lang=lang))
            return

        if path == "/api/term/raw":
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(self._term_dedup_result(path, data, _term_raw(name, data=str(data.get("data", "")), lang=lang)))
            return

        if path == "/api/term/set-mode":
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_term_set_mode(name, target_mode=str(data.get("mode", "")), lang=lang))
            return

        if path == "/api/term/open-window":
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json_notify(_open_window(name, lang=lang, force=bool(data.get("force", False))))
            return

        if path == "/api/term/mirror-window":
            # YEREL-only (HOST_ROUTED_PATHS'ta YOK, bkz. `_open_mirror_window`): `host` session'ın host'u.
            # Filo durumu değişmiyor, bu yüzden `_json_notify` (WS bildirimi) değil düz `_json`.
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json(_open_mirror_window(name, str(data.get("host", "")).strip(), self.server.server_address[1],
                                           lang=lang, force=bool(data.get("force", False))))
            return

        if path == "/api/instances/forget":
            name = str(data.get("name", "")).strip()
            if not name:
                self._json(_err(lang, "name_required"), status=400)
                return
            self._json_notify(_instance_forget(name, lang=lang))
            return

        name = str(data.get("name", "")).strip()
        if not name:
            self._json(_err(lang, "name_required"), status=400)
            return
        if path == "/api/start":
            result = _start(
                name,
                model=str(data.get("model", "")),
                permission_mode=str(data.get("permission_mode", "")),
                effort=str(data.get("effort", "")),
                fresh=bool(data.get("fresh", False)),
                cli=str(data.get("cli", "")),
                lang=lang,
                cli_opts=data.get("cli_opts") if isinstance(data.get("cli_opts"), dict) else None,
            )
        elif path == "/api/stop":
            # ho kuralı (sahip 2026-11-05): kayıtlı proje oturumu önce devirle kapanır; `force` true ya da uzak `exact` çağrısı ho'suz
            result = None
            if data.get("force") is not True and data.get("exact") is not True:
                result = web_steward.human_stop_with_ho(name)
            if result is None:
                result = _stop(name, lang=lang, exact=data.get("exact") is True)
        elif path == "/api/retire":
            result = _retire(name, lang=lang)
        elif path == "/api/close":
            result = _close_project(name, lang=lang)
        elif path == "/api/handover":
            result = _handover(name, lang=lang, exact=data.get("exact") is True)
        elif path == "/api/compact":
            result = _compact(name, lang=lang)
        else:
            result = _reactivate_and_start(name, lang=lang)
        self._json_notify(result)


_FAULTLOG_PATH = os.path.join(CLAUDEOPS_DIR, "faulthandler.log")
_faultlog_fh = None  # faulthandler.enable(file=...) süreç ömrü boyunca açık kalmalı — GC'ye kurban gitmesin diye modül-seviyesinde referans


def _enable_faulthandler() -> None:
    """TODO.md 2026-09-30: "restart fresh" servisi bazen HİÇBİR Python traceback'i
    BASMADAN çökertiyor (journalctl'de sadece systemd'nin "Scheduled restart job"ı
    var — OOM değil, systemd-oomd de değil, manuel restart da değil, ikisi de
    2026-09-30'da canlı loglarla TEK TEK elenip doğrulandı). Kalan en olası açıklama
    bir SİNYAL (SIGSEGV/SIGABRT/SIGBUS — muhtemelen grpc'nin C-core'u gibi bir native
    extension'dan, `spawn_session`'ın gnome-terminal için attığı fork() ile bir arada
    düşünülünce). `faulthandler` tam bunun için var: SIGSEGV/SIGABRT/SIGBUS/SIGILL/
    SIGFPE'yi yakalar, hangi thread'in Python seviyesinde tam ne yaptığını (call stack)
    ayrı bir dosyaya basar. SIGKILL'i YAKALAYAMAZ (hiçbir user-space kod yakalayamaz) —
    bir sonraki olayda bu dosya yine BOŞ kalırsa bu da kendi başına bir veri noktası
    (native crash değil, dışarıdan/çekirdekten gelen SIGKILL'e işaret eder). Normal
    (crash'siz) çalışmayı sıfır etkiler."""
    global _faultlog_fh
    try:
        _faultlog_fh = open(_FAULTLOG_PATH, "a", encoding="utf-8")
        faulthandler.enable(file=_faultlog_fh, all_threads=True)
    except Exception:
        pass


_TUNNEL_PROC = None   # run()'ın başlattığı cloudflared süreci; SIGTERM handler'ı `os._exit` ettiği için orada sonlandırılır


def _port_in_use(host: str, port: int) -> str:
    """host:port şu an dinleniyorsa kısa neden, değilse boş (bağlanmayı dener; bind yarışı için sunucu kuruluşunda ayrıca korunur)."""
    import socket
    try:
        with socket.create_connection((host if host not in ("", "0.0.0.0") else "127.0.0.1", port), timeout=1):
            return "bir süreç dinliyor"
    except OSError:
        return ""


def _terminate_tunnel() -> None:
    """cloudflared tünelini (varsa) sonlandır. BEST-EFFORT, asla fırlatmaz, bekletmez (SIGTERM handler'ından da çağrılır)."""
    proc = _TUNNEL_PROC
    if proc is None:
        return
    try:
        proc.terminate()
    except Exception:
        pass


def _sigterm_handler(signum, frame) -> None:
    """`run()`'a `signal.signal(signal.SIGTERM, ...)` ile bağlanır (systemd
    `stop`/`restart` VE gerçek makine shutdown'ı hep bunu gönderir — hepsi
    aynı yoldan geçer). Python'ın SIGTERM'e varsayılan tepkisi (anında sessiz
    çıkış) YERİNE geçtiği için işini bitirince kendisi `os._exit()` ETMEK
    ZORUNDA — aksi halde süreç hiç kapanmamış gibi görünüp `systemctl stop`
    `TimeoutStopSec` sonunda SIGKILL'e düşer. `os._exit` (düz `sys.exit`
    DEĞİL) BİLEREK: `server.shutdown()`'ı ya da normal Python temizliğini
    (atexit vb.) burada tetiklemeye çalışmak, KENDİ `serve_forever()`
    döngüsünü aynı thread'de kesintiye uğratan bir handler'dan çağrıldığında
    kilitlenme riski taşır — en güvenlisi hızlı iş + ham çıkış.

    `diag_log` çağrısı 2026-09-30'da eklendi (TODO.md crash izleme): bir sonraki
    "servis gitti" olayında bunun GERÇEKTEN bir SIGTERM'den mi (bu handler'dan
    geçti, "sigterm_received" diag.log'da görünür) yoksa yakalanamayan bir
    sinyalden mi (SIGKILL/SIGSEGV — handler HİÇ çalışmaz, diag.log'da iz kalmaz)
    geldiğini ayırt etmek için."""
    diag_log("sigterm_received")
    _save_closing_snapshot()
    _terminate_tunnel()      # os._exit finally bloğunu atlar: tünel yetim kalmasın
    os._exit(0)


def _sighup_handler(signum, frame) -> None:
    """TODO.md K-02: bu süreç systemd --user altında ctty'siz bir session
    leader — `tmux_backend.pane_is_masked_input()` bir pane'in pty slave'ini
    `O_NOCTTY`'siz açtığında bu süreç onu controlling terminal olarak
    edinebiliyordu; o tmux session'ı sonradan kapanınca kernel buraya SIGHUP
    gönderiyordu — "Scheduled restart job" gizeminin eşleştiği belirtiler
    (Python'ın SIGHUP'a varsayılan tepkisi sessiz çıkış, hiçbir traceback/
    journalctl izi bırakmıyor). `O_NOCTTY` fix'i edinimi baştan kapatıyor; bu
    handler BAŞKA bir yoldan (gerçek bir terminal hangup'ı, gözden kaçan
    başka bir open()) gelebilecek bir SIGHUP'a karşı savunma katmanı —
    sadece hayatta kaldığını logluyor, ölmüyor. Aşağıdaki
    `faulthandler.register(..., chain=True)` bundan ÖNCE devreye girer
    (`signal.signal`'den SONRA register edildiği için beni "önceki handler"
    olarak zincirliyor) — gerçekten tetiklenirse sandbox repro'nun
    veremediği tek parçayı (sinyal geldiği an hangi thread ne yapıyordu)
    faulthandler.log'a basar."""
    diag_log("sighup_received")


def register(sub):
    p = sub.add_parser("web", help="yerel kontrol paneli (fleet'i tarayıcıdan/tünelden başlat-durdur)")
    p.add_argument("--port", type=int, default=DEFAULT_PORT)
    p.add_argument("--host", default=DEFAULT_HOST,
                   help=f"varsayılan {DEFAULT_HOST} (localhost). Tünel (cloudflared/ssh -L vb.) "
                        "için değiştirmeye gerek yok — tünel zaten localhost'a proxy eder.")
    p.add_argument("--print-token", action="store_true", help="sadece token'ı yazdır ve çık")
    p.add_argument("--tunnel", action="store_true",
                   help="cloudflared quick tunnel ile de dışarı aç (login gerekmez, URL her başlatmada değişir)")
    p.add_argument("--grpc-port", type=int, default=None,
                   help="local<->remote host köprüsü için gRPC server portu (varsayılan: --port + 1). "
                        "Bağlanamazsa (port çakışması vb.) sadece bu katman devre dışı kalır, "
                        "REST/WebSocket etkilenmez.")
    p.set_defaults(func=run)


def _prewarm_status() -> None:
    """Sunucu açılırken `_status_payload()`'ı bir kez çalıştırıp önbellekleri (provider model listeleri, needs_ho, bağlam) ısıtır. Hata yutulur."""
    try:
        _status_payload()
    except Exception as e:
        try:
            diag_log("status_prewarm_failed", error=f"{type(e).__name__}: {e}"[:200])
        except Exception:
            pass


def run(args) -> int:
    # `cops web` TEK her zaman çalışan süreç olduğu için kapsayıcı uygulama
    # noktası burası: roster.tsv/models.tsv/settings.json/hosts.json/web.token/
    # instances.json/*_api_key — bu dizindeki HER dosyayı tek seferde 0700'e alır (Antigravity
    # SEC-11 + Codex'in "Ek bulgular" tablosu).
    ensure_private_state_dir()
    token = _load_or_create_token()
    if args.print_token:
        print(token)
        return 0

    _enable_faulthandler()

    tunnel_proc = None
    if args.tunnel:
        # Port doluysa (başka bir panel/süreç dinliyor) tüneli HİÇ başlatma: cloudflared o portu internete açar ve
        # sonradan bind hatası tüneli yetim bırakır (review R-2/R-4, 17 Kas).
        _busy = _port_in_use(args.host, args.port)
        if _busy:
            print(f"✗ {args.host}:{args.port} zaten kullanımda ({_busy}); tünel açılmadı")
            return 1
        cloudflared_path = _ensure_cloudflared()
        if not cloudflared_path:
            return 1
        print("cloudflared tünel başlatılıyor…")
        tunnel_proc, tunnel_url = _start_tunnel(args.port, cloudflared_path)
        global _TUNNEL_PROC
        _TUNNEL_PROC = tunnel_proc
        _tunnel_err = _tunnel_failure(tunnel_proc, tunnel_url)
        if _tunnel_err:
            # TBD#62: URL gelmedi / süreç öldü: "hazır" yazıp sessizce ayakta kalmak yerine hata + çıkış kodu
            print(f"✗ tünel kurulamadı: {_tunnel_err} — log: {TUNNEL_LOG}")
            _terminate_tunnel()
            return 1
        print(f"  tünel  →  {_shown_url(tunnel_url, token)}")

    _Handler.token = token
    web_ws.start_broadcaster(_status_payload)  # tek broadcaster daemon thread'i, süreç ömrü boyunca bir kez
    web_hosts.start_remote_poller()  # aynı desen — uzak host'ları arka planda poll'layan daemon thread
    web_hosts.start_capability_prober()  # aynı desen — her host için grpc/ws/rest tier'ini arka planda dener
    periodic.start()  # periyodik işler (cops periodic): kapalıyken ucuz, kendi ayar dosyası
    model_freshness.start_daily_check()  # aynı desen — claude model listesini günde-bir/başlarken tazeler (koda dokunmaz, bkz. modülün kendi docstring'i)
    # Değnekçi (2026-10-19): döngü thread'i hep var, ama `steward.enabled=on` değilken HİÇBİR tick atmaz
    # (projenin "nothing ever starts automatically" ilkesi). Filo eylemleri bu modülün kendi
    # fonksiyonları — web_steward bizi import etmez (web_orch ile aynı yön).
    web_steward.configure(status_payload=_status_payload, fleet_status=_fleet_status, start=_start, stop=_stop,
                          handover=_handover, register_project=_register_project)
    web_steward.start_loop()
    try:
        usage_tui_sweep()       # önceki panelden (SIGTERM ile öldürülmüş) kalan cops-usage-* tmux sunucuları
    except Exception:
        pass
    ucli_agents.set_panel_port(args.port)       # ucli oturumlarına `UCLI_AGENT_URL` için (yeni oturumlar bunu kullanır)
    web_agents.start_reaper(_AGENT_OPS)
    grpc_port = args.grpc_port if args.grpc_port is not None else args.port + 1
    grpc_server = web_grpc.start_grpc_server(grpc_port, token, _status_payload, _term_output)
    if grpc_server is not None:
        print(f"  gRPC köprüsü  →  127.0.0.1:{grpc_port} (sadece local↔remote host bağlantısı için — "
              "tarayıcı buna DEĞİL, /ws'e bağlanıyor)")
    # start_grpc_server() zaten bind hatasını KENDİSİ yutup None döner (yukarıda
    # kendi uyarısını basar) — burada AYRICA bir hata/çıkış YOK, bu katman
    # opsiyonel, `cops web`'in kendisi asla bundan etkilenmemeli.
    _dist_check.log_if_missing(diag_log)      # bundle eksikse boş sayfa: açılışta log'a 'dist-eksik'
    try:
        try:
            from .. import ucli_approval as _ua_boot
            _ua_boot._recover_at_boot()       # önceki süreçte ölen sürdürmeler `suspended`a döner (cevap diskte durur)
        except Exception as _e:      # noqa: BLE001
            diag_log("ucli_approval_recover_failed", error=repr(_e)[:200])
        server = ThreadingHTTPServer((args.host, args.port), _Handler)
    except OSError as e:
        print(f"✗ {args.host}:{args.port} dinlenemedi: {e}")
        if tunnel_proc is not None:
            _terminate_tunnel()      # bind hatasında tünel yetim kalıp başka süreci dışarı açmasın
        return 1
    try:
        web_orch.recover_at_boot()       # port bizim olduktan sonra: başka canlı panelin koşusu ezilmesin
    except Exception as _e:      # noqa: BLE001
        diag_log("orch_recover_failed", error=repr(_e)[:200])
    print(f"claudeops web  →  {_shown_url(f'http://{args.host}:{args.port}', token)}")
    print(f"  token dosyası: {TOKEN_FILE} (chmod 600)")
    print("  ⚠ Bu token'ı KİMSEYLE paylaşma — panele/API'ye erişen herkes senin CLI")
    print("    session'larını (ve arkalarındaki provider hesabını) sürebilir; çoğu")
    print("    provider'ın ToS'u tek-kullanıcı hesap paylaşımına izin vermeyebilir.")
    print("  Ctrl-C ile durdur.")
    if args.host not in ("127.0.0.1", "localhost"):
        print(f"  ⚠ {args.host}: localhost dışına bind — token olsa bile gereksiz risk, gerekmedikçe kullanma.")
    signal.signal(signal.SIGTERM, _sigterm_handler)
    # Sıra ÖNEMLİ: önce kendi handler'ımız (ignore+log), SONRA faulthandler.register
    # — chain=True onu "önceki handler" olarak görüp stack dump'tan SONRA çağırır.
    signal.signal(signal.SIGHUP, _sighup_handler)
    if _faultlog_fh is not None:
        try:
            faulthandler.register(signal.SIGHUP, file=_faultlog_fh, all_threads=True, chain=True)
        except Exception:
            pass
    # Soğuk /api/status ~4,3 sn (agy models alt süreci, needs_ho git çağrıları, ilk psutil taraması): ilk istek bunu ödemesin diye
    # sunucu dinlerken arka planda bir kez ısıt (21 Kas ölçümü: soğuk 4,3-8 sn, ısınmış ~1 sn).
    threading.Thread(target=_prewarm_status, daemon=True, name="status-prewarm").start()
    try:
        from .. import ucli_metrics as _um
        _um.start_background()
    except Exception:
        pass
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nkapatılıyor…")
        _save_closing_snapshot()
    finally:
        server.server_close()
        if tunnel_proc is not None:
            tunnel_proc.terminate()
    return 0
