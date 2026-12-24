//! The popup and help screen share one list of stable command names.
use crate::i18n::tr;

pub struct Command {
    pub name: &'static str,
    pub args: &'static str,
    en: &'static str,
    zh: &'static str,
}

impl Command {
    pub fn usage(&self) -> String {
        if self.args.is_empty() {
            self.name.into()
        } else {
            format!("{} {}", self.name, self.args)
        }
    }

    pub fn description(&self) -> &'static str {
        tr(self.en, self.zh)
    }

    pub fn completion(&self) -> String {
        format!(
            "{}{}",
            self.name,
            if self.args.is_empty() { "" } else { " " }
        )
    }
}

macro_rules! commands {
    ($(($name:literal, $args:literal, $en:literal, $zh:literal)),* $(,)?) => {
        pub const COMMANDS: &[Command] = &[$(Command {
            name: $name, args: $args, en: $en, zh: $zh
        }),*];
    };
}

commands![
    ("/dm", "USER", "Open a private conversation", "发起私聊"),
    ("/group", "NAME", "Create a group", "创建群组"),
    (
        "/file",
        "PATH",
        "Attach a file or detect an image",
        "添加文件或自动识别图片"
    ),
    (
        "/image",
        "PATH",
        "Attach a decodable image",
        "发送可解码的图片"
    ),
    (
        "/binary",
        "PATH",
        "Attach without a preview",
        "按普通文件发送，不生成预览"
    ),
    (
        "/save",
        "N PATH",
        "Save attachment N to a new file",
        "将附件 N 保存到新文件"
    ),
    (
        "/info",
        "[N]",
        "Inspect a message on this page",
        "查看本页消息详情"
    ),
    (
        "/accept",
        "",
        "Accept a request or invitation",
        "接受请求或邀请"
    ),
    ("/block", "", "Block this private conversation", "屏蔽私聊"),
    ("/decline", "", "Decline a group invitation", "拒绝群邀请"),
    (
        "/members",
        "",
        "Show members and invitations",
        "查看成员和邀请"
    ),
    ("/invite", "USER", "Invite to this group", "邀请用户入群"),
    (
        "/remove",
        "USER",
        "Remove a member or invitation",
        "移除成员或撤销邀请"
    ),
    ("/transfer", "USER", "Transfer ownership", "转让群主身份"),
    ("/rename", "NAME", "Rename this group", "修改群名"),
    ("/leave", "", "Leave this group", "退出群组"),
    ("/dissolve", "", "Close this group for everyone", "解散群组"),
    (
        "/profile",
        "NAME",
        "Change your public display name",
        "更改公开显示名称"
    ),
    (
        "/lookup",
        "USER",
        "Inspect an account fingerprint",
        "查看账号指纹"
    ),
    (
        "/verify",
        "USER FINGERPRINT",
        "Compare and mark verified",
        "比对指纹并标为已核验"
    ),
    ("/me", "", "Show your fingerprint", "查看自己的指纹"),
    (
        "/sync",
        "",
        "Retry pending sends and retrieve messages",
        "重试待发消息并拉取新消息"
    ),
    (
        "/accounts",
        "",
        "Lock and choose an account",
        "锁定并选择账号"
    ),
    ("/lock", "", "Lock the current account", "锁定当前账号"),
    (
        "/help",
        "",
        "Show keyboard and mouse controls",
        "查看键盘和鼠标操作"
    ),
    (
        "/images",
        "",
        "Cycle image renderers (F4)",
        "切换图片显示协议（F4）"
    ),
    ("/quit", "", "Close this session", "退出客户端"),
];

pub fn matches(input: &str) -> Vec<&'static Command> {
    if !input.starts_with('/') || input.starts_with("//") || input.contains(char::is_whitespace) {
        return vec![];
    }
    COMMANDS
        .iter()
        .filter(|c| c.name.starts_with(input))
        .collect()
}

pub fn help() -> Vec<String> {
    let mut lines = vec![
        tr(
            "Enter send or run · Alt+Enter new line",
            "Enter 发送或执行 · Alt+Enter 换行",
        ),
        tr(
            "Tab/↑↓ Complete or change rooms",
            "Tab/↑↓ 补全命令或切换房间",
        ),
        tr(
            "PgUp/PgDn Scroll · mouse wheel also works",
            "PgUp/PgDn 滚动，也可以使用鼠标滚轮",
        ),
        tr(
            "Drag the room divider · Alt+←/→ resize · Alt+0 reset",
            "拖动房间分隔线 · Alt+←/→ 调整宽度 · Alt+0 重置",
        ),
        tr(
            "Click a message or F3 for its time and attachment details.",
            "单击消息或按 F3 查看时间和附件详情。",
        ),
        tr(
            "Drop a local file, check the destination, then confirm.",
            "拖放本地文件，检查目标房间后再确认。",
        ),
        tr(
            "F1 help · F2 lock · Esc close · Ctrl+U clear · Ctrl+C quit",
            "F1 帮助 · F2 锁定 · Esc 关闭 · Ctrl+U 清空 · Ctrl+C 退出",
        ),
        tr(
            "//text Send a literal leading slash",
            "//text 发送以斜杠开头的文本",
        ),
        "",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    lines.extend(
        COMMANDS
            .iter()
            .map(|c| format!("{} · {}", c.usage(), c.description())),
    );
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_is_confined_to_command_names() {
        assert!(matches("private /").is_empty());
        assert!(matches("//file").is_empty());
        assert!(matches("/group ").is_empty());
        assert_eq!(matches("/im")[0].completion(), "/image ");
        assert_eq!(matches("/acc").len(), 2);
        assert_eq!(matches("/quit")[0].completion(), "/quit");
        let names = COMMANDS
            .iter()
            .map(|c| c.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(names.len(), COMMANDS.len());
    }
}
