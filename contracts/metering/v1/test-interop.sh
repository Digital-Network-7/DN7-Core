#!/bin/sh
# Independent of terminal, Agent, route and transfer. Node 24 reads TypeScript directly.
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_METERING_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test metering_interop --test metering_state
DN7_METERING_TS_IN="$work/rust" DN7_METERING_TS_OUT="$work/ts" node --test contracts/metering/v1/interop.test.ts
DN7_METERING_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test metering_interop
