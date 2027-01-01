# ADR-0130 — A session says what it is waiting on

**Status:** Accepted · **Date:** 2026-11-11

## Context

A tab that does nothing can be finished, can be waiting for its own test run, or can have stopped on a question nobody saw. If all three look idle, the user opens each one to find out, and a supervisor needs timers that ring for nothing.

## Decision

**The state of a session names what it waits on, and a turn that stops without telling anybody raises attention.** The engine derives the state in one place; the app and the supervisor read it.

1. **States, first match wins:** a live turn with a card or question open is `awaiting-you`; a live turn is `working`; a session with attention is `awaiting-you`; a turn cut off within the last 7 days is `interrupted`; an error is `failed`; a job or wakeup of its own pending is `waiting`; a last turn that closed scope-met is `done`; everything else is `idle`. A call to act outranks a wait.
2. **Attention** is a record on the session, `{kind, excerpt, turnId, since}`, for a turn that has ended. It is not one of the open cards, because no card can answer it: a message does. Any new turn clears it (a `chain-cap` is only set aside by an automatic one, see the addendum), and the user can dismiss it (`POST /api/sessions/attention`). It works with the supervisor off.
3. **`prose-question`:** the last paragraph of the turn asks the reader something or says it is blocked on them. It is not raised when the turn used the question tool, closed scope-met or waits on its own work. It never blocks the turn and can be switched off as the practice rule `builtin:prose-question`.
4. **`chain-cap`:** more than 8 automatic follow-up turns in a row are refused, for jobs and for wakeups. The refusal raises attention naming the refused work and tells the model to end the turn. It outranks a question from the same turn. A message starts the chain anew. A supervisor may restart such a tab once, at `answer-confirms`; the next time before a turn of the user's, it is the user's.
5. **`waitingOn`** on the row says what: `kind` (`job` before `wakeup`), `label`, `since`, how many `jobs`. Wakeups the supervisor set are not the tab's own wait. A wait does not expire into `idle`.
6. **An honest clock.** `since` is the start of this one wait. `waitingSince` is when the tab began to wait: `since`, or the end of its last turn when that came later. It is what the app shows and what the warning for a long wait uses. A restart does not move it: both times are on disk.
7. **A restart is marked, not guessed.** A wait the engine takes up again after a restart carries `cause: "restart"`, set where the wait is recreated and never read from its text. The mark is kept on the record of the session (`waitStretch`) until a turn ends with nothing pending or edits files with an edit tool, or a person or the supervisor starts a turn with nothing pending. The watch answer also says when the engine started.
8. **The row also carries** the marker of the last close (`scope-met` or none), so nobody has to parse a transcript for it.

## Addendum, 2027-01-01: every stop at the limit is told, and one click goes on

The limit of 8 stays, and no tab goes on by itself. What stops there must be seen and easy to take up again.

- **Every way of stopping raises `chain-cap`**, with a `reason`: `refused` (a job or wakeup was not started, by the tab or by the engine for it, however the turn ended, except by the user's own Stop), `limit` (the last allowed turn ended with plan steps open and asked for nothing more), `dropped` (a planned follow-up was given up because the tab stayed busy). The kind is one, so the supervisor's rule for it covers all three and is unchanged.
- **An automatic turn does not take it away.** The item is set aside (`pausedAside`) while a machine's turn runs or the tab waits for its own work, and comes back with its first `since` when that is over. A message of the user or the supervisor ends it.
- **Continue** (`POST /api/sessions/continue`) starts one turn as a message of the user's: the tab's tree, posture and model as they are, the count at zero. It names the `since` it was shown with, and runs under the lock of the session, so a second click, a second window or a tab that has moved on starts nothing. What had been refused goes to the model as a note of the engine, not as the user's words.
- **Only the user presses it.** It takes the app's key, like an answer to a card; a tab, a model and the supervisor's token are refused. It answers no card, approves no plan and merges nothing.
- A turn that ends at the limit without an open plan step and without a scope-met close is not told: nothing says that work is left.

## Consequences

- An `idle` row is worth a look.
- The question check is a rule over the last paragraph. It misses some questions and sometimes raises one that was rhetorical; that costs one dismissal.
- A tab that wakes every few minutes only to wait again shows a short wait each time. Its turns are in the chat.

## Where it is enforced

- `rust/sessions/src/watch.rs`: `derive_session_state`, `watch_waiting_on`; `rust/sessions/tests/watch.rs`.
- `rust/sessions/src/attention.rs`: `decide_attention`; `rust/sessions/src/meta.rs` stores and clears it.
- `rust/sessions/src/wait_stretch.rs`: `next_wait_stretch`, `mark_restart_rearmed`; `rust/sessions/tests/wait_stretch.rs`.
- `rust/app/src/turn/chat.rs`: `continue_post`; `rust/app/tests/routes/continue_stopped.rs`; `rust/sessions/tests/paused.rs`, `rust/turns/tests/paused.rs`.
- `macos/MARVINLogic/PausedTab.swift`: the words and the button's state.
- `rust/followups/src/wakeups.rs` (`MAX_CHAIN_DEPTH`), `jobs.rs`, `control.rs` (`chain_cap_text`), `watch.rs` (the row), `routes.rs` (dismiss).
- `rust/supervisor/src/policy.rs` (`evaluate_send`): the one restart.
- `macos/MARVINLogic/SessionRowState.swift`, `SessionFeed.swift`; `macos/MARVIN/SessionsPane.swift`.

## Alternatives not taken

- **Counting the unbroken stretch of waits.** The time since the first of a row of waits tells of a tab that waits again and again. But a tab that always has a job running, or that writes through the shell, never ends its stretch: measured, one that had waited 14 minutes read 4 h 43 min, with 25 turns in between.
- **Asking a model whether the turn ended on a question.** A model call at the end of every turn, for something a rule does well enough.
- **A higher chain cap.** The cap exists for runaway chains. Showing the stop solves the honest case.
