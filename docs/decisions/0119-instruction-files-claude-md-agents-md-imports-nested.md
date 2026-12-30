# ADR-0119 — A project's instruction files are read the way other tools read them

**Status:** Accepted · **Date:** 2026-09-21

## Context

A project comes with instructions that were written for some tool: `CLAUDE.md` for Claude Code, `AGENTS.md` for others, often both. They import other files with `@path`, lie in subfolders, or are split into rules for some paths. MARVIN does not load the project settings of Claude Code ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)), so it has to read all of this itself. A form that it does not know is an instruction that nobody follows.

These files are written by whoever wrote the project. A file of a cloned project must not be able to pull something from outside the project into the prompt.

## Decision

### Which files

1. **In each folder** `CLAUDE.md`, `.claude/CLAUDE.md` and `CLAUDE.local.md` are read, in this order.
2. **`AGENTS.md` and `.claude/AGENTS.md`** are read when there is no `CLAUDE.md`, and also beside one when they say something else. When half or more of the lines are already in the `CLAUDE.md` text, the file counts as a copy. It is not loaded, and the context says so. A file that was imported is not loaded a second time.
3. **MARVIN never changes these files by itself.** The note about a copy names the skill `marvin:instruction-files`, which explains how to make one file of two, with the user's yes.
4. **They are given whole.** There is no limit on the length of an instruction file.

### Imports

5. **`@path` is replaced by the file:** relative to the file in which it stands, not inside code, at most four levels deep, each file once. A path that does not exist stays as it is, because it may be a mention.
6. **An import never leaves the project.** The real path counts, so `..`, an absolute path and a link are all checked. Such an import stays in the text with the words that it was not loaded because it is outside.

### Rules in `.claude/rules/`

7. **Every `.md` file there is a rule,** also in subfolders. Without `paths` at its head it is always loaded. With `paths` it is loaded when a matching file is touched.
8. **The patterns are relative to the project.** Without a `/` a pattern matches at every depth. `**` crosses folders, `*` and `?` do not. A pattern with `..` matches nothing. Only paths inside the project are compared.
9. **The limits:** 200 rule files of 256 KB each, 64 patterns of 300 characters for a rule, 1,000 forms from braces.
10. **A rule that cannot be read is left out and named:** too large, beyond the limit, outside the project through a link, or with a head that is broken. It is not loaded as if it had no `paths`, because then a rule for one folder would apply everywhere. A pattern that is broken disables only itself.

### Subfolders

11. **Instructions in a subfolder appear when the work gets there.** After a `Read`, `Edit`, `Write` or `NotebookEdit`, the instruction files of each folder between the working folder and the file are added, the outer ones first, together with the rules that match the file. Each is added once in a session, and again after a compaction.
12. **Folders that belong to somebody else do not count:** dependencies, build output, version control, and `.marvin/`. A file outside the working folder adds nothing.

## Consequences

- A project that was set up for another tool works in MARVIN without a change.
- MARVIN loads an `AGENTS.md` that differs beside a `CLAUDE.md`. Claude Code does not.
- The instructions at the root are read from the project folder. A tab that changed them in its worktree goes on with the old ones until they are merged.
- Instructions of subfolders arrive with the result of a call and leave the system prompt unchanged.
- Not read: `AGENTS.local.md`, `AGENTS.override.md`, `.agents/`, the user's `~/.claude/rules/`, and `.claude/rules/` in a subfolder.
- **Limit:** a file that is read through the shell (`cat`, `head`) does not bring its folder's instructions.

## Where it is enforced

- `rust/context/src/instructions.rs`: the choice, the imports, the rules, the limits and the check of the real path.
- `rust/context/src/project.rs`: the root instructions in the context, and the notes about copies and skipped rules.
- `rust/hooks/src/nested.rs`: the subfolders.
- Tests in `rust/context/tests/project.rs`: `which_instruction_file`, `imported_copied_and_distinct_agents_files`, `imports_follow_code_blocks_mentions_cycles_and_depth`, `imports_never_leave_the_project`, `rule_patterns`, `broken_rule_frontmatter_is_skipped_and_named`; `each_document_that_leads_out_is_named_once` in `rust/context/tests/links.rs`; `which_calls_reach_instructions`, `rules_scoped_to_paths` and `a_subdirectory_speaks_once_until_a_compaction` in `rust/hooks/tests/post.rs`.

## Alternatives not taken

- Let the `claude` program load the project's settings: permissions and hooks of the project would come with the instructions.
- Load both files always: a copy costs its length in every session.
- Make one file of two without asking: other tools of the user read them.
