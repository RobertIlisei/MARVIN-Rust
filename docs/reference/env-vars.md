# Environment variables

All environment variables are optional. The app starts the sidecar with its own environment, so a variable reaches MARVIN only if the app process has it (for example when the app is started from a shell, or through `launchctl setenv`).

## Credentials and model

The Settings pane ("Authentication") writes a choice to `<MARVIN_DATA_DIR>/auth-config.json` (`0600`). When that file is present it wins over the credential variables below. See [Credentials](../security/credentials.md) and [`/api/auth/config`](./api.md#authentication).

| Variable | Default | Meaning |
|---|---|---|
| `ANTHROPIC_API_KEY` | — | Anthropic API key. |
| `MARVIN_USE_HOST_CREDENTIALS` | — | `1` forces the Claude CLI login on this machine. Unset, a CLI login found on disk is still used when no key or token is set. `0` keeps MARVIN off that login. |
| `CLAUDE_CODE_OAUTH_TOKEN` | — | A Claude CLI OAuth token. |
| `MARVIN_MODEL` | newest Opus | Default model when a request names none. |
| `MARVIN_COMMIT_MESSAGE_MODEL` | the `commitMessage` role | Model for the "generate commit message" button. |
| `MARVIN_CLAUDE_BIN` | `claude` resolver | Absolute path to a Claude CLI binary. |

## Paths and server

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_DATA_DIR` | `~/.marvin/` | Sessions, cost tracker, project registry and other per-user state. |
| `MARVIN_PORT` | `3030` | Port the app and `bin/marvin` use. The app passes it to the sidecar as `PORT`. |
| `PORT` | `3030` | Port the sidecar listens on. |
| `CLAUDE_CONFIG_DIR` | `~/.claude` | Where MARVIN reads the Claude Code settings, to switch user plugins off. |
| `SHELL` | `/bin/zsh` | Shell for the app's terminal tabs. |

The app's terminal strips MARVIN's credentials (`ANTHROPIC_*` keys, `CLAUDE_CODE_OAUTH_TOKEN`, `HONEYCOMB_API_KEY`, `OTEL_EXPORTER_OTLP_HEADERS`, `MARVIN_DATA_DIR`, `MARVIN_APP_VERSION`) from the shell it starts. `MARVIN_APP_VERSION` is set by the app for the sidecar and reported by `/api/health`; do not set it yourself.

## Turns and gates

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_TIMEOUT_MS` | `600000` | Timeout for one-shot Claude CLI calls (for example commit messages). Capped at `900000`. |
| `MARVIN_RESULT_WATCHDOG_MS` | `5000` | How long after the SDK emits `result` before the turn is declared dead. |
| `MARVIN_BACKGROUND_DRAIN_MAX_MS` | `900000` | How long a turn waits for its background subagents to finish. |
| `MARVIN_CONFIRM_TIMEOUT_MS` | `300000` | Auto-deny window for a confirm card. `0` or negative disables it. AskUserQuestion cards have no timer. |
| `MARVIN_AUTO_COMPACT_WINDOW` | `400000` | Token window for automatic compaction, `200000` to `1000000`. |
| `MARVIN_DESIGN_HOOKS` | `enforce` | Design and practice gates: `enforce` (deny), `measure` (log only) or `off`. |
| `MARVIN_OUTPUT_GOVERNOR` | `enforce` | `off` disables the output governor. |
| `MARVIN_KEEP_AWAKE` | on (macOS) | `0`, `false` or `off` stops `caffeinate` from holding the Mac awake during turns. |
| `MARVIN_CONTEXT_DETAIL` | `summary` | `full` records a detailed context breakdown. |

## Files and worktrees

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_TREE_MAX_DEPTH` | `10` | File-tree walk depth. |
| `MARVIN_TREE_MAX_ENTRIES` | no limit | Optional entry ceiling for the file tree. |
| `RG_PATH` | `rg` | ripgrep binary for `/api/files/search`. |
| `MARVIN_WORKTREE_MIN_FREE_GB` | `10` | Free disk space required to create a session worktree. |
| `MARVIN_WORKTREE_RUNNING_STALE_HOURS` | `24` | After this, a worktree still marked running is treated as stale. |

## Knowledge graph (graphify)

| Variable | Default | Meaning |
|---|---|---|
| `GRAPHIFY_BIN` | `PATH` lookup | Path to the `graphify` binary. |
| `GRAPHIFY_MAX_WORKERS` | half the cores, 2 to 6 | Worker processes per graph build. |
| `GRAPHIFY_REFRESH_MIN_INTERVAL_MS` | `600000` | Minimum gap between automatic refreshes of a project graph. It is stretched for slow builds. |
| `GRAPHIFY_WORKTREE_REFRESH_MIN_INTERVAL_MS` | `60000` | The same for a tab's worktree graph. |
| `MARVIN_GRAPH_REFRESH_MAX` | `1` | Graph refreshes that may run at once on the machine (1 to 4). |
| `MARVIN_GRAPH_REFRESH_MIN_FREE_PCT` | `30` | Skip a refresh below this share of available memory (5 to 90). |
| `MARVIN_GRAPH_INPROC_MAX_MB` | `240` | Largest graph file the sidecar parses in its own process (8 to 1024). |
| `MARVIN_KNOWLEDGE_GRAPH_SCRIPT` | found near the repo | Path to `build-knowledge-graph.py`. |
| `MARVIN_SLICE_PYTHON` | `python3` | Python used to slice a large graph for change impact. |
| `MARVIN_GRAPH_POSTGRES_DSN` | — | Default variable name the `graph_index_schema` tool reads a PostgreSQL connection string from. |

## Diagnostics

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_HEAP_SNAPSHOT_AT` | off | A heap share from `0.5` to `0.85` at which the sidecar writes a heap snapshot (ADR-0140). |

## Honeycomb / OpenTelemetry

Honeycomb can also be configured per project in `<cwd>/.marvin/honeycomb.json` (see [the API](./api.md#honeycomb-telemetry)). Environment variables win, and both `HONEYCOMB_API_KEY` and `HONEYCOMB_ENVIRONMENT` must be set for them to count.

| Variable | Default | Meaning |
|---|---|---|
| `HONEYCOMB_API_KEY` | — | Ingest key. |
| `HONEYCOMB_ENVIRONMENT` | — | Environment name. |
| `HONEYCOMB_DATASET` | `claude-code` | Dataset name. |
| `HONEYCOMB_API_URL` | `https://api.honeycomb.io` | API host, for example `https://api.eu1.honeycomb.io`. |

When Honeycomb is configured, MARVIN sets `CLAUDE_CODE_ENABLE_TELEMETRY` and the `OTEL_*` variables (metrics and logs over OTLP `http/protobuf`) for the Claude CLI. If `OTEL_EXPORTER_OTLP_HEADERS` is already set, MARVIN leaves the whole OTEL setup alone, so you can point it at your own collector.

## Install and development scripts

| Variable | Default | Used by |
|---|---|---|
| `MARVIN_INSTALL_DIR` | `~/.marvin-app` | `scripts/install.sh` |
| `MARVIN_BRANCH` | `main` | `scripts/install.sh` |
| `MARVIN_SKIP_DEPS` | `0` | `bin/marvin`: `1` skips the dependency check |
| `MARVIN_BUNDLE_NO_SMOKE` | — | `scripts/bundle-sidecar.sh`: skips the smoke probe |
| `MARVIN_SNAPSHOT_*` | — | Developer-only: the app renders UI surfaces to PNG files and exits (see `macos/MARVIN/SurfaceSnapshot.swift`) |

## Related

- [Credentials](../security/credentials.md): how credentials are detected.
- [Storage layout](./storage.md): files and app preferences.
- UI choices such as theme, permission mode and models are app preferences, not environment variables. See [Storage layout](./storage.md#app-preferences-userdefaults).
