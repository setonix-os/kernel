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
nm="$(rustc --print target-libdir)/../bin/llvm-nm"
serial=$(mktemp /tmp/setonix-boot.XXXXXXXX)
trap 'rm -f -- "$serial"' EXIT

# These two fixtures have one uninterrupted bank above the stack. Compare
# the count with the actual ELF, independently of the kernel's range scan.
boot() {
    local target limit profile=debug top frames_expected
    case "$2" in
        aarch64) target=aarch64-unknown-none-softfloat; limit=0x60000000 ;;
        x86_64) target=x86_64-unknown-none; limit=0x1ffdf000 ;;
        *) echo "Unknown boot fixture $2" >&2; exit 1 ;;
    esac
    for arg in "$@"; do
        if [[ $arg == --release ]]; then profile=release; fi
    done
    cargo --locked xtask boot-test "$@" | tee "$serial"
    local elf="${CARGO_TARGET_DIR:-$PWD/target}/$target/$profile/setonix-kernel"
    top=$("$nm" --defined-only "$elf" | awk '$NF == "__stack_top" { print $1 }')
    if ! [[ $top =~ ^[0-9a-fA-F]{16}$ ]]; then
        echo "Missing or ambiguous stack limit in $elf" >&2
        exit 1
    fi
    frames_expected=$(( (limit - 16#$top) / 4096 ))
    if ! grep -Fq "qemu | mm: $frames_expected$frames" "$serial"; then
        echo "Expected $frames_expected candidate frames for $elf" >&2
        exit 1
    fi
}

fault_boot() {
    CARGO_TARGET_DIR="$variants/fault" boot "$@"
}

probe_boot() {
    CARGO_TARGET_DIR="$variants/probe" boot "$@"
}

# TCG on both targets. Exercise both layouts because release inlining and
# stack use differ from debug. Check the firmware ranges in serial order.
arm_ram="mm: 536870912 bytes RAM at 0x40000000"
image_check="mm: kernel image and boot stack in reported RAM"
frames=" candidate frames (4 KiB), none allocated"
arm_boot=(
    --expect "Kaya!"
    --expect "DTB 0xd00dfeed at 0x40000000"
    --expect "$arm_ram"
    --expect "$image_check"
    --expect "$frames"
)
# The pinned 512 MiB q35 map has RAM on both sides of the firmware hole.
x86_boot=(
    --expect "Kaya!"
    --expect "mm: 654336 bytes RAM at 0x0"
    --expect "mm: 535687168 bytes RAM at 0x100000"
    --expect "$image_check"
    --expect "$frames"
)
boot --arch aarch64 "${arm_boot[@]}"
boot --arch aarch64 --release "${arm_boot[@]}"
boot --arch x86_64 "${x86_boot[@]}"
boot --arch x86_64 --release "${x86_boot[@]}"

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
# between the permission and reporter lines. Even an extra byte breaks this match.
# The privileged fault reporter must still work after a userspace fault.
# A dropped or repeated byte, even a CR, must fail the retry test.
printf -v output "%s\r\n" \
    "frame bitmap: reserved, released, reused" \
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
