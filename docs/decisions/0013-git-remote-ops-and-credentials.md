# ADR-0013 — Git remotes use the user's own credentials, and MARVIN never touches them

**Status:** Accepted · **Date:** 2026-04-21

## Context

Push, pull and fetch need the user to be signed in to a remote. MARVIN could ask for a password, store a token, or leave the whole matter to git. The first two would make MARVIN a place where secrets are kept, with all that follows for storage, logs, screenshots and rotation.

## Decision

1. **Inherit, never handle.** `POST /api/git/push`, `/pull` and `/fetch` start git with the user's environment. The SSH agent, the macOS Keychain helper, `gh auth` and any other credential helper answer git directly. MARVIN never sees, stores or asks for a secret.
2. **No prompt.** `GIT_TERMINAL_PROMPT=0` turns git's own password question into an error. Nothing is written to git's standard input on these routes.
3. **Remote addresses are never changed.** The routes take the name of a remote, `origin` by default, and pass it on. A password that someone wrote into a remote address stays their decision.
4. **Classes** are those of [ADR-0012](./0012-source-control-mutation-channel.md): plain `--force` is refused, and the request has no field for it; `--force-with-lease` asks with a danger card.
5. **Pull refuses a tree with changes**, untracked files included, with `409 dirty-working-tree`. It never stashes by itself. A push from a detached HEAD answers `409 detached-head`.
6. **Errors have stable codes.** Git's own text is passed on with a hint, because someone who repairs a sign-in needs it.

| Code | Status |
|---|---|
| `auth-publickey`, `auth-failed`, `network`, `no-remote`, `git-failed` | 502 |
| `non-fast-forward`, `no-upstream`, `merge-conflict` | 409 |

7. **Time limit:** 60 seconds for each remote operation. Push and pull ask for 90, but the cap of 60 seconds in ADR-0012 applies.

## Consequences

- Every sign-in that works in the user's terminal environment works in MARVIN, and rotating a key needs no step here.
- On a Mac without any credential helper the first push fails with git's message and a hint. MARVIN has no sign-in dialog, on purpose.
- A push or pull that needs more than a minute fails and has to be run in the Terminal pane.
- Git's error text is shown as it is. If the user wrote a password into a remote address, git may print that address.

## Where it is enforced

- `rust/files/src/routes/git.rs`: `push`, `pull`, `fetch`.
- `rust/files/src/git_remote_errors.rs`: the error codes.
- `rust/policy/src/exec.rs`: `run_git`, the environment and the time cap.
- `macos/MARVIN/FilesService.swift`: `postRemote`.

## Alternatives not taken

- A password dialog, or a token in the settings: both make MARVIN a secret store.
- Ask for credentials in the chat: they would land in the transcript on disk.
- Use `gh` for GitHub remotes: not every remote is GitHub, and `gh auth` already works as a credential helper.
- No remote operations at all: the pane would only show status.
