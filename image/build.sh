#!/usr/bin/env bash
# Builds VioletOS's QEMU image. Runs in the builder image, started by
# scripts/build-image.sh, with
#
#   /src    the VioletOS sources, read-only
#   /image  this folder, read-only
#   /work   the build's cache: a copy of the sources, Cargo's packages, everything built
#   /out    where the finished files go
#
# Runs as the user who started it, who is unknown in here.
set -euo pipefail

: "${VIOLET_BASE_COMMIT:?}"
tree=/work/VioletOS
tools=/opt/violetos

exec 9>/work/.lock
flock -n 9 || { echo "waiting for another build with this cache"; flock 9; }

# By content and without the times: what did not change stays built, also when
# the sources are a fresh checkout and only the cache is old.
mkdir -p "$tree/build/downloads" "$tree/build/sel4/downloads" /work/home
rsync -rlp --checksum --delete --exclude=/.git --exclude=/build /src/ "$tree/"
cd "$tree"

cp --update=none "$tools"/archives/downloads/* build/downloads/
cp --update=none "$tools"/archives/sel4/downloads/* build/sel4/downloads/

# `make setup` installs the kernel build's Python packages, unless they are there.
venv=build/sel4/venv
if cmp -s tools/requirements-sel4.txt "$tools/requirements-sel4.txt"; then
  [ -L "$venv/bin" ] || rm -rf "$venv"
  mkdir -p "$venv"
  ln -sfn "$tools"/venv/{bin,lib,pyvenv.cfg} "$venv/"
else
  echo "tools/requirements-sel4.txt is not the builder image's: installing its packages" >&2
  [ ! -L "$venv/bin" ] || rm -rf "$venv"
fi

rust=$(dirname "$(rustup which --toolchain 1.91.1 rustc)")
export PATH="$rust:$PATH" HOME=/work/home CARGO_HOME=/work/home/.cargo
export VIOLET_ARCH=aarch64 RUSTC="$rust/rustc" VIOLET_HOST_RUSTC="$rust/rustc"
VIOLET_LADYBIRD_RUSTC=$(rustup which --toolchain 1.98.0 rustc)
export VIOLET_LADYBIRD_RUSTC VIOLET_SSL_CERTS=/etc/ssl/certs/ca-certificates.crt

# The kernel's sources are patched in place, and the patches only fit untouched
# ones: a cache from another version of VioletOS would stop the build.
rm -rf build/sel4/qemu-aarch64/upstream
python3 -c 'import pathlib, runpy
kernel = runpy.run_path("kernel/sel4/build.py")
kernel["source"](kernel["KERNEL"], pathlib.Path("build/sel4/qemu-aarch64/upstream").resolve())'

# The image has Python only when it was built before. It would name the minute it
# was built in, and no two images would be the same.
SOURCE_DATE_EPOCH=0 python3 tools/build_python.py ensure
make qemu-image

python3 /image/finish.py "$tree" /out
