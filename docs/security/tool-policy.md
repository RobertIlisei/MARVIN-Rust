# Tool permission policy

Every tool call the assistant makes is classified as **auto**, **confirm** or
**deny** by [`rust/policy/`](../../rust/policy/src/gate.rs). The
[confirm gate](../concepts/confirm-gate.md) enforces it before the call runs. The
source is authoritative; this page summarises it.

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

- a shell command in a worktree tab may write into the main checkout or another
  tab's tree, with `cp`, `tee`, `sed -i`, `rsync` or any other program that is
  known to write (an edit there is refused, not asked);
- a shell command in a worktree tab writes to a start-up file of your account,
  such as `~/.zshrc`, `~/.ssh` or a launch agent;
- a shared tab writes outside its lane;
- a command moves `HEAD` or rewrites history while another live session shares
  the checkout;
- a command in a worktree tab moves, renames or deletes the branch the tab was cut
  from;
- a worktree is removed by force;
- a command spends CI minutes;
- `worktree_merge` is called for a branch that the tab's own implementers did not
  write, or `git merge`, `git pull`, `git rebase`, `git cherry-pick`,
  `git reset`, `git checkout -B` or `git switch -C` takes in commits of such a
  branch (ADR-0081). Your own branches are merged without a card;
- a tool that MARVIN does not know is called (see [Unknown tools](#unknown-tools)).

`full` waives all of these except the last three and the one about the branch the
tab was cut from. In every strategy,
`AskUserQuestion` and plan approval reach you.

A turn the [supervisor](../guides/supervisor.md) started or answered into runs
`full` as `auto`, and acts reserved for you still ask.

Ask and Plan modes refuse edits, and every command that is not proven to only
read, whatever the strategy. The assistant can still record facts and backlog
items in `.marvin/`, start a background job whose command only reads, and
schedule or cancel wakeups and jobs.

A card that only `gated` raises is denied after 5 minutes without an answer
(`MARVIN_CONFIRM_TIMEOUT_MS`). The cards in the list above, and questions from the
model, have no timer.

## Base classes

| Tool | Class |
|---|---|
| `Read`, `Grep`, `Glob` | auto |
| `WebFetch`, `WebSearch` | confirm |
| `Edit`, `Write`, `NotebookEdit` | confirm |
| `Bash` | confirm, unless the command is proven to read only |
| `Agent` (subagent dispatch) | auto for `advisor`, `scout`, `implementer`, `general-purpose`, `graph-extractor`, `Explore`, `Plan`; confirm otherwise |
| Tools that act outside this Mac or outside the turn (`Workflow`, `CronCreate`, `PushNotification`, `Artifact` and similar) | confirm |

## Unknown tools

A newer Claude Code can bring tools that MARVIN has no rule for. Such a tool asks
in every strategy, and its name is written to the telemetry as
`gate.unknown_tool`. A subagent, a read-only turn and a turn without a window get
a refusal. When the program names such a tool as it starts, the engine's log says
so once per name and program version. MCP tools have their own rules, below.

## Messages to other sessions

`SendMessage` reaches only subagents that the same turn started. `ListAgents` is
not offered, and refused when it is called. Messages that other Claude sessions on this Mac send are not let in.

## Read-only Bash

A command runs without a card only when the engine can prove that every part of
it reads, and reads only files of the session, the project or the temporary
folder. It knows the reading forms of:

- `git`: `status`, `log`, `show`, `diff`, `rev-list`, `rev-parse`, `merge-base`, `describe`, `blame`, `ls-files`, `grep`, and listing tags and branches;
- `ls`, `cat`, `head`, `tail`, `wc`, `grep`, `rg`, `find`, `sed`, `jq`, `sort`, `uniq`, `cut`, `tr`, `diff`, `file`, `stat`, `du`, `basename`, `dirname`, `realpath`;
- `pwd`, `cd`, `echo`, `date`, `test`, `command -v`, and `--version` of a few tools.

A file that looks like it holds secrets, a path outside the project, a network
call, or a form it does not know is not proven, and asks. The rules are in
[`read_only_shell.rs`](../../rust/policy/src/read_only_shell.rs).

A `git` command is not proven either when the repository's configuration, or for
`status` and `diff` that of a submodule, may start a program, and when its patch
could show a secret file, also one that only an older commit holds. So a patch of
a commit (`git show HEAD`, `git diff main`, `git log -p`) or of what is staged
asks, unless it names each file after `--`. `git show --stat` and plain
`git diff` do not. An id asks too when git does not know it as a
commit's, because it can be a file's own.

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
- **Publishing:** `gh` or `glab release create/edit/upload/delete`, `npm`/`pnpm`/`yarn`/`bun publish`,
  `cargo publish`, `twine upload`, `docker push`, tag pushes, release workflow
  runs.
- **Backgrounding:** `&`, `nohup`, `setsid`, `disown`, and the shell
  tool's `run_in_background`. Use
  [background jobs](../guides/background-work.md) instead.
- **Weakening tests:** adding `.skip` / `.only` / similar, commenting out
  assertions or removing all of them in a test file.
- **MARVIN's own files and controls:** direct writes to `.marvin/plans/`,
  `.marvin/memory.md`, `.marvin/memory/` and `.marvin/notices.json`, reads of
  the supervisor's data and of the working rules, writes to MARVIN's data folder,
  whatever path leads there, and calls to MARVIN's own address: every `/api/`
  route but `/api/health` and `/api/library/updates` from a command or `WebFetch`,
  and every page from a browser tool. A server of your project on another port is
  free.
- **Another tab's work:** edits in another tab's worktree, and in the main
  checkout from a worktree tab.
- **Commands too complex to read.**
- **Pushing from a worktree tab:** `git push`, and creating or merging a request.
  Merge locally or use **Prepare MR** in the Sessions pane.

A command that does one of these by a side way gets the same answer as the plain
one: `git send-pack`, and a writing call to the forge's API through `gh api`,
`glab api`, `curl` or `wget`. This also holds for the commands that spend CI
minutes. A `gh api` that reads is free; one that writes, and whose address or
query is not in the command, asks, and is refused in a worktree tab.

Some of these are pattern matches on the command text and can be evaded or
misfire. Treat them as a safety net, not a boundary.

Note what is **not** denied: `sudo`, reading `.env` or key files, and
`git config --global` are not on the hard-deny list.

## Commands MARVIN runs by a standing approval

The test of the [standing merge](../guides/supervisor.md#standing-merge) and the
guard of the queue run as you, without a card for each run.

- Each counts only while the card you clicked, the ledger's line of that click
  and the stored file agree. A file that was written or changed by another
  program starts nothing, and a card tells you.
- The test runs in the merged copy, so it runs code of the branch. No rule limits
  what that code does.
- A conflict script runs in a sandbox of its own: it writes only in the scratch
  copy, has no network, and cannot have macOS or another program start something
  outside the sandbox. It can still read most files.

A program that already runs as you can write all three records. This is a check
against a changed file, not against such a program.

## MCP tools

MARVIN's own in-process servers (`marvin-graph`, `marvin-memory`,
`marvin-backlog`, `marvin-control`, `marvin-obsidian`) are auto, with these
exceptions: `obsidian_init` confirms, the command of a background job is judged
like `Bash`, and some worktree merges and forced removals ask (see the list
[above](#permission-strategies)). Every other `mcp__*` tool, including those from
plugins, is treated as confirm. A plugin server that uses a name of MARVIN's own
servers, `playwright` included, is not loaded; the Plugins pane says so. The optional Playwright server is sorted by tool: looking at
a page is auto, acting on it confirms, and running arbitrary code is refused.

## Subagents

A call made by a subagent cannot change the main working tree: writes and unsafe
Bash from a subagent are denied. The exception is an **implementer** bound to a
git worktree MARVIN created; it may write there, and you merge its branch.
Outside Ask mode a subagent may also write the graph's output under `graphify-out/`.
Plugin agents are read-only.

## Direct user actions

The file tree and Source Control panel do not go through the model. Each has its
own classifier, with a confirm token for risky operations.

**Files** ([`fs_write_policy.rs`](../../rust/policy/src/fs_write_policy.rs)):
create, save (up to 5 MB), rename, move and move-to-Trash run directly inside
the project. Secret-named files and permanent delete confirm. Paths inside
`.git`, `node_modules` and similar, or outside the project, are refused.

**Git** ([`git_write_policy.rs`](../../rust/policy/src/git_write_policy.rs)):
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
