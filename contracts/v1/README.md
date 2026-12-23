# DN7 terminal protocol V1

**English** · [简体中文](README.zh-CN.md)

M1.4 working contract · [Implementation reference](protocol.md) · [JSON Schema 2020-12](schema.json) · [Raw examples](fixtures) · [Rust API](../../crates/dn7-protocol/src/v1)

Examples use fictitious addresses and tickets. Tests run without a live SSH connection.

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
3. Match `grant.accepted` to the redemption and session, then start the lease. Send the [connecting report](fixtures/valid/upstream/progress-connecting.json) returned by `accepted(&grant, fresh_request_id)`. Before any target I/O, `confirm_connecting` must verify the [Server acknowledgment](fixtures/valid/downstream/progressed-connecting.json) and the live lease.
4. Use the Server's `public_ssh` target. An unknown host key permits observation only. Verify a pinned key before requesting credentials and stop on a changed key. After authentication, call `begin_pty` to recheck the lease immediately before requesting one PTY with the granted dimensions.
5. On success call `pty_ready`, report `ready` and match the Server acknowledgment. Check the lease, send `session.ready` with the client's attach ID, then call `ready_sent` and drain welcome output in order.
6. Check the lease before forwarding. On cancellation, revocation, error, timeout or disconnect, stop setup or forwarding and claim cleanup once. Never replay terminal input. A new connection uses a new session.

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

Relay URLs use ASCII DNS names or IP literals, with brackets around IPv6. An explicit port must consist of ASCII digits and represent 1–65535. SSH targets carry a separate port and use unbracketed IPv6. Reject shorthand IPv4 and ambiguous numeric DNS suffixes. For both WSS and SSH, validate ASCII DNS names with IDNA after checking the raw spelling. Rust uses `idna` and TypeScript uses the locked `tr46` package with bidirectional text and joiner checks enabled. The WSS endpoint must also parse as a URL. Invalid `xn--` labels can pass the schema.

The application also owns DNS and egress checks, host key verification, credential delivery, SSH, sockets, the byte queues, durable storage and quota enforcement. `budget_ref` is an opaque reference. The Core codec cannot establish trust in a URL, a key or a caller.

## Using the schema

WebApp and MiniApp can consume [schema.json](schema.json) directly. Select the definition for the expected sender, such as `#/$defs/client` or `#/$defs/downstream`. The six names match the fixture directories above. The root accepts all six directions. An error may appear on either response link.

1. Limit incoming bytes and check the raw JSON. Duplicate keys, numeric spellings and invalid Unicode must be rejected before a parser can lose that information.
2. Validate the parsed value against its direction. The [schema tests](schema.test.ts) explicitly identify raw examples that look valid after parsing.
3. Enforce the [semantic and state rules](protocol.md), including exact address and calendar validation, encoded ticket size, authorization, message ordering and byte credit. [Binary data](vectors/pty-chunks.json) bypasses JSON.

## Acceptance checks

Run from the repository root with Rust and Node 24. After the one-time dependency installs, the checks run offline. Both forms of `test-interop.sh` use the locked IDNA validator. Add `--schema` to run the schema checks as well.

```sh
cargo fetch --locked
npm --prefix contracts/v1 ci --ignore-scripts --no-fund --no-audit
cargo test --workspace --all-features --frozen
sh contracts/v1/test-interop.sh --schema
```

| P0 | Coverage |
| --- | --- |
| 01 · PTY dimensions | [HTTP request → grant → PTY → ready](../../crates/dn7-protocol/tests/exchange.rs) at 137×43 and 91×27, missing and substituted dimensions |
| 02 · Lost replies | [Replay old HTTP and grant responses](../../crates/dn7-protocol/tests/recovery.rs), reject a different device on the same key, at most one grant and one PTY |
| 03 · Shutdown races | [Both orders of cancellation and readiness](../../crates/dn7-protocol/tests/session.rs), one cleanup, [revocation at full capacity and invalid ACKs](../../crates/dn7-protocol/tests/flow.rs) |
| 04 · Interoperability | [Rust](../../crates/dn7-protocol/tests/interop.rs) → [TypeScript](interop.test.ts) → Rust for raw JSON and PTY bytes. Ajv checks both serialized outputs against the schema. Every progress state has a report and reply, including the [`failed` report](fixtures/valid/upstream/progress-failed.json) and [its acknowledgment](fixtures/valid/downstream/progressed-failed.json). |

After a wire type changes, run `cargo run --frozen -q -p dn7-protocol --features schema --example export_schema > contracts/v1/schema.json`. Review the diff and update examples and both languages together. CI compares the published file with the [Rust generator](../../crates/dn7-protocol/src/v1/schema.rs). An incompatible change requires a new protocol major.
