#!/usr/bin/env bash
# toybox, the usual small commands in one program: https://landley.net/toybox
# Each has a file of its own too, so that programs find it. The shell uses those for
# what it does not do itself.
set -euo pipefail
{
  tr -s ' \n' '\n\n' <"$RECIPE/commands.txt" | tr a-z A-Z | sed 's/.*/CONFIG_&=y/'
  echo CONFIG_TOYBOX=y CONFIG_TOYBOX_HELP=y CONFIG_TOYBOX_FLOAT=y | tr ' ' '\n'
} >wanted.config
make allnoconfig KCONFIG_ALLCONFIG=wanted.config
# It looks for its compiler as one program.
printf '#!/bin/sh\nexec /opt/zig-0.17.1/zig cc -target aarch64-linux-musl "$@"\n' >cc.sh
chmod +x cc.sh
export CC=$PWD/cc.sh HOSTCC=clang STRIP=llvm-strip
# The phone loads code and data only when they are 64 KiB apart.
make toybox LDFLAGS="--static -Wl,-z,max-page-size=65536"
cp toybox "$OUT/"
for name in $(cat "$RECIPE/commands.txt"); do
  printf '#!/apps/vsh/toybox\n' >"$OUT/$name"
done
