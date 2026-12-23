#!/bin/sh
# Run from any directory with Node 24 and the locked Rust dependencies cached.
set -eu
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test interop
DN7_INTEROP_IN="$work/rust" DN7_INTEROP_OUT="$work/ts" node --test contracts/v1/interop.test.ts
DN7_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test interop
