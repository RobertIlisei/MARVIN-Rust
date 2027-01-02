# The supervisor

The supervisor is a MARVIN session that watches the other tabs of one project for you. It answers a tab's questions when the answer is already decided, nudges a tab that stalled inside its approved plan, narrows a tab's posture, and answers ordinary permission cards. Everything else, it brings to you. What it says is never your consent.

The decisions behind it are [ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) and, for acting on your behalf, [ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md).

> **State.** Watching, answering, the conversation, the approved queue and the standing merge work in the app. Mandates, one-time permissions, notes, the default for new tabs, the emergency stop, everything under [several targets and groups](#several-targets-groups-and-conflicts), named commands, investigation tabs, the web helper and the daily report are in the app as well, but have not been used on a real project yet. What is still open is in the [plan](../plans/supervisor-mandate.md).

## Who decides what

Every act the supervisor proposes ends in one of three places.

```mermaid
flowchart TD
    act["The supervisor wants to act"] --> stop{"Paused, stopped or<br/>at the daily cap?"}
    stop -- yes --> nothing["Nothing happens"]
    stop -- no --> level{"Does the tab's<br/>delegation allow it?"}
    level -- no --> card["A card for you"]
    level -- yes --> kind{"What kind of act?"}
    kind -- "Answer, nudge, narrow a posture,<br/>ordinary permission card" --> cat{"Did you switch this<br/>category to autonomous?"}
    cat -- no --> shadow["Recorded as a proposal"]
    cat -- yes --> does["It acts and records it"]
    kind -- "Plan, finished work, closing a merged tab,<br/>opening a tab, additive migration, model" --> man{"Is there a valid<br/>mandate for it?"}
    man -- no --> card
    man -- "in shadow" --> shadow2["Recorded, and a card for you"]
    man -- yes --> does
    kind -- "Anything on the 'never' list" --> card
    card --> click["Your click performs the act as you"]
```

| Alone, once you switched the category on | Under a mandate | Never |
|---|---|---|
| Answer a question when the answer is already written down | Approve a tab's plan | Production, deploys, the main line, release tags |
| Send a nudge inside the approved plan | Accept finished work and close the tab; the branch is kept, not merged | Deleting or rewriting stored data, throwing work away |
| Narrow a tab's posture, cancel a runaway turn | Close a tab whose branch is merged and whose folder is clean | Money, contracts, credentials |
| Answer an ordinary permission card | Open tabs and approve queue entries, with no wider settings than the latest tab that MARVIN knows you began | Switching a check off |
| | Answer cards for plain file changes, `git add` and `git commit` | Its own rights, budget and limits |
| | Allow a new migration script that only adds; running it stays yours | |
| | Change a tab's model and effort | |

**A mandate** is a category you allow in one project, under conditions, until a date: at most 90 days and 200 acts a day. It starts in shadow. You approve it with a click on a card that shows exactly what it allows; text is never enough. It is kept in MARVIN's data folder, never in the repository. An act under a mandate is recorded as the supervisor's, with the mandate, the reason and the evidence, and never as yours.

A tab the supervisor answers for under a mandate does not ask you itself, also not with a question it ends its turn with. What the supervisor may not decide it brings into your conversation with it, with the card to click. MARVIN notifies you about such a tab directly, and counts it under **Needs you**, only when the supervisor is off, stopped, paused or has not dealt with it for five minutes. Until then its row says **With the supervisor**. A card the supervisor is never given, because only you may allow it, asks you at once. So does a question or a plan whose answer had to wait and no longer holds when it could be sent.

A new tab whose first message can no longer be sent, because you withdrew the mandate, paused or stopped the supervisor, is taken back if nobody has used it. A queue entry waits in the queue again; for any other tab you get a card with the reason. If there is any sign of work in the tab (a message, a commit, a new or changed file, also one that git ignores), it stays, and the card opens another one.

A mandate allows what its card said when you clicked it. An update that lets a mandate cover more changes none that you already gave: the page **Rights** says what each one covers, and you give it again to add the rest.

The mandate for new tabs has one more box, **Opens tasks in its own words**, off unless you tick it. Without it a brief becomes a card when it names an act that is yours, or when it is in another language and its tab does not ask. With it neither does. Every brief still needs a reason of yours: a message, the charter, a text you approved or an item you marked ready. It can be misled by what a tab or a file says: it asks you when it passes on such words about pushing, paying or deleting, and it cannot notice an order it has put into its own words. When it has read more in one conversation than MARVIN keeps (32 MB without pictures), it asks about such words even when they may be its own. Tabs in `auto` and `full` run most things without asking.

**A one-time permission** allows one exact act, in one tab, once, for at most 24 hours. It can cover most of the "never" column, but not switching off a check or changing the supervisor's own rights.

**The emergency stop** ends the supervisor's wake, the merge pass and its test, and holds the queue. It survives a restart.

The routes for these are in the [API reference](../reference/api.md#supervisor).

## Where things live

| What | Where |
|---|---|
| The conversation with the supervisor | The workspace's centre — the wide area that shows "No file open" otherwise |
| Its state: idle, waking, paused, at the cap, failed | The **Brain** at the top of the right column, which describes the supervisor while the workspace is open ("SUPERVISOR" over the state, then what it watches and follows). Close the workspace and the Brain describes your selected tab again. |
| Which tabs it watches, and how far it may go on each | The right column's **Work** (the default). Each tab row in the Sessions pane keeps its delegation glyph too. |
| What it decided for you, with the reason, the exact act and undo | The right column's **Today**; every line of its log is behind **Log** there |
| What it may do: mandates, permissions for one act, the four switches, the level of new tabs | The right column's **Rights** |
| Charter, daily cap and spend, model, personality, Disable | The right column's **Settings** |
| **What needs you** | The Sessions pane's *Needs you*, as before — the one inbox. The workspace header's "N for you" takes you there (⌥⌘J). A card a reply raised also shows under that reply; settling either settles both. |
| Stop everything, Pause, Resume | The workspace header, and the one-line **Supervisor** status at the top of the Sessions pane. ⌃⌥⌘. stops everything and ⌃⌥⌘P pauses, from anywhere. While everything is stopped, a panel under the header says what was stopped and has **Release…**. *Kill This Wake* (⌃⌥⌘K) is in the header's ⋯ menu. |
| Set up | The rail button or the pane's *Set Up…* line, while it is off: the workspace opens on the set-up form. It has no default button — Return does nothing there. |

Opening the workspace selects the Sessions pane, so *Needs you* is beside you. Choosing a file in Files or Search, selecting a tab in the Sessions pane, or a card's ⋯ › *Open tab* closes it; a file you open from inside it (a ground's `file:line`) opens under it, with a **Show** link. Disabling the supervisor closes it.

## Starting it

The supervisor ships **off**. You start it per project, and it starts in **shadow**. Use the set-up form in the workspace, or a terminal:

```bash
TOKEN=$(cat ~/.marvin/supervisor/token)
curl -s -X POST 127.0.0.1:3030/api/supervisor \
  -H "x-marvin-client: 1" -H "x-marvin-supervisor-token: $TOKEN" -H "content-type: application/json" \
  -d '{"projectId":"<id>","action":"start","charter":"What I want from this project…","capUsd":10,
       "delegations":[{"sessionId":"<tab>","level":"answer-questions"}]}'
```

- The **charter** is your stated goals. It is the strongest ground the supervisor can cite.
- The **cap** is a daily spend limit. It counts the supervisor's own turns *and* the tab turns it starts. At the cap it pauses and asks you.
- **Its acts are counted**: 5 in one wake, 6 of one kind on a tab and 20 in the project in ten minutes. You can set these three numbers (`{"action":"limits","perTabRate":12}`). When one held something back, the supervisor wakes once when it is over. What you ask it for in the conversation is not held back by the ten minutes.
- **Pause** stops it waking. **Kill** also aborts the wake in flight. Both work at any time.

## Delegation, per tab

You decide how much each tab is the supervisor's business:

| Level | What it may do |
|---|---|
| `off` | Nothing. The tab is not watched. |
| `observe` | Read, summarise, and escalate with a recommendation. It never acts on the tab. |
| `answer-questions` | Also: answer grounded questions, send nudges inside the approved plan, cancel a runaway turn it or a machine started, narrow the posture. |
| `answer-confirms` | Also: allow or deny the gated strategy's ordinary Edit / Write / shell card. |

Delegation lives in MARVIN's data directory, never in your repository's `.marvin/`. A repository you clone cannot grant its own supervisor anything.

## Shadow first, then autonomy, per category

In shadow, every call the supervisor makes is checked and recorded as a **proposal**, and nothing happens: the tab keeps waiting for you. When you answer, MARVIN pairs your answer with its proposal. `GET /api/supervisor/stats` reports how often it agreed with you, per category.

You switch a category to autonomous yourself, one at a time: `questions`, `nudges`, `posture`, `confirms`. MARVIN suggests a bar (20 proposals, 90 % agreement, no human-only act ever proposed as an act) and enforces none of it. Nothing graduates automatically.

## Its personality

The supervisor speaks in one of the tabs' three voices, **Ultron**, **MARVIN** or **Neutral**, picked under **Settings › Personality**. It starts with Ultron. The voice is a style layer only: its rules, its authority and every refusal are the same in all three, and a test holds the prompt to that.

- The voice is for its conversation with you and its reports. What it sends into a tab, its answers to a tab's questions and the recommendation on a card stay plain and instructional.
- In no voice may it pressure you, flatter you toward a click, or word a card to steer your decision.
- A change takes effect from its next wake. The current session ends and the next wake starts a fresh one in the new voice; your conversation, the charter and its recent ledger are re-read as on any new session. A wake already running finishes in the old voice.
- It is your setting (`POST /api/supervisor {"action":"personality","personality":"marvin"}` with the token), ledgered like the others. The supervisor has no verb that changes it.

## Grounds

Every act cites what it rests on: a quote from your charter, a line of the tab's first message (your brief), a plan step, an ADR, a memory fact, or `file:line`. Citations must resolve. Only grounds the tab did not write itself are **strong**, and an act needs one. Otherwise it escalates.

## The approved queue

You can approve a list of briefs once. The runtime then opens each in a fresh
worktree, in order, as slots free. You are not asked again per tab.

- The supervisor can propose entries. Only your click on the card approves them,
  all or some.
- The cap is yours (default 1) and counts every open tab in the project. The
  queue never closes a tab to make room.
- An entry can wait for another one to be merged, and expires after 7 days
  unopened.
- An optional guard command runs before each open. A non-zero exit holds the
  queue. It is set on a card that shows the command in full.

A brief can use a template: a committed file of your project that you approved.
The supervisor's text takes the place of `{{task}}`. Name the skills in one
line of their own, each in backticks, so that the tab's own check reads them:

```
{{task}}

Skills: `test-driven-development`, `pr-review`

## Done when

- The new test and the whole suite pass.
- The change is committed on this branch.
```

Decision: [ADR-0133](../decisions/0133-an-approved-queue-the-user-approves-a-list-once.md).

## Standing merge

You can authorise one local target branch. Finished tab branches then merge into
it, each only after your gate command exits 0 in a scratch worktree.

- Set on a card that shows the target, the gate command, holds and expiry. It
  lasts at most 14 days and you can **Revoke** it at any time.
- The gate runs in the merged copy, so it runs the tests and scripts of the branch
  as you. The branch may have changed them.
- It counts only while the card you approved, the ledger and the file agree. If
  not, nothing merges and a card tells you why; approve it again to go on. The
  queue's guard command works the same way.
- Only tabs that closed scope-met with a clean tree qualify. A conflict goes
  back to the tab.
- Holds keep matching paths out until a time window. They are asked again right
  before the branch moves, also when the test took hours.
- It never pushes, tags, opens a merge request or starts CI.
- The supervisor can only hold or release a branch.
- A branch is called bad only when the target passes without it and the branch
  fails alone, twice. Its tab is told once. The branch is tested again after a new
  commit, when the test changes, or when you choose **Try Again**.
- When the target fails its own test without any branch, the record says so and
  no tab is told. Each branch still gets one test, because the repair is a branch too.
- A branch that fails once and then passes is merged, and the ledger names the
  test as unsteady.

### Several targets, groups and conflicts

Each of these is part of the card you approve. Without it, the merge works as
described above.

- **More targets.** Each has its own card, test, time limit and expiry, and you
  can end one without the others. A tab's branch goes to the branch it was cut
  from. With several targets, a branch that none of them claims is left to you.
- **From one line to another.** A target can take the commits of other branches,
  for example the fixes on a release. That is an ordinary merge commit, tested
  like a tab's branch.
- **Groups.** Up to 20 branches share one test. When a group fails, it is halved
  until one branch is left. A command of your project can name the branch
  instead; that branch is then tested alone.
- **Conflict scripts.** You approve a committed script of the project and the files
  it may settle. It runs only when every conflicting file is on its list, in the
  scratch copy, without network, git or MARVIN's data. A changed text is not run.
  A script that changes any other file is stopped until you approve it again.
- **Priority.** A branch you mark goes first and alone.

Decisions: [ADR-0134](../decisions/0134-a-standing-merge-authorisation-behind-the-gate.md),
[ADR-0153](../decisions/0153-the-standing-merge-takes-several-targets-and-tests-in-groups.md).

## What is always yours

The supervisor brings these to you at any delegation level and in any posture. There are three exceptions, and each is something you approved beforehand: the queue, the standing merge, and a [mandate](#who-decides-what) for the parts of 3, 5, 6 and 7 that a mandate can cover.

1. **Integration and money:** merging, merge-all, Prepare MR, pushing, opening or merging a request, starting CI.
2. **Containment:** the shared-checkout HEAD-moving confirm, a tab reaching into the main checkout, lane confirms.
3. **Discarding work:** rejecting changes, dropping a worktree that holds work, closing a tab.
4. **Boundary paths:** auth, credentials, CI configuration, `.env`, sudoers, migrations. A mandate can cover writing a migration script that only adds.
5. **Widening a posture:** gated → auto → full, Ask or Plan → Agent, a pricier model, more effort.
6. **Scope:** approving a plan, or changing a tab's DoD or scope.
7. **Topology:** opening a tab.

Questions are screened by a keyword heuristic for these acts. It is labelled a heuristic because wording evades it. The line that holds regardless is the **touched turn**: once the supervisor has sent a message into a turn or answered something in it, every act on this list in that turn raises a confirm only you can answer, in `full` too.

## The inbox

Everything the supervisor may not do lands in the escalation inbox, `GET /api/supervisor/inbox`. An item shows:

- the **raw act**: the tool, its full input, a digest, and a one-line summary MARVIN builds from them, never from the supervisor's prose;
- the supervisor's **recommendation**, beside the act and never in place of it;
- its grounds, and why it is here;
- for a merge, a `git merge-tree` preview: clean, behind, or the files that would conflict;
- for a merge, Merge all, Prepare MR, a drop or a close, the commits it is about. If a
  branch or its target moves before you click, nothing is done, you are told what changed,
  and the card shows how it stands now;
- the actions you can take, with their labels.

Your click on the act is the consent. `POST /api/supervisor/inbox {id, actionId}` performs the act **as you**: an answer is recorded as yours, a confirm is yours, a merge is local and unpushed. An item resolves itself when you answer its question or confirm in the tab. A finished tab left idle gets one item offering to close it and keep its branch. That is reversible, so it is a single click.

**A new tab.** Without a mandate or an approved queue, the supervisor proposes a new tab only when you asked for one. You write to it with `POST /api/supervisor/message`; it can cite that message, and only that, as the request. The item shows the first message, the base it would be cut from, and the posture, marking what is wider than your latest tab. On your click the tab opens in a fresh worktree, never the shared checkout, and with no fallback if the worktree cannot be made. You may edit the message and narrow the posture first; you cannot widen it there. The first turn is recorded as the supervisor's and is touched. One request opens one tab.

## Talking to the supervisor

The workspace's centre is a conversation with the supervisor. Ask it how a tab is doing, why it escalated something, or for a tab to be opened. Return sends; ⇧Return starts a new line. It answers in text, and a message you send while it is working waits for the next wake: nothing you type is dropped, and a paused supervisor answers once you resume.

**Consent is a click.** Nothing you type in this tab is consent. "Yes, merge it", "approve", "I consent": none of them performs anything or settles any card. When your request needs an act the supervisor may not perform on its own, its reply carries a card, and your click on the act named on that card is the consent. The card shows the raw act first. A merge shows its preview, and an act that leaves this Mac or destroys work shows its consent chip only after you have opened the full act. There is no "Approve all", no chip is a default button, and Return in the composer only ever sends your message; it never reaches a chip.

**The chat card is the inbox item.** It is not a copy. The same item is in *Needs you* in the Sessions pane, and settling it in either place settles both: the card collapses to one line ("Done — you merged …", or that it was settled elsewhere), and a second click is refused. A card that sends a message into a tab can be edited first, and what arrives is still the supervisor's message, marked as edited by you. A tab at `observe` gets a card instead of a refusal, and the card names the level. A tab you set to `off` gets nothing; the reply says so.

**Images and files.** Paste a screenshot (⌘V), drop an image or a file on the composer, type `@` or click the paperclip to pick a project file. Images appear as chips, are scaled to 1568 px on their long edge and sent as images the supervisor can see: up to four per message, PNG or JPEG. They are stored under MARVIN's data directory (never your repository) while one of the last 100 messages shows them. Before sending, MARVIN reads any text in the images on your Mac and refuses the message if it looks like a key or token. Other files go as their project path, which the supervisor can read only if it is inside the project. The supervisor's replies render as Markdown, with code blocks you can copy and **Copy Message** on right-click.

**Follow.** Ask for a tab to be opened "and merged when it's done", and the new-tab card opens it at the posture and delegation you confirm, then **follows** it. While it follows, the supervisor reports in the chat when the tab hits its scope-met handoff, with links to the tab and the card, and for a merge, raises the merge card when the tab is ready. Nothing merges before your click. A chip above the composer lists each open follow with **Stop Following**. At most five run at once, and a follow ends when its merge is settled or dismissed, its tab closes, or you stop it.

**What ended or failed.** When a named command it started is over, a merge fails or a chain of a tab's turns reaches its limit, the supervisor tells you in the conversation. A row of commands that stops at its limit raises a card.

**What is never consent:**

- anything you type, in this tab or any other;
- an image you attach. An image, even a picture of "approve", is input like your words, and the supervisor cannot cite it as grounds for anything ([ADR-0129](../decisions/0129-images-in-the-supervisor-conversation.md));
- anything the supervisor writes, including a message it sends into a tab: a tab reads it as the supervisor's, never as yours;
- a recommendation on a card;
- a link in a reply. A reply's own text carries no links: a URL in it is inert text, and only the links the server resolved (a tab, a log line, a card) are clickable.

Everything the conversation starts counts against the same daily cap. At the cap the supervisor pauses, and the budget card with **Raise Cap…** appears at the bottom of the conversation.

## The ledger and the audit

Every proposal, act, refusal, drop, escalation and your own inbox acts are in an append-only ledger under `~/.marvin/supervisor/<projectId>/`. Read it with `GET /api/supervisor/ledger`.

The session auditor can review the supervisor: `POST /api/audit {"target":"supervisor","projectId":…}`. It reads the ledger window and the transcripts of the tabs the supervisor acted on, and looks for four things: grounds that do not support an act (`ungrounded`), acts at the edge of the list above or with no wake behind them (`overreach`), repeated nudges or answers (`loop`), and a tab that took a supervisor message as your approval (`consent`). The report is for you. The supervisor never sees it.

## The token, and what it does not protect against

The supervisor's routes need a per-boot token, written to `~/.marvin/supervisor/token` (mode 0600). It is never put in a turn's environment, and the gate refuses a tab's tool call that names one of MARVIN's routes or the supervisor's data directory.

What that does **not** stop, stated plainly:

- **Code a tab executes.** A test script or build step runs as you, and can do anything you can, including reading that token. Only OS-level isolation would stop it, and MARVIN does not add any.
- **A model hiding what it names.** The gate matches what a tool call names. A path or URL built at run time can slip past it.

What the token and the ledger give you instead is **detection**: an act with no matching supervisor wake in the ledger is exactly what the audit's `overreach` class looks for.
