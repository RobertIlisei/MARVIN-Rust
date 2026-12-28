# marvin-policy

MARVIN's safety rules in Rust, ported from `sidecar/packages/tools/src`,
`sidecar/packages/git/src`, and the functions the gate needs from
`sidecar/packages/runtime` (`classifyToolCall`, `writesUnderGraphOut`,
`remapGraphExtractionDispatch` from `sdk-runner.ts`; the worktree containment
policies from `worktrees.ts`). Modules are named after the original files;
`gate` and `containment` hold the runtime parts.

## Using it

- `PolicyEnv` carries what the original read from the process (home, cwd,
  sidecar port, data directory).
- A function returning `Result<_, Unreadable>` returns `Err` where the original
  threw, or where the port refused to spend unbounded work. **The caller must
  treat `Err` as a refusal of the tool call.** The same holds for input that
  `serde_json` cannot parse (a lone UTF-16 surrogate).
- `gate::classify_tool_call` already turns every `Err` below it into a deny.

## Tests

```sh
cargo test                                       # unit, original cases, fuzz (20,000)
POLICY_FUZZ=3000000 cargo test --release --test fuzz
sh rust/policy/difftest/run.sh [seed] [scale] [report.json]            # differential
sh rust/policy/difftest/parts.sh <out dir> <seed>...                   # the same, in parts
POLICY_RUN=adversarial.run sh rust/policy/difftest/run.sh 1 1 out.json  # long input
```

The TypeScript in this checkout is the reference: MARVIN 1.4.3 and the later
fix for a `$` in a folder's name. That covers one work budget per
classification (`work`), the card for a forced `worktree_remove`
(`policy::discards_work`, `forced_removal_reason`) and the refusal of MARVIN's
own tools to sub-agents and read-only turns (`policy::marvin_tool_refusal`).
The budget counts the same steps, held entries and lookups on both sides, and
the differential compares those counts as well as the answers.

`tests/fixtures/originals.jsonl` holds 9,261 distinct calls recorded while the
original's tests ran (`difftest/record.config.mjs`, then
`difftest/fixtures.mjs`); `tests/originals.rs` replays them. The tests that
need files on disk are rewritten in `tests/hardening.rs` and
`tests/proven_reads.rs`, their `it.each` tables extracted by
`difftest/tables.mjs`.

Two further checks need the built `policy_call` example (`POLICY_LIVE`):

```sh
# every call the original's tests make, asked of both while their files exist
POLICY_LIVE=<policy_call> POLICY_RECORD=<differences> vitest run -c rust/policy/difftest/record.config.mjs <test files>
# the original's canary test, running what the PORT calls auto
POLICY_LIVE=<policy_call> CANARY_DIFF=<differences> vitest run -c rust/policy/difftest/canary.config.mjs proven-read-canary
```

The first: 20,557 calls from 2,206 original tests, one difference, which was the
recorder writing a `Map` as `{}` (fixed; that file then had none). The second:
15,824 decisions, 9,439 of them auto, none differing from the original; the
canary passed (11,146 runs in its own folder, under its sandbox). The canary is
the only place any classified command is executed, and only the commands that
test generates.

## Original test cases

"Replayed" means the calls the test made into the ported functions are in the
fixtures. "By hand" means the case was rewritten as a Rust test. "Harness"
means the case is carried by `difftest/`.

| Original test file | Cases | Replayed | By hand | Harness | Not ported |
|---|---:|---:|---:|---:|---:|
| git/argv-guards | 15 | 15 | | | |
| git/exec | 7 | | 7 | | |
| git/git-write-policy | 33 | 33 | | | |
| git/parse-porcelain-v2 | 13 | 13 | | | |
| tools/destructive-forms | 306 | 306 | | | |
| tools/fs-constants | 20 | 14 | 6 | | |
| tools/fs-write-policy | 27 | 27 | | | |
| tools/lanes | 5 | 5 | | | |
| tools/metered-ci | 43 | 43 | | | |
| tools/policy | 209 | 207 | 2 | | |
| tools/protected-paths | 151 | 151 | | | |
| tools/shared-tree | 43 | 43 | | | |
| tools/supervisor-boundary | 57 | 57 | | | |
| tools/vcs-command | 94 | 94 | | | |
| tools/hardening | 123 | | 123 | | |
| tools/proven-read-attacks | 142 | | 142 | | |
| tools/proven-read-second-review | 147 | | 147 | | |
| tools/read-only-shell | 235 | | 235 | | |
| tools/proven-read-canary | 1 | | | 1 | |
| tools/proven-read-generated | 1 | | | 1 | |
| **tools + git** | **1,672** | **1,008** | **662** | **2** | **0** |

Runtime files, listed for their gate cases:

| Original test file | Cases | In the port |
|---|---:|---|
| runtime/policy-hardening | 237 | by hand (`hardening.rs`) |
| runtime/read-only-gate | 31 | by hand; the port asks `classify_tool_call` what the two wrappers ask |
| runtime/ask-mode-readonly | 4 | replayed |
| runtime/builtin-tools-gate | 17 | 15 replayed, 2 by hand |
| runtime/can-use-tool-dispatch | 76 | the policy calls inside are replayed; the wrappers are not ported |
| runtime/session-worktree-gate | 51 | as above |
| runtime/job-gate | 64 | `asShellCall` replayed, the two direct gate cases by hand; the rest drive the wrappers and design hooks |
| runtime/worktrees | 15 | 10 replayed; 5 (subagent registry, git lifecycle) not in scope |
| runtime/code-nav | 41 | 2 replayed; 39 (code-nav server) not in scope |

## Differential result

`difftest/diff.run.ts` gives the same generated inputs to the TypeScript and to
the port. One seed is about 1,217,800 inputs, run in eight parts
(`difftest/parts.sh`). Inputs both sides refuse (the original throws) are not
counted as differences.

| Seeds | Inputs | Unexplained differences |
|---|---:|---:|
| 1 to 4 | 4,871,010 | 1: `dirname` of a doubled slash (`$(dirname src//b)`), a port bug, fixed |
| 5, after that fix | 1,217,781 | 0 |

The only intended difference showed 673 times over the five seeds, all a glob
with an astral character (below). One part of seed 3 first reported a timeout:
its generator sets `HOME=/home/u`, which on macOS is an automounted folder
where each missed lookup costs about 15 ms (the original took 6 s on the same
command). Run again with a 60 s limit it had no difference.

Earlier runs found four other port bugs, all fixed: a subagent or Ask-mode call
whose input the original throws on got a different reason; an extra edit rule on
the backlog snapshot; `null` input to the extraction remap; `/api/api/`
overlapping in the control-route rule.

`difftest/adversarial.run.ts` (5,994 calls, up to 100,000 characters): no crash,
no call over 5 s in the port, no differing decision. 30 calls are refused by the
port alone and 4 by both (work budgets, below). The port's slowest were 4.6 s (a
100,000-character run of `"\`) and 3.4 s (a 12,500-stage pipeline); measured
again beside the original, those took the original 9.0 s and 34 s.

Panic fuzz (`tests/fuzz.rs`): 3,000,000 random calls, no panic.

The next section was run on the first port; `lanes.ts` has changed since (a
link that leaves the lane), which the differential run covers.

`rust-anything` (6.4.1) on four pure units, with a shim calling this crate:

| Unit | Recorded cases matching |
|---|---:|
| argv-guards | 6,624 / 6,624 |
| lanes | 7,486 / 7,486 |
| parse-porcelain-v2 | 1,207 / 1,207 |
| git-write-policy | 2,081 / 2,216 |

The 135 git-write-policy cases are inputs outside the `GitOp` type (not an
object, no or unknown `kind`, a fractional or non-finite count); the typed port
rejects them. `rust-anything gate` does **not** pass for any of the four: its
`size` and `spawns` checks count the whole crate as part of each unit
(`exec.rs` starts git, as the original does), and the throwaway shims were not
formatted. It was not used as the definition of done.

## The comparison with 1.4.3

Every difference in answer or in work counted is a failure; a refusal by the
port alone is listed as "stricter". On the final code:

| Seeds | Inputs | Differences | Stricter | Over the time limit |
|---|---:|---:|---:|---:|
| 41 (whole), 42 (six of eight parts) | 1,155,150 | 0 | 0 | 0 |
| 43 to 46 (small) | 422,264 | 0 | 0 | 0 |

The tables above, from seeds 1 to 5 and the adversarial run, are of the 1.4.2
port. `tests/originals.rs` still replays the 1.4.2 recordings. The calls of the
1.4.3 tests (tools, git and the gate's runtime tests) were asked of both once;
one port bug came out of it (`command -p` over 1,000 times).

## The large runs, on the Rust engine branch

With `rust/main` of 2026-12-28 merged in, eight parts a seed, `SCALE=0.25`,
`POLICY_LIMIT_MS=600000`:

| Seeds | Inputs | Differences | Stricter | Over the time limit |
|---|---:|---:|---:|---:|
| 42 | 670,014 | 0 | 0 | 0 |
| 43 to 46 | 2,680,168 | 0 | 0 | 0 |

With a 60 s limit, one part of seed 42 reported 5,587 differences: one call of
the original passed the limit and was killed, which left its work budget open
(see `diff.run.ts`). The time goes into the `\s+.*` tails of `policy.ts` on a
long run of blanks, quadratic in the original and linear in the port.

The canary, in one piece with the port's answers: 15,824 decisions, 9,439 of
them auto, 11,146 runs, no difference from the original, test passed. Run it
unsplit: with `MARVIN_CANARY_PART` the check that every option got past its
tool is asked of one quarter and fails for four options.

## Remaining differences

Where the decisions differ, the port refuses and the original answers; never the
other way round.

- **Limits of the port's own**, against running out of memory, past what a
  command within the work budget is known to reach: 200,000 commands, 100,000
  spread arguments, 256 MB of directory names, 512 MB of path text.
- **Lone surrogates** cannot be parsed from JSON. Text cut through a surrogate
  pair gets U+FFFD.
- **Typed git operations**, as above. Ahead/behind counts saturate at `i64`.
- The implementer's rewritten input, when the tool input is not an object, keeps
  only `command` (same decision).
- `run_git` error text for an argument containing NUL; `PATH` lookup when the
  environment is replaced.

## Not ported

`makeAutoModeLogger`, `makeGatedCanUseTool` and the confirm helpers, the
subagent registry, the live posture gate, the design hooks and the worktree
lifecycle. `RunGitOptions.literalPathspecs`: `marvin-files` sets
`GIT_LITERAL_PATHSPECS` through `env`.
