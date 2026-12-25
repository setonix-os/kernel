#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Every check CI's checks job runs, in the order it runs them. The checks job in
# ci_pr.yml and ci_main.yml calls this script and nothing else, so this file is
# the only list: a check added here is added to CI, and a check CI runs can be
# run locally before pushing with
#
#     bash .github/scripts/check-all.sh
#
# Run it inside the devcontainer (CONSTITUTION.md §7). It stops at the first
# failing step and names it.
#
#   --github    Fold each step into a GitHub Actions log group. Output only; the
#               steps are identical with or without it.
#
# Resolves paths relative to the repository root regardless of the caller's CWD.

set -euo pipefail

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd "${script_dir}/../.." && pwd)
cd "${repo_root}"

github=0
for arg in "$@"; do
    case "$arg" in
        --github) github=1 ;;
        *)
            echo "usage: $0 [--github]" >&2
            exit 2
            ;;
    esac
done

steps=0

# step NAME COMMAND [ARG...] — run one check, and stop the whole run if it fails.
step() {
    local name=$1
    shift
    if [[ $github -eq 1 ]]; then echo "::group::${name}"; else echo "==> ${name}"; fi
    # Not `"$@" || status=$?`: on the left of || bash ignores set -e inside any
    # function the step calls, so a failing command mid-function would pass.
    # A subshell with set -e of its own, outside any || context, stops at the
    # first failure; set +e around it keeps that failure from ending this shell.
    # Call step only at top level: on the left of || or && or inside an if, bash
    # disables set -e in the subshell too, and the guarantee silently goes.
    local status
    set +e
    (
        set -e
        "$@"
    )
    status=$?
    set -e
    if [[ $github -eq 1 ]]; then echo "::endgroup::"; fi
    if [[ $status -ne 0 ]]; then
        echo >&2
        if [[ $github -eq 1 ]]; then echo "::error::check failed: ${name}" >&2; fi
        echo "ERROR: step '${name}' failed (exit ${status}):" >&2
        echo "    $*" >&2
        echo "No later step was run. Fix this one, then re-run $0." >&2
        exit "$status"
    fi
    steps=$((steps + 1))
}

# sed rather than head: head exits early, and under pipefail the writer's
# SIGPIPE would fail the step.
environment() {
    rustc --version &&
        cargo --version &&
        qemu-system-aarch64 --version | sed -n 1p &&
        markdownlint-cli2 --version
}

# Run the same warning policy locally and in CI, including when a developer
# has encoded flags in the shell. Cargo prefers encoded flags to RUSTFLAGS.
unset CARGO_ENCODED_RUSTFLAGS
export RUSTFLAGS=-Dwarnings
export CARGO_NET_OFFLINE=true

step "Environment" environment
step "Toolchain pins" bash .github/scripts/check-toolchain-pin.sh
step "Frozen dependency graph" node .github/scripts/check-workspace.mjs
step "Workspace policy tests" node --test .github/scripts/check-workspace.test.mjs
step "Runner isolation tests" node --test .github/scripts/verify-runner.test.mjs
step "Dependency licences, bans and sources" bash .github/scripts/check-dependencies.sh
step "British spelling" bash .github/scripts/check-british-spelling.sh
step "Code spans and quotes" bash .github/scripts/check-code-spans.sh
# The one cargo build or check without --locked: cargo fmt rejects the flag,
# and leaves the lockfile alone anyway.
step "Formatting" cargo fmt --all --check
step "Markdown" markdownlint-cli2 "**/*.md"
step "Unsafe inventory regression tests" node --test .github/scripts/check-unsafe.test.mjs
step "Kernel unsafe inventory" node .github/scripts/check-unsafe.mjs

# rustdoc has its own flags. Set the single encoded argument here so even
# inherited documentation flags cannot quietly turn off warnings. Include
# private items to check links inside the kernel and xtask binaries.
check_rust_docs() {
    CARGO_ENCODED_RUSTDOCFLAGS=-Dwarnings cargo doc --locked --no-deps \
        --document-private-items --all-features "${shared[@]}" "$@"
}

# Both Tier-1 architectures on every run, so neither becomes the one that only
# builds "usually" (§6). Scoped by package: the workspace's crates have
# incompatible targets, and an unscoped --target would try to build the host
# tool for bare metal.
shared=(--package setonix-capability --package setonix-memory --package setonix-invocation --package setonix-supervision)
for target in aarch64-unknown-none-softfloat x86_64-unknown-none; do
    step "kernel clippy, ordinary boot (${target})" \
        cargo clippy --locked --package setonix-kernel --target "$target" -- -D warnings
    for feature in provoke-exception syscall-selftest; do
        step "kernel clippy, $feature (${target})" \
            cargo clippy --locked --package setonix-kernel --no-default-features \
                --features "$feature" --target "$target" -- -D warnings
    done
    step "kernel clippy, all features (${target})" \
        cargo clippy --locked --package setonix-kernel --all-features --target "$target" -- -D warnings
    step "kernel build (${target})" cargo build --locked --verbose --package setonix-kernel --target "$target"
    step "kernel release build (${target})" cargo build --locked --release --verbose --package setonix-kernel --target "$target"
    # Keep the host-testable libraries no_std on both Tier-1 targets.
    step "shared libraries clippy (${target})" \
        cargo clippy --locked "${shared[@]}" --target "$target" -- -D warnings -F unsafe-code
    step "shared libraries build (${target})" \
        cargo build --locked "${shared[@]}" --target "$target"
    step "Rust documentation (${target})" check_rust_docs --package setonix-kernel --target "$target"
done

step "xtask clippy (host)" cargo clippy --locked --package xtask --all-targets --all-features -- -D warnings -F unsafe-code
step "xtask tests (host)" cargo test --locked --verbose --package xtask

# Host tests cover the table, register calls, firmware readers and supervisor.
step "shared libraries clippy (host)" \
    cargo clippy --locked "${shared[@]}" --all-targets --all-features -- -D warnings -F unsafe-code
step "shared libraries tests (host)" \
    cargo test --locked --verbose "${shared[@]}"
step "Optimised host tests with overflow checks" \
    cargo test --locked --release --all-features "${shared[@]}" --package xtask
step "Rust documentation (host)" check_rust_docs --package xtask
step "Production line coverage (host)" bash .github/scripts/check-coverage.sh
step "Full shared-library mutation tests" bash .github/scripts/check-mutations.sh --full
step "Randomised layouts and extra UB checks" bash .github/scripts/check-dynamic.sh layout
step "AddressSanitizer and leak detection" bash .github/scripts/check-dynamic.sh address
step "Miri and serial-reader schedules" bash .github/scripts/check-dynamic.sh miri

echo
echo "OK: all ${steps} checks passed"
