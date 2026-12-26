#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_PLACEMENT_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test placement_interop
DN7_PLACEMENT_TS_IN="$work/rust" DN7_PLACEMENT_TS_OUT="$work/ts" node --test contracts/placement/v1/interop.test.ts
DN7_PLACEMENT_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test placement_interop
