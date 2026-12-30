# ADR-0089 — Setting up the vault needs consent although the server is trusted

**Status:** Accepted · **Date:** 2026-08-30

## Context

Tools of MARVIN's own servers run without a question, because they only touch what is MARVIN's. The vault server is one of them, and reading the state of the vault is harmless. Setting the vault up is different: it writes `.obsidian/` and `MARVIN.md` into the user's repository.

Taking the whole server out of the trusted set would ask about the harmless tool as well. Trusting it as a whole would let the other one write without a question.

## Decision

1. **`marvin-obsidian` is one of the trusted servers**, with `marvin-graph`, `marvin-memory`, `marvin-backlog` and `marvin-control`. `obsidian_status` runs without a question.
2. **`obsidian_init` is an exception: the gate says `confirm`.** Exceptions are a list next to the list of trusted servers. A tool of MARVIN's own that writes outside MARVIN's files belongs on it.
3. **What `confirm` means in each mode:**

| Mode or caller | `obsidian_init` |
|---|---|
| `gated` | a card asks the user |
| `auto` and `full` | runs, and the bypass is written into the log |
| Ask and Plan | denied |
| subagent | denied; the advisor and the scout do not get the server at all |

4. **Trust goes by where the server comes from, not by its name.** A foreign server that calls itself `marvin-obsidian` gets a `confirm` for every tool ([ADR-0117](./0117-mcp-trust-by-provenance.md)).

## Consequences

- In `auto`, the default, no card appears. What keeps the vault from being set up unasked is then the instruction in the prompt ([ADR-0065](./0065-obsidian-vault-project-as-vault.md)).
- The text on the card is the general one for foreign servers. It speaks of browser state and the network and not of files in the repository.

## Where it is enforced

- `rust/policy/src/policy.rs`: `TRUSTED_INPROCESS_MCP_PREFIXES`, `TRUSTED_MCP_CONFIRM_EXCEPTIONS`, `mcp_tool_policy`; `rust/policy/src/gate.rs`: `classify`.
- `rust/runner/src/gate.rs`: `ladder`, what each mode does with a `confirm`; `rust/runner/src/agents.json`: the servers that the subagents do not get.
- Tests: `rust/policy/tests/originals.rs` and `rust/policy/tests/marvin_tools.rs`.

## Alternatives not taken

- Leave the server out of the trusted set: every look at the vault would ask.
- Let the tool ask by itself: consent belongs to the gate, which the user sees and which every caller passes.
