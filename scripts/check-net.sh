#!/usr/bin/env bash
# Asks a deployed network service for a connection to the internet, as the page of SITE would.
#
#   scripts/check-net.sh https://net.violetos.dev https://violetos.dev
set -euo pipefail

service=$1
site=$2

# The first deployment makes the service's name. Cloudflare's resolver knows it at once; this machine's may remember for
# half an hour that it did not exist.
ask() { curl -sS --http1.1 --doh-url https://cloudflare-dns.com/dns-query "$@"; }

# Without the page's subprotocol the WebSocket opens when the TCP connection behind it does. curl then waits for data
# until its time is up.
connect() {
  ask -o /dev/null -w '%{http_code}' --max-time 30 --speed-limit 1 --speed-time 5 \
    -H "Origin: $1" -H 'Connection: Upgrade' -H 'Upgrade: websocket' \
    -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' \
    "$service/tcp?host=example.com&port=443" 2>/dev/null || true
}

ask --fail --retry 12 --retry-delay 10 --retry-all-errors "$service/health"
echo
# A new container's image takes a while to reach the place where it runs.
for try in $(seq 20); do
  status=$(connect "$site")
  [ "$status" = 101 ] && break
  echo "try $try: a connection to example.com gives HTTP $status"
  sleep 10
done
[ "$status" = 101 ] || { echo "WRONG $service opens no connections"; exit 1; }
echo "ok    $service opens a connection to example.com for $site"
status=$(connect https://example.com)
[ "$status" = 403 ] || { echo "WRONG $service answers another page with HTTP $status, expected 403"; exit 1; }
echo "ok    $service refuses other pages"
