# MARVIN documentation

Find a page by what you want to do.

## Start

- [Overview](./getting-started/overview.md): what MARVIN is, who it is for, what it will not do
- [Quickstart](./getting-started/quickstart.md): install, credentials, first session
- [Troubleshooting](./guides/troubleshooting.md)

## Use

- [Tabs and sessions](./guides/tabs-and-sessions.md): the tab strip, the Sessions pane, notices
- [Worktrees](./guides/worktrees.md): one git worktree per chat tab, merging, closing
- [Backlog](./guides/backlog.md): parking follow-up work and closing it
- [Background jobs and wake-ups](./guides/background-work.md)
- [Plugins and skills](./guides/plugins-and-skills.md): opt in per project
- [Obsidian vault](./guides/obsidian.md): read the project's notes as a vault
- [Supervisor](./guides/supervisor.md): let one session watch and steer your tabs, within limits you set
- [Practice loop](./guides/practice.md): rules learned from your own sessions
- [Workflows](./guides/workflows.md)
- [Sessions](./operations/sessions.md): persistence and resume
- [Cost tracking](./operations/cost-tracking.md)
- [Health checks](./operations/health.md)
- [Keyboard shortcuts](./reference/shortcuts.md)

## Understand

- [Architecture at a glance](./getting-started/architecture.md): processes, surfaces, storage
- [Single assistant, not an agent team](./concepts/single-assistant.md)
- [The eight-phase workflow](./concepts/eight-phase-workflow.md)
- [Per-project isolation](./concepts/isolation-contract.md)
- [The confirm gate and permission modes](./concepts/confirm-gate.md)
- [Executor and advisor](./concepts/advisor-strategy.md)
- [Graphify: the knowledge graph comes first](./concepts/graphify-integration.md)
- [ADRs and project memory](./concepts/memory-and-adrs.md)
- [Vision](./business/vision.md)

### Security

- [Credentials](./security/credentials.md)
- [Tool permission policy](./security/tool-policy.md)
- [Command sandbox](./security/command-sandbox.md): the optional OS sandbox for shell commands
- [Data flow](./security/data-flow.md): what leaves your machine and what does not

## Reference

- [HTTP API](./reference/api.md)
- [Environment variables](./reference/env-vars.md)
- [Storage layout](./reference/storage.md)
- [MCP servers](./reference/mcp-servers.md)
- [IDE parity](./reference/ide-parity.md)
- [White paper](./whitepaper/WHITEPAPER.md) and [technical reference](./whitepaper/TECHNICAL-REFERENCE.md)
- [Observability](./operations/observability.md)
- [Delivery metrics for this repo](./operations/sdlc-metrics.md)

## Contribute

- [Contributing](../CONTRIBUTING.md)
- [Local setup](./development/local-setup.md)
- [Workspace layout](./development/workspace.md)
- [Testing](./development/testing.md)
- [Definition of Done](./reviews/DEFINITION_OF_DONE.md)
- [Pane standard](./design/pane-standard.md) for the macOS left pane

## Records

- [Architecture decisions](./decisions/README.md): why it is built the way it is
- [Changelog](./history/CHANGELOG.md): what each release changed
- [Development log](./history/development-log.md): dated engineering notes
- [Roadmap](./roadmap.md) and its [archive](./history/roadmap-archive.md)
- Build plans, completed: [supervisor](./plans/supervisor.md), [supervision improvements](./plans/supervision-improvements.md)
- Design briefs: [supervisor interface](./design/supervisor-brief.md)
- Research: [multi-session management](./research/2026-09-09-multi-session-management.md), [an external system evaluated](./research/2026-09-23-jev-system-one-evaluation.md)
- Reviews and audits:
  [full audit, April 2026](./reviews/2026-04-26-full-audit.md),
  [security audit, May 2026](./reviews/2026-05-17-full-security-audit.md),
  [supervision field notes](./reviews/2026-11-11-supervising-marvin-field-notes.md),
  [UX review](./reviews/2026-11-24-ux-review.md),
  [supervisor lessons](./reviews/2026-12-26-supervisor-lessons.md),
  [accent chip contrast](./reviews/2026-12-27-accent-chip-contrast.md)

## Which source wins

1. **Code.** If a page and the code disagree, the code is right. Please report it.
2. **[Decisions](./decisions/README.md).** A change that conflicts with an accepted record needs a new record.
3. **[Changelog](./history/CHANGELOG.md) and [roadmap](./roadmap.md)** for what shipped and what is open.
4. **Everything else** explains.

MARVIN's source holds no assumptions about any particular project. Those belong
in the project itself: its instruction files, its decision records and
`.marvin/memory.md`. See [ADRs and project memory](./concepts/memory-and-adrs.md).
