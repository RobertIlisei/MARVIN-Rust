# ADRs + per-project memory

Two persistent layers that live in the user's project and survive across MARVIN sessions, git clones, and time. Together with the knowledge graph, they form the **three-layer ramification stack** — how MARVIN stops month-8 changes from silently breaking month-2 decisions.

## The three layers

| Layer | Location | Size | Written at | Read at |
|---|---|---|---|---|
| 1. Knowledge graph | `<workDir>/graphify-out/` | MB-scale | refreshed after turns | Discover and Impact steps |
| 2. ADRs | the project's ADR directory | KB per record | Decide step | Discover step |
| 3. Memory | `<workDir>/.marvin/memory.md` | small; one line per fact | when a durable fact appears | injected and `recall` |

The graph is covered in [Graphify integration](./graphify-integration.md). This page covers the two text-based layers.

## Architecture Decision Records

### What an ADR is

A short Markdown file capturing *why* a design decision was made. Usually 1-3 pages. Written once, at decision time. Read by every future MARVIN session before that area gets touched.

ADRs persist decisions that **structural analysis cannot see**. The graph can tell you that `lib/auth.ts` is imported by 12 files. It *cannot* tell you "we chose tenant isolation via RLS, not middleware, because a 2025-Q4 incident with realm leakage across request handlers forced the decision."

### Template

```markdown
# ADR-0042 — Short imperative decision statement

**Status:** Accepted (or: Proposed, Superseded by ADR-0051, Deprecated)
**Date:** 2026-04-19
**Deciders:** <names>, MARVIN

## Context

Why is this decision happening now? What forces are at play? What's
the constraint that made the status quo untenable?

## Decision

The decision itself, stated as an imperative. "We will use X because Y."

## Consequences

What becomes true once this is adopted. Positive and negative.
Include the things that get harder, not just the things that get
easier.

## Alternatives considered

At least 2, usually 3. For each: what it is, why it's plausible,
why it was rejected.

## Related

Links to: the ADR this supersedes, the PR that implements it,
the memory.md entries it turned into gotchas.
```

### Numbering

Monotonic. ADR-0001 is the first decision ever made for this project; ADR-0042 is the 42nd. Never overwrite a number. A superseded ADR keeps its number and gets a `Status: Superseded by ADR-NNNN` header.

### When to write one

Two surfaces, same answer from different angles.

**Soft criteria (this doc, for humans):** write an ADR when the decision is material, structural analysis can't recover it from code alone, and it bounds future work. Skip for typos, internal refactors that don't change contracts, or trivially-obvious choices.

**What MARVIN uses at turn time:** the triggers, anti-triggers and template are
in the `marvin:adr` skill
([`core-skills.ts`](../../sidecar/packages/runtime/src/core-skills.ts)). They
cover foundational choices, public API shape, persistent data, security
boundaries, default models, new MCP servers, cross-cutting constraints,
superseding an ADR, and any decision you call ADR-worthy.

**The test when the list does not cover it:** would a later session, reading only
the code and the commits, understand why this was chosen and reach the same
conclusion?

MARVIN keeps ADRs in `docs/adr/`, `docs/adrs/` or `docs/decisions/`.

### MARVIN and ADRs

- The 20 most recently changed ADR titles are in the context. MARVIN searches the
  knowledge graph for the rest before changing an area.
- A material decision is drafted as an ADR, reviewed by the advisor, and waits
  for your approval.
- When ADRs or memory are missing, a reminder says so and the
  `marvin:workflow-audit` skill proposes them.

### Reading your own ADRs

```
ls <project>/docs/adr/
```

MARVIN's own ADRs are at [`docs/decisions/`](../decisions/). MARVIN's decisions-for-MARVIN start with [ADR-0001](../decisions/0001-single-assistant.md).

## Per-project memory

### What memory is (ADR-0042)

A **curated durable-facts layer**: `<workDir>/.marvin/memory.md` is a
one-line-per-fact **index**, and each fact is a small file under
`<workDir>/.marvin/memory/<slug>.md` (frontmatter `name` / `description` /
`type`). Plain Markdown. It is written **only through the `remember` tool**; the
gate refuses a direct write. `remember` writes the fact file, rebuilds the index,
**supersedes by name** (not blind append), caps length, and **rejects
activity/status content**. `recall` searches it.

Memory captures **gotchas, invariants, hard constraints, "we decided Y because
Z was broken" items, and external facts of record** that the next session can't
re-derive from ADRs, git, or the changelog. It does NOT hold what you
implemented (→ git/changelog), decisions (→ ADR), or verification/commit status
(ephemeral). An earlier append-everything model let a real project's memory.md
balloon to 419 KB / ~99 % redundant — the cause of the [context-budget
fix](../decisions/0041-project-graph-lifecycle-and-context-budget.md).

### Format

```markdown
# Project Memory Index

- [Tenant id is realm not org](memory/tenant-id-is-realm-not-org.md) — carried over from 2023 migration, too expensive to rename
- [Webhook retries handled by the queue](memory/webhook-retries-handled-by-the-queue.md) — don't add retry logic inside the handler
```

…with `memory/tenant-id-is-realm-not-org.md`:

```markdown
---
name: Tenant id is realm not org
description: carried over from 2023 migration, too expensive to rename
type: project
---

Tenant id is `realm`, not `org` — a 2023-migration carryover that's too
expensive to rename now. Anything keying on tenant must use `realm`.
```

### What belongs in memory vs an ADR

Heuristic: if a 6-months-later reader would ask "why" and the answer is long, write an ADR. If the answer is "because X was broken," write a memory entry.

| Example | Memory or ADR? |
|---|---|
| "Tenant id is `realm` not `org`" | Memory — short, specific gotcha |
| "We use RLS for tenant isolation instead of middleware" | ADR — material design, multiple alternatives |
| "Rate limits are 100 req/s for /search, 1000 req/s elsewhere" | Memory — constant, compact |
| "We built our own queue instead of using Redis" | ADR — has alternatives, consequences |

### MARVIN's behavior on memory

- A short index is injected whole. A long one is replaced by the number of facts
  and the newest few; MARVIN fetches detail with `recall`.
- A durable fact found during work is recorded with `remember`. Activity and
  status are not.
- **Supersede, don't pile up.** Re-using a fact's `name` updates it in place;
  the index is rebuilt from the fact files, so it never drifts. A bloated log can be distilled
  into fact files by asking MARVIN to do it.

## Why these live in the user's repo, not MARVIN's data dir

The ADRs and memory travel with the code. They survive `git clone`. They're visible in code review. A new team member checking out the repo can understand the project's history without access to MARVIN.

Files under `.marvin/` travel only if you commit them.

If these lived in `~/.marvin/`, they'd be machine-local — lost on reinstall, invisible in review, useless to anyone but the original author.

See [Isolation contract](./isolation-contract.md) for the full rationale.

## A project with no ADRs or memory

MARVIN says what is missing and can propose first ADRs from what it finds. It
writes them only when you agree. See
[`workflow-health.ts`](../../sidecar/packages/project-context/src/workflow-health.ts).

## Reading the files elsewhere

The notes are plain Markdown. See [Obsidian](../guides/obsidian.md).

## Related

- [Isolation contract](./isolation-contract.md) — why these live in the user's repo.
- [How MARVIN works](./eight-phase-workflow.md) — where ADRs and memory are written and read.
- [Graphify integration](./graphify-integration.md) — the third layer of the ramification stack.
- [Backlog](../guides/backlog.md) — deferred work, as opposed to facts.
