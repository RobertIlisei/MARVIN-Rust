# ADR-0015 — `auto` runs without cards, above a floor of refusals, and leaves an audit log

**Status:** Accepted · **Date:** 2026-04-26

## Context

Most people who let an assistant work on their own project want it to go on, not to stop at every edit. If the safe setting stops too often, they switch the safety off. So the default has to be both fast and safe enough: no card for normal work, refusals for what cannot be undone, and a record of what ran.

## Decision

1. **`auto` is the default strategy.** `gated` asks before each `confirm` call, `auto` runs it, and `full` is [ADR-0115](./0115-full-auto-is-the-third-posture.md). All three classify every call ([ADR-0004](./0004-structural-confirm-gate.md)).
2. **`auto` still asks** in these cases, each a card of its own: a write outside a declared lane and a HEAD-moving git command in a checkout that another live session shares ([ADR-0102](./0102-multiple-sessions-one-worktree.md)), a shell command of a worktree tab that reaches out of its tree ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)), a forced removal of a worktree, and anything that spends CI minutes ([ADR-0109](./0109-batch-integration-and-metered-ci.md)).
3. **The floor: refused in `gated`, `auto` and `full`, for the main loop, for subagents and for background jobs.**

| Refused | Detail |
|---|---|
| recursive `rm` | on a path starting with `/`, on `$HOME`, `~`, `..`, `*` and `.*` |
| forced push | `--force`, `--force-with-lease`, `-f`, a `+refspec`, `--mirror` |
| losing changes with git | every spelling of `git reset --hard`, `git checkout -- …`, `git clean` with `-f`, `-d` or `-x` |
| databases | `drop database`, `drop table`, `drop schema`, in any case |
| rights | `chown -R /…`, `chmod -R 777` |
| running a download | `curl` or `wget` piped into a shell, and the other spellings of rule 4 |
| losing a protected folder | see rule 5 |
| killing by name or pattern | `pkill`, `killall`, `kill $(pgrep …)`, `… \| xargs kill`; also with `pidof` and `lsof`; see [ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md) |
| publishing | `gh release create`, `edit`, `upload` and `delete`, `publish` with npm, pnpm, yarn, bun or cargo, `twine upload`, `docker push`, pushing tags, and `gh workflow run` of a release workflow; see [ADR-0077](./0077-ai-native-sdlc-selective-adoption.md) |
| weakening tests | an edit of a test file that adds a skip, comments out an assertion or removes all assertions; see ADR-0077 |
| running in the background | see [ADR-0032](./0032-deny-background-bash.md) |
| MARVIN's own records | direct writes to `.marvin/plans/`, `.marvin/memory.md`, `.marvin/memory/`, `.marvin/notices.json`, `role-models.json` and `role-efforts.json` |
| MARVIN's own control routes and supervisor data | see [ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) |

4. **A refused command is refused in every spelling.** The command is read, not only matched: flags in any order or length, quotes, a backslash, `command`, `env`, `sudo` and `nice` in front, chains, subshells, loops, functions, `sh -c`, `eval`, `xargs rm`, `find -exec rm`, `find -delete` without a test that chooses files, a download that is saved and then run, `<(…)`, `$(…)` and `source`. One exception: a delete in another spelling than the table's stays allowed strictly inside a tab's worktree, inside a temporary folder, or under the folder where the command starts. The table's own spelling (`rm -rf /tmp/x`) is refused there too.
5. **Protected folders.** `mv`, `rm` with any flags, `truncate`, `dd of=`, `>`, `rsync --delete` and `--remove-source-files`, recursive `chmod` and `chown`, and `find` with `-delete`, `-exec rm` or `-exec mv` are refused when their target is a home folder, `/`, a system folder (`/Users`, `/home`, `/root`, `/etc`, `/usr`, `/System`, `/Library`, `/bin`, `/sbin`, `/opt`, `/var`, `/dev`, `/Applications`, `/Volumes`, `/private`, `/private/var`, `/private/etc`) or a device under `/dev` (`null`, `stdout`, `stderr`, `tty` and `fd` are fine). Only the folder itself is protected; a file below it is ordinary work. Links and variables set earlier in the same command are followed.
6. **The refusal of a hard reset names other ways:** `git merge --abort`, `git stash push -m <name>`, `git restore --staged --worktree <path>`, `git switch <branch>`, `git reset --keep <commit>`.
7. **Reading comes first.** A `Bash` command proven to only read this project's files is `auto` and is not matched against the table, so a search for `drop table` is allowed.
8. **Subagent dispatch.** `scout`, `advisor`, `general-purpose`, `graph-extractor`, `Explore`, `Plan` and `implementer` are `auto`. Any other type, or none, is `confirm`. An `advisor` dispatch is refused unless it says `run_in_background: false`.
9. **Audit log.** Each allowed `Bash`, `Edit` and `Write` call adds one line to `<project>/.marvin/auto-audit.jsonl`: `at`, `tool`, `reason`, `descriptor` (the first 200 characters of the command or path), `turnId`, `toolUseId`. A `confirm` call that ran without a card has the reason `auto-mode bypass: …` or `full-auto-mode bypass: …`; one that a containment, CI or supervisor card allowed has `confirmed by the user (<rules>)`. A call that a design hook refused, such as the ship-review gate, adds a line with `design-hook deny: <rule>`, whatever the tool. The file has mode 0600. At 5 MB it is renamed to `auto-audit.<time>.jsonl`, and the newest four of those are kept. A failed write never stops the call.
10. **Reading the log:** `GET /api/audit/auto?cwd=…&limit=…` answers the newest entries of the active file, 50 by default and 500 at most. The activity popover in the status bar shows them.
11. **The ordinary `gated` card is denied after 5 minutes without an answer.** `MARVIN_CONFIRM_TIMEOUT_MS` changes the time; `0` or less switches the limit off. Questions, containment, CI, discard and supervisor cards have no limit.

## Consequences

- The dangerous shapes are refused whatever the user has set, so `auto` can be the default.
- "What did MARVIN run today" has an answer on disk, in the user's project.
- The log leaves out what the gate itself refused, allowed calls of `NotebookEdit` and other tools, and a call the user allowed on an ordinary `gated` card. The lines call every answer "the user", also one another program gave; the transcript has the exact name.
- The floor reads text. It does not see a target, a script or a program that only a running shell knows, paths that arrive on standard input, a script file on disk, an alias, a program that deletes by itself, or another machine (`ssh`, `docker exec`).
- The engine treats a strategy it does not know as `auto`.

## Where it is enforced

- `rust/policy/src/policy.rs`: `bash_policy`, `bash_hard_deny`, `publish_hard_deny`, `process_kill_by_pattern`, `test_weakening_denial`, `SANCTIONED_SUBAGENT_TYPES`.
- `rust/policy/src/destructive_forms.rs`: `canonical_forms`; `rust/policy/src/protected_paths.rs`: `protected_path_denial`; `rust/policy/src/read_only_shell.rs`: the read-only proof.
- `rust/policy/src/gate.rs`: `mutates_protected_path` (MARVIN's own records), `as_shell_call` (background jobs).
- Tests: `rust/policy/tests/hardening.rs`, `rust/policy/tests/proven_reads.rs`, `rust/policy/tests/fuzz.rs`.
- `rust/runner/src/audit.rs`: `append`; `rust/hooks/src/design.rs`: the lines of refused hooks; `rust/followups/src/routes.rs`: `audit_auto`; `rust/turns/src/confirms.rs`: the time limit.
- `macos/MARVINLogic/PermissionStrategyChoice.swift`, `macos/MARVIN/SettingsView.swift`, `macos/MARVIN/ActivityPopover.swift`.

## Alternatives not taken

- `gated` as the default: people switch it off, and then nothing protects them.
- Only the refusals, without classifying the rest: there would be no log.
- An audit from the event stream after the fact: it guesses what the gate knows.
