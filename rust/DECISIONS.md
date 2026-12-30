# Decisions for the Rust version

The original (TypeScript engine in `sidecar/`, SwiftUI app in `macos/`) stays the reference and
stays the version in daily use. Decisions are numbered, never renumbered; a changed one is
superseded by a new one.

## RUST-001: The engine moves first, the window later
Status: accepted (2026-12-27)
Context: The engine is about 58,000 lines in 316 units, none blocked. The Mac app is about 95,000
lines of Swift. The study of 2026-12-24 found GPUI, the only realistic Rust toolkit for this kind of
app, still changing weekly and weak for VoiceOver.
Decision: Phase 1 ports the whole engine to one Rust binary. The existing Swift window, built as a
separate app, talks to it over the same HTTP API. Phase 2 (the window in Rust) gets its own decision
when phase 1 is done.
Consequences: until phase 2 the Rust version still contains Swift. Say so in every report.

## RUST-002: It never touches the original
Status: accepted (2026-12-27)
Decision: Own folder and branch (`rust/main`), own app name (MARVIN Rust), own bundle id, port 3130
(the original engine it falls back to runs as its child on 3131), data folder `~/.marvin-rust`
(`MARVIN_RUST_DATA_DIR`). The binary REFUSES to start on port 3030 or with a data folder that resolves
to `~/.marvin`. It refuses a project that `~/.marvin/projects.json` lists (read-only check, resolved
paths), because both versions would write the same `<project>/.marvin/`. Tests use temporary folders
only, never the user's home data.
Settings: `MARVIN_ORIGINAL_PORT` (3131), `MARVIN_ORIGINAL_SERVER` (its `server.js`);
`MARVIN_ORIGINAL_PROJECTS_FILE` adds a list for tests and never replaces the real one. Start-up is
refused when the two project lists overlap. `memory` in `/api/health` is the child's while it exists.
Limits: a git worktree of a listed project that lies outside its folder is not recognised, and the
guard judges requests, not what a turn's own tools do (RUST-009).
Consequences: trying it on a real project means a separate clone of that project.

## RUST-003: What "the same" means
Status: accepted (2026-12-27)
Decision: HTTP: same routes, status codes, content types, and JSON equal as values (key order free).
Server-sent events: same event names, order and payloads. Files on disk: same names, formats and
bytes where another program or an older version reads them (transcripts, session meta, plans,
backlog, memory, practice, cost). Text the model or the user reads (prompts, tool descriptions,
refusals, reminders): byte for byte. Safety rules (permission gate, write policies, containment,
supervisor policy): every existing test case ported, plus a comparison against the original on
generated inputs. Where both can differ harmlessly, the Rust side is never the more permissive one.
A difference is a bug in the port, or a new decision here. Never edit a recording to make it pass.

## RUST-004: Libraries
Status: accepted (2026-12-27)
Decision: axum + tokio (Next.js); serde + serde_json with `preserve_order`; `indexmap` where order
reaches output; `fancy-regex` where the original uses lookaround, otherwise `regex`; `similar`
(diff); `trash`; schemas (zod) become types plus hand-written checks that keep the original error
text where a caller sees it. The React package `@marvin/ui` has no pages left and is not ported.
Also `reqwest` (rustls), `nix`, `multer`, `form_urlencoded`; `tempfile` in tests.
Libraries need a permissive licence (no GPL) and a reason. No `unsafe` in our own code.

## RUST-005: The Claude Agent SDK
Status: accepted (2026-12-27), confirmed the same day: 6 scenarios with the real program gave the same
messages in the same order as the TypeScript SDK ([research](claude-cli/PROTOCOL.md))
Context: Anthropic publishes no Rust SDK. The TypeScript SDK starts the bundled `claude` program and
talks JSON lines with it: messages, permission questions, hooks and in-process MCP servers.
Decision: A crate of ours, `marvin-claude`, starts the SAME bundled program and speaks the same
protocol, pinned to the version in `sidecar/package.json`. Contract tests replay recorded sessions.
Consequences: the protocol is not a public contract; every SDK upgrade must run the contract tests.

## RUST-006: How a piece is moved
Status: accepted (2026-12-27)
Decision: `rust/app` owns the port from day one and hands every route it does not have yet to the
original. A route moves when its units are in Rust. Pure units use `rust-anything` (bridge, record,
diff, gate); units with files, git or processes are held by their ported vitest cases and by
replaying recorded requests. Each route keeps a switch back to the original until the end.
Forbidden: `rust-anything setup`, `mcp`, `go`, `enable`, every `--accept-*` and `--force`, Pro, and
real user data in recordings.

## RUST-007: Order and checkpoints
Status: accepted (2026-12-27)
Decision: Riskiest first: the front door, the Claude protocol and the safety rules, then the rest in
the import order of the analysis. One builder per unit, each in its own worktree; the supervisor
reviews, tests and merges into `rust/main`. No stop between waves; stop only for a decision the owner
must make. Nothing is pushed or released until the owner says so.

## RUST-008: The machine is shared
Status: accepted (2026-12-27)
Decision: `nice -n 15`, `cargo -j 4`, vitest with 2 workers. At most three builders at once.

## RUST-009: No real turns until the gate knows every port
Status: accepted (2026-12-27)
Context: The rule that keeps a tab away from MARVIN's own control routes knows one port
(`sidecar/packages/tools/src/supervisor-boundary.ts`). Here two or three engines are up: the front
door (3130), the original behind it (3131) and the user's own MARVIN (3030). A tab's shell could use
a port the rule does not know. The global Honeycomb key is also read from `~/.marvin`, whatever the
data folder is (`honeycomb-config.ts`, `globalConfigPath`), so a turn here would report as the user's.
Decision: The front door refuses every request that starts, resumes or answers into a turn, or runs a
model, with a plain message, and does not start over a data folder that holds a pending wakeup,
background job, active supervisor or queued tab (the original would run it at boot), unless `MARVIN_RUST_ALLOW_TURNS=1` is set for a test on an invented project. The refusal
goes when the Rust gate protects all three ports and both data folders, and the Rust code reads the
Honeycomb key from its own data folder.
Consequences: the Rust version cannot be used for work before the turn engine is in Rust.

## RUST-010: The gate sees every call, not only the ones Claude asks about
Status: accepted (2026-12-27)
Context: Measured with the real program: a call covered by an allow rule in the user's own Claude
settings never sends `can_use_tool`, so MARVIN's gate is skipped (1.4.1 has this hole; the fix is on
`fix/gate-allow-rules`). The PreToolUse hook saw every call, each with its `agent_id`. A call to an
in-process MCP tool carries no agent id, only the tool use id.
Decision (amended 2026-12-27, the design of 1.4.2): The PreToolUse hook sees every call and answers `ask`,
or `deny` where a rule refuses. The gate decides in `can_use_tool`, because a card can wait for hours and
the program limits a hook's time. A call that reached its tool without passing the gate is a fault: the
PostToolUse hook detects it, logs it and stops the turn. An in-process MCP tool that changes anything
finds its caller through the tool use id the hook recorded, and refuses when it is unknown. It runs only for a call the gate
allowed (the tool use id, the tool and the same input), once. A tool that only reads is not bound: it
changes nothing, and the program may ask for it outside a permission question.
Consequences: fixes made in 1.4.x after 1.4.1 must be carried over; they are listed in MAP.md.

## RUST-011: One switch for everything that owns turn state
Status: accepted (2026-12-27)
Context: Turns, confirms, wakeups, jobs, worktrees and the session feed share memory and files. The state
belongs to the project or the process, not to a session (`research/turn-engine-plan.md`, section 2).
Decision: `MARVIN_RUST_TURNS=rust|original`, read once at start, `original` by default. In `rust` mode the
original engine is not started, a route that is not ported answers 501, and the per-route switches of
RUST-006 are ignored. Both modes hold a lock on the data folder. No new file formats, so going back is a
restart. When the engine dies, its programs are ended at once.
Consequences: the first use has no supervisor, practice pane, auditor, skill discovery or generated commit
messages; they follow. Up to 22 short calls to a real model are allowed for this work: ten recordings,
twelve checks at the end. The hooks package waits for 1.4.2's final read-only shell rule. Faults F1 to F6
of the plan are fixed in 1.4.2 first and ported fixed.

## RUST-012: Programs are started by posix_spawn only (2026-12-27)

A fork in an engine with many threads can die before its program runs (macOS, `os_once_t is corrupt`),
and the caller then sees a program killed by a signal. Every start goes through `marvin_base::spawn`,
which looks a bare name up itself and refuses what `std` would fork for; `rust/clippy.toml` bans the
other ways in every library. A child that was stopped is never an answer.

## RUST-013: "MARVIN Rust" is a separate app beside MARVIN

`scripts/build-rust-app.sh` builds it from the same Swift sources with one build
setting, `MARVIN_RUST`; the normal build is not changed. It has no Node: the
engine is the Rust binary (`MARVIN_RUST_APP=1`, `MARVIN_RUST_TURNS=rust`), port
3130, data `~/.marvin-rust`, its own bundle id, logs and icon, no update check.

- A `.marvin/` without the file `marvin-rust-owner` is the normal MARVIN's: the
  folder is refused (links, subfolders and linked worktrees included) and a copy
  is offered. A folder without `.marvin/` is claimed.
- The normal MARVIN may take a folder up later. The engine still reads
  `~/.marvin/projects.json` (RUST-002; folder paths only, never logged) on every
  request and before every turn. Unreadable or missing: the mark alone decides.
- `~/.claude` is shared with the normal MARVIN, so installing, updating and
  removing skills or plugins is refused here.
- The app stops only an engine it recorded (pid, start time, path), never by
  name or port. A port held by someone else ends the launch.
- The `claude` program is inside the bundle: the pinned SDK platform package's,
  version checked at build, size recorded in Info.plist. The installed one is
  not a fallback (`MARVIN_RUST_CLAUDE` names a stand-in for tests).

## RUST-014: Nobody waits for the model list (2026-12-27)

One list, in `marvin-settings`, for turns, health and the roles. A read answers at once: the last live
list of this sign-in, else the built-in one, while at most one refresh runs on a thread of its own. A
live list counts for 10 minutes, a failure is remembered for 60 s, and no lock is held across the fetch
or the keychain call. Lists are kept per digest of the sign-in the engine can see, in memory only.
`GET /api/auth/config` forgets failures, and a 401 or 403 drops the cached keychain token. The picker's
own request always asks. The last live list is also kept in `<data folder>/model-list.json`, with
nothing of the sign-in in it, and stands in (as not live) until this sign-in has its own. A model the
account lacks fails the turn by name. The same as TypeScript (`fix/model-list-wait`, 7f22cd86).

## RUST-015: A second mode that takes MARVIN's place (2026-12-28)

The owner's decision: the Rust engine replaces the Node one. `MARVIN_RUST_REPLACES=1`, only with
`MARVIN_RUST_APP=1` and `MARVIN_RUST_TURNS=rust`, lifts RUST-002 and RUST-013 for that build alone:
port 3030, `MARVIN_DATA_DIR` or `~/.marvin`, no project mark, no list of somebody else's, skills and plugins managed again.
Another variable naming another port or folder refuses the start. One engine per folder: something
answering on the port (both address families) refuses the start before any write, then `engine.lock`.
The app is built without `MARVIN_RUST`, so it is MARVIN but for the engine it starts. Details, the way
back and what is not detected: `REPLACE.md`.

## RUST-016: Where the supervisor differs from the original on purpose (2026-12-28)

ADR-0151 gives this engine's supervisor abilities the original does not have (RUST-003 asks for a
decision here). The comparisons in `supervisor/difftest` still generate only what both have, and must
stay without a difference. Not in the original:

- Wake reasons `silent`, `unqueued`, `merge-failed`, `job-ended` and `question-lost`, the lines about a
  wake that was cut off, and "What you already did for this message" in the packet.
- Once a plan, a scope or an attention item woke it, a restart does not wake it with the same again
  (`wakes.json`); in the original it does.
- The verb `notes` (after the original's 22 in the listing), the routes `/api/supervisor/notes`, the
  packet's block "Your own notes" and the ground kind `note`, which is always weak.
- Lengths, in characters: charter 32,000; the user's message, the supervisor's message, brief, review
  and reply 16,000 (4,000 there). Longer is refused with both numbers; the original cuts a charter
  silently and refuses the rest without the length. The packet shows a tab's first message up to 16,000
  and says where it, or an earlier message of the conversation, is cut. A resume prompt: 16,000,
  refused beyond (the original cuts at 4,000).
- Over a restart: the acts of the last ten minutes are stored (`acts.json`); unreadable, or an act that
  cannot be written down, means nothing is done. A predicted conflict is told to a tab once, not once per
  start. The packet of a wake the user's message starts also names what the restart left for the next wake
  (a lost question, a wake that was cut off).
- A session is replaced at the original's threshold, but never before it has grown by half of it beyond
  its own first call, so a large first packet does not replace it at every wake. A packet above half the
  threshold (counted as 3 characters a token) leaves out the oldest lines of the conversation, then the
  transcripts, and names both. A fresh session without a message is given the 20 newest open cards.
- A limit on working tabs, and one for each kind of work the user names (`places.json`, the queue's actions
  `working` and `kind-limit`). Turns that start by themselves wait for a place; without a limit all is as in
  the original. The turn of the resume button is such a turn; the user's own message never waits.
- A start is written down before its tree is made (`starts.json`, `startKey` on the session). One cut off by a
  restart goes on by itself; the original holds the entry for the user.
- The backlog pull (ADR-0139, not built in the original): `pull-policy.json` and `pulls.json`, the verbs
  `mark_ready` and `resolve_item`, the route `/api/supervisor/pull`, and on an item `ready`, `readyReason`,
  `claimedVia`, `claimedLedger` and `proposed`. Those lines on an item only show what `pulls.json` holds.
- Templates and standing text (`templates.json`, `/api/supervisor/templates`, `template` on a queue entry and
  on `new_session`).
- Mandates (ADR-0151 decisions 1 to 10): the verbs `approve_plan` and `mandate`, the routes under
  `/api/supervisor/mandates`, the packet's block "Mandates the user gave you", and the acts the
  supervisor does under one. Without a mandate, and so without the user's key, nothing of it happens.
  The same holds for one-time permissions (`/api/supervisor/grants`) and for the switch that lets another
  program allow a card (`program` in a mandate). `/api/supervisor/decided` lists what was done.
- One sentence in a tab's own prompt says how an approval under a mandate arrives (`personality.rs`,
  beside the original's words about the supervisor). `context/difftest` takes it out before it compares.
