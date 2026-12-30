#!/bin/sh

# Whether kfxconv needs a release, and whether a tag's claim holds.
#   ./release-check.sh [kfxconv-vX.Y.Z]   $GITHUB_OUTPUT, when set, takes the scope.
set -eu

cd "$(dirname "$0")"

KFXCONV_PATHS="kfxconv jxr build-kindle.sh device/extensions/kfxconv"

KFXCONV_VERSION="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' kfxconv/Cargo.toml | head -1)"
[ -n "$KFXCONV_VERSION" ] || { echo "error: no version in kfxconv/Cargo.toml [package]" >&2; exit 1; }

version_of() {
    case "$1" in
    kfxconv) echo "$KFXCONV_VERSION" ;;
    esac
}

paths_of() {
    case "$1" in
    kfxconv) echo "$KFXCONV_PATHS" ;;
    esac
}

manifest_of() {
    case "$1" in
    kfxconv) echo "kfxconv/Cargo.toml [package]" ;;
    esac
}

# build-kindle.sh stamps config.xml from the manifest at build time.
config_drift() {
    case "$1" in
    kfxconv) file="device/extensions/kfxconv/config.xml" ;;
    esac
    [ -f "$file" ] || return 0
    stamped="$(sed -n 's#.*<version>\([^<]*\)</version>.*#\1#p' "$file" | head -1)"
    want="$(version_of "$1")"
    if [ "$stamped" != "$want" ]; then
        echo "note: $file says $stamped, $(manifest_of "$1") says $want"
    fi
}

# Prints "<product> <version>" for each product $1 names; `+` joins two.
tag_claims() {
    printf '%s\n' "$1" | tr '+' '\n' | while IFS= read -r part; do
        case "$part" in
        kfxconv-v[0-9]*) echo "kfxconv ${part#kfxconv-v}" ;;
        *) echo "unknown $part" ;;
        esac
    done
}

# Prints "<version> <tag>" for the highest version any tag claims for $1.
last_tag() {
    product="$1"
    git tag --list 2>/dev/null | while IFS= read -r t; do
        tag_claims "$t" | while read -r p v; do
            if [ "$p" = "$product" ]; then
                printf '%s %s\n' "$v" "$t"
            fi
        done
    done | sort -V | tail -1
}

# Counts files under $2's paths between tag $1 and HEAD; `?` for an absent tag.
# paths_of splits unquoted, one word per path.
changed_files() {
    if ! git rev-parse -q --verify "refs/tags/$1^{commit}" >/dev/null 2>&1; then
        echo "?"
        return
    fi
    # shellcheck disable=SC2046
    git diff --name-only "$1..HEAD" -- $(paths_of "$2") | wc -l | tr -d ' '
}

# One line saying whether $1 needs a version bump, a tag, or neither.
verdict() {
    product="$1"
    version="$(version_of "$product")"
    last="$(last_tag "$product")"
    if [ -z "$last" ]; then
        echo "$product has never been tagged — tag $product-v$version to release it"
        return
    fi
    last_version="${last%% *}"
    last_name="${last#* }"
    n="$(changed_files "$last_name" "$product")"
    case "$n" in
    '?') echo "$product: $last_name is not in this clone, so nothing can be compared" ;;
    0) echo "$product has no change since $last_name — no release needed" ;;
    *)
        if [ "$version" = "$last_version" ]; then
            echo "$product has $n changed $(plural "$n") since $last_name and is still at $version — bump it, then tag"
        else
            echo "$product has $n changed $(plural "$n") since $last_name — release it as $product-v$version"
        fi
        ;;
    esac
}

# Counts files under $1's paths that no commit carries.
uncommitted() {
    # shellcheck disable=SC2046
    git status --porcelain -- $(paths_of "$1") 2>/dev/null | wc -l | tr -d ' '
}

# `file` for one, `files` for any other count.
plural() {
    [ "$1" = 1 ] && echo file || echo files
}

# Prints $1's table line: manifest version, last tag, distance from it.
row() {
    product="$1"
    last="$(last_tag "$product")"
    if [ -z "$last" ]; then
        printf '%-8s %-8s %-16s %s\n' "$product" "$(version_of "$product")" "(none)" "everything"
        return
    fi
    last_name="${last#* }"
    n="$(changed_files "$last_name" "$product")"
    case "$n" in
    0) since="unchanged" ;;
    '?') since="unknown" ;;
    1) since="1 file" ;;
    *) since="$n files" ;;
    esac
    dirty="$(uncommitted "$product")"
    [ "$dirty" = 0 ] || since="$since, $dirty uncommitted"
    printf '%-8s %-8s %-16s %s\n' "$product" "$(version_of "$product")" "$last_name" "$since"
}

TAG="${1:-}"

printf '%-8s %-8s %-16s %s\n' product version "last tag" "changed since"
row kfxconv
config_drift kfxconv
echo

if [ -z "$TAG" ]; then
    verdict kfxconv
    if [ -n "${GITHUB_OUTPUT:-}" ]; then
        {
            echo "products="
            echo "kfxconv_version=$KFXCONV_VERSION"
            echo "kfxconv_build=true"
            echo "kfxconv_check=true"
            echo "asset=kfxconv-v$KFXCONV_VERSION-kindle"
        } >>"$GITHUB_OUTPUT"
    fi
    exit 0
fi

CLAIMS="$(tag_claims "$TAG")"
PRODUCTS=""
FAILED=0
OLD_IFS="$IFS"
IFS='
'
for claim in $CLAIMS; do
    product="${claim%% *}"
    claimed="${claim#* }"
    if [ "$product" = unknown ]; then
        echo "error: '$claimed' in tag '$TAG' names no product." >&2
        echo "       expected kfxconv-vX.Y.Z." >&2
        FAILED=1
        continue
    fi
    want="$(version_of "$product")"
    if [ "$claimed" != "$want" ]; then
        echo "error: $TAG claims $product $claimed, and $(manifest_of "$product") holds $want" >&2
        FAILED=1
        continue
    fi
    PRODUCTS="$product"
    echo "$TAG releases $product $claimed"
done
IFS="$OLD_IFS"
[ "$FAILED" = 0 ] || exit 1

if [ -n "${GITHUB_OUTPUT:-}" ]; then
    {
        echo "products=$PRODUCTS"
        echo "kfxconv_version=$KFXCONV_VERSION"
        echo "kfxconv_build=true"
        echo "kfxconv_check=true"
        echo "asset=kfxconv-v$KFXCONV_VERSION-kindle"
    } >>"$GITHUB_OUTPUT"
fi
