#!/usr/bin/env bash
# Build the Phase 0 macOS software SCSI controller spike.
#
#   scripts/build.sh --compile-only
#       Build without code signing; works without a developer team.
#   DEVELOPMENT_TEAM=XXXXXXXXXX scripts/build.sh
#       Full signed build for a Mac allowed to load the system extension.
set -euo pipefail

cd "$(dirname "$0")/.."

if ! command -v xcodegen >/dev/null 2>&1; then
  echo "xcodegen is required (brew install xcodegen)" >&2
  exit 1
fi

xcodegen generate

if [[ "${1:-}" == "--compile-only" ]]; then
  exec xcodebuild \
    -project OpenRAIDVirtualDiskSpike.xcodeproj \
    -scheme OpenRAIDHost \
    -configuration Debug \
    -derivedDataPath build \
    CODE_SIGNING_ALLOWED=NO \
    build
fi

if [[ -z "${DEVELOPMENT_TEAM:-}" ]]; then
  echo "Set DEVELOPMENT_TEAM to the Apple Developer team ID for a signed build," >&2
  echo "or pass --compile-only to build without signing." >&2
  exit 1
fi

exec xcodebuild \
  -project OpenRAIDVirtualDiskSpike.xcodeproj \
  -scheme OpenRAIDHost \
  -configuration Debug \
  -derivedDataPath build \
  DEVELOPMENT_TEAM="$DEVELOPMENT_TEAM" \
  build
