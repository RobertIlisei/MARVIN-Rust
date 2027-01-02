# Environment variables

All environment variables are optional. The app starts the engine with its own environment, so a variable reaches MARVIN only if the app process has it (for example when the app is started from a shell, or through `launchctl setenv`).

## Credentials and model

The Settings pane ("Authentication") writes a choice to `<MARVIN_DATA_DIR>/auth-config.json` (`0600`). When that file is present it wins over the credential variables below. See [Credentials](../security/credentials.md) and [`/api/auth/config`](./api.md#authentication).

| Variable | Default | Meaning |
|---|---|---|
| `ANTHROPIC_API_KEY` | — | Anthropic API key. |
| `MARVIN_USE_HOST_CREDENTIALS` | — | `1` forces the Claude CLI login on this machine. Unset, a CLI login found on disk is still used when no key or token is set. `0` keeps MARVIN off that login. |
| `CLAUDE_CODE_OAUTH_TOKEN` | — | A Claude CLI OAuth token. |
| `MARVIN_MODEL` | newest Opus | Default model when a request names none. |
| `MARVIN_COMMIT_MESSAGE_MODEL` | the `commitMessage` role, then the newest Haiku | Model for the "generate commit message" button. |
| `MARVIN_RUST_CLAUDE` | the installed Claude Code | For tests and development: full path of the one `claude` program that is used for everything. MARVIN then looks nowhere else, and it still has to be 2.1.354 or newer. Without it MARVIN [finds the installed one](../decisions/0073-claude-program-contract.md). |

## Paths and server

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_DATA_DIR` | `~/.marvin/` | Sessions, costs, project list and other per-user state. Must be a full path. |
| `MARVIN_PORT` | `3030` | The port. The installed app accepts only `3030`; another value stops the engine at the start with a message. |
| `CLAUDE_CONFIG_DIR` | `~/.claude` | Where MARVIN reads the Claude Code settings, to switch user plugins off. |
| `MARVIN_NODE` | the Node in the app, else `node` | Node that starts language servers for turns. |
| `SHELL` | `/bin/zsh` | Shell for the app's terminal tabs. |

The engine's own requests to the internet use the proxy variables (`HTTPS_PROXY` and the like) only with `NODE_USE_ENV_PROXY=1`. `NODE_EXTRA_CA_CERTS` names a file with more certificates to trust, for example a company's.

The app's terminal strips MARVIN's credentials (`ANTHROPIC_*` keys, `CLAUDE_CODE_OAUTH_TOKEN`, `HONEYCOMB_API_KEY`, `OTEL_EXPORTER_OTLP_HEADERS`, `MARVIN_DATA_DIR`, `MARVIN_APP_VERSION`) from the shell it starts. `MARVIN_APP_VERSION` is set by the app for the engine and reported by `/api/health`; do not set it yourself.

## Turns and gates

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_TIMEOUT_MS` | `600000` | Timeout for one-shot calls of the `claude` program (for example commit messages). Capped at `900000`. |
| `MARVIN_RESULT_WATCHDOG_MS` | `5000` | How long after its result a `claude` program may take to end before the turn is closed without it. |
| `MARVIN_BACKGROUND_DRAIN_MAX_MS` | `900000` | How long a turn waits for its background subagents to finish. |
| `MARVIN_CONFIRM_TIMEOUT_MS` | `300000` | How long a card that only `gated` raises waits before it is denied. `0` or negative disables it. Cards that `auto` raises too, and questions, have no timer. |
| `MARVIN_AUTO_COMPACT_WINDOW` | `400000` | Token window for automatic compaction, `200000` to `1000000`. |
| `MARVIN_DESIGN_HOOKS` | `enforce` | Design and practice gates: `enforce` (deny), `measure` (log only) or `off`. |
| `MARVIN_OUTPUT_GOVERNOR` | `enforce` | `off` disables the output governor. |
| `MARVIN_KEEP_AWAKE` | on | `0`, `false` or `off` stops `caffeinate` from holding the Mac awake during turns. |
| `MARVIN_CONTEXT_DETAIL` | `summary` | `full` records a detailed context breakdown. |

For every turn MARVIN sets `MARVIN_PROJECT_DIR` (the project folder) and `MARVIN_SESSION_ID`, so that commands and scripts can read them. It also limits subagents with `CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH` (`2`) and `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS` (`8`), unless they are already set.

## Files and worktrees

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_TREE_MAX_DEPTH` | `10` | File-tree walk depth. |
| `MARVIN_TREE_MAX_ENTRIES` | no limit | Optional entry ceiling for the file tree. |
| `RG_PATH` | `rg` | ripgrep binary for `/api/files/search`. |
| `MARVIN_WORKTREE_MIN_FREE_GB` | `10` | Free disk space required to create a session worktree. |
| `MARVIN_WORKTREE_RUNNING_STALE_HOURS` | `24` | After this, a worktree still marked running is treated as stale. |
| `MARVIN_GIT_PROBE_TIMEOUT_MS` | `5000`, for the uncommitted files `3000` | How long a git question about a worktree may take. |

MARVIN sets `MARVIN_PORT_BASE` and `MARVIN_PORT_COUNT` for turns in a tab's worktree. See [Worktrees](../guides/worktrees.md#ports-each-tab-has-ten).

## Knowledge graph (graphify)

| Variable | Default | Meaning |
|---|---|---|
| `GRAPHIFY_BIN` | the newest one in the usual folders and on `PATH` | Path to the `graphify` binary. |
| `GRAPHIFY_MAX_WORKERS` | half the cores, 2 to 6 | Worker processes per graph build. |
| `GRAPHIFY_REFRESH_MIN_INTERVAL_MS` | `600000`, for the document graph `60000` | Minimum gap between automatic refreshes of a project graph. It is stretched for slow builds. |
| `GRAPHIFY_WORKTREE_REFRESH_MIN_INTERVAL_MS` | `60000` | The same for a tab's worktree graph. |
| `MARVIN_GRAPH_REFRESH_MAX` | `1` | Graph refreshes that may run at once on the machine (1 to 4). |
| `MARVIN_GRAPH_REFRESH_MIN_FREE_PCT` | `30` | Skip a refresh below this share of available memory (5 to 90). |
| `MARVIN_GRAPH_INPROC_MAX_MB` | `400` | Largest graph file the engine parses in its own process (8 to 1024). At 400 MB the start of a turn takes about 1.4 s and 300 MB for it; six tabs together up to 4.5 s and 900 MB. |
| `MARVIN_KNOWLEDGE_GRAPH_SCRIPT` | found near the repo | Path to `build-knowledge-graph.py`. |
| `MARVIN_SLICE_PYTHON` | `python3` | Python used to slice a large graph for change impact. |
| `MARVIN_GRAPH_POSTGRES_DSN` | — | Default variable name the `graph_index_schema` tool reads a PostgreSQL connection string from. |

MARVIN sets `GRAPHIFY_NO_AUTO_REFRESH=1`, `GRAPHIFY_BACKEND=none` and `GRAPHIFY_NO_TIPS=1` for every graphify run that it starts: no change to your installed skill, no model, no advice in the output.

## Code navigation

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_CODE_NAV` | on | `off`, `0` or `false` stops MARVIN from giving turns a language server. A list of names, separated by commas, offers only these. |
| `MARVIN_CODE_NAV_MAX` | `4` | Language servers that may run at once. |
| `MARVIN_CODE_NAV_IDLE_MS` | `600000` | An idle language server is stopped after this. |

See [Code navigation](../guides/code-navigation.md).

## Honeycomb / OpenTelemetry

Honeycomb can also be configured per project in `<cwd>/.marvin/honeycomb.json` (see [the API](./api.md#honeycomb-telemetry)). Environment variables win, and both `HONEYCOMB_API_KEY` and `HONEYCOMB_ENVIRONMENT` must be set for them to count.

| Variable | Default | Meaning |
|---|---|---|
| `HONEYCOMB_API_KEY` | — | Ingest key. |
| `HONEYCOMB_ENVIRONMENT` | — | Environment name. |
| `HONEYCOMB_DATASET` | `claude-code` | Dataset name. |
| `HONEYCOMB_API_URL` | `https://api.honeycomb.io` | API host, for example `https://api.eu1.honeycomb.io`. |

When Honeycomb is configured, MARVIN sets `CLAUDE_CODE_ENABLE_TELEMETRY` and the `OTEL_*` variables (metrics and logs over OTLP `http/protobuf`) for the `claude` program. If `OTEL_EXPORTER_OTLP_HEADERS` is already set, MARVIN leaves the whole OTEL setup alone, so you can point it at your own collector.

## Building MARVIN

| Variable | Used by |
|---|---|
| `MARVIN_BUILD_LOCK` | `scripts/build-rust-app.sh`: a file that makes several builds take turns |
| `MARVIN_SNAPSHOT_*` | The app draws its screens to PNG files and exits. See [Testing](../development/testing.md#screens). |

Variables of the development app and of an engine started by hand (`MARVIN_RUST_*`) are in [Local setup](../development/local-setup.md#the-engine-alone).

## Related

- [Credentials](../security/credentials.md): how credentials are detected.
- [Storage layout](./storage.md): files and app preferences.
- UI choices such as theme, permission mode and models are app preferences, not environment variables. See [Storage layout](./storage.md#app-preferences-userdefaults).
