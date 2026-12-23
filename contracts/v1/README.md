# DN7 terminal protocol V1

**English** · [简体中文](README.zh-CN.md)

M1.3 working contract. See the [Rust API](../../crates/dn7-protocol/src/v1) and [raw examples](fixtures). All addresses and tickets in examples are fictitious. No live SSH connection is made.

## One terminal

Create a session with an authenticated HTTP request. The application keeps the same `Idempotency-Key` across transport retries. Only the first message of a new terminal WebSocket carries the session ticket. The user never copies the ticket or selects the Relay.

| Fixture directory | Direction | Operations |
| --- | --- | --- |
| `request` / `issued` | Client ↔ Server | Session creation and assignment of a `wss://…/ws/v1/terminal` endpoint |
| `client` | Client → Relay | `session.attach`, `terminal.resize`, `terminal.ack`, `session.close` |
| `relay` | Relay → client | `session.ready`, `session.closed`, `error` |
| `upstream` | Relay → Server | `grant.redeem`, `session.progress`, `lease.renew` |
| `downstream` | Server → Relay | `grant.accepted`, `session.progressed`, `lease.renewed`, `lease.revoked`, `error` |

Each WebSocket text message is a single UTF-8 object with `v` set to integer `1`, a `type` and an object `payload`. Requests and replies share a `request_id`. Events omit that field. Only errors may be either correlated or unsolicited. The attach and redemption IDs must differ.

1. Decode the original bytes with the appropriate `http`, `terminal` or `control` entry point. Preserve duplicate fields and integer tokens until validation. Reject unsupported directions and versions.
2. Apply `RelaySession::on_client` before performing any client operation. Move the attach ticket into `PendingGrant::begin` and send the redemption on the authenticated control link. No login credentials cross that link in the samples.
3. Match the response to the control request and session. Use the Server-provided target and dimensions. M1 supports `public_ssh` only. An unknown host key permits observation only. Check a pinned key before requesting credentials. Never automatically approve a changed key.
4. Report `connecting` and `ready`. Match the Server acknowledgment to the original report before sending `session.ready` with the client's attach ID. Call `ready_sent` only after sending the message. Preserve welcome output in order.
5. Check the lease before forwarding. On cancellation, revocation, timeout or disconnect, stop forwarding and claim cleanup once. Never replay terminal input. A new connection uses a new session.

## Limits and recovery

| Resource | V1 rule |
| --- | --- |
| JSON | 16 KiB per complete body or message. Apply limits during reassembly too. |
| Ticket | Nonempty, at most 4 KiB as a compact JSON string in UTF-8, including quotes and escapes. This leaves space for all three message envelopes. |
| Binary PTY data | 32 KiB per message, raw bytes in both directions. UTF-8 sequences may split across messages. |
| Output | Fixed 256 KiB window. Count cumulative bytes processed by the client. Duplicate receipts add no credit. Continue processing control traffic under backpressure. |
| Input | 64 KiB pending per terminal. Do not silently drop excess input. |
| Authorization | The example grants 60 seconds. Count from the local send time and reject stale, expired, mismatched or revoked replies. Timers belong to the application. |

The Server must authenticate the account, bind the operation key to the login context, verify tickets and their expiry, check ownership, targets, Relay instance and configuration, and commit changes atomically. `Issuance` models the transitions for one intent. It assumes the supplied generation belongs to the verified ticket. If the HTTP reply is lost, replace only a still-unconsumed generation. If the redemption reply is lost, query the original state. A missing reply never authorizes a second PTY.

If a Relay disappears, the Server can finish locally. Recheck the active deadline under the session lock, then call `Issuance::timeout`. A cleanup timeout ends a closing session normally. A ticket, setup or active lease timeout records a failure without marking a user cancellation. Claim cleanup once, even when a late report arrives.

Call `send_output` before queuing each write and `commit_output` in order after transport success. Stop on write failure. Both pending and unacknowledged writes occupy the window. Only committed bytes may be acknowledged.

Relay URLs use ASCII DNS names or IP literals, with brackets around IPv6. An explicit port must consist of ASCII digits and represent 1–65535. SSH targets carry a separate port and use unbracketed IPv6. Reject shorthand IPv4 and ambiguous numeric DNS suffixes.

The application also owns DNS and egress checks, host key verification, credential delivery, SSH, sockets, the byte queues, durable storage and quota enforcement. `budget_ref` is an opaque reference. The Core codec cannot establish trust in a URL, a key or a caller.

## Run the examples

From the repository root, with Rust dependencies cached and Node 24 installed, run `sh contracts/v1/test-interop.sh`. No npm packages are needed. Rust checks all raw fixtures and exports the valid ones. An independent TypeScript test verifies the samples, checks message relationships and returns its output for a second Rust pass. These tests cover the shared examples. Schema generation and broader compatibility tests are planned for M1.4.
