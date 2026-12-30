# ADR-0025 — The Skills pane shows what is there and copies a prompt for the rest

**Status:** Accepted · **Date:** 2026-05-11

## Context

Skills are folders in two places. Without a screen the user has to list directories to know what is installed, and has to write `.marvin/skills.md` by hand to answer a recommendation ([ADR-0024](./0024-project-aware-skill-recommendations.md)).

A button that says "Install" next to a name from a fixed table would fetch foreign text and scripts in one click, and the user would not have chosen the source.

## Decision

1. **Skills are a screen of the left area,** built from the same layout as Plugins ([ADR-0114](./0114-one-vocabulary-for-the-left-pane.md)). It has the groups for all projects and for this project, the updates, and the offers.
2. **The data comes from one read,** `GET /api/skills?workDir=…`: the tags, the suggestions with the tags that matched, both lists of installed skills, what is active, the decision of the audit, and the ideas found by a model. It is read again when the project changes, on Refresh and after every write.
3. **View is read-only.** `GET /api/skills/content` gives a file only from the two skill folders, with links resolved. Anything else is 403, a file over 1 MB is 413.
4. **For a suggestion from the table the button copies a prompt and says so.** Nothing is installed or built before the user pastes it into the chat, reads it and sends it.
5. **"Reviewed" closes the audit.** `POST /api/skills/park` writes `.marvin/skills.md` with the date, the names and a note; `DELETE` removes the file and the reminder comes back. A note has fewer than 500 characters, and at most 50 names are taken.
6. **A project skill with the name of a user skill is marked** (`shadowsUserGlobal`).
7. **Every write needs MARVIN's client header,** a size limit, and a real `.marvin` folder: a folder that is a link out of the project, or a file that is a link, is refused.

Two actions do write, because the user has seen what is written: a skill from a repository that the user named ([ADR-0039](./0039-fetch-skills-from-git.md)), and the text of an idea from a model ([ADR-0028](./0028-multi-graph-architecture.md)), which `POST /api/skills/scaffold` saves as a project skill and which never replaces an existing one (409).

## Consequences

- "Install" is not one click for a suggested skill. The row therefore says "Copy Prompt".
- The reason for a suggestion stands in the row with the tags that matched.
- The table is kept by hand and gets old. A wrong rule costs a wrong line in this list.

## Where it is enforced

- `macos/MARVIN/SkillsPane.swift`: the list of rows, `dispatchInstallOrBuild`, the audit row.
- `rust/settings/src/skills.rs`: `build_index` and the routes. `rust/settings/src/project_write.rs`: writes into `.marvin/`.
- Tests: `rust/settings/tests/safety.rs`, `rust/settings/tests/enablement.rs`.

## Alternatives not taken

- **A window or a sheet of its own:** skills are looked at beside the files, not instead of them.
- **A part of Settings:** Settings are choices; this is a list of what is there.
- **A registry to browse:** nobody curates one, and it would need a review of foreign code.
