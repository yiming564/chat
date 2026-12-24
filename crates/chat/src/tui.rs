mod auth;
mod commands;
mod controls;
use chat_terminal::document;
mod editor;
mod files;
mod graphics;
mod people;
#[cfg(test)]
mod preview;
mod reader;
mod render;
mod selection;
mod session;

use crate::i18n::{error, tr};
use anyhow::{Context, Result, ensure};
use chat_client::{Client, Notification};
use chat_protocol::Id;
use crossterm::{
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers as Mod,
    },
    execute,
};
use editor::Editor;
use futures_util::StreamExt;
use session::{Focus, Job, PAGE, Panel, Reply, Task, View};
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
    Quit,
    Lock,
    Logout,
}

enum Connection {
    Connecting,
    Online,
    Offline,
}

struct Ui {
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
    panel: Option<Panel>,
    panel_offset: usize,
    confirm: Option<controls::Confirm>,
    scroll: usize,
    max_scroll: usize,
    wrap_width: u16,
    height: usize,
    busy: bool,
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
            busy: false,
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
        self.panel = Some(panel);
        self.panel_offset = 0;
        self.confirm = None;
    }

    fn schedule(&mut self, focus: Focus, task: Task) {
        if let Some(Job {
            task: Task::Input(_) | Task::Upload(_) | Task::Recall(_),
            ..
        }) = self.next
        {
            self.notice = Some(tr("Waiting to send", "等待发送").into());
            return;
        }
        let reply_to = match &task {
            Task::Input(s) if !s.starts_with('/') || s.starts_with("//") => self.reply_to.take(),
            Task::Upload(_) => self.reply_to.take(),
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
        match reply.view {
            Ok(view) => {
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
                } else if view.total > self.view.total && !reply.syncing {
                    self.scroll = 0;
                }
                if view.focus != previous || !self.selection.valid(&view.messages) {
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
            Err(e) => self.error = Some(error(&e)),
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
                if let Some((draft, reply_to)) = reply.retry
                    && self.editor.text.is_empty()
                {
                    self.editor.insert(&draft);
                    if reply_to.is_some() {
                        self.reply_to = reply_to;
                    }
                }
            }
        }
        self.busy = false;
        self.command_busy = false;
    }

    fn take_job(&mut self) -> Option<Job> {
        if self.busy {
            return None;
        }
        let job = self.next.take().or_else(|| {
            std::mem::take(&mut self.sync).then_some(Job {
                focus: self.view.focus,
                task: Task::Sync,
                reply_to: None,
            })
        });
        self.command_busy = job
            .as_ref()
            .is_some_and(|job| !matches!(job.task, Task::Sync));
        self.busy = job.is_some();
        job
    }
}

async fn interact(
    terminal: &mut ratatui::DefaultTerminal,
    input: &mut EventStream,
    mut client: Client,
    display: Option<graphics::Display>,
) -> Result<Exit> {
    let mut cache = session::Summaries::default();
    let mut ui = Ui::new(View::capture(&mut client, Focus::default(), &mut cache)?);
    ui.graphics.display = display;
    let api = client.api().clone();
    let mut progress = client.transfers();
    let mut hints = client.api().notifications();
    let (jobs, receiver) = mpsc::channel(1);
    let (sender, mut replies) = mpsc::channel(1);
    let worker = tokio::spawn(session::work(client, cache, receiver, sender));
    let mut fallback = time::interval(Duration::from_secs(20));
    fallback.set_missed_tick_behavior(MissedTickBehavior::Skip);
    fallback.tick().await;
    loop {
        if let Some(job) = ui.take_job() {
            jobs.send(job).await.context("client stopped")?;
        }
        ui.flush_clipboard()?;
        terminal.draw(|f| render::draw(f, &mut ui))?;
        tokio::select! {
            event=input.next()=>match event.transpose()? {
                Some(Event::Key(key)) if ui.key(key)=>break,
                Some(Event::Paste(s))=>ui.paste(&s),
                Some(Event::Mouse(m)) if ui.mouse(m)=>break,
                None=>break,
                _=>{}
            },
            ()=reader::update(&mut ui.reader, &api)=>{},
            changed=progress.changed()=> {
                changed.context("client task stopped")?;
                ui.transfer = *progress.borrow_and_update();
            },
            hint=hints.recv()=>match hint.context("notification task stopped")? {
                Notification::Connected=>{ui.socket=Connection::Online;ui.sync=true;}
                Notification::Update=>ui.sync=true,
                Notification::Offline=>ui.socket=Connection::Offline,
            },
            _=fallback.tick()=>if !matches!(ui.socket,Connection::Online){ui.sync=true;},
            reply=replies.recv()=>ui.apply(reply.context("client task stopped")?),
        }
    }
    worker.abort();
    let _ = worker.await;
    Ok(ui.exit)
}

pub async fn run(
    root: &std::path::Path,
    server: Option<&str>,
    account: Option<&str>,
    ca: Option<&std::path::Path>,
    password_file: Option<&std::path::Path>,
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
        execute!(io::stdout(), EnableBracketedPaste, EnableMouseCapture)?;
        let mut input = EventStream::new();
        tokio::select! {
            result = async {
                let mut first = true;
                while let Some(client)=auth::sign_in(&mut terminal, &mut input, &config, first).await? {
                    let profile = client.profile();
                    match interact(&mut terminal, &mut input, client, display.clone()).await? {
                        Exit::Quit => break,
                        Exit::Logout => profile.logout(root)?,
                        Exit::Lock => {}
                    }
                    first = false;
                }
                Ok(())
            } => result,
            _ = tokio::signal::ctrl_c() => Ok(()),
            _ = term.recv() => Ok(()),
        }
    }.await;
    let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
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
            focus: Focus {
                room: Some(first),
                skip: 0,
            },
            pending: false,
            cards: vec![
                Card {
                    id: first,
                    title: "Evening shift".to_owned(),
                    state: "active",
                    direct: false,
                    unread: 0,
                    detail: "3 members".to_owned(),
                    summary: "Good evening".into(),
                },
                Card {
                    id: second,
                    title: "杨 @Yang".to_owned(),
                    state: "request",
                    direct: true,
                    unread: 0,
                    detail: "unverified".to_owned(),
                    summary: "Private request".into(),
                },
            ],
            messages: vec![Message {
                heading: "Pat".to_owned(),
                handle: "@Pat".into(),
                recalled: false,
                mentions: vec![],
                quote: None,
                sender: first,
                when: session::Timestamp::from_time(::time::OffsetDateTime::UNIX_EPOCH),
                position: 1,
                original: None,
                text: "Long text 文 ✨\n".repeat(55),
                mine: true,
                breaks: vec![],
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
                view: Ok(view),
                result: Ok(Outcome::default()),
                retry: None,
                syncing: false,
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
                    recalled: false,
                    mentions: vec![],
                    quote: None,
                    position: n + 1,
                    when: session::Timestamp::from_time(base + ::time::Duration::minutes(n as i64)),
                    sender: author,
                    text: if n == 0 { "a\nb" } else { "ok" }.into(),
                    original: None,
                    mine: false,
                    breaks: vec![],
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
        ui.view.people = vec![people::Person {
            name: "Pat".into(),
            display: "帕特".into(),
            member: true,
            ..Default::default()
        }];
        ui.editor = Editor::from("hey @pat，ok");
        ui.editor.cursor = 6;
        ui.key(tab);
        assert_eq!(ui.editor.text, "hey @Pat，ok");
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
