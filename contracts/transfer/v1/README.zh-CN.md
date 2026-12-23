# DN7 文件任务协议 V1

[English](README.md) · **简体中文** · [Core](../../../README.zh-CN.md)

每次文件操作独占任务 ID、短期票据、SSH 连接与租约。关闭终端保留仍获授权的文件任务。移除设备权限、替换身份、注销或退役实例时，终止所有相关任务。[Rust 接口](../../../crates/dn7-protocol/src/transfer/v1/mod.rs)定义协议，应用负责持久化授权和实际传输检查。

## 接口

| 接口 | 调用方与行为 |
| --- | --- |
| `POST /api/v1/transfers` | 已登录客户端使用 CSRF 保护和新的 UUIDv4 幂等键向 Server 发送[创建请求](fixtures/valid/create.json)。Server 校验所有权，保留原始请求后返回[分配结果](fixtures/valid/issued.json)。重复的幂等键不能产生第二项任务。 |
| `POST /api/v1/transfers/status` | 创建响应丢失时使用同一登录、原幂等键及相同的规范创建请求查询。返回状态，不重新签发票据。请求体不同视为冲突。 |
| `GET /api/v1/transfers/{id}` | 所有者读取不含凭据的[任务状态](fixtures/valid/status.json)，响应丢失后先查询。 |
| `DELETE /api/v1/transfers/{id}` | 通过 Server 取消任务。返回当前状态，提交结果可能仍待确认。 |
| `GET /transfer/v1/list/{id}` | Relay 返回完整[目录结果](fixtures/valid/listing.json)。超过限制时明确报错，不静默截断。 |
| `GET /transfer/v1/download/{id}` | Relay 按已核验长度流式下载普通文件，长度不足时报告未完成。 |
| `PUT /transfer/v1/upload/{id}` | 打开正文前核对确切长度，逐块写入一个新文件，禁止覆盖。 |
| `/relay/v1/transfers` | Relay 使用独立的双向 TLS WebSocket 连接 Server。本角色使用单独的客户端证书和私钥。实际实例、控制代次、方向必须与分配一致。 |

Server 和 Relay 使用不同的服务地址。严格核对 HTTPS 地址与 Origin，禁用跳转、缓存和自动重放。禁止在链接中放入凭据或向 Relay 携带账户 Cookie。拨号前使用独立配置的来源、操作类型和当前时间调用 `Issued::check_destination`。只接受一个 Authorization 头，Bearer 值由 `dn7f1_` 和 32 个随机字节的无填充 base64url 编码组成。限指定实例和操作原子兑换一次。路径、请求头、有效期和实际授权分别核验。

Relay 地址必须采用规范写法。主机可使用通过严格 IDNA 校验的小写 ASCII 域名、完整点分十进制 IPv4 地址，或方括号内的规范小写压缩 IPv6 地址。显式端口限 1–65535，不得有前导零，默认 HTTPS 端口 443 必须省略。拒绝结尾的点、空标签、用户信息、非规范数字地址和 IPv4 映射的 IPv6 地址。映射规则只排除 `::ffff:0:0/96`，[这个较长的 IPv6 示例](fixtures/valid/issued.origin-ipv6-long.json)符合要求。

## 传输规则

- 解析原始 UTF-8 字节。重组过程中限制普通消息和控制帧在 16 KiB 以内。目录最多 256 KiB、1,024 项。文件块最多 64 KiB，按 SSH 和速率预算继续拆分。目录元数据及传输头不计入文件字节。
- 标识使用小写 UUIDv4。长度、版本、序号以规范十进制字符串表达无符号 64 位整数。首份报告的序号为 1。租约时长是正整数毫秒，从本地发送时的单调时钟计算。原连接存续、租约和独立预算均有效时才可续租。
- 续租使用单独的 `renewal_sequence`，从 1 开始。只接受下一个连续序号。以相同请求标识重放最近一次请求时只返回剩余整毫秒，不延长原截止时间。拒绝跳号、旧请求和无关响应。控制断连时撤销整个代次。[租约时钟](../../../crates/dn7-protocol/src/transfer/v1/lease.rs)使用两端独立的单调时间，无需传输墙钟截止值。
- 路径保留 UTF-8 原名，使用单个斜杠连接。根目录列表使用空字符串。最多 1,024 字节、32 段，每段最多 255 字节。拒绝点路径、绝对路径、反斜杠、控制字符、保留的 `.dn7-upload-` 前缀和危险方向控制符。百分号按字面处理，禁止 URL 解码、有损转换和跟随链接。目标系统仍需以独立受限账户及文件根目录强制隔离。
- [授权](fixtures/valid/down.granted.json)绑定预核准的根目录引用、设备与身份版本、账户预算。接入前用独立配置核对目标、SSH 指纹和凭据。上传长度必须精确匹配，允许空文件。下载长度受授权上限约束，目录列表的文件内容字节为零。
- 日志中排除文件名、授权头、正文和原始传输错误。文件入口禁止接收浏览器会话和交互终端票据。

## 本地文件预配

本地静态角色通过 [Binding](../../../crates/dn7-protocol/src/transfer/enrollment.rs) 生成配置引用，沿用现有的 `root_ref` 字段。其他 Transfer V1 签发方需要独立落实预配策略。[跨语言参考向量](../../../crates/dn7-protocol/tests/transfer_enrollment.rs)包含中文目录，逐项检查获准字段发生变化时能否拒绝。

1. 可信预配程序调用 `reference(root, public_key)`，将同一引用交给 Server 和 Relay。公钥按原始 SSH 公钥行取值，不含行尾换行符，保留原始 UTF-8 字节。
2. Server 根据独立加载的端点、设备和身份版本、SSH 目标及指纹、预算、操作和字节上限调用 `verify_authority`。Relay 根据本地配置、绝对目录和公钥独立计算完整引用。任一角色启动时出现不一致即拒绝加载。Relay 在运行期间还需对每次实时授权进行核对。
3. 两份摘要均对紧凑 JSON 数组的 UTF-8 字节计算 SHA-256，以无填充 base64url 编码。保留非 ASCII 字符，不做规范化。[实现](../../../crates/dn7-protocol/src/transfer/enrollment.rs)给出固定字段顺序。操作集合按位合并，列表为 1、下载为 2、上传为 4，拒绝重复。引用格式为 `f1.<本地摘要>.<合并摘要>`。
4. 该校验值用于识别配置差异。它是公开标识，可能泄露可猜测的本地信息，也无法防止两端审批被同时替换。预配文件须保持私有。仍需可信预配、传输身份认证、归属和租约核验、目标端隔离及变更后重新审批。

## 故障恢复

[兑换请求](fixtures/valid/up.redeem.json)得到授权或拒绝。Relay 上报起始字节为零的 streaming 状态，收到完全匹配的确认后才可打开文件。核对请求、任务、租约、控制代次和截止时间。每次序号递增一，累计字节不得回退。只允许与上一份报告完全相同的重放。确认之前先持久化状态。[状态机](../../../crates/dn7-protocol/src/transfer/v1/state.rs)落实以下提交规则。

1. 在同目录独占创建临时文件，确认各次写入、实际长度和关闭结果。此时目标文件尚未发布。
2. 持久化带有完整长度的 [committing](fixtures/valid/up.report.json)，收到匹配确认后复核租约、取消和预算。只使用可靠的不覆盖操作发布文件，禁止自动重试提交。
3. 得到明确成功证据才可确认成功，得到明确拒绝才可确认失败。自提交意图生效后，响应丢失、进程重启或取消均保留为**结果待确认**。保留任务标识及残留文件提示。查询状态不能授权重新登录或删除。
4. 提交前取消立即停止文件流。仅在有效授权下清理能确定归属的临时项。未确定结果保持停止，等待其他权威证据。恢复状态快照不会启动新的传输。

## 验证

使用 Node 24 并预先缓存锁定的 Rust 依赖。从仓库根目录安装一次[已有的测试依赖](../../v1/package.json)，文件任务读取器复用其中固定版本的 `tr46` 进行严格 IDNA 校验。第二条命令离线运行。

```sh
npm --prefix contracts/v1 ci --ignore-scripts --no-fund --no-audit
sh contracts/transfer/v1/test-interop.sh
```

双方验证[有效](fixtures/valid)和[无效](fixtures/invalid)原始字节，并互相读取序列化结果，覆盖字段逆序、精确数字和中文名。[状态回归](../../../crates/dn7-protocol/tests/transfer_state.rs)覆盖取消、冲突更新、丢失确认、进程重启和任务隔离。
