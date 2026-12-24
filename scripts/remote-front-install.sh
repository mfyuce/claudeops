#!/usr/bin/env bash
# C10 (docs/rs-remote.md): uzak hosta (node_b, node_a) statik musl `copsd` kurar. SSH YOK: yerel panelin uzak kabuk kanalı
# (`/api/term/input`) üzerinden xz+base64 parçalarıyla aktarır.
#
#   scripts/remote-front-install.sh --host node_b --shell shell_node_b20261206              # KURU KOŞU (varsayılan): yalnız OKUR
#   scripts/remote-front-install.sh --host node_b --shell shell_node_b20261206 --apply      # gerçek kurulum (S10: SAHİP ONAYI şart)
#   scripts/remote-front-install.sh --self-test                                           # kanal olmadan xz/base64/sha256 turu
#
# Kuru koşu uzakta HİÇBİR şey yazmaz/başlatmaz: mimari, noexec, systemctl --user, iç port, web birimi ve `cops front on` PLANI
# okunur. `--apply` sırası: (1) aktar + sha256 doğrula + `--version` (2) uzak `front on --apply` (birim + drop-in + Python iç porta
# + restart) (3) sürüm rozeti dosyası + sağlık yoklaması. Geri dönüş: uzakta `front off --apply` (BU betik `--rollback` ile çağırır).
set -euo pipefail

HOST=""; SHELLN=""; APPLY=0; ROLLBACK=0; SELFTEST=0; CHUNK=${CHUNK:-1500}; PERCALL=${PERCALL:-8}
BIN="${COPSD_BIN:-$HOME/.cargo-target/rs-remote/x86_64-unknown-linux-musl/release/copsd}"
RSH="${RSH:-$HOME/.claude/claudeops/backups/gates/copsdev/rsh.py}"
PANEL="${PANEL:-http://127.0.0.1:8765}"
RDIR='$HOME/.claude/claudeops/bin'            # uzakta (tek tırnakla gönderilir, uzak kabuk açar)
INTERNAL="${INTERNAL:-127.0.0.1:28765}"

die() { echo "HATA: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
  case "$1" in
    --host) HOST="$2"; shift 2;; --shell) SHELLN="$2"; shift 2;; --bin) BIN="$2"; shift 2;;
    --apply) APPLY=1; shift;; --rollback) ROLLBACK=1; shift;; --self-test) SELFTEST=1; shift;;
    --chunk) CHUNK="$2"; shift 2;; --internal) INTERNAL="$2"; shift 2;;
    -h|--help) sed -n 2,13p "$0"; exit 0;; *) die "bilinmeyen bayrak: $1";;
  esac
done

[ -x "$BIN" ] || die "ikili yok: $BIN (rust/ altında: cargo build --release --target x86_64-unknown-linux-musl -p copsd)"
SHA=$(sha256sum "$BIN" | cut -d' ' -f1)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/rsremote.XXXXXX"); trap 'rm -rf "$WORK"' EXIT
xz -9e -T0 -c "$BIN" | base64 -w "$CHUNK" > "$WORK/b64"
NCH=$(wc -l < "$WORK/b64")

if [ "$SELFTEST" = 1 ]; then
  [ "$(base64 -d "$WORK/b64" | xz -dc | sha256sum | cut -d' ' -f1)" = "$SHA" ] || die "self-test: sha256 uyuşmadı"
  echo "self-test TAMAM: $NCH parça x <=$CHUNK karakter, sha256 $SHA"; exit 0
fi
[ -n "$HOST" ] && [ -n "$SHELLN" ] || die "--host ve --shell gerekli (rsh.py list ile bak)"

rr() { W="${W:-90}" timeout 200 python3 "$RSH" run "$HOST" "$SHELLN" "$1" 2>&1 | grep -v '^{' ; }

echo "== ikili: $BIN ($(stat -c %s "$BIN") bayt, sha256 ${SHA:0:16}…), $NCH parça, mod: $([ $APPLY = 1 ] && echo APPLY || echo KURU-KOŞU)"

# --- 0. uzak ön kontrol (YALNIZ OKUMA) ---
PRE='A=$(uname -m); echo "arch=$A"; echo "kernel=$(uname -r)"
[ "$A" = x86_64 ] || echo "ENGEL: mimari x86_64 değil (musl x86_64 ikilisi çalışmaz)"
D=$HOME/.claude/claudeops; M=$(findmnt -no OPTIONS -T "$D" 2>/dev/null || findmnt -no OPTIONS -T "$HOME")
case ",$M," in *,noexec,*) echo "ENGEL: $D noexec bağlı";; *) echo "noexec: yok";; esac
echo "sctl=$(systemctl --user is-system-running 2>&1)"; echo "linger=$(loginctl show-user $(id -u) -p Linger 2>&1)"
ss -ltn 2>/dev/null | grep -q ":'"${INTERNAL##*:}"' " && echo "ENGEL: iç port dolu '"$INTERNAL"'" || echo "iç port: boş"
echo "dis=$(df -Pm "$HOME" | tail -1 | tr -s " " | cut -d" " -f4) MB boş"
echo "web=$(systemctl --user cat claudeops-web.service 2>&1 | grep -E "^(ExecStart|WorkingDirectory)=" | cut -c1-160 | tr "\n" "|")"
echo "mevcut_copsd=$(ls -l $D/bin/copsd 2>&1 | cut -c1-80)"'
rr "$PRE"
# uzak cops `front` komutu: durum + PLAN (`--apply` YOK: yazmaz). Komut yoksa (eski checkout) burada görünür, kurulumdan önce git pull gerekir.
FRONTQ='cd $(systemctl --user cat claudeops-web.service | sed -n "s/^WorkingDirectory=//p" | head -1) && PY=$(systemctl --user cat claudeops-web.service | grep -o "[^ ]*python3 -m claudeops" | head -1 | cut -d" " -f1 | tr -d "\047") && echo "git=$(git log -1 --format=%h 2>&1 | head -1)" && { $PY -m claudeops front status 2>&1 | tail -12; echo "--- plan:"; $PY -m claudeops front on --bin "$HOME/.claude/claudeops/bin/copsd" --internal '"$INTERNAL"' 2>&1 | tail -14; }'
rr "$FRONTQ"

if [ "$APPLY" = 0 ]; then
  echo "== KURU KOŞU: yazılacaklar (uzakta HİÇBİR şey yapılmadı):"
  echo "   1. $NCH parça ($CHUNK karakter) -> $RDIR/copsd.new.b64 -> unxz -> copsd.new; sha256 ${SHA:0:16}… eşleşmeli"
  echo "   2. copsd.new --version; mv copsd.new copsd (eski copsd.prev); uzak 'front on' PLANI yukarıdan; --apply'da 'front on --apply --bin $RDIR/copsd'"
  echo "   3. rozet: $RDIR/copsd.version; sağlık: GET 127.0.0.1:8765/ -> 401 (sağlıklı) ; geri dönüş: $0 --host $HOST --shell $SHELLN --rollback --apply"
  exit 0
fi

# --- gerçek kurulum: yalnız --apply ---
API() { curl -s -H "Authorization: Bearer $(cat ~/.claude/claudeops/web.token)" -H 'Content-Type: application/json' "$PANEL$1" "${@:2}"; }
send() { API /api/term/input -d "$(jq -n --arg h "$HOST" --arg n "$SHELLN" --arg t "$1" '{host:$h,name:$n,text:$t}')" >/dev/null; }

if [ "$ROLLBACK" = 1 ]; then
  rr 'cd $(systemctl --user cat claudeops-web.service | sed -n "s/^WorkingDirectory=//p" | head -1) && PY=$(systemctl --user cat claudeops-web.service | grep -o "[^ ]*python3 -m claudeops" | head -1 | cut -d" " -f1 | tr -d "\047") && $PY -m claudeops front off --apply 2>&1 | tail -8'
  exit 0
fi

rr 'mkdir -p '"$RDIR"' && rm -f '"$RDIR"'/copsd.new.b64 && : > '"$RDIR"'/copsd.new.b64 && echo hazir'
i=0; batch=""
while IFS= read -r line; do
  batch+="printf '%s\n' '$line' >> $RDIR/copsd.new.b64"$'\n'; i=$((i+1))
  if [ $((i % PERCALL)) = 0 ]; then send "$batch"; batch=""; sleep 0.3; fi
  if [ $((i % 400)) = 0 ]; then echo "  gönderildi: $i/$NCH"; fi
done < "$WORK/b64"
[ -z "$batch" ] || send "$batch"
echo "== aktarım bitti, doğrulama"
GOT=$(W=120 rr 'cd '"$RDIR"' && echo "satir=$(wc -l < copsd.new.b64)" && base64 -d copsd.new.b64 | xz -dc > copsd.new && chmod 0755 copsd.new && echo "sha=$(sha256sum copsd.new | cut -d" " -f1)" && ./copsd.new --version')
echo "$GOT"
echo "$GOT" | grep -q "sha=$SHA" || die "sha256 UYUŞMADI; kurulum durduruldu (copsd.new silinmedi, incele)"
rr 'cd '"$RDIR"' && { [ -e copsd ] && cp -p copsd copsd.prev; mv copsd.new copsd; rm -f copsd.new.b64; ./copsd --version > copsd.version; echo "sha256=$(sha256sum copsd | cut -d" " -f1) built_by=rs-remote $(date -Is)" >> copsd.version; cat copsd.version; }'
echo "== uzak 'front on' (birim + drop-in + Python iç porta)"
W=150 rr 'cd $(systemctl --user cat claudeops-web.service | sed -n "s/^WorkingDirectory=//p" | head -1) && PY=$(systemctl --user cat claudeops-web.service | grep -o "[^ ]*python3 -m claudeops" | head -1 | cut -d" " -f1 | tr -d "\047") && $PY -m claudeops front on --apply --bin '"$RDIR"'/copsd --internal '"$INTERNAL"' 2>&1 | tail -15'
sleep 8
echo "== sağlık"
rr 'echo "http=$(curl -s -o /dev/null -w %{http_code} http://127.0.0.1:8765/)"; systemctl --user is-active claudeops-front.service claudeops-web.service'
