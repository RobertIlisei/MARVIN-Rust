# Storage layout

What MARVIN writes, and where.

## Three places

- **The data directory**, `~/.marvin/` (change it with `MARVIN_DATA_DIR`). Per-user state across projects. Transcripts live here, so treat it as private.
- **The project**, `<workDir>/.marvin/` and `<workDir>/graphify-out/`. State about one project, kept next to its code.
- **App preferences**, the macOS `UserDefaults` domain `net.marvin.macos`.

Logs go to `~/Library/Logs/MARVIN/`: the engine's log and `exceptions.log`.

A MARVIN that you downloaded keeps Anthropic's `claude` program in `~/Library/Application Support/MARVIN/claude/<version>/` (about 340 MB). You can delete the folder; MARVIN then asks again ([ADR-0023](../decisions/0023-engine-bundled-in-the-app.md)).

## Data directory

```
~/.marvin/
├── projects.json              registered projects
├── active-project.json        the last opened project
├── cost-tracker.json          spend ledger
├── auth-config.json           optional (0600): credentials set in Settings
├── honeycomb.json             optional: Honeycomb config for all projects
├── role-models.json           model per role
├── role-efforts.json          effort per role
├── plugin-sources.json        where installed plugins came from
├── library/                   updates of skills and plugins (ADR-0154):
│                              state.json, fetched copies, the last two versions
├── machine.json               optional: the limits of the Mac (ADR-0152)
├── reminders.json             optional: when what waits is said again, and the quiet hours (ADR-0152)
├── sandbox.json               optional: the shell command sandbox setting (ADR-0150)
├── background-jobs.json       running background jobs, reconciled at start
├── memory-state.json          the engine's last memory reading, at most 15 seconds old
├── model-list.json            the last model list
├── engine.lock                held while an engine uses this folder
├── core-skills/               MARVIN's own skills, written again when a turn starts
├── sessions/<projectId>/
│   ├── <sessionId>.jsonl            transcript, one event per line
│   ├── <sessionId>.meta.json        tree, posture, last turn outcome
│   ├── <sessionId>.plans.json       plan state
│   ├── <sessionId>.graph-usage.json graph usage counts
│   ├── .summaries.json              cache for the session list
│   └── slash-commands.json          cached slash command list
├── wakeups/<projectId>.json             pending self-scheduled wakeups
├── checkpoints/<projectId>/<sessionId>/ agent-edit checkpoints
├── tool-output/<sessionId>/             full copies of trimmed tool output
├── practice/                            practice: config, rules, rule sets, counts, per-project ledgers
├── supervisor/token                     the token of the supervisor's routes
├── supervisor/<projectId>/              state, ledger, inbox, messages, queue, standing merge, notes, mandates, named commands and their runs, reminders, sites for a web helper, daily reports
├── graph-pages/                         pictures of project graphs for the graph view
├── code-nav/                            what offers the language servers to a turn
├── attachments/                         images pasted into the composer
├── web-helper/                          the empty folder a web helper runs in (ADR-0155)
└── merge-scratch/<projectId>/           temporary worktrees for supervisor merges
```

Not everything exists on every install. The engine creates the folder with mode `0700`.

### `projects.json`

```json
{
  "projects": [
    {
      "id": "users-you-code-app",
      "name": "app",
      "workDir": "/Users/you/code/app",
      "createdAt": "2026-04-17T20:54:52.839Z",
      "lastUsedAt": "2026-04-19T15:02:13.180Z"
    }
  ]
}
```

Written by [`projects.rs`](../../rust/base/src/projects.rs) through [`/api/projects`](./api.md). The `id` is derived from `workDir`.

### `cost-tracker.json`

One entry per turn, with `at`, `projectId`, `costUsd` and token counts. [`cost.rs`](../../rust/sessions/src/cost.rs) sums them for `/api/cost`. Deleting the file resets the totals.

### Session transcripts

```jsonl
{"type":"turn.user","at":"…","message":"…"}
{"type":"cli.event","at":"…","event":{…}}
{"type":"turn.completed","at":"…","sessionId":"…","durationMs":12345,"costUsd":0.04,"tokenUsage":{…}}
```

Transcripts are not deleted or rotated automatically. See [Sessions](../operations/sessions.md).

## Project directory

```
<workDir>/.marvin/
├── memory.md              one-line index of durable facts (ADR-0042)
├── memory/<slug>.md       one file per fact
├── backlog.md             index of open backlog items (ADR-0044)
├── backlog/<slug>.md      one file per item
├── backlog-closed.idx     index of closed items (kept out of git status)
├── plans/<slug>.md        tracked plans, written by the app
├── plans.md               plan index
├── session-notes.md       notes saved from the scope-met chip
├── advisor-caveats.md     advisor conditions
├── notices.json           project notices
├── commands.json          optional: commands the project suggests; they run only when you approve them (ADR-0152)
├── recordings/            recordings of browser checks
├── status-page.json       optional: the sections of the status page (ADR-0155)
├── skills.json            skill settings for this project
├── skills/                project skills
├── skills.md              skill audit record
├── discovered-skills.json cache of suggested project skills
├── plugins.json           enabled Claude Code plugins (ADR-0053)
├── plugins-stage/         sanitised plugin copies loaded into turns
├── worktree.json          worktree setup: symlinks, copied files, env
├── worktrees.json         registry of MARVIN's worktrees
├── worktrees/             tab and implementer checkouts
├── honeycomb.json         optional: holds an API key
├── auto-audit.jsonl       audit of calls run in auto mode
└── audits/                session auditor reports

<workDir>/graphify-out/    knowledge graph, see Graphify integration
```

Facts are written through the `remember` tool only. See [Memory and ADRs](../concepts/memory-and-adrs.md). ADRs live in the project's own documentation folder, not in `.marvin/`.

MARVIN does not edit your `.gitignore`. It adds `.marvin/worktrees/`, the closed-backlog index, symlinked dependency folders and, when git neither tracks nor ignores it, `graphify-out/` to `.git/info/exclude`. Decide for yourself what else to commit. Committing `memory.md` and `memory/` shares them with your team. Do not commit `honeycomb.json`. See the [isolation contract](../concepts/isolation-contract.md) and [Graphify integration](../concepts/graphify-integration.md).

## App preferences (`UserDefaults`)

The main keys. Read one with `defaults read net.marvin.macos <key>`.

| Key | Values |
|---|---|
| `marvin.permissionStrategy` | `auto` (default), `gated`, `full` |
| `marvin.personality` | `marvin`, `neutral`, `ultron` |
| `marvin.mode` | `ask`, `agent`, `plan` |
| `marvin.model.executor`, `marvin.model.advisor` | model id, unset for the default |
| `marvin.thinkingMode`, `marvin.advisorThinkingMode` | effort level |
| `marvin.sessionPostures`, `marvin.postureRevisions` | per-tab settings (ADR-0108) |
| `marvin.newTabsIsolated` | new tabs get their own worktree (default on) |
| `marvin.playwrightEnabled` | browser MCP server (default off) |
| `marvin.theme` | `light`, `dark`, unset to follow the system |
| `marvin.wordWrap`, `marvin.autoSave`, `marvin.indentSize` | editor |
| `marvin.panes` | which panes are shown |
| `marvin.onboarding.completed` | first-run flag |
| `marvin.update.lastCheckAt`, `marvin.update.skippedVersion` | update check |
| `marvin.chatTabs.<projectId>`, `marvin.lastSession.<projectId>` | open tabs |
| `marvin.openTabs.<projectId>`, `marvin.selectedFile.<projectId>`, `marvin.recentFiles.<projectId>` | editor tabs and files |
| `marvin.previewUrl.<projectId>` | preview pane URL |

Other keys store whether the engine starts with the app (on by default), window sizes, pane splits and list filters. Login-at-startup is a macOS login item, not a key.

## Resetting

Quit MARVIN first.

| Goal | How |
|---|---|
| Delete all transcripts | `rm -rf ~/.marvin/sessions` |
| Reset the cost totals | `rm ~/.marvin/cost-tracker.json` |
| Remove a project from the list | [`DELETE /api/projects`](./api.md) (project files stay) |
| Reset app preferences | `defaults delete net.marvin.macos` |
| Reset all per-user state | `rm -rf ~/.marvin` |

Resetting the data directory does not touch any project's `.marvin/`. If a project has tab worktrees with unmerged work, merge or remove them first.

## Related

- [Environment variables](./env-vars.md)
- [Memory and ADRs](../concepts/memory-and-adrs.md)
- [Sessions](../operations/sessions.md)
- [Cost tracking](../operations/cost-tracking.md)
