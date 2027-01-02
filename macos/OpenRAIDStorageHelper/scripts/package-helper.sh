#!/bin/sh
# Build and stage the OpenRAIDStorageHelper.app bundle and its LaunchDaemon plist.
#
# Usage: scripts/package-helper.sh [output-dir]
#   output default: build/package
#
# Environment:
#   CONFIGURATION   SwiftPM configuration (default: release)
#   SIGN_IDENTITY   codesign identity (default: "-" for ad-hoc development signing)
#
# The default ad-hoc signature is for development on the dedicated test Mac only.
# Distribution requires the granted entitlement profile and a Developer ID
# Application identity with notarization; see docs/macos-runbook.md.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT="${1:-$ROOT/build/package}"
CONFIG="${CONFIGURATION:-release}"
SIGN_IDENTITY="${SIGN_IDENTITY:--}"
LABEL="com.adamgreenwell.openraid.StorageHelper"
APP_NAME="OpenRAIDStorageHelper.app"
PLIST_NAME="$LABEL.plist"
ENTITLEMENTS="$ROOT/Bundle/OpenRAIDStorageHelper.entitlements"

case "$OUT" in
    /*) ;;
    *) OUT="$(pwd)/$OUT" ;;
esac

echo "== building helper ($CONFIG) =="
swift build --package-path "$ROOT" -c "$CONFIG" >/dev/null
BIN_DIR=$(swift build --package-path "$ROOT" -c "$CONFIG" --show-bin-path)
BINARY="$BIN_DIR/openraid-storage-helper"
if [ ! -x "$BINARY" ]; then
    echo "FAIL: built helper binary not found: $BINARY" >&2
    exit 1
fi

echo "== staging bundle at $OUT =="
rm -rf "$OUT"
mkdir -p "$OUT/$APP_NAME/Contents/MacOS"
cp "$BINARY" "$OUT/$APP_NAME/Contents/MacOS/openraid-storage-helper"
cp "$ROOT/Bundle/Info.plist" "$OUT/$APP_NAME/Contents/Info.plist"
cp "$ROOT/Service/$PLIST_NAME" "$OUT/$PLIST_NAME"
chmod 0755 "$OUT/$APP_NAME/Contents/MacOS/openraid-storage-helper"
chmod 0644 "$OUT/$APP_NAME/Contents/Info.plist" "$OUT/$PLIST_NAME"

plutil -lint "$OUT/$APP_NAME/Contents/Info.plist" "$OUT/$PLIST_NAME" >/dev/null

echo "== signing helper (identity: $SIGN_IDENTITY) =="
if [ "$SIGN_IDENTITY" = "-" ]; then
    codesign --force --sign - --identifier "$LABEL" \
        --entitlements "$ENTITLEMENTS" "$OUT/$APP_NAME"
else
    codesign --force --sign "$SIGN_IDENTITY" --identifier "$LABEL" \
        --entitlements "$ENTITLEMENTS" --options runtime --timestamp "$OUT/$APP_NAME"
fi

echo "== verifying package =="
sh "$ROOT/scripts/verify-package.sh" "$OUT"
echo "PASS: packaged $OUT/$APP_NAME"
echo "launchd plist: $OUT/$PLIST_NAME"
echo "Install with: sudo sh \"$ROOT/scripts/install-helper-service.sh\" \"$OUT\""
