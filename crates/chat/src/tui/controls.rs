use super::selection::Operation;
use super::{
    Editor, Focus, KeyCode, KeyEvent, KeyEventKind, Mod, Panel, Task, Ui, commands, files::Upload,
};
use crate::i18n::{error, tr, trf};
use chat_protocol::{Hash, Id};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

pub enum Confirm {
    Update,
    Command,
    Recall(u64),
    Logout,
    Upload(Upload, Hash),
}

#[derive(Clone, Copy)]
pub enum Action {
    Update,
    Room(Id),
    Message(u64, Option<usize>),
    Menu(super::selection::Operation),
    CancelReply,
    Latest,
    Images,
    Complete(usize),
    Editor,
    Command(&'static str),
    Send,
    Help,
    Accounts,
    Close,
    Confirm,
    Save,
    Source,
    Earlier,
    Later,
    NextRoom,
}

#[derive(Default)]
pub struct Controls {
    pub hits: Vec<(Rect, Action)>,
    pub sidebar: Option<Rect>,
    pub timeline: Option<Rect>,
    pub reveal: Option<u64>,
    preferred_width: Option<u16>,
    max_width: u16,
    pub dragging: Option<u16>,
    pub selection: usize,
    pub dismissed: bool,
    pub hover: Option<(u16, u16)>,
}

impl Controls {
    pub fn begin(&mut self) {
        self.hits.clear();
        self.sidebar = None;
        self.timeline = None;
    }

    // Remember the user's width for this session. A smaller viewport may
    // temporarily constrain the sidebar without changing that preference.
    pub fn room_width(&mut self, columns: u16) -> u16 {
        self.max_width = columns.saturating_sub(36);
        self.preferred_width
            .unwrap_or_else(|| (columns / 4).clamp(23, 36))
            .clamp(16, self.max_width.max(16))
    }

    fn resize(&mut self, width: u16) {
        self.preferred_width = Some(width.clamp(16, self.max_width.max(16)));
    }

    fn drag(&mut self, mouse: MouseEvent) -> bool {
        let Some(sidebar) = self.sidebar else {
            self.dragging = None;
            return false;
        };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.dragging = None;
                if (sidebar.y..sidebar.bottom()).contains(&mouse.row)
                    && (sidebar.right() - 1..=sidebar.right()).contains(&mouse.column)
                {
                    self.dragging = Some(sidebar.right() - mouse.column);
                    return true;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => {
                if let Some(offset) = self.dragging {
                    let width = mouse
                        .column
                        .saturating_add(offset)
                        .saturating_sub(sidebar.x);
                    if mouse.kind == MouseEventKind::Up(MouseButton::Left) {
                        self.dragging = None;
                    }
                    if width != sidebar.width {
                        self.resize(width);
                    }
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    pub(super) fn hit_at(&self, mouse: MouseEvent) -> Option<(Rect, Action)> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains((mouse.column, mouse.row).into()))
            .copied()
    }

    pub fn hot(&self, rect: Rect) -> bool {
        self.hover.is_some_and(|p| rect.contains(p.into()))
    }

    pub fn hit(&mut self, rect: Rect, action: Action) {
        self.hits.push((rect, action));
    }

    pub fn reset(&mut self) {
        self.selection = 0;
        self.dismissed = false;
    }
}

impl Ui {
    pub fn suggestions(&self) -> Vec<commands::Choice> {
        if self.controls.dismissed
            || self.menu.is_some()
            || self.panel.is_some()
            || self.reader.is_some()
        {
            return vec![];
        }
        commands::choices(&self.editor, &self.view.people)
    }

    fn complete(&mut self, index: usize) {
        let choices = self.suggestions();
        let Some(choice) = choices.get(index.min(choices.len().saturating_sub(1))) else {
            return;
        };
        self.controls.reset();
        match choice {
            commands::Choice::Command(cmd) => {
                self.editor = Editor::from(&cmd.completion());
                self.controls.dismissed = !cmd.args.starts_with('@');
            }
            commands::Choice::Person(i) => {
                let person = &self.view.people[*i];
                let Some(range) = super::people::token(&self.editor.text, self.editor.cursor)
                else {
                    return;
                };
                let suffix = if self.editor.text[range.end..].is_empty() {
                    " "
                } else {
                    ""
                };
                let value = format!("@{}{suffix}", person.name);
                if !self.editor.replace(range, &value) {
                    self.error = Some(tr("1 MiB text limit", "文本上限为 1 MiB").into());
                }
                self.controls.dismissed = true;
            }
        }
    }

    pub(super) fn start_command(&mut self, command: &str) {
        if !self.editor.text.is_empty() {
            self.notice =
                Some(tr("Clear the draft with Esc first.", "请先按 Esc 清空草稿。").into());
            return;
        }
        self.editor = Editor::from(command);
        self.controls.reset();
        self.controls.dismissed = !command.ends_with('@');
        if !command.ends_with([' ', '@']) {
            self.submit(false);
        }
    }

    pub(super) fn show_details(&mut self, position: Option<u64>) {
        let picked = position.or_else(|| self.selection.position());
        let found = self
            .view
            .messages
            .iter()
            .rev()
            .filter(|m| picked.is_none_or(|n| m.position == n))
            .find_map(|m| m.original.as_ref().map(|f| (m, f)));
        let Some((m, file)) = found else {
            self.notice = Some(
                tr(
                    "Choose a file or image to preview",
                    "请选择文件或图片进行预览",
                )
                .into(),
            );
            return;
        };
        self.reader = Some(super::reader::Reader::new(m, file));
        self.selection.select(m);
        self.panel_offset = 0;
        self.controls.dragging = None;
    }

    fn adjacent(&mut self, next: bool) {
        let Some(current) = self.reader.as_ref().map(|r| r.position) else {
            return;
        };
        let mut available = self
            .view
            .messages
            .iter()
            .filter(|m| m.original.is_some())
            .map(|m| m.position);
        let pos = if next {
            available.find(|p| *p > current)
        } else {
            available.rev().find(|p| *p < current)
        };
        if let Some(n) = pos {
            self.show_details(Some(n));
        }
    }

    fn save(&mut self) {
        if let Some(reader) = &self.reader {
            let n = reader.position;
            self.close();
            self.start_command(&format!("/save {n} "));
        }
    }

    fn source(&mut self) {
        if let Some(reader) = &mut self.reader {
            reader.toggle();
            self.panel_offset = 0;
        }
    }

    pub(super) fn ready(&mut self) -> bool {
        if self.next.is_some() || self.command_busy {
            self.notice = Some(
                tr(
                    "Another operation is queued. Press Enter again when ready.",
                    "有操作正在执行，请稍候再按 Enter。",
                )
                .into(),
            );
            false
        } else {
            true
        }
    }

    fn attach(&mut self, upload: Upload, from_editor: bool) {
        if self.transferring {
            self.notice = Some(tr("Transfer in progress", "正在传输文件").into());
            return;
        }
        if !self.ready() {
            return;
        }
        let Some((card, head)) = self
            .view
            .selected()
            .filter(|card| matches!(card.state, "active" | "pending"))
            .zip(self.view.room_head)
        else {
            self.error = Some(tr("Choose an active room first", "请先选择可发送消息的房间").into());
            return;
        };
        let mut lines = vec![
            trf!("Send to {}", "发送至 {}", card.title),
            card.detail.clone(),
            String::new(),
        ];
        for path in &upload.paths {
            lines.push(crate::clean(&path.display().to_string()));
        }
        lines.push(String::new());
        lines.push(tr("Y to send · Esc to cancel", "按 Y 发送 · 按 Esc 取消").into());
        self.open(Panel {
            title: tr("Send attachment?", "确认发送附件？").into(),
            lines,
        });
        self.confirm = Some(Confirm::Upload(upload, head));
        if from_editor {
            self.editor = Editor::default();
        }
    }

    pub fn paste(&mut self, raw: &str) {
        if self.panel.is_some() || self.reader.is_some() || self.menu.is_some() {
            return;
        }
        self.error = None;
        self.notice = None;
        self.controls.reset();
        let text = crate::clean(&raw.replace("\r\n", "\n").replace('\r', "\n"));
        if !self.editor.text.starts_with('/') {
            match Upload::dropped(&text) {
                Ok(Some(upload)) => {
                    self.attach(upload, false);
                    return;
                }
                Err(e) => {
                    self.error = Some(error(&e));
                    return;
                }
                Ok(None) => {}
            }
        }
        if !self.editor.insert(&text) {
            self.error = Some(tr("Paste exceeds 1 MiB", "粘贴内容超过 1 MiB").into());
        }
    }

    pub(super) fn submit(&mut self, confirmed: bool) -> bool {
        let text = self.editor.text.trim();
        if text.is_empty() {
            return false;
        }
        if !confirmed {
            let choices = self.suggestions();
            if matches!(choices.first(), Some(commands::Choice::Command(_)))
                && !choices.iter().any(|choice| {
                    matches!(choice, commands::Choice::Command(cmd)
                        if cmd.name == text && (cmd.args.is_empty() || cmd.args.starts_with('[')))
                })
            {
                self.complete(self.controls.selection);
                return false;
            }
            // Some terminals deliver drops without bracketed paste markers.
            let upload = match Upload::requested(text) {
                Ok(None) => Upload::dropped(text),
                explicit => explicit,
            };
            match upload {
                Ok(Some(file)) => {
                    self.attach(file, true);
                    return false;
                }
                Err(e) => {
                    self.error = Some(error(&e));
                    return false;
                }
                Ok(None) => {}
            }
        }
        if self.editor.text.starts_with('/') {
            match text {
                "/quit" => return true,
                "/update" => {
                    self.editor = Editor::default();
                    self.update_prompt();
                    return false;
                }
                "/sync" => {
                    self.editor = Editor::default();
                    self.manual_sync = true;
                    if !self.syncing {
                        self.sync = true;
                    }
                    return false;
                }
                "/unsent" => {
                    self.editor = Editor::default();
                    self.recover();
                    return false;
                }
                "/images" => {
                    self.editor = Editor::default();
                    self.images();
                    return false;
                }
                "/logout" => {
                    if self.ready() {
                        self.editor = Editor::default();
                        self.open(Panel {
                            title: trf!("Log out {}?", "登出 {}？", self.view.name),
                            lines: vec![
                                super::auth::logout_warning().into(),
                                String::new(),
                                tr("Y to log out · Esc to cancel", "Y 登出 · Esc 取消").into(),
                            ],
                        });
                        self.confirm = Some(Confirm::Logout);
                    }
                    return false;
                }
                "/accounts" | "/lock" => {
                    self.exit = if text == "/lock" {
                        super::Exit::Lock
                    } else {
                        super::Exit::Switch
                    };
                    return true;
                }
                "/help" => {
                    self.open(Panel::help());
                    self.editor = Editor::default();
                    return false;
                }
                "/copy" => {
                    self.editor = Editor::default();
                    if self.selection.position().is_some() {
                        self.copy_selection()
                    } else {
                        self.notice = Some(tr("Select a message first", "请先选择消息").into())
                    }
                    return false;
                }
                _ if text.starts_with("/copy ")
                    || text.starts_with("/reply ")
                    || text.starts_with("/recall ") =>
                {
                    let (op, arg) = text.split_once(' ').unwrap();
                    let Ok(n) = arg.trim().parse::<u64>() else {
                        self.error = Some(tr("Use a message number", "请输入消息编号").into());
                        return false;
                    };
                    let op = match op {
                        "/reply" => Operation::Reply,
                        "/copy" => Operation::Copy,
                        _ => Operation::Recall,
                    };
                    if let Some(row) = self.view.messages.iter().find(|m| m.position == n) {
                        self.selection.select(row);
                    }
                    self.editor = Editor::default();
                    self.operate(n, op);
                    return false;
                }
                "/info" => {
                    self.editor = Editor::default();
                    self.show_details(None);
                    return false;
                }
                _ if text.starts_with("/info ") => {
                    if let Ok(n) = text[6..].trim().parse() {
                        self.editor = Editor::default();
                        self.show_details(Some(n));
                    } else {
                        self.error = Some(tr("Use /info N", "请使用 /info N").into());
                    }
                    return false;
                }
                command
                    if !confirmed
                        && command.starts_with("/avatar ")
                        && command != "/avatar --clear" =>
                {
                    self.open(Panel {
                        title: tr("Publish avatar?", "公开头像？").into(),
                        lines: vec![
                            text.trim_start_matches("/avatar ").into(),
                            String::new(),
                            tr("Anyone who can look up your account can see the center crop (32×32).", "能查找你账号的用户均可见居中裁剪后的头像（32×32）。").into(),
                            tr("Y to publish · Esc to cancel", "Y 发布 · Esc 取消").into(),
                        ],
                    });
                    self.confirm = Some(Confirm::Command);
                    return false;
                }
                "/leave" | "/block" | "/dissolve" if !confirmed => {
                    let title = self
                        .view
                        .selected()
                        .map_or(tr("this room", "此房间"), |c| c.title.as_str());
                    self.open(Panel {
                        title: tr("Confirm room change", "确认更改房间").into(),
                        lines: vec![
                            trf!(
                                "Run {text} in {title}?",
                                "确定要在 {title} 中执行 {text} 吗？"
                            ),
                            String::new(),
                            tr(
                                "Press Y to continue or Esc to cancel.",
                                "按 Y 继续，按 Esc 取消。",
                            )
                            .into(),
                        ],
                    });
                    self.confirm = Some(Confirm::Command);
                    return false;
                }
                _ => {}
            }
        }
        if !self.ready() {
            return false;
        }
        if !self.editor.text.starts_with('/') || self.editor.text.starts_with("//") {
            let Some((room, head)) = self.view.focus.room.zip(self.view.room_head) else {
                self.error = Some(
                    tr(
                        "Open a room first with /dm @USER or /group NAME",
                        "请先使用 /dm @用户 或 /group 群名 打开房间",
                    )
                    .into(),
                );
                return false;
            };
            if let Err(e) = self
                .outbox
                .push(room, head, &self.editor.text, self.reply_to)
            {
                self.error = Some(error(&e));
                return false;
            }
            self.reply_to = None;
            self.scroll = 0;
            self.editor = Editor::default();
            self.controls.reset();
            return false;
        }
        let save = self.editor.text.trim_end().starts_with("/save ");
        if save && self.transferring {
            self.notice = Some(tr("Transfer in progress", "正在传输文件").into());
            return false;
        }
        let input = self.editor.take();
        self.controls.reset();
        self.schedule(
            self.view.focus,
            if save {
                Task::Save(input)
            } else {
                Task::Input(input)
            },
        );
        false
    }

    fn close(&mut self) {
        self.panel = None;
        self.confirm = None;
        if self.reader.take().is_some() {
            self.selection.clear();
        }
        self.controls.dismissed = true;
    }

    fn accept(&mut self) -> bool {
        let Some(action) = self.confirm.take() else {
            return false;
        };
        self.close();
        match action {
            Confirm::Update => {
                self.updates.install();
                false
            }
            Confirm::Upload(upload, head) => {
                self.schedule(self.view.focus, Task::Upload(upload, head));
                false
            }
            Confirm::Logout => {
                self.exit = super::Exit::Logout;
                true
            }
            Confirm::Recall(n) => {
                self.schedule(self.view.focus, Task::Recall(n));
                false
            }
            Confirm::Command => self.submit(true),
        }
    }

    fn images(&mut self) {
        if let Some(reader) = &mut self.reader {
            reader.cycle(&mut self.graphics);
            return;
        }
        let name = self.graphics.cycle();
        self.notice = Some(trf!("Image previews · {name}", "图片预览 · {name}"));
    }

    fn panel_key(&mut self, key: KeyCode) -> bool {
        let amount = self
            .reader
            .as_ref()
            .map_or(self.height.min(21), |r| r.height)
            .saturating_sub(1)
            .max(1);
        match key {
            KeyCode::Char('y' | 'Y') if self.confirm.is_some() => return self.accept(),
            KeyCode::Char('s' | 'S') => self.save(),
            KeyCode::Char('r' | 'R') => self.source(),
            KeyCode::F(4) if self.reader.is_some() => self.images(),
            KeyCode::Home => self.panel_offset = 0,
            KeyCode::End => self.panel_offset = usize::MAX,
            KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q' | 'n') => self.close(),
            KeyCode::PageDown => self.panel_offset = self.panel_offset.saturating_add(amount),
            KeyCode::PageUp => self.panel_offset = self.panel_offset.saturating_sub(amount),
            KeyCode::Up => self.panel_offset = self.panel_offset.saturating_sub(1),
            KeyCode::Down => self.panel_offset = self.panel_offset.saturating_add(1),
            KeyCode::Left => self.adjacent(false),
            KeyCode::Right => self.adjacent(true),
            _ => {}
        }
        false
    }

    pub(super) fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        if key.modifiers.contains(Mod::CONTROL)
            && key.code == KeyCode::Char('c')
            && self.reader.is_none()
            && self.panel.is_none()
            && self.selection.position().is_some()
        {
            self.menu = None;
            self.copy_selection();
            return false;
        }
        if matches!(key.code, KeyCode::Char('c' | 'd')) && key.modifiers.contains(Mod::CONTROL) {
            return true;
        }
        if key.code == KeyCode::F(2) {
            self.exit = super::Exit::Switch;
            return true;
        }
        if self.panel.is_some() || self.reader.is_some() {
            return self.panel_key(key.code);
        }
        if self.menu.is_some() {
            self.menu_key(key.code);
            return false;
        }
        self.error = None;
        self.notice = None;
        self.controls.dragging = None;
        if key.modifiers == Mod::ALT
            && matches!(
                key.code,
                KeyCode::Left | KeyCode::Right | KeyCode::Char('0')
            )
            && let Some(sidebar) = self.controls.sidebar
        {
            match key.code {
                KeyCode::Left => self.controls.resize(sidebar.width.saturating_sub(2)),
                KeyCode::Right => self.controls.resize(sidebar.width.saturating_add(2)),
                KeyCode::Char('0') => self.controls.preferred_width = None,
                _ => return false,
            }
            return false;
        }
        self.controls.hover = None;
        if key.modifiers.contains(Mod::CONTROL) {
            match key.code {
                KeyCode::Char('y') => {
                    if !self.editor.insert(&self.clipboard) {
                        self.error = Some(tr("Paste exceeds 1 MiB", "粘贴内容超过 1 MiB").into());
                    }
                    self.controls.reset();
                    return false;
                }
                KeyCode::Char('r') if self.selection.position().is_some() => {
                    self.operate(self.selection.position().unwrap(), Operation::Reply);
                    return false;
                }
                _ => {}
            }
        }
        if key.modifiers.intersects(Mod::CONTROL | Mod::SHIFT)
            && matches!(key.code, KeyCode::Up | KeyCode::Down)
        {
            self.move_selection(key.code == KeyCode::Up, key.modifiers.contains(Mod::SHIFT));
            return false;
        }
        if key.modifiers.contains(Mod::ALT) && matches!(key.code, KeyCode::Up | KeyCode::Down) {
            self.switch(key.code == KeyCode::Up);
            return false;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) && self.controls.dismissed {
            self.controls.reset();
        }
        let n = match key.code {
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Esc | KeyCode::Up | KeyCode::Down => {
                self.suggestions().len()
            }
            _ => 0,
        };
        match key.code {
            KeyCode::F(1) => self.open(Panel::help()),
            KeyCode::F(3) => self.show_details(None),
            KeyCode::F(6) => {
                if let Some(n) = self
                    .selection
                    .position()
                    .or_else(|| self.view.messages.last().map(|m| m.position))
                {
                    let at = self
                        .controls
                        .timeline
                        .map_or((1, 1), |a| (a.x, a.bottom().saturating_sub(6)));
                    self.open_menu(n, at);
                }
            }
            KeyCode::F(4) => self.images(),
            KeyCode::Esc if n > 0 => self.controls.dismissed = true,
            KeyCode::Esc if self.selection.position().is_some() => self.selection.clear(),
            KeyCode::Esc if self.reply_to.is_some() => self.reply_to = None,
            KeyCode::Esc => {
                self.editor = Editor::default();
                self.controls.reset();
            }
            KeyCode::Enter if !key.modifiers.intersects(Mod::SHIFT | Mod::ALT) => {
                return self.submit(false);
            }
            KeyCode::Tab if n > 0 => self.complete(self.controls.selection),
            KeyCode::Up | KeyCode::BackTab if n > 0 => {
                self.controls.selection = (self.controls.selection + n - 1) % n
            }
            KeyCode::Down if n > 0 => self.controls.selection = (self.controls.selection + 1) % n,
            KeyCode::Tab
                if self.editor.text.ends_with(' ')
                    && commands::takes_user(self.editor.text.trim_end()) =>
            {
                self.editor.insert("@");
                self.controls.reset();
            }
            KeyCode::Tab | KeyCode::BackTab => {}
            KeyCode::Down => self.switch(false),
            KeyCode::Up => self.switch(true),
            KeyCode::PageUp => self.page(true),
            KeyCode::PageDown => self.page(false),
            _ => {
                self.controls.reset();
                if !self.editor.edit(key) {
                    self.error = Some(tr("1 MiB text limit", "文本上限为 1 MiB").into());
                }
            }
        }
        false
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        self.controls.hover = Some((mouse.column, mouse.row));
        if self.timeline_mouse(mouse) {
            return false;
        }
        if self.controls.drag(mouse) {
            return false;
        }
        let point = (mouse.column, mouse.row).into();
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let older = mouse.kind == MouseEventKind::ScrollUp;
                if self.panel.is_some() || self.reader.is_some() {
                    self.panel_offset = if older {
                        self.panel_offset.saturating_sub(3)
                    } else {
                        self.panel_offset.saturating_add(3)
                    };
                } else if self.controls.sidebar.is_some_and(|r| r.contains(point)) {
                    self.switch(older);
                } else if !self.suggestions().is_empty() {
                    self.key(KeyEvent::new(
                        if older { KeyCode::Up } else { KeyCode::Down },
                        Mod::NONE,
                    ));
                } else if older && self.scroll < self.max_scroll {
                    self.scroll = (self.scroll + 3).min(self.max_scroll);
                } else if !older && self.scroll > 0 {
                    self.scroll = self.scroll.saturating_sub(3);
                } else {
                    self.page(older);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(&(rect, action)) = self
                    .controls
                    .hits
                    .iter()
                    .rev()
                    .find(|(rect, _)| rect.contains(point))
                else {
                    return false;
                };
                self.error = None;
                self.notice = None;
                match action {
                    Action::Room(id) => self.schedule(
                        Focus {
                            room: Some(id),
                            skip: 0,
                        },
                        Task::Read,
                    ),
                    Action::Message(..) | Action::Menu(_) => {}
                    Action::CancelReply => self.reply_to = None,
                    Action::Latest => self.show_details(None),
                    Action::Images => self.images(),
                    Action::Complete(index) => self.complete(index),
                    Action::Editor => {
                        self.selection.clear();
                        self.controls.reset();
                        self.editor
                            .move_to(rect.width, mouse.column - rect.x, false);
                    }
                    Action::Command(cmd) => self.start_command(cmd),
                    Action::Update => self.update_prompt(),
                    Action::Send => return self.submit(false),
                    Action::Help => self.open(Panel::help()),
                    Action::Accounts => {
                        self.exit = super::Exit::Switch;
                        return true;
                    }
                    Action::Close => self.close(),
                    Action::Confirm => return self.accept(),
                    Action::Save => self.save(),
                    Action::Source => self.source(),
                    Action::Earlier => self.adjacent(false),
                    Action::Later => self.adjacent(true),
                    Action::NextRoom => self.switch(false),
                }
            }
            _ => {}
        }
        false
    }
}
