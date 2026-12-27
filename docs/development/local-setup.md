# Local development setup

For work on MARVIN itself. To use MARVIN, see the
[Quickstart](../getting-started/quickstart.md).

## Prerequisites

- macOS 14 or later, for the app. The TypeScript side also runs on Linux (CI
  does).
- Node 22 or later and pnpm 10.33 (the `packageManager` field; Corepack works).
- Xcode, or only the Command Line Tools (`xcode-select --install`).
- `git`.
- A model API key. See [Credentials](../security/credentials.md).

## Clone and install

```bash
git clone https://github.com/RobertIlisei/MARVIN.git ~/marvin
cd ~/marvin
pnpm install
git config core.hooksPath .githooks   # refuses commit messages with session links
```

## Sidecar

The sidecar is an HTTP API with no web UI. The macOS app is the client.

```bash
pnpm dev                 # next dev on 127.0.0.1:3030
curl -s localhost:3030/api/health
```

`bin/marvin start` runs a production build instead, and `bin/marvin stop`,
`restart`, `status`, `logs` and `doctor` manage it.

An installed MARVIN.app owns port 3030: it starts its own sidecar and takes the
port back. Quit the app before running a sidecar from the checkout.

## macOS app

```bash
cd macos
swift build              # compile check
swift run MARVINTests    # logic tests
cd ..
bin/marvin install-macos-app     # build and install to ~/Applications
```

See [`macos/BUILD.md`](../../macos/BUILD.md).

## Checks

```bash
pnpm typecheck
pnpm test
pnpm lint                # biome
```

## Data directory

`~/.marvin/` is shared with any installed MARVIN. Keep development data apart:

```bash
MARVIN_DATA_DIR=~/.marvin-dev pnpm dev
```

## A throwaway project

```bash
mkdir -p ~/scratch/marvin-test && cd ~/scratch/marvin-test
git init && echo "# Test" > README.md && git add . && git commit -m initial
```

Open it in MARVIN to exercise edits and commands safely.

## Working on skills

Turns read skills from `~/.claude/skills/`, not from the repository's
`.claude/skills/`. `scripts/install-skills.sh` copies missing ones only; it does
not overwrite. To try an edit, copy the skill folder over by hand. MARVIN's own
`marvin:` skills are written from
[`core-skills.ts`](../../sidecar/packages/runtime/src/core-skills.ts) on every
turn.

## Related

- [Workspace layout](./workspace.md)
- [Testing](./testing.md)
- [Contributing](../../CONTRIBUTING.md)
- [Environment variables](../reference/env-vars.md)
