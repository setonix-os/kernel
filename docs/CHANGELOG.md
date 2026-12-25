# Changelog

All notable changes to the Setonix documents — the constitution, the RFCs, the threat model — are
recorded here. The code's changelog is [../CHANGELOG.md](../CHANGELOG.md).

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

Amendments to the constitution are always listed, however small. A change to project law that is not
recorded is indistinguishable from law that was never agreed.

## [Unreleased]

### Added

- **2026-12-25 — Restricted process proposal.** [RFC-0010](rfcs/0010-restricted-processes.md)
  separates data-only calls from trusted operator commands, a fixed reply destination and
  durable storage. The host-tested state machine leaves O-28 at **Designed**.
- **2026-12-25 — AI safety.** At the maintainer's request, constitution §2 applies explicit
  permission brokering to AI agents and their tools, §5.6 extends it to development, and §9
  includes hostile agent inputs and mistakes. [RFC-0009](rfcs/0009-ai-safety.md) records the
  reasoning. The [threat model](threat-model.md#delegated-ai-actions) adds O-28 as **Designed**
  so that services offering delegation have a testable obligation even when a model is misled.
- `docs/rfcs/0003a-selective-revocation.md` — **proposed**, the decision RFC-0003 deferred and its
  2026-07-30 amendment said must be made, written before RFC-0007's handle-shaped verdicts are accepted
  so the ABI is not frozen around an open revocation design. It chooses option (a): revocable authority
  runs through kernel **forwarders**, objects that wrap an endpoint or notification (send side only, at
  most four deep), so revoking one is a single generation write and every copy made from it, moved peer
  to peer included, fails `Revoked`. Queued senders and receivers are checked again at rendezvous, in an
  ordered table per sender kind (send, call, fault, timeout fault), so a queued send reaches only the
  endpoint it waits on, under a capability that still holds `WRITE`, with no preemption point between pops.
  There is no derivation tree and no parent link; `TRANSFER` is unchanged, and a direct grant simply
  forgoes revocation, as does a capability a server returns through a forwarder, which stays the server's
  to revoke. Badges become live: one word set once at derive, never by a sender nor by an interrupt's
  binder, ORed into notifications and delivered on `recv` in a register this RFC assigns to RFC-0007
  (`x9`, `r14`), restored from the frame on every return but a syscall's. `REVOKE` becomes a Pool right,
  off Regions, and destroys the forwarders that Pool paid for. Eviction is the broker destroying an app's
  forwarders and telling its servers; it ends authority, not memory. The root itself is revocable by
  nothing, deliberately, which is sound only while it serves no client, and boot-minted objects are
  irrevocable once handed on. Payer destruction of every other type and `pool_reclaim` are left to a
  separate draft, RFC-0003b. It proposes dated amendments to RFC-0003, RFC-0004 and O-3's text, and six
  to the proposed RFC-0005/0006/0007; the Phase-1 demo needs only the badge register reserved. 473 lines.
- `docs/rfcs/0005-address-spaces-and-physical-memory.md` — **proposed**, the memory half of Phase 1 and
  the first of three interlocking kernel RFCs drafted together with RFC-0006 and RFC-0007. Physical
  memory comes from firmware tables into one bounded `MemoryMap` (the image moves to 0x4020_0000 because
  QEMU puts no DTB in RAM for an ELF loaded at its base), and a colour-capable bitmap hands out frames. O-7's
  "who pays" is answered with typed fixed-capacity slot arrays reused by generation and a
  capability-named `Pool` charged for every post-boot frame and slot, `map`'s tables included. The Pool
  is declared the single accounting domain for counted units, with CPU time left to RFC-0006's `SchedControl`: a
  stated split from research/0002. `Region` and `AddressSpace` join RFC-0003's objects, and `EXECUTE`
  joins its rights as bit 5 by a proposed dated amendment. W^X (O-13) holds in four layers, including per
  Region across every address space, backed by `SCTLR_EL1.WXN`, whose full value the RFC states. O-5
  becomes a structural rule: the kernel never dereferences a user virtual address. The SMP shootdown and
  ASID-rollover protocol is designed now rather than bolted on later. Donation (`reissue`) is
  deliberately not proposed but handed to RFC-0003a as input, because gating it on `REVOKE` would
  pre-empt that RFC's (a)/(b) choice. Twenty increments, thirteen marked for the Phase-1 demo, with
  the interims the demo carries named and costed.
- `docs/rfcs/0006-threads-and-scheduling.md` — **proposed**, threads, scheduling contexts and interrupts
  for Phase 1, drafted alongside RFC-0005 and RFC-0007 and revised against a three-lens review
  (constitution, technical correctness and implementability). The kernel is event-driven, with one stack
  per core and preemption points, and time is a capability: a `SchedContext` configured only through a
  per-core `SchedControl` (seL4 MCS). Priorities are 256 fixed levels behind a priority ceiling that any
  capability to a thread confers, and endpoint queues are priority-ordered. Budgets are caps, not minima,
  departing from research/0002 on purpose. The timer is tickless on both Tier-1 targets, and userspace
  timers are named as deadline objects on the release queue. FP/SIMD is enabled per thread and saved
  lazily. A device line reaches its driver as a notification and stays masked until `ack`. A caller's
  death never takes time away from a server mid-request. Its departures from accepted papers and from
  research/0002 are listed as amendments A1–A6: donation only to passive receivers, a short caller waits
  instead of being refused, the claim that seL4's timeout faults remain future work corrected, the big
  lock rejecting RFC-0003 §14.2's premise, budgets as caps, and capabilities held in a thread's fault
  slots. Because A1 narrows the constitution's priority inheritance, the RFC also names that as a
  question for the maintainer (C1) rather than amending the constitution itself. The demo's interims are
  named with their numbers.
- `docs/rfcs/0007-system-calls-and-process-bootstrap.md` — **proposed**, the third of the Phase-1 kernel
  RFCs drafted alongside RFC-0005 and RFC-0006, and the one that makes RFC-0003 §9 live. Every
  kernel-object operation is a `call` on its capability (seL4's uniform invocation), with twelve syscalls
  in all. A method's extra handle words ride in message registers, *presented* rather than moved, so
  `map` never costs the mapper its Region. The IPC register budget RFC-0004 §9.4 left open is settled at
  four physical and 64 virtual registers, with an optional 1 KiB buffer fetched once at rendezvous. The
  handle word is fixed at a 20-bit index and a 44-bit slot generation. A Process object is born with an
  empty table and filled only by explicit `GRANT` before its first thread runs, which discharges O-27 and
  states honestly what that window does not close: a spawner that keeps the child's AddressSpace keeps
  control. There is one root task with every boot capability listed in BootInfo, and no kernel branch on
  "is root". The kernel never parses ELF. The console is a capability that never waits. The `user/abi`
  binding gets a third designated `unsafe` tree, limited to trap instructions, a register read and entry stubs. It
  proposes dated amendments to RFC-0003 (the handle word) and RFC-0004 (reusable reply objects), and
  names every demo interim with its cost.
- `docs/research/0002-virtualisation-and-containment-prior-art.md` — the second prior-art review, on
  the maintainer's initiative: what the virtualisation and containerisation fields learned under
  production fire, mined for Setonix. Six research sweeps (hypervisors/microVMs, container
  runtimes/sandboxes, images/supply chain, resource control at scale, plus two critic-identified gaps:
  control-plane confused-deputy failures and the path-resolution escape corpus), 69 lessons, primary
  sources only, every lesson mapped to a pillar, an obligation by number, or the RFC it feeds.
  Verdict: sixteen lessons are production-quantified validation of decisions already made (the
  container era's survivors each rebuilt part of Setonix's architecture as a retrofit, at retrofit
  prices); the genuinely new inputs are decision-forcing — the store's Merkle naming scheme must be
  fixed before the store is built (resolving RFC-0001's open questions 1–3), the broker inherits a
  decade of confused-deputy CVEs as design rules plus three proposed obligations (O-21 mediation
  auditability, O-22 broker compromise containment, O-23 fail-closed mediation), the scheme
  registry's resolution semantics arrive essentially specified (Capsicum/`openat2`: resolve once to
  a held capability, by construction, within O-2's calculus), and seL4 MCS's budget-expiry hole
  yields a proposed RFC-0004 amendment. Three mechanisms rejected by name (eBPF-style in-kernel
  extensibility, command-keyed build caches, a bootstrap superuser); three graves proposed for the
  constitution's §3 list, flagged for the maintainer, not taken.
- `docs/research/0001-capabilities-and-ipc-prior-art.md` — a literature and source review that
  stress-tests RFC-0003 and RFC-0004 against the systems that already fought these fights (seL4,
  Zircon/Fuchsia, KeyKOS/EROS, Barrelfish, CHERI, Genode, QNX, L4, and the Rust-OS field: Tock,
  Hubris, RedLeaf, Asterinas, Theseus, Redox). The constitution's "keep the proven, prune the legacy"
  turned into an actual audit. Verdict: both RFCs' spines are validated and correctly cited, with three
  bounded corrections — one legacy mechanism to **prune** (RFC-0004's page-mapping large transfer is
  L4's abandoned "long IPC"), proven refinements to **adopt** (first-class reply objects, virtual
  message registers, priority-aware direct switch, seL4 badges by name), and one design question the
  research **forces to a decision rather than a deferral** (RFC-0003's revocation knot). Every claim
  carries a primary source.
- `docs/rfcs/0004-ipc.md` — **proposed**, the second half of the kernel's core and the paper "IPC is
  the product" is argued on. Endpoints are RFC-0003 capability objects: send/receive rights on the
  same endpoint give a client/server split for free, and there is no global endpoint registry the
  kernel arbitrates, so IPC is the enforcement surface rather than a hole beside it. The base primitive
  is a synchronous unbuffered rendezvous (L4) — no kernel message buffer, which is what discharges O-7
  (nothing to flood, nothing to size) and avoids the multi-copy-IPC grave (Mach). A register fast path
  carries small messages with no allocation and no copy; a bounded slow path copies now and can map
  (zero-copy) once the MMU exists, behind an ABI that hides the choice. Messages move capabilities as
  RFC-0003 moves them — atomically, `TRANSFER`-gated, fail-closed. `call` with single-use reply
  capabilities gives RPC without ambient "who called me" state (O-4 preserved), and bounded
  notifications give async signalling without payload or flood. Open questions named rather than
  solved: slow-path copy-vs-map (joins the MMU RFC), multi-core rendezvous (the hardest, joins the
  scheduler), timeouts, and the exact register budget (joins the syscall ABI RFC). *(Revised the same
  day by the prior-art review — see Changed.)*

- `docs/rfcs/0003-capability-table.md` — **accepted** (2026-07-30; selective revocation's final
  verdict expressly deferred to RFC-0003a), the first Phase 1 design RFC and the first to
  cite the threat model's obligations by number, discharging O-1, O-2 and O-4 and part of O-3. Argues
  for a flat per-process handle table (Zircon lineage) carrying seL4's invariants — handles as
  indices, kernel-owned capabilities, monotone subset-only derivation, generation counters against
  reuse — while explicitly steering around the "baroque capability hierarchies" grave that seL4's
  CNode radix would risk. Capability transfer is a Rust *move* (no `Clone`), cashing out §3's claim
  that ownership models transfer at compile time. Constrains the future syscall ABI to
  capability-indexed operations only, so O-4 is inherited as a birth constraint rather than
  retrofitted. States honestly that selective transitive revocation is proposed (badges + shallow
  derivation records) but not settled, deferring it to RFC-0003a with the broker's needs as input —
  naming that gap on paper being precisely what §5.5 is for.

- **The last of the retired docs repository, recovered by an exhaustive re-audit** (file-by-file and
  git-history, not just prose shingles). The provenance check confirmed all eleven docs commits are
  ancestry of `main` bar the retirement-banner commit, which correctly stays only in the retired repo;
  the content check found three genuine omissions, now closed:
    - The pull-request template gains an **"If this changes a document or the constitution"** section —
      the constitution-amendment guidance the docs repository's own template carried and the code-first
      kernel template lacked: state what an amendment supersedes and invalidates, leave no stale clause,
      renumber no cited section. Its `CLAUDE.md` section references, stale since the rename, are
      corrected to `CONSTITUTION.md` in the same pass.
    - `.gitignore` ignores `book/` and `_site/`, the rendered-documentation output RFC-0002 commits to
      at Phase 4, so a first local mdBook render cannot be committed by accident.
    - `.gitattributes` marks `*.pdf` binary.
  Everything else the audit surfaced was reworded-in-place, superseded by a newer kernel version, or
  docs-repo-specific framing that correctly does not belong. The retired repository now holds nothing of
  substance absent here.

- **`docs/threat-model.md` — the last Phase 0 deliverable.** Expands the constitution's §9 seed into
  the authoritative statement of what Setonix defends: five assets, five adversaries, six trust
  boundaries, and twenty numbered obligations (`O-1` … `O-20`) the design must discharge. The
  obligations are the contract between the model and the code — RFCs cite them by number ("this
  mechanism discharges O-3 at B1"), and each carries an honest status: **Built** (three, today —
  kernel memory safety, the pinned build, signed commits), **Designed** (most), or **Deferred** (with
  a stated precondition, e.g. DMA confinement needs an IOMMU). §8 states which obligations bind at
  which roadmap phase, so the gap between designed and built is never hidden. Writing it now, mostly
  unbuilt, is §5.5: the capability, IPC and app-format RFCs are about to be argued, and this is the
  paper they are argued against.
- Two pieces of guidance recovered from the retired docs repository during a completeness sweep, both
  describing practices already followed but written down nowhere in this repository: `CONTRIBUTING.md`
  gains **Amending the constitution** (leave no stale clause, check cross-references, never renumber a
  cited section — the discipline `/check-coherence` automates), and `STYLE.md` gains a **Tables** rule
  (preferred for parallel attributes; exempt from the line-length limit).
- `CLAUDE.md` — the founding document, placed under version control for the first time. This
  repository is now its single canonical home; the organisation superfolder holds only a pointer to it,
  so the two can never diverge.
- Repository scaffolding adopted from the maintainer's other projects: `CONTRIBUTING.md` with the RFC
  guidance, `STYLE.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, issue and pull-request templates,
  `.editorconfig`, markdownlint configuration.
- `.github/scripts/check-british-spelling.sh` and CI workflows enforcing constitution §11.6 and
  markdown lint on every pull request.

- `rfcs/0001-content-addressed-store-and-the-filesystem.md` — **accepted**. Asks whether the
  content-addressed store is layered over an ordinary filesystem or is the filesystem, and answers
  both: fix the store's semantics now (authoritative, content-addressed, immutable, self-verifying,
  reached through `store://`) and defer the on-disk substrate behind that interface. The finding that
  decides it is that the usual argument for baking the store into the filesystem — enforcement — does
  not transfer to Setonix, because there is no root to escalate to; pillar 2 already supplies a
  stronger version of that guarantee one layer higher. What baking it in would genuinely add is
  verification at rest, and that is obtainable without committing to an on-disk format. Commit to the
  interface early, the format late. Three open questions remain and become RFCs of their own.
- `rfcs/0002-documentation-scope-and-publication.md` — **accepted**. Settles which documents live here
  and which live beside the code, using an atomicity test: if it must change in the same commit as
  some code, it belongs with that code. Rejects a wiki outright, on governance rather than tooling
  grounds — wikis accept commits without pull requests, which would make project law changeable
  without review. Commits to publishing by rendering this repository in place (mdBook, at Phase 4)
  rather than feeding a mirror repository, because a mirror is the same divergence this project exists
  to prevent. Records that `CLAUDE.md`'s position at the repository root is load-bearing for session
  auto-loading, so the renderer must accommodate it and not the reverse.

### Changed

- **2026-12-25 — Boot probe page permissions.** RFCs 0005–0007 distinguish temporary
  translation for a fixed user fragment from the proposed permanent kernel mappings.
- **2026-12-25 — Restricted service framing.** RFC-0010 §3 records the reference text
  frame and the rules for incomplete, malformed and cancelled replies.
- **2026-12-25 — Data-only calls.** RFC-0007 §7 defines the restricted register payload
  and excludes raw user fault reports from confined workloads.
- **2026-12-25 — Rights at delivery.** RFC-0007 §8 and RFC-0003a §8 distinguish permission
  to move a capability from the rights delivered to the recipient. RFC-0003 records the
  bounded table operation. The process interface remains proposed.
- **2026-12-25 — Register-sized capability handles.** [RFC-0003](rfcs/0003-capability-table.md)
  records the 20-bit slot index and 44-bit slot generation chosen for the Phase 1 register ABI.
  It specifies retirement at the slot bound and exact capacity accounting for future transfers.
- **2026-12-25 — Firmware handover.** RFCs 0005–0007 now refer to the current QEMU x86_64
  boot path in RFC-0008. RFC-0005 corrects the UEFI call order. A loader obtains a current
  memory map and key before it can exit boot services. The QEMU RAM reports still need
  reservation accounting before the allocator can use them.
- **Constitution's Language clause amended, on the maintainer's authorisation (2026-11-06).** It now admits
  process and thread entry, kernel entry and exit, and single instructions or indivisible pairs stable Rust
  cannot express. That regularises `vectors.s` and the existing `wfe`, `brk`, `ud2` and `hlt`, and answers
  RFC-0005 §17.7 and RFC-0007 open question 4. Supersedes no pillar or ledger row; invalidates no code.
  `STYLE.md` and `boot.s` now point at the clause. A change to §3 was drafted and withdrawn: priority
  inheritance waits for RFC-0006's verdict, where C1 stays open.
- **Four design concerns from a read of the whole document set, 2026-11-06.** RFC-0005 §6 now states that a
  kernel mapped in every address space leaves Meltdown-affected CPUs outside the security target, what
  page-table isolation would reopen, and an immunity test at each core's start; O-8's scope, a threat-model
  residual risk and §7's bring-in are proposed for its acceptance. RFC-0003a's T2 proposes rewriting O-22's first sentence, which
  its forwarders cannot meet, leaving the inventory and the proof to the broker RFC. RFC-0006 and RFC-0003a name the interrupt latency a hostile process can impose
  through masked queue walks, making the thread and deadline capacities provisional security parameters.
  RFC-0006's A4 no longer closes RFC-0003 §14.2: the big lock stands for now, and open question 9 owes the
  threshold for replacing it. RFC-0007 §15 follows.
- **RFC-0007 §9 gains what an unmerged bootstrap draft held and no RFC did, 2026-11-06.** That draft of
  2026-08-05 was never merged, and most of its design went into RFC-0007. Three rules did not: every
  capability has a finite chain back to the boot grant, a precondition of O-22 and not a bound; the root
  starts the broker, whose start-up dependencies the broker RFC must prove acyclic, as grant order
  alone cannot; and the boot grant must be complete. The draft's memory and object-creation roots are now
  the root Pool, and its device root `IrqControl` and Device Regions; `SchedControl` is new. §9's list
  gains what it had omitted: Device Regions, module 0's Region, the kernel-filled Regions and the root's
  SchedContext. Boot capabilities carry `DUPLICATE`, `TRANSFER` and every right their methods check, RFC-0005's
  read-only and Device Regions apart, whose rights it now states; `BootCap`'s `flags` becomes `rights`, and
  BootInfo runs to as many pages as it needs. The root has no grant window, and RFC-0003 §6 gains `GRANT`
  beside IPC. The draft's rejected options are folded in, and it is not retained.
- **Drift between the documents corrected, 2026-11-06.** RFC-0002 gains a dated amendment: the retired
  docs repository is now deleted, not private. Threat-model O-20 says "signed" rather than "GPG-signed",
  since commits carry GPG or SSH signatures and both show Verified, and its header no longer says
  "once merged". RFC-0003a and RFC-0007 record that `pool_split` still has no ABI row, which only the
  RFC-0003b draft supplies. RFC-0007 §11 and §18 give the demo's granted capabilities `TRANSFER`, without
  which its own `GRANT` refuses them. RFC-0005 and RFC-0007 no longer presume a UEFI stub, leaving x86_64's
  boot path to its boot RFC as `CLAUDE.md` does.
- **A third designated `unsafe` tree approved in principle (2026-09-27), binding nothing yet.** Asked in
  a Claude Code session how the demo's userspace should issue `svc #0`, the maintainer approved in
  principle a small write-ourselves crate, `user/abi`, whose `src/arch/**` would become a third tree
  where `unsafe` is permitted, beside `kernel/src/arch/**` and `kernel/src/mm/**` — to be proposed in the
  syscall RFC and accepted or rejected there. RFC-0007 (proposed) §12 has since narrowed the tree to trap
  instructions, the discovery-register read and process entry stubs. Nothing changes until RFC-0007 is
  accepted: `CLAUDE.md`'s `unsafe` policy, threat-model O-6 and the workspace lint comments move only
  with its increment 7, and the Borrow Ledger reading it seeks is a separate verdict. Recorded so the
  decision has a trace in the repository, not only in a chat.
- **RFC-0005, RFC-0006 and RFC-0007 reconciled and fact-checked (2026-10-02), still proposed.** The three
  were revised in parallel and had drifted at their seams; a cross-RFC pass aligned them, and an
  independent check of every claim they had flagged as unverified settled each against primary sources:
  QEMU 11.0.3's source and experiments on it, seL4's kernel and RFC-14, Arm's register descriptions, the
  Intel SDM, Linux and TF-A. Seams closed: RFC-0005 names RFC-0006's `SchedControl`, not `Core`, and
  adopts RFC-0007's `region_copy` into its operations table and W^X counts; RFC-0006 follows RFC-0007's
  reusable reply objects, requires `TRANSFER` to move an endpoint into a thread, drops a 44 ms console
  interim that RFC-0007's never-waiting console had made obsolete, and designs the kernel stack-overflow
  path RFC-0005 relied on; the three implementation orders become one, in RFC-0007 §18. Facts settled:
  DTB placement and `-initrd` on QEMU 11.0.3; the TLB no-caching rule cited to the Arm ARM (D8.12) and
  the SDM (§4.10.2.3), with the permission-fault caveat that makes `protect` invalidate; `SCTLR_EL1`'s
  RES1 bits named and sourced; RFC-14's threshold rule, deferral and performance figures quoted, and its
  one-layer return attributed to its budget-limit mechanism. A line-by-line proofread then fixed
  seventy-two smaller defects — argument orders matched to RFC-0007's encoding, verdicts and state tables
  made to agree with their bodies, the `wfi` and FP/SIMD traps RFC-0007 had counted as faults, a
  constitution pointer to a non-existent §11.1, and wrapping. An independent audit against the
  constitution found the three on its vision in substance, and its editorial findings are applied: the
  kernel's store is renamed the object store, so it no longer collides with the content-addressed store;
  RFC-0006's amendment table gains A5 (budgets as caps) and A6 (capabilities resting in a thread), and
  raises its narrowing of priority inheritance as a constitutional question for the maintainer (C1);
  RFC-0007 names the missing receive-side badge register and the rule that the root must not become the
  broker; and `CLAUDE.md` § Licence says that GPL-2.0 sources are cited, never copied. No verdict changed
  in substance: RFC-0005's verdict 7 now names `region_copy`, and RFC-0006's verdict 12 lists the
  amendments its body already implied.
- **Constitution §3 and §7 amended, on the maintainer's authorisation (2026-08-05): the IPC
  doctrine's bulk-data clause, and the pinned AArch64 triple.** §3's "zero-copy page transfer for
  large ones" had become the last doctrinal statement of the mechanism accepted RFC-0004 pruned as
  L4's abandoned long IPC; it now reads "bulk data moves zero-copy through shared-memory regions
  established out of band, IPC carrying only small descriptors", the lineage note crediting the
  correction to RFC-0004. §7 named the pre-soft-float `aarch64-unknown-none` — the triple the code
  changelog records as fatal (FP/SIMD emitted with `CPACR_EL1.FPEN` = 0, dead before the first
  character reached the UART); it now names `aarch64-unknown-none-softfloat`, matching
  `rust-toolchain.toml`, the Dockerfile and the pin check. Both surfaced by the 2026-08-05 bug hunt.
- **RFC-0004's acceptance note and §5 corrected, with this changelog's transcription (2026-08-05, the
  maintainer's).** The acceptance note said "the slow-path copy-vs-map verdict joins the MMU RFC",
  but the revised body it accepted had already settled copy-vs-map by pruning map — the question that
  joins the MMU RFC is shared-memory establishment, and the note (and this file's acceptance entry,
  which transcribed it faithfully) now says so. §5 attributed the "~100 cycle" figure to constitution
  §3, which has never contained a cycle figure; it was the earlier C++ blueprint's, as the RFC's
  original draft correctly recorded.
- **RFC-0003 amended (2026-08-05): §6's derivation-record wording scoped, and the header's O-3
  qualified.** §6 asserted that `derive` "records the parent"; the built table records nothing — a
  test pins the absence of a parent link — and whether any derivation record exists is exactly the
  decision §7 defers to RFC-0003a. A dated amendment scopes §6 to what is actually promised:
  duplication only through an explicit, rights-checked kernel operation. The header's Discharges
  field now says of O-3 what §13 and the earlier amendment already did: destruction case only,
  selective revocation deferred to RFC-0003a.
- **RFC-0001 amended (2026-08-05): the graves check re-run against the grown list.** Its "None of the
  four apply directly" predates §3's growth to seven; a dated amendment records that the three
  additions do not apply to a userspace store either — and that the section's own recorded risk, the
  store acquiring kernel support "for speed", is precisely the first of the new graves.
- **Threat model §6 amended (2026-08-05): the Built definition gains its missing clause.** "Built"
  now requires the mechanism be enforced at the boundary it guards, not merely exist in the tree and
  be exercised by CI — closing a reading under which O-1 and O-2 would already qualify through the
  host-proven capability crate while nothing yet enforces either at B1. O-1 and O-2 gain notes
  recording exactly that state: mechanism host-proven, binding at B1 when the syscall surface lands.
  The Built ratio remains three of twenty-seven, now unambiguously.
- **Four broken cross-references corrected in the accepted documents (2026-08-05), found by a
  repository-wide bug hunt.** All four are mechanical: a citation pointing at the wrong section or
  the wrong document, with no change to what any document decides. Recorded here rather than edited
  silently, because an accepted document's body is a record.
    - **RFC-0003 §11** cited the open questions as "(§13)"; §13 is *Obligations discharged* and the
      open questions are §14 — as the RFC's own acceptance note and the capability crate both already
      said. A typo present since the RFC was drafted.
    - **RFC-0004 §14** said the scheduler RFC is what "§6 and §9.2 wait on"; §6 is capability
      transfer and names no scheduler dependency. The scheduling-context donation that waits on the
      scheduler is §4, which the RFC's own §12 confirms.
    - **Threat model O-18** pointed at "(see §7)" for its deferral on IOMMU-less hardware; §7 (Out of
      scope) carries no DMA item. The acceptance is §9's, *Residual risks accepted*.
    - **Threat model O-6 and §11** attributed to the constitution a designation it does not make (the
      module list `arch/**`, `mm/**` is `CLAUDE.md`'s; the constitution requires designation without
      naming modules), and to RFC-0002 a keep-rejected-RFCs practice it never states (the rule is
      `CONTRIBUTING.md`'s).
- **Constitution §3 amended, on the maintainer's authorisation (2026-08-01): three graves added from
  the second prior-art review.** The "known graves to avoid" list gains *drivers pulled into the
  kernel for the fast path* (vhost-net's CVE-2019-14835 guest-to-host-kernel escape, the userspace-
  driver doctrine argued by counterexample), *compiled-in but unused device paths* (VENOM,
  CVE-2015-3456 — a floppy controller exploitable with no floppy configured; "absent beats disabled"),
  and *the catch-all right that decays into root* (CAP_SYS_ADMIN — a standing review rule on `Rights`
  growth). All three are documented production disasters the review mapped to Setonix decisions;
  taking them as graves makes the doctrine list say so.
- **Constitution §10 clarified, and the threat model's §8 reconciled with it (2026-08-01): where the
  broker binds.** The roadmap's Phase 2 — Voice now states that scheme mediation begins there (the
  scheme registry is the first broker-shaped component), and Phase 3 — Soul names the *full* broker
  (grant policy, prompt surface, revocation). This removes a disagreement the second prior-art
  review's follow-through exposed: the threat model's §8 binds O-10 (confused deputy) and O-11 (scheme
  escape) in Phase 2, which is correct because mediation exists from the scheme registry — but §10 had
  grouped the whole broker under Phase 3, so §8 appeared to contradict the roadmap it maps against.
  Both documents now agree: *mediation* (the O-10 surface) starts in Phase 2; the *broker pillar* and
  its own obligations O-21..O-23 land in Phase 3. §8 gains a paragraph stating the split explicitly.
- **Threat model amended (2026-08-01): seven obligations from the second prior-art review, and a
  fast-forward clause on O-15.** The
  [virtualisation and containment review](research/0002-virtualisation-and-containment-prior-art.md)
  surfaced gaps that no existing obligation covered; per §11's "new surface, new obligation" rule they
  are appended with the next free numbers (never renumbered): **O-21** mediation auditability, **O-22**
  broker compromise containment, **O-23** fail-closed mediation (the three broker obligations that
  close O-10's neighbourhood — the only obligation the review's completeness critic found unfed);
  **O-24** update closure integrity (mix-and-match and wrong-software) and **O-25** bounded update
  transfer (endless-data); **O-26** bounded service per client (A5's userspace half, where O-7 is its
  kernel half); and **O-27** explicit authority at spawn (the runc leaked-fd escape as a capability
  obligation). O-15 gains a fast-forward clause. The §8 phase table binds each to its phase, and the
  Built ratio is restated honestly as three of twenty-seven — the additions raised the denominator,
  not the numerator.
- **RFC-0004 amended (2026-08-01): the budget-donation temporal-denial protocol.** The second
  prior-art review found that seL4 MCS — the scheduling-context-donation model §4/§8 borrow — ships
  with a named hole: a donated budget expiring inside a passive server stalls it holding request
  state, the temporal twin of §8's withheld-reply denial. A new Amendments section commits to the
  two-part answer for the scheduler RFC to implement (a minimum-budget threshold checked at `call` on
  the endpoint, per seL4 RFC-14, plus a defined recovery in which the reply object delivers a visible
  timeout failure rather than a silent stall), naming the third scheduling hazard synchronous IPC must
  handle.
- **RFC-0004 accepted** (2026-08-01, by the maintainer). The IPC design — synchronous unbuffered
  rendezvous, endpoints as RFC-0003 capability objects, virtual-register fast path with a bounded
  copying slow path, move-only capability transfer, `call` with single-use reply objects, bounded
  notifications — is accepted in the form the 2026-07-30 prior-art review revised it to. The §9 open
  questions remain expressly open and join their named RFCs (shared-memory establishment → MMU,
  multi-core rendezvous → scheduler, register budget → syscall ABI). With both halves of the core
  mechanism now accepted on paper — RFC-0003 already built and host-proven — the next design work is
  the initial kernel object set and bootstrap (RFC-0003 §14.4), after which endpoints become the
  capability table's first real consumer.
- **Constitution §3 amended, on the maintainer's authorisation (2026-08-01): the compile-time claim
  is scoped.** The kernel-doctrine slogan "Rust's ownership and move semantics model capability
  transfer at compile time" now reads "…model the kernel's own capability handling at compile time —
  no accidental duplication or use-after-move; cross-process transfer is a runtime table operation
  the generation scheme secures" — the reword the 2026-07-30 prior-art review recommended and flagged
  below, taken exactly as flagged. The borrow checker sees one compilation unit: it genuinely forbids
  a kernel-side capability being duplicated or used after a move (the no-`Clone` `Capability` in the
  capability crate makes that a compiler-checked property), but what a *process* observes when
  authority transfers is a runtime table operation, and the generation checks are what secure it —
  which is why they exist at all. With this amendment the constitution agrees with RFC-0003's
  amendment, the research note and the capability crate's own documentation; it had become the last
  place in the repository making the unscoped claim. RFC-0003 §6 and the research note still quote
  the old sentence, deliberately unedited — they are the historical record of what was reviewed.
- **RFC-0004 revised** (prior-art review, 2026-07-30): its spine held, but four corrections were folded
  in. **§5 no longer maps pages during IPC** — that is L4's abandoned "long IPC", removed by every
  modern L4 and hostile to verification; bulk data now goes through a shared `Region` capability
  established out of band, with IPC carrying only a small descriptor, and the in-message slow path is a
  bounded small copy. The **fast path uses virtual message registers** (seL4), not a hard-committed
  physical set, and the ~100-cycle figure is reframed as software-logic, not round-trip. **Direct
  switch is priority-aware and `call` is scheduling-context donation** — the real synchronous-IPC
  hazard the review surfaced is scheduling coupling, not deadlock, so IPC couples to the scheduler RFC.
  The **reply is a first-class one-time object** (seL4 MCS), destroyed on caller death, with the
  withheld-reply denial (Shapiro 2003) named and answered by the userspace watchdog. The fast path is
  stated to be capability-transfer-free by design.
- **RFC-0003 amended** (prior-art review, 2026-07-30): its spine holds, but the revocation deferral
  (§7-B3) is upgraded to a decision RFC-0003a must make — §6's broker-bypassing `TRANSFER` makes
  broker-mediated revocation unreachable, and "badges + one-level link" cannot express multi-level
  transitive revocation; per-client eviction is named a day-one gap (O-3 half-discharged); §6's
  compile-time claim is scoped to the kernel's internal representation (the cross-process transfer is
  runtime, as RedLeaf's own group concluded ownership types cannot span protection domains); and the
  generation scheme's load-bearing invariants are stated. Full reasoning in the research note.
    - **Flagged for the maintainer, not taken — Constitution §3.** Its slogan "Rust's ownership and
      move semantics model capability transfer at compile time" overreaches: the borrow checker sees
      one compilation unit, so it models the kernel's *internal* capability handling, not the
      userspace-observable cross-process transfer (a runtime table operation). Recommended reword:
      *"…model the kernel's own capability handling at compile time — no accidental duplication or
      use-after-move; cross-process transfer is a runtime table operation the generation scheme
      secures."* §3 is constitution text, so this is the maintainer's to take or leave.
- **Constitution touched, twice, on the maintainer's authorisation, when the threat model landed.**
  Both are factual or pointer updates rather than changes to any clause, and both are logged because
  constitutional amendments always are, however small.
    - The **Status line** no longer calls the threat model "the last outstanding Phase 0 deliverable" —
      false the moment it merged — and now reads that Phase 0 is complete: the constitution, the settled
      Borrow Ledger and the threat model are all written, with the kernel booting, greeting and
      reporting its own faults.
    - **§9's header** was "(seed — to be expanded)"; it now reads "(seed; expanded in
      `docs/threat-model.md`)". §9's body is unchanged and remains the seed and the one-screen summary
      the full document expands — the pointer just stops the header promising an expansion that now
      exists.
- **The documents moved into the kernel repository, and the docs repository is retired** (2026-07-26,
  maintainer's decision; RFC-0002 amended to record it). The two-repository split was double overhead
  for a single maintainer — every cross-reference was a URL, every convention existed twice — and the
  project is young enough that nothing external breaks. The docs repository's full history was
  **merged, not copied**: all of its signed commits are ancestry of this repository now, so the paper
  trail keeps its provenance and its signatures in public. The constitution lives at
  [`CONSTITUTION.md`](../CONSTITUTION.md) in the repository root, bound into every session by the
  repo-root `CLAUDE.md`; RFCs stay under `docs/rfcs/`; this file continues as the documents'
  changelog. A dedicated GitHub Pages repository can still be added later if fancied — RFC-0002's
  Decision 4 anticipated exactly that, and it survives the consolidation unchanged.
- **§5.3 amended: authorship of the kernel core may be delegated; understanding and merge authority
  may not.** The clause previously read "Hand-write the learning core", reserving kernel hot paths to
  the maintainer. It now reads "Review the learning core line by line". The maintainer's decision,
  and a narrower change than it first appears:
    - §5.1 and §5.2 are untouched in substance and are now the load-bearing safeguards. The maintainer
      still directs, decides, and **alone merges**; nothing lands that they cannot explain. §5.1 gains
      the words "and alone merges" to say so explicitly rather than by implication.
    - §4's **Author** column flips to "AI-first, maintainer reviews line by line" for the rows that
      previously read human-first. The **Verdict** column is untouched: "write ourselves" is a claim
      about where a design comes from, not about whose hands are on the keyboard, and the ledger's
      preamble now says so, because conflating the two was the ambiguity that made the amendment
      necessary.
    - The amendment adds a pacing constraint rather than only removing a restriction: work arrives in
      increments small enough to review honestly, one subsystem at a time, design settled on paper
      first. **A change too large to review is not delegation, it is abdication** — and the reviewer,
      not the author, decides what is too large. Without that clause the amendment would preserve the
      letter of §5.2 while destroying its point, since an unreviewable diff is un-understood by
      construction.
    - Deliberately amended *in place* rather than by inserting a new principle: §5.4 and §5.5 are
      cross-referenced from a dozen files across both repositories, and renumbering would have broken
      every one of them silently.
- **Status line corrected.** The opening said "Pre-code. Design phase. This document precedes the first
  commit." It no longer does — the kernel boots on QEMU aarch64 `virt` and CI proves it on every push.
  A document that misstates the state of the thing it governs is the first place a reader loses trust.
- **The former name pruned from the opening.** The parenthetical recording that the project began as
  BlueOS and was renamed in July 2026 has been removed. It told a reader nothing about what Setonix is
  or why, which is the only job that opening paragraph has, and §1's coherence rule applies to the
  document's own prose as much as to its subsystems. Nothing is lost — the sentence remains in this
  repository's git history, which is where provenance belongs. Provenance is part of the record, not
  part of the statement of what the project is.
- **§4 Borrow Ledger amended**, per RFC-0001. The filesystem row loses "initially" and its
  revisit-on-a-schedule clause: RedoxFS now serves `file://` for mutable data *and* backs the store's
  substrate, to be revisited only if verification at rest or measurement demands it. The app-format row
  gains an explicit note that it owns the store's semantics and interface — which is what the pillars
  rest on — and not its on-disk substrate. A preamble sentence records that where a row cites an RFC,
  the RFC holds the reasoning and the row holds only the verdict.
- **§7 amended.** The clause stating that `.devcontainer/` "lives in the repo beside this file" was made
  false by moving the constitution here while the devcontainer serves the kernel repository; it now
  names the kernel repository explicitly.
    - §7 also claimed "CI runs the same image", which was untrue when written — CI installed a
      toolchain on a bare runner and took QEMU from the runner's own packages. The first draft of this
      amendment weakened the clause to describe that reality. **That was the wrong direction**, and the
      maintainer rejected it: the promise was right and the implementation was wrong, so the
      implementation changed. CI now runs inside the devcontainer image built from the same Dockerfile,
      and §7 states the guarantee more strongly than before, along with its consequence — that the image
      must be able to run *every* check a contributor is asked to run.
    - The general principle, worth stating once here because it will come up again: when a document and
      the world disagree, establish which one is wrong before editing either. Amending law to match a
      shortcut is how a constitution becomes decoration.
    - §7 gained a clause recording that the workshop now practises the pillars on itself: tools are
      fetched from their authors at pinned versions and verified by hash or signature, rather than
      taken from the host distribution. The occasion was concrete rather than theoretical. While
      setting the development environment up, Debian 13 turned out to ship QEMU 10.0.11 against
      upstream's 11.0.3 — a whole major version of the emulator this kernel is tested on, withheld by a
      packaging decision nobody on this project made. Pillar 3's gatekeeper problem appeared inside our
      own build before the kernel had finished printing its first line, which is a better argument for
      the pillar than anything that could have been written about it. Where a tool publishes no upstream
      binary at all, the distribution's build is used and labelled as a gatekeeper not yet removed.
- Layout flattened per RFC-0002: `docs/rfcs/` became `rfcs/`, and `threat-model.md` will sit at the
  repository root.
- **`prior-art/` dropped** before it was ever built, and RFC-0002 amended to say so. The plan had been
  to archive the earlier attempts here as provenance. They were dead ends, were never public
  repositories, and Setonix does not draw on them — so keeping their archives would be preserving a
  lineage the project has no use for, which is exactly what §1 and §5.4 argue against. The Borrow
  Ledger already records lineage for everything Setonix genuinely borrows from, which is the provenance
  that matters. The promise is removed from `README.md` and `CONTRIBUTING.md` rather than left standing
  as a directory that never appears: a document that promises something it never delivers teaches its
  readers to discount the rest of it. The repository is already named `docs`; a nested `docs/` inside it
  was redundant and would have had to move again when the book's source root was chosen.
- The constitution's two opening epigraphs became one blockquote with two paragraphs, so that
  markdownlint's `MD028` passes without the rule being disabled. Reformatting project law is the
  cheaper of the two options: a loosened rule stops catching the same class of problem everywhere else,
  permanently, to avoid one edit here.
- **research/0001's description of Barrelfish corrected.** It had called Barrelfish's capability system
  "flat". Per its capability-management note TN-013, Barrelfish keeps capabilities in CNodes, a two-level
  L1/L2 table, and every copy in a per-core mapping database, with delete and revoke across cores run as a
  two-phase commit; the paragraph now says so, in the words RFC-0003a uses. The conclusion it supported, that
  cross-table revocation costs a mapping database a flat table avoids, is unchanged.

### Outstanding Phase 0 deliverables

The constitution's roadmap §10 named two items before Phase 1 may begin. Both are done — Phase 0 is
complete, as the constitution's status line records:

- ~~`threat-model.md` — expansion of the §9 seed~~ — done; landed as `docs/threat-model.md`,
  recorded under Added above.
- ~~Settling the Borrow Ledger~~ — done, by RFC-0001 and the §4 amendment above.

[Unreleased]: https://github.com/setonix-os/kernel/commits/main
