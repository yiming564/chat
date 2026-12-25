mod auth;
mod avatar;
mod commands;
mod controls;
use chat_terminal::document;
mod editor;
mod files;
mod graphics;
mod outgoing;
mod people;
#[cfg(test)]
mod preview;
mod reader;
mod render;
mod selection;
mod session;
mod updates;
mod worker;

use crate::i18n::{error, tr};
use anyhow::{Context, Result, ensure};
use chat_client::{Client, Notification};
use chat_protocol::Id;
use crossterm::{
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, EventStream, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers as Mod,
    },
    execute,
};
use editor::Editor;
use futures_util::StreamExt;
use session::{Completed, Focus, Job, PAGE, Panel, Reply, Task, View};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{self, MissedTickBehavior},
};

static PALETTE: std::sync::OnceLock<crate::palette::Palette> = std::sync::OnceLock::new();

fn colors() -> &'static crate::palette::Palette {
    PALETTE.get_or_init(crate::palette::Palette::default)
}

enum Exit {
    Switch,
    Quit,
    Lock,
    Logout,
}

enum Connection {
    Connecting,
    Online,
    Offline,
}

struct Dialog {
    title: String,
    text: String,
    width: u16,
    breaks: Vec<u32>,
}

struct Ui {
    updates: updates::Updates,
    view: View,
    editor: Editor,
    drafts: BTreeMap<Option<Id>, (Editor, Option<u64>)>,
    reply_to: Option<u64>,
    selection: selection::Selection,
    menu: Option<selection::Menu>,
    clipboard: zeroize::Zeroizing<String>,
    copy_pending: bool,
    notice: Option<String>,
    error: Option<String>,
    socket: Connection,
    reader: Option<reader::Reader>,
    panel: Option<Dialog>,
    panel_offset: usize,
    confirm: Option<controls::Confirm>,
    scroll: usize,
    max_scroll: usize,
    wrap_width: u16,
    height: usize,
    outbox: outgoing::Queue,
    syncing: bool,
    manual_sync: bool,
    transferring: bool,
    focused: bool,
    visible: Vec<Id>,
    receipt: Option<(time::Instant, Id, Vec<Id>)>,
    retry_receipt_at: Option<time::Instant>,
    reading: bool,
    command_busy: bool,
    next: Option<Job>,
    sync: bool,
    exit: Exit,
    controls: controls::Controls,
    graphics: graphics::Graphics,
    transfer: Option<chat_client::Progress>,
}

impl Ui {
    fn new(view: View) -> Self {
        Self {
            updates: updates::Updates::default(),
            view,
            editor: Editor::default(),
            drafts: BTreeMap::new(),
            reply_to: None,
            selection: selection::Selection::default(),
            menu: None,
            clipboard: zeroize::Zeroizing::new(String::new()),
            copy_pending: false,
            notice: None,
            error: None,
            socket: Connection::Connecting,
            reader: None,
            panel: None,
            panel_offset: 0,
            confirm: None,
            scroll: 0,
            max_scroll: 0,
            wrap_width: 0,
            height: 0,
            outbox: outgoing::Queue::default(),
            syncing: false,
            manual_sync: false,
            transferring: false,
            focused: true,
            visible: Vec::new(),
            receipt: None,
            retry_receipt_at: None,
            reading: false,
            command_busy: false,
            next: None,
            sync: true,
            exit: Exit::Quit,
            controls: controls::Controls::default(),
            graphics: graphics::Graphics::default(),
            transfer: None,
        }
    }

    fn open(&mut self, panel: Panel) {
        self.controls.dragging = None;
        self.menu = None;
        self.reader = None;
        self.panel = Some(Dialog {
            title: panel.title,
            text: panel.lines.join("\n"),
            width: 0,
            breaks: Vec::new(),
        });
        self.panel_offset = 0;
        self.confirm = None;
    }

    fn schedule(&mut self, focus: Focus, task: Task) {
        if let Some(Job {
            task: Task::Input(_) | Task::Upload(..) | Task::Recall(_) | Task::Save(_),
            ..
        }) = self.next
        {
            self.notice = Some(tr("Waiting to send", "等待发送").into());
            return;
        }
        let reply_to = match &task {
            Task::Upload(..) => self.reply_to.take(),
            _ => None,
        };
        self.next = Some(Job {
            focus,
            task,
            reply_to,
        });
    }

    fn switch(&mut self, back: bool) {
        let n = self.view.cards.len();
        if n == 0 {
            return;
        }
        let focus = self.next.as_ref().map_or(self.view.focus, |job| job.focus);
        let pos = self
            .view
            .cards
            .iter()
            .position(|c| Some(c.id) == focus.room)
            .unwrap_or_default();
        let next = if back {
            (pos + n - 1) % n
        } else {
            (pos + 1) % n
        };
        self.schedule(
            Focus {
                room: Some(self.view.cards[next].id),
                skip: 0,
            },
            Task::Read,
        );
    }

    fn page(&mut self, older: bool) {
        let jump = self.height.saturating_sub(2).max(1);
        let mut focus = self.view.focus;
        if older {
            if self.scroll < self.max_scroll {
                self.scroll = (self.scroll + jump).min(self.max_scroll);
            } else if self.view.total > focus.skip + PAGE {
                focus.skip += PAGE;
                self.schedule(focus, Task::Read);
            }
        } else if self.scroll > 0 {
            self.scroll = self.scroll.saturating_sub(jump);
        } else if focus.skip > 0 {
            focus.skip = focus.skip.saturating_sub(PAGE);
            self.schedule(focus, Task::Read);
        }
    }

    fn apply(&mut self, reply: Reply) {
        let syncing = matches!(reply.kind, Completed::Sync { .. } | Completed::Receipt);
        match reply.view {
            Some(Ok(view)) => {
                let previous = self.view.focus;
                if view.focus.room != previous.room {
                    self.reader = None;
                    if !self.editor.text.is_empty() || self.reply_to.is_some() {
                        self.drafts.insert(
                            previous.room,
                            (std::mem::take(&mut self.editor), self.reply_to.take()),
                        );
                    }
                    (self.editor, self.reply_to) =
                        self.drafts.remove(&view.focus.room).unwrap_or_default();
                    self.controls.reset();
                    self.scroll = 0;
                } else if view.focus.skip != previous.skip {
                    self.scroll = if view.focus.skip < previous.skip {
                        usize::MAX
                    } else {
                        0
                    };
                } else if view.total > self.view.total && !syncing {
                    self.scroll = 0;
                }
                if view.focus != previous
                    || !self.selection.valid(&self.view.messages, &view.messages)
                {
                    self.selection.clear();
                    self.menu = None;
                }
                if self.reader.as_ref().is_some_and(|r| {
                    !view
                        .messages
                        .iter()
                        .any(|m| m.position == r.position && m.original.is_some())
                }) {
                    self.reader = None;
                }
                if self
                    .reply_to
                    .is_some_and(|p| view.messages.iter().any(|m| m.position == p && m.recalled))
                {
                    self.reply_to = None;
                }
                self.view = view;
            }
            Some(Err(e)) => self.error = Some(error(&e)),
            None => {}
        }
        self.view.pending = reply.pending.is_some();
        self.outbox
            .reconcile(&reply.confirmed, reply.pending, reply.result.is_ok());
        match reply.kind {
            Completed::Command => self.command_busy = false,
            Completed::Recall(_) => {
                self.command_busy = false;
                self.sync |= reply.result.is_ok() && !matches!(self.socket, Connection::Online);
            }
            Completed::Text(id) => {
                self.outbox.finish(id, reply.result.is_ok(), reply.pending);
                if reply.result.is_ok() && !matches!(self.socket, Connection::Online) {
                    self.sync = true;
                }
            }
            Completed::Sync { more } => {
                self.syncing = false;
                self.sync |= more;
                if !more && std::mem::take(&mut self.manual_sync) && reply.result.is_ok() {
                    self.notice = Some(tr("Up to date", "已同步").into());
                }
            }
            Completed::Receipt => {
                self.reading = false;
                self.retry_receipt_at = reply
                    .result
                    .is_err()
                    .then(|| time::Instant::now() + Duration::from_secs(20));
                if reply.result.is_ok() && !matches!(self.socket, Connection::Online) {
                    self.sync = true;
                }
            }
            Completed::Transfer => {
                self.transferring = false;
                if reply.result.is_ok() && !matches!(self.socket, Connection::Online) {
                    self.sync = true;
                }
            }
        }
        match reply.result {
            Ok(outcome) => {
                if let Some(panel) = outcome.panel {
                    self.open(panel);
                }
                if outcome.notice.is_some() {
                    self.notice = outcome.notice;
                }
            }
            Err(e) => {
                self.error = Some(error(&e));
                if self.editor.text.is_empty() && self.reply_to.is_none() {
                    if let Some(draft) = reply.retry {
                        self.editor.insert(&draft);
                    } else if matches!(reply.kind, Completed::Text(_)) {
                        self.recover();
                    }
                }
            }
        }
    }

    fn recover(&mut self) {
        if let Some((text, reply)) = self.outbox.failed(self.view.focus.room) {
            self.editor.insert(&text);
            self.reply_to = reply;
        } else {
            self.notice = Some(tr("No failed draft in this room", "当前房间没有失败草稿").into());
        }
    }

    fn take_job(&mut self) -> Option<Job> {
        if !self.command_busy
            && let Some(job) = self.next.take()
        {
            if matches!(job.task, Task::Upload(..) | Task::Save(_)) {
                self.transferring = true;
            } else {
                self.command_busy = true;
            }
            return Some(job);
        }
        if !self.view.pending
            && let Some(job) = self.outbox.dispatch()
        {
            return Some(job);
        }
        if self.sync && !self.syncing {
            self.sync = false;
            self.syncing = true;
            return Some(Job {
                focus: self.view.focus,
                task: Task::Sync(self.manual_sync),
                reply_to: None,
            });
        }
        None
    }

    fn arm_receipt(&mut self) -> Option<time::Instant> {
        if self.visible.is_empty()
            || !self.focused
            || self.reading
            || self.command_busy
            || self.view.pending
            || self.view.focus.skip != 0
            || self.scroll != 0
            || self.outbox.unsent()
        {
            self.receipt = None;
            return None;
        }
        let room = self.view.focus.room?;
        if let Some((deadline, id, ids)) = &mut self.receipt
            && *id == room
        {
            for &row in &self.visible {
                if !ids.contains(&row) {
                    ids.push(row)
                }
            }
            if ids.len() > chat_protocol::MAX_PAGE {
                ids.drain(..ids.len() - chat_protocol::MAX_PAGE);
            }
            return Some(*deadline);
        }
        let mut deadline = time::Instant::now() + Duration::from_millis(500);
        if let Some(retry) = self.retry_receipt_at {
            deadline = deadline.max(retry);
        }
        self.receipt = Some((deadline, room, self.visible.clone()));
        Some(deadline)
    }
}

async fn interact(
    terminal: &mut ratatui::DefaultTerminal,
    input: &mut EventStream,
    client: Client,
    display: Option<graphics::Display>,
    updates: &mut updates::Updates,
) -> Result<Exit> {
    let mut cache = session::Summaries::default();
    let mut ui = Ui::new(View::capture(&client, Focus::default(), &mut cache)?);
    ui.graphics.display = display;
    ui.updates = std::mem::take(updates);
    let api = client.api().clone();
    let mut progress = client.transfers();
    let mut hints = client.api().notifications();
    let (jobs, receiver) = mpsc::channel(8);
    let (sender, mut replies) = mpsc::channel(8);
    let worker = tokio::spawn(worker::work(client, ui.view.focus, cache, receiver, sender));
    let mut exiting = false;
    let mut fallback = time::interval(Duration::from_secs(20));
    fallback.set_missed_tick_behavior(MissedTickBehavior::Skip);
    fallback.tick().await;
    loop {
        if exiting && !ui.outbox.unsent() {
            break;
        }
        while let Some(job) = ui.take_job() {
            jobs.send(job).await.context("client stopped")?;
        }
        ui.flush_clipboard()?;
        terminal.draw(|f| render::draw(f, &mut ui))?;
        let receipt = ui.arm_receipt();
        tokio::select! {
            ()=api.ended()=>{ui.exit=Exit::Lock;break;}
            event=input.next()=>{
                let exit = match event.transpose()? {
                    Some(Event::Key(key)) => ui.key(key),
                    Some(Event::Paste(s))=>{ui.paste(&s);false},
                    Some(Event::Mouse(m))=>ui.mouse(m),
                    Some(Event::FocusGained)=>{ui.focused=true;false}
                    Some(Event::FocusLost)=>{ui.focused=false;false}
                    None=>break,
                    _=>false
                };
                if exit {
                    if matches!(ui.exit, Exit::Lock) || exiting || !ui.outbox.unsent() {break;}
                    exiting = true;
                    ui.notice = Some(tr("Waiting for sends. Quit again to discard unsent drafts.", "正在发送，再次退出会丢弃未发送草稿。").into());
                } else {
                    exiting = false;
                }
            },
            ()=async {
                match receipt {
                    Some(deadline) => time::sleep_until(deadline).await,
                    None => std::future::pending().await,
                }
            } => if let Some((_, room, ids))=ui.receipt.take() {
                ui.reading = true;
                jobs.send(Job {focus: Focus {room:Some(room),skip:0}, task:Task::Receipt(ids), reply_to:None}).await.context("client stopped")?;
            },
            ()=reader::update(&mut ui.reader, &api)=>{},
            event=ui.updates.poll()=>if let Some(result) = event {ui.updated(result)},
            changed=progress.changed()=> {
                changed.context("client task stopped")?;
                ui.transfer = *progress.borrow_and_update();
            },
            hint=hints.recv()=>match hint.context("notification task stopped")? {
                Notification::Connected=>ui.socket=Connection::Online,
                Notification::Update=>ui.sync=true,
                Notification::Offline=>ui.socket=Connection::Offline,
            },
            _=fallback.tick()=>if !matches!(ui.socket,Connection::Online) || ui.outbox.awaiting_echo() || ui.view.pending {ui.sync=true;},
            reply=replies.recv()=>ui.apply(reply.context("client task stopped")?),
        }
    }
    worker.abort();
    if matches!(ui.exit, Exit::Lock) {
        // Hide the conversation even while a cancelled writer finishes a
        // synchronous profile save. Never wait for the network to lock.
        let _ = terminal.clear();
    }
    let _ = worker.await;
    *updates = ui.updates;
    Ok(ui.exit)
}

pub async fn run(
    root: &std::path::Path,
    server: Option<&str>,
    account: Option<&str>,
    ca: Option<&std::path::Path>,
    password_file: Option<&std::path::Path>,
    auto_update: bool,
) -> Result<()> {
    ensure!(
        io::stdout().is_terminal() && io::stdin().is_terminal(),
        "the TUI requires a terminal. Try chat --help for CLI commands"
    );
    let path = crate::palette::theme_path(root);
    let palette = crate::palette::Palette::load(&path).with_context(|| {
        format!(
            "{} {}",
            tr("Cannot load theme", "无法读取主题"),
            path.display()
        )
    })?;
    let _ = PALETTE.set(palette);
    let mut terminal = ratatui::try_init()?;
    let config = auth::Launch {
        root,
        server,
        account,
        ca,
        password_file,
    };
    let result = async {
        #[cfg(unix)]
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        #[cfg(windows)]
        let mut term = tokio::signal::windows::ctrl_close()?;
        let display = graphics::detect();
        execute!(io::stdout(), EnableBracketedPaste, EnableMouseCapture, EnableFocusChange)?;
        let mut input = EventStream::new();
        tokio::select! {
            result = async {
                let mut first = true;
                let mut updates = updates::Updates::new(auto_update);
                while let Some(client)=auth::sign_in(&mut terminal, &mut input, &config, first).await? {
                    let profile = client.profile();
                    match interact(&mut terminal, &mut input, client, display.clone(), &mut updates).await? {
                        Exit::Quit => break,
                        Exit::Logout => profile.logout(root)?,
                        Exit::Lock => profile.lock(root)?,
                        Exit::Switch => {}
                    }
                    first = false;
                }
                Ok(())
            } => result,
            _ = tokio::signal::ctrl_c() => Ok(()),
            _ = term.recv() => Ok(()),
        }
    }.await;
    let _ = execute!(
        io::stdout(),
        DisableFocusChange,
        DisableMouseCapture,
        DisableBracketedPaste
    );
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use session::{Card, Message, Outcome};

    fn view(first: Id, second: Id) -> View {
        View {
            people: vec![],
            name: "@Pat".to_owned(),
            avatar: avatar::Avatar::initial("Pat", "Pat"),
            focus: Focus {
                room: Some(first),
                skip: 0,
            },
            pending: false,
            room_head: Some([0; 64].into()),
            cards: vec![
                Card {
                    id: first,
                    title: "Evening shift".to_owned(),
                    avatar: avatar::Avatar::initial("Evening shift", ""),
                    state: "active",
                    direct: false,
                    unread: 0,
                    detail: "3 members".to_owned(),
                    summary: "Good evening".into(),
                },
                Card {
                    id: second,
                    title: "杨 @Yang".to_owned(),
                    avatar: avatar::Avatar::initial("杨", "Yang"),
                    state: "request",
                    direct: true,
                    unread: 0,
                    detail: "unverified".to_owned(),
                    summary: "Private request".into(),
                },
            ],
            messages: vec![Message {
                sender: first,
                mine: true,
                ..Message::sample(1, &"Long text 文 ✨\n".repeat(55))
            }],
            total: 1,
        }
    }

    fn frame(ui: &mut Ui, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| render::draw(f, ui)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    #[test]
    fn narrow_screens_and_scroll() {
        let mut ui = Ui::new(view(Id::new(), Id::new()));
        for (w, h) in [(1, 1), (25, 7), (28, 10), (49, 18), (72, 13), (120, 36)] {
            let output = frame(&mut ui, w, h);
            if w >= 28 {
                assert!(output.contains("chat"));
            }
        }
        assert!(ui.max_scroll > 0);
        ui.page(true);
        assert!(ui.scroll > 0);
        ui.open(Panel::help());
        ui.panel_offset = 100;
        assert!(frame(&mut ui, 90, 12).contains("/quit"));
        frame(&mut ui, 28, 10);
    }

    #[test]
    fn room_width_survives_narrow_windows_and_resets_on_demand() {
        let mut ui = Ui::new(view(Id::new(), Id::new()));
        let width = |ui: &mut Ui, columns| {
            frame(ui, columns, 19);
            ui.controls.sidebar.map_or(0, |area| area.width)
        };
        assert_eq!(width(&mut ui, 120), 30);
        for _ in 0..6 {
            ui.key(KeyEvent::new(KeyCode::Right, Mod::ALT));
            width(&mut ui, 120);
        }
        assert_eq!(width(&mut ui, 120), 42);
        assert_eq!(width(&mut ui, 72), 36);
        assert_eq!(width(&mut ui, 63), 0);
        assert_eq!(width(&mut ui, 120), 42);
        ui.key(KeyEvent::new(KeyCode::Char('0'), Mod::ALT));
        assert_eq!(width(&mut ui, 120), 30);
        for _ in 0..22 {
            ui.key(KeyEvent::new(KeyCode::Left, Mod::ALT));
            width(&mut ui, 120);
        }
        assert_eq!(width(&mut ui, 120), 16);
        assert_eq!(ui.editor.text, "");
    }

    #[test]
    fn switching_rooms_keeps_drafts_and_hides_requests() {
        let (one, two) = (Id::new(), Id::new());
        let mut ui = Ui::new(view(one, two));
        ui.editor.insert("unfinished draft");
        ui.switch(false);
        let job = ui.take_job().unwrap();
        assert_eq!(job.focus.room, Some(two));
        assert!(!ui.submit(false));
        assert!(ui.next.is_none());
        let mut request = view(one, two);
        request.focus = job.focus;
        request.messages.clear();
        request.total = 0;
        let apply = |ui: &mut Ui, view| {
            ui.apply(Reply {
                view: Some(Ok(view)),
                result: Ok(Outcome::default()),
                retry: None,
                kind: Completed::Command,
                confirmed: vec![],
                pending: None,
            })
        };
        apply(&mut ui, request);
        let screen = frame(&mut ui, 100, 26);
        assert!(
            screen.contains("Private request")
                && screen.contains("/block")
                && screen.contains("@Yang")
        );
        assert!(!screen.contains("unfinished draft"));
        apply(&mut ui, view(one, two));
        assert_eq!(ui.editor.text, "unfinished draft");
    }

    #[test]
    fn pending_text_stays_in_its_room_until_authenticated_delivery() {
        let (id, other) = (Id::new(), Id::new());
        let mut ui = Ui::new(view(id, other));
        ui.syncing = true;
        ui.reply_to = Some(1);
        ui.editor.insert("//literal");
        ui.submit(false);
        let first = ui.take_job().unwrap();
        let Task::Text(token, head, _) = first.task else {
            panic!()
        };
        assert_eq!(first.reply_to, Some(1));
        assert_eq!(Some(head), ui.view.room_head);
        assert_eq!(first.focus.room, Some(id));
        ui.editor.insert("second");
        ui.submit(false);
        assert!(ui.take_job().is_none());
        let before = frame(&mut ui, 96, 18);
        assert!(before.contains("/literal") && before.contains("Queued"));
        ui.view.focus.room = Some(other);
        assert!(!frame(&mut ui, 96, 18).contains("/literal"));
        ui.outbox.finish(token, false, Some(token));
        ui.outbox.reconcile(&[], Some(token), true);
        assert!(ui.take_job().is_none());
        ui.outbox.reconcile(&[], None, true);
        ui.view.room_head = Some([1; 64].into());
        let next = ui.take_job().unwrap();
        assert!(matches!(next.task, Task::Text(_, pinned, _) if pinned == head));
        assert_eq!(next.focus.room, Some(id));
        assert!(next.reply_to.is_none());
        ui.view.focus.room = Some(id);
        assert!(frame(&mut ui, 96, 18).contains("/literal"));
        ui.outbox.reconcile(&[token], None, true);
        assert!(!frame(&mut ui, 96, 18).contains("/literal"));
    }

    #[test]
    fn read_markers_require_an_unobscured_focused_latest_view() {
        let mut ui = Ui::new(view(Id::new(), Id::new()));
        let mut incoming = Message::sample(1, "incoming");
        incoming.unread = true;
        ui.view.messages = vec![incoming];
        frame(&mut ui, 80, 20);
        assert!(ui.arm_receipt().is_some());
        ui.focused = false;
        assert!(ui.arm_receipt().is_none() && ui.receipt.is_none());
        ui.focused = true;
        ui.scroll = 1;
        assert!(ui.arm_receipt().is_none());
        ui.scroll = 0;
        ui.open(Panel::help());
        frame(&mut ui, 80, 20);
        assert!(ui.arm_receipt().is_none());
        ui.panel = None;
        ui.view.focus.skip = 1;
        frame(&mut ui, 80, 20);
        assert!(ui.arm_receipt().is_none());
    }

    #[test]
    fn compact_rows_keep_individual_times_and_split_at_local_midnight() {
        let id = Id::new();
        let other = Id::new();
        let mut ui = Ui::new(view(id, other));
        let base = ::time::OffsetDateTime::from_unix_timestamp(1_735_747_140)
            .unwrap()
            .replace_time(::time::Time::from_hms(23, 58, 38).unwrap())
            .replace_offset(::time::UtcOffset::from_hms(5, 30, 0).unwrap());
        ui.view.messages = (0..4)
            .map(|n| {
                let author = if n == 3 { other } else { id };
                Message {
                    heading: if author == id { "First" } else { "Next" }.into(),
                    handle: if author == id { "@First" } else { "@Next" }.into(),
                    when: session::Timestamp::from_time(base + ::time::Duration::minutes(n as i64)),
                    sender: author,
                    ..Message::sample(n + 1, if n == 0 { "a\nb" } else { "ok" })
                }
            })
            .collect();
        let screen = frame(&mut ui, 92, 24);
        assert_eq!(screen.matches("@First").count(), 2);
        assert_eq!(screen.matches("@Next").count(), 1);
        for stamp in ["23:58", "23:59", "00:00", "00:01"] {
            assert_eq!(screen.matches(stamp).count(), 1);
        }
        let stamps = &ui.view.messages;
        assert_ne!(stamps[1].when.day, stamps[2].when.day);
        assert!(screen.contains(&stamps[2].when.day));
        for _ in 0..2 {
            ui.key(KeyEvent::new(KeyCode::Up, Mod::CONTROL));
        }
        assert!(frame(&mut ui, 92, 24).contains("00:00:38 UTC+05:30"));
        assert!(frame(&mut ui, 28, 10).contains("00:00:38 UTC+05:30"));
        ui.key(KeyEvent::new(KeyCode::F(3), Mod::NONE));
        assert!(ui.reader.is_none());
    }

    #[test]
    fn tab_never_switches_rooms_and_replaces_only_the_mention_at_the_cursor() {
        let mut ui = Ui::new(view(Id::new(), Id::new()));
        let tab = KeyEvent::new(KeyCode::Tab, Mod::NONE);
        ui.key(tab);
        ui.key(KeyEvent::new(KeyCode::BackTab, Mod::SHIFT));
        assert!(ui.next.is_none());
        ui.view.people = vec![people::Person::member("Pat", "帕特")];
        ui.editor = Editor::from("hey @pat，ok");
        ui.editor.cursor = 6;
        ui.key(tab);
        assert_eq!(ui.editor.text, "hey @Pat，ok");
        ui.editor = Editor::from("请通知 @帕");
        ui.key(tab);
        assert_eq!(ui.editor.text, "请通知 @Pat ");
        ui.editor = Editor::from("/dm");
        ui.controls.reset();
        ui.key(tab);
        assert_eq!(ui.editor.text, "/dm @");
        ui.key(tab);
        assert_eq!(ui.editor.text, "/dm @Pat ");
        ui.key(tab);
        assert!(ui.next.is_none());
    }

    #[test]
    fn completions_require_an_explicit_submit_and_survive_resizing() {
        let mut ui = Ui::new(view(Id::new(), Id::new()));
        ui.editor.insert("/dis");
        for (w, h) in [(28, 10), (30, 12), (72, 14), (110, 28)] {
            frame(&mut ui, w, h);
        }
        ui.key(KeyEvent::new(KeyCode::Tab, Mod::NONE));
        assert_eq!(ui.editor.text, "/dissolve");
        assert!(ui.next.is_none() && ui.confirm.is_none());
        ui.key(KeyEvent::new(KeyCode::Enter, Mod::NONE));
        assert!(ui.confirm.is_some() && ui.next.is_none());
        ui.key(KeyEvent::new(KeyCode::Esc, Mod::NONE));
        assert!(ui.next.is_none() && ui.confirm.is_none());
    }

    #[test]
    fn room_closure_needs_an_explicit_keystroke() {
        let mut ui = Ui::new(view(Id::new(), Id::new()));
        ui.editor.insert("/dissolve");
        assert!(!ui.submit(false));
        assert!(ui.next.is_none() && ui.confirm.is_some());
        ui.key(KeyEvent::new(KeyCode::Char('y'), Mod::NONE));
        assert!(matches!(ui.take_job().unwrap().task,Task::Input(command) if command=="/dissolve"));
    }
}
