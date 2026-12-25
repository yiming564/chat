<div align="center">

# chat

**自托管的端到端加密终端即时通信工具。**

[![构建与发布](https://github.com/yiming564/chat/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/yiming564/chat/actions/workflows/ci.yml)
[![最新版本](https://img.shields.io/github/v/release/yiming564/chat?label=download&color=199c85)](https://github.com/yiming564/chat/releases/latest)
[![AGPL v3](https://img.shields.io/badge/license-AGPL--3.0--only-675cbb)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-efb191?style=flat)](Cargo.toml)
[![PostgreSQL 18+](https://img.shields.io/badge/PostgreSQL-18%2B-46769e)](crates/chatd/schema.sql)
[![Valkey 9](https://img.shields.io/badge/Valkey-9-177e80)](compose.yaml)

[English](README.md) · **简体中文**

[下载](docs/zh-CN/install.md) · [本地体验](#本地体验) · [客户端指南](docs/zh-CN/client.md) · [部署](docs/zh-CN/deploy.md) · [协议](docs/zh-CN/specs/protocol.md)

</div>

![chat 终端界面中的群聊、两条未读私信和一个待确认的请求](docs/assets/terminal.svg)

> [!WARNING]
> **实验版本，尚未经独立安全审计。** 请使用测试账号和非敏感数据。自定义混合密码协议仍需独立审查。拿到账户密码的人可以恢复服务端保存的历史。忘记唯一的密码后，管理员也无法帮你重置。

**[下载最新版本](https://github.com/yiming564/chat/releases/latest)**，支持 Windows x64、macOS（Apple 芯片）、Linux x64 或 ARM64。终端客户端选 `chat`，服务端选 `chatd`。[校验程序包并连接](docs/zh-CN/install.md)。

**从 0.5 或更早版本升级**需同时更新 `chatd` 和 `chat`。各台设备首次输入密码后会升级本机档案。请先阅读[升级指南](docs/zh-CN/deploy.md#备份与升级)。

## 能做什么

- **打开终端即可开始。** 运行 `chat` 注册、登录或选择账号。界面跟随终端语言环境，支持英文和简体中文。可用 `/avatar PATH` 设置公开头像。
- **在房间里聊天。** 查看私聊内容前可选择接受或屏蔽。群组最多容纳 2,000 个账号，含群主。每条消息都显示本地时间。
- **同步时继续聊天。** 排队的消息立即显示。✓ 表示服务端已确认，✓✓ 表示至少一名其他账号已读。[了解已读回执和重试](docs/zh-CN/client.md#投递与阅读)。
- **分享文件和图片。** 拖入文件，检查目标房间并确认。附件按 2 MiB 分块加密上传，默认上限 1 GiB。客户端自动检测 Kitty、iTerm2 和 Sixel，支持内嵌图片预览。
- **在终端内阅读附件。** 选中图片后再次单击，按窗口大小查看校验后的原图。源代码支持语法高亮，Markdown 可以在排版和源码之间切换。重复打开和另存会复用本机加密缓存。
- **多账号、多设备。** 不同账号可以同时在线。切换账号和重启会保留[在线免密登录](docs/zh-CN/client.md#免密登录)。新设备用区分大小写的用户名和密码登录即可恢复加密历史，其他设备无需在线。
- **用脚本操作。** 同一个二进制提供收发消息、保存附件、管理设备和核验指纹的 CLI 命令。
- **确认后再安装更新。** 官方客户端后台下载稳定版，使用 [`/update`](docs/zh-CN/install.md#更新-chat) 查看版本和 SHA-256。

## 本地体验

在私有 Linux 开发机上准备 Docker Engine 25+、新版 Compose、OpenSSL、Python 3、Rust 和 C 工具链。从新检出的仓库根目录开始。示例中的所有服务均监听回环地址，测试验证码只在本地显示，不会向互联网发送邮件。

示例默认用容器运行 PostgreSQL 和 Valkey。如需连接[宿主机服务](docs/zh-CN/deploy.md#使用宿主机服务)，请在启动 Compose 前在 `.env` 中设置 `CHAT_DATABASE_URL`、`CHAT_VALKEY_URL` 中的一项或两项。

### 1. 启动服务端和测试收件箱

```sh
sh deploy/init-env.sh
export CHATD_IMAGE=chatd:local
export CHAT_REGISTRATION=open
export CHAT_SMTP_HOST=127.0.0.1 CHAT_SMTP_PORT=1025
export CHAT_SMTP_SECURITY=plain CHAT_SMTP_FROM=chat@example.test
docker build -t "$CHATD_IMAGE" .
docker compose up -d --wait
cargo build --locked -p chat
python3 tests/smtp_fixture.py --demo 1025
```

保持收件箱运行，它只接受 `example.test` 域名下的测试地址。使用真实邮件服务时，参阅 [SMTP 和邀请码配置](docs/zh-CN/deploy.md#注册与邮件)。默认使用邀请制，只有管理员可以执行 `chatd invite`。

### 2. 再打开两个终端

分别在同一仓库根目录运行 `./target/debug/chat`。在登录页选择**注册**或按 **F2**。填写不同的测试邮箱，邀请码留空。查看收件箱中的六位验证码，完成验证后再填写用户名、显示名称和密码。

| 终端 A | 终端 B |
| --- | --- |
| 用 `maya@example.test` 注册 `maya` | 用 `ren@example.test` 注册 `ren` |
| 输入 `/dm @ren`，发送一条消息 | 选中请求，点击 `/accept` |
| 拖入图片并确认 | 右键点击附件，选择**另存为** |

输入 `/` 查看命令，输入 `@` 查看用户，按 **Tab** 补全。拖选文字后按 **Ctrl+C** 复制，右键可回复或撤回。按 **F1** 查看帮助，**F2** 切换账号，`/lock` 锁定本机账号，**F3** 打开阅读器，**F4** 切换图片显示模式。拖动房间分隔线可调整侧栏宽度。可通过 `CHAT_LANG=zh-CN` 或 `CHAT_LANG=en` 覆盖终端语言。

### 3. 停止示例

在两个客户端中分别按 **Ctrl+D**，在测试收件箱中按 **Ctrl+C**。运行 `docker compose down` 停止服务。若要保留账号，请保存 `.env` 和 PostgreSQL 数据卷。示例中导出的环境变量仅在当前 shell 生效。

## 消息如何传输

| 层次 | 设计 |
| --- | --- |
| 账号 | 客户端生成根密钥，签名设备记录，使用 Argon2id 密码槽封装 256 位主密钥 |
| 设备间控制消息 | 每个房间独立使用基于 X-Wing 的 KEM 双棘轮，配合带签名的一次性预密钥和备用预密钥 |
| 聊天消息 | Sender Keys、AES-256-GCM，每条消息同时使用 Ed25519 和 ML-DSA-65 签名 |
| 历史 | 正文只加密一次，逐条封装消息密钥，每个发送周期按账号分发归档访问权 |
| 传输 | 反向代理提供使用 X25519MLKEM768 的 TLS 1.3。仅回环网络可使用明文 HTTP 和 WS |
| 服务端 | `chatd`、以 UUIDv7 作主键的 PostgreSQL 18+ 和保存临时状态的 Valkey 9 |

服务端能看到注册邮箱、成员关系、公开名称、路由信息、时间和密文长度，也知道消息是否带附件及其大小。文件名、预览及内容保持加密。长期备份会削弱归档消息的前向保密性。试用恢复功能前，请阅读[威胁模型](docs/zh-CN/specs/protocol.md#威胁模型)。

## 运行和参与开发

| 目标 | 入口 |
| --- | --- |
| 脚本收发、设备管理和联系人核验 | [客户端指南](docs/zh-CN/client.md) |
| 运行 [GHCR 镜像](https://github.com/yiming564/chat/pkgs/container/chatd)、配置 HTTPS 或使用 systemd | [部署指南](docs/zh-CN/deploy.md) |
| 理解密钥流程、消息开销和信任决策 | [协议](docs/zh-CN/specs/protocol.md) · [架构决策](docs/zh-CN/adrs/README.md) |
| 构建、测试和审阅实现 | [开发指南](docs/zh-CN/development.md) · [文档地图](docs/zh-CN/README.md) · [更新日志](CHANGELOG.zh-CN.md) |

浏览器注册、Web 和桌面客户端以及富文本消息留待后续版本。1.0 之前接口和存储格式可能变化。

## 许可证

[GNU Affero 通用公共许可证第 3 版](LICENSE) · `AGPL-3.0-only`
