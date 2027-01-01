# Data flow

What leaves your machine when MARVIN runs.

MARVIN has no server of its own and no analytics or crash reporting. It does
make outbound calls. This page lists them.

## Topology

```mermaid
flowchart LR
    app["MARVIN app"] -- "HTTP on 127.0.0.1:3030" --> engine["marvin-engine"]
    engine --> local["Files, git, shell<br/>as your user"]
    engine --> claude["claude program"]
    claude --> provider(["Model provider"])
    engine --> other(["The other calls below"])
    app --> github(["GitHub: is there a new release?"])
    app --> npm(["npm registry: the claude program,<br/>when you choose Download"])
```

## Outbound calls

| Destination | When |
|---|---|
| `api.anthropic.com` | Turns, subagents and the model list, with an Anthropic key |
| `openrouter.ai` | The same with an OpenRouter key, through a local proxy; also credit and key usage |
| `api.github.com` | The app checks for a new release about once a day. Anonymous. Nothing is installed automatically. |
| `registry.npmjs.org` | Only in a MARVIN that you downloaded: Anthropic's package with the `claude` program, about 160 MB, when you choose Download. The request carries the app's name and version, as any download does, and no login. |
| Git hosts you name | Installing a skill or plugin; once a day a look whether the ones with a recorded source have a newer version. Only the Git request is sent, and Settings turns the look off. |
| Your git remotes | When you push, pull or fetch, or ask MARVIN to |
| GitHub, through your own `gh` | When you turn a backlog item into an issue, and when you audit a session (its CI runs) |
| Any site | `WebFetch`, `WebSearch`, commands MARVIN runs, the preview pane |
| Whatever a plugin's MCP server talks to | When you enable that plugin for a project |
| Honeycomb | Only if you add a Honeycomb config. See [Observability](../operations/observability.md). |

The `claude` program that runs each turn follows its own network and telemetry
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

- The engine listens on this Mac only and answers only to the names `localhost`,
  `127.0.0.1` and `[::1]`, so a web page cannot read it through a name of its own.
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
