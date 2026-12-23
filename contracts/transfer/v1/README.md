# DN7 file transfers V1

**English** · [简体中文](README.zh-CN.md) · [Core](../../../README.md)

A file operation has one ID, one short-lived ticket, one independently authorized SSH connection and one lease. Closing a terminal leaves authorized file work running. Removing device access, replacing the identity, signing out or retiring the assigned instance stops every affected operation. The [Rust API](../../../crates/dn7-protocol/src/transfer/v1/mod.rs) describes a contract. Each application must enforce its own durable authorization and transport checks.

## Endpoints

| Endpoint | Caller and behavior |
| --- | --- |
| `POST /api/v1/transfers` | An authenticated client sends [Create](fixtures/valid/create.json) to Server with CSRF protection and a fresh UUIDv4 Idempotency-Key. Server validates ownership and stores the exact request before returning [Issued](fixtures/valid/issued.json). A repeated key never starts a second task. |
| `POST /api/v1/transfers/status` | If the create response was lost, use the same login, Idempotency-Key and canonical Create body. Return Status without reissuing a ticket. A different body is a conflict. |
| `GET /api/v1/transfers/{id}` | The owner reads [Status](fixtures/valid/status.json) without credentials. Check status after a lost response. |
| `DELETE /api/v1/transfers/{id}` | Request cancellation through Server. Return current status including a possible outstanding commit. |
| `GET /transfer/v1/list/{id}` | Relay returns one complete [Listing](fixtures/valid/listing.json) or an explicit error. No pagination by silent truncation. |
| `GET /transfer/v1/download/{id}` | Relay streams the authorized regular file with the verified length. A short body is incomplete. |
| `PUT /transfer/v1/upload/{id}` | Relay verifies the exact length before opening the body. Stream a single new file with no replacement. |
| `/relay/v1/transfers` | An authenticated Relay opens a dedicated mutual TLS WebSocket to Server. Use a separate client certificate and private key for this role. The exact instance, control generation and direction must match the assigned task. |

Server and Relay endpoints have distinct authorities. Use HTTPS, exact Origins, no redirects, no credentials in URLs, no cookies at Relay, no body caching and no automatic replay. Call `Issued::check_destination` against the independently configured HTTPS origin, requested operation and current time **before** dialing. Use a single Authorization header with a bearer value prefixed by `dn7f1_` followed by 32 random bytes encoded as unpadded base64url. Consume it atomically, only for this operation on the authorized instance. The endpoint, header and expiry each need validation. A syntactically valid token grants no permission by itself.

The Relay origin must already be canonical. Use lower-case ASCII DNS labels that pass strict IDNA checks, a full dotted IPv4 address or a bracketed IPv6 address in compressed lower-case form. An explicit port must be 1–65535 with no leading zeros. Omit the default HTTPS port 443. A trailing DNS dot, empty label, user info, alternate numeric spelling or IPv4-mapped IPv6 address is invalid. Only the mapped range `::ffff:0:0/96` is excluded by the mapping rule. The [longer IPv6 example](fixtures/valid/issued.origin-ipv6-long.json) is valid.

## Transport rules

- Decode the original UTF-8 bytes. Bound JSON during reassembly to 16 KiB for control and HTTP messages, or 256 KiB and 1,024 entries for a listing. File chunks are at most 64 KiB each. Use smaller writes when SSH or rate limits require them. Exclude listing metadata and transport headers from file content counters.
- IDs are lowercase UUIDv4. Sizes, versions and sequences are unsigned 64-bit integers in canonical decimal strings. The first report has sequence one. Lease durations are positive integer milliseconds, measured from the local monotonic send time. Renew only a live lease on the same connection, before both its deadline and any independent budget limit.
- Renewals have a separate `renewal_sequence` starting at one. Only the next sequence advances the authority. Replaying the current request with the identical ID returns the remaining whole milliseconds without extending expiry. Reject gaps, stale requests and unrelated responses. On a lost connection revoke the entire generation. [Lease clocks](../../../crates/dn7-protocol/src/transfer/v1/lease.rs) take independent monotonic times and do not exchange wall-clock deadlines.
- Paths contain exact UTF-8 components joined by a single slash. A root listing uses the empty string. Limits are 1,024 bytes total, 32 components and 255 bytes per component. Reject dot components, absolute paths, backslashes, controls, private `.dn7-upload-` names and unsafe directional controls. No URL decoding or lossy filename conversion. A percent sign is literal. Never follow links. Enforce isolation on the target using an independently restricted account and filesystem root.
- The [grant](fixtures/valid/down.granted.json) references a pre-approved root, device and identity versions and an account budget. The deployment must bind those references to a verified destination, SSH fingerprint and credential before allowing access. The maximum is the exact upload size, including zero, a download ceiling, or zero for listing.
- Redact filenames, Authorization fields, bodies and raw transport errors from logs. Never send the browser session or an interactive ticket to the file endpoint.

## Static file enrollment

For a provisioned local role, use [Binding](../../../crates/dn7-protocol/src/transfer/enrollment.rs) to derive a configuration reference. This profile uses the existing opaque `root_ref` field. Other Transfer V1 issuers must enforce their own enrollment policies. The [cross-language reference vector](../../../crates/dn7-protocol/tests/transfer_enrollment.rs) includes a Unicode root and verifies drift in each approved field.

1. The trusted provisioner uses `reference(root, public_key)`. It delivers the same value to Server and Relay. The key input is the exact SSH public key line without a trailing newline. Preserve all UTF-8 bytes.
2. Server calls `verify_authority` using its independently loaded endpoint, device and identity versions, SSH target and fingerprint, budget, allowed operations and maximum bytes. Relay independently derives the full reference from its own settings, absolute directory and public key. Both roles reject any mismatch on startup. Relay checks each live grant against its own enrollment as well.
3. Both digests are SHA-256 over compact JSON arrays serialized to UTF-8 without ASCII escaping or normalization, encoded using unpadded base64url. The fixed field order is defined in [the implementation](../../../crates/dn7-protocol/src/transfer/enrollment.rs). Lists of operations are sets, encoded as a mask with list 1, download 2 and upload 4. Reject duplicates. The token is `f1.<local digest>.<combined digest>`.
4. This checksum detects configuration drift. It is public, may reveal guesses about local values, and provides no defense against a party able to replace both approvals. Keep enrollment files private. Require trusted provisioning, transport authentication, owner and lease checks, target confinement and fresh approval after a change.

## Recovery and evidence

A [redemption](fixtures/valid/up.redeem.json) produces a grant or a denial. The Relay sends a zero-byte streaming report and awaits its exact acknowledgment before opening a file. Match the correlation, transfer, lease, generation and deadline. Each subsequent report advances by one sequence number, with cumulative bytes that never decrease. Only an identical last report may repeat. Persist the transition before acknowledging. [Machine](../../../crates/dn7-protocol/src/transfer/v1/state.rs) applies the following publication rules.

1. Create an exclusive temporary entry in the destination directory. Verify all writes, actual length and successful close. A temporary entry is never the requested destination.
2. Persist [committing](fixtures/valid/up.report.json) with the complete size. Wait for the exact recorded acknowledgment and recheck the lease, cancellation and budget. Publish only with a verified no-replace primitive. Never retry a publication automatically.
3. Report success only on authoritative confirmation, or failure on a definitive refusal. A lost response, process restart or cancellation after commit intent leaves the result **uncertain**. Preserve the task ID and possible cleanup requirement. A status lookup cannot authorize a fresh SSH login or deletion.
4. Cancellation before commit stops the stream. Clean only an owned temporary entry under valid authorization. An outcome recorded as uncertain stays stopped pending separate authoritative evidence. Recovery from a saved snapshot never starts a new stream.

## Verification

Use Node 24 and cache the locked Rust dependencies. Install the [existing test dependencies](../../v1/package.json) once from the repository root. The transfer reader shares the pinned `tr46` package for strict IDNA validation. The second command runs offline.

```sh
npm --prefix contracts/v1 ci --ignore-scripts --no-fund --no-audit
sh contracts/transfer/v1/test-interop.sh
```

Both readers validate [accepted](fixtures/valid) and [rejected](fixtures/invalid) bytes. They also consume each other's encodings, including reversed property order, exact integer strings and non-ASCII names. [State regressions](../../../crates/dn7-protocol/tests/transfer_state.rs) cover cancellation, conflicting updates, lost acknowledgments, restart and task isolation.
