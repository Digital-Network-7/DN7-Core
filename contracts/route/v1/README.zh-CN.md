# Agent 待命路由协议 V1

[English](README.md) · 简体中文

本协议让 Server 确认指定 Agent 能到达获准的 Relay。待命连接不承载终端、文件、转发或其他业务数据，也不授权连接 SSH。设备在线状态继续由 [Agent 控制协议 V1](../../agent/v1/README.zh-CN.md) 维护。

## 建立待命

1. Agent 每次启动先联系 Server。完成认证与注册、两端均明确启用待命后，在原控制连接发送 [`route.allocate`](fixtures/valid/agent-up.allocate.json)。Server 不可达时，Agent 一次也不拨 Relay。收到 [`route.unavailable`](fixtures/valid/agent-down.unavailable.json) 后至少等满指定时长再请求 Server。
2. Server 核查账户、安装、两侧在线代次和准入策略，提交新的路由 ID 与按安装持久递增的代次。[分配回复](fixtures/valid/agent-down.assigned.json) 包含一次性票据和完整路由身份。Agent 独立核对本地配置、目的地址、相对与绝对期限，在唯一一次拨号前消耗本地票据。
3. Agent 向已固定身份的 Relay 发送 [`standby.open`](fixtures/valid/standby-up.open.json)。Relay 检查专用客户端证书与已配置的对端身份，使用自己到 Server 的独立认证连接发送 [`route.redeem`](fixtures/valid/relay-up.redeem.json)。Server 验证所有字段与有效票据，原子核销后才回复 [`route.granted`](fixtures/valid/relay-down.granted.json)。拒绝时回复 `route.denied`。
4. Relay 通过 [`standby.accepted`](fixtures/valid/standby-down.accepted.json) 向同一 Agent 交付一次性挑战值。Agent 在原注册控制连接发送 [`route.confirm`](fixtures/valid/agent-up.confirm.json)。只有 Server 能核销挑战并回复 [`route.ready`](fixtures/valid/agent-down.ready.json)。Relay 无法代替其他安装确认。接受后待命连接只允许 WebSocket 的 ping、pong 和关闭帧。

## 通道与身份

| 认证通道 | 请求 | 回复 | 通知 |
| --- | --- | --- | --- |
| 已注册的 Agent 控制连接 | allocate、confirm、refresh | assigned、ready、refreshed、unavailable | release ↑、revoked ↓ |
| Relay 控制连接 `/relay/v1/routes` | redeem、renew | granted、renewed、denied | lost ↑、stop ↓ |
| 待命连接 `/agent/v1/standby` | standby.open | standby.accepted | 无 |

前两行统一加 `route.` 前缀。上行指向 Server，下行返回客户端。每次请求生成独立 UUIDv4 请求 ID，回复原样返回，通知省略该字段。回复必须匹配完整路由和适用的序号。拒绝未知字段、重复键、位置数组、显式空值、方向错误或非规范标量。UTF-8 文本整条消息和单帧均限制为 16 KiB。禁止记录票据、挑战值或原始帧。

路由绑定原设备、Agent、启动和注册控制 ID，路由 ID 与代次，逻辑 Relay、实例、Server 签发的 Relay 控制 ID 以及独立待命对端 ID。身份来自认证连接，只有 ID 不能授权。路由代次和两端各自的序号采用正十进制 u64 字符串，其他 ID 采用规范小写 UUIDv4。票据和挑战值各自使用独立的 32 字节新随机数，采用无填充 base64url 编码，分别加 `dn7r1_` 和 `dn7c1_` 前缀。样例只含合成数据。

当前本机联调要求 Agent 控制、Relay 控制与待命分别使用独立 mTLS 信任根、分角色叶证书密钥及精确绑定。待命只接受以 `127.0.0.1` 或 `[::1]` 为主机、含显式非零端口和上表精确路径的规范 WSS 地址，并须匹配本地受信配置。拒绝重定向、额外协议、路径变化与查询参数。客户端不能指定目标。即使本地已有对端名单，也不能在离线时拨号。

## 期限与撤销

- 票据从签发起最多有效 10 秒，挑战值从兑换起最多有效 10 秒。Agent 初始租约从分配起、Relay 初始租约从兑换起分别最多有效 60 秒。到达截止值立即失效。分配中的独立 UTC 绝对期限也必须满足。
- Agent 通过 `route.refresh`、Relay 通过 `route.renew` 各自续期。序号分别从 1 开始，每次加 1。建议在租期一半时续期。从请求发出时计时，传输耗时计入租期。等待回复期间仍执行原截止时间。迟到回复不能恢复租约。
- 每次续期只延长自己一侧，较早到期的一侧决定整体有效性。路由续期不能替代 Agent 心跳。断连、撤销、改派、排空或状态不确定时，停止准入并关闭待命，尽可能发送对应通知。恢复时重新向 Server 申请。持久保存已分配的最高代次，禁止通过缓存地址、旧票或挑战值恢复待命。

## Rust 与互操作验证

使用 `dn7_protocol::route::v1`。调用 `decode` 前按认证通道指定 `Direction`。显式开启后的 Agent 控制连接使用 `decode_control`，按原始信封中的精确类型选取唯一解码器。未开启时继续使用原 Agent 解码器。`Message::is_reply_to` 检查请求关联，`Authority` 维护 Server 状态，`Lease` 以单调经过时间维护一侧客户端租约。

应用负责认证对端、验证凭证与绝对期限，串行处理改派、续期与撤销，先提交持久状态再回复，并在成功回复前再次核查当前授权。报文解析和状态迁移本身无法证明身份。

在仓库根目录用 Node 24 和指定 Rust 工具链执行 `sh contracts/route/v1/test-interop.sh`。Rust 与 TypeScript 独立验证六个方向的[正例](fixtures/valid)和[反例](fixtures/invalid)，双向交换重新编码的消息。Rust 另测重放、代次变化、双侧到期和取消。测试不启动网络连接。
