# ADR-0146 — Tab status after a restart shows only what is still true; a ratchet on blocking calls

- **Status:** Accepted (2026-12-27)
- **Date:** 2026-12-27
- **Extends:** [ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md) (the watch feed, interrupted turns), [ADR-0130](./0130-a-session-says-what-it-is-waiting-on.md) (waiting / done / attention), [ADR-0142](./0142-the-app-restarts-its-engine.md) (the app restarts its engine), [ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md) (graph lifecycle)

## Context

Since ADR-0142 the engine comes back by itself within seconds, so what a tab shows after a restart is read by someone who saw no outage. The rule (after cmux's replay policy): after a restart show only what is still provably true. "Needs you" and "cut off" may be repainted from disk; "working", "waiting" and "done / idle" only with current evidence.

The sidecar also serves every tab from one event loop, and recorded stalls reach 12.7 s.

## The states, before and after

"App open" is an engine restart under a running app; "app restart" starts both.

| Before the restart | App open: was | App open: now | App restart: was | App restart: now |
|---|---|---|---|---|
| Mid-turn, under 256 KB written since it started | working for up to 60 s | cut off | cut off | unchanged |
| Mid-turn, over 256 KB written | idle, or done from an earlier close | cut off | idle or done | cut off |
| Confirm or question held in memory | needs you for up to 60 s; the sheet of an attached chat stayed | cut off, sheet gone | cut off (idle if long) | cut off |
| Waiting on a job that died with the engine | waiting, re-queued by a restart (up to 60 s late) | waiting, at once | waiting | unchanged |
| Waiting on a wakeup | waiting | unchanged | waiting | unchanged |
| Persisted question in prose or chain-cap item | needs you | unchanged | needs you | unchanged |
| Finished, not looked at | finished | unchanged | finished | unchanged |
| Done, idle, failed, stopped | the same | unchanged | the same | unchanged |

The sidecar's cells are pinned by `runtime/tests/status-after-restart.test.ts`, the ledger's by the `session-ledger-engine-restart` suite in `MARVINTests`. The finished-and-unread row is read from the code (`marvin.reviewed.<pid>` in UserDefaults, `lastTurn.endedAt` in the session meta). The app wiring has not been exercised in a running app.

## Decision

1. **The boot scan reads a transcript from its end until it knows the answer.** One 256 KB tail held no turn boundary for a turn that had written more than that, so the turn was never marked. Files last written before the 7-day window are not read at all.
2. **The app reads the rows again every time the feed attaches.** A restart inside the health monitor's three-miss threshold was otherwise noticed only by the once-a-minute read.
3. **A turn that began before the answering engine did is over** (`SessionLedger.forgetTurns`), and the chat on screen lets go of its stream and confirm sheet. `sidecarStartedAt` is now `performance.timeOrigin`: `now - uptime` leaves out the time the Mac slept.
4. **This change resumes nothing.** Cut-off tabs stay held for the user; queued messages stay queued. The existing job recovery still wakes a tab whose background job died with the engine (cause `restart`).

## Blocking calls

`sidecar/tests/no-main-loop-blocking.test.ts` records, per server file, the sync subprocesses, the sync tree removes and copies, the in-process graph parses and the whole-file reads beside a transcript path. More than recorded fails and names the async route; fewer fails until the number is lowered. Plain small `readFileSync` is not counted. The idea is from Paradev's ratchet (MIT); the code is ours.

Converted with it:

| Hot path | Longest stall before | After |
|---|---|---|
| Pre-orientation search, every turn: synthetic 172 MB graph | 1.0-1.25 s | 4-8 ms |
| The same, the graph of a large real project (169 MB) | 0.58-0.82 s | not measured (same subprocess path) |
| Resume id at the first turn after a restart, 150 MB transcript | 82 ms | 1 ms |
| Watch poll, per working tab with a 150 MB transcript | 25-38 ms | 1 ms |

The search runs in a `node -e` child with a 5 s limit; on a timeout or a failure the turn goes without orientation. The child repeats `rankNodes`, held to it by a parity test: a string needs no second bundle entry in the standalone build.

Still on the loop, and recorded by the ratchet: the `graph_*` tools' own parse (about 1 s cold on 172 MB, 0.33 s for a repeat); session worktree creation (`git worktree add`, the graph copy); the whole-transcript read when a tab is opened; the git reads at a turn's end that name a tab's branch.

## Consequences

- On a 172 MB graph the search takes 1.2-1.4 s in the child. That turn starts as late as after a cold parse before (1.0-1.25 s) and about a second later than when the 60 s parse memo was warm (0.3 s), but no other tab waits for it.
- The pre-orientation parse no longer warms the parse memo, so the first `graph_*` call of a turn pays its own parse on the loop.
- A branch that adds or removes a counted call must edit the ratchet's numbers.

## Scope of Done

- A turn cut off by a restart reads cut off whatever it had written; no state reads working, waiting or done without current evidence.
- After an engine restart under an open app the rows are read on the feed's re-attach, and the old engine's turns and confirms are dropped.
- The pre-orientation search does not parse a graph on the event loop, answers as `searchGraph` does, and gives up after 5 s.
- The ratchet fails on a new blocking call and on a count left too high.
- No turn is resumed by this change.

## Addendum (2026-12-27) — a cut-off turn names the calls whose outcome is unknown

The model was told its turn was cut off, not which call was in flight. Such a call may have run fully, partly or not at all, and repeating a push or a deploy blind can do harm. The idea (repeat reads, verify the rest first) is from NVIDIA's NOCA; the code is ours.

- `unknownOutcomeNotice` (`session-recovery.ts`) reads the transcript from its end, at most 4 MB, and lists the last unfinished turn's calls that have no `tool_result`. A finished turn costs one chunk.
- What could have changed something is what the gate (`classifyToolCall`) would confirm. Reads are left out, and so are calls the gate refuses, which never ran. A background job is judged by its command. MARVIN's other in-process tools stay allowed, as at the gate. `WebFetch` and `WebSearch` are listed, because the gate confirms them.
- At most five calls, one quoted line of 200 characters each, secrets redacted.
- The default resume prompt carries the paragraph. Every other first turn after the cut (the user's message, a queued one, a wakeup, a supervisor send) gets it in the turn's `<system-reminder>`, never in the system prompt. Once the model has answered in a later turn it is not said again.
- A turn the user or the supervisor stopped is left alone.
