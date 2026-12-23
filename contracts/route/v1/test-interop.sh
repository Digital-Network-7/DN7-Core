#!/bin/sh
# Independent of terminal and Agent V1. Node 24 reads TypeScript directly.
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_ROUTE_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test route_interop --test route_state
DN7_ROUTE_TS_IN="$work/rust" DN7_ROUTE_TS_OUT="$work/ts" node --test contracts/route/v1/interop.test.ts
DN7_ROUTE_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test route_interop
