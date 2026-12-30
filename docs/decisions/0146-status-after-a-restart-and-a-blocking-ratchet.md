# ADR-0146 — After a restart every tab says what is true

**Status:** Accepted · **Date:** 2026-12-27

## Context

When the engine ends in the middle of turns, the app can go on showing "working" for turns that nobody runs, and a question that nobody can answer. The model, too, does not know which of its last commands ran to the end. And while the engine starts, one slow read must not hold all tabs.

## Decision

**In the engine**

1. **Turns that were cut off are marked at the start,** before anybody asks: `turn.error` with `code: "interrupted"` in the transcript, and the outcome `interrupted` in the session's record. The text says when a program was still running and was stopped ([ADR-0142](./0142-the-app-restarts-its-engine.md)). Only turns of the last 7 days are looked at, and each is marked once.
2. **The reason of an end is kept apart.** Stopped by the user is "Stopped."; ended from outside by a signal is an interruption; a crash of the program is a failure.
3. **Nothing goes on by itself.** The user resumes from the list `GET /api/sessions/interrupted` with `POST /api/sessions/resume`. Exceptions: a message for which a turn had already made room ([ADR-0069](./0069-never-drop-a-user-message.md)), and the notice that a background job was lost ([ADR-0038](./0038-background-jobs-event-wakeups.md)).
4. **The model is told which calls have an unknown end.** The next turn after an interruption gets a list of the calls without a result that could have changed something: at most 5, each at most 200 characters, with secrets blacked out and with nothing in it that could look like a reminder of MARVIN. It is told once, and not when the user or a supervisor stopped the turn.

**In the app**

5. **A turn that began before the engine that answers now is over,** and so is its question. Every answer about the tabs carries the start time of the engine. Without a time in the row, this applies only when the start time has changed.
6. **The open tab lets go of such a turn:** the stream, the question and the busy state. Messages that wait stay. A message that was sent after the engine's start is not affected.
7. **The rows are read again** at each new connection to the feed and at each end of a turn, so that a missed event does not leave a wrong state.
8. **One sentence names the tabs that were cut off,** and the user can close it.

**While it answers**

9. **Reading sessions, transcripts and costs does not run on the threads that serve the tabs,** and the first look into the graph for a message ends after 5 seconds. The turn then starts without it.

## Consequences

- After a restart no tab shows "working" without a turn, and none shows a question that leads nowhere.
- A turn that was cut off more than 7 days ago stays without a mark.
- The list of unknown calls says what may have happened, not what did. The model has to look.
- Nothing checks that new code follows rule 9.

## Where it is enforced

- `rust/sessions/src/recovery.rs`: `mark_interrupted_at_boot`, `classify_turn_failure`, `unknown_outcome_notice`. Tests: `rust/sessions/tests/recovery.rs`. `rust/turns/src/orch.rs`: `turn_context`.
- `rust/followups/src/watch.rs`: the start time of the engine in the answer. `rust/app/src/sessions.rs`: `serve`. `rust/graph/src/lib.rs`: `PREORIENT_TIMEOUT`.
- `macos/MARVINLogic/SessionLedger.swift`: `forgetTurns`. `macos/MARVINLogic/SessionFleet.swift`: `restatesWait`. `macos/MARVIN/SessionRegistry.swift`: `refreshStates`. `macos/MARVIN/ChatPreviewView.swift`: `noteTurnLost`. `macos/MARVINLogic/SessionRestartTrace.swift`. Tests: `macos/MARVINTests/main.swift`.

## Alternatives not taken

- **Resume every tab after a restart:** what ended the engine may have been one of those turns, and an unknown command could run twice.
- **Let the app guess from the time without an event:** a long command is silent too.
