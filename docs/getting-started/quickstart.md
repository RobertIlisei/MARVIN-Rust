# Quickstart

From the source to a first chat turn. There is no release to download yet, and `brew install` does not work.

## 1. Get the tools

- A Mac with Apple Silicon and macOS 14 or later.
- Xcode, [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`) and a stable [Rust toolchain](https://rustup.rs).
- `git`.
- [Claude Code](https://code.claude.com/docs/en/setup) 2.1.354 or newer, which runs the turns. You install it yourself, as Anthropic describes; MARVIN finds it.

## 2. Build and open MARVIN

```bash
git clone https://github.com/RobertIlisei/MARVIN-Rust.git
cd MARVIN-Rust

scripts/build-rust-app.sh --release
```

The app is in `macos/build-release/MARVIN.app`. Move it to `~/Applications` and
open it. It starts its engine by itself. To update, pull, build again and
replace the app. Your data is in `~/.marvin/` and stays.

## 3. Add a credential

If you are signed in to Claude Code on this Mac (`claude auth login`), MARVIN
uses that login and you can go to step 4. Read
[what Anthropic says about it](../security/credentials.md#using-your-claude-code-login)
first.

To use an API key, open MARVIN ▸ Settings ▸ Authentication. Choose **Anthropic API key**, pick the
provider (Anthropic or OpenRouter), paste the key and save.
The engine can also use `ANTHROPIC_API_KEY`, but an app opened from the Dock
does not see your shell's exports. See
[Credentials](../security/credentials.md).

To check it:

```bash
curl -s http://127.0.0.1:3030/api/health | jq '{ok, auth, model, claudeVersion, binaryNote}'
```

`claudeVersion` is the Claude Code that turns run. If `binaryNote` has a text,
it says what is missing.

## 4. Open a project

Press ⌘O and choose a folder. A git repository is best: new tabs then work on
their own branch.

## 5. Send a message

Type and press Return (Shift+Return for a new line).

- In a git repository the tab gets its own worktree and branch on the first
  message. Closing the tab asks whether to merge, keep or discard. See
  [Worktrees](../guides/worktrees.md).
- The default permission strategy is **auto-approve**. Switch to **asks first**
  to review each edit. See [Confirm gate](../concepts/confirm-gate.md).
- The default mode is **Agent**. Use **Plan** to approve an approach first, or
  **Ask** for read-only questions. See [Workflows](../guides/workflows.md).

## 6. Optional extras

```bash
uv tool install "graphifyy[mcp]"      # knowledge graphs
npx playwright install chromium       # browser automation
```

Skills: use the **Skills** pane to add them. See
[Skills and plugins](../guides/plugins-and-skills.md).

## If something goes wrong

| Symptom | Fix |
|---|---|
| `auth.mode` is `"none"` | Sign in with `claude auth login`, or add a key in Settings ▸ Authentication |
| The engine stays offline | Press **Restart Engine**, then read the engine's log in `~/Library/Logs/MARVIN/` |
| Port 3030 in use | Quit the program that uses it: `lsof -iTCP:3030 -sTCP:LISTEN` |
| Browser automation fails | `npx playwright install chromium` |

More in [Troubleshooting](../guides/troubleshooting.md). To change MARVIN itself,
see [Local setup](../development/local-setup.md).
