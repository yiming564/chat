//! Local-only, bounded document rendering for authenticated attachments.
use crate::{palette::Palette, tr, zh};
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
mod markdown;
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Decode this many input bytes at most. Read one extra byte to report clipping.
pub const MAX_TEXT: usize = 256 * 1024;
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
        label: if zh() {
            format!("{name} · 十六进制（{length} 字节）")
        } else {
            format!("{name} · hex dump ({length} bytes)")
        },
        clipped: bytes.len() > length,
    }
}

impl Document {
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

fn highlight(
    source: &str,
    syntax: Option<&SyntaxReference>,
    numbered: bool,
    deadline: Instant,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let theme = match palette.background {
        Color::Rgb(r, g, b) if 299 * r as u32 + 587 * g as u32 + 114 * b as u32 > 128_000 => {
            EmbeddedThemeName::InspiredGithub
        }
        _ => EmbeddedThemeName::TwoDark,
    };
    let mut painter = syntax.map(|s| HighlightLines::new(s, THEMES.get(theme)));
    let digits = source.lines().count().to_string().len();
    let mut lines = Vec::new();
    for (i, raw) in source.split_inclusive('\n').enumerate() {
        let mut line = Line::default();
        if numbered {
            line.push_span(format!("{:>digits$} │ ", i + 1).fg(palette.muted));
        } else {
            line.push_span("│ ".fg(palette.muted));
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
            line.push_span(raw.trim_end_matches('\n').to_owned().fg(palette.foreground));
        }
        lines.push(line);
    }
    lines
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
        let gutter = line
            .spans
            .first()
            .filter(|s| s.content.ends_with("│ ") && s.width() < width);
        let indent = gutter.map_or(0, Span::width);
        let gutter_style = gutter.map(|s| s.style);
        let mut row = Line::default();
        let mut used = 0;
        let mut trim_space = false;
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
                    if let Some(style) = gutter_style {
                        row.push_span(Span::styled(format!("{:>indent$}", "│ "), style));
                    }
                    start = i;
                    used = indent;
                    trim_space = indent == 0;
                }
                if trim_space && g == " " {
                    start = i + 1;
                    continue;
                }
                trim_space = false;
                used += cells;
            }
            if start == 0 {
                row.push_span(span);
            } else if start < span.content.len() {
                row.push_span(Span::styled(span.content[start..].to_owned(), span.style));
            }
        }
        if !row.spans.is_empty() {
            result.push(row);
        }
    }
    result
}

pub enum Page {
    Plain(Arc<Document>, Vec<u32>),
    Styled(Vec<Line<'static>>),
}

impl Page {
    pub fn layout(doc: Arc<Document>, width: u16, source: bool, palette: &Palette) -> Self {
        let deadline = Instant::now() + Duration::from_millis(1500);
        if !source {
            let styled = match doc.kind {
                Kind::Code(syntax) => Some(flow(
                    highlight(&doc.source, Some(syntax), true, deadline, palette),
                    width as usize,
                )),
                Kind::Markdown => markdown::layout(&doc.source, width, deadline, palette),
                _ => None,
            };
            if let Some(lines) = styled.filter(|lines| !lines.is_empty()) {
                return Self::Styled(lines);
            }
        }
        let mut breaks = Vec::new();
        wrap(&doc.source, &mut breaks, width as usize);
        Self::Plain(doc, breaks)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Plain(_, offsets) => offsets.len(),
            Self::Styled(lines) => lines.len(),
        }
    }

    /// Only style a link on the visible copy. The viewer never opens URLs.
    pub fn hover(line: &mut Line<'_>, column: usize, palette: &Palette) {
        let mut end = 0;
        for span in &mut line.spans {
            end += span.width();
            if end > column {
                if span
                    .style
                    .add_modifier
                    .contains(ratatui::style::Modifier::UNDERLINED)
                {
                    span.style = span
                        .style
                        .fg(palette.primary_text)
                        .bg(palette.primary)
                        .bold();
                }
                break;
            }
        }
    }

    pub fn visible(&self, skip: usize, count: usize) -> Vec<Line<'_>> {
        let skip = skip.min(self.len());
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
        let page = Page::layout(doc.clone(), 70, false, &Palette::default());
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
                    && span.style.fg == Some(Palette::default().primary))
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
        let raw = Page::layout(doc, 70, true, &Palette::default());
        assert_eq!(raw.visible(0, 1)[0].to_string(), "# On call");

        let code = Arc::new(Document::file(
            "example.rs",
            "fn main() {\n\tlet name = \"早安\";\n}".as_bytes(),
        ));
        assert!(code.label.contains("Rust"));
        let page = Page::layout(code, 19, false, &Palette::default());
        let lines = page.visible(0, 20);
        assert!(lines.iter().all(|l| l.width() <= 19));
        assert!(lines[0].spans.len() > 3);
        assert!(lines[0].to_string().starts_with("1 │ fn"));
    }

    #[test]
    fn lists_keep_structural_margins_across_wraps_and_leave_literals_intact() {
        let source = "- west platform at dusk\n  * north\n  + [x] done\n  - [ ] later\n\n\
                      8. first\n9. second\n\n> quote wraps here\n\n\
                      \u{60}- inline\u{60}\n\n\\- literal\n\n~~~text\n- sample\n~~~\n\n\
                      车 [Map](https://example.test)";
        let doc = Arc::new(Document::file("route.md", source.as_bytes()));
        let page = Page::layout(doc, 15, false, &Palette::default());
        let mut lines = page.visible(0, 64);
        let plain = lines
            .iter()
            .map(|l| l.to_string().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        for part in [
            "• west platform\n  at dusk",
            "  • north",
            "  ☑ done",
            "  ☐ later",
            "8. first\n9. second",
            "┃ quote wraps\n┃ here",
            "- inline",
            "- literal",
            "│ - sample",
        ] {
            assert!(plain.contains(part), "missing {part:?} in {plain:?}");
        }
        assert!(lines.iter().all(|l| l.width() <= 15));
        let link = lines
            .iter_mut()
            .find(|l| l.to_string().contains("Map"))
            .unwrap();
        Page::hover(link, 3, &Palette::default());
        assert!(
            link.spans
                .iter()
                .any(|s| s.content == "Map" && s.style.bg == Some(Palette::default().primary))
        );
        assert!(
            !page
                .visible(0, 64)
                .iter()
                .flat_map(|l| &l.spans)
                .any(|s| s.style.bg == Some(Palette::default().primary))
        );
    }

    #[test]
    fn quotes_and_alerts_keep_their_own_heavy_bar_on_wrapped_rows() {
        let palette = Palette::default();
        for (tag, color) in [
            ("", palette.muted),
            ("[!NOTE]", palette.primary),
            ("[!TIP]", palette.success),
            ("[!IMPORTANT]", palette.secondary),
            ("[!WARNING]", palette.warning),
            ("[!CAUTION]", palette.danger),
        ] {
            let source = format!("> {tag}\n> Please check the platform number.");
            let doc = Arc::new(Document::file("example.md", source.as_bytes()));
            let page = Page::layout(doc, 17, false, &palette);
            let rows = page.visible(0, usize::MAX);
            assert!(rows.len() >= 3);
            for line in rows {
                let bar = &line.spans[0];
                assert_eq!(bar.content, "┃ ");
                assert!(bar.style.add_modifier.contains(Modifier::BOLD));
                assert_eq!(bar.style.fg, Some(color), "{tag}");
                assert!(!line.to_string().contains("[!"));
            }
        }
    }

    #[test]
    fn markdown_tables_keep_heavy_edges_and_a_header_in_each_narrow_panel() {
        let doc = Arc::new(Document::file(
            "times.md",
            "|站|At|\n|---|---:|\n|北|6|\n|南|12|".as_bytes(),
        ));
        let palette = Palette {
            border: Color::Rgb(69, 71, 74),
            ..Palette::default()
        };
        let page = Page::layout(doc.clone(), 18, false, &palette);
        let rows = page.visible(0, 12);
        let text = rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            text,
            "┏━━━━┯━━━━┓\n┃ 站 │ At ┃\n┣━━━━┿━━━━┫\n┃ 北 │  6 ┃\n┠────┼────┨\n┃ 南 │ 12 ┃\n┗━━━━┷━━━━┛"
        );
        for row in &rows {
            for edge in [row.spans.first().unwrap(), row.spans.last().unwrap()] {
                assert!(edge.style.add_modifier.contains(Modifier::BOLD));
                assert_eq!(edge.style.fg, Some(palette.border));
            }
        }
        for separator in rows
            .iter()
            .flat_map(|row| &row.spans)
            .filter(|s| s.content == "│" || s.content.contains('┼'))
        {
            assert_eq!(separator.style.fg, Some(palette.border));
            assert!(!separator.style.add_modifier.contains(Modifier::BOLD));
        }
        let page = Page::layout(doc, 10, false, &palette);
        let rows = page.visible(0, 20);
        assert!(rows.iter().all(|l| l.width() <= 10));
        let text = rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(text.matches('┏').count(), 2);
        assert!(text.contains("┃ 站 ┃") && text.contains("┃ At ┃") && text.contains("┃ 12 ┃"));
    }

    #[test]
    fn styled_wrap_keeps_words_and_code_gutters_together() {
        let lines = flow(vec![Line::from("left side window")], 11);
        assert_eq!(lines[0].to_string().trim_end(), "left side");
        assert_eq!(lines[1].to_string(), "window");
        let lines = flow(
            vec![Line::from(vec![
                "3 │ ".fg(Palette::default().muted),
                "abcde你好世界".fg(Palette::default().primary),
            ])],
            11,
        );
        assert!(lines.iter().all(|l| l.width() <= 11));
        assert!(lines[1].to_string().starts_with("  │ "));
        assert_eq!(
            lines[1].spans.last().unwrap().style.fg,
            Some(Palette::default().primary)
        );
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
            Page::layout(Arc::new(deep), 18, false, &Palette::default()),
            Page::Plain(..)
        ));
    }
}
