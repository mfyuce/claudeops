"""`rc` — session'ları öldür ve yeniden başlat (Faz 2 handover için).

Kullanım:
  # İsimler base-name (suffix yok): hc → hc (aynen yeniden açılır)
  py/cops rc hc hcr mo --new --kill-first \\
    --permission-mode=auto --one-by-one
  (--model verilmezse models.tsv'deki kayıt, o da yoksa Ayarlar'ın per-CLI
   varsayımı kullanılır — bkz. settings.resolved_model_for)
  (--effort verilmezse varsayılan artık 'high' — max/xhigh değil, bkz. handover.default_handover_effort)

  (--prompt verilmez → session'lar boş/idle başlar)
  (Geçiş: hc58 gibi suffix'li girdi de kabul edilir → base'e (hc) indirgenir.)

Bash claudeops'taki `rc` komutunun doğrudan karşılığı.
Throttle: --one-by-one proc görünene kadar bekler → rate-limit olmaz
([[mass-faz1-ratelimit-stuck]] dersi).
"""
from __future__ import annotations
import re
import sys
import time

from .. import preview
from ..discovery import find_sessions
from ..guard import PROC_WAIT_SECONDS, _wait_opened, guard_lock
from ..handover import (_defers_first_prompt, _send_first_prompt, ancestor_pids, default_handover_effort,
                        runs_inside)
from ..instances import AUTO_NAME_RE, get_instance, mark_started
from ..kill import kill_session_and_parent, scanned_at, KILL_GRACE_SECONDS
from ..needs_ho import repo_baseline_set
from ..providers import get_provider
from ..roster import read_models, roster_by_name
from ..settings import resolved_model_for
from ..spawn import _reopen_refusal, spawn_session, detect_display
from ..textutil import split_names
from ..tmux_backend import tmux_host_pane

# Geçiş savunması: suffix'li girdiyi (hc58) base'e (hc) indirger. Saf base de eşleşir.
from ..session import _NAME_RE     # TEK kaynak (review R-1)


def register(sub):
    p = sub.add_parser("rc", help="session'ları öldür ve yeniden aç (Faz 2 handover)")
    p.add_argument("names", nargs="+", metavar="NAME",
                   help="base isimler (ör. hc hcr mo). Suffix'li girdi (hc58) de kabul → base'e indirgenir.")
    p.add_argument("--new", dest="fresh", action="store_true",
                   help="--new ile başlat (resume değil)")
    p.add_argument("--kill-first", action="store_true",
                   help="spawn'dan önce mevcut session'ı öldür")
    p.add_argument("--model", default=None,
                   help="model override (varsayılan: models.tsv)")
    p.add_argument("--permission-mode", default=None,
                   help="permission-mode override (varsayılan: provider'ın ilk seçeneği, ör. 'auto')")
    p.add_argument("--effort", default=None,
                   help="effort override (varsayılan: 'high' — provider'ın listesinde yoksa en yüksek seviye)")
    p.add_argument("--prompt", default=None, metavar="MSG",
                   help="opsiyonel ilk mesaj --new ile (varsayılan YOK → boş/idle başlar)")
    p.add_argument("--one-by-one", action="store_true",
                   help="proc görünene kadar bekle, sonra sonraki (rate-limit önlemi)")
    p.add_argument("--proc-wait", type=float, default=PROC_WAIT_SECONDS, metavar="SEC",
                   help="açılan sürecin görünmesi için bekleme; görünmezse hata sayılır (0 = denetleme; "
                        f"varsayılan: {PROC_WAIT_SECONDS:.0f}s)")
    p.add_argument("--grace", type=float, default=KILL_GRACE_SECONDS, metavar="SEC",
                   help=f"SIGKILL grace süresi (varsayılan: {KILL_GRACE_SECONDS:.0f}s)")
    p.add_argument("--kill-settle", type=float, default=3.0, metavar="SEC",
                   help="kill sonrası bridge deregister için bekleme (varsayılan: 3.0s)")
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--display", default=None)
    p.add_argument("--force", action="store_true",
                   help="konuşma kavramı olmayan (ör. shell) session'ları da kill+respawn et "
                        "(varsayılan: atlanır — bkz. handover.py Faz1'deki has_conversation() koruması)")
    p.set_defaults(func=run)


_PROMPT_READY_SECONDS = 60.0        # `--prompt`: açılan oturumun boş giriş kutusunu bekleme sınırı


def _confirm(pending, timeout: float) -> int:
    """Açılışı istenen oturumlar gerçekten açıldı mı; kayıtlar (`mark_started`, HEAD tabanı) YALNIZ açılana yazılır.
    `pending`: [(ad, cwd, mark_started argümanları ya da None, açılıştan sonra yazılacak ilk mesaj ya da None)].
    Dönen: açılmayan + ilk mesajı gitmeyen sayısı. `timeout` <= 0 = açılışı denetleme."""
    if not pending:
        return 0
    names = {p[0] for p in pending}
    opened = _wait_opened(names, timeout) if timeout > 0 else names
    errors = 0
    for name, cwd, started, prompt in pending:
        if name not in opened:
            print(f"  ✗ {name} açılmadı: süreç {timeout:.0f}s içinde görünmedi ya da hemen kapandı")
            errors += 1
            continue
        if started is not None:
            mark_started(name, **started)
        # Baseline: respawn sonrası HEAD'i kaydet → needs_ho doğru çalışsın (bash _repo_baseline_set)
        try:
            repo_baseline_set(cwd)
        except Exception:
            pass
        if prompt:
            reason = _send_first_prompt(name, "claude", prompt, _PROMPT_READY_SECONDS)
            if reason:
                print(f"  ✗ {name} açıldı ama mesaj gitmedi ({reason}); oturum açık, mesajı elle yazın")
                errors += 1
    return errors


def _run_inner(args, display, models, roster) -> int:
    errors = 0
    pending = []

    for full_name in split_names(args.names):
        # Tam eşleşme regex'ten ÖNCE denenir (2026-09-14 fix — CLI REGRESYON,
        # bkz. TODO.md): `_NAME_RE` tireli (`ancient-script-pipeline-fd`),
        # karmaşık altçizgili (`mtsyn20260910_concensusonmethod`) veya rakam
        # içeren kök (`agy2`) roster kayıtlarını yanlış parçalıyor/hiç
        # eşleştiremiyordu. roster zaten birebir o anahtarla kayıtlıysa
        # regex heuristiğine hiç gerek yok.
        rec = None if full_name in roster else get_instance(full_name)
        if full_name in roster or rec is not None:
            base = full_name
        elif AUTO_NAME_RE.match(full_name):
            # Base'e indirgemek instance'ı blueprint adıyla (cops20260918 → cops) yeniden doğururdu.
            print(f"  {full_name}: ne roster.tsv'de ne instance kaydında (instances.json) var")
            errors += 1
            continue
        else:
            # Girdiyi base'e indirge (hc58→hc, hc→hc). Suffix yok → isim = base.
            m = _NAME_RE.match(full_name)
            if not m:
                print(f"  {full_name}: isim parse edilemedi")
                errors += 1
                continue
            base = m.group(1)

        new_name = base   # suffix yok: session adı = base

        entry = roster.get(base)
        if not entry and rec is None:
            print(f"  {base}: roster.tsv'de bulunamadı")
            errors += 1
            continue
        cwd = entry.cwd if entry else rec["cwd"]
        cli = entry.cli if entry else rec["cli"]
        # cli spawn.py claude'a mı agy'ye mi göre komut kuracağını belirler — model
        # fallback'i de buna göre seçilmeli (agy'nin "claude-sonnet-4-6" id'si claude'unkiyle
        # AYNI YAZILIR ama İKİ AYRI CLI'nın kendi model listesindendir, tesadüfen çakışıyor —
        # bir sabitte birleştirmeye kalkışma).
        provider = get_provider(cli)

        # Faz1'in (handover.py) has_conversation() korumasının AYNISI: konuşma
        # kavramı olmayan provider'lar (ör. shell) için kill+respawn = mevcut
        # interaktif durumun (cwd, elle su/sudo girişi, çalışmakta olan uzun bir
        # komut) sessizce kaybı. rc bu kontrolü hiç yapmıyordu (TODO.md 2026-09-29,
        # kullanıcı: "do not handover shells", canlı `shell_node_a` kaybı riskiyle
        # gündeme geldi) — Faz1'den FARKLI olarak rc tek-tek elle çağrılan bir komut,
        # bilerek override edilebilmesi anlamlı: --force.
        if not provider.wants_handover_wrapup() and not args.force:
            print(f"  ⊘ konuşma yok: {base} ({cli}) — kill+respawn atlandı (mevcut interaktif "
                  f"durum sessizce kaybolurdu), bilerek yeniden başlatmak için --force ekleyin")
            continue

        stored_model = models.get(base) if entry else rec.get("model")
        model = args.model or resolved_model_for(provider, stored_model)
        permission_mode = args.permission_mode or provider.permission_modes()[0]
        effort = args.effort or default_handover_effort(provider)

        # C5: claude'da ilk mesaj açılan sürecin argv'sine girmez, oturum hazır olunca tmux'tan yazılır (`_confirm`).
        later = args.prompt if args.prompt and _defers_first_prompt(cli) else None
        spawn_args = dict(name=new_name, cwd=cwd, model=model, display=display, permission_mode=permission_mode,
                          effort=effort, force_new=args.fresh, prompt=None if later else args.prompt,
                          cli=cli)

        # 1. Kill — ÖNCE tam isim denenir (tek doğru hedef budur, base'e hiç bakılmaz);
        # yoksa base'e düşülür AMA birden fazla canlı proc AYNI base'e düşüyorsa
        # (coexistence-suffix) HİÇBİRİ öldürülmez/spawn edilmez, tam isim istenir —
        # web.py `_find_running_for_action`/close.py'nin 2026-09-14 fix'iyle AYNI desen;
        # buradaki eski flat `s.name==full_name or s.base==base` union'ı o fix'i hiç
        # görmemişti (rc --kill-first, en sık kullanılan Faz 2 respawn yolu).
        if args.kill_first:
            all_sessions = find_sessions(measure_cpu=False)
            exact = [s for s in all_sessions if s.name == full_name]
            if exact:
                procs = exact
            else:
                # Taban adla yalnız KENDİ kaydı olmayan (eski `hc58` tarzı) süreç bulunur: başka adla kayıtlı bir
                # oturum (instances.json ya da roster) ayrı bir kimliktir, `rc cops --kill-first` onu öldürmez (K-03).
                same_base = [s for s in all_sessions if s.base == base]
                base_matches = [s for s in same_base
                                if s.name == base or (get_instance(s.name) is None and s.name not in roster)]
                for s in same_base:
                    if s not in base_matches:
                        print(f"  ⊘ {s.name} (pid={s.pid}) kendi adıyla kayıtlı ayrı bir oturum, dokunulmadı")
                if len(base_matches) > 1:
                    names_str = ", ".join(s.name for s in base_matches)
                    print(f"  {full_name}: birden fazla çalışan session bu base'e ({base}) indirgeniyor "
                          f"({names_str}) — hangisi hedeflenecek belirsiz, tam isim kullanın, ATLANDI")
                    errors += 1
                    continue
                procs = base_matches
            # shell içinde elle açılmış CLI kapatılıp aynı adla yeniden açılmaz (ad kabuk oturumunun olabilir: `-A` ona bağlanır)
            inside = next((h for h in (tmux_host_pane(s.pid, s.name) for s in procs) if h), None)
            if inside is not None:
                print(f"  ⊘ {full_name}: {inside.session} içinde elle açılmış, atlandı")
                continue
            protected = ancestor_pids()
            self_hits = [s for s in procs if runs_inside(s, protected)]
            if self_hits:
                for s in self_hits:
                    print(f"  ⊘ self: {s.name} (pid={s.pid}) — bu komut onun içinden çalışıyor, atlandı")
                continue        # oturum hâlâ çalışıyor: aynı adla ikincisi açılmaz
            if procs:
                # Yeniden açılamayacak oturum öldürülmez (anahtar yok, tavan doldu, klasör silinmiş...).
                refusal = _reopen_refusal(spawn_session, **spawn_args)
                if refusal:
                    print(f"  ✗ {new_name}: yeniden açılamaz ({refusal}), kill edilmedi, ATLANDI")
                    errors += 1
                    continue
                kill_error = ""
                for s in procs:
                    if args.dry_run:
                        print(f"  [dry-run] kill {s.name} pid={s.pid}")
                    else:
                        print(f"  kill {s.name} pid={s.pid}...", end="", flush=True)
                        try:
                            result = kill_session_and_parent(s.pid, grace=args.grace, name=s.name,
                                                             create_time=scanned_at(s))
                        except Exception as e:      # noqa: BLE001  ör. AccessDenied: sıradaki adlar işlensin
                            kill_error = type(e).__name__
                            print(f" ✗ {kill_error}")
                            continue
                        print(f" {result}")
                        if result != "already_dead" and args.kill_settle > 0:
                            time.sleep(args.kill_settle)
                if kill_error:      # eskisi hâlâ canlı olabilir: aynı adla ikincisi açılmaz
                    print(f"  ✗ {new_name}: kapatılamadı ({kill_error}), yeniden açılmadı")
                    errors += 1
                    continue
            else:
                print(f"  {full_name}: zaten çalışmıyor")

        # 2. Spawn
        try:
            kind = spawn_session(dry_run=args.dry_run, **spawn_args)
        except Exception as e:      # noqa: BLE001  tek adın reddi toplu işi yarıda kesmesin
            print(f"  ✗ {new_name}: açılamadı ({str(e)[:200] if isinstance(e, ValueError) else type(e).__name__})")
            errors += 1
            continue
        print(f"  {new_name} → {kind}")
        if args.dry_run:
            if later:
                print("    [dry-run] ilk mesaj oturum hazır olunca tmux'tan yazılır (komut satırına girmez)")
            continue

        # 3. Doğrula: `spawn_session` pencereyi isteyip hemen döner, dönüşü "açıldı" demek değildir.
        # --one-by-one burada bekler (rate-limit önlemi), yoksa hepsi döngüden sonra birlikte beklenir.
        pending.append((new_name, cwd, None if rec is None else dict(
            cli=cli, model=model, permission_mode=permission_mode, effort=effort), later))
        if args.one_by_one:
            errors += _confirm(pending, args.proc_wait)
            pending = []

    errors += _confirm(pending, args.proc_wait)
    return errors


def run(args) -> int:
    display = args.display or detect_display()
    models = read_models()
    roster = roster_by_name()

    if args.dry_run:
        # Kuru koşu baştan önizleme kipinde: `--kill-first` süreç taraması `spawn_session`dan ÖNCE koşar ve
        # keşif (agy `extract_info` -> `_remember_agy_sid`) önizleme dışında öğrenilen sid'i diske yazardı.
        # guard.lock ALINMAZ: kuru koşu öldürmez/açmaz; kilit tutulurken 5 sn bekleyip düşmesin, kilit dosyası açılmasın.
        with preview.preview_only():
            return _run_inner(args, display, models, roster)

    # guard.lock: kill-first sırasında guard cron ile DUP spawn önle
    try:
        with guard_lock(timeout=5.0):
            errors = _run_inner(args, display, models, roster)
    except TimeoutError as e:
        print(f"✗ guard.lock alınamadı: {e}", file=sys.stderr)
        return 1

    return errors
