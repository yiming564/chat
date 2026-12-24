# 部署 chatd

[文档地图](README.md) · [English](../deploy.md)

使用一台 Linux 主机、一个公开服务地址和一个 `chatd` 进程。WebSocket 订阅保存在进程内。PostgreSQL 18+ 保存账号、加密历史和投递顺序，Valkey 9 保存短期状态。客户端用同一域名访问 HTTPS 和 WSS。协议仍在实验阶段，未经独立审计，请勿用于敏感数据。

## Docker Compose

[Compose 配置](../../compose.yaml)使用 Linux 主机网络。PostgreSQL、Valkey 和服务端均仅绑定 `127.0.0.1`，不发布容器端口。请使用 Docker Engine 25+ 和新版 Compose，以支持[健康检查的启动间隔](https://docs.docker.com/reference/dockerfile/#healthcheck)。

在仓库根目录执行以下命令，需要 OpenSSL。初始化脚本生成三个独立随机密码，将它们写入权限为 `0600` 的 `.env` 文件。不会覆盖已有文件。请另行妥善备份。

```sh
sh deploy/init-env.sh
docker compose up -d --wait
docker compose exec chatd chatd health
docker compose ps
```

Compose 默认拉取 `ghcr.io/yiming564/chatd:latest`。若要固定版本，请在 `.env` 写入 `CHATD_IMAGE=ghcr.io/yiming564/chatd:sha-FULL_COMMIT_ID`，替换为完整提交号。若包为私有，请先完成 [GHCR 认证](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-to-the-container-registry)。如需从本地源码构建，在启动前执行以下命令。

```sh
export CHATD_IMAGE=chatd:local
docker build -t "$CHATD_IMAGE" .
```

该设置仅对当前 shell 生效。在 `.env` 中写入 `CHATD_IMAGE=chatd:local` 可长期使用本地镜像。镜像以 UID 65532 运行。Compose 中的服务端使用只读文件系统，移除全部 Linux capabilities。[PostgreSQL 初始化脚本](../../deploy/init-postgres.sh)会单独创建名为 `chat` 的数据库所有者。在 `.env` 里改密码不会自动更新已有数据库的凭据。

| Compose 设置 | 默认值 | 用途 |
| --- | --- | --- |
| `CHAT_PORT` | `7878` | HTTP 和 WebSocket 监听端口 |
| `CHAT_PG_PORT` | `55432` | PostgreSQL 主机端口 |
| `CHAT_KV_PORT` | `56379` | Valkey 主机端口 |
| `CHAT_PG_ADMIN_PASSWORD` | 自动生成 | PostgreSQL 初始化管理员 |
| `CHAT_DB_PASSWORD` | 自动生成 | 服务端专用数据库角色 |
| `CHAT_KV_PASSWORD` | 自动生成 | Valkey 身份认证 |

请选择互不重复且未占用的主机端口。更改 `CHAT_PORT` 后要同步修改反向代理。用 `docker compose logs --tail 100 chatd` 查看日志，`docker compose down` 停止服务。要保留账号和历史时，**不要加 `--volumes`**。

## systemd

用当前 Rust 工具链、C 编译器和构建工具在 Linux 上编译。准备一个由非超级用户拥有的专用 PostgreSQL 18+ 数据库，以及开启认证的本地 Valkey 9。服务端启动时会创建自己的表结构，请单独使用一个数据库。

```sh
cargo build --locked --release -p chatd
sudo install -m 0755 target/release/chatd /usr/local/bin/chatd
sudo install -d -m 0700 /etc/chat
sudo install -m 0600 deploy/chatd.env.example /etc/chat/chatd.env
sudoedit /etc/chat/chatd.env
sudo install -m 0644 deploy/chatd.service /etc/systemd/system/chatd.service
sudo systemctl daemon-reload
sudo systemctl enable --now chatd
sudo systemctl status chatd
chatd health
```

只在首次部署时复制环境变量示例。把占位符替换为经过 URL 编码的实际凭据。[服务单元](../../deploy/chatd.service)使用动态用户、只读系统目录和仅回环的 IP 访问策略。`chatd health` 默认检查本地 HTTP 端口。端口不同时，在 `health` 后加 `--listen 127.0.0.1:PORT`。

| 服务端环境变量 | 含义 |
| --- | --- |
| `CHAT_DATABASE_URL` | 迁移、管理和运行服务所需的 PostgreSQL URI。附带的 systemd 单元仅允许本机连接。独立运行二进制时，远程数据库必须使用 `sslmode=verify-full`。 |
| `CHAT_VALKEY_URL` | 含认证信息的 Valkey URI，例如 `redis://:PASSWORD@127.0.0.1:6379/0`。请使用数字回环地址或 Unix 套接字。 |
| `CHAT_LISTEN` | 数字回环监听地址，默认 `127.0.0.1:7878`。 |

使用 `sudo journalctl -u chatd` 查看日志。可用以下临时服务读取同一份配置执行管理命令，避免在进程参数里暴露凭据。

```sh
sudo systemd-run --quiet --wait --pipe --collect \
  --property=EnvironmentFile=/etc/chat/chatd.env \
  /usr/local/bin/chatd register maya
```

## 管理账号

```sh
docker compose exec chatd chatd register maya
docker compose exec chatd chatd reissue maya
docker compose exec chatd chatd users
```

`register` 按精确用户名预留账号，打印一次性激活码。`reissue` 只用于**未激活**的账号，会让旧激活码立即失效。每次生成的激活码均在 24 小时后过期。仅当确实需要补发时才运行 `reissue`。请确保输出保密。`users` 列出预留和激活状态。管理员没有密码重置操作。身份和密钥由首台客户端生成。

独立运行服务端时，可在首次执行管理命令前用 `chatd migrate` 创建表结构，重复执行不会清空数据。`chatd serve` 会自动迁移。保持所有设备的时钟基本同步，认证、配对和密钥轮换都要用到时间。

## 反向代理

若需在回环网络以外访问，将 [deploy/nginx.conf](../../deploy/nginx.conf) 放到服务端同机 NGINX 的 `http` 配置段。NGINX 须支持 HTTP/2、WebSocket 代理，并使用支持 `X25519MLKEM768` 的 OpenSSL。设置 `server_name` 和证书路径。可使用常规 CA 证书。私有 CA 需要提供给客户端。示例限制 TLS 密钥交换组和加密套件，关闭早期数据。证书可以使用传统认证算法。应用层仍然校验两种身份签名。

```sh
sudo nginx -t
sudo systemctl reload nginx
openssl s_client -connect chat.example.org:443 -servername chat.example.org \
  -verify_hostname chat.example.org -verify_return_error -tls1_3 \
  -groups X25519MLKEM768 -ciphersuites TLS_AES_256_GCM_SHA384 </dev/null
```

`GET /healthz` 应返回 HTTP 200 和 CBOR 字符串 `chat-v1`。原样转发 `POST /v1/rpc`，请求体上限为 4 MiB。`GET /v1/notify` 需要支持 [WebSocket 升级](https://nginx.org/en/docs/http/websocket.html)。日志中不得记录认证头或请求体。请直接配置 HTTPS 地址，客户端会拒绝重定向和非回环的明文服务地址。

## 备份与升级

使用 PostgreSQL 标准工具备份**整个数据库**。即使消息已经加密，备份仍包含用户名、路由数据、公钥记录和密码验证材料，需要严格保护。另行保管服务器及反向代理的密钥。Valkey 重启不会丢失已提交的消息，客户端需要重新认证，部分待批准配对可能需要更新。

```sh
umask 077
docker compose exec -T postgres pg_dump -U chat_admin -Fc chat > "$HOME/chat.dump"
docker compose exec -T postgres pg_restore --list < "$HOME/chat.dump"
```

数据库转储应保存在工作目录之外。在隔离的空数据库中测试恢复，使用相同角色名称。较早的数据库快照可能与客户端已验证的后续签名历史冲突。不要回滚活跃客户端配置来重用旧棘轮。升级前阅读[更新日志](../../CHANGELOG.zh-CN.md)。1.0 前接口和存储格式可能不兼容。保留原件，使用新目录测试后再迁移数据。
