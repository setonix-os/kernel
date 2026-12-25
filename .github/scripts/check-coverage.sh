#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Measure host tests against the lines rustc emits for a non-test build.
# Keep both builds and every profile private to this run.

set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
if (( $# != 0 )); then
    echo "usage: $0" >&2
    exit 2
fi

node .github/scripts/check-workspace.mjs
export CARGO_NET_OFFLINE=true

host=$(rustc --print host-tuple)
llvm="$(rustc --print target-libdir)/../bin"
work=$(mktemp -d /tmp/setonix-coverage.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
export CARGO_TARGET_DIR="$work" CARGO_INCREMENTAL=0

# xtask's integration test launches Cargo for bare metal. Only the outer,
# host-targeted Cargo invocations may link the profiling runtime.
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
export CARGO_BUILD_RUSTFLAGS=-Dwarnings
args=(--frozen --target "$host"
    --config "target.$host.rustflags=[\"-Dwarnings\",\"-Cinstrument-coverage\"]"
    --package setonix-capability --package setonix-invocation --package setonix-memory
    --package setonix-supervision --package xtask)
cargo build "${args[@]}"
debug="$work/$host/debug"
# llvm-cov needs the object files inside Rust archives, without their metadata.
for library in "$debug"/libsetonix_*.rlib; do
    "$llvm/llvm-ar" x "$library" --output="$work"
done

# Get Cargo's exact list of harnesses separately from their free-form output.
cargo test "${args[@]}" --tests --no-run --message-format=json-render-diagnostics >"$work/tests.jsonl"
export LLVM_PROFILE_FILE="$work/%m-%p.profraw"
cargo test "${args[@]}" --tests --quiet

# Exercise the instrumented host CLI against the real serial reader.
# The guest build deliberately has no coverage runtime or extra ABI.
CARGO_MANIFEST_DIR="$PWD/xtask" "$debug/xtask" boot-test --arch x86_64 \
    --features syscall-selftest --expect "page permissions:" --expect "[user] Kaya!" \
    --expect "console grant: denied, written, withdrawn"
"$llvm/llvm-profdata" merge --sparse -o "$work/tests.profdata" "$work"/*.profraw
node .github/scripts/coverage.mjs "$work" "$debug/xtask" "$llvm/llvm-cov"
