// What htop's configure would write for a static program on musl. Its repository has no
// configure, only what autoconf makes one from, and the builder image has no autoconf.
// Left out: libsensors, hwloc, delay accounting, capabilities, systemd, backtraces of other programs.
#define HTOP_LINUX
#define BUILD_STATIC 1
#define PACKAGE "htop"
#define VERSION "3.5.3"
#define COPYRIGHT "(C) 2004-2019 Hisham Muhammad. (C) 2020-2026 htop dev team."
#define PROCDIR "/proc"
#define CONFIGDIR "/.config"

#define _GNU_SOURCE 1
#define _XOPEN_SOURCE_EXTENDED 1
#define NCURSES_ENABLE_STDBOOL_H 1
#define MAJOR_IN_SYSMACROS 1
#define NDEBUG 1

#define HAVE_AFFINITY 1
#define HAVE_ATTR_ALLOC_SIZE 1
#define HAVE_ATTR_NONNULL 1
#define HAVE_ATTR_RETNONNULL 1
#define HAVE_BUILTIN_CTZ 1
#define HAVE_CLOCK_GETTIME 1
#define HAVE_FACCESSAT 1
#define HAVE_FSTATAT 1
#define HAVE_GETMOUSE 1
#define HAVE_LIBNCURSESW 1
#define HAVE_MEMFD_CREATE 1
#define HAVE_NCURSESW_CURSES_H 1
#define HAVE_NCURSESW_TERM_H 1
#define HAVE_OPENAT 1
#define HAVE_READLINKAT 1
#define HAVE_SCHED_GETSCHEDULER 1
#define HAVE_SCHED_SETSCHEDULER 1
#define HAVE_SET_ESCDELAY 1
#define HAVE_STRCHRNUL 1
#define HAVE_STRNLEN 1
#define HAVE_SYS_UTSNAME_H 1
