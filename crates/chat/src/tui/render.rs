use super::{
    Connection, Ui,
    session::{Card, Message},
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const BG: Color = Color::Rgb(15, 22, 35);
const SURFACE: Color = Color::Rgb(23, 33, 49);
const ACTIVE: Color = Color::Rgb(29, 61, 76);
const TEXT: Color = Color::Rgb(226, 235, 245);
const MUTED: Color = Color::Rgb(148, 168, 194);
const ACCENT: Color = Color::Rgb(103, 236, 207);
const VIOLET: Color = Color::Rgb(190, 177, 255);
const AMBER: Color = Color::Rgb(255, 204, 120);
const ERROR: Color = Color::Rgb(255, 145, 151);

fn panel(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(ACTIVE))
        .title(Line::from(format!(" {title} ")).fg(ACCENT).bold())
}

fn truncate(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut used = 0;
    let mut clipped = String::new();
    for cluster in text.graphemes(true) {
        used += cluster.width();
        if used >= width {
            break;
        }
        clipped.push_str(cluster);
    }
    clipped.push('…');
    clipped
}

fn header(f: &mut Frame<'_>, area: Rect, ui: &Ui) {
    let (label, color) = match ui.socket {
        Connection::Connecting => ("connecting", MUTED),
        Connection::Online => ("live", ACCENT),
        Connection::Offline => ("reconnecting", AMBER),
    };
    let busy = if ui.view.pending {
        "queued"
    } else if ui.busy {
        "syncing"
    } else {
        "E2EE"
    };
    let tail = format!(" {busy}   ● {label} ");
    let name = truncate(
        &ui.view.name,
        (area.width as usize).saturating_sub(tail.width() + 10),
    );
    let fill = (area.width as usize).saturating_sub(tail.width() + 8 + name.width());
    let title = Line::from(vec![
        Span::styled("  chat  ", Style::new().bg(ACCENT).fg(BG).bold()),
        format!(" {name}").fg(TEXT).bold(),
        " ".repeat(fill.saturating_sub(1)).into(),
        tail.fg(color),
    ]);
    f.render_widget(Paragraph::new(title).bg(SURFACE), area);
}

fn sidebar(f: &mut Frame<'_>, area: Rect, ui: &Ui) {
    let boxes = panel("Rooms");
    let inner = boxes.inner(area);
    f.render_widget(boxes, area);
    let cards = &ui.view.cards;
    if cards.is_empty() {
        let lines = vec![
            Line::raw(""),
            Line::raw("  No rooms yet"),
            Line::raw("  /dm USER"),
            Line::raw("  /group NAME"),
        ];
        f.render_widget(Paragraph::new(lines).fg(MUTED), inner);
        return;
    }
    let selected = cards
        .iter()
        .position(|card| Some(card.id) == ui.view.focus.room)
        .unwrap_or_default();
    let capacity = (inner.height as usize / 2).max(1);
    let start = selected
        .saturating_sub(capacity / 2)
        .min(cards.len().saturating_sub(capacity));
    let mut lines = vec![];
    for (pos, card) in cards.iter().enumerate().skip(start).take(capacity) {
        let active = pos == selected;
        let fg = if active { ACCENT } else { TEXT };
        let bg = if active { ACTIVE } else { BG };
        let marker = if active { "▌ " } else { "  " };
        let count = if card.unread > 0 {
            format!(" {} ", card.unread)
        } else {
            String::new()
        };
        let size = usize::from(inner.width).saturating_sub(3 + count.width());
        let title = truncate(&card.title, size);
        let padding = " ".repeat(size.saturating_sub(title.width()));
        let title = Line::from(vec![
            marker.fg(fg),
            title.fg(fg).bold(),
            padding.into(),
            count.fg(BG).bg(AMBER).bold(),
        ])
        .bg(bg);
        let kind = if card.direct { "private" } else { "group" };
        let state = if card.state == "active" {
            String::new()
        } else {
            format!(" · {}", card.state)
        };
        let sub = Line::from(vec![format!("  {kind}").fg(MUTED), state.fg(AMBER)]).bg(bg);
        lines.extend([title, sub]);
    }
    f.render_widget(Paragraph::new(lines), inner);
}

impl Message {
    // Cache row offsets, so even a full 1 MiB message can scroll without
    // allocating a terminal widget or a separate string for each wrapped row.
    fn wrap(&mut self, width: usize) {
        self.breaks.clear();
        self.breaks.push(0);
        let mut used = 0;
        for (i, g) in self.text.grapheme_indices(true) {
            if g == "\n" {
                self.breaks.push((i + 1) as u32);
                used = 0;
                continue;
            }
            let cells = g.width();
            if used > 0 && used + cells > width {
                self.breaks.push(i as u32);
                used = 0;
            }
            used += cells;
        }
    }

    fn row(&self, n: usize) -> Line<'_> {
        if n == 0 {
            return Line::from(self.heading.as_str())
                .fg(if self.mine { ACCENT } else { VIOLET })
                .bold();
        }
        let Some(&start) = self.breaks.get(n - 1) else {
            return Line::default();
        };
        let end = self.breaks.get(n).map_or(self.text.len(), |i| *i as usize);
        Line::from(self.text[start as usize..end].trim_end_matches('\n')).fg(TEXT)
    }
}

fn empty(f: &mut Frame<'_>, area: Rect, card: Option<&Card>) {
    let lines = match card {
        None => vec![
            "Welcome to chat",
            "Open a conversation with /dm USER",
            "Create a room with /group NAME",
            "Press F1 to explore commands",
        ],
        Some(card) if card.state == "request" && card.direct => vec![
            "Private request",
            card.detail.as_str(),
            "Messages stay hidden until you accept.",
            "/accept     /block",
        ],
        Some(card) if card.state == "request" => vec![
            "Group invitation",
            card.detail.as_str(),
            "Join to receive new messages.",
            "/accept     /decline",
        ],
        Some(card) if card.state == "pending" => vec![
            "Waiting for acceptance",
            "You can send the first message now.",
        ],
        Some(card) if matches!(card.state, "closed" | "left") => {
            vec!["No messages in this archive"]
        }
        Some(card) if !card.direct => vec!["No messages yet", "Invite someone with /invite USER"],
        _ => vec!["No messages yet", "Send a message below."],
    };
    let content = lines
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            if i == 0 {
                Line::from(s).fg(ACCENT).bold()
            } else {
                Line::from(s).fg(MUTED)
            }
        })
        .collect::<Vec<_>>();
    let top = area.height.saturating_sub(content.len() as u16) / 2;
    let area = Rect::new(area.x, area.y + top, area.width, area.height - top);
    f.render_widget(
        Paragraph::new(content)
            .centered()
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn timeline(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let card = ui.view.selected();
    let label = card.map_or("Messages", |c| c.title.as_str());
    let title = truncate(label, usize::from(area.width).saturating_sub(6));
    let mut frame = panel(&title);
    if let Some(card) = card {
        let state = format!(" {} · {} ", card.state, card.detail);
        frame = frame.title_bottom(Line::from(state).fg(MUTED).right_aligned());
    }
    let inner = frame.inner(area).inner(ratatui::layout::Margin::new(1, 0));
    f.render_widget(frame, area);
    ui.height = inner.height as usize;
    if ui.view.messages.is_empty() {
        ui.max_scroll = 0;
        ui.scroll = 0;
        empty(f, inner, card);
        return;
    }
    let mut length = 0;
    for m in &mut ui.view.messages {
        if ui.wrap_width != inner.width || m.breaks.is_empty() {
            m.wrap(inner.width as usize);
        }
        length += m.breaks.len() + 2;
    }
    ui.wrap_width = inner.width;
    ui.max_scroll = length.saturating_sub(ui.height);
    ui.scroll = ui.scroll.min(ui.max_scroll);
    let start = ui.max_scroll - ui.scroll;
    let end = start + ui.height;
    let mut offset = 0;
    let mut visible = Vec::with_capacity(ui.height);
    for m in &ui.view.messages {
        if offset >= end {
            break;
        }
        let count = m.breaks.len() + 2;
        for n in start.saturating_sub(offset)..count.min(end - offset) {
            visible.push(m.row(n));
        }
        offset += count;
    }
    let gap = inner.height.saturating_sub(visible.len() as u16);
    f.render_widget(
        Paragraph::new(visible),
        Rect::new(inner.x, inner.y + gap, inner.width, inner.height - gap),
    );
}

fn compose(f: &mut Frame<'_>, area: Rect, ui: &Ui) {
    let title = if ui.editor.text.starts_with('/') && !ui.editor.text.starts_with("//") {
        "Command"
    } else {
        "Message"
    };
    let box_frame = panel(title);
    let inner = box_frame
        .inner(area)
        .inner(ratatui::layout::Margin::new(1, 0));
    f.render_widget(box_frame, area);
    let (shown, left) = ui.editor.visible(inner.width);
    let line = if shown.is_empty() {
        "Type a message or /help".fg(MUTED)
    } else {
        shown.fg(TEXT)
    };
    f.render_widget(Paragraph::new(line), inner);
    if ui.panel.is_none() && inner.width > 0 {
        f.set_cursor_position((inner.x + left, inner.y));
    }
}

fn dialog(f: &mut Frame<'_>, ui: &mut Ui) {
    let Some(p) = &ui.panel else {
        return;
    };
    let area = f.area();
    let width = area.width.saturating_sub(4).min(96);
    let height = area.height.saturating_sub(2).min(32);
    let rect = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let block = panel(&p.title)
        .bg(SURFACE)
        .title_bottom(Line::from(" PgUp / PgDn   Esc ").fg(MUTED).right_aligned());
    let inner = block.inner(rect).inner(ratatui::layout::Margin::new(1, 0));
    f.render_widget(block, rect);
    let mut lines = Vec::new();
    for content in &p.lines {
        let mut start = 0;
        let mut used = 0;
        for (i, g) in content.grapheme_indices(true) {
            let cells = g.width();
            if used > 0 && used + cells > inner.width as usize {
                lines.push(Line::from(&content[start..i]));
                start = i;
                used = 0;
            }
            used += cells;
        }
        lines.push(Line::from(&content[start..]));
    }
    ui.panel_offset = ui
        .panel_offset
        .min(lines.len().saturating_sub(inner.height as usize));
    let visible: Vec<_> = lines
        .into_iter()
        .skip(ui.panel_offset)
        .take(inner.height as usize)
        .collect();
    f.render_widget(Paragraph::new(visible).fg(TEXT), inner);
}

pub fn draw(f: &mut Frame<'_>, ui: &mut Ui) {
    let area = f.area();
    f.render_widget(Block::new().bg(BG).fg(TEXT), area);
    if area.width < 28 || area.height < 10 {
        f.render_widget(
            Paragraph::new("Resize to at least 28×10. Ctrl+C quits.")
                .fg(AMBER)
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let [top, body, bottom] = Layout::vertical([Length(1), Min(8), Length(1)]).areas(area);
    header(f, top, ui);
    let chat = if area.width >= 72 {
        let [rooms, chat] =
            Layout::horizontal([Length((area.width / 4).clamp(23, 36)), Min(35)]).areas(body);
        sidebar(f, rooms, ui);
        chat
    } else {
        body
    };
    let [timeline_area, composer] = Layout::vertical([Min(5), Length(3)]).areas(chat);
    timeline(f, timeline_area, ui);
    compose(f, composer, ui);
    let info = if let Some(error) = &ui.error {
        format!(" ! {error}").fg(ERROR)
    } else if let Some(note) = &ui.notice {
        format!(" {note}").fg(ACCENT)
    } else if ui.scroll > 0 || ui.view.focus.skip > 0 {
        " History · PgDn for newer messages".fg(AMBER)
    } else if ui.view.total > ui.view.messages.len() {
        " PgUp older    Tab rooms    F1 help    Ctrl+C quit".fg(MUTED)
    } else {
        " F1 help    Tab rooms    PgUp history    Ctrl+C quit".fg(MUTED)
    };
    f.render_widget(Paragraph::new(info).bg(SURFACE), bottom);
    dialog(f, ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_multibyte_messages_and_preserve_blank_lines() {
        let mut m = Message {
            heading: "a".into(),
            text: "好你\n\nword🙂".into(),
            mine: false,
            breaks: vec![],
        };
        m.wrap(4);
        assert_eq!(m.breaks.len(), 4);
        assert_eq!(m.row(1).to_string(), "好你");
        assert_eq!(m.row(2).to_string(), "");
        assert_eq!(m.row(4).to_string(), "🙂");
        assert_eq!(truncate("hello🌞", 6), "hello…");
    }
}
