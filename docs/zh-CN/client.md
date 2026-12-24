# 客户端指南

[文档地图](README.md) · [English](../client.md)

[下载 Windows、macOS 或 Linux 版 `chat`](install.md)。TUI 和 CLI 使用同一份加密状态。当前协议仍是实验版本，请用非敏感数据测试。

## 注册与登录

```sh
export CHAT_SERVER=https://chat.example.org
chat
```

1. 首次运行时，选择**注册**或按 **F2**。检查服务器地址。输入邮箱。若服务采用邀请制，还需输入管理员提供的短邀请码。开放注册时可留空。
2. 在十分钟内输入邮件中的六位验证码。输错五次后验证码失效。选择**重新开始**可重新获取。
3. 填写用户名、公开显示名称和可选的设备名称，输入并确认强度足够且独立使用的密码。邮箱验证凭据有效期为 15 分钟。用户名被占用时可在同一页面重试。
4. 下次使用时，选择账号并输入密码。在其他机器上选择**登录**，填写原服务器和准确的用户名。登录将添加新设备并恢复加密历史，原设备保持登录。

使用 **Tab**、**Shift+Tab**、**↑**、**↓** 或鼠标切换输入框。**Enter** 移至下一项，在最后一项时提交。**Esc** 返回。已有账号时，按 **F3** 可打开本地账号列表。服务端保留注册邮箱，登录只使用用户名。邮箱和管理员都无法重置密码或解锁主密钥。

命令行可用 `chat register` 或 `chat login maya --device-name Laptop`。如果使用私有 CA，每次运行时通过 `--ca PATH` 或 `CHAT_CA` 指定证书文件。PEM 文件将替换 HTTPS 和 WSS 默认使用的系统信任根。本地测试默认地址为 `http://127.0.0.1:7878`。

## 账号与语言

每个本机用户可以使用同一存储根目录。用 `--dir` 或 `CHAT_DIR` 可覆盖默认位置。Windows 默认使用 `%LOCALAPPDATA%\chat`。macOS 和 Linux 优先使用已设置的 `$XDG_DATA_HOME/chat`，否则 macOS 使用 `~/Library/Application Support/chat`，Linux 使用 `~/.local/share/chat`。每组服务地址和准确用户名在 `accounts/` 下有独立的目录和写入锁。不同账号可以在多个终端同时在线。要对同一账号使用 CLI，请先退出或锁定该账号的 TUI。**切勿复制正在使用的设备目录来添加设备。** 通过登录生成新的设备密钥。

```sh
chat accounts
chat --account maya whoami
chat --account ren rooms
```

匹配到多个账号时使用 `--account USER` 或 `CHAT_ACCOUNT` 选择，必要时添加 `--server ORIGIN`。旧版单账号目录会原样保留。从 0.1.0 升级后请重新登录、核验指纹并检查活跃设备列表。

客户端依次读取 `CHAT_LANG`、`LC_ALL`、`LC_MESSAGES`、`LANG` 中第一个非空值。`zh_CN.UTF-8` 等中文环境显示简体中文，其他语言回退到英文。使用 `CHAT_LANG=en chat` 或 `CHAT_LANG=zh-CN chat` 可临时覆盖。命令名、选项、制表符分隔的记录和用户消息保持不变。

用户名不可更改，区分大小写，长度为 1 至 64 个 ASCII 字符。首字符须为字母或数字，其余位置只允许字母、数字、`.`、`_` 和 `-`。CLI 中输入用户名时省略 `@`。公开昵称允许重复，支持 Unicode，最多 256 个 UTF-8 字节，不允许控制字符。

**锁定**时按 F2，加密账号目录会保留。**登出**可用 `/logout`、`chat --account maya logout`，或在账号选择页点击对应的**登出**按钮。Delete 和右键也能打开确认框。确认后会删除该本机账号的待发密文、历史、设备密钥和本地信任记录。若账号正在另一处使用，请先退出该会话。共享设置、单独保存的文件与服务端历史仍然保留。要从账号中撤销一台设备，在保留的设备上运行 `chat revoke`。

**从 0.2 或 0.3 升级**时，首次解锁会建立消息索引，历史较多时请耐心等待。旧版无法再打开升级后的本机账号目录。此次更改无需迁移服务端数据库。

## 使用终端界面

运行 `chat` 或 `chat tui`。WebSocket 长连接只传输更新通知。连接建立或收到通知后，客户端通过 HTTP 拉取消息。重连期间还会定期检查更新。

| 控件 | 操作 |
| --- | --- |
| Enter 或**发送** | 发送草稿或执行命令 |
| Alt+Enter | 终端支持时插入换行 |
| `/` 后按 ↑ / ↓ 和 Tab | 过滤、选择和补全命令。也可点击候选项补全。 |
| `@`、↑ / ↓、Tab、Shift+Tab | 查找已知用户、选择、插入或移到上一候选项。Tab 不切换房间。 |
| Alt+↓ / Alt+↑，或无候选时按 ↓ / ↑ | 切换房间，分别保留草稿和回复对象 |
| 侧栏或鼠标滚轮 | 点击打开房间。在侧栏滚动切换房间，在其他位置滚动查看历史或面板。 |
| 拖动 ↔ 分隔线或按 Alt+← / Alt+→ | 调整本次会话的侧栏宽度。Alt+0 恢复自动宽度。窗口不足 72 列时暂时隐藏侧栏，变宽后恢复。 |
| PgUp / PgDn | 翻阅历史或面板 |
| 方向键左右、Home / End 或点击 | 在草稿中定位光标 |
| Ctrl+U | 清空草稿 |
| F1 或 `/help` | 查看命令 |
| F2、`/accounts` 或点击账号名 | 锁定本账号、丢弃未发送的草稿并返回账号选择器 |
| 单击或 Ctrl+↑ / Ctrl+↓ | 选中消息。状态栏显示投递序号、精确到秒的时间和时区。 |
| 按住拖动或 Shift+↑ / Shift+↓ | 在当前页跨行选取文字，或按整条消息扩选 |
| Ctrl+C、`/copy [N]` 或**复制** | 复制选区或指定消息。Ctrl+Y 粘贴会话内副本。 |
| 右键或 F6 | 打开消息菜单，可回复、复制、处理附件及撤回自己的消息 |
| Ctrl+R 或 `/reply N` | 在接下来发送的文本或附件中引用所选消息或指定编号的消息 |
| 再次单击选中的附件、F3 或 `/info [N]` | 打开[消息阅读器](#消息阅读器)。未选中消息时，F3 打开本页最新附件。 |
| F4 或 `/images` | 切换到下一种可用的图片显示模式 |
| Esc | 依次关闭弹窗、清空选区、取消回复或清空草稿 |
| Ctrl+D、没有选区时按 Ctrl+C 或 `/quit` | 退出并丢弃未发送的草稿 |

房间列表在标题下显示最后一条可见消息，收到的请求在接受前隐藏摘要。同一账号连续发送的多条消息共享一个标题，突出昵称并用弱色显示 `@username`。不同发送者之间空一行。每条消息首行右侧以较淡的颜色显示 24 小时制时间。本地午夜后会显示新的日期分隔线。无法确定本地时区偏移时使用 UTC。

TUI 的账号参数必须使用 `@username`。登录、注册和 CLI 参数只填写用户名。消息中输入 `@` 可查找本房间成员。匹配和补全仅使用本地信息。能精确匹配的提及显示为 **Ren** `@ren`，加密正文保留原始拼写。未知用户名、邮箱和行内代码保留原文。

复制将显示文字写入本次会话的缓冲区。选区不超过 1 MiB 时还会向终端发送 [OSC 52](https://github.com/tmux/tmux/wiki/Clipboard)。终端或复用器可能会忽略该请求。登出后，复制的文字仍可能保留在系统剪贴板中。

使用 `/recall N` 或**撤回**并确认，可不限时撤回自己的消息。回复使用加密引用。无权读取原消息的接收方会看到占位符。更新后的客户端在同步和历史恢复时都会处理撤回。已保存的副本、旧客户端、截图和加密归档中仍可能保留原文。

输入 `/dm @ren` 打开私聊，随后即可发送首条消息。对方用 `/accept` 接受请求并接收积压的消息，或用 `/block` 永久关闭私聊。被屏蔽的双方不能再创建第二个私聊房间。发送以斜杠开头的文字时，请用 `//` 开头。

| 命令 | 用途 |
| --- | --- |
| `/group Night train` | 建群并成为群主 |
| `/invite @ren`、`/accept`、`/decline` | 邀请入群、接受或拒绝邀请 |
| `/members`、`/rename New name` | 查看成员和待处理邀请，或修改群名 |
| `/remove @ren` | 移除成员或撤销邀请 |
| `/transfer @ren` | 将群主转让给其他成员 |
| `/leave`、`/dissolve` | 退群或解散群聊 |
| `/me`、`/profile Maya Chen` | 查看自己的指纹或修改公开昵称 |
| `/lookup @ren`、`/verify @ren FINGERPRINT` | 查看联系人或核验完整指纹 |
| `/sync` | 重试已保存的待发密文并刷新历史 |

仅群主可邀请、移除、重命名、转让或解散群聊。群主退群前须先转让。群容量为 2,000 个账号，含群主，未处理的邀请也占用名额。新成员不能读取入群前的消息。退群后再加入，原有历史保留，离群期间的消息不可见。

### 终端配色

默认使用 Dusk。通过 `CHAT_THEME` 指定文件路径，或在存储根目录创建 `theme.conf`。重启 `chat` 载入。每行设置一个颜色角色，例如 `primary = #95bfff`，缺省项沿用默认值。可选角色包括 `background`、`surface`、`foreground`、`muted`、`border`、`primary`、`primary_text`、`secondary`、`active`、`hover`、`selection`、`success`、`warning`、`danger` 和 `table_frame`。删除配置文件即可恢复 Dusk。

## 文件与图片

把本地文件拖进终端。核对房间和文件名后，点击**确认**或按 **Y** 发送。按 **Esc** 取消。终端通常会粘贴路径或 `file://` URI。若终端按普通键入方式输入路径，请按 **Enter** 打开确认窗口。路径必须存在于运行 `chat` 的机器上，包括通过 SSH 连接时。也可使用 **+ 文件**、`/file PATH`、`/image PATH` 或 `/binary PATH`。带空格的路径可用引号包裹。

把路径粘贴到 SSH 会话不会传输文件。建议在文件所在电脑运行原生客户端，或先将文件复制到远程主机。客户端识别出不可访问的路径时会给出提示。

单个文件默认上限为 1 GiB。客户端先生成本地加密临时副本，再按 2 MiB 分块上传。请预留相应磁盘空间。断线后可用 `/sync` 从已确认的分块继续上传。原件按需下载。右键点击附件选择**另存为**，或运行 `/save N PATH`。已有文件不会被覆盖。投递序号显示在 `#` 后，也可查看 `chat history` 的第一列。

下面的命令中，`$room` 为房间 UUID，`$position` 为所选消息的投递序号。

```sh
chat send-file "$room" ./notes.pdf
chat send-file "$room" ./picture --as-file
chat send-image "$room" ./picture
chat history "$room" --limit 3
chat download "$room" "$position" ./saved-picture
```

`/file` 检查文件内容并尝试解码 PNG、JPEG、GIF、WebP 和 BMP。预览要求输入文件不超过 64 MiB、总像素不超过 3,200 万、任一边不超过 16,384 像素，且解码内存受限。超限或无法识别的图片按普通文件处理。`/image` 会拒绝此类文件。`/binary` 和 `send-file --as-file` 跳过预览生成。加密缩略图最多 320×192 像素。预览不能证明原件安全，请谨慎打开。

### 消息阅读器

选中缩略图或文件名后再次单击同一附件。普通消息直接在时间线中阅读。用 **↑/↓**、**PgUp/PgDn**、**Home/End** 或滚轮阅读，用 **←/→** 切换附件，按 **S** 填入保存命令，按 **Esc** 返回房间。关闭阅读器后原草稿仍在输入框内。

打开附件会向中继请求原件，中继可以观察到这次访问。阅读器在内存中验证全部分片和已签名的摘要后才会解码。超过 64 MiB 的附件跳过预览下载，保留**另存为**。保存操作独立校验完整文件流。打开文件时本地解码器会接触不可信内容。客户端不会启动外部查看器，也不会访问文档中的链接。

- **图片**使用原图像素和文件方向信息。窗口大小改变时保持宽高比，让完整图片适配可用空间。动图显示首帧。按 **F4** 切换渲染器。
- **源代码和 Markdown** 支持语法高亮、标题、嵌套圆点列表、编号、任务、引用、链接和全框线表格。引用与 GitHub 风格的提示块使用粗竖线。表格外框与表头分隔线使用 `table_frame` 粗线（Dusk 下为纯白色），内部为细线。窄窗口会把宽表按列分组显示。悬停会高亮链接，不会自动打开。按 **R** 在排版与源码之间切换。
- **文本文件**支持 UTF-8 和带字节顺序标记的 UTF-16。预览最多取前 256 KiB、4,096 行，发生截断时会显示提示。普通文本消息可以滚动阅读全文。
- **二进制文件**显示文件大小和最多 512 字节的十六进制内容。不会解析 PDF 页面或解压缩文件。

### 终端图形

使用默认的 `CHAT_IMAGES=auto` 时，TUI 按以下顺序协商图片显示能力。

1. [Kitty 图形协议及 Unicode 占位符](https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders)（Kitty 0.28 起）
2. [iTerm2 内嵌 PNG](https://iterm2.com/documentation-images.html)
3. Sixel
4. Unicode 半块
5. 文字信息，包含文件名、大小和保存操作

编码器不可用时自动降级。部分终端会静默忽略图像，在 SSH 或 tmux 中尤其常见。按 **F4** 在已检测到的协议和纯文字之间轮换，最后回到首选项。启动时可将 `CHAT_IMAGES` 设为 `kitty`、`iterm2`、`sixel` 或 `blocks` 指定渲染器，也可设为 `off` 关闭探测和预览。客户端不会修改 tmux 的透传设置。

仅有基础 Kitty 回复无法确认支持虚拟放置。[VS Code 说明中列出了这项限制](https://code.visualstudio.com/updates/v1_110/)。识别出 VS Code 且图像扩展启用时，`chat` 优先使用 iTerm2，手动选择 Kitty 也会跳过不兼容的协议。通过 SSH 可能无法获取终端标识，客户端会结合实际协议回复进行判断。在 VS Code 中可尝试 `CHAT_IMAGES=iterm2 chat`。在[支持 Sixel 的 Windows Terminal](https://devblogs.microsoft.com/commandline/windows-terminal-preview-1-22-release/) 中可用 `CHAT_IMAGES=sixel chat`，只看到 Sixel 和 Unicode 色块属于预期行为。

## 核验联系人

设备首次收到目录响应时固定账号身份。请同时确认精确用户名和公开昵称，再通过独立可信的渠道比对完整指纹。对方可用 `chat whoami` 或 `/me` 查看自己的指纹。

```sh
chat lookup ren
chat verify ren FINGERPRINT
```

只有完全匹配才会标记为已核验。若账号根密钥发生变化或签名历史冲突，客户端会阻止继续操作。请与对方核实原因。当前设备独立保存固定的身份和人工核验标记，新设备上需要重新核验。

## 添加、撤销和恢复设备

在新设备上运行 `chat login maya --device-name Phone` 或使用 TUI 登录。将 `CHAT_SERVER` 设为原服务地址。如果本地已有该账号，则直接打开。首次登录会创建新设备密钥，并在本地用账号密码解锁根密钥，授权添加设备，无需配对。

用 `chat devices` 查看活跃设备的 ID 和名称。在保留的设备上运行 `chat revoke DEVICE_ID` 撤销其他设备。后续消息使用新密钥，已撤销设备仍可能保留过去的数据。

**所有设备都丢了？** 在全新目录中运行 `chat recover maya --device-name Replacement`。这会用新设备替换现有全部活跃设备，并恢复服务端可用的历史。操作需要当前账户密码和服务端的加密保险库。即使原设备从未下载过那些消息，也可以恢复。

**已知旧密码时改密**，运行 `chat password`。客户端用旧密码打开唯一的解锁槽，再用新盐和新密码重新封装同一个随机主密钥。其他设备下次联网时需要用新密码打开，才能更新本地密码槽。已建立的会话可能持续到过期。之前复制的加密配置仍接受原来的密码。改密不会撤销设备。

**忘记唯一密码** 后没有可用的恢复途径。管理员无法重置，没有额外的恢复码或设备密码。若账户密码泄露，全部已备份的历史都可能暴露。

## 编写 CLI 脚本

用 `chat --help` 查看命令，`chat COMMAND --help` 查看具体参数。CLI 仅使用 HTTP。请保护密码文件和邀请码文件，例如将权限设为 `0600`。使用 `--password-file PATH` 或 `CHAT_PASSWORD_FILE` 可跳过交互输入。请勿直接把密码写进命令行参数。改密时先提供旧密码，再通过 `password --new-password-file PATH` 提供新密码。

脚本可调用 `chat register --email ADDRESS --username USER --otp-stdin`，邀请制注册时加 `--invite-file PATH`。收到邮件后向标准输入写入一行六位验证码。默认使用用户名作为显示名称，可用 `--display-name` 覆盖。

```sh
room=$(chat dm ren)
printf '%s' 'Meet under the clock' | chat send "$room"
chat rooms
chat history "$room" --limit 20
chat history "$room" --offline --offset 20 --limit 20
```

使用 `chat send "$room" --reply-to "$position" "Thanks"` 回复，`send-file` 和 `send-image` 也支持此参数。可用 `chat recall "$room" "$position"` 撤回自己的消息。每个账号的编号相互独立，请使用自己历史中的投递序号。

`dm` 和 `group` 打印房间 UUID，`send` 打印消息 UUID。`rooms` 输出房间 ID、状态、未读数和标题。`history` 按投递顺序输出账号收件序号、发送者和明文，默认显示最近 50 条。读取最新一页会将该房间标为已读。`--offline` 只读取本地加密缓存。标准输出可能将明文留在终端或脚本日志中。

群操作先指定房间 UUID，例如 `chat invite ROOM_ID ren`、`chat accept ROOM_ID` 或 `chat transfer ROOM_ID ren`。长文本请走标准输入。上限为 1,048,576 个 UTF-8 字节，包括末尾的换行。未知类型会标记为暂不支持。

## 常见问题

- **消息待发送** — 再次发送前先运行 `chat sync`。客户端会用已保存的消息 ID 重试同一份密文。若明确因成员列表已过期而被拒绝，请同步后重新发送。
- **密码槽已更新** — 用当前账户密码联网打开配置。离线缓存可能仍保留旧密码槽。
- **未获授权** — 检查账号选择、设备状态和系统时间。已撤销的设备无法登录。
- **无法连接** — 检查域名、CA、时间和代理的[混合 TLS 配置](deploy.md#反向代理)。仅数字回环地址和 `http://localhost` 可使用明文。
- **签名无效、历史冲突或缺少密钥** — 暂停操作并比对指纹，保留设备目录以便排查。在线消息认证失败时，客户端不会自动降级到归档解密。
