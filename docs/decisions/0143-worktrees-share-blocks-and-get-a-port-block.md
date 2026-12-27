# ADR-0143 — A tab's worktree shares the main checkout's disk blocks, and gets ten ports

- **Status:** Accepted (2026-12-27).
- **Date:** 2026-12-27
- **Extends:** [ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md) (a worktree per tab), [ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md) (the machine is shared) and [ADR-0122](./0122-a-tab-gets-its-worktree-or-is-refused.md) (atomic creation).

## Context

Every tab gets a git worktree, and `git worktree add` writes every tracked file again. On one real project a worktree is 5.3 GB, about 4 GB of it tracked images and documents, so 13 tabs hold 57 GB. Dependency directories are already symlinked; the tracked files are what is left. APFS can share a file's blocks between copies until one is written (`clonefile(2)`, `/bin/cp -c`). Git has no option for it, and Node's `COPYFILE_FICLONE` does not clone on macOS.

Separately, every tab that starts a dev server wants the same port. ADR-0110 made that the project's job through the `env` map, but a fixed value in a shared file is the same value in every tab.

## Decision A — populate the tree by cloning, and let git verify it

In `worktree-clone.ts`, used by every worktree MARVIN creates:

1. `git worktree add --no-checkout`, then `read-tree` of the commit into the new tree's index. Git refuses hostile paths here, before any file is copied. With `sparseExclude`, the sparse patterns are set now, so which files are left out is git's own reading of them.
2. `cp -cRP` the tracked files from the main checkout. A directory with nothing but tracked files is one argument; one that also holds untracked, ignored or excluded content is walked, so `node_modules` and build output are not cloned. Symlinks are never followed.
3. `git clean -ffdx` in the new tree, with `core.ignorecase` and `core.precomposeunicode` off. Anything the commit does not hold goes, including a clone that kept the main checkout's other spelling of a name.
4. Delete the cloned `.gitattributes` files, so an uncommitted one cannot decide what counts as unchanged.
5. Reset modes to what a checkout writes (`chmod` from umask and the commit's exec bit) and set new mtimes.
6. For paths with `text` or `eol` attributes, where git calls CRLF and LF "unchanged", compare the raw bytes (`hash-object --no-filters`) and delete mismatches.
7. `update-index --refresh`, which hashes each clone and records its stat data, then `reset --hard`, which writes only what differs or is missing. Then the `post-checkout` hook, as `git worktree add` would.

The main checkout is only a source of blocks. Correctness comes from step 7 comparing content with the commit, not from anything the main checkout claims.

**The index must be fresh.** A clone has a new inode and ctime, so an index that did not record them would make every later `git status` read the whole tree. Step 7 records them, after the last `chmod` and `touch`. Step 5 sets mtimes three seconds in the past, so no clone is "racily clean" (modified in the second the index was written), which would also force a re-read.

**Fallback to a plain checkout**, chosen before anything is created: not macOS; not APFS; main checkout and worktrees on different volumes; submodules; a `filter`, `ident` or `working-tree-encoding` attribute on any path (so LFS repositories); `eol=crlf`, `core.autocrlf`, `core.eol=crlf`; `core.symlinks=false`, `core.ignorestat`, `core.sharedRepository`; a sparse main checkout; names that collide by case or unicode form; anything the checks cannot determine (for example git older than 2.40). A failure while cloning removes the tree and checks out the ordinary way. A full disk is not retried: the tab is refused and rolled back (ADR-0122). Each creation logs `worktree.checkout` with `method` and `reason`.

**Rejected:** cloning the whole checkout directory and cleaning afterwards (clones dependency trees of hundreds of thousands of files and passes untracked secrets through the new tree); one `cp` per directory (process start costs more than cloning); writing the index ourselves to skip the hashing (a private implementation of git's index format, for seconds).

**Known differences from a plain checkout.** Extended attributes, ACLs and BSD file flags come across with a clone. Contents, names, types, permission bits and git status do not differ.

## Decision B — each tab gets ten ports

- A session worktree's record holds `portBase`: the first block of 10 in 20000–26999 (below the macOS ephemeral range, away from 3030) that no record holds, in this project or any registered one. It is read and saved without yielding to the event loop, so two tabs created together cannot get the same one. The block goes when the record goes, and moves with a tab that is cut a fresh tree. A record without one (older tabs) gets it on first use.
- The tab's turns and background jobs get `MARVIN_PORT_BASE` and `MARVIN_PORT_COUNT`, spread after the inherited environment so MARVIN's values win. The worktree note tells the model.
- The project's `env` map may use `${MARVIN_PORT_BASE}` or `${MARVIN_PORT_BASE+N}`, N from 0 to 9. Nothing else is expanded. Any other `${MARVIN_…` drops the entry at the read boundary (the file is repository-controlled). Where there is no block (supervisor merge gate and queue guard), entries that need one are left out.
- It is an offer. MARVIN does not check that a port is free and does not rewrite project configuration.

## Measurements

Synthetic repository (2026-12-27): 81,772 tracked files, 3.7 GB per tree (1,750 files of 2 MB random bytes and 80,000 small text files), with ignored build directories and `node_modules` in the main checkout. The machine was loaded (load average 18 to 60).

| | plain `git worktree add` | cloned |
|---|---|---|
| Time, three runs | 55.6 s, 51.8 s, 42.3 s | 52.4 s, 51.5 s, 41.4 s |
| Free space used (`df`, third run) | 4,052 MB | 69 MB |
| File bytes on the main checkout's blocks (`F_LOG2PHYS`) | 0 of 3,583 MiB | 3,583 of 3,583 MiB |
| First `git status`, index not rewritten | 0.5 s | 0.7 s |
| Longest event-loop stall | 20 ms | 128 ms |

The same `git status` on the cloned tree after touching every file, which makes every stat stale, took 27.8 s: the recorded stat data is what avoids that. The two trees compared equal in content and permission bits (apart from the `node_modules` symlink only MARVIN's setup makes). The `df` figures of the first two runs are not quoted: other activity on the machine swamped them. The third run's stages: `cp` 8 s, modes and times 5 s, `update-index --refresh` 23 s, `reset` 3 s, the checks before creation 2 s. The first two runs had one `cp` per directory (13 s).

## Consequences

- `du` counts a clone at full size. Space is freed when the last tree sharing a block drops it, so deleting a cloned tree frees little.
- A file rewritten by a tab (or by a merge or checkout) costs its own blocks from then on. Sharing only ever starts at creation.
- Creation takes about as long as before: the time moves from writing files to hashing them.
- Port blocks are unique among MARVIN's records, not across the machine: another program may already listen on one.

## Scope of Done

- The cloned tree is identical (names, types, modes, bytes, link targets, clean status) to `git worktree add` of the same commit with a dirty main checkout, another commit, replaced symlinks, changed modes, case and unicode renames, `text=auto`, and `sparseExclude`.
- Each fallback case is tested and produces an unshared tree; a full disk leaves nothing behind.
- The index of a new tree matches its files' stat data, with no clone racily clean.
- Port blocks are unique across tabs and projects, freed with the record, and only the two forms expand.
- Time and disk are measured on a large repository.
