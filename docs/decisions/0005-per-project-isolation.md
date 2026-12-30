# ADR-0005 — Each project is isolated from every other

**Status:** Accepted · **Date:** 2026-04-17

## Context

A person works on several projects with different stacks, rules and trust. If MARVIN carries what it learned in one into the next, it gives wrong advice at best and leaks private information at worst.

## Decision

1. **The user picks the project folder, and only that folder is the project.** A turn runs only in a folder the user registered, or in a git worktree that belongs to one. Any other folder is refused with 403, and MARVIN's own install folder is refused too.
2. **What MARVIN learns about a project lives in the project.** Decisions (`docs/decisions/`), memory (`.marvin/memory.md` and `.marvin/memory/`), backlog, plans, settings under `.marvin/` and the code graph (`graphify-out/`) are files in the project folder. The user can read, commit, move or delete them.
3. **The data folder holds MARVIN's own bookkeeping.** `~/.marvin/`, or the folder in `MARVIN_DATA_DIR`: transcripts, session records, costs, the list of projects, settings and practice results. Everything about one project is kept under that project's id.
4. **No project knowledge ships in MARVIN.** Service names, stack choices and workflows belong in the project's own files, never in MARVIN's source.
5. **Nothing crosses over by itself.** A new project starts from zero. The context of a turn is built from the project folder it runs in, and there is no memory shared between projects.
6. **One exception, by hand.** In the Practice pane the user may adopt a rule that was confirmed in another of their projects ([ADR-0105](./0105-practice-loop.md)). The rule moves, not the conversation it came from.

## Consequences

- Deleting a project's folder deletes what MARVIN knows about it. The transcripts stay in the data folder until they are deleted there.
- The user repeats a preference that holds for all projects in each project, or puts it in their own Claude Code settings.
- Isolation is about context, not access. A command that MARVIN runs can read files of another project as far as the user's account can; what narrows that is the gate ([ADR-0015](./0015-auto-mode-policy-floor-and-audit-log.md)) and the optional sandbox ([ADR-0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md)).
- Rule 4 is a rule for people who change MARVIN. No check enforces it.

## Where it is enforced

- `rust/files/src/session_cwd.rs`: which folders a turn may run in; tests in `rust/files/tests/fs_sandbox.rs`.
- `rust/app/src/turn/chat.rs`: refuses MARVIN's own install folder.
- `rust/context/src/prompt.rs`: builds the context from the project folder.
- `rust/base/src/paths.rs` and `rust/app/src/config.rs`: the data folder.

## Alternatives not taken

- One memory for all projects: it mixes the rules of one client's code into another's.
- Project knowledge in the data folder: the user cannot review it, commit it or hand it over.
