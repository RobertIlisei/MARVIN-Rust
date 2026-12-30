# ADR-0157 — A fact shows up when it is needed, and says where it comes from

**Status:** Proposed; the engine is built and tested · **Date:** 2026-12-29

## Context

Project memory ([ADR-0042](./0042-memory-as-durable-facts.md)) is read at the start of a session and when the model asks for it. When the list is long, a session sees five hooks out of a hundred, and nothing reminds it of the one fact about the file it is about to change. A fact also says neither when it was written nor what it rests on, and an approach that failed is tried again because nobody wrote down that it had.

## Decision

1. **A fact that names a file is shown when the file is touched.** On the first read or edit of a file in a turn, facts that name that file are added to what the model reads next; on the first edit also facts that name its folder. A hook's text arrives together with the result of the call, so the read that has to come before an edit is what makes the reminder come in time.
2. **A fact that matches a failure is shown when a command fails.** It must name a file or an identifier that is in the command or the error, or share at least two rare words with them.
3. **Reminders are few and never refuse.** At most three facts at a time, each once in a turn, one line per fact, cut to 200 characters. Nothing is said when nothing matches. Calls of subagents get none.
4. **Facts are data.** The text says so, and says to check before relying on them. Angle brackets are taken out, so that a fact cannot look like a message of the system.
5. **`remember` takes what was tried.** The type `tried` needs `outcome` (`worked`, `did-not-work` or `partly`), `tried_for` (at most 200 characters) and a body of at least 80 characters that says what happened. The name is the approach, so a second attempt replaces the first. A project holds at most 40 of them; then one has to be replaced or merged. All refusals of ADR-0042 apply.
6. **A fact has a date and can have a source.** The engine sets `date`. `source` is optional, one line of at most 200 characters: a commit, a file, a decision record or an address. The engine also notes under `files` which existing files the fact names. A file without these fields is as valid as before and is not rewritten.
7. **Replaced text is kept.** The old text goes to `.marvin/memory/history/<slug>.md`, the last five versions of a fact. History is in no index, no prompt and no search, and the gate protects the folder like the rest.
8. **"Check again."** `recall`, and the reminders, mark a fact when a file it noted is gone, or when git shows that at least half as many lines changed in it since the date as it has now. The index marks files that are gone. Nothing is deleted. Without git only the first check is made, and a fact without `files` gets no mark. A fact is held to 8 files, and git gets 3 seconds for all the facts of one answer. Nothing is written through a link that leaves the project.
9. **`recall` ranks.** A rare word counts more than a common one, the name more than the hook, the hook more than the body. `camelCase` and `snake_case` are split, simple endings are ignored, and so are words such as "the" and "how" in the question. The answer says how many facts were searched, also when none matches.

## Consequences

- A fact is worth more when it names the file it is about. The tool's description says so.
- A file name in a fact that many folders have (`mod.rs`, `index.ts`) matches only together with its folder.
- Reading the facts costs a few milliseconds once in a turn that touches a file. A project without memory pays one look at a folder.
- Words only match when they are written alike. "Login" does not find "sign-in".

## Where it is enforced

- `rust/notes/src/facts.rs`: reading, matching, ranking, "check again"; `rust/notes/src/tools/memory.rs`: `remember`, `recall`, the history; `rust/notes/src/tools/memory.json`: what the model reads.
- `rust/hooks/src/reminders.rs`: what is shown; `rust/hooks/src/lib.rs`: `post_tool_use` and `tool_failed` add it to their answer.
- Tests: `rust/notes/tests/memory_facts.rs`, `rust/hooks/tests/reminders.rs`.

## Alternatives not taken

- Search by meaning: it needs a model on the machine or a service, for a list of some hundred lines.
- Refuse the edit until the fact was read: a wrong match would stop work.
- Delete facts whose files are gone: the fact may hold for the file that replaced it.
- Record every attempt automatically: that is the log that ADR-0042 keeps out.
