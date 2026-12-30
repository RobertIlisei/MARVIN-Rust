# ADR-0031 — MARVIN can schedule its own next turn

**Status:** Accepted · **Date:** 2026-05-30

## Context

Some work has to wait: a build runs for ten minutes, a deploy settles, a server has to come up. A turn that ends cannot come back by itself, so "I'll check again in ten minutes" is an empty promise unless something starts a turn at that time.

A tool that starts turns can also run away: one turn schedules the next, and every turn costs tokens. The tool therefore has hard limits, and the user can see and cancel what is pending.

## Decision

1. **`schedule_wakeup` starts one real turn later.** It takes `delaySeconds` (a whole number from 60 to 86,400), `reason` (shown to the user), `prompt` (what the turn has to do) and optionally `effort`. It is based on time only: there is no recurring wakeup and no watcher. For the end of a process there is [ADR-0038](./0038-background-jobs-event-wakeups.md).
2. **`list_wakeups` and `cancel_wakeup {id}` go with it.** The three tools are in the in-process server `marvin-control`. A subagent may list, but not schedule or cancel. When a turn ends on a promise with nothing scheduled, MARVIN schedules the wakeup itself ([ADR-0055](./0055-checkback-promise-auto-arm-guard.md)).
3. **At most 5 pending wakeups per session.** A sixth is refused.
4. **A chain is at most 8 deep.** A turn that the user starts has depth 0, and a turn that a wakeup starts is one deeper than the turn that scheduled it. Past 8, scheduling is refused, MARVIN is told to end the turn, and the user is told that the tab stopped ([ADR-0130](./0130-a-session-says-what-it-is-waiting-on.md)).
5. **A wakeup has no more rights than the tab.** The turn resumes the same conversation in the checkout that the tab has now, with the tab's posture ([ADR-0108](./0108-per-session-posture.md)) and behind the same gate. `effort` can lower the effort below the user's setting, never raise it. If the tab's worktree is missing, no turn starts and the transcript gets a `turn.error` with the code `worktree-missing`.
6. **It is saved, and it runs at most once.** Pending wakeups are in `<data>/wakeups/<projectId>.json`. A record is taken off the disk before its turn starts. When the engine starts, it arms what is on disk: a wakeup that is past due runs at once, one that is more than 24 hours late is dropped. A file that cannot be read is put aside as `.json.unreadable` before a new one is written.
7. **It waits for a busy tab.** When a turn is running, when another turn that MARVIN started began less than 60 seconds ago, or when the session is being rewound, the wakeup is tried again 20 seconds later. After 60 tries (about 20 minutes) it is dropped with a warning in the log. The report of a finished job, and a wakeup whose turn the user's message cut off, get 1,080 tries (6 hours).
8. **The user's message goes first.** When it replaces a wakeup's turn that has not changed anything yet, the wakeup is armed again 20 seconds later, unless that turn had already scheduled its own follow-up ([ADR-0069](./0069-never-drop-a-user-message.md)).
9. **The user sees it.** The Activity popover lists what is pending, with a cancel button, over `GET` and `DELETE /api/wakeups`. Stop All lists and cancels the wakeups of one session. The turn's message starts with `[scheduled wakeup — <reason>]`.

## Consequences

- Each wakeup costs a turn. The limits hold the cost of a chain, not the cost of one turn.
- Timers live in the engine. While the engine is not running or the Mac sleeps, nothing fires; it fires afterwards.
- If the engine dies between taking a record off the disk and starting its turn, that wakeup is lost. The other order could run the same work twice.
- A wakeup that waited too long for a busy tab is dropped, and only the log says so.

## Where it is enforced

- `rust/followups/src/wakeups.rs`: `schedule`, `arm_all`, `defer`, `fire`, `rearm_preempted` and the constants. Tests: `rust/followups/tests/wakeups.rs`, `rust/followups/tests/wakeup_crash.rs`.
- `rust/followups/src/control.rs` and `rust/followups/src/control_tools.json`: the tools. `rust/policy/src/policy.rs`: `marvin_tool_refusal`, for a subagent.
- `rust/turns/src/orch.rs`: `start_scheduled`. `rust/sessions/src/posture.rs`: `scheduled_turn_posture`.
- `rust/followups/src/routes.rs`: `wakeups_get`, `wakeups_delete`. `rust/followups/src/stop_all.rs`: Stop All.
- `macos/MARVIN/ActivityPopover.swift`: the list in the app.

## Alternatives not taken

- **A recurring schedule:** it goes on spending when nobody looks.
- **The wakeup tool of Claude Code:** it is not offered to the main loop, because its timers would be outside these limits and unknown to the app.
