# ADR-0030 — Dynamic workflows as a third sub-agent pattern, scoped read-only

**Status:** Accepted — 2026-05-28
**Extends:** [ADR-0007](./0007-advisor-as-subagent-pattern.md) (advisor), [ADR-0014](./0014-scout-subagents-read-only.md) (scout)
**Touches:** [Golden Rule 1](../../CLAUDE.md) — adds a third sanctioned sub-agent pattern

## Context

Anthropic shipped **dynamic workflows** in Claude Code: Claude writes
orchestration scripts that spawn tens-to-hundreds of **parallel sub-agents**
in a single session, with verification / adversarial loops, resumable
progress. Aimed at codebase-wide audits, bug hunts, profiler-guided
optimization, and large migrations. Activated by `effort: xhigh` (the
"ultracode" regime) or by an explicit request.

MARVIN just gained an effort-level picker that exposes `xhigh` (the effort
ladder commit). That makes dynamic workflows **reachable** from a normal
MARVIN turn — which collides head-on with [Golden Rule 1](../../CLAUDE.md):

> *"Single assistant, not an agent team… that pattern degrades up to 70% on
> sequential code work and amplifies errors 17× in flat-topology 'bag of
> agents' setups. The two sanctioned exceptions are the advisor and the
> scout. Any new subagent type requires a new ADR."*

This ADR is that required ADR.

### Spike findings (verified against the installed SDK 0.2.113 + CLI 2.1.154)

1. The SDK exposes **no `Workflow` tool** to allow/deny. Workflows are
   emergent inside the Claude binary; the SDK only streams
   `SDKTaskStartedMessage { task_type: 'local_workflow', workflow_name }`
   and `task_updated` events back. So the scout enforcement model
   (`disallowedTools` on a MARVIN-defined agent) **does not reach workflow
   children** — MARVIN never defines them.
2. `effort: 'xhigh'` is a valid SDK option; user is on **Max 20x**, entitled.
3. **`CanUseTool` carries `agentID`** — *"If running within the context of a
   sub-agent, the sub-agent's ID."* The parent permission gate is passed the
   sub-agent's ID precisely so it can govern sub-agent tool calls. Combined
   with PreToolUse hooks firing on *every* tool call before the permission
   pipeline, this gives MARVIN a **real tool-layer control point** over
   workflow children, not just a prompt.

### Advisor consult (Opus, 2026-05-28)

Verdict: **ACCEPT with a tighter boundary.** Key corrections, adopted here:

- **Re-cut the boundary from task-semantics to tool-capability.** "Audit-only"
  forces the model to self-classify ("is this audit or implementation?") —
  exactly what fails under pressure. State the line as a mechanical
  invariant: *spawned workflow agents are read-only at the tool layer.*
- **A prompt-only MUST-NOT is theater under auto-mode** (no human in the
  loop). The principled version requires the tool gate. Because `canUseTool`
  fires for sub-agent calls (the `agentID` fact), wire a deny-on-mutate rule.
- **Be honest about Rule 1's evidence.** The 70% / 17× figures describe
  *flat* topology and *sequential* code work. Dynamic workflows are
  hierarchical (orchestrator + verification) and the sanctioned use is
  parallel *read* fan-out — which the literature *supports*. So this carves
  out the **read-only slice Rule 1 never had evidence against**. That
  carve-out is principled **only if read-only is mechanically enforced**.

## Decision

**Sanction dynamic workflows as a third sub-agent pattern — but only as
read-only fan-out, enforced at the tool layer, opt-in, never automatic.**

### 1. The boundary is a tool-capability invariant, not a task category

**No MARVIN sub-agent — scout, advisor, or dynamic-workflow child — may
mutate the workspace.** Concretely, in `classifyToolCall` (the gate both
`auto` and `gated` modes share): when the SDK reports an `agentID` (i.e. the
call originates in a sub-agent), any tool that would otherwise `confirm` or
`deny` is **hard-denied** — Write / Edit / NotebookEdit and any unsafe or
destructive Bash. Read-only / whitelisted tools (auto-class) still allow.
The hard-deny regex floor (e.g. `rm -rf`, force-push) applies on top,
unchanged. See `sdk-runner.ts::classifyToolCall` + the dispatch tests.

This means "migration analysis, not execution" falls out for free: analysis
reads, execution writes — and writes from a sub-agent are denied.

### 2. Effort is opt-in, never auto

`xhigh` (the ultracode rung that lets Claude auto-decide to spawn workflows)
is exposed in the picker but is **never auto-selected** by MARVIN. The
default stays `high`. A workflow only ever runs because the user picked
`xhigh` or explicitly asked for one.

### 3. Prompt-level MUST / MUST-NOT (defense-in-depth, not the primary gate)

`personality.ts` gains a "Dynamic workflows" section mirroring scout/advisor:
MUST use only for read-only audit/research/discovery fan-out; MUST-NOT for
parallel implementation, cross-agent file mutation, or replacing the single
user↔MARVIN loop for normal work. The prompt is the *first* line; the gate
(§1) is the *enforced* line.

## Consequences

**Positive**
- Repo-scale read-only audits (security-audit, pr-review), breadth-first
  surveys, and migration *discovery* can fan out — the regime where
  parallelism genuinely helps.
- Read-only is **mechanically enforced** for every sub-agent, closing the
  gap that scouts only had via `disallowedTools`.
- The invariant is simpler than the old per-type story: one rule covers
  scout, advisor, and any future sub-agent.

**Negative / mitigated**
- The `agentID`-fires-for-workflow-children fact is verified *by type
  contract* (the field's documented purpose) but not yet pinned by a live
  `local_workflow` run. *Mitigated:* the deny rule is safe regardless — no
  current sub-agent writes — and the Scope of Done flags the live check as
  the one open item.
- Token cost of workflows is high. *Mitigated:* opt-in only; surfaced via
  the existing cost tracker.
- A future sub-agent that legitimately needs to write would be blocked.
  *Mitigated:* that requires an ADR amendment — same bar as scout.

**Reversibility**
Fully reversible: drop the `agentID` branch in `classifyToolCall` and the
personality section to revert to "workflows reachable, ungoverned" (status
quo before this ADR), or remove `xhigh` from the picker to make them
unreachable again.

## Scope of Done

- [x] `classifyToolCall` denies workspace-mutating tools when `agentID` is present; both gate callbacks thread `agentID` through.
- [x] Dispatch tests pin the invariant (allow reads, deny Write/Edit/NotebookEdit/unsafe-Bash from a sub-agent; main-loop behaviour unchanged).
- [x] `personality.ts` "Dynamic workflows" MUST/MUST-NOT section added.
- [x] `xhigh` exposed but never auto-selected (default stays `high`).
- [x] Golden Rule 1 + firm-surfaces table updated in CLAUDE.md.
- [ ] Live verification: a `local_workflow` child's mutating tool call is actually denied by the gate (needs an entitled xhigh workflow run; the type contract says it will, but it hasn't been observed end-to-end).

## Addendum 2026-12-27 — the gate reads the command

The invariant above ("a sub-agent cannot mutate") rested on `auto` meaning
read-only, and `auto` was a list of prefixes. Porting the rules to a second
implementation showed where that was not true, and a second change made every
tool call reach the gate, so plain reads had to be answered by it.

**Closed**

- `git branch` is read-only only with listing options; `>&file` and any
  abbreviation of `--output` are writes.
- Every path rule reads a path the same way (`@marvin/tools/paths`): `.`, `..`,
  `//`, letter case where the volume ignores it, `~`, `$HOME`, `$PWD`,
  `$OLDPWD`, links, and `cd` earlier in the command; redirections in every
  spelling. A target that cannot be read from the command counts as outside.
- A name such as `constructor` no longer crashes the parser or finds a tool
  in the policy table.

**One path to `auto` for a shell command** (`@marvin/tools/read-only-shell`).
An independent review got deletes, writes, program runs and secret reads past
the first form of this rule, most of them through an older list of patterns
that still stood beside it. That list is gone. A command runs without asking
only when all of this holds:

- every part is in a small grammar: `;`, newline, `&&`, `||`, `|`, `for` over
  words, `>/dev/null` and `2>&1` (streams 1 and 2 only; no `<`). Unquoted
  characters are a fixed list; `$` is only a loop variable;
- loop values are put in first and the command is judged as typed; an empty
  one, one with a space or one that starts with `-` is not proven;
- the program is in a short table and every option is listed one by one. A
  second review found most holes in claims about how a tool reads its options,
  so the table was cut: `ls cat head tail wc grep rg find sed sort uniq cut tr
  diff jq basename dirname realpath pwd date echo true test command file stat
  du cd`, a list of `git` reading commands, and `--version` of `node`, `npm`,
  `python3`, `rg` and `git`;
- options come before file names, because the BSD tools read a later one as a
  file (`git` takes them after a revision, and is allowed to);
- every path resolves inside the session's tree, the project or scratch space;
  a folder handed to a tool that shows content is read through with nothing
  skipped: `--exclude` and `--exclude-dir` excuse nothing, because the
  shell's `grep` is ugrep with `--ignore-files`, where an ignore file's `!`
  line overrides them. `--include=*.ext` holds;
- `git` only where the first repository going up from the folder holds the
  session and its config starts no program (fsmonitor, textconv, external
  diff, filter, pager, alias, include); no global options, no pathspec magic
  or glob. The one hook these commands start is `post-index-change`, when
  `status`, `diff` or `describe --dirty` refreshes the index (git's
  `githooks` manual and a probe with every hook installed, git 2.56), so those
  three are not proven where that hook exists, in `core.hooksPath` or else in
  `.git/hooks`. Other hooks, husky's for one, change nothing;
- it stays within counted limits, so the same command gets the same answer. A
  command of more than 400 simple commands or 2,000 words is also not read for
  where it writes: a tab is asked, an implementer refused, and the hard denies
  still search all of it.

  Every classification also has a work budget (`tools/src/work.ts`), because
  the engine is one thread and the gate holds every tab while it reads. It
  counts steps of reading, things kept from it and files asked about, never
  time. A command that runs past it is not read to its end: the hard denies
  refuse it in every mode (`auto` would run a confirm), and what they had
  already found still names it; a tab is asked, an implementer refused.

Anything else is not proven, and keeps a confirm card in a tab, or is refused
for a subagent or an Ask turn with the word at fault and the reason. It never
adds a refusal.

**The canary test** (`proven-read-canary.test.ts`) runs the commands the rule
passes, built from every option in the table and pairs of them, in a throw-away
folder with secrets, a file to overwrite and hostile config, and fails on a
changed file or a printed secret. A new table entry needs the tool's manual
and a case there. The `grep` and `find` commands also run as the engine's
shell runs them (ugrep and bfs, from the SDK's binary), and an option the tool
rejects fails the test.

**What `auto` promises**: the command, as written, starts only the listed
programs with the listed options, and names no file that is a secret by its
name or folder.

**What is not covered**:

- a secret under an ordinary name is read like any file;
- `git log -p`, `git show` and `git diff` print what was committed, secrets
  included;
- `git status` and `git diff` may rewrite git's own index, and a submodule's
  own config and hooks are not read;
- the reading is of the text: a shell left in another folder by an earlier
  call, a function or alias of the user's that changes what a name runs, the
  user's own global config of a tool, and a file changed between the check and
  the run are not seen;
- the canary runs the tools installed on the machine that runs the tests;
- a tab's write into another tab's tree by `cp`, `sed -i`, `tee` or
  `find -delete`;
- the `.git/config` of a project unpacked from an archive, which can name a
  program (`sshCommand`, a promisor remote's commands);
- secrets under names the list does not know.

**No longer `auto`**: `curl`, `printf`, `cat` of a file outside the project or
of a secret, `tree`, `nl`, `column`, `comm`, checksums, `which`, `type`,
`printenv`, `npm` / `pnpm` listing (they run project files and send tokens),
`git remote` and `git config` (they can print a token), `git -C`, and `sed`
addresses by pattern. The Read tool still reads any file it read before.

**Not added**: `graphify query|path|explain`. A graphify run can rewrite its
installed skill files when they are out of date, so it is not shown to write
nothing that matters.

**Containment, same review.** In a tab, writing a shell start-up file, `~/.ssh`
or `~/Library/LaunchAgents` asks; redirecting into another tab's tree is
refused like `rm` of it; and the usual ways of naming where to write (`sort -o`,
`tar -C`, `unzip -d`, `curl -o`, `wget -O`, `ditto`, `make -C`, `npm --prefix`,
`git clone`, `mv` from, `find -delete`) are read as writes. A program not on
that list that writes to a path it is handed (`gzip`, `zip`, `open`,
`go build -o`) is not seen: reading the main checkout stays free.

## Addendum 2026-12-27 — MARVIN's own tools

MARVIN's in-process tools run without a card, and that allow came before this
invariant, so a sub-agent or an Ask / Plan turn could call `worktree_merge` and
change the main tree. `marvinToolRefusal` (`@marvin/tools/policy`) is asked
first:

- `marvin-control` has a closed table. Tree tools (`worktree_create`, `_merge`,
  `_sweep`, `_remove`) are refused to every sub-agent, an implementer included,
  and to read-only turns. Wakeup and job tools are refused to sub-agents, which
  start and stop nothing that outlives them; in a read-only turn a job is still
  judged by its command. A tool missing from the table is refused to both.
- Memory and backlog writes (`remember`, `backlog_add`, `_resolve`, `_update`,
  `_claim`) are refused to sub-agents. The graph's writes under `graphify-out/`
  stay open (ADR-0058).

Not decided here: whether an Ask or Plan turn may write memory and backlog
records. It still may.

