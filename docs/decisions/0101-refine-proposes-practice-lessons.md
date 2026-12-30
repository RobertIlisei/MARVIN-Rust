# ADR-0101 — `/refine` proposes lessons and writes none

**Status:** Accepted · **Date:** 2026-09-01

## Context

A session learns things the next one would have to learn again: an assumption that cost hours, a diagnosis that led nowhere, a command that behaves differently here. Unless somebody asks for them, they end with the session.

A model that saves its own lessons fills the memory with praise and commonplaces. A model that reviews its own work is not independent. So the review of a session has to be a proposal, with evidence, and about lessons only.

## Decision

1. **`/refine` asks MARVIN to go through this session and to propose lessons.** Words after the command are an additional instruction. A mention of the command inside a sentence does not start it.
2. **It writes nothing.** The instruction forbids `remember`, `backlog_add` and any edit. The user decides what is kept, and MARVIN then saves it in the usual way, with the usual limits ([ADR-0042](./0042-memory-as-durable-facts.md), [ADR-0044](./0044-project-backlog.md)). There is no write path of its own.
3. **At most five proposals; fewer is better, and none is a valid answer.**
4. **Each has three parts:** the lesson in one line as an instruction to a later session, the evidence from this session (what was tried, what happened), and where it belongs. That is `remember` with type `practice` for how to work, `remember` with type `project` for a fact about the code, or `backlog_add` for work.
5. **Without evidence from this session there is no proposal.** What is already in a decision record, the changelog, git or memory is left out as well. MARVIN's own prompt, decision records and plan files are not a subject.
6. **A `practice` fact without evidence is refused when it is saved.** `remember` demands a body of at least 80 characters for this type.
7. **It is not an audit.** Whether claims were true, or a Definition of Done was met, is for the session auditor, who is independent of the session ([ADR-0059](./0059-session-auditor-runtime-dispatched-read-only.md)). Findings of an audit that the user shares may serve as evidence.

## Consequences

- Lessons get in one at a time, after somebody has read them.
- Rules 2 to 5 and 7 are the text of the command and nothing enforces them. Rule 6 is a check of length: it cannot tell whether the evidence is true.

## Where it is enforced

- `rust/settings/src/tables.rs`: `NATIVE_COMMANDS`, the text of `/refine`; `rust/settings/src/slash.rs`: `expand_native`. Tests: `refine_…` in `rust/settings/tests/slash.rs`.
- `rust/notes/src/tools/memory.rs`: `MIN_PRACTICE_BODY_CHARS`. Test: `rust/notes/tests/memory_practice.rs`.

## Alternatives not taken

- Save the lessons automatically at the end of a session: nobody reads them before they count.
- Let the lessons change MARVIN's prompt: one session would change all others.
