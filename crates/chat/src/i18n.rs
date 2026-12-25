//! Locale affects only human-facing client text. Protocol and CLI identifiers,
//! tab-separated records, user text, paths and cryptographic data stay unchanged.
#[cfg(not(test))]
pub use chat_terminal::{tr, zh};

// The README test frame is always English, regardless of the developer's locale.
#[cfg(test)]
pub fn zh() -> bool {
    false
}
#[cfg(test)]
pub fn tr<'a>(english: &'a str, _: &'a str) -> &'a str {
    english
}

macro_rules! trf {
    ($en:literal, $cn:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::zh() { format!($cn $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}
pub(crate) use trf;

pub fn cache(usage: chat_client::CacheUsage) -> String {
    let mib = 1024 * 1024;
    trf!(
        "Attachment cache · {} files · {:.2} / {} MiB",
        "附件缓存 · {} 个文件 · {:.2} / {} MiB",
        usage.files,
        usage.bytes as f64 / mib as f64,
        usage.limit / mib
    )
}

// Clap generates its own headings and diagnostic boilerplate separately from
// our translated command descriptions. Keep argument and environment names.
pub fn clap_message(message: &str) -> String {
    [
        ("Usage:", "用法："),
        ("Commands:", "命令："),
        ("Options:", "选项："),
        ("Arguments:", "参数："),
        (
            "Print help (see a summary with '-h')",
            "显示帮助（简要帮助使用 -h）",
        ),
        (
            "Print help (see more with '--help')",
            "显示帮助（详细帮助使用 --help）",
        ),
        ("Print help", "显示帮助"),
        ("Print version", "显示版本"),
        (
            "Print the help of the given subcommand(s)",
            "显示指定子命令的帮助",
        ),
        (
            "Print this message or the help of the given subcommand(s)",
            "显示此帮助或指定子命令的帮助",
        ),
        ("[default: ", "[默认值："),
        ("[env: ", "[环境变量："),
        ("error: ", "错误："),
        ("unrecognized subcommand", "无法识别的子命令"),
        ("unexpected argument", "无法识别的参数"),
        (" found\n", "\n"),
        (
            "the following required arguments were not provided:",
            "缺少以下必填参数：",
        ),
        (
            "For more information, try '--help'.",
            "使用 --help 查看更多信息。",
        ),
        ("tip:", "提示："),
        ("a similar subcommand exists:", "相似的子命令有"),
        ("a similar argument exists:", "相似的参数有"),
        ("invalid value", "无效的值"),
        ("a value is required for", "需要提供参数值"),
        ("but none was supplied", "但没有收到值"),
    ]
    .into_iter()
    .fold(message.to_owned(), |s, (from, to)| s.replace(from, to))
}

pub fn error(err: &anyhow::Error) -> String {
    let s = err.to_string();
    if !zh() {
        return s;
    }
    translate_error(&s)
}

fn translate_error(s: &str) -> String {
    let (text, suffix) = s
        .split_once(" (HTTP ")
        .map_or((s, ""), |(head, _)| (head, &s[head.len()..]));
    let translated = match text {
        "cannot contact chatd" => "无法连接 chatd，请检查服务器地址和网络",
        "use a server origin without credentials, path, query or fragment" => {
            "服务器地址只能包含协议、主机名和端口"
        }
        "relative URL without a base" => "请输入包含协议的完整服务器地址",
        "HTTPS is mandatory outside loopback" => "非回环地址必须使用 HTTPS",
        "no trusted CA certificates" => "没有可信的 CA 证书",
        "invalid server challenge or local clock" => "服务器质询无效或本机时间不准确",
        "authentication required or device inactive" => "需要重新登录或设备已停用",
        "unable to unlock account"
        | "unable to unlock this profile"
        | "could not unlock the local password slot" => "无法解锁账号，请检查用户名和密码",
        "empty secret" | "empty password" => "密码或凭据不能为空",
        "passwords do not match" => "两次输入的密码不一致",
        "password slot changed. Reopen this profile with the current account password" => {
            "密码已更改，请使用当前密码重新登录"
        }
        "password session expired" => "登录会话已过期",
        "missing session envelope" => "缺少免密登录信封",
        "password slot changed" | "account or password slot changed" => {
            "账号或密码槽已变更，请重新登录"
        }
        "unknown device" => "找不到该设备",
        "invalid attachment cache" => "附件缓存目录无效",
        "invalid avatar dimensions" => "头像尺寸无效",
        "cannot open avatar" => "无法打开头像图片",
        "cannot decode avatar" => "无法解码头像，请选择有效图片",
        "image exceeds preview limits" => "图片超过预览限制",
        "use lock on the current device" => "请使用锁定功能锁定本机",
        "set --dir for the device" => "请使用 --dir 指定本地存储目录",
        "input closed" => "输入已关闭",
        "logout cancelled" => "已取消登出",
        "profile changed" => "本机账号已更改，请重新选择",
        "you can only recall your own messages" => "只能撤回自己发送的消息",
        "message already recalled" => "消息已撤回",
        "history index mismatch" | "incomplete legacy history" => "本机历史索引不一致",
        "this profile is already open" => "此账号已在另一个进程中打开",
        "no local account. Run chat register or chat login USER" => {
            "没有本地账号，请运行 chat register 或 chat login USER"
        }
        "multiple accounts. Use chat accounts, --account USER and --server ORIGIN" => {
            "找到多个账号。请用 chat accounts 查看，并用 --account USER 和 --server ORIGIN 指定账号"
        }
        "use an empty profile directory for a new device" => {
            "本地已有此账号，请直接登录或使用新的存储目录"
        }
        "cannot read encrypted device" => "无法读取本地加密设备资料",
        "email registration is not configured on this server"
        | "email registration is not configured" => "服务器尚未配置邮件注册",
        "this server requires --invite-file" => "服务器需要邀请码，请使用 --invite-file",
        "invitation required, expired or already used" => "请输入有效且未使用的邀请码",
        "enter a valid email address" => "请输入有效的邮箱地址",
        "incorrect or expired verification code" => "验证码错误或已过期",
        "this email is already registered. Log in with your username" => {
            "邮箱已注册，请使用用户名登录"
        }
        "username or email is already registered" => "用户名或邮箱已注册",
        "verify your email again" => "请重新验证邮箱",
        "email delivery failed. Try again later" => "邮件发送失败，请稍后再试",
        "rate limit reached" => "操作过于频繁，请稍后再试",
        "database unavailable" | "session store unavailable" => "服务器暂时不可用",
        "record unavailable" => "未找到记录或无权访问",
        "already exists" => "记录已存在",
        "invalid request or unauthorized operation" => "请求无效或没有操作权限",
        "username must start with a letter or digit and use 1-64 ASCII letters, digits, . _ or -" => {
            "用户名须以字母或数字开头，只能使用 1 到 64 个英文字母、数字及 . _ -"
        }
        "name must contain 1-256 UTF-8 bytes without control characters" => {
            "名称须为 1 到 256 个 UTF-8 字节，不能包含控制字符"
        }
        "unknown contact" | "unknown account" => "找不到该账号",
        "fingerprint mismatch" => "指纹不匹配",
        "pinned account identity changed"
        | "account identity changed"
        | "account ID changed for pinned username"
        | "pinned username returned with a new account ID" => {
            "已固定的账号身份发生变化，已阻止操作"
        }
        "cannot request a conversation with yourself" => "无法和自己发起私聊",
        "choose an active room" | "not an active sender" => "请先选择可发送消息的房间",
        "unknown room" => "房间不存在",
        "room closed or replaced" => "房间已关闭或已替换",
        "room is full" => "群组人数已达上限",
        "unknown member" | "not a member" | "actor is not in the room" => "该账号不在房间中",
        "account already in room" => "该账号已在房间中",
        "operation not allowed in this room" => "此房间不允许该操作",
        "no invitation" => "没有待处理的邀请",
        "choose another member" => "请选择其他成员",
        "room changed"
        | "room changed. Sync again"
        | "room recipients changed. Sync again"
        | "device list changed. Sync again"
        | "room, device roster or key period changed"
        | "device directory changed"
        | "device roster changed" => "房间或设备状态已变更，请同步后重试",
        "private conversation unavailable" => "私聊不可用",
        "send rejected. Synchronize and send again" => "发送被拒绝，请同步后重新发送",
        "text exceeds 1 MiB" => "文本超过 1 MiB 限制",
        "text must be 1 byte to 1 MiB" => "文本须为 1 字节到 1 MiB",
        "invalid attachment name" => "附件名称无效",
        "room changed during upload" => "上传期间房间状态已改变，请检查成员后重新发送",
        "upload pending. Sync to retry" => "附件等待上传，请同步后重试",
        "message pending. Sync to retry the identical ciphertext" => {
            "存在待发送消息，请同步以重试相同密文"
        }
        "invalid synchronization page" => "同步分页无效",
        "invalid receipt size" | "receipt too large" => "已读回执大小无效",
        "missing period materials" | "unsolicited period" => "发送周期密钥分发材料无效",
        "invalid image preview" => "图片预览无效",
        "cannot reopen the queued encrypted attachment" => "无法打开待发送的加密附件",
        "invalid encrypted file chunk"
        | "wrong encrypted chunk size"
        | "wrong decrypted chunk size" => "附件分块无效",
        "room has no messages" => "房间暂无消息",
        "unknown message position in this room" => "房间中没有此编号的消息",
        "select a file or image" => "请选择文件或图片消息",
        "expected a UTF-8 filename" => "文件名须为 UTF-8",
        "choose a regular file" => "请选择普通文件",
        "destination exists. Choose a new filename" | "could not save without overwriting" => {
            "目标已存在或无法安全保存，请选择新文件名"
        }
        "source changed while preparing the attachment" => "准备附件时源文件已更改",
        "not a supported, decodable image within preview limits. Use the file command to send the original" => {
            "图片格式不支持、解码失败或超出预览限制。请按普通文件发送"
        }
        "file does not match signed message" => "文件与签名消息不一致",
        "open a room first with /dm USER or /group NAME" => {
            "请先使用 /dm USER 或 /group NAME 打开房间"
        }
        "commands must fit on one line" => "命令只能占一行",
        "unknown command or arguments. Press F1 for help" => "命令或参数无效，按 F1 查看帮助",
        "use /verify USER FINGERPRINT" => "请使用 /verify USER FINGERPRINT",
        "the TUI requires a terminal. Try chat --help for CLI commands" => {
            "交互界面需要终端，使用 chat --help 查看命令"
        }
        _ if text.starts_with("file exceeds the server limit of ") => {
            return text.replacen(
                "file exceeds the server limit of ",
                "文件超过服务器上限 ",
                1,
            );
        }
        _ if text.starts_with("message ")
            && text.ends_with(" pending. Sync to retry the identical ciphertext") =>
        {
            return format!(
                "消息 {} 待发送，请同步以重试相同密文",
                text.split_whitespace().nth(1).unwrap_or_default()
            );
        }
        _ if text.starts_with("No such file or directory") => "文件或目录不存在",
        _ if text.starts_with("Permission denied") => "没有文件访问权限",
        _ => text,
    };
    format!("{translated}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_diagnostics() {
        assert_eq!(
            translate_error("rate limit reached (HTTP 429)"),
            "操作过于频繁，请稍后再试 (HTTP 429)"
        );
        assert_eq!(translate_error("server detail"), "server detail");
    }
}
