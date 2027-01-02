#!/bin/sh
# Install the packaged OpenRAIDStorageHelper.app and LaunchDaemon as root.
#
# Usage: sudo sh scripts/install-helper-service.sh [package-dir]
#   package-dir default: build/package (run scripts/package-helper.sh first)
#
# This installs only the helper service; it does not load or approve the dext.
set -eu

LABEL="com.adamgreenwell.openraid.StorageHelper"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PKG="${1:-$ROOT/build/package}"
APP_SRC="$PKG/OpenRAIDStorageHelper.app"
PLIST_SRC="$PKG/$LABEL.plist"
APP_DIR="/Library/Application Support/OpenRAID"
APP_DEST="$APP_DIR/OpenRAIDStorageHelper.app"
PLIST_DEST="/Library/LaunchDaemons/$LABEL.plist"
LOG_DIR="/Library/Logs/OpenRAID"
BIN_DEST="$APP_DEST/Contents/MacOS/openraid-storage-helper"

if [ "$(id -u)" -ne 0 ]; then
    echo "FAIL: run as root (sudo sh \"$0\" \"$PKG\")" >&2
    exit 77
fi

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

[ -d "$APP_SRC" ] || fail "missing packaged bundle: $APP_SRC (run scripts/package-helper.sh first)"
[ -f "$PLIST_SRC" ] || fail "missing packaged launchd plist: $PLIST_SRC"
[ -x "$APP_SRC/Contents/MacOS/openraid-storage-helper" ] || fail "packaged helper executable missing"
[ ! -L "$APP_SRC" ] || fail "packaged bundle must not be a symlink"
[ ! -L "$PLIST_SRC" ] || fail "packaged plist must not be a symlink"

plutil -lint "$PLIST_SRC" >/dev/null
codesign --verify --deep --strict "$APP_SRC" || fail "packaged helper signature verification failed"

# The launchd plist and the install target must agree on the executable path.
PLIST_PROGRAM=$(/usr/libexec/PlistBuddy -c 'Print :ProgramArguments:0' "$PLIST_SRC")
[ "$PLIST_PROGRAM" = "$BIN_DEST" ] \
    || fail "plist ProgramArguments[0] ($PLIST_PROGRAM) does not match install path ($BIN_DEST)"

echo "== stopping any existing service =="
launchctl bootout "system/$LABEL" >/dev/null 2>&1 || true

echo "== installing helper to $APP_DEST =="
install -d -o root -g wheel -m 0755 "$APP_DIR" "$LOG_DIR"
rm -rf "$APP_DEST"
/usr/bin/ditto "$APP_SRC" "$APP_DEST"
chown -R root:wheel "$APP_DEST"
chmod -R go-w "$APP_DEST"
[ -x "$BIN_DEST" ] || fail "installed helper is not executable: $BIN_DEST"

install -o root -g wheel -m 0644 "$PLIST_SRC" "$PLIST_DEST"

echo "== starting $LABEL =="
launchctl bootstrap system "$PLIST_DEST"
launchctl enable "system/$LABEL" >/dev/null 2>&1 || true
launchctl kickstart -k "system/$LABEL" >/dev/null 2>&1 || true
sleep 2

launchctl print "system/$LABEL" >/dev/null 2>&1 || fail "service is not loaded"
if ! pgrep -f "$BIN_DEST" >/dev/null 2>&1; then
    fail "service process is not running; check $LOG_DIR/storage-helper.err.log"
fi

echo "PASS: installed $LABEL"
echo "  bundle: $APP_DEST"
echo "  plist:  $PLIST_DEST"
echo "  logs:   $LOG_DIR/storage-helper.out.log and storage-helper.err.log"
