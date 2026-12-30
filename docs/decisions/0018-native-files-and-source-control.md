# ADR-0018 — Files and source control are native views over the engine

**Status:** Accepted · **Date:** 2026-05-17

## Context

The file tree and the source control panes show what an agent is changing at that moment. The tree changes its shape between two refreshes, and many acts in these panes can destroy work.

## Decision

1. **The app asks the engine.** The tree, file contents, search, status, diffs and git acts go through `/api/files/*` and `/api/git/*`, with the same address and client header as the chat.
2. **The wire types are narrow and forgiving.** A type gets a field when a view uses it, and an optional field that is missing does not fail the whole answer.
3. **A selection belongs to the view that shows it.** The tree holds its selected path and its open folders itself.
4. **The tree arrives whole,** to a depth of 10 folders by default (`MARVIN_TREE_MAX_DEPTH`). Folders are not loaded one by one. The diff sheet shows one column of text.
5. **The tree is a flat list.** `flattenFileTree` turns it into rows with a depth, and an ordinary `List` with `ForEach` draws them. `OutlineGroup` is not used: it keeps rows of its own inside AppKit, and it ends the app when a refresh brings a tree that disagrees with them.
6. **Row ids are unique in the whole tree** ([ADR-0056](./0056-file-tree-outlinegroup-crash-treewide-id.md)).

## Consequences

- A tree that changes under the user can lose a selection, but it cannot crash the app.
- Folders below the depth limit look empty.
- Flattening is a pure function and is tested without a window.

## Where it is enforced

- `macos/MARVINLogic/FileTree.swift`, `macos/MARVIN/FileTreeView.swift`, `macos/MARVIN/FileTypes.swift`, `macos/MARVIN/FilesService.swift`, `macos/MARVIN/DiffSheet.swift`.
- `rust/files/src/file_tree.rs`, `rust/files/src/routes/read.rs`, `rust/files/src/routes/git.rs`.

## Alternatives not taken

- **`List` with `OutlineGroup`,** and repairing each shape that it cannot take: a duplicate id, a folder with an empty list of children, a folder that becomes a file. The rows inside AppKit are not ours to keep in step, so there is always a next shape.
