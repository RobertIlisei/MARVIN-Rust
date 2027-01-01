# Practice: the rules the assistant works by

Practice is the tab in the left pane with the moon icon. It holds the rules for
how the assistant works in a project, and it helps you find new ones.

- **Rules.** Work with MARVIN's rules, with your own, or without any.
- **Findings.** When the same thing goes wrong in three sessions, it appears
  here with a rule against it. This nightly look back is **off until you turn it
  on**.

Nothing changes how the assistant works without a click from you, and no model
reads your sessions.

> Design and evidence: [ADR-0105](../decisions/0105-practice-loop.md) (the
> nightly loop), [ADR-0156](../decisions/0156-a-practice-is-applied-by-the-user.md)
> (where a rule works, your own rules),
> [ADR-0158](../decisions/0158-the-working-rules-are-the-users.md) (the choice of rules).

---

## Choose your rules

At the first project of a new installation MARVIN asks how the assistant should
work. You can change the answer at any time: **Rules** tab, first row, *Change…*

| Choice | What it means |
|---|---|
| **MARVIN's rules** | The way of working MARVIN comes with: ask the code graph first, plan larger work, review before a commit, say when it is done. |
| **Your own** | Start from MARVIN's rules or from none, then change, switch off and add. Only here can rules be changed. |
| **No rules** | The assistant works as it likes. |

Before a switch you see how many rules go on and off. Nothing is lost: your own
rules and your changes are set aside and come back with *Your own*. Stops and
reminders change at once; what the assistant is told changes with the next
session.

**MARVIN's protection is not in the list and is on in every choice.** It asks
before risky commands, guards secrets, keeps each tab in its own folder, and
leaves merging and pushing to you. The code graph is part of MARVIN too: it is
built, refreshed and searched in every choice. Only the rules that insist on it
can go off.

Two rules have consequences elsewhere:

- Without **"changes are reviewed before a commit"** nothing reviews a commit that
  changes sign-in, credentials, CI or migrations. MARVIN asks you to confirm
  this, and also when you let the rule stop only twice. Work that was committed
  without the review it needed is never merged or approved by the supervisor; it
  comes to you.
- Without **"work ends with a line that says what is finished"** nobody knows
  whether a tab is done. The supervisor does not merge or close it, no backlog
  item is resolved, and the tab only shows that the turn ended.

Only you can change the rules, in the app. A tab, the supervisor and other
programs are refused.

---

## A stop holds, advice does not

| What happens | What it is worth |
|---|---|
| **Stop it** | MARVIN refuses the step until the rule is met. The assistant cannot ignore this. Recommended for everything that can be checked. |
| **Remind at the moment** | MARVIN says it when it matters. The assistant can ignore it. |
| **Tell the assistant** | Advice at the start of a session. The assistant can ignore it. |
| **Write it into the project's file** | Advice as one line in `AGENTS.md` or `CLAUDE.md`, for team mates and other tools too. |

A stop has a brake, which you see and can choose:

- **Always stop.** It gives way only when the rule is met. This is offered only
  where MARVIN can see that it was met, for example that a skill ran. Without
  that, a turn could hang for ever. Eight of MARVIN's rules work this way from
  the start.
- **Stop twice, then let it pass and record it.** The third call of the turn goes
  through and is counted.

A rule that always stops still never locks a turn up. When it cannot be met, the
step goes through, the rule counts it as let through, and the assistant is told
to say so: the project has no code graph or it did not start, there is no second
model to ask, or a skill is not installed. The assistant can also always stop
and tell you what is missing. If it insists that the work is done while a rule
refuses that, the turn ends after eight refusals in a row, and MARVIN does not
count the work as done.

Each rule shows how often it acted, since when, and how often it let something
through. Advice and a few reminders have no moment that MARVIN could count, and
say so.

The line in the project's file is shown as a change first and written by your
click, into a marked section that MARVIN can find again. Use *Take It Out* to
remove it. MARVIN never reads rules from the repository, so a line in a project
that you cloned stops nothing.

---

## Write your own rule

**More actions ▸ New Rule…** The form asks:

| Field | Example |
|---|---|
| What the assistant is told | "Never edit generated files; change the template instead" |
| When | a file is edited (`src/generated/**`), a command is run (`git push`), a commit is made (`db/migrations/**`), a tool is used (`WebFetch`), or no single moment |
| Only until a skill has run | `pr-review` |
| What happens | stop, remind, advice, or a line in the project's file |
| Where | this project or every project |

What cannot be checked, such as "write friendly comments", can only be advice.
MARVIN can check that a skill ran, not that another command did: "run the linter
before a commit" can stop a commit twice as a reminder, but MARVIN cannot tell
that the linter ran.

**Try it first.** *Try It on the Last 30 Days* reads this project's sessions on
your Mac and says how often the rule would have acted, with up to five examples.
It writes nothing and stops when you close the sheet. For commits it is an
estimate, because a session does not always name the files.

---

## What MARVIN's rules are

Each rule offers only the levels at which it does something. *Remind* is
offered when MARVIN can say it before the step, so not for the rules about the end
of a turn. *Tell the assistant* is offered when the text a session starts with has
words about the rule: they stay, and nothing is checked. The last two reminders in
the list can only remind.
When a rule does not have a level that you chose earlier, its row says what holds
now. The last six cannot be checked, so they are advice.

Eight stops never give way as they are built. For these you can choose *Stop
Twice, Then Let It Pass* (for "Ask it again after many new files": *Stop Once*); the table says in brackets what that means for each.

| Rule | Built as | Gives way after |
|---|---|---|
| Ask the code graph before reading files | stop | never (2 refusals in a turn) |
| Ask it again after many new files | stop | never (1 refusal, until the graph is asked) |
| Read the places the graph named, not whole files | reminder | |
| Ask what else a change reaches before a commit that needs a review | stop | never (2 refusals in a turn) |
| Ask a second model before editing sensitive files | stop | never (2 refusals in a turn) |
| Answer the second model's "no" before going on | stop | 1 refusal in a turn |
| Review before a commit | stop | never (2 refusals in a turn, on sensitive files too) |
| Bring the checklist up to date before the next commit | stop | never (2 refusals in a turn) |
| Work off approved steps without a stop | stop | 1 refusal in a turn |
| Say what is finished | stop | 1 refusal in a turn |
| Run the skills you named before closing | stop | never (2 refusals in a session) |
| Run the skills you marked as first before the first change | stop | never (2 refusals in a session) |
| Park work found on the way, check claimed items | stop | 2 refusals in a turn |
| Start when your message holds the plan | stop | 1 refusal in a turn |
| Put a closing question on a card | reminder | |
| Do not run a failed command again unchanged | reminder | |
| Plan larger work and define "done" | advice | |
| Write down decisions that are hard to undo | advice | |
| Use skills at fixed moments | advice | |
| Write the smallest change that does the job | advice | |
| Answer briefly, result first | advice | |
| Point out what a project still lacks | advice | |

**Review before a commit, and merges.** When a tab takes your project's line in
with `git merge --no-commit` and then commits, the rule counts what the tab
changed itself and the conflicts it resolved. Files that are taken exactly as
they are on the line were reviewed where they were written. This holds for the
local branch the tab was cut from, not for another tab's branch or one that was
only fetched. When MARVIN cannot tell the two parts apart, all of it counts, and
the refusal says why. The commit should be a command of its own: with tests or
other steps in the same command everything counts. A shell command of a tab that
would move or delete that branch itself asks you first, in every permission mode
([ADR-0104](../decisions/0104-ship-review-gate.md)).

With `"strict": true` in the project's `.marvin/skills.json` the two rules about
named skills never give way, whatever you choose here.

---

## How a finding comes about

```mermaid
flowchart LR
  A["Sessions on disk"] --> B["Extractors<br/>plain code, no model"]
  B --> C["Findings<br/>per project"]
  C --> D["Score"]
  D --> E["Proposed"]
  E -->|"you approve"| F["Rule enforced"]
  F --> G{"Next sessions"}
  G -->|"it held"| H["Confirmed"]
  G -->|"it kept happening"| R["Regressed"]
```

1. **Extractors** are deterministic functions over a transcript. Each one
   recognises one shape of failure — or its opposite, the same act done
   right — and emits an *occurrence* with a cost.
2. **Findings** collect occurrences per project, counted by **distinct
   session**. Thirty hits of the same wall in one session is one lesson.
3. **Score** is a small linear model over recurrence, cost, rate, reliability
   and actionability, minus decay. Three sessions, a score of 0.6 and an
   evidence share of 0.5 (recurrence, cost and rate on their own) make a
   finding **proposed**. One that falls below that, or that was not seen in the
   last 50 sessions read, leaves the list by itself. It returns when it is seen
   again.
4. **You decide.** Make it a rule and pick where it works, say that you solved it
   another way, or dismiss it until it is seen in twice as many sessions.
5. **Verification** runs on the next sessions. It is `regressed` when at least two
   sessions after your decision show it again, at half the old rate or more, and
   in at least 2 % of the sessions in which it could have happened. Five sessions
   below that are `confirmed`. The old rate is saved when you decide, so it
   survives the session window. The row shows the ratio behind either verdict, for
   example "Since the rule: 1 of 12 sessions. Before: 9 of 38 sessions".

---

## What it looks for

Where a failure has a paired success, its finding carries a **rate**: how
often the act went wrong out of all the times it was attempted. Five skipped
turns out of two hundred is not five out of six.

| finding | what happened | paired success |
|---|---|---|
| `ship.unreviewed` | a commit that takes files of CI, credentials, sudo, shell scripts or migrations, with no review skill run this session. The files are the ones that `git add` named, or the ones edited since the last commit when a command takes everything | `ship.reviewed` |
| `graph.first.skipped` | five or more source files read before the first graph query | `graph.first.followed` |
| `turn.stalled` | a turn ended with no question and no handoff, and you typed a bare "continue" | `turn.continued` |
| `scope.met.missing` | a turn that edited files ended without the scope-met handoff. A handoff in a turn that MARVIN started itself, for example when a job was done, counts as given | `scope.met.present` |
| `skill.bypassed:<name>` | a skill's files were read by hand instead of invoking the skill. A search below its folder, a skill that could not start and an example name in a path do not count | `skill.invoked` |
| `review.ignored` | a review skill reported findings and nothing was edited afterwards | — |
| `plan.stale` | three or more edits under a plan whose checklist was never updated | `plan.kept` |
| `plan.horizontal` | a plan of three or more milestones stacked by layer — each step lives in one *area* of the project and none crosses two — so nothing runs end to end until the last one lands. Areas are discovered from the project's own graph (its directories and file names), never assumed. Shown only when, over at least 20 sessions of each kind, such plans ended worse by more than chance | `plan.vertical` |
| `command.retried` | the same failing command re-run unchanged | `command.adapted` |
| `skill.named.unused:<name>` | a skill that a task named never ran | `skill.invoked:<name>` |
| `user.correction:<words>` | you typed the same short instruction in three sessions, such as "use pnpm, not npm" | — |
| `hook.deny.repeated:<gate>` | one of MARVIN's gates refused the same thing again in the same turn | — |
| `cache.recreated` | after a break of an hour or more a turn loaded a very large conversation again (report only) | — |
| `error.repeated` | the same error ended two or more turns (report only). A restart of MARVIN is no error | — |
| `turn.overbudget` | a single turn cost more than the threshold (report only) | — |

**Your corrections.** Only what you typed counts, never a message of a machine or
the supervisor, a pasted block or a long message. The words are found by fixed
English shapes: a sentence of 3 to 16 words that starts with *never*, *always*,
*don't*, *do not* or *avoid*, or that says to use one thing *not*, *instead of* or
*rather than* another. Corrections in other languages or in other words are
missed. Write those as a rule yourself.

**Report-only** kinds cannot become a rule. Each one says what you can do about
it. The two that only MARVIN's developers can act on are folded away under *About
MARVIN itself*.

A finding about a rule that is off in the project is not shown.

Subagent calls are never counted. A scout that opens twenty files is doing
its job.

---

## The Practice tab

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../assets/practice-working-dark.png">
    <img src="../assets/practice-working-light.png" alt="Practice pane, Done right tab: five things done right, with how many sessions and when last" width="380">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../assets/practice-rules-dark.png">
    <img src="../assets/practice-rules-light.png" alt="Practice pane, Rules tab: your own rules and MARVIN's, each with what it does and how often it acted" width="380">
  </picture>
</p>


**Header.** *Run Now* reads every session that changed since the last run. The
menu has *New Rule*, *Working Rules* (the choice above), *Backtest*, which reads
everything again, and *Fit Weights* (see below). The schedule is at the end of
the list.

**Findings.** What went wrong, most valuable first, each as a sentence, with how
often and when it was last seen. "4 of 7 times it could be judged" counts the
times it went wrong and the times the same act went right; a percentage follows
from twenty on. The internal name is in the detail. The findings stand in groups:

- **Needs a decision** waits for you. The number on the tab counts only these.
- **Good to know** has facts that no rule can change, and findings that one of
  MARVIN's rules already takes care of. Those say *Covered by the rule …* and
  offer nothing to accept.
- **Below the proposal bar**, **Decided** and **About MARVIN itself** need
  nothing from you.

| state | meaning |
|---|---|
| `observed` | seen, under the threshold, or not seen for 50 sessions |
| `proposed` | earned a rule; waiting on you |
| `active` | rule accepted, verification running |
| `fixed` | solved another way; verification running |
| `regressed` | it kept happening after the rule or the fix |
| `confirmed` | five sessions since, and it stayed away |
| `dismissed` | silenced, with your reason |
| `report` | report-only kind past the threshold |

What you can do with a finding:

- **Make it a rule.** The places it can work at are listed, the recommended one
  first, for this project or for every project.
- **Try It First** — what the rule would have done in the last 30 days.
- **Draft the Message** — asks a read-only model to write the rule's wording from
  the finding's totals and the head of your CLAUDE.md. One small call. You edit
  it, then accept or discard it. It never sees a session.
- **Solved Another Way** — you changed a script, a setting or a habit. Say what.
  It is verified exactly like a rule.
- **Dismiss** — with a reason. It comes back if the count doubles.
- **Undo** — on everything you dismissed or marked as solved, for as long as it is
  in the list. The finding goes back to where it stood. A rule that was switched
  off by the dismissal stays off, and MARVIN says so; switch it on under *Rules*.
- **Make It Firmer** — on a rule that did not hold: advice becomes a reminder, a
  reminder becomes a stop, and the check starts again.
  A rule about something MARVIN cannot see in a call stays advice, and one that
  MARVIN cannot see being met only reminds. Both say so.

**Done right.** The paired successes: what MARVIN keeps doing right in this
project. They are the denominators for every rate, and the evidence a rule
held.

**Rules.** The choice for this project, your rules, and MARVIN's rules. When the
same rule is confirmed in two or more projects, MARVIN offers to use it
everywhere.

**Runs.** The log: when, who started it, how many sessions were read, what is new.

**A missed night costs nothing.** When the Mac sleeps or MARVIN is closed at that
hour, the run is not made up. The next one, at night or by *Run Now*, reads every
session that changed since the last run.

---

## Fit weights

The score's five weights start as hand-set defaults. *Fit Weights* searches
for the weights that best rank findings by what later happened to them:
confirmed or fixed counts as right, regressed as half right, dismissed as
wrong. With fewer than eight findings that have an outcome, it ranks by
measured cost share instead and says so. The sheet shows current and proposed
side by side; nothing changes until you click Apply, and the group
**Schedule** shows afterwards where the weights come from.

---

## Ageing and clearing

Findings are counted over a **window** — 45 days by default, set in the
group **Schedule** at the end of the list. A session older than that leaves every count at the end of the
next run: the session total, the rate, the decay, and the count since
a rule. Its watermark stays, so it is never read again. Widen the window and
run **Backtest** to bring old sessions back.

**Reset Findings…** (also in **Schedule**) deletes every finding of the project with its counts,
what you dismissed and why, what you marked as solved, and the list of runs. It
cannot be undone. Your rules stay. The next run reads every session inside the
window again, and what you had dismissed can come back; a fingerprint that already has a rule attaches to that
rule's verification instead of being proposed a second time. Use it after a
batch of MARVIN fixes when the old rows are noise, or when the extractors
changed under you.

## Where the data lives

Practice is about how the assistant works, not about your project, so nothing is
written into the project directory, except a line that you add to `AGENTS.md` or
`CLAUDE.md` yourself.

```
~/.marvin/practice/config.json            schedule, weights, thresholds
~/.marvin/practice/rules.json             your rules, and changes for every project
~/.marvin/practice/sets.json              the choice of rules for each project, and your changes to MARVIN's
~/.marvin/practice/counts.json            how often MARVIN's rules acted
~/.marvin/practice/<project>/ledger.json  findings, run log, watermarks
```

A damaged rules file never costs you your rules without a word: MARVIN keeps the
file beside the new one, and the pane says so until you remove it.

There is no export, no import, and no rule comes from a repository.

The API behind the pane is under `/api/practice` (see the
[HTTP API reference](../reference/api.md)).

---

## Starting on a project MARVIN has never seen

Nothing about the project needs calibrating: the extractors measure MARVIN's
behaviour, not your code, and the same shapes count in every project. What is
different is how much evidence exists.

- **From the first turn:** the rules you chose for new projects, any rule you use
  in every project, and the score weights (shared across your projects).
- **Until three sessions exist:** no finding can propose. The Findings tab
  shows a calibration card with a sessions counter so you can see how far off
  the first proposal is.
- **Proven elsewhere:** rules confirmed in your other projects that this one
  has no rule for are listed as starters. *Adopt* copies one here, scoped to
  this project, with its own verification clock — proven there, verified
  here. Adoption is your click, never automatic.

So a new project inherits what held, waits for its own evidence before
proposing anything new, and never inherits a rule that was only ever a
proposal.

---

## A first session with it

1. Write one rule you have repeated to the assistant more than once, and try it on
   the last 30 days.
2. Click **Backtest** in a project you have used for a while and read the
   findings. Make one a rule, or say how you solved it, or dismiss it with a
   reason.
3. Turn **Run nightly** on. Come back in a week. Rules that held say `confirmed`;
   anything that did not says `regressed`, with *Make It Firmer* next to it.
4. Once a few outcomes exist, try **Fit Weights**.

---

## What Practice will not do

- It will not change a rule or how the assistant works on its own.
- It will not read a session with a model. The nightly pass is code; the
  only model call is *Draft the Message*, which you start and which sees
  totals.
- It will not run one model to supervise another. Rules come from counted
  evidence and your approval.
