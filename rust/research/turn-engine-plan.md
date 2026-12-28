# The turn engine in Rust: plan

Status: proposal, for review. Date of the reading: 2026-12-27.

How to read it:

- Line numbers are of release 1.4.1 (`a1f4396a`), the copy in `sidecar/`. Behaviour is planned against
  1.4.2 (`feat/peer-ideas`, `85e3924e`). In 1.4.2 `sdk-runner.ts` is 1 line longer from line 79 and 5
  longer from line 2716. Other files a 1.4.2 change touches are listed in §8.
- `rt/` is `sidecar/packages/runtime/src/`, `api/` is `sidecar/src/app/api/`, `orch` is
  `sidecar/src/lib/turn-orchestrator.ts`, `runner` is `rt/sdk-runner.ts`, `chat` is `api/chat/route.ts`.
- "The program" is the bundled `claude` program. "The window" is the Mac app.
- Everything about the original was read, not run. "Not verified" marks what was not checked at all.
- Test counts are static: `it(` and `test(` lines, an `.each` block counted once. The real number of
  cases is higher.

## 0. The plan in short

1. **The cut:** port units and services first, each compared on its own. Then ONE switch, decided when
   the process starts, moves everything that owns turn state. No request-by-request choice, no split by
   session. With the switch on, the original engine is not started at all.
2. **Before the cut:** the test bench, the graph tools, the project context, the hooks, the trees.
   They have no owner of shared state and are called through plain functions.
3. **In the cut:** turn registry, confirm registry, queue, orchestrator, runner, gate wrappers,
   wakeups, jobs, and the routes over them (§2.2).
4. **After the cut:** the supervisor, the practice loop's nightly side, the auditor, the four routes
   that run a model for one answer. Until then they answer 501 and the supervisor must be off.
5. **RUST-010 needs an amendment.** It says "classify in the PreToolUse hook, following the 1.4.x fix".
   The 1.4.2 fix does the opposite: the hook answers `ask` for every call, and the one gate decides in
   `can_use_tool`. This plan follows 1.4.2 (§6.1 gives the reason).

## 1. What one turn is

### 1.1 From the request to the last byte

| # | Step | Where |
|---|---|---|
| 1 | Origin check, JSON parse (400), note the port, start the supervisor loop if needed | `chat:197-214` |
| 2 | A supervisor session id is refused: 409 `supervisor-session`. `author: "supervisor"` needs the token (403) and goes down its own path (202 or 409) | `chat:215-232`, `176-194` |
| 3 | Empty message 400. Folder checked: 400 or 409 `invalid-cwd` | `chat:248`, `674-702` |
| 4 | Two graph refreshes start; nobody waits for them | `chat:267-268` |
| 5 | Everything below runs inside the lock `session:<id>` | `chat:275`, `rt/keyed-lock.ts:12` |
| 6 | A turn is live. Human turn with an open input channel: append `turn.user`, emit `turn.user`, answer 202 `injected-into-turn` | `chat:313-324` |
| 7 | Otherwise the message is written to the durable queue FIRST | `chat:328`, `rt/pending-input.ts:97` |
| 8 | A machine turn that wrote nothing is aborted and ended with `code: "preempted"`; the new turn starts below. Any other live turn: 202 `queued-behind-turn` | `chat:330-358`, `rt/turn-registry.ts:476` |
| 9 | Posture: held fields win over the body, then defaults `ultron`, `opus`, `auto`, `agent`, `high`. Plan mode runs on the advisor model | `chat:362-388` |
| 10 | System prompt text: personality, project context, active skills, practice block, joined with a blank line, from `workDir` only | `chat:397`, `orch:97-140` |
| 11 | The tree: registered worktree, or the session meta, or a new worktree. Refusals: 409 `worktree-missing`, 409 `worktree-failed`. A refusal leaves no meta and no transcript line | `chat:407-482` |
| 12 | Session meta upsert; a new session announces `session.tree` | `chat:497-500` |
| 13 | Program session id to resume, unless `resetSdkSession` | `chat:520-526` |
| 14 | Append `turn.user`, register the turn (announces `turn.registered`), emit `turn.started`, append `turn.started` | `chat:528-565` |
| 15 | The turn starts detached; a native command such as `/groom` is expanded for the program only | `chat:570-597` |
| 16 | The answer is a stream: its own `turn.started`, then every bus event, closed after a terminal event. A client that goes away only detaches | `chat:599-655` |
| 17 | Input channel opened, activity "thinking", tab graph refresh, scope / attention / wait-stretch meta patches | `orch:388-419` |
| 18 | Rewind note read and cleared; unknown-outcome notice; joined with the plan snapshot | `orch:424-430` |
| 19 | Runner set-up: role models, sandbox, turn environment, seeded plan and skills, design context | `runner:2296-2470` |
| 20 | Gate, in-process tool servers, plugins, options | `runner:2574-2882` |
| 21 | Graph pre-orientation: one graph search by the engine, recorded as a `system` `cli.event` BEFORE the program starts | `runner:2969-2991` |
| 22 | Prompt: message, then each reminder in its own `<system-reminder>` block | `runner:3004-3014` |
| 23 | Start stamp taken, then the before-turn snapshot under the tree lock, then the program starts | `runner:3020-3028`, `orch:447-449` |
| 24 | Per event: result gets `marvin_started_at` / `marvin_ended_at`; append `cli.event`; emit; activity; then the runner's own bookkeeping | `runner:3035-3311`, `orch:457-465` |
| 25 | On `init`: account, context use and command list are asked in the background | `runner:3169-3263` |
| 26 | On a tool call: hooks, then the gate, then maybe a card that waits for the user | §6 |
| 27 | On `result`: `TurnEnd` decides whether it is the last one, and closes the input | `rt/turn-end.ts:133-159` |
| 28 | After the loop: input closed, open cards denied, narrowings, bindings and design context dropped | `runner:3326-3353` |
| 29 | Guards: check-back wakeup, plan projection, workflow reconcile wakeup | `runner:3360-3556` |
| 30 | Snapshot closed in the background; tab graph refresh; unconsumed input goes back to the queue | `orch:499-510` |
| 31 | Success: spend, append `turn.completed`, remember the program session, wait stretch, meta `lastTurn` / scope / attention, branch named after the first commit, supervisor spend, balance poll, project touched | `orch:572-617` |
| 32 | Failure: classify, append `turn.error`, meta, supervisor spend, maybe an auto-continue wakeup | `orch:512-566` |
| 33 | Terminal event on the bus, `turn.ended` on the project feed, the registry entry leaves after 60 s | `orch:567,619`, `rt/turn-registry.ts:353-391` |
| 34 | The queue is drained into ONE follow-up human turn | `orch:568,630,642-759` |

Two other entries start turns:

- **Drained queue** (`orch:682-759`): waits for the session lock, narrows the posture, registers, then
  appends `turn.user`, emits, appends `turn.started` with `queued: true`.
- **Wakeup, job result, resume, supervisor message** (`orch:775-909`): prefix
  `[scheduled wakeup — <reason>]` and a blank line; missing worktree writes `turn.error`; yields to a
  live turn at the moment of registration (`orch:826`); effort can only go down (`orch:859`).

### 1.2 Events to the window

**Turn stream** (`POST /api/chat`, `GET /api/chat/resume`). Frame: `event: X`, `data: <one JSON line>`,
blank line. Headers `text/event-stream`, `no-store, no-transform`, `keep-alive`.

| Event | Payload | From |
|---|---|---|
| `resume.attached` | `marvinSessionId, turnId, startedAt (ISO), ended` (resume only) | `api/chat/resume/route.ts:63` |
| `turn.started` | session, project, models, posture, `sdkSessionFresh, turnId`; human turn also `cwd, tree`, maybe `postureHeld`; queue adds `queued`; supervisor adds `author` | `chat:538-557`, `orch:721-739`, `861-875` |
| `turn.user` | `message, turnId` (injected message) | `chat:319` |
| `cli.event` | the program's message as is, or one MARVIN made: `marvin.graph.preorient`, `marvin.context.baseline` | `orch:463`, `rt/practice-extractors.ts:189`, `rt/context-baseline.ts:13` |
| `confirm.request` | `turnId, toolUseId, toolName, input, reason`, optional `title, displayName, description` | `orch:472` |
| `worktree.finished` | slug, branch, state, counts, base, task, reclaimed | `orch:493` |
| `turn.completed` | `sessionId, durationMs, costUsd, tokenUsage, marvinSessionId, turnId` | `orch:619-629` |
| `turn.error` | `error`, maybe `code`, `interrupted`, `cancelled`, `cancelledBy` | `orch:518-523,567`, `rt/turn-registry.ts:437` |

The window decodes `turn.started`, `cli.event`, `confirm.request`, `turn.completed`, `turn.error`;
the rest is "unknown" to it (`macos/MARVIN/ChatService.swift:681-698`). A 202 has no stream and no
terminal event (`macos/MARVIN/ChatPreviewView.swift:1161`). `resume` answers 204 with no live turn.

**Project feed** (`GET /api/chat/announce`): `announce.attached`, the project events
(`rt/turn-registry.ts:119-201`: `turn.registered`, `turn.ended`, `confirm.pending`,
`confirm.resolved`, `session.tree`, `session.posture`, `session.closed`, `session.activity`,
`turn.supervisor-touched`, seven `supervisor.*`), `backlog.changed`, and `: ping` every 25 s
(`api/chat/announce/route.ts:50-90`).

Order that must hold:

| # | Rule | Why |
|---|---|---|
| O1 | `cli.event`, `confirm.request`, `worktree.finished`: transcript line first, then the bus | a client that reloads after seeing an event finds it (`orch:458-463`, `467-472`, `488-493`) |
| O2 | `turn.started`: bus first, then transcript | `chat:557-561`, `orch:740-741`, `876-877` |
| O3 | `turn.registered` before `turn.started`; the turn is in the map before it is announced | `rt/turn-registry.ts:281-300` |
| O4 | Terminal bus event before `turn.ended`; both after transcript, cost and meta | `orch:572-629` |
| O5 | O4 does not hold for a user's Stop: the terminal event goes out at once, the transcript line follows when the program has stopped | `rt/turn-registry.ts:410-445`, `orch:525` |
| O6 | The card is registered before it is sent, so an answer cannot arrive early; its payload is attached after the bus event | `runner:1960-2150`, `orch:475` |
| O7 | `resume` subscribes before it replays open cards; both run without a gap in JavaScript | `api/chat/resume/route.ts:100-116` |
| O8 | Decision answered to the program first, then `confirm.decision` in the transcript, then `confirm.resolved` | `api/confirm/route.ts:75-98`, `rt/confirm-answer.ts:129` |
| O9 | The position of `marvin.context.baseline` among the `cli.event`s is not fixed | `runner:3225-3240` |

### 1.3 Files

`D` is the data folder, `S` is `D/sessions/<project>/<session>`, `W` is the project folder.

| File | Written when | Writer | Atomic today |
|---|---|---|---|
| `S.jsonl` | every step above; one append per line, secrets removed | `rt/session.ts:323` | one write call |
| `S.meta.json` | turn start and end, posture, skills, edit clock, wait stretch, rewind, close | `rt/session-meta.ts:300` | yes, but one fixed `.tmp` name |
| `S.pending.json` | message queued, drained | `rt/pending-input.ts:89` | yes |
| `S.plans.json` | plan seeded, `TodoWrite` projected, step ticked, window's PUT | `rt/plan-state.ts:96` | yes |
| `D/cost-tracker.json` | end of turn, account, rate limit, balance | `rt/cost-tracker.ts:255` | yes |
| `D/projects.json` | end of turn (`touchProject`) | `rt/projects.ts` | from 1.4.2 |
| `D/wakeups/<project>.json` | armed, deferred, fired, cancelled | `rt/wakeup-scheduler.ts:224` | **no** |
| `D/background-jobs.json` | job started, ended | `rt/background-jobs.ts:121` | **no** |
| graph usage | end of turn | `rt/graph-usage.ts:81` | yes |
| practice rules | a rule fired or was bypassed | `rt/practice.ts:630`, `1644` | yes |
| supervisor ledger, state | touched turn, dropped send, spend | `rt/supervisor-ledger.ts:215`, `rt/supervisor-state.ts:216` | append; yes |
| slash command cache | after `init` | `rt/slash-commands.ts:91` | not verified |
| core skills, plugin stage, code-nav plugin | turn start when stale | `rt/core-skills.ts:456`, `rt/plugin-loader.ts:431`, `rt/code-nav.ts:325` | not verified |
| `W/.marvin/worktrees.json` (registry) | tree created, bound, finished, closed, merged | `rt/worktrees.ts:136` | **no** |
| `.creating-*` marker, `.git/info/exclude` | worktree creation | `rt/worktrees.ts:411`, `228` | marker |
| `D/checkpoints/<project>/<session>/`: manifest and blobs | before an allowed edit; accept / reject | `rt/change-checkpoints.ts:135,155,337-481` | **no** |
| `D/rewind/<project>/<session>.json`, refs `refs/marvin/rewind/<session>/…` | before and after a turn | `rt/rewind.ts:132`, `rt/rewind-git.ts:174` | manifest **no** |
| audit log | each allowed Edit / Write / Bash | `rt/auto-audit.ts:154-188` | append, rotates |
| `W/.marvin/advisor-caveats.md` | advisor verdict | `rt/advisor-verdict.ts:290` | append |
| long tool output, mode 0600 | output over 6,000 characters | `rt/output-governor.ts:120` | no |
| memory, backlog, plan files | the model's own tools | ported (`marvin-notes`) | from 1.4.2 |
| the program's own session files | by the program; a fork by rewind | `rt/rewind.ts:591` | the program's |

### 1.4 State in memory

Owner is the module today; "P" is the package that takes it (§3).

| State | Owner | Lives | Read by | P |
|---|---|---|---|---|
| live turns, by session | `rt/turn-registry.ts:203` | register to end + 60 s (`:383`) | chat, watch, close, posture, stop-all, rewind, worktree routes, shared-tree confirm, supervisor | P2 |
| project feed subscribers | `:210` | process | announce route, supervisor loop | P2 |
| sessions being rewound | `:305` (globalThis) | one rewind | wakeups | P2 |
| turn bus, abort switch, inject function, flags | `LiveTurn`, `:40-90` | the turn | streams, gate, chat | P2 |
| open cards and their timers | `rt/confirm-registry.ts:96,143` | ask to answer; gated cards 5 min, others no limit | confirm routes, watch, resume, supervisor | P2 |
| lock chains | `rt/keyed-lock.ts:10` (globalThis) | while held | chat, close, rewind, resume, posture | P2 |
| subagent to worktree binding | `rt/subagent-registry.ts:25` | the turn | gate | P2 |
| touched turns | `rt/supervisor-touch.ts:30` (globalThis) | per session | gate, confirm, watch | P2 |
| input queue of the turn | `rt/turn-input.ts:29` | the turn | runner, `TurnEnd` | P2 |
| turn-end timers: 2 s, preamble, 5 s, 5 min, 15 min | `rt/turn-end.ts:50-90` | the turn | itself | P2 |
| shutting-down flag | `rt/orphan-cli.ts:181` (globalThis) | process | queue drain | P2 |
| live narrowing by turn | `rt/posture.ts:169` (globalThis) | the turn | gate; ported as `LiveNarrowings` | P2 |
| activity | `rt/session-activity.ts:31` | the turn | watch; ported as `Activities` | P2 |
| idle-sleep hold | `rt/keep-awake.ts:39-41` | while a turn runs | itself; ported | P2 |
| wakeup timers, handler | `rt/wakeup-scheduler.ts:191` (globalThis) | armed to fired | watch, control tools | P6 |
| last machine turn, by session | `rt/wakeup-scheduler.ts:425` | process | spacing 60 s | P6 |
| running jobs, stop timers | `rt/background-jobs.ts:180,74-99` | job | watch, rewind, close, control tools | P6 |
| graph use of live turns | `rt/graph-usage.ts:57` (globalThis) | the turn | watch | P6 |
| account by program session | `runner:508` | process | runner | P3 |
| design context by turn | `rt/design-hooks.ts:290` | the turn | all hooks | P4 |
| review marks by checkout, sequence | `rt/design-hooks.ts:1812-1813` | process | commit gates | P4 |
| commits since the last plan update | `rt/design-hooks.ts:2207` | process | plan gate | P4 |
| nested instructions shown, rules | `rt/nested-instructions.ts:25,28` | until compaction | hook | P4 |
| close blocks by session | `rt/own-consequence-close.ts:31` | process, mirrored in meta | close guard | P6 |
| reminders already sent | `rt/reminder-dedupe.ts:36` | process | ported in `marvin-notes` | P3 |
| rule table by mtime | `rt/practice.ts:469` | process | gates | P4 |
| worktree creations in progress | `rt/worktrees.ts:357` (globalThis) | creation | itself, sweep | P5 |
| integration job by project | `rt/integration-job.ts:70` | process | worktree routes | P5 |
| git slots | `rt/git-slots.ts:17` | process | reconcile | P5 |
| running captures, user writes | `rt/rewind.ts:185` (globalThis) | the turn | rewind, save route | P5 |
| graph caches, refresh gate, stale notes | `graphify-bridge/src/{watchdog:76, knowledge-watchdog:40, refresh-gate:113, read-graph:126,333,387, plan-areas:202, call-index:122,227, worktree-graph:77,161, stale-guard:119}` | process | graph tools, context | P7 |
| memory telemetry, request list | `rt/memory-telemetry.ts:109`, `rt/memory-watch.ts:90,160,216` (globalThis) | process | health | P8 |
| backlog watch | `rt/backlog-live.ts:454,458` | subscribers | announce; ported | P6 |
| supervisor token, state, loops | `rt/supervisor-state.ts:151`, `rt/supervisor-loop.ts:990`, `rt/supervisor-queue-opener.ts:387`, `rt/supervisor-merge-pass.ts:777` | process | supervisor routes | P6 (token, state), P9, P10 |
| nightly practice timer | `rt/practice.ts:1809,1847` | process | itself | P11 |

### 1.5 Start and stop of the engine

Order at start (`sidecar/src/instrumentation.ts`): output guard, signal handlers, git reads without
locks, memory telemetry, request tracking, wakeup handler, nightly practice timer, leftover programs
stopped, cut-off turns marked, worktree sweep in the background, wakeups armed, supervisor state and
token, interrupted jobs reported. Marking must come before arming, or a past-due wakeup starts a turn
that the marking then calls interrupted.

Consequence: an original engine started over a data folder where Rust owns the turns would mark
Rust's live turns as interrupted, fire the same wakeups again and replace the supervisor token. It has
no switch for any of this. That is why the child is not started once the switch is on.

Stop: the app sends SIGTERM and SIGKILL 3 s later. The original stops its programs on the signal
itself, because its server waits for open streams (`rt/orphan-cli.ts:188-208`).

## 2. The cut

### 2.1 Alternatives

| Option | Verdict | Reason |
|---|---|---|
| (a) one big switch | **chosen, in the form of §2.3** | one process owns every row of §1.4; the state that is hard to move moves once |
| (b) turns per session on either side | rejected | the state is per project or per process, not per session: the feed, "another session works in this checkout" (`rt/turn-registry.ts:330-341`), wakeup and job files, worktree registry, cost file, watch, stop-all. Two owners would need a protocol for each |
| (c) Rust runs the turn, the original answers hooks over a channel | rejected for use, kept as a test method | the hooks are not a library behind a wall: 29 modules (14,199 lines) import each other in a circle around `design-hooks.ts` and `practice.ts`, and write meta, audit and rule files. Both sides would write. Every tool call would wait for a second process |
| (d) the original keeps turns, Rust takes the routes around them | rejected | the routes read live state; it adds a channel and gains nothing for the gate |
| (e) move file writers first, turns later | partly used | pure units and services move early. A file writer cannot: the meta alone is written from 31 places in 15 files |

The useful half of (c): the comparison harness gives the same hook input to both engines and compares
the answers (§4.3). It writes into two separate folders.

### 2.2 The smallest set that moves at once

These routes read or change live state directly. They get ONE switch, `TURNS`.

| Group | Routes |
|---|---|
| Turn | `chat`, `chat/announce`, `chat/cancel`, `chat/resume`, `confirm`, `confirm/answer`, `session/stop-all` |
| Session | `sessions/{attention, close, interrupted, posture, resume, rewind, sync, watch}`, `PUT sessions/meta`, `PUT sessions/plans` |
| Follow-ups | `wakeups`, `background-jobs` |
| Trees | `worktrees`, `worktrees/job`, `changes`, `changes/diff`, `changes/resolve` |
| Writers that tell a turn something | `files/write/*` (already ported, today forced to the original while turns are allowed), backlog writers (tell the other tabs, `rt/backlog-notify.ts:22`), `backlog/counts`, `notices` POST and DELETE |
| Used by the program itself | `proxy/openrouter/*`: a turn's program calls the engine's own port (`rt/auth.ts:338-339`) |
| Read-only, same files | `audit/auto` |

Not in the set, and answered 501 `not-in-rust-yet` with a plain text until their package lands:
`practice/*` (6), `supervisor/*` (9; `GET` answers "off"), `audit`, `skills/discover`,
`git/commit-message`. The gate still reads the rule table, so accepted practice
rules work; only the pane, the nightly run and the drafting are missing.

Not state owners, so they may move before the cut: `graph/html`, `graph/query`, `context`
(P7, P8), and the routes of `rust/settings`.

### 2.3 How the switch works

- `MARVIN_RUST_TURNS=rust` or `original`, read once at start, shown in `/api/_rust/status`. Default
  `original` until §4.5 has passed.
- `original`: exactly today's behaviour. The child runs, RUST-009 refuses real turns.
- `rust`: **the child is not started.** Every route is Rust or 501. The per-route switches of RUST-006
  are ignored and named in one warning line. This needs a decision (RUST-011, §9).
- Both modes take an exclusive lock on `D/engine.lock` for the life of the process. A second engine
  over the same folder does not start. The original does not know this lock; the front door holds it
  for its child.

**Never the same file twice.** One process exists per data folder, so the question does not arise in
`rust` mode. In `original` mode the front door's own writers (projects, files, git, backlog) stay as
they are today: per-route families, never two writers of one file.

**Kill switch.** Stop, set `original`, start. Both read and write the same formats (RUST-003), so no
conversion exists in either direction. Three rules for builders make it true:

1. No new file and no new field in an existing file, except `engine.lock`. A field the original does
   not know would be dropped by its next write.
2. The program is started from the same path as the original's, with the marker
   `MARVIN_ENGINE_CHILD` (`rt/auth.ts:302`) and `MARVIN_SESSION_ID`, so either engine can find what
   the other left (`rt/orphan-cli.ts:138-171`).
3. A test starts each engine over a folder the other one wrote (scenarios 45, 46).

**A running turn** does not survive a switch or a crash, as today.

| Event | What happens |
|---|---|
| Normal stop | new turns refused, programs get SIGTERM at once, each turn has 2 s to write `turn.error` with `interrupted`; then the process ends. Do not use `Handle::close()` here: it waits 2 s before the first signal and 5 s more before the second |
| Engine killed | the reaper kills the programs (below); the next start marks the turns interrupted, offers resume, reports lost jobs |
| Queue, wakeups | stay on disk; the drain does not run while stopping (`orch:645`) |

**Reaper.** `rust/app/src/child.rs` ends its child's process group when the front door dies. That is
not enough for a program. Recorded (`claude-protocol.md`, section 4a): each shell command leads its own
process group, and when the host is killed the program exits while a running command goes on to its
end. So the reaper (P2) ends a program's descendants, not only its group:

1. While a program is alive, its children are read by parent pid again and again and remembered (pid,
   process group, start time): the parent link is lost when the program exits.
2. A leftover is also recognised by the markers `MARVIN_ENGINE_CHILD` and `MARVIN_SESSION_ID` in its
   environment, which a shell command inherits from the program. macOS does not show the environment of its
   own binaries (`/bin/sh`, `/bin/zsh`, `/bin/sleep`), so the marker finds the program but not a shell
   command: only the remembered descendants cover those (P2, checked with `ps -E`).
3. A process is signalled only if it was remembered as a descendant and still has that start time, or
   carries our marker. A pid alone never is: pids are reused.

The original has none of this: it cleans up programs, not their commands, at the next start.

### 2.4 Order of the switch-over

1. P1 to P8 merged, `original` still the default.
2. All scenarios of §4 green in `rust` mode, against invented projects.
3. RUST-009's conditions met: three ports, both data folders, own Honeycomb key (§6.4).
4. Real-model calls of §4.5.
5. The owner opens a clone of a project with `rust`.
6. P9 to P11, one by one, each turning 501 into answers.

## 3. Work packages

### 3.1 Table

Lines are the original's, without tests. "Tests" are the original's cases to port.

| P | Content | Crate | Lines | Tests | Needs | Wave |
|---|---|---|---|---|---|---|
| P1 | Test bench: stand-in program, scenario runner, comparer, early recordings | `rust/bench` (new), `rust/claude-cli` | 0 (new code) | 0 + 46 scenarios | merged crates | 1 |
| P2 | Turn core: registries, queue, turn end, orchestrator, chat and confirm routes, start / stop | `rust/turns`, `rust/app/src/turn` | 4,588 | 168 | `sessions`, P1 | 1 |
| P7 | Graph: `graphify-bridge`, 18 tools, two routes | `rust/graph` | 6,050 | 155 | `base`, `claude-cli` | 1 |
| P3 | Runner and gate wrappers, OpenRouter proxy | `rust/runner` | 4,571 | 233 | P1, P2; interfaces of P4-P8 | 2 |
| P4 | Hooks and the rule table | `rust/hooks`, `rust/practice` (rules part) | 5,800 | 332 | `notes`, `settings`, P7 | 2 |
| P5 | Trees: worktrees, checkpoints, rewind, integration, routes | `rust/trees` | 6,198 | 231 | `files`, `policy`, `claude-cli` | 2 |
| P6 | Follow-ups: wakeups, jobs, control tools, close guards, session routes, supervisor base | `rust/followups` | 4,027 | 222 | P2, P5 | 3 |
| P8 | Context: project context, personality, core skills, code navigation, Obsidian, memory telemetry | `rust/context` | 5,176 | 139 | `settings`, P7 | 3 |
| | **To the cut** | | **36,410** | **1,480** | | |
| P9 | Supervisor A: policy, inbox, send, verbs, view, 9 routes | `rust/supervisor` | 4,869 | 589 with P10 | the cut | 4 |
| P10 | Supervisor B: loop, queue, merge pass, dispatch, prompts | `rust/supervisor` | 5,551 | see P9 | P9 | 4 |
| P11 | Practice runs, extractors, fit, draft, auditor, skill discovery, commit message | `rust/practice` | 5,091 | 106 | P4, the cut | 4 |

Notes on the numbers:

- P5 is a little over the limit of 6,000. About 250 of its lines (the policies at
  `rt/worktrees.ts:2129-2337` and `2756`) are already in `marvin-policy`.
- P7 loses `refresh-docs.ts` (dead). The call cache stayed: it is what answers when `graph.json` has no located calls.
- P8: the project tags of `fingerprint.ts` (558 lines) are already in `rust/settings`.
- P6: 59 of its 222 cases (watch, wait stretch) already exist in `marvin-sessions`; they run again
  through the routes.
- P4 and P11 share `practice.test.ts` (42 cases); all are counted in P11.
- `runClaudeCli` (`rt/claude-cli.ts:227`, `claude -p`) is used only by the commit message route: P11.
- Already ported and only called: `session*`, `posture`, `cost-tracker`, `backlog*`, `memory`, `plan*`,
  `reminder-dedupe`, `classifyToolCall` and its policies, `ci-status`, `shared-run`, `session-cwd`,
  `git-watch`, `fs-*`, `models`, `auth`, `skills*`, `plugin*`, `slash-commands`, `honeycomb*`.

### 3.2 Shared crates and owners

| Crate | Owner | Rule |
|---|---|---|
| `rust/base` | supervisor (the merging one) | P2 adds the async lock; others ask |
| `rust/claude-cli` | P1 until the cut | protocol changes only with a recording |
| `rust/policy` | supervisor | no builder loosens a rule; P3 needs "several ports, several data folders" there |
| `rust/sessions`, `rust/notes`, `rust/files` | supervisor | each package may add a missing function in its own commit |
| `rust/app` | P2 | other packages hand in `Route` lines; P2 merges them into the table |
| `rust/bench` | P1 | every builder adds scenarios, P1 owns the format |

No crate below may depend on `rust/app`. Direction:
`base` → `policy, notes, sessions, files, settings, claude-cli` → `graph, context, trees, hooks` →
`turns` → `runner, followups` → `app`. The circle of 29 modules in the original is opened by passing
data in: hooks receive a `SessionFacts` and return effects instead of calling registries.

### 3.3 The state object

There is one `Engine`, created in `main`, passed as `Arc`. No `static` with content, no lazy global.
Caches that depend only on a file and its mtime may live in the crate that reads the file, inside a
struct held by `Engine`. Tests build their own `Engine`, so they run in parallel.

### 3.4 Interfaces between packages

Signatures are the contract. A builder may add, not change, without the other's agreement.

**P2 `marvin-turns`**

```rust
pub enum Kind { Human, Machine }
pub struct NewTurn { pub turn: String, pub session: String, pub project: String, pub kind: Kind, pub by_supervisor: bool }
pub struct Turns;                                   // one per Engine
impl Turns {
    pub fn register(&self, new: NewTurn) -> Arc<LiveTurn>;         // evicts, then announces
    pub fn get(&self, session: &str) -> Option<Arc<LiveTurn>>;     // also an ended one, for 60 s
    pub fn live_in(&self, project: &str) -> Vec<Arc<LiveTurn>>;    // newest first, never ended
    pub fn emit(&self, turn: &LiveTurn, event: &'static str, data: Arc<Value>);
    pub fn end(&self, turn: &LiveTurn, terminal: Terminal) -> bool; // false: was already over
    pub fn cancel(&self, session: &str, source: &str) -> bool;
    pub fn mark_mutated(&self, session: &str);
    pub fn mark_files_edited(&self, session: &str);
    pub fn announce(&self, event: ProjectEvent);
    pub fn feed(&self, project: &str) -> Feed;                     // lossless, in order
}
pub struct Confirms;
impl Confirms {
    pub fn ask(&self, card: Card) -> PendingCard;                  // registered on return; dropping it withdraws it
    pub fn attach_payload(&self, turn: &str, tool_use: &str, payload: Value) -> bool;
    pub fn open(&self, turn: &str) -> Vec<CardSummary>;
    pub fn payloads(&self, turn: &str) -> Vec<Value>;
    pub fn original_input(&self, turn: &str, tool_use: &str) -> Option<Value>;
    pub fn resolve(&self, turn: &str, tool_use: &str, result: PermissionResult) -> bool;
    pub fn clear(&self, turn: &str);
}
impl PendingCard { pub async fn answer(self) -> PermissionResult; }
pub struct Locks;
impl Locks { pub async fn hold(&self, key: &str) -> LockGuard; }   // first come, first served
pub struct Subagents;                               // bind, lookup(agent_id), clear(turn)
pub struct Callers;                                 // tool_use_id -> Option<agent_id>, filled by the hook
/// What starts turns. Implemented in marvin-turns (`Starter`), called by P6 and later P9.
pub trait StartTurn: Send + Sync {
    fn scheduled(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>>;
}
/// What runs one. Implemented by P3; P2 tests use a scripted one.
pub trait Runner: Send + Sync {
    fn run(&self, input: RunInput, host: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult>;
}
pub trait TurnHost: Send + Sync {
    fn before_start(&self) -> BoxFuture<'_, ()>;                    // the snapshot
    fn event(&self, event: Value);
    fn confirm_request(&self, payload: Value);
    fn worktree_finished(&self, payload: Value);
}
```

Added by P2: `Turns::{by_turn_id, running, preempt, emit_and, feed_all}`, `LiveTurn::claim_write` (how a
runner marks a write before it allows it), and the traits in `turns/src/host.rs` (`Prompts`, `Trees`,
`Followups`, `Oversight`, `Surroundings`) that P4 to P9 implement. Until P3 the program is named by
`MARVIN_RUST_CLAUDE`; without it a turn fails.

`RunInput` and `RunResult` carry the fields of `RunAgentInput` / `RunAgentResult`; keep the names.

**P3 `marvin-runner`**

```rust
pub fn runner(engine: Arc<Engine>, program: ProgramPath) -> impl Runner;
pub struct Gate;                                    // one per turn; picks the posture on every call
impl Gate { pub async fn decide(&self, req: PermissionRequest) -> PermissionResult; }
pub fn hooks(turn: Arc<TurnScope>) -> Vec<(HookEvent, Vec<HookMatcher>)>;   // the order of §6.1
pub fn turn_reminders(parts: ReminderParts) -> Vec<String>;
pub fn turn_env(input: &RunInput, parts: EnvParts) -> Vec<(String, Option<String>)>;
```

**P4 `marvin-hooks`** (no access to registries; effects come back as data)

```rust
pub struct DesignCtx;                               // the per-turn counters of design-hooks.ts:77-220
pub struct Marks;                                   // review and commit marks, one per Engine
pub struct SessionFacts { /* seeded steps, skills required / run / first, last edit, tree, posture */ }
pub enum Effect { SkillRan(String), EditedAt(String), EditedPaths(Vec<String>), RuleFired { id: String, bypass: bool }, Telemetry(Value) }
pub struct PreAnswer { pub output: Value, pub effects: Vec<Effect> }
pub async fn pre_tool_use(ctx: &mut DesignCtx, marks: &Marks, facts: &SessionFacts, input: &Value) -> PreAnswer;
pub async fn post_tool_use(ctx: &mut DesignCtx, input: &Value) -> PreAnswer; // 4 hooks, in order
pub fn tool_failed(ctx: &mut DesignCtx, input: &Value);
pub fn turn_close(ctx: &mut DesignCtx, facts: &CloseFacts) -> PreAnswer;
pub struct Rules;                                   // rules file, by mtime
impl Rules { pub fn builtin(&self, id: &str) -> BuiltinGate; pub fn evaluate(&self, ctx: &RuleCtx) -> RuleResult; pub fn prompt_block(&self, project: &str) -> String; }
```

**P5 `marvin-trees`**

```rust
pub trait Busy: Send + Sync { fn session_busy(&self, session: &str) -> bool; fn foreign_job(&self, root: &Path, session: &str) -> bool; }
pub struct Trees;                                   // registry, creation lock, git slots, captures
impl Trees {
    pub async fn create_session(&self, root: &Path, new: NewTree) -> Result<Created, TreeError>; // all or nothing
    pub async fn reconcile(&self, root: &Path) -> Vec<Reconciled>;
    pub async fn sweep(&self, root: &Path, busy: &dyn Busy) -> Vec<Swept>;
    pub async fn merge_all(&self, root: &Path) -> MergeReport;
    pub async fn bind_task(&self, root: &Path, tree: &Path, task: &str);
    pub async fn finished(&self, root: &Path, task: &str) -> Option<Reconciled>;
    pub async fn port_block(&self, root: &Path, tree: &Path) -> Option<u16>;
    pub async fn begin_capture(&self, at: TurnRef) -> Option<Capture>;   // never fails a turn, 3 s limit
    pub fn end_capture(&self, capture: Capture);                         // background; next begin waits
    pub fn user_wrote(&self, path: &Path);
    pub async fn rewind(&self, req: RewindRequest) -> Result<RewindDone, Refusal>;
}
pub struct Checkpoints;                             // record_pre_image, list, diff, accept, reject
```

**P6 `marvin-followups`**

```rust
pub struct Wakeups;
impl Wakeups {
    pub async fn schedule(&self, req: ScheduleRequest) -> Result<WakeupRecord, ScheduleRefusal>;
    pub async fn cancel(&self, id: &str, project: Option<&str>) -> bool;
    pub fn list(&self, filter: &WakeupFilter) -> Vec<WakeupRecord>;
    pub async fn defer_if_busy(&self, record: &WakeupRecord) -> bool;    // under the session lock
    pub async fn fire_now(&self, record: WakeupRecord) -> Option<TurnDone>;
    pub async fn arm_all(&self) -> ArmStats;
}
pub struct Jobs;                                    // start, list, cancel, recover, foreign_cwds
pub fn control_server(ctx: ControlCtx) -> McpServer; // 11 tools of wakeup-tools.ts
pub struct SupervisorBase;                          // token, state file, ledger, human-only acts
```

**P7 `marvin-graph`**, **P8 `marvin-context`**

```rust
pub fn graph_server(graph: Arc<Graph>, root: PathBuf, cwd: PathBuf) -> McpServer;     // 18 tools
impl Graph { pub async fn preorient(&self, root: &str, query: &str) -> Result<Vec<SearchHit>, GraphError>;
             pub fn refresh(self: &Arc<Self>, target: Refresh, source: &'static str); }  // returns at once
pub async fn project_context(root: &Path, opts: ContextOptions) -> ContextBlocks;
pub fn system_prompt(personality: Personality) -> String;                              // byte for byte
pub fn core_skills_plugin(data: &Path, root: &Path) -> Option<PluginRef>;
pub fn code_nav_plugin(input: NavInput) -> Option<PluginRef>;
pub fn obsidian_server(root: PathBuf) -> McpServer;                                    // 2 tools
```

### 3.5 Per package

**P1 bench.** Files: `rust/claude-cli/src/bin/fake-claude.rs`, `rust/record/*`, new `rust/bench`.
Delivers §4. Compare: the bench is proved on the original against itself; two runs must be equal after
normalising. Risk: the original cannot be told which program to start. It never sets
`pathToClaudeCodeExecutable`, and `MARVIN_CLAUDE_BIN` only feeds the health route. The SDK finds the
native package beside itself (`rt/orphan-cli.ts:37-65`). Way: copy the built engine to the fixture and
replace that one file. Not verified by running; it is P1's first task.

**P2 turn core.** Files: `turn-registry, confirm-registry, confirm-answer, pending-input, keyed-lock,
turn-end, turn-input, subagent-registry, supervisor-touch, transient-errors, orphan-cli, stdio-guard,
telemetry, result-preamble, background-tasks` in `rt/`, `orch`, `instrumentation.ts`, routes `chat/*`,
`confirm/*`. Compare: `TurnEnd` and `TurnInputChannel` on generated event sequences with a fake clock
(both are plain state machines); everything else by scenario. Tests first: O1 to O9 of §1.2 as stress
tests with a scripted `Runner`, 1,000 turns, random answer times. Risk: §5.2.

**P3 runner.** Files: `sdk-runner` (without `classifyToolCall`, ported), `side-door-hook`,
`gate-ask-hook` (1.4.2), `auto-audit`, `command-sandbox`, `context-baseline`, `graph-orientation`,
`effort`, `api/proxy/openrouter`. Compare: (1) the program's argv, environment, `initialize` line and
first user line, captured from both engines for the same turn; (2) the gate ladder on generated calls in
every posture, tree and touched state: result, card text, audit line, marks. 22 cases of
`can-use-tool-dispatch` and 8 of `session-worktree-gate` were left for this package by `marvin-policy`.
Built as `AgentRunner` with its parts behind traits (`Parts{hooks, snapshots, control, extras}`), not as `runner(engine, program)`.
Scenarios that looked like P3's alone also wait: 06 for P5, 21 for P6, 23, 24 and 45 for P4 (wired; 45 also for the watch route, P6).
Step 29 (plan projection, close guard) and the brief's skill list (`skill-brief`) were in no package's file list; both are in P3 (`design.rs`, `brief.rs`).
Risk: the order of the ladder (`runner:1974-2075`) is safety behaviour.

**P4 hooks.** Files: `design-hooks, bash-search, turn-close-hook, workflow-guard, advisor-verdict,
output-governor, nested-instructions, numbered-file-collision`; from `practice.ts` the rule part
(`206-520`, `607-750`, `1545-1660`) and from `practice-extractors.ts` `classifyTurnEnding` (`541`).
Compare: a differential run like `rust/policy`: random turn histories (tool calls, results, commits in a
real throw-away repository), same input to both, answers equal byte for byte, effects equal. Run it in
all three modes of `MARVIN_DESIGN_HOOKS`. Risk: 332 tests is the largest suite, texts are long, and the
order of 12 rules (`rt/design-hooks.ts:1450-1710`) decides which text appears.

**P5 trees.** Files: `worktrees, worktree-setup, worktree-clone, integration, integration-job,
change-checkpoints, rewind, rewind-git, git-slots`, `changes-helpers`, 6 routes. Compare: scripted git
histories in throw-away repositories; registry file, refs, working tree and texts equal. Crash test:
kill at every step of a creation, then start; nothing half-made may stay. Risk: data loss. `rejectFile`,
rewind and `discard` write into the user's tree. Keep `--literal-pathspecs` (1.4.2).

**P6 follow-ups.** Files: `wakeup-scheduler, background-jobs, wakeup-tools, stop-all, checkback-guard,
own-consequence-close, graph-usage`, `supervisor-acts`, `supervisor-ledger`, `supervisor-state`, 15 route
files (`session/stop-all`, `sessions/*` without rewind, wakeups, background-jobs, notices, audit/auto,
backlog/counts). Compare: a fake clock and
the same files; job prompts byte for byte. Risk: a wakeup fired twice or never.

**P7 graph.** Files: `packages/graphify-bridge/src` (20), `graph/html`, `graph/query`. Compare: each tool on
three graphs (small, large, damaged) and the same `graphify` program; text equal. Order of ties in
rankings comes from JavaScript's stable sort and `localeCompare`; `marvin-files` has a `collate` module.
Risk: low for safety, but the design hooks refuse work until a graph tool has answered.
Built (`rust/graph`, difftest in `rust/graph/difftest`). Faults of the original not repeated, one case each in
`rust/graph/tests/faults.rs`: a node named "absent" made `graph_summary` an error; non-ASCII changed or
deleted file names came quoted from git; references in CRLF files were dropped; a cache entry holding
`null` failed the blast-radius tools. Differences that remain: a non-string `label`, `source_file` or
community name (graphify writes none) reads as missing; a character is never cut in half; `localeCompare`
is `marvin-files::collate`, which orders ligatures and non-Latin scripts by code point; a graph holding a
`null` node gives no areas where the original throws.

**P8 context.** Files: `packages/project-context/src`, `personality, core-skills, code-nav,
code-nav-launcher, obsidian-*, project-skills-plugin, browser-record-script, memory-watch,
memory-telemetry`, `context` route. Compare: whole system prompt bytes for the repository itself and for
six invented projects. Texts are copied by a script from the TypeScript, never typed, with a test that
compares them to `sidecar/` as long as it exists. Risk: one changed byte costs the prompt cache of
every session that is continued on the other engine.

**P9, P10 supervisor.** 27 files, 10,913 lines without touch, 1,175 of them in P6; 9 routes. After the
cut. Compare: ledger, inbox and queue files, refusals, and the verbs on generated states. Risk: it acts
without a person; ship it off, as the original.

**P11 practice.** Compare: ledger bytes over a set of invented transcripts. The routes that run a model
are compared up to the program's first input.

### 3.6 Waves

At most three builders (RUST-008).

| Wave | Builder A | Builder B | Builder C | Gate to the next wave |
|---|---|---|---|---|
| 1 | P1 | P2 | P7 | a plain turn, a card and a cancel from the stand-in through Rust equal the original; R1-R6, R10 decided |
| 2 | P3 | P4 | P5 | the gate ladder and the hooks have 0 unexplained differences |
| 3 | P3 finish, all scenarios | P6 | P8 | §2.4 steps 2 and 3 |
| 4 | P9 | P11 | P10 after P9 | each package's 501 answers are gone |

In wave 1, P2 needs a runner: a minimal one that starts the program with fixed options and the gate
answering "deny" to everything but a card a person can answer (a question; a confirm in a gated shared
tab). It is thrown away in wave 2. That thin line proves the riskiest seam
(events, cards, cancel, transcript order) before 25,000 lines depend on it.

## 4. Proof without model calls

### 4.1 The stand-in

`fake-claude` today replays one recorded session and stops at the first difference. The bench needs a
second mode, `FAKE_CLAUDE_SCRIPT=<file>`, that **plays the program's side of the contract**:

- It logs argv, environment, every line it reads, with a sequence number.
- A scripted tool call runs the real sequence: PreToolUse to every registered hook, answers joined by
  the program's rules, `can_use_tool` when the result is `ask` or the script says a rule does not cover
  it, then the scripted effect (write this file, print this), then PostToolUse or PostToolUseFailure.
- **The effect happens only when allowed.** So "nothing ran ungated" is a file check, not a log check.
- It calls in-process tools with `tools/call`, sends task, compaction, rate-limit and result lines, and
  can sleep, exit, crash, hang, ignore SIGTERM, or cancel a request.
- Joining rules come only from recordings of the real program. What is not recorded is an error in the
  script, not a guess.

A script is chosen by the first user line, so one engine run can play several sessions at once.

### 4.2 What must be recorded from the real program first

Short calls on the cheapest model. Tools: `rust/claude-cli/tools/{relay,real-ts,scrub}.mjs`. The
existing recordings (plain, perm, hookmcp, interrupt, resume, timeout, subfg, subbg, full, rule) stay.

| # | Question | Decides |
|---|---|---|
| R1 | A hook callback answers with an error: does the call run? | whether a panic in a hook is safe |
| R2 | The 1.4.2 shape: hook `ask`, a user allow rule covers the call, the gate denies. Main thread and subagent | §6.1 |
| R3 | One hook `allow` with `updatedInput`, another `ask`: which input does the gate see, which one runs? | the skill rename and `git grep -I` |
| R4 | The host closes stdin while a question is open | crash safety |
| R5 | The host is killed while a question is open, and while a shell command runs | crash safety, reaper |
| R6 | `AskUserQuestion` allowed with answers | card format |
| R7 | `/compact`, then a second turn that resumes | reminders after compaction |
| R8 | A message sent while a background agent lives, after the first result | `TurnEnd`, input channel |
| R9 | An implementer in a worktree, start to notification | binding (recorded: claude-protocol.md §4b) |
| R10 | A hook that takes 70 s with no `timeout` set | the program's own limit, see §6.3 |

Ten short calls. R1 to R6 and R10 belong to wave 1.

### 4.3 Comparing

Both engines run one after the other in the same fixture folder (`/private/tmp/marvin-rust-fixture`,
as `rust/record/serve.sh` does), so paths are equal. Clean environment, fixed git dates, `TZ=UTC`.

| Compared | How |
|---|---|
| Window side | each stream's events in order; JSON as values; feed and turn stream separately |
| Program side | argv, environment names and values, lines in order; answers to hooks and questions |
| Files | every file under the data folder, the project, git refs and `.git/info/exclude` |
| HTTP answers | status, content type, body |
| Effects | the marker files of the stand-in |

Normalised: ids to `T1, T2, …` in order of appearance, times, durations, pids, ports, `request_id`s,
temporary names. Not normalised: any text. Differences O5 and O9 of §1.2 have their own rule: the event
must appear once, its position is free within the bounds given there.

### 4.4 Scenarios

| # | Scenario | Checks above all |
|---|---|---|
| 1 | Plain question, first message of a shared tab | all files, all events |
| 2 | First message of a worktree tab | tree before meta, setup, `session.tree` |
| 3 | Second message, resumed session | `--resume`, system prompt equal byte for byte |
| 4 | Reset of the program session | no `--resume`, same tab |
| 5 | Read, search, shell read in `auto` | audit, no card, every call at the gate |
| 6 | Edit in `auto` | pre-image, marks, audit |
| 7 | `gated`: card allowed | order O6, O8 |
| 8 | `gated`: card allowed with a changed input | the changed input runs |
| 9 | `gated`: card denied with a message | text to the model |
| 10 | `gated`: no answer | auto-deny text |
| 11 | Hard deny in `full` | nothing ran |
| 12 | User allow rule covers the call | the gate still decides |
| 13 | Ask mode and Plan mode with an edit | refused; model choice in Plan |
| 14 | Posture narrowed while a turn runs | the next call obeys |
| 15 | `AskUserQuestion`, one and several answers | answer format, attention |
| 16 | Stop while the model thinks | O5, `lastTurn: stopped`, no retry |
| 17 | Stop while a card is open | card withdrawn, denied to the program |
| 18 | Stop while a program ignores SIGTERM | session free at once, program killed |
| 19 | Message into a running human turn | 202 injected, one turn |
| 20 | Message at the last moment | not lost: queue, follow-up turn |
| 21 | Three messages behind a writing machine turn | one follow-up prompt, texts |
| 22 | Message during a reading machine turn | preempted |
| 23 | Foreground subagent reads, then tries to write | denied, id carried |
| 24 | Background subagent asks after the first result | input still open, turn ends once |
| 25 | Background agent goes silent | cut short, interrupted, continued |
| 26 | Implementer in its worktree, and outside it | allowed, denied, `worktree.finished` |
| 27 | Compaction in the middle | reminders and nested instructions again |
| 28 | Rate-limit event | cost file |
| 29 | Transport error, then success | wakeup, attempt count, texts |
| 30 | Transport error past the cap | no retry |
| 31 | Program exits with an error after the result | turn is complete |
| 32 | Program missing or refuses to start | friendly text |
| 33 | `schedule_wakeup`, fired | prefix, depth, spacing |
| 34 | Wakeup while the user works | deferred, not lost |
| 35 | "I'll check back" with nothing armed | the engine arms it |
| 36 | Background job: success, failure, long output, cancel | prompts, excerpt |
| 37 | Two sessions in one checkout, one moves HEAD | card names the other session |
| 38 | Two worktree tabs, one touches the other's tree | denied |
| 39 | Worktree refused: disk floor, git failure | 409, nothing left behind |
| 40 | Source read before a graph call; then after | deny text, then allowed |
| 41 | Commit with no review, twice, then again | deny, deny, allow and log |
| 42 | Scope-met close with open seeded steps | Stop hook blocks, then lets go |
| 43 | Rewind and undo, with a user edit in between | files, refs, forked session |
| 44 | Engine killed with SIGKILL during a shell command | command stopped, marked, resumed |
| 45 | Original writes a folder, Rust continues | same answers |
| 46 | Rust writes a folder, original continues | same answers |

Scenarios 10, 25, 29, 33 to 36 need short times. The original reads
`MARVIN_CONFIRM_TIMEOUT_MS`, `MARVIN_RESULT_WATCHDOG_MS` and `MARVIN_BACKGROUND_DRAIN_MAX_MS`; the
60 s wakeup floor has no variable. Those scenarios write a wakeup file that is already due, then start.

### 4.5 Real model at the end

Twelve short calls, on an invented project, own data folder, after all scenarios are green:

1 plain turn; 2 second turn, `cache_read` tokens compared with the original's second turn; 3 card
allowed; 4 card denied; 5 stop; 6 message into a running turn; 7 scout; 8 job completion turn; 9 plan
seeded, `TodoWrite`, scope-met close; 10 worktree tab with a commit; 11 compaction; 12 the session of
call 2 continued on the original.

With §4.2: 22 calls. A plugin's tool server and a dynamic workflow were never observed; two more calls if
the owner uses them.

## 5. Redesign, dead code, hidden contracts

### 5.1 Redesigned, not translated

| Original | Rust | Reason |
|---|---|---|
| `globalThis` singletons, hot-reload guards, handler set at module load (`orch:919`) | fields of `Engine` | they exist because Next.js loads modules twice |
| `EventEmitter` bus and feed | one unbounded queue per subscriber, closed when the client goes | a lagging `broadcast` drops events. Memory is bounded by ending a client that is 10,000 events behind; the original has no bound |
| Callbacks from several places into the transcript | **one task per turn** that receives messages, cards, hook records and the end, and does "append, emit, mark" in that order | in Rust, cards and messages arrive on different tasks |
| Synchronous git (`rt/design-hooks.ts:1967,2712`, `rt/worktrees.ts`, `rt/change-checkpoints.ts`, `orch:598`) | async with the same time limits, at most 4 at once | one tab's git blocks all tabs today |
| "No await in between" as a lock | a named lock (§5.2) | |
| `Handle::close()` at shutdown | SIGTERM to all programs at once | 3 s budget |
| Next boot cleans up leftover programs | reaper, plus the same sweep | |
| Plain writes of wakeups, jobs, registry, checkpoint manifest | `fsx::write_atomic`, same bytes | a crash leaves half a file, which reads as empty |
| Heap numbers from V8 (`rt/memory-watch.ts`) | resident memory only; keep the JSON fields the health route shows | no heap to report |
| Node's exception-to-error text | hook error or panic becomes `deny` | §6.3 |
| zod schemas of 11 + 18 + 2 tools | `marvin_notes::tools::schema`, same error texts | done for memory and backlog |

### 5.2 Places that are safe today only because JavaScript has one thread

Each gets a lock and a stress test. This list is the main content of risk 2.

| Place | Danger | Lock |
|---|---|---|
| read, change, write of the session meta: 31 places in 15 files (`rt/session-meta.ts:342`) | lost field; two writers share one `.tmp` name (`:300`) | per session, inside `update_session_meta`. The ported one (`rust/sessions/src/meta.rs:180`) has none and uses the fixed name: P2's first change |
| "is the session busy" and register (`orch:826-835`) | a wakeup evicts a human turn | session lock from check to register |
| drained queue: lock released, then registered (`orch:693-705`) | same | hold the lock to the end of registration |
| plan state: window's PUT, `TodoWrite` projection, seed, tick | lost tick | per session |
| wakeup and job files | lost record | per file |
| worktree registry; `finish` reads it again and writes with no gap (`rt/worktrees.ts:372-446`) | lost tree | per project |
| rewind: "no await between this read and the write" (`rt/rewind.ts:308-330`) | capture closed as clean although another ran | per checkout |
| card registered, then sent (O6); subscribe, then replay (O7) | card lost or shown twice | the turn's task does both |
| `mutated` set when a call is allowed (`runner:2037-2047`) and read by the preemption check | a writing turn is stopped | set before the answer is sent; the check runs under the session lock |
| review marks: hook reads, `Skill` result writes | a commit refused or let through | per checkout |
| cost file | lost spend | one writer task |

### 5.3 Hidden contracts

| Contract | Where it is read |
|---|---|
| `[scheduled wakeup — ` and the job phrases "A background job you started earlier", "background job done:", "stopped:", "interrupted:", "Result:", "did NOT succeed", "exit code 0" | `macos/MARVINLogic/MachineMessage.swift:27`; also `runner:2453`, `rt/wakeup-scheduler.ts:64` |
| `<!-- marvin:scope-met -->`, "anything else, or should i stop?" | `PlanDecision.swift:12`, `ScopeMetDetector.swift:29`, `rt/workflow-guard.ts:24` |
| heading `# Plan`, `<!-- marvin:plan-updated` | `ChatPreviewView.swift:207`, `PlanModel.swift:851` |
| subtypes `marvin.context.baseline`, `informational`, `init.plugin_errors` | `ContextUsage.swift:196`, `SystemNotice.swift` |
| `Agent` / `Task` calls, `task_started`, `task_notification` | `SubagentLedger.swift` |
| code `worktree-failed`; "Stopped:"; `run_background_job`; `<supervisor-message>`; branch prefix `marvin/tab/` | `ServerRefusalText.swift:19`, `ChatPreviewView.swift:5029,2000`, `SupervisorPresentation.swift:536` |
| `durationMs` is an integer in JSON, never `1234.0`; same for all token counts | `ChatTypes.swift:118` |
| `marvin_started_at` / `marvin_ended_at` on the result line, on the wire and on disk | `ChatMessageModels.swift:276,541` |
| No half surrogate pair in any text: the window refuses the whole session | `rt/background-jobs.ts:286-303` |
| Transcript texts the engine reads back: `turn.completed.sessionId`, last program session, interrupted marks | `marvin-sessions` |
| `marvin.graph.preorient` in the transcript counts as the first graph call | `rt/practice-extractors.ts:189` |
| Log lines `[marvin.telemetry] {"kind":…}`: names stay | scripts and docs |

**Prompt cache.** The program stores the first turn's system prompt and replays it
(`turnSystemPrompt`, `runner:1409`, `snapshot: true`). Must stay byte-identical, in this order: the
personality text, project context, active skills, practice block; tool names, descriptions and schema key
order of every in-process server; agent definitions (`runner:577-844`). Anything that changes per turn goes
in the reminder suffix (`runner:1419-1434`), never in the prefix. All tabs of a project share the prefix, so
it must not contain the tab's folder (`orch:97-140`).

### 5.4 Dead code: do not port

| Code | Proof |
|---|---|
| `maybePlanApproval` returns null always | `runner:1577-1592` |
| `effortForThinkingMode`, `residentContextTokens`, `MAIN_DISALLOWED_TOOLS`, `HARMLESS_BUILTIN_TOOLS` (used only by tests) | `runner:360,1501,1123`; tests that check them become checks of the options |
| `subscribeTurnAnnouncements`, the second `turn` event of the feed | `rt/turn-registry.ts:218`, `298` |
| `listPending`, `clearPending` | `rt/pending-input.ts:121,138` |
| `refreshDocs` | `graphify-bridge/src/refresh-docs.ts:85`; exported, never called |
| `detectNewCommits` and the whole `git-watch` package | no importer (already ported in `marvin-files`) |
| infrastructure probes | `project-context/src/index.ts:530` runs them only for callers that pass `probes`; the two callers (`orch:117`, `api/context/route.ts:53`) do not |

### 5.5 Faults found in the original while reading

By reading, not by running. For each the caller decides: fix in 1.4.x first and carry over, or port as is.
The bench compares with whatever the original does.

| # | Fault | Where |
|---|---|---|
| F1 | A message that preempts a machine turn stays in the durable queue AND starts its own turn. The aborted turn's drain finds the new turn live and queues the text again; the new turn's drain then runs it a second time. If the aborted turn ends first, its drained turn waits for the session lock, does not look again, and throws the user's own turn out | `chat:328-341`, `orch:568,642,685-705` |
| F2 | The comment says a preempted wakeup is armed again. No code does; the aborted turn counts as stopped, so nothing continues it | `chat:331-334`, `orch:535,552`, `rt/wakeup-scheduler.ts:494` |
| F3 | The `gated` gate never marks a turn as writing or editing. A machine turn in `gated` can be preempted in the middle of an edit | `runner:2160` ff., compare `2037-2047` |
| F4 | A call allowed on a containment, lane, shared-tree or CI card returns at once: no hard-deny check, no pre-image, no mark, no audit line | `runner:1996-2029` |
| F5 | `run_background_job` runs a shell command that does not pass the Bash rules: only the protected-path and sibling-tree checks see it | `rt/background-jobs.ts:194-197`; the gate lets in-process tools through, `runner:1278` |
| F6 | Job cancel: SIGKILL after 2 s is skipped, because `child.killed` is true once SIGTERM was sent | `rt/background-jobs.ts:491-501` |
| F7 | A wakeup is removed from disk before its turn starts. A crash in between loses it (chosen: once at most) | `rt/wakeup-scheduler.ts:492-494` |
| F8 | After a Stop, the old turn still writes `lastTurn` and clears the activity when it ends, even if a new turn has started | `orch:507,540` |
| F9 | Stop-all's preview counts a turn that ended less than 60 s ago | `rt/stop-all.ts:52` |

The code of 1.4.2 has F1 to F6 fixed; the port follows the code.

F1, F3, F4 and F5 touch safety or duplicate work. Rust must not be more permissive (RUST-003), so F3 to F5
can be made stricter in Rust without waiting.

## 6. Safety

### 6.1 Where the gate sits

One path for every call, the 1.4.2 design (`rt/gate-ask-hook.ts` and its place in the hook list):

1. **Hook PreToolUse, in this order:** side door (MARVIN's own ports and data) → design hooks → record
   `tool_use_id → agent_id` → answer `ask`.
2. A `deny` in the hook wins. Otherwise the program must send `can_use_tool`, whatever its allow rules
   say.
3. **`can_use_tool` is the gate:** live posture, then the ladder of `runner:1974-2075`.
4. A card waits here.
5. In-process tools that change something look up their caller by tool use id. Unknown caller: refuse
   (RUST-010, second half, unchanged).

Why not classify in the hook, as RUST-010 says:

- A card can wait for hours. The program limits a hook's time and sends no more than "the hook did not
  respond"; `can_use_tool` has no limit (`claude-protocol.md`, Hooks).
- A second copy of the ladder in the hook would drift; the 1.4.2 author gives this reason in the file.
- The gate in `can_use_tool` gets the same `agent_id`.

Proposed RUST-010 amendment: "The hook sees every call and answers `ask`, or `deny` where a rule refuses.
The gate decides in `can_use_tool`. A call that reached the tool without passing the gate is a fault: the
PostToolUse hook checks it, logs it and stops the turn." The last sentence is new, cheap, and catches a
future program that changes the meaning of `ask`.

### 6.2 The rules for builders

- Every path that ends in `allow` goes through one function. No other place builds an allow.
- Err, panic, timeout, missing state, unparsable input: `deny`, with a text that says it was not run.
- `Unreadable` from `marvin-policy`: refuse.
- Marks (writing, editing), pre-image and audit line happen BEFORE the allow is sent.
- The posture is read when the call is judged, not when the turn starts (`runner:2082-2130`).
- A card with no window attached: deny with the original's text, except `AskUserQuestion`
  (`rt/confirm-answer.ts:214`).
- The program is never started without hooks and gate. Options are built by one function that takes both
  as required arguments.

### 6.3 What happens to a tool call when something fails

| Failure | Result |
|---|---|
| Engine slow in the gate | the call waits. Nothing runs. No limit |
| Engine slow in a hook | the program waited 70 s for a hook with no `timeout` and honoured its late `deny` (R10); its own limit is higher and not known. With a `timeout` it gives up and does not run the call (`ts-timeout`). MARVIN sets none |
| Hook answers with an error | **the answer is ignored: a call that an allow rule covers RUNS** (R1). With another hook answering `ask` the gate is still asked; a `deny` from another hook still holds (offline probes). Consequence: in Rust every hook error and panic is turned into an explicit `deny`, and the constant `ask` hook stays |
| Gate callback panics | the crate sends an error answer, never an allow. The wrapper turns it into `deny` first |
| Program withdraws a question | the callback's future is dropped; `PendingCard` withdraws the card and announces it |
| Connection lost, engine killed | a call that waits for a hook or a question does not run (R4, R5). **A shell command that already runs goes on to its end** (R5): only the reaper of §2.3, which ends descendants, stops it |
| Program killed | open cards are denied and cleared; the turn is interrupted |
| Rust engine alive, disk full | the append fails. The original's behaviour is not verified. Rust: stop the turn, because an unrecorded allow is worse than a stopped turn |

### 6.4 Conditions of RUST-009 that belong to this work

- The side-door rule knows one port (`note_sidecar_port`). It must know 3130, 3131 and 3030, both data
  folders, and `D/engine.lock`. Change in `marvin-policy`, tests in P3.
- `supervisor_boundary_denial` names the control routes; add `/api/_rust/*`.
- `subprocess_env` in `rust/settings` falls back to port 3030 for the OpenRouter proxy when `PORT` is not
  set. Rust must pass its own port, or a turn here would use the user's own MARVIN.
- The Honeycomb key comes from the engine's own data folder (1.4.2).
- `disableSkillShellExecution: true` stays after the spreads in the settings (1.4.2).
- Start-up still refuses while the supervisor is not off, until P10. Pending wakeups and jobs are allowed
  in `rust` mode: they are its own.

## 7. Size, risks, unknowns

### 7.1 Size

| | Original lines | Test cases |
|---|---|---|
| To the cut (P2 to P8) | 36,410 | 1,480 |
| After it (P9 to P11) | 15,511 | 695 |
| Scenarios | | 46 |
| Real-model calls | | 22 |

The other 53 runtime files (about 17,000 lines) belong to crates that are merged or waiting for merge
(sessions, notes, settings, files); not each file was checked. How many lines the Rust will have is not known; no estimate is given.

### 7.2 The three largest risks

| # | Risk | Tested first by | When |
|---|---|---|---|
| 1 | **A call runs without the gate, or a wait ends differently than thought.** Hook errors, joined hook answers, closed connections are not recorded yet | R1-R6, R10; the stand-in's marker files; scenarios 11, 12, 17, 23, 44; the PostToolUse check | wave 1, before P3 starts |
| 2 | **Order and lost updates.** The original is safe because it has one thread; Rust is not. Meta, plan, registry, wakeups, transcript order | stress tests of P2 with a scripted runner; one test per row of §5.2 | wave 1 for turns and meta, waves 2 and 3 for the rest |
| 3 | **Silent drift in prompts and hooks.** 14,199 lines in one circle, long texts, a cache that breaks on one byte | texts copied by script; differential runs of P4 and P8; argv and first lines compared in P3; real call 2 | wave 2; the cache only with a real call |

Smaller ones: the bench cannot start the original with a stand-in (first task of P1); data loss in P5;
cases that mock a TypeScript module must be rewritten against a trait, not copied (not counted).

### 7.3 Not found out

- Everything in §4.2; also whether the program runs hook callbacks in parallel.
- Whether two copies of `turn-registry.ts` can exist in the built engine. Its comment says no because
  start-up never imports it (`rt/turn-registry.ts:205-209`); start-up does import it now, for the sweep
  (`instrumentation.ts`, worktree block) and through `turn-orchestrator`.
- What the original does when the disk is full in the middle of a turn.
- Whether the window sends anything not listed in `ChatTypes.swift`.
- The final shape of the read-only shell rule (`fix/policy-hardening`). It lives in `marvin-policy`; P4's
  `bash-search` uses the same parsing and should start after it.

## 8. Changes of 1.4.2 inside these packages

| Change | Package |
|---|---|
| `gate-ask-hook.ts` last in the PreToolUse list | P3 |
| `disableSkillShellExecution` | P3 |
| `--literal-pathspecs` in checkpoints, worktrees, numbered files | P5, P4 |
| `atomic-write.ts` | already the way of `marvin-base`; check the error text |
| Plan step limit 1000, linear path scan | `marvin-notes` |
| Locks for memory and backlog writes | `marvin-notes`; use the async lock of P2 |
| Version check of the program without a shell | P3 |
| New tests in `sdk-contract-pins.test.ts` | P3 |

Rule: before a package starts, its builder runs `git diff a1f4396a <1.4.x head> -- <its files>` again.

## 9. Decisions needed

| # | Decision | Recommendation |
|---|---|---|
| D1 | Amend RUST-010 to the 1.4.2 design (§6.1) | yes |
| D2 | New RUST-011: one switch at start; in `rust` mode the original is not started, unported routes answer 501, per-route switches are off | yes |
| D3 | First use without supervisor, practice pane, auditor, skill discovery, generated commit messages | owner's choice; yes is assumed here |
| D4 | F1 to F9: fix in 1.4.x first, or port as is | F1 to F5 in 1.4.x first; F6 with them; F7 to F9 as they are |
| D5 | 22 short real-model calls, ten of them before wave 2 | needed; without R1 to R5 risk 1 stays open |
| D6 | Start P4 only after the read-only shell rule is final | yes; P5 can swap places with it |
| D7 | The reaper kills programs the original would leave until the next start | yes, it is stricter |
