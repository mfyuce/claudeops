"""`stuck` — stuck session'ları tespit et, opsiyonel olarak kurtar.

Stuck = son transkript girişi user mesajı + CPU < 2%.

Kullanım:
  py/cops stuck               # stuck olanları listele
  py/cops stuck --recover     # stuck olanları kill + resume ile kurtar
  py/cops stuck --recover --dry-run
  py/cops stuck --base=hc     # sadece hc session'ını kontrol et
"""
from __future__ import annotations
from ..discovery import find_sessions
from ..guard import PROC_WAIT_SECONDS, _NOT_OPENED, _wait_opened, guard_lock
from ..stuck import find_stuck, recover_stuck, STUCK_CPU_THRESHOLD
from ..spawn import detect_display


def register(sub):
    p = sub.add_parser("stuck", help="stuck session'ları tespit et (son=user + düşük CPU)")
    p.add_argument("--recover", action="store_true",
                   help="stuck olanları kill+resume ile kurtar")
    p.add_argument("--dry-run", action="store_true",
                   help="--recover ile: sadece göster, yapma")
    p.add_argument("--base", default=None, metavar="NAME",
                   help="sadece bu taban ismi kontrol et (ör. hc)")
    p.add_argument("--no-cpu", action="store_true",
                   help="CPU ölçmeden hızlı kontrol (daha az güvenilir)")
    p.add_argument("--display", default=None)
    p.add_argument("--grace", type=float, default=8.0, metavar="SEC")
    p.set_defaults(func=run)


def _recover_fresh(info, display, args) -> str:
    """Tek oturumu `guard_lock` altında, TAZE kararla kurtarır. Liste taraması toplu kurtarmada dakikalar öncesinden
    kalabilir: oturum bu arada cevap vermiş, kapanmış ya da başka pid'le yeniden açılmış olabilir (panelin
    `_recheck_targets` deseni). Kilit guard/panel ile aynı anda öldürme-açmayı önler; oturum başına alınır."""
    old = info.session
    try:
        with guard_lock(timeout=5.0):
            now = [s for s in find_sessions(measure_cpu=not args.no_cpu) if s.name == old.name]
            if not now:
                return "skipped: oturum artık çalışmıyor"
            if len(now) > 1:
                return "skipped: aynı adla birden fazla oturum çalışıyor"
            if now[0].pid != old.pid:
                return "skipped: oturum bu arada yeniden açılmış"
            fresh = find_stuck(now)
            if not fresh:
                return "skipped: oturum artık takılı değil"
            return recover_stuck(fresh[0], display=display, grace=args.grace)
    except TimeoutError as e:
        return f"skipped: {e}"


def run(args) -> int:
    sessions = find_sessions(measure_cpu=not args.no_cpu)
    if args.base is not None:
        sessions = [s for s in sessions if s.base == args.base]

    stuck_list = find_stuck(sessions)

    if not stuck_list:
        print(f"✓ stuck session yok (CPU eşiği: {STUCK_CPU_THRESHOLD}%, "
              f"{len(sessions)} session kontrol edildi)")
        return 0

    print(f"⚠ {len(stuck_list)} stuck session (son=user, CPU<{STUCK_CPU_THRESHOLD}%):")
    print(f"{'NAME':<13}{'PID':>8}  {'CPU%':>6}  {'CLI':>10}")
    print("-" * 55)
    for info in stuck_list:
        s = info.session
        print(f"{s.name:<13}{s.pid:>8}  {s.cpu:>6.1f}  {s.cli:>10}")

    if not args.recover:
        print()
        print("  Kurtarmak için: py/cops stuck --recover [--dry-run]")
        return 1  # stuck var = hata kodu

    # Recovery
    display = args.display or detect_display()
    print()
    errors = 0
    pending = []
    for info in stuck_list:
        prefix = "[dry-run] " if args.dry_run else ""
        print(f"  {prefix}{info.session.name} pid={info.session.pid}...",
              end="", flush=True)
        try:
            if args.dry_run:        # kuru koşu öldürmez/açmaz: kilit alınmaz
                result = recover_stuck(info, display=display, grace=args.grace, dry_run=True)
            else:
                result = _recover_fresh(info, display, args)
        except Exception as e:      # noqa: BLE001  ör. AccessDenied: sıradaki oturumlar kurtarılsın
            result = f"error: {type(e).__name__}"
        print(f" {result}")
        if result.startswith("recovered"):
            pending.append(info.session.name)
        elif result != "dry-run":
            errors += 1     # yalnız "recovered (...)" | "dry-run" başarı; "skipped: ..." (dokunulmadı) ve her başka değer hata

    # `spawn_session` pencereyi isteyip hemen döner, dönüşü "açıldı" demek değildir: hepsi birlikte süreçten doğrulanır.
    if pending:
        opened = _wait_opened(pending, PROC_WAIT_SECONDS)
        for name in pending:
            if name not in opened:
                print(f"  ✗ {name} açılmadı: {_NOT_OPENED}")
                errors += 1

    return errors
