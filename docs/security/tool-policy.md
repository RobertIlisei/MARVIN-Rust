# Tool permission policy

Every tool call the agent makes is classified by
[`classifyToolCall`](../../sidecar/packages/tools/src/policy.ts) as **auto**,
**confirm** or **deny**. The [confirm gate](../concepts/confirm-gate.md) enforces
it through the Agent SDK's `canUseTool` callback. The source file is
authoritative; this page summarises it.

The gate reads what a tool call says. It is not a sandbox. Code that MARVIN runs
for you runs as your user, unless you turn on the
[command sandbox](./command-sandbox.md).

## Permission strategies

| | auto class | confirm class | deny class |
|---|---|---|---|
| `gated` (asks first) | runs | asks you | refused |
| `auto` (default) | runs | runs, and is logged | refused |
| `full` (full auto) | runs | runs, and is logged | refused |

`auto` still asks before:

- a tab in its own worktree reaches into the main checkout;
- a shared tab writes outside its lane;
- a command moves `HEAD` or rewrites history while another live session shares
  the checkout;
- a command spends CI minutes.

`full` waives the first three. It still asks before spending CI minutes. In every
strategy, `AskUserQuestion` and plan approval reach you.

A turn the [supervisor](../guides/supervisor.md) started or answered into runs
`full` as `auto`, and acts reserved for you still ask.

Ask and Plan modes are read-only: mutating calls are refused whatever the
strategy.

A `PermissionRequest` hook in your own `~/.claude/settings.json` can answer in
place of MARVIN's confirm card.

A confirm card that nobody answers is denied after 5 minutes
(`MARVIN_CONFIRM_TIMEOUT_MS`). Questions from the model have no timer.

## Base classes

| Tool | Class |
|---|---|
| `Read`, `Grep`, `Glob` | auto |
| `WebFetch`, `WebSearch` | confirm |
| `Edit`, `Write`, `NotebookEdit` | confirm |
| `Bash` | confirm, unless every stage is on the read-only list |
| `Agent` (subagent dispatch) | auto for `advisor`, `scout`, `implementer`, `general-purpose`, `graph-extractor`, `Explore`, `Plan`; confirm otherwise |

## Read-only Bash

The auto list is narrow. It covers read-only git (`status`, `log`, `diff`,
`show`, `rev-parse`, `branch`, `blame`), a few package queries (`npm ls`,
`npm outdated`, `pnpm list`, `pnpm why`), `node --version`, `pwd`, `whoami`,
`uname`, `date`, `ls`, `cat` of one file, `echo`, `printf`, `curl -s` / `-I`,
and read-only filters (`head`, `tail`, `wc`, `grep`, `cut`, `tr`, …) as later
pipe stages. Command substitution, file redirection (other than `/dev/null`) and
git options that write are excluded. Every chained stage must qualify.

`npm run`, type checks, linters and test runners are **not** on it. They confirm
under `gated`.

## Hard denies

Refused in every strategy:

- **Mass deletion:** `rm -rf` on `/`, `~`, `$HOME`, `..` or `*`; the same loss by
  other spellings; moving or overwriting your home or a system folder, or writing
  to a disk device.
- **Git history and work:** `git push --force`, `-f`, `+refspec`, `--mirror`;
  `git reset --hard`; `git checkout -- …`; `git clean -f`.
- **Databases and permissions:** `drop database/table/schema`, `chown -R /`,
  `chmod -R 777`.
- **Pipe to shell:** `curl … | sh`, `wget … | bash`.
- **Killing by name:** `pkill`, `killall`, `kill $(pgrep …)`. They hit other
  sessions' processes.
- **Publishing:** `gh release create/edit/upload/delete`, `npm`/`pnpm`/`yarn`/`bun publish`,
  `cargo publish`, `twine upload`, `docker push`, tag pushes, release workflow
  runs.
- **Backgrounding:** `&`, `nohup`, `setsid`, `disown`, and the SDK's
  `run_in_background`. Use
  [background jobs](../guides/background-work.md) instead.
- **Weakening tests:** adding `.skip` / `.only` / similar, commenting out
  assertions or removing all of them in a test file.
- **MARVIN's own controls:** tool calls that name MARVIN's control routes or the
  supervisor's data.
- **Pushing from a worktree tab:** `git push` and merge request creation. Merge
  locally or use **Prepare MR** in the Sessions pane.

Some of these are pattern matches on the command text and can be evaded or
misfire. Treat them as a safety net, not a boundary.

Note what is **not** denied: `sudo`, reading `.env` or key files, and
`git config --global` are not on the hard-deny list.

## MCP tools

MARVIN's own in-process servers (`marvin-graph`, `marvin-memory`,
`marvin-backlog`, `marvin-control`, `marvin-obsidian`) are auto, except
`obsidian_init`, which confirms. Every other `mcp__*` tool, including those from
plugins, is treated as confirm.

## Subagents

A call made by a subagent cannot change the main working tree: writes and unsafe
Bash from a subagent are denied. The exception is an **implementer** bound to a
git worktree MARVIN created; it may write there, and you merge its branch.
Plugin agents are read-only.

## Direct user actions

The file tree and Source Control panel do not go through the model. Each has its
own classifier, with a confirm token for risky operations.

**Files** ([`fs-write-policy.ts`](../../sidecar/packages/tools/src/fs-write-policy.ts)):
create, save (up to 5 MB), rename, move and move-to-Trash run directly inside
the project. Secret-named files and permanent delete confirm. Paths inside
`.git`, `node_modules` and similar, or outside the project, are refused.

**Git** ([`git-write-policy.ts`](../../sidecar/packages/git/src/git-write-policy.ts)):
stage, unstage, commit and clean branch switches run directly. Discarding
changes, deleting untracked files or unmerged branches, amending a pushed commit
and `--force-with-lease` confirm. Plain `push --force` is refused.

## Audit

Under `auto` and `full`, and for auto-allowed edits and commands under `gated`,
MARVIN appends a line to `<project>/.marvin/auto-audit.jsonl`. The activity
popover shows the tail.

## Changing the policy

Add to the auto list only commands that cannot change anything. A new hard deny,
or removing one, needs a note in `docs/decisions/`.

## Related

- [Confirm gate](../concepts/confirm-gate.md)
- [ADR-0004](../decisions/0004-structural-confirm-gate.md), [ADR-0008](../decisions/0008-user-initiated-write-channel.md), [ADR-0012](../decisions/0012-source-control-mutation-channel.md), [ADR-0077](../decisions/0077-ai-native-sdlc-selective-adoption.md), [ADR-0115](../decisions/0115-full-auto-is-the-third-posture.md)
