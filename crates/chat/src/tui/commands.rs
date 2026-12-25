//! The popup and help screen share one list of stable command names.
use super::{
    editor::Editor,
    people::{self, Person},
};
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
            if self.args.is_empty() {
                ""
            } else if self.args.starts_with('@') {
                " @"
            } else {
                " "
            }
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
    ("/dm", "@USER", "Open a private conversation", "发起私聊"),
    (
        "/unsent",
        "",
        "Restore a failed draft in this room",
        "恢复当前房间的失败草稿"
    ),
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
        "/reply",
        "N",
        "Reply to a message on this page",
        "回复本页消息"
    ),
    (
        "/recall",
        "N",
        "Recall one of your messages",
        "撤回自己的消息"
    ),
    (
        "/copy",
        "[N]",
        "Copy the selection or a message",
        "复制选区或指定消息"
    ),
    ("/info", "[N]", "Preview a file or image", "预览文件或图片"),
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
    ("/invite", "@USER", "Invite to this group", "邀请用户入群"),
    (
        "/remove",
        "@USER",
        "Remove a member or invitation",
        "移除成员或撤销邀请"
    ),
    ("/transfer", "@USER", "Transfer ownership", "转让群主身份"),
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
        "/avatar",
        "PATH | --clear",
        "Set or remove your public avatar",
        "设置或移除公开头像"
    ),
    (
        "/lookup",
        "@USER",
        "Inspect an account fingerprint",
        "查看账号指纹"
    ),
    (
        "/verify",
        "@USER FINGERPRINT",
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
    ("/accounts", "", "Switch accounts", "切换账号"),
    (
        "/logout",
        "",
        "Remove this local account",
        "登出并移除此本机账号"
    ),
    ("/lock", "", "Lock the current account", "锁定当前账号"),
    ("/devices", "", "List your devices", "查看自己的设备"),
    (
        "/cache",
        "[clear]",
        "Show or clear the attachment cache",
        "查看或清空附件缓存"
    ),
    (
        "/kick",
        "DEVICE",
        "Require sign-in on another device",
        "踢出另一台设备，下次需输入密码"
    ),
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
    (
        "/update",
        "",
        "Check or review a client update",
        "检查或查看客户端更新"
    ),
];

pub fn takes_user(name: &str) -> bool {
    COMMANDS
        .iter()
        .any(|c| c.name == name && c.args.starts_with('@'))
}

pub fn matches(input: &str) -> Vec<&'static Command> {
    if !input.starts_with('/') || input.starts_with("//") || input.contains(char::is_whitespace) {
        return vec![];
    }
    COMMANDS
        .iter()
        .filter(|c| c.name.starts_with(input))
        .collect()
}

#[derive(Clone, Copy)]
pub enum Choice {
    Command(&'static Command),
    Person(usize),
}

/// Match a command name or the username at the cursor. Complete only the
/// first argument of a user command. File paths and fingerprints stay literal.
pub fn choices(editor: &Editor, people: &[Person]) -> Vec<Choice> {
    let text = editor.text.as_str();
    let mut command = None;
    if text.starts_with('/') && !text.starts_with("//") {
        let Some((name, _)) = text.split_once(' ') else {
            return matches(text).into_iter().map(Choice::Command).collect();
        };
        if !takes_user(name) {
            return vec![];
        }
        command = Some(name);
    }
    let Some(range) = people::token(text, editor.cursor) else {
        return vec![];
    };
    if let Some(cmd) = command
        && text[..range.start].trim() != cmd
    {
        return vec![];
    }
    let word = &text[range.start + 1..editor.cursor];
    // Rank exact-case usernames first, then case-insensitive prefixes and
    // display names. Insert the directory spelling even for a fuzzy match.
    let folded = word.to_lowercase();
    let caseful = word
        .chars()
        .any(|ch| ch.is_lowercase() || ch.is_uppercase());
    let mut found = vec![];
    for (i, p) in people.iter().enumerate() {
        let include = match command {
            None => p.member,
            Some("/remove") => !p.own && (p.member || p.invited),
            Some("/transfer") => !p.own && p.member,
            Some("/invite") => !p.own && !p.member && !p.invited,
            Some("/dm" | "/verify") => !p.own,
            _ => true,
        };
        if !include {
            continue;
        }
        let rank = if p.name == word {
            0
        } else if p.name.starts_with(word) {
            1
        } else if p
            .name
            .get(..word.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(word))
        {
            2
        } else if p.display.contains(word)
            || (caseful && p.display.to_lowercase().contains(&folded))
        {
            3
        } else {
            continue;
        };
        found.push((rank, i));
    }
    found.sort_unstable();
    found.into_iter().map(|(_, i)| Choice::Person(i)).collect()
}

pub fn help() -> Vec<String> {
    let mut lines = vec![
        tr(
            "Enter send or run · Alt+Enter new line",
            "Enter 发送或执行 · Alt+Enter 换行",
        ),
        tr(
            "Tab complete · ↑↓ choose · Alt+↑↓ rooms",
            "Tab 补全 · ↑↓ 选择 · Alt+↑↓ 切换房间",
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
            "Click to select · click again or F3 to preview an attachment",
            "单击选中 · 再次单击或按 F3 预览附件",
        ),
        tr(
            "Drag or Shift+↑↓ to extend · Ctrl+C copy · Ctrl+Y paste",
            "拖选或 Shift+↑↓ 扩选 · Ctrl+C 复制 · Ctrl+Y 粘贴",
        ),
        tr(
            "Ctrl+↑↓ select · right-click or F6 actions · Ctrl+R reply",
            "Ctrl+↑↓ 选中 · 右键或 F6 打开菜单 · Ctrl+R 回复",
        ),
        tr(
            "Type @ to mention a member or complete a username.",
            "输入 @ 提及房间成员或补全用户名。",
        ),
        tr(
            "Drop a local file, check the destination, then confirm.",
            "拖放本地文件，检查目标房间后再确认。",
        ),
        tr(
            "F1 help · F2 accounts · Esc close · Ctrl+U clear · Ctrl+D quit",
            "F1 帮助 · F2 账号 · Esc 关闭 · Ctrl+U 清空 · Ctrl+D 退出",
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
    fn command_names_are_unique_and_ignore_message_text() {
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
