# Private network control V1

[简体中文](README.zh-CN.md) · [Rust codec](../../../crates/dn7-protocol/src/network/v1.rs)

A Server sends invalidations over a dedicated, pinned mTLS WebSocket at `/network/v1/control`. Both sides pin the carrier's logical ID, instance ID and region outside the wire. This channel is separate from Agent standby and from encrypted network traffic. It never carries accounts, device keys, addresses, forwarding permission or commands for a host.

Each text frame is a UTF-8 JSON object of at most 1,024 bytes. The [valid requests](valid.jsonl) show the exact field sets. Reject unknown, duplicate and missing fields, positional arrays, explicit null, invalid UUIDv4 values and noncanonical integers. Revisions are per network from 1 through 9,007,199,254,740,991 inclusive. Regions are `mainland` or `overseas`.

| Server | Relay | Meaning |
| --- | --- | --- |
| `network.state` | `network.applied` | Invalidate older grants for one network before acknowledging |
| `network.sync` | `network.synced` | Confirm catch-up or liveness without a change field |

For each attempt the Server generates a fresh UUIDv4 request ID. Only one command may be in flight. Return the same ID and payload on the same authenticated connection, changing only the message type. A receipt for a superseded revision cannot confirm a newer one. An identical revision and action is idempotent. Reject a different action at the same revision, a regression or a mismatched identity.

A `freeze` rejects new use and stops existing traffic for that network. A `withdraw` removes it from this carrier. A `recheck` invalidates previous decisions and requires fresh verification of both endpoints, location, keys and leases. It never opens a route. Every connection starts closed, receives the current state before its first barrier and loses its authority on disconnect. An empty snapshot does not permit forwarding. Recheck UTC expiry and the local monotonic bound independently of delivery.

Run `sh contracts/network/v1/test-interop.sh` from the repository root with Node 24. The tests exchange raw frames in both directions between independent Rust and TypeScript readers and reject the [malformed corpus](invalid.jsonl).
