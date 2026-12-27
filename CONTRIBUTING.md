# Contributing

MARVIN Rust is a personal project with one maintainer, and it is still in development. Contributions are welcome. Reviews happen when time allows.

By taking part you agree to the [code of conduct](./CODE_OF_CONDUCT.md). Report vulnerabilities as described in [SECURITY.md](./SECURITY.md), never in an issue.

## Before you write code

1. For anything larger than a small fix, open an [issue](https://github.com/RobertIlisei/MARVIN-Rust/issues) first and say what you want to change and why.
2. Read [`rust/DECISIONS.md`](./rust/DECISIONS.md) for how the port works, and [`rust/MAP.md`](./rust/MAP.md) for the state of each part.

The aim is an engine that does what the original does. New features belong in the original first.

## Set up

You need an Apple Silicon Mac, `git` and a current stable Rust toolchain from [rustup](https://rustup.rs).

```bash
git clone https://github.com/RobertIlisei/MARVIN-Rust.git
cd MARVIN-Rust
git config core.hooksPath .githooks   # commit message check
cd rust && cargo build
```

## Check your change

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- Add a test with every fix.
- Tests use temporary folders, invented data and a stand-in for Claude. They never read your home folder's MARVIN data and never start the real Claude.
- Our own code uses no `unsafe`.
- A new dependency needs a permissive licence (no GPL) and a reason.

## Rules for behaviour

- Routes, answers, file formats and texts match the original. A difference is a bug or a new entry in `rust/DECISIONS.md`.
- Where both could differ harmlessly, the Rust side is never the more permissive one.
- Never edit a recording of the original to make a test pass.

## Commits and pull requests

Branch from `main` and open the pull request against `main`. Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/), with a subject under 72 characters. The body explains why; the diff shows what. Links to assistant sessions are rejected by the hook.

State what the change does, why, and how you checked it.

## Licence

Contributions are accepted under the [MIT licence](./LICENSE) of the project.
