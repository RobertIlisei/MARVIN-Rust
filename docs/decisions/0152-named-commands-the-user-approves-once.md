# ADR-0152 — A named command: text the user approved once, which the supervisor, a time or an event may start

**Status:** Proposed; built and tested in the engine and the app · **Date:** 2026-12-29

Belongs to [ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md). Plan: [supervisor-mandate](../plans/supervisor-mandate.md), step 5.

## Context

A project has jobs of its own: a nightly test run, a clean-up of old builds, a report. The supervisor has no shell, and ADR-0151 keeps it that way: free shell access would remove the only boundary that does not depend on the model's behaviour.

MARVIN already runs two commands the user approved on a card, the queue's guard and the merge gate. This is the same idea with a name, a schedule and a record.

## Decision

**A named command is a text the user approved on a card. The supervisor can start it by its name, and passes nothing of its own. A time or an event can start it too, when the card said so.**

1. **What it is.** Name, exact text, folder in the main checkout, time limit, what may start it, how often a day at most, and whether two may run at once. No parameters, no placeholders. Any change is a new card.
2. **Who approves it.** The user's own hand, on that card. An engine without the user's key has no named commands. The supervisor cannot ask for one, and can start one only when the card names it. Any holder of the token can withdraw one; what runs then is ended.
3. **Where it lives.** In MARVIN's data folder: the list, a record that only grows, and the card. A command counts only while all three say the same.
4. **The files it names.** They are fixed by content, as in a one-time grant. For a script that changes often the user can choose "run it also after it changed in the main checkout's commit"; then only the committed content counts. There is no such choice for a file outside the repository. What those files do is not read; the card says so, and shows the words in them that sound like decision 2 of ADR-0151.
5. **What stays the user's.** A text that touches decision 2 of ADR-0151, or that cannot be read whole, needs an extra line on its card and is then started by the user's click only: never by the supervisor, a time or an event. A text that switches a check off or reaches the supervisor's own rights is refused. Text is classified again at every start.
6. **What it runs with.** Its own process group in the main checkout, and a listed environment: `PATH` without folders of the project, `HOME`, the user's name, shell, language and temporary folder. No variable of MARVIN, no key, no token, and none of the project's `env` map. Output is limited. The stop ends it with everything it started.
7. **What starts it.** The user's click, the supervisor, a time, or an event the engine itself saw: a branch merged, a merge or its gate failed, a tab closed, a command ended. Text is never an event. A command started by a command counts its chain, which has a limit. Each start is on the disk before it happens, so a restart neither loses nor repeats one. Paused, off or stopped: nothing starts, and what was missed is shown.
8. **What its result is worth.** Exit code, duration and the last lines are facts for the user and a reason to wake the supervisor. The lines are marked as untrusted, with secrets masked. A result is never a ground (ADR-0151, decision 6) and approves nothing.
9. **A cloned repository cannot bring one.** A project can carry suggestions in a file. MARVIN shows them, and an approval copies the text into a card; nothing reads that file to decide what runs.
10. **The Mac has limits, and they are asked in one place.** Free memory, swap, free disk and load: one set for the whole machine, set by the user's own hand, none by default. While one is passed, no queued tab, merge, background job or named command starts. There is one visible reason, and work goes on by itself once there is some room above the limit. Limits that cannot be read, or a machine that cannot be read, count as passed. A program a tab started that takes more memory than the user allows is reported once. It is ended only when the user switched that on, and only when the chain of parents proves that a tab of this engine started it; never by name.
11. **What waits for the user is said again.** After an hour, then after twice as long each time, at least once a day, outside the user's quiet hours, until it is settled. It is an event for the app and wakes no model.

## Consequences

- The project's jobs run without an outside session, and each run has a line the user can read.
- An approved command runs with the user's rights on the Mac. What a script does is the user's to check; MARVIN fixes its content and says that it did not read it.
- A program the command loads by itself, and that its text does not name, is not fixed. The card says so.
- The limits hold what MARVIN starts by itself. A tab the user opens by hand, and what already runs, go on.
- A program that leaves its parent chain is not proven to belong to a tab. It is neither reported nor ended.
- A process that leaves its group and its parent before the stop looks is found only by the environment word the run carries, which macOS hides for its own programs.

## Where it is enforced

- `rust/supervisor/src/commands.rs`: the list, its proof and the card (rules 1 to 5 and 9); `command_runs.rs`: environment, start, stop and result (rules 6 and 8); `command_starts.rs`: times and events (rule 7); `verbs/command.rs`: what the supervisor can say. Tests: `tests/commands.rs`.
- `rust/followups/src/machine.rs`: `Machine::hold`, asked by `opener.rs`, `perform.rs`, `merge_pass.rs`, `command_runs.rs` and the background jobs; `programs.rs` with `reaper::tab_programs` (rule 10). Tests: `tests/machine.rs`, `turns/tests/reaper.rs`.
- `rust/supervisor/src/reminders.rs`: `remind` (rule 11). Tests: `tests/reminders.rs`.
- `rust/supervisor/src/rights.rs`: which routes need the user's own hand. Tests: `tests/safety.rs`.

## Alternatives not taken

- **A command file in the repository, approved by its hash.** Convenient, but whoever writes the repository chooses what is proposed as approved, and one careless click covers a whole file.
- **Parameters.** A branch or a path as an argument is what makes one command useful for many cases. It is also text the model writes into a shell. Two commands do the same without it.
- **The user's crontab or launchd.** Outside the stop, the record and the machine limits.
