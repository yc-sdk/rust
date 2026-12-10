#!/bin/sh
# Rewrite the workspace version in every place it lives (weekly design §2).
# Usage (from the repo root): sh .github/scripts/bump.sh <new-version>
# Rewrites [workspace.package] version, the "=<old>" pins in crates/yc-sdk-*/Cargo.toml and the
# yc-sdk / yc-sdk-vpc requirements in examples/Cargo.toml, then refreshes Cargo.lock.
set -eu

[ "$#" -eq 1 ] || {
    echo "bump.sh: usage: bump.sh <new-version>" >&2
    exit 2
}
new=$1
printf '%s\n' "$new" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$' || {
    echo "bump.sh: not a version: $new" >&2
    exit 2
}

cd "$(git rev-parse --show-toplevel)"

old=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "yc-sdk") | .version') || {
    echo "bump.sh: cargo metadata failed" >&2
    exit 1
}
[ -n "$old" ] || {
    echo "bump.sh: yc-sdk version not found" >&2
    exit 1
}
[ "$new" != "$old" ] || {
    echo "bump.sh: new version equals the current one: $old" >&2
    exit 1
}
echo "bump.sh: $old -> $new" >&2

export OLD="$old" NEW="$new"
# [workspace.package] version in the root manifest.
perl -i -pe 'if (/^\[/) { $in = /^\[workspace\.package\]/ } if ($in && /^version = "/) { s/"\Q$ENV{OLD}\E"/"$ENV{NEW}"/ }' Cargo.toml
# Exact pins between generated crates.
perl -i -pe 's/"=\Q$ENV{OLD}\E"/"=$ENV{NEW}"/g' crates/yc-sdk-*/Cargo.toml
# Examples depend on the published crates by plain requirement, whatever it was.
perl -i -pe 's/^(yc-sdk(?:-vpc)? = )"[^"]*"/$1"$ENV{NEW}"/' examples/Cargo.toml

if grep -rlF "\"=$old\"" crates --include=Cargo.toml; then
    echo "bump.sh: \"=$old\" is still left in the files above" >&2
    exit 1
fi

cargo metadata --format-version 1 > /dev/null
