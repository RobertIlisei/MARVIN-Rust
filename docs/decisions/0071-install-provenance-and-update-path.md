# ADR-0071 — Every install records its source, so it can be updated

**Status:** Accepted · **Date:** 2026-08-24

## Context

A skill or plugin that was copied from a repository gets old. To bring a newer version, MARVIN must know where the copy came from. A name is not enough: a repository can rename or remove a skill, and an update that guesses would put another skill in its place.

How an update is found, shown and installed is in [ADR-0154](./0154-library-updates-are-found-shown-and-swapped-in-one-step.md). This record is about the source.

## Decision

1. **Each install writes its source.** For a skill this is `.marvin-source.json` in the skill's own folder; it goes away with the skill. For a plugin it is `plugin-sources.json` in MARVIN's data folder. It holds the address, the marketplace and plugin, the skill's name, its folder in the repository, a hash of the content, the commit, and the times of install and last update.
2. **Nothing is added to `installed_plugins.json`.** That file is shared with Claude Code, which could drop a key it does not know.
3. **"Is there a newer one" is answered by the content,** not by a version number. Version numbers are only shown.
4. **The same skill is found by its folder first, then by its name.** The only skill of a repository is taken without a match only when nothing was recorded about which one it was, or when the address names that skill's folder. A skill that is gone upstream is a state of the row, never a replacement by another one.
5. **An update is a new install.** It goes through the same check of the package ([ADR-0039](./0039-fetch-skills-from-git.md)). When it fails, the old copy stays. A tag or branch that was used for the install is used again.
6. **An item without a source is left alone** until the user confirms a source that MARVIN proposes, or gives an address.
7. **A delete happens only strictly below** `~/.claude/skills`, `.marvin/skills` and the plugin cache; of a link only the link is removed.

## Consequences

- A skill that was copied by hand shows no update until its source is set.
- When Claude Code updates a plugin itself, MARVIN's record is old. The registry shows that the version is another one, and the next check starts from it.

## Where it is enforced

- `rust/settings/src/provenance.rs`: the records and `hash_tree`. `rust/settings/src/library/source.rs`: where a source leads. `rust/settings/src/safety.rs`: `remove_installed`. `rust/settings/src/registry.rs`: the shared registry.
- Tests: `rust/settings/tests/install.rs`, `rust/settings/tests/library.rs`, `rust/settings/tests/safety.rs`.

## Alternatives not taken

- **Compare version numbers:** skills have none, and many plugins change without a new one.
- **Merge the user's changes:** the installed folder is a copy, not a working copy.
