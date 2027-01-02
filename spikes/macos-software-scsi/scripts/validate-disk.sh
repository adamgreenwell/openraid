#!/bin/sh
# Validate the macOS DriverKit spike virtual disk with APFS.
# Usage: scripts/validate-disk.sh <diskN> [volume-name]
# The script refuses to touch anything that is not the 64 MiB "Virtual Disk"
# SCSI device created by the OpenRAIDVirtualDisk dext.
set -eu

DISK="${1:-}"
VOLUME="${2:-OpenRAIDTest}"
if [ -z "$DISK" ]; then
    echo "usage: $0 <disk identifier, e.g. disk4> [volume name]" >&2
    exit 64
fi
case "$DISK" in
    disk[0-9]*) ;;
    *) echo "FAIL: disk identifier must look like diskN" >&2; exit 64 ;;
esac

INFO=$(diskutil info "$DISK" 2>/dev/null || true)
echo "$INFO" | grep -q "Device / Media Name: *Virtual Disk" || { echo "FAIL: $DISK is not the OpenRAID Virtual Disk"; exit 1; }
echo "$INFO" | grep -q "Protocol: *SCSI" || { echo "FAIL: $DISK is not a SCSI device"; exit 1; }
echo "$INFO" | grep -q "67108864 Bytes" || { echo "FAIL: $DISK is not 64 MiB"; exit 1; }

MNT="/${VOLUME_ROOT:-Volumes}/$VOLUME"
echo "Erasing $DISK as APFS volume $VOLUME"
diskutil eraseDisk APFS "$VOLUME" "$DISK"

i=0
while [ ! -d "$MNT" ] && [ "$i" -lt 30 ]; do sleep 1; i=$((i + 1)); done
[ -d "$MNT" ] || { echo "FAIL: $MNT did not appear"; exit 1; }

dd if=/dev/urandom of="$MNT/openraid-test.bin" bs=1m count=16 2>/dev/null
sync
H1=$(shasum -a 256 "$MNT/openraid-test.bin" | awk '{print $1}')
echo "sha_before=$H1"

diskutil unmount "$MNT"
diskutil mountDisk "$DISK"
i=0
while [ ! -f "$MNT/openraid-test.bin" ] && [ "$i" -lt 20 ]; do sleep 1; i=$((i + 1)); done
[ -f "$MNT/openraid-test.bin" ] || { echo "FAIL: test file missing after remount"; exit 1; }

H2=$(shasum -a 256 "$MNT/openraid-test.bin" | awk '{print $1}')
echo "sha_after=$H2"
[ "$H1" = "$H2" ] || { echo "FAIL: checksum mismatch after unmount/remount"; exit 1; }
echo "PASS: 16 MiB write survived unmount/remount"

diskutil verifyVolume "$MNT"
echo "RESULT: PASS"
