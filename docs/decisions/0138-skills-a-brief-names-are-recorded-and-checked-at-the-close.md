# ADR-0138 — Skills that a brief names are run before the work is called done

**Status:** Accepted · **Date:** 2026-11-24

## Context

A brief can say which skills the work needs: a design skill before the first change, a review at the end. An instruction like that is easily lost in a long turn, and the result looks the same whether the skill ran or not. The user finds out much later, or never.

The brief is a text that the engine can read. So the engine writes down which skills are named, records which ones run, and asks for the missing ones at two points: before the first change, and when MARVIN says that the scope is met. The list always comes from the brief or from the project's settings. MARVIN has no skill of its own in it.

## Decision

### The list in the brief

1. **Only the first message of a session is read**, once, before MARVIN's first tool call. A message that MARVIN itself starts (a wakeup, a queued message, a message of the supervisor) is not read. A brief without a list records nothing, and then the gates below ask only for what the project's settings require (rules 13 and 14).
2. **Two forms of the list:**
   - a line that begins with `Skills:`, also bold, as a list item or as a quote. Nothing may stand between "Skills" and the colon: `Skills (UI):` is not read;
   - a heading `Skills` followed by a list. It ends at the next heading or at the first text that is not a list item.
3. **Names stand in backticks.** A name has letters, digits, `.`, `_`, `:` and `-`, and at most 80 characters. Names are compared in lower case, without a leading `/`, and by the part after the last `:`, so `plugin:my-skill` and `my-skill` are the same. At most 20 names count. On a `Skills:` line a name without backticks counts when it is exactly the name of an installed skill. Nothing else on that line is guessed: what was not read is said once to the model, in the reminder of the first turn, and kept in the session's file as `briefUnread`. The same is done for steps written as `[1]` lines, from which no plan is made ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)).
4. **Start skills.** A skill has to run before the first change when
   - a note in parentheses directly after its name contains the word "first": `` `my-skill` (first) ``. Any other note is ignored; or
   - it is on a line `Skills first:`. A name in backticks on that line is required and a start skill. A name without backticks is a start skill only if the brief also lists it as required. Such names are separated by a comma, a semicolon or "and"; or
   - the project lists it under `first` (rule 11) and the brief names it.
5. **The record** is in the session's file as `skills`: `required`, `first`, `seededAt`, and the number of refusals.

### What counts as run

6. **Every allowed `Skill` call counts**, also one by a subagent, and also one that then fails. The engine keeps the names and the time of the last run, at most 64 per session. They survive a restart. `pr-review` and `security-audit` are the exception at a commit: there the rules of [ADR-0104](./0104-ship-review-gate.md) decide whether a review is still fresh. When the user rewinds the session ([ADR-0144](./0144-rewind-to-a-message.md)), runs after that point do not count.
7. **MARVIN is reminded in each turn** which named skills have not run, with the start skills first. The reminder comes with the message, not in the system prompt ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)), and is gone when nothing is missing.
8. **A skill that the project cannot run is not asked for.** That is a name that is neither in the command list that Claude Code reported for the project nor among the skills on disk. As long as Claude Code has not reported a list, no skill is taken for missing.

### The two gates

9. **Before the first change: `builtin:skills-first`.** While a start skill has not run, `Edit`, `Write` and `NotebookEdit` inside the session's checkout and `git commit` are refused. The refusal names the skill and the call that runs it. Reading, searching, graph questions, `TodoWrite`, `Skill` and the memory and backlog tools are never refused, and a call by a subagent is not refused by this gate. It refuses every time ([ADR-0158](./0158-the-working-rules-are-the-users.md), rule 5). When the user lets it give way, the change is allowed after 2 refusals in a session and logged as `skills.first.bypass`.
10. **At the close: `builtin:skills-named`.** A final message with the scope-met marker is refused while a required skill has not run. This holds in every turn, also in one that MARVIN started.
    - The refusal names each missing skill and the call that runs it.
    - MARVIN can say why a skill does not apply, with one line per skill: `Skill not used: <name> — <reason>`. The reason needs at least 3 characters; a hyphen or a colon works in place of the dash. This is logged as `skills.close.waived`.
    - It refuses every time. When the user lets it give way, the close is allowed after 2 refusals in a session and logged as `skills.close.bypass`.

Both gates are rows in the Practice pane ([ADR-0105](./0105-practice-loop.md)) and have the level `deny` at first. The user can lower a row or switch it off. At `nudge`, the first gate gives its advice once and the close gate only writes to the log. At `prompt`, the first gate does nothing and the close gate only writes to the log. `MARVIN_DESIGN_HOOKS=measure` logs without refusing, `off` switches both off. When the facts cannot be read, nothing is refused.

### The project's settings

11. **`<workDir>/.marvin/skills.json` can have these keys.** The file belongs to the project, so every value is checked when it is read, and a wrong one counts as absent. A list has at most 20 valid names. `first` is read when the session starts, the others each time a gate looks. The Skills pane keeps all of them when it saves its own keys.

    | Key | Meaning | Default |
    |---|---|---|
    | `first` | start skills, for the ones that the brief names | none |
    | `strict` | the gates never give way (rule 12). Only the value `true` counts | off |
    | `optional` | in strict mode: skills that MARVIN may still waive with a reason | none |
    | `after_last_edit` | skills that count at the close only if they ran after the last edit (rule 15) | none |
    | `close` | skills that every close in the project needs, whatever the brief says (rule 14) | none |
    | `profiles` | skills by changed file (rule 13) | none |

12. **Strict mode.** Both gates refuse every time, also in turns that MARVIN started, whatever brake the user chose. `Skill not used:` works only for a skill in `optional`, and never for one that a profile or `close` requires. Only the user can open the way: lower the row or switch it off in the Practice pane, or change the file.
13. **Profiles ask for skills by path.** A profile has a name and `paths` (globs), and lists of skills in `first`, `before_commit` and `after_last_edit`.
    - It applies as soon as a file that matches is edited or committed, with or without a skills list in the brief. When several profiles match, all their skills are needed.
    - Before an edit, the `first` skills of the profiles that match this file must have run. Before a commit, the skills of all three lists of the profiles that match the staged files. Both are part of the gate in rule 9 and share its row and its limit. At the close, all three lists for the files edited or committed in the session, as part of rule 10.
    - Files under `.marvin/` never count.
    - A glob: `**` crosses folders, `*` and `?` stay in one folder, a folder name means everything below it, and a pattern without `/` matches at any depth.
    - Limits: 20 profiles, a name of at most 40 characters that is not `close`, 20 globs of at most 200 characters with at most 4 `**` each, 20 skills in each list. The engine remembers the 100 files edited last and looks at up to 2,000 files of a commit. A profile without a valid path or without a skill is ignored.
14. **`close` is owed at every close in the project**, also when no file changed.
15. **A review must follow the last edit.** For a skill in the project's `after_last_edit`, the last run must be later than the last `Edit`, `Write` or `NotebookEdit` in the checkout (not under `.marvin/`). A commit counts as an edit when it contains a file other than prose, `docs/` or `.marvin/`. In a profile, only edits of files that match this profile count, and a commit does not. The refusal says: `<name>` ran before your last edit at HH:MM; run it again.
16. **A waiver that MARVIN may not give is kept as a request.** In strict mode, when the last message of a turn has `Skill not used:` for a skill that a profile or `close` requires, the engine stores the name, the reason (at most 300 characters) and the time with the session, at most 20 requests, one per skill, and logs `skills.close.waiver-requested`. The message does not need the scope-met marker. The close stays refused.

### Where it shows

17. **`GET /api/sessions/watch` has the state in `skills`:** `required`, `used`, `missing`, `first` and `strict`. In a project with profiles or a `close` list also `profiles`, each with its name and what is missing, and `waiverRequests`; the `close` list appears there under the name `close` once a file was edited. The supervisor reads the same row.
18. **A rule for a commit can name any skill.** `POST /api/practice/rules` with `create: { skills, paths?, tier?, title?, message? }` makes a Practice rule that refuses a commit until one of these skills ran in the session. One is enough; to need two skills, make two rules. At most 10 skills in a rule, `deny` unless `nudge` is asked for. With `paths`, only a commit that touches them is checked.
19. **The practice loop counts the misses.** A session that closed its scope without a named skill is reported as `skill.named.unused:<name>`.

## Consequences

- Without strict mode a skill can still be left out: with a reason, or after two refusals when the user lets the rule give way. Both are in the log.
- In strict mode a wrong name in a profile or in `close` can hold a tab until the user changes the file, unless rule 8 recognises that the skill does not exist.
- The gates see that a skill was called, not that its advice was followed.
- An edit made with a shell command (`sed -i`, a redirect) is not seen by the gate before the first change. The commit after it is.
- No screen or route answers a waiver request. The user reads it in the watch row and changes the file or the row.
- The app has no form for rule 18. The route is the only way.

## Where it is enforced

- `rust/runner/src/brief.rs`: `parse`, `record`, `reminder`. `rust/runner/src/design.rs`: `seed_skills`. Tests: `rust/runner/tests/skill_brief.rs`.
- `rust/settings/src/brief.rs`: `close_facts`, `unavailable` and the keys of the file. `rust/settings/src/profiles.rs`: `read_project`, `evaluate`, `check`, `close_facts`, `note_edited`, `note_waivers`, `watch`. `rust/settings/src/skills.rs`: the save that keeps the keys. `rust/base/src/path_glob.rs`: the globs. Tests: `rust/settings/tests/brief_profiles.rs`.
- `rust/hooks/src/design.rs`: `check_skills_first`. `rust/hooks/src/turn_close.rs`: `decide_skill_close`, `parse_skill_waivers`, `locked_waiver_requests`. `rust/hooks/src/facts.rs`: `apply`. Tests: `rust/hooks/tests/skills.rs`.
- `rust/followups/src/watch.rs`: `watch_skills`. `rust/sessions/src/watch.rs`: `skill_progress`. `rust/supervisor/src/facts.rs`.
- `rust/trees/src/rewind.rs`: runs after the point of a rewind.
- `rust/practice/loop/src/actions.rs`: `create_skill_rule`. `rust/practice/loop/src/extract.rs`: `skill_named_unused`.

## Alternatives not taken

- **Trust the instruction in the brief:** a skill that was forgotten looks like a skill that ran.
- **Start the skill for MARVIN:** the engine would have to know when and with what input, and that is the work itself.
- **A fixed list of good skills in MARVIN:** each project has other ones.
