#!/bin/sh
# Repeatedly open, query, read and close the dext user client.
# Usage: scripts/attach-detach-smoke.sh [helper-path] [cycles]
# The helper must already be signed with the userclient-access entitlement
# (see README for the ad-hoc development signing command).
set -eu

HELPER="${1:-.build/debug/openraid-storage-helper}"
CYCLES="${2:-5}"
case "$CYCLES" in
    ''|*[!0-9]*) echo "FAIL: cycles must be a positive integer" >&2; exit 64 ;;
esac
if [ "$CYCLES" -lt 1 ]; then
    echo "FAIL: cycles must be a positive integer" >&2
    exit 64
fi
if [ ! -x "$HELPER" ]; then
    echo "FAIL: helper not executable: $HELPER" >&2
    exit 64
fi

i=1
while [ "$i" -le "$CYCLES" ]; do
    out=$("$HELPER" probe 2>&1) || { echo "FAIL: probe failed on cycle $i" >&2; echo "$out" >&2; exit 1; }
    if ! echo "$out" | grep -q "user-client: opened"; then
        echo "FAIL: user client did not open on cycle $i" >&2
        echo "$out" >&2
        exit 1
    fi
    if ! echo "$out" | grep -q "user-client read: sector 0 pattern valid"; then
        echo "FAIL: sector read did not validate on cycle $i" >&2
        echo "$out" >&2
        exit 1
    fi
    if ! echo "$out" | grep -q "user-client discovery: 1 target(s), 1 LUN(s)"; then
        echo "FAIL: target/LUN discovery did not validate on cycle $i" >&2
        echo "$out" >&2
        exit 1
    fi
    if ! echo "$out" | grep -q "user-client errors: invalid/out-of-range reads and unknown selector rejected"; then
        echo "FAIL: error-path checks did not pass on cycle $i" >&2
        echo "$out" >&2
        exit 1
    fi
    i=$((i + 1))
done
echo "PASS: $CYCLES attach/detach cycles opened, validated and closed the user client"
