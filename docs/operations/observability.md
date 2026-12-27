# Observability

What MARVIN records, where to look, and what it does not send.

## On disk

| What | Where |
|---|---|
| Session transcripts: every agent event, confirm card and turn result | `~/.marvin/sessions/<projectId>/<sessionId>.jsonl` |
| Cost ledger | `~/.marvin/cost-tracker.json` |
| Supervisor ledger | `~/.marvin/supervisor/<projectId>/` |
| Auto-approved edits and commands | `<project>/.marvin/auto-audit.jsonl` |
| Sidecar log | `~/Library/Logs/MARVIN/sidecar.log` (app), `.marvin/dev.log` (`bin/marvin start`) |

The sidecar log rotates when it passes 10 MB.

## In the app

The Sessions pane shows every tab's state. The status bar shows the project,
context use, subagents, background activity and cost. The activity popover
shows the tail of the auto-approval audit.

## What MARVIN does not do

MARVIN has no analytics or crash reporting of its own. It makes other outbound
calls: the model API, a daily update check and the ones you ask for. The full
list is in [Data flow](../security/data-flow.md).

## Optional Honeycomb export

If a Honeycomb config is present, MARVIN sets the OpenTelemetry variables for
the Claude Code CLI it runs, and the CLI sends **metrics and logs** to
Honeycomb. Traces are not sent. With no config, MARVIN sets none of them.

The config is read in this order:

1. `HONEYCOMB_API_KEY` and `HONEYCOMB_ENVIRONMENT` (optional
   `HONEYCOMB_DATASET`, `HONEYCOMB_API_URL`).
2. `<project>/.marvin/honeycomb.json`.
3. `~/.marvin/honeycomb.json`.

```json
{ "apiKey": "hcbik_…", "environment": "prod", "dataset": "claude-code" }
```

The native app has no settings screen for this. Write the file, or use
`/api/honeycomb/config`. Keep the file at mode `0600` and out of git. The API
never returns the full key.

If `OTEL_EXPORTER_OTLP_HEADERS` is already set in the environment, MARVIN leaves
all OpenTelemetry variables alone.

The export includes data about your tool calls. Turn it on only if that may
leave your machine.

## Debugging a turn

1. Read the end of the session's `.jsonl`.
2. Look for `confirm.request`, `confirm.decision` and `turn.error` lines.
3. Read the sidecar log for runtime errors.
4. Check `/api/health`. Fix `ok: false` first.

## Related

- [Sessions](./sessions.md)
- [Health checks](./health.md)
- [Cost tracking](./cost-tracking.md)
