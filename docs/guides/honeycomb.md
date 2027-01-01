# Honeycomb telemetry

MARVIN can send a turn's metrics and logs to Honeycomb. It takes the first of:

1. `HONEYCOMB_API_KEY` and `HONEYCOMB_ENVIRONMENT` in the environment,
2. `<project>/.marvin/honeycomb.json` (written by you, or through [the API](../reference/api.md#honeycomb-telemetry); the app has no screen for it),
3. `~/.marvin/honeycomb.json`.

Each turn reads the config of its own project. Nothing is written to the
engine's environment, so one project's key never reaches another's turns.

## A file that came with a repository

A project's `honeycomb.json` is not used when git tracks it, or when it (or
`.marvin/`) is a link out of the project: a committed file would send your
telemetry to the Honeycomb team of whoever wrote the repository. The next
source applies instead, and the config status says why. If the folder is a git
repository and git cannot answer, the file counts as tracked.

**Not covered:** a project downloaded as a zip or copied without its `.git`
folder. MARVIN cannot tell that its `honeycomb.json` came from elsewhere. Look
for the file before you work in such a folder.

The API key is only ever sent to `*.honeycomb.io` over HTTPS.
