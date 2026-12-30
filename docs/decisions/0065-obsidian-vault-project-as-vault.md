# ADR-0065 — The project folder is the Obsidian vault

**Status:** Accepted · **Date:** 2026-08-15

## Context

Memory facts, backlog items and plans are Markdown files with headers and links under `.marvin/`. Obsidian shows such files as a graph of linked notes. A second folder with copies would have to be kept in step, and it would soon be wrong.

Making a folder a vault writes settings into it, and the folder is the user's repository. So it is done only when asked, and the user's own settings and notes stay as they are.

## Decision

1. **The project folder itself is the vault.** Nothing is copied. Obsidian reads the files that MARVIN works with.
2. **Two tools**, on the server `marvin-obsidian`: `obsidian_status` reads, `obsidian_init` sets up or refreshes the vault. `obsidian_init` runs only when the user asks for it (an instruction in the prompt), and the gate asks for consent ([ADR-0089](./0089-obsidian-trust-with-a-consent-exception.md)).
3. **What `obsidian_init` writes:**
   - `.obsidian/`, when it is missing, and in `.obsidian/app.json` the ignore filters `node_modules/`, `.git/`, `.next/`, `.turbo/`, `dist/`, `build/`, `.build/`, `coverage/`, `playwright-report/`, `graphify-out/cache/` and `graphify-out/obsidian/`. Filters and settings that are there stay. A file that is not a JSON object, or is larger than 1 MB, is left alone.
   - `MARVIN.md`, the start page, written anew each time;
   - the indexes `.marvin/backlog.md`, `.marvin/memory.md` and `.marvin/plans.md`, and the links in the live backlog items ([ADR-0044](./0044-project-backlog.md));
   - the canvas of the code graph (rule 6), unless `exportGraph` is `false`.
4. **Nothing is written through a link that leads out of the project.** When `.obsidian`, `.obsidian/app.json` or `MARVIN.md` is one, nothing is set up at all. An index that is one is left alone and named in the answer.
5. **Three hubs.** The start page links to `memory`, `backlog` and `plans`, and each hub links to its notes. `.marvin/plans.md` has one line per plan file, the newest first, with the progress from its checkboxes. The files under `.marvin/plans/` belong to the app ([ADR-0052](./0052-durable-plan-spine-and-plan-file-ownership.md)).
6. **Of the code graph only the canvas is written**, `graphify-out/obsidian/graph.canvas`. graphify exports one note per symbol as well, which can be tens of thousands of files. The export therefore goes to a temporary folder outside the project, one file is copied, and the folder is removed. It may take 300 seconds. When it fails, the vault is still set up and the answer says what happened.
7. **`graphify-out/obsidian/` stays out of sight.** It is filtered out of the vault, and MARVIN's file tree skips it ([ADR-0090](./0090-vault-live-views-and-graph-note-filter.md)).
8. **Hidden folders.** Obsidian does not index a folder whose name starts with a dot. The start page and the answer say so, and name the community plugin "Hidden Folders Access", until that one or `show-hidden-files` is enabled. MARVIN never installs a plugin.
9. **The user's notes are the user's.** MARVIN does not edit notes that the user wrote in the vault, and it reads none of them as context by itself. This is an instruction in the prompt; the gate treats such a note like any other file of the project.
10. **The knowledge graph reads the same files.** It is built from `docs/`, the decision records and `.marvin/memory/`, `.marvin/backlog/` and `.marvin/plans/`, so an item links to the decisions it names there as well.

## Consequences

- Without the plugin for hidden folders the vault looks empty.
- `MARVIN.md` belongs to MARVIN. A file with that name that the user wrote is replaced.
- `.obsidian/` and `MARVIN.md` are new files in the repository. The user decides whether they are committed.
- The canvas and the start page are as old as the last `obsidian_init`.

## Where it is enforced

- `rust/context/src/obsidian.rs`: `init_vault`, `merge_ignore_filters`, `render_index_note`, `export_canvas`, `vault_status`; the texts in `rust/context/src/texts.rs`. Test: `rust/context/tests/vault.rs`.
- `rust/notes/src/plans/index.rs`: `rewrite_plans_index` (test `rust/notes/tests/plans_index.rs`); `rust/notes/src/backlog/mod.rs`: `relink_backlog_notes`; `rust/notes/src/tools/memory.rs`: `rewrite_memory_index`.
- `rust/policy/src/fs_constants.rs`: `GRAPHIFY_OUT_SKIP`; `rust/files/src/file_tree.rs`: `is_graphify_cache_dir`. `scripts/build-knowledge-graph.py`: the inputs of the knowledge graph.
- `docs/guides/obsidian.md` is the user's guide.

## Alternatives not taken

- A separate vault with copies: two versions of every note.
- One note per symbol of the code: it slows down Obsidian and the file tree, and nobody reads them.
- Read the user's vault as project context: private notes would end up in every prompt.
- Set up the vault when a project is opened: MARVIN writes nothing into a repository that nobody asked for.
