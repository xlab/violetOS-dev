#!/usr/bin/env bash
# Builds the programs that go into the image beside the shell: packs/tools/NAME
# for every phone/tools/NAME, or for those named. `make pack` puts them in.
#
#   scripts/builder-image.sh --run scripts/build-tools.sh [NAME...]
#
# A tool is a folder with
#
#   tool.json   version, source (a git repository), commit, licenses (files there),
#               needs: tools that are built first, such as a library,
#               publish_source: true when the license asks that the source is offered
#               too, as the GPL does, or when such a program contains the tool, and
#               app: {title, caps} when its one program NAME is not one for the shell
#               but an app on Home, with these permissions of VioletOS
#   *.patch     changes for the phone, applied in order
#   build.sh    builds the sources in the current folder for aarch64-linux-musl,
#               static, and copies its programs to $OUT, or scripts for programs
#               in /apps/vsh; $RECIPE is the tool's folder, and $TOOLS/NAME what
#               the tool NAME gave: its bin, and for a library lib and include
#
#   TOOLS_CACHE   where sources and the compilers' caches stay (packs/tools/.cache)
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
cache=${TOOLS_CACHE:-$root/packs/tools/.cache}
mkdir -p "$cache"
cache=$(cd "$cache" && pwd)
export ZIG_GLOBAL_CACHE_DIR=$cache/zig TOOLS=$root/packs/tools

[ $# -gt 0 ] || set -- $(cd phone/tools && ls -d */ | tr -d /)
names=()
for name; do
  [ -f "phone/tools/$name/tool.json" ] || { echo "no tool $name in phone/tools" >&2; exit 1; }
  names+=($(jq -r '.needs[]?' "phone/tools/$name/tool.json") "$name")
done
for name in $(printf '%s\n' "${names[@]}" | awk '!seen[$0]++'); do
  export RECIPE=$root/phone/tools/$name
  # What a built tool was made from: the same recipe is not built again.
  recipe=$({
    cd "$RECIPE"
    cat tool.json build.sh $(ls | grep -v -e '^tool.json$' -e '^build.sh$')
    for need in $(jq -r '.needs[]?' tool.json); do cat "$TOOLS/$need/recipe"; done
  } | sha256sum | cut -d' ' -f1)
  built=$TOOLS/$name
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
  fresh=$(mktemp -d "$cache/.$name.XXXXXX")
  mkdir "$fresh/bin"
  if [ "$(jq -r .publish_source "$RECIPE/tool.json")" = true ]; then
    # As it was fetched, with the recipe beside it. The same recipe gives the same file.
    title=$name-$(field version)
    whole=$fresh/whole/$title-${recipe:0:12}
    mkdir -p "$whole/$title" "$whole/phone/tools" "$whole/scripts" "$whole/image" "$fresh/source"
    (cd "$sources" && tar -cf - --exclude=./.git .) | tar -xf - -C "$whole/$title"
    cp -R "$RECIPE" "$whole/phone/tools/"
    cp scripts/build-tools.sh scripts/builder-image.sh "$whole/scripts/"
    cp -R image/builder "$whole/image/"
    tar -C "$fresh/whole" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --mode=u=rwX,go=rX -cf - "${whole##*/}" |
      gzip -9n >"$fresh/source/${whole##*/}.tar.gz"
    rm -rf "$fresh/whole"
  fi
  for patch in "$RECIPE"/*.patch; do
    [ ! -f "$patch" ] || git -C "$sources" apply "$patch"
  done

  echo "building $name $(field version)"
  (cd "$sources" && OUT=$fresh/bin "$RECIPE/build.sh")
  {
    echo "$name $(field version), from $(field source) at $commit"
    [ -z "$(ls "$RECIPE" | grep '\.patch$')" ] || echo "Changed for this phone by the patches in phone/tools/$name."
    echo "phone/tools/$name of https://github.com/xlab/violetOS-dev has the script that builds it."
    echo
    jq -r '.licenses[]' "$RECIPE/tool.json" | while read -r file; do cat "$sources/$file"; echo; done
  } >"$fresh/NOTICE"
  echo "$recipe" >"$fresh/recipe"
  chmod 755 "$fresh"
  rm -rf "$built"
  mv "$fresh" "$built"
  ls -l "$built/bin" | sed 30q
done
