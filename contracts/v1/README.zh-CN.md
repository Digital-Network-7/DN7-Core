# DN7 终端协议 V1

[English](README.md) · **简体中文**

M1.4 协议草案 · [实现参考](protocol.zh-CN.md) · [JSON Schema 2020-12](schema.json) · [原始样例](fixtures) · [Rust 接口](../../crates/dn7-protocol/src/v1)

样例使用虚构地址和占位票据。测试不连接真实 SSH 主机。

## 单个终端的连接过程

已登录的客户端通过 HTTP 申请会话。同一次操作因网络异常重试时沿用原 `Idempotency-Key`。每条终端 WebSocket 只在第一条消息中携带票据。用户无需复制票据或选择节点。

| 样例目录 | 方向 | 操作 |
| --- | --- | --- |
| `request` / `issued` | 客户端 ↔ Server | 创建会话，分配 `wss://…/ws/v1/terminal` 地址 |
| `client` | 客户端 → Relay | `session.attach`、`terminal.resize`、`terminal.ack`、`session.close` |
| `relay` | Relay → 客户端 | `session.ready`、`session.closed`、`error` |
| `upstream` | Relay → Server | `grant.redeem`、`session.progress`、`lease.renew` |
| `downstream` | Server → Relay | `grant.accepted`、`session.progressed`、`lease.renewed`、`lease.revoked`、`error` |

每条 WebSocket 文本消息是一个 UTF-8 JSON 对象，包括整数 `v = 1`、`type` 和对象 `payload`。请求与响应共用 `request_id`，单向事件省略它。错误可以关联请求，也可以独立发送。附接与兑换使用各自的请求 ID。

1. 使用 `http`、`terminal` 或 `control` 的相应入口解码原始字节，保留重复字段和数字原文以便校验。拒绝方向或版本不符的消息。
2. 先用 `RelaySession::on_client` 检查时序，再执行客户端操作。通过 `PendingGrant::begin` 将票据转交给独立的兑换请求，经已认证的控制链路发送。样例不传递登录凭据。
3. 核对 `grant.accepted` 的兑换请求 ID 和会话 ID，建立租约。发送 `accepted(&grant, fresh_request_id)` 返回的 [connecting 报告](fixtures/valid/upstream/progress-connecting.json)。必须先通过 `confirm_connecting` 核对 [Server 的确认](fixtures/valid/downstream/progressed-connecting.json)和租约有效性，才能与目标通信。
4. 使用 Server 指定的 `public_ssh` 目标。未知主机密钥只能观察，已绑定密钥必须先核验再申请凭据，密钥变化立即停止。认证成功后，在请求 PTY 前立即调用 `begin_pty` 复查租约，通过后按授权尺寸请求一次 PTY。
5. PTY 就绪后调用 `pty_ready`，上报 `ready` 并核对 Server 的确认。检查租约，用客户端的附接请求 ID 发送 `session.ready`，发送成功后才调用 `ready_sent`，按序发出已缓存的欢迎语。
6. 每次转发前检查租约。取消、撤销、出错、超时或断开时停止建立连接或转发，只领取一次清理任务。禁止重放终端输入，重新连接使用新会话。

## 限制与故障恢复

| 资源 | V1 规则 |
| --- | --- |
| JSON | 每份完整请求体或消息最多 16 KiB。重组分片期间也要限额。 |
| 票据 | 非空。紧凑 JSON 字符串按 UTF-8 计最多 4 KiB，含引号及转义，为签发、附接和兑换的其余字段预留空间。 |
| 终端二进制数据 | 每条消息最多 32 KiB，两个方向保留原始字节，允许 UTF-8 字符跨消息传送。 |
| 输出 | 固定 256 KiB 窗口。累计统计客户端已处理的字节，重复回执不会增加额度。输出暂停时仍需处理控制消息。 |
| 输入 | 每终端最多积压 64 KiB。超额时不得静默丢弃。 |
| 授权 | 样例租期为 60 秒。从本地请求发出时计算，拒绝迟到、过期、错配或已撤销的响应。应用负责计时。 |

Server 负责认证账户，将操作键绑定到登录上下文，核对票据原文及有效期、归属、目标、Relay 实例与配置，并以事务提交变更。`Issuance` 模拟一次操作的状态变化，假定传入代次来自验真后的票据记录。HTTP 申请响应丢失时只能替换尚未兑换的票据。兑换响应丢失时查询原状态，不可因此开启第二个 PTY。

Relay 失联时，Server 可以在本地结束会话。在会话锁内复查当前截止时间，再调用 `Issuance::timeout`。清理超时让关闭中的会话正常结束。票据、建立连接或活动租约超时记为失败，不标记为用户取消。即便收到迟到的报告也只能领取一次清理任务。

写入队列前调用 `send_output`，传输成功后按顺序调用 `commit_output`，写入失败就停止会话。待写入和已写入但尚未确认的字节都占用窗口，回执只能确认已成功写入的字节。

Relay 地址使用 ASCII 域名或 IP 地址，IPv6 需加方括号。显式端口只能包含 ASCII 数字，取值 1–65535。SSH 目标单独传递端口，IPv6 不加方括号。拒绝简写 IPv4 和容易混淆的数字域名后缀。WSS 和 SSH 都要先检查 ASCII 域名原文，再校验 IDNA。Rust 使用 `idna`，TypeScript 使用锁定版本的 `tr46`，启用双向文字与连接符上下文检查。WSS 地址还须通过 URL 解析。无效的 `xn--` 标签也可能通过 Schema 校验。

应用还负责 DNS 与出站策略、主机公钥验证、凭据交付、SSH、网络连接、字节队列、持久化和配额执行。`budget_ref` 只引用预算记录。Core 校验格式后，应用仍需验证地址、密钥和调用方是否可信。

## 使用 Schema

WebApp 和 MiniApp 可以直接使用 [schema.json](schema.json)。按预期发送方选择定义，例如 `#/$defs/client` 或 `#/$defs/downstream`。六个名称对应上表的样例目录。根节点接受所有方向，两个响应方向均可出现错误消息。

1. 限制接收字节数，检查原始 JSON。在解析器丢失原始信息前拒绝重复键、非法数字写法和无效 Unicode。
2. 按方向校验解析后的结构。[Schema 测试](schema.test.ts) 单独列出了解析后看起来合法的原始反例。
3. 再执行[语义和状态校验](protocol.zh-CN.md)，包括完整地址和日历校验、票据编码长度、授权、消息顺序和窗口额度。[二进制数据](vectors/pty-chunks.json)直接按字节处理。

## 验收检查

使用 Rust 和 Node 24，在仓库根目录执行。首次安装依赖后可离线检查。两种运行方式都使用锁定版本的 IDNA 校验库。加上 `--schema` 可同时检查 Schema。

```sh
cargo fetch --locked
npm --prefix contracts/v1 ci --ignore-scripts --no-fund --no-audit
cargo test --workspace --all-features --frozen
sh contracts/v1/test-interop.sh --schema
```

| P0 | 验收范围 |
| --- | --- |
| 01 · 终端尺寸 | 从 [HTTP 申请经授权到 PTY 和就绪回显](../../crates/dn7-protocol/tests/exchange.rs)，覆盖 137×43、91×27、尺寸缺失和替换 |
| 02 · 响应丢失 | [再次投递旧的签发和兑换响应](../../crates/dn7-protocol/tests/recovery.rs)，拒绝同键更换设备，最多一个可用授权和一个 PTY |
| 03 · 关闭竞态 | [取消与就绪的两种顺序](../../crates/dn7-protocol/tests/session.rs)、仅清理一次、[满窗口撤销与非法回执](../../crates/dn7-protocol/tests/flow.rs) |
| 04 · 跨端解析 | [Rust](../../crates/dn7-protocol/tests/interop.rs) → [TypeScript](interop.test.ts) → Rust 往返原始 JSON 和 PTY 字节，Ajv 校验两端序列化结果与 Schema 是否一致。每种进度状态均有报告与响应样例，包括 [`failed` 报告](fixtures/valid/upstream/progress-failed.json)和[对应的确认](fixtures/valid/downstream/progressed-failed.json) |

修改通信类型后执行 `cargo run --frozen -q -p dn7-protocol --features schema --example export_schema > contracts/v1/schema.json`，检查差异并同步更新样例及双语说明。CI 将仓库中的文件与 [Rust 生成器](../../crates/dn7-protocol/src/v1/schema.rs)输出逐字比较。不兼容的改动需要升级协议主版本。
