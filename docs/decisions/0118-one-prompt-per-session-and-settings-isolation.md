# ADR-0118 — One system prompt per session, deltas ride the turn, and settings isolation that is real

- **Status:** Accepted — implemented 2026-09-21 (all four milestones of the context-budget plan; shipped in v0.1.115)
- **Date:** 2026-09-21
- **Related:** [ADR-0073](./0073-agent-sdk-0-3-upgrade.md) (SDK pins; its 0.3.278 addendum introduced the transitional `snapshot: false` pin this ADR removes), [ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md) (context budget), [ADR-0036](./0036-ask-agent-plan-modes.md) (modes), [ADR-0108](./0108-per-session-posture.md) (per-session posture), [ADR-0053](./0053-plugins-as-local-plugin-loader.md) / [ADR-0054](./0054-plugin-agents-read-only-hooks-stay-stripped.md) (plugins), [ADR-0042](./0042-memory-as-durable-facts.md) (MARVIN's memory)

## Context

The user, after a fresh tab died: *"a new session with 'Shared' workspace should
be a fresh one completely."* It was fresh — one user turn, a new SDK session —
and it still thrashed: session `bf45b11e` on a large real project sent **142,596
tokens** on its first request, auto-compacted six times in eleven minutes, and
ended on the SDK's "Autocompact is thrashing". Compaction frees messages; the
fixed load is everything else.

Measuring it (`sidecar/scripts/context-baseline.ts`, the SDK's own
`getContextUsage`) found three problems that had nothing to do with size alone.

**1. The system prompt changed between turn 1 and turn 2.** Turn 1's append
carried the full project context; later turns a short "ongoing" block; and
`modeGuidance(mode)` was concatenated into it. A two-turn probe showed what a
resumed turn does with a different append: it *replaces* turn 1's. So from turn
2 on, the model had no ADR titles, memory, backlog or project `CLAUDE.md` from
MARVIN at all, and every turn-1 → turn-2 switch broke the prompt cache. On
Claude Fable 5.1, a changed system prompt also invalidates earlier thinking
blocks (400 or dropped blocks for accounts created on or after 2026-08-31).
Anthropic's guidance for that model: keep the prefix stable, send per-turn
reminders in the turn.

**2. "Isolation mode" was never on.** CLAUDE.md, ADR-0053 and `plugin-loader.ts`
all said MARVIN runs "without `settingSources`" and therefore loads no Claude
Code settings. The SDK's documented default is the opposite: *omitted, all
sources load; only `[]` isolates*. Every MARVIN turn on that project
carried the project `CLAUDE.md` (4,569 tokens, which `buildProjectContext`
already injects), Claude Code's own per-project auto memory `MEMORY.md` (5,256),
121 skills, and — against ADR-0054's "hooks are never loaded" — the user's
Claude Code plugins: 10 plugin agents observed, three plugins that ship hooks.

**3. The window.** On SDK 0.3.278, `claude-fable-5-1` runs with a 1,000,000
token window (compaction at 967K). The thrashing session ran on 0.3.251 with
200K. The upgrade alone would have prevented this incident; it does not make a
71 %-of-200K baseline right.

## Decision

1. **One append per session.** `buildTurnSystemPrompt` always builds the full
   context (it no longer takes `firstMessage`), so turn N's append equals turn
   1's while the underlying files are unchanged. `turnSystemPrompt` sets
   `snapshot: true`: the SDK records the prompt on the first request and
   replays it until compaction, which is also when a changed memory or backlog
   reaches it. This removes ADR-0073's transitional pin 3.
2. **Deltas ride the turn.** `turnReminders` builds the `<system-reminder>`
   suffix: orientation, **mode**, session tree, active plan. The mode is stated
   on every turn, Agent included, because an Agent turn after a Plan turn would
   otherwise see only the stale `Mode: PLAN` reminder in history.
3. **Settings isolation.** `settingSources: ["user"]` — `user` alone keeps
   `~/.claude/skills/` loading under bare names, which `personality.ts` and the
   ship-review gate depend on; `[]` would drop them. The flag layer turns every
   plugin the user enabled in Claude Code off (`userPluginsOff`); MARVIN's own
   per-project plugins arrive as staged local copies and were verified to
   survive the override. `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` stops Claude
   Code's per-project memory — `user` does not control it. The three one-shot
   side queries (session auditor, practice-rule drafter, skill discoverer) had
   the same gap and need no skills at all: they get `settingSources: []` and
   auto memory off.
4. **Measure every turn.** After `system/init`, one `getContextUsage` call
   emits `runagent.context_baseline` telemetry and a `marvin.context.baseline`
   system event (the app renders no system rows).

## Consequences

- The same project, fresh tab, same posture: **151,927 → 139,761 tokens**.
  Gone: the duplicate project `CLAUDE.md`, its 5.7K `instructions` attachment,
  Claude Code's auto memory, the user's Claude Code plugin agents. What
  remains is Milestones 2–4's work: ~59K of MARVIN append (29.5K base prompt,
  28K project context), 119 listed skills (the project enables 9 plugins through the
  Plugins pane — the user's choice), ~10K of MCP schemas.
- A personality switch mid-session now takes effect at the next compaction or
  in a new tab: personality is part of the recorded prompt. Mode switches take
  effect immediately (verified live: PLAN → AGENT on a resumed turn, project
  codeword still visible).
- Memory, backlog and ADR changes made during a session reach the recorded
  prompt at the next compaction, not the next turn. The tool results that
  made them are already in the conversation.
- The user's `~/.claude/settings.json` still loads (skills need it): its
  `CLAUDE.md` (103 tokens), permissions and any hooks the user writes there.
  Those are the user's own; the risk was the plugins and the project's files.
  A project's `.claude/settings.json` and `.claude/skills/` no longer load —
  MARVIN's project skills live in `.marvin/skills/` (ADR-0024).
- Probed on the way: project `permissions.allow` rules did not skip
  `canUseTool` in that probe. This was true for **project** rules in an
  untrusted folder only and was wrongly read as holding for every allow rule.
  The user's own rules do skip it: see the addendum of 2026-12-27.
- The SDK's `skills` allowlist was measured and **not** adopted: listing 5 of
  51 skills cut the listing by 1.8K but loaded 6.6K more tool schemas.

## Milestone 3 — the base prompt, 29.4K → ~4.4K tokens (2026-09-21)

The user approved the section-by-section disposition before any cut. The old
prompt was 61 sections, 91 MUST, 43 MUST NOT and 54 ADR citations: enumerated
triggers written against May-2026 audits of earlier models, a shape Anthropic's
current guidance says now over-fires, and whose load-bearing parts are enforced
by gates anyway.

- **Kept, as short plain rules:** four ground-truth rules; an eight-step
  workflow outline (understand → discover → impact → decide → plan → implement
  → verify → ship); scope-boundary gating and the handoff; questions; the plan
  and task-list formats the app parses, verbatim; honesty (negative claims,
  follow-through, the auditor); writing code; subagents; memory, backlog and
  vault; one line per skill. Phase labels (`**[Phase N · …]**`) are gone —
  nothing parsed them.
- **Moved to on-demand skills** shipped with MARVIN (`core-skills.ts`, a local
  plugin named `marvin` written under the data dir every turn, so it always
  matches the running version): `marvin:adr`, `marvin:graph-tools`,
  `marvin:browser`, `marvin:skill-audit`, `marvin:workflow-audit`,
  `marvin:greenfield`. The workflow-health and skill-audit blocks now point at
  them; three gate deny messages stopped quoting sections that no longer exist.
- **Left to the tool descriptions** that already enforce them: memory and
  backlog content rules.
- **`personality-surfaces.test.ts` reshaped:** parsed formats present
  verbatim, every moved rule has a home, every `marvin:` pointer resolves and
  every core skill is pointed at, an 8K-token budget, persona byte-identical.

**Checked against the old prompt on a disposable clone of that project**
(`claude-sonnet-5`, the project's own posture), three tasks:

| Task | Old prompt | New prompt |
|---|---|---|
| "How does a state machine enforce transitions?" (Ask) | `graph_query` first · 26 s · $0.53 | `graph_query` first 3/3 · ~22 s · ~$0.22 |
| "Plan a `notes` field from DB to UI" (Plan) | plan ✓ · no advisor · 140 s · $0.71 | plan ✓ · advisor consulted (a schema change — both prompts require it; only the new one did it) · 422 s · $2.33 |
| "a named test file fails — fix it" (Agent, planted bug) | `systematic-debugging` ✓ · fixed ✓ · scope-met ✓ · 40 s · $0.54 | `systematic-debugging` 2/2 ✓ · fixed ✓ · scope-met ✓ · ~34 s · ~$0.28 |

The first draft slipped exactly where the May audits predicted: it skipped
`systematic-debugging` and answered the Ask task with `graph_search` + reads.
Both were fixed by stating the *moment* directly ("a failing test … →
`systematic-debugging`, before you look for the cause"; "your first call is
`graph_query({question})`") — not by restoring MUST blocks — and re-verified.
Samples are small (1–3 runs per cell); the practice loop measures the real
distribution from here on.

## Scope of Done

- [x] `buildTurnSystemPrompt` builds the full context every turn; both callers updated
- [x] `turnSystemPrompt` records the prompt (`snapshot: true`); `turnReminders`
      carries the mode on every turn; tests
- [x] `settingSources: ["user"]`, `userPluginsOff()` in the flag layer, auto
      memory off; tests for the override
- [x] Side queries (auditor, practice draft, skill discoverer) fully isolated
- [x] Per-turn baseline telemetry + `sidecar/scripts/context-baseline.ts`
- [x] Live: two-turn probe (mode switch + project context on resume);
      baseline 151,927 → 139,761 on that project
- [x] Milestone 2 — indexes as a recent slice (Golden Rule 5 amended with the
      user's approval): 20 most recently changed ADR titles of N, memory tail
      2.5K, backlog tail 1K, each naming its fetch tool; project docs whole.
      Fresh tab on that project: 139,761 → 111,245 tokens
- [x] Milestone 3 — base prompt 29.4K → 4.3–5.0K tokens by persona; six
      `marvin:*` skills; old-vs-new check on three tasks; fresh tab 72,284
- [x] Milestone 4 — `marvin-memory`/`-backlog`/`-obsidian` deferred behind
      ToolSearch (`-graph` and `-control` stay loaded for the graphify-first
      and checkback guards); live `ToolSearch → recall`; fresh tab 111,245 →
      107,901. The app shows one quiet row when a turn's fixed load is above
      half the window (`ContextBaselineNotice`, 8 Swift assertions)

## Addendum — context cuts, measured on 108 tab sessions (2026-12-26)

The owner's goal: "optimise MARVIN for the work he does". A read-only audit of 108
tab sessions on a large real project (3.5 days, a private audit report)
found the start at 83.3K tokens and that most of what rode along was either
repeated or never followed. Question it, delete it, simplify it; nothing here
touches a gate, the honesty or scope rules, or a safety line of the prompt.

| # | Change | Why (measured) |
|---|---|---|
| 1 | The memory block is the fact count, `recall`, and the five newest facts by file date (about 300 tokens); an index under 400 tokens still loads whole | The "recent tail" of the alphabetical index was facts s..z cut mid-line: ~4K tokens, 4.8 % of every start |
| 2 | "Active skills" lists names only; "the other installed skills are NOT relevant" is gone | The SDK's own skill list already carries every description (6.6K tokens twice); the sentence contradicted the list that advertises them |
| 3 | The blast-radius, pre-ship and graph-memory advisories are deleted; the drift advisory fires once before its deny (was three) and no longer says "ignore this and carry on" | Followed 0 of 30, 1 of 73, 1 of 63, and 15 % of 1,658; the deny is followed 90 %, so it stays; the sentence contradicted it |
| 4 | The worktree note and the plan-spine reminder go out when their text changed, after a compaction, in a new SDK session, or after 30 idle minutes (`reminder-dedupe.ts`) | 12 and 8 copies a session with 2 and 3 distinct texts; every failure mode re-sends |
| 5 | `git grep` without `-I` gets it from the PreToolUse hook through `updatedInput` | 2,293 of 2,381 calls lacked it though three places ask; a refusal would cost a whole round trip |
| 6 | Twelve `marvin-graph` and seven `marvin-control` tools are deferred behind ToolSearch (ADR-0073 addendum) | 0 to 6 calls in 108 sessions, ~6.5K tokens per start |
| 7 | `"allowlist": true` in `.marvin/skills.json` hides the project's unchosen user skills from the model's listing (`user-invocable-only`); off by default | 131 skills listed, 24 for AWS and 12 for Stripe on a project that uses neither |

**Why item 7 does not use the SDK's `skills` option (0.3.354).** It works (a list
of 13 hides 73 skills, 9,965 → 1,527 listing tokens) but the SDK turns it into
`allowedTools` rules and the tool block grows by **6.5K tokens whatever the list**
(13 names and 55 names: both +6.5K; the tool list in `system/init` is identical),
so the net saving was 1.9K. `settings.skillOverrides` has no such cost: 36,763 →
33,497 on a scratch project, −3.3K, with the same tool block. It reaches the
installed user skills only; skills that plugins and Claude Code bundle are not
keyed. The keep-set always contains the brief's skills and the project's `first`,
`after_last_edit`, `optional`, `close` and `profiles` names (ADR-0138) and the two
ship-review skills (ADR-0104), so no gate can demand a skill the model cannot
see. Switch it on for one project by adding `"allowlist": true` to that project's
`.marvin/skills.json`; remove the key to switch it off. A hidden skill is still
typable by the user as `/name`.

**Measured** with `context-baseline.ts` on a scratch project (120 memory facts,
`claude-opus-5-6`, scratch `MARVIN_DATA_DIR`): fixed load before 46,559 tokens,
after 36,763 (−9.8K, −21 %); with the allowlist on, 33,497. The start of a real
tab on the large project is larger (instruction files, 131 skills) and the memory, skills
and tool cuts are the same size there.

## Addendum — 2026-12-27: allow rules took calls past the gate

**Found.** With `settingSources: ["user"]`, a tool call that the program could
answer by itself never reached `canUseTool`: a call covered by an allow rule in
the user's `~/.claude/settings.json` (or granted by a skill's `allowed-tools`),
and the program's own built-in reads (`ls`, `grep`, `head`, `find`, Read).
Everything that lives in the gate was skipped for such a call: the hard denies,
the subagent read-only invariant, Ask / Plan read-only, worktree containment,
the `.marvin` write denies, the metered-CI confirm, the gated-mode card and the
supervisor's stricter gate. In real turns on program 2.1.354, before the fix, a
`general-purpose` subagent wrote a file with `node`, a background Bash call
(ADR-0032 hard deny) ran, and a gated tab got no card.

**Decision.** A third PreToolUse hook on a tab turn answers
`permissionDecision: "ask"` to every call (`gate-ask-hook.ts`). The program then
has to send `can_use_tool`, and the one gate decides. No classification is
copied into the hook: the gate is a ladder of posture, tree and consent checks,
and a second copy would drift. Auto-class calls are allowed with no card.

**Measured with the real program** (invented allow rules in the flag layer,
then MARVIN's own `runAgent` with the user setting source):

| Question | Result |
|---|---|
| `ask` against an allow rule (Bash, Write, Edit-class, an MCP tool) | `ask` wins; `canUseTool` is asked |
| Subagent, foreground, and one whose definition says `bypassPermissions` | asked, with its `agentID` |
| A settings `deny` rule, against `ask` | the deny still wins |
| Another hook's `allow` + `updatedInput`, merged with `ask` | the gate receives the rewritten input |
| `disableAllHooks: true` in settings | SDK hooks still run |
| Host connection closed while a subagent runs | the program refuses the call (fails closed) |
| `defaultMode` bypass / acceptEdits, `additionalDirectories` | `permissionMode: "default"` on the command line already wins; writes are asked |
| Cost | one more control round trip per call: 1–13 ms |

**Consequence.** Calls the gate does not class as auto now reach it even when
the program used to run them silently. The visible case is a shell read outside
the gate's auto list (`ls -la`, `grep`, `head`, `find`, `rg`, `sed -n`, `wc`):
a gated tab shows a card for it, and Ask / Plan turns and subagents are refused
it (Read / Grep / Glob stay allowed). Auto and full tabs see no change for these.
Widening the gate's auto list is a separate decision.

**Other starters.** Supervisor, supervisor audit, session auditor, practice
drafter and skill discoverer pass `settingSources: []`, so no user rule reaches
them. The advisor and other subagents run inside the tab turn and are covered.

**Inline shell in skill text, closed.** A skill or command body with an inline
shell command (`!` followed by a backtick command) ran while the text loaded,
with no hook and no gate, and needed no user rule when the skill granted itself
`allowed-tools`. A real `runAgent` turn did this with a skill in the project's
`.marvin/skills/`, so a cloned repository could run shell that way. Tab turns
now set `disableSkillShellExecution: true` in the flag settings. A skill that
needs a command's output tells the model to run it, and it goes through the
gate like any other call.

**Not closed by this.** A `PermissionRequest` hook in the user's settings runs
beside `canUseTool`, so such a hook can answer in place of MARVIN's card: its
`allow` wins when it arrives first. The user's own hooks are kept by the
decision above, and no code changes this.

**Ships together with** the strict read-only rule in `packages/tools`
(branch `fix/policy-hardening`): it keeps plain shell reads (`ls -la`,
`grep -rn`, `head`, `find`) running with no card, in Ask / Plan turns and in
subagents. This addendum without that rule changes them as described under
Consequence.

## Addendum (2026-12-27) — a hook rewrites input without `allow`

Since every call gets an `ask` from the gate-ask hook, a second hook answering
`allow` with a changed input had the change dropped (recorded with the real
program, in either order), so a project skill called by its bare name was no
longer corrected. A rewrite now travels as `updatedInput` with no
`permissionDecision`, and no PreToolUse hook of MARVIN's answers `allow`. The
design checks and the skill record run on the renamed call.

## Addendum (2026-12-27) — a check that throws refuses the call

Recorded with the real program: a PreToolUse hook that throws is ignored, and an
exception out of `canUseTool` stops the call with no usable text. The control-route
hook, the supervisor's tool hook and both permission callbacks now answer an
explicit deny saying the check failed and the call was not run, logged once per
turn (`fail-closed.ts`). The design hooks stay fail-open, except for a `git commit`:
the ship-review, numbered-file, plan-spine, skills and accepted practice rules are
enforced there and nowhere else. The gate-ask hook returns a constant. MARVIN has
no `--no-verify` or git-identity rule of its own; protected stores are refused by
the gate.
