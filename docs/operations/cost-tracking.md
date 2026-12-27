# Cost tracking

MARVIN records usage for every completed turn and shows it in the status bar.
Click the cost item for the history popover.

## What gets recorded

[`cost-tracker.ts`](../../sidecar/packages/runtime/src/cost-tracker.ts) adds one
entry per turn to `~/.marvin/cost-tracker.json`. The main fields:

| Field | Meaning |
|---|---|
| `at`, `projectId`, `marvinSessionId` | When and where |
| `costUsd`, `costKind` | The figure and what it is: `billed`, `api-equivalent`, `estimate` or `unknown` |
| `authMode` | Who pays: `anthropic-api`, `openrouter`, `subscription`, `gateway`, `cloud-provider`, `other` |
| `model`, `advisorModel`, `models[]` | The models used, with per-model tokens and cost |
| `inputTokens`, `outputTokens`, `cacheCreationTokens`, `cacheReadTokens` | Token counts |

## What the figure means

The number is not always a bill.

- With an Anthropic API key, it is the Agent SDK's figure for billed usage.
- With OpenRouter, it is MARVIN's estimate from OpenRouter's model prices.
  OpenRouter's own account is the authority. MARVIN also shows the key's usage
  and credit balance.
- With a plan login, it is an API-rate equivalent, not a charge.

Always read it with its label. Your provider's billing page is the truth.

Older entries stored a running session total as each turn's cost. They are
reported separately and not added to the totals.

## Aggregation

`GET /api/cost?projectId=…` returns `today`, `week` (last 7 days), `lifetime`,
the newest 12 days, per-model rows, per-payer splits, and any rate-limit windows
the SDK reported. Days are **UTC**.

## Helpers and subagents

A turn's per-model rows include its subagents, such as the advisor and scouts.
Some model calls happen outside a turn, for example commit message suggestions
and practice rule drafting. Do not assume the ledger covers them.

## Resetting

```bash
rm ~/.marvin/cost-tracker.json
```

A new ledger is created on the next turn. This does not change your provider's
records. A ledger that cannot be parsed is moved aside, not overwritten.

## Related

- [HTTP API](../reference/api.md)
- [Advisor strategy](../concepts/advisor-strategy.md)
