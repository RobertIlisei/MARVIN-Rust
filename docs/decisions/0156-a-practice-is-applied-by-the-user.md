# ADR-0156 — A practice can be applied by a user who cannot change MARVIN

**Status:** Proposed; the engine is built and tested, the pane is written and not compiled here · **Date:** 2026-12-29

## Context

The practice loop ([ADR-0105](./0105-practice-loop.md)) finds what goes wrong again and again. Most of what it finds is about MARVIN's own way of working, and one of its answers is "fixed in MARVIN". A user of the app cannot do that. They need to say where a rule works, write a rule of their own, see what it would do, and keep it where team mates and other tools read it.

A verdict also has to be honest. A test that counts occurrences calls a failure in 3 of 2,216 sessions a regression, and a pair whose success is missed most of the time gives a wrong rate.

## Decision

1. **The user picks where a rule works.** Every finding and every own rule offers up to four places, with one marked as recommended:
   - `prompt`, "Tell the assistant": the text is in every session's prompt. This is advice, and the assistant can ignore it;
   - `nudge`, "Remind at the moment": only when there is a call to watch. It can be ignored too;
   - `deny`, "Stop it": the call is refused. A finding offers it only when a skill lifts it (ADR-0105, rule 8); an own rule as rule 4 says;
   - `file`, "Write it into the project's rules": one line in the project's `AGENTS.md` or `CLAUDE.md`.
2. **A line in the project is written by the user, not by the engine.** The engine answers with the file as it is and as it would be. The app shows the difference, and the user's click saves it through the write route of the editor ([ADR-0008](./0008-user-initiated-write-channel.md)), which refuses when the file changed in between. The line goes into one section between two marker comments. A line that is already in the file is not added again. The pane can take it out the same way.
3. **A line in the repository is never a gate.** The repository is untrusted input. The engine reads the section only to show whether the line is there. A rule with the place `file` stays a row in MARVIN's data folder and refuses nothing.
4. **Own rules are a form, not code.** The user gives a sentence and says what to watch: the edit of a file that matches a path pattern, a command, a tool, or a commit, with or without a skill that must have run. The engine builds the trigger. What can be checked is a stop unless the user picks something else; a sentence without anything to watch is advice.
   - A command is given as words. A pattern is possible; it has at most 200 characters and must run in linear time, so nothing that needs backtracking is accepted.
   - A path pattern matches from any folder of the project down, so that it also holds in a tab's worktree.
   - Each stop has a brake. "Always stop" refuses every time and is offered only when a skill lifts the refusal, because the engine must be able to see that the way out was taken; it is then the default. "Stop twice, then let it pass" lets the third call of the turn through and counts it. A form that asks for "always" without such a skill is refused with the reason.
5. **Try it first.** Before a rule is accepted the user can see what it would have done in the sessions of the last 30 days: how often, in how many sessions, and at most five examples. It reads transcripts and writes nothing. It ends after 10 seconds or when the app closes the request, newest sessions first, and says how many it read. Secrets in the examples are masked. The files of a commit are known only as far as the transcript names them, so a rule about commits is an estimate, and the answer says so.
6. **The user's own corrections are a finding.** `user.correction:<words>` counts a short instruction that the user typed in at least 3 sessions, such as "use pnpm, not npm". It is proposed with the user's own words, for the place `file`.
   - It counts a sentence of 3 to 16 words that starts with `never`, `always`, `don't`, `do not` or `avoid`, or that says to use one thing and `not`, `instead of` or `rather than` another.
   - It leaves out messages above 200 characters, code, sentences that point at something in the conversation ("don't do that now"), whatever a machine, a program or the supervisor sent, and text with a secret in it.
   - Sentences in other languages, or that say the same in other words, are missed. Finding them needs a model, and the loop has none (ADR-0105, rule 1). A correction seen in fewer than 3 sessions is not shown.
7. **A rare failure is not a regression.** After the acceptance a failure in less than 2 % of the sessions in which it was possible (`REGRESSED_MIN_SHARE`) is not `regressed`, with or without an earlier rate. "Possible" means the sessions with the failure or its paired success; without a pair, all sessions. Two failures are always at least 2 % of up to 100 sessions, so a short clock is judged by [ADR-0136](./0136-practice-is-opt-in-and-a-fix-keeps-its-baseline.md) alone.
8. **A commit is judged by the files it takes.** `ship.reviewed` and `ship.unreviewed` look at the files that earlier `git add` calls named, and, when a command takes everything, at the files edited since the last commit. A commit that passes after the review gate refused one and a review ran counts as reviewed.
9. **The shape of a plan is only reported.** `plan.horizontal` proposes no rule. Nothing measured shows that such plans end worse. The pane compares the sessions with and without one by the failures in the same ledger, so that evidence can appear. A rule that somebody accepted for it keeps working.
10. **Plain words.** Every finding and every built-in gate has a sentence without internal names. A finding that only MARVIN's developers can act on is listed under "About MARVIN itself" with one sentence on what a user can do. "Fixed in MARVIN" is "Solved another way", with a note, and is measured as before.
11. **Rules are not lost silently.** A rules file that is damaged is kept beside the new one, and the pane says so until the user removes it. A file that exists and cannot be read is left alone: nothing is written over it, and MARVIN's own gates work as built.

## Consequences

- Somebody who never opens MARVIN's code can turn a repeated annoyance into a rule, and take it back.
- The line in the project helps every tool that reads the file, and nobody is stopped by it.
- A place `file` cannot be counted as fired. Its effect shows only when the finding stays away.
- A commit whose files the transcript does not name is still not counted, on either side of the pair.
- A failure that stays under 2 % is confirmed although it happens now and then.
- "Run the linter before a commit" can be a reminder at each commit. MARVIN cannot check that a command ran, only that a skill did.

## Where it is enforced

- `rust/practice/loop/src/own.rs`: the form; `project_line.rs`: the line; `trial.rs`: the try; `corrections.rs`: the corrections; `run.rs`: `REGRESSED_MIN_SHARE`; `extract.rs`: `ship_commits`; `kinds.json`: the sentences and what is added to `texts.json`.
- `rust/practice/src/lib.rs`: the place `file`, `linear_pattern`, `Rules::kept`.
- `rust/practice/loop/src/routes.rs`: `/api/practice/rules`, `/api/practice/try`, `/api/practice/project-line`.
- `macos/MARVIN/PracticePane.swift`, `macos/MARVIN/PracticeRuleSheets.swift`, `macos/MARVINLogic/PracticeWords.swift`.
- Tests: `rust/practice/loop/tests/apply.rs`, `rust/practice/tests/rules.rs`.

## Alternatives not taken

- The engine writes the line itself after a click: a second way to write into the repository, with its own checks to keep right.
- Read rules back from the repository: whoever writes the repository would switch gates on in somebody else's engine.
- A model that reads the messages for corrections: a cost every night, and two answers in two nights.
- Regressed by a fixed number of occurrences per month: it says nothing about how often the act was possible.
