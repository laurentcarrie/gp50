#!/usr/bin/env bash
# Bump the version, commit and tag it. Pushing is left to you.
set -euo pipefail

cd "$(dirname "$0")/.."

case "${1:-}" in
    patch | minor | major) level=$1 ;;
    *)
        echo "usage: $0 patch|minor|major" >&2
        exit 2
        ;;
esac

if [[ -n $(git status --porcelain) ]]; then
    echo "error: the working tree is not clean" >&2
    exit 1
fi

current=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
IFS=. read -r major minor patch <<<"$current"
case $level in
    major) new="$((major + 1)).0.0" ;;
    minor) new="$major.$((minor + 1)).0" ;;
    patch) new="$major.$minor.$((patch + 1))" ;;
esac

# Restore the manifest if anything fails before the commit.
trap 'git checkout -q -- Cargo.toml Cargo.lock' ERR

sed -i "0,/^version = \"$current\"$/s//version = \"$new\"/" Cargo.toml
cargo update --workspace --offline --quiet
cargo test --quiet

git commit -q -m "Release v$new" Cargo.toml Cargo.lock
trap - ERR
git tag -a "v$new" -m "v$new"

echo "$current -> $new"
echo "publish with: git push --follow-tags"
