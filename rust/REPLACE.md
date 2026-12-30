# MARVIN with the Rust engine in place of Node (RUST-015)

`scripts/build-rust-app.sh --replace` builds `macos/build-replace/MARVIN.app`:
MARVIN's window, name, bundle id `net.marvin.macos`, icon, port 3030, data
folder `~/.marvin`, logs (`~/Library/Logs/MARVIN/sidecar.log`) and settings
(the same `UserDefaults` domain, so window layout and open tabs carry over).
Inside it is `marvin-engine` where `sidecar/server.js` was. It installs nothing.

The separate app "MARVIN Rust" (RUST-013) is still built by the same script
without `--replace`. What it kept in `~/.marvin-rust` does not move over.

## Settings from the environment

The engine gets what the Node engine got: the app's whole environment, so
`MARVIN_*` settings made with a login item (`launchctl setenv`) still work.

| Variable | In this build |
|---|---|
| `MARVIN_DATA_DIR` | honoured, as by the normal MARVIN; default `~/.marvin`; must be a full path |
| `MARVIN_PORT` | must be 3030 or unset |
| `MARVIN_CLAUDE_BIN` | passed on as set; turns run `Resources/claude`, as Node ran the SDK's own |
| `MARVIN_NODE` | as set, else the bundle's `Resources/node` |
| `MARVIN_PORT_BASE`, `MARVIN_PORT_COUNT` | not passed on: the engine gives each tab its own |
| `MARVIN_RUST_*` | not passed on; the app sets its own |

`NODE_ENV=production` and `HOSTNAME`, which the app set for its Node server and
which its turns inherited, are not set.

The five skills the commit gate asks for are in `Resources/skills`; the engine
finds them from its working folder, `Resources`.

Preferences: same bundle id, so the same `UserDefaults` domain. This build
compiles what the normal one does except under `MARVIN_RUST_REPLACES`, and no
key (open tabs per project, window layout, settings) is read or written there
(tested in `MARVINTests`).

## Switching to it

1. Build it, and keep a copy of the installed app:
   `cp -R ~/Applications/MARVIN.app ~/Applications/MARVIN-TypeScript.app.keep`
   (rename the copy so that it does not end in `.app`, or macOS may open it).
2. Quit MARVIN. Stop `bin/marvin start` or `pnpm dev` if one runs. If you
   installed with `--launchd`, unload the agent first:
   `launchctl unload ~/Library/LaunchAgents/net.marvin.desktop.server.plist`
   and remove that file; it starts the Node engine at every login.
3. With MARVIN closed, copy the data folder. The copy shares its blocks with the
   original, so it is made in moments and takes hardly any space at first:

   ```sh
   [ -e ~/.marvin-before-switch ] || /bin/cp -cRp ~/.marvin/ ~/.marvin-before-switch
   ```

   With `MARVIN_DATA_DIR` set, copy that folder.
   The copy holds every conversation and, if one was saved, the API key: keep it
   on this Mac.
4. Replace `~/Applications/MARVIN.app` with `macos/build-replace/MARVIN.app`.
5. Open it.

Delete the copy when going back is no longer wanted. It grows as `~/.marvin`
changes.

## Going back to the TypeScript MARVIN

Both engines read and write the same files in `~/.marvin` and in each project's
`.marvin/`, so everything done since the switch is there after going back, and
`~/.marvin-before-switch` is **not** put back. But 1.4.7 writes only the fields
it knows. The next time it writes one of these files, this is gone from it:

| File | What is lost |
|---|---|
| `supervisor/<project>/state.json` | a charter's text after 4,000 characters |
| `supervisor/<project>/queue.json` | entries the supervisor approved under a mandate |
| `supervisor/<project>/merge.json` | every standing merge after the first, and the groups, conflict scripts and other lines of the first |
| a project's `.marvin/backlog/*.md` | `ready`, its reason, and what a pulled tab proposed |

Conversations, plans, memory and costs lose nothing.

1. Quit MARVIN, and check that nothing is left on the port:
   `lsof -nP -iTCP:3030 -sTCP:LISTEN` prints nothing.
2. Copy the data folder as it is now, to have the supervisor's three files when
   you switch again: the command of step 3 above, with `~/.marvin-before-return`
   as the name.
3. Swap the app: move the Rust one away and put the kept TypeScript app (1.4.7)
   back as `~/Applications/MARVIN.app`. Without a kept copy, from a checkout of
   the TypeScript version: `MARVIN_REPLACE_RUST_ENGINE=1 bin/marvin
   install-macos-app` (without the variable it refuses to overwrite a Rust one).
4. Open it.

### When a copy is used

Always with MARVIN closed.

| Case | What to do |
|---|---|
| Going back, everything works | nothing; the copies are not needed |
| One file is damaged or has lost something | put back that file alone from the newer copy that still has it |
| Switching again after a return | from `~/.marvin-before-return`, take the supervisor's files of the table above, unless you changed them meanwhile. A backlog item is not in the copy: mark it ready again |
| The whole folder is unusable | `mv ~/.marvin ~/.marvin-unusable`, then `/bin/cp -cRp ~/.marvin-before-switch/ ~/.marvin`. Every conversation, cost and setting since the switch is then only in `~/.marvin-unusable` |

`supervisor/token` in a copy opens nothing: an engine makes a new one at every
start.

`~/.marvin/engine.lock` and `~/.marvin/app-engine.json` are the Rust side's own.
Node does not read them; they may stay.

## One engine over `~/.marvin`

Before it writes anything, the Rust engine asks whether something answers on
3030 (IPv4 or IPv6), binds the port, and only then takes `engine.lock`. The
TypeScript engine leaves no lock of its own, so the port is what tells.

| Order | What happens |
|---|---|
| Node engine runs, then the Rust build is opened | The app says the port is in use and quits. It stops nothing. Nothing in `~/.marvin` is written. |
| Rust build runs, then `bin/marvin start` / `pnpm dev` | They bind 127.0.0.1:3030 and fail; `bin/marvin` says so before trying. |
| Rust build runs, then an old TypeScript **app** is opened | The old app kills whatever listens on 3030 (ADR-0035): SIGTERM, SIGKILL 1.5 s later. That ends the Rust engine, possibly in the middle of writing a turn. The Rust app's restarts of its engine are then refused. The two never serve together, but **do not do this**: quit first. |

Not detected: a Node engine that somebody started on **another** port over the
same `~/.marvin`.

## `#if MARVIN_RUST` in `macos/`, site by site

The replacing build is compiled with `MARVIN_RUST_REPLACES` and **without**
`MARVIN_RUST`, so a site keeps the normal branch unless the right column says
otherwise. Building with both is a compile error.

| File (`macos/`) | Separate app | Replacing build |
|---|---|---|
| `MARVINLogic/RustApp.swift` | its port, data folder, copies, texts, environment | not compiled; `RustEngine.swift` holds what both need |
| `MARVINLogic/RustEngine.swift` (new) | finds the bundled `claude`, `PATH` | also: the engine's environment, data folder, port probe |
| `MARVINLogic/ProjectOwnership.swift` | refuses the normal MARVIN's projects | not compiled: a marked project opens like any other |
| `MARVINLogic/EngineRecord.swift` | records and stops its own engine | **same** |
| `MARVINLogic/EngineSupervisor.swift` | `processID` for the record | **same** |
| `MARVINLogic/SupervisorPresentation.swift` | paths under `~/.marvin-rust` | normal: `~/.marvin` |
| `MARVINLogic/CommandSandboxSetting.swift` | `sandbox.json` in its folder | normal |
| `MARVIN/SidecarManager.swift`, supervisor, start, stop, payload check | spawns `marvin-engine`, 20 s to stop, never kills by port | **same**, with the normal port, data folder and environment, and the bundle's `node` |
| `MARVIN/SidecarManager.swift`, log path | `Logs/MARVIN Rust/engine.log` | normal: `Logs/MARVIN/sidecar.log` |
| `MARVIN/SidecarManager.swift`, `reclaimPort`, Node's `makeProcess` | not compiled | not compiled |
| `MARVIN/ServerConfig.swift` | port 3130 | normal: 3030 |
| `MARVIN/RustAppViews.swift` | shared-settings note, copy offer | not compiled |
| `MARVIN/SkillsPane.swift`, `MARVIN/PaneLibrary.swift` | add, install, update, build actions hidden | normal: all there |
| `MARVIN/UpdateService.swift` | never checks, says so | normal (below) |
| `MARVIN/AboutView.swift`, `ContentView.swift` (title, offline screen) | "MARVIN Rust" | normal |
| `MARVIN/StatusBarController.swift` | "R" beside the icon | normal |
| `MARVIN/SettingsView.swift` | its data folder, login-item text | normal |
| `MARVIN/AuthSettingsSection.swift` | `~/.marvin-rust` in the texts | normal |
| `MARVIN/ProjectsService.swift` | offers a copy of a foreign project | normal |
| `MARVIN/ChatPreviewView.swift`, `MemoryLog.swift` | skip foreign projects | normal |
| `MARVIN/ChatAttachments.swift` | attachments in its folder | normal |
| `MARVIN/CrashDiagnostics.swift`, `CommandPaletteSheet.swift` | its logs folder | normal |
| `MARVIN/StartupViews.swift` | offers no `bin/marvin start` | normal |
| `MARVINTests/main.swift` | its own suite | the normal suites, and one for `RustEngine` |

**Update check.** The normal build asks GitHub for the latest release. The
repository is private, so the answer is a 404 and nothing is shown, also for
"Check for Updates". The replacing build does exactly the same.

## Outside the app: what expected the Node engine

| What | What it needs | Here |
|---|---|---|
| `bin/marvin install-macos-app`, `/rebuild-app` | builds and installs the **Node** app over `~/Applications/MARVIN.app` | now refuses over a Rust one unless `MARVIN_REPLACE_RUST_ENGINE=1` |
| `net.marvin.desktop.server` LaunchAgent (`--launchd`) | runs `pnpm start` on 3030 at login | unload and remove it (above); the bundled install already does |
| `Resources/node` | code navigation's launcher, plugin MCP servers, `node` in a turn | shipped in the replacing bundle, same pinned version, handed over as `MARVIN_NODE` |
| `Resources/sidecar/node_modules` | the SDK and its `claude` | gone; `claude` is `Resources/claude`, its size recorded in `Info.plist` |
| Playwright MCP | `npx` on `PATH` | unchanged: the bundle never had `npx`, it comes from Homebrew or nvm |
| `typescript` for code navigation | the project owner's own installation | unchanged |
| `bin/marvin status` / `start` | `/api/health`; the port owner's parent is the app | unchanged |
| `scripts/uninstall.sh` | stops whatever is on 3030, removes the app | unchanged, works for either |
| `rust/bench` | copies `Contents/Resources/sidecar` of an installed app as the original | does not work against a Rust bundle; use a TypeScript one |
| `.claude/hooks`, `scripts/hooks` | nothing of the bundle | unchanged |

Settings of your own outside this repository (a hook, an MCP entry or a script
that names `MARVIN.app/Contents/Resources/sidecar`) were not searched.

## Testing it

A debug build takes `MARVIN_RUST_TEST_PORT` in place of 3030; a release build
refuses to start when it is set. With a temporary `HOME` the data folder moves
with it (`rust/app/tests/replace.rs`).
