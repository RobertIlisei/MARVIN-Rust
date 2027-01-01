# ADR-0059 — The session auditor reads a session and reports to the user

**Status:** Accepted; reviews that start by themselves are not built · **Date:** 2026-07-24

## Context

MARVIN's mechanical checks catch what a rule can decide: a refused command, a promised check-back that was never armed, an open step at the close. They cannot see that work drifted from the plan over many turns, that a finished step changed its meaning, or that "verified" rests on a type check. A model with fresh eyes can. It must not become a second boss of the session it reads, and the session must not be able to brief its own reviewer.

## Decision

The session auditor is a separate, read-only model session that compares what a session claims with what the records show. Mechanical checks hold the session back, the auditor informs the user, and the user decides.

1. **Started by the user only.** The app offers *Audit Session* beside a scope-met close and as a command at any time; both call `POST /api/audit`. Nothing starts an audit after a turn, after a plan or on a schedule.
2. **Never started by the session it reads.** It is not a subagent and no tool asks for one. A session that orders its own audit would brief its own reviewer. It is not a function of Ask mode either: Ask mode is the same session with writing switched off.
3. **Read-only.** Edit, Write, NotebookEdit, Bash, WebFetch, WebSearch, TodoWrite and both names of the subagent tool are disallowed. It has Read, Grep, Glob and the reading tools of the project graph, and cannot read secret files.
4. **Bounded.** One session per request, at most 24 model turns, over a packet the engine assembles. It does not stay, poll or schedule itself. The model is the helper role `sessionAuditor` ([ADR-0126](./0126-a-model-for-every-helper-role.md)).
5. **The packet sets claims beside evidence:** the end of the conversation, the plan and its steps, the log of what tools ran, the changed files, the decision records touched, the freshness of the graph and the CI status of this commit. It does not include the session's own summary of itself as evidence.
6. **The graph is evidence only when it is newer than the newest change.** With a stale or missing graph no structural finding may be raised; the auditor recommends a refresh. "These callers were not updated" is strong evidence. "Nothing calls this" is weak, because calls by name, reflection and configuration are not in the graph, and is reported as a question.
7. **CI:** a claim of shipped or verified work beside a red or running CI for this commit is a finding. A stale or unknown status is not.
8. **Findings** have a class (claim-gap, shipped-red, drift, reinterpretation, repetition, unreconciled, blast-radius), a severity (info, warn, high), the claim, the evidence and one suggested next step. A finding without both a claim and its evidence is left out. A clean report is a valid result, and something the user deferred on purpose is not a finding.
9. **The report goes to the user.** The engine writes it to `.marvin/audits/` in the project; the auditor has no tool to write it. It is never put into the audited session.
10. **No authority.** The auditor cannot block a turn, a commit, a close or a release, and instructs nobody. The user may dismiss a finding, park it in the backlog, or have the session work on it. *Work on It* switches to Plan mode and asks for a plan first. Nothing is parked by itself.
11. **It also reviews the supervisor** ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §7), over a time window of the supervisor's ledger set against the transcripts of the tabs. This request needs the supervisor's capability token. The classes are `ungrounded`, `overreach`, `loop` and `consent`. Code collects the leads and the model confirms or drops them. Acts under a mandate ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)) are checked by code against that mandate, and those findings reach the user even when the model fails.
12. **The supervisor never sees its review.** The report is private in the supervisor's data folder, and goes to the user only.

A finding a rule could detect belongs in a rule, not in the auditor.

## Consequences

- An audit costs money only when the user asks for one, and nothing is audited unless they do.
- The auditor can be wrong. Its findings are prompts to look, which is why nothing acts on them by itself.
- It sees the end of a long session, not all of it.
- The review of the supervisor is started in its workspace, with **Check These Decisions…**.
- The prompt defines `shipped-red`, but the list of classes in its output format leaves it out.

## Where it is enforced

- `rust/practice/loop/src/audit.rs`: `disallowed_tools`, `build_packet`, `graph_freshness`, `run`, `persist`; tests in `rust/practice/loop/tests/audit.rs` (`an_audit_can_read_and_nothing_else_and_its_report_stays_in_the_project`).
- `rust/practice/loop/src/audit_supervisor.rs`, `audit_mandates.rs`: the review of the supervisor.
- `rust/practice/loop/texts.json` (`auditorPrompt`, `supervisorAuditorPrompt`): points 6 to 8 are instructions to the model; no code checks a finding for them.
- `rust/app/src/turn/practice.rs` (`post_audit`): the route and its token check.
- `macos/MARVIN/ChatPreviewView.swift` (`runSessionAudit`, `auditFindingCard`), `macos/MARVIN/CommandRegistry.swift` (`run.auditSession`).

## Alternatives not taken

- **The auditor as a subagent of the session.** The session would start and brief its own reviewer.
- **A model without tools, packet in and report out.** It could not check a claim against the files.
- **An audit after every turn.** Cost, and a standing overseer in all but name.
