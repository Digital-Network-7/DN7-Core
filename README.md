<p align="center">
  <a href="https://github.com/Digital-Network-7"><img src="https://raw.githubusercontent.com/Digital-Network-7/.github/main/profile/assets/DN7.svg" alt="DN7" width="72" height="72"></a>
</p>
<h1 align="center">DN7 Core</h1>
<p align="center">
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

DN7 Core gives DN7 Server, Relay and Agent a shared set of Rust types for validated input and protocol errors. Applications link these libraries directly. No separate deployment is required.

**M1.4** adds a [V1 implementation reference](contracts/v1/protocol.md), a [generated JSON Schema](contracts/v1/schema.json) and compatibility tests for the terminal and control links. All crates are unpublished. Tests simulate the Server and Relay in memory. The Relay and Server repositories own live transport integration.

[Agent control V1](contracts/agent/v1/README.md) defines pairing, authenticated registration, device observations and revocation independently of terminal V1.

[Agent standby routes V1](contracts/route/v1/README.md) defines opt-in Server allocation and two independently renewed control links. A ready standby carries no application data. Run `sh contracts/route/v1/test-interop.sh` for the shared wire and lease tests.

[File transfers V1](contracts/transfer/v1/README.md) defines independent upload, download and directory operations, dedicated tickets and the commit recovery state machine. Run `sh contracts/transfer/v1/test-interop.sh` to verify original Rust and TypeScript wire bytes.

Use the [TypeScript resource check](contracts/limits/transfer-v1.ts) before the V1 listing schema. Each entry from opening through closing brace is limited to **16 KiB of original UTF-8**, including escapes and internal whitespace. The complete body allows 256 KiB and 1,024 entries. The frozen fixture reader alone checks the aggregate bounds only. Run `sh contracts/limits/test-transfer.sh` for the additional Rust and TypeScript checks.

[Metering V1](contracts/metering/v1/README.md) defines personal allocation leases, replay-safe task evidence and exact returns for the private Relay control channel. Run `sh contracts/metering/v1/test-interop.sh` for independent Rust and TypeScript checks.

[SSH host key review V1](contracts/host-keys/v1/README.md) defines owner decisions, enrollment changes and revocation for preconfigured fingerprints. Run `sh contracts/host-keys/v1/test-interop.sh` to check the independent browser and Rust readers.

[Relay placement V1](contracts/placement/v1/README.md) adds a correlated, device-scoped schedule read on the registered Agent connection. Run `sh contracts/placement/v1/test-interop.sh` to verify it.

## Relay admission

[Admission V1](contracts/admission/v1) lets terminal and file control connections independently stop new work while existing tasks finish under their original limits. Both peers must negotiate the extension.

## Private network control

[Network V1](contracts/network/v1) isolates carrier invalidation and receipt traffic from Agent standby. No control message opens a forwarding path.

## Shared scheduling policy

The new library leaves every V1 transport and fixture unchanged. The caller must authenticate the device, verify the relevant generation and store decisions transactionally. Eligibility cannot open a session.

- Split physical capacity into 70% bulk, 25% interactive and 5% host overhead before distributing any process shares. The two traffic queues rotate Ultra, Pro and Free in a 4 to 2 to 1 ratio, then rotate accounts. Only provider egress counts against the physical traffic budget.
- Keep one active Relay per device. Refresh the binding at startup, reconnect and Beijing midnight. Trigger an acknowledged change exactly 48 hours before expiry. An unavailable successor raises an alert. Retirement is a hard stop.
- Free permits one mainland network. Pro and Ultra permit two and five networks across both regions. There is no per-network device limit. Apply regional eligibility before explicit preference and creation order. The same calculation previews and enforces downgrades. A new connection generation discards earlier regional evidence.

## Workspace

| Crate | Public API |
| --- | --- |
| [dn7-types](crates/dn7-types/src/lib.rs) | Typed IDs, terminal dimensions, counters, duration and rate units, timestamps and redacted session tickets |
| [dn7-protocol](crates/dn7-protocol/src/lib.rs) | V1 session and control codecs, error payloads, grant exchange, lease and flow control. Re-exports `dn7_protocol::types`. |
| [dn7-policy](crates/dn7-policy/src/lib.rs) | Node pools, regional network limits, downgrade decisions, fixed Relay handover times managed SSH username checks and optional listener retry policy |

The opt-in `accept` feature supplies [bounded listener retry decisions](crates/dn7-policy/src/accept.rs) to Server and Relay. Use a separate state per bound listener. TCP handles [Linux pending network errors](https://man7.org/linux/man-pages/man2/accept.2.html) separately from local sockets. A successful accept resets the failure budget. A continuous fault stops after at most 40 retries or 30 seconds. The caller owns shutdown, timers, logs and connection handling.

## Validate a device and terminal size

```rust
use dn7_types::{DeviceId, TerminalSize};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let device: DeviceId = "9a3203a7-8420-4a98-a97b-812b41bd5d19".parse()?;
    let terminal = TerminalSize::try_new(137, 43)?;
    assert_eq!((terminal.cols(), terminal.rows()), (137, 43));
    println!("{device}");
    Ok(())
}
```

A `DeviceId` parameter cannot receive an `IdentityId`. A compile-fail test checks this distinction. Parse incoming JSON directly into the target type so the decoder can reject duplicate fields and distinguish integer tokens from values such as `1.0`.

## Wire values

| Type | Representation |
| --- | --- |
| `AccountId`, `DeviceId`, `IdentityId`, `RelayId`, `SessionId`, `RequestId`, `SessionLeaseId` | Lowercase, hyphenated UUIDv4 with the RFC variant |
| `TerminalSize` | An object containing only `cols` (1–1000) and `rows` (1–500), both integer tokens |
| `ByteCount`, `ByteOffset`, `SequenceNumber`, `BitsPerSecond` | Unsigned 64-bit integers encoded as decimal strings, without signs or leading zeros |
| `Milliseconds`, `BasisPoints` | JSON integers in 0–4294967295 and 0–10000 respectively |
| `UtcTimestamp` | UTC with exactly three fractional digits, e.g. `2027-01-01T12:00:30.000Z`. Leap seconds are unsupported. |
| `SessionTicket` | A nonempty opaque string, at most 4 KiB in compact JSON including quotes and escapes. Debug formatting hides the value. Serialization and `expose_secret()` reveal it. Never log either result. |
| `ErrorPayload` | Exactly `code`, `fatal` and `retryable`. An unknown code becomes a receive-only generic failure that preserves `fatal` and disables retries. |

The server decides ownership, permissions and ticket validity. An ID or a well-formed ticket alone grants no access.

## Build and test

Use [rustup](https://rustup.rs/) from the workspace root. [rust-toolchain.toml](rust-toolchain.toml) pins the development toolchain and components. The minimum supported Rust version is 1.96.0.

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo check --workspace --all-targets --frozen
cargo clippy --workspace --all-targets --frozen -- -D warnings
cargo test --workspace --frozen
cargo doc --workspace --no-deps --frozen
```

Once the toolchain and locked dependencies are cached, checks and tests run offline without a database, SSH host or DN7 service. [CI](.github/workflows/ci.yml) checks the pinned toolchain and Rust 1.96.0 on macOS and Linux. To test the minimum version locally, install it with `rustup toolchain install 1.96.0 --profile minimal` and run `cargo +1.96.0 test --workspace --frozen`.

With Node 24, install the test dependencies once with `npm --prefix contracts/v1 ci --ignore-scripts --no-fund --no-audit`. Run `sh contracts/v1/test-interop.sh` for an offline Rust → TypeScript → Rust check using the [shared fixtures](contracts/v1/fixtures). The [V1 acceptance checks](contracts/v1/README.md#acceptance-checks) also cover the generated schema and the four P0 scenarios. The Cargo feature `schema` is off by default.

## Dependency checks

CI installs the version of cargo-deny pinned in [the checker](scripts/audit.py), downloads the RustSec database and runs the [shared policy](scripts/deny.toml) offline for every workspace member, including development and platform dependencies. From a prepared workspace with the pinned tool installed, use the following commands. The normal offline build does not require this tool or database.

```sh
cargo deny --workspace --all-features --locked --config scripts/deny.toml fetch db
python3 -B scripts/audit.py
```

Vulnerabilities, unsound or yanked crates, new maintenance findings, unapproved sources and unapproved licenses fail CI. [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) remains a warning only for chrono 0.4.46 with the frozen dn7-types 0.1.0 as its sole direct consumer. A replacement must preserve the V1 source baseline and canonical timestamp behavior. No advisory is hidden. The license list covers third-party packages. Unpublished DN7 packages remain subject to separate review.

## Related projects

[DN7 Server](https://github.com/Digital-Network-7/DN7-Server) · [DN7 Relay](https://github.com/Digital-Network-7/DN7-Relay) · [DN7 Agent](https://github.com/Digital-Network-7/DN7-Agent)

[All DN7 projects](https://github.com/Digital-Network-7) · [Questions and suggestions](https://github.com/Digital-Network-7/DN7-Core/issues)
