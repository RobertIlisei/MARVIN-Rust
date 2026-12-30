# ADR-0056 — Every row id in the file tree is unique in the whole tree

**Status:** Accepted · **Date:** 2026-07-06

## Context

The id of a row is its path. A link that points into its own folder can make the same path appear twice, in different branches. Two rows with one id make a list view draw one of them twice, or trap.

## Decision

1. **The app removes a repeated path before the tree reaches a view.** The first occurrence in reading order stays.
2. **The check covers the whole tree,** not only the children of one folder.
3. **It runs where the engine's answer is taken over,** so that no view can skip it.

## Consequences

- The tree is one flat list ([ADR-0018](./0018-native-files-and-source-control.md) §5), and unique ids are what that list needs.

## Where it is enforced

- `macos/MARVINLogic/FileTree.swift` (`deduplicatedTreeWide`), `macos/MARVIN/FileTypes.swift`, `macos/MARVIN/FileTreeView.swift`. Tests: `macos/MARVINTests/main.swift`.
