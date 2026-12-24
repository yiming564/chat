mod editor;
#[cfg(test)]
mod preview;
mod render;
mod session;

use anyhow::{Context, Result, ensure};
use chat_client::{Client, Notification};
use chat_protocol::Id;
use crossterm::{
    event::{
        DisableBracketedPaste, EnableBracketedPaste, Event, EventStream, KeyCode, KeyEvent,
        KeyEventKind, KeyModifiers as Mod,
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

enum Connection {
    Connecting,
    Online,
    Offline,
}

struct Ui {
    view: View,
    editor: Editor,
    drafts: BTreeMap<Option<Id>, Editor>,
    notice: Option<String>,
    error: Option<String>,
    socket: Connection,
    panel: Option<Panel>,
    panel_offset: usize,
    confirm: bool,
    scroll: usize,
    max_scroll: usize,
    wrap_width: u16,
    height: usize,
    busy: bool,
    command_busy: bool,
    next: Option<Job>,
    sync: bool,
}

impl Ui {
    fn new(view: View) -> Self {
        Self {
            view,
            editor: Editor::default(),
            drafts: BTreeMap::new(),
            notice: None,
            error: None,
            socket: Connection::Connecting,
            panel: None,
            panel_offset: 0,
            confirm: false,
            scroll: 0,
            max_scroll: 0,
            wrap_width: 0,
            height: 0,
            busy: false,
            command_busy: false,
            next: None,
            sync: true,
        }
    }

    fn open(&mut self, panel: Panel) {
        self.panel = Some(panel);
        self.panel_offset = 0;
        self.confirm = false;
    }

    fn schedule(&mut self, focus: Focus, task: Task) {
        if let Some(Job {
            task: Task::Input(_),
            ..
        }) = self.next
        {
            self.notice = Some("Waiting to send".into());
            return;
        }
        self.next = Some(Job { focus, task });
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

    fn submit(&mut self, confirmed: bool) -> bool {
        let text = self.editor.text.trim();
        if text.is_empty() {
            return false;
        }
        if self.editor.text.starts_with('/') {
            match text {
                "/quit" => return true,
                "/help" => {
                    self.open(Panel::help());
                    self.editor = Editor::default();
                    return false;
                }
                "/leave" | "/block" | "/dissolve" if !confirmed => {
                    let title = self
                        .view
                        .selected()
                        .map_or("this room", |c| c.title.as_str());
                    self.open(Panel {
                        title: "Confirm room change".into(),
                        lines: vec![
                            format!("Run {text} in {title}?"),
                            String::new(),
                            "Press Y to continue or Esc to cancel.".into(),
                        ],
                    });
                    self.confirm = true;
                    return false;
                }
                _ => {}
            }
        }
        if self.next.is_some() || self.command_busy {
            self.notice = Some("Another operation is queued. Press Enter again when ready.".into());
            return false;
        }
        let input = std::mem::take(&mut self.editor);
        self.schedule(self.view.focus, Task::Input(input.text));
        false
    }

    fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        if matches!(key.code, KeyCode::Char('c' | 'd')) && key.modifiers.contains(Mod::CONTROL) {
            return true;
        }
        if self.panel.is_some() {
            match key.code {
                KeyCode::Char('y' | 'Y') if self.confirm => {
                    self.panel = None;
                    self.confirm = false;
                    return self.submit(true);
                }
                KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q' | 'n') => {
                    self.panel = None;
                    self.confirm = false;
                }
                KeyCode::PageDown => {
                    self.panel_offset += self.height.saturating_sub(1).clamp(1, 20)
                }
                KeyCode::PageUp => {
                    self.panel_offset = self
                        .panel_offset
                        .saturating_sub(self.height.saturating_sub(1).clamp(1, 20))
                }
                KeyCode::Up => self.panel_offset = self.panel_offset.saturating_sub(1),
                KeyCode::Down => self.panel_offset += 1,
                _ => {}
            }
            return false;
        }
        self.error = None;
        self.notice = None;
        match key.code {
            KeyCode::F(1) => self.open(Panel::help()),
            KeyCode::Esc => self.editor = Editor::default(),
            KeyCode::Enter if !key.modifiers.intersects(Mod::SHIFT | Mod::ALT) => {
                return self.submit(false);
            }
            KeyCode::Tab | KeyCode::Down => self.switch(false),
            KeyCode::BackTab | KeyCode::Up => self.switch(true),
            KeyCode::PageUp => self.page(true),
            KeyCode::PageDown => self.page(false),
            _ => {
                if !self.editor.edit(key) {
                    self.error = Some("1 MiB text limit".into());
                }
            }
        }
        false
    }

    fn apply(&mut self, reply: Reply) {
        match reply.view {
            Ok(view) => {
                let previous = self.view.focus;
                if view.focus.room != previous.room {
                    if !self.editor.text.is_empty() {
                        self.drafts
                            .insert(previous.room, std::mem::take(&mut self.editor));
                    }
                    self.editor = self.drafts.remove(&view.focus.room).unwrap_or_default();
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
                self.view = view;
            }
            Err(e) => self.error = Some(e.to_string()),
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
                self.error = Some(e.to_string());
                if let Some(draft) = reply.retry
                    && self.editor.text.is_empty()
                {
                    self.editor.insert(&draft);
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
            })
        });
        self.command_busy = job
            .as_ref()
            .is_some_and(|job| !matches!(job.task, Task::Sync));
        self.busy = job.is_some();
        job
    }
}

async fn interact(terminal: &mut ratatui::DefaultTerminal, mut client: Client) -> Result<()> {
    let mut ui = Ui::new(View::capture(&mut client, Focus::default())?);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut hints = client.api().notifications();
    let mut input = EventStream::new();
    let (jobs, receiver) = mpsc::channel(1);
    let (sender, mut replies) = mpsc::channel(1);
    let worker = tokio::spawn(session::work(client, receiver, sender));
    let mut fallback = time::interval(Duration::from_secs(20));
    fallback.set_missed_tick_behavior(MissedTickBehavior::Skip);
    fallback.tick().await;
    loop {
        if let Some(job) = ui.take_job() {
            jobs.send(job).await.context("client stopped")?;
        }
        terminal.draw(|f| render::draw(f, &mut ui))?;
        tokio::select! {
            event=input.next()=>match event.transpose()? {
                Some(Event::Key(key))=>if ui.key(key){break;},
                Some(Event::Paste(s)) if ui.panel.is_none()=>{
                    let value=crate::clean(&s.replace("\r\n","\n").replace('\r',"\n"));
                    if !ui.editor.insert(&value){ui.error=Some("Paste exceeds 1 MiB".into());}
                }
                None=>break,
                _=>{}
            },
            hint=hints.recv()=>match hint.context("notification task stopped")? {
                Notification::Connected=>{ui.socket=Connection::Online;ui.sync=true;}
                Notification::Update=>ui.sync=true,
                Notification::Offline=>ui.socket=Connection::Offline,
            },
            _=fallback.tick()=>if !matches!(ui.socket,Connection::Online){ui.sync=true;},
            reply=replies.recv()=>ui.apply(reply.context("client task stopped")?),
            _=tokio::signal::ctrl_c()=>break,
            _=term.recv()=>break,
        }
    }
    worker.abort();
    Ok(())
}

pub async fn run(client: Client) -> Result<()> {
    ensure!(
        io::stdout().is_terminal() && io::stdin().is_terminal(),
        "the TUI requires a terminal. Try chat --help for CLI commands"
    );
    let mut terminal = ratatui::try_init()?;
    let result = async {
        execute!(io::stdout(), EnableBracketedPaste)?;
        interact(&mut terminal, client).await
    }
    .await;
    let _ = execute!(io::stdout(), DisableBracketedPaste);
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
                },
                Card {
                    id: second,
                    title: "杨 @Yang".to_owned(),
                    state: "request",
                    direct: true,
                    unread: 0,
                    detail: "unverified".to_owned(),
                },
            ],
            messages: vec![Message {
                heading: "@Pat".to_owned(),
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
    fn room_closure_needs_an_explicit_keystroke() {
        let mut ui = Ui::new(view(Id::new(), Id::new()));
        ui.editor.insert("/dissolve");
        assert!(!ui.submit(false));
        assert!(ui.next.is_none() && ui.confirm);
        ui.key(KeyEvent::new(KeyCode::Char('y'), Mod::NONE));
        assert!(matches!(ui.take_job().unwrap().task,Task::Input(command) if command=="/dissolve"));
    }
}
