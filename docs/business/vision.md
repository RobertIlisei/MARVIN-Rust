# Vision

What MARVIN is trying to be.

## The problem

A developer working with an AI coding assistant mostly has two choices:

1. **A chat beside the editor.** You prompt, it answers, you accept a diff.
2. **A team of agents.** Lead agents hand tasks to role agents through a task layer.

The first is fine for small changes and gets weaker as a project grows: nothing shows the assistant what a change will touch, or which decision it breaks.

The second adds hand-offs, and each hand-off loses context. In sequential code work that makes errors harder to see, not easier.

## The bet

**A single capable assistant, operating with the same context-management discipline a senior engineer would use, beats both alternatives.**

Concretely that means:

- **One context, one conversation, one Claude session.** No handoffs, no kanban-as-source-of-truth, no "agent teams." See [ADR-0001](../decisions/0001-single-assistant.md).
- **Persistent per-project state** in the project's own repo — ADRs (why), memory (gotchas), knowledge graph (structure). Travels with the code, survives session boundaries, visible in review. See [ADR-0005](../decisions/0005-per-project-isolation.md).
- **Structural rigor** — a working method that forces blast-radius analysis and ADR discipline on material changes, skipped for trivial ones, with gates in code for the parts that must hold. See [How MARVIN works](../concepts/eight-phase-workflow.md).
- **User as overwatch** — not a rubber stamp at the end. The confirm gate, the visible state of every tab and the inline diff exist to support that.

If the bet is right, a sufficiently-disciplined single assistant closes more of the gap to human senior-engineer quality than a multi-agent architecture does, while being easier to reason about when things go wrong.

## Non-goals

MARVIN is not trying to be:

- **A replacement for Claude Code.** Claude Code is Anthropic's coding tool; MARVIN is a native macOS IDE that runs it.
- **A hosted product.** No MARVIN server, no analytics, no cloud dashboard. The app runs on your Mac; model calls go to the provider you choose.
- **Multi-tenant.** One user, one machine. If a team wants MARVIN, each member runs their own.
- **A general-purpose agent framework.** MARVIN is specifically for pair-programming. Other workloads (bulk research, data processing) are not in scope.
- **Framework-prescriptive.** Per [ADR-0005](../decisions/0005-per-project-isolation.md), MARVIN works the same way on a rocket-guidance solver as on a web shop. Specific-framework assumptions stay in the user's project.

## What success looks like

- On a real project, month over month, the graph, ADRs and memory catch changes
  that would otherwise break an earlier decision.
- The working method feels like a forcing function, not ceremony. Material
  changes get ADRs; trivial ones do not.
- The failure modes are few and understood, and the ones that repeat become
  rules the user approves.
- There is evidence, one way or the other, on the single-versus-multi-agent bet.

## What MARVIN deliberately leaves on the table

- **The hosted-product business model.** MARVIN doesn't aspire to be a SaaS.
- **Maximum adoption.** macOS only, and you bring your own access to Claude. This is a tool for experienced developers.
- **Broad framework compatibility.** MARVIN works with any codebase, but the onboarding assumes the user has opinions about their stack. Zero-config beginners are better served by Claude Code.
- **Multi-agent features "just in case."** Every time the design gets tempted toward multi-agent, [ADR-0001](../decisions/0001-single-assistant.md) is the answer.

## Related

- [Overview](../getting-started/overview.md) — what MARVIN is.
- [Cost tracking](../operations/cost-tracking.md) — what a turn costs.
- [License](../../LICENSE)
- [ADR-0001 — single assistant](../decisions/0001-single-assistant.md)
- [ADR-0005 — per-project isolation](../decisions/0005-per-project-isolation.md)
