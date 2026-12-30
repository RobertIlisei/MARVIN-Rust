# ADR-0024 — MARVIN recommends skills from what the project is made of

**Status:** Accepted · **Date:** 2026-05-11

## Context

A skill is a folder with a `SKILL.md` that teaches the model one kind of work. Which skills help depends on the project: its languages, frameworks, tests, architecture and rules it must follow. A user does not know all skills that exist, and a fixed list in the prompt is the same for every project.

Some skills are general and fit any project. Others are about one codebase, and must change together with it.

## Decision

1. **The project gets tags.** `detect` reads manifests, folders and a few project texts, without a model call, and returns tags with a namespace: `language:java`, `framework:react@19`, `architecture:spring-modulith`, `test:playwright`, `compliance:gdpr`. They are worked out each time and stored nowhere.
2. **A fixed table turns tags into recommendations.** A rule names a tag, sometimes a second tag that must be there too, the skill, the verb and the reason. Tags are compared as whole words, without a version after `@`. When two rules name the same skill, the first one counts.
3. **There are two verbs, and they are not mixed.** *Install* is for a general skill in `~/.claude/skills/`, once per machine. *Build* is for a project skill in `<project>/.marvin/skills/<name>/`, which is committed and reviewed with the code.
4. **Project skills are plugin `marvin-project-local`.** MARVIN writes `.marvin/.claude-plugin/plugin.json` when the project has at least one skill with a `SKILL.md` that is not empty. A manifest that is there is never changed. It is not created through a link that leads out of the project. The skills are called as `marvin-project-local:<folder>`.
5. **MARVIN recommends once and stops.** While `.marvin/skills.md` is missing, the project context has the block "Skill audit pending", and the model owes one short recommendation in the session. An empty project (no tags, or fewer than 4 files) gets neither the tags nor the block.
6. **The decision is written down.** `.marvin/skills.md` holds it, even as one line ("audited …; parked all"). When the file is there, the block is gone.
7. **Nothing from the table is installed or built by itself.** The user installs. A build goes through `skill-creator`, seeded with the tags, and through its evaluation before it counts as done.

## Consequences

- Somebody who clones the project gets its skills, and a change to a skill is a change that can be reviewed.
- The tags are guesses. A test tool that is only declared as a dependency still produces its tag.
- The rules about "once per session" and "stop after it" are prompt text. No code counts recommendations, and MARVIN does not remember that a skill was refused, except through the text of `.marvin/skills.md`, which it does not show to the model.

## Where it is enforced

- `rust/settings/src/fingerprint.rs`: `detect`. `rust/settings/src/tables.rs`: `SUGGESTION_RULES`. `rust/settings/src/skills.rs`: `suggestions`.
- `rust/context/src/fingerprint.rs`: `blocks`. `rust/context/src/texts.rs`: `FINGERPRINT_BLOCK`, `SKILL_AUDIT_BLOCK`, `SKILL_SKILL_AUDIT` (the skill `marvin:skill-audit`).
- `rust/context/src/project_skills.rs`: the plugin of the project's skills. Tests: `rust/context/tests/plugins.rs`.

## Alternatives not taken

- **All skills in the user's folder:** they would not travel with the code, nobody would review them, and two people on one project would have different ones.
- **Build every recommended skill automatically:** many skills of unknown quality that nobody asked for.
- **A longer fixed list in the prompt:** it costs tokens in every turn and knows nothing about the project.
- **A catalog on a server:** it needs a network, somebody to run it, and trust in what it lists.
