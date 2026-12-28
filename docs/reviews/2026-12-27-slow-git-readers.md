# Git calls whose failure is still read as an answer

Left after the 1.4.5 slow-git fixes (27.12.2026). None of these puts a user's
files or a tab's isolation at stake, or each already fails on the safe side.
Paths are relative to `sidecar/`; line numbers are approximate.

| Where | What a failed, timed-out or killed git does |
|---|---|
| `packages/runtime/src/design-hooks.ts` `readCommitFacts` ~323, `commitDiffSteps` ~2070 | The commit checks are skipped. Documented fail-open (ADR-0104). |
| `packages/runtime/src/numbered-file-collision.ts` ~95 | Reads as no collision. |
| `packages/runtime/src/worktrees.ts` merge-request target ~2880 | Falls back to `main`. |
| `packages/runtime/src/worktrees.ts` `recoverSessionWorktree` ~775 | Reads as branch gone: a close reports `worktree-lost`, or closes without touching the tree. |
| `packages/runtime/src/worktrees.ts` merge status (`gitRawFields`) ~1915 | Reads as clean; `git merge` still refuses to overwrite files. |
| `packages/runtime/src/worktrees.ts` `adoptOrphans` ~1260 | A failed `merge-base` gives an odd base; a later delete pins unique commits first. |
| `packages/runtime/src/session-cwd.ts` ~48 | A failed list reads as "worktree checkout is gone" (409, refuses). |
| `packages/runtime/src/rewind-git.ts` `repoInfo` / `headSha` ~112 | Reads as not a repository: no snapshot for that turn, rewind refused. |
| `packages/runtime/src/session-watch.ts` ~229, 333, 383, 471 | Diff, behind count, untracked count and branch name show as empty or 0. Display only. |
| `packages/runtime/src/supervisor-loop.ts` ~781 | Base ref and sha are null in the new-tab card. |
| `packages/runtime/src/backlog-derive.ts` ~189, ~273 | "Not a git repository" skip, or a full rescan. |
| `packages/runtime/src/backlog-notify.ts` ~50 | No overlap notice. |
| `packages/runtime/src/backlog-index.ts` ~123, `browser-record-script.ts` ~201 | The exclude line is not written. |
| `src/app/api/git/{repos,branch,graph,log,stash}`, `src/app/api/files/status` | A timeout shows "not a git repository" (or `isGit` false). `git/status` already tells the two apart. |
| `src/app/api/git/branch/delete` | Reads as not merged and not current, so it only asks more. |
| `packages/graphify-bridge`, `packages/git-watch` | A failed `rev-parse` only skips or repeats a graph refresh. |
