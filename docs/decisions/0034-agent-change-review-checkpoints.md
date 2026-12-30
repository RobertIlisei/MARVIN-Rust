# ADR-0034 — The user reviews the assistant's edits against the file as it was before

**Status:** Accepted · **Date:** 2026-06-10

## Context

A user wants to see what the assistant changed and to keep or undo it, piece by piece. A git diff cannot show that: it mixes the assistant's edits with the user's own uncommitted work. Undoing with git is worse. `git restore` goes back to the last commit and would destroy what the user had written before the assistant touched the file.

## Decision

1. **The first write takes a copy.** Before the first `Edit`, `Write` or `NotebookEdit` of a session on a file runs, the gate stores the file's bytes, or the fact that it did not exist. That copy, not git's HEAD, is what the review compares with. Later writes keep the first copy.
2. **Only the main loop's writes count.** A subagent's write is not recorded, and neither is a file outside the session's folder.
3. **A copy that fails never stops the write.**
4. **Storage:** `<data dir>/checkpoints/<projectId>/<sessionId>/`, with `manifest.json` and a `blobs` folder. A new session starts a new review.
5. **Operations:**

| Operation | Effect |
|---|---|
| accept a hunk | the hunk moves into the stored copy and is not pending any more |
| reject a hunk | the hunk is undone in the file on disk |
| accept a file, or all | the stored copy is dropped; the disk is already right |
| reject a file, or all | the stored copy is written back; a file the assistant created is deleted |

6. **Hunks are computed for each request.** An operation that finds nothing to do answers `409` and asks for a fresh list.
7. **A reject stays inside the checkout.** It never writes or deletes through a link that leaves it, never into a checkout that is gone, and never when the stored copy cannot be read.
8. **A commit accepts.** When HEAD has moved, each listed file that is clean against HEAD leaves the list, whoever made the commit. While a turn is running, its committed state becomes the new stored copy, so a later write still shows.
9. **A file that equals its copy again is not listed.** Its entry is removed when no write can still come.
10. **Routes:** `GET /api/changes`, `GET /api/changes/diff`, `POST /api/changes/resolve` (`action` `accept` or `reject`, optional `path` and `hunkIndex`).
11. **In the app:** a strip above the chat input shows the number of changed files. It is refreshed while the assistant works, at most every two seconds, and at the end of a turn. Review opens a window of its own, side by side by default, with an inline view and buttons for a hunk, a file or everything.

## Consequences

- The user can undo the assistant without losing their own uncommitted work.
- **Changes made by shell commands are not recorded** (`sed -i`, code generation, `git checkout`): the gate cannot know what a command will write. A file that a command changed first and an edit second is compared with the state after the command.
- A hunk is named by its position. If the file changed since the window loaded it, the same number can mean another hunk; only a number that does not exist any more answers `409`.
- Single hunks work only for UTF-8 text. Other files can be accepted or rejected as a whole.
- A commit made elsewhere shows up at the next refresh, not at once.

## Where it is enforced

- `rust/runner/src/gate.rs`: `run` takes the copy before the call is allowed.
- `rust/trees/src/checkpoints.rs`: the store and the operations; tests in `rust/trees/tests/checkpoints.rs`.
- `rust/trees/src/routes.rs`: the routes; `rust/files/src/changes_helpers.rs`: whose changes a request means.
- `macos/MARVIN/ReviewChangesView.swift`: the strip and the window; `macos/MARVIN/MARVINApp.swift`: the window scene.

## Alternatives not taken

- Git stash or a hidden ref as the copy: the wrong thing to compare with when the user has uncommitted work, and useless outside a repository.
- Copy after the write: the old content is gone by then.
- A sheet over the chat: too narrow for a side-by-side diff.
