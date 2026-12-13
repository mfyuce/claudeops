#!/usr/bin/env bash
# C8a parite kapısı: `cargo test`ten ÖNCE bütün `parity/c8a_*.py` üreticilerini GERÇEK Python'la yeniden koşturur ve
#  (1) üretici kırmızıysa (kapsanmayan dal, istisna) durur,
#  (2) `fixtures/c8a` git'teki hâlinden farklıysa durur: vektörler bayat (Python değişti ya da üretici değişip vektör commit'lenmedi),
#  (3) `parity/map.py --check` (eşleme bloğu güncel, EKSİK satır yok) temiz değilse durur,
#  (4) `--test` verilirse sonra `cargo test -p cops-steward-core --test parity` koşar.
# Üreticiler `-I` OLMADAN koşar: `web_steward` içe aktarımı kullanıcı site-paketindeki `websockets`i ister. Üreticiler belirlenimlidir
# (`PYTHONHASHSEED=0` ile iki koşu aynı bayt); her biri yalıtılmış geçici dizinde çalışır, `~/.claude` ve ağa dokunmaz.
# Kullanım: parity/c8a_gate.sh [--test] [dilim...]   (dilim: keepwarm, tickctx, ...; boş = hepsi)
set -euo pipefail
crate="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$crate"
run_test=0
slices=()
for a in "$@"; do
  case "$a" in
    --test) run_test=1 ;;
    -h|--help) sed -n '2,10p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) slices+=("$a") ;;
  esac
done
if [ ${#slices[@]} -eq 0 ]; then
  for f in parity/c8a_*.py; do s="${f#parity/c8a_}"; slices+=("${s%.py}"); done
fi
fail=0
for s in "${slices[@]}"; do
  f="parity/c8a_$s.py"
  [ -f "$f" ] || { echo "KAPI: üretici yok: $f" >&2; exit 2; }
  # PYTHONHASHSEED=0: küme/sözlük yineleme sırası (nowork, usage_poll) koşudan koşuya değişmesin
  if ! out="$(PYTHONHASHSEED=0 python3 "$f" 2>&1)"; then
    echo "KAPI: üretici kırmızı: $f" >&2
    printf '%s\n' "$out" | tail -5 >&2
    fail=1
  else
    printf '%-28s %s\n' "$s" "$(printf '%s\n' "$out" | head -1 | cut -c1-90)"
  fi
done
[ "$fail" -eq 0 ] || exit 1
stale="$(git status --porcelain -- fixtures/c8a)"
if [ -n "$stale" ]; then
  echo "KAPI: fixtures/c8a git'tekinden farklı (bayat ya da commit'lenmemiş vektör):" >&2
  printf '%s\n' "$stale" >&2
  exit 1
fi
python3 parity/map.py --check | tail -1
if [ "$run_test" -eq 1 ]; then
  cargo test -p cops-steward-core --test parity
fi
echo "KAPI: temiz"
