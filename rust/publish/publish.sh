#!/bin/zsh
# Pushes this commit's files to the MARVIN-Rust repository as one new commit.
# The history here never goes along: it holds files that must not be published.
# Usage: publish.sh "commit message"
set -euo pipefail
url=https://github.com/RobertIlisei/MARVIN-Rust.git
message=${1:?"a commit message is needed"}
cd "$(git rev-parse --show-toplevel)"
index=$(mktemp -u); trap 'rm -f "$index"' EXIT
export GIT_INDEX_FILE=$index
git read-tree HEAD
# The original engine and what only it needs.
git rm -rq --cached --ignore-unmatch -- sidecar .github package.json pnpm-lock.yaml \
  pnpm-workspace.yaml turbo.json tsconfig.json tsconfig.base.json vitest.config.ts biome.json
for file in README.md CONTRIBUTING.md SECURITY.md; do
  git update-index --add --cacheinfo "100644,$(git rev-parse "HEAD:rust/publish/$file"),$file"
done
tree=$(git write-tree)
if git grep -nIiE '/Users/robert|agri-?(saas|core)|session_0[0-9a-z]{6}|192\.168\.' "$tree" -- ':!rust/publish/publish.sh'; then
  echo "private text found, nothing pushed" >&2; exit 1
fi
parent=$(git ls-remote "$url" refs/heads/main | cut -f1)
[[ -z $parent ]] || git fetch -q "$url" "$parent"
[[ -z $parent || $(git rev-parse "$parent^{tree}") != "$tree" ]] || { echo "nothing new"; exit 0; }
mail="47140095+RobertIlisei@users.noreply.github.com"
export GIT_AUTHOR_EMAIL=$mail GIT_COMMITTER_EMAIL=$mail
onto=(); [[ -z $parent ]] || onto=(-p "$parent")
commit=$(git commit-tree "$tree" "${onto[@]}" -m "$message" -m "Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>")
git push "$url" "${commit}:refs/heads/main"
