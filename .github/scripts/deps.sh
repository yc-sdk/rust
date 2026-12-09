#!/bin/sh
# Allowlist of direct normal dependencies of the published packages (spec §8.1).
# Usage (from the repo root): sh .github/scripts/deps.sh
set -eu

meta=$(cargo metadata --no-deps --format-version 1) || {
    echo "deps.sh: cargo metadata failed" >&2
    exit 1
}

core='["futures-core","http","http-body-util","hyper","hyper-util","prost","prost-types","rustls","rustls-pki-types","serde","serde_json","tokio","tonic","tracing","uuid","thiserror","opentelemetry","tracing-opentelemetry"]'
generated='["yc-sdk","tonic","prost","prost-types","tokio"]'

bad=$(printf '%s' "$meta" | jq -r --argjson core "$core" --argjson gen "$generated" '
    .packages[]
    | select(.publish != [])
    | . as $p
    | ($p.name == "yc-sdk") as $is_core
    | $p.dependencies[]
    | select(.kind == null)
    | .name
    | select(
        if $is_core then IN($core[]) | not
        else (IN($gen[]) or startswith("yc-sdk-")) | not
        end)
    | "deps.sh: \($p.name): \(.) is not allowed (spec §8.1)"')

if [ -n "$bad" ]; then
    printf '%s\n' "$bad" >&2
    exit 1
fi
