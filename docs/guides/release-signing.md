# Release signing and manual install

How to check that a MARVIN release zip is the one the release workflow signed, and how to install it without Homebrew.

## What is signed

`.github/workflows/release.yml` builds `MARVIN-<version>-arm64.zip`, signs it with [minisign](https://jedisct1.github.io/minisign/) and attaches both the zip and `MARVIN-<version>-arm64.zip.minisig` to the GitHub release, with a list of what is inside ([below](#what-is-in-it)). Releases since v0.1.10 carry a signature.

The app inside the zip is ad-hoc signed. It is not signed with an Apple Developer ID and not notarised.

## Public key

```
untrusted comment: minisign public key 0794CFDFA5E629D5
RWTVKeal38+UBwQ3tC8ETdPZkv8fFLchoXdtwi7UI9XMhaJWuUwx4QAQ
```

The same key is pinned in three places across two repositories:

- [`.minisign-pubkey`](../../.minisign-pubkey) and the [README](../../README.md#release-signing) here;
- the [Homebrew tap's README](https://github.com/RobertIlisei/homebrew-marvin#readme);
- the [cask](https://github.com/RobertIlisei/homebrew-marvin/blob/main/Casks/marvin-ai.rb), as `MARVIN_MINISIGN_PUBKEY`.

A tampered tap that replaced the key would disagree with this repository.

## Verify a download

```bash
brew install minisign
VERSION=1.4.5   # the version you are checking
curl -fLO "https://github.com/RobertIlisei/MARVIN/releases/download/v${VERSION}/MARVIN-${VERSION}-arm64.zip"
curl -fLO "https://github.com/RobertIlisei/MARVIN/releases/download/v${VERSION}/MARVIN-${VERSION}-arm64.zip.minisig"
curl -fLO https://raw.githubusercontent.com/RobertIlisei/MARVIN/main/.minisign-pubkey
minisign -V -p .minisign-pubkey -m "MARVIN-${VERSION}-arm64.zip"
```

A good signature prints `Signature and comment signature verified` and exits 0. If it does not verify, do not install the file. Report it privately as described in [SECURITY.md](../../SECURITY.md): either the release or the tap was changed, or the signing key has a problem.

## Verify where it was built

A release that lists a `.spdx.json` file also has a GitHub build-provenance attestation for its zip. It states that the file was built by this repository's release workflow, from which commit, and it needs no key of ours. With the [GitHub CLI](https://cli.github.com/), signed in:

```bash
gh attestation verify "MARVIN-${VERSION}-arm64.zip" --repo RobertIlisei/MARVIN
```

It exits 0 and names the workflow when the file matches. Older releases have no attestation, so the command fails for them; use minisign there.

## What is in it

`MARVIN-<version>-arm64.spdx.json` on the release is an SPDX 2.3 list of the npm packages, Swift packages, vendored grammars and Node runtime the app was built with. `scripts/sbom.mjs` writes it from the lockfiles of that build.

`brew install --cask` checks the zip's SHA-256 against the cask but does not run this check. Adding it to the cask is the second phase of [ADR-0026](../decisions/0026-release-artefact-signing-minisign.md), which also describes the threat model and key rotation.

## Install from the zip

1. Verify the zip as above.
2. Unzip it and move `MARVIN.app` into `~/Applications`. Do not use `/Applications`: macOS 26 kills ad-hoc signed apps launched from there ([ADR-0027](../decisions/0027-macos-26-gatekeeper-user-applications.md)).
3. Remove the quarantine attribute:

   ```bash
   xattr -dr com.apple.quarantine ~/Applications/MARVIN.app
   ```

4. Open the app. If macOS still blocks it, use **System Settings → Privacy & Security → Open Anyway**.

## Remove a source install

```bash
bin/marvin uninstall-macos-app
```

This removes the app from `~/Applications` and `/Applications`, and the launch agent if `install-macos-app --launchd` created one.
