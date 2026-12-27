# Data flow

What leaves your machine when MARVIN runs.

MARVIN has no server of its own and no analytics or crash reporting. It does
make outbound calls. This page lists them.

## Topology

```
MARVIN.app (SwiftUI) ── HTTP/SSE, loopback ──▶ sidecar on 127.0.0.1:3030
                                                   │
                                                   ├─ files, git, shell  (your user)
                                                   ├─ Claude Code CLI ──▶ model provider
                                                   └─ other calls below
```

## Outbound calls

| Destination | When |
|---|---|
| `api.anthropic.com` | Turns, subagents and the model list, with an Anthropic key |
| `openrouter.ai` | The same with an OpenRouter key, through a local proxy; also credit and key usage |
| `api.github.com` | The app checks for a new release about once a day. Anonymous. Nothing is installed automatically. |
| Git hosts you name | Installing or updating a skill or plugin |
| Your git remotes | When you push, pull or fetch, or ask MARVIN to |
| Any site | `WebFetch`, `WebSearch`, commands MARVIN runs, the preview pane |
| Whatever a plugin's MCP server talks to | When you enable that plugin for a project |
| Honeycomb | Only if you add a Honeycomb config. See [Observability](../operations/observability.md). |

The Claude Code CLI that runs each turn follows its own network and telemetry
defaults. MARVIN does not change them. See Anthropic's documentation for what it
sends.

## What goes to the model provider

- MARVIN's instructions and project context: your instruction files
  (`CLAUDE.md`, `AGENTS.md`), status and README files, recent ADR titles, memory
  and backlog indexes. See [Isolation contract](../concepts/isolation-contract.md).
- Your messages and the conversation so far.
- Tool calls and their results: file contents, diffs, command output, search
  results.
- Images and files you attach.

Some model calls happen outside a chat turn, for example commit message
suggestions, the session auditor, project skill discovery and practice rule
drafting. They send the material that job needs.

**If MARVIN reads a secret, the secret is sent.** There is no hard block on
reading `.env` or key files. Keep secrets out of the project folder, or in
files MARVIN has no reason to open.

## What stays local

- Session transcripts, the cost ledger, the project list, practice data and
  supervisor ledgers under `~/.marvin/`.
- Project files under `.marvin/`. Note that they are read into prompts when
  relevant.
- App preferences.
- Code graphs. Building a code graph is local AST parsing. The optional semantic
  `/graphify` pass uses a model.

## Git credentials are inherited, never handled

The Source Control panel's push, pull and fetch
([ADR-0013](../decisions/0013-git-remote-ops-and-credentials.md)) run `git` with
your environment and `GIT_TERMINAL_PROMPT=0`. Your credential helper and SSH
agent answer. MARVIN does not store git credentials, prompt for them, or write
them into remote URLs. If a remote call fails for lack of a credential, fix it
in your shell.

## Related

- [Credentials](./credentials.md)
- [Tool permission policy](./tool-policy.md)
- [Storage layout](../reference/storage.md)
