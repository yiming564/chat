//! Concurrent reads and transfers, with one writer for the durable device state.
use super::{
    avatar::{Avatar, Pictures},
    files::Upload,
    people::{self, Mention, Person},
};
use crate::{
    clean,
    i18n::{error, tr, trf},
    status,
};
use anyhow::{Context, Result, bail, ensure};
use chat_client::{Client, Original};
use chat_protocol::{
    Hash, Id,
    room::{Action, RoomType},
};
use std::{collections::BTreeMap, sync::Arc};
use time::OffsetDateTime;

pub const PAGE: usize = 12;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Focus {
    pub room: Option<Id>,
    pub skip: usize,
}

pub struct Card {
    pub id: Id,
    pub title: String,
    pub avatar: Avatar,
    pub state: &'static str,
    pub direct: bool,
    pub unread: usize,
    pub detail: String,
    pub summary: String,
}

pub struct Timestamp {
    pub day: String,
    pub short: String,
    pub full: String,
}

impl Timestamp {
    fn local(seconds: u64) -> Self {
        if let Some(utc) = i64::try_from(seconds)
            .ok()
            .and_then(|n| OffsetDateTime::from_unix_timestamp(n).ok())
        {
            let offset = time::UtcOffset::local_offset_at(utc).unwrap_or(time::UtcOffset::UTC);
            let t = utc.checked_to_offset(offset).unwrap_or(utc);
            return Self::from_time(t);
        }
        let unknown = tr("Unknown date", "日期未知");
        Self {
            day: unknown.into(),
            short: "--:--".into(),
            full: unknown.into(),
        }
    }

    pub fn from_time(t: OffsetDateTime) -> Self {
        let day = t.date().to_string();
        let short = format!("{:02}:{:02}", t.hour(), t.minute());
        let zone = t.offset().to_string();
        let zone = zone.strip_suffix(":00").unwrap_or(&zone);
        let full = format!("{day} {short}:{:02} UTC{zone}", t.second());
        Self { day, short, full }
    }
}

pub struct Message {
    pub id: Id,
    pub read: bool,
    pub unread: bool,
    pub position: u64,
    pub sender: Id,
    pub heading: String,
    pub avatar: Avatar,
    pub handle: String,
    pub recalled: bool,
    pub quote: Option<String>,
    pub mentions: Vec<Mention>,
    pub when: Timestamp,
    pub text: String,
    pub original: Option<Arc<Original>>,
    pub mine: bool,
    pub breaks: Vec<u32>,
}

impl Message {
    #[cfg(test)]
    pub fn sample(position: u64, text: &str) -> Self {
        Self {
            id: Id::new(),
            read: false,
            unread: false,
            position,
            sender: Id::new(),
            heading: "Pat".into(),
            avatar: Avatar::initial("Pat", ""),
            handle: "@Pat".into(),
            recalled: false,
            quote: None,
            mentions: vec![],
            when: Timestamp::from_time(OffsetDateTime::UNIX_EPOCH),
            text: text.into(),
            original: None,
            mine: false,
            breaks: vec![],
        }
    }

    pub fn caption(name: &str, kind: &str, size: u64, position: u64) -> String {
        let display = if size < 1024 {
            format!("{size} {}", tr("bytes", "字节"))
        } else {
            let (unit, scale) = if size >= 1 << 30 {
                ("GiB", 1 << 30)
            } else if size >= 1 << 20 {
                ("MiB", 1 << 20)
            } else {
                ("KiB", 1 << 10)
            };
            format!("{:.1} {unit}", size as f64 / f64::from(scale))
        };
        format!("{name} · {kind} · {display} · #{position}")
    }

    fn capture(
        client: &Client,
        row: chat_client::Line,
        people: &[Person],
        pictures: &mut Pictures,
    ) -> Result<Self> {
        let recalled = client.recalled(row.position);
        let quote = if row.reply_to.is_none() {
            None
        } else {
            Some(match client.quoted(&row)? {
                Some(parent) => format!(
                    "{} {} · {}",
                    client.contact(parent.user)?.display(),
                    client.handle(parent.user),
                    Excerpt::capture(client, &parent)?.display(client.room(row.room)?, people)
                ),
                None => tr("Original unavailable", "原消息不可见").into(),
            })
        };
        let original = client.original(&row)?.map(Arc::new);
        let text = if recalled {
            tr("[recalled]", "[已撤回]").into()
        } else if let Some(a) = &original {
            let kind = if let Some(p) = a.preview() {
                format!(
                    "{} {} {}×{}",
                    tr("Image", "图片"),
                    p.format,
                    p.width,
                    p.height
                )
            } else {
                tr("File", "文件").into()
            };
            Self::caption(a.name(), &kind, a.size(), row.position)
        } else {
            clean(&row.content.display()?)
        };
        let (text, mentions) = if original.is_some() || recalled {
            (text, vec![])
        } else {
            people::expand(text, people)
        };
        Ok(Self {
            id: row.id,
            read: client.read_by_peer(row.position),
            unread: !recalled
                && row.user != client.user()
                && row.position > client.rooms()[&row.room].read,
            quote,
            recalled,
            mentions,
            handle: client.handle(row.user),
            position: row.position,
            sender: row.user,
            heading: client.contact(row.user)?.display().to_owned(),
            avatar: pictures.get(client.contact(row.user)?),
            when: Timestamp::local(row.sent),
            text,
            original,
            mine: row.user == client.user(),
            breaks: Vec::new(),
        })
    }
}

// Cache raw excerpts so renames and changes in membership are reflected
// without reopening vault files. Attachment names are always literal.
enum Excerpt {
    Text(String),
    Label(String),
}

impl Excerpt {
    fn capture(c: &Client, line: &chat_client::Line) -> Result<Self> {
        if c.recalled(line.position) {
            return Ok(Self::Label(tr("[recalled]", "[已撤回]").into()));
        }
        if let Some(file) = Original::from_line(line)? {
            let tag = if file.preview().is_some() {
                tr("Image", "图片")
            } else {
                tr("File", "文件")
            };
            return Ok(Self::Label(format!("[{tag}] {}", file.name())));
        }
        let value = line.content.display()?;
        let short: String = value.chars().take(160).collect();
        Ok(Self::Text(
            clean(&short)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        ))
    }

    fn display(&self, room: &chat_protocol::room::Room, people: &[Person]) -> String {
        match self {
            Self::Label(s) => s.clone(),
            Self::Text(s) => {
                people::expand_if(s.clone(), people, |p| room.members.contains_key(&p.id)).0
            }
        }
    }
}

// Only decrypt a room's last row again when the preview has changed.
#[derive(Default)]
pub struct Summaries {
    excerpts: BTreeMap<Id, (u64, bool, Excerpt)>,
    pictures: Pictures,
}

impl Summaries {
    fn get(
        &mut self,
        c: &Client,
        room: Id,
        state: &str,
        direct: bool,
        people: &[Person],
    ) -> Result<String> {
        if state == "request" {
            return Ok(if direct {
                tr("Private request", "私聊请求")
            } else {
                tr("Group invitation", "群组邀请")
            }
            .into());
        }
        let Some(pos) = c.last_position(room) else {
            return Ok(tr("No messages yet", "暂无消息").into());
        };
        let recalled = c.recalled(pos);
        let current = c.room(room)?;
        if let Some((n, hidden, text)) = self.excerpts.get(&room)
            && *n == pos
            && *hidden == recalled
        {
            return Ok(text.display(current, people));
        }
        let text = Excerpt::capture(c, &c.message(room, pos)?)?;
        let display = text.display(current, people);
        self.excerpts.insert(room, (pos, recalled, text));
        Ok(display)
    }
}

pub struct View {
    pub people: Vec<Person>,
    pub name: String,
    pub avatar: Avatar,
    pub cards: Vec<Card>,
    pub focus: Focus,
    pub room_head: Option<Hash>,
    pub messages: Vec<Message>,
    pub total: usize,
    pub pending: bool,
}

impl View {
    pub fn selected(&self) -> Option<&Card> {
        self.cards.iter().find(|c| Some(c.id) == self.focus.room)
    }

    pub fn capture(c: &Client, mut focus: Focus, cache: &mut Summaries) -> Result<Self> {
        if focus.room.is_none() {
            focus.room = c.rooms().keys().next().copied();
        }
        let people = people::known(c, focus.room);
        let mut total = 0;
        let mut room_head = None;
        let mut messages = Vec::new();
        if let Some(id) = focus.room {
            let room = c.room(id)?;
            room_head = Some(room.head);
            if !(room.kind == RoomType::Direct && room.invitations.contains_key(&c.user())) {
                total = c.history_len(id);
                focus.skip = focus.skip.min(total.saturating_sub(1));
                for row in c.history(id, focus.skip, PAGE)? {
                    messages.push(Message::capture(c, row, &people, &mut cache.pictures)?);
                }
            }
        }
        let mut cards = Vec::new();
        for (&id, conversation) in c.rooms() {
            let r = &conversation.room;
            let direct = r.kind == RoomType::Direct;
            let peer = if direct {
                r.recipients()
                    .keys()
                    .find(|&&id| id != c.user())
                    .and_then(|other| c.contacts().get(other))
            } else {
                None
            };
            let avatar =
                peer.map_or_else(|| Avatar::initial(&r.title, ""), |p| cache.pictures.get(p));
            let detail = if direct {
                peer.map(|person| {
                    format!(
                        "@{} · {}",
                        person.name(),
                        if person.verified {
                            tr("verified", "已核验")
                        } else {
                            tr("unverified", "未核验")
                        }
                    )
                })
                .unwrap_or_else(|| tr("private", "私聊").into())
            } else {
                trf!(
                    "{} members · owner {}",
                    "{} 名成员 · 群主 {}",
                    r.members.len(),
                    c.handle(r.owner)
                )
            };
            let state = status(c, r);
            cards.push(Card {
                summary: cache.get(c, id, state, direct, &people)?,
                id,
                title: c.title(r),
                avatar,
                state,
                direct,
                unread: c.unread(id),
                detail,
            });
        }
        Ok(Self {
            people,
            name: format!("@{}", c.username()),
            avatar: cache.pictures.get(c.me()?),
            cards,
            focus,
            room_head,
            messages,
            total,
            pending: c.pending().is_some(),
        })
    }
}

pub enum Task {
    Read,
    Sync(bool),
    Input(String),
    Text(Id, Hash, Arc<str>),
    Receipt(Vec<Id>),
    Save(String),
    Upload(Upload, Hash),
    Recall(u64),
}

pub struct Job {
    pub focus: Focus,
    pub task: Task,
    pub reply_to: Option<u64>,
}

pub struct Panel {
    pub title: String,
    pub lines: Vec<String>,
}

impl Panel {
    pub fn help() -> Self {
        Self {
            title: tr("Keyboard & commands", "键盘与命令").into(),
            lines: super::commands::help(),
        }
    }
}

#[derive(Default)]
pub struct Outcome {
    pub panel: Option<Panel>,
    pub notice: Option<String>,
}

pub enum Completed {
    Recall(u64),
    Command,
    Text(Id),
    Sync { more: bool },
    Receipt,
    Transfer,
}

pub struct Reply {
    pub view: Option<Result<View>>,
    pub result: Result<Outcome>,
    pub retry: Option<String>,
    pub kind: Completed,
    pub confirmed: Vec<Id>,
    pub pending: Option<Id>,
}

fn identity(c: &Client, id: Id) -> Result<Panel> {
    let person = c.contact(id)?;
    let mut lines = vec![
        format!("{} @{}", person.display(), person.name()),
        if id == c.user() {
            tr("Your account", "你的账号")
        } else if person.verified {
            tr("Verified on this device", "本设备已核验")
        } else {
            tr("Unverified on this device", "本设备尚未核验")
        }
        .into(),
        String::new(),
        tr("Account fingerprint", "账号指纹").into(),
        person.fingerprint(),
        String::new(),
        tr(
            "Compare the full fingerprint over an independent channel.",
            "请通过独立渠道核对完整指纹。",
        )
        .into(),
    ];
    if id != c.user() {
        lines.push(trf!(
            "Then run /verify @{} FINGERPRINT",
            "确认后运行 /verify @{} FINGERPRINT",
            person.name()
        ));
    }
    Ok(Panel {
        title: tr("Identity", "身份信息").into(),
        lines,
    })
}

fn members(c: &Client, room: Id) -> Result<Panel> {
    let r = c.room(room)?;
    let mut lines = vec![trf!("Room {room}", "房间 {room}"), String::new()];
    for &user in r.members.keys().chain(r.invitations.keys()) {
        let person = c.contact(user)?;
        let role = if r.invitations.contains_key(&user) {
            tr("invited", "受邀者")
        } else if !matches!(r.kind, RoomType::Direct) && r.owner == user {
            tr("owner", "群主")
        } else {
            tr("member", "成员")
        };
        lines.push(format!(
            "{role} · {} {} {}",
            person.display(),
            c.handle(user),
            if person.verified { "✓" } else { "" }
        ));
    }
    Ok(Panel {
        title: tr("Room members", "房间成员").into(),
        lines,
    })
}

pub(super) async fn submit(c: &mut Client, focus: &mut Focus, text: &str) -> Result<Outcome> {
    let mut result = Outcome::default();
    let selected = focus.room;
    let room = || selected.context("open a room first with /dm @USER or /group NAME");
    ensure!(!text.contains('\n'), "commands must fit on one line");
    let (op, arg) = text.trim().split_once(' ').unwrap_or((text.trim(), ""));
    let arg = arg.trim();
    let name = if super::commands::takes_user(op) {
        arg.strip_prefix('@').filter(|s| !s.is_empty()).context(tr(
            "Use @username to identify an account",
            "请用 @username 指定账号",
        ))?
    } else {
        arg
    };
    match op {
        "/me" => result.panel = Some(identity(c, c.user())?),
        "/cache" if matches!(arg, "" | "clear") => {
            result.notice = Some(crate::i18n::cache(c.cache(arg == "clear")?));
        }
        "/devices" => {
            c.sync().await?;
            let lines = c
                .me()?
                .directory
                .verify()?
                .active
                .values()
                .map(|d| {
                    let tag = if d.id == c.device() {
                        tr(" (current)", "（本机）")
                    } else {
                        ""
                    };
                    format!("{}  {}{tag}", d.id, d.name)
                })
                .collect();
            result.panel = Some(Panel {
                title: tr("Devices", "设备").into(),
                lines,
            });
        }
        "/kick" => {
            let device = arg
                .parse()
                .context(tr("Use /kick DEVICE", "请使用 /kick 设备ID"))?;
            c.kick(device).await?;
            result.notice = Some(trf!("Signed out {device}", "已踢出设备 {device}"));
        }
        "/lookup" => {
            let id = c.lookup(name).await?;
            result.panel = Some(identity(c, id)?);
        }
        "/verify" => {
            let (user, print) = name.split_once(' ').context(tr(
                "Use /verify @USER FINGERPRINT",
                "请使用 /verify @USER FINGERPRINT",
            ))?;
            c.verify(user, print.trim()).await?;
            result.notice = Some(trf!("Verified @{user}", "已核验 @{user}"));
        }
        "/profile" => {
            c.set_display(arg.into()).await?;
            result.notice = Some(tr("Display name updated", "显示名称已更新").into());
        }
        "/avatar" => {
            let path = if arg == "--clear" {
                None
            } else {
                Some(super::files::destination(arg)?)
            };
            c.set_avatar(path).await?;
            result.notice = Some(tr("Public avatar updated", "公开头像已更新").into());
        }
        "/dm" => {
            *focus = Focus {
                room: Some(c.direct(name).await?),
                skip: 0,
            }
        }
        "/group" => {
            *focus = Focus {
                room: Some(c.action(None, Action::Group(arg.into())).await?),
                skip: 0,
            }
        }
        "/members" => {
            c.refresh_members(room()?).await?;
            result.panel = Some(members(c, room()?)?);
        }
        "/invite" => {
            c.invite(room()?, name).await?;
            result.notice = Some(trf!("Invited @{name}", "已邀请 @{name}"));
        }
        _ => {
            let action = match (op, arg) {
                ("/accept", "") => Action::Accept,
                ("/block", "") => Action::Block,
                ("/decline", "") => Action::Decline,
                ("/leave", "") => Action::Leave,
                ("/dissolve", "") => Action::Dissolve,
                ("/rename", _) => Action::Rename(arg.into()),
                ("/transfer", _) => Action::Transfer(c.lookup(name).await?),
                ("/remove", _) => Action::Remove(c.lookup(name).await?),
                _ => bail!("unknown command or arguments. Press F1 for help"),
            };
            c.action(Some(room()?), action).await?;
            if let Err(e) = c.sync().await {
                result.notice = Some(trf!(
                    "Room updated. Sync failed ({})",
                    "房间已更新，同步失败（{}）",
                    error(&e)
                ));
            }
        }
    }
    Ok(result)
}
