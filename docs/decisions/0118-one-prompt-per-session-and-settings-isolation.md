# ADR-0118 — One prompt per session, isolated settings, and no call past the gate

**Status:** Accepted · **Date:** 2026-09-21

## Context

The system prompt is the front part of every request. While it stays the same, the provider reads it from its cache. When it changes between two turns, the cache is lost, and what the first prompt said about the project is gone as well. So what changes from turn to turn has to travel in another place.

The `claude` program also brings settings of its own: files of the user, files of the project, plugins, a memory. Loaded without a choice they give MARVIN instructions, tools and hooks that nobody selected for it. Worse, a rule there that allows a tool lets a call run without asking MARVIN. Everything that the gate protects would then not hold for that call.

## Decision

### One prompt

1. **Every turn of a session gets the same system prompt:** the character, the project context, the active skills and the accepted practice rules. It is built from the project folder, also for a tab in a worktree. The `claude` program records it at the first request and uses that text until the next compaction.
2. **What changes goes at the end of the user's message** as a `<system-reminder>`: the result of the graph search ([ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md)), the mode, the session's tree, the plan, the named skills and notices.
3. **The mode is stated in every turn,** also when it is Agent. Otherwise an older reminder "Plan" would still be the last word.
4. **Two of these reminders are not repeated when nothing changed:** the one about the tree and the one about the seeded plan. They are sent again when their text changed, when the `claude` session is another one, after a compaction, and after 30 minutes. A reminder counts as sent only when the turn has started.
5. **The base prompt stays below 8,000 tokens.** A rule that every turn needs is one plain sentence in it. A procedure for some occasions is a skill of MARVIN's own. A rule that must hold whatever the model does is a gate.
6. **MARVIN's own skills come with the app** as a plugin named `marvin`, written into its data folder, so they always fit the running version. Links in that folder are not followed. The five adopted skills are part of it, unless the user or the project has a copy ([ADR-0104](./0104-ship-review-gate.md)).

### Isolated settings

7. **Of the settings of Claude Code only the user's are loaded** (`user`), because the user's own skills come with them. The settings and the skills of a project's `.claude/` folder are not.
8. **Nothing of the Claude account is loaded.** Skills and plugins that the account syncs (`syncClaudeAiSkills`, `syncClaudeAiPlugins`) and its connectors (`disableClaudeAiConnectors`) are off for every role. There is no switch. The plugin of Claude Code that reads `AGENTS.md` is told to leave it alone, because MARVIN puts that file into the project context itself ([ADR-0119](./0119-instruction-files-claude-md-agents-md-imports-nested.md)).
9. **No other Claude session on the machine can write into a turn.** `crossSessionInbound` is `refuse` for every role that starts `claude`: tabs, the supervisor and the helpers. The tool that lists other sessions is not offered and is refused. `SendMessage` reaches only the subagents that this turn started, by id or by the name they were started with; any other recipient is refused in every mode.
10. **Every plugin that the user switched on in Claude Code is off in MARVIN.** A plugin reaches a turn only through [ADR-0053](./0053-plugins-as-local-plugin-loader.md).
11. **The automatic memory of Claude Code is off.** MARVIN has its own ([ADR-0042](./0042-memory-as-durable-facts.md)).
12. **The helpers load no settings at all:** the supervisor, its audit, the session auditor, the drafter of practice rules and the skill search. Their automatic memory is off too. One call loads the user's settings: the draft of a commit message. It has no tools, and its hooks are off.
13. **MARVIN's own values win.** The variables that hold these rules are set after the project's variables, so a project cannot change them.
14. **A project can hide skills.** With `"allowlist": true` in `.marvin/skills.json` the model does not see the user's skills that the project did not choose. The user can still type them. Never hidden are skills that a gate can ask for: `pr-review` and `security-audit`, the ones the brief names, and all that the project lists under `first`, `after_last_edit`, `optional`, `close` or `profiles` ([ADR-0138](./0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)). When the list cannot be built, nothing is hidden.

### No call past the gate

15. **Every tool call of a tab's turn is asked for.** A hook before each call answers `ask`, so the `claude` program has to ask the gate ([ADR-0004](./0004-structural-confirm-gate.md)). It does so also when a rule in the user's settings or the `allowed-tools` of a skill allows the call, for the program's own reads, and for calls of subagents. The hook decides nothing itself. The one gate does.
16. **No hook of MARVIN answers `allow`.** A hook that corrects a call returns only the changed input, and the gate judges that input. This is used for two things: `git grep` gets `-I`, and a skill of the project gets its full name.
17. **A check that fails refuses.** The `claude` program is told to stop a call whose hook before the call fails or gives no answer in time (`onFailure: "block"`). It lets the call run otherwise. A program that does not confirm this gets no prompt. When the check for MARVIN's own control routes or the design rules fail with an error, the call is refused with a message that says so. The same holds for the gate itself. Only a check at a commit that gets no answer from git lets the commit pass and records it ([ADR-0104](./0104-ship-review-gate.md), rule 10).
18. **A call that ran without the gate stops the turn.** After each call the engine checks that the gate had passed it. When it had not, `gate.bypassed` is recorded and the turn ends as a fault.
19. **Skill texts cannot run commands.** A command inside the text of a skill or slash command, which would run while the text loads, is switched off (`disableSkillShellExecution`). This is set after everything that a role or project could set. A skill that needs a command tells MARVIN to run it, and the gate sees it.

### Measured

20. **The fixed load is measured in every turn** and recorded as `runagent.context_baseline`. When it is more than half of the window, the app shows a quiet row.

## Consequences

- The cache holds from turn to turn, and the project context is present in every turn.
- Another character takes effect after the next compaction or in a new tab. A change of the mode takes effect at once.
- A change to memory, backlog or decisions reaches the system prompt at the next compaction. The model has the result of its own call before that.
- The user's `~/.claude/settings.json` is loaded: also its instructions, permissions and hooks. They are the user's own. A refusal there still holds.
- **A `PermissionRequest` hook in the user's settings switches off all hooks of those settings** for the turns of a tab. Such a hook would answer in place of MARVIN's card. The `claude` program lets MARVIN switch off all of the user's hooks, not one kind. A row in the chat says so at the first turn, and at most every 30 minutes. In such a turn the engine also checks every tool result in the stream against the gate, so that a program which leaves out MARVIN's hooks as well is stopped at its first call. An answer of such a hook is never recorded as consent. The program still calls MARVIN's own hooks and its permission callback in such a turn: `live_marvins_hooks_run_while_the_users_are_off` in `rust/runner/tests/ungated.rs` shows it with the installed program and a real login.
- **Limit:** MARVIN does not look for such a hook in the header of the user's own skills or in settings that an administrator manages. A call that one of them lets through is seen after it ran, and the turn stops (rule 18).
- A later turn cannot write to a subagent of an earlier turn. The engine knows only the subagents of the turn that runs.
- Each tool call costs one more question between the program and the engine, a few milliseconds.
- Rule 14 reaches only skills in the user's folder, not those of plugins or of Claude Code itself.

## Where it is enforced

- `rust/context/src/prompt.rs`: `append_system_prompt`. `rust/runner/src/prompt.rs`: the reminders. `rust/notes/src/reminder_dedupe.rs`, with `rust/notes/tests/reminder_dedupe.rs`.
- `rust/context/src/texts.rs` and `rust/context/src/personality.rs`: the base prompt. `rust/context/tests/personality.rs`: `every_mode_has_every_section_within_budget`, `rules_that_left_the_prompt_live_in_a_skill`, `pointers_resolve_and_every_skill_is_pointed_at`.
- `rust/context/src/core_skills.rs`, `rust/context/src/plugin_dir.rs`: MARVIN's own skills; `rust/context/tests/plugins.rs`.
- `rust/runner/src/options.rs`: `options`, `settings`, `turn_env`. Tests in `rust/runner/tests/originals.rs`: `the_option_pins`, `the_environment_pins`, `the_compaction_window_and_the_flag_layer`.
- `rust/claude-cli/src/lib.rs`: `isolation`, rules 8 and 9 for every role, with its tests. `rust/turns/src/subagents.rs`: `recipient`; `rust/runner/src/gate.rs`: `SendMessage`. Test in `rust/runner/tests/gate.rs`: `a_message_goes_to_the_turns_own_subagents_only`.
- `rust/supervisor/src/dispatch.rs` and `rust/practice/loop/src/model.rs`: the helpers without settings; `rust/practice/loop/tests/audit.rs`.
- `rust/settings/src/skills.rs`: `keep_set`, `overrides_for`.
- `rust/runner/src/hooks.rs`: `ask`, `fail_closed`, `passed`. Tests in `rust/runner/tests/ungated.rs`: `a_failing_hook_refuses`, `a_call_that_ran_without_the_gate_stops_the_turn`; `a_gate_that_faults_refuses` in `rust/runner/tests/gate.rs`; `no_hook_answers_allow` in `rust/hooks/tests/gates.rs`.
- `rust/settings/src/plugin_loader.rs`: `answers_permissions`. Test in `rust/runner/tests/ungated.rs`: `a_hook_of_the_user_never_answers_for_the_card`, `a_program_that_calls_no_hook_at_all_is_stopped`.
- `rust/runner/src/baseline.rs`, and `ContextBaselineNotice` in `macos/MARVINLogic/ContextUsage.swift`.

## Alternatives not taken

- Load no settings at all: the user's own skills would be gone.
- Decide in the hook before the call: a second copy of the gate that would drift from the first.
- The program's own list of allowed skills: it adds more to the prompt in tool descriptions than it saves.
- Many MUST rules in the prompt: current models apply them too often, and the important ones are gates.
