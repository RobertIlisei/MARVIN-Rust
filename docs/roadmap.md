# Roadmap

What is being built, what comes next, and what MARVIN will not do. What it can do
today is in the [changelog](../CHANGELOG.md). Why it is built that way is in the
[decisions](./decisions/README.md).

There is no release yet.

## In flight

- **The supervisor acts for the user** ([plan](./plans/supervisor-mandate.md),
  [ADR-0151](./decisions/0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).
  Steps 1 to 7 are built, with their screens: emergency stop, a default for new
  tabs, notes, mandates, one-time permissions, the list of what was decided for
  the user, and [the backlog pull](./decisions/0139-supervisor-pull-from-ready-backlog.md)
  with separate limits for open and working tabs,
  [commands you approve once](./decisions/0152-named-commands-the-user-approves-once.md)
  that start by name, time or event,
  [a merge](./decisions/0153-the-standing-merge-takes-several-targets-and-tests-in-groups.md)
  into several targets with groups behind one test, and
  [an investigation tab, a web helper and a daily report](./decisions/0155-an-investigation-tab-a-web-helper-and-a-daily-report.md).
  None of it is used on a real project yet.
- **Practice and memory for everybody**
  ([ADR-0156](./decisions/0156-a-practice-is-applied-by-the-user.md),
  [ADR-0157](./decisions/0157-a-fact-shows-up-when-it-is-needed.md)): own rules, a
  try before a rule is accepted, a line in the project's rules, and facts that
  show up when their file is touched. Built and tested; not yet used on a real project.
- **A first release.** What still has to be seen in daily use before it:
  [rewind](./decisions/0144-rewind-to-a-message.md), the
  [command sandbox](./security/command-sandbox.md),
  [browser recordings](./guides/browser-checks.md), and a check of hover, focus
  and VoiceOver in the running app. The download is prepared
  ([ADR-0023](./decisions/0023-engine-bundled-in-the-app.md)): a build, a script
  that makes the zip, and the Homebrew cask in `packaging/homebrew/`
  ([Releasing](./development/releasing.md)). MARVIN is signed ad hoc, and macOS
  asks the user to allow it. Open: what macOS does on a Mac that never had MARVIN
  and after an upgrade.
- **Pictures** of the screens the README describes in words
  ([list](./assets/SHOTS.md)).

## Next

Open work with no date. None of it is promised.

**Supervisor** (step 8 of the [plan](./plans/supervisor-mandate.md))

- A week beside a person: the supervisor only records what it would do, and each difference is listed. Then one category after the other is switched on.

Smaller things in the same area:

- Show which merges a running development site has not seen yet, from a marker the project declares.
- Show each tab's last background jobs with exit code and folder.
- Hold a queued brief whose files overlap a live tab's.
- Check a proposed brief for a skills line, a definition of done and a plan.
- A verb that says "go ahead" inside an approved plan, once the rule behind it has been measured ([ADR-0132](./decisions/0132-the-supervisor-may-say-go-ahead-inside-the-seeded-spine.md)).
- Decide whether a standing merge may take a finished tab that is still open.

**Sessions and worktrees**

- Show a tab that another program opened in the tab bar.
- Refuse a background command that is already running for the session.
- Limit the graph snapshots that collect in tab worktrees.
- Give a tab its own graph when the project's `graphify-out/` is ignored by git ([ADR-0122](./decisions/0122-a-tab-gets-its-worktree-or-is-refused.md)).
- Show in the Sessions pane that another tab is compacting its context.
- Keep a message in the queue of a tab from staying there after a turn failed.
- Move a checkout aside that a power cut left half made, so that its tab gets a complete one.
- Notice edits that git was told to overlook (`skip-worktree`, `assume-unchanged`) before an unused tab is taken back.

**Checking the work**

- Tie each line of a definition of done to the tool result that proves it.
- Prove that `git show HEAD` and `git diff main...HEAD` show no secret by comparing git's trees, so that a plan turn may read them ([ADR-0030](./decisions/0030-dynamic-workflows-read-only-fan-out.md)).
- Ask about the rarer ways to move a branch or take in work: `git update-ref`, `git branch -f`, `git am`, `git apply` ([ADR-0081](./decisions/0081-implementer-subagents-on-isolated-worktrees.md)).
- Keep one list of the names that mark a secret, instead of two.
- A switch per project for content that the Claude account adds to a session.
- Let the model page back through its own transcript for details a compaction dropped, marked as history and not as fresh evidence.

**Models and advisor** ([ADR-0125](./decisions/0125-server-side-advisor-alongside-the-advisor-subagent.md))

- Show server-side advisor consults in the subagent list.

**Editor and platform**

- More than one terminal beside each other in one split.
- A primary chip whose text reads at 4.5:1 in dark appearance.
- Move through the Practice pane with the keyboard, and its long texts in a very narrow sidebar.
- Hold long background work while the Mac runs on battery.
- A file tree on `NSOutlineView`, if the present one proves unstable ([ADR-0056](./decisions/0056-file-tree-outlinegroup-crash-treewide-id.md)).
- Session audit: progress, cancel and, later, automatic triggers the user switches on ([ADR-0059](./decisions/0059-session-auditor-runtime-dispatched-read-only.md)).

## Not planned

See the [vision](./business/vision.md) for the reasoning.

- An Apple Developer ID and notarisation ([ADR-0023](./decisions/0023-engine-bundled-in-the-app.md)).
- Installing or updating Claude Code for the user.
- A team of agents that dispatch each other ([ADR-0001](./decisions/0001-single-assistant.md)). The bounded exceptions are in [AGENTS.md](../AGENTS.md).
- A supervisor that widens its own rights, or moves from proposing to acting without the user's switch.
- Protection against code a tab runs. It runs as the user; only the operating system could stop it.
- Windows or Linux builds.
- A hosted service with shared state.
- Memory shared across projects.
- Switching models on guessed task complexity.
