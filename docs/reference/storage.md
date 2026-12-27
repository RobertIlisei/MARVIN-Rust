# Storage layout

What MARVIN writes, and where.

## Three places

- **The data directory**, `~/.marvin/` (change it with `MARVIN_DATA_DIR`). Per-user state across projects. Transcripts live here, so treat it as private.
- **The project**, `<workDir>/.marvin/` and `<workDir>/graphify-out/`. State about one project, kept next to its code.
- **App preferences**, the macOS `UserDefaults` domain `net.marvin.macos`.

Logs go to `~/Library/Logs/MARVIN/`: `sidecar.log` and `exceptions.log`.

## Data directory

```
~/.marvin/
├── projects.json              registered projects
├── active-project.json        the last opened project
├── cost-tracker.json          spend ledger
├── auth-config.json           optional (0600): credentials set in Settings
├── honeycomb.json             optional: global Honeycomb config
├── role-models.json           model per role
├── role-efforts.json          effort per role
├── plugin-sources.json        where installed plugins came from
├── sandbox.json               optional: the shell command sandbox setting (ADR-0150)
├── background-jobs.json       running background jobs, reconciled at start
├── memory-state.json          sidecar memory readings
├── core-skills/               MARVIN's own skills, rewritten by the app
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
├── practice/                            practice loop: config, rules, per-project ledgers
├── supervisor/                          supervisor token, per-project ledger, inbox and messages
├── merge-scratch/<projectId>/           temporary worktrees for supervisor merges
└── heap/                                heap snapshots, only if enabled
```

Not everything exists on every install. The global Honeycomb file is read from `~/.marvin/honeycomb.json` even when `MARVIN_DATA_DIR` points elsewhere.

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

Written by [`projects.ts`](../../sidecar/packages/runtime/src/projects.ts) through [`/api/projects`](./api.md). The `id` is derived from `workDir`.

### `cost-tracker.json`

One entry per turn, with `at`, `projectId`, `costUsd` and token counts. [`cost-tracker.ts`](../../sidecar/packages/runtime/src/cost-tracker.ts) sums them for `/api/cost`. Deleting the file resets the totals.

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

MARVIN does not edit your `.gitignore`. It adds `.marvin/worktrees/`, the closed-backlog index and symlinked dependency folders to `.git/info/exclude`. Decide for yourself what else to commit. Committing `memory.md` and `memory/` shares them with your team. Do not commit `honeycomb.json`. See the [isolation contract](../concepts/isolation-contract.md) and [Graphify integration](../concepts/graphify-integration.md).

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
| `marvin.autoStartSidecar` | start the sidecar with the app (default on) |
| `marvin.wordWrap`, `marvin.autoSave`, `marvin.indentSize` | editor |
| `marvin.panes` | which panes are shown |
| `marvin.onboarding.completed` | first-run flag |
| `marvin.update.lastCheckAt`, `marvin.update.skippedVersion` | update check |
| `marvin.chatTabs.<projectId>`, `marvin.lastSession.<projectId>` | open tabs |
| `marvin.openTabs.<projectId>`, `marvin.selectedFile.<projectId>`, `marvin.recentFiles.<projectId>` | editor tabs and files |
| `marvin.previewUrl.<projectId>` | preview pane URL |

Other keys store window sizes, pane splits and list filters. Login-at-startup is a macOS login item, not a key.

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
