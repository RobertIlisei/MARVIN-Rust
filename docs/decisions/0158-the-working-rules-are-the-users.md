# ADR-0158 — The working rules are a list the user chooses

**Status:** Proposed; the engine is built and tested, the pane is written and not compiled here · **Date:** 2026-12-29

## Context

MARVIN works in one way: ask the graph first, plan, consult, review, hand off. That way is in gates, reminders, checks at the end of a turn, and in the system prompt. A user can change ten of the gates and none of the rest. People work in different ways. What keeps the user's machine and work safe is mixed with it, and that part must not be a matter of taste.

Instructions are ignored more often than refusals. A rule that can be checked is therefore checked, and what cannot be checked is called advice.

## Decision

1. **Three starts.** A project works with one of:
   - `blank`: no working rules;
   - `template`: MARVIN's rules as they are built, each with its own tier, untouched;
   - `own`: the user's list. It starts from blank or from the template, and holds their changes to MARVIN's rules and the rules they wrote.
   There is a default for new projects. Setting it does not change a project that has sessions.
2. **No choice means MARVIN's rules.** A choice that is stored and means nothing is MARVIN's rules as they are built, never fewer: a file that cannot be read, a set, a start, a tier or a brake that does not exist. The pane says so, and the next choice puts it right. An installation where nobody chose works as `own` from the template: the edits in the rule table count, and nothing else changes. A new installation is asked once, at the first project, with the template marked.
3. **A switch loses nothing.** Before it, the user sees which rules go on and off. The changes and the user's own rules are set aside and come back with `own`. In a project on `blank` or `template` no rule can be added or changed; the pane offers the switch to `own` first. Changes made after a start from blank and after a start from the template are kept apart.
4. **One shape for every rule:** when, what is checked, what happens, message, where. What happens is stop, remind or tell. Stop is the default for what can be checked. A rule has only the levels at which it does something: the rules about the end of a turn cannot remind, `prose-question` and `command-retry` can only remind, and advice is a level only of a rule with words in the system prompt. The engine refuses another level, and a row that still stores one says what holds. The form says that a reminder and advice can be ignored.
5. **The brake is visible and chosen per rule:** "always stop", or "stop twice, then let it pass and count it". "Always" needs a way out that the engine can see (a graph call, a consult, a review, an updated plan, a skill). The eight rules that have one always stop as they are built, and their refusal says what lifts it instead of when it gives up. A brake that the user stored stays. The list shows for each rule how often it stopped something and how often it let something through.
   - **"Always" never locks a turn up.** When the way out cannot be taken, the call goes by. That is counted as let through, recorded as `rule.cannot.be.met`, and told to the assistant once in a turn. The table "What lifts a rule that always stops" has each case. What the engine does not know counts as possible, and the refusal then ends with "stop and tell the user".
   - **A subagent is refused as often as by a rule that gives way,** because it cannot consult and may lack a tool. A sensitive commit without its review stays refused for it too.
   - **A turn that MARVIN started is held like the user's.** The assistant can always end it by saying what is still open.
   - **The program has the last word at the end of a turn.** After 8 refusals in a row without a tool call it ends the turn anyway. That turn is not done, whatever its last text claims. A refused step in the middle of a turn has no such number: the assistant decides when to stop trying.
6. **Protection is not in the list.** It is on in every choice, and the pane says so in one sentence. The table below names it.
7. **The code graph is part of MARVIN, not a rule.** Building and refreshing it, its tools, the engine's own search before a turn, blast radius, community names, the pane, and one prompt sentence that the tools exist are on in every choice. Only the refusals and reminders to use it are rules.
8. **Prompt text belongs to its rule** and goes out with it. The template gives the same bytes as before.
9. **A gate changes at once, the prompt with the next session.** A refusal explains itself and does not need the prompt, and the way out of a stop must work in the turn that is stopped. The prompt of a running session stays what it was until its next compaction ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)).
10. **Switching off the review before a commit is said plainly.** The confirmation names it, also when the whole template goes: commits that change sign-in, credentials, CI or migrations are then not reviewed by anything. Setting the rule to stop only twice asks as well, in its own words: such a commit then passes after two refusals, and as built it waits for the review. An edit of the rule's row in the rule table asks the same question.
11. **Only the user's hand changes the rules.** A choice, a rule, its tier and its brake are changed by a request that carries the app's identity, as widening a permission does. So are the look back that proposes rules, a run of it, its weights and a drafted text. A tab, the supervisor and any other program are refused, and the gate refuses writes to the files, whatever path leads to them.
12. **Nothing is shared.** No export, no import, and no rule is read from a repository ([ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md)).

### What is a working rule

| Rule | What it does | Kind | Passes after (in brackets: when the user lets it give way) |
|---|---|---|---|
| `graphify-first` | the first source read of a turn needs a graph call; prompt: ground truth 1, "graph first" in step 2, the graph block's "before reading files" | stop | never (2 refusals a turn) |
| `graph-drift-deny` | a reminder at 7 new files without a graph call, a stop at 25 | stop | never (1 refusal, until the graph is asked) |
| `graph-pointer` | narrow reads after the graph | remind | – |
| `ship-impact` | `graph_change_impact` before a commit that needs a review; prompt: step 3 | stop | never (2 refusals a turn) |
| `advisor-on-adr` | a consult before an edit on a sign-in, schema, CI or policy path; prompt: ground truth 2, when to consult | stop | never (2 refusals a turn) |
| `advisor-verdict` | no second consult after a verdict; one stop after a "reject" | stop | 1 refusal a turn each |
| `ship-review` | `pr-review` and `security-audit` before a commit; prompt: step 8, the skills list | stop | never (2 a turn for each skill, boundary paths too) |
| `plan-spine` | the plan made from the user's checklist, its reminder, and the stop at a second commit or a close with open steps | stop | never (2 refusals a turn, each) |
| `plan-upkeep` | the task list: tags, full rewrite, "steps remain, go on"; prompt: scope boundaries, the task list | stop | 1 a turn, shared with `scope-met` |
| `scope-met` | the hand-off line after edits, and the turn that reconciles what is still open | stop | 1 a turn |
| `skills-named` | the skills a brief names must have run before the close | stop | never (2 a session, but never with `strict`) |
| `skills-first` | the skills a brief marks first | stop | never (2 a session, but never with `strict`) |
| `go-ahead` | no "shall I start?" when the brief is the plan; prompt: questions | stop | 1 a turn |
| `prose-question` | a question in prose marks the session as waiting | remind | – |
| `backlog-care` | claimed items at the close, items about the tab's own change; prompt: when to park | stop | claimed items 2 a turn; own-change items 2 each; open items that name an edited file 1 a turn |
| `command-retry` | the same failed command again | remind | – |
| `plan-first` | understand, plan with a definition of done, verify; ground truth 3, steps 1, 5, 6, 7; the `greenfield` skill | advice | – |
| `decisions` | past decisions bind, when a decision record is due; steps 2 and 4; the `adr` skill | advice | – |
| `skill-moments` | which skill at which moment | advice | – |
| `simple-code` | the smallest change, no drive-by edits | advice | – |
| `wording` | "Responding": short, outcome first | advice | – |
| `project-upkeep` | the "workflow health" and "skill audit" blocks and their two skills | advice | – |

### What lifts a rule that always stops

| Rule | What lifts it | What the engine sees | When it cannot be met |
|---|---|---|---|
| `graphify-first`, `graph-drift-deny` | any call of the graph's tools | the call, also when it then fails | no `graph.json` at the start of the turn, or the graph's tools did not start: goes by |
| `ship-impact` | `graph_change_impact` in this turn | the call | the same |
| `ship-review` | `pr-review`, and `security-audit` on a boundary path, in this turn or since the last commit | the `Skill` call, once it succeeded | a skill that is not installed is not asked for, and none without a `Skill` tool; the commit stays on record as not reviewed |
| `advisor-on-adr` | a consult in the foreground, in this turn | the dispatch, also when it then fails | no subagent tool in the session: goes by |
| `plan-spine` | at a commit a new `TodoWrite`; at the close no open step, or an answer that says what is open | the call; the plan | no `TodoWrite` in the session: goes by. A plan without open steps asks nothing |
| `skills-named` | the skills ran, a waiver with a reason (not with `strict`), or an answer that says what is open | the `Skill` calls; the final message | a skill that is not installed is not asked for, and none without a `Skill` tool; the turn's reminder names it |
| `skills-first` | the skills ran | the `Skill` calls | the same |

A skill counts as not installed when the program has given its list of skills in this project and the skill is neither in it nor in a folder that MARVIN serves. For the two reviews only a skill that satisfies `ship-review` counts, not the one of another plugin with the same last name. What a session has loaded is in the first message of its program: its tools by name, and each server with a status. A graph server that is still connecting counts as there when its tools are in the list.

### The record of the reviews

A session's record says which reviews its commits lack (`unreviewed`), and up to which commit each review holds (`reviewed`).

- **After each shell call** the engine compares the commit the checkout is on with the one before, from git's files and without a process. When it moved, the new commits are judged by what they changed, whatever made them: a file written in the same command, a script, a cherry-pick, a revert, a merge that was changed by hand. Commits that were only moved, and those of the branch the tab was cut from, count for nothing.
- **Before a merge or a close without the user** the branch is judged as a whole, beside its target. Each review it needs must hold for it: the review ran at its tip, or what came after is too small to need one. When git cannot say, the branch goes to the user. A card that asks the user to close such a tab says that nothing reviewed it, in shadow too.

### What is built in

| Kept in every choice | Why |
|---|---|
| The permission gate, its refusals and cards, ask and plan mode | protection |
| Secrets, protected paths, MARVIN's own routes and data | protection |
| Tabs and worktrees: containment, the shared-tree card, no kill by name, a number another tab holds | protection of other tabs |
| Subagents cannot change files; an implementer only its own tree; an advisor runs in the foreground, or its answer is lost | protection |
| What stays the user's (ADR-0127, ADR-0151): merge, push, metered CI, discarding | protection |
| Project files as untrusted input | protection |
| No shell jobs in the background, a search without a path, the output limit | the turn would hang, or the result would be lost |
| Plans, facts and backlog items are written through their tools only | the stores stay readable |
| Prompt: never fabricate, honesty, what subagents may do, the supervisor, confirm before destructive acts | protection |
| Prompt: the format of a plan (`# Plan — <title>`), what memory and the backlog are, the names of MARVIN's tool skills | without it a feature does not work |
| Everything of the graph in rule 7 | part of MARVIN |
| The project's documents, decision records, facts, open backlog, a running command's result | context, not a rule |
| The character of the assistant | its own setting |

## Consequences

- With `blank` the assistant works as the plain program does, with MARVIN's tools and protection.
- A rule that refuses by mistake holds the turn until the assistant finds the way out or tells the user, who can lower the rule or switch it off at once.
- A mix of rules gives a prompt that nobody has measured. Only the template is.
- A finding about a rule that is off is not shown as a failure.
- Without `plan-spine` a checklist in the user's message makes no plan; the plan pane shows a plan that the assistant presents.
- Without `scope-met` nobody knows whether the work is done. A turn that ended says nothing about it. The supervisor does not merge or close the tab or count it as finished, no backlog item is resolved, and the tab shows that the turn ended. A hand-off line that the assistant writes all the same is not counted, because nothing checks it. The user can still merge the branch and close the tab.
- Without `ship-review` an unreviewed change is never evidence for an approval or a merge by the supervisor. It goes to the user. A commit that needed a review and got none is on the session's record until the review runs, whatever let it through: the rule is off or only advises, the user lets it give way, the review skill is not installed, the gates are only measured, or the change could not be read. Many small commits are judged together before a merge, so such a branch needs a `pr-review` too; one that was never recorded, as in an older session, goes to the user.
- The record does not see a commit that a job in the background makes later, or one made in another checkout. The look at the whole branch does.

## Where it is enforced

- `rust/practice/src/sets.rs`: the list, the choice, the changes, the brakes; `rust/practice/loop/src/choice.rs`: what the pane shows, `POST /api/practice/set`.
- `rust/hooks/src/design.rs`, `turn_close.rs`: each gate asks the project's list; `brake.rs`: what lifts a rule, and when it cannot be met; `rust/runner/src/design.rs`: the seeded plan, the close; `rust/context/src/rules_off.rs`: the prompt.
- `rust/app/src/turn/practice.rs`: the user's hand; `rust/policy/src/supervisor_boundary.rs`: the files and routes are closed to a tab.
- `rust/hooks/src/reviewed.rs`, `facts.rs`: the record of the reviews; `rust/supervisor/src/ordinary.rs`, `merge_pass.rs`, `perform.rs`: work without its review goes to the user.
- Tests: `rust/practice/tests/sets.rs`, `rust/practice/loop/tests/choice.rs`, `rust/hooks/tests/working_rules.rs`, `rust/hooks/tests/always.rs`, `rust/hooks/tests/reviewed.rs`, `rust/context/tests/working_rules.rs`, `rust/app/tests/rust_turns.rs`.

## Alternatives not taken

- A file of rules in the repository: it is untrusted input, and a team would switch gates on in each other's MARVIN.
- One switch for everything: it would take the protection out with the habits.
- Free prompt text instead of rules: advice that nobody can check.
