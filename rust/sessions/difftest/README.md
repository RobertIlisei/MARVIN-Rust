# The sessions slice against the original

```sh
cargo build --release -p marvin-sessions --example difftest
python3 drive.py <work folder> transcripts|meta|posture|cost [count] [seed]
cargo build --release -p marvin-engine
python3 measure.py <work folder> <the original's server.js>
```

`drive.py` needs `typescript` in the sidecar's `node_modules`. Both take the
work folder as theirs and remove what they generate.

## Answered by the engine

`GET /api/sessions`, `/api/sessions/[sessionId]`, `/api/sessions/meta`,
`/api/cost`, `/api/notices`: each reads files that are whole at every moment or
append-only. Anything the reader cannot be sure of goes to the original.

## Still the original's, and what moving them needs

| Route | Needs in the engine |
| --- | --- |
| `GET sessions/watch` | live turns, pending confirms, activity, background jobs, wakeups, graph usage, supervisor state, ledger and inbox, skill profiles, plan state, worktrees |
| `GET sessions/interrupted` | the live-turn registry, or every running turn reads as interrupted |
| `PUT sessions/posture` | live turns (narrowing), the event feed, the ledger, one lock on the meta |
| `POST sessions/attention` | the event feed, one lock on the meta |
| `POST sessions/close` | live turns, jobs, wakeups, worktrees (`close::Trees`) |
| `PUT sessions/meta`, `notices` writes | one writer for the meta and the notices file |

The meta listing cache is per process: once the engine writes metas it writes
them through `marvin_sessions::meta`, which evicts.

## Where the answers differ

- A text the original cuts between the halves of a surrogate pair (the watch
  label, the interrupted list's last message, an attention excerpt, a resume
  record) holds U+FFFD here. The comparison counts these as `cut_pairs`.
- JSON that `serde` cannot hold as JavaScript does (a lone surrogate, a number
  past its range, very deep nesting, a ledger whose sums are not numbers) is
  `unsupported`: the route hands the request to the original.
- The machine's zone file lists changes up to 2037; a zone-less date-time past
  that keeps the last offset.
