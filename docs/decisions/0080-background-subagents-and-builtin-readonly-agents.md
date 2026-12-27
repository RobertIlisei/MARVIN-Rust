# ADR-0080 — Scouts run in the background; the runner must not kill them

- **Status:** Accepted
- **Date:** 2026-08-29
- **Related:** [ADR-0014](./0014-scout-subagents-read-only.md) (scout),
  [ADR-0058](./0058-parallel-graph-extraction-scoped-write-subagent.md) (graph-extractor),
  [ADR-0076](./0076-mid-turn-steering-streaming-input.md) (the intermediate-`result` shape this reuses),
  [ADR-0079](./0079-subagent-tool-rename-and-rails.md) (the rename fix that made the dispatch gate live again)

## Context

> "I want our Marvin to work faster. Currently waiting for 1 agent to finish
> something and then continuing with something else kills our speed." — user

The complaint has a precise cause. `SCOUT_AGENT` and `graph-extractor` set no
`background` field, and the SDK's default for the Agent SDK is **foreground**:
the parent turn blocks on the dispatch until the subagent returns. MARVIN's
one sanctioned form of parallelism — read-only research fan-out — was being
executed serially. Golden Rule 1 was never the bottleneck; the wiring was.

Flipping the flag is one line. What made it a decision is what the runner
does at a `result`: close the input channel and arm a 5 s watchdog that
force-aborts the subprocess. A background scout still running at that moment
would have been killed silently, five seconds after dispatch.

### What was verified live, not read off a doc

Probe on SDK 0.3.245, Haiku, streaming input held open (2026-08-29):

| t | event |
|---|---|
| +6.1 s | `Agent` dispatched, `background_tasks_changed` reports one live task |
| +8.3 s | main turn `result: success` — the model said STARTED and stopped |
| +8.4 s → +35.0 s | subagent keeps running **past the main result** |
| +35.0 s | `background_tasks_changed: []`, then `task_notification: completed` |
| +35.1 s → +37.7 s | **the CLI re-prompts the main model** — a second assistant turn and a second `result` inside the same query |

Two further facts from the same run: the background subagent's own tool
inventory included `mcp__…` servers, so **`marvin-graph` survives and
graph-first still holds for scouts**; and closing the input channel after the
first `result` did *not* stop the re-prompt — the CLI waits for background
tasks before exiting on its own.

Anthropic's docs agree with the probe: "the task keeps running and emits a
task_notification when it settles"; background subagents "run concurrently
while you continue working".

## Decision

1. **`background: true` on `scout` and `graph-extractor`.** The advisor stays
   foreground — its verdict gates the next decision, so blocking there is
   correct.

2. **The runner tracks live background tasks and treats a `result` as
   intermediate while any exist.** `BackgroundTaskLedger` consumes the SDK's
   `background_tasks_changed` — a *level* signal with REPLACE semantics, chosen
   over pairing `task_started`/`task_notification` edges for the SDK's own
   stated reason: a missed bookend cannot wedge a stale "still running". While
   the ledger is non-empty, a `result` takes the same branch ADR-0076 added for
   injected messages: keep iterating, keep the channel open, do not arm the
   watchdog. A drain bound (`MARVIN_BACKGROUND_DRAIN_MAX_MS`, default 15 min)
   catches a subagent that never settles.

3. **Claude Code's built-in read-only agents `Explore` and `Plan` are
   sanctioned.** Six real dispatches in the transcript scan; confirm-gating a
   codebase search adds a click with no security value. The `claude` catch-all
   (every tool) stays gated.

4. **The prompt tells MARVIN what background means.** Dispatch, then keep
   working on everything that does not depend on the answer; never poll or
   sleep; if the next step does depend on it, say so and end the turn — the
   completion re-prompts. Independent scouts go out together in one message.

### Considered and not taken

- **Arming the watchdog when the ledger empties.** The follow-up model turn
  starts after the notification and can take tens of seconds on Opus with
  thinking; a 5 s watchdog would kill it mid-turn. The next `result` is the
  terminal signal; the drain bound is the safety net.
- **Backgrounding the advisor.** Its answer is the input to the decision
  being made. Foreground is the correct semantics, not an oversight.

## Consequences

- A scout dispatch no longer blocks the turn. The user's measured complaint
  is addressed at its cause.
- A turn can now carry more than one `result`. The macOS reducer already
  handles this (it marks streaming rows done and appends a quiet row per
  `result`); `turn.completed` still fires once, when `runAgent` returns.
- The invariant that a subagent cannot mutate the workspace is untouched —
  the gate keys on `agentID` on the inner calls, and background mode changes
  nothing about that.
- Not taken here, and the real question behind the user's ask: **parallel
  implementation on isolated worktrees.** The SDK primitive is reachable
  (background subagents keep `EnterWorktree`; `bgIsolation: 'worktree'`
  exists), and Anthropic's 2026-08-13 paper shows Sonnet 5 sustaining "high
  code sharing" with "high PR throughput" while its conformity failures are
  all shared-state failures. That would amend Golden Rule 1 from "cannot
  mutate the workspace" to "cannot mutate the *main* working tree" and needs
  its own ADR, gated on `scripts/session-time-breakdown.py` showing the wait
  is agents rather than turn-ends.

## Scope of Done

- [x] `scout` and `graph-extractor` carry `background: true`; advisor does not
- [x] `BackgroundTaskLedger` is fed from `background_tasks_changed` and a
      `result` with live tasks is deferred, with a bounded drain
- [x] `Explore` / `Plan` classify `auto`; `claude` still `confirm`
- [x] Scout protocol in `personality.ts` states the background semantics
- [x] Ledger, policy and personality changes are test-pinned
- [ ] Not in scope: worktree-isolated implementation subagents (needs ADR-0081)

## Amendment — 2026-09-13: the drain bound measures silence, not time since the result

User, with a tab at **STATE error** and 87 files changed: *"check what is
causing marvin to have errors because it stops working."* The transcript had
two `turn.error: "Claude Code process aborted by user"` records, at 14:30:05
and 16:39:47 UTC, and the sidecar's `turn.autocontinue` line beside each:
`no-retry — attempt 6 > cap 3`, then `attempt 9 > cap 3`. Nobody had clicked
Stop. Both aborts landed **fifteen minutes and two seconds** after a
`runagent.result.deferred` — a `result` held back because an advisor
(`local_agent:advisor: …`) was still live — and half a second after a tool
result, with the model mid-edit.

**What the bound was doing.** Decision 2 above arms `BG_DRAIN_MAX_MS` when a
result is deferred, to catch "a subagent that never settles". It was an
absolute timer: nothing restarted it when the model kept producing events,
nothing cleared it when the advisor settled and the ledger drained, and its
abort took the ordinary error path, so a healthy turn ended as a failure the
auto-continue rail then refused to resume. The bound was measuring elapsed
time; the failure it guards against is silence.

**What changes.** `BackgroundDrainBound` (in `background-tasks.ts`, fake-timer
tested) replaces the raw timer. Every event from the subprocess while it is
armed restarts the clock; a ledger with no live task clears it; a second
deferred result while armed keeps the running clock. When it does fire — a
task still live and no event for the whole bound — the turn ends on the
result it already captured, with `runagent.bgdrain` telemetry, not as
"aborted by user". The default stays 15 minutes, now of silence.

**Not changed.** "Arming the watchdog when the ledger empties" remains not
taken, for the reason given above: the next `result` is the terminal signal.

### Scope of Done

- Three `BackgroundDrainBound` tests: twenty touches at 90 % of the bound
  never fire and a full bound of silence does; `clear` on a drained ledger
  disarms and a second `arm` keeps the clock; `touch`/`clear` are no-ops
  unarmed. Full suite green, `tsc` clean.
- The two aborts' shape — deferred result, activity, abort at exactly the
  bound — can no longer occur: activity restarts the bound.

## Amendment — 2026-12-24: a `result` ends the turn only when no prompt is owed

A tab stopped mid-work and sat idle for 27 minutes, recorded as `completed`.
Its last seconds, from the transcript and the sidecar log: three background
reviewers settled while the model was answering the first of them; that
answer's `result` arrived with **no live task**; the runner closed the input
channel and armed the 5 s watchdog; the CLI prompted the model again **4 ms
later** (it hands settled tasks over one prompt at a time); the model worked,
its next permission request had nobody to answer it, so the SDK refused it with
its generic "The user doesn't want to take this action"; the watchdog aborted.

**The wrong question.** Decision 2 asks "is a task still live?" at the
`result`. The question is "does the CLI still owe the model a prompt?", and a
task that settled during the model's turn is owed one although it is no longer
live. A user message the CLI took mid-turn (ADR-0076) is the same case, and so
is the preamble (`result-preamble.ts`). "The next `result` is the terminal
signal" above was wrong for the second task to settle.

**Measured, 17–24 December, 2,689 turns.** 12 turns were cut this way, 6 of
them with a refused tool call; all 12 were recorded as completed. (The log has
28 `runagent.watchdog` lines; the other 16 had nothing after their result, and
9 of those were not the timer at all: the line was written for any error after
a result.) Whenever a prompt did follow a `result` with an empty ledger, it
followed within 0.243 s, 22 of 22.

**What changes.** The decision moves out of the `runAgent` loop into
`TurnEnd` (`turn-end.ts`), which is pure and fake-timer tested.

1. A `task_notification`, or a message the CLI took, marks a prompt as owed; the
   model's first message after the next `init` clears it. A `result` with a
   prompt owed keeps the turn open for 2 s (`SETTLE_MS`). Nothing follows when
   the CLI folded the notification into the running turn, so 42 % of turns end
   2 s later than before. The rest close at once, as they did.
2. The watchdog measures silence, like the drain bound: every event restarts
   it, a live task hands over to the drain bound, and a model that was prompted
   again after the close gets five minutes instead of five seconds.
3. A bound whose timer fires more than a second late waits once more. Node runs
   due timers before it reads what arrived while the main thread was blocked,
   so a late timer says nothing about the subprocess.
4. Work that is cut anyway is reported as such: the model was prompted after
   the close and did not finish, or called a tool then, or the drain bound
   ended a silent **agent**. `runAgent` returns `TURN_CUT_SHORT_MESSAGE`; the
   turn is recorded `interrupted` and continues through the ADR-0067 rail,
   whose caps are unchanged (a turn deeper than 3 in a wakeup chain is not
   continued, but it does show as interrupted). A silent background *shell* (a
   dev server) still ends the turn as completed, as decided on 2026-09-13.

**Replayed.** The event order and timing of 2,688 of those turns through
`TurnEnd`: with the settle window, the channel never closes before the model
works again; with the window at zero, it does so in 13, the 12 above among them.

**Considered.** *Always wait 2 s*: no bookkeeping, but every turn pays. *The
SDK's `session_state_changed: idle`* is documented as the authoritative end, but
it is off unless an environment flag is set, and its order against queued
notifications is not verified; a candidate to replace the window.

### Scope of Done

- [x] The cut turn's event order no longer closes the channel; the same order
      fails the test when the owed-prompt rule is removed
- [x] A hung subprocess is still ended; a producing one, or one with a live
      agent, is not
- [x] A cut turn is recorded `interrupted` and arms one wakeup; one the user
      stopped is `stopped` and arms none
- [x] Live, SDK 0.3.301, a small model with three background scouts: three
      deferred results, the tool call after the last report answered, the turn
      completed 0.6 s after its last result
- [ ] Not reproduced live: two agents settling inside one model answer (replayed
      from recorded turns only)
