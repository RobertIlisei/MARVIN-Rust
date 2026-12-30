# ADR-0096 — The sign-in and the model id fit the provider, and the key stays in the engine

**Status:** Accepted · **Date:** 2026-08-30

## Context

A turn runs with a Claude login, an Anthropic key or an OpenRouter key. OpenRouter names models with a vendor in front (`anthropic/claude-…`) and refuses the short id. Many helpers have a built-in short id as their last choice, and with OpenRouter each of them would fail.

The `claude` program speaks to one address. To use OpenRouter it is pointed at the engine, which passes the request on. A door of the engine that forwards requests with the user's key must not be open for other programs or for web pages.

## Decision

**Which sign-in**

1. **One sign-in is chosen, in this order:** the key stored in MARVIN; "Claude CLI" chosen in Settings; `MARVIN_USE_HOST_CREDENTIALS=1`; `CLAUDE_CODE_OAUTH_TOKEN`; `ANTHROPIC_API_KEY`; a Claude login found on the machine. `MARVIN_USE_HOST_CREDENTIALS=0` forbids the last one unless the user chose it.
2. **A login on the machine is recognised by its files, not read.**
3. **The program gets only what belongs to that choice.** With "Claude CLI" both `ANTHROPIC_API_KEY` and `CLAUDE_CODE_OAUTH_TOKEN` are removed; with a token only the token is there; with a key only the key.
4. **The user's choice is not replaced in silence.** If "Claude CLI" is chosen, no login is found and `ANTHROPIC_API_KEY` is set, the turn is refused: otherwise that key would pay without a word.
5. **The stored key is in `auth-config.json`** in the data folder, readable only by the user, replaced in one step. The app gets back only its last 4 characters. Changing it needs MARVIN's client header.
6. **OpenRouter is active only** when a stored key is used and its provider is `openrouter`.

**Which id**

7. **A short id is changed for OpenRouter, and only then.** For a `claude-…` id without a `/` MARVIN takes the newest entry of the same tier with a vendor in front, from the provider's list or else from a built-in list. Without a match the id stays as it is. A change is logged (`model.provider.rewrite`).
8. **This is done wherever MARVIN picks a model itself:** the default model, the newest of a tier for a turn, the advisor, the helper roles, the supervisor, the session auditor, the practice loop, the search for skills and the commit message. A new last choice has to go through the same function.

9. **A model that was named is never replaced by another one.** That is the model of a message, of a tab, of the advisor or of `MARVIN_MODEL`. When the turn starts it gets the name that OpenRouter has for the same model: `claude-opus-5-6` becomes `anthropic/claude-opus-5.6`. When OpenRouter's list does not have it, nothing is sent, and the answer says to pick another model.

**The door to OpenRouter**

10. **`POST /api/proxy/openrouter/…` answers only the engine's own programs.** The request must come from this machine, have exactly one `Host` header that names it with the engine's port (otherwise 403 `proxy-host`), and carry the token of a running turn in `X-Marvin-Proxy` (otherwise 403 `proxy-token`). The token is random, ends with the turn and is compared in constant time. The engine's own model calls outside a turn have one token for the life of the engine.
11. **The address is fixed:** `https://openrouter.ai/api`. Redirects are not followed.
12. **The key travels as `Authorization: Bearer` to that address only.** The token, the `Host` and the program's own key header are not passed on. Connecting may take 10 seconds, and silence ends a request after 300.
13. **The key, the token and the text of a request are never logged.** The log has the address, the method, the length and the status.
14. **Counting tokens is answered here,** as a quarter of the length, because OpenRouter does not offer it.

## Consequences

- A user can change the provider without choosing every helper's model again.
- With OpenRouter the token counts before a request are estimates.
- As long as only the built-in list is there, a named model is passed on without the check, because that list has only the newest of each tier.
- The other way round nothing is changed: a tab that kept an OpenRouter id fails with an Anthropic sign-in until another model is picked.
- The program sees the OpenRouter key in the form of an Anthropic key in its environment.

## Where it is enforced

- `rust/settings/src/auth.rs`: `anthropic_auth`, `subprocess_env`, the config routes. Tests: `rust/settings/tests/auth.rs`.
- `rust/settings/src/models.rs`: `active_provider`, `ensure_provider_model_id`, `named_in_provider`. Tests: `rust/settings/tests/models.rs`, `rust/app/tests/routes/turn_start.rs`.
- `rust/runner/src/run.rs`: `set_up`, with its tests. `rust/runner/src/proxy.rs`: the token. `rust/app/src/turn/proxy.rs`: the route.

## Alternatives not taken

- **Give the program the address of OpenRouter directly:** it asks for paths that OpenRouter does not have.
- **A list of short ids and their long forms:** it would need an entry for every new model.
