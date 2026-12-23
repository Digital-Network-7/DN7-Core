#!/bin/sh
# Offline after caching the Rust dependencies and installing contracts/v1
# test dependencies. Node 24 reads the TypeScript checks directly.
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_FILE_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test transfer_interop --test transfer_state
DN7_FILE_TS_IN="$work/rust" DN7_FILE_TS_OUT="$work/ts" node --test contracts/transfer/v1/interop.test.ts
DN7_FILE_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test transfer_interop
