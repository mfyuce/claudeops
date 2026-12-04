#!/usr/bin/env bash
# cops-rs'i derle, <durum dizini>/bin'e kur ve devir için bin/cops-py bağını ana checkout'un py/cops'una yaz.
# Bağ yoksa cops-rs bilinmeyen komutu Python'a devredemez (çıkış 125). PATH'e ve canlı servislere dokunmaz.
set -euo pipefail
core="$(cd "$(dirname "$0")/.." && pwd)"
# worktree'den koşulsa da bağ ana checkout'a gider (worktree silinebilir)
main="$(cd "$core" && cd "$(git rev-parse --git-common-dir)/.." && pwd)"
state="${CLAUDEOPS_DIR:-$HOME/.claude/claudeops}"
case "$state" in /*) ;; *) echo "CLAUDEOPS_DIR mutlak olmalı: $state" >&2; exit 1 ;; esac
[ -x "$main/py/cops" ] || { echo "yok ya da çalıştırılamaz: $main/py/cops" >&2; exit 1; }
cargo install --quiet --locked --offline --force --no-track --root "$state" --path "$core/rust/crates/cops-cli" --bin cops-rs
ln -sfn "$main/py/cops" "$state/bin/cops-py"
echo "kuruldu: $state/bin/cops-rs (devir: $state/bin/cops-py -> $main/py/cops)"
