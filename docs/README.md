# MARVIN documentation

Find a page by what you want to do.

## Start

- [Overview](./getting-started/overview.md): what MARVIN is, who it is for, what it will not do
- [Quickstart](./getting-started/quickstart.md): install, credentials, first session
- [Troubleshooting](./guides/troubleshooting.md)

## Use

- [Tabs and sessions](./guides/tabs-and-sessions.md): the tab strip, the Sessions pane, notices
- [Worktrees](./guides/worktrees.md): one git worktree per chat tab, merging, closing
- [Source control and review](./guides/source-control.md): commit, branches, and what the assistant changed
- [Rewind](./guides/rewind.md): take a tab back to an earlier message
- [Backlog](./guides/backlog.md): parking follow-up work and closing it
- [Background jobs and wake-ups](./guides/background-work.md)
- [Plugins and skills](./guides/plugins-and-skills.md): opt in per project
- [Obsidian vault](./guides/obsidian.md): read the project's notes as a vault
- [Supervisor](./guides/supervisor.md): let one session watch and steer your tabs, within limits you set
- [Practice loop](./guides/practice.md): rules learned from your own sessions
- [Workflows](./guides/workflows.md): Ask, Plan and Agent with examples
- [Code navigation](./guides/code-navigation.md): language servers for the assistant
- [Browser checks](./guides/browser-checks.md): the recording a UI check leaves
- [Honeycomb](./guides/honeycomb.md): optional telemetry export
- [Sessions](./operations/sessions.md): persistence and resume
- [Cost tracking](./operations/cost-tracking.md)
- [Health checks](./operations/health.md)
- [Keyboard shortcuts](./reference/shortcuts.md)

## Understand

- [Architecture at a glance](./getting-started/architecture.md): the parts, one message from start to end, the crates
- [Single assistant, not an agent team](./concepts/single-assistant.md)
- [How MARVIN works](./concepts/eight-phase-workflow.md)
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
- [IDE parity](./reference/ide-parity.md): what an IDE has, and what MARVIN has
- [White paper](./whitepaper/WHITEPAPER.md) and [technical reference](./whitepaper/TECHNICAL-REFERENCE.md)
- [Observability](./operations/observability.md)

## Contribute

- [Contributing](../CONTRIBUTING.md)
- [Local setup](./development/local-setup.md)
- [Building the app](../macos/BUILD.md) and the [map of the engine](../rust/MAP.md)
- [Workspace layout](./development/workspace.md)
- [Testing](./development/testing.md)
- [Releasing](./development/releasing.md): build, package, publish and the Homebrew cask
- [Definition of done](./development/definition-of-done.md)
- [Design system](../DESIGN.md), [pane standard](./design/pane-standard.md) and [screen inventory](./design/screen-inventory.md)
- [Pictures still to take](./assets/SHOTS.md)

## Records

- [Architecture decisions](./decisions/README.md): why it is built the way it is
- [Changelog](../CHANGELOG.md): what MARVIN can do
- [Roadmap](./roadmap.md)
- [The supervisor acts for the user](./plans/supervisor-mandate.md): the plan in build

## Which source wins

1. **Code.** If a page and the code disagree, the code is right. Please report it.
2. **[Decisions](./decisions/README.md).** A change that conflicts with an accepted record needs a new record.
3. **[Changelog](../CHANGELOG.md) and [roadmap](./roadmap.md)** for what exists and what is open.
4. **Everything else** explains.

MARVIN's source holds no assumptions about any particular project. Those belong
in the project itself: its instruction files, its decision records and
`.marvin/memory.md`. See [ADRs and project memory](./concepts/memory-and-adrs.md).
