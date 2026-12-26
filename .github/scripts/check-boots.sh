#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The QEMU checks for both CI workflows. Run inside the devcontainer with
# bash .github/scripts/check-boots.sh. Stop at the first missing marker.
set -euo pipefail

if (( $# != 0 )); then
    echo "usage: $0" >&2
    exit 2
fi

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
cd "$script_dir/../.."
unset CARGO_ENCODED_RUSTFLAGS
export RUSTFLAGS=-Dwarnings
export CARGO_NET_OFFLINE=true
node .github/scripts/check-workspace.mjs

# Keep the ordinary, deliberate fault and user diagnostic images separate.
# A stale default ELF must never satisfy a test for a feature build.
variants="${CARGO_TARGET_DIR:-$PWD/target}/boot-tests"
fault_boot() {
    CARGO_TARGET_DIR="$variants/fault" cargo --locked xtask boot-test "$@"
}

probe_boot() {
    CARGO_TARGET_DIR="$variants/probe" cargo --locked xtask boot-test "$@"
}

# TCG on both targets. Exercise both layouts because release inlining and
# stack use differ from debug. Check the firmware ranges in serial order.
arm_ram="mm: 536870912 bytes RAM at 0x40000000"
image_check="mm: kernel image and boot stack in reported RAM"
arm_boot=(
    --expect "Kaya!"
    --expect "DTB 0xd00dfeed at 0x40000000"
    --expect "$arm_ram"
    --expect "$image_check"
)
# The pinned 512 MiB q35 map has RAM on both sides of the firmware hole.
x86_boot=(
    --expect "Kaya!"
    --expect "mm: 654336 bytes RAM at 0x0"
    --expect "mm: 535687168 bytes RAM at 0x100000"
    --expect "$image_check"
)
cargo --locked xtask boot-test --arch aarch64 "${arm_boot[@]}"
cargo --locked xtask boot-test --arch aarch64 --release "${arm_boot[@]}"
cargo --locked xtask boot-test --arch x86_64 "${x86_boot[@]}"
cargo --locked xtask boot-test --arch x86_64 --release "${x86_boot[@]}"

# The normal debug image still exists, so booting it by mistake must fail.
fault_report=(
    "${arm_boot[@]}"
    --expect "BRK instruction" --expect "ESR  = 0x" --expect "ELR  = 0x"
    --expect "SPSR = 0x" --expect "Core halted."
)
fault_boot --arch aarch64 --features provoke-exception "${fault_report[@]}"
# The same exception must reach the reporter when the loader starts at EL2.
fault_boot --arch aarch64 --el2 --features provoke-exception "${fault_report[@]}"
x86_fault=(
    "${x86_boot[@]}" --expect "Invalid opcode (#UD)" --expect "RIP    = 0x"
    --expect "CS     = 0x" --expect "RFLAGS = 0x" --expect "Core halted."
)
fault_boot --arch x86_64 --features provoke-exception "${x86_fault[@]}"
fault_boot --arch x86_64 --release --features provoke-exception "${x86_fault[@]}"

# The ports also pass synthetic user frames through their actual reporters
# between the first two lines. Even a single extra byte breaks this match.
# The privileged fault reporter must still work after a userspace fault.
# A dropped or repeated byte, even a CR, must fail the retry test.
printf -v output "%s\r\n" \
    "page permissions: privileged read and user write denied" \
    "user fault reporter checked" \
    "syscall round trip: yield, user fault, invalid syscall, exit" \
    "trap registers: clean entry, clean reply, fault words preserved" \
    "[user] Kaya!" \
    "console grant: denied, written, withdrawn"
probe=(--expect "$output")
combined="syscall-selftest,provoke-exception"
probe_boot --arch aarch64 --features syscall-selftest "${arm_boot[@]}" "${probe[@]}"
probe_boot --arch x86_64 --features syscall-selftest "${x86_boot[@]}" "${probe[@]}"
probe_boot --arch aarch64 --el2 --release --features "$combined" "${arm_boot[@]}" "${probe[@]}" \
    --expect "BRK instruction" --expect "Core halted."
probe_boot --arch x86_64 --release --features "$combined" "${x86_boot[@]}" "${probe[@]}" \
    --expect "Invalid opcode (#UD)" --expect "Core halted."
