//! Serialize all uses of the device, including background synchronization.
use crate::{clean, status};
use anyhow::{Context, Result, bail, ensure};
use chat_client::Client;
use chat_protocol::{
    Id,
    room::{Action, RoomType},
};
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
}

pub struct Message {
    pub heading: String,
    pub text: String,
    pub mine: bool,
    pub breaks: Vec<u32>,
}

pub struct View {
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

    pub fn capture(c: &mut Client, mut focus: Focus) -> Result<Self> {
        if focus.room.is_none() {
            focus.room = c.rooms().keys().next().copied();
        }
        let mut total = 0;
        let mut messages = Vec::new();
        if let Some(id) = focus.room {
            let room = c.room(id)?;
            if !(room.kind == RoomType::Direct && room.invitations.contains_key(&c.user())) {
                total = c.history_len(id);
                focus.skip = focus.skip.min(total.saturating_sub(1));
                for row in c.history(id, focus.skip, PAGE)? {
                    let clock = i64::try_from(row.sent)
                        .ok()
                        .and_then(|n| OffsetDateTime::from_unix_timestamp(n).ok())
                        .map(|t| format!("{} {:02}:{:02} UTC", t.date(), t.hour(), t.minute()))
                        .unwrap_or_else(|| "Unknown time".to_owned());
                    messages.push(Message {
                        heading: format!("{}   {clock}", c.handle(row.user)),
                        text: clean(&row.content.display()?),
                        mine: row.user == c.user(),
                        breaks: Vec::new(),
                    });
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
                    .into_keys()
                    .find(|id| *id != c.user())
                    .and_then(|other| c.contacts().get(&other))
                    .map(|person| {
                        format!(
                            "@{} · {}",
                            person.name(),
                            if person.verified {
                                "verified"
                            } else {
                                "unverified"
                            }
                        )
                    })
                    .unwrap_or_else(|| "private".into())
            } else {
                format!("{} members · owner {}", r.members.len(), c.handle(r.owner))
            };
            cards.push(Card {
                id,
                title: c.title(r),
                state: status(c, r),
                direct,
                unread: c.unread(id),
                detail,
            });
        }
        Ok(Self {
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
}

pub struct Job {
    pub focus: Focus,
    pub task: Task,
}

pub struct Panel {
    pub title: String,
    pub lines: Vec<String>,
}

impl Panel {
    pub fn help() -> Self {
        Self {
            title: "Keyboard & commands".into(),
            lines: vec![
                "Enter           Send message or run command",
                "Alt+Enter       New line     Ctrl+U   Clear draft",
                "Tab / Shift+Tab Switch rooms (or use ↓ / ↑)",
                "PgUp / PgDn     Scroll history and panels",
                "F1 / Esc        Help / close     Ctrl+C   Quit",
                "",
                "/dm USER        Open a private conversation",
                "/group NAME     Create a group",
                "/accept         Accept a request or invitation",
                "/block          Block a private conversation",
                "/decline        Decline a group invitation",
                "/members        Show members and invitations",
                "/invite USER    Invite to this group",
                "/remove USER    Remove a member or invitation",
                "/transfer USER  Transfer ownership",
                "/rename NAME    Rename this group",
                "/leave          Leave this group",
                "/dissolve       Close this group for everyone",
                "",
                "/profile NAME   Change your public display name",
                "/lookup USER    Inspect an account fingerprint",
                "/verify USER FINGERPRINT   Compare and mark verified",
                "/me             Show your own fingerprint",
                "/sync           Retry pending sends and fetch history",
                "//text          Send a literal leading slash",
                "/quit           Close this device session",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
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
    pub retry: Option<String>,
    pub syncing: bool,
}

fn identity(c: &Client, id: Id) -> Result<Panel> {
    let person = c.contact(id)?;
    let mut lines = vec![
        format!("{}  @{}", person.display(), person.name()),
        if id == c.user() {
            "Your account"
        } else if person.verified {
            "Verified on this device"
        } else {
            "Unverified on this device"
        }
        .into(),
        String::new(),
        "Account fingerprint".into(),
        person.fingerprint(),
        String::new(),
        "Compare the full fingerprint over an independent channel.".into(),
    ];
    if id != c.user() {
        lines.push(format!("Then run /verify {} FINGERPRINT", person.name()));
    }
    Ok(Panel {
        title: "Identity".into(),
        lines,
    })
}

fn members(c: &Client, room: Id) -> Result<Panel> {
    let r = c.room(room)?;
    let mut lines = vec![format!("Room {room}"), String::new()];
    for &user in r.members.keys().chain(r.invitations.keys()) {
        let person = c.contact(user)?;
        let role = if r.invitations.contains_key(&user) {
            "invited"
        } else if !matches!(r.kind, RoomType::Direct) && r.owner == user {
            "owner"
        } else {
            "member"
        };
        lines.push(format!(
            "{role:<8} {}  {}  {}",
            c.handle(user),
            person.display(),
            if person.verified { "✓" } else { "" }
        ));
    }
    Ok(Panel {
        title: "Room members".into(),
        lines,
    })
}

async fn submit(c: &mut Client, focus: &mut Focus, text: &str) -> Result<Outcome> {
    let mut result = Outcome::default();
    let selected = focus.room;
    let room = || selected.context("open a room first with /dm USER or /group NAME");
    if !text.starts_with('/') || text.starts_with("//") {
        c.send(room()?, text.strip_prefix('/').unwrap_or(text))
            .await?;
        focus.skip = 0;
        if let Err(e) = c.sync().await {
            result.notice = Some(format!("Message sent. Sync failed ({e})"));
        }
        return Ok(result);
    }
    ensure!(!text.contains('\n'), "commands must fit on one line");
    let (op, arg) = text.trim().split_once(' ').unwrap_or((text.trim(), ""));
    let arg = arg.trim();
    let name = arg.strip_prefix('@').unwrap_or(arg);
    match op {
        "/sync" => {
            c.sync().await?;
            result.notice = Some("Up to date".into());
        }
        "/me" => result.panel = Some(identity(c, c.user())?),
        "/lookup" => {
            let id = c.lookup(name).await?;
            result.panel = Some(identity(c, id)?);
        }
        "/verify" => {
            let (user, print) = name
                .split_once(' ')
                .context("use /verify USER FINGERPRINT")?;
            c.verify(user, print.trim()).await?;
            result.notice = Some(format!("Verified @{user}"));
        }
        "/profile" => {
            c.set_display(arg.into()).await?;
            result.notice = Some("Display name updated".into());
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
            result.notice = Some(format!("Invited @{name}"));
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
                result.notice = Some(format!("Room updated. Sync failed ({e})"));
            }
        }
    }
    Ok(result)
}

pub async fn work(mut client: Client, mut jobs: mpsc::Receiver<Job>, replies: mpsc::Sender<Reply>) {
    while let Some(mut job) = jobs.recv().await {
        let syncing = matches!(job.task, Task::Sync);
        let before = client.pending();
        let result = match &job.task {
            Task::Sync => client.sync().await.map(|_| Outcome::default()),
            Task::Read => Ok(Outcome::default()),
            Task::Input(text) => submit(&mut client, &mut job.focus, text).await,
        };
        let retry = match job.task {
            Task::Input(text)
                if result.is_err()
                    && (client.pending().is_none() || client.pending() == before) =>
            {
                Some(text)
            }
            _ => None,
        };
        let view = View::capture(&mut client, job.focus);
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
