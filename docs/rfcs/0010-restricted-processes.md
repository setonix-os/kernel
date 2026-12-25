<!-- SPDX-License-Identifier: GPL-3.0-or-later -->

# RFC-0010 — A restricted process with one text channel

| Field | Value |
|-------|-------|
| Status | Proposed, 2026-12-25 |
| Scope | Optional userspace service for a local language model with a fixed destination |
| Depends on | RFC-0003, RFC-0004, proposed RFCs 0003a and 0005–0007, RFC-0009 |
| Evidence | Host-tested reference in [supervision/](../../supervision/src/lib.rs). No deployed supervisor or isolated process yet. |

## 1. Goal

Let a local application process a line and return a line. Even a model that obeys malicious
instructions must be unable to choose another destination, spend beyond its grant, grant
itself tools or restart after the operator stops it. Pillar 2 puts the authority outside the
model. An application that needs more resources can request a different set of grants.

## 2. Kernel obligations

- Start the worker with private memory, a bounded execution budget and an empty capability
  table. The supervisor retains the Process capability. Strip `TRANSFER` and `DUPLICATE`
  during delivery of the worker's sole send-side grant (RFC-0007 §8). The broker can use a
  forwarder under RFC-0003a. Give the worker no Console, devices, directories, sockets, clock
  service, shared mappings, allocation authority or supervisory handles.
- The worker calls the trusted service to fetch input and submit output. Use a distinct
  endpoint for each grant. Sharing one requires a kernel-delivered badge that uniquely
  identifies the grant (RFC-0003a §6). A worker-provided word, role name or ticket cannot
  identify an operator. Both directions use the bounded data-only path in RFC-0007 §7. Never
  translate payload words into capabilities. The service accepts no delegation on this path.
- Keep fault reporting independent. The future fault endpoint receives only the information
  its authorised supervisor needs. Neither register dumps nor debugging consoles are available
  to a confined worker. The current silent boot halt is unsuitable for a running system.
- A supervisor must have independent CPU time, memory and a control endpoint. Bound the total
  CPU budget, replenishment, mapped frames and service queue per worker. On revocation stop
  scheduling it, cancel blocked delivery, revoke outstanding grants and tear down the process.
  Only the grantor can arrange a fresh launch. Revocation alone cannot recall work a server
  has begun (RFC-0006 §7). Services must check again before releasing a result.

## 3. Trusted userspace

The reference accepts one local session at a time. The operator chooses the destination when
constructing the supervisor. Only its trusted owner may start, stop, restore, set budgets or
report a storage outcome. Hold that authority separately from the worker-facing interface.
A line containing an administrative command is just text.

The first profile allows one line of 1–256 printable ASCII bytes with at least one visible
character. Reject an invalid message in full in either direction. A transport adapter must
bound the total length, number of fragments, outstanding work and assembly time *before*
collecting a line. It must bind fragments to a single live request, reject gaps and discard
partial input on cancellation. Render text literally. The renderer owns all line endings and
terminal controls.
This deliberately narrow repertoire excludes many languages. A future Unicode profile needs
its own tests for directional controls, hidden separators and terminal behaviour.

### Register framing for the reference service

The worker fetches an input by making an empty data call. A text frame, in either direction,
uses tag 4 and four words. The first word carries total line bytes in bits 0–15, byte offset
in bits 16–31 and zeros above. The other three words carry at most 24 bytes, low byte first
within a word. Every frame except the last is full. Unused payload bytes must be zero.
One line takes at most eleven frames. No payload field names the speaker or selects a ticket.

For a long prompt the service queues one immutable line and charges its full size once.
Each empty call fetches the next frame under the same trusted binding. Every fetch checks
expiry. No reply is accepted until the final prompt frame has been handed over. A stop or
restore cancels the unsent suffix. Do not retry a failed handover with the same ticket.

The trusted service binds the transport to the current turn. On the first reply fragment it
reserves the declared byte count. Accept only the next offset and the original total. A bad
frame consumes that turn. A partial reply cannot reach storage or a sink. Dropping a session
also drops partial text. The same absolute deadline applies throughout. This format is local
to the reference service and does not change general-purpose IPC.

## 4. Stop, storage and recovery

1. A fresh supervisor starts stopped. A trusted clock supplies monotonic ticks. Use a fresh,
   non-reused instance identifier, including across service restarts. Never snapshot the
   supervisor with the worker.
2. On explicit start, bind an expiry, a turn limit and a combined input/output byte budget.
   Charge the input and issue a unique ticket at direct handover or, for a framed prompt,
   when it is queued before the first fetch. Keep at most one
   outstanding turn. Tickets correlate operations and grant no authority.
3. Stage one immutable reply, charge its bytes and submit that exact content with its
   ticket to trusted storage. Wait outside the supervisor's critical section. Retain the
   worker's durable state separately from authority. Confirm the commit using the trusted
   storage endpoint. A worker assertion that a save succeeded has no effect.
4. Only a matching durable acknowledgement can release the staged line. Recheck the deadline
   and ticket at the final sink. Serialise that single nonblocking handover with STOP. The
   sink must accept a complete line or refuse it. A later asynchronous queue would need its
   own cancellation and authorisation check at the actual release point.
5. STOP and restore drop both the grant and pending work. A lost acknowledgement or failed
   storage operation must cause the service to stop on timeout or explicit failure. Recovery
   reconciles durable records before an operator starts a fresh session. Never replay a
   pending reply automatically. A crash can leave a committed turn without a delivered reply.
   Previously delivered bytes cannot be recalled.

## 5. Evidence and limits

Run `cargo test --locked -p setonix-supervision`. Exercise expiry while work is pending,
STOP at both stages, restoration, mismatched and repeated completions, ticket exhaustion,
storage and sink failures, quotas and text rejection. The service must keep audit metadata
separate from private content (O-21 and O-28). The reference redacts messages and supervisor
state from debug output. Audit storage, authentication and crash recovery remain service work.

The [host integration test](../../supervision/tests/restricted_service.rs) connects the grant,
register transfer and userspace reference with a synthetic worker and a memory-only sink. The
scheduler, address spaces, independent stop path and production IPC must still be integrated
and tested together. O-28 remains **Designed**. A character filter cannot determine truth or
intent. Even an approved text channel can disclose anything the worker has been allowed to see.

## 6. Alternatives and lineage

A raw Console grant would expose a device protocol. A universal tool credential would let the
worker decide which effects to exercise. Both exceed this profile. Keeping text validation in
userspace leaves other applications free to use ordinary binary IPC.

[MITRE CWE-150](https://cwe.mitre.org/data/definitions/150.html) (CWE 5.0, 2026-10-28) describes
escape handling in terminal output. The reference rejects controls before a line can reach
a sink. [seL4's IPC tutorial](https://docs.sel4.systems/Tutorials/ipc.html) (consulted 2026-12-25)
distinguishes kernel-delivered endpoint badges from message contents. In Setonix a badge
identifies a grant, which is why this profile also forbids onward transfer. No implementation
code is borrowed.
