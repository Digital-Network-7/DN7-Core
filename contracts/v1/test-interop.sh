#!/bin/sh
# Run from any directory with Node 24 and the locked Rust dependencies cached.
set -eu
case "$*" in
  ""|--schema) ;;
  *) echo "usage: $0 [--schema]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test interop
DN7_INTEROP_IN="$work/rust" DN7_INTEROP_OUT="$work/ts" node --test contracts/v1/interop.test.ts
DN7_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test interop
if [ "$#" -eq 1 ]; then
  cargo test --frozen -p dn7-protocol --features schema --lib checked_in_schema_matches_the_rust_contract
  DN7_INTEROP_IN="$work/rust" DN7_INTEROP_OUT="$work/ts" node --test contracts/v1/schema.test.ts
fi
