# DN7 Agent 控制协议 V1

[English](README.md) · **简体中文** · [Core 工作区](../../../README.zh-CN.md)

[Rust 接口](../../../crates/dn7-protocol/src/agent/v1/mod.rs)涵盖设备配对、认证后注册、低频状态上报与撤销。Agent 协议和[终端 V1](../../v1/protocol.zh-CN.md)独立编号。注册成功仅确认控制连接。Relay 分配、待命许可、专用通道与 SSH 登录分别需要独立授权。

## 收发消息

根据已认证的入口选择六种方向之一。将原始字节交给 `decode`，发送前调用 `encode`。只在**同一条连接**上用 `Message::is_reply_to` 核对响应，移除本次等待项并执行本地截止时间检查。消息里的 ID 不能替代身份验证。

```rust
use dn7_protocol::agent::v1::{Body, Direction, decode, encode};

let request = decode(Direction::ControlRequest, incoming)?;
if let Body::Heartbeat(ping) = &request.body {
    let receipt = presence.accept(ping, monotonic_now)?;
    let response = dn7_protocol::agent::v1::Message {
        request_id: request.request_id,
        body: Body::Received(receipt),
    };
    let bytes = encode(Direction::ControlReply, &response)?;
    // 在当前连接接受本次上报后才能发送确认。
}
```

每个 UTF-8 JSON 对象上限为 16 KiB，分片重组时也要限制大小。信封包含整数 `v: 1`、`type` 和 `payload`。除两种单向事件外，响应均原样回显请求的 `request_id`。UUIDv4 为带连字符的小写形式，UTC 时间精确到毫秒，u64 为十进制字符串。可选字段不可用时省略。拒绝重复键、显式 null、额外字段、数组、小数与指数形式的数字。

| 通道 | 请求 → 响应 | 单向事件 |
| --- | --- | --- |
| 设备配对 | [pairing.start](fixtures/valid/enrollment-request.start.json) → [pairing.pending](fixtures/valid/enrollment-reply.pending.json) | [pairing.bound](fixtures/valid/enrollment-reply.bound.json) |
| 已登录的账户持有人 | [pairing.preview](fixtures/valid/owner-request.preview.json) → [pairing.previewed](fixtures/valid/owner-reply.previewed.json)、[pairing.confirm](fixtures/valid/owner-request.confirm.json) → [pairing.confirmed](fixtures/valid/owner-reply.confirmed.json)、[agent.revoke](fixtures/valid/owner-request.revoke.json) → [agent.revoke_confirmed](fixtures/valid/owner-reply.revoked.json) | 无 |
| 已认证设备 | [agent.register](fixtures/valid/control-request.register.json) → [agent.registered](fixtures/valid/control-reply.registered.json)、[agent.heartbeat](fixtures/valid/control-request.metrics.json) → [agent.received](fixtures/valid/control-reply.received.json) | [agent.revoked](fixtures/valid/control-reply.revoked.json) |

错误分别通过原通道的 `pairing.error`、`owner.error` 或 `agent.error` 返回。错误码为 `invalid`、`denied`、`conflict` 和 `busy`。只有 `busy` 可携带正数 `retry_after_ms`。退避时引入随机抖动并遵守最低等待时间。禁止记录消息体、配对码、确认挑战或凭据。

## Server 职责

1. **配对。** 验证 Server 身份，把待配对记录绑定到本次设备连接。八位短码只用于限次查询，过期即失效。设备和网页都以纯文本展示完整配对 ID 与 1–80 个字符的设备名。账户持有人核对后明确确认，若[替换旧安装](fixtures/valid/owner-reply.replacement.json)也需明确展示。Server 生成随机独立、单次有效的预览 ID，绑定具体配对、账户、内部登录代次及原有安装。预览不能晚于配对过期。
2. **提交。** 在授权事务中使用 [Approval](../../../crates/dn7-protocol/src/agent/v1/state.rs)，复核会话、CSRF、所有权、配对记录、期限和原绑定。必须明确提交 `confirm: true`。同时消费配对和挑战，废止其他预览，写入新绑定，撤销被替换的安装。替换时保留原设备 ID。设备的独立可撤销凭证经已认证路径另行交付。协议不传递账户密码或 SSH 密钥。
3. **在线状态。** 每次启动生成新启动 ID，先向 Server 认证，提交三段数字版本号。Server 分配新的控制连接 ID，废止旧连接，依据已认证的绑定建立 `Presence`。仅当完整连接标识匹配且心跳序号为严格递增的正数时延长在线状态。使用 Server 接收时的单调时钟，连续错过三个周期即离线，每周期初值 30 秒。已知断开、替换或撤销立即离线，重启后从未知状态开始。
4. **指标。** 指标不可用或关闭时省略。速率单位为比特每秒，CPU 用基点，内存和根文件系统用字节。网卡发生变化时省略失效的速率。主机计数不用于订阅计费。心跳不延长其他授权。
5. **撤销。** 按已认证会话解析账户，在同一事务废止对应安装和新接入资格，再通知所有相关连接。迟到事件必须同时匹配绑定、启动和控制连接标识。下次启动禁止恢复历史路由。

## 复验

准备好 Rust 依赖和 Node 24 后，在工作区根目录运行[脚本](test-interop.sh)。两种实现分别检查正反例，再交换 Rust → TypeScript → Rust 的实际报文。

```sh
sh contracts/agent/v1/test-interop.sh
```
