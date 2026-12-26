#!/bin/sh
# Supplemental V1 checks. The frozen interop suite also runs unmodified in CI.
set -eu
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
DN7_LIMITS_OUT="$work" node --test contracts/limits/transfer.test.ts
DN7_FILE_TS_IN="$work/valid" node --test contracts/transfer/v1/interop.test.ts
DN7_FILE_RUST_IN="$work/valid" DN7_LIMITS_IN="$work" cargo test --frozen -p dn7-protocol \
    --test transfer_interop --test transfer_limits
