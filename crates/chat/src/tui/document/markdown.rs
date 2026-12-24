//! Structural margins belong to the Markdown events. Do not rewrite text
//! that happens to start with a dash, including escapes and code samples.
use super::{SYNTAXES, colors, flow, highlight, tr};
use crate::tui::render::truncate;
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
struct MarkdownStyle;

impl StyleSheet for MarkdownStyle {
    fn heading_marker(&self, _: u8) -> &str {
        ""
    }
    fn heading(&self, level: u8) -> Style {
        Style::new()
            .fg(if level == 1 {
                colors().primary
            } else {
                colors().secondary
            })
            .bold()
    }
    fn code(&self) -> Style {
        Style::new().fg(colors().warning).bg(colors().surface)
    }
    fn link(&self) -> Style {
        Style::new().fg(colors().primary).underlined()
    }
    fn table_header(&self) -> Style {
        Style::new().bold()
    }
    fn table_border(&self) -> Style {
        Style::new().fg(colors().muted)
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

struct Layout {
    width: usize,
    margins: Vec<Margin>,
    lines: Vec<Line<'static>>,
}

impl Layout {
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
        // Keep headings, emphasis, links and tables in the same renderer.
        // Give tables the actual column budget inside lists and quotations.
        let text = Options::new(MarkdownStyle)
            .table_width(self.inner()?.min(240) as u16)
            .render_events(events.drain(..));
        let lines = text.lines.into_iter().map(|line| {
            let style = text.style.patch(line.style);
            let spans = line.spans.into_iter().map(|s| {
                // Entities can introduce controls after the initial cleanup.
                let content = crate::clean(&s.content).replace('\n', " ");
                Span::styled(content, style.patch(s.style))
            });
            Line::from(spans.collect::<Vec<_>>())
        });
        self.block(lines.collect())
    }

    fn quote(&mut self, kind: Option<BlockQuoteKind>) -> Option<()> {
        use BlockQuoteKind::*;
        let c = colors();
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
            rest: "│ ".fg(color),
        });
        if !label.is_empty() {
            self.block(vec![Line::from(label.fg(color).bold())])?;
        }
        Some(())
    }
}

pub(super) fn layout(source: &str, width: u16, deadline: Instant) -> Option<Vec<Line<'static>>> {
    let extensions = Extensions::ENABLE_TABLES
        | Extensions::ENABLE_STRIKETHROUGH
        | Extensions::ENABLE_TASKLISTS
        | Extensions::ENABLE_GFM;
    let mut parser = Parser::new_ext(source, extensions);
    let mut output = Layout {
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
                        label.fg(colors().primary)
                    }
                    None => "• ".fg(colors().primary),
                };
                output.margins.push(Margin::item(marker));
            }
            Event::TaskListMarker(checked) => {
                let checkbox = if checked {
                    "☑ ".fg(colors().success)
                } else {
                    "☐ ".fg(colors().muted)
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
                        "╭ ".fg(colors().primary),
                        truncate(&crate::clean(lang), 32).fg(colors().muted).bold(),
                    ]));
                }
                lines.extend(highlight(&code, syntax, false, deadline));
                output.block(lines)?;
            }
            Event::Rule => {
                output.flush(&mut events)?;
                output.block(vec![Line::from(
                    "─".repeat(output.inner()?.min(80)).fg(colors().border),
                )])?;
            }
            other => events.push(other),
        }
    }
    output.flush(&mut events)?;
    Some(output.lines)
}
