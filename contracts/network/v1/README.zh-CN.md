# 私网控制 V1

[English](README.md) · [Rust 编解码](../../../crates/dn7-protocol/src/network/v1.rs)

Server 通过独立的双向 TLS WebSocket 在 `/network/v1/control` 推送失效通知。双方在通信前固定 Relay ID、实例 ID、分区和证书。此通道与 Agent 待命、私网密文传输隔离，不传账户、设备密钥、地址、转发许可或主机指令。

每条文本帧为最多 1,024 字节的 UTF-8 JSON 对象。[合法样例](valid.jsonl)给出完整字段。拒绝未知、重复、缺失字段、位置数组、显式 null、非法 UUIDv4 及非规范整数。各私网独立计版本，从 1 到 9,007,199,254,740,991。分区取 `mainland` 或 `overseas`。

| Server 下发 | Relay 回执 | 执行要求 |
| --- | --- | --- |
| `network.state` | `network.applied` | 先让对应私网的旧授权失效，再回执 |
| `network.sync` | `network.synced` | 确认已追上当前进度或检查连接存活，省略变更字段 |

每次尝试由 Server 生成新的 UUIDv4 请求 ID。每条连接最多有一条未确认消息。Relay 在同一认证连接上返回相同的请求 ID 和内容，仅改变类型。过时回执不能确认新版本。同版本同动作允许重复回执，同版本不同动作、版本倒退或身份不符均拒绝。

`freeze` 拒绝对应私网新连接并停止现有转发，`withdraw` 撤销当前节点的承载关系，`recheck` 使旧决定失效，要求重新核验双方设备、区域、公钥与租约。任何动作和回执均不能开通转发。重连先关停旧权限，接收当前状态，再完成首次同步。空清单不授予转发权限。到期判断独立于通知，UTC 和单调时钟任一到期均须停用。

在仓库根目录执行 `sh contracts/network/v1/test-interop.sh`。独立的 Rust 与 Node 24 TypeScript 读取器双向验证原始消息及[异常样例](invalid.jsonl)。
