#!/bin/sh
# Experiment only: keep the normal release profile and linker checks, and change
# the source of one locked dependency inside the temporary build checkout.
set -eu
cd "$(dirname "$0")/.."
toolchain=nightly-2026-11-20
compiler=$(rustup which --toolchain "$toolchain" rustc)
export PATH="${compiler%/*}:$PATH"
cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')" >&2
trial_dir="$PWD/.unicode-size-study"
mkdir -p "$trial_dir"
package=$(python3 tools/ci/unicode-size-source.py "$trial_dir")
python3 tools/ci/unicode-size-compact.py "$package"
override="patch.crates-io.unicode-segmentation.path=\"$package\""
cp Cargo.lock "$trial_dir/original.lock"
trap 'cp "$trial_dir/original.lock" Cargo.lock' EXIT
cargo update --offline --config "$override" -p unicode-segmentation >&2
tools/build-release-standard.sh "$@" --config "$override"
