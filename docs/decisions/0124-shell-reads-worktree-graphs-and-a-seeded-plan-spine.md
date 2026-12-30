# ADR-0124 — Shell reads count, each tab has its own graph, and a brief's checklist becomes the plan

**Status:** Accepted, rule 7 partly replaced by [ADR-0159](./0159-a-text-search-beside-the-graph-and-fewer-graph-tools.md) (proposed) · **Date:** 2026-09-30

## Context

A rule works only where the mechanism can see the act. Three things were easy to miss. Reading files through the shell (`cat`, `sed`) looks like any other command. A tab in a worktree asks a graph that was built from another checkout and hears that its own new function has no callers. And a plan that the model is asked to keep up to date in words is not kept: steps stay open for hours after they are done, and nobody can see how far the tab is.

## Decision

### A. Reading source through the shell is reading source

1. **A `Bash` command that reads or searches source files of the project counts** like `Read` or `Grep` in the rules of [ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md) and [ADR-0083](./0083-graph-drift-rail-rearms-and-escalates.md). The programs are listed in [ADR-0098](./0098-the-rail-must-outlive-the-tool-surface.md). It is followed through `cd`, through `for … in`, and through `xargs` when a listing of files feeds it. A command for a background job, `Monitor` and `PowerShell` are read in the same way.
2. **These never count:** a filter behind a pipe, `sed -i`, a file written with a heredoc, `tail -f`, files that are not source, dependencies, build output, test reports, `.git/`, `graphify-out/`, and everything outside the project.
3. **After the graph was asked, its answer is to be used** (`builtin:graph-pointer`). In the shell two wide forms are against this rule, and nothing else is:
   - reading a whole source file of more than 200 lines;
   - searching the whole project, or a folder into which no graph answer of this turn pointed.
4. **These always pass rule 3:** a range of up to 200 lines, a search in named files, a search in a folder that the graph pointed to, and a file that this turn wrote. The places come from the results of the graph tools and of `LSP` ([ADR-0147](./0147-code-navigation-for-the-assistant.md)). A path in a worktree and the same path in the project are equal.
5. **The strength of rule 3 is `nudge`:** each case is recorded as `graph.pointer.nudge`, and the model is told once in a turn. The user can raise it to `deny` in the Practice pane. Then the call is refused twice in a turn, and after that it passes and `graph.pointer.bypass` is recorded.
6. **A wakeup goes on with what the session knows.** A turn that a scheduled wakeup or a finished job started is not refused its first read when the session has asked the graph in an earlier turn. A message of the user or of the supervisor is, and so is the first wakeup of a session that never asked. The refusal at 25 and rule 3 hold in a wakeup too.

### B. Each worktree tab has its own code graph

7. **It lies in the worktree,** in `graphify-out/`, and is removed with it. The knowledge graph and what was learned from answers stay with the project.
8. **It starts as a copy** of the project's graph and its cache, so only what the tab changed is parsed.
   - On a volume that can clone files (APFS) the copy takes no room until one side changes. Under the disk floor of [ADR-0122](./0122-a-tab-gets-its-worktree-or-is-refused.md) nothing is copied; the project's graph answers (rule 10), and the next turn tries again.
   - `graph.json` is put in place last. A copy that was cut off is no graph, and is made again.
   - **Nothing is written through a link.** Where the tab's `graphify-out`, or something directly in it, is a link, the link is removed before the graph is copied or updated, and what it leads to is not touched. A link that the repository tracks stays; then the tab gets no graph of its own. Links inside the project's cache are not copied.
9. **It is refreshed at the start and at the end of each turn,** not more than once in 60 seconds, and not when neither HEAD nor the changed files are different. It passes the gate of [ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md).
10. **Until it is there, the project's graph answers, with a note** in each answer about the code: the changes of this worktree are not in it yet. So a missing caller reads as "not known yet" and not as "none".
11. **Git does not see it.** `graphify-out/` is added to the clone's own exclude file, unless the project tracks or ignores it already.

### C. Every tab shows its ratio

12. **Three numbers are kept per session:** questions to the graph, source reads with the read tools, and source reads through the shell. The session feed carries them as `graphUsage`, with the ratio of reads to questions. The Sessions pane shows them in the details of a tab.

### D. The checklist of a brief becomes the plan

13. **The engine makes the plan, before the model's first call.** A message with a checklist gives a plan with the steps `[1]` to `[N]`, all open. The checklist is
    - the list under a heading such as Steps, Implementation, Plan, Tasks or To do; or else
    - the list under Definition of Done, Done when, Scope of Done or Acceptance criteria; or else
    - the first numbered list.
    It has at least 2 points at the top level, and at most 30 are taken. Points below others are left out.
14. **When nothing is made:** a wakeup never makes a plan. A plan with open steps is never replaced. The same checklist is not used twice.
15. **The plan says where it came from.** When the message was the supervisor's or another program's, the plan carries that in `seededBy`, and the reminder says that it is not the user's checklist. This matters for [ADR-0132](./0132-the-supervisor-may-say-go-ahead-inside-the-seeded-spine.md).
16. **The model is reminded** of the steps and their numbers while one is open, so that its `TodoWrite` can be joined to them ([ADR-0116](./0116-the-spine-has-two-writers.md)).
17. **The gate at a commit** (`builtin:plan-spine`, `deny`). While a step of such a plan is open, `git commit` is refused when the tab has already committed before and no `TodoWrite` ran since then. A `TodoWrite` with the numbers settles it.
18. **The gate at the close** (the same row). A final message that says scope met is held back while a step is open. The `TodoWrite` of this turn counts first. It holds in turns that a machine started too, and also when the program is already going on after an earlier block.
19. **The brake.** Both gates refuse every time ([ADR-0158](./0158-the-working-rules-are-the-users.md), rule 5). When the user lets them give way, they refuse twice in a turn. Then the commit or the close passes, and `plan.spine.bypass` or `plan.spine.close.bypass` is recorded.
20. **A plan that is gone is an open point.** When the brief had a checklist and there is no plan any more, the check of [ADR-0057](./0057-workflow-completion-guard.md) treats the work as not finished.
21. **An event can close one step.** A background job that ends with exit code 0 and was a test run, the project's fast tests or Playwright, or a merge of the tab's branch, closes the one open step that names this kind of work.
    - When no step or several steps name it, nothing is closed.
    - A step that names Playwright or the fast tests is not closed by an ordinary test run.
    - The step records that it was closed in this way, and `lastTodoAt` does not change.
22. **A save by the app cannot erase it.** The engine keeps that the plan was made from a brief, when, by whom, and which steps an event closed. A plan that the app did not know yet is kept.
23. **The session feed shows the state of the plan:** done, total, open, the time of the last `TodoWrite`, and whether it came from a brief. The Sessions pane marks a plan with open steps when its list has not moved for 30 minutes and the tab has worked since.

### The switches

24. The rows in the Practice pane ([ADR-0105](./0105-practice-loop.md)) set the strength, the text, and on or off. `MARVIN_DESIGN_HOOKS=measure` records and refuses nothing, `off` switches these checks off.

## Consequences

- The rule about the graph cannot be avoided by using the shell. What the reader of commands misses is counted as nothing: a read inside `python -c` or `node -e`, `git show`, a command inside a command, and a path in a variable that no `for` list set.
- Each worktree costs the space of what its graph and cache have changed, and on a volume that cannot clone files the space of all of it.
- That the tab has committed before is known only to the running engine. After a restart one commit passes without the check. There is no wrong refusal.
- A step such as "write tests for X" can be closed by a green test run that does not prove it. The message about the finished job names the step that was closed.
- The words of a checklist are matched in English.

## Where it is enforced

- A: `rust/hooks/src/bash_search.rs`: `classify_bash_source_access`, `NARROW_READ_MAX_LINES`. `rust/hooks/src/design.rs`: `check_graph_pointer`, `note_graph_result`. `rust/runner/src/run.rs`: `oriented_earlier`. Tests: `rust/hooks/tests/bash.rs`, and in `rust/hooks/tests/gates.rs` `shell_reads_wait_for_the_graph`, `the_pointer_rule_ships_as_one_nudge`, `the_pointer_rule_at_deny`, `own_files_worktrees_and_measure_mode`.
- B: `rust/graph/src/refresh.rs`: the copy, the refresh, `resolve_graph_root` and the note. `rust/turns/src/orch.rs`: the start and the end of a turn. Tests in `rust/graph/tests/refresh.rs`: `a_tab_reads_its_own_graph`, `a_tab_without_a_graph_is_told_it_reads_the_projects`, `seeds_and_updates_the_tabs_graph`, `a_link_to_the_projects_graph_becomes_a_copy_and_is_never_written_through`, `nothing_is_copied_below_the_disk_floor`.
- C: `rust/followups/src/graph_usage.rs`, `rust/followups/src/watch.rs`. `macos/MARVINLogic/SessionFeed.swift`, `macos/MARVINLogic/SessionRowText.swift`.
- D: `rust/notes/src/plans/seed.rs`: `parse_checklist`, `seed_turn_spine`, `auto_tick_spine`, `merge_client_plan_state`, `seeded_spine_reminder`; `rust/notes/tests/plan_seed.rs`. `rust/runner/src/design.rs`: the start and the end. `rust/hooks/src/design.rs`: `check_plan_spine`; `rust/hooks/src/turn_close.rs`: `decide_seeded_close`; tests `the_plan_spine_gate` and `a_close_with_seeded_steps_open` in `rust/hooks/tests/bash.rs`. `rust/followups/src/jobs.rs`: `done_record`; `rust/trees/src/merge.rs`: the merge.
- `rust/practice/src/lib.rs`: the rows and their strength.

## Alternatives not taken

- Refuse shell reads altogether: with a place from the graph, a range of lines is the cheapest way to read.
- Keep the graphs of worktrees under `.marvin/`: a second folder to clean up, and paths that do not fit the tab's tree.
- Ask for a current plan in the prompt only: it is not followed when the work gets long.
- Close every step that could be meant: a wrong tick is worse than an open step.
