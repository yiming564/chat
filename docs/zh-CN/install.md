# 安装 chat

[English](../install.md)

在 [GitHub Releases](https://github.com/yiming564/chat/releases/latest) 下载与机器匹配的压缩包。终端客户端与命令行工具使用 `chat`，服务端使用 `chatd`。两者分别下载。

| 系统 | 处理器 | 文件名结尾 |
| --- | --- | --- |
| Windows | Intel 或 AMD x64 | `windows-x86_64.zip` |
| macOS | Apple 芯片 | `macos-aarch64.tar.gz` |
| macOS | Intel | `macos-x86_64.tar.gz` |
| Linux | Intel 或 AMD x64 | `linux-x86_64.tar.gz` |
| Linux | ARM64 | `linux-aarch64.tar.gz` |

## 校验和解压

从同一版本下载 `SHA256SUMS`。打开压缩包前，请对照相同文件名检查 SHA-256。将下表里的 `ARCHIVE` 替换成实际文件名。

| 平台 | 命令 |
| --- | --- |
| Windows PowerShell | `Get-FileHash -Algorithm SHA256 .\ARCHIVE` |
| macOS | `shasum -a 256 ARCHIVE` |
| Linux | `sha256sum ARCHIVE` |

校验和用于检查文件是否与本次发布一致。Windows 版本没有 Authenticode 签名，macOS 版本没有 Apple Developer ID 签名和公证。请遵守本机的安全策略。需要自行编译时可参考[开发指南](development.md)。

使用系统解压工具或 `tar -xzf ARCHIVE`，保留随包提供的许可及声明。在解压目录中打开终端运行客户端。Linux 程序包在 Ubuntu 24.04 构建，面向使用 glibc 的系统。两个程序均使用系统 CA 证书。

## 连接

请向管理员获取 HTTPS 服务地址，首次运行时显式指定。将 `chat.example.org` 换成实际域名。

```sh
./chat --server https://chat.example.org
```

在 Windows PowerShell 中使用 `.\chat.exe --server https://chat.example.org`。如果需要拖放文件，建议直接在文件所在的电脑运行客户端。通过 SSH 拖入的本机路径在远程主机上可能并不存在。

选择**注册**，验证邮箱后创建账号，或使用区分大小写的用户名和账号密码登录。按 **F1** 查看帮助。[客户端指南](client.md)介绍存储、附件和账号恢复。

## 启动服务端

启动 `chatd` 前请先阅读[部署指南](deploy.md)。服务依赖 PostgreSQL 18+、Valkey、SMTP 及 HTTPS 反向代理。可用 `./chatd serve --help` 或 `.\chatd.exe serve --help` 查看配置。Docker 与 systemd 示例面向 Linux。

> **实验版本，未经审计。** 请使用非敏感测试数据。持有密码的人可以恢复账号的加密历史。忘记密码后，管理员无法重置。
