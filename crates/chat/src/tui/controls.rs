use super::{
    Editor, Focus, KeyCode, KeyEvent, KeyEventKind, Mod, Panel, Task, Ui, commands, files::Upload,
};
use crate::i18n::{error, tr, trf};
use chat_protocol::Id;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

#[derive(Clone, Copy)]
pub enum Action {
    Room(Id),
    Details(u64),
    Latest,
    Images,
    Complete(usize),
    Editor,
    Command(&'static str),
    Send,
    Help,
    Lock,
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
    preferred_width: Option<u16>,
    max_width: u16,
    pub dragging: Option<u16>,
    pub selection: usize,
    pub dismissed: bool,
    pub upload: Option<Upload>,
}

impl Controls {
    pub fn begin(&mut self) {
        self.hits.clear();
        self.sidebar = None;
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

    pub fn hit(&mut self, rect: Rect, action: Action) {
        self.hits.push((rect, action));
    }

    pub fn reset(&mut self) {
        self.selection = 0;
        self.dismissed = false;
    }
}

impl Ui {
    pub fn suggestions(&self) -> Vec<&'static commands::Command> {
        if self.controls.dismissed || self.panel.is_some() || self.reader.is_some() {
            return vec![];
        }
        commands::matches(&self.editor.text)
    }

    fn complete(&mut self, index: usize) {
        if let Some(c) = self.suggestions().get(index) {
            self.editor = Editor::from(&c.completion());
            self.controls.dismissed = true;
            self.controls.selection = 0;
        }
    }

    fn start_command(&mut self, command: &str) {
        if !self.editor.text.is_empty() {
            self.notice =
                Some(tr("Clear the draft with Esc first.", "请先按 Esc 清空草稿。").into());
            return;
        }
        self.editor = Editor::from(command);
        self.controls.dismissed = true;
        if !command.ends_with(' ') {
            self.submit(false);
        }
    }

    fn show_details(&mut self, position: Option<u64>) {
        let m = match position {
            Some(n) => self.view.messages.iter().find(|m| m.position == n),
            None => self.view.messages.last(),
        };
        let Some(m) = m else {
            self.error = Some(tr("Choose a message on this page", "请选择当前页的消息").into());
            return;
        };
        self.reader = Some(super::reader::Reader::new(m));
        self.panel_offset = 0;
        self.controls.dragging = None;
    }

    fn adjacent(&mut self, next: bool) {
        let Some(pos) = self.view.messages.iter().position(|m| {
            self.reader
                .as_ref()
                .is_some_and(|r| r.position == m.position)
        }) else {
            return;
        };
        let pos = if next {
            (pos + 1).min(self.view.messages.len() - 1)
        } else {
            pos.saturating_sub(1)
        };
        self.show_details(Some(self.view.messages[pos].position));
    }

    fn save(&mut self) {
        if let Some(reader) = &self.reader
            && reader.can_save()
        {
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

    fn ready(&mut self) -> bool {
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
        if !self.ready() {
            return;
        }
        let Some(card) = self
            .view
            .selected()
            .filter(|card| matches!(card.state, "active" | "pending"))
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
        self.confirm = true;
        self.controls.upload = Some(upload);
        if from_editor {
            self.editor = Editor::default();
        }
    }

    pub fn paste(&mut self, raw: &str) {
        if self.panel.is_some() || self.reader.is_some() {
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
            if !choices.is_empty() && !choices.iter().any(|c| c.name == text) {
                self.complete(self.controls.selection);
                return false;
            }
            match Upload::requested(text) {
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
            // Some emulators deliver drops as ordinary input without paste markers.
            match Upload::dropped(text) {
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
                "/images" => {
                    self.editor = Editor::default();
                    self.images();
                    return false;
                }
                "/accounts" | "/lock" => {
                    self.lock = true;
                    return true;
                }
                "/help" => {
                    self.open(Panel::help());
                    self.editor = Editor::default();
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
                    self.confirm = true;
                    return false;
                }
                _ => {}
            }
        }
        if !self.ready() {
            return false;
        }
        let input = self.editor.take();
        self.controls.reset();
        self.schedule(self.view.focus, Task::Input(input));
        false
    }

    fn close(&mut self) {
        self.panel = None;
        self.confirm = false;
        self.reader = None;
        self.controls.upload = None;
        self.controls.dismissed = true;
    }

    fn accept(&mut self) -> bool {
        if !self.confirm {
            return false;
        }
        let upload = self.controls.upload.take();
        self.close();
        if let Some(upload) = upload {
            self.schedule(self.view.focus, Task::Upload(upload));
            false
        } else {
            self.submit(true)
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
            KeyCode::Char('y' | 'Y') if self.confirm => return self.accept(),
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
        if matches!(key.code, KeyCode::Char('c' | 'd')) && key.modifiers.contains(Mod::CONTROL) {
            return true;
        }
        if key.code == KeyCode::F(2) {
            self.lock = true;
            return true;
        }
        if self.panel.is_some() || self.reader.is_some() {
            return self.panel_key(key.code);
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
        let n = self.suggestions().len();
        match key.code {
            KeyCode::F(1) => self.open(Panel::help()),
            KeyCode::F(3) => self.show_details(None),
            KeyCode::F(4) => self.images(),
            KeyCode::Esc if n > 0 => self.controls.dismissed = true,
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
            KeyCode::Tab | KeyCode::Down => self.switch(false),
            KeyCode::BackTab | KeyCode::Up => self.switch(true),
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
                    Action::Details(pos) => self.show_details(Some(pos)),
                    Action::Latest => self.show_details(None),
                    Action::Images => self.images(),
                    Action::Complete(index) => self.complete(index),
                    Action::Editor => self
                        .editor
                        .move_to(rect.width, mouse.column - rect.x, false),
                    Action::Command(cmd) => self.start_command(cmd),
                    Action::Send => return self.submit(false),
                    Action::Help => self.open(Panel::help()),
                    Action::Lock => {
                        self.lock = true;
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
