#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Check critical decision paths in throwaway copies. CI uses --full for
# every shared library. The shorter local run keeps its original scope.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
if [[ $# -gt 1 || ( $# -eq 1 && $1 != --full ) ]]; then
    echo "usage: $0 [--full]" >&2
    exit 2
fi
node .github/scripts/check-workspace.mjs

# Never share a Cargo build directory between differently mutated trees.
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
export CARGO_NET_OFFLINE=true
work=$(mktemp -d /tmp/setonix-mutations.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
sources=(
    capability/src/capability.rs
    capability/src/table.rs
    capability/src/table/grant.rs
    invocation/src/data.rs
    memory/src/pvh.rs
    supervision/src/lib.rs
)
args=(--package setonix-capability --package setonix-invocation --package setonix-memory
    --package setonix-supervision --no-shuffle --jobs 1 --timeout 30
    --cargo-arg=--frozen --output "$work")
if [[ ${1-} == --full ]]; then
    # No --file filters. Also check that all the encoders and decoders
    # that once had survivors still produce mutations caught by tests.
    sources+=(
        capability/src/handle.rs
        capability/src/rights.rs
        invocation/src/lib.rs
        memory/src/lib.rs
        memory/src/fdt.rs
        memory/src/frames.rs
        memory/src/bitmap.rs
        supervision/src/text.rs
    )
else
    for path in "${sources[@]}"; do args+=(--file "$path"); done
fi
cargo mutants "${args[@]}" --list >"$work/planned"
for path in "${sources[@]}"; do
    grep -Fq "$path:" "$work/planned" || { echo "No mutations selected for $path" >&2; exit 1; }
done

cargo mutants "${args[@]}"
report="$work/mutants.out"
# An empty run or an unbuildable mutant is not evidence that a test noticed
# a change. Every required file must have at least one caught mutation.
for path in "${sources[@]}"; do
    grep -Fq "$path:" "$report/caught.txt" || { echo "No caught mutations for $path" >&2; exit 1; }
done
planned=$(wc -l <"$work/planned")
caught=$(wc -l <"$report/caught.txt")
unviable=$(wc -l <"$report/unviable.txt")
if [[ -s "$report/missed.txt" || -s "$report/timeout.txt" ]] || (( caught + unviable != planned )); then
    echo "Incomplete mutation run or surviving changes" >&2
    exit 1
fi
echo "OK: $caught caught, $unviable unbuildable, $planned mutations checked"
