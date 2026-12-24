# 开发指南

[文档地图](README.md) · [English](../development.md)

## 工作区

| 包 | 职责 |
| --- | --- |
| [chat-protocol](../../crates/protocol/src/lib.rs) | 确定性 CBOR、密码库适配、签名状态转换、棘轮、包含证明和消息加密 |
| [chat-client](../../crates/client/src/lib.rs) | 传输策略、设备状态、持久化发件箱、信任、发送和同步 |
| [chat](../../crates/chat/src/main.rs) | Clap 命令和异步 Ratatui 界面 |
| [chatd](../../crates/chatd/src/main.rs) | 账号管理、HTTP 和 WS 端点、PostgreSQL 事务和 Valkey 会话 |

使用 Linux、Rust 2024、原生 C 构建工具链和 Python 3。CI 在[工作流](../../.github/workflows/ci.yml)中固定了测试过的 Rust 版本。保持 `Cargo.lock` 纳入版本管理。使用带 Compose 的 Docker 提供临时测试服务。校验临时安装目录中的 unit 需要系统提供 `systemd-analyze`。无需图形界面或安装系统服务。

## 本地检查

在干净的检出目录根部执行。测试会绑定临时回环端口，使用随机账号密码，结束后清理自己的容器和数据卷。不会复用运维人员的 Compose 项目。

```sh
python3 tests/docs.py
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
python3 tests/integration.py
docker build --provenance=false -t chatd:local .
python3 tests/integration.py --image chatd:local --nginx-image nginx:stable-trixie
python3 tests/integration.py --image chatd:local --deployment
```

`--native` 使用本机已有的 PostgreSQL 和 Valkey。`--tls` 使用本地支持混合 TLS 的 NGINX。部署测试需要本机已有 PostgreSQL 18 Alpine 和 Valkey 9 Alpine 镜像，前面的联调命令会按需下载。执行 `cargo build --workspace --release --locked` 后，可用 `--bin-dir target/release` 选择优化构建。

[协议容量测试](../../crates/protocol/tests/capacity.rs)在人数上限生成分发材料，逐个验证所有接收者能解密同一条消息。用 `python3 tests/integration.py --capacity` 执行完整服务测试。按正常激活速率创建 2,001 个独立账号，将 2,000 个账号加入带签名的房间，验证超出上限的成员被拒绝。发送两条实际消息，共享一个周期，生成 4,000 条有序投递。延迟同步的客户端验证全部历史。该测试约需十分钟，在 CI 外单独运行。衡量的是顺序注册和分发能力，未模拟并发登录。[联调套件](../../tests/integration.py)使用真实客户端、数据库和伪终端，并检查故障恢复。具体结果和限制见[验证记录](plans/messaging.md#验证记录)。

## 更新界面

[终端预览](../assets/terminal.svg)使用虚构数据确定性渲染。有意调整界面后，重新生成 SVG 并检查差异。

```sh
UPDATE_TERMINAL_PREVIEW=1 cargo test --locked -p chat terminal_preview
```

英文文档和 `docs/zh-CN` 中的译文需要同步维护。根目录的译文使用 `.zh-CN.md` 后缀。文档检查涵盖相对链接、锚点、语言切换和可执行示例。修改版本或发布前请阅读[发布流程](releases.md)。

## 镜像发布

托管的 Ubuntu runner 还会使用 `/opt` 中的临时目录和 `/run/systemd/system` 下的临时测试单元，启动、重启和停止服务。与提供的 unit 相比，只替换了二进制和环境文件路径。测试结束后会清理临时文件。

[GitHub 工作流](../../.github/workflows/ci.yml)处理目标为 `main` 的拉取请求和推送至 `main` 的提交。工作流构建一份 Linux amd64 服务端镜像，用它执行终端、代理和 Compose 测试。只有向原仓库的 `main` 推送后，已测试的镜像才能传给发布任务。该任务使用具有包写入权限的[仓库 GitHub 令牌访问 GHCR](https://docs.github.com/en/actions/tutorials/publish-packages/publish-docker-images)。请勿在仓库保存个人令牌。

发布标签为 `ghcr.io/yiming564/chatd:sha-<完整提交号>` 和 `ghcr.io/yiming564/chatd:latest`。工作流会重新拉取这两个标签，核对镜像 ID，并执行 `chatd --version`。[软件包可见性](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#pushing-container-images)与代码仓库可见性分开设置。
