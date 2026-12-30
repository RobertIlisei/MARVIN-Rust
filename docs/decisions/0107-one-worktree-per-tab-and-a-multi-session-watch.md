# ADR-0107 — One worktree per tab, and one view of all tabs

**Status:** Accepted · **Date:** 2026-09-09

## Context

A person runs several tabs on one project. In one checkout they overwrite each other's files, move each other's HEAD and break each other's tests. Each tab needs its own copy of the files and its own branch.

With several tabs at work, the user also needs to see which one waits for them without opening each. And a tab must stay in its own copy: a model that reads a path of the main checkout in a document will happily write there.

## Decision

### A tab and its tree

1. **A new tab runs in its own git worktree.** The branch is `marvin/tab/<name>`, the folder `.marvin/worktrees/tab-<name>`, cut from the commit the main checkout is on. It is made when the first message is sent, not when the tab opens. How it is made, and what happens when it cannot be, is in [ADR-0122](./0122-a-tab-gets-its-worktree-or-is-refused.md).
2. **A shared tab exists only because the user chose it,** with the chip in the tab, with "New shared chat", or with the setting "New tabs start on their own branch" (on by default). A project without a repository or without a commit has shared tabs only. The rules for shared tabs, the lanes among them, are in [ADR-0102](./0102-multiple-sessions-one-worktree.md).
3. **The chip shows and changes the mode.** `PUT /api/sessions/meta` switches a tab, never while a turn runs (409 `turn-live`). Going to the shared checkout, the user says what happens to the tree: merge, discard, or keep (the default). Going back opens the kept tree again.
4. **The project stays the project.** Everything under `.marvin/` (memory, backlog, plans, settings) belongs to the project folder, not to the tab's checkout, and the project's documents are read from there. Only the turn, its commands and its code graph ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)) work in the tab's tree.
5. **The model is told each turn** where it works: the path, the branch, the base, that the main checkout is read-only for it, and that the user merges.

### Containment: what a worktree tab may do outside its tree

6. **The edit tools are refused in the rest of the project.** `Edit`, `Write` and `NotebookEdit` may write in the tab's own tree, in the dependency folders linked into it, and outside the project folder. Anywhere else in the project they are refused: the main checkout and the tree of another tab alike. A copy of the backlog inside the tab's tree is refused for reading as well, because the real one is the project's ([ADR-0113](./0113-the-backlog-is-the-shared-task-list.md)).
7. **A shell command that writes into the main checkout or into another tab's tree asks.** One card, in `gated` and `auto`. It covers:
   - a redirection (`>`, `>>`), `tee`, `touch`, `mkdir`, `rm`, `rmdir`, `unlink`, `truncate`, `shred`, `chmod`, `chown`, `chgrp`, `mkfifo`, `patch`;
   - the target of `cp`, `ln`, `install`, `rsync`, `scp` and `ditto`, and both sides of `mv`;
   - `dd of=`, `sed` and `perl` in place, `sort -o`, `uniq` with an output file, `tar` that unpacks or writes there, `unzip -d`, `curl -o`, `wget -O` and `-P`, `find … -delete`;
   - a git command that changes something, run in the main checkout or pointed at it with `-C`, `--git-dir` or `GIT_WORK_TREE`; `git clone` into it; `git config --global` and `--system`;
   - `git worktree remove`, `move` and `unlock` of another tab's tree;
   - Python or JavaScript code on the command line that writes to a path of the main checkout;
   - a build or an install run there: `make`, `mvn`, `mvnw`, `gradle`, `gradlew`, `cargo`, `go`, `npm`, `pnpm`, `yarn`, `bun`.

   Paths are resolved before they are compared: links, `..`, letter case, `~`, `$HOME` and an earlier `cd`. Reading the main checkout or another tree does not ask, and neither does `cd` into it alone. `graphify-out/` and the linked dependency folders do not ask.

   Throwing a tree away asks as well, in every tab: `worktree_remove` with `force` shows what would be lost.
8. **Some commands ask although they may be harmless:** a write to a shell start-up file, `~/.ssh` or `~/Library/LaunchAgents`; more than 400 commands or 2,000 words in one call; and a target that cannot be read when the command itself points out of the tree. A command that cannot be read at all, or that takes too much work to read, is refused.
9. **What belongs to another tab or to the whole project is not moved or deleted, in any posture.** From a worktree tab these are refused, `full` included, and for background jobs too: `mv` and `rm` of the project folder, its `.git`, `.marvin` or `.marvin/worktrees`, or of anything in another tab's tree; and a redirection into another tab's tree. A tree goes away when its tab is closed, or with `git worktree remove` once its work is merged.
10. **`full` waives rules 6, 7 and 8** except the refusal of a command that cannot be read ([ADR-0115](./0115-full-auto-is-the-third-posture.md)). It does not waive rule 9. When a supervisor took part in the turn, `full` counts as `auto`. When no window is attached to answer, what would ask is refused. When the record of the tab's tree cannot be read, every call is refused.
11. **The model cannot leave its tree with the program's own tools.** `EnterWorktree` and `ExitWorktree` are switched off.

### One view of all tabs

12. **One feed per project.** `GET /api/chat/announce` carries `turn.registered`, `turn.ended`, `confirm.pending`, `confirm.resolved`, `session.tree`, `session.activity`, `session.context`, `session.posture` and `session.closed` for every session. `session.activity` says thinking, writing or the tool in use, and is sent when it changes. Tab dots, the Sessions pane and notifications all come from it. The brain shows the selected session only.
13. **One route for the state.** `GET /api/sessions/watch` returns at most 50 rows: the open tabs, every session with a turn, sessions of the last 7 days that are not closed, and closed ones whose branch is `ready`. A row carries the state, what it waits for ([ADR-0130](./0130-a-session-says-what-it-is-waiting-on.md)), the tree and its changes, plan, cost, posture and how full the context is ([ADR-0022](./0022-context-pressure-observability-and-session-hygiene.md)). The states are `awaiting-you`, `working`, `interrupted`, `failed`, `waiting`, `done` and `idle`.
14. **The watch never waits long for git.** After 800 ms it answers with what it has and names the missing facts in `notKnownYet`; a git call that failed is never shown as zero. Git is asked about a tree again when its HEAD or index changed, every 30 seconds while the tab writes, and otherwise every 5 minutes. `fresh=1` works it out now, for the asked tabs.
15. **A turn that was cut off is `interrupted`, not failed.** When the engine starts, a transcript of the last 7 days that ends inside a turn gets an error record with the code `interrupted`. The same goes for a turn killed from outside. The user can resume it: `GET /api/sessions/interrupted` lists them, `POST /api/sessions/resume` runs the next turn in the same tree with the stored posture. A stop by the user is `stopped`: no failure and nothing to resume.
16. **The error banner belongs to the last thing that ended.** It shows only when the newest end of a turn is an error. An interrupted turn shows the Resume chip and no banner, a stopped one shows nothing. A new turn, or attaching to one that is running, clears it.
17. **The chat tabs and the editor's tabs are kept apart.** Closing one never closes the other.

## Consequences

- Several tabs can write, build and commit at the same time. They share the machine: ports, containers and databases are the subject of [ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md).
- The work of a tab reaches the project only when the user merges it ([ADR-0109](./0109-batch-integration-and-metered-ci.md)). Another tab that calls `worktree_merge` for it raises the user's card in every strategy ([ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)).
- These rules guard against accidents, not against a program that wants to get out.
- **Limit: a program that is not on the list.** The gate knows which programs write by name. `gzip`, or any other program that writes to a file it is given, is not recognised, in the main checkout or in another tree.
- **Limit: a value the gate cannot see.** It reads the command and runs nothing. A path from an environment variable, from a file or from the output of another command is not known, and does not ask unless the command points out of the tree in another way.
- Rule 9 is for worktree tabs. A shared tab gets only the floor of [ADR-0015](./0015-auto-mode-policy-floor-and-audit-log.md).
- In `full`, an edit of the main checkout or of another tab's file runs.
- The optional sandbox ([ADR-0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md)) closes most of these gaps, because the system then refuses the write.

## Where it is enforced

- `rust/policy/src/containment.rs`: `session_worktree_policy` (rules 6 to 8), `main_tree_redirect`.
- `rust/policy/src/protected_paths.rs`: `sibling_tree_denial` (rule 9); `rust/policy/src/shell_writes.rs`: which words of a command are written to; `rust/policy/src/gate.rs`: `MAIN_DISALLOWED_TOOLS` (rule 11).
- `rust/runner/src/gate.rs`: `ladder`, the order and what `full` waives; `rust/followups/src/jobs.rs`: rule 9 for background jobs.
- Tests: `rust/policy/tests/hardening.rs`, `rust/runner/tests/gate.rs`. Another tab's tree: `a_tab_asks_before_its_shell_writes_into_another_tabs_tree`.
- `rust/app/src/turn/chat.rs`, `rust/followups/src/routes_tabs.rs`: the tree of a tab; `rust/turns/src/orch.rs`: `session_context` (rule 5).
- `rust/followups/src/watch.rs`, `rust/sessions/src/watch.rs`: rules 13 and 14; `rust/sessions/src/recovery.rs`: rule 15.
- `macos/MARVIN/SessionModeChip.swift`, `SessionsPane.swift`; `macos/MARVINLogic/SessionFeed.swift`, `SessionLedger.swift`, `ReplayBanner.swift`, `ChatTabsMigration.swift`.

## Alternatives not taken

- One checkout for all tabs with file locks: git changes many files at once.
- Refuse shell commands that touch the main checkout: some are what the user asked for, so the user decides on the card.
- A separate clone for each tab: branches and objects would have to be copied back and forth.
