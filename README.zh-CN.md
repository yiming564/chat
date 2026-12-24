<div align="center">

# chat

**自托管的端到端加密终端即时通信工具。**

[![构建与发布](https://github.com/yiming564/chat/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/yiming564/chat/actions/workflows/ci.yml)
[![AGPL v3](https://img.shields.io/badge/license-AGPL--3.0--only-675cbb)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-efb191?style=flat)](Cargo.toml)
[![PostgreSQL 18+](https://img.shields.io/badge/PostgreSQL-18%2B-46769e)](crates/chatd/schema.sql)
[![Valkey 9](https://img.shields.io/badge/Valkey-9-177e80)](compose.yaml)

[English](README.md) · **简体中文**

[本地体验](#本地体验) · [客户端指南](docs/zh-CN/client.md) · [部署](docs/zh-CN/deploy.md) · [协议](docs/zh-CN/specs/protocol.md)

</div>

![chat 终端界面中的群聊、两条未读私信和一个待确认的请求](docs/assets/terminal.svg)

> [!WARNING]
> **实验版本，尚未经独立安全审计。** 请使用测试账号和非敏感数据。自定义混合密码协议仍需独立审查。拿到账户密码的人可以恢复服务端保存的历史。忘记唯一的密码后，管理员也无法帮你重置。

## 能做什么

- **直接在终端收发消息。** 运行 `chat` 进入 TUI，也可用同一个程序编写脚本。WebSocket 负责通知更新，HTTP 传输 CBOR 消息。
- **决定是否接收私聊。** 用区分大小写的 `@username` 查找用户，查看公开昵称并核验指纹。接受请求前不会显示正文。
- **用统一的房间模型聊天。** 私聊和群聊共用同一条加密路径。每群最多 2,000 个账号，每条纯文本最多 1 MiB，以 UTF-8 字节数计。
- **更换设备。** 由旧设备批准新设备、撤销丢失的设备，或通过密码恢复账号。服务端保留端到端加密的历史，包括离线期间发给你的消息。

## 本地体验

准备 Linux、带新版 Compose 的 Docker Engine 25+、OpenSSL、当前稳定版 Rust 和 C 编译工具链。在仓库根目录执行以下命令。这个示例在本地构建服务端，所有服务都只监听回环地址。

```sh
sh deploy/init-env.sh
export CHATD_IMAGE=chatd:local
docker build -t "$CHATD_IMAGE" .
docker compose up -d --wait
cargo build --locked -p chat
export PATH="$PWD/target/debug:$PATH"
```

为两名用户预留账号。每条命令输出一个 24 小时内有效的一次性激活码，请通过私密渠道分别交给对应用户。

```sh
docker compose exec chatd chatd register maya
docker compose exec chatd chatd register ren
```

本地演示时，请在仓库根目录打开两个终端。按提示输入新的账户密码和激活码。

| 终端 A | 终端 B |
| --- | --- |
| `export CHAT_DIR="$HOME/.local/share/chat-maya"` | `export CHAT_DIR="$HOME/.local/share/chat-ren"` |
| `./target/debug/chat activate maya --display-name Maya` | `./target/debug/chat activate ren --display-name Ren` |
| `./target/debug/chat` | `./target/debug/chat` |
| 输入 `/dm ren` 并回车，然后发出首条消息。 | 按 Tab 选中请求，输入 `/accept` 阅读消息，或输入 `/block` 屏蔽。 |

按 **F1** 查看命令，**PgUp** 翻阅历史，**Ctrl+C** 退出。`docker compose down` 会停止服务并保留数据库。请保管好 `.env` 和 PostgreSQL 数据卷。

## 消息如何传输

| 层次 | 设计 |
| --- | --- |
| 账号 | 客户端生成根密钥，签名设备记录，使用 Argon2id 密码槽封装 256 位主密钥 |
| 设备间控制消息 | 每个房间独立使用基于 X-Wing 的 KEM 双棘轮，配合带签名的一次性预密钥和备用预密钥 |
| 聊天消息 | Sender Keys、AES-256-GCM，每条消息同时使用 Ed25519 和 ML-DSA-65 签名 |
| 历史 | 正文只加密一次，逐条封装消息密钥，每个发送周期按账号分发归档访问权 |
| 传输 | 反向代理提供使用 X25519MLKEM768 的 TLS 1.3。仅回环网络可使用明文 HTTP 和 WS |
| 服务端 | `chatd`、以 UUIDv7 作主键的 PostgreSQL 18+ 和保存临时状态的 Valkey 9 |

服务端能看到成员关系、公开名称、路由信息、时间和密文长度。长期备份会削弱归档消息的前向保密性。试用恢复功能前，请阅读[威胁模型](docs/zh-CN/specs/protocol.md#威胁模型)。

## 运行和参与开发

| 目标 | 入口 |
| --- | --- |
| 脚本收发、设备管理和联系人核验 | [客户端指南](docs/zh-CN/client.md) |
| 运行 [GHCR 镜像](https://github.com/yiming564/chat/pkgs/container/chatd)、配置 HTTPS 或使用 systemd | [部署指南](docs/zh-CN/deploy.md) |
| 理解密钥流程、消息开销和信任决策 | [协议](docs/zh-CN/specs/protocol.md) · [架构决策](docs/zh-CN/adrs/README.md) |
| 构建、测试和审阅实现 | [开发指南](docs/zh-CN/development.md) · [文档地图](docs/zh-CN/README.md) · [更新日志](CHANGELOG.zh-CN.md) |

当前客户端面向 Linux 终端。浏览器注册、Web 和桌面客户端以及富文本留待后续版本。1.0 之前接口和存储格式可能变化。

## 许可证

[GNU Affero 通用公共许可证第 3 版](LICENSE) · `AGPL-3.0-only`
