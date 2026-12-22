#!/usr/bin/env bash
# Builds the programs that go into the image beside the shell: packs/tools/NAME
# for every phone/tools/NAME, or for those named. `make pack` puts them in.
#
#   scripts/builder-image.sh --run scripts/build-tools.sh [NAME...]
#
# A tool is a folder with
#
#   tool.json   version, source (a git repository), commit, licenses (files there)
#   *.patch     changes for the phone, applied in order
#   build.sh    builds the sources in the current folder for aarch64-linux-musl,
#               static, and copies its programs to $OUT, or scripts for programs
#               in /apps/vsh; $RECIPE is the tool's folder
#
#   TOOLS_CACHE   where sources and the compilers' caches stay (packs/tools/.cache)
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
cache=${TOOLS_CACHE:-$root/packs/tools/.cache}
mkdir -p "$cache"
cache=$(cd "$cache" && pwd)
export ZIG_GLOBAL_CACHE_DIR=$cache/zig

[ $# -gt 0 ] || set -- $(cd phone/tools && ls -d */ | tr -d /)
for name; do
  export RECIPE=$root/phone/tools/$name
  [ -f "$RECIPE/tool.json" ] || { echo "no tool $name in phone/tools" >&2; exit 1; }
  # What a built tool was made from: the same recipe is not built again.
  recipe=$(cd "$RECIPE" && cat tool.json build.sh $(ls | grep -v -e '^tool.json$' -e '^build.sh$') | sha256sum | cut -d' ' -f1)
  built=$root/packs/tools/$name
  if [ "$(cat "$built/recipe" 2>/dev/null)" = "$recipe" ]; then
    echo "$name is built"
    continue
  fi

  field() { jq -er ".$1" "$RECIPE/tool.json"; }
  sources=$cache/$name
  commit=$(field commit)
  [ -d "$sources/.git" ] || git init -q "$sources"
  # The commit's name is the checksum of all that is in it.
  git -C "$sources" cat-file -e "$commit^{commit}" 2>/dev/null || git -C "$sources" fetch -q --depth 1 "$(field source)" "$commit"
  git -C "$sources" -c advice.detachedHead=false checkout -qf "$commit"
  git -C "$sources" clean -qfdx
  for patch in "$RECIPE"/*.patch; do
    [ ! -f "$patch" ] || git -C "$sources" apply "$patch"
  done

  echo "building $name $(field version)"
  fresh=$(mktemp -d "$cache/.$name.XXXXXX")
  mkdir "$fresh/bin"
  (cd "$sources" && OUT=$fresh/bin "$RECIPE/build.sh")
  {
    echo "$name $(field version), from $(field source) at $commit"
    [ -z "$(ls "$RECIPE" | grep '\.patch$')" ] || echo "Changed for this phone by the patches in phone/tools/$name."
    echo
    jq -r '.licenses[]' "$RECIPE/tool.json" | while read -r file; do cat "$sources/$file"; echo; done
  } >"$fresh/NOTICE"
  echo "$recipe" >"$fresh/recipe"
  chmod 755 "$fresh"
  rm -rf "$built"
  mv "$fresh" "$built"
  ls -l "$built/bin" | sed 30q
done
