//! Selection anchors are delivery positions and UTF-8 grapheme boundaries.
//! They survive wrapping and scrolling without referring to terminal cells.
use super::{
    KeyCode, Ui, colors,
    controls::{Action, Confirm},
    render::{panel, truncate},
    session::{Message, Panel},
};
use crate::i18n::{tr, trf};
use base64::{Engine, engine::general_purpose::STANDARD};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize,
    widgets::{Clear, Paragraph},
};
use std::{
    io::{self, Write},
    ops::Range,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
struct Point {
    pos: u64,
    start: usize,
    end: usize,
}

impl Point {
    fn whole(m: &Message) -> Self {
        Self {
            pos: m.position,
            start: 0,
            end: m.text.len(),
        }
    }

    fn cell(m: &Message, line: usize, x: usize) -> Self {
        let base = m.breaks[line] as usize;
        let row = m.row(line);
        let mut col = 0;
        for (byte, g) in row.grapheme_indices(true) {
            col += g.width().max(1);
            if col > x {
                return Self {
                    pos: m.position,
                    start: base + byte,
                    end: base + byte + g.len(),
                };
            }
        }
        let end = base + row.len();
        Self {
            pos: m.position,
            start: end,
            end,
        }
    }
}

struct Press {
    start: Point,
    time: Instant,
    open: bool,
    moved: bool,
}

#[derive(Default)]
pub struct Selection {
    ends: Option<(Point, Point)>,
    press: Option<Press>,
}

impl Selection {
    pub fn clear(&mut self) {
        *self = Self::default()
    }
    pub fn position(&self) -> Option<u64> {
        self.ends.map(|(_, b)| b.pos)
    }
    pub fn valid(&self, previous: &[Message], messages: &[Message]) -> bool {
        self.ends.is_none_or(|(a, b)| {
            [a, b].iter().all(|p| {
                messages.iter().any(|m| {
                    m.position == p.pos
                        && !m.recalled
                        && previous
                            .iter()
                            .any(|old| old.position == m.position && old.text == m.text)
                })
            })
        })
    }
    pub fn select(&mut self, m: &Message) {
        let point = Point::whole(m);
        self.ends = Some((point, point));
        self.press = None;
    }
    pub fn range(&self, m: &Message) -> Option<Range<usize>> {
        let (mut a, mut b) = self.ends?;
        if (a.pos, a.start) > (b.pos, b.start) {
            std::mem::swap(&mut a, &mut b);
        }
        if !(a.pos..=b.pos).contains(&m.position) {
            return None;
        }
        let start = if m.position == a.pos { a.start } else { 0 };
        let end = if m.position == b.pos {
            b.end
        } else {
            m.text.len()
        };
        Some(start..end)
    }
    pub fn full(&self, m: &Message) -> bool {
        self.range(m) == Some(0..m.text.len())
    }

    fn begin(&mut self, m: &Message, at: Point) {
        let open = self
            .ends
            .is_some_and(|(a, b)| a.pos == b.pos && a.pos == m.position)
            && self.full(m);
        self.select(m);
        self.press = Some(Press {
            start: at,
            time: Instant::now(),
            open,
            moved: false,
        });
    }
    fn drag(&mut self, point: Point) {
        if let Some(press) = self.press.as_mut() {
            if press.start.pos == point.pos && press.start.start == point.start && !press.moved {
                return;
            }
            press.moved = true;
            self.ends = Some((press.start, point));
        }
    }
    fn release(&mut self, at: Option<Point>) -> Option<u64> {
        // Some terminals coalesce movement and send just the release.
        if let Some(point) = at {
            self.drag(point);
        }
        let press = self.press.take()?;
        (press.open
            && !press.moved
            && press.time.elapsed() < Duration::from_millis(400)
            && at.is_some_and(|p| p.pos == press.start.pos))
        .then_some(press.start.pos)
    }

    fn contents(&self, messages: &[Message]) -> Option<Zeroizing<String>> {
        let mut out = Zeroizing::new(String::new());
        let mut first = true;
        for m in messages {
            if let Some(range) = self.range(m)
                && let Some(slice) = m.text.get(range)
            {
                if out.len() + slice.len() + usize::from(!first) > chat_protocol::MAX_TEXT {
                    return None;
                }
                if !first {
                    out.push('\n');
                }
                out.push_str(slice);
                first = false;
            }
        }
        Some(out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Copy,
    Reply,
    Preview,
    Save,
    Recall,
}

impl Operation {
    fn label(self) -> &'static str {
        match self {
            Self::Copy => tr("Copy", "复制"),
            Self::Reply => tr("Reply", "回复"),
            Self::Preview => tr("Preview", "预览"),
            Self::Save => tr("Save as…", "另存为…"),
            Self::Recall => tr("Recall", "撤回"),
        }
    }
}

pub struct Menu {
    at: (u16, u16),
    pub position: u64,
    items: Vec<Operation>,
    selected: usize,
}

impl Ui {
    fn hit_point(&self, m: MouseEvent) -> Option<Point> {
        let (r, action) = self.controls.hit_at(m)?;
        let Action::Message(n, line) = action else {
            return None;
        };
        let row = self.view.messages.iter().find(|msg| msg.position == n)?;
        match line {
            Some(i) if m.column < r.x + self.wrap_width => {
                Some(Point::cell(row, i, usize::from(m.column - r.x)))
            }
            _ => Some(Point::whole(row)),
        }
    }

    /// Return true if the timeline consumed this event. An original is
    /// fetched only on release of a second, short, stationary click.
    pub(super) fn timeline_mouse(&mut self, mouse: MouseEvent) -> bool {
        use MouseButton::{Left, Right};
        use MouseEventKind::{Down, Drag, Up};
        if self.menu.is_some() {
            match mouse.kind {
                Down(Left) => {
                    if let Some((_, Action::Menu(op))) = self.controls.hit_at(mouse) {
                        let pos = self.menu.take().unwrap().position;
                        self.operate(pos, op);
                    } else {
                        self.menu = None;
                    }
                }
                Down(Right) => self.menu = None,
                MouseEventKind::Moved => {
                    if let Some((_, Action::Menu(op))) = self.controls.hit_at(mouse)
                        && let Some(menu) = self.menu.as_mut()
                        && let Some(index) = menu.items.iter().position(|item| *item == op)
                    {
                        menu.selected = index;
                    }
                }
                _ => {}
            }
            return true;
        }
        match mouse.kind {
            Down(Left | Right) => {
                let Some(point) = self.hit_point(mouse) else {
                    return false;
                };
                self.error = None;
                self.notice = None;
                self.controls.dismissed = true;
                let Some(msg) = self.view.messages.iter().find(|m| m.position == point.pos) else {
                    return false;
                };
                if mouse.kind == Down(Right) {
                    self.open_menu(point.pos, (mouse.column, mouse.row));
                } else {
                    self.selection.begin(msg, point);
                }
                true
            }
            Drag(Left) if self.selection.press.is_some() => {
                if let Some(point) = self.hit_point(mouse) {
                    self.selection.drag(point);
                } else if let Some(area) = self.controls.timeline {
                    // Extend to the nearest visible row when dragging through
                    // a group gap or past the viewport.
                    let y = mouse.row;
                    if y < area.y {
                        self.scroll = (self.scroll + 1).min(self.max_scroll);
                    }
                    if y >= area.bottom() {
                        self.scroll = self.scroll.saturating_sub(1);
                    }
                    if let Some((rect, _)) = self
                        .controls
                        .hits
                        .iter()
                        .filter(|(_, a)| matches!(a, Action::Message(_, Some(_))))
                        .min_by_key(|(rect, _)| rect.y.abs_diff(y))
                    {
                        let mut nearest = mouse;
                        nearest.row = rect.y;
                        nearest.column = mouse
                            .column
                            .clamp(rect.x, rect.x + self.wrap_width.saturating_sub(1));
                        if let Some(p) = self.hit_point(nearest) {
                            self.selection.drag(p);
                        }
                    }
                }
                true
            }
            Up(Left) if self.selection.press.is_some() => {
                let point = self.hit_point(mouse);
                if let Some(n) = self.selection.release(point)
                    && self
                        .view
                        .messages
                        .iter()
                        .any(|m| m.position == n && m.original.is_some())
                {
                    self.show_details(Some(n));
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn move_selection(&mut self, older: bool, extend: bool) {
        let messages = &self.view.messages;
        if messages.is_empty() {
            return;
        }
        let i = match messages
            .iter()
            .position(|m| Some(m.position) == self.selection.position())
        {
            Some(i) if older => i.saturating_sub(1),
            Some(i) => (i + 1).min(messages.len() - 1),
            None => messages.len() - 1,
        };
        let msg = &messages[i];
        if extend && let Some((first, _)) = self.selection.ends {
            self.selection.ends = Some((first, Point::whole(msg)));
        } else {
            self.selection.select(msg);
        }
        self.controls.reveal = Some(msg.position);
        self.controls.dismissed = true;
    }

    pub(super) fn open_menu(&mut self, pos: u64, at: (u16, u16)) {
        let Some(m) = self.view.messages.iter().find(|m| m.position == pos) else {
            return;
        };
        if self.selection.range(m).is_none() {
            self.selection.select(m)
        }
        let writable = self
            .view
            .selected()
            .is_some_and(|card| matches!(card.state, "active" | "pending"));
        let mut items = Vec::new();
        if writable && !m.recalled {
            items.push(Operation::Reply);
        }
        items.push(Operation::Copy);
        if m.original.is_some() {
            items.extend([Operation::Preview, Operation::Save]);
        }
        if writable && m.mine && !m.recalled {
            items.push(Operation::Recall);
        }
        self.menu = Some(Menu {
            at,
            position: pos,
            items,
            selected: 0,
        });
    }

    pub(super) fn menu_key(&mut self, key: KeyCode) {
        let Some(m) = &mut self.menu else { return };
        let n = m.items.len();
        match key {
            KeyCode::Up => m.selected = (m.selected + n - 1) % n,
            KeyCode::Down => m.selected = (m.selected + 1) % n,
            KeyCode::Enter => {
                let (pos, op) = (m.position, m.items[m.selected]);
                self.menu = None;
                self.operate(pos, op);
            }
            KeyCode::Esc | KeyCode::F(6) => self.menu = None,
            _ => {}
        }
    }

    pub(super) fn operate(&mut self, position: u64, op: Operation) {
        let Some(m) = self.view.messages.iter().find(|m| m.position == position) else {
            self.error = Some(tr("Choose a message on this page", "请选择当前页的消息").into());
            return;
        };
        match op {
            Operation::Copy => self.copy_selection(),
            Operation::Preview => self.show_details(Some(position)),
            Operation::Save => self.start_command(&format!("/save {position} ")),
            Operation::Reply if !m.recalled => {
                self.reply_to = Some(position);
                self.controls.dismissed = true;
                self.selection.clear();
            }
            Operation::Recall if m.mine && !m.recalled => {
                let excerpt = truncate(
                    &m.text
                        .chars()
                        .take(100)
                        .collect::<String>()
                        .replace('\n', " "),
                    72,
                );
                if !self.ready() {
                    return;
                }
                self.open(Panel {
                    title: trf!("Recall #{position}?", "撤回 #{position}？"),
                    lines: vec![
                        excerpt,
                        String::new(),
                        tr(
                            "Already saved copies may remain. Y to recall · Esc to cancel",
                            "已保存的副本仍可能存在。Y 撤回 · Esc 取消",
                        )
                        .into(),
                    ],
                });
                self.confirm = Some(Confirm::Recall(position));
            }
            _ => {
                self.error =
                    Some(tr("Action unavailable for this message", "此消息不支持该操作").into())
            }
        }
    }

    pub(super) fn copy_selection(&mut self) {
        let Some(text) = self.selection.contents(&self.view.messages) else {
            self.error = Some(
                tr(
                    "Select up to 1 MiB to copy",
                    "单次最多复制 1 MiB，请缩小选区",
                )
                .into(),
            );
            return;
        };
        if text.is_empty() {
            return;
        }
        self.selection.clear();
        self.clipboard = text;
        self.copy_pending = true;
        self.notice = Some(
            tr(
                "Copied · Ctrl+Y pastes in chat",
                "已复制 · Ctrl+Y 在聊天内粘贴",
            )
            .into(),
        );
    }

    pub(super) fn flush_clipboard(&mut self) -> io::Result<()> {
        if std::mem::take(&mut self.copy_pending) {
            // Write-only OSC 52. A terminal can ignore it, so also retain an
            // in-session copy. Never request or read the system clipboard.
            let encoded = Zeroizing::new(STANDARD.encode(self.clipboard.as_bytes()));
            let mut out = io::stdout().lock();
            write!(out, "\x1b]52;c;{}\x07", encoded.as_str())?;
            out.flush()?;
        }
        Ok(())
    }

    pub(super) fn draw_menu(&mut self, f: &mut Frame<'_>) {
        let Some(menu) = &self.menu else { return };
        self.controls.begin();
        let area = f.area();
        let w = 20.min(area.width);
        let h = (menu.items.len() + 2) as u16;
        let rect = Rect::new(
            menu.at.0.min(area.right().saturating_sub(w)),
            menu.at.1.min(area.bottom().saturating_sub(h)),
            w,
            h,
        );
        f.render_widget(Clear, rect);
        let c = colors();
        f.render_widget(panel(&format!("#{}", menu.position)).bg(c.surface), rect);
        for (i, &op) in menu.items.iter().enumerate() {
            let row = Rect::new(rect.x + 1, rect.y + 1 + i as u16, w - 2, 1);
            let fg = if op == Operation::Recall {
                c.danger
            } else {
                c.foreground
            };
            let bg = if i == menu.selected {
                c.active
            } else {
                c.surface
            };
            f.render_widget(
                Paragraph::new(format!(" {}", op.label())).fg(fg).bg(bg),
                row,
            );
            self.controls.hit(row, Action::Menu(op));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_after_a_hold_or_reverse_drag_never_opens_a_preview() {
        let mut rows = [
            Message::sample(1, "a中文👩‍💻"),
            Message::sample(3, "e\u{301}nd"),
        ];
        for m in &mut rows {
            crate::tui::document::wrap(&m.text, &mut m.breaks, 5);
        }
        let mut selection = Selection::default();
        let end = Point::cell(&rows[1], 0, 0);
        let start = Point::cell(&rows[0], 0, 2);
        selection.select(&rows[1]);
        selection.begin(&rows[1], end);
        selection.press.as_mut().unwrap().time -= Duration::from_millis(500);
        assert!(selection.release(Some(end)).is_none());
        assert!(selection.full(&rows[1]));
        selection.begin(&rows[1], end);
        // No intermediate drag event reached the program.
        assert!(selection.release(Some(start)).is_none());
        assert_eq!(
            selection.contents(&rows).unwrap().as_str(),
            "中文👩‍💻\ne\u{301}"
        );
        rows[0].text = "x".repeat(chat_protocol::MAX_TEXT);
        assert!(selection.contents(&rows).is_none());
    }
}
