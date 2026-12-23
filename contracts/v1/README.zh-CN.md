# DN7 终端协议 V1

[English](README.md) · **简体中文**

这是 M1.3 的协议草案。可直接查看 [Rust 接口](../../crates/dn7-protocol/src/v1) 和 [原始样例](fixtures)。样例使用虚构地址和占位票据，测试不连接真实 SSH 主机。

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
3. 核对兑换响应的请求和会话标识。目标和终端尺寸取自 Server。M1 仅支持 `public_ssh`。未知主机密钥只能观察，已绑定密钥必须先核验再申请凭据。禁止自动接受变化的主机密钥。
4. 依次上报 `connecting` 和 `ready`，确认 Server 回应与原报告匹配后，以客户端的附接请求 ID 发送 `session.ready`。发送成功后才调用 `ready_sent`，按顺序排出已缓存的欢迎语。
5. 每次转发前检查租约。取消、撤销、超时或断开时停止转发，只领取一次清理任务。禁止重放终端输入，重新连接使用新会话。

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

Relay 地址使用 ASCII 域名或 IP 地址，IPv6 需加方括号。显式端口只能包含 ASCII 数字，取值 1–65535。SSH 目标单独传递端口，IPv6 不加方括号。拒绝简写 IPv4 和容易混淆的数字域名后缀。

应用还负责 DNS 与出站策略、主机公钥验证、凭据交付、SSH、网络连接、字节队列、持久化和配额执行。`budget_ref` 只引用预算记录。Core 校验格式后，应用仍需验证地址、密钥和调用方是否可信。

## 运行样例

缓存 Rust 依赖并安装 Node 24 后，在仓库根目录运行 `sh contracts/v1/test-interop.sh`，无需 npm 依赖。Rust 先校验全部原始样例并导出有效消息。独立的 TypeScript 测试检查各条消息和关联关系，重新编码后交由 Rust 再次验证。当前测试覆盖共享样例，M1.4 将继续完成 Schema 生成和更广泛的兼容性测试。
