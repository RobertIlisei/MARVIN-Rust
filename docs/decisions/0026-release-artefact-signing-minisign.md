# ADR-0026 — Releases are signed with minisign

**Status:** Accepted; rules 1 to 7 are not built: this repository has no release workflow · **Date:** 2026-05-20

## Context

The Homebrew cask pins the checksum of the download. Whoever can change the cask can change the address and the checksum together, and the checksum then proves nothing. The app is not notarized ([ADR-0023](./0023-engine-bundled-in-the-app.md)), so Apple does not vouch for it either.

## Decision

**Until there is a release workflow** the zip is made by hand with `scripts/package-release.sh`. It refuses a tree with changes and an app that was built from another commit, and prints the SHA-256 for the cask. Such a zip has no signature of its own, no list of parts and no proof of where it was built, and nothing may say that it has.

**With a release workflow**

1. **The release workflow signs each zip with minisign** and publishes the `.minisig` file beside it.
2. **The private key is a secret of the release workflow.** In the job it is written to a file that only the job's user can read, and is deleted after signing. The password goes in on standard input.
3. **The public key is published in this repository,** in `.minisign-pubkey` and, from the first signed release on, in `README.md`, and with the cask in a repository of its own. If they differ, something is wrong.
4. **The user does the check.** The release notes and `README.md` give the command.
5. **Without the secret the step is skipped,** so that a fork can still build. Such a release has no signature.
6. **Each release also carries a list of its parts (SPDX) and a proof of where it was built,** which `gh attestation verify` checks. If either cannot be made, nothing is published.
7. **What runs next to the key is pinned:** each action to a commit, each downloaded tool to a version and a SHA-256. A new version is taken on purpose, at least two weeks after it came out, with its hash read at its own repository. The runner images cannot be pinned.
8. **The key is replaced every two years,** or at once if others may know the secret. The first release with a new key says so.

## Consequences

- Somebody who takes over the cask alone cannot make a signature that fits the key in this repository.
- A user who does not check is protected by the checksum only. Until releases are signed, that is every user.
- minisign 2 creates another kind of key by default. Going to it is a decision about the users' keys, not an update.

## Where it is enforced

- `scripts/package-release.sh`, `.minisign-pubkey`. Rules 3 and 8 are for the maintainer to follow. Rules 1, 2, 4, 5, 6 and 7 are enforced nowhere yet.

## Alternatives not taken

- **GPG:** keyrings, key servers and expiry for the same property.
- **Sigstore instead of a key:** a longer chain of parties to trust than one public key. The proof in rule 6 uses it as an addition.
- **An update server of our own:** something to run and to defend for ever.
