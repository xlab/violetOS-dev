#!/bin/sh
# Builds the phone's shell, phone/vsh, for AArch64 Linux (musl), as a static
# position-independent program. scripts/pack.mjs puts it into the image.
#
#   rustup target add aarch64-unknown-linux-musl --toolchain stable    (once)
#   scripts/build-vsh.sh
#
# RUSTUP_TOOLCHAIN names another toolchain than "stable": the builder image has its own.
set -eu
cd "$(dirname "$0")/../phone/vsh"

TARGET=aarch64-unknown-linux-musl
# By path: a cargo from Homebrew comes first on some machines and has no such target.
CHANNEL="${RUSTUP_TOOLCHAIN:-stable}"
TOOLCHAIN="$(dirname "$(dirname "$(rustup which --toolchain "$CHANNEL" rustc)")")"
HOST="$("$TOOLCHAIN/bin/rustc" -vV | sed -n 's/^host: //p')"
CRT="$TOOLCHAIN/lib/rustlib/$TARGET/lib/self-contained"
[ -f "$CRT/rcrt1.o" ] || { echo "no $TARGET: rustup target add $TARGET --toolchain $CHANNEL" >&2; exit 1; }

# rustc has no static-PIE mode for musl, so the link is spelled out. The phone
# loads code and data only when they are 64 KiB apart, and its cores have no LSE
# atomics, nor the probe for them.
FLAGS=""
add() {
  for flag in "$@"; do FLAGS="${FLAGS:+$FLAGS$(printf '\037')}$flag"; done
}
add -Clinker-flavor=ld.lld -Ctarget-cpu=cortex-a53 -Ctarget-feature=-outline-atomics
add -Crelocation-model=pic -Clink-self-contained=no "--remap-path-prefix=$HOME=~"
for argument in -pie --no-dynamic-linker -static -z text -z relro -z max-page-size=65536 \
  "$CRT/rcrt1.o" "$CRT/crti.o" "$CRT/crtbeginS.o" "-L$CRT" "$CRT/crtendS.o" "$CRT/crtn.o"; do
  add "-Clink-arg=$argument"
done

export RUSTC="$TOOLCHAIN/bin/rustc" CARGO_ENCODED_RUSTFLAGS="$FLAGS"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TOOLCHAIN/lib/rustlib/$HOST/bin/rust-lld"
"$TOOLCHAIN/bin/cargo" build --release --locked --target "$TARGET"
ls -l "target/$TARGET/release/vsh"
