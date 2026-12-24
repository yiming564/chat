//! Serialize all uses of the device, including background synchronization.
use super::{
    files::{self, Upload},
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
    Id,
    room::{Action, RoomType},
};
use std::{collections::BTreeMap, sync::Arc};
use time::OffsetDateTime;
use tokio::sync::mpsc;

pub const PAGE: usize = 12;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Focus {
    pub room: Option<Id>,
    pub skip: usize,
}

pub struct Card {
    pub id: Id,
    pub title: String,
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
    pub position: u64,
    pub sender: Id,
    pub heading: String,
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
            position,
            sender: Id::new(),
            heading: "Pat".into(),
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

    fn capture(client: &Client, row: chat_client::Line, people: &[Person]) -> Result<Self> {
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
        let original = Original::from_line(&row)?.map(Arc::new);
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
            quote,
            recalled,
            mentions,
            handle: client.handle(row.user),
            position: row.position,
            sender: row.user,
            heading: client.contact(row.user)?.display().to_owned(),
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
pub struct Summaries(BTreeMap<Id, (u64, bool, Excerpt)>);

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
        if let Some((n, hidden, text)) = self.0.get(&room)
            && *n == pos
            && *hidden == recalled
        {
            return Ok(text.display(current, people));
        }
        let text = Excerpt::capture(c, &c.message(room, pos)?)?;
        let display = text.display(current, people);
        self.0.insert(room, (pos, recalled, text));
        Ok(display)
    }
}

pub struct View {
    pub people: Vec<Person>,
    pub name: String,
    pub cards: Vec<Card>,
    pub focus: Focus,
    pub messages: Vec<Message>,
    pub total: usize,
    pub pending: bool,
}

impl View {
    pub fn selected(&self) -> Option<&Card> {
        self.cards.iter().find(|c| Some(c.id) == self.focus.room)
    }

    pub fn capture(c: &mut Client, mut focus: Focus, cache: &mut Summaries) -> Result<Self> {
        if focus.room.is_none() {
            focus.room = c.rooms().keys().next().copied();
        }
        let people = people::known(c, focus.room);
        let mut total = 0;
        let mut messages = Vec::new();
        if let Some(id) = focus.room {
            let room = c.room(id)?;
            if !(room.kind == RoomType::Direct && room.invitations.contains_key(&c.user())) {
                total = c.history_len(id);
                focus.skip = focus.skip.min(total.saturating_sub(1));
                for row in c.history(id, focus.skip, PAGE)? {
                    messages.push(Message::capture(c, row, &people)?);
                }
                if focus.skip == 0 && c.unread(id) > 0 {
                    c.mark_read(id)?;
                }
            }
        }
        let mut cards = Vec::new();
        for (&id, conversation) in c.rooms() {
            let r = &conversation.room;
            let direct = r.kind == RoomType::Direct;
            let detail = if direct {
                r.recipients()
                    .keys()
                    .copied()
                    .find(|id| *id != c.user())
                    .and_then(|other| c.contacts().get(&other))
                    .map(|person| {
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
                state,
                direct,
                unread: c.unread(id),
                detail,
            });
        }
        Ok(Self {
            people,
            name: format!("@{}", c.username()),
            cards,
            focus,
            messages,
            total,
            pending: c.pending().is_some(),
        })
    }
}

pub enum Task {
    Read,
    Sync,
    Input(String),
    Upload(Upload),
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

pub struct Reply {
    pub view: Result<View>,
    pub result: Result<Outcome>,
    pub retry: Option<(String, Option<u64>)>,
    pub syncing: bool,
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

async fn submit(
    c: &mut Client,
    focus: &mut Focus,
    text: &str,
    reply_to: Option<u64>,
) -> Result<Outcome> {
    let mut result = Outcome::default();
    let selected = focus.room;
    let room = || selected.context("open a room first with /dm @USER or /group NAME");
    if !text.starts_with('/') || text.starts_with("//") {
        c.send_text(room()?, text.strip_prefix('/').unwrap_or(text), reply_to)
            .await?;
        focus.skip = 0;
        if let Err(e) = c.sync().await {
            result.notice = Some(trf!(
                "Message sent. Sync failed ({})",
                "消息已发送，同步失败（{}）",
                error(&e)
            ));
        }
        return Ok(result);
    }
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
        "/sync" => {
            c.sync().await?;
            result.notice = Some(tr("Up to date", "已同步").into());
        }
        "/save" => {
            let usage = tr("Use /save N PATH", "请使用 /save N PATH");
            let (pos, dest) = arg.split_once(' ').context(usage)?;
            let pos = pos.parse::<u64>().context(usage)?;
            let dest = files::destination(dest)?;
            let n = c.download(room()?, pos, &dest).await?;
            result.notice = Some(trf!(
                "Saved {n} bytes to {}",
                "已保存 {n} 字节至 {}",
                dest.display()
            ));
        }
        "/me" => result.panel = Some(identity(c, c.user())?),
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

async fn upload(
    c: &mut Client,
    focus: &mut Focus,
    upload: &Upload,
    reply_to: Option<u64>,
) -> Result<Outcome> {
    let room = focus.room.context("choose an active room")?;
    for path in &upload.paths {
        if let Err(err) = c.send_file(room, path, upload.kind, reply_to).await {
            // The status row clips long paths. Keep the cause visible first.
            bail!("{} · {}", error(&err), path.display());
        }
    }
    focus.skip = 0;
    let notice = match c.sync().await {
        Ok(_) => trf!(
            "Sent {} attachment(s)",
            "已发送 {} 个附件",
            upload.paths.len()
        ),
        Err(e) => trf!(
            "Message sent. Sync failed ({})",
            "消息已发送，同步失败（{}）",
            error(&e)
        ),
    };
    Ok(Outcome {
        notice: Some(notice),
        panel: None,
    })
}

pub async fn work(
    mut client: Client,
    mut cache: Summaries,
    mut jobs: mpsc::Receiver<Job>,
    replies: mpsc::Sender<Reply>,
) {
    while let Some(mut job) = jobs.recv().await {
        let syncing = matches!(job.task, Task::Sync);
        let before = client.pending();
        let result = match &job.task {
            Task::Sync => client.sync().await.map(|_| Outcome::default()),
            Task::Read => Ok(Outcome::default()),
            Task::Upload(file) => upload(&mut client, &mut job.focus, file, job.reply_to).await,
            Task::Input(text) => submit(&mut client, &mut job.focus, text, job.reply_to).await,
            Task::Recall(n) => {
                async {
                    client
                        .recall(job.focus.room.context("choose an active room")?, *n)
                        .await?;
                    client.sync().await?;
                    Ok(Outcome {
                        notice: Some(trf!("Recalled #{n}", "已撤回 #{n}")),
                        ..Outcome::default()
                    })
                }
                .await
            }
        };
        let retry = match job.task {
            Task::Input(text)
                if result.is_err()
                    && (client.pending().is_none() || client.pending() == before) =>
            {
                Some((text, job.reply_to))
            }
            _ => None,
        };
        let view = View::capture(&mut client, job.focus, &mut cache);
        if replies
            .send(Reply {
                view,
                result,
                retry,
                syncing,
            })
            .await
            .is_err()
        {
            break;
        }
    }
}
