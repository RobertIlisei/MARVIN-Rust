# ADR-0030 — No subagent changes the workspace, and only a proven read runs without asking

**Status:** Accepted · **Date:** 2026-05-28

## Context

Claude Code can start many subagents in one session: the ones MARVIN registers, its own, agents from plugins, and dynamic workflows, which fan out over a whole repository. MARVIN does not define all of them, so a tool list in an agent's definition does not reach them all. "This is only an audit" is also not a safe limit, because a model judges it wrongly under pressure.

What reaches all of them is the permission gate: every tool call passes it, and a call from a subagent carries an agent id. If the gate may let a subagent read but never change anything, it must know exactly which calls only read. For shell commands that is the hard part.

## Decision

### 1. The subagent rule

1. **A call with an agent id runs only if the gate would allow it without asking.** Whatever would ask or be refused in the main session is refused: `Edit`, `Write`, `NotebookEdit`, `WebFetch`, `WebSearch`, a shell command that is not a proven read, and MCP tools that ask. Any agent id that is not empty makes the call a subagent's.
2. **The rule holds in every permission mode**, `auto` and `full` included, and is decided before any card is shown. A subagent cannot ask the user.
3. **There are two exceptions**, each with its own limits: files under `graphify-out/` ([ADR-0058](./0058-parallel-graph-extraction-scoped-write-subagent.md)), and an implementer inside its own worktree ([ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)). Neither holds in an Ask or Plan turn.
4. **MARVIN's own tools are checked first**, because they run without a card.
   - `marvin-control` has a closed table. `list_wakeups`, `list_background_jobs` and `worktree_list` are open to all.
   - `schedule_wakeup`, `run_background_job`, `cancel_wakeup` and `cancel_background_job` are refused to every subagent, which starts and stops nothing that outlives it. In a read-only turn a background job is judged by its command.
   - `worktree_create`, `worktree_merge`, `worktree_sweep` and `worktree_remove` are refused to every subagent, an implementer included, and to Ask and Plan turns.
   - A `marvin-control` tool that is not in the table is refused to both.
   - `remember`, `backlog_add`, `backlog_resolve`, `backlog_update` and `backlog_claim` are refused to every subagent. An Ask or Plan turn may still use them.
   - The graph tools stay open to subagents. What they write is under `graphify-out/`.
5. **Built-in tools that reach beyond the turn** ask in the main session, and are refused to subagents and in read-only turns: `Workflow`, `RemoteTrigger`, `CronCreate`, `CronDelete`, `PushNotification`, `Artifact`, `ClaudeDesign`, `SendUserFile`, `SendFeedback`, `ShareOnboardingGuide`, `SavePlugin`, `PublishPlugin`, `SendToProject`. Another built-in that the gate does not list is allowed.
6. **A subagent may not spend CI minutes** ([ADR-0109](./0109-batch-integration-and-metered-ci.md)), and may not push or open or merge a request.
7. **If the caller of a MARVIN tool is not known, the call is refused**, unless the tool only reads.

### 2. Dynamic workflows

8. **Read-only only:** audits, surveys and discovery over a whole repository. Never parallel implementation. "Analyse, do not execute" follows from the subagent rule.
9. **Never chosen by MARVIN.** The effort levels `xhigh` and `max`, at which Claude Code may start a workflow by itself, are used only when the user picks them. The default is `high`. Both need an Opus model; on another model they become `high`. A workflow also runs when the user asks for one.

### 3. The prompt

10. The prompt states the same limits. It is the first line. The gate is the enforced one.

### 4. When a shell command runs without asking

11. **One path only.** A `Bash` command is allowed without a card only when it is proven to read, and nothing but the session's own files. Anything else keeps its confirm in a tab. For a subagent or an Ask turn it is refused, with the part at fault and the reason. This rule never adds a refusal of its own.
12. **Grammar.** `;`, newline, `&&`, `||`, `|`, `for` over words, `>/dev/null` and `2>&1`. No `<`. `$` is only a loop variable. Loop values are filled in first, and the command is judged as it would run: a value that is empty, holds a space or a glob, or starts with `-` is not proven.
13. **Programs.** `ls cat head tail wc grep rg find sed sort uniq cut tr diff jq basename dirname realpath pwd date echo true test [ command file stat du cd`, the reading commands of `git`, and `--version` of `node`, `npm`, `python3`, `rg` and `git`. Every option is listed one by one, and options come before file names (`git` may take them later). `sed` only prints by line number, `find` has only tests and prints, `command` only takes `-v`, and `git branch` counts only when it lists.
14. **Paths.** Every path must resolve inside the session's tree, the project or temporary space, and never in MARVIN's data folder. A file whose name or folder marks it as a secret is refused. A folder given to a program that shows content is read through; `--exclude` excuses nothing, `--include=*.ext` holds. A patch of a commit or of what is staged (`git show`, `git diff HEAD`, `git diff --cached`, `git log -p`) may show a secret that is in no list of files, such as one that was removed later. It is proven only when it names files that are there and are no secrets; a folder is not enough, and neither is `--follow`. With `--stat` and the other lists it is proven. An id in `git show <id>`, also behind the `-g` of a version, can be a file's own and then prints that file: it is proven when git says that the id is a commit's, which is the one time this check runs git, or when it is written `'<id>^{commit}'`. Plain `git diff` is judged by git's list of tracked files: it is not proven while it can show a changed secret. `.npmrc`, `.yarnrc.yml` and `.mcp.json` do not count there. `git status --verbose` is not proven.
15. **`git`** counts only in the session's own repository, and only when its config starts no program (fsmonitor, textconv, external diff, filter, pager, alias, include; in a partial clone, which fetches during a read, also the programs of a connection and a login helper). The config is read whole, and one above 1 MB is not proven. `status`, `diff` and `describe --dirty` are not proven when a `post-index-change` hook exists, when a checked-out submodule fails one of these tests, or when the list of tracked files cannot be read.
16. **Limits**, counted and never timed, so the same command always gets the same answer: 4,000 characters, 300 words, 100 commands counting every loop turn, 2,000 paths, 20,000 directory entries, 500,000 matching steps, 100 characters in a file pattern.
17. **Order.** Background shell is refused first ([ADR-0032](./0032-deny-background-bash.md), [ADR-0038](./0038-background-jobs-event-wakeups.md)). A proven read is allowed next, so a search for the text of a dangerous command is not itself refused. Then come the hard refusals, and then the confirm.

### 5. Start-up files

18. In a tab with its own worktree, a command that writes a shell start-up file (`.zshrc`, `.bash_profile` and the like), `~/.ssh` or `~/Library/LaunchAgents` asks, because such a file runs or lets someone in outside the project. The rest of a tab's containment is in [ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md).

### 6. Reading a command has a budget

19. One classification may use 6,000,000 steps, keep 200,000 things and ask the disk about 2,000 files. A command that goes past it is refused in every mode. Tab containment then asks, and an implementer is refused.
20. A command of more than 400 simple commands or 2,000 words is not read for where it writes: a tab is asked, an implementer is refused. The hard refusals still search all of it.

## Consequences

- One rule covers every kind of subagent, including those MARVIN did not define.
- A subagent that needs to write needs a new exception, and so a new decision record.
- The rule depends on the `claude` program sending the agent id. A call that ran without passing the gate stops the turn.
- `auto` promises this much: the command, as written, starts only listed programs with listed options and names no file that is known as a secret.
- It does not cover: the `Read` tool, which reads any file; a secret under an ordinary name; a file that has the name of a folder in which older commits kept a secret; git updating its own index during `status` or `diff`; a shell left in another folder by an earlier call; a user's alias, function or global tool config; a submodule's own config and hooks; a `.git/config` that came with an unpacked archive and names a program this rule does not look for; a file that changes between the check and the run.
- Useful programs that are not on the list, such as `curl`, `tree`, `awk`, `npm ls` or `graphify query`, show a card in `gated` mode and are refused to subagents.
- Workflows cost many tokens.

## Where it is enforced

- `rust/policy/src/gate.rs`: `classify_tool_call`, `OUTWARD_BUILTIN_TOOLS`. `rust/runner/src/gate.rs`: decides for a subagent before any question, and the CI rule. `rust/turns/src/subagents.rs`: `Callers`. `rust/runner/src/hooks.rs`: `ask` and `passed`.
- `rust/policy/src/policy.rs`: `marvin_tool_refusal`, `CONTROL_TOOLS`, `RECORD_WRITES`. Tests: `rust/policy/tests/marvin_tools.rs`.
- `rust/policy/src/read_only_shell.rs`, `rust/policy/src/read_only_commands.rs`: rules 11 to 16. Tests: `rust/policy/tests/proven_reads.rs`, `rust/policy/tests/hardening.rs`.
- `rust/policy/src/containment.rs`: `start_up_file_written`, rule 18. `rust/policy/src/work.rs`: rule 19. `rust/policy/src/vcs_command.rs`: `too_long_to_follow`, rule 20. Tests: `rust/policy/tests/work_budget.rs`.
- `rust/turns/src/effort.rs`: `resolve`. `rust/context/src/texts.rs`: `CORE_BEHAVIOR` ("Subagents").
- `rust/runner/tests/gate.rs`: `any_agent_id_makes_the_call_a_subagents`, `a_subagent_is_refused_before_any_card`.

## Alternatives not taken

- **Limit by kind of task ("audits only"):** the model would have to classify itself.
- **A list of command prefixes that count as reads:** options, redirections and hostile file names get writes and secret reads past it.
