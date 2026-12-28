# Where the engine differs from the original on purpose

Compared with the original's 1.4.6. "Seen" says whether the person using MARVIN
would notice. The ids are those of `DECISIONS.md` and `bench/known.json` where
there is one (a bare number is a bench scenario).

## The separate app

These are of "MARVIN Rust" only. The build that replaces MARVIN (`REPLACE.md`) keeps
its data folder, port, bundle id and preferences.

| id | difference | seen |
| --- | --- | --- |
| S1 | Its own data folder, `~/.marvin-rust`; nothing in `~/.marvin` is read. | yes |
| S2 | A project the original knows, or with a `.marvin/` that has no mark of this app, is refused. | yes |
| S3 | Writes of skills and plugins under `~/.claude` are refused. | yes |
| S4 | Turns are off unless allowed; wakeups and background jobs on disk are left alone. | yes |
| S5 | Default port 3130; 3030 is refused. | yes |
| S6 | Its own bundle id, so the app's preferences are not carried over (inferred, not tried). | yes |

## The engine

| id | difference | seen |
| --- | --- | --- |
| 18 | A program that ignores SIGTERM is signalled once before SIGKILL, not twice. | no |
| 27 | A nested instruction file comes back on the first tool callback, not the third. | no |
| 29, 33, 46 | The rewind point of a first turn stopped early is kept; a quit waits for it. | better |
| 37 | The closing record of a stopped turn can be on disk sooner. | no |
| 44 | The engine's death ends a shell command under way. | better, seen after a crash |
| G1 | The gate is stricter: no allow after an abort, a changed input is judged again, changes by an unknown caller are refused, a call that never met the gate ends the turn, the engine's own ports and folders are refused. | better |
| G2 | "Claude CLI" chosen with no login refuses even with `ANTHROPIC_API_KEY` set, and says what to do. | only in that setup |
| G3 | A fault in a design check refuses any call, not only `git commit`. | better |
| G4 | Lines from the program are limited to 64 MB; an unreadable line ends the turn with an error. | no |
| T1 | No `worktree.json` through a linked `.marvin`; a reject in a missing checkout or onto a folder is refused. | better |
| M1 | The standing merge stops at the first conflict and reports it once. | yes |
| P1 | Practice: the ledger is read again before writing, the once-a-day claim is on disk, size limits say what was left out, links that lead out are refused. | better |
| C1 | No JavaScript heap figures or heap snapshot; diagnostics show a fixed "ok". | no |
| B1 | More stored files that cannot be read are kept beside themselves instead of being overwritten. | better |
| B2 | The wording of settings errors differs, a `SKILL.md` over 4 MiB is skipped, settings are written one at a time. | no |
| B3 | Request ids start again with each program; key order in `cost-tracker.json`. | no |

## Matched, though they could be taken for differences

- `HTTP_PROXY` / `HTTPS_PROXY` are used for the engine's own HTTPS only when
  `NODE_USE_ENV_PROXY=1`, which is what Node does in the original (measured).
- `NODE_EXTRA_CA_CERTS` is honoured for the engine's own HTTPS.
- An engine killed between the two renames of a plugin update leaves the plugin
  unlisted until it is installed again, with the old copy in `.replaced-*`.
  Neither engine recovers it at start.

## Settings of the original that have no effect here

Everything in `~/.marvin` and in an existing project's `.marvin/`; every
inherited `MARVIN_*` variable except `MARVIN_USE_HOST_CREDENTIALS` (the app
strips them, a pinned `MARVIN_CLAUDE_BIN` included); `MARVIN_DATA_DIR` and
`PORT`; `MARVIN_HEAP_SNAPSHOT_AT`. Code navigation needs `node` on `PATH`.
