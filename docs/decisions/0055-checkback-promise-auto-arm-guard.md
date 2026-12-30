# ADR-0055 — A promise to come back is kept by a wakeup

**Status:** Accepted · **Date:** 2026-07-24

## Context

MARVIN sometimes ends a turn with "I'll check back in about 7 minutes" and schedules nothing. The user waits for an answer that cannot come. The prompt tells MARVIN to schedule the check, but an instruction can be forgotten, and the final text shows that it was.

## Decision

1. **The engine reads the last text of a turn that ended well.** When it contains a promise to come back and nothing in the turn covers it, the engine schedules the wakeup itself. This works in a session that belongs to a project.
2. **What counts as a promise** (English, upper and lower case alike):
   - "I'll check / circle / report / come / get back", and "check / circle / report back in / once / when / after / shortly / soon";
   - "I'll let you know", "keep you posted", "update you", "ping you", "keep an eye", "monitor", "watch";
   - "I'll …" with a verb of work (continue, resume, follow up, check, verify, re-run, test, review, finish, report and others) and then, in the same sentence and within 90 characters, "when", "once", "after", "in", or a word for the end of something (completes, finishes, exits, returns and others);
   - "I'll … in N minutes / hours / seconds";
   - a claim that it is already arranged: "scheduled / armed / set up / queued a check / wakeup / reminder / follow-up … in / for / after".
3. **When it runs.** The first duration in the text ("~7 minutes", "2.5 hours"), held between 60 and 86,400 seconds. Without one, 300 seconds.
4. **What covers a promise.** A call of `schedule_wakeup` in the turn covers every promise. A call of `run_background_job` covers only a promise without a time: the job reports when it ends, which is not the time that was named.
5. **What the wakeup says.** It quotes the promise (at most 240 characters) and asks MARVIN to look at the real state now and to act on it, or to say plainly that it cannot check. It forbids another promise. Its reason is `auto-armed: unbacked check-back promise (ADR-0055)`.
6. **The limits of [ADR-0031](./0031-self-scheduled-wakeups.md) hold.** When the wakeup is refused because of them, nothing is scheduled and the refusal is logged. Every attempt is written to the log as `checkback.autoarm`.
7. **MARVIN should still schedule its own.** The prompt lists the honest ways out: wait and report now, `run_background_job`, `schedule_wakeup` (always when a time is named, and for a server that never exits), or hand back with the current state. It also says that a foreground command that was moved to the background after a timeout is not tracked.

## Consequences

- A promise in one of these forms is followed by a turn, even when MARVIN forgot it.
- The texts are patterns. A sentence that only looks like a promise costs one unneeded turn, and a promise in other words or in another language is missed.
- The duration is the first one in the whole text, also when it belongs to something else.
- A call of the tool counts even when the tool refused it.

## Where it is enforced

- `rust/followups/src/checkback.rs`: `detect`, `parse_delay_seconds`, `is_covered`, `wakeup_for`. Tests: `rust/followups/tests/checkback.rs`.
- `rust/followups/src/followups.rs`: `arm_check_back`. `rust/runner/src/run.rs`: `take_assistant` records the calls; the check runs when the turn ends.
- `rust/context/src/texts.rs`: "Follow-through you cannot keep is a lie", the prompt text.

## Alternatives not taken

- **Only mark the message:** the user would know that the promise is empty, and still have no answer.
- **Make MARVIN answer again at once:** the thing it waits for is not finished yet.
