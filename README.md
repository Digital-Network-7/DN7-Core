<p align="center">
  <a href="https://github.com/Digital-Network-7"><img src="https://raw.githubusercontent.com/Digital-Network-7/.github/main/profile/assets/DN7.svg" alt="DN7" width="72" height="72"></a>
</p>
<h1 align="center">DN7 Core</h1>
<p align="center">
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

DN7 Core is a collection of shared Rust libraries for DN7 Server, DN7 Relay, and DN7 Agent. The three programs will use these libraries to exchange messages and interpret them consistently.

> We are planning the first release. No crates have been published yet.

## Planned features

- Define versioned messages for device pairing, heartbeats, session grants, and usage reports.
- Share Rust types for device identifiers, relay status, and protocol errors.
- Provide common code for framing, encoding, and decoding messages.

## How the libraries fit together

DN7 Agent will encode a heartbeat using the same message definition that DN7 Server uses to decode it. Each program will depend on a version of the libraries in this Cargo workspace. DN7 Core requires no separate deployment.

## Related projects

[DN7 Server](https://github.com/Digital-Network-7/DN7-Server) · [DN7 Relay](https://github.com/Digital-Network-7/DN7-Relay) · [DN7 Agent](https://github.com/Digital-Network-7/DN7-Agent)

[All DN7 projects](https://github.com/Digital-Network-7) · [Questions and suggestions](https://github.com/Digital-Network-7/DN7-Core/issues)
