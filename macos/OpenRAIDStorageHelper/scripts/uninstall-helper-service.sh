#!/bin/sh
# Stop and remove the OpenRAID storage helper LaunchDaemon and installed bundle.
#
# Usage: sudo sh scripts/uninstall-helper-service.sh
#
# Leaves the DriverKit dext untouched, keeps /Library/Logs/OpenRAID, and does not
# touch any member disks or user data.
set -eu

LABEL="com.adamgreenwell.openraid.StorageHelper"
APP_DIR="/Library/Application Support/OpenRAID"
APP_DEST="$APP_DIR/OpenRAIDStorageHelper.app"
PLIST_DEST="/Library/LaunchDaemons/$LABEL.plist"
BIN_DEST="$APP_DEST/Contents/MacOS/openraid-storage-helper"
LOG_DIR="/Library/Logs/OpenRAID"

if [ "$(id -u)" -ne 0 ]; then
    echo "FAIL: run as root (sudo sh \"$0\")" >&2
    exit 77
fi

echo "== stopping $LABEL =="
launchctl bootout "system/$LABEL" >/dev/null 2>&1 \
    || launchctl bootout system "$PLIST_DEST" >/dev/null 2>&1 \
    || true
launchctl disable "system/$LABEL" >/dev/null 2>&1 || true
sleep 1

if pgrep -f "$BIN_DEST" >/dev/null 2>&1; then
    echo "WARN: helper process is still running; check with: pgrep -fl openraid-storage-helper" >&2
fi

echo "== removing service metadata and bundle =="
rm -f "$PLIST_DEST"
rm -rf "$APP_DEST"
# Remove the parent directory only when empty; never touch unrelated files.
rmdir "$APP_DIR" 2>/dev/null || true

echo "PASS: removed $LABEL service and $APP_DEST"
echo "Logs remain in $LOG_DIR (delete manually if desired)."
echo "The DriverKit dext is not unloaded; remove it through the host app's Remove Driver flow."
