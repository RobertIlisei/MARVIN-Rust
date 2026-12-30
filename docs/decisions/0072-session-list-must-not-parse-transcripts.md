# ADR-0072 — The list of sessions does not parse transcripts

**Status:** Accepted · **Date:** 2026-08-24

## Context

The list shows for each session its first message and the number of turns. Both are in the transcript. A project can have hundreds of sessions and gigabytes of transcripts; parsing them for each list takes so long that the app gives up and asks again, and the user sees no sessions at all.

## Decision

1. **The list is built from the file entries.** Time and size come from the file system, newest first.
2. **Two facts are read without parsing.** The number of turns is the number of times the bytes `"type":"turn.user"` occur. The first message is taken from the first 256 KB of the file and cut to 120 characters.
3. **Both are cached in `.summaries.json`** in the project's session folder. An entry holds for one time and size of the transcript; when one of them changes, it is worked out again. Entries of deleted transcripts go. The file is replaced in one step. It can be deleted at any time.
4. **A cache that cannot be read or written never makes the list fail.**
5. **`GET /api/sessions` needs a valid `projectId`,** otherwise 400.
6. **The app does not wait for the list to open a session.** It restores the last session by its saved id at once, and a running request for the list is allowed to finish instead of being started again.

## Consequences

- The first list after many changes reads those files once; after that only the ones that grew.
- A first message that starts after the first 256 KB is not shown.
- The transcript format is part of this: the marker must stay in the lines as it is.

## Where it is enforced

- `rust/sessions/src/listing.rs`. Tests: `rust/sessions/tests/transcript.rs` (counting, cache), `rust/sessions/tests/session_files.rs` (the cache file).
- `macos/MARVIN/ChatPreviewView.swift`: `autoHydrate`, `refreshSessions`.

## Alternatives not taken

- **Write the count into a file with every turn:** a second record that can disagree with the transcript.
- **A database for sessions:** the transcript would not be the only truth any more.
