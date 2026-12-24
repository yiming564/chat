//! Local-only, bounded document rendering for authenticated attachments.
use super::render::{ACCENT, AMBER, MUTED, SURFACE, TEXT, VIOLET};
use crate::i18n::{tr, trf};
use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use std::{
    fmt::Write,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use syntect::{
    easy::HighlightLines,
    highlighting::FontStyle,
    parsing::{SyntaxReference, SyntaxSet},
};
use tui_markdown::{
    Options, StyleSheet,
    pulldown_cmark::{CodeBlockKind, Event, Options as Extensions, Parser, Tag, TagEnd},
};
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const MAX_TEXT: usize = 256 * 1024;
const MAX_LINES: usize = 4096;
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEMES: LazyLock<EmbeddedLazyThemeSet> = LazyLock::new(two_face::theme::extra);

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Code(&'static SyntaxReference),
    Markdown,
    Binary,
}

pub struct Document {
    source: String,
    kind: Kind,
    pub label: String,
    pub clipped: bool,
}

fn text_prefix(bytes: &[u8]) -> Option<(String, &'static str)> {
    let prefix = &bytes[..bytes.len().min(MAX_TEXT)];
    if prefix.starts_with(b"\xff\xfe") || prefix.starts_with(b"\xfe\xff") {
        let little = prefix[0] == 0xff;
        let mut codes = prefix[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                if little {
                    u16::from_le_bytes(*pair)
                } else {
                    u16::from_be_bytes(*pair)
                }
            })
            .collect::<Vec<_>>();
        if prefix.len() < bytes.len() && codes.last().is_some_and(|c| (0xd800..=0xdbff).contains(c))
        {
            codes.pop();
        }
        return Some((
            String::from_utf16(&codes).ok()?,
            if little { "UTF-16LE" } else { "UTF-16BE" },
        ));
    }
    let prefix = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(prefix);
    let text = match std::str::from_utf8(prefix) {
        Ok(text) => text,
        Err(e) if e.error_len().is_none() && bytes.len() > MAX_TEXT => {
            std::str::from_utf8(&prefix[..e.valid_up_to()]).ok()?
        }
        _ => return None,
    };
    Some((text.to_owned(), "UTF-8"))
}

fn binary(bytes: &[u8]) -> Document {
    let name = if bytes.starts_with(b"%PDF-") {
        "PDF"
    } else if bytes.starts_with(b"PK\x03\x04") {
        "ZIP"
    } else if bytes.starts_with(b"\x1f\x8b") {
        "gzip"
    } else if bytes.starts_with(b"\x7fELF") {
        "ELF"
    } else {
        tr("Binary", "二进制")
    };
    let length = bytes.len().min(512);
    let mut source = String::new();
    for (i, row) in bytes[..length].chunks(8).enumerate() {
        let _ = write!(source, "{:04x}  ", i * 8);
        for b in row {
            let _ = write!(source, "{b:02x} ");
        }
        source.push_str(&"   ".repeat(8 - row.len()));
        source.push('│');
        source.extend(row.iter().map(|b| {
            if b.is_ascii_graphic() || *b == b' ' {
                char::from(*b)
            } else {
                '·'
            }
        }));
        source.push_str("│\n");
    }
    Document {
        source,
        kind: Kind::Binary,
        label: trf!(
            "{name} · hex dump ({length} bytes)",
            "{name} · 十六进制（{length} 字节）"
        ),
        clipped: bytes.len() > length,
    }
}

impl Document {
    pub fn message(source: String) -> Self {
        Self {
            source,
            label: String::new(),
            kind: Kind::Text,
            clipped: false,
        }
    }

    pub fn file(name: &str, bytes: &[u8]) -> Self {
        if bytes.starts_with(b"%PDF-") || bytes.starts_with(b"PK\x03\x04") {
            return binary(bytes);
        }
        let Some((mut source, encoding)) = text_prefix(bytes) else {
            return binary(bytes);
        };
        if source.contains('\0') {
            return binary(bytes);
        }
        source = source.replace("\r\n", "\n").replace('\r', "\n");
        let mut clipped = bytes.len() > MAX_TEXT;
        if let Some((end, _)) = source.match_indices('\n').nth(MAX_LINES - 1) {
            clipped |= end + 1 < source.len();
            source.truncate(end);
        }
        let source = crate::clean(&source.replace('\t', "    "));
        let ext = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
        let (kind, language) = if matches!(
            ext.as_str(),
            "md" | "markdown" | "mdown" | "mdx" | "mkd" | "readme"
        ) {
            (Kind::Markdown, "Markdown")
        } else if let Some(syntax) = SYNTAXES
            .find_syntax_by_extension(name)
            .or_else(|| SYNTAXES.find_syntax_by_extension(&ext))
            .or_else(|| {
                let first = source.lines().next().filter(|line| line.len() <= 512)?;
                SYNTAXES.find_syntax_by_first_line(first)
            })
            .filter(|s| s.name != "Plain Text")
        {
            (Kind::Code(syntax), syntax.name.as_str())
        } else {
            (Kind::Text, tr("Plain text", "纯文本"))
        };
        Self {
            source,
            kind,
            label: format!("{language} · {encoding}"),
            clipped,
        }
    }

    pub fn can_toggle(&self) -> bool {
        matches!(self.kind, Kind::Code(_) | Kind::Markdown)
    }
}

#[derive(Clone)]
struct MarkdownStyle;

impl StyleSheet for MarkdownStyle {
    fn heading_marker(&self, _: u8) -> &str {
        ""
    }
    fn heading(&self, level: u8) -> Style {
        Style::new()
            .fg(if level == 1 { ACCENT } else { VIOLET })
            .bold()
    }
    fn code(&self) -> Style {
        Style::new().fg(AMBER).bg(SURFACE)
    }
    fn link(&self) -> Style {
        Style::new().fg(ACCENT).underlined()
    }
    fn blockquote(&self) -> Style {
        Style::new().fg(MUTED).italic()
    }
    fn table_header(&self) -> Style {
        Style::new().fg(TEXT).bold()
    }
    fn table_cell(&self) -> Style {
        Style::new().fg(TEXT)
    }
    fn table_border(&self) -> Style {
        Style::new().fg(MUTED)
    }
    fn list_marker(&self) -> Style {
        Style::new().fg(ACCENT)
    }
    fn code_block_fence(&self) -> &str {
        ""
    }
}

fn highlight(
    source: &str,
    syntax: Option<&SyntaxReference>,
    numbered: bool,
    deadline: Instant,
) -> Vec<Line<'static>> {
    let mut painter =
        syntax.map(|s| HighlightLines::new(s, THEMES.get(EmbeddedThemeName::TwoDark)));
    let digits = source.lines().count().to_string().len();
    let mut lines = Vec::new();
    for (i, raw) in source.split_inclusive('\n').enumerate() {
        let mut line = Line::default();
        if numbered {
            line.push_span(format!("{:>digits$} │ ", i + 1).fg(MUTED));
        } else {
            line.push_span("│ ".fg(ACCENT));
        }
        // Cap work on minified or adversarial input. The original source
        // stays readable even when the grammar cannot be applied.
        if raw.len() > 2048 || Instant::now() > deadline {
            painter = None;
        }
        if let Some(parts) = painter
            .as_mut()
            .and_then(|p| p.highlight_line(raw, &SYNTAXES).ok())
        {
            for (style, part) in parts {
                let part = part.trim_end_matches('\n');
                if part.is_empty() {
                    continue;
                }
                let c = style.foreground;
                let mut s = Style::new().fg(Color::Rgb(c.r, c.g, c.b));
                if style.font_style.contains(FontStyle::BOLD) {
                    s = s.bold();
                }
                if style.font_style.contains(FontStyle::ITALIC) {
                    s = s.italic();
                }
                if style.font_style.contains(FontStyle::UNDERLINE) {
                    s = s.underlined();
                }
                line.push_span(Span::styled(part.to_owned(), s));
            }
        } else {
            line.push_span(raw.trim_end_matches('\n').to_owned().fg(TEXT));
        }
        lines.push(line);
    }
    lines
}

// Pass complete Markdown blocks to the layout engine. Handle top-level code
// fences ourselves so files and snippets share the same syntax database.
fn markdown(source: &str, width: u16, deadline: Instant) -> Option<Vec<Line<'static>>> {
    let options = Options::new(MarkdownStyle).table_width(width.min(240));
    let extensions = Extensions::ENABLE_TABLES
        | Extensions::ENABLE_STRIKETHROUGH
        | Extensions::ENABLE_TASKLISTS
        | Extensions::ENABLE_GFM;
    let mut events = Vec::new();
    let mut lines = Vec::new();
    let mut depth = 0usize;
    let mut count = 0;
    let mut parser = Parser::new_ext(source, extensions);
    let flush = |events: &mut Vec<Event<'_>>, out: &mut Vec<Line<'static>>| {
        if events.is_empty() {
            return;
        }
        let text = options.render_events(events.drain(..));
        for line in text.lines {
            let style = text.style.patch(line.style);
            let spans = line
                .spans
                .into_iter()
                .map(|s| {
                    // Entity expansion can reintroduce controls into clean input.
                    let plain = crate::clean(&s.content).replace('\n', " ");
                    Span::styled(plain, style.patch(s.style))
                })
                .collect::<Vec<_>>();
            out.push(Line::from(spans));
        }
    };
    while let Some(event) = parser.next() {
        count += 1;
        if count > 32_768 || depth > 32 {
            return None;
        }
        match event {
            Event::Start(Tag::CodeBlock(kind)) if depth == 0 => {
                flush(&mut events, &mut lines);
                let tag = match &kind {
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
                if !lines.is_empty() {
                    lines.push(Line::default());
                }
                let syntax = SYNTAXES.find_syntax_by_token(tag);
                if !tag.is_empty() {
                    lines.push(Line::from(vec![
                        "╭ ".fg(ACCENT),
                        super::render::truncate(&crate::clean(tag), 32)
                            .fg(MUTED)
                            .bold(),
                    ]));
                }
                lines.extend(highlight(&code, syntax, false, deadline));
                lines.push(Line::default());
                continue;
            }
            Event::Start(Tag::Table(ref columns)) if columns.len() > 32 => return None,
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        events.push(event);
    }
    flush(&mut events, &mut lines);
    Some(lines)
}

pub fn wrap(text: &str, breaks: &mut Vec<u32>, width: usize) {
    breaks.clear();
    breaks.push(0);
    let mut used = 0;
    for (i, g) in text.grapheme_indices(true) {
        if g == "\n" {
            breaks.push((i + 1) as u32);
            used = 0;
            continue;
        }
        let cells = g.width();
        if used > 0 && used + cells > width {
            breaks.push(i as u32);
            used = 0;
        }
        used += cells;
    }
}

pub fn row<'a>(text: &'a str, breaks: &[u32], index: usize) -> &'a str {
    let start = breaks[index] as usize;
    let end = breaks.get(index + 1).map_or(text.len(), |i| *i as usize);
    text[start..end].trim_end_matches('\n')
}

fn flow(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    let mut result = Vec::new();
    for line in lines {
        if line.width() <= width {
            result.push(line);
            continue;
        }
        // Keep a code gutter on wrapped rows. In prose, prefer breaking
        // before a word and only split long tokens at grapheme boundaries.
        let indent = line
            .spans
            .first()
            .filter(|s| s.content.ends_with("│ ") && s.width() < width)
            .map_or(0, Span::width);
        let mut row = Line::default();
        let mut used = 0;
        for span in line.spans {
            let mut start = 0;
            let mut words = span.content.split_word_bound_indices().peekable();
            for (i, g) in span.content.grapheme_indices(true) {
                let cells = g.width();
                let mut needed = cells;
                if let Some((_, word)) = words.next_if(|&(start, _)| start == i) {
                    let length = word.width();
                    if length <= width.saturating_sub(indent) {
                        needed = length;
                    }
                }
                if used > indent && used + needed > width {
                    if start < i {
                        row.push_span(Span::styled(span.content[start..i].to_owned(), span.style));
                    }
                    result.push(std::mem::take(&mut row));
                    if indent > 0 {
                        row.push_span(format!("{:>indent$}", "│ ").fg(MUTED));
                    }
                    start = i;
                    used = indent;
                }
                used += cells;
            }
            if start == 0 {
                row.push_span(span);
            } else {
                row.push_span(Span::styled(span.content[start..].to_owned(), span.style));
            }
        }
        result.push(row);
    }
    result
}

pub enum Page {
    Plain(Arc<Document>, Vec<u32>),
    Styled(Vec<Line<'static>>),
}

impl Page {
    pub fn layout(doc: Arc<Document>, width: u16, source: bool) -> Self {
        let deadline = Instant::now() + Duration::from_millis(1500);
        if !source {
            let styled = match doc.kind {
                Kind::Code(syntax) => Some(highlight(&doc.source, Some(syntax), true, deadline)),
                Kind::Markdown => markdown(&doc.source, width, deadline),
                _ => None,
            };
            if let Some(lines) = styled.filter(|lines| !lines.is_empty()) {
                return Self::Styled(flow(lines, width as usize));
            }
        }
        let mut breaks = Vec::new();
        wrap(&doc.source, &mut breaks, width as usize);
        Self::Plain(doc, breaks)
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Plain(_, offsets) => offsets.len(),
            Self::Styled(lines) => lines.len(),
        }
    }

    pub fn visible(&self, skip: usize, count: usize) -> Vec<Line<'_>> {
        let end = self.len().min(skip.saturating_add(count));
        match self {
            Self::Plain(doc, offsets) => (skip..end)
                .map(|i| Line::from(row(&doc.source, offsets, i)))
                .collect(),
            Self::Styled(lines) => lines[skip..end].to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;

    #[test]
    fn syntax_and_markdown_preserve_code_and_strip_control_sequences() {
        let source = "# On call\n\n**ready** · `chat`\n\n- [x] queued\n\n> retry\n\n\
        | name | status |\n|---|---|\n| A | ok |\n\n\
        ```rust\nfn greet() { println!(\"hi\"); }\n```\n\nunsafe &#27;]52; &#x202e; \x1b[2J\n";
        let doc = Arc::new(Document::file("Night.MD", source.as_bytes()));
        assert!(doc.can_toggle() && !doc.clipped);
        let page = Page::layout(doc.clone(), 70, false);
        let lines = page.visible(0, 100);
        let plain = lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(plain.contains("On call") && !plain.contains("# On call"));
        assert!(plain.contains("ready") && !plain.contains("**"));
        assert!(plain.contains("queued") && plain.contains("status") && plain.contains("ok"));
        assert!(plain.contains("fn greet()") && !plain.contains("```"));
        assert!(
            lines
                .iter()
                .flat_map(|l| &l.spans)
                .any(|span| span.content.contains("On call")
                    && span.style.add_modifier.contains(Modifier::BOLD)
                    && span.style.fg == Some(ACCENT))
        );
        assert!(
            lines
                .iter()
                .flat_map(|l| &l.spans)
                .all(|s| !s.content.chars().any(chat_protocol::unsafe_char))
        );
        let code = lines
            .iter()
            .find(|line| line.to_string().contains("fn greet()"))
            .unwrap();
        assert!(code.spans.len() > 4);
        let raw = Page::layout(doc, 70, true);
        assert_eq!(raw.visible(0, 1)[0].to_string(), "# On call");

        let code = Arc::new(Document::file(
            "example.rs",
            "fn main() {\n\tlet name = \"早安\";\n}".as_bytes(),
        ));
        assert!(code.label.contains("Rust"));
        let page = Page::layout(code, 19, false);
        let lines = page.visible(0, 20);
        assert!(lines.iter().all(|l| l.width() <= 19));
        assert!(lines[0].spans.len() > 3);
        assert!(lines[0].to_string().starts_with("1 │ fn"));
    }

    #[test]
    fn styled_wrap_keeps_words_and_code_gutters_together() {
        let lines = flow(vec![Line::from("left side window")], 11);
        assert_eq!(lines[0].to_string().trim_end(), "left side");
        assert_eq!(lines[1].to_string(), "window");
        let lines = flow(
            vec![Line::from(vec![
                "3 │ ".fg(MUTED),
                "abcde你好世界".fg(ACCENT),
            ])],
            11,
        );
        assert!(lines.iter().all(|l| l.width() <= 11));
        assert!(lines[1].to_string().starts_with("  │ "));
        assert_eq!(lines[1].spans.last().unwrap().style.fg, Some(ACCENT));
    }

    #[test]
    fn bounded_plain_text_utf16_binary_and_deeply_nested_input() {
        let binary = Document::file("fake.md", b"PK\x03\x04secret");
        assert!(binary.label.contains("ZIP") && binary.source.contains("50 4b 03 04"));
        assert!(!binary.can_toggle());
        let utf16 = Document::file("short.txt", b"\xff\xfe\x4f\x59\r\0\n\0a\0");
        assert_eq!(utf16.source, "奏\na");
        assert_eq!(Document::file("empty", b"").source, "");
        let long = "好".repeat(MAX_TEXT / 3 + 3);
        let clipped = Document::file("hello.txt", long.as_bytes());
        assert!(
            clipped.clipped && clipped.source.len() <= MAX_TEXT && !clipped.source.contains('�')
        );
        let lines = Document::file("many.md", "abc\n".repeat(MAX_LINES + 10).as_bytes());
        assert!(lines.clipped && lines.source.lines().count() == MAX_LINES);
        let deep = Document::file("deep.md", "> ".repeat(128).as_bytes());
        assert!(matches!(
            Page::layout(Arc::new(deep), 18, false),
            Page::Plain(..)
        ));
        assert!(
            Page::layout(Arc::new(Document::message("a\n".repeat(5000))), 26, false).len() > 5000
        );
    }
}
