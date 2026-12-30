# ADR-0037 — Installed skills and active skills are two things

**Status:** Accepted · **Date:** 2026-06-11

## Context

The `claude` program loads every skill in `~/.claude/skills/` in every project. Most of them do not fit the project that is open: they cost tokens, and the model has to weigh them. A skill can also look installed and still not be there for the model, because the program skips a `SKILL.md` that it cannot use. A model that is told about such a skill calls it and fails.

## Decision

**Which skills are active**

1. **Without a choice of the user the active set is** the core skills that are installed (`graphify`, `skill-creator`, `systematic-debugging`, `test-driven-development`, `pr-review`, `security-audit`) plus the installed skills that [ADR-0024](./0024-project-aware-skill-recommendations.md) recommends for the project with the verb *install*.
2. **A choice of the user replaces that set.** It is the list `enabled` in `.marvin/skills.json`, written by the switches of the Skills pane through `POST /api/skills/enable`. Names that are not installed are ignored. The other keys of the file stay as they are.
3. **Project skills are always active,** unless they cannot be loaded.
4. **The prompt names the active skills** and says that the others do not belong to this project: do not invoke them, and tell the user if one is really needed. This is an instruction; the gate does not refuse a skill that is not active.
5. **`"allowlist": true` in `.marvin/skills.json` takes the others out of the model's list.** Only the literal `true` counts. A user skill that is not kept is set to `user-invocable-only`: the model does not see it, the user can still type it. Kept are the active skills, `pr-review` and `security-audit`, the skills that the project names in `first`, `after_last_edit` and `optional` or in its brief profiles, and the skills that this session's brief named ([ADR-0138](./0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md)). A name from the file is checked before it is used.

**Which skills exist for the model**

6. **A project skill is called after its folder,** as `marvin-project-local:<folder>`; the bare name fails. The prompt prints it in that form and says so. User skills keep their bare name.
7. **A project skill without frontmatter, or without `description:` in it, is blocked.** The program does not register it. It is never active, not even by the user's choice. The pane shows why, and the prompt lists it as a file to read directly.
8. **A `name:` that differs from the folder is only a note.** The folder counts.
9. **A user skill is never blocked.** The program also loads one without frontmatter or description and takes its first line for the description. The pane says so in a note, because the model may then not know when to use it.
10. **A folder without a `SKILL.md` is passed over silently.** A `SKILL.md` that is not a regular file or is larger than 4 MB is not listed.

## Consequences

- Without `allowlist` the texts of all user skills are still loaded. The active set then saves decisions, not tokens.
- A user who uses a switch once has an explicit list. A skill that is installed later is off in this project until it is switched on.

## Where it is enforced

- `rust/settings/src/skills.rs`: `CORE_SKILLS`, `select_active`, `set_enabled`, `active_block`, `load_issue`, `note_on`. Tests: `rust/settings/tests/enablement.rs`.
- `rust/runner/src/options.rs`: `settings` (`skillOverrides`).
- `macos/MARVIN/SkillsPane.swift`: `toggleSkill`, `SkillLoadIssue`.

## Alternatives not taken

- **Refuse a skill that is not active at the gate:** a skill that the user asks for in words would fail, and the list from the project tags is only a guess.
- **Remove skills from the user's folder:** the folder belongs to the user and serves all projects.
