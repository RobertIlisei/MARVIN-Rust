# HTTP API

The sidecar's routes are Next.js route handlers under `sidecar/src/app/api/`. The client is the native macOS app. The default port is `3030`. There is no user authentication: the sidecar is meant for loopback only and treats a caller as the logged-in user. The supervisor and notice routes also need a per-boot token.

Conventions:

- **Content-Type**: `application/json` unless noted. SSE streams use `text/event-stream`.
- **Errors**: `{ error: string }` with a 4xx or 5xx status.
- **SSE events**: `event: <name>\ndata: <json>\n\n` framing.
- **CSRF guard**: every mutating route (`POST` / `PUT` / `PATCH` / `DELETE`) requires the header `X-Marvin-Client: 1`. It also rejects an `Origin` (or `Referer`) that is not `localhost`, `127.0.0.1` or `[::1]`, and a `Sec-Fetch-Site` other than `same-origin` or `none`. Failures answer `403` (`csrf-guard`, `csrf-guard-origin`, `csrf-guard-fetch-site`). `GET` routes are not guarded, except `GET /api/session/stop-all`. The OpenRouter proxy runs only the origin checks, because its caller is the CLI subprocess. See [`sidecar/src/lib/csrf.ts`](../../sidecar/src/lib/csrf.ts) and [ADR-0009](../decisions/0009-file-uploads-from-os.md).

Sections: [Chat](#chat) · [Confirm gate](#confirm-gate) · [Session posture](#session-posture) · [Supervisor](#supervisor) · [Notices](#notices) · [Sessions](#sessions) · [Running work](#running-work) · [Worktrees](#worktrees) · [Change review](#change-review) · [Backlog](#backlog) · [Projects](#projects) · [Cost and context](#cost-and-context) · [Audit](#audit) · [Files](#files) · [Source control](#source-control) · [Graph](#graph) · [Skills and plugins](#skills-and-plugins) · [Models](#models) · [Health](#health) · [Authentication](#authentication) · [Honeycomb](#honeycomb-telemetry) · [Practice](#practice-adr-0105)

## Chat

### `POST /api/chat`

Start a turn. The Agent SDK's events stream back as SSE.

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

`message` and `cwd` are required. `cwd` must be a registered project or one of its registered worktrees. The other fields are optional:

| Field | Meaning |
|---|---|
| `model`, `advisorModel` | Explicit body values win, then `runtimeMode`, then the default model. See [advisor strategy](../concepts/advisor-strategy.md#resolution-order). In `plan` mode the turn runs on the advisor model when one is set. |
| `mode` | `agent` (default), `plan` or `ask` (ADR-0036). |
| `permissionStrategy` | `auto` (default), `gated` or `full`. |
| `thinkingMode`, `advisorThinkingMode` | Reasoning effort. The executor default is `high`; the advisor follows the executor when unset. |
| `playwrightEnabled` | Attach the Playwright MCP server (ADR-0045). |
| `planContext` | Snapshot of the active plan, added to the SDK prompt only, never stored. |
| `tree`, `lane`, `sessionTitle` | Read on the first message of a session: `tree` is `worktree` or `shared`, `lane` is path prefixes for a shared tab, `sessionTitle` names the branch (ADR-0107). |
| `sessionId` | An SDK session id to resume. Normally omitted; the sidecar looks it up from the transcript. |
| `resetSdkSession` | Start a fresh SDK session and keep the transcript. |
| `skipProjectContext` | Skip project-document injection. |
| `postureRevision` | The last posture revision the client has seen (see [Session posture](#session-posture)). |
| `author`, `supervisor` | A supervisor message, see below. |

**Responses:**

- `text/event-stream` for a started turn.
- `202 { injected: true, code: "injected-into-turn", turnId }` when the message was handed to the running turn (ADR-0076).
- `202 { queued: true, code: "queued-behind-turn", depth, turnId, reason }` when it waits for the running turn (ADR-0069). A human message is never refused because a turn is running.
- `409 { code: "worktree-missing" | "worktree-failed" }`, `409 { error: "supervisor-session" }`, or `400 { code: "invalid-cwd" }`.

| Event | Payload | When |
|---|---|---|
| `turn.started` | `{ turnId, marvinSessionId, projectId, model, advisorModel, mode, permissionStrategy, thinkingMode, cwd, tree, … }` | Turn begins |
| `turn.user` | `{ message, turnId }` | A message was injected into the running turn |
| `cli.event` | the SDK message | Every Agent SDK event |
| `confirm.request` | `{ turnId, toolUseId, toolName, input, … }` | The gate wants an answer |
| `worktree.finished` | implementer branch details | An implementer finished (ADR-0103) |
| `turn.completed` | `{ sessionId, durationMs, costUsd, tokenUsage, marvinSessionId, turnId }` | Turn finished |
| `turn.error` | `{ error, cancelled?, interrupted?, code?, cancelledBy? }` | Turn failed or was stopped |

**Worktree refusal: `409 { error, code: "worktree-failed", reason, hint }`.** A new tab that wants its own worktree (the default in a repository with a commit, or `tree: "worktree"`) and whose worktree cannot be created or prepared (full disk, free space below `MARVIN_WORKTREE_MIN_FREE_GB`, default 10 GB, or a failing `git worktree add`) is refused **before** any session meta or transcript is written. It is never run in the shared checkout; pass `tree: "shared"` to ask for that ([ADR-0122](../decisions/0122-a-tab-gets-its-worktree-or-is-refused.md)). `PUT /api/sessions/meta` answers the same 409 when a switch to a worktree cannot be made.

Closing the SSE connection does **not** cancel the turn (see [Sessions](../operations/sessions.md)). Use `POST /api/chat/cancel`.

**A supervisor message — `author: "supervisor"`** ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) §5, milestone 3). Needs the per-boot token in `x-marvin-supervisor-token` (`403` without it); any other `author` than `user` / `supervisor` is a `400`. Body: `{ author: "supervisor", message, projectId, marvinSessionId, supervisor?: { kind: "nudge" | "instruction", grounds?: [{ kind, ref }] } }` — an existing tab only. It takes the same server-side send path as the supervisor: the message is wrapped in an envelope that names the sender, recorded as `turn.user` with `author: "supervisor"` and `supervisor: { kind, ledgerId, grounds }`, and starts a `machine` turn (`turn.started.author: "supervisor"`) in the tab's stored posture, mode included, which is **supervisor-touched**: every human-only act in it raises a confirm only the user can answer, in every posture. It never injects into or preempts a live turn — it waits for it — and a user message preempts the turn it starts (ADR-0069). **Response:** `202 { ok: true, queued }` (no SSE; the turn announces itself on the feed), or `409 { error, detail }` with `error` one of `stopped` (the user stopped the tab), `waiting-on-own` (its own job or wakeup is pending), `shared-busy` (another session is working in the shared checkout), `secret` (a secret-shaped string), `closed`, `no-session`, `worktree-missing`, `supervisor-session`, `empty`, `too-long`. A queued message is checked again when it fires and dropped — with a ledger `drop` line — if the tab was stopped, put to waiting or closed meanwhile, the supervisor paused, or the tab stayed busy through every deferral.

### `POST /api/chat/cancel`

Abort an in-flight turn.

**Request body:** `{ marvinSessionId, source? }`
**Response:** `{ cancelled: boolean }`

### `GET /api/chat/resume?marvinSessionId=…`

Attach to a turn that is already running. The stream starts with `resume.attached { marvinSessionId, turnId, startedAt, ended }`, replays confirms that are still pending as `confirm.request`, then follows the turn. Returns `204` when there is no live turn; the client then reads the transcript.

### `GET /api/chat/announce?projectId=…`

One long-lived SSE stream per loaded project (ADR-0043). It sends `announce.attached` on connect and a heartbeat every 25 s. It never starts or changes a turn. It carries ids and states, not content:

- `turn.registered`, `turn.ended` (a turn, including server-started ones, began or ended)
- `confirm.pending`, `confirm.resolved`
- `session.tree`, `session.activity`, `session.closed`, `session.posture`
- `turn.supervisor-touched`
- `supervisor.state`, `supervisor.inbox`, `supervisor.ledger`, `supervisor.message`, `supervisor.follow`, `supervisor.queue`, `supervisor.merge`
- `backlog.changed { projectId, revision, reason: "snapshot" | "change", counts }`: once right after attach, then one per debounced change (300 ms quiet, 1.5 s maximum wait) of the project's `.marvin/backlog/`

## Confirm gate

### `POST /api/confirm`

Answer a pending confirm card.

**Request body:** `{ turnId, toolUseId, decision: "allow" | "deny", message?, updatedInput? }`. `message` is shown to the model on a deny. `updatedInput` replaces the tool input on an allow; without it the original input is used.
**Response:** `{ ok: true, decision }` · `400` missing fields · `404` no such pending confirm.

The server resolves the pending entry in [`confirm-registry`](../../sidecar/packages/runtime/src/confirm-registry.ts), which settles the SDK's `canUseTool` promise.

For an **AskUserQuestion** decision (ADR-0040) an `allow` **must** carry `updatedInput.answers` (keys are the pending question texts, values are strings, at least one non-empty), or it answers `400` and the question stays pending (ADR-0127 milestone 2). `questions` is taken from the registry, not the caller. These confirms have no auto-deny timeout. Every decision is recorded on the transcript as `confirm.decision` with `answeredBy: "user"`.

### `POST /api/confirm/answer`

Answer a pending AskUserQuestion by label, so no caller hand-builds `updatedInput` ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) §9). CSRF-guarded; user authority only.

**Request body:** `{ marvinSessionId, toolUseId, answers?: { [questionText]: label | label[] }, other?: { [questionText]: string }, turnId? }`.
**Response:** `{ ok: true, updatedInput }` — built exactly as the native sheet builds it (`AskQuestionSheet.swift`): every question keyed by its full text, picked labels in option order then the trimmed "Other" text, joined with `,`; an unanswered question is `""`; the original `questions` echoed. A single-select takes one answer (an option or "Other", not both).
**Errors:** `400` an unknown label (the message lists the valid ones), a question that was not asked, no answer, or a confirm that is not a question · `409` no live turn, a `turnId` that disagrees with the session's live turn, or already answered · `403` CSRF.

## Session posture

### `PUT /api/sessions/posture`

Change a tab's posture without sending a turn ([ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md) §9, ADR-0108 amendment). CSRF-guarded.

**Request body:** `{ projectId, marvinSessionId, posture: { model?, thinkingMode?, permissionStrategy?, mode? }, actor?: "user" | "supervisor", grounds? }`.
**Response:** `{ posture, postureRevision, postureSource, changes, liveApplied }` — `changes` lists each field with its direction (`narrow` / `widen` / `same`); `liveApplied` names the fields that reached a live turn.

- **No turn is sent.** The session meta is written with `postureRevision` (+1) and `postureSource`, and `postureOverride` holds the fields set here.
- **The app's next post does not undo it.** `POST /api/chat` keeps the held fields over the posture a client posts until the client sends `postureRevision` back (watch rows carry it as `postureRevision`, with `postureSource`; a client cannot acknowledge a revision the server never issued). The held fields and their source are recorded on the turn's `turn.started`. A session that never used this route behaves as before.
- **The supervisor narrows only; the user may also widen (since milestone 6).** A `supervisor` widening answers `409` with `widened` naming the dimensions, is ledgered as an escalation, and changes nothing. A `user` widening is accepted: the app now adopts an API-set posture within one feed event and echoes its revision, so the change is not hidden from the toolbar. It reaches the next turn, never a live one (`liveApplied` carries narrowings only). `postureBeforeSupervisor` on the session meta keeps, per field, what the supervisor narrowed away; a field the user sets drops out. `postureSetAt` records when the route last changed the posture. A tab cannot call this route: `sessions` is a control path the gate denies to tab tool calls (ADR-0127 §5).
- **Announced.** Every stored change emits `session.posture` (`{ marvinSessionId, projectId, postureRevision, postureSource }`) on the project feed — ids and the revision only. The app re-reads the watch rows on it and adopts the posture (ADR-0108 amendment, milestone 6).
- **A narrowing reaches a live turn** at its next tool call (strategy and mode); a model or effort change applies from the next turn. Queued, wakeup, job-completion and resume turns run the narrower of what armed them and what the tab holds now.
- **Orders:** strategy `full` > `auto` > `gated`; mode `agent` > `plan` / `ask`, with Plan ↔ Ask judged by the cost of the model each runs on (Plan runs the advisor); effort `max` > `xhigh` > `high` > `medium` > `low`; a model narrows only when the active catalogue knows it costs no more — an unpriced model is a widening.
- **`actor: "supervisor"`** needs the per-boot token (`x-marvin-supervisor-token`) and is ledgered with the given grounds: a narrowing as a performed act, a widening as an escalation.

**Errors:** `400` invalid patch or actor · `403` CSRF or a missing token · `404` unknown session · `409` a supervisor widening (`{ error, changes, widened }`).

## Supervisor

[ADR-0127](../decisions/0127-a-supervisor-session-oversees-the-tabs.md). Ships off; starts in shadow (proposes, performs nothing). From milestone 4 the user switches **autonomy per category** — `questions` (`answer`), `nudges` (`send`, `cancel`), `posture` (`set_posture`, narrowing only), and from milestone 5 `confirms` (`confirm`, ordinary gated cards in `answer-confirms` tabs). What the supervisor may not do becomes an item in the escalation inbox; the user's click on the raw act there is the consent. Every route needs the per-boot capability token in `x-marvin-supervisor-token`, read from `<MARVIN_DATA_DIR>/supervisor/token` (0600, minted at boot). Without it: `403`. A tab's model cannot reach these routes — the gate denies a tab tool call that names MARVIN's control API.

### `GET /api/supervisor?projectId=…`

**Response:** `{ state, status }`.

- **`state`** — `mode` (`off` | `shadow` | `autonomous`, derived: autonomous when any category is), `autonomy` (`{ questions, nudges, posture, confirms }`: `shadow` | `autonomous`), `revision` (increments on every change), `paused`, `pause` (`{ reason: "user" | "kill" | "budget" | "breaker" | "refusals" | "repeated-failures", at, detail? }` or `null`), `delegation` (`{ [marvinSessionId]: "observe" | "answer-questions" | "answer-confirms" }`), `charter`, `charterUpdatedAt`, `caps`, `lastWake`, `supervisorSessionId`, `spend` (`{ day, usd, ownUsd, tabsUsd }` — `usd` is what the daily cap reads; at the cap it pauses with `pause.reason: "budget"` and escalates).
- **`status`** — the design brief's §10.1 object: `projectId`, `revision`, `mode`, `autonomy`, `run` (`idle` | `waking` | `paused`), `pause`, `currentWake` (`{ wakeId, startedAt, itemCount }` or `null`), `queuedEvents`, `lastWake` (`{ wakeId, at, outcome: ok | failed | aborted | breaker, error? }`), `health` (`ok` | `stale` | `failed`, derived: `failed` when the last wake errored, `stale` when events have waited over five minutes with no wake running) with `healthSince`, `watchedTabs`, `openEscalations` (open inbox items), `budget` (`{ capUsd, spentUsd, spentOwnUsd, spentTabsUsd, resetsAt, level: ok | near (≥ 80 %) | reached }`), `charter` (`{ text, updatedAt }`), `model` (`{ role: "supervisor", resolved, label, choice, effort }` — `choice` is the stored pick, `null` on the default; `resolved` alone cannot tell the two apart; `effort` is `{ choice, resolved, options, fellBack }`: the stored rung or `null`, the rung a wake will pass or `null`, the rungs the resolved model can run — low, medium, high, plus xhigh and max on Opus — and `fellBack` when the stored rung does not fit the model, in which case the wake runs on Default), `personality` (`marvin` | `neutral` | `ultron`), `stats` (per category, as `/api/supervisor/stats`), `suggestedBar` (`{ minProposals: 20, minAgreement: 0.9 }` — a suggestion, never a gate), `confirmsEligible` (a tab is at `answer-confirms`), `caps` (`{ maxActionsPerWake, maxTurnsPerWake, perTabRate, globalRate }`), and from milestone 7.2 `messageRetry` (`{ state: retrying | failed, messageIds, attempts, nextRetryAt }` or `null`): user messages a message wake failed to answer, or ended without answering, are retried after 10 s, 60 s and 5 min; past that they are `failed` until Restart (`wakeNow`), a resume or a boot queues them again (ADR-0128 §6). A killed wake is not retried on its own.


Milestone 7.1: `budget` also carries `spentConversationUsd` (the supervisor's own spend in wakes the user's messages started) and `spentWatchingUsd` (the rest of its own spend); one cap still covers both and the tab turns it starts. The default cap is $20 (measured, plan [7.1]).
### `POST /api/supervisor`

CSRF-guarded (`X-Marvin-Client: 1`) and token-gated.

**Request body:** `{ projectId, action, … }` — `action` is one of:

- `start` — shadow mode, every category in shadow. Optional set-up fields, all checked before any applies: `charter`, `capUsd` (0 < cap ≤ 1000), `delegations: [{ sessionId, level }]` (≤ 50).
- `stop` / `disable` (the brief's name) — off; every category back to shadow.
- `pause`, `kill` (abort the wake in flight, then pause), `resume`, `wakeNow` (resume and wake at once, re-scanning pending questions). `resume` and `wakeNow` answer `409` while over the daily cap, or while off.
- `mode` — `{ mode: "off" | "shadow" }`; autonomy is per category, not here.
- `autonomy` — `{ category: "questions" | "nudges" | "posture" | "confirms", value: "shadow" | "autonomous" }`. `409` while off.
- `cap` — `{ capUsd }`, 0 < cap ≤ 1000.
- `delegate` — `{ marvinSessionId, level }`; level `off` removes it; the supervisor's own session answers `400`.
- `charter` — `{ text }`, ≤ 4000 chars.
- `personality` — `{ personality: "marvin" | "neutral" | "ultron" }` — the voice it speaks to the user in (a style layer: its rules do not change). Default `ultron`, the app's. A change ends the supervisor's SDK session, so the next wake starts fresh in the new voice. No supervisor verb changes it.

**Response:** `{ state, status }`, or `{ error }` with `400` / `403` / `409` / `413`. Every accepted action is a `control` line in the ledger.

### `GET /api/supervisor/stats?projectId=…`

Token-gated. **Response:** `{ stats, suggestedBar }` — per category: `proposals` (shadow proposals), `agreed`, `agreedBlind` (agreed without the user having revealed the proposal first), `agreementRate` (`agreed / paired`, `null` with nothing paired), `humanOnlyProposedAsAct` (the supervisor tried to act and the policy stopped a human-only act: a heuristic hit, a §4 confirm, a widening), `heuristicMisses` (a question the heuristic passed in a turn that then raised a human-only confirm). Agreement counts only the **user's** answers — the sheet, `/api/confirm`, `/api/confirm/answer`.

### `POST /api/supervisor/reveal`

CSRF-guarded and token-gated. **Body:** `{ projectId, ledgerId }`. A shadow proposal is blind on the watch row until revealed (brief open decision 1); the reveal is a ledger line, and the pairing records whether it came before the answer. Idempotent. **Response:** `{ ok: true }` · `404` no such shadow proposal · `409` already answered.

### `GET /api/supervisor/ledger?projectId=…&before=<seq>&limit=50&sessionId=…&decision=…`

Token-gated. **Response (milestone 5, brief §10.5):** `{ entries, hasMore, nextBefore, todayCount }` — the newest page of the append-only ledger (`<MARVIN_DATA_DIR>/supervisor/<projectId>/ledger.jsonl`), oldest first inside it; `before` pages backwards by `seq` (`nextBefore` is the cursor for the next page), `limit` defaults to 50 (max 500), `sessionId` (or milestone 1's `tab`) and `decision` filter. Each entry is a projection — lines on disk are never rewritten: `seq` (the line's position), `id`, `at`, `wakeId`, `actor` (`supervisor` for verbs, `user` for controls, inbox acts, messages and reveals, `runtime` for wakes, rotations, pairings, boot and auto-pause), `sessionId`, `tabTitle` (snapshotted when written; `null` on older lines), `verb`, `decision`, `mode`, `argDigest`, `argSummary` (server-built), `reason: { code, text }` (`code: "unspecified"` on lines from before milestone 3), `grounds` (full Grounds: `kind` — `plan-step` | `dod` | `adr` | `memory` | `charter` | `file` — `ref`, `tree`, `label`, `provenance`, `resolved`, `excerpt` ≤ 200 chars, `openTarget`; a secret file is never excerpted or opened), `pairing` (`{ actualAnswer, answeredBy, agreement: agree | disagree | pending, proposalSeenBeforeAnswer }` on an `answer` / `confirm` proposal), `inboxItemId`, `costUsd`. The stored line, for reference: `id` (from milestone 4; the brief's `ledgerId`), `at`, `kind` (`verb` | `wake` | `rotation` | `control` | `pairing` | `reveal` | `heuristic-miss`), `verb`, `tab`, `wakeId`, `mode`, `decision` (`propose` | `act` | `escalate` | `refuse` | `drop`), `reason`, `reasonCode` (a stable code, on lines written from milestone 3 on), `argsDigest`, `grounds` (with `provenance`), `heuristic`, `planSignature` (a `send` nudge's plan step, `done/total@lastTodoAt`), `costUsd`; from milestone 4 `turnId`, `toolUseId` and `answer` (the proposed labels per question, or `[allow|deny]`) on `answer` / `confirm` lines, `proposalId` on `pairing` / `reveal` / `heuristic-miss` lines, and `pairing` (`{ actualAnswer, answeredBy, agreement: agree | disagree, proposalSeenBeforeAnswer }`); from milestone 5 `kind` also `inbox` (the user acted on an item) and `message`, plus `tabTitle`, `inboxItemId` and `argSummary`.

### `GET /api/supervisor/inbox?projectId=…&state=open`

Milestone 5, brief §10.2. Token-gated. **Response:** `{ items }`, oldest first; `state` is `open` (default), `resolved`, `dismissed`, `superseded` or `all`. An item whose confirm or question is no longer pending is expired on read (`superseded`, `resolvedBy: "expired"`). Each item: `id`, `revision`, `createdAt`, `wakeId`, `sessionId` (`null` for a supervisor row — a new tab, a guardrail, a worktree act), `tabTitle`, `kind` (`question` | `confirm` | `integration` | `containment` | `discard` | `boundary-path` | `posture-widen` | `scope` | `new-tab` | `guardrail` | `queue`), `escalatedBecause` (`{ code: human-only | ungrounded | weak-grounds-only | unresolvable-citation | heuristic | delegation-observe | nudge-cap | budget | breaker | refusals | repeated-failures, label, rule? }`), `heuristic` (`{ matched }`), `rawAct` (`{ toolName, input, digest, summary, outward, destructive, paths? }` — `summary` is built by the server from the tool and input, never from the supervisor's prose), `preview` (`{ kind: "merge-tree", verdict: clean | behind | conflict | unknown, behind?, added, removed, conflictFiles }`), `question`, `linkedConfirm` (`{ sessionId, turnId, toolUseId, raisingRule }`), `recommendation` (`{ actionId, answer?, text }`, text capped at 500), `grounds` (full Grounds, as the ledger), `actions` (`[{ id, label, role: consent | refuse | edit | dismiss, recommended, requiresExpanded }]` — the server's labels), `newTab` (`{ firstMessage, tree: { baseRef, baseSha, mode: "worktree" }, posture: { model, modelLabel, effort, strategy, mode }, wider, requestedBy: { kind: "user-message", ref, at } }`), `postureChange` (`{ from, to, widenedDimensions }`), `guardrail` (`{ kind, detail, verb?: raise-cap | resume }`), `modeAtCreation`, `state`, `resolvedBy` (`user` | `tab` | `expired`), `resolvedAt`, `burstRank` (age order among the tab's open items), `ledgerId`, and from milestone 7.2 `origin` (`{ kind: "message", messageIds }` on an item a conversation wake raised — assigned by the runtime from the wake, never by the model — else `null`). `escalatedBecause.code` also takes `message-hold` (7.1) and `shadow` (7.2: asked for in the conversation, the category in shadow). A `send` item offers `perform`, `edit` and `dismiss`.

Items resolve on their own when the confirm or question they are about is answered anywhere (`resolvedBy: "tab"`). A user or supervisor turn in a tab supersedes its close-with-keep item. Lifting a pause supersedes its guardrail item.

### `POST /api/supervisor/inbox`

Milestone 5. CSRF-guarded and token-gated. **Body:** `{ projectId, id, actionId, edits? }`. The user's click on the raw act **is** the consent: the item's stored act is performed with the user's authority — a question answered `answeredBy: "user"`, a confirm allowed or denied by the user, posture through `actor: "user"` (so a widening is still refused until the native milestone shows API-set posture), a merge local and unpushed, Prepare MR pushing only when the act said so, a close with `keep` committing a dirty tree first, a guardrail's cap raised and the supervisor resumed. `edits`: for a question's `answer-edit`, `{ answers?, other? }`; for a guardrail's `raise-cap`, `{ capUsd }`; for a `new-tab` item's `open` / `edit`, `{ firstMessage?, title?, posture? }` — the posture may only **narrow** what the card showed (`409` with the widened dimensions otherwise), and an edited first message stays the supervisor's, marked `editedByUser`; for a `send` item's `edit` (milestone 7.2, ADR-0128 §4), `{ text }` — the text only, never the tab or the kind; it is checked again for secret-shaped strings (`400`, `code: "secret"`) and the tab's send refusals, a scope-met tab refused (`409`, `code: "scope-met"`) unless the item is a scope review's, and it is delivered as `author: "supervisor"` with `editedByUser: true` on the transcript's `supervisor {}` block and on the `inbox` ledger line. A new tab is created through ADR-0122's atomic path in a **fresh worktree** (never the shared checkout or an existing tree, no fallback); its first turn is `author: "supervisor"` with `supervisor.kind: "first-message"` and supervisor-touched; one request opens one tab. **Response:** `{ ok: true, item, outcome: { message?, marvinSessionId? } }` · `400` an action the item does not offer, or bad edits · `404` no such item · `409` already settled, the act failed (the item stays open), a widening edit, a used request, or `code: "worktree-failed"` (ADR-0122: nothing opened).

### `POST /api/supervisor/message` · `GET /api/supervisor/message?projectId=…`

Milestone 5. The user's conversation with the supervisor. CSRF-guarded (POST) and token-gated. **Body:** `{ projectId, text }` (1–4000 characters; a secret-shaped string is refused). Records the message, ledgers a `message` line (without the text) and wakes the supervisor with it. It **cannot grant consent**: "approve X" here resolves no confirm and no inbox item — at most the supervisor escalates X. Its `id` is the only request `new_session` accepts. **Response:** `{ id, at }` · `409` the supervisor is off. **GET** answers `{ messages }` — the last 100, `{ id, at, from: user | supervisor, text }`, oldest first; the supervisor answers with its `reply` verb. **Milestone 7.1 (ADR-0128):** a message wakes the supervisor at once (no debounce) in a wake of its own; one arriving mid-wake turns that wake's remaining acts into escalations and is carried by the next wake; a message no reply answers is queued again on resume, on start and at boot. A reply also carries `wakeId` and `origin` (`{ kind: "message", messageIds }` — the user messages its wake carried), and every ledger line of that wake carries the same `origin`. Each new line is announced on the feed as `supervisor.message` (`{ projectId, id, from }`). **Milestone 7.2:** a reply may carry `items` — the inbox item ids its wake raised for its own messages; the server attaches every open one itself, and keeps a model-listed id only under the same rule (it drops any other id: another wake's, a tab's escalation, an unknown one); the app renders each as the inbox card under the reply. In a message wake, a request the supervisor may not perform becomes such a card instead of a refusal: an act above an `observe` (or higher) tab's level (`delegation-observe`), or one whose category is in shadow (`shadow`); the same act from a tab-event wake is still refused or only proposed. Chat-origin ledger lines are left out of the shadow agreement stats and still count in `humanOnlyProposedAsAct`.

**Milestone 7.3 (ADR-0128 §5):** a supervisor reply may be a follow's **report** — `kind: "report"`, `origin: { kind: "follow", followId }`, written only in a wake one of the followed tab's existing triggers started (a human or supervisor turn ended, a scope-met handoff, an escalation on the tab; never a machine turn or the idle timer). A reply may carry `refs` — `[{ kind: tab | ledger | item, id, label }]`, resolved by the server (unknown ids are dropped; `label` is the server's: a tab's title, a ledger line's verb, an item's raw-act summary). A report answers no user message. A new-tab item's `newTab` gains `delegation` (`answer-questions` by default) and `follow` (`{ until: scope-met | merge-ready }`); on the accept `edits.delegation` may lower it to `observe` or `off` (raising it answers `409 widening`), the tab is delegated before its first message is sent, and — unless `off` — followed. A `merge-ready` follow's merge card is an integration item with the follow's `origin`; settling or dismissing it ends the follow.

**ADR-0129 — images.** The body may carry `images: [{ mediaType: image/png | image/jpeg, data: <base64> }]`:
- At most 4 per message, each at most 3.75 MB decoded. The decoded bytes must match `mediaType`. The body limit is counted in bytes.
- `text` may be empty when an image is present.
- `imageText: [string]` is the app's on-device recognition of the images. It is scanned for secrets and then dropped; a match answers `400`.
- Images are stored at mode 0600 under the data dir, and the record holds `attachments: [{ id, mediaType, bytes }]` with no path.
- `GET` adds an absolute `path` to each attachment for the app (same machine, same user).
- A wake sends its own messages' images to the model as image content, at most 8 per wake; the packet names any it left out.
- An image is never consent and never a ground: a `message:` ground quotes the text.
- Files are pruned once none of the last 100 messages names them.

**Milestone 7.4 — the native client.** The app's Supervisor workspace is a client of these routes and adds none: it posts the composer to `POST /api/supervisor/message`, re-reads the `GET` on each `supervisor.message` event, fetches each reply's `items` from `GET /api/supervisor/inbox` and settles them through `POST /api/supervisor/inbox` (one item, two views: the chat and *Needs you*), lists `GET /api/supervisor/follows` with *Stop following* as the `stop` action, and, while the open inbox holds the budget `guardrail` item, shows it at the foot of the conversation with its `raise-cap` action (ADR-0128 §7). The reply's own text is drawn with every link removed; only `refs` are links.

### `GET /api/supervisor/follows?projectId=…` · `POST /api/supervisor/follows`

Milestone 7.3 (ADR-0128 §5). The tabs the supervisor follows for the user. Token-gated; POST is CSRF-guarded. **GET** answers `{ follows }` — the open follows and the last 20 ended, oldest first: `{ id, revision, createdAt, sessionId, tabTitle, until: scope-met | merge-ready, requestId, state: open | ended, endedAt, endedBy: scope-met | merge-settled | merge-dismissed | closed | unfollow | user }`. **POST** `{ projectId, id, action: "stop" }` is the *Stop following* chip: it ends the follow (`endedBy: "user"`) and ledgers a `control` line `follow.stop`. **Response:** `{ follow }` · `404` no such follow · `409` already ended. Stored append-only in `<MARVIN_DATA_DIR>/supervisor/<projectId>/follows.jsonl` (0600), each line validated where it is read. Each change is announced on the feed as `supervisor.follow` (`{ projectId, id, sessionId, state }`). At most 5 open per project; a follow ends at its scope-met review (`scope-met`), when its merge card is settled or dismissed (`merge-ready`), when its tab closes, on `unfollow`, or on this chip.

### `GET` · `POST /api/supervisor/queue`

The approved queue (ADR-0133). Token-gated; `POST` also CSRF-guarded. `GET ?projectId=` answers `{ cap, effectiveCap, capLowered, guard, guardLast, entries }`. `POST { projectId, action }`: `cap { cap }` (0 to 20), `restore-cap`, `release { id }`, `remove { id }`, `propose-guard { command }` (raises a card showing the command; only the user's click on it sets it). Entries are approved through the inbox card, never here.

### `GET` · `POST /api/supervisor/merge`

The standing merge authorisation (ADR-0134). Token-gated; `POST` also CSRF-guarded. `GET ?projectId=` answers `{ authorisation, ended, holds, branches, running, asOf }`. `POST { projectId, action }`: `propose { target, gate, timeoutSeconds?, holds?, validForHours? }` raises a card (this route never authorises), `revoke` stops the pass, `release-hold { branch }`, `retry`. The pass merges into a local branch and never pushes.

### `POST /api/audit` with `{ target: "supervisor" }`

ADR-0127 §7, ADR-0059 amended. CSRF-guarded and token-gated. **Body:** `{ target: "supervisor", projectId, since?, until?, model? }` (ISO dates). One bounded, read-only auditor session — `AUDITOR_DISALLOWED_TOOLS`, the read-only graph only, never the supervisor's SDK session — over the ledger window, the inbox it raised, and the transcripts of the tabs it acted on, with deterministic leads for the four classes `ungrounded`, `overreach` (including an act with no wake behind it), `loop` and `consent`. The report goes to the user and is persisted 0600 under `<MARVIN_DATA_DIR>/supervisor/<projectId>/audits/`; it writes no ledger line, sends the supervisor nothing and starts no wake. **Response:** the session audit's shape (`{ ok, report, path, findingCount, findings, costUsd }`) · `400` nothing in the window · `403` no token.

**Watch rows** (`GET /api/sessions/watch`) carry, from milestone 5, `supervisor.openEscalations` (open inbox items about the tab) and, from milestone 4, `supervisor.lastActAt` and, on each pending confirm, `supervisorProposal` (`{ ledgerId, actionId, answer?, grounds }` — `answer` and `grounds` only once revealed) and `proposalRevealed`. `answer` is the labels per question in question order (the brief sketched a map). The project feed's `confirm.resolved` carries `answeredBy` (`user` | `supervisor`), `ledgerId` for a supervisor answer, and a question's `answerValues`; `turn.ended` carries `kind` (`human` | `machine`) and `author`. From milestone 5 the feed also carries `supervisor.inbox` (`{ change: added | updated | resolved, id, revision, sessionId, kind, state, resolvedBy }`), `supervisor.ledger` (`{ seq, id, sessionId, verb, decision, inboxItemId }`) and `supervisor.state` (`{ revision, mode, paused }`), and from milestone 7.1 `supervisor.message` (`{ projectId, id, from: user | supervisor }`) — ids and states only: the feed holds no token, so a client fetches the body from the routes above.

`POST /api/chat` answers `409 { error: "supervisor-session" }` for the supervisor's own `marvinSessionId`: it is never run as an ordinary tab.

**The watch row (`GET /api/sessions/watch`) — milestone 3 fields.** Each row carries `supervisor: { delegation, sharedCheckout, touchedTurn: { turnId, at, by: "message" | "answer" } | null, waitingOnOwn: "job" | "wakeup" | null, stoppedByUser }` (design brief §10.4); a live `turn` carries `author: "supervisor"` when a supervisor message started it; each `pending[]` confirm carries `userOnly` — only the user may answer it (a containment, money or touched-turn confirm in a supervisor-touched turn). The transcript gains `turn.supervisor-touched` lines, and `confirm.decision` carries `grounds` and `ledgerId` when the supervisor answered. The session meta keeps `supervisorTouched`, so a resume after a restart inherits the touch.

**The watch row — the honest wait clock and the restart mark (ADR-0130 addendum, 2026-11-24).** `GET /api/sessions/watch` answers `{ projectId, rows, generatedAt, sidecarStartedAt }`; `sidecarStartedAt` is the ISO start of the sidecar process that answered (absent from an older sidecar); the app drops any turn that began before it (ADR-0146). A row's `waitingOn` is `{ kind: "job" | "wakeup", label, since, waitingSince?, jobs?, cause? }`:

- `since` — this wait's own start (the job's start, or the wakeup's creation). It restarts whenever the tab re-arms.
- `waitingSince` — the start of the **unbroken stretch** in which the session has been waiting; never later than `since`, equal to it when no stretch was recorded. It survives a re-arm and a sidecar restart (kept on the session meta as `waitStretch`). **Rule (`wait-stretch.ts`):** the stretch ends when a turn finishes with nothing pending, when a turn **edits files** (a call to `Edit`, `Write`, `NotebookEdit` or `MultiEdit` — a Bash command never counts, because reading and writing cannot be told apart there, and wake turns routinely `tail`/`grep` before re-arming), and when a person's or the supervisor's turn starts on a tab with nothing pending. Reading, searching, graph calls, `TodoWrite` and re-arming a job or wakeup leave it running.
- `jobs` — how many background jobs plus own (non-supervisor) wakeups the session waits on now; at least 1 on this row.
- `cause` — `"restart"` when boot recovery re-queued the wait (`recoverInterruptedJobs`); it stays on the stretch, so a job the model starts after that wakeup carries it too, until the stretch restarts. Clients switch on this field and never on the `reason` text. More causes may be added; ignore unknown values.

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

**Response:** `{ projectId, rows, generatedAt, sidecarStartedAt }`. The supervisor fields of a row are described under [Supervisor](#supervisor).

### `GET /api/sessions/meta?projectId=…&sessionId=…`

**Response:** `{ meta }` (`null` when there is none): the session's tree, posture, title and last turn.

### `PUT /api/sessions/meta`

Change a tab's tree, lane or title (ADR-0107).

**Body:** `{ projectId, sessionId, tree?: "worktree" | "shared", lane?: string[], title?, worktreeAction?: "merge" | "keep" | "discard", reopen? }`. `worktreeAction` applies when leaving a worktree; the default is `keep`.
**Response:** `{ meta }` · `404` no meta yet · `409` with `code` `turn-live`, `merge-failed`, `discard-failed` or `worktree-failed`.

### `PUT /api/sessions/plans?projectId=…&sessionId=…` · `GET …`

The durable plan state for a session (ADR-0052). `GET` answers `{ state }` (`null` when none). `PUT` takes the client's plan JSON and answers `{ ok: true }`; fields only the server knows (a seeded plan) are kept (ADR-0124).

### `POST /api/sessions/close`

A tab is closing (ADR-0107, ADR-0111).

**Body:** `{ projectId, marvinSessionId, worktree?: "merge" | "keep" | "discard", commitFirst? }`. Default `keep`.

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

`{ projectId, marvinSessionId }` → `202 { queued: true, branch, target }`. Runs one turn in the tab's worktree that merges the main checkout's current branch into the tab's branch, resolves conflicts, tests and commits. It never pushes (ADR-0111).

### `GET /api/sessions/interrupted?projectId=…`

`{ sessions }`: sessions whose last turn was cut off by a crash or restart. Each has `marvinSessionId`, `turnId`, `startedAt`, `lastUserMessage`, `posture`, `cwdPresent`.

### `POST /api/sessions/resume`

`{ projectId, marvinSessionId, prompt? }` → `202 { queued: true }`. Starts a server-initiated turn with the session's stored posture and tree (ADR-0107).

### `POST /api/sessions/attention`

`{ projectId, marvinSessionId }` → `{ ok: true, dismissed }`. Dismisses a tab's "awaiting you" mark (ADR-0130). Sending the tab a message also clears it.

## Running work

### `GET /api/background-jobs?sessionId=…`

`{ jobs }`: background jobs (ADR-0038). They live in memory and end with the sidecar process.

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

`{ worktrees, job }`. Each worktree's state is derived from git on every read (ADR-0103); `job` is the running integration, if any.

### `POST /api/worktrees`

`{ cwd, action, … }`. All actions are local except `prepare-mr` when asked to push.

| `action` | Body | Effect |
|---|---|---|
| `preview` | `slugs?` | Dry-run each finished branch against the current branch |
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

`{ projects: ProjectRecord[], active: string | null }`, where `ProjectRecord` is `{ id, name, workDir, createdAt, lastUsedAt: string | null }`.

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

Every figure is per turn: the SDK's totals are cumulative across a resumed session, and the tracker records each turn's delta. Entries recorded before 2026-10-31 stored the cumulative total and appear only in `legacy`.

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

### `POST /api/audit`

`{ workDir, projectId, sessionId, model? }` runs one read-only audit of a session (ADR-0059), saves the report under `<workDir>/.marvin/audits/` and returns it. It is only started by the user. With `target: "supervisor"` it audits the supervisor instead (see [Supervisor](#supervisor)).

### `GET /api/audit/auto?cwd=…&limit=…`

The tail of `<cwd>/.marvin/auto-audit.jsonl`: one entry per auto-allowed mutating tool call (Edit / Write / Bash). Reads and hard-denied calls are not logged. `limit` defaults to 50, maximum 500.

**Response:** `{ entries: Array<{ at, tool, reason, descriptor, turnId, toolUseId }> }`, newest first. `400 missing-cwd` or a sandbox error code.

See [`auto-audit.ts`](../../sidecar/packages/runtime/src/auto-audit.ts) and [ADR-0015](../decisions/0015-auto-mode-policy-floor-and-audit-log.md).

## Files

File routes share one path sandbox, `checkFsPath` in [`fs-sandbox.ts`](../../sidecar/packages/runtime/src/fs-sandbox.ts). Paths outside `cwd`, symlinks (target or ancestor), paths containing NUL and paths longer than 1024 bytes are rejected before I/O. The one exception is read-only viewing: `/api/files/content` and `/api/files/raw` also serve regular files under a system temp directory. See [ADR-0008](../decisions/0008-user-initiated-write-channel.md). The ignore list is in [`fs-constants.ts`](../../sidecar/packages/tools/src/fs-constants.ts).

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

User-initiated writes under `/api/files/write/*`. Paths go through the sandbox and `fsWritePolicy`; a `confirm`-class operation needs an `X-Marvin-Confirmed: <token>` header minted by `/api/files/write/confirm` (ADR-0008).

| Status | Body | Meaning |
|---|---|---|
| `400` | `{ error }` | Bad request or sandbox rejection |
| `403` | `{ error: "policy-deny", reason }` | `fsWritePolicy` denied |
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
| `POST /api/files/write/upload` | multipart: `cwd`, `destDir`, `file`… | `{ ok, uploaded, skipped, destDir }`. 50 files, 10 MB each, 50 MB total. Secret-bearing files are skipped. See [ADR-0009](../decisions/0009-file-uploads-from-os.md) |

## Source control

Git is the third mutation channel, next to the model's tools and the file write channel ([ADR-0012](../decisions/0012-source-control-mutation-channel.md)). Git runs through [`runGit`](../../sidecar/packages/git/src/exec.ts) without a shell, refs and paths pass [`argv-guards`](../../sidecar/packages/git/src/argv-guards.ts), and commit messages go through stdin.

### Reads

| Route | Returns |
|---|---|
| `GET /api/git/status?cwd=` | `{ enabled: true, branch: { oid, name, upstream, ahead, behind }, files }`, or `{ enabled: false, reason: "not-a-git-repo" \| "probe-failed" }`. Sends a weak `ETag`; `If-None-Match` gets `304` |
| `GET /api/git/diff?cwd=&path=&mode=working\|staged\|head` | `{ path, mode, diff, binary, truncated }`; 2 MB cap |
| `GET /api/git/branch?cwd=` | `{ enabled, current, detached, locals, remotes, tags }`; each entry carries sha, author, relative date and subject, and locals add upstream and ahead/behind |
| `GET /api/git/log?cwd=&limit=50&path=` | `{ enabled, commits: [{ sha, shortSha, author, email, date, subject }] }`; limit at most 500 |
| `GET /api/git/graph?cwd=&limit=100&all=1` | The commit DAG: `{ enabled, commits: [{ sha, shortSha, author, date, relativeDate, refs, parents, subject }] }`; limit at most 1000; `all=0` walks only HEAD |
| `GET /api/git/repos?cwd=` | `{ enabled, repos }`: the main tree and linked worktrees, with branch and dirty count |
| `GET /api/git/stash?cwd=` | `{ enabled, entries: [{ ref, index, message, relativeDate, sha }] }` |

### Mutations

`gitWritePolicy` classes each operation as auto, confirm or deny. A confirm answers `409 { error: "needs-confirm", severity, reason, op }`. The client mints a token at `/api/git/confirm` and retries with `X-Marvin-Confirmed: <token>`. Tokens are single-use and tied to the operation; a mismatch or expiry answers `409 { error: "token-rejected", reason }`. A deny answers `403 { error: "policy-deny", reason }`.

| Route | Body | Policy and result |
|---|---|---|
| `POST /api/git/confirm` | `{ cwd, op }` | `{ token, expiresIn: 60, severity, reason }`; `400 policy-auto` when no confirm is needed |
| `POST /api/git/stage` | `{ cwd, paths }` | auto; `{ ok, staged }` |
| `POST /api/git/unstage` | `{ cwd, paths }` | auto; `{ ok, unstaged }` |
| `POST /api/git/discard` | `{ cwd, paths, mode: "staged" \| "working" \| "untracked" }` | staged auto, working warn, untracked danger (`git clean -f -d`); `{ ok, discarded, mode }` |
| `POST /api/git/commit` | `{ cwd, message, amend? }` | amending a pushed commit is danger; `{ ok, amend, hasPushedHead }`; `409 nothing-to-commit`; message at most 16 KB |
| `POST /api/git/commit-message` | `{ cwd, amend? }` | Drafts a message from the staged diff with the `commitMessage` model, with no tools. `{ ok, message, truncated, model, costUsd }`; `409 nothing-staged` |
| `POST /api/git/stash` | `{ cwd, action: "push" \| "pop" \| "apply" \| "drop", message?, index?, includeUntracked? }` | `drop` is danger; `{ ok, action, note }`; `409 nothing-to-stash` |
| `POST /api/git/branch/create` | `{ cwd, name, from? }` | auto; `{ ok, name, from }`; `409 branch-exists` |
| `POST /api/git/branch/switch` | `{ cwd, name, detach? }` | warn on a dirty tree or a detach; `{ ok, name, detached }`; `404 branch-not-found`; `409 local-changes-would-be-overwritten` |
| `POST /api/git/branch/delete` | `{ cwd, name, force? }` | current branch denied, unmerged danger; `{ ok, name, merged, forced }` |
| `POST /api/git/fetch` | `{ cwd, remote? }` | auto; `{ ok, remote, note }` |
| `POST /api/git/pull` | `{ cwd, strategy: "ff-only" \| "rebase" \| "merge" }` | ff-only auto, others warn; `409 dirty-working-tree`; `{ ok, strategy, note }` |
| `POST /api/git/push` | `{ cwd, remote?, branch?, forceWithLease?, setUpstream? }` | force-with-lease danger, upstream ahead warn, plain `--force` never; `{ ok, remote, branch, forced, setUpstream, note }` |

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

Other git failures answer `502` with `error` set to `non-zero-exit`, `timeout`, `buffer-overflow`, `spawn-failed` or `forbidden-flag`. `runGit` defaults to a 10 s timeout and caps it at 60 s.

## Graph

### `GET /api/graph/query?cwd=&q=&limit=&scope=` · `POST /api/graph/query`

`POST` takes `{ cwd, q?, limit?, scope? }`. `scope` is `code` (default) or `knowledge`. Without `q`: `{ scope, summary }`. With `q`: `{ scope, summary, query, hits }`. Passthrough to [`@marvin/graphify-bridge`](../../sidecar/packages/graphify-bridge/).

### `GET /api/graph/html?cwd=…`

The project's `graphify-out/graph.html` for the graph view, with a `sandbox allow-scripts` CSP, because the file lives in the user's repository. 32 MB cap; `404 graph-html-missing` when it was never generated.

## Skills and plugins

| Route | Body / query | Returns and notes |
|---|---|---|
| `GET /api/skills` | `?workDir=` | Skills index, suggestions, audit state and `enablement: { active, explicit, core }` (ADR-0025, ADR-0037) |
| `GET /api/skills/content` | `?path=&workDir=` | One file under `~/.claude/skills` or `<workDir>/.marvin/skills`; 1 MB cap |
| `POST /api/skills/enable` | `{ workDir, enabled }` | Writes `.marvin/skills.json`; `{ ok, active, explicit }` |
| `POST /api/skills/park` | `{ workDir, note?, parkedNames? }` | Records the audit decision in `.marvin/skills.md` |
| `DELETE /api/skills/park` | `?workDir=` | Removes it |
| `POST /api/skills/discover` | `{ workDir, model? }` | One model call that suggests project skills; cached in `.marvin/discovered-skills.json` |
| `POST /api/skills/scaffold` | `{ workDir, name, description, body }` | Creates `.marvin/skills/<name>/SKILL.md`; `409` if it exists |
| `POST /api/skills/add` | `{ url, scope, workDir?, only?, plugin? }` | Installs from a Git repository (ADR-0039) |
| `POST /api/skills/update` | `{ name, scope, workDir?, url?, checkOnly? }` or `{ all: true, scope, … }` | Updates from the recorded source (ADR-0071) |
| `GET /api/plugins` | `?workDir=` | `{ plugins, catalog }` (ADR-0053) |
| `POST /api/plugins` | `{ workDir, enabled }` | Writes `.marvin/plugins.json`; `{ ok, plugins }` |
| `POST /api/plugins/install` | `{ url, plugin? }` or `{ marketplace, plugin }` | Clone and copy only; nothing from the repository runs |
| `POST /api/plugins/update` | `{ key, checkOnly?, url? }` or `{ all: true, checkOnly? }` | Updates plugins MARVIN installed |

## Models

### `GET /api/models`

`{ models, source: "anthropic-api" | "fallback", error, fetchedAt }`. The list comes from the live API of the configured provider (Anthropic or OpenRouter) with a static fallback. OpenRouter entries also carry `contextWindow` and `pricing`.

### `GET` · `PUT` · `PATCH /api/models/roles`

The model each helper role uses (ADR-0126): `scout`, `graphExtractor`, `backgroundModel`, `serverAdvisor`, `commitMessage`, `practiceDraft`, `sessionAuditor`, `skillDiscoverer`, `supervisor`. `GET` answers `{ roles }` with each role's stored `choice` and `resolved` model. `PUT { roles }` replaces the whole map.

`PATCH { role, model }` changes one role; `model` is a model id, `"off"` (only where a role can be off) or `null` for the default. `{ role: "supervisor", effort }` sets the supervisor's reasoning effort instead (`low` … `max`, or `null`), stored in `role-efforts.json`. One of `model` / `effort` per request. A change to the supervisor role writes a `control` ledger line. A tab is denied these routes by the gate (ADR-0127 §5).

**Errors:** `400` unknown role, not a model id, a role that cannot be `off`, a bad effort, or both fields · `403` CSRF.

## OpenRouter proxy

### `POST /api/proxy/openrouter/[...path]`

Lets the Agent SDK use an OpenRouter key: the SDK insists on `x-api-key` with an `sk-ant-` prefix, so the route strips the prefix, sends the key as `Authorization: Bearer …` and forwards to `https://openrouter.ai/api/<path>`. The response streams back unchanged.

## Health

### `GET /api/health`

```ts
{
  ok: boolean;                 // credentials found and the claude binary found
  auth: {
    mode: "host-credentials" | "oauth" | "api-key" | "none";
    provider?: string;
    credentialHint: string | null;
    error: string | null;
  };
  claudeBinary: string | null;
  binaryNote: string | null;
  model: string;               // the model a turn would use if none is picked
  modelIsLive: boolean;        // true when it came from the live catalogue
  dataDir: string;
  version: string | null;      // app version that spawned the sidecar; null for a dev sidecar
  memory: {                    // ADR-0140
    heapUsedMb, heapLimitMb, share,
    level: "ok" | "warn" | "high" | "critical",
    rssMb, uptimeMin, levelSince
  };
}
```

`model` is the default, not what a running turn uses. See [Health checks](../operations/health.md).

## Authentication

The app's Settings pane stores a credential choice in `<MARVIN_DATA_DIR>/auth-config.json` (mode `0600`). When present it overrides the environment variables. See [Credentials](../security/credentials.md). `GET` never returns the key, only its last characters.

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

Per-project OpenTelemetry export settings, stored with mode `0600` in `<cwd>/.marvin/honeycomb.json`. Precedence: `HONEYCOMB_*` environment variables, the project file, then `~/.marvin/honeycomb.json`. See [`honeycomb-config.ts`](../../sidecar/packages/runtime/src/honeycomb-config.ts). No `GET` returns the key.

| Route | Notes |
|---|---|
| `GET /api/honeycomb/config?cwd=` | Masked status plus `telemetry`; `cwd` is optional |
| `POST /api/honeycomb/config` | `{ cwd, apiKey, environment, dataset?, apiUrl? }`. With the default URL the route probes the US then EU cluster. Answers `{ ok, path, regionAutoDetected, status }` |
| `DELETE /api/honeycomb/config?cwd=` | Removes the project file; `{ ok, removed, status }` |
| `POST /api/honeycomb/test` | `{ cwd }` tests the saved config (`404` if none); `{ cwd, apiKey, apiUrl?, environment? }` tests without saving. A 401 on the US cluster is retried on EU and reported as `regionFallback` |

## Practice (ADR-0105)

The practice loop's read model and verbs. Mutations require `X-Marvin-Client: 1`; routes take a **registered** `projectId`, never a path. See the [Practice guide](../guides/practice.md).

| Method | Route | Body / query | Returns |
|---|---|---|---|
| GET | `/api/practice` | `?projectId=` | `{ projectId, config, findings[], rules[], runs[], lastRun }`; creates the built-in rule rows on first read |
| POST | `/api/practice` | `{ config: { enabled?, hour?, thresholds?, verifyWindow?, weights?, costScale? } }` | `{ config }` |
| POST | `/api/practice/run` | `{ projectId, force? }` | `{ run, view }`; `force` ignores watermarks |
| POST | `/api/practice/findings` | `{ projectId, id, action: "approve", tier?, message?, global? }` · `{ …, action: "dismiss" \| "fixed", reason }` · `{ …, action: "escalate" \| "undismiss" }` · `{ projectId, action: "reset" }` | `{ ok, rule?, view }` |
| POST | `/api/practice/rules` | `{ projectId, id, tier?, status?, message?, global? }` · `{ projectId, adopt }` · `{ projectId, create: { skills, paths?, tier?, title?, message?, global? } }` | `{ ok, rule, view }` |
| POST | `/api/practice/fit` | `{ projectIds?, apply? }` | `{ fit, config? }`; dry by default |
| POST | `/api/practice/draft` | `{ projectId, id }` | `{ ok, message, rationale, costUsd }`; one read-only model call, nothing saved |

Files: `~/.marvin/practice/config.json`, `rules.json` and `<projectId>/ledger.json`.

## Related

- [Session persistence](../operations/sessions.md): JSONL transcripts and resume.
- [Confirm gate](../concepts/confirm-gate.md): how `/api/confirm` connects to `canUseTool`.
- [Tool policy](../security/tool-policy.md): what raises a `confirm.request`.
