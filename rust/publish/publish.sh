#!/bin/zsh
# Pushes this commit's files to the MARVIN-Rust repository as one new commit.
# The history here never goes along: it holds files that must not be published.
# Usage: publish.sh "commit message"
# What must not leave this machine is in a file outside the repository, one
# extended regular expression a line: named by MARVIN_PUBLISH_PATTERNS, else
# ~/.config/marvin-publish/patterns. Without it nothing is pushed.
set -euo pipefail
url=https://github.com/RobertIlisei/MARVIN-Rust.git
message=${1:?"a commit message is needed"}
patterns=${MARVIN_PUBLISH_PATTERNS:-$HOME/.config/marvin-publish/patterns}
# An empty line would match every line.
words=$(grep -v '^[[:space:]]*$' "$patterns") || {
  echo "no patterns in $patterns, nothing pushed" >&2; exit 1
}
cd "$(git rev-parse --show-toplevel)"
index=$(mktemp -u); trap 'rm -f "$index"' EXIT
export GIT_INDEX_FILE=$index
git read-tree HEAD
# Files that are not part of MARVIN.
git rm -rq --cached --ignore-unmatch -- sidecar rust/research package.json pnpm-lock.yaml \
  pnpm-workspace.yaml turbo.json tsconfig.json tsconfig.base.json vitest.config.ts biome.json
tree=$(git write-tree)
# This script is searched too. 1 is "nothing found"; more is a failed search.
refuse() {
  (( $1 )) && why="the search failed" || why="private text found"
  echo "$why in $2, nothing pushed" >&2; exit 1
}
found=0
git grep -nIiE -f - "$tree" <<<"$words" || found=$?
(( found == 1 )) || refuse $found "a file"
paths=$(git ls-tree -r -z --name-only "$tree" | tr '\0' '\n')
found=0
grep -niE -e "$words" <<<"$paths" || found=$?
(( found == 1 )) || refuse $found "a file name"
found=0
grep -niE -e "$words" <<<"$message" || found=$?
(( found == 1 )) || refuse $found "the commit message"
parent=$(git ls-remote "$url" refs/heads/main | cut -f1)
[[ -z $parent ]] || git fetch -q "$url" "$parent"
[[ -z $parent || $(git rev-parse "$parent^{tree}") != "$tree" ]] || { echo "nothing new"; exit 0; }
mail="47140095+RobertIlisei@users.noreply.github.com"
export GIT_AUTHOR_EMAIL=$mail GIT_COMMITTER_EMAIL=$mail
onto=(); [[ -z $parent ]] || onto=(-p "$parent")
commit=$(git commit-tree "$tree" "${onto[@]}" -m "$message" -m "Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>")
git push "$url" "${commit}:refs/heads/main"
