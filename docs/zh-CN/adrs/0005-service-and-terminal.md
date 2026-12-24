# ADR-0005 — 服务端和终端技术栈

[English](../../adrs/0005-service-and-terminal.md)

- **决策日期** 2026-12-24
- **取代** 无

## 背景

[即时通信应用](../specs/messaging.md)需要能自托管于单个域名的服务端、交互式终端，以及通过脚本调用同一协议的方式。

## 决策

采用 Rust 2024 Cargo 工作区。使用 Tokio、Axum、SQLx 与 PostgreSQL 18 或更高版本、redis-rs 与 Valkey 9，以及字段显式编号的 minicbor。强制使用 UUIDv7 主键。权威数据和按账号有序的投递保存在 PostgreSQL。Valkey 存储临时挑战、短会话、配对和限速信息。通过分页 HTTP 请求同步。TUI 还监听 [WebSocket](https://www.rfc-editor.org/rfc/rfc6455.html) 通知，重连后主动拉取。

`chatd` 仅监听回环地址，在外部 [NGINX TLS 代理](https://nginx.org/en/docs/http/ngx_http_ssl_module.html#ssl_ecdh_curve)后运行。提供基于 [Linux 主机网络](https://docs.docker.com/engine/network/drivers/host/)的 Docker 部署和 systemd 服务单元。HTTPS 和 WSS 使用 rustls，仅允许 TLS 1.3 和 X25519MLKEM768。支持常规 CA 证书和私有信任根。明文 HTTP 和 WS 仅限回环。禁用重定向和对回环流量的隐式代理。

无子命令运行 `chat` 时打开 Ratatui 和 Crossterm 终端界面。用 Clap 处理激活、设备管理、恢复和脚本化收发。两种模式共享同一个客户端状态机。仓库内容和界面文字以英文为主，面向人的文档同时维护简体中文译本。

## 备选方案

曾考虑只使用 HTTP 长轮询。持久的通知连接使 TUI 可以等待更新，减少空闲轮询。若正文也通过 WebSocket 传输，需要维护两条投递路径。拆分出另一个客户端程序会增加部署工作，并可能导致状态管理不一致。将容器绑定在所有网络接口上会把明文监听端口暴露到回环网络之外。

## 后果

反向代理须支持混合密钥交换和 WebSocket 升级。使用常规证书时 TLS 身份认证可采用传统算法，应用身份仍要求双签。主机网络需要运维人员管理端口冲突。Valkey 重启会使短期会话失效，已提交消息和账号状态仍保留在 PostgreSQL。
