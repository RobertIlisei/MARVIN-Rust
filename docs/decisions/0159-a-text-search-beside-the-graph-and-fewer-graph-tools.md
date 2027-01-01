# ADR-0159 — A text search stands beside the graph, and eight graph tools are enough

**Status:** Proposed · **Date:** 2026-12-29

**Partly replaces:** [ADR-0028](./0028-multi-graph-architecture.md) rule 3, [ADR-0041](./0041-project-graph-lifecycle-and-context-budget.md) rules 2, 5 and 7, [ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md) rule 2, [ADR-0066](./0066-graphify-directed-call-index-and-work-memory.md) rules 1, 2, 6, 8, 9, 10 and 12, [ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md) rule 7.

## Context

The graph is made by a parser that reads one file at a time and then guesses which name means which definition. It keeps no link for a call that it cannot place: a call into another package, a call inside a macro, a name that exists twice. So a function with many callers can look like one without any. An answer that says "no callers" in that case is the most expensive kind of wrong answer, because it looks like permission to delete.

A text search has the opposite fault. It finds every line that holds the name, and it cannot say which definition the line means.

Eighteen tools have a cost of their own. Their descriptions are part of every session, several of them answer the same question, and two of them store outcomes that nothing reads back.

## Decision

### Answers about calls

1. **The engine searches the text itself, next to every answer about callers.** It reads the source files that git knows in the tab's checkout, in the language family of the symbol, and tells code from comments and strings. It needs no other program. It reads files up to 2 MB, stops after 8 seconds, and says so when it left something out. A link in the repository can lead to any file of the machine, so a file that is a link, or that a linked folder leads to outside the checkout, is not read.
2. **Three kinds of result, never mixed:**
   - callers from the graph, with file and line;
   - "Also mentioned here": lines that call the name and that the graph has no link for, marked as not confirmed, with the nearest function above the line;
   - names without a call, for example a function that is passed on.
3. **"No caller found" needs both.** It is said when the graph has none and the text search found no line. It comes with what cannot be seen in that way. No answer calls a symbol unused or dead. When the text was not searched, the answer says that.
4. **Every call in the graph counts:** each place that is stored on one link, both directions of a mutual call, and a call of a constructor as a call of its class. This holds for graphs with and without a node for the constructor.
5. **A name with one real definition is answered.** An import of the name is not a second definition. A name with up to 6 definitions is answered for each of them; with more, the definitions are listed and one is asked for as `Class.name`, `module::name` or `path/to/File.ext:name`.
6. **Callers of callers follow the symbol and not its name.** The definition may be missing in the graph, for example when two names differ only in case. So calls of the same name in files of another language are counted and named beside the answer.
7. **`graph_change_impact` uses the same search** for the changed names that have one definition, in the files outside the change. Names with several definitions are listed as not searched.
8. **Every answer is bounded and names the total.** When source files were edited after the graph was built, the answer names them.

### The search

9. **Names are split into words, and a rare word counts more than a common one.** An exact name comes first, and so does one in backticks. Tests come after the code that they test. One file gives at most two hits, and more only for names that were asked for exactly. Each hit has its line.
10. **The search that the engine makes before a turn** ([ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md)) gets the user's message and not a list of words, reads the graph of the tab, and its files count as places that the graph pointed to ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md) rule 3).

### The tools

11. **Eight tools:** `graph_search`, `graph_lookup`, `graph_affected`, `graph_change_impact`, `graph_query`, and, found through the tool search, `graph_path`, `graph_summary` and `graph_index_schema`.
12. **What another tool answered is an option of these.** `graph_lookup` has the kinds `implements`, `depends_on` and `neighbors`. `graph_summary` lists hubs, import cycles, merged links and the members of a community.
13. **An older name still answers.** It gives the answer of the tool that took its place and says which one that is, as far as the call reaches the server. The `claude` program answers a tool that is not listed itself, with "No such tool available", and the session then sees the tools there are. A tool without a successor says so. In the stored table of rules the words stay the user's: a message that names an older tool is said with a line that names the present one, and a trigger on an older name matches the call that took its place. Every rule that waits for the graph is met by any graph tool, whatever its name.
14. **Outcomes and lessons are gone.** `graph_save_result` and `graph_reflect` are not offered, and a session is not given the lessons any more. Files that they wrote stay where they are.

### Keeping it right

15. **The knowledge graph carries the line of each heading,** and is rebuilt when a document changed, at most once a minute, and not only when HEAD moved.
16. **A run that MARVIN starts never uses a model and prints no advice** (`GRAPHIFY_BACKEND=none`, `GRAPHIFY_NO_TIPS=1`). The names of communities are made by hand.
17. **One command checks the answers:** `scripts/check-graph-answers.py`. It builds a graph of this repository, asks a fixed list of questions, and compares the callers of functions picked at random with a text search made at that moment. It is run for every new version of `graphify`.

### Tests and documents (added 2027-01-01)

18. **An impact answer begins with the tests to run.** The graph has no call for a component that a test takes through an index file, and a search for the name does not show which file is meant. So the engine reads the import statements of the files it searches anyway, and follows them to the changed file: relative paths, the aliases of `tsconfig.json` and `jsconfig.json`, packages of the repository, index files, renamed and default exports, `import()`, `require` and mocks by path. Java, Kotlin, Python, Go, Rust and C are followed by package, module or include. What a test is comes from the usual names and folders.
19. **Three groups, never mixed:** tests that import, render or call the change; tests one step further, with the file between; tests in which only the name stands. Each group gives its total. The same holds for `graph_lookup` kind `tests`, which also takes a file.
20. **`<Name` is a use like a call,** in files that can hold JSX.
21. **Import circles are named when a changed file is in one,** at most three, from the graph in memory. None found is not mentioned. For a graph over the read limit they are not looked for.
22. **A document can be read by section.** The headings are read from the file and not from the graph, which can be older. When a session reads a whole Markdown file of over 300 lines that the knowledge graph knows, a note names this way, once per file and session. It never refuses.
23. **A refresh writes no `graph.html`** (`GRAPHIFY_VIZ_NODE_LIMIT=0`). The picture is drawn when the graph view asks for it and the graph is newer, into MARVIN's data folder: a file that comes or goes in `graphify-out/` would make graphify's next update a full one.
24. **An impact answer over 8,000 characters is made short:** the tests, then the callers outside the change, then the references in text, then the rest. Of each list the most important entries are shown, with the whole number and the call that gives more (`limit`, or `files` for one part). First come callers that are not tests, by the name with the most callers, and references that stand in few places. Nothing is left out without a number, except possible missing values above 40, which are not counted; the answer says so.

## Consequences

- A caller that the graph does not know is seen, at the price of lines that may belong to another symbol of the same name.
- A call that does not contain the name is still not found: reflection, a name put together at run time, a method that a framework calls, a caller outside the project.
- An answer about callers reads the source files each time. In this repository that takes well under a second.
- For a name with many definitions the unconfirmed lines are not listed per definition, only counted.
- graphify removes a `graphify-out/graph.html` that stood there at the first refresh.
- Swift and C# tests are not confirmed by an import: a file there sees its whole module.
- Languages without an entry in the table of `text.rs` are searched with the rules of C-like languages or not at all, and the answer names how many files it read.
- What sessions wrote as lessons is no longer added to.

## Where it is enforced

- `rust/graph/src/callers.rs`, `rust/graph/src/calls.rs`, `rust/graph/src/text.rs`; tests in `rust/graph/tests/callers.rs` and `rust/graph/tests/text.rs`.
- `rust/graph/src/impact.rs`: `a_change_lists_the_calls_only_the_text_knows`.
- `rust/graph/src/reach.rs`, `rust/graph/src/imports.rs`, `rust/graph/src/cycles.rs`, `rust/graph/src/sections.rs`; tests in `rust/graph/tests/tests_to_run.rs`.
- `rust/graph/src/impact.rs`, `rust/graph/src/rows.rs`: `a_long_answer_has_the_first_of_each_list_and_every_number`.
- `rust/graph/src/stale.rs`, `rust/graph/src/routes.rs`; `a_page_older_than_the_graph_is_made_again_outside_the_project`.
- `rust/hooks/src/design.rs`: `a_long_document_read_whole_gets_one_note`.
- `rust/graph/src/search.rs`, `rust/runner/src/orient.rs`; tests in `rust/graph/tests/search.rs`, and `an_answer_the_engine_gave_counts_as_a_pointer` in `rust/hooks/tests/gates.rs`.
- `rust/graph/src/mcp.rs`, `rust/graph/src/tools.json`; `offers_eight_tools_and_defers_all_but_five`, `a_name_from_before_answers_under_the_new_one`.
- `rust/graph/src/names.rs`, `rust/practice/src/lib.rs`; `a_stored_text_that_names_a_former_tool_says_the_new_one`, `a_trigger_on_a_former_tool_matches_the_call_that_took_its_place`.
- `rust/context/src/texts.rs`, `rust/hooks/src/texts.rs`: the words of the prompt, of the `marvin:graph-tools` skill and of the refusals; `rust/context/tests/personality.rs`, `rust/context/tests/working_rules.rs`.
- `rust/graph/src/refresh.rs`, `scripts/build-knowledge-graph.py`; tests in `rust/graph/tests/refresh.rs`.

## Alternatives not taken

- Only the text search: it cannot tell two methods of one name apart, and it has no path, no communities and no blast radius of a change.
- Only the graph, with a warning: a warning that stands under every answer is not read.
- `rg` or the text check of `graphify callers`: a program that may be missing, one more process per question, and nothing that tells code from a comment.
- Language servers for every question: they are exact, but one has to be installed and running for each language. They stay the tool for a symbol whose callers must be complete ([ADR-0147](./0147-code-navigation-for-the-assistant.md)).
- Ask `graphify tests`: it knows only the links of the graph, which are missing where the question matters.
- Run `graph_reflect` after each saved outcome: nothing makes a session save one.
