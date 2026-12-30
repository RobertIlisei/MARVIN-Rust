# ADR-0090 — Live tables only with Dataview, and no code notes in the vault

**Status:** Accepted · **Date:** 2026-08-30

## Context

A generated list is old as soon as an item changes. Obsidian's community plugin Dataview shows queries as live tables, but without the plugin the same text is an ugly block of code.

An export of the code graph as notes, one per symbol, would drown the few notes that people write.

## Decision

1. **`MARVIN.md` gets the live tables only when Dataview is enabled** in `.obsidian/community-plugins.json`: open backlog, facts by type, recently resolved. Without it, the page says in a sentence how to get them. MARVIN does not install the plugin.
2. **The state is read at each `obsidian_init`.** After Dataview is installed, the vault has to be set up once more.
3. **`graphify-out/obsidian/` is in the vault's ignore filters.** Notes for single symbols do not belong in the graph of notes. MARVIN writes only the canvas there, and `MARVIN.md` names its path when it exists ([ADR-0065](./0065-obsidian-vault-project-as-vault.md)).

## Consequences

- **Two of the three tables are wrong today.** They ask for the status `resolved`, which no item has: closed items are `done` or `dismissed` ([ADR-0044](./0044-project-backlog.md)). "Recently resolved" is therefore empty, and "Open backlog" also lists closed items. It also sorts severity by the alphabet, which puts `low` before `medium`.

## Where it is enforced

- `rust/context/src/obsidian.rs`: `vault_status`, `render_index_note`, `IGNORE_FILTERS`; `rust/context/src/texts.rs`: `INDEX_DATAVIEW`, `INDEX_NO_DATAVIEW`, `INDEX_CANVAS`.
- Tests: `live_views_only_with_dataview` and `dot_folders_need_a_plugin` in `rust/context/tests/vault.rs`.

## Alternatives not taken

- Write the tables in any case: a page of raw queries looks broken.
- Generate static tables: they are old the moment an item changes.
