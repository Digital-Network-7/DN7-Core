# SSH host key review V1

**English** · [简体中文](README.zh-CN.md) · [Rust types](../../../crates/dn7-protocol/src/host_keys/v1/mod.rs) · [Examples](fixtures/valid)

A device owner can review a public SSH host key fingerprint supplied by an operator. The source is always `operator`. This version does not assert that a Relay has observed that key. The owner must check the full key fingerprint through an independent trusted channel. The Relay must still verify the actual host key before requesting credentials. A review provides no new address, filesystem permission, session, ticket or authentication material.

## Browser requests

Use the account service's same-origin authenticated session. Write requests also require CSRF protection. Use the saved device's canonical UUIDv4 in `/api/v1/host-keys/{device_id}`. Never put fingerprints, credentials or tickets in URLs. Both methods return an uncached [review](fixtures/valid/review.pending.json) with a quoted decimal version in the ETag.

| Method | Contract |
| --- | --- |
| GET | Read the current owner-scoped enrollment. Return 404 when there is no current owner review, including another account's device. Absence confers no permission. |
| PUT | Send one [decision](fixtures/valid/decision.confirm.json) as JSON. Send exactly one strong `If-Match` with the displayed review version, such as `"1"`. Both the entire target and the version must match. Success returns 200 and increments the version once. |

Missing preconditions return 428. Malformed requests return 400, a stale version or target returns 412, and an invalid transition returns 409. A response lost in transit requires a new GET. Never automatically repeat the write or connect on the user's behalf. A browser always checks the device, identity and both revisions against its current selection. A successful approval requires a fresh, separately authorized connection attempt.

## Strict JSON

A body is a UTF-8 object up to 4096 bytes. Reject duplicate and unknown members at every level, arrays in object positions, byte order marks and non-integral number spellings. All revisions are plain decimal JSON integers from 1 through 9007199254740991. The review revision is separate from either asset revision. Never reuse a revision after exhaustion.

- A decision contains only `action` (`confirm` or `revoke`) and `target`. A review contains exactly `version`, `source`, `state`, `target` and `previous`.
- A target binds `device_id`, `device_version`, `identity_id`, `identity_version`, `host`, `port`, `algorithm` and `fingerprint`. Both IDs use lowercase hyphenated UUIDv4. Hosts are canonical IP literals without brackets or scopes, or lowercase ASCII DNS labels. Mapped IPv6 uses dotted IPv4 after `::ffff:`. Reject legacy numeric IPv4 spellings and domains ending in numeric or hexadecimal address labels. The port is an integer from 1 to 65535.
- The only algorithm in this version is `ssh-ed25519`. Require the exact `SHA256:` prefix and the standard unpadded Base64 representation of 32 bytes, with zero unused bits.
- `previous` is mandatory. It contains the last accepted distinct target for the same device only in [changed](fixtures/valid/review.changed.json). All other states require JSON null.

## Lifecycle

An explicit owner policy starts in `pending`. Only `trusted` and an exact current binding permit the other authorization checks to proceed. Confirmation is valid from `pending`, `changed` and `revoked`. Revocation is valid only from `trusted`. Persist withdrawal and invalidate outstanding tickets and relevant terminal and file permissions in one transaction. Send revocations after commit. Preserve uncertain outcomes of file operations already in progress.

Reconcile the operator profile under the same ownership boundary. An unchanged profile survives restart. A new profile invalidates the old decision and advances the revision. Keep the last accepted target across successive unconfirmed changes. If the old target returns, request a new decision in `pending`. Removing the policy flag alone must never undo an existing review or withdrawal. The service must apply its own destination policy and deny unavailable or stale bindings.

Run `sh contracts/host-keys/v1/test-interop.sh` with cached Cargo dependencies and Node.js 24. The [independent reader](interop.test.ts) checks the same 11 accepted and 83 rejected fixtures and exchanges original wire bytes with Rust. The terminal, file, Agent, route and metering formats remain unchanged.
