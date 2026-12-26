<p align="center">
  <a href="https://github.com/Digital-Network-7/.github/blob/main/profile/README.zh-CN.md"><img src="https://raw.githubusercontent.com/Digital-Network-7/.github/main/profile/assets/DN7.svg" alt="DN7" width="72" height="72"></a>
</p>
<h1 align="center">DN7 Core · Rust 公共库</h1>
<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

DN7 Core 为 DN7 Server、Relay 和 Agent 提供共用的 Rust 类型，统一输入校验和协议错误的表示方式。各应用直接依赖这些库，无需单独部署服务。

**M1.4** 新增 [V1 实现参考](contracts/v1/protocol.zh-CN.md)、[自动生成的 JSON Schema](contracts/v1/schema.json) 以及终端和控制链路的兼容性测试。各库均未发布。测试在内存中模拟 Server 和 Relay，真实传输联调由 Relay 和 Server 仓库负责。

[Agent 控制协议 V1](contracts/agent/v1/README.zh-CN.md) 独立定义设备配对、认证后注册、状态上报与撤销。

[Agent 待命路由协议 V1](contracts/route/v1/README.zh-CN.md) 定义显式启用后的 Server 分配与双端独立续期。待命连接不承载业务数据。执行 `sh contracts/route/v1/test-interop.sh` 验证跨语言报文与租约行为。

[文件任务协议 V1](contracts/transfer/v1/README.zh-CN.md) 定义独立的上传、下载、目录操作、专用票据和提交恢复状态机。运行 `sh contracts/transfer/v1/test-interop.sh` 验证 Rust 与 TypeScript 的原始报文字节。

目录解析先通过 [TypeScript 资源检查](contracts/limits/transfer-v1.ts)，再验证 V1 结构。每项从左花括号至右花括号最多 **16 KiB 原始 UTF-8 字节**，含转义与对象内部空白。整个目录最多 256 KiB、1,024 项。冻结的历史样例读取器只校验整体上限，另运行 `sh contracts/limits/test-transfer.sh` 核对 Rust 和 TypeScript 的单项边界。

[用量协议 V1](contracts/metering/v1/README.zh-CN.md) 定义独立 Relay 控制通道中的个人额度租约、可去重的任务凭据与额度归还。运行 `sh contracts/metering/v1/test-interop.sh` 验证 Rust 与 TypeScript 互操作。

[SSH 主机密钥复核 V1](contracts/host-keys/v1/README.zh-CN.md) 定义预配置指纹的用户确认、配置变化与撤回流程。运行 `sh contracts/host-keys/v1/test-interop.sh` 校验 Rust 和 TypeScript 的互操作性。

[Relay 绑定计划 V1](contracts/placement/v1/README.zh-CN.md) 在已注册的 Agent 连接上按设备读取计划并核对请求。运行 `sh contracts/placement/v1/test-interop.sh` 验证。

## Relay 新任务准入

[准入 V1](contracts/admission/v1/README.zh-CN.md) 支持终端与文件控制连接分别停止接收新任务，已有任务仍在原有限制下收尾。双方协商后生效。

## 私网控制

[私网控制 V1](contracts/network/v1/README.zh-CN.md) 将承载节点的失效通知和回执与 Agent 待命隔离。控制消息本身不授予转发权。

## 共享调度规则

新库保留现有 V1 传输与测试样例。调用方负责认证设备、核对连接版本、在事务中保存结果，并单独验证每次访问权限。

- 先将物理带宽按大流量 70%、交互 25%、日常开销 5% 划分，再分给各服务进程。两类业务分别按 Ultra、Pro、Free 的 4∶2∶1 顺序轮转，同档按账号轮转。供应商流量预算只计出站。
- 每台设备保留一个生效的 Relay 绑定。启动、重连和北京时间零点同步，在到期前 48 小时触发切换确认。无可用替代时告警，到期后禁止继续使用。
- Free 可建 1 个大陆网，Pro、Ultra 两区合计可建 2、5 个。每网设备数量不限。先按区域核验，再按用户选择和创建顺序保留。到期预览与执行采用相同计算。新连接不能复用旧连接的区域核验结果。

## 工作区

| 库 | 公共接口 |
| --- | --- |
| [dn7-types](crates/dn7-types/src/lib.rs) | 强类型 ID、终端尺寸、计数、时长与速率单位、时间戳、调试输出脱敏的会话票据 |
| [dn7-protocol](crates/dn7-protocol/src/lib.rs) | V1 会话和控制消息编解码、错误载荷、授权兑换、租约与流量控制，也可通过 `dn7_protocol::types` 使用基础类型。 |
| [dn7-policy](crates/dn7-policy/src/lib.rs) | 节点带宽分配、私网分区和额度、降级保留顺序、固定节点切换时间、托管 SSH 用户名校验与可选的监听重试规则 |

可选功能 `accept` 为 Server 和 Relay 提供[监听重试判断](crates/dn7-policy/src/accept.rs)。每个已绑定的监听器各自计时。仅 TCP 监听器处理 [Linux 在接收阶段返回的网络错误](https://man7.org/linux/man-pages/man2/accept.2.html)。接入成功会重置连续失败次数。持续故障最多重试 40 次或 30 秒，先到即停。停机、定时、日志和连接管理仍由调用方负责。

## 校验设备 ID 和终端尺寸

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

接收 `DeviceId` 的函数无法传入 `IdentityId`，编译失败测试会验证这一点。处理外部 JSON 时请将原始输入直接解析为目标类型，以便检查重复字段，并区分整数和 `1.0` 等其他数字写法。

## 传输格式

| 类型 | 表示方式 |
| --- | --- |
| `AccountId`、`DeviceId`、`IdentityId`、`RelayId`、`SessionId`、`RequestId`、`SessionLeaseId` | 小写、带连字符的标准 UUIDv4，校验版本及 RFC 变体 |
| `TerminalSize` | 只包含 `cols`（1–1000）和 `rows`（1–500）的对象，两项均为整数字面量 |
| `ByteCount`、`ByteOffset`、`SequenceNumber`、`BitsPerSecond` | 64 位无符号整数，使用无正负号、无多余前导零的十进制字符串 |
| `Milliseconds`、`BasisPoints` | JSON 整数，取值范围分别为 0–4294967295 和 0–10000 |
| `UtcTimestamp` | 使用 UTC 和三位毫秒，例如 `2027-01-01T12:00:30.000Z`。暂不支持闰秒。 |
| `SessionTicket` | 非空、不解析内容的字符串。紧凑 JSON 编码后最多 4 KiB，含引号及转义。调试输出会脱敏，序列化和 `expose_secret()` 会返回原文，禁止记录这两种结果。 |
| `ErrorPayload` | 只包含 `code`、`fatal` 和 `retryable`。未知码按通用失败处理，保留 `fatal`、禁止重试，仅可接收。 |

设备归属、访问权限和票据有效性由 Server 判断。单凭 ID 或格式正确的票据无法获得访问权限。

## 构建与测试

安装 [rustup](https://rustup.rs/) 后，在仓库根目录运行以下命令。[rust-toolchain.toml](rust-toolchain.toml) 固定开发工具链和组件，最低支持 Rust 1.96.0。

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo check --workspace --all-targets --frozen
cargo clippy --workspace --all-targets --frozen -- -D warnings
cargo test --workspace --frozen
cargo doc --workspace --no-deps --frozen
```

工具链和锁定的依赖缓存完成后，检查与测试可离线运行，无需数据库、SSH 主机或 DN7 服务。[CI](.github/workflows/ci.yml) 覆盖 macOS 和 Linux，分别使用固定开发版本与 Rust 1.96.0。若要在本地验证最低版本，可运行 `rustup toolchain install 1.96.0 --profile minimal`，再执行 `cargo +1.96.0 test --workspace --frozen`。

安装 Node 24 后，先执行一次 `npm --prefix contracts/v1 ci --ignore-scripts --no-fund --no-audit` 安装测试依赖。随后可运行 `sh contracts/v1/test-interop.sh`，用[共享样例](contracts/v1/fixtures)离线验证 Rust → TypeScript → Rust 的双向转换。[V1 验收检查](contracts/v1/README.zh-CN.md#验收检查)还包含生成的 Schema 和四组 P0 场景。Cargo 的 `schema` 功能默认关闭。

## 依赖检查

CI 安装[检查脚本](scripts/audit.py)固定版本的 cargo-deny，刷新 RustSec 公告库，再离线执行[共享策略](scripts/deny.toml)。检查范围涵盖整个工作区、开发依赖和平台特有依赖。完成联网准备并安装固定版本工具后，可在本地执行以下命令。常规离线构建无需安装审查工具和公告库。

```sh
cargo deny --workspace --all-features --locked --config scripts/deny.toml fetch db
python3 -B scripts/audit.py
```

存在漏洞、不健全、已撤回或新增停止维护的依赖，以及未批准的来源或许可证均会阻止通过。目前仅当 chrono 0.4.46 的唯一直系使用者是冻结的 dn7-types 0.1.0 时，[RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) 持续显示为警告。替换时须保留 V1 源码基准与时间戳规范。检查结果保留全部公告，许可证清单适用于第三方包，未发布的 DN7 包单独评估。

## 相关项目

[DN7 Server](https://github.com/Digital-Network-7/DN7-Server/blob/main/README.zh-CN.md) · [DN7 Relay](https://github.com/Digital-Network-7/DN7-Relay/blob/main/README.zh-CN.md) · [DN7 Agent](https://github.com/Digital-Network-7/DN7-Agent/blob/main/README.zh-CN.md)

[查看全部项目](https://github.com/Digital-Network-7/.github/blob/main/profile/README.zh-CN.md) · [提交问题或建议](https://github.com/Digital-Network-7/DN7-Core/issues)
