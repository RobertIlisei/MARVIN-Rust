# ADR-0067 — Stop at the end of the scope, not at the end of a step

**Status:** Accepted · **Date:** 2026-08-17

## Context

A rule that makes MARVIN stop and hand over keeps it from doing more than was asked. Applied to every step of an approved plan, the same rule makes the user press "continue" all day: MARVIN finishes a step, reports, and waits for a permission that the plan already gave.

The boundary that matters is the scope that the user approved. Inside it MARVIN goes on; at its edge it stops.

## Decision

1. **An approved plan covers all its steps.** MARVIN goes on in the same turn while the plan has steps left, the last step passed its checks, and the next one is inside the plan.
2. **When MARVIN stops:** the last step is done; the next thing would leave the plan; a point of the Definition of Done is not met and it needs a judgement; three attempts to repair a failure did not help; or only the user can decide.
3. **The handoff is for the end of the scope.** The closing line `**Scope met:** …` and the marker `<!-- marvin:scope-met -->` never stand between two steps.
4. **A question must be able to change something.** If the only likely answer is "yes, continue", MARVIN decides, says so in one line and goes on. It does not ask for a permission that the plan or the user's instruction already gave.
5. **MARVIN reads the plan instead of asking.** When it is not sure which step is next, it reads the plan that comes with the message ([ADR-0051](./0051-plan-in-context-injection.md)).
6. **A backlog item is closed when its step is done,** not at the handoff, because the handoff may be many steps away.
7. **A go-ahead from the supervisor continues the plan, and only the plan.** It cannot add a step, change the Definition of Done or approve a plan ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md), [ADR-0132](./0132-the-supervisor-may-say-go-ahead-inside-the-seeded-spine.md)). After 2 such messages without progress at the same step the user is asked.

Rules 1 to 6 are instructions in the prompt. The next two are code.

8. **The engine sends a turn back once when it stops too early.** It does so when the turn wants to end, at most once per turn, in one of these cases:
   - the turn edited files and there is no scope-met marker: MARVIN is asked for the handoff, or to say what remains;
   - the marker is there, but the turn made at least 3 edits, the stored plan has open steps and there was no `TodoWrite`: MARVIN is asked to bring the list up to date;
   - the turn edited nothing and just stops while its last `TodoWrite` has open rows: MARVIN is told to continue.

   It does nothing when the turn asks something, waits for the user, waits for a job or a wakeup, or says that the scope is not met. It also does nothing in a turn that MARVIN or the supervisor started. With `MARVIN_DESIGN_HOOKS=measure` it only logs; with `off` it is off.
9. **A broken connection does not end the work.** When a turn fails with an error of the connection or of an overloaded service, the engine starts it again through the wakeups: after 60, 180 and 420 seconds, at most 3 times. The count is the depth of the wakeup chain ([ADR-0031](./0031-self-scheduled-wakeups.md)), so a turn that is already 3 deep is not retried.
   - It retries, for example, on an idle or cut stream, a refused or reset connection, a timeout, HTTP 429 and 5xx, "overloaded" and rate limits.
   - It does not retry when the message is too long for the context, when sign-in or permission fails, when a quota or credit is used up, when the turn was stopped or aborted, or when it does not know the error. These are looked at first.
   - The new turn is told to go on from where the work stopped, with the error quoted.

## Consequences

- A plan of several steps can run to its end without the user.
- The user sees results later and in larger pieces. The plan in the app shows the progress in between.
- Rules 1 to 6 hold as well as MARVIN follows them. Rule 8 catches the common cases, and it reads the end of a turn from English words.
- A project whose turns edit files gets one reminder per turn at most; then the turn may end as it is.

## Where it is enforced

- `rust/context/src/texts.rs`: "Scope boundaries — continue or stop" and "Questions", the prompt text. Tests: `rust/context/tests/personality.rs`.
- `rust/hooks/src/turn_close.rs`: `decide_turn_close`. `rust/sessions/src/ending.rs`: `classify_turn_ending`. Tests: `rust/hooks/tests/close.rs`.
- `rust/turns/src/transient.rs`: `classify`, `delay_seconds`, `MAX_AUTO_CONTINUES`. `rust/turns/src/orch.rs`: `auto_continue`. Tests: `rust/turns/tests/transient.rs`.
- `rust/supervisor/src/policy.rs`: `NUDGES_PER_PLAN_STEP`.

## Alternatives not taken

- **A timer that says "continue" to every idle tab:** it would also answer a real question.
- **Retry every failed turn:** a message that is too long fails in the same way each time.
