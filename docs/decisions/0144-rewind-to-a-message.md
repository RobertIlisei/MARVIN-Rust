# ADR-0144 — Rewind to a message

**Status:** Accepted · **Date:** 2026-12-27

## Context

A turn goes wrong and leaves two problems: files that were changed, and a conversation from which the model keeps drawing conclusions. Undoing single files ([ADR-0034](./0034-agent-change-review-checkpoints.md)) solves the first one in part. The user wants to go back to a message and continue from there.

Files are the dangerous half. Someone else may have changed them in the meantime, and a tool that puts back "everything" destroys that work.

## Decision

1. **From one of their earlier messages the user can rewind** the conversation and the files, only the conversation, or only the files. A preview shows each file first, and one undo follows.
2. **Only the user can.** The route is `POST /api/sessions/rewind` with `preview`, `apply`, `undo` and `drop`. No tool, skill or supervisor verb reaches it. A request needs the secret token that the engine makes at each start and the app sends; without it the answer is 403.

### Files

3. **Each turn has a snapshot before and after it,** as a git tree under `refs/marvin/rewind/<session>/`. It is made with an index of its own and without hooks. HEAD, branches and the user's index are not touched, and an ordinary push does not send it.
4. **Never in a snapshot:** ignored files; files with secrets by their name (`.env*`, `*.env`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.keystore`, `*.jks`, `*.tfvars`, `id_rsa`, `id_dsa`, `id_ecdsa`, `id_ed25519`, `.netrc`, `.npmrc`, `.pypirc`, `*credentials*.json`, `secret(s).json`, `.yaml`, `.yml` or `.toml`, `service-account*.json`); files over 5 MB; nested repositories; files under a filter that only the repository's own configuration names, since a snapshot runs no such program ([ADR-0012](./0012-source-control-mutation-channel.md)); `.marvin/` and `graphify-out/`. They are left as they are, and up to 30 of them are named.
5. **Limits:** 15 seconds, 5,000 changed files, 100 MB for one snapshot; the last 50 turns of a tab. Closing the tab deletes them.
6. **A turn does not wait to start.** The first snapshot is taken beside it, and only the calls that can change the checkout wait for it. An implementer, which works in its own tree, does not wait, and neither does `worktree_create`. When the user has hooks in their Claude settings, the turn waits up to 3 seconds at the start, because a hook can write without asking. A snapshot that did not finish in time is not recorded, and the message says why its files cannot be rewound.
7. **A file goes back only when every change to it since the message was made in this tab's own turns.** Left alone and listed are:
   - a file changed between two turns;
   - a file the user saved in MARVIN's editor while a turn ran;
   - everything from a turn during which another session or a background job worked in the same checkout;
   - a file that differs from the snapshot just taken, a submodule, and a path whose folder became a link or a file.
8. **When it is refused:** `turn-live`, `job-running`, `shared-busy` (another session works in the shared checkout), `head-moved` (a commit, checkout or reset since the message: only the conversation can go back), `no-checkout`, `not-git`, `no-checkpoint`, `capture-failed`, `no-message`, `supervisor-session`, `fork-failed`, and `changed-since-preview` when the list of files is not the one the user saw.

### Conversation

9. **The conversation is forked, not cut.** The next turn continues from a copy of the Claude session that ends before the message; from the first message a new session starts. The transcript keeps every line and gets a `turn.rewound` record; the chat hides the lines that were rewound.
10. **What is forgotten with it:** the scope-met and attention marks, the record of skills that ran after the message, and wakeups armed after it, except those of the supervisor. The model is told once what was rewound and which files stay changed.
11. **What stays:** the plan, memory, the backlog, costs, finished jobs, and everything outside the checkout, such as databases, containers and pushed commits.

### Undo

12. **One undo,** until the next message is sent. It brings back the files and the conversation. It is refused with `nothing-to-undo`, `head-moved` or `undo-failed`. Wakeups that were cancelled are not armed again.

## Consequences

- **A change made with another program while a turn runs looks like the turn's own** and is put back with it. Only MARVIN's own editor tells MARVIN about a save.
- A message that was sent into a running turn cannot be rewound to.
- The conversation cannot be rewound when Claude Code's saved session is gone from the disk.
- `git push --mirror` sends the snapshot refs too.
- In a very large or slow checkout the snapshot does not finish, and only the conversation can go back.
- Whatever reads the raw transcript still sees the rewound turns: summaries, the practice loop, the session auditor and the supervisor.

## Where it is enforced

- `rust/trees/src/rewind.rs`: preview, apply, undo and the refusals; `rust/trees/src/rewind_git.rs`: `Limits`, `is_secret_path`, `is_marvin_state_path`; tests in `rust/trees/tests/rewind.rs`.
- `rust/trees/src/routes.rs`: the route.
- `rust/runner/src/gate.rs`: the wait before a call that changes files.
- `rust/app/src/turn/trees.rs`: `fork_session`; `rust/turns/src/orch.rs`: the snapshots of a turn.
- `macos/MARVIN/RewindSheet.swift`, `macos/MARVINLogic/RewindPlan.swift`.

## Alternatives not taken

- The file checkpoints of Claude Code: they miss what shell commands change, and they write over later edits.
- `git stash` or a commit for each turn: it touches the user's index and history.
- Cut the transcript: what was cut could not come back.
