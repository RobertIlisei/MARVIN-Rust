# Per-project isolation contract

Starting a new project with MARVIN means starting from zero. No shared session history across projects, no inherited memory, no assumed services.

This is a contract, not just a default.

## The rule

- **The user picks a `workDir`** (File ▸ Open Project…). MARVIN's project context comes only from it. This is not a sandbox: a command you approve can read elsewhere.
- **Per-project state lives inside the project's own `workDir`** — knowledge graph, ADRs, memory log. It travels with the code, survives `git clone`, is visible in code review.
- **MARVIN's user-scoped data dir** (default `~/.marvin/`) holds only cross-project plumbing — session transcripts, cost ledger, registered-projects list, user config. Never project content.

## Why

Two failure modes this prevents:

### 1. Cross-project contamination
An assumption made while working on Project A ("we use RLS for tenant isolation") bleeding into Project B, where the decision was opposite. Solo-plus-AI projects typically collapse around month 3 when this kind of leakage accumulates.

### 2. Hardcoded project knowledge
Any specific user project's service names, realm ids, workflow conventions, ports, or stack choices getting baked into MARVIN's source. MARVIN is supposed to work the same way for a rocket-guidance solver as for a Next.js app.

See the [golden rules in AGENTS.md](../../AGENTS.md) — rule 6 is specifically "no hardcoded project knowledge."

## What lives where

### Inside the user's project `<workDir>/`

- `CLAUDE.md` / `AGENTS.md` — the project's instructions.
- `docs/adr/`, `docs/adrs/` or `docs/decisions/` — Architecture Decision Records.
- `.marvin/memory.md` + `.marvin/memory/` — durable facts, written by the `remember` tool.
- `.marvin/backlog/` — deferred work. See [Backlog](../guides/backlog.md).
- `.marvin/plans/`, `.marvin/plugins.json`, `.marvin/skills.json`, `.marvin/worktree.json`.
- `graphify-out/` — code and knowledge graphs. Usually git-ignored.

### Inside MARVIN's user data dir `~/.marvin/`

- `projects.json`, `active-project.json` — registered projects.
- `sessions/<projectId>/` — transcripts and per-tab metadata.
- `cost-tracker.json` — spend ledger.
- `practice/`, `supervisor/` — behaviour findings and supervisor ledgers, both keyed by project.
- `auth-config.json`, `role-models.json` — credentials and helper-role models.

`~/.marvin/` holds transcripts and ledgers about your projects, so it can contain
their code. It is not copied into other projects' context. `MARVIN_DATA_DIR`
moves it. See [Environment variables](../reference/env-vars.md).

## What goes into a session's context

[`buildProjectContext()`](../../sidecar/packages/project-context/src/index.ts)
builds a project block for the system prompt. The same prompt is used for the
whole session until it is compacted.

- **Project documents, whole:** instruction files (`CLAUDE.md` and/or
  `AGENTS.md`, with `@path` imports inside the project),
  `PROJECT_STATUS.md`, `BUSINESS_OVERVIEW.md`, `README.md`.
- **Indexes, a slice:** the 20 most recently changed ADR titles, the newest
  memory facts, the tail of the backlog index. MARVIN fetches the rest with
  its tools.
- **Graph header and lessons**, if a graph exists.
- **Reminders** for missing ADRs or memory, and a pending skill audit.
- **Infra probes:** off unless the project configures them.

Claude Code's own auto memory is off. Claude Code plugins are off unless
[enabled per project](../guides/plugins-and-skills.md#plugins). Your skills in
`~/.claude/skills/` are available.

## Switching projects

Opening another project changes the workspace of new turns. Their context is
built from that project's files.

## Fresh project = from zero

A project MARVIN has never seen has no graph, no ADRs and no memory. MARVIN does
not fill these from a template. They grow from real work.

## Related

- [ADR-0005 — per-project isolation](../decisions/0005-per-project-isolation.md) — the decision record.
- [ADRs + memory](./memory-and-adrs.md) — how the three layers compose.
- [Storage layout](../reference/storage.md) — the exact file structure.
- [Golden rules in AGENTS.md](../../AGENTS.md) — rule 4 (separate workspace) and rule 6 (no hardcoded project knowledge).
