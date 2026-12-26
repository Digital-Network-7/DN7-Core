# Relay placement V1

English · [简体中文](README.zh-CN.md)

This optional extension uses the registered Agent–Server mTLS control stream. Enable the Server reader first. Older clients keep their own enrollment and route protocols. Clients configured for placement close on malformed, unrecognized or missing replies. They never silently revert to automatic allocation.

| Direction | Type | Required payload |
| --- | --- | --- |
| Agent → Server | `placement.read` | Exact live Agent V1 control identity, including device, Agent, boot and connection IDs |
| Server → Agent | `placement.state` | `control`, UTC `observed_ms` at the decision, and `binding` or explicit null |

Use a fresh request ID per read and echo it on the reply. Only one read may be outstanding. Verify the generation against the authenticated connection immediately before sending or applying a snapshot. The limit is 2,048 UTF-8 bytes. Fields, integer tokens and directions are strict. Keep the original bytes for the existing V1 decoder if classification returns no match.

A binding carries the device, a strictly positive safe integer revision, the current Relay and an optional successor. Each node has a Relay ID and an explicit UTC expiry in **seconds** or null. A successor requires a retiring current node and must outlive it. Only identical revisions may be replayed with a fresh request. Reject older or conflicting plans. A null snapshot suspends allocation and preserves the high-water mark.

Refresh on registration, reconnect, Beijing midnight and at the 48-hour boundary. Bound the uncertainty by the request round trip. Refresh before using an expired observation. Retire conservatively even during an outage. Signal missing replacements. Switching requires a separate authorized route and confirmation of the new connection before publication. The snapshot has no endpoint, ticket, peer address, SSH access or forwarding authority.

See [valid examples](fixtures/valid) and [rejection cases](fixtures/invalid). Run `sh contracts/placement/v1/test-interop.sh` with Node 24 and the pinned Rust toolchain.
