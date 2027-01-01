# ADR-0155 — The supervisor finds things out through a tab, a web helper and a report made by code

**Status:** Proposed; built and tested in the engine and the app · **Date:** 2026-12-29

Belongs to [ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md). Plan: [supervisor-mandate](../plans/supervisor-mandate.md), step 7.

## Context

The supervisor reads files and the graph. It has no shell and no web. Three things are missing: finding the cause of a failure nobody knows, reading a public page, and telling the user in plain words what happened today. Each could be solved with one more tool for the supervisor. That would put what it reads and what it may do in one place, and a page or a log could then steer an act.

## Decision

**The supervisor asks, and something with fewer rights than itself finds out. What comes back is data.**

1. **An investigation is one ordinary tab with one question.** The engine writes the first message around the question: the question, the rules, and the user's standing text. The tab has its own worktree, the project's usual posture and the same gates as every tab.
2. **Opening it is the act of ADR-0127 §4.7.** It is a card, or it falls under the user's mandate for opening tabs. One question is one tab, and one investigation is open at a time.
3. **A web helper is a program of its own with two tools, search and read.** It gets the question and the list of sites, and nothing else: no project folder, no conversation, no files, no memory, no other tool.
4. **Only the sites the user named.** The user's own hand sets the list per project; without one there is no helper. A name covers its subdomains. Only `https` pages are read. A search must be limited to named sites. A check before the call and one at the permission question both decide, so a rule of the program itself cannot let a call through.
5. **The question leaves the Mac, so it is checked.** At most 500 characters, no secret-shaped text, no e-mail address, no path of this Mac. The ledger holds each question. There is a limit per day and one helper at a time.
6. **An answer is never a ground.** It is marked as untrusted text and names the pages that were opened. ADR-0151, decision 6, holds for it.
7. **A helper is a program like any other.** The stop ends it, the machine limits of ADR-0152 hold it back, two minutes is its longest time, and its cost counts against the supervisor's daily cap.
8. **The daily report is made by code.** It says what the records say: what waits, what went wrong, what was merged, what the tabs do, what ran, what was decided and what it cost. No model writes it. It is off until the user gives it a time. It wakes nobody and is never part of a wake.
9. **A project can shape the status page and nothing more.** A file in the project chooses which of the known sections appear, in which order and under which heading. It brings no text of its own beyond a heading.

## Consequences

- An investigation costs a tab. That is the price for keeping the shell out of the supervisor.
- The supervisor waits for the helper inside its wake, two minutes at most. The user's next message waits as long.
- A site the user names can still hold wrong or hostile text. It reaches the supervisor as marked data.
- The report repeats titles written by tabs. Links, tags and secrets are taken out first.
- The question itself is written by the supervisor, which has read the tabs. The check finds secrets, e-mail addresses and paths, not a careless sentence.

## Where it is enforced

- `rust/supervisor/src/verbs/investigate.rs` (rules 1 and 2). Tests: `tests/investigate.rs`.
- `rust/supervisor/src/web.rs`: `web_decision` and `look_up`; `verbs/look_up.rs` (rules 3 to 7). Tests: `tests/web.rs`.
- `rust/supervisor/src/report.rs` (rules 8 and 9). Tests: `tests/report.rs`.
- `rust/supervisor/src/rights.rs`: `/web` and `/report` need the user's own hand. Tests: `tests/safety.rs`.

## Alternatives not taken

- **Web tools for the supervisor.** One tool less to build, but a page would be read by the program that holds the mandate.
- **A subagent of the supervisor.** It would inherit the conversation, and ADR-0127 keeps the supervisor from starting agents.
- **A report written by a model.** It reads better and costs a turn a day. It can also claim what the records do not say.
