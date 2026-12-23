# DN7 Agent control V1

**English** · [简体中文](README.zh-CN.md) · [Core workspace](../../../README.md)

The [Rust API](../../../crates/dn7-protocol/src/agent/v1/mod.rs) covers device enrollment, authenticated registration, low-frequency observations and revocation. Agent and [terminal V1](../../v1/protocol.md) are versioned independently. Registration never grants a Relay assignment, standby permit, tunnel or SSH login. Those require separate protocols.

## Read and send

Select one of six directions from the authenticated endpoint. Call `decode` on the original bytes and `encode` before sending. Check `Message::is_reply_to` on the **same connection**, remove the pending request once and enforce the local deadline. Never use wire IDs as authentication.

```rust
use dn7_protocol::agent::v1::{Body, Direction, decode, encode};

let request = decode(Direction::ControlRequest, incoming)?;
if let Body::Heartbeat(ping) = &request.body {
    let receipt = presence.accept(ping, monotonic_now)?;
    let response = dn7_protocol::agent::v1::Message {
        request_id: request.request_id,
        body: Body::Received(receipt),
    };
    let bytes = encode(Direction::ControlReply, &response)?;
    // Send only after accepting this observation on the current channel.
}
```

Use a UTF-8 JSON object up to 16 KiB, including during reassembly. Every envelope contains integer `v: 1`, `type` and `payload`. Echo the UUIDv4 `request_id` except on the two one-way events. Use lowercase hyphenated UUIDv4, canonical UTC timestamps with milliseconds and decimal strings for u64 values. Omit unavailable optional fields. Duplicate keys, explicit nulls, extra fields, arrays and fractional or exponential number tokens are invalid.

| Channel | Request → reply | Unsolicited event |
| --- | --- | --- |
| Enrollment | [pairing.start](fixtures/valid/enrollment-request.start.json) → [pairing.pending](fixtures/valid/enrollment-reply.pending.json) | [pairing.bound](fixtures/valid/enrollment-reply.bound.json) |
| Authenticated owner | [pairing.preview](fixtures/valid/owner-request.preview.json) → [pairing.previewed](fixtures/valid/owner-reply.previewed.json), [pairing.confirm](fixtures/valid/owner-request.confirm.json) → [pairing.confirmed](fixtures/valid/owner-reply.confirmed.json), [agent.revoke](fixtures/valid/owner-request.revoke.json) → [agent.revoke_confirmed](fixtures/valid/owner-reply.revoked.json) | None |
| Authenticated device | [agent.register](fixtures/valid/control-request.register.json) → [agent.registered](fixtures/valid/control-reply.registered.json), [agent.heartbeat](fixtures/valid/control-request.metrics.json) → [agent.received](fixtures/valid/control-reply.received.json) | [agent.revoked](fixtures/valid/control-reply.revoked.json) |

Correlate failures on the originating channel with `pairing.error`, `owner.error` or `agent.error`. Codes are `invalid`, `denied`, `conflict` and `busy`. Only `busy` allows a positive `retry_after_ms`. Back off with jitter and respect that minimum. Do not log payloads, codes used for pairing, challenges or credentials.

## Server responsibilities

1. **Enrollment.** Authenticate Server and bind the pending entry to a single live installation connection. Rate-limit short-lived, eight-digit code lookups. Show the full pairing ID and plain-text device name (1–80 characters) on the device and in the browser. Require the owner to compare both and explicitly approve any [replacement](fixtures/valid/owner-reply.replacement.json). Generate a fresh one-use preview ID bound to this exact enrollment, account, private login generation and replacement. The preview cannot outlive enrollment.
2. **Commit.** Use [Approval](../../../crates/dn7-protocol/src/agent/v1/state.rs) inside the authorization transaction. Recheck session, CSRF, ownership, current enrollment, expiry and any prior binding. Require `confirm: true`. Atomically consume the pending entry and challenge, invalidate sibling challenges, write the new binding and revoke any replaced installation. Preserve the logical device ID on replacement. Provision the independent revocable installation credential separately on an authenticated path. No wire message carries an account password or SSH key.
3. **Presence.** Each boot authenticates to Server first with a fresh boot ID and a three-part numeric software version. Issue a fresh control ID, retire old links and start `Presence` with the trusted binding. Only a strictly increasing positive heartbeat sequence on this exact connection extends presence. Use monotonic receive time and expire after three missed periods (initially 30 seconds each). Disconnect, replacement or revocation ends presence immediately. Restart with unknown status.
4. **Measurements.** Omit metrics when unavailable or disabled. Rates use bits per second, CPU uses basis points, memory and root storage use bytes. Omit invalidated rates after interface changes. Host counters never determine subscription usage. A heartbeat never renews another grant.
5. **Revocation.** Resolve the owner from the authenticated session, invalidate the exact device binding and stop admission in one transaction. Signal all affected connections. A delayed event must match binding, boot and control ID. Never resume a historical route on the next boot.

## Verification

With cached Rust dependencies and Node 24, run from the workspace root. The [script](test-interop.sh) tests the valid and invalid fixtures in both implementations and exchanges serialized Rust → TypeScript → Rust messages.

```sh
sh contracts/agent/v1/test-interop.sh
```
