//! Structural margins belong to the Markdown events. Do not rewrite text
//! that happens to start with a dash, including escapes and code samples.
use super::{Palette, SYNTAXES, flow, highlight, tr};
use crate::truncate;
use ratatui::{
    style::{Style, Stylize},
    text::{Line, Span},
};
use std::time::Instant;
use tui_markdown::{
    Options, StyleSheet,
    pulldown_cmark::{
        BlockQuoteKind, CodeBlockKind, Event, Options as Extensions, Parser, Tag, TagEnd,
    },
};

#[derive(Clone)]
struct MarkdownStyle(Palette);

impl StyleSheet for MarkdownStyle {
    fn heading_marker(&self, _: u8) -> &str {
        ""
    }
    fn heading(&self, level: u8) -> Style {
        Style::new()
            .fg(if level == 1 {
                self.0.primary
            } else {
                self.0.secondary
            })
            .bold()
    }
    fn code(&self) -> Style {
        Style::new().fg(self.0.warning).bg(self.0.surface)
    }
    fn link(&self) -> Style {
        Style::new().fg(self.0.primary).underlined()
    }
    fn table_header(&self) -> Style {
        Style::new().fg(self.0.foreground).bold()
    }
    fn table_border(&self) -> Style {
        Style::new().fg(self.0.muted)
    }
}

struct Margin {
    first: Option<Span<'static>>,
    rest: Span<'static>,
}

impl Margin {
    fn item(marker: Span<'static>) -> Self {
        Self {
            rest: Span::raw(" ".repeat(marker.width())),
            first: Some(marker),
        }
    }
}

/// Reserve two cells per grapheme plus padding and the vertical rule.
/// When the minimum exceeds the pane, keep complete groups of columns
/// with their headers instead of wrapping the right-hand border.
fn table_panels(events: Vec<Event<'_>>, width: usize) -> Option<Vec<Vec<Event<'_>>>> {
    let Event::Start(Tag::Table(columns)) = events.first()? else {
        return None;
    };
    let capacity = width.saturating_sub(1) / 5;
    if capacity == 0 || columns.is_empty() {
        return None;
    }
    if columns.len() <= capacity {
        return Some(vec![events]);
    }
    let mut result: Vec<_> = columns
        .chunks(capacity)
        .map(|part| vec![Event::Start(Tag::Table(part.to_vec()))])
        .collect();
    let mut column = 0;
    for event in events.into_iter().skip(1) {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow)
            | Event::End(TagEnd::TableHead | TagEnd::TableRow | TagEnd::Table) => {
                column = 0;
                for chunk in &mut result {
                    chunk.push(event.clone());
                }
            }
            other => {
                let end = matches!(other, Event::End(TagEnd::TableCell));
                result.get_mut(column / capacity)?.push(other);
                column += usize::from(end);
            }
        }
    }
    Some(result)
}

/// tui-markdown provides aligned, wrapped cells. Only touch the generated
/// border spans of an isolated table. Box characters in a cell stay literal.
fn frame_table(lines: &mut [Line<'static>], palette: &Palette) {
    let edge = Style::new().fg(palette.table_frame).bold();
    let mut header = true;
    for line in lines {
        match line.spans.as_mut_slice() {
            [rule] => {
                let body = rule.content.starts_with('├') && !header;
                if rule.content.starts_with('├') {
                    header = false;
                }
                if body {
                    let middle = rule.content.trim_matches(['├', '┤']).to_owned();
                    *line = Line::from(vec![
                        Span::styled("┠", edge),
                        middle.fg(palette.muted),
                        Span::styled("┨", edge),
                    ]);
                } else {
                    rule.content = rule
                        .content
                        .chars()
                        .map(|c| match c {
                            '┌' => '┏',
                            '┬' => '┯',
                            '┐' => '┓',
                            '├' => '┣',
                            '┼' => '┿',
                            '┤' => '┫',
                            '└' => '┗',
                            '┴' => '┷',
                            '┘' => '┛',
                            '─' => '━',
                            other => other,
                        })
                        .collect::<String>()
                        .into();
                    rule.style = edge;
                }
            }
            [left, .., right] => {
                *left = Span::styled("┃", edge);
                *right = Span::styled("┃", edge);
            }
            [] => {}
        }
    }
}

struct Layout<'p> {
    palette: &'p Palette,
    width: usize,
    margins: Vec<Margin>,
    lines: Vec<Line<'static>>,
}

impl Layout<'_> {
    fn inner(&self) -> Option<usize> {
        let indent: usize = self.margins.iter().map(|m| m.rest.width()).sum();
        self.width.checked_sub(indent).filter(|n| *n >= 2)
    }

    fn separate(&mut self) {
        if self.margins.is_empty() && self.lines.last().is_some_and(|l| l.width() > 0) {
            self.lines.push(Line::default());
        }
    }

    fn block(&mut self, lines: Vec<Line<'static>>) -> Option<()> {
        self.separate();
        for mut line in flow(lines, self.inner()?) {
            let prefix = self
                .margins
                .iter_mut()
                .map(|m| m.first.take().unwrap_or_else(|| m.rest.clone()));
            line.spans.splice(..0, prefix);
            self.lines.push(line);
        }
        Some(())
    }

    fn flush(&mut self, events: &mut Vec<Event<'_>>) -> Option<()> {
        if events.is_empty() {
            return Some(());
        }
        let width = self.inner()?.min(240);
        let options = Options::new(MarkdownStyle(*self.palette))
            .table_row_dividers(true)
            .table_width(width as u16);
        let table = matches!(events.first(), Some(Event::Start(Tag::Table(_))));
        let chunks = if table {
            table_panels(std::mem::take(events), width)?
        } else {
            vec![std::mem::take(events)]
        };
        for chunk in chunks {
            let text = options.render_events(chunk);
            let mut lines: Vec<_> = text
                .lines
                .into_iter()
                .map(|line| {
                    let style = text.style.patch(line.style);
                    let spans = line.spans.into_iter().map(|s| {
                        // Entities can introduce controls after the initial cleanup.
                        let content = crate::clean(&s.content).replace('\n', " ");
                        Span::styled(content, style.patch(s.style))
                    });
                    Line::from(spans.collect::<Vec<_>>())
                })
                .collect();
            if table {
                frame_table(&mut lines, self.palette);
            }
            self.block(lines)?;
        }
        Some(())
    }

    fn quote(&mut self, kind: Option<BlockQuoteKind>) -> Option<()> {
        use BlockQuoteKind::*;
        let c = self.palette;
        let (label, color) = match kind {
            Some(Note) => (tr("Note", "备注"), c.primary),
            Some(Tip) => (tr("Tip", "提示"), c.success),
            Some(Important) => (tr("Important", "重要"), c.secondary),
            Some(Warning) => (tr("Warning", "警告"), c.warning),
            Some(Caution) => (tr("Caution", "注意"), c.danger),
            None => ("", c.muted),
        };
        self.separate();
        self.margins.push(Margin {
            first: None,
            rest: "┃ ".fg(color).bold(),
        });
        if !label.is_empty() {
            self.block(vec![Line::from(label.fg(color).bold())])?;
        }
        Some(())
    }
}

pub(super) fn layout(
    source: &str,
    width: u16,
    deadline: Instant,
    palette: &Palette,
) -> Option<Vec<Line<'static>>> {
    let extensions = Extensions::ENABLE_TABLES
        | Extensions::ENABLE_STRIKETHROUGH
        | Extensions::ENABLE_TASKLISTS
        | Extensions::ENABLE_GFM;
    let mut parser = Parser::new_ext(source, extensions);
    let mut output = Layout {
        palette,
        width: usize::from(width),
        lines: vec![],
        margins: vec![],
    };
    let mut events = Vec::new();
    let mut lists = Vec::new();
    let mut depth = 0usize;
    let mut count = 0;
    while let Some(event) = parser.next() {
        count += 1;
        if count > 32_768 || depth > 32 {
            return None;
        }
        match &event {
            Event::Start(Tag::Table(columns)) if columns.len() > 32 => return None,
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        match event {
            Event::Start(Tag::Table(_)) => {
                output.flush(&mut events)?;
                events.push(event);
            }
            Event::End(TagEnd::Table) => {
                events.push(event);
                output.flush(&mut events)?;
            }
            Event::Start(Tag::List(start)) => {
                output.flush(&mut events)?;
                output.separate();
                if output.margins.last().is_some_and(|m| m.first.is_some()) {
                    output.block(vec![Line::default()])?;
                }
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop()?;
            }
            Event::Start(Tag::Item) => {
                let marker = match lists.last_mut()? {
                    Some(n) => {
                        let label = format!("{n}. ");
                        *n = n.saturating_add(1);
                        label.fg(palette.muted)
                    }
                    None => "• ".fg(palette.muted),
                };
                output.margins.push(Margin::item(marker));
            }
            Event::TaskListMarker(checked) => {
                let checkbox = if checked {
                    "☑ ".fg(palette.success)
                } else {
                    "☐ ".fg(palette.muted)
                };
                *output.margins.last_mut()? = Margin::item(checkbox);
            }
            Event::Start(Tag::BlockQuote(kind)) => {
                output.flush(&mut events)?;
                output.quote(kind)?;
            }
            Event::End(TagEnd::Item | TagEnd::BlockQuote(_)) => {
                output.flush(&mut events)?;
                if output.margins.last()?.first.is_some() {
                    output.block(vec![Line::default()])?;
                }
                output.margins.pop()?;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                output.flush(&mut events)?;
                let lang = match &kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or(""),
                    CodeBlockKind::Indented => "",
                };
                let mut code = String::new();
                for event in parser.by_ref() {
                    match event {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(part) => code.push_str(&part),
                        _ => {}
                    }
                }
                depth -= 1;
                let syntax = SYNTAXES.find_syntax_by_token(lang);
                let mut lines = Vec::new();
                if !lang.is_empty() {
                    lines.push(Line::from(vec![
                        "╭ ".fg(palette.muted),
                        truncate(&crate::clean(lang), 32).fg(palette.muted).bold(),
                    ]));
                }
                lines.extend(highlight(&code, syntax, false, deadline, palette));
                output.block(lines)?;
            }
            Event::Rule => {
                output.flush(&mut events)?;
                output.block(vec![Line::from(
                    "─".repeat(output.inner()?.min(80)).fg(palette.border),
                )])?;
            }
            other => events.push(other),
        }
    }
    output.flush(&mut events)?;
    Some(output.lines)
}
