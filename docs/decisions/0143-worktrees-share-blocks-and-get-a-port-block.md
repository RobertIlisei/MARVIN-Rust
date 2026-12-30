# ADR-0143 — A worktree shares its file blocks and has its own ports

**Status:** Accepted · **Date:** 2026-12-27

## Context

Each worktree is a full copy of the project's files. With several tabs on a large repository the disk fills up, although nearly all of the copies are identical. macOS can copy a file on an APFS volume so that both copies share their blocks until one of them changes.

Tabs also start servers. Two of them cannot listen on the same port, and MARVIN cannot guess which ports a project uses.

## Decision

### The checkout

1. **On macOS and APFS, a new worktree is made by cloning the files of the main checkout.** This holds for the trees of tabs and of implementers. The temporary tree of Prepare MR is an ordinary checkout.
2. **The result is what git would have written.** Only files whose content in the main checkout equals the commit stay; everything else is restored by git. Uncommitted, untracked and ignored files of the main checkout do not get in. Modes, link targets, `.gitattributes` and the index are those of the commit, and the project's `post-checkout` hook runs once.
3. **When that cannot be guaranteed, git makes an ordinary checkout.** The cases: another system or another volume; git older than 2.40; submodules; file names that differ only in case or in the form of an accent, or that are unusual; the attributes `filter`, `ident` and `working-tree-encoding`, or `eol=crlf`; the settings `core.autocrlf`, `core.eol=crlf`, `core.symlinks=false`, `core.ignorestat` and `core.sharedRepository`; a sparse main checkout; and anything that git does not say.
4. **A clone that fails is removed,** and the ordinary checkout follows. Only a full disk refuses the tree.
5. **The way taken is recorded** as `worktree.checkout` with `method` (`clone` or `git`) and `reason`.

### The ports

6. **Each tab with its own worktree has a block of 10 ports** between 20000 and 26999, below the range the system hands out by itself. No two trees of any registered project have the same block.
7. **The block stays with the tab,** also after a restart and when the tab gets a new tree. It is free again when the record of the tree goes.
8. **The tab's programs find it** in `MARVIN_PORT_BASE` and `MARVIN_PORT_COUNT` (10). The model is told the numbers each turn.
9. **A project can use it in `env`** of `.marvin/worktree.json`: `${MARVIN_PORT_BASE}` and `${MARVIN_PORT_BASE+1}` up to `+9` are replaced by the number. An entry with any other `${MARVIN_…}` is dropped, and an entry that needs a block where there is none is left out. Nothing else in a value is expanded.
10. **An implementer's tree gets no block,** and a shared tab gets none.

## Consequences

- **The Finder and `du` count every tree in full.** Only the free space of the volume shows what is shared.
- Blocks are shared at creation. After a file changed or was built again in one tree, that part takes its own space, and files that were written in both are not brought together.
- A new tree does not come faster than before; it takes less space.
- Extended attributes and access lists of files in the main checkout come along.
- MARVIN does not check that a port is free. Another program may already use one of the block.
- A block is an offer. A project that has its ports written into its own files must read the variables for it to help. Databases and containers are the subject of [ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md).

## Where it is enforced

- `rust/trees/src/clone.rs`: `populate` and the checks before it; tests in `rust/trees/tests/clone.rs`.
- `rust/trees/src/worktrees.rs`: `ensure_port_block`, `PORT_FIRST`, `PORT_END`, `PORT_BLOCK_SIZE`; tests in `rust/trees/tests/ports.rs`.
- `rust/trees/src/setup.rs`: `replace_port_refs`; `rust/runner/src/options.rs`: `turn_env`; `rust/followups/src/jobs.rs`: `job_env`.

## Alternatives not taken

- Leave folders out with a sparse checkout: it saves more, but the project's tools miss files. A user can choose it ([ADR-0122](./0122-a-tab-gets-its-worktree-or-is-refused.md)).
- Pick a free port at each start: the number changes, and links and settings go stale.
