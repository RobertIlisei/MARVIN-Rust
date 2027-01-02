# Overview

**MARVIN** is a native macOS IDE for pair-programming with one AI assistant. You
drive the vision and business decisions. MARVIN drives architecture, code,
tests, docs and security, and asks before the acts that are yours.

> "Here I am, brain the size of a planet, and they ask me to build a login page."

## What it is

- **Everyone has one job.** In each tab one assistant talks with you and writes
  the code. An advisor and scouts help it and cannot change your files. You can
  give each role its own model. See [Single assistant](../concepts/single-assistant.md).
- **Your own Claude Code.** MARVIN runs Claude through the
  [Claude Code](https://code.claude.com/docs) that you install on your Mac.
- **A native app** (SwiftUI and AppKit) with chat, file tree, editor, source
  control, terminal and browser preview, and a local engine written in Rust that
  listens on `127.0.0.1:3030`. See [Architecture](./architecture.md).
- **Several tabs at once.** Each tab can work on its own git branch, in its own
  worktree. See [Chat tabs](../guides/tabs-and-sessions.md).
- **Per project.** Instructions, ADRs, memory, backlog and graphs live in the
  project's own folder. See [Isolation](../concepts/isolation-contract.md).
- **Gated.** Every tool call is classified as run, ask or refuse, in code. See
  [Tool permission policy](../security/tool-policy.md).
- **A working method.** Understand, plan, verify, ship. See
  [How MARVIN works](../concepts/eight-phase-workflow.md).

## Features with their own guide

| Feature | Guide |
|---|---|
| Ask, Plan and Agent modes | [Workflows](../guides/workflows.md) |
| Tabs, Sessions pane, notices | [Tabs and sessions](../guides/tabs-and-sessions.md) |
| Worktrees and integration | [Worktrees](../guides/worktrees.md) |
| Commit, branches, review of changes | [Source control and review](../guides/source-control.md) |
| Back to an earlier message | [Rewind](../guides/rewind.md) |
| Background jobs and wakeups | [Background work](../guides/background-work.md) |
| Backlog | [Backlog](../guides/backlog.md) |
| Supervisor, queue, standing merge | [Supervisor](../guides/supervisor.md) |
| Practice (learned rules) | [Practice](../guides/practice.md) |
| Skills and plugins | [Skills and plugins](../guides/plugins-and-skills.md) |
| Obsidian | [Obsidian](../guides/obsidian.md) |

## What it is not

- **Not multi-agent orchestration.** Subagents do bounded side tasks and cannot
  change your working tree; an implementer may write only in its own worktree.
- **Not a sandbox.** Commands MARVIN runs for you run as your user.
- **Not cross-platform.** macOS only.
- **Not hosted.** There is no MARVIN server. Your prompts and the code MARVIN
  reads go to the model provider you choose. See [Data flow](../security/data-flow.md).
- **Not multi-user.** One person, one machine.

## What you need

- A Mac with Apple Silicon and macOS 14 or later.
- [Claude Code](https://code.claude.com/docs/en/setup) 2.1.354 or newer, which
  you install yourself.
- Its login on this Mac, or an API key from Anthropic or OpenRouter. Read Anthropic's rule first: [Credentials](../security/credentials.md).
- `git`, for tabs with their own branch.
- Optional: the `graphify` CLI for knowledge graphs, and Playwright's Chromium
  for browser work.

Install it with Homebrew, or build it yourself. See the
[Quickstart](./quickstart.md).
