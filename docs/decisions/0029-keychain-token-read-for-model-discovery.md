# ADR-0029 — The Claude Code login token is read only to list the models

**Status:** Accepted · **Date:** 2026-05-28

## Context

MARVIN shows the models that the user's sign-in can use, and picks the newest one of a tier. The list comes from the provider and needs a credential. A user who signed in with `claude auth login` has neither an API key nor a token variable; on macOS the token is in the login keychain, in the entry of Claude Code. Without it such a user sees a built-in list that gets old.

The token gives access to the user's account. Reading it is allowed for this one purpose only.

## Decision

**What is read, and when**

1. **Only the entry `Claude Code-credentials`, only on macOS, only through the `security` command,** and from it only `claudeAiOauth.accessToken`. At most 5 seconds and 1 MB. macOS may ask the user, and the user may refuse.
2. **The keychain is the last source.** The order is: the key stored in MARVIN, `CLAUDE_CODE_OAUTH_TOKEN` (only a value that starts with `sk-ant-oat`), `ANTHROPIC_API_KEY`, the keychain.
3. **`MARVIN_USE_HOST_CREDENTIALS=0` forbids it.** The keychain is then not read, unless the user chose "Claude CLI" in Settings.
4. **Only for the model list.** The token is not given to a turn, a tool, a project or any other request. The `claude` program reads its own sign-in.

**How it is kept**

5. **In memory only, for at most 5 minutes.** It is never written to disk and never logged. An expired token is not used. A 401 or 403 answer drops it at once.
6. **A secret does not print.** It has a type of its own whose debug text is `Secret(..)`. An error never contains what was sent, and a credential that is not a valid header value is refused without being quoted.
7. **It goes only to `https://api.anthropic.com/v1/models`,** as `Authorization: Bearer` with `anthropic-version: 2023-06-01`. A normal key goes as `x-api-key`. With OpenRouter the user's OpenRouter key goes to `https://openrouter.ai/api/v1/models`.
8. **When it fails, nothing breaks.** No entry, no permission, expired or unreadable: MARVIN uses the next source and says in the list what is wrong and that `claude auth login` helps.

**The list**

9. **A request for the list never waits for the network.** It gets the last list, else the stored one, else the built-in one. A list is fresh for 10 minutes; after a failure the next try is 60 seconds later; one refresh runs at a time, on its own thread, at most 10 pages in 6 seconds.
10. **A list belongs to a sign-in.** It is kept under a digest of the credential, in memory only. After a change of the sign-in nobody sees the list of the other one.
11. **The last live list is stored in `model-list.json`** in the data folder, without anything of the sign-in. It is used only when it fits the active provider, its entries never count as live, and an unreadable file is set aside. Model ids are checked, because they become an argument of a program: at most 200 characters, the first a letter or digit, then only letters, digits and `._:/[]-`.
12. **`GET /api/models` says where the list is from:** `anthropic-api` or `fallback`.

## Consequences

- A user with only a Claude login sees the models of the account.
- macOS can show a keychain question. Refusing it costs only the live list.
- The format of the keychain entry belongs to Claude Code. If it changes, the list falls back and the message says so.
- A request that carries a credential follows no redirect. Every header counts as a credential unless it is on a short list of plain ones, so a new header cannot be forgotten. When the provider moves the address of the list, the built-in list is used.

## Where it is enforced

- `rust/settings/src/lib.rs`: `SystemKeychain`, `Secret`. The trait `Keychain` keeps tests away from the real one.
- `rust/settings/src/auth.rs`: `read_host_token`, `forget_host_token`, `host_login_blocked`.
- `rust/settings/src/models.rs`: `auth_headers`, `list_models_cached`. `rust/app/src/settings.rs`: the HTTP client.
- Tests: `rust/settings/tests/auth.rs`, `rust/settings/tests/model_list.rs`.

## Alternatives not taken

- **Only the built-in list:** wrong with every new model.
- **Ask the user for an API key as well:** somebody who is signed in would have to create a second credential only to see a list.
- **Keep the token on disk to avoid the question:** a second copy of an account credential.
