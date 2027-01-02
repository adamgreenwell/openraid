#!/bin/sh
# Validate a packaged OpenRAIDStorageHelper.app and LaunchDaemon plist.
#
# Usage: scripts/verify-package.sh [package-dir]
#   package-dir default: build/package
#
# Checks bundle identity and version alignment, code signature and entitlement,
# launchd wired paths/flags, shell syntax, and package file permissions.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PKG="${1:-$ROOT/build/package}"
LABEL="com.adamgreenwell.openraid.StorageHelper"
APP="$PKG/OpenRAIDStorageHelper.app"
PLIST="$PKG/$LABEL.plist"
BIN="$APP/Contents/MacOS/openraid-storage-helper"
EXPECTED_BIN="/Library/Application Support/OpenRAID/OpenRAIDStorageHelper.app/Contents/MacOS/openraid-storage-helper"
PB="/usr/libexec/PlistBuddy"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

[ -d "$APP" ] || fail "missing bundle: $APP"
[ -f "$PLIST" ] || fail "missing launchd plist: $PLIST"
[ -x "$BIN" ] || fail "missing executable: $BIN"
[ ! -L "$APP" ] || fail "bundle must not be a symlink"
[ ! -L "$PLIST" ] || fail "launchd plist must not be a symlink"

plutil -lint "$APP/Contents/Info.plist" "$PLIST" >/dev/null

[ "$("$PB" -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist")" = "$LABEL" ] \
    || fail "Info.plist CFBundleIdentifier does not match $LABEL"
[ "$("$PB" -c 'Print :CFBundleExecutable' "$APP/Contents/Info.plist")" = "openraid-storage-helper" ] \
    || fail "Info.plist CFBundleExecutable is not openraid-storage-helper"
[ "$("$PB" -c 'Print :LSMinimumSystemVersion' "$APP/Contents/Info.plist")" = "27.3" ] \
    || fail "Info.plist LSMinimumSystemVersion is not 27.3"

INFO_VERSION=$("$PB" -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")
SOURCE_VERSION=$(sed -n 's/^let helperVersion = "\(.*\)"$/\1/p' "$ROOT/Sources/OpenRAIDStorageHelper/main.swift")
# Do not execute the signed binary here: its restricted DriverKit user-client
# entitlement is killed by AMFI on machines without development signing policy.
[ -n "$SOURCE_VERSION" ] || fail "could not read helperVersion from main.swift"
[ "$INFO_VERSION" = "$SOURCE_VERSION" ] \
    || fail "Info.plist version ($INFO_VERSION) does not match helper version ($SOURCE_VERSION)"

codesign --verify --deep --strict "$APP" 2>/dev/null || fail "codesign verification failed"
ENTITLEMENTS=$(codesign -d --entitlements :- "$APP" 2>/dev/null || true)
echo "$ENTITLEMENTS" | grep -q "com.apple.developer.driverkit.userclient-access" \
    || fail "userclient-access entitlement missing"
echo "$ENTITLEMENTS" | grep -q "com.adamgreenwell.openraid.VirtualDisk" \
    || fail "userclient-access does not name the OpenRAID dext"

[ "$("$PB" -c 'Print :Label' "$PLIST")" = "$LABEL" ] || fail "launchd Label is wrong"
[ "$("$PB" -c 'Print :ProgramArguments:0' "$PLIST")" = "$EXPECTED_BIN" ] \
    || fail "launchd ProgramArguments[0] is not $EXPECTED_BIN"
[ "$("$PB" -c 'Print :ProgramArguments:1' "$PLIST")" = "serve" ] \
    || fail "launchd ProgramArguments[1] is not serve"
[ "$("$PB" -c 'Print :RunAtLoad' "$PLIST")" = "true" ] || fail "launchd RunAtLoad is not true"
[ "$("$PB" -c 'Print :KeepAlive:SuccessfulExit' "$PLIST")" = "false" ] \
    || fail "launchd KeepAlive does not restart only on unsuccessful exit"
[ "$("$PB" -c 'Print :UserName' "$PLIST")" = "root" ] || fail "launchd UserName is not root"
[ "$("$PB" -c 'Print :GroupName' "$PLIST")" = "wheel" ] || fail "launchd GroupName is not wheel"
[ "$("$PB" -c 'Print :WorkingDirectory' "$PLIST")" = "/Library/Application Support/OpenRAID" ] \
    || fail "launchd WorkingDirectory is wrong"
case "$("$PB" -c 'Print :StandardOutPath' "$PLIST")" in
    /Library/Logs/OpenRAID/*) ;;
    *) fail "launchd StandardOutPath is not under /Library/Logs/OpenRAID" ;;
esac
case "$("$PB" -c 'Print :StandardErrorPath' "$PLIST")" in
    /Library/Logs/OpenRAID/*) ;;
    *) fail "launchd StandardErrorPath is not under /Library/Logs/OpenRAID" ;;
esac

if find "$PKG" -perm -o+w -print | grep -q .; then
    fail "package contains world-writable paths"
fi

for script in "$ROOT"/scripts/*.sh; do
    sh -n "$script" || fail "shell syntax error: $script"
done

echo "PASS: helper package verified ($LABEL / version $INFO_VERSION)"
