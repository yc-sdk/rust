#!/bin/sh
# Reserve the names of new crates on crates.io (weekly design §7): publish an empty 0.0.0
# placeholder, add the Trusted Publishing config for release.yml, set trustpub_only.
# Usage: CARGO_REGISTRY_TOKEN=<token> sh .github/scripts/reserve.sh [--dry-run] <crate>...
# The token needs the scopes publish-new and trusted-publishing (crate pattern yc-sdk*).
# Prints `exists <crate>` (placeholder not needed), `would configure trusted publishing for <crate>`
# (dry run), then `ok <crate>` or `FAILED <crate>`. Exit 0: all ok. Exit 1: any FAILED. Exit 2: bad arguments.
set -eu

dry=0
if [ "${1:-}" = --dry-run ]; then
    dry=1
    shift
fi
[ "$#" -ge 1 ] || {
    echo "reserve.sh: usage: reserve.sh [--dry-run] <crate>..." >&2
    exit 2
}
for c in "$@"; do
    case $c in
        yc-sdk-*) ;;
        *)
            echo "reserve.sh: not a yc-sdk-* crate: $c" >&2
            exit 2
            ;;
    esac
done
if [ "$dry" = 0 ]; then
    [ -n "${CARGO_REGISTRY_TOKEN:-}" ] || {
        echo "reserve.sh: CARGO_REGISTRY_TOKEN is not set" >&2
        exit 2
    }
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

api() { # <method> <url> [<body>]
    curl -sSf -A yc-sdk-release -H "Authorization: $CARGO_REGISTRY_TOKEN" -H 'Content-Type: application/json' \
        -X "$1" "$2" ${3:+-d "$3"}
}

# Publish the placeholder unless the crate is in the index; a lookup failure counts as "not there".
placeholder() {
    p1=$(printf '%s' "$1" | cut -c1-2)
    p2=$(printf '%s' "$1" | cut -c3-4)
    if curl -sf -A yc-sdk-release -o /dev/null "https://index.crates.io/$p1/$p2/$1"; then
        echo "exists $1"
        return 0
    fi
    mkdir "$tmp/$1"
    cat > "$tmp/$1/Cargo.toml" <<TOML
[package]
name = "$1"
version = "0.0.0"
edition = "2024"
license = "MIT"
description = "Placeholder that reserves the name for the Yandex Cloud SDK for Rust; the real crate follows."
repository = "https://github.com/yc-sdk/rust"

[lib]
path = "lib.rs"
TOML
    echo '//! Placeholder.' > "$tmp/$1/lib.rs"
    if [ "$dry" = 1 ]; then
        cargo publish --dry-run --manifest-path "$tmp/$1/Cargo.toml"
    else
        cargo publish --manifest-path "$tmp/$1/Cargo.toml"
    fi
}

# Trusted Publishing for release.yml (a repeated POST would create a duplicate, so list first), then trustpub_only.
configure() {
    if [ "$dry" = 1 ]; then
        echo "would configure trusted publishing for $1"
        return 0
    fi
    body=$(api GET "https://crates.io/api/v1/trusted_publishing/github_configs?crate=$1") || return 1
    existing=$(printf '%s' "$body" | jq '.github_configs | length') || return 1
    case $existing in
        '' | *[!0-9]*) return 1 ;;
    esac
    if [ "$existing" = 0 ]; then
        api POST https://crates.io/api/v1/trusted_publishing/github_configs \
            "{\"github_config\":{\"crate\":\"$1\",\"repository_owner\":\"yc-sdk\",\"repository_name\":\"rust\",\"workflow_filename\":\"release.yml\",\"environment\":null}}" > /dev/null || return 1
    fi
    api PATCH "https://crates.io/api/v1/crates/$1" '{"crate":{"trustpub_only":true}}' > /dev/null
}

rc=0
for c in "$@"; do
    if placeholder "$c" && configure "$c"; then
        echo "ok $c"
    else
        echo "FAILED $c"
        rc=1
    fi
    [ "$dry" = 1 ] || sleep 1
done
exit $rc
