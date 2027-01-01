#!/usr/bin/env bash
# Makes MARVIN-<version>-arm64.zip from the app of `build-rust-app.sh --release`
# and prints its SHA-256. Nothing is uploaded.
#
#   scripts/package-release.sh [path of the app]
#
# It says everything that is wrong and makes no zip when: a claude program is in
# the bundle; the signature does not hold; the tree has changes, or is not the
# commit the app was built from; a folder or the user name of this Mac stands in
# a file; a program of somebody else has no licence text beside it; the licences
# of the libraries are missing, or one of them does not allow a download.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="${1:-$REPO_ROOT/macos/build-release/MARVIN.app}"
PLIST="$APP/Contents/Info.plist"
RESOURCES="$APP/Contents/Resources"
[ -f "$PLIST" ] || { echo "package-release: no app at $APP: run scripts/build-rust-app.sh --release" >&2; exit 1; }
wrong=0
refuse() { echo "package-release: $*" >&2; wrong=1; }
key() { plutil -extract "$1" raw -o - "$PLIST" 2>/dev/null || true; }

version="$(key CFBundleShortVersionString)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || refuse "the version is '$version', not three numbers"

# Every program in the bundle, by what is in the file and not by its name.
while IFS= read -r -d '' file; do
  case "$(file -b "$file")" in *Mach-O*) ;; *) continue ;; esac
  name="$(basename "$file")"
  signer="$(codesign -dv "$file" 2>&1 || true)"
  if [ "$name" = claude ] || [[ "$signer" == *com.anthropic.* || "$signer" == *Identifier=claude* ]]; then
    refuse "the claude program is in the bundle: ${file#"$APP/"}"
  elif [ "$name" != marvin-engine ] && [ "$file" != "$APP/Contents/MacOS/$(key CFBundleExecutable)" ] &&
       [ ! -s "$RESOURCES/licenses/$name.txt" ]; then
    refuse "${file#"$APP/"} has no licence text at Contents/Resources/licenses/$name.txt"
  fi
done < <(find "$APP" -type f -print0)

notices="$RESOURCES/licenses/third-party.txt"
if [ ! -s "$notices" ]; then
  refuse "the licences of the libraries are missing: Contents/Resources/licenses/third-party.txt"
elif grep -q '^DRAFT' "$notices"; then
  refuse "a library may not be given to others: see Contents/Resources/licenses/third-party.txt"
fi

codesign --verify --deep --strict "$APP" || refuse "the signature does not hold"

# The maintainer's user name is also in the public name of the Homebrew cask, which
# the update sheet shows. That one place is no leak.
user="$(id -un)"
tap="robertilisei/marvin/marvin-ai"
while IFS= read -r file; do
  refuse "the home folder or the user name of this Mac stands in ${file#"$APP/"}"
done < <(grep -rlaF -e "$HOME" -e "$user" "$APP" |
  HOME_DIR="$HOME" USER_NAME="$user" TAP="$tap" perl -ne '
    chomp; open(my $f, "<:raw", $_) or do { print "$_\n"; next }; local $/; my $text = <$f>;
    $text =~ s/\Q$ENV{TAP}\E//g;
    print "$_\n" if index($text, $ENV{HOME_DIR}) >= 0 || index($text, $ENV{USER_NAME}) >= 0' || true)

[ -z "$(git -C "$REPO_ROOT" status --porcelain)" ] || refuse "the tree has changes that are not committed"
[ "$(key MarvinCommit)" = "$(git -C "$REPO_ROOT" rev-parse --short HEAD)" ] ||
  refuse "the app was built from '$(key MarvinCommit)', which is not the current commit"

[ "$wrong" = 0 ] || exit 1

ZIP="$(dirname "$APP")/MARVIN-$version-arm64.zip"
rm -f "$ZIP"
ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"
# What a user unpacks is what was signed.
check="$(mktemp -d -t marvin-release)"
trap 'rm -rf "$check"' EXIT
ditto -x -k "$ZIP" "$check"
codesign --verify --deep --strict "$check/$(basename "$APP")" || { rm -f "$ZIP"; refuse "the signature is lost in the zip"; exit 1; }
echo "$ZIP"
echo "size    $(stat -f %z "$ZIP") bytes"
echo "sha256  $(shasum -a 256 "$ZIP" | cut -d' ' -f1)"
