# HTTP API

The routes of the engine. They are listed in [`rust/app/src/routes.rs`](../../rust/app/src/routes.rs) and [`rust/app/src/turn/`](../../rust/app/src/turn/mod.rs). The client is the macOS app. The port is `3030`. There is no login: the engine listens on this Mac only and treats a caller as the user. The supervisor and notice routes also need a token that is new at each start. The app sends a second key, held only in memory, with what the user clicks ([ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).

Conventions:

- **Content-Type**: `application/json` unless noted. SSE streams use `text/event-stream`.
- **Errors**: `{ error: string }` with a 4xx or 5xx status. The file and git routes answer a code in `error`. The sentence for the user is in `reason`; reading a file has it in `message`, and a git command that failed in `detail`.
- **Unknown address**: `404 { code: "no-such-address" }`; a known path under another method answers `405` with no body.
- **SSE events**: `event: <name>\ndata: <json>\n\n` framing.
- **Host**: every route answers only a request from this Mac whose `Host` is `localhost`, `127.0.0.1` or `[::1]`, with any port. Everything else answers `403` (`loopback-only`) before the body is read ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) §5).
- **CSRF guard**: every mutating route (`POST` / `PUT` / `PATCH` / `DELETE`) requires the header `X-Marvin-Client: 1`. It also rejects an `Origin` (or `Referer`) that is not `localhost` or `127.0.0.1`, and a `Sec-Fetch-Site` other than `same-origin` or `none`. Failures answer `403` (`csrf-guard`, `csrf-guard-origin`, `csrf-guard-fetch-site`). `GET` routes are not guarded, except `GET /api/session/stop-all`. The OpenRouter proxy runs only the origin checks, because its caller is the `claude` program. See [`csrf.rs`](../../rust/app/src/csrf.rs) and [ADR-0009](../decisions/0009-file-uploads-from-os.md).

Sections: [Chat](#chat) · [Confirm gate](#confirm-gate) · [Session posture](#session-posture) · [Supervisor](#supervisor) · [Notices](#notices) · [Sessions](#sessions) · [Running work](#running-work) · [Worktrees](#worktrees) · [Change review](#change-review) · [Backlog](#backlog) · [Projects](#projects) · [Cost and context](#cost-and-context) · [Audit](#audit) · [Files](#files) · [Source control](#source-control) · [Graph](#graph) · [Skills and plugins](#skills-and-plugins) · [Models](#models) · [Health](#health) · [Authentication](#authentication) · [Honeycomb](#honeycomb-telemetry) · [Practice](#practice-adr-0105)

## Chat

### `POST /api/chat`

Start a turn. The `claude` program's messages stream back as SSE.

**Request body:**

```json
{
  "message": "...",
  "cwd": "/absolute/path/to/project",
  "projectId": "optional-id",
  "marvinSessionId": "optional-uuid",
  "model": "optional model id",
  "advisorModel": "optional model id",
  "runtimeMode": "opus",
  "personality": "ultron",
  "permissionStrategy": "auto",
  "mode": "agent",
  "thinkingMode": "high"
}
```

`message` and `cwd` are required. `cwd` must be a registered project or one of its registered worktrees. The other fields are optional. A posture field (the first five rows and `personality`) that a message leaves out stays as the tab has it; the defaults below are those of a new session. `model`, `advisorModel` and `advisorThinkingMode` sent empty are unset.

| Field | Meaning |
|---|---|
| `model`, `advisorModel` | Explicit body values win, then `runtimeMode`, then what the tab has, then the default model. See [advisor strategy](../concepts/advisor-strategy.md#resolution-order). In `plan` mode the turn runs on the advisor model when one is set. |
| `mode` | `agent` (default), `plan` or `ask` (ADR-0036). |
| `permissionStrategy` | `auto` (default), `gated` or `full`. |
| `thinkingMode`, `advisorThinkingMode` | Reasoning effort. The executor default is `high`; the advisor follows the executor when unset. |
| `playwrightEnabled` | Attach the Playwright MCP server (ADR-0045). |
| `planContext` | Snapshot of the active plan, added to the prompt only, never stored. |
| `tree`, `lane`, `sessionTitle` | Read on the first message of a session: `tree` is `worktree` or `shared`, `lane` is path prefixes for a shared tab, `sessionTitle` names the branch (ADR-0107). |
| `sessionId` | The `claude` program's session id to resume. Normally omitted; the engine looks it up from the transcript. |
| `resetSdkSession` | Start a fresh `claude` session and keep the transcript. |
| `allowAccountSwitch` | `true` lets this one turn go on with a session that another account or key started; its history is then sent on the current sign-in. Only the user may send it: with the user's key set, a caller without it gets `403`. Nothing else inherits it. |
| `skipProjectContext` | Skip project-document injection. |
| `postureRevision` | The last posture revision the client has seen (see [Session posture](#session-posture)). |
| `author`, `supervisor` | A supervisor message, see below. |
| `delegation` | Read on the first message of a tab: `"off"` leaves the tab out of the supervisor's default for new tabs. Any other value answers `400`. |

**Responses:**

- `text/event-stream` for a started turn.
- `202 { injected: true, code: "injected-into-turn", turnId }` when the message was handed to the running turn (ADR-0076). `500` when it could not be written to the transcript first: the turn did not get it, and it can be sent again.
- `202 { queued: true, code: "queued-behind-turn", depth, turnId, reason }` when it waits for the running turn (ADR-0069). A human message is never refused because a turn is running.
- `403 { code: "posture-widening", error }` when the message would start a turn with a wider model, effort, permission strategy or mode than the tab has, a dearer or newly chosen advisor model, a higher advisor effort or the Playwright server on, and does not come from the user's own hand (ADR-0108). Nothing is started, stopped or kept. Without a user's key set, every caller counts as the user.
- `409 { code: "worktree-missing" | "worktree-failed" }`, `409 { error: "supervisor-session" }`, or `400 { code: "invalid-cwd" }`.

| Event | Payload | When |
|---|---|---|
| `turn.started` | `{ turnId, marvinSessionId, projectId, model, advisorModel, mode, permissionStrategy, thinkingMode, cwd, tree, … }` | Turn begins |
| `turn.user` | `{ message, turnId }` | A message was injected into the running turn |
| `cli.event` | the message | Every message of the `claude` program |
| `confirm.request` | `{ turnId, toolUseId, toolName, input, foreignServer?, … }` | The gate wants an answer. `foreignServer` stands on every card of an MCP tool: `false` only when the program says that MARVIN runs or starts the server, `true` for every other one, also one that borrowed a name of MARVIN's |
| `worktree.finished` | implementer branch details | An implementer finished (ADR-0103) |
| `turn.completed` | `{ sessionId, durationMs, costUsd, tokenUsage, marvinSessionId, turnId }` | Turn finished |
| `turn.error` | `{ error, cancelled?, interrupted?, code?, cancelledBy?, author? }` | Turn failed or was stopped. `code: "account-changed"`: the session was started with another account or key, and nothing was sent; `allowAccountSwitch` goes on. `code: "claude-needed"`: there is no Claude Code that can run, `error` says why, and nothing was sent. `author` says whose message the turn ran when it was not the user's: `runtime` (a wakeup, a job's end, a resume), `supervisor` or `external`. Sending the user's last message again does not repeat such a turn. The transcript's `turn.error` has both |

**Worktree refusal: `409 { error, code: "worktree-failed", reason, hint }`.** A new tab that wants its own worktree (the default in a repository with a commit, or `tree: "worktree"`) and whose worktree cannot be created or prepared (full disk, free space below `MARVIN_WORKTREE_MIN_FREE_GB`, default 10 GB, or a failing `git worktree add`) is refused **before** any session meta or transcript is written. It is never run in the shared checkout; pass `tree: "shared"` to ask for that ([ADR-0122](../decisions/0122-a-tab-gets-its-worktree-or-is-refused.md)). `PUT /api/sessions/meta` answers the same 409 when a switch to a worktree cannot be made. A message to a closed tab whose folder is gone checks its own branch out again first. When git refuses that, the answer is this 409, the tab stays closed and no turn starts. A closed tab whose branch is merged or gone goes on in a new worktree.

Closing the SSE connection does **not** cancel the turn (see [Sessions](../operations/sessions.md)). Use `POST /api/chat/cancel`.

**A supervisor message — `author: "supervisor"`** ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) §5). Needs the per-boot token in `x-marvin-supervisor-token` (`403` without it); any other `author` than `user` / `supervisor` is a `400`. Body: `{ author: "supervisor", message, projectId, marvinSessionId, supervisor?: { kind: "nudge" | "instruction", grounds?: [{ kind, ref }] } }` — an existing tab only. It takes the same server-side send path as the supervisor: the message is wrapped in an envelope that names the sender, recorded as `turn.user` with `author: "supervisor"` and `supervisor: { kind, ledgerId, grounds }`, and starts a `machine` turn (`turn.started.author: "supervisor"`) in the tab's stored posture, mode included, which is **supervisor-touched**: every human-only act in it raises a confirm only the user can answer, in every posture. It never injects into or preempts a live turn — it waits for it — and a user message preempts the turn it starts (ADR-0069). **Response:** `202 { ok: true, queued }` (no SSE; the turn announces itself on the feed), or `409 { error, detail }` with `error` one of `stopped` (the user stopped the tab), `waiting-on-own` (its own job or wakeup is pending), `shared-busy` (another session is working in the shared checkout), `secret` (a secret-shaped string), `closed`, `no-session`, `worktree-missing`, `supervisor-session`, `empty`, `too-long`. A queued message is checked again when it fires and dropped — with a ledger `drop` line — if the tab was stopped, put to waiting or closed meanwhile, the supervisor paused, or the tab stayed busy through every deferral.

### `POST /api/chat/cancel`

Abort an in-flight turn.

**Request body:** `{ marvinSessionId, source? }`
**Response:** `{ cancelled: boolean }`

### `GET /api/chat/resume?marvinSessionId=…`

Attach to a turn that is already running. The stream starts with `resume.attached { marvinSessionId, turnId, startedAt, ended }`, replays confirms that are still pending as `confirm.request`, then follows the turn. Returns `204` when there is no live turn; the client then reads the transcript.

### `GET /api/chat/announce?projectId=…`

One long-lived SSE stream per loaded project (ADR-0043). It sends `announce.attached` on connect and a heartbeat every 25 s. It never starts or changes a turn. It carries ids and states, not content; only `confirm.pending` also says what its card asks:

- `turn.registered`, `turn.ended` (a turn, including server-started ones, began or ended)
- `confirm.pending`, `confirm.resolved`. `confirm.pending` carries the card as its row in `GET /api/sessions/watch` does (`whole`, and `excerpt`, `reason`, `raisedBy` and `since` where the row has them), so a client can offer an answer without reading the row again
- `session.tree`, `session.activity`, `session.closed`, `session.posture`
- `session.context { marvinSessionId, projectId, turnId, context }`: when the band of a tab's context or `compacting` changes in a running turn; `context` is the value of the watch row
- `turn.supervisor-touched`
- `supervisor.state`, `supervisor.inbox`, `supervisor.ledger`, `supervisor.message`, `supervisor.follow`, `supervisor.queue`, `supervisor.merge`, `supervisor.commands`, `supervisor.machine`, `supervisor.reminder`, `supervisor.report`, `supervisor.notes`, `supervisor.mandates`, `supervisor.grants`
- `backlog.changed { projectId, revision, reason: "snapshot" | "change", counts }`: once right after attach, then one per debounced change (300 ms quiet, 1.5 s maximum wait) of the project's `.marvin/backlog/`

## Confirm gate

### `POST /api/confirm`

Answer a pending confirm card.

**Request body:** `{ turnId, toolUseId, decision: "allow" | "deny", message?, updatedInput? }`. `message` is shown to the model on a deny. `updatedInput` replaces the tool input on an allow; without it the original input is used.
**Response:** `{ ok: true, decision }` · `400` missing fields · `404` no such pending confirm.

The server resolves the pending entry in [`confirms.rs`](../../rust/turns/src/confirms.rs), and the waiting tool call continues.

For an **AskUserQuestion** decision (ADR-0040) an `allow` **must** carry `updatedInput.answers` (keys are the pending question texts, values are strings, at least one non-empty), or it answers `400` and the question stays pending (ADR-0127). `questions` is taken from the registry, not the caller. These confirms have no auto-deny timeout. Every decision is recorded on the transcript as `confirm.decision` with `answeredBy: "user"`.

### `POST /api/confirm/answer`

Answer a pending AskUserQuestion by label, so no caller hand-builds `updatedInput` ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) §9). CSRF-guarded; user authority only.

**Request body:** `{ marvinSessionId, toolUseId, answers?: { [questionText]: label | label[] }, other?: { [questionText]: string }, turnId? }`.
**Response:** `{ ok: true, updatedInput }` — built exactly as the app's sheet builds it (`AskQuestionSheet.swift`): every question keyed by its full text, picked labels in option order then the trimmed "Other" text, joined with `,`; an unanswered question is `""`; the `questions` echoed as they were asked. A single-select takes one answer (an option or "Other", not both).
**Errors:** `400` an unknown label (the message lists the valid ones), a question that was not asked, no answer, or a confirm that is not a question · `409` no live turn, a `turnId` that disagrees with the session's live turn, or already answered · `403` CSRF.

## Session posture

### `PUT /api/sessions/posture`

Change a tab's posture without sending a turn ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) §9, ADR-0108 amendment). CSRF-guarded.

**Request body:** `{ projectId, marvinSessionId, posture: { model?, thinkingMode?, permissionStrategy?, mode? }, actor?: "user" | "supervisor", grounds? }`.
**Response:** `{ posture, postureRevision, postureSource, changes, liveApplied }` — `changes` lists each field with its direction (`narrow` / `widen` / `same`); `liveApplied` names the fields that reached a live turn.

- **No turn is sent.** The session meta is written with `postureRevision` (+1) and `postureSource`, and `postureOverride` holds the fields set here.
- **The app's next post does not undo it.** `POST /api/chat` keeps the held fields over the posture a client posts until the client sends `postureRevision` back (watch rows carry it as `postureRevision`, with `postureSource`; a client cannot acknowledge a revision the server never issued). The held fields and their source are recorded on the turn's `turn.started`. A session that never used this route is not affected.
- **The supervisor narrows only; the user may also widen .** A `supervisor` widening answers `409` with `widened` naming the dimensions, is ledgered as an escalation, and changes nothing. A `user` widening is accepted: the app adopts an API-set posture within one feed event and echoes its revision, so the change is not hidden from the toolbar. It reaches the next turn, never a live one (`liveApplied` carries narrowings only). `postureBeforeSupervisor` on the session meta keeps, per field, what the supervisor narrowed away; a field the user sets drops out. `postureSetAt` records when the route last changed the posture. A tab cannot call this route: `sessions` is a control path the gate denies to tab tool calls (ADR-0127 §5).
- **A widening needs the user's own hand.** With the user's key set, a caller without it answers `403` for a wider value and may still narrow. Without a key every caller counts as the user.
- **Announced.** Every stored change emits `session.posture` (`{ marvinSessionId, projectId, postureRevision, postureSource }`) on the project feed — ids and the revision only. The app re-reads the watch rows on it and adopts the posture (ADR-0108 amendment).
- **`posture.model` and `posture.executorModel`.** `model` is what the tab's last turn ran with, in Plan the advisor's; `executorModel` is the tab's own. `posture.model` in the request sets both, and leaving Plan sets `model` back to the tab's own. `model` is `""` when that one is not on record: the next turn takes the default. `executorModel` itself is not settable.
- **A narrowing reaches a live turn** at its next tool call (strategy and mode); a model or effort change applies from the next turn. Queued, wakeup, job-completion and resume turns run the narrower of what armed them and what the tab holds now.
- **Orders:** strategy `full` > `auto` > `gated`; mode `agent` > `plan` / `ask`, with Plan ↔ Ask judged by the cost of the model each runs on (Plan runs the advisor); effort `max` > `xhigh` > `high` > `medium` > `low`; a model narrows only when it is of the same vendor and the active catalogue knows it costs no more — an unpriced model or one of another vendor is a widening.
- **`actor: "supervisor"`** needs the per-boot token (`x-marvin-supervisor-token`) and is ledgered with the given grounds: a narrowing as a performed act, a widening as an escalation.

**Errors:** `400` invalid patch or actor · `403` CSRF, a missing token, or a widening that does not come from the user · `404` unknown session · `409` a supervisor widening (`{ error, changes, widened }`).

## Supervisor

[ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md). Ships off; starts in shadow (proposes, performs nothing). The user switches **autonomy per category** — `questions` (`answer`), `nudges` (`send`, `cancel`), `posture` (`set_posture`, narrowing only), and `confirms` (`confirm`, ordinary gated cards in `answer-confirms` tabs). What the supervisor may not do becomes an item in the escalation inbox; the user's click on the raw act there is the consent. Every route needs the per-boot capability token in `x-marvin-supervisor-token`, read from `<MARVIN_DATA_DIR>/supervisor/token` (0600, minted at boot). Without it: `403`. A tab's model cannot reach these routes — the gate denies a tab tool call that names MARVIN's control API.

### `GET /api/supervisor?projectId=…`

**Response:** `{ state, status }`.

- **`state`** — `mode` (`off` | `shadow` | `autonomous`, derived: autonomous when any category is), `autonomy` (`{ questions, nudges, posture, confirms }`: `shadow` | `autonomous`), `revision` (increments on every change), `paused`, `pause` (`{ reason: "user" | "kill" | "budget" | "breaker" | "refusals" | "repeated-failures", at, detail? }` or `null`), `delegation` (`{ [marvinSessionId]: "observe" | "answer-questions" | "answer-confirms" }`), `charter`, `charterUpdatedAt`, `caps`, `lastWake`, `supervisorSessionId`, `spend` (`{ day, usd, ownUsd, tabsUsd }` — `usd` is what the daily cap reads; at the cap it pauses with `pause.reason: "budget"` and escalates).
- **`status`** — `projectId`, `revision`, `mode`, `autonomy`, `run` (`idle` | `waking` | `paused`), `pause`, `currentWake` (`{ wakeId, startedAt, itemCount, triggers }` or `null`; `triggers` are the different reasons it woke for, in the order they came), `answersFor` (`{ <session>: ["questions" | "closing" | "confirms" | "migrations" | "plans"] }`, what it decides in a tab instead of the user under a mandate that is on; `closing` is the question a turn ends with; empty while it is off, paused or stopped), `queuedEvents`, `lastWake` (`{ wakeId, at, outcome: ok | failed | aborted | breaker, triggers?, error? }`), `health` (`ok` | `stale` | `failed`, derived: `failed` when the last wake errored, `stale` when events have waited over five minutes with no wake running) with `healthSince`, `watchedTabs`, `openEscalations` (open inbox items), `budget` (`{ capUsd, spentUsd, spentOwnUsd, spentTabsUsd, resetsAt, level: ok | near (≥ 80 %) | reached }`), `charter` (`{ text, updatedAt }`), `model` (`{ role: "supervisor", resolved, label, choice, effort }` — `choice` is the stored pick, `null` on the default; `resolved` alone cannot tell the two apart; `effort` is `{ choice, resolved, options, fellBack }`: the stored rung or `null`, the rung a wake will pass or `null`, the rungs the resolved model can run, from the provider's list or else from the table by family — and `fellBack` when the stored rung does not fit the model, in which case the wake runs on Default), `personality` (`marvin` | `neutral` | `ultron`), `stats` (per category, as `/api/supervisor/stats`), `suggestedBar` (`{ minProposals: 20, minAgreement: 0.9 }` — a suggestion, never a gate), `confirmsEligible` (a tab is at `answer-confirms`), `caps` (`{ maxActionsPerWake, maxTurnsPerWake, perTabRate, globalRate }`), and `messageRetry` (`{ state: retrying | failed, messageIds, attempts, nextRetryAt }` or `null`): user messages a message wake failed to answer, or ended without answering, are retried after 10 s, 60 s and 5 min; past that they are `failed` until Restart (`wakeNow`), a resume or a boot queues them again (ADR-0128 §6). A killed wake is not retried on its own.

- **What else wakes it** ([ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md); delegation `observe` is enough). A tab silent for 30 minutes with uncommitted work (`silent`), a finished tab whose branch has commits on no other branch and that no merge has queued, held or answered for (`unqueued`), a merge that failed, conflicts included (`merge-failed`, also without an open tab), a background job that ended (`job-ended`), and a question that a restart of the engine ended (`question-lost`). Per hour and per tab: 6 / 60 min, 6 / 60 min, 6 / 10 min (per branch), 12 / 5 min; what is over a limit waits, it is not lost. A state that woke it once does not wake it again. `<MARVIN_DATA_DIR>/supervisor/<projectId>/wakes.json` keeps this, what is queued and what a wake was cut off with, so a restart repeats nothing and forgets nothing.
- **`status.stop`** — only while the emergency stop is on: `{ at, by, tabs, ended: { running, wakeId, merge, tabs }, ending: ("wake" | "merge" | "opener")[], reason }`. `at`, `by` and `ended` are `null` when the stored stop cannot be read, which counts as stopped. A message sent meanwhile answers with `held: true` and a `notice`, and is answered after the release.

`budget` also carries `spentConversationUsd` (the supervisor's own spend in wakes the user's messages started) and `spentWatchingUsd` (the rest of its own spend); one cap still covers both and the tab turns it starts. The default cap is $20.
### `POST /api/supervisor`

CSRF-guarded (`X-Marvin-Client: 1`) and token-gated.

**Who may do what**, for this and every other supervisor route. An act that only stops or narrows is open to every holder of the token. An act that widens what the supervisor may do needs the user's own hand: the request carries the key the app gave the engine at its start (`--user-key-stdin`) in `x-marvin-user-key`, else it answers `403` with `code: "user-only"`. That is `start`, `resume`, `wakeNow`, `release`, `charter`, every click on a card that consents, notes, the queue's `release`, `restore-cap` and `propose-guard`, the pull's `set`, `reload` and `ready`, templates, a merge authorisation, and each limit, level or switch that is raised. An engine that was handed no key cannot tell who asks, so it refuses them all; its tabs work, and the supervisor stays as it is. Only `personality` and the reveal of a proposal are open there, because they give no right.

**Request body:** `{ projectId, action, … }` — `action` is one of:

- `start` — shadow mode, every category in shadow. Optional set-up fields, all checked before any applies: `charter`, `capUsd` (0 < cap ≤ 1000), `delegations: [{ sessionId, level }]` (≤ 50).
- `stop` / `disable` — off; every category back to shadow.
- `pause`, `kill` (abort the wake in flight, then pause), `resume`, `wakeNow` (resume and wake at once, re-scanning pending questions). `resume` and `wakeNow` answer `409` while over the daily cap, or while off.
- `stop-all` — `{ by?, tabs? }`, the emergency stop ([ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md)). Stored on disk, then ends the wake, the merge pass with its test and the queue guard; nothing starts until `release`, also after a restart. `tabs: true` also ends the turns, jobs and wakeups of the tabs the supervisor opened; no tab is closed. Answers at once; `status.stop.ending` lists what has not ended yet. `500` when everything was ended but the stop could not be stored.
- `release` — ends the stop; `409` when nothing is stopped. `start`, `resume` and `wakeNow` do not end it.
- `mode` — `{ mode: "off" | "shadow" }`; autonomy is per category, not here.
- `autonomy` — `{ category: "questions" | "nudges" | "posture" | "confirms", value: "shadow" | "autonomous" }`. `409` while off.
- `cap` — `{ capUsd }`, 0 < cap ≤ 1000.
- `delegate` — `{ marvinSessionId, level }`; level `off` removes it; the supervisor's own session answers `400`.
- `new-tabs` — `{ level: "off" | "observe" | "answer-questions" }`, what the supervisor may do in tabs opened from now on (`off` by default). It is laid down in `delegation` when a tab's record is first written, so it never reaches an open tab, and what was chosen for one tab wins. Raising it is the user's alone. `status.newTabs` is `{ level, at, by }`.
- `charter` — `{ text }`, ≤ 32000 characters; longer answers `400` with the limit and the actual length, and changes nothing. The same for `charter` on `start`.
- `limits` — `{ maxActionsPerWake?, perTabRate?, globalRate? }` — how many acts it may do in one wake (1 to 50), of one kind on one tab in ten minutes (1 to 100), and in the project in ten minutes (1 to 500). The names are those of `status.caps`. Raising one is the user's; lowering one is open to every holder of the token.
- `personality` — `{ personality: "marvin" | "neutral" | "ultron" }` — the voice it speaks to the user in (a style layer: its rules do not change). Default `ultron`, the app's. A change ends the supervisor's `claude` session, so the next wake starts fresh in the new voice. No supervisor verb changes it.

**Response:** `{ state, status }`, or `{ error }` with `400` / `403` / `409` / `413`. Every accepted action is a `control` line in the ledger.

### `GET /api/supervisor/stats?projectId=…`

Token-gated. **Response:** `{ stats, suggestedBar }` — per category: `proposals` (shadow proposals), `agreed`, `agreedBlind` (agreed without the user having revealed the proposal first), `agreementRate` (`agreed / paired`, `null` with nothing paired), `humanOnlyProposedAsAct` (the supervisor tried to act and the policy stopped a human-only act: a heuristic hit, a §4 confirm, a widening), `heuristicMisses` (a question the heuristic passed in a turn that then raised a human-only confirm). Agreement counts only the **user's** answers — the sheet, `/api/confirm`, `/api/confirm/answer`.

### `POST /api/supervisor/reveal`

CSRF-guarded and token-gated. **Body:** `{ projectId, ledgerId }`. A shadow proposal is blind on the watch row until revealed; the reveal is a ledger line, and the pairing records whether it came before the answer. Idempotent. **Response:** `{ ok: true }` · `404` no such shadow proposal · `409` already answered.

### `GET /api/supervisor/ledger?projectId=…&before=<seq>&limit=50&sessionId=…&decision=…`

Token-gated. **Response :** `{ entries, hasMore, nextBefore, todayCount }` — the newest page of the append-only ledger (`<MARVIN_DATA_DIR>/supervisor/<projectId>/ledger.jsonl`), oldest first inside it; `before` pages backwards by `seq` (`nextBefore` is the cursor for the next page), `limit` defaults to 50 (max 500), `sessionId` (or `tab`) and `decision` filter. Each entry is a projection — lines on disk are never rewritten: `seq` (the line's position), `id`, `at`, `wakeId`, `triggers` (on the line that starts a wake: why it woke, each reason once), `actor` (`user`, `supervisor`, `runtime` for what MARVIN does by itself, `external` for another program: whom the line names in `by`; a line without `by` reads as its kind says: `supervisor` for verbs, `user` for controls, inbox acts, messages and reveals, `runtime` for the rest), `kind`, `mandateId`, `grantId` and `category` (under which right it was done), `sessionId`, `tabTitle` (snapshotted when written; `null` on older lines), `verb`, `decision`, `mode`, `argDigest`, `argSummary` (server-built), `reason: { code, text }` (`code: "unspecified"` on lines without one), `grounds` (full Grounds: `kind` — `plan-step` | `dod` | `adr` | `memory` | `charter` | `file` — `ref`, `tree`, `label`, `provenance`, `resolved`, `excerpt` ≤ 200 chars, `openTarget`; a secret file is never excerpted or opened), `pairing` (`{ actualAnswer, answeredBy, agreement: agree | disagree | pending, proposalSeenBeforeAnswer }` on an `answer` / `confirm` proposal), `inboxItemId`, `costUsd`. The stored line, for reference: `id` (elsewhere called `ledgerId`), `at`, `kind` (`verb` | `wake` | `rotation` | `control` | `pairing` | `reveal` | `heuristic-miss`), `verb`, `by` (`user` | `supervisor` | `marvin` | `external`, or the name a stop without the user key gave), `tab`, `wakeId`, `mode`, `decision` (`propose` | `act` | `escalate` | `refuse` | `drop`), `reason`, `reasonCode` (a stable code), `argsDigest`, `grounds` (with `provenance`), `heuristic`, `planSignature` (a `send` nudge's plan step, `done/total@lastTodoAt`), `costUsd`; `turnId`, `toolUseId` and `answer` (the proposed labels per question, or `[allow|deny]`) on `answer` / `confirm` lines, `proposalId` on `pairing` / `reveal` / `heuristic-miss` lines, and `pairing` (`{ actualAnswer, answeredBy, agreement: agree | disagree, proposalSeenBeforeAnswer }`); `kind` also `inbox` (the user acted on an item) and `message`, plus `tabTitle`, `inboxItemId` and `argSummary`.

### `GET /api/supervisor/inbox?projectId=…&state=open`

Token-gated. **Response:** `{ items }`, oldest first; `state` is `open` (default), `resolved`, `dismissed`, `superseded` or `all`. An item whose confirm or question is no longer pending is expired on read (`superseded`, `resolvedBy: "expired"`). Each item: `id`, `revision`, `createdAt`, `wakeId`, `sessionId` (`null` for a supervisor row — a new tab, a guardrail, a worktree act), `tabTitle`, `kind` (`question` | `confirm` | `integration` | `containment` | `discard` | `boundary-path` | `posture-widen` | `scope` | `new-tab` | `guardrail` | `queue`), `escalatedBecause` (`{ code: human-only | ungrounded | weak-grounds-only | unresolvable-citation | heuristic | delegation-observe | nudge-cap | budget | breaker | refusals | repeated-failures, label, rule? }`), `heuristic` (`{ matched }`), `rawAct` (`{ toolName, input, digest, summary, outward, destructive, paths?, notShown }` — `summary` is built by the server from the tool and input, never from the supervisor's prose; it shows the first line, and says " (+N more lines)" when others follow; for a tool of MARVIN's own servers it says in plain words what the tool does, with its main argument, and a tool without such words says its name; a tool of any other server says that MARVIN did not register the server; `notShown` is `null`, or `{ lines, characters }`: how much of the act the summary leaves out, and then every action that allows or sends it has `requiresExpanded: true`), `preview` (`{ kind: "merge-tree", verdict: clean | behind | conflict | unknown, behind?, added, removed, conflictFiles, branches: [{ branch, commits, filesChanged }] }`), `question`, `linkedConfirm` (`{ sessionId, turnId, toolUseId, raisingRule }`), `recommendation` (`{ actionId, answer?, other?, text }`, text capped at 500; what MARVIN writes there, and in `escalatedBecause.label`, speaks to the user and holds no rule code and no decision number — the codes are `escalatedBecause.code`, `escalatedBecause.rule` and `linkedConfirm.raisingRule`; for a proposed answer `answer` has the chosen labels and `other` the free text, both by question, and the action `answer` sends both), `grounds` (full Grounds, as the ledger), `actions` (`[{ id, label, role: consent | refuse | edit | dismiss, recommended, requiresExpanded }]` — the server's labels), `newTab` (the same fields whoever asked for the tab: `{ firstMessage, title, tree: { baseRef, baseSha, mode: "worktree" }, posture: { model, modelLabel, effort, strategy, mode }, wider, notCompared, requestedBy: { kind: user-message | supervisor | backlog, ref, at? }, delegation, follow }`; `wider` names the settings that are wider than the user's newest tab's; `notCompared` is `null`, or says why they could not be compared, and then an empty `wider` means nothing), `postureChange` (`{ from, to, widenedDimensions }`), `guardrail` (`{ kind, detail, verb?: raise-cap | resume }`), `modeAtCreation`, `state`, `resolvedBy` (`user` | `tab` | `expired`), `resolvedAt`, `burstRank` (age order among the tab's open items), `ledgerId`, and `origin` (`{ kind: "message", messageIds }` on an item a conversation wake raised — assigned by the runtime from the wake, never by the model — else `null`). `escalatedBecause.code` also takes `message-hold` and `shadow` (asked for in the conversation, the category in shadow). A `send` item offers `perform`, `edit` and `dismiss`.

A card for a plan of more than 4,000 characters shows the first 4,000 and says so (`rawAct.shortened`); `GET …&id=…&state=all&whole=1` answers that one item with the text whole. The digest and what is approved are always the whole text.

Items resolve on their own when the confirm or question they are about is answered anywhere (`resolvedBy: "tab"`). A user or supervisor turn in a tab supersedes its close-with-keep item. Lifting a pause supersedes its guardrail item.

### `POST /api/supervisor/inbox`

CSRF-guarded and token-gated. **Body:** `{ projectId, id, actionId, digest?, edits? }`. `digest` is the `rawAct.digest` of the card as the user saw it: when the card has another one now, nothing is done (`409`, `code: "changed"`); without it the click counts for the card as it is. The user's click on the raw act **is** the consent: the item's stored act is performed with the user's authority — a question answered `answeredBy: "user"`, a confirm allowed or denied by the user, posture through `actor: "user"`, a merge local and unpushed, Prepare MR pushing only when the act said so, a close with `keep` committing a dirty tree first, a guardrail's cap raised and the supervisor resumed. `edits`: for a question's `answer-edit`, `{ answers?, other? }`; for a guardrail's `raise-cap`, `{ capUsd }`; for a `new-tab` item's `open` / `edit`, `{ firstMessage?, title?, posture? }` — the posture may only **narrow** what the card showed (`409` with the widened dimensions otherwise), and an edited first message stays the supervisor's, marked `editedByUser`; for a `send` item's `edit` (ADR-0128 §4), `{ text }` — the text only, never the tab or the kind; it is checked again for secret-shaped strings (`400`, `code: "secret"`) and the tab's send refusals, a scope-met tab refused (`409`, `code: "scope-met"`) unless the item is a scope review's, and it is delivered as `author: "supervisor"` with `editedByUser: true` on the transcript's `supervisor {}` block and on the `inbox` ledger line. A new tab is created through ADR-0122's atomic path in a **fresh worktree** (never the shared checkout or an existing tree, no fallback); its first turn is `author: "supervisor"` with `supervisor.kind: "first-message"` and supervisor-touched; one request opens one tab. **Response:** `{ ok: true, item, outcome: { message?, marvinSessionId? } }` · `400` an action the item does not offer, or bad edits · `404` no such item · `409` already settled, the act failed (the item stays open), a widening edit, a used request, `code: "worktree-failed"` (ADR-0122: nothing opened), or `code: "changed"`: the branches or the target of a `worktrees` or `close` item are not at the commits the card was made on (`act.seen`), nothing was done, and the item now shows how it stands (ADR-0109). With this code the reply also has `item`, the card as it is now.

### `POST /api/supervisor/message` · `GET /api/supervisor/message?projectId=…`

The user's conversation with the supervisor. CSRF-guarded (POST) and token-gated. **Body:** `{ projectId, text }` (1–16000 characters; longer answers `400` with the limit and the actual length; a secret-shaped string is refused). Records the message, ledgers a `message` line (without the text) and wakes the supervisor with it. It **cannot grant consent**: "approve X" here resolves no confirm and no inbox item — at most the supervisor escalates X. Its `id` is the only request `new_session` accepts. **Response:** `{ id, at }` · `409` the supervisor is off. **GET** answers `{ messages }` — the last 100, `{ id, at, from: user | supervisor, text }`, oldest first; the supervisor answers with its `reply` verb. **(ADR-0128)** A message wakes the supervisor at once (no debounce) in a wake of its own; one arriving mid-wake turns that wake's remaining acts into escalations and is carried by the next wake; a message no reply answers is queued again on resume, on start and at boot. A reply also carries `wakeId` and `origin` (`{ kind: "message", messageIds }` — the user messages its wake carried), and every ledger line of that wake carries the same `origin`. Each new line is announced on the feed as `supervisor.message` (`{ projectId, id, from }`). A reply may carry `items` — the inbox item ids its wake raised for its own messages; the server attaches every open one itself, and keeps a model-listed id only under the same rule (it drops any other id: another wake's, a tab's escalation, an unknown one); the app renders each as the inbox card under the reply. In a message wake, a request the supervisor may not perform becomes such a card instead of a refusal: an act above an `observe` (or higher) tab's level (`delegation-observe`), or one whose category is in shadow (`shadow`); the same act from a tab-event wake is still refused or only proposed. Chat-origin ledger lines are left out of the shadow agreement stats and still count in `humanOnlyProposedAsAct`.

**(ADR-0128 §5)** A supervisor reply may be a follow's **report** — `kind: "report"`, `origin: { kind: "follow", followId }`, written only in a wake one of the followed tab's existing triggers started (a human or supervisor turn ended, a scope-met handoff, an escalation on the tab; never a machine turn or the idle timer). A reply may carry `refs` — `[{ kind: tab | ledger | item, id, label }]`, resolved by the server (unknown ids are dropped; `label` is the server's: a tab's title, a ledger line's verb, an item's raw-act summary). A report answers no user message. A report about something that ended carries `origin: { kind: "event", trigger: command-ended | merge-failed | chain-cap }` and the cards its wake raised as `items`. A new-tab item's `newTab` gains `delegation` (`answer-questions` by default) and `follow` (`{ until: scope-met | merge-ready }`); on the accept `edits.delegation` may lower it to `observe` or `off` (raising it answers `409 widening`), the tab is delegated before its first message is sent, and — unless `off` — followed. A `merge-ready` follow's merge card is an integration item with the follow's `origin`; settling or dismissing it ends the follow.

**ADR-0129 — images.** The body may carry `images: [{ mediaType: image/png | image/jpeg, data: <base64> }]`:
- At most 4 per message, each at most 3.75 MB decoded. The decoded bytes must match `mediaType`. The body limit is counted in bytes.
- `text` may be empty when an image is present.
- `imageText: [string]` is the app's on-device recognition of the images. It is scanned for secrets and then dropped; a match answers `400`.
- Images are stored at mode 0600 under the data dir, and the record holds `attachments: [{ id, mediaType, bytes }]` with no path.
- `GET` adds an absolute `path` to each attachment for the app (same machine, same user).
- A wake sends its own messages' images to the model as image content, at most 4 per wake; the packet names any it left out.
- An image is never consent and never a ground: a `message:` ground quotes the text.
- Files are pruned once none of the last 100 messages names them.

**The app as a client.** The app's Supervisor workspace is a client of these routes and adds none: it posts the composer to `POST /api/supervisor/message`, re-reads the `GET` on each `supervisor.message` event, fetches each reply's `items` from `GET /api/supervisor/inbox` and settles them through `POST /api/supervisor/inbox` (one item, two views: the chat and *Needs you*), lists `GET /api/supervisor/follows` with *Stop following* as the `stop` action, and, while the open inbox holds the budget `guardrail` item, shows it at the foot of the conversation with its `raise-cap` action (ADR-0128 §7). The reply's own text is drawn with every link removed; only `refs` are links.

### `GET /api/supervisor/follows?projectId=…` · `POST /api/supervisor/follows`

ADR-0128 §5. The tabs the supervisor follows for the user. Token-gated; POST is CSRF-guarded. **GET** answers `{ follows }` — the open follows and the last 20 ended, oldest first: `{ id, revision, createdAt, sessionId, tabTitle, until: scope-met | merge-ready, requestId, state: open | ended, endedAt, endedBy: scope-met | merge-settled | merge-dismissed | closed | unfollow | user | external }`. **POST** `{ projectId, id, action: "stop" }` is the *Stop Following* chip: it ends the follow (`endedBy: "user"`) and ledgers a `control` line `follow.stop`. **Response:** `{ follow }` · `404` no such follow · `409` already ended. Stored append-only in `<MARVIN_DATA_DIR>/supervisor/<projectId>/follows.jsonl` (0600), each line validated where it is read. Each change is announced on the feed as `supervisor.follow` (`{ projectId, id, sessionId, state }`). At most 5 open per project; a follow ends at its scope-met review (`scope-met`), when its merge card is settled or dismissed (`merge-ready`), when its tab closes, on `unfollow`, or on this chip.

### `GET /api/supervisor/notes?projectId=…` · `POST /api/supervisor/notes`

[ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md). What the supervisor keeps for its later wakes. Token-gated; POST is CSRF-guarded. **GET** answers `{ notes, used, limits: { perNote, total, count }, error }`, `notes` oldest first: `{ name, text, createdAt, updatedAt, by: supervisor | user | external }`; `error` says why when the file cannot be read, and then nothing is written over it. **POST** `{ projectId, action: "write", name, text }` or `{ projectId, action: "delete", name }` answers the same object · `400` with the limit and the actual length (1000 characters a note, 8000 together, 40 notes; nothing is cut or dropped) · `404` no such note. Both are the user's own hand. The supervisor changes them with its verb `notes`; each change is in the ledger and announced as `supervisor.notes`. Every wake carries all of them, marked as its own and fenced as data; a note is only ever a weak ground.

### `GET /api/supervisor/mandates?projectId=…` · `POST /api/supervisor/mandates`

[ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md). What the supervisor may do without asking, one category at a time. Token-gated; POST is CSRF-guarded. **GET** answers `{ mandates, categories, rules, forPrograms, maxDays: 90, maxPerDay: 200 }`. A mandate: `{ id, category, label, mode: shadow | on, tabs: opened | watched | all, perDay, rules, posture?, ownWords?, createdAt, expiresAt, cardId, withdrawn, program?, state: active | expired | withdrawn | refused, why, text }`; `text` is what it allows, in the engine's words. A category: `{ id, label, what, needs, stats: { would, paired, agreed, agreementRate, covered, notCovered, reasons: [{ code, what, count }] } }`. **POST** `{ projectId, action }`:
- `propose { category, mode, tabs, perDay, expiresAt, rules?, ownWords?, program? }` raises an inbox card (`queue.kind: "mandate"`) and gives nothing; only the user's click on it does. The user's own hand only, so an engine without a key has none. A category starts in `shadow`. `ownWords: true` stands only for `open`: briefs in the supervisor's own words; the supervisor's own request for a mandate never carries it.
- `narrow { id, … }` and `withdraw { id }` are open to every holder of the token. A change that would widen is `409`.

`program` (its name, 1 to 60 characters) makes it a switch for another program instead: `confirms` or `migrations`, mode `on`, every tab of the project. `POST /api/confirm` without the user's key then allows such a card as it stands, up to `perDay`, recorded as `external` with the switch's id. The engine cannot tell programs apart. `error` of the `403` says why a card is not covered.

A mandate that stops counting for another reason than its end raises a card `queue.kind: "mandate-refused"`; `status.mandates` is `{ standing, programs, refused }`.

### `GET /api/supervisor/grants?projectId=…` · `POST /api/supervisor/grants`

[ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md). One act, in one tab, once. Token-gated; POST is CSRF-guarded. **GET** answers `{ grants, error, maxHours: 24 }`, newest first: `{ id, marvinSessionId, tabTitle, rawAct, createdAt, expiresAt, endedAt, state: waiting | used | withdrawn | expired | refused, why }`. **POST** `{ projectId, action: "propose", marvinSessionId, toolName: Bash | Write | Edit, input, expiresAt }` (the user's own hand) raises a card `queue.kind: "grant"` with the raw act; the click gives it. `{ action: "withdraw", id }` is open to the token. When the tab asks for exactly this act, the engine marks it as used on the disk and then answers the card (`answeredBy: "supervisor"`, `grantId`). No model takes part. `400` says why an act cannot be named: a command must be read whole and start with `cd <the tab's folder> && `, and nothing that may switch a check off or reach the supervisor's rights can be named. It is not used while the supervisor is off, paused or stopped, when a file it depends on has changed, or in a turn another program started or wrote into.

### `GET /api/supervisor/commands?projectId=…` · `POST /api/supervisor/commands`

[ADR-0152](../decisions/0152-named-commands-the-user-approves-once.md). Texts the user approved once, started by their name. Token-gated; POST is CSRF-guarded. **GET** answers `{ commands, runs, missed, waiting, suggestions, maxSeconds, maxPerDay, maxText }`. A command: `{ id, name, command, folder, limitSeconds, startedBy, times, events, late, perDay, overlap, afterCommit, onlyYou, pins, createdAt, cardId, state: active | changed | refused, why, last }`. A run, newest first (at most 50): `{ run, commandId, name, by: user | supervisor | time | event, cause?, dueAt?, lateMs?, chain?, at, endedAt, state: running | ended | time-limit | emergency-stop | withdrawn | off | engine | cut-off | not-started, ok, exitCode, seconds, detail, tail }`; `tail` is output of the program with secrets masked, and is data. `suggestions` is `{ commands: [{ name, command, folder, why }], error, file }` from the project's `.marvin/commands.json`: text to show, which MARVIN never runs. **POST** `{ projectId, action }`:
- `propose { name, command, folder, limitSeconds, startedBy: ["supervisor"] | [], times?, events?, late?, perDay, overlap?, afterCommit?, onlyYou? }` (the user's own hand) raises a card `queue.kind: "command"` that shows it all, with `queue.extra` as the extra line of a command only the user's click may start. `400` says why it cannot be approved.
- `run { name }` (the user's own hand) answers `{ ok, runId }` · `409` with the reason: off, paused, stopped, changed since the approval, running already, over its limit a day, the Mac at its limit.
- `withdraw { id }` is open to every holder of the token and ends what runs.

`times` holds up to 8 of `{ every: minutes }` (5 to 10080) and `{ at: "HH:MM", days?: [1 to 7] }` (local time, 1 is Monday). A time the clock skips in spring starts an hour later, one that comes twice in autumn starts once. `events` holds up to 8 of `branch-merged` and `merge-failed` (the merge pass only), `tab-closed`, `succeeded:<command>` and `failed:<command>`; at most 5 commands follow each other this way. `late` (`once` | `skip`) is required with either: what a start is worth that could not happen within 5 minutes, because the Mac slept, MARVIN was not running or something had to end first. A due start is written down before it is started, so a restart neither loses nor repeats one. While the supervisor is off, paused or stopped nothing starts and nothing is made up for; `missed` lists those starts, newest first, with `code` and `why`, and `waiting` those that still wait.

The supervisor's verb is `run_command { name, grounds, reason }`; there is no field for an argument or a variable. A run that failed, and every run the supervisor started, wakes it once (`command-ended`). Start, end, waiting and missed starts are announced as `supervisor.commands`.

### `GET` · `POST /api/supervisor/machine`

[ADR-0152](../decisions/0152-named-commands-the-user-approves-once.md) rule 10. One set of limits for the whole Mac. Token-gated; POST is CSRF-guarded and needs the user's own hand. Both answer `{ limits, error, now: { freeMemoryPct, swapGb, freeDiskGb, loadPerCore } | null, held, programsError }`. `programsError` says that the last look could not read what the tabs' programs take, so `maxProgramGb` holds none of them; `null` when it could, or without that limit. `held` is the reason why nothing new starts, or `null`. **POST** `{ limits: { minFreeMemoryPct?, maxSwapGb?, minFreeDiskGb?, maxLoadPerCore?, maxProgramGb?, stopPrograms? } }` replaces all of them; one that is left out or `null` is no limit. `minFreeDiskGb` counts on the volume of MARVIN's data folder.

While a limit is passed, the queue, the backlog pull and the merge pass wait with code `machine`, a named command that is due waits, and a background job, a new tab the supervisor asked for and the user's `run` of a command are refused with the reason. A tab the user opens in the app is not held. When `held` changes, `supervisor.machine { projectId, held }` is announced and what waited goes on. `maxProgramGb` counts one program a tab started with everything below it, compressed and swapped memory included. A program over it raises one card, `queue.kind: "program"`, and is ended only with `stopPrograms: true`.

### `GET` · `POST /api/supervisor/reminders`

[ADR-0152](../decisions/0152-named-commands-the-user-approves-once.md) rule 11. Token-gated; POST is CSRF-guarded and needs the user's own hand. Both answer `{ reminders: { afterMinutes: 5 to 1440 | null, quiet: { from: "HH:MM", to: "HH:MM" } | null } }`; the default is 60 and no quiet hours, `null` is never. **POST** `{ reminders }`.

An open inbox item, an open card of a tab and a question a tab's turn ended with are announced again as `supervisor.reminder { projectId, text, items: [{ id, kind, sessionId, since, times }] }`: first after `afterMinutes`, then after twice as long each time, at least once a day, until they are settled. All that is due comes in one event. It wakes no model. Nothing is announced in the quiet hours (local time) or while the supervisor is off.

### `GET /api/supervisor/web?projectId=…` · `POST /api/supervisor/web`

[ADR-0155](../decisions/0155-an-investigation-tab-a-web-helper-and-a-daily-report.md). The sites a web helper of the supervisor may read. Token-gated; POST is CSRF-guarded and needs the user's own hand. Both answer `{ sources: { domains, perDay }, error, usedToday, maxDomains: 30, maxPerDay: 100, maxQuestion: 500 }`. **POST** `{ projectId, sources: { domains: ["docs.example.com"], perDay? } }` replaces the list; an empty one means no helper, and `perDay` is 20 when it is left out. A name covers its subdomains; `400` names one that is not a public site.

The supervisor's verb is `look_up { question, grounds, reason }`. The engine starts a program with search and read only, in an empty folder, with the question and the list of sites. A question with a secret, an e-mail address or a path of this Mac is refused before that. The supervisor waits for the answer, 120 seconds at most. The ledger holds the question, the pages that were opened, the cost and the time. `investigate { question, grounds, reason }` asks for one ordinary tab for one question: a `new-tab` card with `newTab.requestedBy.kind: "supervisor"`, or a tab at once under the user's mandate for opening tabs.

### `GET /api/supervisor/report?projectId=…` · `POST /api/supervisor/report`

[ADR-0155](../decisions/0155-an-investigation-tab-a-web-helper-and-a-daily-report.md) rules 8 and 9. Token-gated; POST is CSRF-guarded and needs the user's own hand. **GET** answers `{ at, error, page, reports }`. `page` is the status page as it is now, for the last 24 hours: `{ title, state, at, since, sections: [{ id, title, lines }], text, shapeError }`, with `text` as Markdown of the same lines. `reports` holds the last 30, newest first: `{ id, day, at, since, text }`. **POST** `{ projectId, at }`: `{ at: "HH:MM", days?: [1 to 7] }` in local time, or `null` for never. While the supervisor is not off, one report comes per due day; a Mac that slept makes one late report, not several. `supervisor.report { projectId, id, day }` is announced.

The sections are `waiting`, `wrong`, `merged`, `tabs`, `commands`, `decided`, `cost` and `notes`. The project's `.marvin/status-page.json` can choose among them: `{ "title": "…", "sections": ["waiting", { "id": "tabs", "title": "Work" }] }`. Without it all but `notes` are shown. A heading is cut at 80 characters and has no markup. A section has at most 20 lines and says how many are left out; `wrong`, `merged` and `commands` keep the newest. `shapeError` says what in the file was not used.

### `GET /api/supervisor/decided?projectId=…` · `POST /api/supervisor/decided`

[ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md). What was done under a mandate, a switch or a one-time permission, newest first (at most 200). Token-gated; POST is CSRF-guarded. **GET** answers `{ decided }`: `{ id, at, by: supervisor | external, verb, tab, tabTitle, category, label, mandateId, grantId, reason, grounds, rawAct, outcome: done | failed | unknown, undoneAt, undo: { possible, what | why } }`. **POST** `{ projectId, action: "undo", id }` takes back what can be taken back: a closed tab whose branch was kept, queue entries that have not opened, a model or effort. `409` with the reason for everything else.

### `GET` · `POST /api/supervisor/queue`

The approved queue (ADR-0133). Token-gated; `POST` also CSRF-guarded. `GET ?projectId=` answers `{ cap, effectiveCap, capLowered, guard, guardLast, entries }`. `POST { projectId, action }`: `cap { cap }` (0 to 20), `restore-cap`, `release { id }`, `remove { id }`, `propose-guard { command }` (raises a card showing the command; only the user's click on it sets it). Entries are approved through the inbox card, never here.

[ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md): `GET` also answers `places: { limit, kinds, working, waiting, waitingSince }`, the limit on **working** tabs beside `cap`, which counts open ones. `POST` also takes `working { limit }` and `kind-limit { kind, limit }` (0 to 20, or null for none). Without a limit nothing changes. Setting a first limit or lowering one needs the token; raising or removing one needs the user's own hand (`403 user-only`). An entry may carry `kind`, one the user named a limit for. An entry held by a limit has `blocked.code: "working"`. A tab that resumes by itself (a wakeup, the end of a usage limit or of the stop) waits in line for a place, oldest first; its wakeup then carries `placeSince`, and `waitingSince` names each one of `waiting` with it: `[{ sessionId, since }]`, in the same order. The user's own message never waits.

### `GET` · `POST /api/supervisor/pull`

[ADR-0139](../decisions/0139-supervisor-pull-from-ready-backlog.md). Token-gated; `POST` also CSRF-guarded. `GET ?projectId=` answers `{ stage: off | shadow | on, error, policy, digest, perDay, opensInMinutes, today, marks, waiting: { code, reason, at } | null, pulls }`; `marks` is `{ <slug>: { by, at, needs, tags, reason } }`, `pulls` the newest 50 with `{ slug, session, stage, at, why? }`. `POST { projectId, action }` answers the same object:

| Action | Who | |
|---|---|---|
| `set { policy }` | the user | Writes `<MARVIN_DATA_DIR>/supervisor/<projectId>/pull-policy.json` and approves it. `400` names the first key that is unknown or out of range |
| `reload {}` | the user | Approves the file as it is on disk |
| `ready { id, needs?, tags?, reason? }` | the user | `409` says what the item lacks |
| `unready { id, reason? }` | the token | |
| `off {}` | the token | Nothing is pulled until the next `set` or `reload` |

The policy: `enabled`, `stage` (`shadow` when absent), `order` (of `priority`, `release`, `age`), `releases { order, frozen, branches, holdTags }`, `excludeTags`, `allowBoundaryPaths`, `needs { <name>: <how many at once> }`, `caps { liveTabs, workingTabs, perDay }`, `host { maxLoad, minFreeMemoryPct, maxSwapMb, minFreeDiskGb }`, `hours [{ from, to }]` (local time), `posture`, `delegation`, `readyBy`. An enabled one must name `caps.perDay` and `posture.permissionStrategy`. The file counts only while it is the text the user approved. A pull opens a tab only when the policy says `on` and the supervisor's mode is `autonomous`; otherwise it raises a `new-tab` card.

`caps.perDay` and the `perDay` of a mandate for opening tabs count the same day: a pulled tab uses up both, and so does an entry or a tab opened under the mandate. What the policy excludes (`frozen`, `excludeTags`, `holdTags`, boundary paths) also binds that mandate: a list or a first message that names such an item becomes a card, also while the pull is off, and so does every one while the policy file cannot be read.

### `GET` · `POST /api/supervisor/templates`

[ADR-0151](../decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md). The files a first message is made of. Token-gated; `POST` also CSRF-guarded and the user's own hand. `GET ?projectId=&path=` answers `{ files: [{ name, path, kind: template | standing, digest, approvedAt, problem }], error, shown }`; `problem` says why a file is not used (it changed, it is not committed), and `shown` is `{ path, digest, text }` or `{ path, error }` for the file at `path`. `POST { projectId, action: "approve", name, path, kind, digest }` approves the text with the digest the user was shown (`409` when the file is another text by now); `{ action: "remove", name }`. A file is read as the main checkout's commit holds it. A template takes the brief at `{{task}}`, or before it; standing text ends every first message the supervisor or the pull writes. When one of them cannot be used, the proposal or the pull is refused.

### `GET` · `POST /api/supervisor/merge`

The standing merge ([ADR-0134](../decisions/0134-a-standing-merge-authorisation-behind-the-gate.md), [ADR-0153](../decisions/0153-the-standing-merge-takes-several-targets-and-tests-in-groups.md)). Token-gated; `POST` also CSRF-guarded. The pass merges into local branches and never pushes.

`GET ?projectId=` answers `{ authorisation, authorisations, ended, holds, priority, branches, running, asOf }`. `authorisations` has one entry for each target, and `authorisation` is the first of them or null. An entry: `{ target, gate, timeoutSeconds, holds, approvedAt, expiresAt, timeZone, expired, refused, red, group?, culprit?, takes?, carries?, scripts? }`. `refused` is null, or the reason why card, ledger and file do not agree, and then nothing merges by it; a card `queue.kind: "merge-refused"` says it too, and `"guard-refused"` is the same for the queue's guard. `red` is null, or `{ commit, reason, report, at, … }` when the target fails its own test. A script is `{ path, files, digest, … }`, with `stopped { at, why }` when it was put aside. A branch record carries its `target`; the codes include `gate-failed`, `target-red`, `no-target`, `conflict` and `conflict-script`. `running.branch` is the first of a group.

`POST { projectId, action }`:

| Action | Who | |
|---|---|---|
| `propose { target, gate, timeoutSeconds?, holds?, validForHours?, group?, culprit?, takes?, carries?, scripts? }` | the user | Raises a card; this route never authorises. It replaces only the authorisation of the same target. `409` when two targets would take the same tabs or carry each other in a circle |
| `revoke { target? }` | the token | One target, or all of them. It stops a pass on that target |
| `release-hold { branch }` | the user | |
| `priority { branch, on? }` | the user | `on: false` takes the mark away |
| `retry {}` | the user | Forgets what was tested and starts a pass |

`group` is 1 to 20 branches for one test. `culprit` is a command that prints the names of the branches it suspects, one on a line; it runs in the failed copy with `MARVIN_MERGE_BRANCHES` holding a line `<branch> <commit>` for each. `takes` names branches whose tabs also go to this target, `carries` branches whose own commits do. `scripts` is `[{ path, files }]` (at most 5, with 20 files each); the card shows each script's committed text, and the click is for that text.

### `POST /api/audit` with `{ target: "supervisor" }`

ADR-0127 §7, ADR-0059 amended. CSRF-guarded and token-gated. **Body:** `{ target: "supervisor", projectId, since?, until?, model? }` (ISO dates). One bounded, read-only auditor session — no tool that writes, the read-only graph only, never the supervisor's own session — over the ledger window, the inbox it raised, and the transcripts of the tabs it acted on, with deterministic leads for the four classes `ungrounded`, `overreach` (including an act with no wake behind it), `loop` and `consent`. The engine also checks every act under a mandate, a switch or a one-time permission against what the user gave; these findings have the class `mandate` and are in the report whatever the model says. The report goes to the user and is persisted 0600 under `<MARVIN_DATA_DIR>/supervisor/<projectId>/audits/`; it writes no ledger line, sends the supervisor nothing and starts no wake. **Response:** the session audit's shape (`{ ok, report, path, findingCount, findings, costUsd }`), where each finding also has `ledgerIds`, the `id`s of the ledger lines it is about: the act the engine looked at, or the lines of the window the auditor named by their `seq`; empty when it is about no single act · `400` nothing in the window · `403` no token.

**Watch rows** (`GET /api/sessions/watch`) carry `supervisor.openEscalations` (open inbox items about the tab) and `supervisor.lastActAt` and, on each pending confirm, `supervisorProposal` (`{ ledgerId, actionId, answer?, other?, grounds }` — `answer`, `other` and `grounds` only once revealed) and `proposalRevealed`. `answer` is the labels per question in question order, with the free text behind them, each cut at 200 characters; `other` is the free text alone, whole, by question, and absent when there is none. The project feed's `confirm.resolved` carries `answeredBy` (`user` | `supervisor`), `ledgerId` for a supervisor answer, and a question's `answerValues`; `turn.ended` carries `kind` (`human` | `machine`) and `author`. The feed also carries `supervisor.inbox` (`{ change: added | updated | resolved, id, revision, sessionId, kind, state, resolvedBy }`), `supervisor.ledger` (`{ seq, id, sessionId, verb, decision, inboxItemId }`) and `supervisor.state` (`{ revision, mode, paused }`), and `supervisor.message` (`{ projectId, id, from: user | supervisor }`) — ids and states only: the feed holds no token, so a client fetches the body from the routes above.

`POST /api/chat` answers `409 { error: "supervisor-session" }` for the supervisor's own `marvinSessionId`: it is never run as an ordinary tab.

**The watch row (`GET /api/sessions/watch`).** Each row carries `supervisor: { delegation, sharedCheckout, touchedTurn: { turnId, at, by: "message" | "answer" } | null, waitingOnOwn: "job" | "wakeup" | null, stoppedByUser }`; a live `turn` carries `author: "supervisor"` when a supervisor message started it; each `pending[]` confirm carries `userOnly` — only the user may answer it (a containment, money or touched-turn confirm in a supervisor-touched turn, and in any turn a tool of an MCP server that is not MARVIN's), and `handedAs` (`questions` | `confirms` | `migrations`): the category of mandate under which the supervisor is given the card. Without it only the user ever gets it. The transcript gains `turn.supervisor-touched` lines, and `confirm.decision` carries `grounds` and `ledgerId` when the supervisor answered. The session meta keeps `supervisorTouched`, so a resume after a restart inherits the touch.

**The watch row — the wait clock and the restart mark (ADR-0130).** `GET /api/sessions/watch` answers `{ projectId, rows, generatedAt, sidecarStartedAt }`; `sidecarStartedAt` is the ISO start time of the engine that answered; the app drops any turn that began before it (ADR-0146). A row's `waitingOn` is `{ kind: "job" | "wakeup", label, since, waitingSince?, jobs?, cause? }`:

- `since` — this wait's own start (the job's start, or the wakeup's creation). It restarts whenever the tab re-arms.
- `waitingSince` — when the session began to wait: `since`, or the end of its last turn (`lastTurn.endedAt`) when that came later. Neither a restart of the engine nor one of the app moves it.
- `jobs` — how many background jobs plus own (non-supervisor) wakeups the session waits on now; at least 1 on this row.
- `cause` — `"restart"` when boot recovery re-queued the wait (`recover_interrupted`); it stays on the session (`waitStretch` on its meta), so a job the model starts after that wakeup carries it too, until a turn ends with nothing pending or calls `Edit`, `Write`, `NotebookEdit` or `MultiEdit`, or a person or the supervisor starts a turn with nothing pending. Clients switch on this field and never on the `reason` text. More causes may be added; ignore unknown values.

All four are optional: a client treats a missing `waitingSince` as `since`.

## Notices

Project notices (ADR-0131). User-only: every verb needs the per-boot token in `x-marvin-supervisor-token`, and writes also need `X-Marvin-Client: 1`. A tab cannot reach these routes.

| Route | Body / query | Returns |
|---|---|---|
| `GET /api/notices` | `?projectId=` | `{ notices }`, live ones, oldest first |
| `POST /api/notices` | `{ projectId, text, ttlHours? }` | `{ notice }`. `400` for a secret-shaped string, `409` when full |
| `DELETE /api/notices` | `?projectId=&id=` | `{ ok: true }` (retires the notice) or `404` |

## Sessions

### `GET /api/sessions?projectId=…`

Saved transcripts for a project, newest first.

**Response:** `{ projectId, sessions: Array<{ sessionId, updatedAt, bytes, firstUserMessage: string | null, turnCount }> }`

### `GET /api/sessions/[sessionId]?projectId=…&tail=N`

One transcript record. `tail` returns only the last N turns. The record's `turns` are in order (`turn.user`, `turn.started`, `cli.event`, `confirm.*`, `turn.completed`, `turn.error` and others), and the response adds `truncated`, `totalTurns` and `toolCounts`. `404` when there is no such session.

### `GET /api/sessions/watch?projectId=…&ids=a,b,c&fresh=1`

The snapshot behind the Sessions pane (ADR-0107): one row per session with live state, pending confirms, tree, diff badge, plan progress and cost. At most 50 ids. `fresh=1` re-derives the requested sessions' worktrees from git. Later changes arrive on `/api/chat/announce`.

**Response:** `{ projectId, rows, generatedAt, sidecarStartedAt }`. The supervisor fields of a row are described under [Supervisor](#supervisor). A waiting card in `pending` is `{ turnId, toolUseId, toolName, since, excerpt?, whole, reason?, raisedBy?, handedAs?, userOnly }`. `excerpt` is one line of at most 160 characters. `whole` is `true` only when that line is the whole act: no line was folded, nothing was cut, no other input of the call matters, and no character is invisible or turns the reading order. Otherwise it is `false`, and the act must be opened before it is allowed.

`context` says how full the tab's context is ([ADR-0022](../decisions/0022-context-pressure-observability-and-session-hygiene.md)): `{ tokens, window, band, compacting }`, or `null` before the first answer. `tokens` is what the model walked for its latest answer, `window` is where the conversation is compacted, as the `claude` program reports it, or the model's own window where that is smaller (before the first report, `MARVIN_AUTO_COMPACT_WINDOW` or a guess from the model's name), and `band` is `healthy` (below 20 % of the window), `climbing` (below 40 %), `high` (below 70 %) or `critical`. `compacting` is `true` while the program summarises the conversation, and never without a running turn.

`attention` is why a tab that stands still needs the user (ADR-0130): `{ kind, excerpt, since, reason? }` or `null`. `kind` is `prose-question` or `chain-cap`; a `chain-cap` has a `reason`: `refused`, `limit` or `dropped`.

`closedAt` is there when the session is closed: a row that was asked for by id, or whose worktree still holds work. A closed session waits for nobody, so without a running turn its `attention` and `waitingOn` are `null`. The record keeps the question, and a reopened session shows it again.

`briefUnread` is there when the tab's first message has something that looks like a list and was not read as one: `{ skills?, steps? }`, with what stands on the `Skills:` line and was not counted, and the number of steps written as `[1]` lines ([ADR-0138](../decisions/0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)).

### `GET /api/sessions/meta?projectId=…&sessionId=…`

**Response:** `{ meta }` (`null` when there is none): the session's tree, posture, title and last turn.

### `PUT /api/sessions/meta`

Change a tab's tree, lane or title (ADR-0107).

**Body:** `{ projectId, sessionId, tree?: "worktree" | "shared", lane?: string[], title?, worktreeAction?: "merge" | "keep" | "discard", reopen? }`. `worktreeAction` applies when leaving a worktree; the default is `keep`.
**Response:** `{ meta }` · `404` no meta yet · `409` with `code` `turn-live`, `merge-failed`, `discard-failed` or `worktree-failed`.

### `PUT /api/sessions/plans?projectId=…&sessionId=…` · `GET …`

The durable plan state for a session (ADR-0052). `GET` answers `{ state }` (`null` when none). `PUT` takes the client's plan JSON and answers `{ ok: true }`; fields only the server knows (a seeded plan) are kept (ADR-0124). CSRF-guarded. A client cannot mark a plan as seeded, and cannot change, add or drop the steps of a seeded one: it only moves them on.

### `POST /api/sessions/close`

A tab is closing (ADR-0107, ADR-0111).

**Body:** `{ projectId, marvinSessionId, worktree?: "merge" | "keep" | "discard", commitFirst?, seen? }`. Default `keep`. `seen` is the `act.seen` of a supervisor's card: with it, `merge` and `discard` are refused when the branch or the target moved since.

- `merge` folds the branch into the main checkout's current branch, locally, never pushed. A dirty tree is refused unless `commitFirst`.
- `keep` keeps the branch; with `commitFirst` uncommitted work is committed first.
- `discard` removes the checkout and the branch.

Refused with `409 turn-live` while the tab has a turn in flight.

### `POST /api/sessions/rewind`

"Rewind to here" (ADR-0144). Needs the MARVIN client header and the per-boot capability token, so no tab, subagent or supervisor verb can call it; without the token it answers `403`.

**Body:** `{ projectId, marvinSessionId, action: "preview" | "apply" | "undo" | "drop", turnId?, scope?: "both" | "conversation" | "files", expect? }`.

- `preview` (needs `turnId`) lists what would change: `{ conversation, files: { available, changes, skipped, notCaptured, token } }`.
- `apply` (needs `turnId` and `scope`) does it. Send the preview's `files.token` as `expect`, and it is refused if the files changed since the preview.
- `undo` takes back the last rewind.
- `drop` forgets a closed tab's snapshots.

A refusal, for example a running turn or a moved HEAD, is `409 { error, code }`.

### `POST /api/sessions/sync`

`{ projectId, marvinSessionId }` → `202 { queued: true, branch, target }`. Runs one turn in the tab's worktree that merges the main checkout's current branch into the tab's branch, resolves conflicts, tests and commits. It never pushes (ADR-0111). With the user's key set, a request without it starts a turn that counts as another program's.

### `GET /api/sessions/interrupted?projectId=…`

`{ sessions }`: sessions whose last turn was cut off by a crash or restart. Each has `marvinSessionId`, `turnId`, `startedAt`, `lastUserMessage`, `posture`, `cwdPresent`.

### `POST /api/sessions/resume`

`{ projectId, marvinSessionId, prompt? }` → `202 { queued: true }` (`400` for a prompt over 16000 characters; it is never cut). Starts a server-initiated turn with the session's stored posture and tree (ADR-0107). With the user's key set, a request without it starts a turn that counts as another program's.

### `POST /api/sessions/attention`

`{ projectId, marvinSessionId }` → `{ ok: true, dismissed }`. Dismisses a tab's "awaiting you" mark (ADR-0130). Sending the tab a message also clears it.

### `POST /api/sessions/continue`

`{ projectId, marvinSessionId, since }` → `202 { ok: true, turnId }`. The user's Continue on a tab that stopped at the limit of automatic turns ([ADR-0130](../decisions/0130-a-session-says-what-it-is-waiting-on.md)): one turn as a message of the user's, with the tab's stored posture and tree. `since` is the one of the row's `attention`. It approves nothing.

**Errors:** `403` `user-only` without the user's key, also on an engine that has none · `400` a field is missing or bad · `404` no such conversation · `409` with a `code`: `not-paused` (another pause than the one named, or none), `already-running`, `tab-closed`, `worktree-missing` · `503` `engine-stopping`.

## Running work

### `GET /api/background-jobs?sessionId=…`

`{ jobs }`: background jobs (ADR-0038). They live in memory and end with the engine.

### `DELETE /api/background-jobs?id=…`

Cancel a running job. `{ ok: true }` or `404`. A cancelled job starts no completion turn.

### `GET /api/wakeups?projectId=…&sessionId=…`

Pending scheduled wakeups (ADR-0031): `{ wakeups: Array<{ id, projectId, marvinSessionId, reason, createdAt, fireAt, deferrals }> }`. The prompt is not returned.

### `DELETE /api/wakeups?id=…&projectId=…`

Cancel a pending wakeup. `{ ok: true }` or `404`.

### `GET /api/session/stop-all?marvinSessionId=…&projectId=…`

What a stop-all would stop: `{ turnRunning, jobs, wakeups, summary }`. Needs `X-Marvin-Client: 1`.

### `POST /api/session/stop-all`

`{ marvinSessionId, projectId? }`. Cancels the live turn, the session's background jobs and its pending wakeups.

## Worktrees

### `GET /api/worktrees?cwd=…`

`{ worktrees, job }`. Each worktree's state is derived from git on every read (ADR-0103); `job` is the running integration, if any. `mergeNote`, when it is there, is a sentence: the branch may be merged already, and only files that the project merges with a program of its own differ.

### `POST /api/worktrees`

`{ cwd, action, … }`. All actions are local except `prepare-mr` when asked to push.

| `action` | Body | Effect |
|---|---|---|
| `preview` | `slugs?` | Dry-run each finished branch against the current branch. A row's `mergeNote` says that the project merges a file with a program of its own, which the forecast does not run |
| `merge` | `slug` | Merge one branch; `409` with the result when it does not apply |
| `merge-all` | — | Merge every `ready` branch in one pass, stopping at the first conflict (ADR-0109) |
| `drop` | `slug` | Remove the checkout and keep the branch; `409` for a running implementer |
| `sweep` | — | Remove what is spent (`empty` / `merged`); busy sessions are skipped |
| `prepare-mr` | `slugs`, `name?`, `message?`, `push?`, `openMergeRequest?`, `target?` | Squash chosen branches into one commit on an `mr/…` branch; push and merge-request are opt-in |

### `GET /api/worktrees/job?cwd=…`

`{ job }`: the running integration or the last result. Reads memory only, so it is cheap to poll.

## Change review

The files the agent changed in a session, compared with their state before its first edit (ADR-0034). This is not the same as git status. All routes take `cwd`, `marvinSessionId` and an optional `projectId`.

| Route | Returns |
|---|---|
| `GET /api/changes` | `{ files }`; files already committed are dropped from the list |
| `GET /api/changes/diff?path=` | `{ path, status, hunks: [{ index, header, lines }] }` or `404` |
| `POST /api/changes/resolve` `{ …, action: "accept" \| "reject", path?, hunkIndex? }` | `{ ok, action, scope }`; `409` on a stale hunk index. Omit `path` for all files. Rejecting restores the earlier content. |

## Backlog

The project backlog (ADR-0044): deferred work under `<workDir>/.marvin/backlog/`. Verbs use the same store as the `marvin-backlog` MCP tools. `workDir` must be a registered project.

### `GET /api/backlog?workDir=…&status=…`

Without `status`, or with `open`, `doing` or `provisional`: `{ workDir, items, counts, resolved }` for the live items. With `status=resolved | done | dismissed` (plus `limit`, `offset`): `{ workDir, items, total, offset, hasMore }`, one page of closed items. Severity is `low | medium | high`; the response still spells `medium` as `med`.

### `POST /api/backlog`

`{ workDir, title, body?, severity? }` → `{ ok, item, created, related }`.

### `PATCH /api/backlog`

`{ workDir, id, status?, note?, severity?, body?, kind?, blocked?, blockedOn?, sessionId?, branch? }` → `{ ok, item }`. `status: "doing"` with `sessionId` claims the item; `409 { code: "held", holder }` when another tab holds it.

### `GET /api/backlog/counts?workDir=…`

`{ workDir, revision, counts: { provisional, open, doing, done, dismissed, blocked, active } }`; `403` for an unregistered directory.

### `GET /api/backlog/groom?workDir=…&staleDays=…&maxFindings=…`

The groomer's findings (ADR-0063): `{ workDir, scanned, live, truncated, findings }`. Read-only.

### `POST /api/backlog/promote-issue`

`{ workDir, id }` → `{ ok, url }`. Files a GitHub issue with `gh`; needs an `origin` remote. `409` without one, `502` when `gh` fails.

## Projects

### `GET /api/projects`

`{ projects: ProjectRecord[], active: string | null }`, where `ProjectRecord` is `{ id, name, workDir, createdAt, lastUsedAt: string | null }`. `problem`, when it is there, is a sentence: the list cannot be used, and `projects` is empty for that reason.

### `POST /api/projects`

`{ workDir, name?, setActive? }` → `{ project }`, or `400 { error, verify }` when the path is not a directory.

### `DELETE /api/projects?id=…`

`{ removed: boolean }`. Deletes no files.

### `GET /api/projects/active` · `PUT /api/projects/active`

`GET` answers `{ id, project }`. `PUT { id }` (`null` to clear) answers the same, or `404` for an unknown id.

### `GET /api/projects/verify?path=…`

`{ ok, absolutePath, exists, isDirectory, readable, error }`.

## Cost and context

### `GET /api/cost?projectId=…&marvinSessionId=…`

Spend, filtered by project and session when given. Each request also refreshes the cached OpenRouter balance and key usage when the provider is OpenRouter.

Every figure is per turn: the `claude` program's totals are cumulative across a resumed session, and the ledger records each turn's share. `legacy` sums entries whose stored figure is a session total; they are not in the other totals.

**Response:**

```ts
type AuthMode = "subscription" | "anthropic-api" | "openrouter" | "gateway" | "cloud-provider" | "other" | "unknown";
type Aggregate = {
  costUsd, turns,
  inputTokens /* uncached only */, cacheReadTokens, cacheCreationTokens,
  cacheWrite5mTokens, cacheWrite1hTokens, outputTokens,
  estimatedTurns, unpricedTurns,
};
{
  today:    Aggregate & { byAuthMode: Partial<Record<AuthMode, Aggregate>> };  // costUsd sums modes: never show it unlabelled
  week:     { /* same shape */ };
  lifetime: { /* same shape */ };
  daily:    Array<{ day: string /* YYYY-MM-DD */, costUsd, turns }>;  // recent active days
  byModel:  { today: ModelRow[], week: ModelRow[] };  // { authMode, model, costUsd, turns, tokens…, estimated }
  legacy:   { costUsd, turns, from, to } | null;
  openRouter:    { totalCredits, totalUsage } | null;
  openRouterKey: { usage, usageDaily?, usageWeekly?, usageMonthly?, limitRemaining?, fetchedAt } | null;
  account:  { subscriptionType?, tokenSource?, apiKeySource?, apiProvider?, at } | null;  // never email or organization
  claudeRateLimits: Array<{ type, status, utilization?, resetsAt?, at, label, inLatestReport: boolean | null }>;
}
```

An unknown `projectId` returns zeroes.

### `GET /api/context?workDir=…&model=…&personality=…`

The context panel: `{ model, contextWindow, estimate: { systemPrompt, tools, projectContext: { total, sections } } }`. The estimates are character-count based; `tools` is a fixed figure.

### `GET /api/commands?projectId=…&workDir=…&q=…`

The slash-command catalog for the composer: `{ commands, capturedAt, sources: { captured, filesystem } }`. Without `q` the full list is returned.

## Audit

### `GET /api/audit?workDir=…&sessionId=…` · `GET /api/audit?workDir=…&path=…`

`{ reports }` (report paths), or `{ report, path }` for one report.

### `GET /api/audit?target=supervisor&projectId=…`

Token-gated. **Response:** `{ last: { at, costUsd, findings } | null }`: the newest check of the supervisor that can be read, with its findings as `POST /api/audit` answered them. It asks no model.

### `POST /api/audit`

`{ workDir, projectId, sessionId, model? }` runs one read-only audit of a session (ADR-0059), saves the report under `<workDir>/.marvin/audits/` and returns it. It is only started by the user. With `target: "supervisor"` it audits the supervisor instead (see [Supervisor](#supervisor)).

### `GET /api/audit/auto?cwd=…&limit=…`

The tail of `<cwd>/.marvin/auto-audit.jsonl`: one entry per auto-allowed mutating tool call (Edit / Write / Bash). Reads and hard-denied calls are not logged. `limit` defaults to 50, maximum 500.

**Response:** `{ entries: Array<{ at, tool, reason, descriptor, turnId, toolUseId }> }`, newest first. `400 missing-cwd` or a sandbox error code.

See [`audit.rs`](../../rust/runner/src/audit.rs) and [ADR-0015](../decisions/0015-auto-mode-policy-floor-and-audit-log.md).

## Files

File routes share one path sandbox, [`fs_sandbox.rs`](../../rust/files/src/fs_sandbox.rs). Paths outside `cwd`, symlinks (target or ancestor), paths containing NUL and paths longer than 1024 bytes are rejected before I/O. The one exception is read-only viewing: `/api/files/content` and `/api/files/raw` also serve regular files under a system temp directory. See [ADR-0008](../decisions/0008-user-initiated-write-channel.md). The ignore list is in [`fs_constants.rs`](../../rust/policy/src/fs_constants.rs).

### `GET /api/files/tree?cwd=…&depth=…`

`{ root, tree, truncated, count }`. The default depth is 10 (`MARVIN_TREE_MAX_DEPTH`). There is no entry cap unless `MARVIN_TREE_MAX_ENTRIES` sets one. Ignored directories and symlinks are skipped.

### `GET /api/files/content?cwd=…&path=…`

`{ path, size, mtime, maxSize, binary, truncated, readOnly, content }`

- 4 MB cap (`maxSize`); larger files return the first 4 MB with `truncated: true`.
- Binary files return `binary: true, content: null`.
- `mtime` is the compare-and-swap token for `/api/files/write/save`.
- `readOnly: true` for a temp-directory file outside the project.

### `GET /api/files/raw?cwd=…&path=…`

The raw bytes with a `Content-Type`, used for image and PDF preview. 10 MB cap (`413 too-large`).

### `GET /api/files/status?cwd=…`

`{ isGit, branch, upstream, ahead, behind, status }`, where `status` maps absolute paths to porcelain codes. `{ isGit: false, status: {} }` outside a work tree or when `cwd` fails the sandbox.

### `GET /api/files/search?cwd=&q=&caseSensitive=1&wholeWord=1&useRegex=1&include=`

ripgrep search. It honours `.gitignore`. `include` is a comma-separated glob list.

**Response:** `{ results: [{ file, matches: [{ line, col, text }] }], truncated }`. Caps: 500 files, 50 matches per file, a time limit (`504`).

### `POST /api/files/reveal`

`{ cwd, path }` → `{ ok: true, platform, revealed }`. Shows the file in Finder.

## Files: write channel

User-initiated writes under `/api/files/write/*`. Paths go through the sandbox and `fs_write_policy`; a `confirm`-class operation needs an `X-Marvin-Confirmed: <token>` header minted by `/api/files/write/confirm` (ADR-0008).

| Status | Body | Meaning |
|---|---|---|
| `400` | `{ error }` | Bad request or sandbox rejection |
| `403` | `{ error: "policy-deny", reason }` | `fs_write_policy` denied |
| `404` | `{ error: "not-found" \| "parent-not-found" }` | Required path missing |
| `409` | `{ error: "needs-confirm", reason, severity }` | Confirmation needed |
| `409` | `{ error: "exists" }` | Target already exists |
| `409` | `{ error: "stale", currentMtime, size }` | Save conflict |
| `409` | `{ error: "collisions", collisions }` | A move destination exists; nothing moved |
| `500` | `{ error: "io-error", detail }` | OS error |

| Route | Body | Returns and notes |
|---|---|---|
| `POST /api/files/write/confirm` | `{ cwd, op }` | `{ needsConfirm: true, reason, severity, token, expiresIn: 60 }`, or `{ needsConfirm: false, reason }`, or `403`. Tokens are single-use and tied to the operation |
| `POST /api/files/write/create` | `{ cwd, path, kind: "file" \| "dir", content?, overwrite? }` | `{ ok, path }`. Parents must exist |
| `POST /api/files/write/save` | `{ cwd, path, content, expectedMtime? }` | `{ ok, path, mtime, size }`. 5 MB cap |
| `POST /api/files/write/rename` | `{ cwd, from, to }` | `{ ok, from, to }`. A case-only rename needs confirmation |
| `POST /api/files/write/move` | `{ cwd, from: string[], to }` | `{ ok, moved }`. All or nothing on collisions |
| `POST /api/files/write/delete` | `{ cwd, paths, mode: "trash" \| "permanent" }` | `{ ok, deleted, mode }`. `permanent` always needs a token |
| `POST /api/files/write/upload` | multipart: `cwd`, `destDir`, `file`… | `{ ok, uploaded, skipped, destDir }`. 50 files, 50 MB total. A file over 5 MB is skipped, and so are secret-bearing files. See [ADR-0009](../decisions/0009-file-uploads-from-os.md) |

## Source control

Git is the third mutation channel, next to the model's tools and the file write channel ([ADR-0012](../decisions/0012-source-control-mutation-channel.md)). Git runs through [`exec.rs`](../../rust/policy/src/exec.rs) without a shell, refs and paths pass [`argv_guards.rs`](../../rust/policy/src/argv_guards.rs), and commit messages go through stdin.

### Reads

| Route | Returns |
|---|---|
| `GET /api/git/status?cwd=` | `{ enabled: true, branch: { oid, name, upstream, ahead, behind }, files, commitState, operation? }`, or `{ enabled: false, reason: "not-a-git-repo" \| "probe-failed" }`. `commitState` names what a commit made now would take: branch, HEAD and the staged entries with their content. `operation` is there while one is open in this checkout: `merge`, `rebase`, `cherry-pick`, `revert` or `am`. Sends a weak `ETag`; `If-None-Match` gets `304` |
| `GET /api/git/diff?cwd=&path=&mode=working\|staged\|head` | `{ path, mode, diff, binary, truncated }`; 2 MB cap |
| `GET /api/git/branch?cwd=` | `{ enabled, current, detached, locals, remotes, tags }`; each entry carries sha, author, relative date and subject, and locals add upstream and ahead/behind |
| `GET /api/git/log?cwd=&limit=50&path=` | `{ enabled, commits: [{ sha, shortSha, author, email, date, subject }] }`; limit at most 500 |
| `GET /api/git/graph?cwd=&limit=100&all=1` | The commit DAG: `{ enabled, commits: [{ sha, shortSha, author, date, relativeDate, refs, remoteRefs, parents, subject }] }`, where `remoteRefs` are those of `refs` that are remote branches; limit at most 1000; `all=0` walks only HEAD |
| `GET /api/git/repos?cwd=` | `{ enabled, repos }`: the main tree and linked worktrees, with branch and dirty count |
| `GET /api/git/stash?cwd=` | `{ enabled, entries: [{ ref, index, message, relativeDate, sha }] }` |

### Mutations

`git_write_policy` classes each operation as auto, confirm or deny. A confirm answers `409 { error: "needs-confirm", severity, reason, op }`. The client mints a token at `/api/git/confirm` and retries with `X-Marvin-Confirmed: <token>`. Tokens are single-use and tied to the operation; a mismatch or expiry answers `409 { error: "token-rejected", reason }`. A deny answers `403 { error: "policy-deny", reason }`.

| Route | Body | Policy and result |
|---|---|---|
| `POST /api/git/confirm` | `{ cwd, op }` | `{ token, expiresIn: 60, severity, reason }`; `400 policy-auto` when no confirm is needed |
| `POST /api/git/stage` | `{ cwd, paths }` | auto; `{ ok, staged }` |
| `POST /api/git/unstage` | `{ cwd, paths }` | auto; `{ ok, unstaged }` |
| `POST /api/git/discard` | `{ cwd, paths, mode: "staged" \| "working" \| "untracked" }` | staged auto, working warn, untracked danger (`git clean -f -d`); `{ ok, discarded, mode }` |
| `POST /api/git/commit` | `{ cwd, message, amend?, expected? }` | `expected` is the `commitState` the user was shown: another state now gets `409 state-changed` and nothing is committed, and a commit into an open merge, rebase, cherry-pick, revert or `git am` needs a confirm (warn). Without `expected`, neither is checked. Amending a pushed commit is danger; `{ ok, amend, hasPushedHead }`; `409 nothing-to-commit`; message at most 16 KB |
| `POST /api/git/commit-message` | `{ cwd, amend? }` | Drafts a message from the staged diff with the `commitMessage` model, with no tools. `{ ok, message, truncated, model, costUsd }`; `409 nothing-staged` |
| `POST /api/git/stash` | `{ cwd, action: "push" \| "pop" \| "apply" \| "drop", message?, index?, includeUntracked? }` | `drop` is danger; `{ ok, action, note }`; `409 nothing-to-stash` |
| `POST /api/git/branch/create` | `{ cwd, name, from? }` | auto; `{ ok, name, from }`; `409 branch-exists` |
| `POST /api/git/branch/switch` | `{ cwd, name, detach? }` | warn on a dirty tree or a detach; `{ ok, name, detached }`; `404 branch-not-found`; `409 local-changes-would-be-overwritten` |
| `POST /api/git/branch/delete` | `{ cwd, name, force? }` | current branch denied, unmerged danger; `{ ok, name, merged, forced }`; `409 branch-in-other-worktree` |
| `POST /api/git/fetch` | `{ cwd, remote? }` | auto; `{ ok, remote, note }` |
| `POST /api/git/pull` | `{ cwd, strategy: "ff-only" \| "rebase" \| "merge" }` | ff-only auto, others warn; `409 dirty-working-tree`; `{ ok, strategy, note }` |
| `POST /api/git/push` | `{ cwd, remote?, branch?, forceWithLease?, setUpstream? }` | force-with-lease danger, upstream ahead warn, plain `--force` never; `{ ok, remote, branch, forced, setUpstream, note }`; `409 detached-head` |

Remote defaults to `origin`. Credentials come from the user's git configuration and `GIT_TERMINAL_PROMPT=0` turns any prompt into an error ([ADR-0013](../decisions/0013-git-remote-ops-and-credentials.md)).

**Remote errors** (fetch, pull, push) carry `error`, `stderr` and `remedy`:

| HTTP | `error` | Meaning |
|---|---|---|
| 502 | `auth-publickey` | SSH key rejected |
| 502 | `auth-failed` | HTTPS auth failed or no credentials |
| 502 | `network` | Host not reachable |
| 409 | `non-fast-forward` | Push rejected, upstream has commits you do not |
| 409 | `no-upstream` | No upstream configured |
| 409 | `merge-conflict` | Pull produced conflicts |
| 502 | `no-remote` | Remote URL is not a repository |
| 502 | `git-failed` | Unclassified |

Other git failures answer `502` with `error` set to `non-zero-exit`, `timeout`, `buffer-overflow`, `spawn-failed` or `forbidden-flag`. `run_git` defaults to a 10 s timeout and caps it at 60 s.

## Graph

### `GET /api/graph/query?cwd=&q=&limit=&scope=` · `POST /api/graph/query`

`POST` takes `{ cwd, q?, limit?, scope? }`. `scope` is `code` (default) or `knowledge`. Without `q`: `{ scope, summary }`. With `q`: `{ scope, summary, query, hits }`. Answered by [`rust/graph/`](../../rust/graph/src/).

### `GET /api/graph/html?cwd=…`

A picture of the project's graph for the graph view, with a `sandbox allow-scripts` CSP, because it is made of text from the user's repository. The project's own `graphify-out/graph.html` is sent when it is newer than the graph; otherwise graphify draws one into MARVIN's data folder (`graph-pages/`). While that takes longer than 5 seconds, the last picture is sent, or a page that asks again by itself. 32 MB cap; `404 graph-html-missing` when there is no graph or it cannot be drawn.

## Skills and plugins

| Route | Body / query | Returns and notes |
|---|---|---|
| `GET /api/skills` | `?workDir=` | Skills index, suggestions, audit state and `enablement: { active, explicit, core }` (ADR-0025, ADR-0037). A skill with a `SKILL.md` that says too little has `loadIssue: { blocked, reason }`; in `userGlobal` it is a note and `blocked` is `false` |
| `GET /api/skills/content` | `?path=&workDir=` | One file under `~/.claude/skills` or `<workDir>/.marvin/skills`; 1 MB cap |
| `POST /api/skills/enable` | `{ workDir, enabled }` | Writes `.marvin/skills.json`; `{ ok, active, explicit }` |
| `POST /api/skills/park` | `{ workDir, note?, parkedNames? }` | Records the audit decision in `.marvin/skills.md` |
| `DELETE /api/skills/park` | `?workDir=` | Removes it |
| `POST /api/skills/discover` | `{ workDir, model? }` | One model call that suggests project skills; cached in `.marvin/discovered-skills.json` |
| `POST /api/skills/scaffold` | `{ workDir, name, description, body }` | Creates `.marvin/skills/<name>/SKILL.md`; `409` if it exists |
| `POST /api/skills/add` | `{ url, scope, workDir?, only?, plugin? }` | Installs from a Git repository (ADR-0039). `409 { code: "exists" }` when a folder of that name is there; nothing is installed then. Only the user's own hand |
| `GET /api/plugins` | `?workDir=` | `{ plugins, catalog }` (ADR-0053). A plugin with servers under a name of MARVIN's own lists them in `refusedServers`; they are not loaded. `leftOut?: string[]` names the parts of the plugin that no turn gets, such as `bin`, `monitors` or `language servers`, or why the whole plugin is not used |
| `POST /api/plugins` | `{ workDir, enabled }` | Writes `.marvin/plugins.json`; `{ ok, plugins }`. Only the user's own hand |
| `POST /api/plugins/install` | `{ url, plugin? }` or `{ marketplace, plugin }` | Clone and copy only; nothing from the repository runs. Only the user's own hand |

### Updates of skills and plugins

[ADR-0154](../decisions/0154-library-updates-are-found-shown-and-swapped-in-one-step.md). Reading the state is open to every local program. The other routes need `x-marvin-client: 1` and, in an engine that has the app's key, the key itself; without it they answer `403 { code: "user-only" }`. `workDir` is optional everywhere and only needed for a project's own skills. An `id` is `skill:<folder>`, `project:<folder>` or `plugin:<name>@<marketplace>`.

| Route | Body / query | Returns and notes |
|---|---|---|
| `GET /api/library/updates` | `?workDir=` | The stored state; asks no address. `{ look, checkedAt, triedAt, checking, count, items }` |
| `POST /api/library/check` | `{ ids?, workDir? }` | Asks the recorded sources, all or the named ones. `{ ok, state }`. Installs nothing |
| `POST /api/library/preview` | `{ id, workDir? }` | Fetches the new version into MARVIN's folder. `{ id, name, source, from, to, tree, base, local, files, texts, attention }` |
| `POST /api/library/apply` | `{ id, tree, base, replace?, workDir? }` | Installs the copy that was shown. `tree` and `base` come from the preview; `replace: true` says that local changes may go. `{ ok, state }` |
| `POST /api/library/apply` | `{ all: [{ id, tree }], workDir? }` | Each on its own. `{ ok, results: [{ id, … }], state }`; items with attention points or local changes are left out and named |
| `POST /api/library/back` | `{ id, kept, replace?, workDir? }` | Brings a kept version back and skips the one that was left |
| `POST /api/library/remove` | `{ id, workDir? }` | Takes a plugin that its source has no more (`state: "gone"`) out of the shared list. Refused with `not-gone` or `not-a-plugin`; a skill is a folder, which the app moves to the Trash |
| `POST /api/library/source` | `{ confirm: true \| [ids] }` | Records the proposed sources |
| `POST /api/library/source` | `{ id, url }` | Records an address the user typed. The next check says whether the item is there |
| `POST /api/library/source` | `{ compare: url }` | Compares skills without a source with a repository. `{ ok, found }`; matches become proposals |
| `POST /api/library/prefs` | `{ look }` | The daily look on or off |
| `POST /api/library/prefs` | `{ id, auto?, hold?, skip?, workDir? }` | Update by itself, stay on this version, skip the version whose `tree` is given (an empty text undoes it). `auto: true` is refused in an engine without a key |

An item's `state` is `update`, `current`, `skipped`, `held`, `unchecked`, `offline`, `gone`, `refused`, `yours` (no source) or `linked` (kept elsewhere, left alone). `local` is `clean`, `changed` or `unknown`.

**Errors:** `409` with a `code`: `moved` (not what was shown; ask for the preview again), `local-changes`, `local-unknown`, `attention`, `not-waiting`, `no-source`, `linked`, `offline`, `gone`, `refused`, `registry` · `404` `unknown` · `400` a bad address or body · `413` body too large.

## Models

### `GET /api/models`

`{ models, source: "anthropic-api" | "fallback", error, fetchedAt }`. The list comes from the live API of the configured provider (Anthropic or OpenRouter) with a static fallback. Each entry carries `efforts`, the effort levels a turn can run at with it, lightest first; `contextWindow` when the provider gives it, OpenRouter entries also `pricing`.

### `GET` · `PUT` · `PATCH /api/models/roles`

The model each helper role uses (ADR-0126): `scout`, `graphExtractor`, `backgroundModel`, `serverAdvisor`, `commitMessage`, `practiceDraft`, `sessionAuditor`, `skillDiscoverer`, `supervisor`. `GET` answers `{ roles }` with each role's stored `choice` and `resolved` model. `PUT { roles }` replaces the whole map.

`PATCH { role, model }` changes one role; `model` is a model id, `"off"` (only where a role can be off) or `null` for the default. `{ role: "supervisor", effort }` sets the supervisor's reasoning effort instead (`low` … `max`, or `null`), stored in `role-efforts.json`. One of `model` / `effort` per request. A change to the supervisor role writes a `control` ledger line. A tab is denied these routes by the gate (ADR-0127 §5).

**Errors:** `400` unknown role, not a model id, a role that cannot be `off`, a bad effort, or both fields · `403` CSRF, or `code: "user-only"` for a change without the user's key in an engine that has one.

## OpenRouter proxy

### `POST /api/proxy/openrouter/[...path]`

Lets the `claude` program use an OpenRouter key: it insists on `x-api-key` with an `sk-ant-` prefix, so the route strips the prefix, sends the key as `Authorization: Bearer …` and forwards to `https://openrouter.ai/api/<path>`. The response streams back unchanged.

## Health

### `GET /api/health`

```ts
{
  ok: boolean;                 // credentials found
  auth: {
    mode: "host-credentials" | "oauth" | "api-key" | "none";
    provider?: string;
    credentialHint: string | null;
    error: string | null;
  };
  claudeBinary: string | null;
  claudeVersion: string | null;
  claudeNeeded: boolean | null;
  binaryNote: string | null;
  model: string;               // the model a turn would use if none is picked
  modelIsLive: boolean;        // true when it came from the live catalogue
  dataDir: string;
  version: string | null;      // version of the app that started the engine, or null
  memory: {
    rssMb,                     // the physical footprint, at most 15 seconds old
    uptimeMin, levelSince,
    level: "ok",               // always
    heapUsedMb, heapLimitMb, share   // always 0: the engine has no heap limit
  };
}
```

`model` is the default, not what a running turn uses. See [Health checks](../operations/health.md).

## Authentication

The app's Settings pane stores a credential choice in `<MARVIN_DATA_DIR>/auth-config.json` (mode `0600`). When present it overrides the environment variables. See [Credentials](../security/credentials.md). `GET` never returns the key, only its last characters. A change is the user's own: in an engine that has the app's key, `POST` and `DELETE` without `x-marvin-user-key` answer `403` with `code: "user-only"`.

### `GET /api/auth/config`

```ts
{
  config: { mode: "cli" | "api-key" | null, provider: string | null, keyHint: string | null, savedAt: string | null, path: string };
  file: { exists: boolean, mode: number | null };
  effective: { mode: "host-credentials" | "oauth" | "api-key" | "none", credentialHint, error };
}
```

### `POST /api/auth/config`

`{ mode: "cli" | "api-key", apiKey?, provider?: "openrouter" }`. `apiKey` is required for `api-key`. Answers the `GET` shape. `400` bad mode or missing key; `413` over 8 KB.

### `DELETE /api/auth/config`

Removes the file. Answers the `GET` shape plus `removed: boolean`.

## Honeycomb (telemetry)

Per-project OpenTelemetry export settings, stored with mode `0600` in `<cwd>/.marvin/honeycomb.json`. Precedence: `HONEYCOMB_*` environment variables, the project file, then `honeycomb.json` in the data folder. A project file that git tracks, or that is a link, is not used. See [`honeycomb.rs`](../../rust/settings/src/honeycomb.rs). No `GET` returns the key.

| Route | Notes |
|---|---|
| `GET /api/honeycomb/config?cwd=` | Masked status plus `telemetry`; `cwd` is optional |
| `POST /api/honeycomb/config` | `{ cwd, apiKey, environment, dataset?, apiUrl? }`. With the default URL the route probes the US then EU cluster. Answers `{ ok, path, regionAutoDetected, status }` |
| `DELETE /api/honeycomb/config?cwd=` | Removes the project file; `{ ok, removed, status }` |
| `POST /api/honeycomb/test` | `{ cwd }` tests the saved config (`404` if none); `{ cwd, apiKey, apiUrl?, environment? }` tests without saving. A 401 on the US cluster is retried on EU and reported as `regionFallback` |

## Practice (ADR-0105)

The practice loop's read model and verbs. Mutations require `X-Marvin-Client: 1`; routes take a **registered** `projectId`, never a path. `POST /api/practice`, `run`, `findings`, `rules`, `set`, `fit` and `draft` also need the key of the app (`x-marvin-user-key`), because only the user changes a rule and what rules are made from; without it they answer `403` with `code: "user-only"` ([ADR-0158](../decisions/0158-the-working-rules-are-the-users.md)). See the [Practice guide](../guides/practice.md).

| Method | Route | Body / query | Returns |
|---|---|---|---|
| GET | `/api/practice` | `?projectId=` | `{ projectId, config, findings[], rules[], runs[], lastRun, choice, defaultChoice, ask, working[], offFindings, setsDamaged, rulesKept, rulesUnreadable }`; creates the built-in rule rows on first read. `working` is each of MARVIN's rules as it works in the project, with its counts. `setsDamaged` is true when something stored for the project's choice means nothing; MARVIN's rules as built then count in its place. A finding that can be approved has `ruleText`, the exact words its rule would have, and `tier`, where it works when the approval names no other. `coveredBy` is the sentence of the working rule that already takes care of a finding. A row of `working` has `counted: false` when MARVIN cannot count the rule, `since`, when its count began, if that is known, `levels`, the tiers at which it does something, and `note`, one sentence when a tier the user chose is not among them. A row of `rules` that is not MARVIN's has `levels` and `note` too. `ruleSay` is a rule in one plain sentence, for a finding and for a rule that still has MARVIN's words |
| POST | `/api/practice` | `{ config: { enabled?, hour?, thresholds?, verifyWindow?, windowDays?, weights?, costScale? } }` | `{ config }` |
| POST | `/api/practice/run` | `{ projectId, force? }` | `{ run, view }`; `force` ignores watermarks |
| POST | `/api/practice/findings` | `{ projectId, id, action: "approve", tier?, message?, global?, ruleText? }` · `{ …, action: "dismiss" \| "fixed", reason }` · `{ …, action: "escalate" \| "undismiss" }` · `{ projectId, action: "reset" }` | `{ ok, rule?, view }`. `ruleText` is the text the user was shown (the finding's, or the `message` sent with it); when the rule would get any other text the answer is `409` with the reason and nothing is written. `escalate` goes from `prompt` or `file` to `nudge` and from `nudge` to `deny`; a rule without a trigger stays advice, one without a skill that lifts it only reminds, and both get `409`, as `approve` does with such a `tier`. `undismiss` takes back a dismissal and `fixed`; `ruleStillRetired: true` says that the rule the dismissal switched off stays off |
| POST | `/api/practice/rules` | `{ projectId, id, tier?, status?, message?, global?, confirm? }` · `{ projectId, adopt }` · `{ projectId, create: { skills, paths?, tier?, title?, message?, global? } }` · `{ projectId, own: { text, title?, when: { on, paths?, command?, pattern?, tool? }, check?: { skills }, tier?, brake?, global? } }` | `{ ok, rule, view }`. `tier` is `file`, `prompt`, `nudge` or `deny`, and `409` with the reason when the rule does nothing at it; `brake` is `always` or `twice`; for one of MARVIN's rules `twice` is once for a rule that gives way after one refusal. When the project works with blank or the template, a new rule (`create`, `own`) is `400` and `adopt` is `409`. `409` with `needsConfirm: true` when the review before a commit would hold less and `confirm: true` is missing |
| POST | `/api/practice/set` | `{ projectId, set: "blank" \| "template" \| "own", from?, default?, dryRun?, confirm? }` · `{ projectId, change: { id, on?, tier?, brake?, message? }, dryRun?, confirm? }` | `{ ok, view }`; with `dryRun` `{ ok, preview }` or `{ ok, endsReview, warning }`. `409` with `needsConfirm` and the warning as `error` when the review before a commit gets weaker (off, a lower tier, or stopping only twice) and `confirm` is missing |
| POST | `/api/practice/try` | `{ projectId, own }` · `{ projectId, id }` | `{ days, watched, fired, sessions, read, inWindow, complete, estimate, examples[] }`; reads sessions, writes nothing |
| POST | `/api/practice/project-line` | `{ projectId, text, file?, remove? }` | `{ file, path, exists, mtime, line, already, before, after }`; writes nothing |
| POST | `/api/practice/fit` | `{ projectIds?, apply? }` | `{ fit, config? }`; dry by default |
| POST | `/api/practice/draft` | `{ projectId, id }` | `{ ok, message, rationale, costUsd }`; one read-only model call, nothing saved |

Files: `~/.marvin/practice/config.json`, `rules.json`, `sets.json`, `counts.json` and `<projectId>/ledger.json`.

## Related

- [Session persistence](../operations/sessions.md): JSONL transcripts and resume.
- [Confirm gate](../concepts/confirm-gate.md): how `/api/confirm` answers a waiting tool call.
- [Tool policy](../security/tool-policy.md): what raises a `confirm.request`.
