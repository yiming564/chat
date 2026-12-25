# 开发指南

[文档地图](README.md) · [English](../development.md)

## 工作区

| 包 | 职责 |
| --- | --- |
| [chat-protocol](../../crates/protocol/src/lib.rs) | 确定性 CBOR、密码库适配、签名状态转换、棘轮、包含证明和消息加密 |
| [chat-client](../../crates/client/src/lib.rs) | 传输策略、设备状态、持久化发件箱、信任、发送和同步 |
| [chat-terminal](../../crates/terminal/src/lib.rs) | 语言环境、配色、安全文本、按列折行和可独立调用的文档渲染器 |
| [chat](../../crates/chat/src/main.rs) | Clap 命令和异步 Ratatui 界面 |
| [chatd](../../crates/chatd/src/main.rs) | 账号管理、HTTP 和 WS 端点、PostgreSQL 事务和 Valkey 会话 |

使用 Linux、Rust 2024、原生 C 构建工具链和 Python 3。CI 在[工作流](../../.github/workflows/ci.yml)中固定了测试过的 Rust 版本。保持 `Cargo.lock` 纳入版本管理。使用带 Compose 的 Docker 提供临时测试服务。校验临时安装目录中的 unit 需要系统提供 `systemd-analyze`。无需图形界面或安装系统服务。

## 本地检查

只运行与改动相关的检查，复用仍然有效的本地和 CI 结果。在干净的检出目录根部执行。测试会绑定临时回环端口，使用随机账号密码，结束后清理自己的容器和数据卷。不会复用运维人员的 Compose 项目。

```sh
python3 tests/docs.py
python3 tests/packages.py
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

[Compose 测试](../../tests/deploy.py)会启动内置服务，检查分别配置[宿主机 DSN](deploy.md#使用宿主机服务) 后的服务列表和依赖关系，再用只运行 `chatd` 的第二个 Compose 项目验证备份恢复。两个项目共用临时服务实例，分别使用独立的 PostgreSQL 数据库和 Valkey 库号。

使用 `--actions` 检查回复可见性、撤回与本机登出，使用 `--interactions` 检查手势和预览。使用 `--sessions` 验证会话期限和在线踢出，用 `--avatars` 检查资料签名更新与两列头像显示。使用 `--onboarding`、`--terminal-only`、`--server-only` 或 `--files` 缩小[联调套件](../../tests/integration.py)的范围。终端测试使用真实二进制和伪终端，协商图形能力，检查 Kitty 像素与占位、iTerm2 和 Sixel 序列以及 Unicode 降级。SMTP 邮件投递至临时回环收件箱。结果和限制见[验证记录](plans/terminal.md#验证)。

使用 `--wan-checks` 验证限速、请求阻塞、并发发送和已读回执。CI 只做一次热发送，不使用耗时阈值。另见[链路配置和测量结果](plans/latency.md)。

以下额外检查在 CI 之外单独运行。升级测试需要在独立目录提供两个旧版二进制。测试会创建临时 0.1.0 数据库，发送消息后执行迁移并验证账号身份保持不变，新客户端不会读取旧设备密钥文件。使用 0.2 至 0.5 程序时，测试会迁移并重新打开已有账号目录，读取旧图片，确认仅凭设备签名无法登录，再升级通信双方并验证双向收发。

```sh
cargo build --workspace --release --locked
python3 tests/integration.py --bin-dir target/release --capacity
python3 tests/integration.py --bin-dir target/release --large
python3 tests/integration.py --bin-dir target/release --upgrade-from /path/to/v0.1.0/bin
python3 tests/integration.py --bin-dir target/release --upgrade-from /path/to/v0.5.0/bin
```

常规套件中的[协议容量测试](../../crates/protocol/tests/capacity.rs)逐个验证所有接收者能解密同一条消息。完整 `--capacity` 测试通过邮箱验证注册 2,001 个账号，将 2,000 个账号加入同一房间并检查超员拒绝。两条实际消息共享一个周期，生成 4,000 条有序投递。延迟同步的客户端会验证全部历史。测试约需十分钟，衡量顺序注册和分发能力，未模拟并发登录。

`--large` 需要 Python 3.11 以上版本和数 GiB 可用磁盘与内存，供加密上传、下载和临时 PostgreSQL 存储使用。测试会拒绝超过默认上限 1 字节的文件，将 1 GiB 分 512 块传输，测量最大请求体并比对原件和下载件的 SHA-256 摘要。

## 更新界面

界面文案维护英文和简体中文两个版本。CLI 和 TUI 共用[语言环境工具](../../crates/chat/src/i18n.rs)，保持命令关键字和脚本输出稳定。

[终端预览](../assets/terminal.svg)来自使用虚构数据的 [Ratatui 测试画面](../../crates/chat/src/tui/preview.rs)。渲染器在固定网格中放置 DejaVu Sans Mono 字形轮廓，并嵌入[字体许可证](../assets/DejaVu-LICENSE.txt)。请保持等比缩放。有意调整界面后，重新生成 SVG 并检查差异。

```sh
UPDATE_TERMINAL_PREVIEW=1 cargo test --locked -p chat terminal_preview
```

英文文档和 `docs/zh-CN` 中的译文需要同步维护。根目录的译文使用 `.zh-CN.md` 后缀。文档检查涵盖相对链接、锚点、语言切换和可执行示例。修改版本或发布前请阅读[发布流程](releases.md)。

## 镜像发布

托管的 Ubuntu runner 还会使用 `/opt` 中的临时目录和 `/run/systemd/system` 下的临时测试单元，启动、重启和停止服务。与提供的 unit 相比，只替换了二进制和环境文件路径。测试结束后会清理临时文件。

[GitHub 工作流](../../.github/workflows/ci.yml)处理目标为 `main` 的拉取请求和推送至 `main` 的提交。工作流构建一份 Linux amd64 服务端镜像，用它执行终端、代理和 Compose 测试。只有向原仓库的 `main` 推送后，已测试的镜像才能传给发布任务。该任务使用具有包写入权限的[仓库 GitHub 令牌访问 GHCR](https://docs.github.com/en/actions/tutorials/publish-packages/publish-docker-images)。请勿在仓库保存个人令牌。

发布标签为 `ghcr.io/yiming564/chatd:sha-<完整提交号>` 和 `ghcr.io/yiming564/chatd:latest`。工作流会重新拉取这两个标签，核对镜像 ID，并执行 `chatd --version`。[软件包可见性](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#pushing-container-images)与代码仓库可见性分开设置。

## 原生程序包和 GitHub Releases

CI 构建官方独立程序包时启用 `chat/official-release` Cargo 特性。发行版打包时请保持该特性关闭，让用户主动启用自动检查。[ADR-0012](adrs/0012-client-updates.md) 说明信任边界。可选的联网测试会将当前官方客户端下载并校验到临时目录，不运行下载的程序。

```sh
cargo test -p chat --locked update::tests::public_archive -- --ignored
```

[构建矩阵](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)在 Ubuntu 24.04 x64 和 ARM64、macOS 15（Apple 芯片）、Windows Server 2025 x64 MSVC 上测试并构建工作区。Linux 联调任务执行一次 2,000 人协议分发测试。各原生构建机运行发行模式的单元测试，再从压缩包中读取两个发行程序，检查可执行文件头、架构、版本、客户端双语帮助以及空账号目录。Windows 使用 ZIP，Linux 与 macOS 使用保留可执行权限的 gzip 压缩 tar 包。

在使用原生 Rust 工具链的 Linux x64 主机上，可在仓库根目录运行以下命令测试打包。

```sh
cargo build --locked --release --workspace --bins --examples
python3 scripts/package.py build target/packages --platform linux-x86_64
python3 scripts/release.py
```

[打包程序](../../scripts/package.py)要求主机与目标平台匹配。其他可用名称为 `linux-aarch64`、`macos-aarch64` 和 `windows-x86_64`。最后一条命令仅预览两份更新日志中对应版本的发布说明，不会发布。

发布获批版本时，镜像任务等待 Linux 联调及全部原生构建通过。[Release 任务](../../scripts/release.py)仅在推送到原仓库 `main` 时可写入仓库内容。它检查标签、生成 `SHA256SUMS` 并上传至[草稿版本](https://cli.github.com/manual/gh_release_create)，回读文件并与测试产物逐一核对，通过后再公开。程序包内容与校验方式见[安装 chat](install.md)。
