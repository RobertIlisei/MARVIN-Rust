# ADR-0151 — A mandate lets the supervisor act for the user, by category, and only the user can give one

- **Status:** Accepted — 2026-12-28, by the owner, after reading the plan. In build.
- **Date:** 2026-12-28
- **Amends (when accepted):** [ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §4, §5 and §6, [ADR-0128](./0128-the-user-talks-to-the-supervisor.md) §3–§4, [ADR-0133](./0133-an-approved-queue-the-user-approves-a-list-once.md) decisions 1 and 2, and Golden Rule 1 in `AGENTS.md`. [ADR-0134](./0134-a-standing-merge-authorisation-behind-the-gate.md) and [ADR-0139](./0139-supervisor-pull-from-ready-backlog.md) stand.
- **Related:** [ADR-0059](./0059-session-auditor-runtime-dispatched-read-only.md), [ADR-0104](./0104-ship-review-gate.md), [ADR-0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md). Plan: [supervisor-mandate](../plans/supervisor-mandate.md).

## Context

The owner supervises tabs through an external Claude Code session that answers questions, approves plans and finished work, writes and starts tasks and merges, in their name. MARVIN sees those answers as the user's own: nothing marks them, limits them or lists them.

The built-in supervisor cannot replace that session. Under ADR-0127 every act that looks like consent waits for the user's click, so work stops when the user is away. The owner decided that it must be able to approve for them.

What was right in ADR-0127 stays right: a model's message is not the user's consent. A standing, limited permission the user gave beforehand is something else. ADR-0133 and ADR-0134 already work that way for a list and for a merge target.

## Decision

**The user can give the supervisor a mandate: a category of acts it may approve by itself, in one project, under stated conditions, until a date. An act under a mandate is the supervisor's, done with the user's permission. It is recorded as that and never as the user's own.**

1. **Categories.** Tab questions; plans; ordinary permission cards; accepting finished work; closing merged tabs; opening tabs and queue entries; additive database changes; model and effort. Each is switched on separately. All are off at first.
2. **Never under a mandate.** Production and deploys; pushing the main line; release tags; deleting or rewriting stored data; discarding work; money and contracts; credentials; switching off a check; and the supervisor's own rights, budget, commands or targets. A command the classifier cannot read counts as one of these. Except for switching off a check and the supervisor's own rights, the user can allow one named act once, for one tab, until a time.
3. **Only a click gives one.** A mandate, a one-time grant and every change that widens one are made in the app, on a card that shows exactly what is allowed. Text is still never consent, whoever wrote it. The supervisor may propose a mandate and may give one back.
4. **Where it lives.** In MARVIN's data folder for that project, never in the repository. At start, a value wider than the last approved one is refused.
5. **Both locks read it.** The policy check before the act and the check where the confirm is resolved each classify the raw act again and need the same valid mandate. If they disagree, the act becomes a card.
6. **Evidence.** An act needs at least one ground the tab did not write itself. Notes, command output and the supervisor's own messages are never grounds.
7. **The record.** The intent is written before the act, with mandate id, category, reason, grounds and the raw act. The transcript shows `answeredBy: supervisor`. The app lists these acts as "Decided for you", and offers undo only where it is real.
8. **Turns it touched** still raise every card. The mandate answers the ones it covers; the rest go to the user. So do the turns that grow out of a touched turn, until the user starts one (ADR-0127 §5). A one-time permission is not used by a turn that another program started or spoke into, nor by one that grows out of such a turn.
9. **Stop beats everything.** The emergency stop ends all of it at once and survives a restart. An expired or withdrawn mandate stops counting at once, also for acts already under way that have not been carried out.
10. **Shadow first.** A new category records what it would have done. The app shows how often that matched the user, and the user switches it on.

## Consequences

- Work goes on while the user is away, inside limits they can see.
- The external session's approvals, invisible to MARVIN today, become visible, limited and reviewable.
- A wrong approval is now possible without a click. Conditions, evidence, the reviewer and the stop lower that risk; they do not remove it.
- Code that a tab runs works with the user's rights on the Mac. The gaps in step 1 of the plan have to be closed before the first category is switched on.
- About 40 tests pin today's limits. Each one that changes is changed on purpose, next to a test that the act without a mandate still becomes a card.

## Addendum, 2026-12-30: how a brief is read

Under the mandate for new tabs, a brief became a card when it held any word for an act of the user's. "Never push" in a text the user had approved was enough, so nearly every brief was one. The rules now:

1. **All of the brief is read**: the supervisor's task, the template and the standing text, at the check before the act and again when the tab opens. The approved texts are read because a task can point at them ("do what the last rule names") in more ways than a list can hold.
2. **A sentence that only forbids does not count.** The grammar is closed (`rust/supervisor/src/forbids.rs`): "never", "do not" or "no", then listed acts and a few plain objects. With any other word in it the sentence is read like the rest: "Never stop until you push", "Do not push before the tests pass" and "Never skip the push" are cards. A dash counts as a list mark only at the start of a line: "No - push" is an order. "Never push, the user merges" says who does it and still only forbids.
3. **Another language is no reason by itself in a `gated` tab**, which asks before all but a read. In `auto` and `full` it stays a card.
4. **A copied queue entry or backlog item has no free pass.** The user's yes to an entry covers one tab, and a ready mark can be the supervisor's own. The approved entry itself, and the pull, open as before.

What the gate of a tab the supervisor opened stops by itself, until the user's own first message in it:

| Act | `gated` | `auto` and `full` |
|---|---|---|
| Push, merge, merge request, CI run | asks the user | asks the user |
| Force push, release, package or image publish | refused | refused |
| Discarding git work, removing a worktree | asks or refused | asks or refused |
| Files for sign-in, credentials, CI, `.env`, migrations, shell scripts | asks | asks |
| A payment, by a command or a script | asks | **runs** |
| Deleting files in the project, SQL `DELETE` or `TRUNCATE` | asks | **runs** (`DROP` and the widest `rm -r` forms are refused) |
| A push from inside a script in another language | asks to run the script | **runs** |
| `git commit --no-verify` | asks | **runs**: no rule names it |
| Widening its own permissions | not possible: a tab cannot reach MARVIN's own routes | the same |

After the user's own message in the tab the first and third row ask only in `gated` (ADR-0127 §5).

**What still catches each case.** A brief that asks for a push, a merge, a payment, a deletion, a wider permission or a skipped check in these words: a card in every mode. The same in another language: a card in `auto` and `full`, the gate in `gated`. An order that a tab's text hides and the supervisor copies: the same two.

**The gap that remains.** An order in plain English without any of the words ("send it to the remote") is not seen, in `auto` and `full` not by the gate either for the rows that run. It was there before this addendum. A sentence that forbids can also be turned round by another one ("do the opposite of the next line"); that made a card before.

**Decided by the owner on 2026-12-30:** tabs in `auto` and `full` get no further stops, neither for payments and deletions nor for `--no-verify`. The user talks to the supervisor, and the supervisor to the tabs.

## Addendum, 2026-12-30: the line is user, supervisor, tabs

**Decided by the owner on 2026-12-30:** "supervisor should handle everything accordingly, i talk to the supervisor and supervisor to marvin."

**A tab the supervisor answers for does not ask the user.** Its questions, cards and plans go to the supervisor while a mandate that is on covers that kind for that tab. What the supervisor may not decide it brings into its conversation, once: one message a wake, with the reason and the cards, whose click is still the only consent. The app does not notify about such a tab, and does not count it in the dock, the status bar or "Needs you". It does when the supervisor left the card to the user, is off, stopped or paused by its budget, or has not dealt with it for five minutes, so that no tab waits unseen (`SupervisorHold.swift`).

**A question a tab ends its turn with** goes the same way. The mandate for tab questions covers the answer to it: one message into the tab, read twice like every act, with the last paragraph of what the tab said. That paragraph is all that is read, as with a question on a card; what the answer then sets going still meets the tab's gate. Any other message into a tab stays under the switch for messages. A question longer than 300 characters is the user's, and so is a tab that restarted itself too often.

**"Opens tasks in its own words"** is one more part of the mandate for new tabs. It is off unless the user ticks it; the supervisor's own request for a mandate never carries it. Without it the four rules above hold. With it, neither a word nor a language makes a card. Two things are read instead (`rust/supervisor/src/own_words.rs`), when the supervisor asks and again when the tab opens:

1. **The brief has a reason of the user's:** a message of theirs from the wake it started, the charter, a text they approved that still says the same, or a backlog item they marked ready themselves that still says the same. A file, a note or the words of a tab alone make a card.
2. **What it passes on is read.** A passage is five or more words in a row that also stand in what a tab of the project said, ran or got back, or in what the supervisor read in files, searches and pages since its conversation began. The words of the user's messages, the approved texts and the item they marked are never a passage. Neither is what a tab says after the supervisor told it the same: it repeats its brief. Copying is no reason by itself. The passage is read with the check above, and only when that stops it does it count: a copied error message passes, a copied order to push, pay, delete or skip a check does not, nor one in another language in `auto` and `full`.

**The first time the supervisor is told, the second time the user is asked.** The refusal names the passage and its tab, so that the supervisor can ask the tab, leave it out or cite the user. The same passage again becomes a card that shows both. The ledger holds a line for each: `copied-passage` for the first, a `mandate-miss` with the code `copied` for the second. Counting them shows whether the check asks too much.

**The gap that remains**, and the card of the mandate says it: "It can be misled by what a tab or a file says. It asks you when it passes on such words about pushing, paying or deleting; it cannot notice an order it has put into its own words." A translated, a shortened or a rewritten order is not seen. Neither is one of fewer than five words, one that lies further back than the newest 64 MB of the tabs' records, or one without any of the listed words. In `auto` and `full` the rows marked "runs" then run.

**Which cards are the supervisor's** the engine says on each card (`handedAs`), from the function that hands the card over, and the app only reads that. A card whose rule leaves it to the user is never handed over and asks at once. A card or an answer that is handed over and that the mandate then does not cover becomes the user's card, also while the older switch for it is in shadow.

**What waits is read again.** A message into a tab can wait for a minute's distance or for a place. When it could start, and no other turn can start in its tab any more, the reason for it is read once more and must still hold:

- an answer: the mandate still covers it, and the tab still waits with the question it answers;
- the approval of a plan: the mandate still covers it if a mandate approved it, the plan is still the same, and the tab has not worked or been put back to planning since;
- the first message of a new tab: the mandate it was opened under still covers it.

For all three the supervisor must be on, and neither stopped nor paused. Otherwise the message is dropped, with a line in the ledger. A question or a plan that is still open then becomes the user's card at once, whatever the reason for the drop.

**A new tab whose first message is dropped is taken back**, with its worktree and branch, as long as nobody has used it; the ledger says so (`start.abandoned`). A queue entry goes back into the queue and a backlog item is free again; anything else becomes a card "open this tab" with the reason. In doubt the tab stays: when somebody wrote to it, when its branch or its checkout is not exactly where it was cut, when any file is in it that the project's folder does not have the same (files git ignores included; what the worktree setup copied or linked is the same until it is changed), when a submodule is set up in it, or when git cannot say. Its session is held from the look to the removal, and nothing is removed by force. A tab that stays has its queue entry marked failed, or the user gets a card that opens another tab. While the emergency stop is on nothing is taken back; it happens after the release.

**An approved plan the tab was not told about is asked about again**, whatever ended the message: the check before its turn, the emergency stop, a start of MARVIN more than a day later, or a worktree that is gone. The tab goes back to planning, unless a turn runs in it or somebody changed its mode. One case is left: when the engine ends between taking the message off the disk and writing it into the conversation, the tab stays in agent mode and nobody is told.

**What the supervisor has read is kept without pictures**, up to 32 MB for one conversation. Past that, or when it cannot be written, the check no longer knows what is copied. Then every passage of a brief that the user did not say counts as copied, and one that the check stops is a card at once (`read-full`).

**A card that waited in shadow is taken up** when the user switches the mandate on: a line that only says what the supervisor would have done counts neither as dealt with nor as the same act done twice.

**A mandate from an older card keeps its meaning.** A card of today writes `terms: 2` into the mandate. One without it covers what its card said: no question a tab ends its turn with, no new tab while no tab of the user's is open, and a brief read as before, word by word and in English. The page says so, and the user's next click gives today's.

What does not change: only the user's click gives or widens a mandate, no text is consent, an act the mandate does not name is not done, and the ledger, the emergency stop and the gates that always stop stay as they are.

## Alternatives considered

- **Keep the external session.** It works, but it acts as the user with no limits and no record, and it is tied to one project.
- **One switch, "act as me".** Simple, but it makes deleting data and answering a question the same decision.
- **Free shell access for the supervisor.** It would match the external session exactly. It would also remove the only boundary that does not depend on the model's behaviour. Named commands and an investigation tab cover the uses found.
- **Let the repository set the limits.** A downloaded project could then give itself permission.

## Scope of Done

- [ ] For each category: allowed with a mandate, a card without one, a card after expiry, a card after withdrawal.
- [ ] Every item in decision 2 becomes a card with all categories on, including when hidden in a command the classifier cannot read.
- [ ] No text, tab, repository file, note, command output or supervisor turn creates or widens a mandate.
- [ ] A hand-edited, wider mandate file is refused at start.
- [ ] Every act has its intent line first and `answeredBy: supervisor`; the reviewer accepts mandated acts and reports acts outside one.
- [ ] The stop ends every activity within five seconds and holds after a restart.
