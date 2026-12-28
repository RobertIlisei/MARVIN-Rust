# Roadmap

What is being worked on, what comes next, and what MARVIN will not do. What
shipped is in the [changelog](./history/CHANGELOG.md). Why it was built that way
is in the [decisions](./decisions/README.md). The older running notes are in the
[roadmap archive](./history/roadmap-archive.md).

Current release: **v1.4.5** (2026-12-27).

## In flight

Everything built for 1.4.0 is released; see the
[changelog](./history/CHANGELOG.md#140---2026-12-27). What still has to be seen
in daily use before it counts as done:

- **Rewind** ([ADR-0144](./decisions/0144-rewind-to-a-message.md)): the dialog in
  a running app. Messages sent into a running turn cannot be rewound to.
- **Lighter tab worktrees** ([ADR-0143](./decisions/0143-worktrees-share-blocks-and-get-a-port-block.md)):
  measured on a synthetic 3.7 GB repository, not yet on a real project.
- **The sandbox** ([ADR-0150](./decisions/0150-an-opt-in-sandbox-for-the-shell-commands.md)),
  **line comments** and **browser recordings**
  ([ADR-0148](./decisions/0148-browser-checks-leave-a-recording.md)): proven in
  tests and real turns, not yet in an installed app.
- **The redesigned screens** ([ADR-0149](./decisions/0149-the-ui-standard-after-the-2026-12-overhaul.md)):
  checked in offscreen pictures. Hover, focus, VoiceOver and the terminal's light
  background still need a look on screen
  ([open points](./design/ui-audit-2026-12-27.md)).
- **Asking before unsaved text is dropped**: the alerts at quit and project switch.
- The machine-wide graph refresh cap, the strict skill mode, the backlog "done
  from git" rules, the tab notifications, the status-bar fleet summary, and
  opening a linked capture from `/tmp`.

Planned next, not started:

- **The supervisor acts for the user** ([plan](./plans/supervisor-mandate.md),
  [ADR-0151](./decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md),
  proposed): after the Rust version has replaced the original engine.

## Next

Open work with no date. None of it is promised.

**Supervisor** (details in the [plan](./plans/supervisor.md#lessons-not-built-2026-12-26)):

- Show which merges a project's dev site has not seen yet.
- Show each tab's last background jobs with exit code and working directory.
- Hold a queued brief whose files overlap a live tab's.
- Check free memory and load before a queued brief opens.
- Lint a proposed brief (skills line, definition of done).
- A handover note that a later wake reads, so state survives compaction.
- The `continue_plan` verb, deferred until the go-ahead rule has been measured
  ([ADR-0132](./decisions/0132-the-supervisor-may-say-go-ahead-inside-the-seeded-spine.md)).

**Sessions and worktrees**

- Refuse a background command identical to one already running for the session.
- Bound the graph snapshot folders that accumulate in tab worktrees.
- Move the worktree reconcile off the request thread.
- Measure what the sidecar retains over a long uptime. The memory watch and
  automatic restart limit the damage; the cause of the growth is not yet known.

**Ideas taken from NVIDIA NOCA** (read 2026-12-27, Apache-2.0)

- Tie each Definition of Done line to the tool result that proves it, and have
  the sidecar check that the result exists before a scope-met close.
- Let the model page back through its own transcript for details a compaction
  dropped, marked as history rather than fresh evidence.

**Models and advisor** ([ADR-0125](./decisions/0125-server-side-advisor-alongside-the-advisor-subagent.md))

- Show server-side advisor consults in the subagent ledger.

**Editor and platform**

- Replace in Files, with a preview and confirm step.
- More than one terminal per split (the store holds one session per project).
- File tree on `NSOutlineView` if the SwiftUI tree crashes again
  ([ADR-0056](./decisions/0056-file-tree-outlinegroup-crash-treewide-id.md)).
- Session audit: progress, cancel and, later, opt-in automatic triggers
  ([ADR-0059](./decisions/0059-session-auditor-runtime-dispatched-read-only.md)).
- Test coverage for the SDK interaction loop and the API routes
  ([testing](./development/testing.md)).

## Blocked

- **Developer ID signing and notarization.** Needs a paid Apple Developer
  account and CI work. Until then the app is ad-hoc signed; releases are
  verified with minisign ([ADR-0026](./decisions/0026-release-artefact-signing-minisign.md)).

## Not planned

See the [vision](./business/vision.md) for the reasoning.

- A team of agents that dispatch each other ([ADR-0001](./decisions/0001-single-assistant.md)).
  The bounded exceptions are listed in [AGENTS.md](../AGENTS.md).
- Windows or Linux builds.
- A hosted service with shared state.
- Memory shared across projects.
- Switching models on guessed task complexity
  ([ADR-0002](./decisions/0002-default-to-opus-4-7.md)).
