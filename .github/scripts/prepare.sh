#!/bin/sh
# Prepare the weekly release (weekly design §4.2): bump cloudapi to its latest tag, harvest,
# regenerate, decide whether there is anything to release, pick the version, bump, write notes, commit.
# Usage (from a clean tree): [BASELINE_REV=<rev>] [CRATES_INDEX=<url>] sh .github/scripts/prepare.sh <out-dir>
# stdout: `key=value` lines for $GITHUB_OUTPUT: release=true|false, and version=<new> when true.
# <out-dir>/summary.md is always written; <out-dir>/notes.md (= summary.md) and a commit on a release.
# Exit 0: done. Exit 1: error. Exit 2: bad arguments. Exit 3: new crates (next-version.sh), see RELEASING.md.
set -eu

[ "$#" -eq 1 ] || {
    echo "prepare.sh: usage: prepare.sh <out-dir>" >&2
    exit 2
}
out=$1
mkdir -p "$out"
summary=$out/summary.md

cd "$(git rev-parse --show-toplevel)"
here=$(cd "$(dirname "$0")" && pwd)

fail() {
    echo "prepare.sh: $*" >&2
    printf 'prepare.sh failed: %s\n' "$*" > "$summary"
    exit 1
}

V=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "yc-sdk") | .version') || fail "cargo metadata failed"
[ -n "$V" ] || fail "cannot read the version"

# 1. The base must resolve before anything is touched.
base=${BASELINE_REV:-v$V}
git rev-parse -q --verify "$base^{commit}" > /dev/null || fail "base revision does not resolve: $base"

# 2. cloudapi: from (recorded in the base) and to (latest tag).
git -C cloudapi fetch -q --tags origin || fail "cloudapi fetch failed"
sha=$(git ls-tree "$base" cloudapi | awk '{print $3}')
[ -n "$sha" ] || fail "no cloudapi in $base"
from=$(git -C cloudapi describe --tags --exact-match "$sha" 2> /dev/null) || from=$(printf '%s' "$sha" | cut -c1-7)
to=$(git -C cloudapi tag -l 'v*' --sort=-v:refname | head -1)
[ -n "$to" ] || fail "no v* tags in cloudapi"
git -C cloudapi checkout -q "$to" || fail "cannot check out cloudapi $to"

# 3. Harvest and regenerate.
cargo run --locked -p yc-sdk-codegen -- harvest >&2 || fail "harvest failed"
cargo run --locked -p yc-sdk-codegen >&2 || fail "codegen failed"
cargo metadata --format-version 1 > /dev/null || fail "cargo metadata failed"
git add -A

# 4. Anything to release?
if git diff --cached --quiet "$base" -- crates Cargo.toml; then
    echo "Nothing to release since $base (cloudapi $to)" > "$summary"
    echo "release=false"
    exit 0
fi

# 5. Version.
rc=0
vout=$(sh "$here/next-version.sh") || rc=$?
case $rc in
    0) ;;
    3)
        {
            echo "New crates, not on crates.io yet:"
            printf '%s\n' "$vout" | sed 's/^/- /'
            echo
            echo "See RELEASING.md, New crate."
        } > "$summary"
        exit 3
        ;;
    *) fail "next-version.sh failed ($rc)" ;;
esac
new=$(printf '%s\n' "$vout" | sed -n 1p)
reasons=$(printf '%s\n' "$vout" | sed 1d)
kind=minor
[ -n "$reasons" ] || kind="patch"

# 6. Notes data, before bump.sh (it touches every crate manifest).
changed=$(git diff --cached --name-only "$base" -- crates | cut -d/ -f2 | sort -u | paste -sd, - | sed 's/,/, /g')
commits=$(git log --format='- %h %s' "$base..HEAD" | grep -v '^- [0-9a-f]* chore(release): ' || true)
if [ "$from" = "$to" ]; then
    cl="cloudapi: $to (unchanged)"
else
    cl="cloudapi: $from → $to (https://github.com/yandex-cloud/cloudapi/compare/$from...$to)"
fi

sh "$here/bump.sh" "$new" >&2 || fail "bump.sh failed"
git add -A

{
    printf '## v%s — %s\n\n' "$new" "$kind"
    [ -z "$reasons" ] || printf '%s\n' "$reasons"
    printf '%s\n' "$cl"
    [ -z "$changed" ] || printf '\nChanged crates: %s\n' "$changed"
    [ -z "$commits" ] || printf '\nCommits since %s:\n%s\n' "$base" "$commits"
} > "$out/notes.md"
cp "$out/notes.md" "$summary"

printf 'chore(release): v%s\n\n%s\n' "$new" "${cl%% (https*}" | git commit -q -F - || fail "commit failed"
echo "release=true"
echo "version=$new"
