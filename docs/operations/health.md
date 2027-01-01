# Health checks

One endpoint: `GET /api/health`. A snapshot of whether MARVIN can take a turn
and which version is serving. The engine listens on this Mac only.

```bash
curl -s http://127.0.0.1:3030/api/health | jq .
```

## Response

```
{
  ok: boolean;
  auth: {
    mode: "api-key" | "oauth" | "host-credentials" | "none";
    provider?: "anthropic" | "openrouter";
    credentialHint: string | null;
    error: string | null;
  };
  claudeBinary: string | null;  // the Claude Code that turns run
  claudeVersion: string | null; // for example "2.1.358"
  claudeNeeded: boolean | null; // true: no usable one; null: still being asked
  binaryNote: string | null;    // why there is none, and what helps
  model: string;          // used when a turn picks no model
  modelIsLive: boolean;   // true when `model` came from the live model list
  dataDir: string;
  version: string | null; // version of the app that started the engine
  memory: {
    rssMb: number;        // memory the engine holds, as Activity Monitor shows it
    uptimeMin: number;
    level: "ok";          // always; see below
    heapUsedMb: 0;
    heapLimitMb: 0;
    share: 0;
    levelSince: string;
  };
}
```

`ok` is true when a credential was found (`auth.mode` is not `none`).

- `claudeBinary` is found the same way as for a turn
  ([ADR-0073](../decisions/0073-claude-program-contract.md)), so it is the program
  that the next turn runs. The path is the one you know, such as
  `~/.local/bin/claude`, not the file it links to.
- `model` is the `MARVIN_MODEL` override, or else the newest Opus in the live
  model list, or else a built-in fallback. A live turn can use a different model:
  each tab picks its own.
- `version` is `null` for an engine that the app did not start.
- `memory.rssMb` is the figure to read: the physical footprint, read every 15
  seconds. `ps` shows less, because it leaves out what macOS compressed. The
  engine has no heap limit, so the heap fields are always `0` and `level` is
  always `ok`.

## What it does not check

- **Network.** It does not call the model API. With no network it still reports
  `ok: true`, and the turn fails.
- **Playwright.** Whether Chromium is installed is not probed.
- **Graphs.** Whether a project has a graph is not checked.
- **Disk.** The data directory is not tested for writing.

## The engine stopping

If the engine stops on its own, the app restarts it, up to 8 attempts
with growing delays. While it restarts, the health endpoint does not answer.
See [Troubleshooting](../guides/troubleshooting.md#engine-restarting-or-engine-stopped).

## Related

- [Credentials](../security/credentials.md)
- [Environment variables](../reference/env-vars.md)
- [HTTP API](../reference/api.md)
