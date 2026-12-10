#!/bin/sh
# Builds examples/ against the crates as crates.io will serve them:
# packaged (cargo package --workspace), unpacked into <dir>, wired in by <dir>/patch.toml.
# Usage (from the repo root): [CONSUMER_LINT=0] sh .github/scripts/consumer.sh <dir>
# CONSUMER_LINT=0 builds examples without clippy.
set -eu

fail() {
    echo "consumer.sh: $*" >&2
    exit 1
}

[ $# -eq 1 ] || fail "usage: consumer.sh <dir>"
mkdir -p "$1"
dir=$(cd "$1" && pwd)

# 1. Package the working tree as is.
cargo package --workspace --exclude yc-sdk-codegen --no-verify --locked --allow-dirty ||
    fail "cargo package failed"

# 2. Unpack only the crates of the current version.
meta=$(cargo metadata --format-version 1 --no-deps) || fail "cargo metadata failed"
V=$(printf '%s' "$meta" | jq -r '.packages[] | select(.name == "yc-sdk") | .version')
pkgdir="$(printf '%s' "$meta" | jq -r .target_directory)/package"
rm -f "$dir/patch.toml"
n=0
for crate in "$pkgdir"/*-"$V".crate; do
    [ -e "$crate" ] || fail "no *-$V.crate in $pkgdir"
    name=$(basename "$crate" ".crate")
    rm -rf "${dir:?}/$name"
    tar -xzf "$crate" -C "$dir" || fail "cannot unpack $crate"
    n=$((n + 1))
done

# 3. [patch.crates-io] with absolute paths.
{
    echo "[patch.crates-io]"
    for crate in "$pkgdir"/*-"$V".crate; do
        name=$(basename "$crate" ".crate")
        echo "${name%-"$V"} = { path = \"$dir/$name\" }"
    done
} >"$dir/patch.toml"
echo "consumer.sh: unpacked $n crates of version $V into $dir" >&2

# 4. Build examples against the packages.
if [ "${CONSUMER_LINT:-1}" = 0 ]; then
    cargo build --manifest-path examples/Cargo.toml --config "$dir/patch.toml" \
        --all-targets || fail "examples do not build against the packages"
else
    cargo clippy --manifest-path examples/Cargo.toml --config "$dir/patch.toml" \
        --all-targets -- -D warnings || fail "examples do not build against the packages"
fi
cargo fmt --check --manifest-path examples/Cargo.toml || fail "examples are not formatted"

# 5. The patch must have applied.
id=$(cargo pkgid --manifest-path examples/Cargo.toml --config "$dir/patch.toml" yc-sdk) ||
    fail "cargo pkgid failed"
case $id in
"path+file://$dir/"*) ;;
*) fail "examples/Cargo.toml requires a yc-sdk version other than $V; set yc-sdk and yc-sdk-vpc to \"$V\"" ;;
esac
echo "consumer.sh: ok" >&2
