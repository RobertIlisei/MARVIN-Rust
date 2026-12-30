# ADR-0150 — An opt-in sandbox for the shell commands

**Status:** Accepted · **Date:** 2026-12-27

## Context

The permission gate reads what a command says. It cannot know what `npm test` or a build script does after it has started, and in `auto` and `full` nobody is asked. macOS can limit a process and everything it starts. The `claude` program can put its shell commands under such a limit, with settings the host gives it.

A sandbox also stops things people need: Docker, git over SSH, some package managers. Switched on for everyone, it would be switched off by most.

## Decision

1. **Off by default.** The switch is "Sandbox shell commands" in Settings ▸ Permissions, with a field for extra writable folders. It applies to every project and changes nothing in the permission strategy.
2. **The setting is `sandbox.json` in MARVIN's data directory**, with `enabled` and `allowWrite`. It is read at the start of each turn and of each background job. No file means off. A file that cannot be read, or an `enabled` that is anything but `false`, means on. Extra folders must be absolute or start with `~/`. Nothing in a project can change it, and the engine has no route that writes it.
3. **No way around it.** If the sandbox cannot start, the command does not run. The model cannot ask for a command outside the sandbox. A sandboxed command is not allowed because it is sandboxed: the gate decides as before.
4. **It covers** the shell commands of a turn, subagents included, and the commands of background jobs.
5. **Writing** is possible in the tab's checkout and its git data, `/private/tmp` and the temporary folder, the package caches listed in the guide, the user's extra folders, and in a worktree tab the linked dependency folders (`node_modules`, `.venv`, `venv`, `.pnpm-store`, `vendor`, `.yarn/cache`, `.gradle`), if they really lie inside the project and not under `.git` or `.marvin`.
6. **Never written:** MARVIN's data directory, other tabs' worktrees from a tab in the shared checkout, the `.git` file that links a worktree to its repository, and the user's Claude settings. For jobs also git's hooks and config, and the project's `.claude/settings.json`, `.claude/settings.local.json` and `.mcp.json`.
7. **Never read:** the data directory, except MARVIN's own skills and the tool output of this session; `~/Library/Keychains`; and the usual credential places, such as `~/.ssh`, `~/.aws`, `~/.azure`, `~/.config/gcloud` and `~/.gnupg`.
8. **The network stays open**, to any host and to local ports. MARVIN does not filter by host.
9. **Jobs have a profile of MARVIN's own.** They run under `/usr/bin/sandbox-exec`, because no `claude` program is there to do it. The profile allows by default, refuses writes outside rule 5 and reads of rule 7, and blocks Apple events, opening apps, registering launch jobs, changing preferences, and the sockets of Docker and of launch agents. It is weaker than the sandbox of a turn, which refuses by default.
10. The full list, with what stops working, is the guide [Command sandbox](../security/command-sandbox.md). The app says the short form next to the switch.

## Consequences

- A script that goes wrong can still damage the checkout, but not the home folder, other projects or MARVIN's data.
- **Not covered:** the `Read`, `Edit` and `Write` tools, MCP servers, the Terminal pane, passwords that the Keychain service hands out, and services on this machine that listen on a port, MARVIN's own API included. The user's key ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)) keeps the answers that only the user may give out of a command's reach; other routes stay reachable.
- It does not stop data from leaving: a command can read the project and has the network.
- Package caches are shared with everything else on the machine. A command can change what another project installs later.
- The user's own Claude settings can widen the sandbox of a turn.
- **What stops working in a command:** git over SSH, Docker, starting Chromium, `git config`, `git init` and `git clone` inside the checkout, `swift build` without `--disable-sandbox`, and programs that ignore the proxy settings. An implementer subagent cannot write in its worktree from a command.

## Where it is enforced

- `rust/runner/src/sandbox.rs`: the settings of a turn; `rust/runner/src/run.rs`: `sandbox::turn`.
- `rust/followups/src/sandbox.rs`: the profile of a job; `rust/followups/src/jobs.rs`: where a job starts.
- `macos/MARVIN/CommandSandboxSettingsRows.swift`, `macos/MARVINLogic/CommandSandboxSetting.swift`: the switch and the file; tests in the suite `command-sandbox-setting` of `macos/MARVINTests/main.swift`.

## Alternatives not taken

- On by default: it breaks Docker and git over SSH without a word of warning.
- A setting for each project in the project's folder: a cloned repository could switch it off.
- Fall back to an unsandboxed run when a command fails: every failure would become a way out.
- A list of allowed hosts: package registries, mirrors and private servers differ for each project.
