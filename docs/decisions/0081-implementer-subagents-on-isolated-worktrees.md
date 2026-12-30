# ADR-0081 — An implementer writes only in a worktree MARVIN made for it

**Status:** Accepted · **Date:** 2026-08-29

## Context

Parallel implementation fails when agents share state: they overwrite each other, pick the same names and build on each other's mistakes. A git worktree removes the sharing. Each one has its own files and its own branch. With that, two independent tasks can be built at the same time without breaking the rule of [ADR-0001](./0001-single-assistant.md).

Claude Code does not place a subagent in a folder that MARVIN chooses, so the gate has to keep it there.

## Decision

1. **MARVIN makes the worktree and the names.** `worktree_create` takes one line that describes the task. It creates `.marvin/worktrees/<slug>` on the branch `marvin/<slug>`, cut from the current `HEAD`, so commits that were not pushed are included. The folder is excluded through `.git/info/exclude` and the tree is registered in `.marvin/worktrees.json`. Creation is complete or is rolled back, and it needs free disk space (10 GB, `MARVIN_WORKTREE_MIN_FREE_GB`). The subagent never chooses a name.
2. **Bound at the start.** When an `implementer` starts, its agent id is bound to the worktree whose path its brief contains. It must contain exactly one registered worktree. With none or several it is not bound, and it is read-only like every other subagent.
3. **The gate keeps a bound implementer inside its tree.** This does not hold in an Ask or Plan turn, where it is read-only.
   - **`Edit`, `Write`, `NotebookEdit`:** allowed when the target, with links followed, is in the worktree or in one of its linked dependency folders (`node_modules`, `.venv`, `venv`, `vendor`, `.cache`). A relative path counts from the main tree and is refused, with the reason. A call without a path is refused.
   - **`Bash`:** the hard refusals apply as for everyone, publishing included. An allowed command is changed to `cd '<worktree>' && (<command>)`.
   - Refused: `..` in a path, `~`, a build that runs outside the worktree (`make -C`), and an absolute path outside the worktree, also one glued to a short option (`-C/path`) when it is in the main tree or the home folder. Allowed are `/usr/`, `/opt/`, `/bin/`, `/sbin/`, `/etc/`, `/dev/null`, `/tmp/` and `/private/tmp/`.
   - Every write of the command is resolved as the shell would do it: `cd`, `$HOME`, variables the line sets, links, redirections. A target outside the worktree is refused. A target that cannot be told from the command is refused too: the path has to be written out. What the line itself sets can be followed: a variable set from literals, a loop over words, `$(mktemp …)`, `$(dirname …)` of a literal, `${TMPDIR:-/tmp}`. Scratch files in `/tmp`, `/var/tmp` and `/var/folders` are allowed, unless the project itself is there.
   - A program that only looks (`[ test ls cat head tail wc grep stat file cut cmp jq basename dirname realpath readlink`) may name an ordinary file through `$HOME` or `$OLDPWD`. Not a secret, not the home folder itself, not `~/.marvin` or `~/.config`, and nothing recursive.
   - A command that is too long to follow is refused ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md), rules 19 and 20).
   - MARVIN's own plan and memory files are refused to it, as to every caller.
4. **The result is a branch, and the user decides about it.** Nothing merges by itself. An implementer may not push, may not open or merge a request, and may not call the worktree tools. The main session reports the finished branch and how to review it. When the user wants it, `worktree_merge` merges it into the current branch, locally; it never pushes. **Without a card a tab merges only the trees it made itself**, and only while they hold no commit of a branch that is not its own. Everything else is the user's card, in every strategy, `full` included: another tab's branch, an implementer of another tab, a tree whose maker is not recorded, a branch git cannot read. The card names the branch, the reason, the number of commits and the newest one. If the branch changed while the card waited, nothing is merged. With nobody there to ask, it is denied. **The shell gets the same card:** `git merge`, `pull`, `rebase`, `cherry-pick`, `reset`, `checkout -B` and `switch -C` ask when they take in a commit that such a tree holds and that is neither in `HEAD` nor on a branch of the user, here or on a remote. A branch of the user, and the main line taken into a tab's own tree, ask nothing. A name that does not stand in the command (`git merge "$B"`, `git reset --soft "$B"`) asks while such commits exist. `worktree_remove` removes the checkout and keeps the branch; it refuses while the implementer works or when the checkout holds work that no branch has, and `force` asks the user. The states of a branch are in [ADR-0103](./0103-implementer-branch-lifecycle.md).
5. **The agent:** in the background, at most 60 turns, the session's model, no `WebFetch`, `marvin-graph` attached.
6. **When to use one:** independent tasks on different files. Not for files that are being changed elsewhere, work that needs the user half-way, or small edits.
7. **It commits on its branch and reports** the branch, what it built, how it checked it, and what it left out. An empty branch is reported as empty.

## Consequences

- The main session can go on while independent parts are built.
- The main tree is as protected as without this exception.
- For the tab's own implementer `worktree_merge` shows no card in an ordinary turn. That the user is asked first is then an instruction to the model. A turn that the supervisor started or answered into treats it as an act of the user ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)).
- An implementer can read the whole disk like any subagent. With a relative path it reads the main tree, not its own; its prompt asks for absolute paths.
- The rule that refuses weakened tests holds in its tree as everywhere else ([ADR-0077](./0077-ai-native-sdlc-selective-adoption.md)).
- Two readings of a command are assumptions: a name from a `while read` loop is taken as a name below the current folder, and in `D=${D:-dist}` the environment is taken not to set `D`.
- **Gap: copied commits.** The card is decided by the commits a branch holds. The same change made again, by hand or with `cherry-pick`, is a new commit and counts as the implementer's own. By the shell, a branch made in an earlier command from another tab's work counts as the user's, and `git update-ref`, `git branch -f`, `git checkout <branch> -- <path>`, `git am` and `git apply` are not asked about.
- The maker of a tree stands in `.marvin/worktrees.json`. The gate refuses every write to that file that it can see; a program that hides its target is outside it, as for the other files MARVIN owns.
- The tree gets none of the project's setup for tabs, so dependencies may have to be installed in it.
- Ports, databases and caches are shared with everything else on the machine ([ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md)).
- Each implementer is a full agent run and costs as much.

## Where it is enforced

- `rust/followups/src/control_tools.json` and `rust/followups/src/control.rs`: the worktree tools. `rust/trees/src/worktrees.rs`: `create_worktree`, `bind_task`, `mark_finished`, `remove_worktree`. Tests: `rust/trees/tests/atomic.rs`, `rust/trees/tests/lifecycle.rs`.
- `rust/turns/src/subagents.rs`: `Subagents::bind`. `rust/runner/src/run.rs`: `subagents`.
- `rust/policy/src/containment.rs`: `implementer_worktree_policy`, `local_only_integration_policy`. `rust/policy/src/shell_writes.rs`: where a command writes. Tests: `rust/policy/tests/hardening.rs`, `rust/policy/tests/regressions.rs`.
- `rust/trees/src/merge.rs`: `merge_is_the_users`; `rust/trees/src/shell_merge.rs`: `shell_merge_is_the_users`; `rust/policy/src/taken_in.rs`: what a command takes in; `rust/runner/src/gate.rs`: the rule `worktree-merge`; `rust/policy/src/gate.rs`: the list of worktrees. Tests: `rust/app/tests/rust_turns.rs` (`a_tab_merges_only_what_its_own_implementer_wrote`), `rust/trees/tests/integration.rs`, `rust/policy/tests/hardening.rs`, `rust/policy/tests/shell_gate.rs`.
- `rust/runner/src/agents.json`: the `implementer` entry. `rust/context/src/texts.rs`: `CORE_BEHAVIOR` ("Subagents").

## Alternatives not taken

- **Merge when the tests pass:** the user decides what enters the branch.
- **Redirect the implementer's reads into its tree:** a stale read does no harm, and a silent change of a path would hide a mistake in the brief.
