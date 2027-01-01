# Releasing

For the maintainer. Nothing here runs by itself: each step that others can see is
done by a person.

## What is where

| Place | Holds |
|---|---|
| [RobertIlisei/MARVIN-Rust](https://github.com/RobertIlisei/MARVIN-Rust) | The source, the guides, the issues, and the releases with the download |
| [RobertIlisei/homebrew-marvin](https://github.com/RobertIlisei/homebrew-marvin) | The Homebrew tap: the cask and a short README |
| [`packaging/homebrew/marvin-ai.rb`](../../packaging/homebrew/marvin-ai.rb) | The cask as it is written. The tap has an unchanged copy |

The app's links and its update check go to the first one
([`MarvinRepository.swift`](../../macos/MARVINLogic/MarvinRepository.swift)).

## 1. Prepare the source

1. Set the version in `macos/MARVIN/Info.plist` (`CFBundleShortVersionString` and `CFBundleVersion`): three numbers.
2. Bring the [changelog](../../CHANGELOG.md) up to date.
3. Run all [tests](./testing.md), the app's in [their three variants](../../macos/BUILD.md#tests).
4. Commit, and bring the commit to `main` of the public repository. From the maintainer's working copy, `rust/publish/publish.sh "<message>"` does that.

## 2. Build and package

Build in a fresh clone of the public repository. About MARVIN shows the commit, and
this way everybody can look it up.

```bash
git clone https://github.com/RobertIlisei/MARVIN-Rust.git
cd MARVIN-Rust
scripts/build-rust-app.sh --release
scripts/package-release.sh
```

The first script stops when a library may not be given to others. The second refuses
a bundle that is not fit for others, and prints the zip's path, size and SHA-256
([what it checks](../decisions/0023-engine-bundled-in-the-app.md#where-it-is-enforced)).
Keep this zip: another build of the same commit can have another checksum.

Open the app from the zip once, on a Mac or in a user account without MARVIN.

## 3. Upload the download as a draft

In the same clone. Only the maintainer sees a draft.

```bash
version=1.5.0
gh release create "v$version" "macos/build-release/MARVIN-$version-arm64.zip" --draft \
  --repo RobertIlisei/MARVIN-Rust --target "$(git rev-parse HEAD)" \
  --title "MARVIN $version" --notes-file <file with the notes>
```

The tag is `v` and the three numbers. The cask's address, the update check and the
button of the update sheet depend on it.

## 4. The cask

1. In `packaging/homebrew/marvin-ai.rb` set `version` and `sha256`, and take out the line that says `PLACEHOLDER`. Commit it, and bring it to `main` as in step 1.
2. In a clone of the tap, copy the file to `Casks/marvin-ai.rb`. Change the tap's `README.md` if the way to install, open, update or remove MARVIN changed.
3. Check, and commit in the tap:

```bash
cmp packaging/homebrew/marvin-ai.rb <folder of the tap>/Casks/marvin-ai.rb
grep PLACEHOLDER <folder of the tap>/Casks/marvin-ai.rb   # must find nothing
brew style <folder of the tap>/Casks/marvin-ai.rb
```

## 5. Publish

The release first, because the cask names its file:

```bash
gh release edit "v$version" --draft=false --latest --repo RobertIlisei/MARVIN-Rust
git -C <folder of the tap> push origin HEAD:main
```

`main` of MARVIN-Rust is protected: only the maintainer can push to it, and nobody can
overwrite its history.

## 6. Check what users get

```bash
curl -sL "https://github.com/RobertIlisei/MARVIN-Rust/releases/download/v$version/MARVIN-$version-arm64.zip" | shasum -a 256
curl -s https://api.github.com/repos/RobertIlisei/MARVIN-Rust/releases/latest | jq -r .tag_name
```

The first must be the cask's checksum, the second the new tag. Then, on a Mac or in
a user account without MARVIN:

```bash
brew install --cask robertilisei/marvin/marvin-ai
```

Open MARVIN as the cask says, send one message, and choose **MARVIN ▸ Check for
Updates…**: it must say that this version is up to date. In an older MARVIN the
same command must offer the new one.

## When something is wrong

Do not replace the file of a release: everyone who has the cask would get a
checksum error. Make a new version. Until it is there, set the tap's cask back with
`git revert`, and mark the release as a pre-release, so that the update check stops
offering it.

## After the first release

Some pages here say that there is no release. Look for them and change them:

```bash
git grep -n -i 'no release\|not released\|does not work yet\|installs nothing yet\|in development' -- '*.md' .github
```
