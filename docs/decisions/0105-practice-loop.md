# ADR-0105 — The practice loop: repeated failures become rules the user accepts

**Status:** Accepted · **Date:** 2026-09-03

## Context

An assistant that starts every session fresh makes the same mistake in each of them, and no single session can see that it is a repeat. Memory ([ADR-0042](./0042-memory-as-durable-facts.md)) holds facts, the backlog ([ADR-0044](./0044-project-backlog.md)) holds work, and `/refine` ([ADR-0101](./0101-refine-proposes-practice-lessons.md)) looks at one session. What is missing is a layer about behaviour: what MARVIN keeps getting wrong in a project, what it does right, and whether a rule against it helped.

Such a layer can do harm. A model that judges its own sessions finds what it expects, a rule that writes itself grows without anybody having agreed to it, and a rule that refuses by mistake stops the work.

## Decision

The loop reads the transcripts of a project, counts repeats with fixed rules, scores them, and **proposes**. Only the user's click turns a proposal into a rule. It is off until the user turns it on ([ADR-0136](./0136-practice-is-opt-in-and-a-fix-keeps-its-baseline.md)).

1. **Findings come from extractors, not from a model.** Each extractor is a fixed rule over the transcript, and its findings have a stable name. Calls made by subagents do not count. Where there is one, a failure is paired with the same act done right, so that a rate can be computed.

| Failure | When it counts | Paired success |
|---|---|---|
| `ship.unreviewed` | a commit that takes a boundary path, with no `pr-review` or `security-audit` earlier in the session, or a commit let through after a review rule that gives way refused twice | `ship.reviewed` |
| `graph.first.skipped` | a turn with at least 5 source reads, and 5 of them before the first graph call | `graph.first.followed` |
| `turn.stalled` | a turn that ended without a question or a hand-over, and the next typed message only says to go on; the cost is the seconds waited; a wait on a background job does not count | `turn.continued` |
| `scope.met.missing` | a turn with an edit and at least 10 calls that stopped without scope-met and without a question | `scope.met.present` |
| `skill.bypassed:<name>` | the folder of a skill was read by hand and the skill was not called; not when the turn edits the skill | `skill.invoked` |
| `review.ignored` | a review reported findings, and nothing was edited after it in the turn | `review.acted` |
| `plan.stale` | at least 3 edits with an open plan, and no plan update in this turn or the next | `plan.kept` |
| `plan.horizontal` | a plan of at least 3 `[N]` steps where each step stays in one area of the project and none crosses | `plan.vertical` |
| `command.retried` | the same failing command run again unchanged | `command.adapted` |
| `hook.deny.repeated:<gate>` | at least 2 further refusals by one gate in turns that it had already refused once | none |

   One more is the user's own correction, given in at least 3 sessions ([ADR-0156](./0156-a-practice-is-applied-by-the-user.md)). Five are only reported and never become a rule: `plan.horizontal`, `cache.recreated` (at least 300,000 tokens written to the prompt cache in a turn), `error.repeated` (the same lasting error ended at least 2 turns), `turn.overbudget` (a turn of 10 USD or more) and `skill.named.unused:<name>` ([ADR-0138](./0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)). `graph.first.skipped` and `turn.stalled` leave out turns that a machine started. A call that a gate refused is not counted as a read, as a failed command or as a commit. A plan that lists independent items is not judged by its shape. The areas of a plan come from the project's own graph, at least two are needed, and MARVIN brings no list of layers.
2. **One ledger per project, and a run writes only the ledger.** A run reads the transcripts that changed since the last run. It leaves out a session that changed in the last 5 minutes, a file above 512 MB and a line above 32 MB, and it names what it left out. Findings are counted by distinct session, inside a window of 45 days. When the extractors change, findings without a decision are counted again from the beginning.
   - The states are `observed`, `proposed`, `report`, `practice`, `active`, `fixed`, `regressed`, `confirmed` and `dismissed`. A dismissed finding comes back when it reaches twice the sessions it had.
   - The files are `config.json`, `rules.json` and `<project>/ledger.json` in the folder `practice` of MARVIN's data folder, readable by the user only. They are there and not in the project's `.marvin/` because they are about MARVIN. A damaged file is kept next to the new one.
3. **MARVIN's own gates are rows of the same table.** Ten rows of the table start with `builtin:` (the whole list of working rules is in [ADR-0158](./0158-the-working-rules-are-the-users.md)): `graphify-first`, `graph-drift-deny`, `advisor-on-adr`, `ship-review`, `plan-spine`, `skills-named`, `skills-first` and `go-ahead` refuse, and `graph-pointer` and `prose-question` advise. The user can change the tier, the text and the on/off switch. Without a row, or without the file, a gate behaves as built. A built-in row cannot be made global or adopted by another project. The gates work with the loop switched off.
4. **A model may word a rule, never decide one.** On the user's click a model drafts the text of a proposal. It sees the counts, the last three details, the present text and the start of the project's `CLAUDE.md` (6,000 characters). It has no tools. The draft is at most 1200 characters with a reason of at most 400, and it is stored nowhere until the user accepts it.
5. **The score is a sum the user can read.** It adds recurrence (0.30), cost (0.20), rate (0.15), how reliable the extractor is (0.20) and whether there is a rule text for it (0.15), and takes off up to 0.15 for sessions without the failure. A finding is proposed when it was seen in at least 3 sessions, scores at least 0.6, has an evidence share of at least 0.5 (recurrence, cost and rate alone), and has a rule text. With no rule text it is a `report`. A paired success seen in 3 sessions is listed as `practice`.
   - The user can let MARVIN fit the weights to the outcomes: confirmed and fixed count as 1, regressed as one half, dismissed as 0. With fewer than 8 of them it fits to the cost. The fit is a proposal; only Apply writes it.
6. **A rule has a tier.** `prompt` adds the text to the section `## Practice rules` of the system prompt. `nudge` gives the advice once per turn, at the call it is about. `deny` refuses the call. The tier a proposal starts with is `deny` for `ship.unreviewed`, `nudge` for `graph.first.skipped` and `skill.bypassed`, and `prompt` for the rest.
7. **A trigger is data, not code.** It can name a tool, a field with a pattern, the boundary paths, skills that must have run in this session (at most 10), conditions on four counters (`sourceFilesRead`, `graphCallCount`, `novelFilesSinceGraph`, `editedFiles`), path patterns against the files of the commit (at most 20, of 200 characters), and the shape of a plan. A pattern that does not compile, and a list in which nothing valid is left, never fires.
8. **The brakes.**
   - A `deny` works only with a way out: without a skill that lifts it, it is applied as a `nudge`. A `nudge` without a trigger is applied as a `prompt`.
   - A rule refuses at most twice in a turn. The next call passes, the bypass is counted on the rule and `practice.rule.bypass` is recorded. A rule that always stops has no such limit, and eight of MARVIN's own rules work so as they are built ([ADR-0158](./0158-the-working-rules-are-the-users.md)).
   - `MARVIN_DESIGN_HOOKS=measure` in the engine's environment only records what would be refused.
   - Accepted rules are checked last, after MARVIN's own gates, and cannot lift one.
9. **A rule is measured after it is accepted.** It becomes `regressed` when the failure keeps coming back, and otherwise `confirmed` after 5 later sessions. The exact test is in ADR-0136. A rule is never made stricter by itself.
10. **When it runs.** Once a night at a local hour (3 by default), one project at a time. A missed hour is not made up. Run Now in the pane does the same at once.
11. **What only the user can do.** Approve a proposal, with a tier and a text of up to 1200 characters, which holds only for the text the pane showed: if a run changed it since, the approval is refused with the reason; mark a finding as fixed in another way; dismiss it, which also retires its rule, and take that back; raise a rule from `prompt` to `nudge` to `deny`, which starts its clock again; change or retire a rule; make a rule valid for all projects, which cannot be undone; adopt a rule that was confirmed in another project; write a rule that asks for skills on certain paths; and count the findings again. All of it is in the Practice pane.

## Addendum, 2026-12-30: what is counted, and what the user can take back

Each point corrects the text above where they differ.

1. **A refusal is recognised by the words of the gates themselves.** `rust/hooks/src/refusal.rs` holds one entry for each refusal text, and a test fails when a gate gets a text that is not in it. The whole result is read, because "stops every time" stands at its end. A refusal by a rule of the user's is a refusal too, and no command that failed.
2. **`cache.recreated` needs a break of 60 minutes before the turn.** The first turn of a session and long work write a large cache without any loss.
3. **A hand-over in a turn that a machine started counts as given,** with the edits and calls since the last hand-over. A machine's turn without one is never counted as missing.
4. **`review.ignored` has no paired success.** A clean review is not counted anywhere, so a rate would speak only of reviews with findings.
5. **`skill.bypassed` counts reading, not searching:** `cat` and its like, not `grep` or `find`; no path with a step up, no file beside the skills, no example name. A `Skill` call that failed is no run of the skill, and reading by hand after it is no bypass. The rule for such a finding names the skill, looks at `Read` and at the shell, and is met once the skill ran.
6. **`error.repeated` leaves out the two messages of a restart of MARVIN.**
7. **A finding with a rule and a "solved" mark is judged from the later of the two.**
8. **A level without an effect is refused.** Rule 8 turns such a level into a weaker one; the user would see a level that does not hold. So the pane offers only the levels a rule has, the engine refuses the others with the reason, and a row that still stores one says what holds.
9. **"Dismissed" and "solved" can be taken back** for as long as the finding is in the ledger. It returns to the state it had. A rule that the dismissal retired stays retired until the user switches it on.
10. **A finding shows its rule in one plain sentence** above the exact text the assistant gets. The sentence is not shown for a text the user changed.
11. **A missed night loses nothing.** The next run reads every transcript that changed since the last one.

The extractors have a new version, so the first run after the update counts every session of the window again.

## Consequences

- A user who never opens the pane gets no new rule.
- **The loop sees only what an extractor knows.** A new kind of mistake needs a new extractor.
- The transcripts are read on the user's machine and nothing of them is sent anywhere, except the few details in rule 4, on a click.
- A project with fewer than three sessions has no proposals. The pane shows how many sessions are still missing, and offers rules that held in other projects.
- An extractor can be wrong. The score takes this into account for reviews and plan shapes, which are the least certain, and the user can dismiss a finding.

## Where it is enforced

- `rust/practice/loop/src/extract.rs`: the extractors; `rust/practice/loop/src/run.rs`: the run, the score, the states; `rust/practice/loop/src/schedule.rs` and `rust/app/src/turn/practice.rs`: the night; `rust/practice/loop/src/fit.rs`, `rust/practice/loop/src/draft.rs`, `rust/practice/loop/src/actions.rs`, `rust/practice/loop/src/routes.rs`; `rust/practice/loop/texts.json`: the defaults and the rule texts.
- `rust/practice/src/lib.rs`: `effective_tier`, `evaluate`, `sanitize_trigger`, `builtin`, `prompt_block`; `rust/practice/src/shape.rs`: the shape of a plan; `rust/practice/src/store.rs`: how files are written.
- `rust/hooks/src/design.rs`: `check_practice`, `apply_gate`.
- `macos/MARVIN/PracticePane.swift`, `macos/MARVIN/PracticeService.swift`. The user's guide is `docs/guides/practice.md`.
- `rust/hooks/src/refusal.rs`: what a refusal is.
- Tests: `rust/practice/tests/rules.rs`, `rust/practice/loop/tests/extract.rs`, `rust/practice/loop/tests/decisions.rs`, `rust/practice/loop/tests/safety.rs`, `rust/hooks/tests/rows.rs`.

## Alternatives not taken

- Let a model read the sessions and find patterns: it costs a lot every night, and two runs give two answers.
- Apply a rule when its score is high enough: nobody would have agreed to it.
- Write the lessons into the project's memory or `CLAUDE.md`: they are about MARVIN, not about the project.
- A `deny` without a way out: one wrong pattern would stop every session.
