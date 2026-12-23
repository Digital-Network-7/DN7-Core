<p align="center">
  <a href="https://github.com/Digital-Network-7/.github/blob/main/profile/README.zh-CN.md"><img src="https://raw.githubusercontent.com/Digital-Network-7/.github/main/profile/assets/DN7.svg" alt="DN7" width="72" height="72"></a>
</p>
<h1 align="center">DN7 Core · Rust 公共库</h1>
<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

DN7 Core 是供 DN7 Server、DN7 Relay 和 DN7 Agent 共用的 Rust 库集合。三个程序将使用同一套协议定义和数据类型来收发消息。

> 当前处于规划阶段。下列功能是首阶段的设计目标，尚未发布 Rust 库。

## 首阶段计划

- 为设备配对、心跳、会话授权和用量上报定义带版本号的消息格式。
- 统一设备标识、中继节点状态和协议错误等 Rust 数据类型。
- 提供消息分帧、编码和解码的公共实现。

## 如何使用这些库

以设备心跳为例，DN7 Agent 和 DN7 Server 将依据同一份消息定义发送和解析心跳。各程序按版本引用这个 Cargo 工作区中的库，DN7 Core 无需单独部署。

## 相关项目

[DN7 Server](https://github.com/Digital-Network-7/DN7-Server/blob/main/README.zh-CN.md) · [DN7 Relay](https://github.com/Digital-Network-7/DN7-Relay/blob/main/README.zh-CN.md) · [DN7 Agent](https://github.com/Digital-Network-7/DN7-Agent/blob/main/README.zh-CN.md)

[查看全部项目](https://github.com/Digital-Network-7/.github/blob/main/profile/README.zh-CN.md) · [提交问题或建议](https://github.com/Digital-Network-7/DN7-Core/issues)
