# Troubleshooting

Common problems, their causes and their fixes.

> **Logs.** The engine's output and the app's own errors are in
> `~/Library/Logs/MARVIN/`. A graph question that took over 10 seconds leaves a
> line `[graph-slow]` there, with the time of each step and no name of a file.

## macOS refuses to open the app

MARVIN is signed ad hoc, not with an Apple Developer ID. An app you built on this
Mac opens without a question. One that was copied from another Mac or downloaded
can be refused with *"Apple could not verify…"*.

1. Click **Done**, not **Move to Bin**.
2. Open **System Settings ▸ Privacy & Security** and scroll to **Security**.
3. Click **Open Anyway** beside the line about MARVIN, and confirm.

macOS then opens this copy. Whether it asks again for a newer one has not been
checked.

Keep the app in `~/Applications`. If it closes at once with no message when it is
in `/Applications`, move it there.

## "Engine restarting" or "engine stopped"

The engine is a separate program, `marvin-engine`. If it stops on its own, the app starts it again
with growing delays, up to 8 attempts. A process that stays up for a minute
resets the count. The status pip shows the attempt. When the attempts are used
up, the offline screen offers **Restart Engine**.

- A turn that was running when the engine stopped is marked interrupted. It is
  not resumed for you.
- An engine that hangs is not detected. Quit and reopen MARVIN.
- An engine that finds its port in use, or its data folder held by another engine, refuses to start and says so in the log.

The cause is usually at the end of the engine's log in `~/Library/Logs/MARVIN/`. See
[ADR-0142](../decisions/0142-the-app-restarts-its-engine.md).

## MARVIN won't take a turn

**Symptom:** you send a message and nothing happens, or you get an immediate error.

```bash
curl -s http://127.0.0.1:3030/api/health | jq .
```

| Output | Fix |
|---|---|
| `ok: false`, `auth.mode: "none"` | Sign in with `claude auth login`, paste an API key in Settings ▸ Authentication, or set `ANTHROPIC_API_KEY`. See [Credentials](../security/credentials.md). |
| `binaryNote` set | There is no Claude Code that MARVIN can use. The text says whether none was found, or one that is too old or does not answer. Install or update it as [Anthropic describes](https://code.claude.com/docs/en/setup), then press **Check Again** in Settings ▸ Authentication. MARVIN needs no restart. |
| `ok: true` but the turn fails or hangs | Read the engine's log. Common causes are no network and API rate limits. |

## Port 3030 already in use

```bash
lsof -iTCP:3030 -sTCP:LISTEN
```

It is usually another copy of MARVIN. Quit it, then press **Restart Engine**.

## The model list shows a fallback

The live model list could not be fetched with the configured key: no key, a
revoked key, or no network. Check Settings ▸ Authentication and
`curl -s 127.0.0.1:3030/api/health | jq .auth`. The built-in fallback list still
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

Open an issue at <https://github.com/RobertIlisei/MARVIN-Rust/issues> with:

- `/api/health` output (remove the credential hint).
- The last lines of the engine's log.
- What you did and what you expected.

Check what you paste. Logs and transcripts can contain your code.

## Related

- [Credentials](../security/credentials.md)
- [Health checks](../operations/health.md)
- [Sessions](../operations/sessions.md)
- [Cost tracking](../operations/cost-tracking.md)
