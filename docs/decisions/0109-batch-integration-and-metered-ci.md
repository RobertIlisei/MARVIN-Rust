# ADR-0109 — Branches are brought together on this machine, and CI minutes are the user's to spend

**Status:** Accepted · **Date:** 2026-09-10

## Context

Each tab and each implementer leaves a branch. Pushing each one and opening a request for it starts a pipeline for each, and CI minutes cost money. Ten finished tabs can use up a month's allowance in an afternoon.

The branches can be brought together on the user's machine at no cost, and then go out as one push or one request. And whatever does start a pipeline has to be the user's choice, in every posture.

## Decision

### A tab's branch stays on this machine

1. **MARVIN never publishes a tab's branch.** In a worktree tab these are refused in every posture, without a card, `full` included: any `git push` or `git subtree push`, `glab mr create`, `new`, `merge` and `accept`, `gh pr create`, `new` and `merge`, and the push option `merge_request.create`. `git send-pack` and a writing call to the forge's API (`gh api`, `glab api`, `curl`, `wget`) get the answer of the plain command they stand for, here and in rules 2, 3 and 18.
2. **In a shared tab,** a command that pushes or requests a `marvin/…` branch is refused. A push whose branch name is a variable or a substitution is refused too, with the advice to write the name out; `$(git branch --show-current)` and `$(git rev-parse --abbrev-ref HEAD)` are looked up. The user's own branch may be pushed when the user asks for it.
3. **A subagent never pushes, merges on the server or opens a request** ([ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)).
4. **An invocation of git, `glab` or `gh` that cannot be read,** for example through an alias or `$(which git)`, is refused in the places of rules 1 to 3.

### Merging on this machine

5. **Merge one** folds one branch into the branch the main checkout is on, with `git merge --no-ff`, the project's hooks, and the task in the message. It never pushes.
6. **It refuses** a tree that is still being built, a tab with a turn running, a branch without commits, one that is already merged, and a branch that changes a file with uncommitted changes in the main checkout. Uncommitted changes in other files do not stop it. The branch of an open but idle tab can be merged one at a time.
7. **A conflict changes nothing.** The merge is aborted, the files are named, and the user is told to sync the branch.
8. **Merge all takes only `ready` branches, oldest first, and stops at the first one that does not go.** What is already merged stays merged. Every branch it left out is listed with the reason: it belongs to an open tab, it is still being built, it has no commits, it is already merged. A branch of an open tab is never folded in behind the user's back.
9. **MARVIN's own files do not cause conflicts.** Changes to the backlog, memory and similar bookkeeping under `.marvin/` are put aside and joined line by line.
10. **Preview.** For each branch the app shows whether it would merge cleanly, which files conflict, and how far it is behind. This needs git 2.38; the check stops after 15 seconds and then says `unknown`.
11. **Sync** (`POST /api/sessions/sync`) starts a turn in the tab that wrote the branch: merge the target in, resolve, test, commit. It does not rebase, push or open a request. It is refused with `turn-live`, `not-isolated`, `worktree-missing` or `same-branch`.

### One merge request for many branches

12. **Prepare MR** takes the chosen `ready` branches, oldest first, and squashes them into one commit on a new branch `mr/<date>-<name>`, cut from HEAD in a temporary tree. The branches of the tabs are not changed.
13. **It stops at the first conflict.** The branches before it stay on the new branch, the rest are named. A partial result is never pushed.
14. **The final commit runs the project's hooks,** with 10 minutes to finish. When it is refused, the new branch is removed and the message of the hook is shown.
15. **Pushing and opening the request are two switches in the same sheet,** both on at first. The sheet says that a request starts the project's pipeline, once for all branches. Without them the branch stays on this machine. The request is opened with the options of the push, which has 2 minutes. When the push fails the branch stays.

### A card is about commits

A card of the supervisor waits until the user reads it, and the branches go on in the meantime. So what the user reads is what is merged.

- **The card names the commits:** the tip of each branch, the branch it goes into, and that branch's tip. That holds for Merge, Merge all, Prepare MR, Drop, and for closing a tab with Merge or Discard. For Drop and Discard it also holds the state of the uncommitted files.
- **At the click they are compared,** and again when git runs. When a branch moved, when Merge all would take a branch that is not on the card, when the main checkout moved or stands on another branch, or when uncommitted files of a branch to be thrown away changed, nothing is done. The user is told what changed, and the same card then shows how it stands now. The next click is for that. A click that says which state of the card it answers counts only while the card still has it, so an older view cannot consent to what it never showed.
- **The commit is merged, not the name,** so a commit that arrives during the merge is not taken along.
- Files that git ignores are not compared.

### One job at a time

16. **Merge all and Prepare MR are one integration job per project.** A second one is refused while the first runs. `GET /api/worktrees/job` gives the phase and the branch in work without touching git; the result can be read for 10 minutes, also after the window was closed. A job lives in memory: a restart of the engine forgets it, not what git already holds.

### CI minutes

17. **A command that starts a pipeline asks, in every posture,** `full` included, and also in a shared tab on the user's own branch. The list:
    - `glab mr create`, `new` and `for`, `gh pr create` and `new`, and a push with the option `merge_request.create`;
    - a push with the option `ci.pipeline`;
    - `glab mr merge`, `glab mr accept`, `gh pr merge`;
    - `glab ci run`, `trigger` and `retry`, the same with `glab pipeline`, `gh workflow run`, `gh run rerun`.
18. **When it cannot tell, it asks.** That holds for an invocation of git, `glab` or `gh` it cannot read, and for a command that names one of them and is too long to check. A command that cannot be read at all is refused.
19. **The card says what it costs and what is cheaper,** usually Merge all and one push. When no window is attached, the command is refused, so that no minutes are spent unattended. The supervisor cannot answer this card by its own judgement ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)). The one exception is a command that the user allowed beforehand, by a click, once, for one tab ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)). The standing permission to merge ([ADR-0134](./0134-a-standing-merge-authorisation-behind-the-gate.md)) is for local merges and never for a push, a request or CI.
20. **Reading is free:** status, lists, logs, `--help` and a `gh api` that reads do not ask, and neither does an ordinary `git push`, because keeping work safe on the server must not be made harder.
21. **A subagent may not start a pipeline at all.** It cannot ask.

## Consequences

- Ten branches become one push and one pipeline.
- A tab's work is only on this machine until the user merges and pushes it.
- **An ordinary push asks nothing, also in a project whose CI runs on every push.** MARVIN does not read the CI configuration.
- MARVIN does not know that a remote branch is protected. The push then fails, and the local branch is kept.
- Every merge moves the target, so a second open merge card needs one more click.
- When the main checkout is not on a branch, a merge goes into that detached HEAD.
- Merge and Prepare MR started by the user's click do not show the card of rule 17: the click is the consent.

## Where it is enforced

- `rust/policy/src/containment.rs`: `local_only_integration_policy` (rules 1 to 4).
- `rust/policy/src/metered_ci.rs`: `classify_metered_ci_risk` (rules 17, 18, 20); `rust/runner/src/gate.rs`: `ladder`.
- `rust/trees/src/merge.rs`: `merge_worktree`, `merge_refusal`, `merge_all`, `skip_reason`.
- `rust/trees/src/seen.rs`: the commits of a card, and what changed since; `rust/supervisor/src/card_commits.rs`: the comparison at the click and the renewed card; `rust/supervisor/tests/merge_cards.rs`.
- `rust/trees/src/merge_request.rs`: `prepare_merge_request`; `rust/trees/src/job.rs`: the job; `rust/trees/src/integration.rs`: preview and `sync_with_target`; `rust/trees/src/routes.rs`: the routes.
- Tests: `rust/trees/tests/integration.rs`, `rust/trees/tests/merge_request.rs`, `rust/runner/tests/gate.rs`.
- `macos/MARVIN/PrepareMRSheet.swift`, `macos/MARVIN/SourceControlView.swift`, `macos/MARVIN/SourceControlProjectModel.swift`.

## Alternatives not taken

- Push each branch and let the server merge them: one pipeline for each.
- Resolve conflicts in the batch: the tab that wrote the code knows best what it meant.
- Ask before every push: it makes people push less, and lose more.
