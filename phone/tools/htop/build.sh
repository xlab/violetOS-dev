#!/usr/bin/env bash
# htop, the processes and what they use: https://htop.dev
set -euo pipefail
ncurses=$TOOLS/ncurses
cp "$RECIPE/config.h" .
# What Makefile.am takes for Linux without the parts that config.h leaves out.
sources=$(ls ./*.c linux/*.c generic/{gettime,hostname,uname}.c zfs/*.c | grep -v -e pcp-htop -e BacktraceScreen -e LibNl)
# The phone loads code and data only when they are 64 KiB apart.
/opt/zig-0.17.1/zig cc -target aarch64-linux-musl -std=c99 -Os -flto -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables \
  -DHAVE_CONFIG_H -DSYSCONFDIR='"/etc"' -I. -Ilinux -I"$ncurses/include" \
  $sources -o "$OUT/htop" -L"$ncurses/lib" -lncursesw \
  -static -s -Wl,--gc-sections -Wl,-z,max-page-size=65536
