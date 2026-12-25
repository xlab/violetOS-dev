#!/usr/bin/env bash
# Synth, the instrument on Home: https://github.com/xlab/violetos-synth
set -euo pipefail
app/build.sh
# Not app/dist: that is the package for the Store, the same program with its manifest after it.
cp app/target/aarch64-unknown-linux-musl/release/synth "$OUT/"
