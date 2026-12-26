#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_NETWORK_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test network_interop
DN7_NETWORK_TS_IN="$work/rust" DN7_NETWORK_TS_OUT="$work/ts" node --test contracts/network/v1/interop.test.ts
DN7_NETWORK_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test network_interop
