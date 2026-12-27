# Contributing

MARVIN is a personal project with one maintainer. Contributions are welcome. Reviews happen when time allows.

By taking part you agree to the [code of conduct](./CODE_OF_CONDUCT.md). Report vulnerabilities as described in [SECURITY.md](./SECURITY.md), never in an issue.

## Before you write code

1. For anything larger than a small fix, open an [issue](https://github.com/RobertIlisei/MARVIN/issues) first and say what you want to change and why.
2. Read [`AGENTS.md`](./AGENTS.md). It holds the project rules, for people and for coding assistants.
3. Check the [roadmap](./docs/roadmap.md), the [changelog](./docs/history/CHANGELOG.md) and the [decision records](./docs/decisions/README.md).

## Set up

You need an Apple Silicon Mac, Node 22 or newer, pnpm (the version in `package.json`), and either Xcode 16 with `xcodegen` or the Swift command line tools.

```bash
git clone https://github.com/RobertIlisei/MARVIN.git
cd MARVIN
pnpm install
git config core.hooksPath .githooks   # commit message check
```

Run the sidecar (the server on port 3030):

```bash
pnpm dev
```

The installed app uses the same port and data folder. Quit it first, and set `MARVIN_DATA_DIR` to keep development sessions apart. See [local setup](./docs/development/local-setup.md) and [workspace layout](./docs/development/workspace.md).

Build the app:

```bash
bin/marvin install-macos-app   # builds and replaces ~/Applications/MARVIN.app
```

If `swift build` cannot find a package module, run `swift package resolve` in `macos/`.

## Check your change

```bash
pnpm lint
pnpm typecheck
pnpm test                          # the whole Vitest suite
cd macos && swift build && swift run MARVINTests
```

CI runs the lint, the type check and Vitest on pushes and pull requests to `main` and `development`. It does not run the Swift tests, so run them yourself when you touch `macos/`.

`pnpm lint` runs Biome. An error fails CI. The tree still has warnings; do not add new ones.

Add a test with a fix where the code can be tested. See [testing](./docs/development/testing.md). Attach screenshots for visible changes, without personal paths or other projects in them.

## Branches and commits

Branch from `main` and open the pull request against `main`. Use a prefix that says what it is: `feat/`, `fix/`, `docs/`, `polish/` or `refactor/`.

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/), with a subject under 72 characters. The body explains why; the diff shows what. `Co-Authored-By` trailers are fine when an assistant wrote part of the change. Links to assistant sessions are not: the hook rejects them.

## Decision records

Add `docs/decisions/NNNN-short-name.md`, numbered after the highest existing one, when a change:

- adds a default behaviour that users will notice;
- changes what the tool policy allows, confirms or denies;
- changes runtime model defaults;
- adds a `marvin-*` MCP server or a new kind of subagent;
- replaces or contradicts an earlier decision.

Copy the shape of a recent record, including its "Scope of Done" section.

## Pull requests

State what the change does, why, and how you checked it. Say what "done" meant before you started ([Definition of Done](./docs/reviews/DEFINITION_OF_DONE.md)). Reviews follow [`REVIEW.md`](./REVIEW.md).

Update the documents your change affects, such as the [API reference](./docs/reference/api.md) for a route, and the [roadmap](./docs/roadmap.md) if the work was listed there.

GitHub Actions must be pinned to a commit with the version in a comment (`@<40-character sha> # v1.2.3`). A test enforces this.

## What will not be merged

- Knowledge about a particular project built into MARVIN: service names, ports, realm ids, framework choices ([ADR-0005](./docs/decisions/0005-per-project-isolation.md)).
- Several agents writing to the same working tree ([ADR-0001](./docs/decisions/0001-single-assistant.md)). To change this, propose a superseding decision record first.
- A way around the tool gate or the read-only limit on subagents without a decision record.
- Analytics or telemetry that is on by default, or user data sent anywhere the user did not choose ([data flow](./docs/security/data-flow.md)).
- Secrets in code, tests or screenshots.

## Licence

Contributions are accepted under the [MIT licence](./LICENSE) of the project.
