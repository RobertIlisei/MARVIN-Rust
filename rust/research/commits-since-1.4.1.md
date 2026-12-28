# The original's commits since 1.4.1, and where the engine has each

A record of the check made before the Rust engine replaced the original, at the
original's 1.4.6. `n/a` is a change with nothing to port. Paths are under `rust/`
unless they say otherwise. "Was partial" rows were finished in the first parity round.

Two notes some rows point to: the agents' tool names are compared with the prompt and
tools set aside (`bench/known.json`, `agents`); the adopted skills are found beside
`server.js`, and `build-rust-app.sh` copies them into the app's resources.

| commit | change | where in the engine |
| --- | --- | --- |
| `719ef9bb` | load `.claude/rules`, `CLAUDE.local.md` | context/src/instructions.rs:15-24, 422 (limits match); hooks/src/nested.rs |
| `17feba26` | skill profiles, commit check, no self-waiver | settings/src/profiles.rs; hooks/src/design.rs:871,917; hooks/src/turn_close.rs:254-376 |
| `5adfabc2` | gate classifies tools added by SDK 0.3.354 | policy/src/gate.rs:37-62 |
| `192bf8e1` | pin CLI defaults, fork subagent off | runner/src/options.rs:94,171; claude-cli/src/options.rs:53 |
| `91789c14` | result ends the turn only when no prompt is owed | turns/src/turn_end.rs; turns/src/background.rs:131 (late timer); turns/src/transient.rs:45,113 |
| `db5a9287` | refuse losing home or a sibling tree | policy/src/protected_paths.rs:88,369,453 |
| `4add14de` | one shared tree walk, abort, serialised watch | files/src/shared_run.rs:88-140; files/src/file_tree.rs; files/src/routes/read.rs:72-113; policy/src/fs_constants.rs:47; followups/src/watch.rs:466; app watcher Swift identical |
| `ca671768` | refused command refused in every spelling | policy/src/destructive_forms.rs:56 |
| `647d998a` | hard reset refused, safe ways named | destructive_forms.rs:438-491; policy/src/policy.rs:160 (text identical) |
| `7ef8f3c7` | slow-command note | n/a reverted at TS head |
| `70e70500` | plan line in prompt | context/src/texts.rs:50 |
| `54f7bfd4` | auto-compact window from env | runner/src/options.rs:14-31 |
| `be728c8c` | default 400K | same |
| `bced9533` | wakeup turn not refused first read | runner/src/run.rs:855; hooks/src/design.rs:563 |
| `4271a614` | memory block: count + five newest | context/src/project.rs:36-38,249-316 |
| `fcf3c5e0` | Active skills names only | settings/src/skills.rs:431 |
| `27b17eb9` | advisories deleted, drift fires once | hooks/src/design.rs:35 |
| `1e137ecc` | reminders only when changed | notes/src/reminder_dedupe.rs; runner/src/run.rs:481,549 |
| `c76b0e0a` | `-I` added to `git grep` | hooks/src/design.rs:1438-1470 |
| `a0f17c5d` | defer MCP tools | graph/src/tools.json; followups/src/control_tools.json |
| `7ab26dd4` | skillOverrides allowlist | settings/src/skills.rs:474,522 |
| `4540b803` | rewind snapshots | trees/src/rewind.rs, rewind_git.rs:25-76 (limits, secret regex match) |
| `b6345a5b` | ship adopted skills | context/src/core_skills.rs:51-200; app/src/turn/mod.rs:482 (see note 2) |
| `04ab579e` | browser recording | context/src/texts/record.mjs identical; runner/src/options.rs:89 |
| `9ca74fc3` | stage plugin once per version | settings/src/plugin_loader.rs:414-540 |
| `56fce9b4` | OS sandbox | runner/src/sandbox.rs; followups/src/sandbox.rs, jobs.rs:331 |
| `3e361587` | code-nav LSP plugin | context/src/code_nav.rs; texts/launcher.mjs identical |
| `4c06efd9` | offer LSP tool | runner/src/agents.json:10,37; context/src/texts.rs |
| `ea6cbb1f` | scripted browser check | context/src/texts.rs browser skill |
| `e1e18e3c` | sort imports | n/a style |
| `f5ccc85c` | brace group after literal brace | context/src/instructions.rs:499 |
| `4e2763fe` | lint | n/a no behaviour change |
| `fd8d529c` | stop orphan CLI | turns/src/reaper.rs; runner/src/run.rs:231; app/src/turn/mod.rs:528 |
| `13c36bb1` | every call goes to canUseTool | runner/src/hooks.rs `ask`, `of_turn` |
| `ee9efe0f` | sort imports | n/a style |
| `a8385850` | no inline shell in skill text | runner/src/options.rs settings() |
| `f619a363` | holes found while porting | policy port; policy/src/exec.rs:277; containment.rs:835,1018; policy/src/gate.rs:175,204 |
| `0a169783` | proven-read commands run without asking | policy/src/read_only_shell.rs (policy port) |
| `1a442abf` | backwards glob range | policy port |
| `0bd17db6` | empty write target | policy/src/shell_writes.rs (policy port) |
| `4cd7206f` | two-dot names | files/src/fs_sandbox.rs:106; policy/src/fs_write_policy.rs:193 |
| `118c553d` | plan tag above 1000 is text | notes/src/plans/spine.rs:32-39; practice/src/shape.rs:13,78 |
| `5f184795` | ask on unreadable target only when pointing out | policy port |
| `698eaf64` | one strict path to auto | policy/src/gate.rs:509-518 |
| `61395535` | heredoc written then run; in-place flags | policy port |
| `3e4adfdc` | gated gate records what it allows | runner/src/gate.rs:824-870, 712-745 |
| `de09ab8a` | refusals before cards, one card | runner/src/gate.rs ~540-800 |
| `f41ad519` | job command gated as Bash | runner/src/gate.rs:387-440; policy/src/gate.rs:617 |
| `56c61145` | preempting message runs once | turns/src/pending.rs:105-200; turns/src/orch.rs:148-170,850-960; app/src/turn/chat.rs:255-266,657; app/src/turn/mod.rs:567 |
| `fcaef464` | preempted wakeup re-armed once | followups/src/wakeups.rs:351,486; turns/src/orch.rs:1074; chat.rs:264 |
| `fea15035` | cancel ends process group | followups/src/jobs.rs:345,679-699 |
| `f1f313ff` | rewritten input without allow | hooks/src/design.rs:1670-1682 |
| `42164f7f` | a check that throws refuses | was partial, then ported. First found:  |
| `4082979b` | jobs ended on quit and after crash | followups/src/jobs.rs:139,702-800; followups.rs:175; app/src/turn/mod.rs:622 |
| `5e1930d8` | Monitor/PowerShell as Bash | runner/src/gate.rs:387-440; hooks/src/bash_search.rs:868 |
| `c2e7b5d8` | non-blocking `ps` | n/a JS event loop; Rust is async |
| `61a8c503` | one copy of state across module graphs | n/a JS only |
| `165e8cf0` | smaller reader table, reserved env, start-up files | trees/src/setup.rs:111-155 (lists compared, identical); containment.rs:419-470; policy.rs:396 |
| `b49eedbd` | hook folders readable; cap on target reads | policy port |
| `b7067b8c` | `--exclude` no longer excuses secrets | policy port |
| `0fae0146` | renamed heredoc file still read | policy port |
| `53467562` | protected paths resolved per decision | no cross-decision cache in Rust |
| `4d1a69f2` | renamed heredoc scripts in one pass | policy port |
| `81c2a09b` | glob matched by character | policy port |
| `013ca64c` | project under /tmp is not scratch | policy/src/containment.rs:284,297 |
| `9cf89eb0` | six graph and recovery faults | was partial, then ported. First found: five graph faults in (graph/src/mcp.rs:407, impact.rs:326, cross.rs, stale.rs:110-150, calls.rs:221; hooks/src/commit.rs:275); signal deaths |
| `9af42079` | git names read as is; first commit reviewed; 137 interrupted | was partial, then ported. First found: names and empty tree in (hooks/src/commit.rs:325-333, numbered.rs, trees/src/worktrees.rs:967-990, supervisor/src/merge_pass.rs:720); |
| `8013e503` | moved file counts under both names; SIGKILL | was partial, then ported. First found: mostly in (commit.rs:359; design.rs:918,989; merge.rs:379; friendly.rs:28); |
| `484c61fd` | every form of git commit; large reviews | hooks/src/commit_command.rs, commit.rs:109-223; design.rs:1498; guard.rs:71 |
| `d7145bfd` | non-blocking commit read, one deadline | hooks/src/commit.rs:109-190 |
| `39b73927` | bound gate time per command | policy port |
| `631c0837` | sort imports | n/a style |
| `4d49c4d2` | count substitutions before reading | policy port |
| `9eae704e` | forced worktree removal asks | runner/src/gate.rs:674; trees/src/worktrees.rs:1216-1245 |
| `01b386ee` | test only | n/a |
| `555e294f` | links out of the project | files/src/links.rs:124; context/src/*; settings/src/fingerprint.rs:31-67 |
| `1656a11b` | writing tools refused to sub-agents; linear commit read | policy/src/policy.rs:470-500; runner/src/gate.rs:28 |
| `550ce02b` | `$` in home name | policy port |
| `42eb058a` | `$` in home folder name | policy port |
| `1cfb158f` | follow variables; other MARVIN side doors | policy/src/supervisor_boundary.rs (policy port) |
| `bdeefb55` | first snapshot beside the turn | trees/src/rewind.rs:214,606,713; turns/src/trees.rs:120-160 |
| `7332b5fd` | any user hook holds the turn | trees/src/rewind.rs:223 |
| `4bcbf2d0` | long blank run performance | n/a Rust regex is linear |
| `82ee86a0` | Grep/Glob by name for scouts | runner/src/agents.json; runner/src/options.rs:126-150 (see note 1) |
| `3dd56958` | watch route git cost bounded | followups/src/watch.rs:68, 410, ~467 |
| `f5f95755` | transcripts read in chunks | sessions/src/transcript.rs:107, 175, 252 |
| `9b16b28b` | watch memos capped 512, pruned | followups/src/memo.rs:11, 89 |
| `6464a5c8` | shared git limiter (3, later 2) | was partial, then ported. First found: trees/src/git.rs:16, MAX_GIT=4 |
| `667ccc82` | backlog cap 1000 | notes/src/backlog/mod.rs:37, 875 |
| `4d2a78d8` | oversize graphs via terse CLI | graph/src/terse.rs; read.rs:15, 43, 94; calls.rs:68; hints in mcp.rs |
| `87eaed2b` | graph_lookup, graph_query seed | graph/src/graphify.rs:238-260; mcp.rs:243, 714, 759 |
| `dd14614b` | change impact reads names only | graph/src/impact.rs:209-370 |
| `6e61cfba` | oversize impact via slice | graph/src/slicer.py (byte-equal to TS), slice.rs:17 |
| `ff5f018a` | slicer bounded | graph/src/slice.rs:17-100 |
| `0aeb12fa` | nearest base branch | graph/src/impact.rs:258-320 |
| `9056a4eb` | lookup gate 0.9.127; empty discard closes tab | graph/src/graphify.rs:23; mcp.rs:739-800; sessions/src/close.rs:91 |
| `b4b0bf9d` | refused update retried; graph_cycles | graph/src/stale.rs; graphify.rs:290-375; mcp.rs:361, ~795 |
| `186dba60` | JS heap watch | n/a JS heap; context/src/memory.rs writes a fixed "ok" state (documented in MAP) |
| `65adb140` | non-blocking worktree creation, locks | trees/src/worktrees.rs:33, 472, 692, 1386; merge.rs:366; turns/src/orch.rs:353 |
| `ed47ece5` | ask git only on change; 2 slots | was partial, then ported. First found: All in (trees/src/git.rs:228, policy/src/read_git.rs, watch.rs) except 4 slots, not 2 |
| `b15d464e` | more secret shapes hidden | sessions/src/secrets.rs (list and order match TS head) |
| `7596c331` | supervisor facts, duplicate send, cold note | supervisor/src/facts.rs; policy.rs:700; send.rs:197-221; verbs/trees.rs:324-345; wake.rs:205-321; prompts/ultron.txt |
| `b28dd162` | extractor v10 | practice/loop/src/extract.rs:364, 447-575, 729, 852-860, 891, 1214-1243; texts.json:305 |
| `4ccbd9ea` | "Stopped." is transient | practice/loop/src/extract.rs:119 |
| `309c5300` | graph search ranking | graph/src/read.rs:368-400; runner/src/orient.rs:65 |
| `0cd68479` | long cut-off turn reads interrupted | sessions/src/recovery.rs:96-125, 236 |
| `b15218f1` | pre-orientation off the loop, 5 s | graph/src/lib.rs:63, 167; runner/src/run.rs:743 |
| `82d8d189` | read transcripts from end | sessions/src/transcript.rs:127, ~428; listing.rs:194-260; followups/src/watch.rs:713 |
| `7573ce22` | types only | n/a no behaviour |
| `5fa4d90d` | rewind route and wiring | app/src/turn/mod.rs:111; trees/src/routes.rs:355; app/src/sessions.rs:199; app/src/routes.rs:543; turns/src/orch.rs:395-420 |
| `49b9abe4` | clone worktree from main checkout | trees/src/clone.rs; worktrees.rs:620-690 |
| `aeb4759d` | ten-port block per tab | was partial, then ported. First found: Inherited MARVIN_PORT_* not removed outside a worktree |
| `d2035ed4` | snapshot waits at most 3 s | trees/src/rewind.rs:30, 562, 742; rewind_git.rs:73, 158, 313; turns/src/trees.rs:138 |
| `f7637c65` | neutral sample names | practice/loop/texts.json:309 |
| `3936a556` | name calls with unknown outcome | sessions/src/recovery.rs:343-560; turns/src/orch.rs:409 |
| `6f895110` | tab env beats inherited | runner/src/options.rs:76-95 |
| `229b2e70` | refuse file-running env names | policy/src/reserved_env.rs |
| `a52bbc17` | wider reserved names | policy/src/reserved_env.rs (matches TS head, incl. GIT_AUTHOR_/COMMITTER_ exception) |
| `8ca8bde2` | lookup description says 0.9.127+ | graph/src/tools.json |
| `8020b875` | unused archiving removed | n/a dead code |
| `a4837957` | install hint names mcp extra | graph/src/refresh.rs:346; graphify.rs:16 |
| `bd590b8d` | picked paths are literal | files/src/routes/git.rs:60, 270-354, 1052; write.rs:522; graph/src/cross.rs:554; hooks/src/numbered.rs:184; trees merge.rs:190, 310 |
| `951f11cc` | branch held elsewhere, 409 | files/src/routes/git.rs:~1250 |
| `ed637bc0` | extractPathRefs linear | notes/src/backlog/similarity.rs:75 (Rust regex is linear) |
| `888cc08b` | closed listing terminates | notes/src/backlog/mod.rs:776-785 |
| `1cbb3aef` | memory locks, atomic | notes/src/tools/memory.rs:102-150, 264 |
| `0ef322ec` | backlog locks and re-check | notes/src/backlog/mod.rs:505-520, 701, 815, 1279, 1363; index.rs:271-390; app/src/notes.rs:531 |
| `2f4eb722` | lock by file name | notes/src/backlog/mod.rs relink ~548, note_claim_branch 1237 |
| `cdadbf6c` | ids checked, cost lock, atomic cache | base/src/paths.rs:20-55; sessions/src/cost.rs:294; listing.rs:184; meta.rs:46, 298 (long-id case: next row) |
| `3a5cdbf9` | long project id accepted everywhere | was partial, then ported. First found: Several stores still cap it at 128 |
| `a6ad0f17` | env may not choose toolchain | policy/src/reserved_env.rs; context/src/code_nav.rs:297 |
| `0a8f2a7b` | import sort | n/a style |
| `1759f3cb` | reserve program-choosing only; tell tab | trees/src/setup.rs:48, 362, 628; turns/src/orch.rs:104 |
| `383a4bc3` | setup stays in tree, size caps | trees/src/setup.rs:86, 296, 606, 659, 810; clone.rs:152; rewind_git.rs:455 |
| `bc5f6bde` | reject keeps bytes, never deletes on a guess | trees/src/checkpoints.rs baseline/rejectable/restore/with_hunk |
| `c0661c58` | never delete worktrees on a guess | trees/src/worktrees.rs:776, 1187, 1389-1430; lifecycle.rs:505-750 |
| `f67e7a0d` | listing keeps a pending write | trees/src/checkpoints.rs:111, 264-280, 540; turns/src/orch.rs:647; trees.rs:171 |
| `da092335` | tool-list CLI call limited | practice/loop/src/commit.rs:94-143 |
| `f2699145` | draft/auditor name real tools | practice/loop/src/audit.rs:28, 587; draft.rs:172; audit_supervisor.rs:491 |
| `dfefeb13` | audit report only plain file | was partial, then ported. First found: audit.rs:551 is looser |
| `6e0f9445` | ledger written where read | practice/loop/src/lib.rs:139-154 |
| `85f6ceb0` | run does not undo user acts | practice/loop/src/run.rs:347-440 |
| `892d781d` | nightly claim on disk, local date | practice/loop/src/schedule.rs:20, 34 |
| `f3090bc1` | damaged store kept beside | practice/src/store.rs:14 |
| `779b55c9` | ids and repo links contained | was partial, then ported. First found: discover.rs:46 keeps the old 64 KiB cap |
| `4db63a27` | non-record line skipped | practice/loop/src/extract.rs:223 |
| `7bb38df5` | import order | n/a style |
| `ecf45d40` | bounded reads (64 B day file, 256 MiB store) | Behaviour equal for real files; Rust reads are unbounded (practice/loop/src/lib.rs:172), a Node ratchet concern |
| `4d2be52e` | auditors: read-only graph tools | practice/loop/src/audit.rs:34; graph/src/cross.rs:567 |
| `21095251` | rewind waits out first snapshot | trees/src/rewind.rs:945-960 |
| `a9031094` | removal reported only when gone | trees/src/worktrees.rs:216; lifecycle.rs:767; sessions/src/close.rs:157; followups/src/routes_tabs.rs:406 |
| `b9a1b42e` | silent git is not an answer | app/src/turn/chat.rs:303; trees/src/lifecycle.rs:165-450; supervisor/src/merge_pass.rs:724, 1038 |
| `b31af256` | unanswered detection not saved | trees/src/setup.rs:490-790 |
| `00ea6557` | unreadable queue/registry not empty | trees/src/worktrees.rs:73; lifecycle.rs:593-855 |
| `ce96e451` | first watch answer not waiting on git | followups/src/watch.rs:39, 101, 316-400, 433, 845 |
| `1ebf336f` | damaged list/queue set aside | was partial, then ported. First found: Queue check is too weak |
| `7d96b84f` | searches return no secret files | policy/src/fs_constants.rs:103-137; supervisor/src/gate.rs:58, dispatch.rs:300; practice/loop/src/model.rs:113, commit.rs:143 |
| `dd32ed8e` | slow-Bash-command note removed | no such note in Rust |
| `73157633` | GitHub `/tree/<ref>` install | rust/settings (plugin_installer, skill_installer, safety, git); compared by difftest/routes.py install and scenarios |
| `2bb2364a` | `MARVIN_USE_HOST_CREDENTIALS=0` blocks the CLI login | `settings/src/auth.rs:229-235,264,381,466`; `runner/src/run.rs:174` |
| `50132f4b` | missing `claude` no longer fails health; `binaryNote` | `app/src/health.rs:21,238-241` |
| `1f4edcda` | plugin lists follow manifest paths, contained | `settings/src/plugin_loader.rs:119-188` |
| `f7da55b7` | tests cannot reach `~/.marvin` | n/a, vitest only |
| `24542e87` | `--` before clone URL | rust/settings (plugin_installer, skill_installer, safety, git); compared by difftest/routes.py install and scenarios |
| `81ab9f64` | save can recreate a deleted file; system error code | `files/src/routes/write.rs:268-385` |
| `d6db9762` | global honeycomb.json from data dir | `settings/src/honeycomb.rs:90` |
| `bdbf4299` | `modelIsLive` false for built-in list | `settings/src/models.rs:703-713` |
| `b2981221` | 400 for path outside repo, 409 nothing to commit | `files/src/routes/git.rs:74-103,295,1015` (same texts) |
| `b2b33b22` | same for unstage/discard | `git.rs:1040-1060` (`on_paths`) |
| `92f2d74c` | registry written atomically under lock (10 s stale) | `files/src/projects.rs:32-46`; `base/src/file_lock.rs:11,52` |
| `67febc66` | `git status -z` | `files/src/routes/read.rs:461-485` |
| `b9a24a9a` | nonsense `depth=` keeps default | `read.rs:75-80` |
| `583deb3f` | drain rg stderr | stderr is null, `read.rs:304` |
| `5f9c2eb8` | string where path list expected refused | `files/src/canonicalize_op.rs:40-48` |
| `09f12ed3` | `reason` field on refused Git requests | `git.rs:82,1015` |
| `277fe70d` | import order | n/a |
| `b8c18bb6` | installer destination, delete, swap | rust/settings (plugin_installer, skill_installer, safety, git); compared by difftest/routes.py install and scenarios |
| `e00f0e3c` | installer package checks | rust/settings (plugin_installer, skill_installer, safety, git); compared by difftest/routes.py install and scenarios |
| `334f7618` | unreadable plugin registry never overwritten; atomic; GET shows `error` | registry part in: `settings/src/registry.rs` (whole file), `routes.rs:594`. Install part: installer |
| `4ec826f0` | Honeycomb per-turn env only, no git-tracked or linked project file, key only to Honeycomb | `honeycomb.rs:96-112,252,264-312,364,523`; `settings/src/git.rs:140-179`; `runner/src/run.rs:239` |
| `f5b2973c` | no writes through links, skills.json keys kept, private temp file, no key in errors, role/slash id checks | `settings/src/project_write.rs`, `skills.rs:337-355`, `auth.rs:146-175`, `models.rs:~395`, `roles.rs:111`, `slash.rs:65`, `routes.rs:365-394,434-437`. Error text is a fixed sentence rather than the redacted fetch message |
| `dafdfb57` | import order | n/a |
| `993d3156` | unused import | n/a |
| `110fbb4c` | check package before update hashes it | rust/settings (plugin_installer, skill_installer, safety, git); compared by difftest/routes.py install and scenarios |
| `9f0a4731` | discovery cost from result message | `practice/loop/src/discover.rs:227` |
| `09ea23aa` | test net against real Claude | n/a; Rust's own is `refuse_real_program_under_test` |
| `c4819264` | turn never waits for model list; 60 s failure memory; async keychain; 401/403 forgets token; auth GET retries | `models.rs:~440-470,604-665`; `app/src/settings.rs:79-95`; `routes.rs:185`; `settings/src/lib.rs:48-62` (5 s) |
| `7f22cd86` | model list persisted; `model_not_found` fails the turn | `models.rs:484-582`; `runner/src/run.rs:385-391,495,1052` (same message) |
