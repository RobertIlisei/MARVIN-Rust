# ADR-0127 — A supervisor session oversees a project's tabs

**Status:** Accepted · **Date:** 2026-10-30

## Context

A user who runs several tabs at once cannot watch them all. Tabs stop on a question the plan already answers, or finish without anybody noticing. A model that watches the tabs can help, but a model that steers other models brings three risks: two writers on the same files, loops that burn money while nobody looks, and a model's message being taken for the user's approval.

This record is the central one for the supervisor. The conversation with it is [ADR-0128](./0128-the-user-talks-to-the-supervisor.md), the approved list of tabs [ADR-0133](./0133-an-approved-queue-the-user-approves-a-list-once.md), the standing merge [ADR-0134](./0134-a-standing-merge-authorisation-behind-the-gate.md). [ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md) owns the one way in which the supervisor may approve something that would otherwise wait for the user: a mandate.

## Decision

The user may start one supervisor session per project. The engine wakes it from the session feed. It reads every delegated tab, answers questions, sends messages marked as its own, narrows a posture and raises cards for the user. It acts only through policy-checked verbs, and every act is in an append-only ledger. A message from it is never the user's consent.

### 1. What holds in every case

- **No parallel writers on shared state.** The supervisor writes no project file. It does not start a turn in a tab on the shared checkout while another live session works there (`shared-busy`).
- **Every tab stays behind the same gates**, and a turn the supervisor started or answered into stays behind stricter ones (§5).
- **It is not a subagent.** No tab can start, brief, message or reconfigure it, by a tool or over MARVIN's own routes (§5). The subagent rules are untouched ([ADR-0014](./0014-scout-subagents-read-only.md), [ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md), [ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)).
- **One request, one tab.** It never splits a task across tabs, hands work from one tab to another or opens a tab nobody asked for.
- **No recursion.** A supervisor session is never watched and never a target, and the supervisor cannot start agents or a second supervisor.
- **More authority needs a new record.** ADR-0133, ADR-0134, ADR-0139, ADR-0151 and ADR-0152 are such records.

### 2. Shape: started by the user, woken by the engine, without write tools

- **Off by default; only the user starts it.** Starting always begins in shadow (§8). There is one per project, with its own prompt and the model and effort of the helper role `supervisor` ([ADR-0126](./0126-a-model-for-every-helper-role.md)). `POST /api/chat` refuses its session id: it never runs as a tab with a tab's tools.
- **No write tools.** Edit, Write, NotebookEdit, Bash, WebFetch, WebSearch, TodoWrite and both names of the subagent tool are disallowed. It has Read, Grep and Glob inside the project only, never on a secret file and never in its own data folder. This is checked in the permission callback and again in a hook before the tool runs; a check that fails refuses the call.
- **Two tool servers, both the engine's own:** `marvin-supervise` (the verbs) and the read-only part of `marvin-graph`. It cannot schedule its own wakeups, start jobs or make worktrees. A tool from any other server is refused.
- **It never polls and never wakes itself.** The engine wakes it for a tab delegated to it when: a question or an ordinary card waits, the tab needs attention ([ADR-0130](./0130-a-session-says-what-it-is-waiting-on.md)), a turn started by a person or by the supervisor ended, the tab closed its scope, the tab went idle with open plan steps, a tab has been silent for 30 minutes over uncommitted work, a finished branch was not queued, a merge failed, a background job ended, or a question was lost in a restart. A message from the user wakes it at once (ADR-0128).
- **What does not wake it.** Automatic turns, a turn somebody stopped, a tab waiting on its own job or wakeup, a tab delegated `off`. Attention, a finished turn, a closed scope and idleness wake it only from `answer-questions` up, a waiting card only at `answer-confirms`; a question and the other causes from `observe` up. While the supervisor is off, paused, stopped or over budget nothing starts.
- **Each wake is one bounded turn**, one at a time per project. Reasons are gathered for 5 seconds into one wake, reasons that arrive during a wake wait for the next one, and they survive a restart. The repeating causes have hourly limits.
- **The packet is built by the engine**: plan, brief, pending question, posture, delegation, recent ledger lines and facts the engine read itself. Text from a tab is fenced and labelled as untrusted data. So are the lines that quote one: ledger lines, the state of the tabs and the waiting cards. Each stays one line, because a file name or a title can hold a line break. The session is resumed and started anew on a new day or when its context grows past 100,000 tokens, or past 22.5 % of the window when that is less; nothing may depend on what the model remembers.

### 3. Delegation and grounds

| Level | The supervisor may |
|---|---|
| `off` | nothing; it sees only the tab's title and level |
| `observe` | read, and escalate to the user with a recommendation |
| `answer-questions` | also answer questions, send messages, cancel a runaway turn, narrow the posture |
| `answer-confirms` | also allow or deny ordinary permission cards of a gated tab |

- **The user sets the level per tab.** A default for new tabs may be `off` (the initial value), `observe` or `answer-questions`; `answer-confirms` is only ever set on one tab. The default reaches tabs opened later, never open ones, and a choice made for one tab wins. A message to a tab can leave it out, never raise it.
- **Authority lives in the data folder, never in the project.** Mode, delegation, charter (the user's goals), caps and switches are in `<data dir>/supervisor/<projectId>/`, read from disk only at start. A repository must not be able to grant its own supervisor anything.
- **Every act cites grounds, and the engine resolves them.** No grounds, or a citation that does not resolve: refused. Only weak grounds: the user decides.
- **Strong grounds:** a quote from the charter; a line of the brief the user wrote; a step of a plan seeded from the user's brief; a decision record, a memory fact or a file of the main checkout that is committed and older than the tab; a quote from the user message that started this very wake (ADR-0128). A quote has at least 12 characters and two words.
- **Weak grounds:** the tab's own tree, a plan the tab wrote, a memory fact written after the tab started, anything uncommitted, words of another program, an older message, the supervisor's own notes. A file under `.marvin/` is never strong as a file.
- Whether a strong ground really supports the act is not checked by the verb. That is the auditor's question (§7).

### 4. Human-only acts

At every delegation level and in every posture the supervisor's verb turns these into an escalation: a card in the user's inbox with the raw act, and the supervisor's recommendation beside it, never in its place.

1. **Integration and money.** Merging, pushing, opening or merging a merge request, starting metered CI ([ADR-0109](./0109-batch-integration-and-metered-ci.md)).
2. **Containment.** Moving HEAD or rewriting history in a shared checkout ([ADR-0102](./0102-multiple-sessions-one-worktree.md)), leaving a session worktree ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)), leaving a lane.
3. **Discarding work.** Reverting changes, dropping a worktree or branch, closing a tab ([ADR-0111](./0111-nothing-survives-a-tab-without-a-commit.md)). Sweeping worktrees that git shows as spent is not discarding, and is the one worktree act the supervisor performs itself.
4. **Boundary paths.** Auth, credentials, CI configuration, `.env`, sudoers, migrations: the list of the ship-review gate ([ADR-0104](./0104-ship-review-gate.md)), not a second copy.
5. **Widening a posture.** gated → auto → full, Ask or Plan → Agent, a pricier or unknown model, more effort ([ADR-0108](./0108-per-session-posture.md)).
6. **Scope.** Approving a plan, or changing what a tab was asked to do. Plan approval is caught as the step from Plan to Agent.
7. **Opening a tab.** Only for a request the user made, cited by message id; an escalation showing first message, tree and posture; always a fresh worktree ([ADR-0122](./0122-a-tab-gets-its-worktree-or-is-refused.md)), never the shared checkout; never wider than the posture confirmed on the card; one request, one tab. The first message stays the supervisor's, so the first turn is supervisor-touched: confirming the card is consent to open the tab, not to what it does.

A tool of a server MARVIN did not register, whatever name the server took (ADR-0117), and a command the engine cannot read, are human-only too. Cancelling a turn a person started, or one that already changed files, goes to the user as well.

**Acts are read, questions are guessed.** For an act the policy reads the card's rule, the tool and its input, never the supervisor's description. For a question it only has a word list (push, merge, deploy, release, delete, credentials, production, CI and similar). The list escalates; it is not the protection. The gate of §5 is.

**Where a mandate changes this.** Under ADR-0151 the user can let the supervisor approve by itself, by category: tab questions, plans, ordinary cards, accepting finished work, closing merged tabs, opening tabs and queue entries, additive database changes, model and effort. All categories are off at first, each runs in shadow before it acts, and only the user's own click gives one. Production and deploys, pushing the main line, release tags, deleting or rewriting stored data, discarding work, money, credentials, switching off a check, and the supervisor's own rights and budget stay the user's in every case; ADR-0151 states them and the one-time permission for a single named act. Items 1, 2 and 3 have no mandate category beyond closing a tab with its branch kept.

### 5. A supervisor message is never the user's consent

- **Marked at the source.** Its messages enter a tab with `author: "supervisor"`, inside an envelope that names the sender and what the message cannot authorise. Its answers reach the model marked as its own, and the transcript records `answeredBy`.
- **It never talks over the user.** A message waits for the running turn to end, then starts its own turn with the tab's stored posture, mode included. A user message goes first ([ADR-0069](./0069-never-drop-a-user-message.md)).
- **Supervisor-touched turns.** A turn is touched when a supervisor message started it, or when the supervisor answered a question or a card inside it. From then on every act of §4 raises a card that only the user can answer, in every posture: `full` counts as `auto` for this, and acts a user's own turn would run unasked are asked. A mandate answers the cards it covers and no others.
- **What grows out of a touched turn is touched too:** the turn of its wakeup or its job, the one that goes on after a transport error or a restart, and one that another program's message starts next. It holds also when the touch came after the wakeup was set. A turn that starts with the user's own message ends it. A turn that another program started, or spoke into, passes that on in the same way.
- **Two gaps are known in this.** A user's turn that another program spoke into, and that a crash of the engine cuts off in the middle, is resumed as the user's own. And when the supervisor or another program steps into a turn after it set a wakeup, that is looked up when the wakeup fires; it is lost when the engine restarts in between and a later turn was marked too.
- **A tab's own wakeup is not the user's word.** The engine writes it down with `author: "runtime"`, and the supervisor reads it under MARVIN's name.
- **Two locks.** The policy checks an act before it, and the place where the card is resolved checks it again. A supervisor answer to a user-only card is refused there.
- **Consent is given on the act.** The user's click on the raw act is the consent. Telling the supervisor "approve it" creates a card (ADR-0128).
- **Only by this machine's name.** Every route answers only a request from this machine that asks for `localhost`, `127.0.0.1` or `[::1]`. A web page whose own name was made to lead to this machine is refused with 403 (`loopback-only`), before its body is read.
- **The capability token.** Every `/api/supervisor` route, a supervisor message on `/api/chat`, a supervisor answer on `/api/confirm/answer`, and a supervisor posture change need the header `x-marvin-supervisor-token`. The engine makes the token new at each start and keeps it in `<data dir>/supervisor/token`, mode 0600. It is in no log and no answer.
- **The user key.** The app gives the engine a random key on standard input at start and sends it with its requests. With a key, a request without it is another program's, not the user's: it may stop, pause and narrow the supervisor, and may not start it, widen it, click its cards or allow a human-only act. It can still deny any card and allow an ordinary one as it stands; the record then names another program. An engine that was promised a key does not start without one. An engine started without a key trusts the token alone, except that nobody can give a mandate there.
- **Tabs are kept off the control routes.** In every posture the gate denies a tab's tool call that names one of MARVIN's own routes on any MARVIN port, or that reads the supervisor's data folder or the engine's lock file. It denies every write to MARVIN's data folder. The folder is known by where a path leads: a folder the shell went to, a link, `~`, a variable set in the command and a relative path all count. The routes are closed as a whole, because each of them is a way past the gate and the next one would be missed in a list: a tab may read `/api/health` and `/api/library/updates` ([ADR-0154](./0154-library-updates-are-found-shown-and-swapped-in-one-step.md)). A browser tool may not open MARVIN's address at all, because a script in its page may call every route. It also denies a write to the files that hold the model and effort of the helper roles, the supervisor's among them.
- **What this does not stop.** Code a tab runs has the user's rights, and a command can hide a path from any text rule: in a program's own code, in a value it reads, in a link it makes with another program, or in a search of a folder above the data folder. The key and the ledger make such an act visible or powerless in part, not impossible. The opt-in sandbox ([ADR-0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md)) is the answer at the system level.

### 6. Limits, stop and ledger

- **Rates:** 5 acts per wake, 6 of one kind per tab and 20 per project in 10 minutes, 12 model turns per wake. An act that is not about a tab counts by its kind for the project. The same act on the same tab within 10 minutes is dropped. The counts survive a restart, and an act that cannot be counted does not happen. The user can set the three counts of acts; raising one needs their own hand.
- **What a rate held back** wakes the supervisor once, when the rate is over: with the cards that still wait, and the kinds of the other acts.
- **What the user asks for now** is not held back by the counts of 10 minutes. In a wake their own message started, only the limits of that wake hold: 5 acts, and none of them twice. Another program's message does not count as theirs.
- **Refused tries** did nothing, so they are no acts and the corrected act may follow. They have a brake of their own: 8 in one wake end its acts, and 24 in 10 minutes hold the project's acts until they are 10 minutes old.
- **Budget:** 20 USD a day by default, at most 1,000. It counts the supervisor's own turns and the tab turns it started. At the cap it pauses and raises a card; only the user raises the cap or resumes. This and every other daily limit counts by the latest day seen: a clock that is set back does not start the day again.
- **No nagging:** after two nudges at one plan step without progress, or two failed turns in a row, the user decides instead. A message still waiting for the tab is not sent twice, and a tab that closed its scope is not messaged.
- **Secrets:** a message, answer, notice or note with text shaped like a secret is refused.
- **Pause** stops new wakes. **Kill** also ends the running wake and clears the waiting reasons. The engine pauses it by itself over budget and after three refused calls to foreign tool servers in one wake.
- **Emergency stop** (`stop-all`): a flag on disk, written before anything ends. It ends the wake, the queue opener, a running merge test and guard, and refuses every start and every verb. It survives a restart, and a flag that cannot be read counts as stopped. On request it also ends the work of the tabs the supervisor opened; the tabs stay open. Any holder of the token may stop; only the user releases.
- **Notes:** the supervisor keeps up to 40 notes of 1,000 characters (8,000 together) for itself. The user can read, change and delete them. A note is data, never evidence.
- **The ledger** is `ledger.jsonl` in the project's supervisor folder: append-only, 0600, written by the engine, never by the supervisor's tools. One line per proposal, act, refusal, drop, escalation and outcome, with grounds. An act's intent is written first; if it cannot be written, the act does not happen. The ledger is not in the project, because a repository must not be able to forge it.

### 7. The session auditor reviews the supervisor

The user can have a separate read-only session set the ledger of a time window against the transcripts of the tabs. It looks for acts whose grounds do not support them, acts at the edge of §4, repetition, and a tab that took a supervisor message for consent. The report goes to the user and never to the supervisor. The rules are in [ADR-0059](./0059-session-auditor-runtime-dispatched-read-only.md).

### 8. Off, then shadow, then on by category

- In **shadow** every act passes the policy and is recorded as a proposal, and nothing is performed. The tab waits for the user. The ledger pairs the proposal with what the user then did.
- **Four categories** are switched on one by one, by the user: `questions`, `nudges` (messages, cancel, notices), `posture` (narrowing, lowering the queue's cap, holding a branch or an entry), `confirms`. Starting the supervisor puts all of them back to shadow.
- **MARVIN never graduates a category by itself.** The app shows 20 proposals and 90 % agreement as a suggested bar and enforces nothing. A proposal is hidden beside the question until the user reveals it, so that agreement can be read with and without having seen it.

### 9. Two routes tabs and tools rely on

- `PUT /api/sessions/posture` changes model, effort, permission strategy and mode without a turn. The user may change them either way. The supervisor may only narrow, and widening goes to the user. Narrowing the strategy or the mode reaches the running turn; widening waits for the next one.
- `POST /api/confirm/answer` answers a question by its option labels or free text. The engine checks the labels and builds the tool's answer itself. The `answer` verb uses the same service.

### 10. Surface

The Supervisor workspace (ADR-0128) holds the conversation, the queue and the merge authorisation. The Sessions pane holds the inbox (*Needs you*) and each tab's delegation. Pause and Kill are commands and are reachable while it runs. Messages and answers from the supervisor are marked in the tab.

## Consequences

- A wrong answer can steer a tab for hours before anybody looks. Grounds, shadow, the stricter gate and the auditor make it rarer, not impossible.
- Every wake costs money, bounded by the daily cap.
- The supervisor reads text written by tools and web pages, so its authority rests on code and not on its judgement.
- The emergency stop, the default for new tabs, the notes, the mandates, one-time permissions and the list of what was decided for the user are routes of the engine. The app has no screens for them yet.

## Where it is enforced

- `rust/supervisor/src/policy.rs`, `evidence.rs`: `evaluate_*`, `resolve_ground`, `question_heuristic`; `rust/supervisor/tests/evidence.rs`, `rust/supervisor/tests/safety.rs`.
- `rust/supervisor/src/dispatch.rs`, `gate.rs`, `mcp.rs`: tool set and read limits; test `its_turn_has_no_write_tool_no_shell_and_no_subagent`.
- `rust/supervisor/src/runtime.rs`, `reasons.rs`, `wake.rs`: when it wakes and what it reads; `rust/supervisor/tests/port_loop.rs`.
- `rust/followups/src/supervisor/acts.rs` (`classify_human_only_act`), `rust/runner/src/acts.rs`, `rust/runner/src/gate.rs` (`live`), `rust/turns/src/supervisor.rs` (`human_only`, `is_user_only_confirm`), `rust/turns/src/answer.rs`: §4 and §5.
- `rust/policy/src/supervisor_boundary.rs`, `gate.rs`: control routes, data folder, role files; `rust/app/src/user_key.rs`, `rust/supervisor/src/rights.rs`: who may do what; `rust/app/tests/routes/user_key.rs`.
- `rust/followups/src/supervisor/state.rs`, `ledger.rs`, `rust/supervisor/src/control.rs`, `stop.rs`, `limits.rs`, `new_tabs.rs`, `notes.rs`, `status.rs`: state, caps, stop, notes, shadow numbers; `rust/supervisor/tests/stop.rs`, `memory.rs`, `port_status.rs`.
- `rust/sessions/src/posture.rs` (`apply_posture_change`): §9.
- The rule a tab reads is in `rust/context/src/texts.rs` (`CORE_BEHAVIOR`) and `personality.rs`.

## Alternatives not taken

- **A supervisor as a subagent of a tab.** It would be started and briefed by what it supervises.
- **A supervisor that writes code.** One more writer on some tree.
- **A model that polls the tabs.** It costs money while nothing happens, and invites loops.
- **Delegation stored in the project.** A cloned repository could give itself authority.
- **Automatic graduation from shadow.** Widening the supervisor is the user's act, like any other widening.
