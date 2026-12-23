# Terminal V1 implementation reference

**English** · [简体中文](protocol.zh-CN.md) · [Contract and checks](README.md)

One terminal connection serves one session and one PTY. [Core](../../crates/dn7-protocol/src/v1) validates complete messages and models state changes in memory. Applications authenticate peers, serialize events per session, run timers, perform I/O and persist decisions. A successful decode alone grants no access.

## Messages and correlation

[HTTP](../../crates/dn7-protocol/src/v1/http.rs) carries plain JSON bodies. The [terminal](../../crates/dn7-protocol/src/v1/terminal.rs) and authenticated [control](../../crates/dn7-protocol/src/v1/control.rs) WebSockets carry one UTF-8 JSON object per text message with integer `v = 1`, string `type` and object `payload`. Use the decoder for the sender on that link.

| Request direction | Request → reply on the same link | Correlation |
| --- | --- | --- |
| Client → Server | [Create](fixtures/valid/request/create.json) → [Issued](fixtures/valid/issued/issued.json) | HTTP authentication and `Idempotency-Key` stay on this link. |
| Client → Relay | [session.attach](fixtures/valid/client/attach.json) → [session.ready](fixtures/valid/relay/ready.json) | Echo the attach `request_id` and `session_id`. |
| Relay → Server | [grant.redeem](fixtures/valid/upstream/redeem.json) → [grant.accepted](fixtures/valid/downstream/accepted.json) | Use a fresh control `request_id` distinct from the attach ID. Match it and the session before proceeding. |
| Relay → Server | [session.progress](fixtures/valid/upstream/progress.json) → [session.progressed](fixtures/valid/downstream/progressed.json) | Match the request ID and the entire report, including `session_id`, `session_lease_id`, `state` and `seq`. |
| Relay → Server | [lease.renew](fixtures/valid/upstream/renew.json) → [lease.renewed](fixtures/valid/downstream/renewed.json) | Match the request ID, both session identifiers and `renew_seq`. The reply adds `lease_ttl_ms`. |

One-way events omit `request_id`. The client sends [terminal.resize](fixtures/valid/client/resize.json), [terminal.ack](fixtures/valid/client/ack.json) and [session.close](fixtures/valid/client/close.json) to the Relay. The Relay can send [session.closed](fixtures/valid/relay/closed.json) to the client. The Server sends [lease.revoked](fixtures/valid/downstream/revoked.json) to the Relay.

Close and revocation events carry a `reason` of `user`, `revoked`, `exit`, `timeout`, `disconnected` or `error`. Only `session.closed` can include an optional unsigned 32-bit `exit_code`.

An [error from the Relay](fixtures/valid/relay/error.json) or [Server](fixtures/valid/downstream/error.json) echoes the failed request's ID on that link. An [unsolicited error](fixtures/valid/relay/retryable.json) omits it. The Relay uses `PendingGrant` to keep the two exchanges separate.

## Wire validation

- Bound reassembly before decoding. Core permits **16 KiB** per complete JSON body or text message. Reject malformed UTF-8, unpaired surrogates, [duplicate decoded keys](fixtures/invalid/downstream/duplicate-escaped-key.json) at any depth, unknown fields and explicit `null`. Preserve raw keys and numeric tokens until checked.
- [IDs](../../crates/dn7-types/src/ids.rs) are lowercase hyphenated UUIDv4 strings with the RFC variant. `expires_at` uses UTC `YYYY-MM-DDTHH:MM:SS.sssZ` without leap seconds. A ticket is a nonempty opaque string of at most **4096 UTF-8 bytes** in compact JSON, including quotes and escapes.
- `config_version`, `seq`, `renew_seq` and `consumed_bytes` are decimal strings from `"0"` through [the u64 maximum](fixtures/valid/client/ack-max.json), with ASCII digits only and no leading zeros. Compare numerically without losing precision. Never wrap counters.
- JSON integer fields reject fractional and exponent spellings. Terminal dimensions are character cells, `cols` 1–1000 and `rows` 1–500. The create request and grant nest them under `terminal`. Ready and resize put both directly in `payload`.
- Use `wss://<host>[:port]/ws/v1/terminal` with an ASCII DNS name, dotted IPv4 or [bracketed IPv6](fixtures/valid/issued/ipv6.json). An explicit port requires ASCII digits in the range 1–65535. SSH uses a separate integer port and [bare IPv6](fixtures/valid/downstream/ipv6.json). Reject shorthand IPv4, ambiguous numeric DNS suffixes, user information and zone IDs.
- Check raw ASCII syntax before IDNA validation of both [WSS](fixtures/valid/issued/idna.json) and [SSH](fixtures/valid/downstream/idna.json) DNS names. [Rust](../../crates/dn7-protocol/src/v1/http.rs) uses `idna` and [TypeScript](interop.test.ts) uses the locked `tr46` package with bidirectional text and joiner checks enabled. The WSS endpoint must also parse as a URL. Preserve case on the wire. The schema checks label syntax only. Reject invalid A-labels such as [`xn--a`](fixtures/invalid/issued/idna.json) and [`XN--A`](fixtures/invalid/downstream/idna.json) during semantic validation.

## Server authority and recovery

[Issuance](../../crates/dn7-protocol/src/v1/exchange.rs) models one operation keyed by account, login context and `Idempotency-Key`. Keep the same key and request for transport retries. Different parameters conflict. A separate terminal needs a fresh key.

1. Authorize the saved device, identity and `terminal` purpose. Select the Relay and record the configuration. Keep the ticket in client memory and out of URLs, logs and persistent caches. The Server stores a digest and bindings.
2. On redemption, atomically verify the digest, expiry, unconsumed generation, session, authenticated Relay instance, current permissions, target and configuration. Pass the verified generation to `redeem` and create one lease. `grant.accepted` confirms redemption only. The Relay must wait for confirmation of `connecting` before contacting the target.
3. If the issuance reply was lost, look up `status` with the original request. It returns the session ID, state and generation without the secret. While still `issued`, reauthorize and call `replace_ticket` with the expected generation. Replace the digest atomically. Generation starts at one and increases on replacement.
4. If the redemption reply was lost, check the original state and cancel or wait for expiry. A missing reply cannot authorize a second PTY. On disconnect, discard pending input. Reconnecting creates a new session. Never replay keystrokes or commands.

### Server transitions

Apply [reports and local deadlines](../../crates/dn7-protocol/src/v1/session.rs) under the same lock as authorization changes. Verify the assigned Relay, session and lease before applying progress.

| Current state | Accepted forward transition | Cancellation | Applicable local timeout → result |
| --- | --- | --- | --- |
| `issued` | Redeem once → `attaching` | `failed` | Ticket → `failed` |
| `attaching` | Report `connecting` or `failed` | `failed` | Establishment or lease → `failed` |
| `connecting` | Report `ready` or `failed` | `failed` | Establishment or lease → `failed` |
| `ready` | Report `closing` or `failed` | `closing` | Lease → `failed` |
| `closing` | Report `closed` | No change | Cleanup or lease → `closed` |
| `closed`, `failed` | None | No change | No change |

- Reject skipped steps, regressions, progress to `issued` or `attaching`, lower `seq` and reuse of a sequence for another state. A valid repeat of the current report is harmless. Progress and renewal sequences are independent.
- Serialize the decision to acknowledge `connecting` with cancellation and expiry. Verify the live lease and commit `Issuance::report` before echoing the report. Never acknowledge `connecting` after cancellation or expiry, even on retry.
- Serialize cancellation against readiness. Cancellation before readiness sets `was_cancelled` and prevents a late success. If readiness wins, finish normal shutdown. Only `attaching`, `connecting` and `ready` are eligible for renewal.
- Recheck the current generation and deadline before `Issuance::timeout`. Irrelevant deadlines have no effect. Preserve the first terminal outcome and timeout reason. Claim `take_cleanup` once and persist the claim with the cleanup work, even if the Relay disappeared.

## Relay transitions and trust

| Relay phase | Action and next phase |
| --- | --- |
| `AwaitingAttach` | Accept only an initial attach. Pass decoded client control messages through `on_client` once. Attach moves to `AwaitingGrant`. |
| `AwaitingGrant` | Redeem the ticket, match the reply with `PendingGrant::accept` and start the lease. Call `accepted(&grant, fresh_request_id)` → `AwaitingConnectingAck`. |
| `AwaitingConnectingAck` | Send the returned [`session.progress`](fixtures/valid/upstream/progress-connecting.json) (`connecting`, `seq = "1"`) on the authenticated control link. No target I/O. Call `confirm_connecting(reply, lease, now)` with the [`session.progressed` reply](fixtures/valid/downstream/progressed-connecting.json) → `Connecting` only on an exact echo and a live, matching lease. |
| `Connecting` | Check the target and SSH host key, then authenticate. Immediately before requesting the PTY, call `begin_pty(lease, now)` to recheck the grant's session ID, lease ID and current deadline → `OpeningPty`. |
| `OpeningPty` | Request one PTY with the grant's dimensions. On success call `pty_ready` → `AwaitingReady`. |
| `AwaitingReady` | Report `ready`, match the Server confirmation and check the lease. Send `session.ready` with the PTY dimensions. Once the send succeeds, call `ready_sent` → `Forwarding`. |
| `Forwarding` | Allow binary traffic, resize and cumulative acknowledgments. The client checks the echoed session and dimensions against its request before enabling input. |
| `CleanupPending` | Stop forwarding and discard queued bytes. The first successful `take_cleanup` moves to `CleanupTaken`. Late callbacks cannot resume forwarding. |

The existing progress exchange carries the confirmation. Match `request_id`, `session_id`, `session_lease_id`, `state` and `seq` exactly. Denial, mismatch or an invalid lease ends setup.

The Server may cancel while an acknowledgment is in transit. The Relay learns of remote revocation only when notified. Serialize each check with the start of its I/O and keep processing control events and lease timers throughout setup.

A repeated attach stops the connection. So does a resize, ACK or binary input before forwarding. Close is allowed after attach, including during setup. On close, cancellation, revocation, expiry, setup error, timeout or disconnect, call `stop` immediately, abort outstanding work and release resources once, even at zero credit. Ignore late replies.

For normal shutdown report [closing](fixtures/valid/upstream/progress-closing.json) then [closed](fixtures/valid/upstream/progress-closed.json). The setup failure example follows `connecting` with a [`failed` report](fixtures/valid/upstream/progress-failed.json) and [matching acknowledgment](fixtures/valid/downstream/progressed-failed.json) at `seq = "2"`. Client notification is best effort.

Only `public_ssh` is supported. Applications check the assigned Relay URL and resolved destinations against policy. An `unknown` host key allows observation only. For `pinned`, verify the algorithm and fingerprint before requesting credentials. Stop on a changed key. The grant carries an identity reference. Applications handle SSH, credentials and the shared quota referenced by `budget_ref`.

## Lease and clocks

[RelayLease](../../crates/dn7-protocol/src/v1/lease.rs) uses one local monotonic clock. Check authorization before forwarding, including during renewal. The Server uses its own clock and rechecks permission, assignment, configuration and revocation.

- Set each deadline to the local send time of the redeem or renew request plus `lease_ttl_ms` (positive u32). Processing at the deadline is too late. A renewal must arrive before **both** old and proposed deadlines.
- `begin_renewal` starts `renew_seq` at one and increments it per request. Use a fresh ID. A new request supersedes the pending one without extending authorization. Accept the latest matching reply once. On timeout or denial, discard the pending request. The Server should return only remaining validity for a duplicate sequence.
- A matching revocation immediately disables the lease. Stop the Relay session too. Expiry, clock regression and deadline overflow also disable the lease permanently. Never restore a lease after restart.
- **Suggested application timers** are 5 s for the first attach, 30 s for an unused ticket, and renewal every 20 s for a 60 s grant. Use the actual expiry and TTL on the wire. Applications also bound setup, cleanup and stalled output. Core schedules no timers.

In the [sample exchange](../../crates/dn7-protocol/tests/exchange.rs), the Relay sends a renewal at 20 s and processes the reply at 21 s. The returned 60 s TTL expires at 80 s, including the second spent in transit.

## Terminal bytes and backpressure

[Flow accounting](../../crates/dn7-protocol/src/v1/flow.rs) is per connection. Each binary WebSocket message carries at most **32 KiB** of raw PTY bytes without another length prefix. Preserve control bytes such as `0x03`, ANSI sequences and UTF-8 split across messages.

- **Client → Relay.** Accept a whole input message with `receive_input`. Release space with `input_written` after successful PTY writes, including partial writes. Exceeding **64 KiB** pending terminates the session.
- **Relay → client.** During setup, use `buffer_output` for up to **256 KiB** only in `OpeningPty` or `AwaitingReady`. Drain these bytes first after readiness. Reserve each message with `send_output`, commit successful writes in order with `commit_output`, and stop on failure.
- **Credit.** Pending writes plus committed bytes awaiting acknowledgment must fit `output_window_bytes = 262144`. Commit frees no credit. Require `previous consumed ≤ consumed_bytes ≤ committed` before subtraction. Invalid ACKs terminate. Duplicates add no credit and reset no timer.
- **Consumption.** Count raw bytes after the client processes them. A suggested cadence is every 64 KiB or 100 ms with progress, whichever comes first. At zero credit pause PTY reads and continue control processing. Apply `slow_timeout` on a verified stall, including a blocked write.

## Errors and compatibility

[Error payloads](../../crates/dn7-protocol/src/error.rs) contain only `code`, `fatal` and `retryable`. A true `fatal` ends the connection. A true `retryable` permits a new eligible operation. For unknown codes on the [terminal](fixtures/receive-only/relay/unknown-error.json) or [control](fixtures/receive-only/downstream/unknown-error.json) link, discard the text, show a generic failure, preserve `fatal` and force `retryable = false`. This fallback is receive-only.

The wire major is independent of the Rust crate version. Reject mismatched path and message versions, wrong directions, unknown commands, purposes and fields. Current V1 defines no general extension field. Send extensions only after explicit peer support. Changes to units, meaning or mandatory behavior require a new major. Never weaken authentication during upgrades.

Use the [raw negative examples](fixtures/invalid) alongside structural schema checks. Verify byte limits, token spelling, direction, correlations and state separately. Compare decoded JSON by field value and binary data byte for byte.
