#!/usr/bin/env bash
# ncurses, which draws on terminals, as a static library for the tools that name it in "needs".
set -euo pipefail
# The phone has no terminfo files, so the terminals are compiled in, from this release's own
# list. A program on any other TERM says that it does not know it.
terminals=xterm-256color,xterm,tmux-256color,screen-256color,screen,linux,vt100,dumb
export CC="/opt/zig-0.17.1/zig cc -target aarch64-linux-musl" AR="/opt/zig-0.17.1/zig ar" RANLIB="/opt/zig-0.17.1/zig ranlib"
CFLAGS="-Os -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables" ./configure --prefix=/ \
  --enable-widec --disable-database --with-fallbacks="$terminals" \
  --without-shared --without-debug --without-ada --without-cxx-binding --without-manpages --without-progs --without-tests
make -j"$(nproc)" libs
make install.libs install.includes DESTDIR="${OUT%/bin}"
