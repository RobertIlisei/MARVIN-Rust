# Credentials

MARVIN runs its turns through Claude Code and uses one of these credentials. Choose in the macOS app under Settings → Authentication:

| Credential | What you need | Billed to |
|---|---|---|
| **Claude Code login** | to be signed in to the [Claude Code](https://code.claude.com/docs/en/setup) you installed (`claude auth login` in a terminal) | your Claude plan and its limits |
| **Anthropic** | an API key from the [Claude Console](https://platform.claude.com/) | your Anthropic Console account |
| **OpenRouter** | an [OpenRouter](https://openrouter.ai) API key | your OpenRouter credits |

With OpenRouter, MARVIN points the `claude` program at a local proxy (`/api/proxy/openrouter`) that forwards Anthropic-format requests to OpenRouter's Anthropic-compatible endpoint, and every model id is OpenRouter's — see [ADR-0096](../decisions/0096-provider-aware-model-resolution.md). Claude models through OpenRouter are the supported configuration; other models are reachable but Anthropic does not support routing Claude Code to non-Claude models, and OpenRouter warns they may not work.

## Using your Claude Code login

MARVIN has no Claude sign-in of its own. You sign in to Claude Code, through Anthropic's own flow, and the unmodified Claude Code program that you installed, which MARVIN starts, uses that login. MARVIN also reads the login's token from the macOS Keychain to ask Anthropic for the list of models ([ADR-0029](../decisions/0029-keychain-token-read-for-model-discovery.md)); it does not store it.

Know Anthropic's rules before you choose this:

- The [Agent SDK documentation](https://code.claude.com/docs/en/agent-sdk/overview) says that, unless approved, third-party developers may not offer claude.ai login or its rate limits for their products, agents built on the Agent SDK included, and should use API keys. MARVIN runs the same Claude Code program that SDK runs, and has no such approval.
- [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance) says the same, and adds that this does not prevent an end user from signing in to the unmodified Claude Code binary with their own Claude subscription.
- Anthropic may enforce its rules without prior notice.

An API key is the way Anthropic's documentation names for tools like this one. To be sure MARVIN never uses a login, save an API key in Settings ▸ Authentication: that choice wins over every environment variable and every stored login.

## Resolution order

[`auth.rs`](../../rust/settings/src/auth.rs) decides again for every turn. The first match wins.

| Order | Source | Kind |
|---|---|---|
| 1 | Settings ▸ Authentication, saved in `~/.marvin/auth-config.json` (mode `0600`) with `provider: "anthropic" \| "openrouter"` and the key | API key |
| 2 | `MARVIN_USE_HOST_CREDENTIALS=1`, or `CLAUDE_CODE_OAUTH_TOKEN` | Login |
| 3 | `ANTHROPIC_API_KEY` | API key |
| 4 | A Claude CLI login found on disk (`~/.claude`) | Login |
| 5 | Nothing: `mode: "none"`, `/api/health` reports `ok: false` | |

`MARVIN_USE_HOST_CREDENTIALS=0` turns row 4 off: the login is not detected, its
Keychain token is not read, and without an API key or `CLAUDE_CODE_OAUTH_TOKEN` turns are refused. Choosing
Claude CLI in Settings overrides it. The raw key is never returned by
[`GET /api/auth/config`](../reference/api.md), only a short hint.

## Inspecting the current mode

```bash
curl -s http://127.0.0.1:3030/api/health | jq .auth
```

```json
{
  "mode": "api-key",
  "provider": "anthropic",
  "credentialHint": "sk-ant-api…4f2a",
  "error": null
}
```

## What MARVIN never does with credentials

- **Never logs them.** The raw key appears in no log, session transcript or cost-tracker entry. The only file that holds it is `auth-config.json`, when you save a key in Settings.
- **Never sends them elsewhere.** An Anthropic key goes only to Anthropic; an OpenRouter key goes only to OpenRouter.
- **Never caches them across turns.** Each turn looks again; rotate a key between turn N and N+1 and turn N+1 uses the new one. Only the login token that lists the models is kept, in memory, for at most five minutes.

MARVIN passes the key to the `claude` program in that process's environment, so
a command it runs for you may be able to read it. Any process running as
you can also read the saved file.

## Security-sensitive env handling

If the key comes from the environment it stays in the engine's environment for as long as the engine runs. Standard guidance applies:

- Don't commit `.env` files with keys. The repo's `.gitignore` blocks `.env` and `.env.local`.
- Rotate keys on machine compromise.
- Prefer Settings → Authentication (a `0600` file) or a shell-scoped secret manager (`pass`, `envchain`, 1Password CLI) over `~/.zshrc`.

## Related

- [`auth.rs` source](../../rust/settings/src/auth.rs)
- [Env vars](../reference/env-vars.md)
- [Health checks](../operations/health.md)
- [Data flow](./data-flow.md) — what leaves your machine.
