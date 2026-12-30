# ADR-0076 — A message goes into the running turn

**Status:** Accepted · **Date:** 2026-08-29

## Context

The user sees MARVIN take a wrong way and writes a correction. If the correction waits for the end of the turn, the work goes on in the wrong direction; if the turn is stopped for it, everything that it had learned in between is cut off.

## Decision

1. **The input of a turn stays open.** The engine sends the first message, and later messages through the same input, one after the other.
2. **A message to a session whose turn was started by the user goes into that turn.** `POST /api/chat` answers `202` with `injected: true`, `code: "injected-into-turn"` and the id of the turn. The `claude` program gives it to the model at the next step.
3. **A turn that MARVIN started takes no such message.** It gives way, or finishes first ([ADR-0069](./0069-never-drop-a-user-message.md)).
4. **A closed turn takes nothing more.** Then the message is stored and runs next. Between the two no message is lost: one that the turn accepted but did not pass on goes back to the queue when the turn ends.
5. **A turn does not end while a message waits in it.** Its input is closed only when nothing waits, no background work runs and no answer is owed.
6. **The message is part of the transcript** and is sent to all windows that show the session. It is written there before the turn gets it. When that fails, the turn does not get it either, and the answer is 500.
7. **The message uses the settings of the running turn.** The model, the mode and the permissions change with the next turn.
8. **The app sends it with the user's key,** like every message, so the engine records it as the user's own. When the engine does not take it, the text waits in the chat's queue while a turn runs; when none runs it goes back to the input field with the reason.
9. **Stop is something else.** `POST /api/chat/cancel` ends the turn.

## Consequences

- A correction does not stop a command that is already running. The model reads it after that step.
- One turn can answer several messages, and the row at its end covers them all.

## Where it is enforced

- `rust/turns/src/turn_input.rs`: `TurnInput`. `rust/turns/src/turn_end.rs`: when the input is closed. Tests: `rust/turns/tests/turn_end.rs`.
- `rust/app/src/turn/chat.rs`: `join_running`. `rust/runner/src/run.rs`: `drive`.
- `macos/MARVIN/ChatService.swift`: `injectMessage`. `macos/MARVIN/ChatPreviewView.swift`: `injectRequest`. `macos/MARVINLogic/SteeredMessage.swift`: what the answer means, and where a refused text goes.

## Alternatives not taken

- **Stop the turn and start again with the correction:** work in progress is lost, and a file can be left half changed.
- **Always wait for the end:** the most useful moment for a correction is before it.
