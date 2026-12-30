# ADR-0130 — A session says what it is waiting on

**Status:** Accepted · **Date:** 2026-11-11

## Context

A tab that does nothing can be finished, can be waiting for its own test run, or can have stopped on a question nobody saw. If all three look idle, the user opens each one to find out, and a supervisor needs timers that ring for nothing.

## Decision

**The state of a session names what it waits on, and a turn that stops without telling anybody raises attention.** The engine derives the state in one place; the app and the supervisor read it.

1. **States, first match wins:** a live turn with a card or question open is `awaiting-you`; a live turn is `working`; a session with attention is `awaiting-you`; a turn cut off within the last 7 days is `interrupted`; an error is `failed`; a job or wakeup of its own pending is `waiting`; a last turn that closed scope-met is `done`; everything else is `idle`. A call to act outranks a wait.
2. **Attention** is a record on the session, `{kind, excerpt, turnId, since}`, for a turn that has ended. It is not one of the open cards, because no card can answer it: a message does. Any new turn clears it, and the user can dismiss it (`POST /api/sessions/attention`). It works with the supervisor off.
3. **`prose-question`:** the last paragraph of the turn asks the reader something or says it is blocked on them. It is not raised when the turn used the question tool, closed scope-met or waits on its own work. It never blocks the turn and can be switched off as the practice rule `builtin:prose-question`.
4. **`chain-cap`:** more than 8 automatic follow-up turns in a row are refused, for jobs and for wakeups. The refusal raises attention naming the refused work and tells the model to end the turn. It outranks a question from the same turn. A message starts the chain anew. A supervisor may restart such a tab once, at `answer-confirms`; the next time before a turn of the user's, it is the user's.
5. **`waitingOn`** on the row says what: `kind` (`job` before `wakeup`), `label`, `since`, how many `jobs`. Wakeups the supervisor set are not the tab's own wait. A wait does not expire into `idle`.
6. **An honest clock.** `since` is the start of this one wait, `waitingSince` the start of the unbroken stretch. A tab that waits job after job shows the whole stretch. It ends when a turn finishes with nothing pending, when a turn edits files with an edit tool, or when a person or the supervisor starts a turn on a tab with nothing pending. A shell command never ends it, because reading and writing cannot be told apart from a command line. The clock may therefore run long, never short.
7. **A restart is marked, not guessed.** A wait the engine takes up again after a restart carries `cause: "restart"`, set where the wait is recreated and never read from its text. The watch answer also says when the engine started.
8. **The row also carries** the marker of the last close (`scope-met` or none), so nobody has to parse a transcript for it.

## Consequences

- An `idle` row is worth a look.
- The question check is a rule over the last paragraph. It misses some questions and sometimes raises one that was rhetorical; that costs one dismissal.
- A wait that ends without a turn, such as a job cancelled in the app, leaves its stretch until the next turn.

## Where it is enforced

- `rust/sessions/src/watch.rs`: `derive_session_state`, `watch_waiting_on`; `rust/sessions/tests/watch.rs`.
- `rust/sessions/src/attention.rs`: `decide_attention`; `rust/sessions/src/meta.rs` stores and clears it.
- `rust/sessions/src/wait_stretch.rs`: `next_wait_stretch`, `mark_restart_rearmed`; `rust/sessions/tests/wait_stretch.rs`.
- `rust/followups/src/wakeups.rs` (`MAX_CHAIN_DEPTH`), `jobs.rs`, `control.rs` (`chain_cap_text`), `watch.rs` (the row), `routes.rs` (dismiss).
- `rust/supervisor/src/policy.rs` (`evaluate_send`): the one restart.
- `macos/MARVINLogic/SessionRowState.swift`, `SessionFeed.swift`; `macos/MARVIN/SessionsPane.swift`.

## Alternatives not taken

- **Asking a model whether the turn ended on a question.** A model call at the end of every turn, for something a rule does well enough.
- **A higher chain cap.** The cap exists for runaway chains. Showing the stop solves the honest case.
