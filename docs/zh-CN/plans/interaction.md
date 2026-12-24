# 消息操作与终端设计

[English](../../plans/interaction.md)

## 目标

为[聊天客户端](../specs/messaging.md)提供键鼠均可操作的消息选择功能。加密引用关系，保护待确认的私聊，明确本机移除账号的影响。

## 步骤

- [x] 加入加密回复和仅发送者可用的撤回。验证后在同一房间解析引用，历史恢复时同样处理。已撤回消息保留占位符，服务端保留原密文和附件。
- [x] 在会话内和账号选择页提供需确认的本机登出。区分锁定、登出和远程设备撤销。
- [x] Tab 专用于补全。TUI 用户参数强制 `@username`，仅在本地补全已知用户。命令行用户名保持不变。
- [x] 实现两行房间摘要、提及样式、悬停、选择、复制和右键菜单。第二次点击仅打开附件。
- [x] 采用语义化配色和仅保留本地的 TUI 主题编辑器。改进 Markdown 列表、折行、任务、引用、表格、链接和代码块。
- [x] [审查所有 crate、部署和测试](review.md)。精简重复工作，针对变化的交互补充检查。

## 验证

基线为 `v0.3.1`。复用未受影响的容量、部署和发布检查，按进度记录针对本次改动的检查。

- 消息定向测试覆盖规范引用、拒绝嵌套和 1 MiB 回复边界。`python3 tests/integration.py --actions` 已通过不同收件箱编号、账号归属、归档恢复、撤回后附件访问和指定本机账号登出检查。
- `--terminal-only` 已在真实伪终端中通过登录、锁定、两处登出、命令、提及、跨行选择、剪贴板字节、回复、撤回、阅读器和图片协议检查。用已发布的 0.3.1 二进制运行 `--upgrade-from`，相同账号目录与数据库升级后双向收发正常。
- 默认配色切换为 Dusk，重新生成 96 × 22 终端 SVG。文档定向测试覆盖列表结构、Unicode 链接悬停、悬挂缩进、转义、代码、表格和源码模式。独立编辑器留在本地，不进入 Git。Markdown 页将真实文件传入客户端使用的同一个 `chat-terminal` 库。已验证四套中英文预览、自选文件、表格调色与五种提示块。窄终端中客户端会分组显示表格列。真实伪终端已验证加粗外框与表头线、任务与列表标记，以及撤回图片后阅读器和消息区同步清除预览。

## 设计参考

[Codex](https://github.com/openai/codex/blob/main/codex-rs/tui/src/markdown_render.rs)将结构缩进、标记与行内样式分开处理。[Glow](https://github.com/charmbracelet/glow/blob/main/ui/pager.go)把可用宽度传给 [Glamour](https://github.com/charmbracelet/glamour/blob/main/styles/styles.go)。本项目在 Rust 解析器和本地语法高亮上应用这些思路。可编辑的颜色角色参考 [shadcn/ui](https://ui.shadcn.com/docs/theming)。
