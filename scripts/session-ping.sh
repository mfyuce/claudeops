#!/usr/bin/env bash
# Periyodik iş yardımcısı: adı <ön ek> ile başlayan YEREL oturuma bir metin dosyasının içeriğini yazar (panel /api/term/input).
# Kullanım: session-ping.sh <ön-ek> <metin-dosyası> [--start-name AD]
#   Oturum yoksa ve --start-name verildiyse AD'yi taze açar (Sonnet 5.5 medium), açılmasını bekler, sonra yazar.
#   Oturum 'busy' ise atlar (çıkış 0). Token argv'ye girmez (curl -K stdin). `cops periodic add <id> command=...` ile çalışır.
set -euo pipefail
prefix=${1:?ön ek}; file=${2:?metin dosyası}; shift 2
start_name=""
[ "${1:-}" = "--start-name" ] && start_name=${2:?ad}
tokf="$HOME/.claude/claudeops/web.token"; base="http://127.0.0.1:8765"
api() {  # yöntem yol [json]
    local m=$1 p=$2 d=${3:-}
    if [ -n "$d" ]; then printf 'header = "Authorization: Bearer %s"\nheader = "Content-Type: application/json"\n' "$(cat "$tokf")" | curl -s -m 60 -K - -X "$m" -d "$d" "$base$p"
    else printf 'header = "Authorization: Bearer %s"\n' "$(cat "$tokf")" | curl -s -m 60 -K - -X "$m" "$base$p"; fi
}
find_sess() {  # yalnız ÇALIŞAN (running) oturum; roster satırları (running=false) sayılmaz
    api GET /api/status | jq -c --arg p "$prefix" '[.sessions[] | select(.running==true and (.host==null or .host=="" or .host=="local") and (.name|startswith($p)))][0] // empty'; }
s=$(find_sess)
if [ -z "$s" ]; then
    [ -n "$start_name" ] || { echo "oturum yok ($prefix*), atlandı"; exit 0; }
    api POST /api/start "$(jq -nc --arg n "$start_name" '{name:$n,model:"claude-sonnet-5-5",effort:"medium",fresh:true}')" >/dev/null
    for _ in $(seq 1 18); do /usr/bin/sleep 5; s=$(find_sess); [ -n "$s" ] && break; done
    [ -n "$s" ] || { echo "oturum açılamadı: $start_name" >&2; exit 1; }
    /usr/bin/sleep 20
fi
name=$(jq -r .name <<<"$s")
if [ "$(jq -r '.busy // false' <<<"$s")" = "true" ]; then echo "$name meşgul, atlandı"; exit 0; fi
r=$(api POST /api/term/input "$(jq -nc --arg n "$name" --rawfile t "$file" '{name:$n,text:$t}')")
echo "$name: $r"
