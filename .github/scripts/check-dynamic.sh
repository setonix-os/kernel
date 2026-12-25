#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Only instrument host test binaries. Never select nightly for a kernel
# build or for the nested bare-metal builds in xtask integration tests.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
case "${1-}" in
    address|layout|miri|tree|thread|memory) [[ $# == 1 ]] || exit 2 ;;
    *) echo "usage: $0 address|layout|miri|tree|thread|memory" >&2; exit 2 ;;
esac
pin=/opt/setonix/qa-toolchain.sh
if ! cmp -s .devcontainer/qa-toolchain.sh "$pin"; then
    echo "Missing or stale diagnostic toolchain. Rebuild the devcontainer." >&2
    exit 1
fi
source "$pin"
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 RUSTUP_AUTO_INSTALL=0
unset CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
export RUSTFLAGS=-Dwarnings
node .github/scripts/check-workspace.mjs

qa="+$SETONIX_QA_NIGHTLY"
if ! [[ "$SETONIX_QA_NIGHTLY" =~ ^nightly-[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] ||
   ! rustc "$qa" --version --verbose | grep -Fx "commit-hash: $SETONIX_QA_COMMIT"; then
    echo "Expected the diagnostic compiler pinned in the Dockerfile" >&2
    exit 1
fi

work=$(mktemp -d /tmp/setonix-dynamic.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
export CARGO_TARGET_DIR="$work"
host=x86_64-unknown-linux-gnu
shared=(-p setonix-capability -p setonix-memory -p setonix-invocation -p setonix-supervision)
common=(--frozen --target "$host")

case "$1" in
    miri|tree)
        # Reuse the image's sysroot and retain Miri's default isolation.
        export MIRI_SYSROOT=/root/.cache/miri
        test -d "$MIRI_SYSROOT/lib/rustlib/$host/lib"
        export MIRIFLAGS="-Zmiri-strict-provenance -Zmiri-symbolic-alignment-check"
        if [[ "$1" == tree ]]; then MIRIFLAGS+=" -Zmiri-tree-borrows"; fi
        cargo "$qa" miri --version
        cargo "$qa" miri test "${common[@]}" --lib --tests "${shared[@]}"
        # Stress the threaded serial reader with alternate schedules. CLI
        # integration tests need real subprocesses and run on stable instead.
        cargo "$qa" miri test "${common[@]}" --bin xtask -p xtask serial::tests -- --list \
            > "$work/serial-tests"
        grep -Fxq 'serial::tests::threaded_match_releases_the_reader_without_waiting_for_eof: test' "$work/serial-tests" || {
            echo "Miri did not find the threaded serial-reader test" >&2
            exit 1
        }
        MIRIFLAGS+=" -Zmiri-many-seeds=0..4 -Zmiri-preemption-rate=0.1"
        # --list also includes ignored cases. Exercise every selected serial
        # fixture so a new ignore attribute cannot silently defeat the check.
        cargo "$qa" miri test "${common[@]}" --bin xtask -p xtask serial::tests -- --include-ignored
        ;;
    layout)
        # Reproducible, different layouts for types without a fixed ABI.
        for seed in 17 89; do
            export RUSTFLAGS="-Dwarnings -Zrandomize-layout -Zlayout-seed=$seed -Zub-checks=yes -Zextra-const-ub-checks"
            cargo "$qa" test "${common[@]}" --lib --tests "${shared[@]}"
            cargo "$qa" test "${common[@]}" --bin xtask -p xtask
        done
        ;;
    address|thread|memory)
        export RUSTFLAGS="-Dwarnings -Zsanitizer=$1 -Zub-checks=yes"
        export ASAN_OPTIONS="detect_leaks=1:halt_on_error=1"
        export RUST_MIN_STACK=16777216
        cargo "$qa" test "${common[@]}" -Zbuild-std --lib --tests "${shared[@]}"
        cargo "$qa" test "${common[@]}" -Zbuild-std --bin xtask -p xtask
        ;;
esac
