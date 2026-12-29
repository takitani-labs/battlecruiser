#!/usr/bin/env bash
set -euo pipefail

refuse() {
    echo "$1" >&2
    exit 1
}

notes=${1:-}
if [[ $# != 1 || ! -f $notes ]] || ! grep -q '[^[:space:]]' -- "$notes"; then
    refuse "Give the script a Markdown file with release notes."
fi

git fetch --quiet --no-tags origin +refs/heads/master:refs/remotes/origin/master
commit=$(git rev-parse refs/remotes/origin/master)
version=$(git show "$commit:Cargo.toml" | awk -F '"' '
    /^[[:space:]]*\[/ { package = $0 == "[workspace.package]" }
    package && /^version = "[^"]+"$/ { print $2 }
')
part='(0|[1-9][0-9]*)'
if [[ ! $version =~ ^$part\.$part\.$part$ ]]; then
    refuse "Set version in Cargo.toml to three plain numbers separated by dots."
fi

tag=$(git ls-remote --tags origin "refs/tags/v$version")
[[ -z $tag ]] || refuse "Raise the version first because origin already has v$version."

repo=takitani-labs/battlecruiser
passed=$(gh run list --repo "$repo" --workflow ci.yml --commit "$commit" --status success --limit 1 \
    --json databaseId --jq '.[0].databaseId // empty')
[[ -n $passed ]] || refuse "CI has not passed on $commit, so run gh workflow run ci.yml --ref master and wait for it to pass."

gh release create "v$version" --repo "$repo" --target "$commit" --title "$version" --notes-file "$notes"
