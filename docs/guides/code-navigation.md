# Code navigation

MARVIN can ask a language server where a symbol is defined, who references it, what type it has and which symbols a file or workspace holds. It does this with the `LSP` tool, next to the code graph: the graph finds where to look, the language server answers exactly.

## Which servers

MARVIN uses what is already installed and never downloads anything.

| Language | Server | Note |
|---|---|---|
| Swift | `sourcekit-lsp` | Comes with Xcode |
| TypeScript, JavaScript | `typescript-language-server` | Also needs a global `typescript`; the project's own copy is not used |
| Python | `pyright-langserver` | |
| Go | `gopls` | No toolchain or module downloads, cgo off |
| Rust | `rust-analyzer` | Build scripts and proc macros off |
| C, C++, Objective-C | `clangd` | `.clangd` files are ignored |
| Java | `jdtls` | Off unless you name it, because importing a project runs its build |

Servers are looked up on your `PATH`, in Homebrew, `~/.local/bin`, `~/.cargo/bin` and `~/go/bin`. A server inside the project, including `node_modules/.bin`, is never run.

## Settings

Set these in the environment MARVIN's engine starts with.

| Variable | Effect |
|---|---|
| `MARVIN_CODE_NAV=off` | Turn code navigation off |
| `MARVIN_CODE_NAV=sourcekit-lsp,jdtls` | Offer only these |
| `MARVIN_CODE_NAV_MAX` | Servers running at once on the machine (default 4) |
| `MARVIN_CODE_NAV_IDLE_MS` | Stop a server after this long unused (default 10 minutes) |

## What to expect

- A server starts the first time it is needed and stops with the turn.
- In a new tab worktree the first answers can be incomplete while the index builds. `sourcekit-lsp` writes `.build/` in the tree, `clangd` writes `.cache/clangd/`.
- A server is not started if the project holds a file that could name a program for it to run: `buildServer.json`, `.bsp/`, `.sourcekit-lsp/config.json`, `rust-analyzer.toml`, a `rust-toolchain` file with a `path`, or a `compile_commands.json` whose compiler is inside the project.
- If a server cannot start, that one lookup fails and the turn carries on.

Design and limits: [ADR-0147](../decisions/0147-code-navigation-for-the-assistant.md).
