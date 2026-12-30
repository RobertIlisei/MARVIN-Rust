# The supervisor's screens

How the app shows what the engine can do since ADR-0151 to ADR-0155: rights the
user gives once, an emergency stop, what was decided for the user, and the
settings around them. The rules of the look are in
[`pane-standard.md`](./pane-standard.md); this page says what goes where, and
with which words.

## Who uses it, and when

| Moment | Question | Where the answer is |
|---|---|---|
| Start of the day | What happened, and what waits for me? | **Needs you** (Sessions pane), then **Today** |
| A card arrives | What exactly do I allow? | the card in **Needs you**; its raw act is on it |
| Something went wrong | How do I stop it, all of it, now? | **Stop Everything**, always in the workspace header and on the Sessions pane line |
| Later the same day | Why did it do that, and can I take it back? | **Today**, *Decided for you* |
| Set up once, change rarely | What may it do? What are its limits? | **Rights** and **Settings** |

## The map

The centre of the workspace stays the conversation (or the set-up form). The
right column has four parts, in the order of use:

| Part | Seen at once | One click away |
|---|---|---|
| **Today** | *Decided for you*, newest first | Report (status page, reports, their time); Log |
| **Work** | the open tabs with what the supervisor may do in each | Queue and places, Merge, Backlog, Commands, Its Notes, First Messages |
| **Rights** | *Decides for you* (mandates, allowed once, other programs), *On its own*, *New tabs* | the sheet that gives or changes one; the card that asks |
| **Settings** | charter, daily cap, model, effort, personality, disable | Machine Limits, Reminders, Web Sites |

While everything is stopped a panel says so under the workspace header, in one
place, whatever part is open and with the supervisor on or off.

A row that leads further shows one line of state ("2 of 3 places taken") and a
chevron. The page it opens replaces the list, with a back button at its top.
Esc and ⌘[ go back.

Rights keeps two things apart. *Decides for you* is what the user would have to
decide: a mandate says up to which limits the supervisor answers in the user's
name. *On its own* is what a plan, a file or the tab itself already settles; it
has four switches and needs no mandate.

Every point of the engine, and where it is:

| # | Point | Place | Built in |
|---|---|---|---|
| 1 | Stop everything, Release | header chip; Sessions pane line; `Supervisor` commands; the panel under the header while stopped | A |
| 2 | Mandates; allow once | Rights | A |
| 3 | Level of new tabs; leave a tab out | Rights; the level chip of a tab row in Work | A |
| 4 | Decided for you; undo; audit findings; external | Today | A |
| 5 | Tabs, working tabs, limits by kind, what waits | Work, Queue | B |
| 6 | Backlog pull; texts to approve; starts | Work, Backlog and First Messages; a start is a line of the log | B; First Messages C |
| 7 | Notes; investigations | Work, Its Notes; an investigation is a tab card | C |
| 8 | Named commands | Work, Commands | B |
| 9 | Merge | Work, Merge | B |
| 10 | Machine, reminders, web sites, report time, status page | Settings; the page, the reports and their time in Today, Report | C |
| 11 | Cards | Needs you | C |
| 12 | Labels | `SupervisorLabels` (one table for every view) | A |
| 13 | Account switch, live effort list, diagnostics | done on another branch | - |

**Hidden until it is of use.** With the supervisor never started there is one
screen, the set-up form; the right column is not shown. The stop is the one
exception: it holds with the supervisor off too, so its panel and **Release**
show whenever something is stopped. *Allowed once*, *Other programs*, *Report*
and each audit finding appear only when there is one, or when asked for from a
menu. A page whose view is not built has no row (`SupervisorPages.entry`).

**Decided against**

- *A part for each of the 13 points.* Five or more segments do not fit 260 pt,
  and most points are set-up that is touched once.
- *One list of all settings.* It puts the web sites beside the daily cap and
  hides the rights, which are the reason to open it.
- *A window of its own.* The answer to a card is beside the tab it is about.
- *A second inbox in the workspace.* Needs you stays the one place for cards;
  the workspace only links to it.
- *Asking before the stop.* A stop that asks is not one. It can be released.
- *Kill beside Stop Everything.* Two red buttons with a fine difference are a
  trap. Kill stays in the ⋯ menu.
- *Editing a mandate in place.* A switch that widens at one click would be
  consent nobody noticed. Narrowing is in place, widening goes over a card.

## From "off" to the first mandate

1. **Start in Shadow** on the set-up form (as before). It proposes, and does
   nothing.
2. **Rights** shows one suggestion while there is no mandate: *Try "Tab
   questions" in shadow*. The sheet opens filled in: the tabs it watches, 20 a
   day, 30 days. **Review on a Card**, then the click on the card.
3. The row says how often it would have done the same as the user. From 20
   comparisons on, nine of ten of them alike, it offers **Turn On…**, which is a
   new card.

Three clicks give the first mandate, and none of them lets it act. That it acts
takes a second card, after the user has seen it be right.

## Rules for every right

- **It says two things:** what the supervisor may do, and what stays the
  user's: production, deploys, the main line, release tags, deleting data,
  throwing work away, money, contracts, credentials, switching a check off, and
  its own rights and limits.
- **Widening asks once** and shows the raw act. Where the engine raises a card
  (mandate, allow once, command, merge, guard) the card is that question.
  Where it does not (release, a higher level of new tabs, a higher limit) a
  confirmation in the app is. The request is signed with the user's key.
- **Narrowing never asks:** stop, withdraw, a lower number, an earlier end.
- **A refusal of the engine is shown in its own words,** beside the control
  that asked, and stays until the next try.
- **A click answers the card that was on the screen.** It sends the digest of the
  act that was shown, for a no too. When the card has another act by now, nothing
  is done: the new card takes its place, closed, and says "This card changed, so
  nothing was done. Read it again before you answer." The app never sends it again
  by itself.

## The rule for a yes

For every card with a consent button: the supervisor's, the permission card,
the question sheet, Practice. One view draws them (`ExactAct`), one file reads
the text (`ActText`).

- **Everything the click allows is on the card,** or one click away. What is
  cut says how much is missing ("… 40 more lines"), and *Read All of It First…*
  stands in the button's place until it was opened.
- **The button takes nothing for its first 600 ms,** nor after its request
  changed, and no held key: the second half of a double click was meant for the
  button before it (`ConsentButton`, `ConsentGate`).
- **What cannot be seen is a mark:** a hidden, control or right-to-left
  character stands as `\u{202E}` on a tint, more than three empty lines fold to
  "39 empty lines", a long gap to "400 spaces", and a sentence says that the
  text has them, or that a word mixes Latin letters with others that look the
  same. Code is drawn letter after letter, as a program reads it.
  *Copy* gives the text as it is.
- **The answer shown is the answer sent.** A proposed answer comes from the
  engine's own `recommendation.answer`; an option is only looked up for what it
  says about itself. Where the engine sent none, nothing is marked and the card
  has no *Answer* button. In the question sheet a pick is the option's id.
- **A field the app does not know is shown as it came,** under "This version of
  the app does not know what this means".
- **What was not sent cannot be approved:** an act of which only the short form
  came (`rawAct.notShown` without `input`) has no button that says yes; a merge with a script whose text is
  missing names the script and has only *Dismiss*.
- **A card with a part that cannot be read stays in the list**
  (`SupervisorBrokenCard`): what could be read, the rest as it came, and the
  buttons that say no. It has none that says yes.
- **In Practice the text of a rule is open before anything makes the rule do
  more:** *Read the Rule* stands there until the row is open
  (`PracticeConsent`). What makes a rule do less never waits. A finding whose
  `ruleText` or `tier` was not sent cannot be accepted, and says so.
- **Where there is room for one line only** (the row of the Sessions pane), it
  can be allowed when the engine says that the line is the whole act (`whole`).
  The app never guesses it; for anything else the button opens the place that
  shows it.
- **Why a permission is asked is said in plain words** (`ConfirmRule`), with the
  engine's own reason under it. For a rule the app does not know, that reason
  stands alone.
- **A reason stands on a card once.** Where the supervisor wrote nothing of its
  own, the engine repeats its reason as the recommendation, and the card leaves
  the second one out. The codes beside it (`escalatedBecause.rule`,
  `raisingRule`) are never shown.
- **Not known is not the same as nothing:** a new tab whose settings could not
  be compared says so, with the engine's reason (`newTab.notCompared`).

## Words

One idea has one name. The code names are never shown.

| Say | For | Not |
|---|---|---|
| mandate | a category the supervisor may do on its own | permission, autonomy grant |
| allow once | one exact act, in one tab, one time | grant, one-time grant |
| decided for you | an act under a mandate or an allow-once | auto-approved |
| in shadow | it says what it would do, and does nothing | dry run, observe |
| external | an act of another program with MARVIN's token | third party, API |
| another program | the program that answers cards under a mandate of its own | client, agent |
| stop everything / release | the emergency stop and its end | kill, abort / resume |
| needs you | the cards | inbox, escalations |
| notes | what it keeps for later | memory |
| backlog pull | it opens a tab from the backlog | auto-queue |

Mandate categories come from the engine (`categories[].label`). The app has the
same labels for the case that only the id is known.

### Why it woke

| Engine | Label |
|---|---|
| `question` | A tab asked a question |
| `confirm` | A tab waits for a permission |
| `attention` | A tab waits for an answer |
| `scope-met` | A tab says it is done |
| `turn-ended` | A turn ended |
| `message` | You wrote to it |
| `silent` | A tab went quiet with unsaved work |
| `unqueued` | Finished work is in no merge |
| `merge-failed` | A merge failed |
| `job-ended` | A background job ended |
| `command-ended` | A command ended |
| `question-lost` | A restart ended a tab's question |
| `idle` | A tab stopped before its plan was finished |

The reasons of one wake make one sentence, in the order they came: "A tab asked
a question, a background job ended". It is read in three places: on the state
line and the Brain while it works, after "woke 4m ago" when it rests, and on the
line of the log that starts the wake.

### What the log says

What the supervisor does is named as a thing, because the same line may say that
it was proposed or refused: "Message to a tab · Refused". What the user or MARVIN
did is named as it happened.

| Engine | Label |
|---|---|
| `answer`, `confirm`, `send`, `cancel` | Answer to a tab; Answer to a permission card; Message to a tab; Stop of a turn |
| `set_posture`, `approve_plan`, `review_scope` | Change of a tab's settings; Approval of a plan; Check of finished work |
| `close_session`, `new_session`, `investigate` | Closing a tab; New tab; Investigation |
| `propose_queue`, `propose_guard`, `lower_cap`, `restore_cap` | Suggested queue; Suggested check before a tab opens; Lower limit of open tabs; Former limit of open tabs |
| `hold_queue_entry`, `hold_merge`, `release_merge` | Hold on a queue entry; Hold on a merge; End of a merge hold |
| `mark_ready`, `resolve_item` | Backlog item marked ready; Closing a backlog item |
| `run_command`, `look_up`, `notes`, `mandate` | Run of a command; Look-up on the web; Its notes; Request for a mandate |
| `start`, `end` (of a wake) | Woke up; Went back to sleep |
| `stop-all`, `release`, `kill`, `auto-pause` | Everything stopped; Stop released; Stopped mid-work; Paused itself |
| `cap`, `autonomy`, `delegate`, `new-tabs`, `charter`, `personality` | Daily cap; What it does on its own; Level of a tab; Level of new tabs; Charter; Personality; each with "changed" |
| `mandate.*`, `grant.*`, `decided.undone` | Mandate given, narrowed, withdrawn, no longer counts; Allowed once; Allow-once withdrawn; Decision undone |
| `queue.*`, `pull.*`, `merge.*`, `command.*` | the noun, then what happened: "Merge waits", "Backlog tab opened" |

| Decision | Word beside it |
|---|---|
| `act` | none |
| `propose`, `escalate`, `refuse`, `drop` | Proposed; Asked you; Refused; Left out |

**Who did it** stands beside the title: "by MARVIN", "by another program",
"by you". Nothing stands there for the supervisor's own acts, for a wake, and
where the title says it already ("You wrote to it"). **What it was done under**
is in the opened line: "Under your mandate “Tab questions”", with *Show in
Rights*, which marks that mandate there; or "You allowed it once".

The whole table is `SupervisorLabels`. An unknown code reads as words:
`merge.new-thing` is "Merge: new thing".

### Cards

| `queue.kind` or kind | Title |
|---|---|
| `mandate` | Give a mandate? |
| `mandate-refused` | A mandate no longer counts |
| `grant` | Allow this once? |
| `command` | Approve this command? |
| `command-refused` | A command no longer counts, when its approval ended; else A command did not start |
| `merge-refused` | A standing merge no longer counts |
| `guard-refused` | The check before a tab no longer counts |
| `program` | A program takes too much memory |
| `entries`, `guard`, `hold`, `merge` | Approve this queue? / this check? / Queue entry on hold / Approve this standing merge? |
| `new-tab` | Open a tab? |
| `scope` | By its act: Approve this plan? / Close this tab? |

### Why not

The engine sends the reason in words with nearly every refusal, and those words
are shown. The code is only for the short chip beside them. **A code the app does
not know has no chip: the engine's own reason stands alone.** Only when there is
no reason either is the code turned into words. The same holds for a card, whose
title is then the engine's label, and for a pause ("Paused", then the reason).

Two codes get a second sentence, because the user would ask what happens next:
`machine` ("It goes on by itself as soon as your limits allow it.") and
`conflict-script` ("It is not run again until you approve it again."). The
script that was put aside is also a notice in its target's block, with *Approve
Again…*.

`MARVINTests` reads the codes from the engine's source and fails for one
without words. The full table is `SupervisorLabels.refusals`; the ones a user
meets most:

| Code | Chip |
|---|---|
| `human-only`, `user-only` | Yours to decide |
| `emergency-stop` | Stopped |
| `off`, `paused` | Supervisor off; Paused |
| `cap`, `working`, `limit`, `per-day` | Limit of open tabs; Limit of working tabs; Limit reached; Daily limit |
| `machine`, `conflict-script` | Mac at its limit; Conflict script put aside |
| `guard`, `gate-failed`, `target-red`, `conflict` | Check said no; Test failed; Target fails its test; Conflict |
| `scope-not-met`, `not-ready`, `evidence` | Not finished; Not marked ready; Changed since |
| `changed`, `not-approved`, `expired`, `withdrawn` | Changed since you approved it; Not approved; Ended; Withdrawn |

## The views

States are the same everywhere: **loading** (first time only; later the old
content stays), **empty** (one line on what would be here), **error** (the
engine's words and *Retry*), **off** ("Start the supervisor to use this", only
where it is true), **too old** (the engine has no such route: "This needs a
newer engine"), **normal**. ↑ ↓ do not move between rows: Tab does, as in every
pane; Return never consents.

| View (file) | Main action | Also | VoiceOver reads |
|---|---|---|---|
| Stop (`SupervisorStopViews`) | **Stop Everything** ⌃⌥⌘. ; **Release…** | *Also Stop Its Tabs*; what ended, what still ends | the stop is announced; panel: "Stopped by you at 14:02. Nothing starts until you release it" |
| Decided for you (`SupervisorDecidedView`) | **Undo**, or why not | open a row: reason, raw act; *Check These Decisions* (costs, says so); the last check stays, with its time, and each finding beside its act | "Allowed: run the tests, in Fix login, by the supervisor, 14:02" |
| Rights (`SupervisorRightsView`) | **Give a Mandate…**, or the one suggestion | *Allow One Act Once…*, *Let Another Program Decide…*, *Back to Shadow*, *Withdraw*, the switches, the level of new tabs | "Tab questions, on, 12 a day until 28 January" |
| Mandate (`SupervisorMandateSheet`) | **Review on a Card**, or **Narrow Now** when nothing gets wider | category, shadow or on, tabs, a day, until | each field with its limits; what stays the user's |
| Allow once (`SupervisorGrantSheet`) | **Review on a Card** | tab, command, until; the exact text with the folder it starts in | the exact command |
| Tabs (`SupervisorTabsList`) | open the tab | level; *Leave This Tab Out* | title, level, what waits |
| Queue, Backlog, Commands, Notes, Merge | see the brief of the builder | | |
| Machine, Reminders, Web, Report | **Save** | the same shape: read, change, save | value with its unit |

**Motion.** A page change is a cut with a 0.12 s fade; none with Reduce Motion.
Nothing animates its height (ADR-0062, ADR-0114).

**Colour.** Red is for what is stopped or failed, amber for what waits or is in
shadow, green for what is on and well. Each has a word beside it. The accent is
on one button of a view at most.
