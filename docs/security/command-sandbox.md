# Command sandbox

An optional macOS sandbox for the shell commands MARVIN's model runs. Off by
default. Turn it on in **Settings ▸ Permissions ▸ Sandbox shell commands**; it
applies to every project from the next turn. Why it is built this way:
[ADR-0150](../decisions/0150-an-opt-in-sandbox-for-the-shell-commands.md).

The permission gate reads what a command says. The sandbox limits what it can do
once it runs. Your permission strategy is unchanged.

## What a command can do with it on

| | |
|---|---|
| Write | the tab's checkout and its git directory, `/tmp`, `$TMPDIR`, package caches, your extra folders |
| Not read | `~/.ssh`, `~/.aws` and other cloud credential folders, `~/.gnupg`, MARVIN's data directory, `~/Library/Keychains` (files) |
| Network | any host, and localhost ports |

Package caches: `~/.npm/_cacache`, `~/.npm/_logs`, `~/Library/pnpm/store`,
`~/Library/Caches/pnpm`, `~/.cargo/registry`, `~/.cargo/git`,
`~/Library/Caches/org.swift.swiftpm`, `~/.gradle/{caches,wrapper,daemon}`,
`~/.m2/repository`. In a tab worktree, the linked `node_modules`, `.venv` and
similar folders are writable too.

Add more under **Extra writable folders**, one absolute or `~/` path per line.
The setting is `sandbox.json` in MARVIN's data directory (`~/.marvin`). Nothing
inside a project can change it.

There is no "run without the sandbox" retry. If a command needs more, add the
folder, turn the sandbox off, or run the command yourself in the Terminal pane.
If the sandbox cannot start, the command fails and says so.

## What it does not cover

- MARVIN's Read, Edit and Write tools (the permission gate covers them), MCP
  servers, and the Terminal pane.
- Keychain items: macOS serves them to any command that asks.
- The network. A command can reach any service on this machine, MARVIN's own
  API included. **Treat the sandbox as protection against mistakes, not against
  a repository written to attack you.**
- Your own `~/.claude/settings.json`: its `sandbox` entries and `allow` rules
  add to these.
- Package caches are shared with builds that run outside the sandbox.

Background jobs run under a similar, simpler sandbox: the same folders and
denied reads.

## What stops working

| You will see | Why | Instead |
|---|---|---|
| `Permission denied (publickey)` from git | `~/.ssh` and the SSH agent are closed | use an HTTPS remote, or push from the Terminal pane |
| Cannot connect to Docker | the Docker socket would reach any folder | run it in the Terminal pane |
| Chromium stops at `bootstrap_check_in … Permission denied` | macOS does not allow it in a sandbox | use the Playwright MCP tools; no recordings |
| `could not lock config file .git/config` | git config and hooks are read-only | change git config yourself |
| `git init` or `clone` fails inside the checkout | same | do it under `$TMPDIR` |
| `sandbox_apply: Operation not permitted` from `swift build` | SwiftPM sandboxes itself | `swift build --disable-sandbox` |
| A database driver or tool cannot resolve a host | it ignores the sandbox's proxy | run it in the Terminal pane |

In a Node project you may see `EnvHttpProxyAgent is experimental`; it is harmless. An implementer
subagent cannot write to its own worktree from a command.
