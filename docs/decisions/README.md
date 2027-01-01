# Architecture decisions

A record says what holds in MARVIN today and why. The code shows what is built. It does not show which other way was looked at, or which limit must not be moved.

The records are the rules. When the code and a record disagree, one of them is a defect.

## Index

Numbers are not consecutive.

### How MARVIN works

- [0001](./0001-single-assistant.md): One assistant in a loop with the user, not a team of agents.
- [0005](./0005-per-project-isolation.md): What one project knows never reaches another.
- [0036](./0036-ask-agent-plan-modes.md): Ask, Agent and Plan: what the assistant may do in a turn.
- [0040](./0040-interactive-ask-user-question.md): A question from the assistant is a form that the user answers.
- [0067](./0067-gate-on-scope-not-turn-boundaries.md): Work goes on to the end of the approved scope and stops there.

### Permissions and security

- [0004](./0004-structural-confirm-gate.md): Every tool call passes one gate before it runs.
- [0015](./0015-auto-mode-policy-floor-and-audit-log.md): `auto` runs without cards, above a floor of refusals, with an audit log.
- [0115](./0115-full-auto-is-the-third-posture.md): `full` drops the containment questions and keeps the refusals.
- [0117](./0117-mcp-trust-by-provenance.md): An MCP server is trusted for where it comes from, not for its name.
- [0045](./0045-playwright-mcp-gated.md): Browser tools are opt-in and have rules of their own.
- [0089](./0089-obsidian-trust-with-a-consent-exception.md): Setting up a vault asks for consent although the server is trusted.
- [0032](./0032-deny-background-bash.md): A shell command never runs in the background.
- [0098](./0098-the-rail-must-outlive-the-tool-surface.md): A rule about searching covers the shell as well.
- [0077](./0077-ai-native-sdlc-selective-adoption.md): MARVIN does not publish and does not weaken tests.
- [0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md): An opt-in sandbox for shell commands.

### Changes, reviews and git

- [0008](./0008-user-initiated-write-channel.md): File changes that the user makes have a channel of their own.
- [0009](./0009-file-uploads-from-os.md): Files from outside enter a project through one upload route.
- [0012](./0012-source-control-mutation-channel.md): So do git changes from the Source Control pane.
- [0013](./0013-git-remote-ops-and-credentials.md): Remotes use the user's own credentials, and MARVIN never touches them.
- [0034](./0034-agent-change-review-checkpoints.md): The user reviews edits against the file as it was before.
- [0104](./0104-ship-review-gate.md): A commit that matters needs a review first.
- [0121](./0121-own-change-consequences-are-not-parked.md): What your own change breaks is not parked in the backlog.
- [0144](./0144-rewind-to-a-message.md): Go back to an earlier message, with the files or without.

### Subagents and the advisor

- [0007](./0007-advisor-as-subagent-pattern.md): The advisor is a subagent that gives a second opinion.
- [0033](./0033-advisor-registered-agent-per-role-effort.md): It is registered, with its own model and effort.
- [0094](./0094-advisor-dispatch-uses-the-registered-agent.md): A consult runs in the foreground, and one path rule requires it.
- [0095](./0095-advisor-verdict-is-read-and-caveats-persist.md): Its verdict is read and its caveats are written down.
- [0100](./0100-advisor-caveats-are-conditions-not-backlog.md): A caveat is a condition on the open work.
- [0125](./0125-server-side-advisor-alongside-the-advisor-subagent.md): Claude Code's own advisor is a second, optional one.
- [0014](./0014-scout-subagents-read-only.md): Scouts are read-only research subagents.
- [0080](./0080-background-subagents-and-builtin-readonly-agents.md): Scouts run in the background, and a turn does not end while they work.
- [0030](./0030-dynamic-workflows-read-only-fan-out.md): No subagent changes the workspace, and only a proven read runs without asking.
- [0054](./0054-plugin-agents-read-only-hooks-stay-stripped.md): Plugin agents run read-only, and plugin hooks are never loaded.
- [0058](./0058-parallel-graph-extraction-scoped-write-subagent.md): Graph extraction runs in parallel and writes only its own folder.
- [0081](./0081-implementer-subagents-on-isolated-worktrees.md): An implementer writes only in a worktree that MARVIN made for it.
- [0079](./0079-subagent-tool-rename-and-rails.md): The dispatch tool has two names, and subagents have limits.
- [0088](./0088-rename-canary-for-the-dispatch-tool.md): An unknown tool with a subagent type counts as a dispatch.
- [0126](./0126-a-model-for-every-helper-role.md): The user picks the model of every helper.

### The supervisor and the auditor

- [0127](./0127-a-supervisor-session-oversees-the-tabs.md): A supervisor session oversees a project's tabs, within what the user set.
- [0128](./0128-the-user-talks-to-the-supervisor.md): The user talks to it, and consent is a click.
- [0129](./0129-images-in-the-supervisor-conversation.md): Images in that conversation.
- [0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md): A mandate lets it act for the user, by category.
- [0152](./0152-named-commands-the-user-approves-once.md): A command the user approved once, started by name, by time or by event.
- [0155](./0155-an-investigation-tab-a-web-helper-and-a-daily-report.md): How it finds things out: a tab with one question, a web helper that knows only the question, a report made by code.
- [0130](./0130-a-session-says-what-it-is-waiting-on.md): A session says what it is waiting on.
- [0131](./0131-a-project-notice-reaches-running-tabs.md): A project notice reaches running tabs.
- [0132](./0132-the-supervisor-may-say-go-ahead-inside-the-seeded-spine.md): A plan that the user already gave needs no go-ahead.
- [0133](./0133-an-approved-queue-the-user-approves-a-list-once.md): The user approves a list of tabs to open once.
- [0134](./0134-a-standing-merge-authorisation-behind-the-gate.md): A standing permission to merge, behind the project's test.
- [0153](./0153-the-standing-merge-takes-several-targets-and-tests-in-groups.md): That merge with several targets, groups behind one test, and no culprit without proof.
- [0139](./0139-supervisor-pull-from-ready-backlog.md): The engine opens a tab for the next backlog item marked ready.
- [0059](./0059-session-auditor-runtime-dispatched-read-only.md): The session auditor reads a session and reports to the user.

### Tabs and worktrees

- [0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md): One worktree per tab, and one view of all tabs.
- [0122](./0122-a-tab-gets-its-worktree-or-is-refused.md): A tab gets its worktree or is refused.
- [0102](./0102-multiple-sessions-one-worktree.md): Several tabs may share one checkout when the user wants it.
- [0108](./0108-per-session-posture.md): The posture belongs to the tab.
- [0109](./0109-batch-integration-and-metered-ci.md): Branches are brought together on this machine, and CI minutes are the user's to spend.
- [0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md): A worktree separates the files, not the machine.
- [0143](./0143-worktrees-share-blocks-and-get-a-port-block.md): A worktree shares its file blocks and has its own ports.
- [0111](./0111-nothing-survives-a-tab-without-a-commit.md): A closed tab leaves commits, or nothing.
- [0103](./0103-implementer-branch-lifecycle.md): The state of a worktree is read from git.
- [0123](./0123-parallel-tabs-share-a-machine-and-a-numbering.md): Two tabs must not take the same number.

### Plans and closing the work

- [0046](./0046-plan-as-durable-spine.md): A plan is a lasting object, not the latest task list.
- [0049](./0049-plan-step-join-key-and-rollup.md): Each task row names its plan step by number.
- [0052](./0052-durable-plan-spine-and-plan-file-ownership.md): The plan is stored per session, and its file belongs to the app.
- [0068](./0068-plan-dedupe-provenance-and-negative-claims.md): What counts as a step, and what may be said about a plan.
- [0106](./0106-plan-snapshot-semantics-superseded-subtasks.md): A sub-task that MARVIN drops is superseded, not done.
- [0116](./0116-the-spine-has-two-writers.md): The app and the engine both move the plan forward.
- [0051](./0051-plan-in-context-injection.md): MARVIN reads the state of its plan in every message.
- [0050](./0050-continue-control-anchors-active-plan.md): Continue resumes this plan and nothing else.
- [0057](./0057-workflow-completion-guard.md): "Scope met" is checked against the plan and the records.
- [0138](./0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md): Skills that a brief names are run before the work is called done.
- [0137](./0137-the-backlog-is-checked-when-a-tab-closes-its-scope.md): The backlog is checked when a tab closes its scope.

### Jobs and later turns

- [0038](./0038-background-jobs-event-wakeups.md): A background job starts a turn when it ends.
- [0031](./0031-self-scheduled-wakeups.md): MARVIN can schedule its own next turn.
- [0055](./0055-checkback-promise-auto-arm-guard.md): A promise to come back is kept by a wakeup.
- [0043](./0043-server-turn-announcements.md): The app hears about every turn that it did not start.

### Memory, backlog, practice and the vault

- [0042](./0042-memory-as-durable-facts.md): Project memory holds durable facts only.
- [0101](./0101-refine-proposes-practice-lessons.md): `/refine` proposes lessons and writes none.
- [0157](./0157-a-fact-shows-up-when-it-is-needed.md): A fact shows up when its file is touched, and says where it comes from.
- [0044](./0044-project-backlog.md): The backlog is a parking lot for work that was put off.
- [0047](./0047-backlog-capture-at-discovery.md): A follow-up is captured when it is noticed.
- [0064](./0064-backlog-kind-and-blocked.md): An item has a kind, and blocked is not a status.
- [0063](./0063-backlog-groomer-review-not-execute.md): The backlog can be reviewed, and the review changes nothing.
- [0113](./0113-the-backlog-is-the-shared-task-list.md): It is also the shared task list of all tabs.
- [0105](./0105-practice-loop.md): Repeated failures become rules that the user accepts.
- [0136](./0136-practice-is-opt-in-and-a-fix-keeps-its-baseline.md): The practice loop is opt-in, and a fix is measured against the rate before it.
- [0156](./0156-a-practice-is-applied-by-the-user.md): A user who cannot change MARVIN picks where a rule works, writes own rules and tries them first.
- [0158](./0158-the-working-rules-are-the-users.md): The working rules are a list the user chooses; protection is not in it.
- [0065](./0065-obsidian-vault-project-as-vault.md): The project folder is the Obsidian vault.
- [0090](./0090-vault-live-views-and-graph-note-filter.md): Live tables only with Dataview, and no code notes in the vault.

### The code graph and the language servers

- [0028](./0028-multi-graph-architecture.md): Two graphs per project: one for the code, one for the documents.
- [0041](./0041-project-graph-lifecycle-and-context-budget.md): MARVIN keeps the graphs fresh and its first context small.
- [0066](./0066-graphify-directed-call-index-and-work-memory.md): The graph tools: who calls this, and what a change touches.
- [0159](./0159-a-text-search-beside-the-graph-and-fewer-graph-tools.md): A text search beside the graph, and eight graph tools. Proposed.
- [0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md): Shell reads count, each tab has its own graph, and a brief's checklist becomes the plan.
- [0060](./0060-graph-drift-nudge-rearm-graphify-first.md): Ask the graph first, and be reminded when a turn drifts away from it.
- [0083](./0083-graph-drift-rail-rearms-and-escalates.md): The reminder starts again after each question and becomes a refusal when ignored.
- [0099](./0099-lsp-client-for-live-diagnostics.md): The editor gets its problems from language servers.
- [0147](./0147-code-navigation-for-the-assistant.md): The assistant can ask language servers.
- [0148](./0148-browser-checks-leave-a-recording.md): A check in the browser leaves a recording.

### Prompt and context

- [0118](./0118-one-prompt-per-session-and-settings-isolation.md): One prompt per session, isolated settings, and no call past the gate.
- [0119](./0119-instruction-files-claude-md-agents-md-imports-nested.md): A project's instruction files are read the way other tools read them.
- [0022](./0022-context-pressure-observability-and-session-hygiene.md): The user sees how full the context is, and logic is kept apart from views.

### The Claude program, models and usage

- [0073](./0073-claude-program-contract.md): The user's Claude Code, with every option said explicitly.
- [0087](./0087-newest-claude-cli-and-reported-context-window.md): The context window is what the model reported.
- [0002](./0002-default-model.md): The default model is the newest Opus.
- [0029](./0029-keychain-token-read-for-model-discovery.md): The Claude Code login token is read only to list the models.
- [0096](./0096-provider-aware-model-resolution.md): The sign-in and the model id fit the provider, and the key stays in the engine.
- [0082](./0082-claude-plan-usage-from-rate-limit-events.md): The use of the Claude plan is shown from what the turns report.

### Skills and plugins

- [0025](./0025-skills-pane-ui.md): The Skills pane shows what is there and copies a prompt for the rest.
- [0037](./0037-skill-enablement-active-set.md): Installed skills and active skills are two things.
- [0024](./0024-project-aware-skill-recommendations.md): MARVIN recommends skills from what the project is made of.
- [0039](./0039-fetch-skills-from-git.md): The user can add skills from a Git repository.
- [0071](./0071-install-provenance-and-update-path.md): Every install records its source, so it can be updated.
- [0154](./0154-library-updates-are-found-shown-and-swapped-in-one-step.md): Updates are looked for once a day, shown before they are installed, and swapped in one step.
- [0053](./0053-plugins-as-local-plugin-loader.md): Plugins are on per project, and MARVIN loads its own copy.

### Sessions and messages

- [0048](./0048-full-session-history-tail-first.md): A session opens with its last 200 lines, and the rest is one click away.
- [0072](./0072-session-list-must-not-parse-transcripts.md): The list of sessions does not parse transcripts.
- [0069](./0069-never-drop-a-user-message.md): A message that was sent is never lost.
- [0076](./0076-mid-turn-steering-streaming-input.md): A message goes into the running turn.
- [0120](./0120-stalls-are-the-machine-asleep-and-a-turn-held-by-a-hung-search.md): A turn does not stand still because the Mac sleeps or a search waits for input.
- [0146](./0146-status-after-a-restart-and-a-blocking-ratchet.md): After a restart every tab says what is true.

### The app and its engine

- [0016](./0016-native-app-and-local-engine.md): A native macOS app and a local engine.
- [0075](./0075-engine-serves-the-api-only.md): The engine serves an API and no pages.
- [0023](./0023-engine-bundled-in-the-app.md): The app contains its engine, and the user installs Claude Code.
- [0035](./0035-bundled-app-owns-its-port.md): One engine per port and data folder, and the app stops only its own.
- [0142](./0142-the-app-restarts-its-engine.md): The app restarts its engine, and nothing that it started stays behind.
- [0140](./0140-engine-memory-watch.md): The engine measures its memory and its stalls.
- [0026](./0026-release-artefact-signing-minisign.md): Releases are signed with minisign.
- [0027](./0027-macos-26-gatekeeper-user-applications.md): MARVIN is installed in `~/Applications`.
- [0086](./0086-dependency-bootstrap-and-update-check.md): The app says when a newer version exists, and installs nothing.

### The interface

- [0149](./0149-ui-standard.md): The UI standard: type, colour, space, and what a test checks.
- [0112](./0112-one-place-for-each-thing.md): One place for each thing in the chat window.
- [0114](./0114-one-vocabulary-for-the-left-pane.md): One vocabulary for the left pane.
- [0017](./0017-native-chat.md): The chat is a native view.
- [0018](./0018-native-files-and-source-control.md): Files and source control are native views over the engine.
- [0056](./0056-file-tree-outlinegroup-crash-treewide-id.md): Every row id in the file tree is unique in the whole tree.
- [0019](./0019-brain-metalkit.md): The brain is drawn on the graphics processor.
- [0020](./0020-embedded-surfaces.md): Editor, preview and graph are inside the window.
- [0160](./0160-the-editor-is-nstextview-on-textkit-1.md): The editor is AppKit's own text view, on TextKit 1.
- [0021](./0021-no-web-view.md): No part of MARVIN's interface is a web page.
- [0078](./0078-pty-terminal-in-process.md): The terminal is a real one, and the app owns it.
- [0062](./0062-update-constraints-loop-identified-mitigated.md): A layout loop may cost a frame, not the app.

## When a record is needed

Write one when a change does any of these:

1. changes a framework, a platform or a runtime that MARVIN is built on;
2. changes the shape of the local API, of an event or of a stored file;
3. moves a security boundary: the tool gate, a confirm, a credential, a sandbox, what a subagent or the supervisor may do;
4. changes a default model or a default mode;
5. adds an MCP server or a new kind of subagent;
6. sets a rule that several parts have to follow;
7. replaces a decision that has a record;

or when the user asks for one.

None is needed for typos, formatting, a refactoring that changes no contract, generated files, or documentation without a new rule.

When it is not clear, ask: in eight weeks, would somebody who reads only the code and the commits come to the same conclusion? If not, write the record. MARVIN works with a similar list, the skill `marvin:adr`.

## How a record is written

- The file is `NNNN-short-title.md`, with a number that was never used before.
- It is short, usually 25 to 70 lines, in the present tense. It says what holds, not how it came about; the history is in git.
- When a decision changes, change the record itself. Add no amendments below it.
- When a record has no effect any more, delete it, and move what still holds to the record that owns the subject. Its number is not used again.
- A record that the code cites keeps its number and its meaning. Comments cite rules by number (`ADR-0068 rule 3`), so keep the numbers of the rules, too.
- What is decided but not built is named as such in the status line.

```markdown
# ADR-NNNN — The decision as a sentence

**Status:** Accepted · **Date:** YYYY-MM-DD

## Context

The problem, in the present tense.

## Decision

1. **The rule.** Limits, defaults and exceptions.

## Consequences

- What follows, the costs and the known gaps included.

## Where it is enforced

- `path/to/file.rs`: `symbol`; tests.

## Alternatives not taken

- Only those that somebody would otherwise try again.
```
