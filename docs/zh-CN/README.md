# 文档地图

[English](../README.md) · [项目首页](../../README.zh-CN.md)

- [安装 chat](install.md) 介绍客户端、服务端的原生程序包选择与校验。
- [客户端指南](client.md)介绍注册、多账号、附件、身份核验和恢复。
- [部署指南](deploy.md)涵盖 Docker Compose、systemd、NGINX 和备份。
- [开发指南](development.md)介绍构建、验证和 GitHub Actions。

项目通用规则见[代理指引](../../AGENTS.md)。目录或工作流程改变时，请同步更新本页。

| 位置 | 用途 |
| --- | --- |
| [`specs/`](specs/) | 通过[规格模板](specs/TEMPLATE.md)定义行为、范围和验收标准。 |
| [`plans/`](plans/) | 通过[计划模板](plans/TEMPLATE.md)记录步骤、检查和剩余事项。 |
| [`adrs/`](adrs/README.md) | 查阅架构决策，或用[决策模板](adrs/TEMPLATE.md)记录新选择。 |
| [`releases.md`](releases.md) | 遵守 Git、版本审批和推送规则。 |
| [更新日志](../../CHANGELOG.zh-CN.md) | 在[尚未发布](../../CHANGELOG.zh-CN.md#尚未发布)下记录重要变更。 |

## 加密即时通信

- [首版客户端和服务端](specs/messaging.md)包含面向用户的行为和验收标准。
- [消息协议设计](specs/protocol.md)说明信任边界、密钥分发和历史恢复。
- [首版实施计划](plans/messaging.md)记录原始阶段成果和验证情况。
- [终端注册登录和附件](plans/terminal.md)记录注册、文件分享、终端交互和截图进展。
- [原件预览与跨平台发布](plans/reader.md)记录附件阅读器和各平台程序包的进展。
- [消息操作与终端设计](plans/interaction.md)记录选择、加密引用、本地登出、Markdown 与主题。
- [实现与测试审查](plans/review.md)记录问题、改进和保留的检查。
- [消息延迟与已读回执](plans/latency.md)记录模拟公网测量和异步收发。
- [本机登录、附件和个人资料](plans/local-sessions.md)记录登录策略、附件缓存和头像功能。

## 实施变更

1. **开始前**，阅读相关文档并检查实现。尽量复用现有文档，小修正只需编辑受影响的文件。
2. **工作中**，在规格中记录约定行为，通过 ADR 保存重要架构决策。对于多步任务，及时更新进度和阻碍，并维护更新日志。
3. **每个检查点**，执行相关检查，记录结果并对照验收标准。若有未完成工作，请留下下一步和验证缺口。

## 新建文档

复制相应的 `TEMPLATE.md`，将提示替换为正文并删除无关章节。使用简短、有明确含义的文件名，例如 `specs/csv-export.md` 或 `plans/csv-export.md`。请遵循 [ADR 编号规则](adrs/README.md)。

用相对链接关联文档。每项事实尽量只在一处维护，让计划引用规格，避免重复。
