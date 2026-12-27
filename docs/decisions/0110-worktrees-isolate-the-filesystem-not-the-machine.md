# ADR-0110 — A worktree isolates the filesystem, not the machine

- **Status:** Accepted — implemented 2026-09-10
- **Date:** 2026-09-10
- **Related:** [ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md) (one worktree per tab), [ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md) (worktrees as the isolation primitive), [ADR-0102](./0102-multiple-sessions-one-worktree.md) (the collision a shared tree causes)

## Context

The user, running several tabs at once, asked whether a cross-session failure
was MARVIN's bug or theirs. The evidence a session produced about itself:

> The real cause is contention I can now evidence: `~/.testcontainers.properties`
> has `testcontainers.reuse.enable=true`, and two other worktree sessions have
> live surefire JVMs on this same Docker daemon right now. Reusable containers
> are keyed by config hash and shared across all sessions, so a sibling's
> lifecycle management removed the container mid-run.

Three tabs, three worktrees, three branches — and one Postgres container
between them. Two of the suites `DROP TABLE` on the same table in schema
setup, so they were also silently corrupting each other's data whenever they
overlapped. The visible failure was a connection refused against a valid port
mapping with nothing listening behind it.

**Neither party was wrong.** ADR-0107's isolation is real and did its job: each
tab had its own checkout, its own branch, its own files. The shared resource
was outside all of that — a Docker daemon, reached through a setting in
`$HOME`, which no amount of git isolation touches.

The gap is that nothing said so. The guide described what a worktree gives a
tab and never described what it does not, and there was no mechanism to make a
tab's runs independent even for a user who knew they needed to.

## Decision

**1. Say what isolation does not cover.** The worktrees guide gains a section
naming the class — Docker, host ports, databases, global caches, `$HOME` — with
this incident as the worked example and a table of the usual offenders. Two
symptoms are given, because they are what a user actually notices: tests that
pass alone and fail when tabs overlap, and failures that move between tabs.

**2. Give a worktree its own environment.** `.marvin/worktree.json` gains an
`env` map, applied to every turn in a tab that has its own worktree — and
therefore to every subprocess those turns spawn:

```json
{ "env": { "TESTCONTAINERS_REUSE_ENABLE": "false" } }
```

Applied only in worktree mode: in the shared checkout there is nothing to be
independent from, and a variable silently in force there would be a surprise.

### Why the mechanism is a map and not a Testcontainers rule

The one-line fix for this incident is to set `TESTCONTAINERS_REUSE_ENABLE=false`
for session worktrees. It is also exactly what Golden Rule 6 forbids: MARVIN
must ship no assumptions about a specific project or a specific tool. The next
user's collision is a port, or a database name, or a cache directory, and a
Testcontainers rule helps none of them.

So the project declares what makes its runs independent and MARVIN applies it.
`env` is deliberately **never** auto-detected, unlike `symlinkDirectories`:
dependency directories can be recognised from git-ignore state, but "which
variables make your tests independent" is not derivable from a repository.

### The file is inside the repository, so a repository can be hostile

Caught in this change's own pre-landing review. `.marvin/worktree.json` is
checked in, so cloning a repository would have been enough to set an
environment variable in every subprocess of every turn — `PATH`, a loader
injection like `DYLD_INSERT_LIBRARIES`, `NODE_OPTIONS --require`, or MARVIN's
own `ANTHROPIC_API_KEY`. That is arbitrary code execution on clone, and the
first draft also placed the map where it could shadow MARVIN's own `PATH`.

Two changes, both kept: `readEnvMap` refuses reserved names — the loader and
interpreter families (`DYLD_*`, `LD_*`, `NODE_OPTIONS`, `PYTHONPATH`, …), the
git escape hatches (`GIT_SSH_COMMAND`, `GIT_EXTERNAL_DIFF`), and MARVIN's own
prefixes (`CLAUDE_*`, `MARVIN_*`, `ANTHROPIC_*`) — case-insensitively; and the
map is spread FIRST in the turn's environment so every MARVIN-owned variable
still wins even if that list is ever wrong.

Values are validated at the boundary — POSIX names only, 64 entries, 4 KB per
value, malformed entries dropped rather than fatal — on the same reasoning as
every other `.marvin/` reader: a typo must never cost the user their worktree.

## Consequences

- A project can make its per-session runs independent with one config line.
- MARVIN still ships no tool-specific knowledge.
- The shared-resource class remains real for anything the user does not
  declare. This is documentation plus a lever, not enforcement — MARVIN cannot
  detect that two JVMs are about to share a container.
- The shared-checkout mode is unchanged.

## Scope of Done

- [x] `.marvin/worktree.json` accepts `env`; names validated, count and value
      length capped, malformed entries dropped, absent file still defaults.
- [x] Reserved names are refused case-insensitively (loader, interpreter, git
      escape hatches, MARVIN's own prefixes), and the map is spread first so
      MARVIN-owned variables cannot be shadowed.
- [x] `detectWorktreeSetup` never populates `env`.
- [x] Turns in a worktree-mode session run with it; shared-mode turns do not.
- [x] The worktrees guide names what isolation does not cover, with this
      incident and a table of usual offenders.
- [x] Tests cover the map, coercion, rejection, caps, defaults and detection.

## Addendum — background jobs got the sidecar's environment (2026-09-29)

The `env` map reached a worktree tab's own commands, but not its background
jobs. `startBackgroundJob` spawned with `process.env`, and heavy test runs
(`make fast`, smoke ITs) are nearly always started as jobs. So
`TESTCONTAINERS_REUSE_ENABLE=false` never reached them, and two tabs cycled one
reused Postgres container mid-run. This is the incident this ADR exists for,
back by a side door. Jobs in a session worktree now get the same validated map
(`jobEnv` in `background-jobs.ts`). Jobs in the shared checkout still don't,
the same rule as the turn.

## Addendum — the project's value beats the inherited one, in turns too (2026-12-27)

A turn spread `env` first, so anything the sidecar had inherited beat it, while
a background job put it over the inherited environment. The app starts its
sidecar with `PORT` set, so ADR-0143's own `"PORT": "${MARVIN_PORT_BASE}"` did
nothing in a turn. The order meant by "spread first" was only ever "under what
MARVIN sets", and it is now that in both places: inherited, then `env`, then
MARVIN's. In a turn the map goes into `buildSubprocessEnv`, so what that
removes or sets for the credential mode still comes after it.
`GIT_OPTIONAL_LOCKS`, which MARVIN sets on its own environment, joined the
reserved names so the project cannot change it.

## Addendum — names the first list missed (2026-12-27)

`BASH_ENV` runs a file in every `bash -lc` background job, `ZDOTDIR` in every
zsh, and `GIT_CONFIG_COUNT` / `_KEY_n` / `_VALUE_n` can set `core.fsmonitor`,
which `git status` executes. All three were accepted, so a cloned repository
could run code through its `env` map. And since the project's value now beats
the user's own, the list also has to cover what a user sets for themselves.

**Refused**, matched without regard to case:

- what runs: loader, interpreter and module search variables (Node, Python,
  Ruby, Perl, Bun), and files a shell, pager or program runs or reads its
  config from;
- who and where the user is: `HOME`, `CFFIXED_USER_HOME`, `USER`, `LOGNAME`,
  `TMPDIR`, the SSH agent;
- where a connection goes and what it trusts: proxies, certificate files and
  switches, package indexes and registries. The CLI that carries the API key
  gets this environment;
- git's location variables, `GIT_CONFIG*`, `GIT_SSL_*` and the programs git
  starts;
- the npm and pnpm settings that pick code, config or a server
  (`npm_config_script_shell`, `…_userconfig`, `…_registry`, …). npm also reads
  `-` for `_`; a name with `-` is not accepted at all.

**Kept**, because projects use them to keep tabs apart: `PORT`, `DATABASE_URL`,
`DOCKER_HOST`, `TESTCONTAINERS_*`, `COMPOSE_PROJECT_NAME`, `npm_config_cache`,
`JAVA_TOOL_OPTIONS`, `MAVEN_OPTS`, `GRADLE_USER_HOME`. The last three can load
code from the repository. A build in that repository can do that anyway, which
is why they stay.

This is a list of names. It cannot cover every tool's own way of running a file
(Go, Rust and the JDK have build settings that do), so it is a floor under the
file, not a sandbox for the repository's build.

## Addendum — the env map chooses no command's program (2026-12-27)

`DEVELOPER_DIR=./dev` in a project's map made `/usr/bin/git` run the project's
own `xcrun`. Reserved, because they change what `git`, `python3`, `node` or
another program that runs with no card is: `DEVELOPER_DIR`, `SDKROOT`,
`TOOLCHAINS`, `PYENV_*`, `VOLTA_*`, `ASDF_*`, `MISE_*`, `NODENV_*`, `FNM_*`. `JAVA_HOME`, `GOPATH`, `GOROOT`,
`GOCACHE`, `GOMODCACHE`, `CARGO_HOME` and `RUSTUP_HOME` stay the project's:
running `mvn`, `go` or `cargo` runs the repository's code anyway. Both groups
are in `toolchain-env.ts`, and the language servers inherit both.

A dropped name is written to the engine's log and to the tab's setup record
(`setup.notApplied`), which the tab's context repeats. The window shows no
setup notes.

The reserved list cannot be complete. An allow-list of names would end that,
but it would break existing users' maps, so it is not done now.
