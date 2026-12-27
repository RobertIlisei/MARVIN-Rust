# Health checks

One endpoint: `GET /api/health`. A snapshot of whether MARVIN can take a turn,
which version is serving, and how full the engine's memory is.

The sidecar listens on `127.0.0.1:3030` only.

```bash
curl -s http://localhost:3030/api/health | jq .
```

## Response

```ts
{
  ok: boolean;
  auth: {
    mode: "api-key" | "oauth" | "host-credentials" | "none";
    provider?: "anthropic" | "openrouter";
    credentialHint: string | null;
    error: string | null;
  };
  claudeBinary: string | null;
  binaryNote: string | null; // set when no `claude` command is installed
  model: string;          // used when a turn picks no model
  modelIsLive: boolean;   // true when `model` came from the live model list
  dataDir: string;
  version: string | null; // app version that started this sidecar
  memory: {
    heapUsedMb: number;
    heapLimitMb: number;
    share: number;        // heapUsed / heapLimit
    level: "ok" | "warn" | "high" | "critical";
    rssMb: number;
    uptimeMin: number;
    levelSince: string;
  };
}
```

`ok` is true when a credential was found (`auth.mode` is not `none`). An
installed `claude` command is optional: chat uses the CLI bundled with MARVIN,
and only drafting a commit message needs an installed one.

- `model` is the `MARVIN_MODEL` override, or else the newest Opus in the live
  model list, or else a built-in fallback. A live turn can use a different model:
  each tab picks its own.
- `version` is `null` for a sidecar that the app did not start.
- `memory.level` is `warn` from 60 % of the heap limit, `high` from 75 %,
  `critical` from 90 %.

That installed binary can be overridden with `MARVIN_CLAUDE_BIN`.

## What it does not check

- **Network.** It does not call the model API. With no network it still reports
  `ok: true`, and the turn fails.
- **Playwright.** Whether Chromium is installed is not probed.
- **Graphs.** Whether a project has a graph is not checked.
- **Disk.** The data directory is not tested for writing.

## The engine stopping

If the sidecar process stops on its own, the app restarts it, up to 8 attempts
with growing delays. While it restarts, the health endpoint does not answer.
See [Troubleshooting](../guides/troubleshooting.md#engine-restarting-or-engine-stopped).

## Related

- [Credentials](../security/credentials.md)
- [Environment variables](../reference/env-vars.md)
- [HTTP API](../reference/api.md)
