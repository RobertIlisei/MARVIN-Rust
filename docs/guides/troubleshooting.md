# Troubleshooting

Common issues, probable causes, fixes. Ordered by "how often it happens in practice."

> **Log paths.** The app runs the sidecar itself and writes its output to
> `~/Library/Logs/MARVIN/sidecar.log`. A sidecar started with
> `bin/marvin start` logs to `.marvin/dev.log` in the MARVIN checkout.

## MARVIN.app won't launch — "Apple could not verify..."

**Symptom (macOS 26 / Tahoe):** double-clicking `MARVIN.app` in
`~/Applications` pops a dialog: *"Apple could not verify "MARVIN.app"
is free of malware that may harm your Mac or compromise your privacy."*
Buttons offered are **Done** and **Move to Bin** — there is no
"Open" button and right-click → Open does nothing.

**Cause:** MARVIN is ad-hoc signed (no paid Apple Developer Programme
membership). On macOS 26 Apple removed the right-click → Open shortcut
that worked on earlier macOS versions; ad-hoc apps must be whitelisted
once through System Settings.

**Fix (one time, persists across upgrades):**

1. Click **Done** on the popup (not Move to Bin).
2. Open **System Settings → Privacy & Security**, scroll to the **Security** section.
3. Find **"MARVIN.app was blocked from use because it is not from an identified developer"** and click **Open Anyway**.
4. Authorize with Touch ID or your password. MARVIN launches and the bundle is whitelisted for the life of the install.

If you don't see the "MARVIN.app was blocked..." line, double-click
the app first to register the block, then check Privacy & Security
within 30 seconds.

See [ADR-0027](../decisions/0027-macos-26-gatekeeper-user-applications.md)
for the technical detail (path-specific kernel-level Gatekeeper kill
that motivated the `~/Applications` install location).

## MARVIN.app dies at 32 KB RSS in `/Applications`

**Symptom (macOS 26):** Double-click `MARVIN.app` in `/Applications/`,
the process briefly appears in Activity Monitor at ~32 KB RSS, then
vanishes. No dialog, no log, no UI window.

**Cause:** macOS 26 kernel-kills ad-hoc-signed bundles launched from
`/Applications/` regardless of signature state. This is path-specific
— the same bundle launched from `~/Applications/` runs normally.

**Fix:** uninstall + reinstall via the current cask, which targets
`~/Applications/`:

```bash
brew uninstall --cask marvin-ai
brew install --cask marvin-ai
```

If you installed from source: `bin/marvin install-macos-app` (post
v0.1.12) installs to `~/Applications/` automatically and migrates
the legacy `/Applications/MARVIN.app` away. Pull and rerun:

```bash
cd ~/marvin && git pull
bin/marvin install-macos-app
```

The empirical detail (same bundle, three paths, two outcomes) lives
in [ADR-0027](../decisions/0027-macos-26-gatekeeper-user-applications.md).

## "Engine restarting" or "engine stopped"

The engine is the Node sidecar. If it stops on its own, the app starts it again
with growing delays, up to 8 attempts. A process that stays up for a minute
resets the count. The status pip shows the attempt. When the attempts are used
up, the offline screen offers **Restart engine**.

- A turn that was running when the engine stopped is marked interrupted. It is
  not resumed for you.
- A sidecar that hangs is not detected. Quit and reopen MARVIN.
- While the app runs, it takes port 3030 back before each start, so
  `bin/marvin stop` is undone after about a second.

The cause is usually at the end of `~/Library/Logs/MARVIN/sidecar.log`. See
[ADR-0142](../decisions/0142-the-app-restarts-its-engine.md).

## MARVIN won't take a turn

**Symptom:** you send a message and nothing happens, or you get an immediate error.

```bash
curl -s http://localhost:3030/api/health | jq .
```

| Output | Fix |
|---|---|
| `ok: false`, `auth.mode: "none"` | Sign in with `claude auth login`, paste an API key in Settings ▸ Authentication, or set `ANTHROPIC_API_KEY`. See [Credentials](../security/credentials.md). |
| `binaryNote` set | No `claude` command is installed. Chat works without it; only drafting a commit message needs one. Install it, or set `MARVIN_CLAUDE_BIN`. |
| `ok: true` but the turn fails or hangs | Read the sidecar log. Common causes are no network and API rate limits. |

## Port 3030 already in use

```bash
lsof -iTCP:3030 -sTCP:LISTEN
```

It is usually another MARVIN sidecar. Stop it with `bin/marvin stop`, or quit the
other copy of the app.

## The model list shows a fallback

The live model list could not be fetched with the configured key: no key, a
revoked key, or no network. Check Settings ▸ Authentication and
`curl -s localhost:3030/api/health | jq .auth`. The built-in fallback list still
works.

## A tab is refused: "worktree could not be created"

Usually the disk floor (10 GB by default) or a repository `git worktree add`
cannot handle. See [When a worktree cannot be made](./worktrees.md#when-a-worktree-cannot-be-made--the-tab-is-refused-not-shared).

## A session opens with an empty transcript

```bash
ls -la ~/.marvin/sessions/<projectId>/
head ~/.marvin/sessions/<projectId>/<sessionId>.jsonl
```

An empty file means no turn was recorded. A file with a `turn.user` line and no
`cli.event` lines usually means the first turn failed before any output.

## File tree is empty or "Permission denied"

The project folder is not readable by your user, or macOS has not granted MARVIN
access to it. Check `ls -la <project>` and System Settings ▸ Privacy & Security ▸
Files and Folders.

## Browser automation fails

`npx playwright …` reports that Chromium is missing:

```bash
npx playwright install chromium
```

Once per machine.

## The graph tools find nothing

No graph has been built for the project yet. MARVIN builds it in the background
after a turn. To build it by hand, run in the project folder:

```bash
graphify . --code-only
```

The `graphify` CLI must be installed. See
[Graphify integration](../concepts/graphify-integration.md).

## Turn costs are higher than expected

- Start a new tab for a new task. Long sessions re-read more context.
- Lower the effort, or pick a cheaper executor and keep a strong advisor.

See [Cost tracking](../operations/cost-tracking.md).

## Something else

Open an issue at <https://github.com/RobertIlisei/MARVIN/issues> with:

- `/api/health` output (remove the credential hint).
- The last lines of `~/Library/Logs/MARVIN/sidecar.log`.
- What you did and what you expected.

Check what you paste. Logs and transcripts can contain your code.

## Related

- [Credentials](../security/credentials.md)
- [Health checks](../operations/health.md)
- [Sessions](../operations/sessions.md)
- [Cost tracking](../operations/cost-tracking.md)
