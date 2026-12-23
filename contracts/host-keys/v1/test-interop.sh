#!/bin/sh
# Keep generated interoperability outputs in one private temporary directory.
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_KEYS_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test host_keys
DN7_KEYS_TS_IN="$work/rust" DN7_KEYS_TS_OUT="$work/ts" node --test contracts/host-keys/v1/interop.test.ts
DN7_KEYS_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test host_keys
