#!/usr/bin/env bash
# The builder image: every tool the build jobs use (image/builder/Dockerfile).
#
#   scripts/builder-image.sh             print its reference
#   scripts/builder-image.sh --ensure    have it here: pull it, or build it when the registry has none
#   scripts/builder-image.sh --push      build it and push it, unless the registry has it
#   scripts/builder-image.sh --run CMD [ARG...]
#                                        run CMD in it, in this repository, as this user
#
# The tag is a hash of image/builder, so a changed Dockerfile is another image
# and an unchanged one is never built twice. Every mode prints the reference on
# stdout, but for --run, whose output is the command's.
#
#   IMAGE_REGISTRY   registry and namespace (container.cloud/xlab)
#   BUILDER_ENV      names of variables --run passes on, separated by spaces
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
platform=linux/arm64

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}

reference() {
  local hash
  hash=$(cd "$root/image/builder" && find . -type f ! -name '.*' | LC_ALL=C sort | while read -r file; do
    sha256 "$file"
  done | sha256 | cut -c1-16)
  echo "${IMAGE_REGISTRY:-container.cloud/xlab}/violetos-builder:$hash"
}

# Three tries: the downloads come from a dozen servers, and what is done stays done.
build() {
  local try
  for try in 1 2 3; do
    docker buildx build --progress=plain --platform "$platform" --provenance=false --sbom=false \
      -t "$image" "$@" "$root/image/builder" >&2 && return
    echo "try $try of 3 failed" >&2
  done
  return 1
}

ensure() {
  docker image inspect "$image" >/dev/null 2>&1 && return
  echo "pulling $image" >&2
  docker pull --quiet --platform "$platform" "$image" >&2 && return
  echo "the registry does not give $image: building it here" >&2
  build --load
}

run() {
  local tty=() pass=() name
  if [ -t 0 ] && [ -t 1 ]; then tty=(-it); fi
  for name in ${BUILDER_ENV:-}; do pass+=(-e "$name"); done
  # At its own path, so that what is written there (Cargo's files name it) fits both sides.
  docker run --rm ${tty[@]+"${tty[@]}"} --platform "$platform" --user "$(id -u):$(id -g)" \
    -v "$root:$root" -w "$root" \
    -e HOME=/tmp/home -e CARGO_HOME=/tmp/home/.cargo ${pass[@]+"${pass[@]}"} "$image" "$@"
}

image=$(reference)
case "${1:-}" in
  '') ;;
  --ensure) ensure ;;
  --push)
    if docker buildx imagetools inspect "$image" >/dev/null 2>&1; then
      echo "the registry has $image" >&2
    else
      build --push
    fi
    ;;
  --run)
    shift
    [ $# -gt 0 ] || { echo "--run needs a command" >&2; exit 2; }
    ensure
    run "$@"
    exit
    ;;
  *)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "${BASH_SOURCE[0]}" >&2
    exit 2
    ;;
esac
echo "$image"
