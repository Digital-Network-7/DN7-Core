# Agent standby routes V1

English · [简体中文](README.zh-CN.md)

This independent contract lets Server verify one reachable Agent on one approved Relay. A ready route carries no terminal, file, forwarding or application data. It grants no permission to connect to SSH. Device presence continues to use [Agent control V1](../../agent/v1/README.md).

## How a route becomes ready

1. At every start Agent contacts Server first. On an authenticated, registered control link with both sides explicitly configured for standby, Agent sends [`route.allocate`](fixtures/valid/agent-up.allocate.json). If Server is offline Agent makes zero Relay attempts. A [`route.unavailable`](fixtures/valid/agent-down.unavailable.json) requires at least the advertised delay before asking Server again.
2. Server checks the account, installation, active generations and admission policy. It commits a fresh route ID and a strictly increasing, durable per-installation epoch. Its [`route.assigned`](fixtures/valid/agent-down.assigned.json) contains a one-use ticket and the full route identity. Agent compares every configured identity and endpoint, validates both deadlines and consumes its local ticket before a single connection attempt.
3. Agent sends [`standby.open`](fixtures/valid/standby-up.open.json) to the pinned Relay. Relay verifies the dedicated client certificate against the configured peer and sends [`route.redeem`](fixtures/valid/relay-up.redeem.json) over its own authenticated Server link. Server checks all fields and the live ticket, then consumes the ticket atomically before returning [`route.granted`](fixtures/valid/relay-down.granted.json). Rejection returns `route.denied`.
4. Relay passes the one-use challenge to the same Agent as [`standby.accepted`](fixtures/valid/standby-down.accepted.json). Agent returns [`route.confirm`](fixtures/valid/agent-up.confirm.json) on its original registered Server link. Only Server can commit this proof and send [`route.ready`](fixtures/valid/agent-down.ready.json). Relay cannot confirm for another installation. After acceptance the standby socket allows WebSocket ping, pong and close only.

## Channels and identities

| Authenticated transport | Requests | Replies | Notifications |
| --- | --- | --- | --- |
| Registered Agent control | allocate, confirm, refresh | assigned, ready, refreshed, unavailable | release ↑, revoked ↓ |
| Relay control, `/relay/v1/routes` | redeem, renew | granted, renewed, denied | lost ↑, stop ↓ |
| Standby, `/agent/v1/standby` | standby.open | standby.accepted | none |

The first two rows use the `route.` prefix. Arrows point toward Server or back to the client. Use one fresh UUIDv4 request ID per RPC. Responses echo it. Notifications omit it. Match the entire route and any sequence on replies. Reject unknown fields, duplicates, positional arrays, explicit nulls, unexpected directions and non-canonical scalar encodings. Limit complete UTF-8 text messages and frames to 16 KiB. Do not log tickets, challenges or raw frames.

Each route binds the original device, Agent, boot and registered control ID, the route ID and epoch, the logical Relay, Relay instance, Server-issued Relay control ID and the independent standby peer ID. The authenticated transport determines the principal. IDs alone give no authority. Route epochs and per-leg sequences are positive decimal u64 strings. Other IDs are canonical lowercase UUIDv4. Generate separate fresh 32-byte random values for tickets and challenges, encoded as unpadded base64url with `dn7r1_` and `dn7c1_` prefixes respectively. Fixtures contain synthetic values only.

The current integration profile requires separate local mTLS trust roots for Agent control, Relay control and standby, role-specific leaf keys and exact peer bindings. Standby permits only canonical WSS URLs at literal `127.0.0.1` or `[::1]` with an explicit nonzero port and the exact path above. The URL must also match local trusted configuration. Reject redirects, extra protocols, paths and query strings. Never take a target from the client. A local peer list cannot authorize an offline connection.

## Deadlines and revocation

- A ticket lasts at most 10 seconds from issue. The challenge lasts at most 10 seconds from redemption. Initial leases last at most 60 seconds from allocation for Agent and from redemption for Relay. A deadline is exclusive. Also enforce the independent absolute UTC bounds in the assignment.
- Agent sends `route.refresh` and Relay sends `route.renew` while standby is live. Start each sequence at one and increment by exactly one. Renew around half the lease. Count elapsed time from the originating request, including transit. Retain the old deadline while an acknowledgment is outstanding. A late response cannot restore a lease.
- Each renewal extends only its own leg. The earlier deadline wins. A route renewal never substitutes for an Agent heartbeat. On loss, revocation, replacement, draining or uncertainty stop admission and close standby. Use the matching notification when possible. Restart with a fresh Server allocation. Persist the epoch high-water mark, never restore a route from cached endpoints, tickets or challenges.

## Rust and interoperability

Use `dn7_protocol::route::v1`. Select the authenticated `Direction` before `decode`. On the explicitly enabled Agent link `decode_control` selects the exact type from the original envelope, with no retry through another parser. Without opt-in keep the existing Agent decoder. `Message::is_reply_to` checks correlation. `Authority` tracks Server transitions and `Lease` tracks one client leg using monotonic elapsed time.

The application authenticates peers, checks credentials and absolute bounds, serializes replacement and renewal with revocation, and commits durable state before acknowledgement. Recheck current authority immediately before a positive reply. A parser or state transition alone cannot establish identity.

Run `sh contracts/route/v1/test-interop.sh` from the repository root using Node 24 and the pinned Rust toolchain. Rust and TypeScript independently validate [accepted](fixtures/valid) and [rejected](fixtures/invalid) bytes in six directions and exchange re-encoded messages. Rust also tests replay, generation changes, dual deadlines and cancellation. No socket is opened by this test.
