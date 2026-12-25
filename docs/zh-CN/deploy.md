# 部署 chatd

[文档地图](README.md) · [English](../deploy.md)

[原生程序包](install.md)提供 Windows、macOS 和 Linux 的 `chatd`。以下 Compose 和 systemd 示例使用 Linux。中继将 WebSocket 订阅保存在进程内，应只运行一个进程。

使用一台 Linux 主机、一个公开服务地址和一个 `chatd` 进程。PostgreSQL 18+ 保存账号、加密历史和投递顺序，Valkey 9 保存短期状态。客户端用同一域名访问 HTTPS 和 WSS。协议仍在实验阶段，未经独立审计，请勿用于敏感数据。

## Docker Compose

[Compose 配置](../../compose.yaml)使用 Linux 主机网络。内置服务仅绑定 `127.0.0.1`，不发布容器端口。请使用 Docker Engine 25+ 和新版 Compose，以支持[多文件引入](https://docs.docker.com/reference/compose-file/include/)和[健康检查的启动间隔](https://docs.docker.com/reference/dockerfile/#healthcheck)。部署时请保留仓库里的 [Compose 配置目录](../../deploy/compose/)。

首次部署时，在仓库根目录执行以下命令。初始化脚本用 OpenSSL 生成三个独立随机密码，写入权限为 `0600` 的 `.env` 文件。脚本不会覆盖已有文件。请另行妥善备份。

```sh
sh deploy/init-env.sh
```

### 使用宿主机服务

如果 PostgreSQL 在宿主机上，Valkey 仍用容器，只需在 `.env` 中设置下面的第一行，保留生成的 `CHAT_KV_PASSWORD`。如果只有 Valkey 在宿主机上，只设置第二行。同时设置两行时，Compose 只启动 `chatd`，可以跳过生成密码的步骤。

```dotenv
CHAT_DATABASE_URL='postgres://chat:REPLACE_PASSWORD@127.0.0.1:5432/chat?sslmode=disable'
CHAT_VALKEY_URL='redis://:REPLACE_PASSWORD@127.0.0.1:6379/0'
```

请替换示例中的凭据、端口和数据库名，对凭据中的特殊字符进行百分号编码。先启动宿主机服务。为 PostgreSQL 18+ 准备由非超级用户拥有的专用数据库，`chatd` 会在启动时建表。Valkey 9 应启用认证并使用数字回环地址。连接回环以外的 PostgreSQL 时，`chatd` 要求使用 `sslmode=verify-full`。

每个非空 URL 都优先于对应的容器配置，包括已生成的密码。URL 留空或未设置时，Compose 启动对应的内置服务并等待其健康检查通过。使用 `docker compose config --services` 查看服务列表，避免打印凭据。

**切换已有部署**时，修改 DSN 不会迁移数据。请按顺序操作。

1. 如需迁移 PostgreSQL，先用 `docker compose stop chatd` 停止写入，趁数据库仍在运行时[备份 PostgreSQL](#备份与升级)。
2. 在原配置下运行 `docker compose down` 停掉旧容器，保留原数据卷。更换 Valkey 会重置临时会话和尚未使用的验证码。
3. 如需迁移 PostgreSQL，将备份恢复到空的目标数据库。随后更新 `.env`，启动服务端，并验证已有账号能读取历史。

### 启动服务端

在创建账号前请配置[注册与邮件](#注册与邮件)。

```sh
docker compose config --services
docker compose up -d --wait
docker compose exec chatd chatd health
docker compose ps
```

Compose 默认拉取 `ghcr.io/yiming564/chatd:latest`。若要固定版本，请在 `.env` 写入 `CHATD_IMAGE=ghcr.io/yiming564/chatd:sha-FULL_COMMIT_ID`，替换为完整提交号。若包为私有，请先完成 [GHCR 认证](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-to-the-container-registry)。如需从本地源码构建，在启动前执行以下命令。

```sh
export CHATD_IMAGE=chatd:local
docker build -t "$CHATD_IMAGE" .
```

该设置仅对当前 shell 生效。在 `.env` 中写入 `CHATD_IMAGE=chatd:local` 可长期使用本地镜像。镜像以 UID 65532 运行。Compose 中的服务端使用只读文件系统，移除全部 Linux capabilities。内置 PostgreSQL 的[初始化脚本](../../deploy/init-postgres.sh)会单独创建名为 `chat` 的数据库所有者。在 `.env` 里改密码不会自动更新已有数据库的凭据。

| Compose 设置 | 默认值 | 用途 |
| --- | --- | --- |
| `CHAT_PORT` | `7878` | HTTP 和 WebSocket 监听端口 |
| `CHAT_DATABASE_URL` | 未设置 | 传给 `chatd` 的 PostgreSQL DSN |
| `CHAT_VALKEY_URL` | 未设置 | 传给 `chatd` 的 Valkey DSN |
| `CHAT_PG_PORT` | `55432` | 内置 PostgreSQL 端口 |
| `CHAT_KV_PORT` | `56379` | 内置 Valkey 端口 |
| `CHAT_PG_ADMIN_PASSWORD` | 自动生成 | 内置 PostgreSQL 初始化管理员 |
| `CHAT_DB_PASSWORD` | 自动生成 | 内置 PostgreSQL 服务端专用角色 |
| `CHAT_KV_PASSWORD` | 自动生成 | 内置 Valkey 身份认证 |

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
  /usr/local/bin/chatd invite
```

## 注册与邮件

使用 Compose 时，在私密的 `.env` 中填写以下配置。使用 systemd 时，写入 `/etc/chat/chatd.env`。此示例使用本地 SMTP 中继，请替换发件地址。更改配置后执行 `docker compose up -d --wait` 或 `sudo systemctl restart chatd`。

```dotenv
CHAT_REGISTRATION=invite
CHAT_MAX_ATTACHMENT_MIB=1024
CHAT_SESSION_DAYS=0
CHAT_SMTP_HOST=127.0.0.1
CHAT_SMTP_PORT=25
CHAT_SMTP_SECURITY=plain
CHAT_SMTP_FROM=chat@example.org
```

| 配置项 | 行为 |
| --- | --- |
| `CHAT_REGISTRATION` | 默认 `invite`，需要管理员签发的一次性邀请码。`open` 允许无邀请码注册。两种模式均须验证邮箱。 |
| `CHAT_SESSION_DAYS` | 从上次密码登录起的最长天数。允许 0 至 36,500，默认 0 表示永不过期。 |
| `CHAT_MAX_ATTACHMENT_MIB` | 单个原始文件大小上限，单位 MiB，范围 1 至 65,536，默认 1,024。每个请求最多传输一个 2 MiB 数据块及 CBOR 和认证开销。 |
| `CHAT_SMTP_HOST`、`CHAT_SMTP_FROM` | SMTP 主机和发件地址。不设置主机时关闭注册，已有用户仍可登录。 |
| `CHAT_SMTP_SECURITY`、`CHAT_SMTP_PORT` | `tls` 默认通过 465 端口使用隐式 TLS。`starttls` 默认通过 587 强制升级到 TLS。`plain` 默认使用 25，仅接受数字回环地址。可另行指定端口。 |
| `CHAT_SMTP_USERNAME`、`CHAT_SMTP_PASSWORD` | 邮件中继要求认证时须同时设置这两项，否则两项都省略。 |

直接通过 TLS 投递时，SMTP 对端须支持 TLS 1.3、`X25519MLKEM768` 和 `TLS_AES_256_GCM_SHA384`，并使用可信证书。附带的 systemd 单元仅允许回环连接，可让本地 SMTP 中继转发邮件。邮件服务能看到注册邮箱和验证码，只有客户端处理账号密码。

### 邀请码

```sh
docker compose exec chatd chatd invite
docker compose exec chatd chatd users
```

只有拥有服务端管理 CLI 权限的运维人员可以签发十位邀请码。请私下交付。邀请码 24 小时后过期，注册成功时在同一事务中核销。用户名冲突时仍可重试。`users` 列出已注册的用户名及保留的邮箱地址，请保护命令输出。登录使用用户名，邮箱无法重置密码。

邮箱验证码为六位数字，十分钟后或输错五次后失效。申请新验证码会让先前的验证码失效。验证成功后有 15 分钟完成账号创建。每个邮箱每 30 秒可请求一次，每小时最多六次，全局上限为每分钟 240 次。[本地体验](../../README.zh-CN.md#本地体验)使用的测试收件箱会打印验证码，仅接受测试地址，请勿用于实际部署。

独立运行时，在首次执行管理命令前运行 `chatd migrate`。`chatd serve` 启动时自动应用幂等的表结构变更。请确保设备时钟同步，以便进行认证和密钥轮换。

## 会话策略与踢出

在 Compose 的 `.env` 或 systemd 的环境文件中设置 `CHAT_SESSION_DAYS`。也可运行 `chatd serve --session-days 7` 设置七天期限。每一天按 24 小时计算。重启时收紧策略会从原密码登录时间计算，放宽策略只影响新会话。切换账号、访问消息和更新 15 分钟的 HTTP 令牌都不会延长期限。

管理员可按设备 ID 或准确的用户名结束会话。使用 systemd 时在配置了 `CHAT_DATABASE_URL` 的环境中直接运行 `chatd kick`。用户可用 `chat devices` 查询设备 ID。

```sh
docker compose exec chatd chatd kick maya --device DEVICE_ID
docker compose exec chatd chatd kick maya
```

服务端在每次授权时检查 PostgreSQL 中的设备会话。踢出通过 PostgreSQL 通知唤醒已连接客户端，断线期间的设备会在下次联机时检查。用户下次必须用密码登录，设备仍在设备列表中。踢出无法删除本机已经保存的数据。设备丢失时还需使用 `chat revoke`。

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

使用 PostgreSQL 标准工具备份**整个数据库**。即使消息已经加密，备份仍包含注册邮箱、用户名、路由数据、公钥记录和密码验证材料，需要严格保护。另行保管服务器及反向代理的密钥。Valkey 重启不会丢失已提交的消息，客户端会自动重新认证。未完成的邮箱验证和注册凭据需要重新申请。备份时应包含附件表，并为 PostgreSQL WAL 预留空间。

使用内置 PostgreSQL 时，在仓库根目录执行以下命令。

```sh
umask 077
docker compose exec -T postgres pg_dump -U chat_admin -Fc chat > "$HOME/chat.dump"
docker compose exec -T postgres pg_restore --list < "$HOME/chat.dump"
```

使用宿主机 PostgreSQL 时，通过宿主机上的工具备份，按 DSN 调整连接参数。根据提示输入密码，或使用 PostgreSQL 密码文件。

```sh
umask 077
pg_dump -h 127.0.0.1 -p 5432 -U chat -Fc chat > "$HOME/chat.dump"
pg_restore --list < "$HOME/chat.dump"
```

数据库转储应保存在工作目录之外。在隔离的空数据库中测试恢复，使用相同角色名称。较早的数据库快照可能与客户端已验证的后续签名历史冲突。不要回滚活跃客户端配置来重用旧棘轮。升级前阅读[更新日志](../../CHANGELOG.zh-CN.md)。1.0 前接口和存储格式可能不兼容。保留原件，使用新目录测试后再迁移数据。

### 从 0.2 至 0.5 升级

请先备份数据库，再同时升级中继与全部客户端。启动时中继会自动迁移数据库，加入设备会话表和账号授权版本。旧的纯设备签名登录已停用。各台设备第一次需要输入密码，客户端会保留原设备身份和历史，把本机密码槽改为仅包装设备存储密钥。旧版无法重新打开已升级的档案。

数据库备份也包含免密会话的主密钥密文。还原旧备份可能恢复当时有效、后来已被踢出的会话。对不应继续有效的账号，在恢复公开访问前运行 `chatd kick USER`。参见[客户端指南](client.md#免密登录)。

### 从 0.1.0 升级

完成待发消息后停止旧服务，备份 PostgreSQL 并配置 SMTP。服务端与全部客户端需一起升级。数据库迁移保留已注册账号，停用尚未使用的预留记录。已注册账号可以直接登录，无需补做邮箱验证。旧激活和设备配对命令已移除。

各客户端重新登录后会创建独立的本地账号目录并恢复已投递的消息。旧版单账号状态不会被改写，请保留其中的待发消息和信任记录。检查 `chat devices` 并撤销不再使用的旧设备。在新账号目录中重新核验指纹。
