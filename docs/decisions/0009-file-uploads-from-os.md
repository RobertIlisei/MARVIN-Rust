# ADR-0009 — Files from outside enter a project through one upload route

**Status:** Accepted; the drop target in the app's file tree is not built · **Date:** 2026-04-21

## Context

Copying files from the Finder into a project crosses a boundary that the other write routes do not have: the bytes and names come from anywhere. A multipart form is also the one kind of request that a web page can send to a local port without the browser asking first, so a page the user visits could try to write files into a project.

## Decision

`POST /api/files/write/upload` takes the form fields `cwd` and `destDir` and one or more `file` parts.

1. **The header `x-marvin-client: 1` is required, always.** A browser cannot add it to a form of another site without a preflight, which the engine does not answer. The origin and `Sec-Fetch-Site` are checked too. A missing header answers `403 csrf-guard`. Every other route that changes something uses the same check.
2. **Limits:** 50 files in a request, 10 MB for a file, 50 MB together. More than 50 files refuses the whole request with `413`. A file over a size limit is skipped and the others are written.
3. **The same path and policy checks as every user write** ([ADR-0008](./0008-user-initiated-write-channel.md)), for each file: refused folders stay refused, and links are not followed. Only the last part of the sent name is used.
4. **ADR-0008's 5 MB limit for one write also applies.** A file above 5 MB is skipped with `policy-deny`, so the 10 MB limit is never the one that decides.
5. **Secret files are skipped, not confirmed.** The drop is the user's yes for ordinary files; a dialog for each file in a drop of 50 would be clicked through. The reason in the answer is `requires explicit confirm`.
6. **Existing files are never overwritten.** They are skipped with `file already exists`.
7. The answer lists `uploaded` and `skipped`, each skipped file with its reason.
8. File type and extension decide nothing. They are what the sender says they are, and scripts and binaries are normal files in many projects.

## Consequences

- One drop of many files gets as far as it can, and says what it left out and why.
- A secret file has to be created in the file tree, where the confirm of ADR-0008 applies.
- The request is read whole into memory before the limits are checked. The engine's own cap for any request body is 1 GiB.
- The app has no caller for this route today. Files dropped on the chat become attachments, which is something else.

## Where it is enforced

- `rust/files/src/routes/write.rs`: `upload`; `rust/files/src/multipart.rs`: the form reader.
- `rust/app/src/csrf.rs`: `require_marvin_client`.
- `rust/policy/src/fs_write_policy.rs`: the class of each file.

## Alternatives not taken

- A list of allowed extensions or media types: it blocks normal work or grows until it means nothing.
- A streaming form reader: not needed at these limits; it is needed if they grow.
