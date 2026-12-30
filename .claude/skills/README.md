# Vendored skills

Only the skills MARVIN adopted are kept here. They are adapted from other
open-source projects, are not part of `anthropics/skills`, and ship inside the app:

| Skill | Source |
|---|---|
| `pr-review` | adapted from Garry Tan's gstack (`garrytan/gstack`) |
| `security-audit` | adapted from gstack |
| `systematic-debugging` | merges Jesse Vincent's Superpowers (`obra/superpowers`) + gstack; sibling files for root-cause tracing, condition-based waiting, defense in depth |
| `test-driven-development` | adapted from Superpowers; `writing-good-tests.md` beside it |
| `verification-before-completion` | adapted from Superpowers (no prompt line; named in briefs, ADR-0138) |

Attribution is at the bottom of each `SKILL.md`.

## Upstream Anthropic skills are NOT vendored

The upstream skills MARVIN also uses (`frontend-design`, `canvas-design`,
`theme-factory`, `brand-guidelines`, `doc-coauthoring`, `docx`, `pdf`, `pptx`,
`xlsx`, `claude-api`, `mcp-builder`, `webapp-testing`, `web-artifacts-builder`,
`skill-creator`, `internal-comms`) are **not committed** — they're ~10 MB and
belong to [anthropics/skills](https://github.com/anthropics/skills). They're
`.gitignore`d here and **fetched on demand** by `scripts/install-skills.sh`,
which shallow-clones `anthropics/skills` for any skill missing from this
directory.

If you want the upstream copies present locally — e.g. to pick them up while
running Claude Code *inside* the MARVIN repo, or for an offline install — drop
them into this directory; they'll be ignored by git but used by the install
script's fast path.

## Install into your user-level skills dir

```bash
bash scripts/install-skills.sh
```

Idempotent — existing skills in `~/.claude/skills/` are left alone; missing
upstream ones are cloned. It never updates: to refresh an installed copy, copy
the skill folder over it by hand.

`graphify` ships from `~/.claude/skills/graphify/` separately (a local authored
skill, not from the Anthropic bundle). `honeycomb:*` ships via the
`honeycomb@honeycomb-plugins` Claude Code plugin — `/plugin install honeycomb`.
