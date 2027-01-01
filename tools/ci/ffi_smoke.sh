#!/usr/bin/env bash
# Build the freestanding OpenRAID C static library and run the C consumer test.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
manifest="$root/crates/openraid-ffi/Cargo.toml"

cargo build --manifest-path "$manifest" -p openraid-ffi-static --release

lib="$root/crates/openraid-ffi/target/release/libopenraid_ffi_static.a"
if [[ ! -f "$lib" ]]; then
  echo "missing static library: $lib" >&2
  exit 1
fi

out="$root/crates/openraid-ffi/target/openraid_ffi_c_smoke"
link_flags=()
case "$(uname -s)" in
  Linux)
    link_flags=(-lpthread -ldl -lm)
    ;;
esac

"${CC:-cc}" -std=c11 -Wall -Wextra -Werror \
  -I"$root/crates/openraid-ffi/include" \
  "$root/crates/openraid-ffi/tests/c_smoke.c" \
  "$lib" "${link_flags[@]}" \
  -o "$out"

"$out"
