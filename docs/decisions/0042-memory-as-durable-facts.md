# ADR-0042 — Project memory holds durable facts only

**Status:** Accepted · **Date:** 2026-06-14

## Context

Something has to carry knowledge from one session of a project to the next. A file to which every session adds what it did fills with work that git, the changelog and the decision records already hold. It then costs context in every session, and the few facts that matter are lost in it.

A sentence in a prompt that says "write only facts" does not hold. The tool that writes has to refuse the rest.

## Decision

1. **Memory is a curated set of facts** that the next session cannot derive from the code, git, the changelog or the decision records: invariants, gotchas, hard constraints, external facts, and lessons about how to work in this project. What was implemented belongs in git, a decision in an ADR, a status nowhere, and work that is still to do in the backlog ([ADR-0044](./0044-project-backlog.md)).
2. **One file per fact, and an index.** A fact is `.marvin/memory/<slug>.md`, with `name`, `description` (the hook) and `type` in its header. `.marvin/memory.md` is the index, with one line per fact: `- [[memory/<slug>|<name>]] — <hook>`. The index is built again from the files at every write. Both are in the project and belong to the user.
3. **`remember` is the only way for a model to write.** It takes `name`, `hook`, and optionally `body` and `type`; a source, a date, and how a tried approach ended are in [ADR-0157](./0157-a-fact-shows-up-when-it-is-needed.md). The slug comes from the name and has at most 60 characters. The same name updates the fact in place.
4. **Limits.** The hook has at most 200 characters and is made one line. The body has at most 2000 characters; without one, the hook is stored as the body. What is over a limit is refused, not cut.
5. **Types.** `user`, `feedback`, `project` (the default), `reference`, `practice` and `tried`. A `practice` fact says how to work here ("we tried X, it was wrong, do Y instead") and needs a body of at least 80 characters that tells what happened ([ADR-0101](./0101-refine-proposes-practice-lessons.md)).
6. **Refused content**, looked for in the hook and the body:
   - commit status: `not committed`, `not pushed`, `committed/pushed`;
   - results of checks: `vitest`, `tsc clean`, `eslint`, counts such as `12/12 tests` or `12/12 passing`;
   - decisions: `landed … ADR-NNNN`, `as-built`, `revision history`.
7. **`recall` reads.** It takes `query` and `limit` (1 to 50, 10 by default), ranks the facts by the words they hold, the rare ones first (ADR-0157), and returns name, hook and path.
8. **The gate keeps every other write out.** `Edit`, `Write`, `NotebookEdit` and a shell command that writes to `.marvin/memory.md` or below `.marvin/memory/` are denied in every permission mode, and the refusal names `remember`. Reading is allowed. `.marvin/memory.archive.md` and `.marvin/session-notes.md` are not protected.
9. **Subagents only read.** They may call `recall`; `remember` is refused to them ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)).
10. **What a session gets at its start.** An index of up to about 400 tokens goes into the project context whole. A longer one is replaced by the number of facts and the five newest, each hook cut to 110 characters, with the instruction to call `recall` for the area at hand.
11. **Session notes are something else.** "Save Session Note" on the scope-met card adds one line to `.marvin/session-notes.md`. That is a log for the user; no session reads it by itself.
12. **An old log is distilled by hand.** The command `/memory-compact` (for Claude Code, in MARVIN's repository) reads a grown `memory.md`, saves the facts through `remember` and moves the rest to `.marvin/memory.archive.md`.

## Consequences

- Memory stays small enough to be read, and it is plain Markdown that the user can open, edit or delete.
- There is no tool to delete a fact. A wrong one is replaced under the same name, or the user deletes the file; the index follows at the next `remember`. What is written by hand into the index alone is lost then.
- The content check knows patterns, not meaning. A status in other words passes, and a real fact with `eslint` in it is refused and has to be worded differently.
- The app has no way for the user to add a fact. They ask MARVIN, or write the file.
- Results of graph queries are kept elsewhere, in `graphify-out/memory/`, and are not project memory.

## Where it is enforced

- `rust/notes/src/tools/memory.rs`: the limits, the types, the refused content, the index and `recall`; `rust/notes/src/tools/memory.json`: what the model reads about the two tools. Test: `rust/notes/tests/memory_practice.rs`.
- `rust/policy/src/gate.rs`: `classify`, the refusal of writes to the memory files; `rust/policy/src/policy.rs`: `marvin_tool_refusal`, the refusal for subagents.
- `rust/context/src/project.rs`: `memory_block`, `newest_facts`; `rust/context/src/texts.rs`: `MEMORY_RULES` and the prompt's part on memory. Test: `rust/context/tests/project.rs`.
- `macos/MARVIN/MemoryLog.swift`: the session note. `.claude/commands/memory-compact.md`: the command.

## Alternatives not taken

- A log that is appended to and summarised now and then: it grows faster than anybody summarises it.
- Memory in MARVIN's own data folder: it would be hidden from the user and would not travel with the project.
- One big file edited by the model: two tabs overwrite each other, and nothing checks what goes in.
