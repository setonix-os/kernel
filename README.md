<!-- SPDX-License-Identifier: GPL-3.0-or-later -->

# Setonix kernel

<img src="docs/assets/kaya-quokka.png" align="right" width="128" alt="Kaya, a winking quokka with a goofy grin">

The Setonix microkernel — hand-written in Rust, providing mechanism and never
policy.

```
  (\_/)
 ( •_•)
 / ></
```

**Setonix** — /ˈsɛtənɪks/, *SET-oh-niks* — is the genus of the quokka,
*Setonix brachyurus*: Latin *seta* "bristle" and Greek *ónyx* "claw", for the
bristles around the claws of its hind feet.

**Kaya** — /ˈkaja/, *KAH-ya*, stress on the first syllable, never *ka-YA* — is
Noongar for both "hello" and "yes", and is answered with *Kaya* in return. It is
the first word this kernel says.

Both notes are summarised from [the constitution §8](CONSTITUTION.md), which
holds the full derivation and records that the pronunciation is offered in good
faith pending confirmation with Noongar language custodians.

## Design in one paragraph

Capabilities are the only authority: unforgeable, kernel-validated, explicitly
passed, and reducible in rights. IPC is the product — a register-based fast path
for small messages with a direct sender-to-receiver switch, and bulk data moving
through shared-memory regions established out of band, never through the message
itself (RFC-0004). Drivers live in userspace, so a crashing driver
restarts without taking the system down. The kernel is minimal by construction,
because everything above it is reached through broker-mediated schemes rather
than ambient authority.

The reasoning behind all of that, and the lineage of each borrowed idea, is in
the [constitution](CONSTITUTION.md).

## Documents

The paper trail lives in this repository, beside the code it governs:

- [CONSTITUTION.md](CONSTITUTION.md) — the founding document. Binding on every
  contributor, human or AI. Start here.
- [docs/rfcs/](docs/rfcs/) — one document per design decision, with its
  rationale and the alternatives rejected.
- [docs/CHANGELOG.md](docs/CHANGELOG.md) — the amendment log for the
  constitution and the design documents.
- [docs/threat-model.md](docs/threat-model.md) — what Setonix defends and the
  numbered obligations its design must discharge; expands the constitution's §9
  seed.
- [docs/research/](docs/research/) — the prior-art reviews the RFCs cite.

## Status

Phase 1. The same kernel boots on QEMU AArch64 `virt` and x86_64 `q35` and
greets you over serial. Both targets report CPU faults and firmware-described
RAM. AArch64 reads the device tree. The x86_64 image enters through a Xen PVH
note and uses a temporary identity mapping to reach Rust. Both ports halt
before the optional probes if firmware discovery fails or the reported banks
leave any byte of the linked kernel or boot stack uncovered. This check runs
after stack setup and cannot validate the loader's initial writes.

On the two 512 MiB QEMU boards, the next line counts candidate 4 KiB
frames. The kernel withholds the image and everything below it, including
the boot records. A one-byte hole or firmware reservation excludes a whole
frame. Unsupported boot payloads, a reservation touching the image or an
empty inventory stop the boot before either probe. The diagnostic neither
maps nor allocates these frames. The UEFI boot path is pending.

On AArch64, the device-tree header and static `/reserved-memory` children
share a limit of 256 disjoint reservations. The reader withholds every
listed span, including disabled or reusable regions. It rejects overlapping
reservations, translated addresses and requests for dynamic placement.

With `syscall-selftest`, the kernel first builds a one-bit-per-frame bitmap
in 16 KiB of temporary boot stack space. It checks that simultaneous claims
are distinct and that an explicitly released frame can be claimed again.
Only the bookkeeping changes. The test discards the bitmap before entering
user mode. Physical access, zeroing and long-lived ownership remain ahead.

A fixed test fragment then runs at EL0 on AArch64 or ring 3 on
x86_64. It traps into the kernel, receives a reply and exits. A deliberate
userspace fault exercises recovery before the next call. On both targets
the fragment must fault when reading a privileged test page or writing
to its own read-only page. The kernel checks the exact address, instruction
and access type. Only trusted instructions built into this image may run.

AArch64 enables translation temporarily around the assembly transition.
The normal boot and Rust code still run with translation off. The x86_64
diagnostic restricts user access to one page of its bootstrap mapping.
Neither test provides a loader or a general address space for an application.

One test gives the caller only a data endpoint. It checks a request and
reply through a local service, with no transfer of capabilities in either
direction. An unexpected user fault halts the boot core silently. The
ordinary kernel fault reporter is still available for privileged faults.

The kernel drives the diagnostic. It supplies the fragment's starting
registers, checks each reply echoed by the fragment and restarts it with
any bytes left after a short write. On entry and reply the stackless
fragment checks that every general register outside the supplied words
is zero, including the stack pointer. Before the deliberate invalid
instruction the fragment checks each supplied word in its assigned register.
The kernel checks that all nine words survive each of the three expected faults.

The test rejects a request to add read access to a Console grant. It then
derives a write-only handle, closes the original and checks that the new
handle can print `[user] Kaya!` but cannot be copied. After the kernel
invalidates the endpoint, another write must fail before polling the
device. Closing the inactive handle must still work. Host tests cover the
table and dispatcher. Scheduling, IPC and userspace address spaces remain
ahead.

The [restricted process proposal](docs/rfcs/0010-restricted-processes.md)
includes an optional [userspace reference](supervision/src/lib.rs) for a
local language model. It tests cancellation, expiry and delivery after
storage acknowledgement. The kernel does not link this service.

## Building

The canonical environment is the devcontainer — see [.devcontainer/](.devcontainer/).

```bash
cargo xtask build     --arch aarch64            # cross-compile
cargo xtask run-qemu  --arch aarch64            # boot, serial on this terminal
cargo xtask run-qemu  --arch aarch64 --debug    # halt at reset, gdb on :1234
cargo xtask boot-test --arch aarch64 --expect "Kaya!" --expect "mm: kernel image and boot stack in reported RAM" \
    --expect "candidate frames (4 KiB), none allocated"
cargo xtask boot-test --arch x86_64 --expect "Kaya!" --expect "mm: kernel image and boot stack in reported RAM" \
    --expect "candidate frames (4 KiB), none allocated"
cargo xtask boot-test --arch aarch64 --features syscall-selftest --expect "[user] Kaya!" --expect "console grant: denied, written, withdrawn"
cargo xtask boot-test --arch x86_64 --features syscall-selftest --expect "[user] Kaya!" --expect "console grant: denied, written, withdrawn"
```

`boot-test` is what CI gates on. See [CONTRIBUTING.md](CONTRIBUTING.md) for the
full development setup and [CLAUDE.md](CLAUDE.md) for the rules that apply to
kernel code.

## Acknowledgement

Setonix borrows words from the Noongar language with acknowledgement, and
commissions rather than imitates visual language. We acknowledge the Noongar
people as the traditional custodians of the country whose language and seasons
give this project its names, and pay our respects to their elders past and
present.

Kaya's README portrait was generated for Setonix with OpenAI ImageGen.

## Licence

GPLv3 for original Setonix code — see [LICENCE](LICENCE). Vendored
MIT-licensed components retain their notices and are incorporated under GPLv3 as
the MIT licence permits.
