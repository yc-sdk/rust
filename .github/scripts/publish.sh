#!/bin/sh
# Idempotent publish of all packages in dependency order (spec §6).
# Usage (from the repo root): [CARGO_REGISTRY_TOKEN=...] sh .github/scripts/publish.sh [--dry-run]
# Prints `skip <crate>` / `publish <crate>` (dry run) / `published <crate>`.
set -eu

dry=0
case "${1:-}" in
    --dry-run) dry=1 ;;
    "") ;;
    *)
        echo "publish.sh: unknown argument: $1" >&2
        exit 2
        ;;
esac

meta=$(cargo metadata --no-deps --format-version 1) || {
    echo "publish.sh: cargo metadata failed" >&2
    exit 1
}

version=$(printf '%s' "$meta" | jq -r '.packages[] | select(.name == "yc-sdk") | .version') || exit 1
[ -n "$version" ] || {
    echo "publish.sh: yc-sdk version not found" >&2
    exit 1
}

pairs=$(printf '%s' "$meta" | jq -r '
    .packages[] | select(.publish != []) | .name as $n
    | "\($n) \($n)",
      (.dependencies[] | select(.kind == null and (.name | startswith("yc-sdk"))) | "\(.name) \($n)")') || {
    echo "publish.sh: cannot build the dependency pairs" >&2
    exit 1
}
order=$(printf '%s\n' "$pairs" | tsort) || {
    echo "publish.sh: tsort failed" >&2
    exit 1
}

out=$(mktemp)
trap 'rm -f "$out"' EXIT

# Version $2 of crate $1 is in the sparse index (names are >= 4 chars: 2/2 layout).
# A failed lookup (crate not in the index yet) means "not published".
published() {
    p1=$(printf '%s' "$1" | cut -c1-2)
    p2=$(printf '%s' "$1" | cut -c3-4)
    curl -sf -A yc-sdk-release "https://index.crates.io/$p1/$p2/$1" | grep -q "\"vers\":\"$2\""
}

for c in $order; do
    if published "$c" "$version"; then
        echo "skip $c"
        continue
    fi
    if [ "$dry" = 1 ]; then
        echo "publish $c"
        continue
    fi
    n=0
    while :; do
        n=$((n + 1))
        if cargo publish --locked --no-verify -p "$c" > "$out" 2>&1; then
            cat "$out" >&2
            break
        fi
        cat "$out" >&2
        if [ "$n" -lt 30 ] && grep -qE 'status 429|429 Too Many Requests|no matching package named|failed to select a version for the requirement' "$out"; then
            echo "publish.sh: $c: retry $n/30 in 60s" >&2
            sleep 60
            continue
        fi
        # A publish that landed but whose response was lost is not a failure.
        if published "$c" "$version"; then
            break
        fi
        echo "publish.sh: $c: publish failed" >&2
        exit 1
    done
    echo "published $c"
done
