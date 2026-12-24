use super::{Connection, Ui, controls::Action, session::Message};
use crate::i18n::tr;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Margin, Rect, Size,
    },
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(super) const BG: Color = Color::Rgb(15, 22, 35);
pub(super) const SURFACE: Color = Color::Rgb(23, 33, 49);
pub(super) const ACTIVE: Color = Color::Rgb(29, 61, 76);
pub(super) const TEXT: Color = Color::Rgb(226, 235, 245);
pub(super) const MUTED: Color = Color::Rgb(148, 168, 194);
pub(super) const ACCENT: Color = Color::Rgb(103, 236, 207);
const VIOLET: Color = Color::Rgb(190, 177, 255);
pub(super) const AMBER: Color = Color::Rgb(255, 204, 120);
pub(super) const ERROR: Color = Color::Rgb(255, 145, 151);

pub(super) fn panel(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(ACTIVE))
        .title(Line::from(format!(" {title} ")).fg(ACCENT).bold())
}

pub(super) fn truncate(text: &str, width: usize) -> String {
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

fn header(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let (label, color) = match ui.socket {
        Connection::Connecting => (tr("connecting", "连接中"), MUTED),
        Connection::Online => (tr("live", "在线"), ACCENT),
        Connection::Offline => (tr("reconnecting", "重新连接"), AMBER),
    };
    let busy = if ui.view.pending {
        tr("queued", "排队中")
    } else if ui.busy {
        tr("syncing", "同步中")
    } else {
        "E2EE"
    };
    let brand = " chat ";
    let tail = format!(" {busy} ● {label} ");
    let name = truncate(
        &ui.view.name,
        (area.width as usize).saturating_sub(tail.width() + brand.width() + 4),
    );
    let account = format!(" {name} ▾ ");
    let fill = (area.width as usize).saturating_sub(tail.width() + brand.width() + account.width());
    let rect = Rect::new(
        area.x + brand.width() as u16,
        area.y,
        account.width() as u16,
        1,
    );
    ui.controls.hit(rect, Action::Lock);
    let title = Line::from(vec![
        Span::styled(brand, Style::new().bg(ACCENT).fg(BG).bold()),
        account.fg(TEXT).bold(),
        " ".repeat(fill).into(),
        tail.fg(color),
    ]);
    f.render_widget(Paragraph::new(title).bg(SURFACE), area);
}

fn state_label(value: &str) -> &str {
    match value {
        "closed" => tr("closed", "已解散"),
        "left" => tr("left", "已离开"),
        "pending" => tr("pending", "等待确认"),
        "request" => tr("request", "待处理"),
        "active" => tr("active", "活跃"),
        _ => value,
    }
}

fn sidebar(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let boxes = panel(tr("Rooms", "房间"));
    let mut inner = boxes.inner(area);
    f.render_widget(boxes, area);
    ui.controls.sidebar = Some(area);
    let grip = Rect::new(area.right() - 1, area.y + area.height / 2, 1, 1);
    let dragging = ui.controls.dragging.is_some();
    f.render_widget(
        Paragraph::new("↔")
            .fg(if dragging { BG } else { ACCENT })
            .bg(if dragging { ACCENT } else { BG }),
        grip,
    );
    inner.height = inner.height.saturating_sub(1);
    let middle = inner.width / 2;
    for (x, w, title, command) in [
        (inner.x, middle, tr("+ DM", "+ 私聊"), "/dm "),
        (
            inner.x + middle,
            inner.width - middle,
            tr("+ Group", "+ 群组"),
            "/group ",
        ),
    ] {
        let rect = Rect::new(x, inner.bottom(), w, 1);
        f.render_widget(
            Paragraph::new(title).fg(ACCENT).bg(SURFACE).centered(),
            rect,
        );
        ui.controls.hit(rect, Action::Command(command));
    }
    let cards = &ui.view.cards;
    if cards.is_empty() {
        let lines = vec![
            Line::raw(""),
            Line::raw(tr("  No rooms yet", "  暂无房间")),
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
        ui.controls.hit(
            Rect::new(inner.x, inner.y + 2 * (pos - start) as u16, inner.width, 2),
            Action::Room(card.id),
        );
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
        let kind = if card.direct {
            tr("private", "私聊")
        } else {
            tr("group", "群组")
        };
        let state = if card.state == "active" {
            String::new()
        } else {
            format!(" · {}", state_label(card.state))
        };
        let pad = usize::from(inner.width).saturating_sub(3 + kind.width() + state.width());
        let sub = Line::from(vec![
            format!("  {kind}").fg(MUTED),
            state.fg(AMBER),
            " ".repeat(pad).into(),
        ])
        .bg(bg);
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

    fn row(&self, n: usize) -> &str {
        let start = self.breaks[n] as usize;
        let end = self
            .breaks
            .get(n + 1)
            .map_or(self.text.len(), |i| *i as usize);
        self.text[start..end].trim_end_matches('\n')
    }
}

fn empty(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let (title, note, actions) = match ui.view.selected() {
        None => (
            tr("Welcome to chat", "欢迎使用 chat"),
            tr(
                "Start a conversation or press F1 for help.",
                "开始聊天，按 F1 查看帮助。",
            ),
            vec!["/dm ", "/group "],
        ),
        Some(card) if card.state == "request" && card.direct => (
            tr("Private request", "私聊请求"),
            tr(
                "Messages stay hidden until you accept.",
                "接受请求后才能看到消息。",
            ),
            vec!["/accept", "/block"],
        ),
        Some(card) if card.state == "request" => (
            tr("Group invitation", "群组邀请"),
            tr(
                "Join to receive new messages.",
                "确认加入后即可接收新消息。",
            ),
            vec!["/accept", "/decline"],
        ),
        Some(card) if card.state == "pending" => (
            tr("Waiting for acceptance", "等待对方确认"),
            tr("You can send the first message now.", "可以先发送消息。"),
            vec![],
        ),
        Some(card) if matches!(card.state, "closed" | "left") => (
            tr("No messages in this archive", "暂无历史消息"),
            "",
            vec![],
        ),
        Some(card) if !card.direct => (
            tr("No messages yet", "暂无消息"),
            tr(
                "Invite someone with /invite USER",
                "用 /invite USER 邀请成员",
            ),
            vec!["/invite "],
        ),
        _ => (
            tr("No messages yet", "暂无消息"),
            tr("Send a message below.", "在下方发送消息。"),
            vec![],
        ),
    };
    let y = area.y + area.height.saturating_sub(4) / 2;
    let row = |offset| Rect::new(area.x, y + offset, area.width, 1);
    f.render_widget(Paragraph::new(title).fg(ACCENT).bold().centered(), row(0));
    f.render_widget(Paragraph::new(note).fg(MUTED).centered(), row(1));
    if !actions.is_empty() {
        let w = actions
            .iter()
            .map(|c| c.trim().width() as u16 + 3)
            .sum::<u16>()
            - 1;
        let mut x = area.x + area.width.saturating_sub(w) / 2;
        for action in actions {
            let label = action.trim();
            let rect = Rect::new(
                x,
                (y + 3).min(area.bottom() - 1),
                label.width() as u16 + 2,
                1,
            );
            f.render_widget(Paragraph::new(label).centered().bg(ACTIVE).fg(ACCENT), rect);
            ui.controls.hit(rect, Action::Command(action));
            x = rect.right() + 1;
        }
    }
}

// Keep one segment per logical item. Scrolling a long message only processes
// its visible rows, including text lines with no printable characters.
#[derive(Clone, Copy)]
enum Segment {
    Gap,
    Day,
    Sender,
    Text,
    Preview,
}

fn timeline(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let card = ui.view.selected();
    let label = card.map_or(tr("Messages", "消息"), |c| c.title.as_str());
    let title = truncate(label, usize::from(area.width).saturating_sub(6));
    let mut frame = panel(&title);
    if let Some(card) = card {
        let state = format!(" {} · {} ", state_label(card.state), card.detail);
        frame = frame.title_bottom(Line::from(state).fg(MUTED).right_aligned());
        ui.controls.hit(
            Rect::new(area.x, area.bottom() - 1, area.width, 1),
            Action::Command("/members"),
        );
    }
    let inner = frame.inner(area).inner(Margin::new(1, 0));
    f.render_widget(frame, area);
    ui.height = inner.height as usize;
    if ui.view.messages.is_empty() {
        ui.max_scroll = 0;
        ui.scroll = 0;
        empty(f, inner, ui);
        return;
    }
    let width = inner.width.saturating_sub(7);
    ui.graphics.layout(
        &ui.view.messages,
        Size::new(width.min(42), inner.height.saturating_sub(2).min(9)),
    );
    let mut pieces = Vec::with_capacity(ui.view.messages.len() * 5);
    let mut previous = None;
    let mut length = 0usize;
    for (i, m) in ui.view.messages.iter_mut().enumerate() {
        if ui.wrap_width != width || m.breaks.is_empty() {
            m.wrap(usize::from(width));
        }
        let mut add = |kind, count| {
            pieces.push((length, i, kind, count));
            length += count;
        };
        let changed = previous.is_some_and(|(id, _)| id != m.sender);
        let day = previous.is_none_or(|(_, d): (_, &str)| d != m.when.day);
        if changed {
            add(Segment::Gap, 1);
        }
        if day {
            add(Segment::Day, 1);
        }
        if changed || day {
            add(Segment::Sender, 1);
        }
        add(Segment::Text, m.breaks.len());
        if let Some(p) = ui.graphics.get(m.position) {
            add(Segment::Preview, p.size().height as usize);
        }
        previous = Some((m.sender, m.when.day.as_str()));
    }
    ui.wrap_width = width;
    ui.max_scroll = length.saturating_sub(ui.height);
    ui.scroll = ui.scroll.min(ui.max_scroll);
    let start = ui.max_scroll - ui.scroll;
    let end = start + ui.height;
    let gap = ui.height.saturating_sub(length) as u16;
    let overlays = ui.panel.is_some() || !ui.suggestions().is_empty();
    let mut at_top = true;
    for (offset, index, kind, count) in pieces {
        if offset >= end {
            break;
        }
        if offset + count <= start {
            continue;
        }
        let m = &ui.view.messages[index];
        let fg = if m.mine { ACCENT } else { VIOLET };
        let begin = start.saturating_sub(offset);
        let stop = count.min(end - offset);
        let row = |n| {
            Rect::new(
                inner.x,
                inner.y + gap + (offset + n - start) as u16,
                inner.width,
                1,
            )
        };
        let mut hit = row(begin);
        hit.height = (stop - begin) as u16;
        if !matches!(kind, Segment::Gap | Segment::Day) {
            ui.controls.hit(hit, Action::Details(m.position));
        }
        let author = || Paragraph::new(m.heading.as_str()).fg(fg).bold();
        if at_top && matches!(kind, Segment::Text | Segment::Preview) {
            // A scrolled group can begin above the viewport. Keep the sender on
            // the top border so every visible row still has its own content.
            let avail = area.width.saturating_sub(title.width() as u16 + 7);
            if avail >= 4 {
                let tag = format!(" {} ", truncate(&m.heading, usize::from(avail - 2)));
                let w = tag.width() as u16;
                f.render_widget(
                    Paragraph::new(tag).fg(fg).bold(),
                    Rect::new(area.right() - 1 - w, area.y, w, 1),
                );
            }
        }
        match kind {
            Segment::Gap => {}
            Segment::Day => {
                let day = format!("── {} ──", m.when.day);
                f.render_widget(Paragraph::new(day).fg(MUTED).centered(), hit);
            }
            Segment::Sender => f.render_widget(author(), hit),
            Segment::Text => {
                for n in begin..stop {
                    let mut rect = row(n);
                    if n == 0 {
                        let clock = Rect::new(rect.right() - 5, rect.y, 5, 1);
                        f.render_widget(Paragraph::new(m.when.short.as_str()).fg(MUTED), clock);
                    }
                    rect.width = width;
                    f.render_widget(
                        Paragraph::new(m.row(n)).fg(if m.file_size.is_some() {
                            AMBER
                        } else {
                            TEXT
                        }),
                        rect,
                    );
                }
            }
            Segment::Preview => {
                if !overlays
                    && begin == 0
                    && stop == count
                    && let Some(p) = ui.graphics.get(m.position)
                {
                    hit.width = p.size().width;
                    f.render_widget(ratatui_image::Image::new(p), hit);
                } else if !overlays {
                    f.render_widget(
                        Paragraph::new(tr("Scroll for image", "滚动查看图片")).fg(MUTED),
                        hit,
                    );
                }
            }
        }
        at_top = false;
    }
}

fn compose(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let command = ui.editor.text.starts_with('/') && !ui.editor.text.starts_with("//");
    let title = if command {
        tr("Command", "命令")
    } else {
        tr("Message", "消息")
    };
    let block = panel(title);
    let mut inner = block.inner(area).inner(Margin::new(1, 0));
    f.render_widget(block, area);
    let send = tr(" Send ", " 发送 ");
    let attach = if inner.width < 46 {
        " + "
    } else {
        tr(" + File ", " + 文件 ")
    };
    for (label, action, fg, bg) in [
        (send, Action::Send, BG, ACCENT),
        (attach, Action::Command("/file "), ACCENT, ACTIVE),
    ] {
        let w = label.width() as u16;
        let rect = Rect::new(inner.right() - w, inner.y, w, 1);
        f.render_widget(Paragraph::new(label).fg(fg).bg(bg).bold(), rect);
        ui.controls.hit(rect, action);
        inner.width -= w + 1;
    }
    ui.controls.hit(inner, Action::Editor);
    let (shown, left) = ui.editor.visible(inner.width);
    let line = if shown.is_empty() {
        tr(
            "Type a message, drop a file or use /help",
            "输入消息、拖放文件，或使用 /help",
        )
        .fg(MUTED)
    } else {
        shown.fg(TEXT)
    };
    f.render_widget(Paragraph::new(line), inner);
    if ui.panel.is_none() && inner.width > 0 {
        f.set_cursor_position((inner.x + left, inner.y));
    }
}

fn suggestions(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let choices = ui.suggestions();
    if choices.is_empty() {
        return;
    }
    let capacity = (area.height.saturating_sub(2) as usize)
        .min(7)
        .min(choices.len());
    let h = capacity as u16 + 2;
    let rect = Rect::new(area.x, area.bottom() - h, area.width.min(82), h);
    f.render_widget(Clear, rect);
    let block = panel(tr("Commands ↑↓ Tab", "命令 ↑↓ Tab")).bg(SURFACE);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let index = ui.controls.selection.min(choices.len() - 1);
    let start = index
        .saturating_sub(capacity / 2)
        .min(choices.len() - capacity);
    for (i, c) in choices.iter().enumerate().skip(start).take(capacity) {
        let rect = Rect::new(inner.x, inner.y + (i - start) as u16, inner.width, 1);
        let active = i == index;
        let width = if inner.width > 58 {
            28
        } else {
            (inner.width as usize / 2).clamp(9, 20)
        };
        let usage = truncate(&c.usage(), width - 2);
        let pad = width - usage.width() - 1;
        let line = Line::from(vec![
            format!(" {usage}{}", " ".repeat(pad))
                .fg(if active { ACCENT } else { TEXT })
                .bold(),
            truncate(c.description(), inner.width as usize - width).fg(if active {
                TEXT
            } else {
                MUTED
            }),
        ]);
        f.render_widget(
            Paragraph::new(line).bg(if active { ACTIVE } else { SURFACE }),
            rect,
        );
        ui.controls.hit(rect, Action::Complete(i));
    }
}

fn dialog(f: &mut Frame<'_>, ui: &mut Ui) {
    let Some(p) = &ui.panel else {
        return;
    };
    ui.controls.begin();
    let area = f.area();
    let width = area.width.saturating_sub(4).min(96);
    let mut lines = Vec::new();
    for content in &p.lines {
        let mut start = 0;
        let mut used = 0;
        for (i, g) in content.grapheme_indices(true) {
            let cells = g.width();
            if used > 0 && used + cells > width.saturating_sub(4) as usize {
                lines.push(Line::from(&content[start..i]));
                start = i;
                used = 0;
            }
            used += cells;
        }
        lines.push(Line::from(&content[start..]));
    }
    let height = (lines.len() + 6)
        .clamp(8, 32)
        .min(area.height.saturating_sub(2) as usize) as u16;
    let rect = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let block = panel(&p.title)
        .bg(SURFACE)
        .title_bottom(Line::from(" PgUp/PgDn · Esc ").fg(MUTED).right_aligned());
    let mut inner = block.inner(rect).inner(Margin::new(1, 1));
    f.render_widget(block, rect);
    let y = inner.bottom() - 1;
    inner.height = inner.height.saturating_sub(2);
    ui.panel_offset = ui
        .panel_offset
        .min(lines.len().saturating_sub(inner.height as usize));
    let visible: Vec<_> = lines
        .into_iter()
        .skip(ui.panel_offset)
        .take(inner.height as usize)
        .collect();
    f.render_widget(Paragraph::new(visible).fg(TEXT), inner);
    let mut x = inner.x;
    let can_save = ui.controls.can_save;
    let details = ui.controls.details.is_some();
    let mut button = |label: &'static str, action, primary| {
        let w = label.width() as u16 + 2;
        if x + w > inner.right() {
            return;
        }
        let rect = Rect::new(x, y, w, 1);
        let fg = if primary { BG } else { TEXT };
        let bg = if primary { ACCENT } else { ACTIVE };
        f.render_widget(Paragraph::new(label).centered().fg(fg).bg(bg).bold(), rect);
        ui.controls.hit(rect, action);
        x = rect.right() + 1;
    };
    if ui.confirm {
        button(tr("Confirm", "确认"), Action::Confirm, true);
    }
    if can_save {
        button(tr("Save as", "另存为"), Action::Save, true);
    }
    button(
        if ui.confirm {
            tr("Cancel", "取消")
        } else {
            tr("Close", "关闭")
        },
        Action::Close,
        false,
    );
    if details {
        button("←", Action::Earlier, false);
        button("→", Action::Later, false);
    }
}

fn footer(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let info = if let Some(error) = &ui.error {
        format!(" ! {error}").fg(ERROR)
    } else if ui.controls.dragging.is_some()
        && let Some(rooms) = ui.controls.sidebar
    {
        format!(
            " {} · {} · Alt+0 {}",
            tr("Rooms", "房间"),
            rooms.width,
            tr("reset", "重置")
        )
        .fg(ACCENT)
    } else if let Some(p) = ui.transfer {
        let stage = match p.stage {
            "Uploading" => tr("Uploading", "上传中"),
            "Downloading" => tr("Downloading", "下载中"),
            _ => tr("Encrypting", "加密中"),
        };
        let done = p
            .bytes
            .saturating_mul(100)
            .checked_div(p.total)
            .unwrap_or(100);
        format!(
            " {stage} {done}% · {}/{} KiB",
            p.bytes.div_ceil(1024),
            p.total.div_ceil(1024)
        )
        .fg(AMBER)
    } else if let Some(note) = &ui.notice {
        format!(" {note}").fg(ACCENT)
    } else if ui.scroll > 0 || ui.view.focus.skip > 0 {
        tr(
            " History · PgDn for newer messages",
            " 历史消息 · PgDn 查看较新的消息",
        )
        .fg(AMBER)
    } else {
        let mut x = area.x;
        for (label, action) in [
            (tr(" F1 help ", " F1 帮助 "), Action::Help),
            (tr(" Tab rooms ", " Tab 房间 "), Action::NextRoom),
            (tr(" F2 accounts ", " F2 账号 "), Action::Lock),
            (tr(" F3 details ", " F3 详情 "), Action::Latest),
            (tr(" F4 images ", " F4 图片 "), Action::Images),
        ] {
            let w = label.width() as u16;
            if x + w <= area.right() {
                f.render_widget(
                    Paragraph::new(label).fg(MUTED).bg(SURFACE),
                    Rect::new(x, area.y, w, 1),
                );
                ui.controls.hit(Rect::new(x, area.y, w, 1), action);
                x += w;
            }
        }
        let remaining = Rect::new(x, area.y, area.right() - x, 1);
        let label = tr(" PgUp history  Ctrl+C quit", " PgUp 历史  Ctrl+C 退出");
        f.render_widget(
            Paragraph::new(if remaining.width >= label.width() as u16 {
                label
            } else {
                ""
            })
            .fg(MUTED)
            .bg(SURFACE),
            remaining,
        );
        return;
    };
    f.render_widget(Paragraph::new(info).bg(SURFACE), area);
}

pub fn draw(f: &mut Frame<'_>, ui: &mut Ui) {
    ui.controls.begin();
    let area = f.area();
    f.render_widget(Block::new().bg(BG).fg(TEXT), area);
    if area.width < 28 || area.height < 10 {
        f.render_widget(
            Paragraph::new(tr(
                "Resize to at least 28×10. Ctrl+C quits.",
                "请将终端调整至 28×10 或更大。Ctrl+C 退出。",
            ))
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
            Layout::horizontal([Length(ui.controls.room_width(area.width)), Min(35)]).areas(body);
        sidebar(f, rooms, ui);
        chat
    } else {
        ui.controls.dragging = None;
        body
    };
    let [timeline_area, composer] = Layout::vertical([Min(5), Length(3)]).areas(chat);
    timeline(f, timeline_area, ui);
    compose(f, composer, ui);
    footer(f, bottom, ui);
    suggestions(f, timeline_area, ui);
    dialog(f, ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_multibyte_messages_and_preserve_blank_lines() {
        let mut m = Message {
            heading: "a".into(),
            position: 1,
            sender: chat_protocol::Id::new(),
            when: super::super::session::Timestamp::from_time(time::OffsetDateTime::UNIX_EPOCH),
            file_size: None,
            preview: None,
            text: "好你\n\nword🙂".into(),
            mine: false,
            breaks: vec![],
        };
        m.wrap(4);
        assert_eq!(m.breaks.len(), 4);
        assert_eq!(m.row(0), "好你");
        assert_eq!(m.row(1), "");
        assert_eq!(m.row(3), "🙂");
        assert_eq!(truncate("hello🌞", 6), "hello…");
    }
}
