#!/bin/sh
# Independent of terminal V1. Node 24 reads TypeScript directly.
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_AGENT_RUST_OUT="$work/rust" cargo test --frozen -p dn7-protocol --test agent_interop --test agent_state
DN7_AGENT_TS_IN="$work/rust" DN7_AGENT_TS_OUT="$work/ts" node --test contracts/agent/v1/interop.test.ts
DN7_AGENT_RUST_IN="$work/ts" cargo test --frozen -p dn7-protocol --test agent_interop
