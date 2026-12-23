# 终端 V1 实现参考

[English](protocol.md) · **简体中文** · [协议与检查](README.zh-CN.md)

一条终端连接对应一个会话和一个 PTY。[Core](../../crates/dn7-protocol/src/v1) 校验完整消息，在内存中维护状态。应用负责认证对端、按会话串行处理事件、计时、执行 I/O 和持久化决策。解码成功本身不授予访问权限。

## 消息方向与请求关联

[HTTP](../../crates/dn7-protocol/src/v1/http.rs) 直接传递 JSON 请求体和响应体。[终端](../../crates/dn7-protocol/src/v1/terminal.rs)和[已认证的控制链路](../../crates/dn7-protocol/src/v1/control.rs)使用 WebSocket，每条文本消息是一个 UTF-8 JSON 对象，包含整数 `v = 1`、字符串 `type` 和对象 `payload`。根据链路和发送方选择解码入口。

| 请求方向 | 同一链路上的请求 → 响应 | 关联规则 |
| --- | --- | --- |
| 客户端 → Server | [申请](fixtures/valid/request/create.json) → [签发](fixtures/valid/issued/issued.json) | HTTP 认证信息和 `Idempotency-Key` 仅用于此链路。 |
| 客户端 → Relay | [session.attach](fixtures/valid/client/attach.json) → [session.ready](fixtures/valid/relay/ready.json) | 回显附接请求的 `request_id` 和 `session_id`。 |
| Relay → Server | [grant.redeem](fixtures/valid/upstream/redeem.json) → [grant.accepted](fixtures/valid/downstream/accepted.json) | 控制链路用新的 `request_id`，须与附接 ID 不同。请求 ID 和会话均匹配后才能继续。 |
| Relay → Server | [session.progress](fixtures/valid/upstream/progress.json) → [session.progressed](fixtures/valid/downstream/progressed.json) | 核对请求 ID 和完整报告，包括 `session_id`、`session_lease_id`、`state` 和 `seq`。 |
| Relay → Server | [lease.renew](fixtures/valid/upstream/renew.json) → [lease.renewed](fixtures/valid/downstream/renewed.json) | 核对请求 ID、会话 ID、租约 ID 和 `renew_seq`。响应另含 `lease_ttl_ms`。 |

单向事件省略 `request_id`。客户端向 Relay 发送 [terminal.resize](fixtures/valid/client/resize.json)、[terminal.ack](fixtures/valid/client/ack.json) 和 [session.close](fixtures/valid/client/close.json)。Relay 可向客户端发送 [session.closed](fixtures/valid/relay/closed.json)。Server 向 Relay 发送 [lease.revoked](fixtures/valid/downstream/revoked.json)。

关闭和撤销事件携带 `reason`，取值为 `user`、`revoked`、`exit`、`timeout`、`disconnected` 或 `error`。仅 `session.closed` 可附带无符号 32 位整数 `exit_code`。

[Relay 错误](fixtures/valid/relay/error.json)和 [Server 错误](fixtures/valid/downstream/error.json)回显各自链路上失败请求的 ID。[主动通知的错误](fixtures/valid/relay/retryable.json)省略 ID。Relay 用 `PendingGrant` 分别记录附接和兑换的关联信息。

## 报文校验

- 在重组分片时就限制大小。Core 限制每个完整 JSON 消息体或文本消息最多 **16 KiB**。拒绝无效 UTF-8、孤立代理项、任意层级[解码后同名的键](fixtures/invalid/downstream/duplicate-escaped-key.json)、未知字段和显式 `null`。校验前保留原始键和数字写法。
- [各类 ID](../../crates/dn7-types/src/ids.rs) 使用带连字符的小写 UUIDv4 字符串，变体为 RFC。时间 `expires_at` 使用 UTC 格式 `YYYY-MM-DDTHH:MM:SS.sssZ`，不接受闰秒。票据是非空的不透明字符串，紧凑 JSON 编码后最多 **4096 个 UTF-8 字节**，含引号和转义。
- `config_version`、`seq`、`renew_seq` 和 `consumed_bytes` 是从 `"0"` 到 [u64 上限](fixtures/valid/client/ack-max.json)的十进制字符串，只能包含 ASCII 数字，不允许前导零。按数值精确比较，计数器禁止回绕。
- JSON 整数字段拒绝小数和指数写法。终端尺寸按字符格计算，`cols` 为 1–1000，`rows` 为 1–500。申请和授权把尺寸放在 `terminal` 对象里，就绪和调整尺寸消息直接放在 `payload` 中。
- 地址格式为 `wss://<host>[:port]/ws/v1/terminal`，主机名可用 ASCII 域名、点分十进制 IPv4 或[带方括号的 IPv6](fixtures/valid/issued/ipv6.json)。显式端口只接受 ASCII 数字，范围 1–65535。SSH 端口单独用整数表示，[IPv6 不加方括号](fixtures/valid/downstream/ipv6.json)。拒绝简写 IPv4、容易混淆的数字域名后缀、用户信息和区域 ID。
- [WSS](fixtures/valid/issued/idna.json) 和 [SSH](fixtures/valid/downstream/idna.json) 域名都先检查 ASCII 原文，再校验 IDNA。[Rust](../../crates/dn7-protocol/src/v1/http.rs) 使用 `idna`，[TypeScript](interop.test.ts) 使用锁定版本的 `tr46`，启用双向文字与连接符上下文检查。WSS 地址还须通过 URL 解析。报文保留原始大小写。Schema 只检查标签语法，语义校验须拒绝 [`xn--a`](fixtures/invalid/issued/idna.json) 和 [`XN--A`](fixtures/invalid/downstream/idna.json) 等无效的 A-label。

## Server 授权与故障恢复

[Issuance](../../crates/dn7-protocol/src/v1/exchange.rs) 表示一次操作，由账户、登录上下文和 `Idempotency-Key` 共同标识。传输重试沿用原键和请求参数。同键不同参数会发生冲突。新开独立终端须使用新键。

1. 校验已保存设备、身份及 `terminal` 用途的权限。选定 Relay 并记录配置。客户端仅在内存中保存票据，禁止写入 URL、日志或持久化缓存。Server 保存票据摘要及绑定信息。
2. 兑换时原子核对摘要、有效期、未消费的票据代次、会话、已认证的 Relay 实例、当前权限、目标和配置。将验真后的代次传给 `redeem` 并创建一个租约。`grant.accepted` 仅确认兑换成功。Relay 必须等 Server 确认 `connecting` 后才能与目标通信。
3. 若签发响应丢失，用原请求查询 `status`，可得到会话 ID、状态和代次，无法取回原票据。仍为 `issued` 时，重新核验授权并按预期代次调用 `replace_ticket`，原子替换摘要。首张票据代次为一，每次换票递增。
4. 若兑换响应丢失，查询原状态，取消原申请或等待到期。响应缺失不能成为开第二个 PTY 的依据。断开时丢弃待发输入。重连创建新会话，禁止重放按键或命令。

### Server 状态迁移

在处理授权变更的同一把锁内应用[进度报告和本地超时](../../crates/dn7-protocol/src/v1/session.rs)。处理进度前先核对指定的 Relay、会话和租约。

| 当前状态 | 允许的后续迁移 | 取消结果 | 适用的本地超时 → 结果 |
| --- | --- | --- | --- |
| `issued` | 兑换一次 → `attaching` | `failed` | 票据 → `failed` |
| `attaching` | 上报 `connecting` 或 `failed` | `failed` | 建立连接或租约 → `failed` |
| `connecting` | 上报 `ready` 或 `failed` | `failed` | 建立连接或租约 → `failed` |
| `ready` | 上报 `closing` 或 `failed` | `closing` | 租约 → `failed` |
| `closing` | 上报 `closed` | 不变 | 清理或租约 → `closed` |
| `closed`、`failed` | 无 | 不变 | 不变 |

- 拒绝跳步、回退、上报 `issued` 或 `attaching`、`seq` 倒退以及同一序号改报其他状态。合法重复上报当前状态不会重复执行迁移。进度和续租分别计序。
- 串行处理 `connecting` 的确认、取消和到期事件。先核实租约有效并提交 `Issuance::report` 的结果，再回显报告。取消或到期后禁止确认 `connecting`，重试也不例外。
- 串行处理取消与就绪。就绪前取消会设置 `was_cancelled`，迟到的成功不能恢复会话。若先就绪，则走正常关闭流程。只有 `attaching`、`connecting` 和 `ready` 允许申请续租。
- 调用 `Issuance::timeout` 前复查当前代次和截止时间。不适用的超时无效。首次终态及超时原因保持不变。即使 Relay 失联，也只通过 `take_cleanup` 领取一次清理任务，并将领取记录与清理工作一同持久化。

## Relay 状态迁移与信任校验

| Relay 阶段 | 操作和下一阶段 |
| --- | --- |
| `AwaitingAttach` | 首条消息只接受附接。每条解码后的客户端控制消息交给 `on_client` 处理一次。附接后进入 `AwaitingGrant`。 |
| `AwaitingGrant` | 兑换票据，用 `PendingGrant::accept` 核对响应并建立租约。调用 `accepted(&grant, fresh_request_id)` → `AwaitingConnectingAck`。 |
| `AwaitingConnectingAck` | 通过已认证的控制链路发送上一步返回的 [`session.progress`](fixtures/valid/upstream/progress-connecting.json)（`connecting`，`seq = "1"`）。禁止与目标通信。收到 [`session.progressed` 响应](fixtures/valid/downstream/progressed-connecting.json)后调用 `confirm_connecting(reply, lease, now)`，仅当回显完全一致且租约匹配、有效时进入 `Connecting`。 |
| `Connecting` | 校验目标和 SSH 主机公钥，再完成认证。在请求 PTY 前立即调用 `begin_pty(lease, now)`，复查授权对应的会话 ID、租约 ID 和当前截止时间 → `OpeningPty`。 |
| `OpeningPty` | 按授权中的尺寸请求一次 PTY。成功后调用 `pty_ready` → `AwaitingReady`。 |
| `AwaitingReady` | 上报 `ready`，核对 Server 的确认并检查租约。发送含 PTY 尺寸的 `session.ready`，发送成功后才调用 `ready_sent` → `Forwarding`。 |
| `Forwarding` | 允许二进制流量、调整尺寸和累计回执。客户端对照原申请核对回显的会话和尺寸后开启输入。 |
| `CleanupPending` | 停止转发并丢弃队列中的字节。首次成功调用 `take_cleanup` 后进入 `CleanupTaken`。迟到回调不能恢复转发。 |

确认沿用现有的进度消息。`request_id`、`session_id`、`session_lease_id`、`state` 和 `seq` 必须完全匹配。Server 拒绝、回显不符或租约无效都会终止连接建立过程。

Server 发出确认后，在响应送达前仍可能取消会话。Relay 收到通知后才能得知远端撤销。应用须将每次校验和对应 I/O 的启动串行处理，建立连接期间持续处理控制事件和租约计时器。

重复附接会终止连接。进入转发阶段之前调整尺寸、发送回执或二进制输入也会终止连接。附接后即可关闭，包括建立连接期间。关闭、取消、撤销、到期、建立连接出错、超时或断开时立即调用 `stop`，中止进行中的操作，只释放一次资源。即使发送额度为零也要处理，迟到的响应一律忽略。

正常关闭时依次上报 [closing](fixtures/valid/upstream/progress-closing.json) 和 [closed](fixtures/valid/upstream/progress-closed.json)。建立连接失败的样例在 `connecting` 后以 `seq = "2"` 发送 [`failed` 报告](fixtures/valid/upstream/progress-failed.json)并收到[对应的确认](fixtures/valid/downstream/progressed-failed.json)。尽力通知客户端。

当前只支持 `public_ssh`。应用按策略核对分配的 Relay 地址和解析后的目标地址。主机公钥策略为 `unknown` 时只允许观察。策略为 `pinned` 时，先核对算法和指纹再请求凭据。密钥变化立即停止。授权中只传递身份引用。应用负责 SSH、凭据和 `budget_ref` 引用的共享额度。

## 租约与时钟

[RelayLease](../../crates/dn7-protocol/src/v1/lease.rs) 使用同一个本地单调时钟。转发前检查授权，续租等待期间也要检查。Server 使用自己的时钟，重新核对权限、分配、配置和撤销状态。

- 截止时间等于本地发出兑换或续租请求的时刻加 `lease_ttl_ms`（正 u32 整数）。到达截止时刻就已过期。处理续租响应时必须**同时早于原截止时间和新截止时间**。
- `begin_renewal` 让 `renew_seq` 从一开始，逐次请求递增。每次使用新的请求 ID。新请求取代待处理的请求，不延长授权。只接受一次与最新请求匹配的响应。超时或被拒绝时废弃待处理请求。Server 收到重复序号时应只返回原租约的剩余有效期。
- 匹配的撤销立即使租约失效，同时要停止 Relay 会话。到期、时钟回退和截止时间溢出也会让租约永久失效。进程重启后禁止恢复旧租约。
- **建议的应用计时参数**为首条附接限时 5 秒、未使用票据有效期 30 秒、60 秒租约每 20 秒续租。以报文中的实际到期时间和租期为准。应用还需限制建立连接、清理和输出停滞的时长。Core 不调度计时器。

在[会话样例](../../crates/dn7-protocol/tests/exchange.rs)中，Relay 在第 20 秒发出续租请求，第 21 秒处理响应。返回的 60 秒租期包含传输耗费的 1 秒，因此在第 80 秒到期。

## 终端字节与背压

[流量记账](../../crates/dn7-protocol/src/v1/flow.rs)按连接独立进行。每条 WebSocket 二进制消息最多传递 **32 KiB** 原始 PTY 字节，不附加长度头。保留 `0x03` 等控制字节、ANSI 序列和跨消息拆分的 UTF-8 字节。

- **客户端 → Relay。** 用 `receive_input` 接收完整输入消息。成功写入 PTY 后用 `input_written` 释放空间，支持部分写入。待写入量超过 **64 KiB** 时终止会话。
- **Relay → 客户端。** 建立连接时仅在 `OpeningPty` 或 `AwaitingReady` 阶段可用 `buffer_output` 缓存最多 **256 KiB**，就绪后优先按序发出。每条消息用 `send_output` 预留额度，写入成功后按序用 `commit_output` 提交，失败则停止。
- **额度。** 待写入字节与已提交未确认字节之和不得超过 `output_window_bytes = 262144`。提交本身不释放额度。做减法前检查 `上次累计值 ≤ consumed_bytes ≤ 累计已提交量`。非法回执终止会话。重复回执不增加额度，也不重置计时器。
- **消费。** 客户端处理完数据后按原始字节累计。建议每消费 64 KiB 或已有进展且达到 100 毫秒时回执，以先到者为准。额度用尽时暂停读取 PTY，继续处理控制消息。确认长时间无进展后调用 `slow_timeout`，包括写入阻塞的情况。

## 错误与兼容性

[错误载荷](../../crates/dn7-protocol/src/error.rs)只有 `code`、`fatal` 和 `retryable`。前者标识错误，`fatal` 为真时必须结束连接，`retryable` 为真时允许重新发起符合条件的操作。遇到[终端链路](fixtures/receive-only/relay/unknown-error.json)或[控制链路](fixtures/receive-only/downstream/unknown-error.json)的未知错误码，丢弃原文，显示通用失败，保留 `fatal` 并强制 `retryable = false`。该降级值仅供接收。

协议主版本独立于 Rust 库版本。拒绝路径与消息版本不一致、方向错误、未知命令、未知用途及未知字段。当前 V1 未定义通用扩展字段。仅在对端明确支持后发送扩展。改变单位、含义或强制行为需要升级协议主版本。升级期间禁止降低认证要求。

使用[原始反例](fixtures/invalid)配合 Schema 结构校验。另行验证字节数、数字写法、方向、关联关系和状态。解码后的 JSON 按字段值比较，二进制数据逐字节比较。
