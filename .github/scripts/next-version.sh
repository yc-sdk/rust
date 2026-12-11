#!/bin/sh
# Decide whether the next release is a minor or a patch (weekly design §5).
# Usage (from the repo root, tracked files staged): [BASELINE_REV=<rev>] [CRATES_INDEX=<url>] sh .github/scripts/next-version.sh
# Exit 0: stdout = new version, then one reason per line for a minor
#   (`Breaking: <crate> (<lint>, ...)`, `MSRV: <old> → <new>`, `Removed crates: <a>, <b>`,
#   `Dependencies: <dep> <old> → <new>`). Exit 3: stdout = crates not on the index yet.
# Exit 1: any error, stdout empty. Without BASELINE_REV the base is tag v<V> and the crates.io
# sparse index (CRATES_INDEX, default https://index.crates.io) decides which crates are checked.
set -eu

[ "$#" -eq 0 ] || {
    echo "next-version.sh: no arguments expected" >&2
    exit 2
}

cd "$(git rev-parse --show-toplevel)"

fail() {
    echo "next-version.sh: $*" >&2
    exit 1
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

meta=$(cargo metadata --no-deps --format-version 1) || fail "cargo metadata failed"
V=$(printf '%s' "$meta" | jq -r '.packages[] | select(.name == "yc-sdk") | .version') || fail "cannot read the version"
printf '%s\n' "$V" | grep -Eq '^0\.[0-9]+\.[0-9]+$' || fail "unsupported version: $V"
crates=$(printf '%s' "$meta" | jq -r '.packages[] | select(.publish != []) | .name' | sort) || fail "cannot list crates"

# 1. Which crates are new (404), checked (version V on the index) or placeholders (only 0.0.0, skipped).
checked=$crates
if [ -z "${BASELINE_REV:-}" ]; then
    index=${CRATES_INDEX:-https://index.crates.io}
    checked=
    new=
    for c in $crates; do
        p1=$(printf '%s' "$c" | cut -c1-2)
        p2=$(printf '%s' "$c" | cut -c3-4)
        code=$(curl -s --max-time 30 --retry 3 -A yc-sdk-release -o "$tmp/idx" -w '%{http_code}' "$index/$p1/$p2/$c") || code=000
        case "$code" in
            404) new="$new$c
" ;;
            200)
                if grep -qF "\"vers\":\"$V\"" "$tmp/idx"; then
                    checked="$checked$c
"
                elif [ "$(grep -o '"vers":"[^"]*"' "$tmp/idx" | sort -u)" != '"vers":"0.0.0"' ]; then
                    # Not the 0.0.0 placeholder (spec §5): a half-finished publish or a garbled reply.
                    fail "$c has no $V on crates.io: finish publishing v$V (Re-run failed jobs on that release run)"
                fi
                ;;
            *) fail "crates index: $c: HTTP $code from $index" ;;
        esac
    done
    if [ -n "$new" ]; then
        printf '%s' "$new"
        exit 3
    fi
fi

# 2. Base revision.
base=${BASELINE_REV:-v$V}
git rev-parse -q --verify "$base^{commit}" > /dev/null || fail "base revision does not resolve: $base"

# 3. Metadata of the base (without cloudapi).
mkdir "$tmp/base"
git archive "$base" | tar -x -C "$tmp/base" || fail "git archive failed"
bmeta=$(cargo metadata --no-deps --format-version 1 --manifest-path "$tmp/base/Cargo.toml") || fail "cargo metadata failed for $base"

reasons=
nl='
'
add() { reasons="$reasons$1$nl"; }

pub() { printf '%s' "$1" | jq -r '.packages[] | select(.publish != []) | .name' | sort; }
printf '%s\n' "$crates" > "$tmp/cur"
removed=$(pub "$bmeta" | comm -23 - "$tmp/cur")
if [ -n "$removed" ]; then
    add "Removed crates: $(printf '%s' "$removed" | paste -sd, - | sed 's/,/, /g')"
fi

msrv() { printf '%s' "$1" | jq -r '.packages[] | select(.name == "yc-sdk") | .rust_version // "none"'; }
[ "$(msrv "$bmeta")" = "$(msrv "$meta")" ] || add "MSRV: $(msrv "$bmeta") → $(msrv "$meta")"

deps() {
    printf '%s' "$1" | jq -r '.packages[] | select(.publish != []) | .dependencies[]
        | select(.kind == null and (.name | startswith("yc-sdk") | not)) | "\(.name) \(.req)"' | sort -u
}
deps "$bmeta" > "$tmp/deps-old"
deps "$meta" > "$tmp/deps-new"
only_old=$(comm -23 "$tmp/deps-old" "$tmp/deps-new" | awk '{print $1 " " $2}')
only_new=$(comm -13 "$tmp/deps-old" "$tmp/deps-new" | awk '{print $1 " " $2}')
names=$(printf '%s\n%s\n' "$only_old" "$only_new" | awk 'NF {print $1}' | sort -u)
for d in $names; do
    o=$(printf '%s\n' "$only_old" | awk -v d="$d" '$1 == d {print $2}' | paste -sd, - | sed 's/,/, /g')
    n=$(printf '%s\n' "$only_new" | awk -v d="$d" '$1 == d {print $2}' | paste -sd, - | sed 's/,/, /g')
    add "Dependencies: $d ${o:-none} → ${n:-none}"
done

# 4. semver-checks on changed crates.
if [ -n "${BASELINE_REV:-}" ]; then
    baseflag="--baseline-rev $BASELINE_REV"
else
    baseflag="--baseline-version $V"
fi
rootchanged=0
git diff --quiet "$base" -- Cargo.toml || rootchanged=1
for c in $checked; do
    if [ "$rootchanged" = 0 ] && git diff --quiet "$base" -- "crates/$c"; then
        continue
    fi
    echo "next-version.sh: semver-checks $c" >&2
    rc=0
    # shellcheck disable=SC2086
    cargo-semver-checks semver-checks -p "$c" $baseflag --release-type minor > "$tmp/out" 2>&1 || rc=$?
    cat "$tmp/out" >&2
    case "$rc" in
        0) ;;
        100)
            lints=$(sed -n 's/^--- failure \([a-z_0-9]*\):.*/\1/p' "$tmp/out" | sort -u | paste -sd, - | sed 's/,/, /g')
            if [ -n "$lints" ]; then
                add "Breaking: $c ($lints)"
            else
                add "Breaking: $c"
            fi
            ;;
        *) fail "cargo-semver-checks failed for $c (exit $rc)" ;;
    esac
done

major=${V%%.*}
rest=${V#*.}
minor=${rest%%.*}
patch=${rest#*.}
if [ -n "$reasons" ]; then
    echo "$major.$((minor + 1)).0"
    printf '%s' "$reasons"
else
    echo "$major.$minor.$((patch + 1))"
fi
