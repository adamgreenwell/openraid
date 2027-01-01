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
sanitizer_flags=()
case "$(uname -s)" in
  Linux)
    link_flags=(-lpthread -ldl -lm)
    ;;
esac
if [[ "${OPENRAID_SANITIZE:-0}" == "1" ]]; then
  sanitizer_flags=(-fsanitize=address,undefined -fno-omit-frame-pointer)
fi

"${CC:-cc}" -std=c11 -Wall -Wextra -Werror \
  "${sanitizer_flags[@]}" \
  -I"$root/crates/openraid-ffi/include" \
  "$root/crates/openraid-ffi/tests/c_smoke.c" \
  "$lib" "${link_flags[@]}" "${sanitizer_flags[@]}" \
  -o "$out"

"$out"
