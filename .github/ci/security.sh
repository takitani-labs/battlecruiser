#!/usr/bin/env bash
# Looks for secrets and for known holes. Everybody can read what this prints, so it says where a secret is and never
# what it is.
#
#   security.sh leaks [REV]    every commit of every branch, or only those of REV, with its message
#   security.sh published      issues, pull requests, releases with their files, and the logs of CI
#   security.sh dependencies   the crates in Cargo.lock
#   security.sh android        the libraries of the Android app
#   security.sh workflows      the workflows themselves
set -euo pipefail
cd "$(dirname "$0")/../.."

repo=https://github.com/takitani-labs/battlecruiser
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Takes a program from its release, and only if it is the file that somebody looked at.
get() {
    local url=$1 sum=$2 name=$3
    curl -fsSL --retry 3 --output "$tmp/download" "$url"
    sha256sum --check --quiet <<<"$sum  $tmp/download"
    if [[ $url == *.t*gz ]]; then
        mkdir "$tmp/unpacked"
        tar -xzf "$tmp/download" -C "$tmp/unpacked"
        find "$tmp/unpacked" -type f -name "$name" -exec mv {} "$tmp/$name" \;
        rm -rf "$tmp/unpacked"
    else
        mv "$tmp/download" "$tmp/$name"
    fi
    chmod +x "$tmp/$name"
}

betterleaks() {
    get https://github.com/betterleaks/betterleaks/releases/download/v2.0.3/betterleaks_2.0.3_linux_x64.tar.gz \
        08300905d9c526a19712779ba05084a734ed9fdcc633da72a8ec4a708a6ba2ac betterleaks
    "$tmp/betterleaks" config check .github/ci/leaks.toml

    local config=.github/ci/leaks.toml code=0 names=${PRIVATE_NAMES:-} file
    file=$(git rev-parse --git-common-dir)/info/private-names
    if [[ -z $names && -f $file ]]; then
        names=$(<"$file")
    fi
    if [[ -n $names ]]; then
        config=$tmp/leaks.toml
        # The history before this date has some of these names, and everybody has had it since.
        cat >"$config" <<EOF
[extend]
path = ".github/ci/leaks.toml"

[[rules]]
id = "private-name"
description = "The name of something that is not public"
regex = '''(?i)\b(?:$names)\b'''
filter = '''(attributes["git.date"] ?? "9") < "2026-12-31T20:00:00Z"'''
EOF
    elif [[ -z ${GITHUB_EVENT_NAME:-} ]]; then
        echo "Nobody looked for private names, because there is no $file."
    elif [[ $GITHUB_EVENT_NAME == pull_request ]]; then
        echo "::notice::A pull request cannot read PRIVATE_NAMES, so nobody looked for private names."
    else
        echo "::error::PRIVATE_NAMES is empty, so nobody looked for private names."
        code=1
    fi

    local scan=0
    "$tmp/betterleaks" "$@" --config "$config" --ignore-file .github/ci/leaks.ignore --redact --silent \
        --output "$tmp/leaks.json" 2>"$tmp/log" || scan=$?
    # An error in the rule of the names would print them.
    grep -v private-name "$tmp/log" || true
    if ((scan > 1)) || ! jq -e '.scan.state == "complete"' "$tmp/leaks.json" &>/dev/null; then
        echo "::error::betterleaks did not finish"
        exit 1
    fi
    jq -r '.findings[] | "::error::\(.rule_id) in \(
        if .location.path then "\(.location.path):\(.location.start_line)" else .attributes.resource end) \(
        .attributes["git.sha"] // .attributes.url // "")"' "$tmp/leaks.json"
    if ((scan)); then
        echo "If it was pushed, it is public: take it out of use first. If not, take it out of the commit."
        echo "For a false alarm, add the output of printf %s 'the value' | sha256sum to .github/ci/leaks.ignore."
    fi
    exit $((code || scan))
}

case ${1:-} in
leaks)
    betterleaks git . ${2:+--revision "$2"} --include merges,commit-messages,tag-messages
    ;;
published)
    # Older ones were looked at on the days before.
    betterleaks github "$repo" --since "$(date --utc --date '14 days ago' +%F)" \
        --include issues,issue-comments,prs,pr-comments,discussions,releases,release-assets,actions,action-artifacts \
        --exclude repos
    ;;
dependencies)
    get https://github.com/rustsec/rustsec/releases/download/cargo-audit%2Fv0.23.0/cargo-audit-x86_64-unknown-linux-musl-v0.23.0.tgz \
        4f01c74ed84b2dffd0b1d37012a62cdf2a92c96e25bdf8eec7fcc0d4d3eb7811 cargo-audit
    "$tmp/cargo-audit" audit --deny unsound --deny yanked
    ;;
android)
    get https://github.com/google/osv-scanner/releases/download/v2.8.1/osv-scanner_linux_amd64 \
        57f5f728d1d2e5fe74c38e9e900d3ce707316b206360cfc3a798eb997d183b1f osv-scanner
    trap 'rm -rf "$tmp" android/app/gradle.lockfile android/settings-gradle.lockfile' EXIT
    (cd android && ./gradlew --no-daemon --quiet --init-script ../.github/ci/lock.gradle \
        :app:dependencies --configuration releaseRuntimeClasspath --write-locks >/dev/null)
    "$tmp/osv-scanner" scan source --lockfile android/app/gradle.lockfile
    ;;
workflows)
    get https://github.com/zizmorcore/zizmor/releases/download/v1.34.0/zizmor-x86_64-unknown-linux-gnu.tar.gz \
        00033f081cb32597a3b65c1eb127d463fa2ea3a568ff3f0c0a0b7eeb4c0fed50 zizmor
    "$tmp/zizmor" --no-progress .github
    ;;
*)
    sed -n '5,9s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
