# ADR-0008 — File changes the user makes have a channel of their own

**Status:** Accepted · **Date:** 2026-04-21

## Context

The user creates, renames, deletes and saves files in the file tree and in the editor. These acts are not tool calls: they have no turn and no tool call id, so the gate of [ADR-0004](./0004-structural-confirm-gate.md) has nothing to attach to. "The user clicked it" is still no reason to skip checks: a wrong click on a permanent delete loses data, and a path from a request must not leave the project.

## Decision

1. **A second channel with the same three classes.** `/api/files/write/*` classifies each operation as `auto`, `confirm` or `deny`. The lists of ignored folders, refused folders and secret file names are shared with the rest of the policy code, so both channels follow one source.
2. **Routes:** `create`, `save`, `rename`, `move`, `delete`, `upload` ([ADR-0009](./0009-file-uploads-from-os.md)) and `confirm`, which hands out a token. Each needs the header `x-marvin-client: 1` and a local origin; without them the answer is `403` with `csrf-guard`, `csrf-guard-origin` or `csrf-guard-fetch-site`.
3. **Every path is checked first.** The working folder must be absolute and must be a registered project or a session tree of one. A path may have at most 1024 bytes and no NUL, must stay inside that folder, must not be a symbolic link, and must not pass through a link that leaves the folder. Error codes: `cwd-not-absolute`, `cwd-not-registered`, `path-contains-null`, `path-too-long`, `path-escapes-cwd`, `symlink-rejected`, `symlink-escapes-cwd`, `not-found`, `parent-not-found`, `is-directory`, `not-a-directory`, `not-regular-file`, `io-error`.
4. **Reading is wider than writing.** The viewer also shows regular files strictly below `/tmp`, the system's temporary folder and `$TMPDIR`, without links. They are marked `readOnly`, and no write route accepts them.
5. **Classes:**

| Operation | Class |
|---|---|
| create a file, save a file | `auto`; `confirm` (danger) for a secret file; `deny` above 5 MB |
| create a folder | `auto` |
| rename | `auto`; `confirm` (warn) when only the case changes; `confirm` (danger) for a secret file; `deny` when nothing changes |
| move | `auto`; `confirm` (danger) for a secret file; `deny` for an empty list or the project root |
| delete to the Trash | `auto`; `confirm` (danger) for a secret file |
| delete permanently | always `confirm` (danger), whatever the count |

6. **Always refused:** the project root and any folder above it, a path outside the project, and a path through `node_modules`, `.git`, `.next`, `.turbo`, `dist`, `build`, `out`, `.venv`, `venv`, `__pycache__`, `coverage`, `.parcel-cache`, `.cache`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `target`, `vendor` or `graphify-out`. `.git`, `.marvin` and `graphify-out` are matched in any upper or lower case. The path is checked as written and as it resolves on disk.
7. **Secret files** are `.env` and `.env.*`, `*.pem`, `id_rsa` and `id_rsa.*`, `id_ed25519` and `id_ed25519.*`, `*.p12`, `*.pfx`. They are not blocked, because people do edit them; they need a conscious click.
8. **Tokens.** A `confirm` operation without a valid token answers `409 needs-confirm` with the reason, the severity and `tokenError`; a refusal answers `403 policy-deny`. A token works once, for 60 seconds, for exactly the operation and folder it was given for. It is sent as `X-Marvin-Confirmed`.
9. **Nothing is overwritten by accident.** `create` answers `409 exists` unless the request says `overwrite`. `rename` answers `409 exists`, except for the case-only rename that was confirmed. `move` checks every target first and answers `409 collisions`. `save` compares the file's modification time with the one the editor loaded and answers `409 stale` when they differ. A deleted file is created again only when the request says `recreate`, and then never over a file that has come back.

## Consequences

- The user can work on files without asking the assistant.
- There are two channels to look at when a file rule changes; the shared lists keep them from drifting apart.
- Deleting to the Trash asks nothing for ordinary files because it can be undone. A click-through dialog on every delete would teach people to click through the dangerous one.
- Hidden files such as `.editorconfig` get no special treatment.
- The channel is no virus scanner and has no list of allowed file types.
- The app has no caller for `move` today; the route works.

## Where it is enforced

- `rust/files/src/fs_sandbox.rs`: `check_fs_path`, `check_view_path`; tests in `rust/files/tests/fs_sandbox.rs`.
- `rust/policy/src/fs_write_policy.rs`: `fs_write_policy`; `rust/policy/src/fs_constants.rs`: the shared lists.
- `rust/files/src/fs_write_confirm_registry.rs`: the tokens; `rust/files/src/routes/write.rs`: the routes; tests in `rust/files/tests/routes.rs`.
- `rust/app/src/csrf.rs`: the header and origin checks.
- `macos/MARVIN/FilesService.swift`, `macos/MARVIN/FileTreeView.swift`: the app's side.

## Alternatives not taken

- Send user acts through the tool gate as invented tool calls: its cards live and die with a turn, and a click has no turn.
- No policy, because the window already asks: the window says "did you mean it", the policy says "is this destructive", and only the second also stops a path that leaves the project.
- One classifier for tool calls and user acts: the inputs have different shapes; shared lists are enough.
- Permanent delete only: every delete would need a danger dialog.
