# Relay admission V1

**English** · [简体中文](README.zh-CN.md) · [Codec](../../../crates/dn7-protocol/src/admission/v1.rs)

A Relay can drain local work or spend its last forwarding permit while the control connection remains available to settle existing tasks. Admission is separate for each authenticated terminal or file control connection.

## Negotiation

1. After connecting to its configured TLS peer, a participating Relay includes exactly one `x-dn7-admission: 1` header in the WebSocket upgrade for `/relay/v1/control` or `/relay/v1/transfers`.
2. Server verifies the role, certificate, endpoint and normal upgrade first. Echo the same header exactly once in the 101 response to opt in. Reject duplicates, unrecognized values, use on another listener or an unsolicited response.
3. If the request or echo is absent, both sides use the existing V1 exchange without status frames. With a legacy peer the Server cannot observe local drain or remaining permits through this extension. Local limits remain in force.

## Status and authorization

The first WebSocket message after negotiation must be one of these two literal UTF-8 text frames from Relay. No trailing newline or extra fields are allowed. An invalid or missing initial message cannot replace an active generation. Server never echoes status frames.

```json
{"type":"admission.v1","state":"ready"}
```

```json
{"type":"admission.v1","state":"stopped"}
```

- While admitting, refresh every 5 seconds. At 15 seconds since the last ready status, measured by Server's monotonic clock, withhold new work until a fresh status arrives. Neither ordinary traffic nor Ping or Pong refreshes admission.
- On drain or exhaustion, send stopped promptly. Once stopped, the same connection can never reopen admission, including on a later ready message. Recompute status from local state on every reconnect. A new generation cannot inherit or update the old state.
- Withhold capabilities, new grants, terminal replacements and new redemptions. Preserve the usual conflict and reconciliation rules. Already redeemed tasks remain subject to their original grants, revocation, expiry, budgets, metering and shutdown deadlines. A status never renews a lease or supplies authority. Existing V1 decoders still validate every other business message.

A status describes the last received observation. A ticket issued while a stop is in flight does not guarantee admission at Relay. Changing nodes still requires an independently authorized new assignment.
