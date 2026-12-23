#!/usr/bin/env bash
# Asks a deployed site for what a browser needs before it can start the phone.
#
#   scripts/check-site.sh https://violetos.dev https://cdn.violetos.dev/packs
set -euo pipefail

site=$1
packs=$2
failed=0

# header NAME PATTERN URL [CURL ARG...]
header() {
  local name=$1 pattern=$2 url=$3 value
  shift 3
  value=$(curl -sS --fail --retry 5 --retry-all-errors --max-time 60 -o /dev/null -D - "$@" "$url" | tr -d '\r' | sed -n "s/^$name: //Ip" | tail -1) || true
  if [[ $value =~ $pattern ]]; then
    echo "ok    $url  $name: $value"
  else
    echo "WRONG $url  $name: ${value:-(none)}, expected $pattern"
    failed=1
  fi
}

for path in / /vm/vm-worker.js /vm/tinyarm.wasm; do
  header cross-origin-opener-policy '^same-origin$' "$site$path"
  header cross-origin-embedder-policy '^require-corp$' "$site$path"
done
header content-type '^application/wasm' "$site/vm/tinyarm.wasm"

manifest=$packs/violetos/manifest.json
header access-control-allow-origin '^(\*|'"$site"')$' "$manifest" -H "Origin: $site"
for file in $(curl -sS --fail "$manifest" | jq -r '.images[].file'); do
  header access-control-allow-origin '^(\*|'"$site"')$' "$packs/violetos/$file" -H "Origin: $site" -H 'Accept-Encoding: br'
  header content-encoding '^br$' "$packs/violetos/$file" -H 'Accept-Encoding: br'
  header cache-control 'immutable' "$packs/violetos/$file"
done
# The GPL's sources belong to the image: without them it may not be there either.
for file in $(curl -sS --fail "$manifest" | jq -r '.sources[]?'); do
  header content-type '^application/gzip$' "$packs/violetos/$file" --head
done
exit "$failed"
