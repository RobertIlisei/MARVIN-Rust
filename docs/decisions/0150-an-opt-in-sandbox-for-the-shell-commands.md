# ADR-0150 — An opt-in OS sandbox for the shell commands

- Status: accepted
- Date: 2026-12-27

## Context

The permission gate judges a command by its text. A command that passes can
still write anywhere the user can, and read anything the user can. The Agent SDK
has a `sandbox` option (Seatbelt on macOS) that confines Bash at the OS level.

Measured on SDK 0.3.354 before building, because the defaults are not what one
would guess:

- Writes are limited to the working folder, a private temp folder and, in a
  linked worktree, the main `.git`. `/tmp` and package caches are not writable.
- Reads are open except common credential folders (`~/.ssh`, `~/.aws`, …).
- Binding a port is refused unless `allowLocalBinding` is set.
- `dangerouslyDisableSandbox` reaches `canUseTool`, where MARVIN's `auto`
  strategy would have allowed it.
- `curl https://…` fails: macOS certificate checks need
  `com.apple.TrustEvaluationAgent`.
- A sandbox that cannot start fails the command; it does not run unconfined.

## Decision

**A setting, off by default, that runs the model's shell commands inside an OS
sandbox.** Off, a turn's options are what they were before.

- **App-wide, stored in `<data dir>/sandbox.json`** (`enabled`, `allowWrite`),
  written by Settings and read by the sidecar at the start of every turn and
  job. App-wide because it is a statement about this machine, and the one
  project-side alternative is a file in the repository, which whoever wrote the
  repository controls. No HTTP route writes it: a sandboxed command can reach
  localhost but not the data directory. A damaged file means **on**.
- **The gate keeps deciding.** `autoAllowBashIfSandboxed: false`.
- **No escape hatch.** `allowUnsandboxedCommands: false`. A confirm card was the
  alternative, but an allow rule in the user's Claude settings would skip
  `canUseTool`, so a card could not be promised in every posture.
- **Fail closed.** `failIfUnavailable: true`.
- **Writes:** the tab's checkout, the git directory, `/private/tmp`, `$TMPDIR`,
  the cache folders of npm, pnpm, cargo, SwiftPM, Gradle and Maven, the
  dependency folders MARVIN linked into the worktree, and the user's own list.
  Not a tool's whole home: `~/.cargo/bin`, `~/.gradle/init.d` and `~/.npm/_npx`
  hold code that later runs unconfined. The linked folders come from
  `.marvin/worktree.json`, so only known dependency names that resolve inside
  the project are opened.
- **Reads denied:** the credential preset, MARVIN's data directory (except its
  skill scripts and the session's own long outputs) and `~/Library/Keychains`.
- **Network open.** Any host, through the SDK's proxy, and ports on localhost.
  The point is what a command can change on this machine; a host list would
  break installs on day one.
- **Edit / Write** are not sandboxed. While it is on, deny rules keep them off
  the data directory and `~/.claude/settings*.json`, either of which could
  switch the sandbox off.
- **Background jobs** (`run_background_job`) spawn outside the SDK, so they run
  under `sandbox-exec` with MARVIN's own profile: the same folders and denied
  reads; no Apple Events, app launching, launchd jobs or preference writes; no
  Docker or SSH-agent socket. It allows everything else, so it is weaker than
  the SDK's deny-by-default profile.

## Consequences

- Positive: a mistaken or injected command cannot change files outside the tab's
  work, or read the usual secrets from disk.
- Negative: this is damage limitation, not a security boundary.
  - A command can reach every localhost service, **MARVIN's own API included**,
    and ask it to do what the sandbox refuses. The text rule of ADR-0127 §5 is
    all that stands there, and a script hides its text.
  - Keychain items are served by a system daemon and stay readable.
  - Writable caches are shared with unsandboxed builds.
  - MCP servers, hooks in the user's Claude settings, and `excludedCommands` or
    `allow` entries there are outside it or widen it. They are the user's files.
- What stops working while it is on: git over SSH; Docker and Testcontainers;
  Chromium started from a command (`marvin:browser` recordings, `playwright
  test`; the Playwright MCP still works); `git config`, `git remote add`, `git
  init` or `clone` inside the checkout; SwiftPM without `--disable-sandbox`;
  drivers that ignore the proxy. Node prints an `EnvHttpProxyAgent is
  experimental` warning. An implementer subagent (ADR-0081) cannot write its own
  worktree from a command.
- Follow-ups: a launch secret on MARVIN's API would close the localhost route.

## Scope of Done

- [x] With no `sandbox.json`, a turn has no `sandbox` option and a job spawns as before.
- [x] With it on, a real turn in a linked worktree writes inside, is refused outside, and commits.
- [x] The same turn cannot read a secret in a denied folder, and can bind a localhost port.
- [x] `dangerouslyDisableSandbox` does not run a command unconfined.
- [x] A background job cannot write outside.
- [x] Files in the project cannot turn it off or widen it.
- [ ] Settings shows the toggle with what it does and does not cover.

## Alternatives considered

- Per-project setting: nowhere to keep it that the repository cannot write,
  short of a second per-project store for one boolean.
- A field on each chat request: server-started turns would need it remembered,
  and a command could post a request without it.
- `@anthropic-ai/sandbox-runtime` for jobs: a second copy of the SDK's sandbox
  as a new dependency.
- Refusing background jobs while on: builds longer than the Bash timeout would
  have nowhere to run.

## Related

[Guide](../security/command-sandbox.md), ADR-0107, ADR-0110, ADR-0127.
