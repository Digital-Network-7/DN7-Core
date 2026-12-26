# Relay metering V1

**English** · [简体中文](README.zh-CN.md)

The [Rust types](../../../crates/dn7-protocol/src/metering/v1) and [shared fixtures](fixtures) describe a separate control connection at `/relay/v1/metering`. The two peers are Server and an authenticated Relay instance. A browser cannot create allocations or write usage. All inputs are examples for an isolated lab. Payment, provider billing, plan sizes and public deployment remain outside this contract.

## Framing and identity

Use a dedicated, authenticated TLS WebSocket with pinned roles. Accept only UTF-8 text up to 16,384 bytes per message and per frame. Reject duplicate or unknown fields, positional arrays, explicit nulls, malformed text, numeric coercion and every type from another protocol. Parse the original bytes with the correct direction. Never log frames or opaque account references. Authentication and current authorization are separate from decoding.

Every envelope has `v` equal to the integer 1, `type`, an object `payload` and exactly one canonical UUIDv4 `request_id` for RPCs. Only `meter.stop` omits it. Match the entire reply with `Message::is_reply_to`. The matching request must still be in flight. A connection loss, unmatched reply or ambiguous write cannot grant more credit.

| Relay → Server | Server → Relay | Required checks |
| --- | --- | --- |
| [meter.open](fixtures/valid/up.open.json) | meter.ready | Verify both provisioned IDs against the authenticated instance. Generate a fresh control ID per connection. |
| [meter.acquire](fixtures/valid/up.acquire.json) | [meter.granted](fixtures/valid/down.granted.json) | Resolve the authenticated control, existing business task, account and budget reference together. Bind the task once. |
| meter.renew | [meter.renewed](fixtures/valid/down.renewed.json) | Keep the full scope, reference, plan revision, priority, rates, burst and credit unchanged. |
| [meter.report](fixtures/valid/up.report.json) | meter.recorded | Commit cumulative evidence and the confirmed delta together. Echo only an exact committed report. |
| [meter.return](fixtures/valid/up.return.json) | meter.returned | Reconcile every attached task and the allocation as one transaction. Echo the exact return. |
| — | [meter.stop](fixtures/valid/down.stop.json) | Stop that scope immediately, including queued and blocked operations. |

After registration, `meter.denied` identifies that generation and contains only a bounded code. Deny unknown owners and unbound tasks. Keep the terminal session and the file transfer permissions independent. A file listing consumes no content grant. The metering link authorizes no SSH connection by itself. Stop on loss of either required authority. Never resume an old allocation after restart.

## Leases and allocation

All identifiers are canonical lowercase UUIDv4 strings. The scope combines allocation, Relay, instance, control and period. Period is the positive Unix second at 00:00 UTC on the first of a calendar month. Period, plan revision, sequence and byte counts are canonical unsigned decimal strings through 2⁶⁴−1. Time fields use UTC and exactly three fractional digits. The budget reference is 1–128 printable non-space ASCII bytes.

`ttl_ms` is a positive integer up to 60,000 and equals the entire issuance-to-expiry interval. The exclusive expiry can reach the next month boundary but cannot cross it. Use `Allocation::remaining` at receipt with the round trip measured from before sending. Enforce the earlier of the absolute deadline and the request start plus TTL. An untrustworthy clock, expired prior lease, stale control or revoked task cannot be repaired by a late response. Only explicit successful renewal can extend the live deadline. Reusing a grant for another task never restores balance.

Aggregate both directions and concurrent tasks in a single share. The positive integer bit rate and byte burst obey `burst_bytes × 32 ≤ bps`. After the high-speed bytes are used, the optional overage rate and burst apply within the outer rate. Absence forbids excess content. Server must reserve total credit, rate and burst across instances and retain cooldown for the burst window. A role cannot infer more capacity from a paid tier.

The `priority` field keeps three values. Ultra has Priority (first, `1`), Pro has Priority (second, `2`) and Free has Standard (third, `3`). Clients show only “Priority” or “Standard”.

## Settlement

Record logical application bytes only. Upload means the destination accepted content, download means the client transport accepted content. Count the high-speed subset once. Control messages, packet overhead and retransmissions do not estimate provider usage. Limit file reports to their own direction. Freeze unknown writes separately. A failed or incomplete transfer may still have confirmed bytes.

Start at sequence 1. `Report::change_from` compares each cumulative report with the same task's committed state. Later cumulative reports can span missing intermediate samples. Ignore exact repeats. Never acknowledge a conflicting or unverifiable older snapshot as current. Direction totals, high-speed use and ordinary-speed use must all be monotonic. Validate all sums before committing. After the final snapshot, allow only strict narrowing of unknown ranges, with no new writes or regression. The last representable sequence requires a resolved final report.

For a return, require a distinct final record per attached task, no in-flight or unknown bytes, the exact task count and summed counters, and `high + unused_high` equal to the original grant. Disconnects, timeouts and partial evidence never imply unused credit. Preserve unresolved holds for later reconciliation. A receipt records logical evidence only.

## Verification

Run `sh contracts/metering/v1/test-interop.sh` from Core with locked Rust dependencies and Node 24. The independent TypeScript reader checks original payloads, rejection cases and Rust output, then sends its own serialization back to Rust. The state tests cover duplicate, reordered and conflicting reports, correction bounds, time limits, sequence exhaustion and immutable renewal fields.
