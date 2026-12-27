# Quickstart

From install to a first chat turn.

## Install with Homebrew

The cask installs `MARVIN.app` into `~/Applications/`, with Node and the sidecar
bundled inside the app. You need macOS 14 or later and no development tools.

```bash
brew tap RobertIlisei/marvin
brew install --cask marvin-ai
```

The cask token is **`marvin-ai`** (not `marvin`, which would collide with
the unrelated "Amazing Marvin" cask on the homebrew-cask main tap).

### First launch — one-time Gatekeeper step (macOS 26+)

MARVIN is ad-hoc signed (no paid Apple Developer Programme membership).
On macOS 26 (Tahoe) this means the first Finder launch fires the
"Apple could not verify..." dialog, and you whitelist the bundle once
through System Settings. After that, MARVIN launches normally for the
life of the install. Step by step:

1. Double-click `MARVIN.app` (Finder, Spotlight, or Launchpad).
2. macOS shows **"Apple could not verify MARVIN.app is free of malware..."** — click **Done**. *Do not* click "Move to Bin".
3. Open **System Settings → Privacy & Security**, scroll to the **Security** section near the bottom.
4. Find the line **"MARVIN.app was blocked from use..."** and click **Open Anyway**.
5. Authorize with Touch ID or your password. MARVIN launches and the bundle is whitelisted permanently.

Why this exists: macOS 26 enforces a stricter Gatekeeper check on
non-notarized apps. Apple removed the right-click → Open shortcut that
worked on macOS 15 and earlier; the System Settings click-through is
now the only way through for ad-hoc-signed apps. See
[ADR-0027](../decisions/0027-macos-26-gatekeeper-user-applications.md)
for the full empirical detail. Notarization (Phase 3 of
[ADR-0026](../decisions/0026-release-artefact-signing-minisign.md))
would remove this popup entirely; it's blocked on a paid Apple
Developer ID.

### Upgrades and uninstall

| Action | Command |
|---|---|
| Upgrade | `brew upgrade --cask marvin-ai` |
| Uninstall | `brew uninstall --cask marvin-ai` |
| Uninstall + wipe data (`~/.marvin/`, logs, prefs) | `brew uninstall --cask marvin-ai --zap` |

Upgrades skip the Gatekeeper dance — the whitelist persists across
versions for a given install.

## 1. Add a credential

If you are signed in to Claude Code on this Mac (`claude auth login`), MARVIN
uses that login and you can go to step 2. Read
[what Anthropic says about it](../security/credentials.md#using-your-claude-code-login)
first.

To use an API key, open MARVIN ▸ Settings ▸ Authentication. Choose **Anthropic API key**, pick the
provider (Anthropic or OpenRouter), paste the key and save.
A sidecar started from a terminal can also use `ANTHROPIC_API_KEY`; an app
opened from the Dock does not see your shell's exports. See
[Credentials](../security/credentials.md).

To check it:

```bash
curl -s http://localhost:3030/api/health | jq '{ok, auth, model, version}'
```

## 2. Open a project

Press ⌘O and choose a folder. A git repository is best: new tabs then work on
their own branch.

## 3. Send a message

Type and press Return (Shift+Return for a new line).

- In a git repository the tab gets its own worktree and branch on the first
  message. Closing the tab asks whether to merge, keep or discard. See
  [Worktrees](../guides/worktrees.md).
- The default permission strategy is **auto-approve**. Switch to **asks first**
  to review each edit. See [Confirm gate](../concepts/confirm-gate.md).
- The default mode is **Agent**. Use **Plan** to approve an approach first, or
  **Ask** for read-only questions. See [Workflows](../guides/workflows.md).

## 4. Optional extras

```bash
uv tool install "graphifyy[mcp]"      # knowledge graphs
npx playwright install chromium       # browser automation
```

Skills: use the **Skills** pane to add them. See
[Skills and plugins](../guides/plugins-and-skills.md).

## Build from source

```bash
git clone https://github.com/RobertIlisei/MARVIN.git ~/marvin
cd ~/marvin
bin/marvin install-macos-app
```

This needs Node 22 or later, pnpm, and Xcode or the Command Line Tools. See
[Local setup](../development/local-setup.md).

## If something goes wrong

| Symptom | Fix |
|---|---|
| `auth.mode` is `"none"` | Sign in with `claude auth login`, or add a key in Settings ▸ Authentication |
| The engine stays offline | Press **Restart engine**, then read `~/Library/Logs/MARVIN/sidecar.log` |
| Port 3030 in use | Quit the other MARVIN or sidecar |
| Browser automation fails | `npx playwright install chromium` |

More in [Troubleshooting](../guides/troubleshooting.md).
