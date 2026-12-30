# ADR-0038 — A background job starts a turn when it ends

**Status:** Accepted · **Date:** 2026-06-11

## Context

A long build or test run can outlive the turn that starts it. When it is detached with `&` or `nohup`, nothing knows the process, nothing reports its end, and MARVIN has promised a result that never comes. A wakeup by time ([ADR-0031](./0031-self-scheduled-wakeups.md)) can only guess when the process is done.

So the engine owns the process. It keeps the output, and the end of the process starts the next turn.

## Decision

### Starting a job

1. **`run_background_job {command, reason}` runs a command as a child of the engine**, with `/bin/bash -lc`, no input, and its own process group. `list_background_jobs` and `cancel_background_job {id}` go with it. All are in the in-process server `marvin-control`. A subagent may list, but not start or cancel.
2. **Shell backgrounding is refused in every posture:** a single `&` at the end of a line, `nohup`, `setsid` and `disown`. `&&` and `&>` are not touched. Claude Code's own background flag for `Bash` is refused by [ADR-0032](./0032-deny-background-bash.md).
3. **A job's command is judged as `Bash`** before it runs: the same refusals, cards, read-only rules and commit checks. `nohup`, `setsid`, `disown` and a closing `&` are left out of what is judged, because they mean nothing for a tracked process; the job itself runs the command as written. `Monitor` and `PowerShell` are judged as `Bash` too, with the backgrounding refusal. This holds for MARVIN's own tool only: an outside MCP server with the same tool name is judged as an outside tool.
4. **Refusals when it starts.** At most 3 running jobs per session. A chain depth of at most 8, counted together with wakeups. No job while MARVIN quits. A command that touches a protected path, or that works in another tab's worktree, is refused a second time here, and so is one that cannot be read.
5. **Surroundings.** The job runs in the tab's checkout. In a worktree tab it gets the project's `env` map and the tab's ports ([ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md), [ADR-0143](./0143-worktrees-share-blocks-and-get-a-port-block.md)). The shell sandbox applies when it is on ([ADR-0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md)).

### When a job ends

6. **The end starts a turn at once**, or as soon as the tab is free (the limits are in ADR-0031). Its message has the command, the exit code or signal, and the output. After a failure it asks for a diagnosis; after a success it asks MARVIN to go on with the work that waited.
7. **The output is cut to its first 1,024 and last 2,048 characters**, with a note of how much is missing between them.
8. **A success wakes the tab one effort level lower**, never below `low`. A failure keeps the effort.
9. **A successful test run may close one step of the plan**, only when exactly one seeded step names it ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)). The message says which.
10. **A job that something outside MARVIN stopped is reported as stopped, not as failed.** On `SIGTERM`, `SIGINT`, `SIGHUP` or `SIGKILL` (also as exit code 143, 130, 129 or 137) the engine waits 5 seconds. If it is still running, the message says that neither MARVIN nor the user stopped the job. A crash signal is reported at once as a failure.
11. **Cancel ends the whole group:** `SIGTERM`, then `SIGKILL` after 2 seconds for what is left. No turn follows.

### When MARVIN stops

12. **Quitting ends the jobs.** Each group gets `SIGTERM`, and `SIGKILL` after 1 second. The entry stays in `<data>/background-jobs.json`.
13. **The next start cleans up and reports.** A process that a crash left behind is ended only when it is surely the same one: same user, no parent, its own group, the same start time within 2 seconds, and MARVIN's mark in its arguments. Each job that was cut off less than 6 hours ago is then reported to its tab by a wakeup after 15 seconds, outside the limits of ADR-0031. Older ones are dropped.
14. **A start-up message does not end the turn.** When Claude Code first reports an old background task and answers with an empty result, before MARVIN has said anything, the engine goes on reading for up to 60 seconds.

### What is said while a job runs

15. **The app shows a wait, not a pause.** The plan banner names the job and its time and offers no Continue button, because Continue would start a second turn beside the one that the job starts. The Activity popover lists the jobs with a cancel button (`GET` and `DELETE /api/background-jobs`).
16. **The supervisor leaves the tab alone.** It sends no message to a tab that waits on its own job or wakeup ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)).

## Consequences

- "I'll report when the build is done" is true when a job runs.
- A job does not survive the engine. A long run is cut off by a quit or an update and has to be started again.
- A server that never exits holds one of the three places, and it reports nothing. For it, use a job together with a wakeup.
- A foreground command that Claude Code moves to the background after a timeout is not tracked. The prompt says so; nothing else does.

## Where it is enforced

- `rust/followups/src/jobs.rs`: `start`, `on_exit`, `done_record`, `stopped_record`, `cancel`, `stop_for_shutdown`, `stop_leftovers`, `recover_interrupted`, `step_down`. `rust/followups/src/output.rs`: the cut. Tests: `rust/followups/tests/jobs.rs`, `rust/followups/tests/job_shutdown.rs`.
- `rust/policy/src/policy.rs`: `shell_background`, `bash_policy`, `marvin_tool_refusal`. `rust/policy/src/gate.rs`: `as_shell_call`, `without_detaching`. `rust/runner/src/gate.rs`: `judged`; tests in `rust/runner/tests/gate.rs`.
- `rust/turns/src/turn_end.rs`: `is_preamble_result`, `PREAMBLE_GRACE`.
- `rust/followups/src/control.rs`: the tools. `rust/followups/src/routes.rs`: `jobs_get`, `jobs_delete`.
- `rust/supervisor/src/send.rs`: `tab_send_refusal`.
- `macos/MARVINLogic/PlanModel.swift`: `PlanPauseBanner`. `macos/MARVIN/PlanPauseBannerView.swift`, `macos/MARVIN/ActivityPopover.swift`.

## Alternatives not taken

- **Poll with wakeups:** each look costs a turn, and the delay is a guess.
- **Jobs that live on without the engine:** nothing would own the process, its output or its report.
