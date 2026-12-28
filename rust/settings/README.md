# marvin-settings

Models, sign-in, Honeycomb, skills, plugins and slash commands, ported from
`sidecar/packages/runtime`. The routes are in `rust/app/src/settings.rs`.

## Routes left with the original

| Route | Why | What the turn engine must bring |
| --- | --- | --- |
| `GET/POST/DELETE /api/honeycomb/config` | Not moved yet (see below). | Nothing new: `honeycomb::telemetry_env` is ported. |
| `POST /api/skills/discover` | It runs a model. Only reading the cached result is ported. | The read-only model call. |

A change of the supervisor's model or effort through `/api/models/roles` is
also forwarded: the running supervisor has to be told.

## Not ported, turn engine

Skill gates at the first edit, the commit and the Stop hook; reading skill names
from a brief; the per-turn reminder.

## Installers, project files and Honeycomb (1.4.2)

The port follows the original: `safety.rs` is `install-safety.ts`,
`registry.rs` is `plugin-registry.ts`, `project_write.rs` is
`project-write.ts`, and the tracked-file check is in `git.rs`. Compare with a
build of the original that has these fixes.

## Where the port differs on purpose

- `SKILL.md` over 4 MiB, or not a regular file, is skipped. Walking and hashing
  have limits.
- A value that is no text in `honeycomb.json` reads as not configured; the
  original throws.
- A Honeycomb key that cannot be sent as a header gets the port's words in
  `detail`.
- A number for a model's `created_at` is not read as V8 reads a date.
- A stored file holding something JSON cannot carry (`1e400`, a lone surrogate)
  is not rewritten.
- Errors worded by V8 or Node (bad JSON) have the port's words.
- Writes run one at a time.
- A stored settings file that cannot be read is moved beside itself
  (`.unreadable-<time>`) before it is written over; the original does so only
  for some stores.

`/api/honeycomb/config` can move now that the original reads the file on every
turn and no longer writes its own environment; it has not been moved yet.

## Comparing with the original

    cargo build -p marvin-settings -p marvin-engine --example difftest
    python3 settings/difftest/units.py  <work folder> [kind|all] [count] [seed]
    python3 settings/difftest/routes.py <work folder> config|install|scenarios [count] [seed]

`DIFFTEST_SIDE` (units) and `MARVIN_ORIGINAL_SERVER` (routes) name the original
compared with.
