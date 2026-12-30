# The supervisor acts for the user: plan

- **Status:** in build. Steps 1 to 7 are built, with their screens, and pass their tests; they are not yet used on a real project. Step 8 is open.
- **Purpose:** the supervisor can approve, delegate and carry out what a user otherwise needs a second Claude session outside MARVIN for ("the external session" below). It stays project agnostic. Phone control is out of scope.
- **Decision record:** [ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md). The merge changes are [ADR-0153](../decisions/0153-the-standing-merge-takes-several-targets-and-tests-in-groups.md). Named commands, schedules and the limits of the Mac are [ADR-0152](../decisions/0152-named-commands-the-user-approves-once.md). The investigation tab, the web helper and the daily report are [ADR-0155](../decisions/0155-an-investigation-tab-a-web-helper-and-a-daily-report.md).
- **Builds on:** [ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md), [0128](../decisions/0128-the-user-talks-to-the-supervisor.md), [0133](../decisions/0133-an-approved-queue-the-user-approves-a-list-once.md), [0134](../decisions/0134-a-standing-merge-authorisation-behind-the-gate.md) and [0139](../decisions/0139-supervisor-pull-from-ready-backlog.md).

## Goal

One project can be supervised end to end from inside MARVIN, with no external session: watching, answering, approving, writing and starting work, merging, running the project's own jobs, reporting. The user sets how far it may go, sees every act and can stop it at once.

**Definition of done for the whole plan**

1. Every row of the ability table below is `done`, or the maintainer has struck it out.
2. The supervisor has run one real project beside the external session for a week, and then alone through one complete release.
3. A search of the product for that project's names, paths, branches and commands finds nothing.
4. The emergency stop ends every running supervisor activity within five seconds, in a test and in the app.

## Three rules for every step

1. **Code before model.** What a rule can decide (is a slot free, did the test pass, is the branch merged) is code and costs no tokens. The model is woken for judgement only. In the external setup most of the watching, starting, merging and testing is plain scripts, and it is the part that works best.
2. **General ability in MARVIN, specifics in the project.** MARVIN knows "run the command called `after-merge`". What that command does belongs to the project's own files.
3. **Only the user widens.** No tab, repository file, command output, note or supervisor turn can add a right, a command, a schedule or a target.

## What the external session can do, and where it goes

| Ability | Before this plan | Added by | Stays in the project |
|---|---|---|---|
| Watch tabs, wake only on events | yes, for tabs switched on by hand | step 2 (new tabs automatically) | |
| Notice a silent tab, an unanswered question, finished work nobody queued | idle and scope-met only | step 2 | |
| Answer questions | when a strong ground exists | step 3 | goals and rules |
| Approve plans, finished work, permission cards | no, always the user's click | step 3 | |
| Relay a one-off yes from the user to one tab | no | step 3 (one-time grant) | |
| Write briefs and queue them | proposal, the user clicks each list | step 4 | brief templates, standing text |
| Start tabs within limits | counts open tabs, cap 20 | step 4 (working and open tabs) | limits |
| Hold work until something merged, reserve slots by kind | `after` only | step 4 | kinds |
| Turn follow-ups into backlog and pull them | decided in ADR-0139, not built | step 4 | release names |
| Send messages, never twice | yes, up to 4,000 characters | step 2 (longer) | |
| Choose model and effort per task | narrowing only | step 3 | model policy |
| Check a tab ran the skills its brief names | gate in the tab | step 3 (part of the review) | skill names |
| Judge finished work against its brief and diff | `review_scope` | step 3 | |
| Merge finished branches behind a test | one branch at a time, one target | step 6 | test command |
| Merge in batches, find the branch that broke the test, retry a flaky one once | no | step 6 | how a failed test is named |
| Solve known, mechanical conflicts | no, all go back to the tab | step 6 | the scripts |
| Working line and release line side by side, fixes carried across | one target | step 6 | branch names |
| Run a full test after merging, report red, never revert by itself | no | step 5 | command |
| Nightly, hourly and "after X" jobs | no | step 5 | commands |
| Start, watch and retry pipelines | no | step 5 | commands |
| Rebuild a development site, check it is up | no | step 5 | commands |
| Stop a tab's runaway process, hold new tabs when memory, swap or disk is short | guard command before an opening | step 5 | limits |
| Remember decisions, hand over to the next session | charter and recent log | step 2 (notes) | contents |
| Look something up on the web, send a helper to read | no | step 7 | allowed sources |
| Investigate an unknown failure, write a one-off script | no shell | step 7 (a tab opened for it) | |
| Report in plain words, keep a status page | chat, log | step 7 | page contents |
| Count its own cost | daily cap | yes, kept | |

Left out on purpose: phone control, posting on social media (not supervision), and editing MARVIN's own code.

## Steps

Each step is usable alone, ships switched off, runs in shadow first (it records what it would do) and is switched on per project by the user.

### [1] Close the gaps that would matter once it has rights

Found while preparing this plan. The first two were read in the code; the others are reported and to be confirmed when the step starts.

- [1.1] `main:<path>` counts as strong evidence for any file under the project root, tab worktrees included, because the check is on the spelling (`rust/supervisor/src/policy.rs`, `util.rs` `inside`). A tab could write its own proof. Accept only files tracked on the main checkout's commit, resolved through links.
- [1.2] The merge pass asks whether the checkout is busy, and one session record without an id ends that check as "not busy" (`merge_pass.rs` `checkout_busy`). It must skip the record and go on.
- [1.3] `/api/confirm` takes an answer from any local program that sends the client header. Before a mandate exists, an answer must say who gives it, and code run by a tab must not be able to pass as the user. The opt-in sandbox (ADR-0150) hides the token; decide whether a mandate requires it.
- [1.4] Facts another tab wrote into the memory count as strong. Make them weak unless the user or the supervisor confirmed them.
- [1.5] **Emergency stop.** One stored flag, checked before every act. It ends the wake, the merge test, conflict scripts and named commands, holds the queue and the schedules, and survives a restart. Tabs it started may be stopped too, as a second choice. Today pausing leaves a running merge test alive.

*Check:* one failing test per gap first; the stop is tested with a command that ignores a polite request to end.

### [2] It sees everything and forgets nothing

- [2.1] A default for new tabs (off, watch, answer), set once per project. A tab can be excluded when it is opened.
- [2.2] More reasons to wake, all from code: a tab silent for too long with uncommitted work, a finished branch nobody queued, a merge that failed, a job result. Coalesced, with a limit per source.
- [2.3] Notes the supervisor writes for itself, size-limited and visible to the user. A note is never evidence for a decision.
- [2.4] Goals and messages longer than 4,000 characters; text that is too long is refused, never cut silently.
- [2.5] Limits other than the budget survive a restart.

*Check:* restart in the middle of a day; the next wake knows the open questions, promises and decisions.

### [3] It decides for the user: the mandate

The heart of the plan; the rules are in ADR-0151.

- [3.1] A mandate per project and category: tab questions, plans, permission cards, accepting work, closing merged tabs, additive database changes, model and effort. Each has its own switch, expiry and conditions.
- [3.2] An approval under a mandate is recorded as the supervisor's, with the mandate's id, the reason and the evidence. It is never recorded as the user's.
- [3.3] A list "Decided for you" with real undo where undo exists, and a plain "cannot be undone" where it does not.
- [3.4] One-time grants: the user allows one named act for one tab, once, until a time.
- [3.5] The reviewer (ADR-0059) checks mandate use and reports to the user, never to the supervisor.

*Check:* for every category an allowed act passes, the same act without a mandate becomes a card, and an act on the never list becomes a card with every mandate switched on.

### [4] It writes and starts work

- [4.1] Queue entries under a mandate need no click. Templates and standing text come from files the user approved.
- [4.2] Two limits, working tabs and open tabs, with slots per kind of work. Waiting tabs that resume together must not exceed the working limit.
- [4.3] The backlog pull of ADR-0139, as decided.
- [4.4] Every start has an identity, so a restart, a slow answer or a second request never opens the same task twice.

*Check:* the opener is stopped at every step of a start and continued; the number of tabs is always one.

### [5] It runs the project's jobs

- [5.1] Named commands: the user approves name, full text, folder, time limit and what may start it. The supervisor calls a name and passes no text of its own. A changed text needs a new click.
- [5.2] Starts by time, by event (merged, test failed, release line cut) and by the supervisor. Stored on disk: a restart neither loses nor repeats one.
- [5.3] Results come back as facts (exit code, time, last lines), marked as untrusted text.
- [5.4] Limits for memory, swap, disk and load hold new tabs and jobs; a tab's process above a limit is stopped and reported. MARVIN's own processes are never the target.

*Check:* a cloned repository that brings its own command file runs nothing.

### [6] It merges the way a busy project needs

In this order, because each protects the next:

- [6.1] After a failed test, test the target alone once. If the target itself is red, say so, and blame no branch.
- [6.2] More than one target, each with its own test, limits and expiry; fixes carried from one line to another as an ordinary merge.
- [6.3] Batches: several branches, one test; on failure halve, or use the project's command that names the culprit. One retry for a failure that also passes.
- [6.4] Conflict scripts the user approved, for listed files only, run only in the scratch copy, and the result still has to pass the test.
- [6.5] A priority branch goes alone and first.

Never: pushing, force, reverting a merge by itself, leaving a checkout half merged.

*Check:* a generated repository with good, bad, flaky and conflicting branches ends with exactly the good ones merged, also when the pass is killed at every step.

### [7] What free shell and web access did

- [7.1] An investigation tab: the supervisor opens one ordinary tab for an unknown failure or a one-off script. It has the ordinary gates, its own copy and one question to answer.
- [7.2] Read-only helpers for the web, started by the runtime. They receive the question only, never a tab's conversation, and only the domains the user allows.
- [7.3] A daily report in plain words, and a status page the project can shape.

### [8] Moving over

- [8.1] The project's scripts are sorted: replaced by MARVIN, kept as a named command, or retired. The external session's rules and lessons become goals, notes and templates, and the user reads them once.
- [8.2] **A week side by side.** The built-in supervisor only records what it would do. Each difference from the external session is listed: same, better, worse, wrong.
- [8.3] Category by category to the built-in one. Only one of the two may start tabs or merge at any time, by a lock and not by agreement.
- [8.4] The external session keeps releases until the built-in one has carried one through alone. Then it stops, and its folder is archived.

*Bar for switching a category:* at least 20 decisions, 90 % the same or better, and none that belonged to the user.

## Lessons it must not have to learn again

| What happened outside | How it is prevented here |
|---|---|
| Asking for news every three minutes used most of the budget | rule 1: wakes come from events; a test counts wakes over a quiet hour |
| A slow answer was taken for a failure and sent again: double tabs | step 4.4 |
| Watchers died with a restart and a tab waited for an hour | everything stored, resumed at start (2.2, 5.2) |
| A question waited for nine hours because its alarm rang once | an open item is raised again until it is settled |
| "Finished" was read from an idle tab | finished means the tab's own close, a clean tree and commits (exists) |
| An automatic revert would have hit an innocent merge | never reverts |
| A red target blamed good branches | step 6.1 |
| A failed merge left the checkout half merged | scratch copy only (exists) |
| A message to every tab woke all of them | notices to many tabs go only to those they concern, and count against the budget |
| Nine background jobs filled the memory | step 5.4 and one limit for the whole Mac |
| A clean-up deleted something in use | nothing is deleted that MARVIN did not create |
| A report claimed checks that never ran | the runtime reads what ran; the claim alone counts for nothing |
| Long conversations were re-read on every wake: most of the cost | short packets, notes, session change at a fixed size (exists) |

## Risks

- **It approves what it asked for.** The supervisor steers a tab and then accepts the result. Answer: evidence the tab did not write, a separate reviewer, limits per category.
- **A name hides what a command does.** An approved script can change its content. Answer: the approval shows this, and the script's checksum can be pinned.
- **Good features, poor judgement.** Matching features does not prove equal decisions. Only step 8.2 shows that.
- **Work without end.** More rights means more started work. Answer: the daily cap counts all of it, plus limits on tabs.

## Defaults that can still change

1. **Always the user's:** production, deploys, pushing the main line, release tags, deleting or rewriting stored data, discarding work, money and contracts, passwords and keys, switching off a check, and the supervisor's own rights. A one-time grant is possible for all of them except the last two.
2. **Order:** as numbered. Steps 1 to 4 bring most of the daily relief.
3. **Release branches:** pushing one and opening its merge request needs a one-time grant per release, as today.
