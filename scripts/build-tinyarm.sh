#!/bin/sh
# Builds TinyARM for the browser from vendor/tinyarm and puts it in webapp/public/vm.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
source=${TINYARM_DIR:-$root/vendor/tinyarm}
out=$root/webapp/public/vm
zig=${ZIG:-$([ -x /opt/zig-0.17.0/zig ] && echo /opt/zig-0.17.0/zig || echo zig)}

(cd "$source" && "$zig" build web -Doptimize=ReleaseFast)
mkdir -p "$out/browser_wasi_shim"
cp "$source"/zig-out/web/browser_wasi_shim/*.js "$out/browser_wasi_shim/"
cp "$source"/zig-out/web/tinyarm-jit.js "$source"/zig-out/web/tinyarm-cpu-worker.js "$source"/zig-out/web/tinyarm.wasm "$out/"
commit=$(git -C "$source" describe --always)
# Not docs: Git LFS keeps an archive there, which is a changed file to a Git without LFS.
git -C "$source" diff --quiet HEAD -- . ':!docs' || commit=$commit-dirty
printf '{"commit":"%s","bytes":%s}\n' "$commit" \
  "$(wc -c < "$out/tinyarm.wasm" | tr -d ' ')" > "$out/tinyarm-build.json"
cat "$out/tinyarm-build.json"
