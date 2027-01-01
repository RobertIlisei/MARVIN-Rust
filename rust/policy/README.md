# marvin-policy

MARVIN's safety rules: the permission gate, the shell reading behind it, worktree
containment and the git write policy. The crate decides. It starts no turn and writes no
file of a project.

## Using it

- Start at `gate::classify_tool_call`.
- `PolicyEnv` carries what the rules need to know about the process: home folder, working
  folder, MARVIN's port, data folder.
- A function that returns `Result<_, Unreadable>` returns `Err` for input that it cannot
  read, or that it refuses to spend unbounded work on. **The caller must treat `Err` as a
  refusal of the tool call.** The same holds for input that `serde_json` cannot parse.
- `gate::classify_tool_call` turns every `Err` below it into a deny.

## Limits

One classification has a budget, counted in work and not in time, so the same command gets
the same answer on every machine (`src/work.rs`): 6,000,000 steps, 200,000 things kept,
2,000 files asked about. What is left unread is never allowed.

## Tests

```sh
cargo test                                       # unit tests, recorded cases, fuzz (20,000)
POLICY_FUZZ=3000000 cargo test --release --test fuzz
```

- `tests/fixtures/originals.jsonl` holds 9,261 recorded calls with their answers;
  `tests/originals.rs` replays them.
- `tests/hardening.rs`, `tests/proven_reads.rs` and `tests/shell_gate.rs` hold the cases
  that need files on disk, and attacks on the shell reading.
- `tests/fuzz.rs` expects that no input panics.

A new rule needs a case that is refused and one beside it that is still allowed.
