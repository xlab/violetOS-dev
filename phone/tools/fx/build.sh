#!/usr/bin/env bash
# fx, a coding agent: https://github.com/vercel-labs/fx
set -euo pipefail
/opt/zig-0.17.1/zig build -Dtarget=aarch64-linux-musl -Dcpu=cortex_a53 -Doptimize=ReleaseSmall --prefix "$PWD/out"
cp out/bin/fx "$OUT/"
