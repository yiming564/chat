# 客户端指南

[文档地图](README.md) · [English](../client.md)

`chat` 是一个 Linux 可执行程序。可以交互式收发消息和管理联系人，也可以调用子命令进行设置、设备管理和脚本操作。程序界面使用英文。当前仍是实验版，请用非敏感数据测试。

## 设置首台设备

向管理员索取预留的用户名和激活码。未使用的激活码在 24 小时后过期，激活前可申请补发。激活码不能重置现有身份。

```sh
export CHAT_SERVER=https://chat.example.org
export CHAT_DIR="$HOME/.local/share/chat-maya"
chat activate maya --display-name Maya --device-name Laptop
chat whoami
chat
```

按提示输入两次强度足够且独立使用的账户密码，再输入激活码。密码不会发送给服务端。客户端在加密配置的公开头部保存服务地址。若使用私有 CA，每次运行时通过 `--ca PATH` 或 `CHAT_CA` 指定证书文件。提供的 CA 将取代 HTTPS 和 WSS 默认使用的系统信任根。

每台设备使用独立目录，默认为 `$XDG_DATA_HOME/chat` 或 `$HOME/.local/share/chat`。一个目录同一时间只能由一个进程打开。对同一份配置使用 CLI 前，请先退出 TUI。**切勿直接复制使用中的设备目录来添加新设备。** 副本可能重复使用发送链。请用 `link` 或 `recover`。

用户名不可更改，区分大小写，长度为 1 至 64 个 ASCII 字符。首字符须为字母或数字，其余位置只允许字母、数字、`.`、`_` 和 `-`。CLI 中输入用户名时省略 `@`。公开昵称允许重复，支持 Unicode，最多 256 个 UTF-8 字节，不允许控制字符。

## 使用终端界面

运行 `chat` 或 `chat tui`。WebSocket 长连接只传输更新通知。连接建立或收到通知后，客户端通过 HTTP 拉取消息。重连期间还会定期检查更新。

| 按键 | 操作 |
| --- | --- |
| Enter | 发送草稿或执行命令 |
| Alt+Enter | 插入换行，需要终端支持 |
| Tab / Shift+Tab 或 ↓ / ↑ | 切换房间，每个房间的草稿独立保留在内存中 |
| PgUp / PgDn | 翻阅消息或面板 |
| 左右方向键、Home / End | 在草稿中移动光标 |
| Ctrl+U | 清空草稿 |
| F1 或 `/help` | 查看命令 |
| Esc | 关闭面板或清空草稿 |
| Ctrl+C 或 `/quit` | 退出，未发送的草稿会丢弃 |

输入 `/dm ren` 打开私聊，随后即可发送首条消息。对方用 `/accept` 接受请求并接收积压的消息，或用 `/block` 永久关闭私聊。被屏蔽的双方不能再创建第二个私聊房间。发送以斜杠开头的文字时，请用 `//` 开头。

| 命令 | 用途 |
| --- | --- |
| `/group Night train` | 建群并成为群主 |
| `/invite ren`、`/accept`、`/decline` | 邀请入群、接受或拒绝邀请 |
| `/members`、`/rename New name` | 查看成员和待处理邀请，或修改群名 |
| `/remove ren` | 移除成员或撤销邀请 |
| `/transfer ren` | 将群主转让给其他成员 |
| `/leave`、`/dissolve` | 退群或解散群聊 |
| `/me`、`/profile Maya Chen` | 查看自己的指纹或修改公开昵称 |
| `/lookup ren`、`/verify ren FINGERPRINT` | 查看联系人或核验完整指纹 |
| `/sync` | 重试已保存的待发密文并刷新历史 |

仅群主可邀请、移除、重命名、转让或解散群聊。群主退群前须先转让。群容量为 2,000 个账号，含群主，未处理的邀请也占用名额。新成员不能读取入群前的消息。退群后再加入，原有历史保留，离群期间的消息不可见。

## 核验联系人

设备首次收到目录响应时固定账号身份。请同时确认精确用户名和公开昵称，再通过独立可信的渠道比对完整指纹。对方可用 `chat whoami` 或 `/me` 查看自己的指纹。

```sh
chat lookup ren
chat verify ren FINGERPRINT
```

只有完全匹配才会标记为已核验。若账号根密钥发生变化或签名历史冲突，客户端会阻止继续操作。请与对方核实原因。当前设备独立保存固定的身份和人工核验标记，新设备上需要重新核验。

## 添加、撤销和恢复设备

以下操作使用同一个账户密码。创建另一份配置时，`CHAT_SERVER` 须指向原服务。

1. 在新设备选择未使用过的 `CHAT_DIR`，运行 `chat link maya --device-name Phone`，取得绑定新设备公钥的配对码。
2. 在已登录设备上直接对照新设备的配对码，运行 `chat approve CODE`。只批准自己发起的请求。配对码有效期为十分钟。在等待批准的设备上使用 `chat pair-code` 查看，或用 `chat pair-code --renew` 更新。
3. 新设备运行 `chat sync`，下载加密历史并建立新的本地状态。使用 `chat devices` 查看活跃设备的 ID 和名称。
4. 在保留的设备上运行 `chat revoke DEVICE_ID`。后续消息将换用新密钥。已撤销设备仍可能保有过去的数据。

**所有设备都丢了？** 在全新目录中运行 `chat recover maya --device-name Replacement`。这会用新设备替换现有全部活跃设备，并恢复服务端可用的历史。操作需要当前账户密码和服务端的加密保险库。即使原设备从未下载过那些消息，也可以恢复。

**已知旧密码时改密**，运行 `chat password`。客户端用旧密码打开唯一的解锁槽，再用新盐和新密码重新封装同一个随机主密钥。其他设备下次联网时需要用新密码打开，才能更新本地密码槽。已建立的会话可能持续到过期。之前复制的加密配置仍接受原来的密码。改密不会撤销设备。

**忘记唯一密码** 后没有可用的恢复途径。管理员无法重置，没有额外的恢复码或设备密码。若账户密码泄露，全部已备份的历史都可能暴露。

## 编写 CLI 脚本

用 `chat --help` 查看命令，`chat COMMAND --help` 查看具体参数。CLI 仅使用 HTTP。所有命令均接受 `--dir` 和 `--password-file`。请保护密码文件和激活码文件，例如将权限设为 `0600`。也可用 `CHAT_PASSWORD_FILE` 指定密码文件路径。自动化场景可使用 `activate USER --code-file PATH` 和 `password --new-password-file PATH`。请勿直接把密码写进命令行参数。

```sh
room=$(chat dm ren)
printf '%s' 'Meet under the clock' | chat send "$room"
chat rooms
chat history "$room" --limit 20
chat history "$room" --offline --offset 20 --limit 20
```

`dm` 和 `group` 打印房间 UUID，`send` 打印消息 UUID。`rooms` 输出房间 ID、状态、未读数和标题。`history` 按投递顺序输出账号收件序号、发送者和明文，默认显示最近 50 条。读取最新一页会将该房间标为已读。`--offline` 只读取本地加密缓存。标准输出可能将明文留在终端或脚本日志中。

群操作先指定房间 UUID，例如 `chat invite ROOM_ID ren`、`chat accept ROOM_ID` 或 `chat transfer ROOM_ID ren`。长文本请走标准输入。上限为 1,048,576 个 UTF-8 字节，包括末尾的换行。未知类型会标记为暂不支持。

## 常见问题

- **消息待发送** — 再次发送前先运行 `chat sync`。客户端会用已保存的消息 ID 重试同一份密文。若明确因成员列表已过期而被拒绝，请同步后重新发送。
- **密码槽已更新** — 用当前账户密码联网打开配置。离线缓存可能仍保留旧密码槽。
- **未获授权** — 检查设备目录、批准状态和系统时间。已撤销的设备无法登录。
- **无法连接** — 检查域名、CA、时间和代理的[混合 TLS 配置](deploy.md#反向代理)。仅数字回环地址和 `http://localhost` 可使用明文。
- **签名无效、历史冲突或缺少密钥** — 暂停操作并比对指纹，保留设备目录以便排查。在线消息认证失败时，客户端不会自动降级到归档解密。
