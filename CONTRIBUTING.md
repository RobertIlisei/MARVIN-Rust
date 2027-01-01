# Contributing

MARVIN is a personal project with one maintainer, and it is still in development. Contributions are welcome. Reviews happen when time allows.

By taking part you agree to the [code of conduct](./CODE_OF_CONDUCT.md). Report vulnerabilities as described in [SECURITY.md](./SECURITY.md), never in an issue.

## Before you write code

1. For anything larger than a small fix, open an [issue](https://github.com/RobertIlisei/MARVIN-Rust/issues) first and say what you want to change and why.
2. Read [`AGENTS.md`](./AGENTS.md). It holds the project rules, for people and for coding assistants.
3. Check the [roadmap](./docs/roadmap.md) and the [decision records](./docs/decisions/README.md).

## Set up

You need an Apple Silicon Mac, `git`, a stable Rust toolchain from [rustup](https://rustup.rs), and Xcode or its command line tools.

```bash
git clone https://github.com/RobertIlisei/MARVIN-Rust.git
cd MARVIN-Rust
git config core.hooksPath .githooks   # commit message check
cd rust && cargo build
cd ../macos && swift build
```

To build the app, and to run a development copy beside an installed one, see [local setup](./docs/development/local-setup.md). [Workspace layout](./docs/development/workspace.md) says what lives where.

If `swift build` cannot find a package module, run `swift package resolve` in `macos/`.

## Check your change

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cd ../macos
swift build && swift run MARVINTests
```

The GitHub workflow runs the same checks, but only when a maintainer starts it. Run them yourself before you open a pull request.

- Add a test with every fix.
- Tests use temporary folders, invented data and a stand-in for Claude. They never read your own MARVIN data and never start the real Claude.
- Our own code uses no `unsafe`.
- A new dependency needs a permissive licence (no GPL) and a reason. Read its licence file, not its description.
- What you add to the app is in its list of licences. For a crate or a Swift package this happens by itself. For a grammar in `macos/Vendored/`, put its `LICENSE` beside its `SOURCE.md`. For anything else you copy, such as icons or a skill, and for a library without a licence text, add a file to [`packaging/licenses/`](./packaging/licenses). Copy the text from the project itself and never write a copyright line of your own. [What the script refuses](./macos/BUILD.md#licences-of-other-projects).
- Attach screenshots for visible changes, without personal paths or other projects in them.

See [testing](./docs/development/testing.md).

## Branches and commits

Contributions come as pull requests: `main` is protected, and only the maintainer can push to it. Branch from `main` in your fork and open the pull request against `main`. The history of `main` is linear, so a branch is brought up to date with a rebase, not with a merge. Use a prefix that says what it is: `feat/`, `fix/`, `docs/`, `polish/` or `refactor/`.

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/), with a subject under 72 characters. The body explains why; the diff shows what. `Co-Authored-By` trailers are fine when an assistant wrote part of the change. Links to assistant sessions are not: the hook rejects them.

## Decision records

Add `docs/decisions/NNNN-short-name.md`, numbered after the highest existing one, when a change:

- adds a default behaviour that users will notice;
- changes what the tool policy allows, confirms or denies;
- changes a default model;
- adds a `marvin-*` tool server or a new kind of subagent;
- replaces or contradicts an accepted decision.

Use the [template](./docs/decisions/README.md#how-a-record-is-written).

## Pull requests

State what the change does, why, and how you checked it. Say what "done" meant before you started ([definition of done](./docs/development/definition-of-done.md)). Reviews follow [`REVIEW.md`](./REVIEW.md).

Update the documents your change affects, such as the [API reference](./docs/reference/api.md) for a route, the [changelog](./CHANGELOG.md), and the [roadmap](./docs/roadmap.md) if the work was listed there.

GitHub Actions must be pinned to a commit, with the version in a comment (`@<40-character sha> # v1.2.3`).

## What will not be merged

- Knowledge about a particular project built into MARVIN: service names, ports, framework choices ([ADR-0005](./docs/decisions/0005-per-project-isolation.md)).
- Several agents writing to the same working tree ([ADR-0001](./docs/decisions/0001-single-assistant.md)). To change this, propose a superseding decision record first.
- A way around the permission gate or the read-only limit on subagents without a decision record.
- Analytics or telemetry that is on by default, or user data sent anywhere the user did not choose ([data flow](./docs/security/data-flow.md)).
- Secrets in code, tests or screenshots.

## Licence

Contributions are accepted under the [MIT licence](./LICENSE) of the project.
