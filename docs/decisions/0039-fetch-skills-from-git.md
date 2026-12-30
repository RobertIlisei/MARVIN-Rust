# ADR-0039 — The user can add skills from a Git repository

**Status:** Accepted · **Date:** 2026-06-11

## Context

Good skills are published in Git repositories, some of them as marketplaces with many plugins. Writing one's own is right for the way one team works, not for something that others maintain already.

A skill from a stranger is text that steers the model, and it can bring scripts. Fetching one is a decision about trust, so a person makes it.

## Decision

1. **Only the user adds a skill,** with "Add a skill from GitHub" in the Skills pane, for all projects (`~/.claude/skills/<name>/`) or for this one (`.marvin/skills/<name>/`). MARVIN's tools for the model have none for it, and the route needs the user's own hand ([ADR-0154](./0154-library-updates-are-found-shown-and-swapped-in-one-step.md), rule 10). The sheet says that a skill can carry scripts and to add only sources one trusts.
2. **MARVIN clones and copies. It runs nothing from the repository.** The clone is shallow, goes to a temporary folder that is removed afterwards, and ends after 60 seconds.
3. **These addresses are accepted:** a GitHub repository, a GitHub address with `tree` or `blob`, a branch and a folder, `git@host:`, `https://`, `http://`, `git://`, `file://` and an absolute path. A branch or tag that git could read as an option is refused, and the address is always passed after `--`.
4. **`POST /api/skills/add` looks for folders with a `SKILL.md`,** three levels deep. One: it is installed. Several: the list comes back and nothing is installed until the user picks. None: an error.
5. **A repository with `.claude-plugin/marketplace.json` is a marketplace.** Its list of plugins comes back, and the skills of the one the user picks are installed. A plugin can come from a relative folder, `github`, `url` or `git-subdir`. A repository on this machine is used only when the marketplace itself is on this machine. A path must stay inside the clone, with links resolved.
6. **A package is checked before anything is copied, and one bad package stops them all.** At most 20,000 files and 200 MB; only files, folders and links; links are relative, stay inside the package and make no loops. The folder of the skill itself is not a link. A name that is empty or starts with a dot after cleaning is refused.
7. **The copy is put in place in one step, and never over something else.** It is made beside the target, then renamed. When a folder of that name is there, also without a skill in it, nothing is installed: the answer is `409` with the code `exists`, and the text points to the update or to deleting the folder first ([ADR-0154](./0154-library-updates-are-found-shown-and-swapped-in-one-step.md), rule 7). A project whose skills folder leads out of the project gets nothing.
8. **Where it came from is recorded,** so that it can be updated ([ADR-0071](./0071-install-provenance-and-update-path.md)).

An installed skill is then handled like every other one ([ADR-0037](./0037-skill-enablement-active-set.md)).

## Consequences

- Nobody checks the content of a skill. After the install the model reads it, and what it then runs goes through the gate like any command.
- A newer version of an installed skill comes only as an update.
- A private repository works only when git can read it without asking.

## Where it is enforced

- `rust/settings/src/skill_installer.rs` (with `refuse_existing`), `rust/settings/src/git.rs` (addresses, clone), `rust/settings/src/safety.rs`: `check_package`, `swap_in`.
- `rust/settings/src/routes.rs`: the route. `macos/MARVIN/SkillsPane.swift`: `addFromGitSheet`.
- Tests: `rust/settings/tests/install.rs`, `rust/settings/tests/safety.rs`.

## Alternatives not taken

- **A tool with which MARVIN installs from a repository:** foreign instructions would enter without a person looking at the source. MARVIN may name an address; the user adds it.
- **Only write skills, never fetch them:** a maintained skill would be copied by hand and get old.
