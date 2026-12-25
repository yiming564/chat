use super::{
    Connection, Ui, colors,
    commands::Choice,
    controls::{Action, Controls},
    session::{Card, Message},
};
use crate::i18n::{tr, trf};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Margin, Rect, Size,
    },
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr;

fn framed() -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(colors().border))
}

pub(super) fn panel(title: &str) -> Block<'static> {
    framed().title(Line::from(format!(" {title} ")).fg(colors().primary).bold())
}

fn room_title(card: &Card, width: usize, fg: ratatui::style::Color) -> Vec<Span<'static>> {
    if card.direct
        && let Some((name, handle)) = card.title.rsplit_once(" @")
    {
        identity(name, &format!("@{handle}"), width, fg)
    } else {
        vec![truncate(&card.title, width).fg(fg).bold()]
    }
}

pub(super) fn action_row<'a>(
    frame: &'a mut Frame<'_>,
    controls: &'a mut Controls,
    area: Rect,
) -> impl FnMut(&str, Action, bool) + 'a {
    let mut x = area.x;
    move |label, action, primary| {
        let width = label.width() as u16 + 2;
        if x.saturating_add(width) > area.right() {
            return;
        }
        let rect = Rect::new(x, area.y, width, 1);
        let c = colors();
        let (fg, bg) = if primary {
            (c.primary_text, c.primary)
        } else {
            (c.foreground, c.active)
        };
        let style = Paragraph::new(label).fg(fg).bg(bg).bold().centered();
        frame.render_widget(
            if controls.hot(rect) {
                style.underlined()
            } else {
                style
            },
            rect,
        );
        controls.hit(rect, action);
        x = rect.right() + 1;
    }
}

pub(super) use chat_terminal::truncate;

fn header(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let (label, color) = match ui.socket {
        Connection::Connecting => (tr("connecting", "连接中"), colors().muted),
        Connection::Online => (tr("live", "在线"), colors().success),
        Connection::Offline => (tr("reconnecting", "重新连接"), colors().warning),
    };
    let busy = if ui.view.pending {
        tr("queued", "排队中")
    } else if ui.syncing || ui.command_busy || ui.outbox.unsent() {
        tr("syncing", "同步中")
    } else {
        "E2EE"
    };
    let brand = " chat ";
    let tail = format!(" {busy} ● {label} ");
    let update = ui
        .updates
        .badge()
        .map(|badge| {
            let left = (area.width as usize).saturating_sub(brand.width() + tail.width() + 4);
            if badge.width() + 2 <= left {
                format!(" {badge} ")
            } else {
                "↑".to_owned()
            }
        })
        .unwrap_or_default();
    let name = truncate(
        &ui.view.name,
        (area.width as usize).saturating_sub(tail.width() + brand.width() + update.width() + 7),
    );
    let account = format!("    {name} ▾ ");
    let fill = (area.width as usize)
        .saturating_sub(tail.width() + brand.width() + account.width() + update.width());
    let rect = Rect::new(
        area.x + brand.width() as u16,
        area.y,
        account.width() as u16,
        1,
    );
    ui.controls.hit(rect, Action::Accounts);
    let badge = Rect::new(rect.right() + fill as u16, area.y, update.width() as u16, 1);
    if !update.is_empty() {
        ui.controls.hit(badge, Action::Update);
    }
    let title = Line::from(vec![
        Span::styled(
            brand,
            Style::new()
                .bg(colors().primary)
                .fg(colors().primary_text)
                .bold(),
        ),
        account
            .fg(colors().foreground)
            .bg(if ui.controls.hot(rect) {
                colors().hover
            } else {
                colors().surface
            })
            .bold(),
        " ".repeat(fill).into(),
        update.fg(colors().success).bg(if ui.controls.hot(badge) {
            colors().hover
        } else {
            colors().surface
        }),
        tail.fg(color),
    ]);
    f.render_widget(Paragraph::new(title).bg(colors().surface), area);
    ui.view
        .avatar
        .draw(f, &mut ui.graphics, rect.x + 1, rect.y, true);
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
    let dragging = ui.controls.dragging.is_some()
        || ui
            .controls
            .hot(Rect::new(area.right() - 1, area.y, 2, area.height));
    f.render_widget(
        Paragraph::new("↔")
            .fg(if dragging {
                colors().background
            } else {
                colors().primary
            })
            .bg(if dragging {
                colors().primary
            } else {
                colors().background
            }),
        grip,
    );
    inner.height = inner.height.saturating_sub(1);
    let middle = inner.width / 2;
    for (x, w, title, command) in [
        (inner.x, middle, tr("+ DM", "+ 私聊"), "/dm @"),
        (
            inner.x + middle,
            inner.width - middle,
            tr("+ Group", "+ 群组"),
            "/group ",
        ),
    ] {
        let rect = Rect::new(x, inner.bottom(), w, 1);
        f.render_widget(
            Paragraph::new(title)
                .fg(colors().primary)
                .bg(if ui.controls.hot(rect) {
                    colors().hover
                } else {
                    colors().surface
                })
                .centered(),
            rect,
        );
        ui.controls.hit(rect, Action::Command(command));
    }
    let cards = &ui.view.cards;
    if cards.is_empty() {
        let lines = vec![
            Line::raw(""),
            Line::raw(tr("  No rooms yet", "  暂无房间")),
            Line::raw("  /dm @USER"),
            Line::raw("  /group NAME"),
        ];
        f.render_widget(Paragraph::new(lines).fg(colors().muted), inner);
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
    let c = colors();
    for (pos, card) in cards.iter().enumerate().skip(start).take(capacity) {
        let rect = Rect::new(inner.x, inner.y + 2 * (pos - start) as u16, inner.width, 2);
        ui.controls.hit(rect, Action::Room(card.id));
        let active = pos == selected;
        let bg = if ui.controls.hot(rect) {
            c.hover
        } else if active {
            c.active
        } else {
            c.background
        };
        let fg = if active { c.primary } else { c.foreground };
        let marker = if active { "▌ " } else { "  " };
        let count = if card.unread > 0 {
            format!(" {} ", card.unread)
        } else {
            String::new()
        };
        let size = usize::from(rect.width).saturating_sub(marker.width() + count.width() + 3);
        let mut line = Line::from(marker.fg(fg));
        line.push_span("   ");
        line.extend(room_title(card, size, fg));
        if !count.is_empty() {
            line.push_span(
                " ".repeat((rect.width as usize).saturating_sub(line.width() + count.width())),
            );
            line.push_span(count.fg(c.primary_text).bg(c.warning).bold());
        }
        let summary = truncate(&card.summary, usize::from(rect.width).saturating_sub(3));
        let summary = Line::from(vec![
            marker.fg(fg),
            summary.fg(if card.state == "request" {
                c.warning
            } else {
                c.muted
            }),
        ]);
        f.render_widget(Paragraph::new(vec![line, summary]).bg(bg), rect);
        card.avatar.draw(
            f,
            &mut ui.graphics,
            rect.x + 2,
            rect.y,
            ui.panel.is_none() && ui.menu.is_none(),
        );
    }
}

pub(super) fn identity(
    display: &str,
    handle: &str,
    width: usize,
    fg: ratatui::style::Color,
) -> Vec<Span<'static>> {
    let room = width.saturating_sub(1);
    let name = truncate(display, room.saturating_sub(handle.width().min(room / 2)));
    let handle = truncate(handle, room.saturating_sub(name.width()));
    vec![name.fg(fg).bold(), " ".into(), handle.fg(colors().muted)]
}

impl Message {
    // Cache row offsets, so even a full 1 MiB message can scroll without
    // allocating a terminal widget or a separate string for each wrapped row.
    fn wrap(&mut self, width: usize) {
        super::document::wrap(&self.text, &mut self.breaks, width);
    }

    pub(super) fn row(&self, n: usize) -> &str {
        super::document::row(&self.text, &self.breaks, n)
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
            vec!["/dm @", "/group "],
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
                "Invite someone with /invite @USER",
                "用 /invite @USER 邀请成员",
            ),
            vec!["/invite @"],
        ),
        _ => (
            tr("No messages yet", "暂无消息"),
            tr("Send a message below.", "在下方发送消息。"),
            vec![],
        ),
    };
    let y = area.y + area.height.saturating_sub(4) / 2;
    let row = |offset| Rect::new(area.x, y + offset, area.width, 1);
    f.render_widget(
        Paragraph::new(title).fg(colors().primary).bold().centered(),
        row(0),
    );
    f.render_widget(Paragraph::new(note).fg(colors().muted).centered(), row(1));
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
            f.render_widget(
                Paragraph::new(label)
                    .centered()
                    .bg(if ui.controls.hot(rect) {
                        colors().hover
                    } else {
                        colors().active
                    })
                    .fg(colors().primary),
                rect,
            );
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
    Quote,
    Text,
    Preview,
}

fn message_line(m: &Message, n: usize, selected: Option<std::ops::Range<usize>>) -> Line<'_> {
    let c = colors();
    let mut start = m.breaks[n] as usize;
    let end = start + m.row(n).len();
    let mut line = Line::default();
    let mut mentions = &m.mentions[m.mentions.partition_point(|a| a.handle.end <= start)..];
    while start < end {
        let mut next = end;
        let mut style = if m.recalled {
            Style::new().fg(c.muted).italic()
        } else if m.original.is_some() {
            Style::new().fg(c.warning)
        } else {
            Style::new().fg(c.foreground)
        };
        if let Some(link) = mentions.first() {
            if start < link.display.start {
                next = next.min(link.display.start);
            } else if start < link.display.end {
                style = style.fg(c.primary).bold();
                next = next.min(link.display.end);
            } else {
                style = style.fg(c.muted);
                next = next.min(link.handle.end);
            }
        }
        if let Some(sel) = &selected {
            if sel.contains(&start) {
                style = style.bg(c.selection);
                next = next.min(sel.end);
            } else if start < sel.start {
                next = next.min(sel.start);
            }
        }
        line.push_span(Span::styled(&m.text[start..next], style));
        start = next;
        if mentions.first().is_some_and(|a| start >= a.handle.end) {
            mentions = &mentions[1..];
        }
    }
    line
}

fn echoes(f: &mut Frame<'_>, mut area: Rect, ui: &Ui) -> Rect {
    use super::outgoing::Status;
    if ui.scroll != 0 || ui.view.focus.skip != 0 {
        return area;
    }
    for echo in ui
        .outbox
        .visible(ui.view.focus.room)
        .take(usize::from(area.height.saturating_sub(1)))
    {
        area.height -= 1;
        let row = Rect::new(area.x, area.bottom(), area.width, 1);
        let (label, fg) = match echo.status {
            Status::Sending => (tr("Sending…", "发送中…"), colors().muted),
            Status::Queued => (tr("Queued", "排队中"), colors().muted),
            Status::Uncertain => (tr("Pending · /sync", "待确认 · /sync"), colors().warning),
            Status::Failed => (tr("Failed · /unsent", "失败 · /unsent"), colors().warning),
            Status::Accepted => ("✓", colors().success),
        };
        let mut text = echo.reply.map_or_else(String::new, |n| format!("↪ #{n} "));
        text.push_str(&echo.excerpt);
        let available = usize::from(row.width).saturating_sub(label.width() + 1);
        f.render_widget(Line::from(truncate(&text, available)), row);
        f.render_widget(Line::from(label).fg(fg).right_aligned(), row);
    }
    area
}

fn timeline(f: &mut Frame<'_>, area: Rect, ui: &mut Ui, overlays: bool) {
    let card = ui.view.selected();
    let available = usize::from(area.width.saturating_sub(6));
    let mut title = Line::from(" ");
    title.extend(card.map_or_else(
        || vec![tr("Messages", "消息").fg(colors().primary).bold()],
        |card| room_title(card, available, colors().primary),
    ));
    title.push_span(" ");
    let title_width = title.width().saturating_sub(2) as u16;
    let mut frame = framed().title(title);
    if let Some(card) = card {
        let state = format!(" {} · {} ", state_label(card.state), card.detail);
        frame = frame.title_bottom(Line::from(state).fg(colors().muted).right_aligned());
        ui.controls.hit(
            Rect::new(area.x, area.bottom() - 1, area.width, 1),
            Action::Command("/members"),
        );
    }
    let inner = frame.inner(area).inner(Margin::new(1, 0));
    f.render_widget(frame, area);
    let inner = echoes(f, inner, ui);
    ui.height = inner.height as usize;
    ui.controls.timeline = Some(inner);
    if ui.view.messages.is_empty() {
        ui.max_scroll = 0;
        ui.scroll = 0;
        empty(f, inner, ui);
        return;
    }
    let width = inner.width.saturating_sub(9);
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
        if m.quote.is_some() {
            add(Segment::Quote, 1);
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
    if let Some(pos) = ui.controls.reveal.take()
        && let Some((line, ..)) = pieces
            .iter()
            .find(|(_, i, k, _)| ui.view.messages[*i].position == pos && matches!(k, Segment::Text))
    {
        let start = ui.max_scroll - ui.scroll;
        let top = (*line).min(start).max((line + 1).saturating_sub(ui.height));
        ui.scroll = ui.max_scroll.saturating_sub(top);
    }
    let start = ui.max_scroll - ui.scroll;
    let end = start + ui.height;
    let gap = ui.height.saturating_sub(length) as u16;
    let mut at_top = true;
    for (offset, index, kind, count) in pieces {
        if offset >= end {
            break;
        }
        if offset + count <= start {
            continue;
        }
        let m = &ui.view.messages[index];
        let fg = if m.mine {
            colors().primary
        } else {
            colors().secondary
        };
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
            if !matches!(kind, Segment::Text) {
                ui.controls.hit(hit, Action::Message(m.position, None));
            }
            if ui.selection.full(m) {
                f.render_widget(Block::new().bg(colors().selection), hit);
            } else if ui.controls.hot(hit) && !overlays {
                f.render_widget(Block::new().bg(colors().hover), hit);
            }
        }
        if at_top && matches!(kind, Segment::Text | Segment::Preview | Segment::Quote) {
            // A scrolled group can begin above the viewport. Keep the sender on
            // the top border so every visible row still has its own content.
            let avail = area.width.saturating_sub(title_width + 7);
            if avail >= 4 {
                let tag = Line::from(identity(&m.heading, &m.handle, usize::from(avail - 2), fg));
                let w = tag.width() as u16;
                f.render_widget(
                    Paragraph::new(tag),
                    Rect::new(area.right() - 1 - w, area.y, w, 1),
                );
            }
        }
        match kind {
            Segment::Gap => {}
            Segment::Day => {
                let day = format!("── {} ──", m.when.day);
                f.render_widget(Paragraph::new(day).fg(colors().muted).centered(), hit);
            }
            Segment::Sender => {
                m.avatar.draw(f, &mut ui.graphics, hit.x, hit.y, !overlays);
                hit.x += 3;
                hit.width = hit.width.saturating_sub(3);
                f.render_widget(
                    Line::from(identity(&m.heading, &m.handle, usize::from(hit.width), fg)),
                    hit,
                );
            }
            Segment::Quote => {
                let excerpt = truncate(
                    m.quote.as_deref().unwrap_or_default(),
                    usize::from(width.saturating_sub(2)),
                );
                f.render_widget(
                    Line::from(vec!["│ ".fg(colors().primary), excerpt.fg(colors().muted)]),
                    hit,
                );
            }
            Segment::Text => {
                if m.unread && !overlays {
                    ui.visible.push(m.id);
                }
                for n in begin..stop {
                    let mut rect = row(n);
                    ui.controls.hit(rect, Action::Message(m.position, Some(n)));
                    if n == 0 {
                        let clock = Rect::new(rect.right() - 5, rect.y, 5, 1);
                        if m.mine && !m.recalled {
                            let status = if m.read {
                                "✓✓".fg(colors().success)
                            } else {
                                "✓".fg(colors().muted)
                            };
                            f.render_widget(
                                Line::from(status).right_aligned(),
                                Rect::new(clock.x - 3, rect.y, 2, 1),
                            );
                        }
                        f.render_widget(
                            Paragraph::new(m.when.short.as_str()).fg(colors().muted),
                            clock,
                        );
                    }
                    rect.width = width;
                    f.render_widget(message_line(m, n, ui.selection.range(m)), rect);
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
                        Paragraph::new(tr("Scroll for image", "滚动查看图片")).fg(colors().muted),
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
    let reply = ui.reply_to.map(|n| {
        let who = ui
            .view
            .messages
            .iter()
            .find(|m| m.position == n)
            .map_or("", |m| m.handle.as_str());
        truncate(
            &trf!("Reply #{n} {who} · Esc ×", "回复 #{n} {who} · Esc ×"),
            usize::from(area.width.saturating_sub(4)),
        )
    });
    if reply.is_some() {
        ui.controls.hit(
            Rect::new(area.x, area.y, area.width, 1),
            Action::CancelReply,
        );
    }
    let block = panel(reply.as_deref().unwrap_or(title));
    let mut inner = block.inner(area).inner(Margin::new(1, 0));
    f.render_widget(block, area);
    let send = tr(" Send ", " 发送 ");
    let attach = if inner.width < 46 {
        " + "
    } else {
        tr(" + File ", " + 文件 ")
    };
    for (label, action, fg, bg) in [
        (send, Action::Send, colors().primary_text, colors().primary),
        (
            attach,
            Action::Command("/file "),
            colors().primary,
            colors().active,
        ),
    ] {
        let w = label.width() as u16;
        let rect = Rect::new(inner.right() - w, inner.y, w, 1);
        let button = Paragraph::new(label).fg(fg).bg(bg).bold();
        f.render_widget(
            if ui.controls.hot(rect) {
                button.underlined()
            } else {
                button
            },
            rect,
        );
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
        .fg(colors().muted)
    } else {
        shown.fg(colors().foreground)
    };
    f.render_widget(Paragraph::new(line), inner);
    if ui.menu.is_none() && ui.panel.is_none() && inner.width > 0 {
        f.set_cursor_position((inner.x + left, inner.y));
    }
}

fn suggestions(f: &mut Frame<'_>, area: Rect, ui: &mut Ui, choices: &[Choice]) {
    if choices.is_empty() {
        return;
    }
    let capacity = (area.height.saturating_sub(2) as usize)
        .min(7)
        .min(choices.len());
    let h = capacity as u16 + 2;
    let rect = Rect::new(area.x, area.bottom() - h, area.width.min(82), h);
    f.render_widget(Clear, rect);
    let title = if matches!(choices.first(), Some(Choice::Person(_))) {
        tr("People ↑↓ Tab", "用户 ↑↓ Tab")
    } else {
        tr("Commands ↑↓ Tab", "命令 ↑↓ Tab")
    };
    let block = panel(title).bg(colors().surface);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let index = ui.controls.selection.min(choices.len() - 1);
    let start = index
        .saturating_sub(capacity / 2)
        .min(choices.len() - capacity);
    for (i, _) in choices.iter().enumerate().skip(start).take(capacity) {
        let rect = Rect::new(inner.x, inner.y + (i - start) as u16, inner.width, 1);
        let active = i == index;
        let c = colors();
        let bg = if ui.controls.hot(rect) {
            c.hover
        } else if active {
            c.active
        } else {
            c.surface
        };
        let fg = if active { c.primary } else { c.foreground };
        let w = usize::from(inner.width);
        let line = match choices[i] {
            Choice::Person(index) => {
                let person = &ui.view.people[index];
                let mut line = Line::from(" ");
                line.extend(identity(
                    &person.display,
                    &format!("@{}", person.name),
                    w.saturating_sub(2),
                    fg,
                ));
                line
            }
            Choice::Command(cmd) => {
                let width = if w > 58 { 24 } else { (w / 2).clamp(9, 20) };
                let usage = truncate(&cmd.usage(), width - 2);
                let pad = width.saturating_sub(usage.width() + 1);
                Line::from(vec![
                    format!(" {usage}{}", " ".repeat(pad)).fg(fg).bold(),
                    truncate(cmd.description(), w.saturating_sub(width)).fg(if active {
                        c.foreground
                    } else {
                        c.muted
                    }),
                ])
            }
        };
        f.render_widget(Paragraph::new(line).bg(bg), rect);
        ui.controls.hit(rect, Action::Complete(i));
    }
}

fn dialog(f: &mut Frame<'_>, ui: &mut Ui) {
    let Some(p) = &mut ui.panel else {
        return;
    };
    ui.controls.begin();
    let area = f.area();
    let width = area.width.saturating_sub(4).min(96);
    if p.width != width {
        p.width = width;
        super::document::wrap(&p.text, &mut p.breaks, usize::from(width.saturating_sub(4)));
    }
    let height = (p.breaks.len() + 6)
        .clamp(8, 32)
        .min(area.height.saturating_sub(2) as usize) as u16;
    let rect = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let block = panel(&p.title).bg(colors().surface).title_bottom(
        Line::from(" PgUp/PgDn · Esc ")
            .fg(colors().muted)
            .right_aligned(),
    );
    let mut inner = block.inner(rect).inner(Margin::new(1, 1));
    f.render_widget(block, rect);
    let y = inner.bottom() - 1;
    inner.height = inner.height.saturating_sub(2);
    ui.panel_offset = ui
        .panel_offset
        .min(p.breaks.len().saturating_sub(inner.height as usize));
    let visible: Vec<_> = (ui.panel_offset..p.breaks.len())
        .take(inner.height as usize)
        .map(|i| Line::from(super::document::row(&p.text, &p.breaks, i)))
        .collect();
    f.render_widget(Paragraph::new(visible).fg(colors().foreground), inner);
    let mut button = action_row(f, &mut ui.controls, Rect::new(inner.x, y, inner.width, 1));
    if ui.confirm.is_some() {
        button(tr("Confirm", "确认"), Action::Confirm, true);
    }
    button(
        if ui.confirm.is_some() {
            tr("Cancel", "取消")
        } else {
            tr("Close", "关闭")
        },
        Action::Close,
        false,
    );
}

fn footer(f: &mut Frame<'_>, area: Rect, ui: &mut Ui) {
    let info = if let Some(error) = &ui.error {
        format!(" ! {error}").fg(colors().danger)
    } else if ui.controls.dragging.is_some()
        && let Some(rooms) = ui.controls.sidebar
    {
        format!(
            " {} · {} · Alt+0 {}",
            tr("Rooms", "房间"),
            rooms.width,
            tr("reset", "重置")
        )
        .fg(colors().primary)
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
        .fg(colors().warning)
    } else if let Some(note) = &ui.notice {
        format!(" {note}").fg(colors().primary)
    } else if let Some(m) = ui
        .selection
        .position()
        .and_then(|n| ui.view.messages.iter().find(|m| m.position == n))
    {
        let stamp = if area.width < 37 {
            m.when
                .full
                .split_once(' ')
                .map_or(m.when.full.as_str(), |(_, time)| time)
        } else {
            &m.when.full
        };
        trf!(
            " #{} · {} · Ctrl+C copy · Ctrl+R reply · F6 actions",
            " #{} · {} · Ctrl+C 复制 · Ctrl+R 回复 · F6 操作",
            m.position,
            stamp
        )
        .fg(colors().primary)
    } else if ui.scroll > 0 || ui.view.focus.skip > 0 {
        tr(
            " History · PgDn for newer messages",
            " 历史消息 · PgDn 查看较新的消息",
        )
        .fg(colors().warning)
    } else {
        let mut x = area.x;
        for (label, action) in [
            (tr(" F1 help ", " F1 帮助 "), Action::Help),
            (tr(" ↑↓ rooms ", " ↑↓ 房间 "), Action::NextRoom),
            (tr(" F2 accounts ", " F2 账号 "), Action::Accounts),
            (tr(" F3 preview ", " F3 预览 "), Action::Latest),
            (tr(" F4 images ", " F4 图片 "), Action::Images),
        ] {
            let w = label.width() as u16;
            if x + w <= area.right() {
                let rect = Rect::new(x, area.y, w, 1);
                let hot = ui.controls.hot(rect);
                f.render_widget(
                    Paragraph::new(label)
                        .fg(if hot {
                            colors().primary
                        } else {
                            colors().muted
                        })
                        .bg(if hot {
                            colors().hover
                        } else {
                            colors().surface
                        }),
                    rect,
                );
                ui.controls.hit(rect, action);
                x += w;
            }
        }
        let remaining = Rect::new(x, area.y, area.right() - x, 1);
        let label = tr(" PgUp history  Ctrl+D quit", " PgUp 历史  Ctrl+D 退出");
        f.render_widget(
            Paragraph::new(if remaining.width >= label.width() as u16 {
                label
            } else {
                ""
            })
            .fg(colors().muted)
            .bg(colors().surface),
            remaining,
        );
        return;
    };
    f.render_widget(Paragraph::new(info).bg(colors().surface), area);
}

pub fn draw(f: &mut Frame<'_>, ui: &mut Ui) {
    ui.controls.begin();
    ui.visible.clear();
    let area = f.area();
    f.render_widget(
        Block::new().bg(colors().background).fg(colors().foreground),
        area,
    );
    if area.width < 28 || area.height < 10 {
        f.render_widget(
            Paragraph::new(tr(
                "Resize to at least 28×10. Ctrl+D quits.",
                "请将终端调整至 28×10 或更大。Ctrl+D 退出。",
            ))
            .fg(colors().warning)
            .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    if let Some(reader) = &mut ui.reader {
        reader.draw(f, &mut ui.controls, &ui.graphics, &mut ui.panel_offset);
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
    let choices = ui.suggestions();
    let overlays = ui.panel.is_some() || ui.menu.is_some() || !choices.is_empty();
    timeline(f, timeline_area, ui, overlays);
    compose(f, composer, ui);
    footer(f, bottom, ui);
    suggestions(f, timeline_area, ui, &choices);
    dialog(f, ui);
    ui.draw_menu(f);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_multibyte_messages_and_preserve_blank_lines() {
        let mut m = Message::sample(1, "好你\n\nword🙂");
        m.wrap(4);
        assert_eq!(m.breaks.len(), 4);
        assert_eq!(m.row(0), "好你");
        assert_eq!(m.row(1), "");
        assert_eq!(m.row(3), "🙂");
        assert_eq!(truncate("hello🌞", 6), "hello…");
    }
}
