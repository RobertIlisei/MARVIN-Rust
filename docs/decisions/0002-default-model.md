# ADR-0002 — The default model is the newest Opus

**Status:** Accepted · **Date:** 2026-04-17

## Context

A turn needs a model even when the user picked none. Long agent work depends most on planning and on staying correct over many steps, so the default is the strongest tier, not the cheapest one. New models appear often: an id written into the code gets old, and a new model would then need a release.

## Decision

1. **The default is the newest model of the Opus tier.** The tier is read from the id: it contains `fable`, `opus`, `sonnet` or `haiku`; anything else is `other`. Fable is the dearer tier and is never a default.
2. **Newest means:** an entry that the provider returned beats a built-in one, then the later creation date wins. The list comes from [ADR-0029](./0029-keychain-token-read-for-model-discovery.md). With no Opus in that list the built-in list decides, and the last resort is `claude-opus-5-6`. The built-in list holds only models that can be called today.
3. **A turn takes its model in this order:** the model of a posture that is held for the tab, the model that the request names, the default. That is `MARVIN_MODEL` or the newest Opus, and the newest Sonnet when the request says `runtimeMode: "advisor"`; the advisor is then the named one or the newest Opus.
4. **The user's choice belongs to the tab** ([ADR-0108](./0108-per-session-posture.md)). The app sends it with each message, and it wins over the default.
5. **In `plan` mode a named advisor model runs the turn itself.**
6. **`MARVIN_MODEL` sets the default:** what the status shows, what a turn without a choice runs, and what the engine's own model calls fall back to. An empty value counts as not set.
7. **`GET /api/health` names the default** in `model`, and `modelIsLive` says whether the provider listed it or the built-in list supplied it.
8. **With OpenRouter the default is put in that provider's form** ([ADR-0096](./0096-provider-aware-model-resolution.md)).

## Consequences

- A new Opus becomes the default as soon as the provider lists it, without a new version of MARVIN. Cost and behaviour can change with it.
- A tab in which the user picked a model does not move to a newer one by itself.

## Where it is enforced

- `rust/settings/src/models.rs`: `resolve_default_model`, `newest_of_tier`, `latest_for_tier`. Tests: `rust/settings/tests/models.rs`.
- `rust/app/src/turn/chat.rs`: `models`.
- `rust/app/src/health.rs`: `model`, `modelIsLive`.
- `macos/MARVIN/NativePrefs.swift`: `executorModel`.

## Alternatives not taken

- **A middle tier as the default:** cheaper per turn, weaker on long work with many steps.
- **MARVIN picks the model by the difficulty of the task:** the user could not predict cost or quality, and a wrong guess is hard to see.
