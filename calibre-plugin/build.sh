#!/bin/sh
# Build target/bokai-kfx-output.zip: the Calibre plugin with bokai inside,
# for the platform this runs on. PROFILE picks the cargo profile.
set -eu

cd "$(dirname "$0")/.."
PROFILE="${PROFILE:-release}"
cargo build --profile "$PROFILE" -p bokai --bin bokai

EXE=""
[ -f "target/$PROFILE/bokai.exe" ] && EXE=".exe"
OUT="$PWD/target/bokai-kfx-output.zip"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

mkdir "$STAGE/bundle"
cp "target/$PROFILE/bokai$EXE" "$STAGE/bundle/"
cp calibre-plugin/*.py calibre-plugin/plugin-import-name-*.txt LICENSE "$STAGE/"
cd "$STAGE"
git hash-object "bundle/bokai$EXE" > bundle-id
rm -f "$OUT"
zip -qr "$OUT" .
echo "$OUT"
