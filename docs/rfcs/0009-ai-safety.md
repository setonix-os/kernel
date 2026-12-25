<!-- SPDX-License-Identifier: GPL-3.0-or-later -->

# RFC-0009 — AI safety and delegated authority

| Field | Value |
|-------|-------|
| Decision | Constitutional amendment requested by the maintainer, 2026-12-25 |
| Affects | [Constitution](../../CONSTITUTION.md) §§2, 5 and 9, [threat model](../threat-model.md) O-28 |
| Implementation | Designed. The runtime checks belong to the services offering delegation. |

## 1. Question

How can a user delegate work to an AI agent while retaining control if the model misunderstands
the request or follows instructions in the material it reads?

## 2. Pillars

Pillars 2 and 5 apply to each delegated action. A tool acting for an agent must use the authority
delegated for the task. Setonix's design provides an identity and capability model for this.

## 3. Decision and alternatives

Enforce the task grant outside the model. A trusted interface lets the user or operator approve a
specific action or a bounded standing policy. The service checks the grant against the actual
operation and destination. Expiry and revocation also apply to delegated copies and queued requests
that have yet to be authorised for execution.

For example, a backup agent may copy a named directory to a particular server each night. A new
destination requires its own authorisation, even if a file in that directory instructs the agent to
change servers. The existing grant can cover unattended runs until it expires or is withdrawn.

Relying solely on model instructions leaves the authorisation decision with the component that
can be misled. Requiring a fresh prompt for every operation makes routine unattended work impractical.
Bounded advance authorisation supports automation while keeping the decision with the user.

## 4. Lineage

The [OWASP prompt injection analysis](https://genai.owasp.org/llm2026/llm012026-prompt-injection/)
describes how external content can steer an agent. The
[OWASP excessive agency guidance](https://genai.owasp.org/llmrisk/llm062025-excessive-agency/)
places enforcement in the system performing the action. Setonix applies those ideas through its
own capabilities, broker and scheme services, including the existing rules for revocation (O-3),
confused deputies (O-10), attribution (O-21) and explicit grants at spawn (O-27).

## 5. Kernel boundary

The kernel checks capabilities. Userspace decides what to delegate and how to obtain approval.
Giving a model a universal tool credential would reintroduce the catch-all right excluded by §3.
An assistant embedded in an application with broader access needs an isolation boundary if it is
to offer a narrower grant. Its prompt alone cannot enforce that separation.

## 6. Costs and limits

Tools must expose operations with enough precision to restrict the resource, effect and destination.
Services must protect the audit trail and avoid recording private payloads or credentials. A model
can still make mistakes within the granted scope. [O-28](../threat-model.md#delegated-ai-actions)
gives a test case and §9 of the threat model records the residual risk.
