#!/usr/bin/env bash
# Builds the phone's image from VioletOS's sources, in the builder image
# (scripts/builder-image.sh): packs/source/built, which `make pack` then uses.
#
#   scripts/build-image.sh
#
#   VIOLETOS_TREE        the sources (./VioletOS), a git checkout; they are only read
#   IMAGE_CACHE          what the build keeps for the next one: the name of a Docker
#                        volume or the path of a folder (violetos-image)
#   IMAGE_CPUS           how many processors it may use (all of them)
#   VIOLET_DEV_KEY_SEED  makes the key that signs the image; without it the
#                        cache has a random one
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
tree=$(cd "${VIOLETOS_TREE:-$root/VioletOS}" && pwd)
cache=${IMAGE_CACHE:-violetos-image}
out=$root/packs/source/built

# In an empty submodule git would answer for this repository.
[ -e "$tree/.git" ] || { echo "no VioletOS checkout in $tree: git submodule update --init VioletOS" >&2; exit 1; }

# The builder does not see .git, which in a submodule is only a pointer.
commit=$(git -C "$tree" rev-parse HEAD)
suffix=
[ -z "$(git -C "$tree" status --porcelain)" ] || { suffix=-changed; echo "$tree has changes that are not committed" >&2; }

case $cache in */*) mkdir -p "$cache"; cache=$(cd "$cache" && pwd) ;; esac
builder=$("$root/scripts/builder-image.sh" --ensure)

mkdir -p "$root/packs/source"
fresh=$(mktemp -d "$root/packs/source/.built.XXXXXX")
trap 'rm -rf "$fresh"' EXIT
chmod 755 "$fresh"

options=()
[ -z "${IMAGE_CPUS:-}" ] || options+=(--cpus "$IMAGE_CPUS")
[ -z "${VIOLET_DEV_KEY_SEED:-}" ] || options+=(-e VIOLET_DEV_KEY_SEED)
docker run --rm --init --platform linux/arm64 --user "$(id -u):$(id -g)" ${options[@]+"${options[@]}"} \
  -e VIOLET_BASE_COMMIT="$commit" -e VERSION_SUFFIX="$suffix" \
  -v "$tree:/src:ro" -v "$root/image:/image:ro" -v "$cache:/work" -v "$fresh:/out" \
  "$builder" /image/build.sh

rm -rf "$out"
mv "$fresh" "$out"
ls -l "$out"
