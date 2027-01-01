# MARVIN review rules

The rules a review of a MARVIN change follows. The `pr-review` skill in
`.claude/skills/pr-review/` reads this file by name, and so does Claude Code's
review.

These rules narrow review scope to **MARVIN-specific structural concerns**.
For general project context see [AGENTS.md](./AGENTS.md).

## What Important means here

Reserve 🔴 Important for findings that:

- Violate a Golden Rule in [AGENTS.md](./AGENTS.md) — especially rules 1 (single
  assistant, no multi-agent), 4 (separate workspace), 5 (no truncation),
  6 (no hardcoded project knowledge), 7 (graphify first).
- Bypass the structural confirm gate in
  `rust/runner/src/gate.rs` — adding a path that runs tools without it,
  weakening the classification in `rust/policy/src/gate.rs` and
  `rust/policy/src/policy.rs`, or introducing a hardcoded "bypass" flag.
- Touch credential-handling code (`rust/settings/src/auth.rs`,
  `~/.claude/` readers) and leak tokens into logs, transcripts, or the
  cost ledger.
- Widen access to `.env*` / secret files. The tool policy does not
  hard-deny reading them, so a new path that reads or sends them matters.
- Send user content anywhere new, beyond the chosen model provider (see
  [docs/security/data-flow.md](./docs/security/data-flow.md)).
- Break the per-project isolation contract — MARVIN source referencing
  a specific user project's service names, paths, or framework.
- Change a route or its shape (`rust/app/src/routes.rs`,
  `rust/app/src/turn/`) without updating [docs/reference/api.md](./docs/reference/api.md).

## What Nit means here

Style, naming, minor refactor suggestions, missing accessibility labels,
dead code.

## Cap the nits

Report at most **five** 🟡 Nit findings per review. If there are more,
summarise as "plus N similar items" and post the rest only if they
recur on every push. Tiny style nits on a large PR drown the actually
important signal.

## Do not report

- **Anything the tools already catch:** the compiler, `cargo fmt`, `cargo
  clippy` (warnings are errors) and the Swift build.
- **Missing tests on surfaces with no harness.** The engine's crates and
  `macos/MARVINLogic/` are covered, so a missing test there *is* in scope.
  SwiftUI views and turns against a real model have no unit harness. See
  [docs/development/testing.md](./docs/development/testing.md).
- **`graphify-out/*`.** Generated and git-ignored. It should not be in a
  diff at all.
- **The style of `.claude/skills/` contents.** They are adapted from other
  projects.

## Always check

- **New routes have an entry in** [`docs/reference/api.md`](./docs/reference/api.md),
  with request and response shapes and, where it applies, the event table.
- **New tool servers** (`marvin-*`) have an entry in
  [`docs/reference/mcp-servers.md`](./docs/reference/mcp-servers.md).
- **Tool policy changes** (auto-allow regex additions, confirm/hard-deny
  list edits) have an ADR under `docs/decisions/`. The policy is a security
  boundary.
- **Ignore / deny / secret lists** (dir names, path segments, filename
  patterns for secrets) live exclusively in
  [`rust/policy/src/fs_constants.rs`](./rust/policy/src/fs_constants.rs).
  A second list somewhere else will drift: what the assistant writes and what
  the user writes must share one source. The one list beside it is in
  `rust/policy/src/read_only_shell.rs`: names that a shell command does not read
  without asking. See
  [ADR-0008](./docs/decisions/0008-user-initiated-write-channel.md).
- **New `/api/files/write/*` routes** must pair the path check
  (`rust/files/src/fs_sandbox.rs`) with the write policy
  (`rust/policy/src/fs_write_policy.rs`) and must honour `X-Marvin-Confirmed` for the
  `confirm` policy class. Any route that writes without the sandbox,
  or classifies without the policy, or skips the token check on
  `confirm`, is a 🔴 Important finding. See
  [ADR-0008](./docs/decisions/0008-user-initiated-write-channel.md).
- **New `/api/git/*` routes** must (a) check `cwd` as above, (b) classify
  via `rust/policy/src/git_write_policy.rs` before any git call, (c) honour `X-Marvin-Confirmed` on `confirm` class,
  (d) whitelist every user-supplied ref / path / remote via
  `rust/policy/src/argv_guards.rs` before appending to argv, and (e) pass commit
  messages to `git` via stdin (`-F -`), never argv. A route missing
  any of these is a 🔴 Important finding. See
  [ADR-0012](./docs/decisions/0012-source-control-mutation-channel.md).
- **Programs start through `marvin_base::spawn` only**, with an argument list,
  never a command string built from user input. A git command of a
  route goes through [`rust/policy/src/exec.rs`](./rust/policy/src/exec.rs). A shell string or a
  direct `Command` in a git path is a 🔴 Important finding.
- **Remote-op routes inherit credentials, never handle them.**
  `/api/git/push`, `/pull`, `/fetch` must not write to `child.stdin`,
  must not prompt for credentials in the UI, must not store tokens
  / PATs, and must not construct credential-bearing remote URLs
  (e.g. `https://x-access-token:<pat>@host/...`). The credential
  helper / SSH agent configured in the user's shell is the only
  auth path. A new route that prompts, stores, or rewrites is a 🔴
  Important finding. See
  [ADR-0013](./docs/decisions/0013-git-remote-ops-and-credentials.md).
- **Any new `multipart/form-data` route** must require the
  `X-Marvin-Client: 1` header to force a CORS preflight — multipart
  is a "simple" CORS request otherwise and cross-origin drive-by
  POSTs would reach the handler. A new multipart route without this
  guard is a 🔴 Important finding. See
  [ADR-0009](./docs/decisions/0009-file-uploads-from-os.md).
- **Project-controlled files must not choose what runs.** A file inside the
  user's repository — `.marvin/worktree.json`, `.marvin/plugins.json`,
  `.marvin/skills.json`, `.worktreeinclude`, anything else MARVIN reads from
  `workDir` — is written by whoever wrote the repository, and cloning a
  repository must never be enough to execute code. A new reader whose values
  reach a **subprocess environment**, an **argv**, a **path that gets
  executed**, or an **interpreter option** is a 🔴 Important finding unless it
  (a) validates at the read boundary against an allow-shape, (b) refuses the
  names/values that select code — `PATH`, the `DYLD_*` / `LD_*` loader
  families, `NODE_OPTIONS`, `PYTHONPATH`, `GIT_SSH_COMMAND` and friends — and
  MARVIN's own `CLAUDE_*` / `MARVIN_*` / `ANTHROPIC_*` prefixes, and (c) is
  applied so that MARVIN-owned values still win if that list is ever wrong.
  See
  [ADR-0110](./docs/decisions/0110-worktrees-isolate-the-filesystem-not-the-machine.md).
- **A declared record that nothing writes.** A new event in a transcript, a
  ledger or a feed needs its writer in the same change and a test that reads it
  back. A half-written pair reads as an answer that does not exist.
- **Isolation claims are scoped to what they isolate.** A change that says
  "sessions are isolated" must say by what mechanism, and so what it does NOT
  cover. A git worktree isolates the working tree and the branch. The Docker
  daemon, host ports, databases, global caches and anything under `$HOME` stay
  shared.
- **Hardcoded model names** in the interface or in requests. They come from the
  tab's choice or from `rust/settings/src/models.rs`.
- **Log lines** do not include request bodies, user messages, API keys or
  tokens. Session transcripts are the one place for conversation content.
- **Unsaved editor text is never dropped without asking** when a change touches
  tabs, renames, the project switch or quitting. See
  [DESIGN.md](./DESIGN.md#unsaved-text).
- **Grep-and-pray file sweeps** (MARVIN reading many files to answer a
  structural question). These are a Golden Rule 7 violation — the graph
  should have been queried first. Flag the pattern, not individual
  file reads.

## Verification bar

Behaviour claims in findings need a `file:line` citation from the diff
or surrounding code. "This seems to..." without a citation doesn't
ship. False positives cost the author a round trip.

## Re-review convergence

After the first review, suppress new 🟡 Nits and post only 🔴 Important
findings. One-line fixes shouldn't reach round seven on style.

## Summary shape

Open the review body with a one-line tally, e.g. `2 important, 1 nit, 0
pre-existing`. Lead with "No blocking issues" when 🔴 count is zero.

## Related

- [AGENTS.md](./AGENTS.md) — full project-level rules (read by reviewers).
- [docs/decisions/](./docs/decisions/) — ADRs the review should respect.
- [docs/security/tool-policy.md](./docs/security/tool-policy.md) — the
  auto/confirm/deny matrix.
- [docs/reference/api.md](./docs/reference/api.md) — authoritative
  endpoint catalogue.
