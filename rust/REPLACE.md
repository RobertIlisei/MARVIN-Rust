# The engine inside MARVIN.app

`scripts/build-rust-app.sh --release` builds `macos/build-release/MARVIN.app`: bundle
id `net.marvin.macos`, port 3030, data folder `~/.marvin`, log
`~/Library/Logs/MARVIN/sidecar.log`. The engine is `marvin-engine` in the bundle. It runs
with `MARVIN_RUST_REPLACES=1` ([RUST-015](DECISIONS.md#rust-015-the-engine-of-marvin-itself)).
The script installs nothing.

`--replace` builds the same app in `macos/build-replace/`. The build without an
option is the development app
([RUST-013](DECISIONS.md#rust-013-marvin-rust-is-the-development-app)). What it keeps in
`~/.marvin-rust` does not move over.

## Settings from the environment

The engine gets the app's whole environment, so `MARVIN_*` settings made with
`launchctl setenv` work.

| Variable | What happens |
|---|---|
| `MARVIN_DATA_DIR` | used; default `~/.marvin`; must be a full path |
| `MARVIN_PORT` | must be 3030 or unset |
| `MARVIN_NODE` | as set, else the bundle's `Resources/node` |
| `MARVIN_PORT_BASE`, `MARVIN_PORT_COUNT` | not passed on: the engine gives each tab its own |
| `MARVIN_RUST_CLAUDE` | as set: for tests and development, the one `claude` program to use |
| other `MARVIN_RUST_*` | not passed on; the app sets its own |

All variables are in [Environment variables](../docs/reference/env-vars.md).

The skills that the commit gate asks for are in `Resources/skills`. The engine finds them
from its working folder, `Resources`.

## One engine over a data folder

Before it writes anything, the engine asks whether something answers on port 3030 (IPv4
or IPv6), binds the port, and only then takes `engine.lock`. When something answers, the
app says that the port is in use and quits. It stops nothing and writes nothing.

Not detected: a program without the lock that works on the same data folder behind another
port.

## Installing a build

1. Quit MARVIN.
2. Move `macos/build-release/MARVIN.app` to `~/Applications`, in place of the old one.
3. Open it.

To be able to go back, keep a copy of the old app under a name that does not end in
`.app`, and with MARVIN closed a copy of the data folder
(`/bin/cp -cRp ~/.marvin/ ~/.marvin-copy`). That copy holds every conversation and, if one
was saved, the API key: keep it on this Mac.

## Testing it

A debug build takes `MARVIN_RUST_TEST_PORT` in place of 3030; a release build refuses to
start when it is set. With a temporary `HOME` the data folder moves with it
(`rust/app/tests/replace.rs`).
