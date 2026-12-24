"""`service` — web panel + cloudflared tunnel'ı systemd --user ile KALICI hale getir:
logout/reboot'ta otomatik başlar, çökerse VEYA beklenmedik bir sinyalle ölürse
kendini toplar (`Restart=always` — 2026-09-24'e kadar `on-failure`'dı, bkz.
WEB_UNIT_TEMPLATE'in üstündeki yorum).

Kullanım:
  py/cops service install [--tunnel-name NAME]   # unit'leri yaz + linger aç + enable+start
                   [--restart-tunnel]             # tunnel yalnız unit'i/betiği değişince ya da çalışmıyorsa
                                                  # yeniden başlar; bu bayrak zorlar (URL değişir)
  py/cops service status                          # ikisinin durumu + güncel tunnel URL
  py/cops service uninstall                       # durdur + devre dışı bırak + unit'leri sil
  py/cops service watchdog [--uninstall]          # oomd user@.service'i öldürürse geri açan
                                                    # ROOT-seviyeli timer (sudo şifre sorar)

Herkes kendi checkout'unda `install` çalıştırabilir — unit'ler REPO_DIR/`sys.executable`'dan
DİNAMİK üretilir, hiçbir yol/kullanıcı adı sabit kodlanmaz (bkz. paths.REPO_DIR).

Sabit (hiç değişmeyen) tunnel URL'i için: `cloudflared tunnel login` (bir kere, tarayıcı;
bir Cloudflare hesabı + domain gerekir) + `cloudflared tunnel create <isim>` +
`cloudflared tunnel route dns <isim> <hostname>` — kurulduktan SONRA run-tunnel.sh
(data/run-tunnel.sh, install'da ~/.claude/claudeops/'a kopyalanır) bunu OTOMATİK algılar,
unit'lere veya bu komuta DOKUNMAK GEREKMEZ. Seçilen hostname'i
~/.claude/claudeops/tunnel_fixed_hostname.txt'e yazarsan tunnel_url.txt'e de yansır.
Kurulu değilse (varsayılan durum) sessizce quick-tunnel'a (rastgele URL) düşer. Named tunnel'ı SONRADAN kurduysan
`install --restart-tunnel` (ya da `systemctl --user restart claudeops-tunnel.service`) gerekir.

Web unit'i `bash -ic '<python> -m claudeops web'` ile çalışır (düz `<python> -m claudeops web`
DEĞİL): systemd --user servisleri `.bashrc`/`.profile`'ı hiç sourcelamaz, PATH'i sadece
sistem varsayılanı olur (`/usr/bin:/bin:...` — `~/.local/bin` YOK, `claude`/`agy` orada).
Bu servis ilk spawn_session()'ı tetiklediğinde (ör. OOM'dan sonra session sıfırdan
kurulurken) yeni açılan tmux server'a BU minimal PATH miras kalıyor — o server'ın TÜM
gelecekteki pane'lerinde `claude: command not found` (canlı bulundu, 2026-08-30, saseppr
resume'unda). `-ic` (interactive) `.bashrc`'nin en baştaki "interactive değilse dur"
guard'ını (`case $- in *i*) ;; *) return;; esac`) atlatıp nvm/sdkman/deno/cargo/vb.
araçların PATH'e eklediği satırları da içeri alıyor — canlı doğrulandı
(`bash -ic 'which claude agy'` → ikisi de bulundu). Stderr'de zararsız "cannot set
terminal process group"/"no job control" uyarıları çıkar (tty yok, beklenen).

`KillMode=process` ŞART (systemd varsayılanı `control-group` DEĞİL): bu servis
spawn_session() ile tmux server'lar/gnome-terminal'ler başlatıyor — bunlar KASITLI
olarak claudeops-web.service'ten UZUN ÖMÜRLÜ olmalı (panel restart/upgrade edilirken
fleet ayakta kalmalı, bu tüm tmux-backed mimarinin amacı). `control-group` (varsayılan)
ile servisi durdurmak/restart etmek CGROUP'taki HER ŞEYİ (windowless/tmux-direct modda
kalan sessionlar dahil) öldürür — canlı doğrulandı (2026-08-30: PATH fix'i deploy etmek
için yapılan restart, o an windowless olan `saseppr` session'ını tamamen sildi; gnome-
terminal'e bağlı session'lar hayatta kaldı çünkü onlar AYRI bir cgroup'ta/scope'ta —
`--remote-control` claude proc'unun SIGHUP'a dayanıklı olması da yardımcı oldu ama
windowless/tmux-direct session'lar için tek koruma budur).

Tunnel unit'i `After=`+`Wants=` kullanır, `Requires=` DEĞİL (2026-08-31'e kadar
öyleydi): `Requires=` systemd'de "gerektiren taraf restart edilirse gerekli taraf
da stop+start edilir" ANLAMINA gelmiyor gibi görünse de PRATİKTE `systemctl
--user restart claudeops-web.service` her seferinde tunnel'ı da stop+start
ediyordu (canlı `journalctl` ile doğrulandı: web restart'larıyla BİREBİR aynı
saniyede tunnel restart'ı) — quick-tunnel modda bu HER web-restart'ında YENİ
rastgele bir URL demek, kullanıcının o an aktif kullandığı sekme/bookmark'ı
sessizce kırıyordu. `Wants=` aynı boot-sırası garantisini verir (tunnel web'den
SONRA başlar) ama web'in normal bir restart'ını tunnel'a PROPAGATE ETMEZ —
tunnel URL'i artık sadece kendi çöktüğünde ya da elle `restart
claudeops-tunnel.service` denince değişir.

`watchdog`: `user@<uid>.service`'in KENDİSİ oomd tarafından öldürülürse (bkz. yukarıdaki
KillMode notu — services ölmeden ÖNCE, onları barındıran yönetici ölürse hiçbir
Restart= devreye giremez) hiçbir `--user` servisi (linger açık olsa bile) kendi
kendine geri gelmez, sadece gerçek bir login/unlock user@.service'i yeniden başlatır.
Kullanıcının kendi tercihiyle uyumlu (2026-06-03: "oomd'ye dokunma, kurtarmayı
güçlendir") — oomd'nin kill yetkisine dokunmuyoruz, bunun yerine ROOT seviyesinde,
kullanıcı oturumundan TAMAMEN bağımsız bir systemd timer periyodik olarak
`systemctl start user@<uid>.service` çağırıyor (zaten çalışıyorsa no-op, ölmüşse birkaç
dakika içinde geri getiriyor). Root gerektirdiği için `sudo` şifre soracak — elle
`sudo tee ... <<'UNIT'` yazmaya göre (canlı denendi: mobilde heredoc birkaç
denemede ancak çalıştı) tek komut + tek şifre istemi.
"""
from __future__ import annotations
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from ..paths import CLAUDEOPS_DIR, REPO_DIR, HOME

SYSTEMD_USER_DIR = Path(HOME) / ".config" / "systemd" / "user"
WEB_UNIT = SYSTEMD_USER_DIR / "claudeops-web.service"
TUNNEL_UNIT = SYSTEMD_USER_DIR / "claudeops-tunnel.service"
RUN_TUNNEL_SRC = Path(__file__).resolve().parents[1] / "data" / "run-tunnel.sh"
RUN_TUNNEL_DEST = Path(CLAUDEOPS_DIR) / "run-tunnel.sh"
# Çalışan tunnel'a EN SON uygulanan (unit + run-tunnel.sh) içeriğin özeti: `install` yalnız bu değişince tunnel'ı
# restart eder (quick-tunnel'da her restart URL'i değiştirir).
TUNNEL_APPLIED_FILE = Path(CLAUDEOPS_DIR) / "tunnel_applied.sha256"
TUNNEL_LOG = Path(CLAUDEOPS_DIR) / "tunnel.log"
TUNNEL_URL_FILE = Path(CLAUDEOPS_DIR) / "tunnel_url.txt"
NTFY_TOPIC_FILE = Path(CLAUDEOPS_DIR) / "ntfy_topic.txt"
# Sır DEĞİL (kısa bir makine etiketi, ör. "main"/"node_b") — hosts.json'ın aksine
# 0600 gerekmiyor. web.py bu YOLU (CLAUDEOPS_DIR/"tunnel_label.txt") aynen bekliyor.
TUNNEL_LABEL_FILE = Path(CLAUDEOPS_DIR) / "tunnel_label.txt"
UNIT_NAMES = ["claudeops-web.service", "claudeops-tunnel.service"]

# `Restart=always`, NOT `on-failure` (2026-09-24 canlı bulgu): bu servisin ana
# process'i beklenmedik bir SIGHUP alıp öldüğünde (kaynağı hâlâ netleşmedi — ne
# oomd ne kernel OOM'du, `systemctl stop/restart` da değildi, o zaman "Stopping
# claudeops web panel..." log satırı olurdu) systemd bunu `Result=success` olarak
# kaydetti (`NRestarts=0`) — SIGHUP/SIGINT/SIGTERM/SIGPIPE systemd'nin varsayılan
# sınıflandırmasında "temiz/istekli durdurma" sayılıyor, `on-failure` bunlarda HİÇ
# tetiklenmiyor, servis saatlerce ölü kaldı. `always` bunu kapatır: sadece gerçek
# bir `systemctl stop/restart` (kendi stop-job'u, Restart= mantığının hiç
# uğramadığı ayrı bir kod yolu) servisi kalıcı durdurur, HERHANGİ beklenmedik
# çıkış/sinyal (hangi türden olursa olsun) yine geri gelir.
# OPS-06: `exec` açık: `bash -ic`in örtük exec kısayolu `.bashrc`de bir `trap` varsa iptal olur, MainPID bash kalır ve
# `KillMode=process` restart'ta python'u yetim bırakır (EADDRINUSE döngüsü). `exec` ile MainPID her zaman python.
WEB_UNIT_TEMPLATE = """[Unit]
Description=claudeops web panel

[Service]
WorkingDirectory={repo_py}
ExecStart=/bin/bash -ic 'exec {python} -m claudeops web'
Restart=always
RestartSec=5
KillMode=process

[Install]
WantedBy=default.target
"""

TUNNEL_UNIT_TEMPLATE = """[Unit]
Description=claudeops cloudflared tunnel (named tunnel if configured, else quick-tunnel)
After=claudeops-web.service
Wants=claudeops-web.service

[Service]
Environment=CLAUDEOPS_TUNNEL_NAME={tunnel_name}
Environment=CLAUDEOPS_TUNNEL_LABEL={label}
Environment=CLAUDEOPS_TUNNEL_PROTOCOL={protocol}
ExecStart={run_tunnel}
UMask=0077
StandardOutput=append:{tunnel_log}
StandardError=append:{tunnel_log}
Restart=always
RestartSec=5

[Install]
WantedBy=default.target
"""

# Root-seviyeli (/etc/systemd/system/, ~/.config/systemd/user/ DEĞİL) — user@.service'in
# kendisini kurtarmak user@.service'in DIŞINDAN, sistem seviyesinden yapılmak zorunda.
WATCHDOG_SERVICE_PATH = Path("/etc/systemd/system/claudeops-session-watchdog.service")
WATCHDOG_TIMER_PATH = Path("/etc/systemd/system/claudeops-session-watchdog.timer")

WATCHDOG_SERVICE_TEMPLATE = """[Unit]
Description=Restart user@{uid}.service if oomd (or anything else) killed it

[Service]
Type=oneshot
ExecStart=/bin/systemctl start user@{uid}.service
"""

WATCHDOG_TIMER_CONTENT = """[Unit]
Description=Run claudeops-session-watchdog periodically

[Timer]
OnBootSec=1min
OnUnitActiveSec=3min

[Install]
WantedBy=timers.target
"""


def register(sub):
    p = sub.add_parser("service", help="web panel + tunnel'ı systemd --user ile kalıcı yap (logout/reboot'ta otomatik)")
    s = p.add_subparsers(dest="action", metavar="<install|status|uninstall|notify|watchdog>")

    p_install = s.add_parser("install", help="unit'leri yaz + linger aç + enable+start")
    p_install.add_argument("--tunnel-name", default="claudeops", metavar="NAME",
                            help="cloudflared NAMED tunnel adı (varsayılan: claudeops) — "
                                 "kurulu değilse otomatik quick-tunnel'a düşer")
    p_install.add_argument("--label", default="", metavar="LABEL",
                            help="ntfy bildirimlerinde bu tünelin hangi makineye ait olduğunu "
                                 "ayırt etmek için kısa bir etiket (ör. 'main', 'node_b') — boş "
                                 "bırakılırsa mevcut davranış (etiketsiz) değişmez")
    p_install.add_argument("--cloudflared-protocol", default="", metavar="PROTO", dest="cloudflared_protocol",
                            help="cloudflared'a --protocol olarak geçilir (ör. 'http2') — bazı "
                                 "kısıtlı/kurumsal ağlar varsayılan QUIC (UDP) taşımasını engelliyor "
                                 "('failed to dial to edge with quic: timeout' döngüsü, canlı "
                                 "bulundu 2026-09-07); boş bırakılırsa cloudflared'ın kendi "
                                 "varsayılanı (değişmez)")
    p_install.add_argument("--restart-tunnel", action="store_true", dest="restart_tunnel",
                            help="tunnel'ı unit/betik değişmese de yeniden başlat (named tunnel kurulumu ya da "
                                 "cloudflared güncellemesi sonrası; quick-tunnel'da URL değişir)")
    p_install.set_defaults(func=run_install)

    p_status = s.add_parser("status", help="servislerin durumu + güncel tunnel URL")
    p_status.set_defaults(func=run_status)

    p_uninstall = s.add_parser("uninstall", help="durdur + devre dışı bırak + unit dosyalarını sil")
    p_uninstall.set_defaults(func=run_uninstall)

    p_notify = s.add_parser("notify", help="tunnel URL değişince ntfy.sh push bildirimi aç/kapat")
    p_notify.add_argument("topic", nargs="?", default=None, metavar="TOPIC",
                           help="ntfy.sh topic adı (verilmezse rastgele/tahmin-zor biri üretilir)")
    p_notify.add_argument("--off", action="store_true", help="bildirimi kapat (topic dosyasını sil)")
    p_notify.set_defaults(func=run_notify)

    p_watchdog = s.add_parser("watchdog", help="oomd user@.service'i öldürürse geri açan ROOT-seviyeli timer (sudo şifre sorar)")
    p_watchdog.add_argument("--uninstall", action="store_true", help="watchdog'u kaldır")
    p_watchdog.set_defaults(func=run_watchdog)

    p.set_defaults(func=lambda args: p.print_help() or 1)


def _sh(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(args, capture_output=True, text=True)


def _tunnel_digest(unit: bytes, script: bytes) -> str:
    return hashlib.sha256(unit + b"\x00" + script).hexdigest()


def _read_bytes(path: Path) -> bytes:
    try:
        return path.read_bytes()
    except OSError:
        return b""


def run_install(args) -> int:
    repo_py = str(Path(REPO_DIR) / "py")
    if not (Path(repo_py) / "claudeops").is_dir():
        print(f"✗ {repo_py} altında claudeops paketi bulunamadı — beklenmeyen repo düzeni", file=sys.stderr)
        return 1

    Path(CLAUDEOPS_DIR).mkdir(parents=True, exist_ok=True)
    SYSTEMD_USER_DIR.mkdir(parents=True, exist_ok=True)

    # Üzerine yazmadan ÖNCE: işaret yoksa diskteki (uygulanmış varsayılan) hali kaydet; böylece yarıda kalan bir
    # `install` (ör. check hatası) sonrası ikinci koşu değişikliği hâlâ "uygulanmadı" görür.
    if not TUNNEL_APPLIED_FILE.exists():
        TUNNEL_APPLIED_FILE.write_text(_tunnel_digest(_read_bytes(TUNNEL_UNIT), _read_bytes(RUN_TUNNEL_DEST)))

    # Atomik değiştirme: çalışan bash betiği yerinde üzerine yazılırsa okuma konumu bozulur.
    tmp_script = RUN_TUNNEL_DEST.with_name(RUN_TUNNEL_DEST.name + ".tmp")
    shutil.copyfile(RUN_TUNNEL_SRC, tmp_script)
    tmp_script.chmod(0o755)
    os.replace(tmp_script, RUN_TUNNEL_DEST)
    print(f"✓ {RUN_TUNNEL_DEST}")

    WEB_UNIT.write_text(WEB_UNIT_TEMPLATE.format(repo_py=repo_py, python=sys.executable))
    print(f"✓ {WEB_UNIT}")

    for _field, _val in (("tunnel-name", args.tunnel_name), ("label", args.label), ("cloudflared-protocol", args.cloudflared_protocol)):
        if any(c in str(_val or "") for c in "\n\r\x00 \t%\"\\"):      # yeni satır = ek yönerge; `Environment=` boşlukta bölünür ve `%` belirtici açar
            raise SystemExit(f"invalid --{_field}: newline/NUL/space/%/quote/backslash not allowed")
    TUNNEL_UNIT.write_text(TUNNEL_UNIT_TEMPLATE.format(
        tunnel_name=args.tunnel_name, label=args.label, protocol=args.cloudflared_protocol,
        run_tunnel=RUN_TUNNEL_DEST, tunnel_log=TUNNEL_LOG,
    ))
    print(f"✓ {TUNNEL_UNIT}")

    if args.label:
        TUNNEL_LABEL_FILE.write_text(args.label)
        print(f"✓ {TUNNEL_LABEL_FILE} (\"{args.label}\")")

    # ENG-06: import/derleme hatası varsa restart ETME (Restart=always crash-loop'u); unit'ler yazıldı ama servis eski kodla sürer.
    from . import check as _check
    errs = _check.run_checks(Path(repo_py))
    if errs:
        for e in errs:
            print(f"✗ check: {e}", file=sys.stderr)
        print("✗ smoke başarısız: restart yapılmadı", file=sys.stderr)
        return 1

    r = _sh("systemctl", "--user", "daemon-reload")
    if r.returncode != 0:
        print(f"✗ daemon-reload: {r.stderr.strip()}", file=sys.stderr)
        return 1

    import getpass
    r = _sh("loginctl", "enable-linger", getpass.getuser())
    if r.returncode != 0:
        print(f"⚠ enable-linger başarısız (sudo/polkit gerekebilir): {r.stderr.strip()}", file=sys.stderr)
        print("  linger olmadan da çalışır AMA sadece siz login olduğunuzda; logout'ta durur.", file=sys.stderr)

    r = _sh("systemctl", "--user", "enable", *UNIT_NAMES)
    if r.returncode != 0:
        print(f"✗ enable: {r.stderr.strip()}", file=sys.stderr)
        return 1

    # `enable --now` KULLANMA — unit ZATEN aktifse (ör. bir bayrak/env değişikliği
    # için `install`'ı tekrar çalıştırma senaryosu) "start" no-op'tur, unit dosyasındaki
    # DEĞİŞİKLİK (CLAUDEOPS_TUNNEL_PROTOCOL gibi) systemctl restart edilene kadar hiç
    # uygulanmaz — canlı bulundu (2026-09-07, node_b: --cloudflared-protocol eklendi,
    # daemon-reload oldu ama tünel restart olmadığı için eski (QUIC ile başarısız)
    # cloudflared süreci sessizce çalışmaya devam etti). `restart` fresh-install'da da
    # güvenli (unit henüz çalışmıyorsa start ile aynı davranır).
    # Tunnel yalnız kendi unit'i/betiği değiştiyse, çalışmıyorsa ya da istenirse restart edilir (URL gereksiz dönmesin).
    digest = _tunnel_digest(_read_bytes(TUNNEL_UNIT), _read_bytes(RUN_TUNNEL_DEST))
    web_unit, tunnel_unit = UNIT_NAMES
    restart_tunnel = (getattr(args, "restart_tunnel", False)
                      or _read_bytes(TUNNEL_APPLIED_FILE).decode(errors="replace").strip() != digest
                      or _sh("systemctl", "--user", "is-active", tunnel_unit).stdout.strip() != "active")
    units = UNIT_NAMES if restart_tunnel else [web_unit]
    r = _sh("systemctl", "--user", "restart", *units)
    if r.returncode != 0:
        print(f"✗ restart: {r.stderr.strip()}", file=sys.stderr)
        print("  İpucu: port 8765 zaten elle çalışan bir `claudeops web` tarafından kullanılıyor olabilir "
              "— önce onu durdurun (Ctrl-C / kill), sonra tekrar deneyin.", file=sys.stderr)
        return 1
    if restart_tunnel:
        TUNNEL_APPLIED_FILE.write_text(digest)
    else:
        print("✓ tunnel değişmedi, yeniden başlatılmadı (URL aynı kalır; zorlamak için --restart-tunnel)")

    print()
    print("✓ kuruldu ve başlatıldı. Durum için: py/cops service status")
    return 0


def run_status(args) -> int:
    ok = True
    for unit in UNIT_NAMES:
        active = _sh("systemctl", "--user", "is-active", unit).stdout.strip() or "unknown"
        enabled = _sh("systemctl", "--user", "is-enabled", unit).stdout.strip() or "unknown"
        mark = "✓" if active == "active" else "✗"
        if active != "active":
            ok = False
        print(f"{mark} {unit}: active={active} enabled={enabled}")

    # `loginctl show-user -p Linger` KİMSE LOGIN DEĞİLKEN (linger'ın tam da var olma
    # amacı olan durum!) "User ID N is not logged in or lingering" hatasıyla başarısız
    # oluyor — linger GERÇEKTEN açık olsa bile (canlı bulundu, 2026-08-30: user@.service
    # 37dk'dır login'siz ayaktaydı ama bu komut "unknown" diyordu). Asıl/kalıcı kaynak
    # linger marker dosyası — loginctl'in o anki oturum durumuna bağlı değil.
    import getpass
    linger_on = (Path("/var/lib/systemd/linger") / getpass.getuser()).exists()
    print(f"  Linger={'yes' if linger_on else 'no'} (logout sonrası da çalışmaya devam eder mi?)")

    if TUNNEL_URL_FILE.exists():
        print(f"\n  tunnel URL: {TUNNEL_URL_FILE.read_text().strip()}")
    else:
        print(f"\n  ⚠ {TUNNEL_URL_FILE} henüz yok — tunnel servisi ilk kez ayağa kalkıyor olabilir, birkaç sn sonra tekrar deneyin.")

    if NTFY_TOPIC_FILE.exists():
        print(f"  bildirim: AÇIK (ntfy.sh/{NTFY_TOPIC_FILE.read_text().strip()})")
    else:
        print("  bildirim: kapalı (aç: py/cops service notify)")

    if TUNNEL_LABEL_FILE.exists() and TUNNEL_LABEL_FILE.read_text().strip():
        print(f"  etiket: {TUNNEL_LABEL_FILE.read_text().strip()}")

    return 0 if ok else 1


def run_notify(args) -> int:
    if args.off:
        if NTFY_TOPIC_FILE.exists():
            NTFY_TOPIC_FILE.unlink()
            print(f"✓ bildirim kapatıldı ({NTFY_TOPIC_FILE} silindi)")
        else:
            print("zaten kapalıydı")
        return 0

    import secrets
    topic = args.topic or ("claudeops-" + secrets.token_urlsafe(6).translate(str.maketrans("_-", "ab")))
    NTFY_TOPIC_FILE.parent.mkdir(parents=True, exist_ok=True)
    NTFY_TOPIC_FILE.write_text(topic)
    # 2026-10-07 (ucli review _9#5): the OTHER secret-ish files in this dir
    # (web.token/hosts.json/settings.json/ucli_api_key) are all 0600 — this one
    # never was. The topic itself is a second secret (TODO.md, same review's
    # #20): anyone who knows/guesses it can read every tunnel-URL-rotation
    # notification ntfy.sh relays for it.
    os.chmod(NTFY_TOPIC_FILE, 0o600)
    print(f"✓ topic: {topic}")
    print(f"  ({NTFY_TOPIC_FILE} — run-tunnel.sh tunnel URL DEĞİŞTİĞİNDE buraya otomatik POST eder)")
    print()
    print("  1. Telefona 'ntfy' uygulamasını kur (App Store / Play Store)")
    print(f"  2. Uygulamada '+' → şu topic'e abone ol: {topic}")
    print(f"  3. Test etmek için: curl -d 'test' https://ntfy.sh/{topic}")
    print()
    print("  Kapatmak için: py/cops service notify --off")
    return 0


def _sudo(*args: str) -> int:
    """`_sh()` GİBİ DEĞİL — çıktı capture ETMEZ, stdin/stdout/stderr'i olduğu gibi
    devralır. sudo'nun kendi şifre sorusu (TTY'ye yazar) capture edilirse hiç
    görünmez/asılı kalır gibi görünür — bu yüzden watchdog'un TÜM sudo çağrıları
    bunun üzerinden gider, `_sh()` üzerinden DEĞİL."""
    return subprocess.run(["sudo", *args]).returncode


def run_watchdog(args) -> int:
    uid = os.getuid()

    if args.uninstall:
        _sudo("systemctl", "disable", "--now", "claudeops-session-watchdog.timer")
        _sudo("rm", "-f", str(WATCHDOG_SERVICE_PATH), str(WATCHDOG_TIMER_PATH))
        _sudo("systemctl", "daemon-reload")
        print("✓ kaldırıldı (root-seviyeli oomd watchdog'u).")
        return 0

    if WATCHDOG_SERVICE_PATH.exists() and WATCHDOG_TIMER_PATH.exists():
        print("zaten kurulu. Durum: systemctl list-timers claudeops-session-watchdog.timer")
        return 0

    print("Root yetkisi gerekiyor (oomd, user@.service'i BİLEREK sistem seviyesinde")
    print("öldürüyor — kurtarma da sistem seviyesinde olmak zorunda). Şimdi sudo şifreni soracak.")

    tmp_dir = Path(tempfile.mkdtemp(prefix="claudeops-watchdog-"))
    try:
        svc_tmp = tmp_dir / "claudeops-session-watchdog.service"
        timer_tmp = tmp_dir / "claudeops-session-watchdog.timer"
        svc_tmp.write_text(WATCHDOG_SERVICE_TEMPLATE.format(uid=uid))
        timer_tmp.write_text(WATCHDOG_TIMER_CONTENT)

        steps = [
            ("cp", str(svc_tmp), str(WATCHDOG_SERVICE_PATH)),
            ("cp", str(timer_tmp), str(WATCHDOG_TIMER_PATH)),
            ("systemctl", "daemon-reload"),
            ("systemctl", "enable", "--now", "claudeops-session-watchdog.timer"),
        ]
        for step in steps:
            if _sudo(*step) != 0:
                print(f"✗ başarısız: sudo {' '.join(step)}", file=sys.stderr)
                return 1
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)

    print()
    print(f"✓ kuruldu — user@{uid}.service oomd tarafından öldürülürse en geç 3dk içinde geri açılır.")
    print("  Kontrol: systemctl list-timers claudeops-session-watchdog.timer")
    print("  Kaldırmak için: py/cops service watchdog --uninstall")
    return 0


def run_uninstall(args) -> int:
    r = _sh("systemctl", "--user", "disable", "--now", *UNIT_NAMES)
    if r.returncode != 0:
        print(f"⚠ disable --now: {r.stderr.strip()}", file=sys.stderr)

    for unit_path in (WEB_UNIT, TUNNEL_UNIT):
        if unit_path.exists():
            unit_path.unlink()
            print(f"✓ silindi: {unit_path}")

    _sh("systemctl", "--user", "daemon-reload")
    print("✓ kaldırıldı. (Linger açık bırakıldı — başka kalıcı user-servisleriniz olabilir; "
          "kapatmak isterseniz: loginctl disable-linger $(whoami))")
    return 0
