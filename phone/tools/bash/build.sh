#!/usr/bin/env bash
# GNU bash, with its own readline: https://www.gnu.org/software/bash
set -euo pipefail
export CC="/opt/zig-0.17.1/zig cc -target aarch64-linux-musl" AR="/opt/zig-0.17.1/zig ar" RANLIB="/opt/zig-0.17.1/zig ranlib"
ncurses=$TOOLS/ncurses
# These are in the repository. Older than what they come from, make would want autoconf and bison.
touch configure y.tab.c y.tab.h
# Static programs for the phone run here too, so configure tries things for real, and says job
# control is there because it is. Only /dev here is not the phone's: bash does /dev/stdout and
# the like itself. Without confstr() it looks where path.patch says for `command -p`, which would
# be /bin and /usr/bin. The phone loads code and data only when they are 64 KiB apart.
CFLAGS="-Os -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables" CPPFLAGS="-I$ncurses/include/ncursesw" \
LDFLAGS="-static -s -L$ncurses/lib -Wl,--gc-sections -Wl,-z,max-page-size=65536" \
bash_cv_dev_fd=standard bash_cv_dev_stdin=absent ac_cv_func_confstr=no \
  ./configure --build=aarch64-unknown-linux-musl --with-curses --without-bash-malloc --disable-nls
grep -q '^#define JOB_CONTROL 1' config.h || { echo "bash would have no job control" >&2; exit 1; }
make -j"$(nproc)" bash
cp bash "$OUT/"
