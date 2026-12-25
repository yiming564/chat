//! Reproduce the README preview with the same renderer as the interactive client.
use super::{
    Connection, Ui,
    avatar::Avatar,
    render,
    session::{Card, Focus, Message, View},
};
use chat_protocol::{
    Id,
    attachment::{Attachment, Uploaded},
    crypto::{Secret, sha},
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    style::{Color, Modifier},
};
use std::{fmt::Write, path::Path};

fn example() -> Ui {
    let room = Id::new();
    let mut ui = Ui::new(View {
        people: vec![],
        name: "@maya".into(),
        avatar: Avatar::initial("Maya", "maya"),
        focus: Focus {
            room: Some(room),
            skip: 0,
        },
        pending: false,
        room_head: Some([0; 64].into()),
        cards: vec![
            Card {
                id: room,
                title: "Night train".into(),
                avatar: Avatar::initial("Night train", ""),
                summary: "Look for a yellow scarf.".into(),
                state: "active",
                direct: false,
                unread: 0,
                detail: "3 members · owner @maya".into(),
            },
            Card {
                id: Id::new(),
                title: "Ren @ren".into(),
                avatar: Avatar::initial("Ren @ren", ""),
                summary: "See you on board.".into(),
                state: "active",
                direct: true,
                unread: 2,
                detail: "verified".into(),
            },
            Card {
                id: Id::new(),
                title: "Listening club".into(),
                avatar: Avatar::initial("Listening club", ""),
                summary: "[File] playlist.md".into(),
                state: "active",
                direct: false,
                unread: 0,
                detail: "4 members · owner @jo".into(),
            },
            Card {
                id: Id::new(),
                title: "Mira @mira".into(),
                avatar: Avatar::initial("Mira @mira", ""),
                summary: "Private request".into(),
                state: "request",
                direct: true,
                unread: 0,
                detail: "unverified".into(),
            },
            Card {
                id: Id::new(),
                title: "Field notes".into(),
                avatar: Avatar::initial("Field notes", ""),
                summary: "We found the trail.".into(),
                state: "active",
                direct: false,
                unread: 0,
                detail: "8 members · owner @ren".into(),
            },
            Card {
                id: Id::new(),
                title: "Jo @jo".into(),
                avatar: Avatar::initial("Jo @jo", ""),
                summary: "[Image] map.png".into(),
                state: "active",
                direct: true,
                unread: 0,
                detail: "verified".into(),
            },
        ],
        messages: {
            let (ren, maya, jo) = (Id::new(), Id::new(), Id::new());
            [
                (ren, "ren", "19:03", "Found three window seats in coach 8."),
                (ren, "ren", "19:04", "We're all on the same side."),
                (maya, "maya", "19:05", "Thanks, @ren! Which platform?"),
                (jo, "jo", "19:06", "Platform 4, past the bakery."),
                (jo, "jo", "19:06", "station-map.pdf"),
                (ren, "ren", "19:07", "I'll wait under the big clock."),
                (ren, "ren", "19:09", "Look for a yellow scarf."),
            ]
            .into_iter()
            .enumerate()
            .map(|(n, (sender, who, time, text))| {
                let (display, mentions) = super::people::expand(
                    text.to_owned(),
                    &[super::people::Person::member("ren", "Ren")],
                );
                Message {
                    id: Id::new(),
                    read: true,
                    unread: false,
                    avatar: Avatar::initial(who, ""),
                    heading: match who {
                        "ren" => "Ren",
                        "maya" => "Maya",
                        _ => "Jo",
                    }
                    .into(),
                    handle: format!("@{who}"),
                    recalled: false,
                    mentions,
                    quote: None,
                    position: 101 + n as u64,
                    sender,
                    when: super::session::Timestamp {
                        day: "2026-12-24".into(),
                        short: time.into(),
                        full: format!("2026-12-24 {time}:00 UTC+00:00"),
                    },
                    original: (n == 4).then(|| {
                        let attachment = Attachment {
                            file: Uploaded {
                                size: 84231,
                                digest: sha(b"example"),
                            },
                            name: text.into(),
                            key: Secret::random(),
                            preview: None,
                        };
                        let line = chat_client::Line {
                            id: Id::new(),
                            user: sender,
                            room,
                            position: 105,
                            sent: 0,
                            reply_to: None,
                            content: attachment.content().unwrap(),
                        };
                        chat_client::Original::from_line(&line)
                            .unwrap()
                            .unwrap()
                            .into()
                    }),
                    text: if n == 4 {
                        Message::caption(text, "File", 84231, 105)
                    } else {
                        display
                    },
                    mine: sender == maya,
                    breaks: vec![],
                }
            })
            .collect()
        },
        total: 7,
    });
    ui.socket = Connection::Online;
    ui.editor.insert("On my way. Anyone want tea?");
    ui
}

fn rgb(color: Color) -> String {
    if let Color::Rgb(r, g, b) = color {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        "currentColor".into()
    }
}

// TrueType coordinates are shared verbatim by each instance of the same
// glyph. The only transformation is one uniform scale and a Y-axis flip.
#[derive(Default)]
struct PathData(String);
impl ttf_parser::OutlineBuilder for PathData {
    fn move_to(&mut self, x: f32, y: f32) {
        write!(self.0, "M{x} {y}").unwrap();
    }
    fn line_to(&mut self, x: f32, y: f32) {
        write!(self.0, "L{x} {y}").unwrap();
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        write!(self.0, "Q{x1} {y1} {x} {y}").unwrap();
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        write!(self.0, "C{x1} {y1} {x2} {y2} {x} {y}").unwrap();
    }
    fn close(&mut self) {
        self.0.push('Z');
    }
}

fn glyph(svg: &mut String, id: &str, ch: char, font: &ttf_parser::Face<'_>) -> anyhow::Result<()> {
    // Join box-drawing cells edge to edge even at fractional browser zoom.
    let rule = match ch {
        '─' => Some("M0 10H10"),
        '│' => Some("M5 0V20"),
        '╭' => Some("M5 20V15Q5 10 10 10"),
        '╮' => Some("M0 10Q5 10 5 15V20"),
        '╰' => Some("M5 0V5Q5 10 10 10"),
        '╯' => Some("M0 10Q5 10 5 5V0"),
        _ => None,
    };
    if let Some(d) = rule {
        writeln!(
            svg,
            r#"<path id="{id}" d="{d}" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="square"/>"#
        )?;
        return Ok(());
    }
    let g = font
        .glyph_index(ch)
        .unwrap_or_else(|| panic!("missing preview glyph {ch}"));
    let advance = font
        .glyph_hor_advance(font.glyph_index('M').unwrap())
        .unwrap();
    assert_eq!(font.glyph_hor_advance(g), Some(advance));
    let scale = 10.0 / f64::from(advance);
    let mut path = PathData::default();
    font.outline_glyph(g, &mut path)
        .expect("glyph with an outline");
    writeln!(
        svg,
        r#"<path id="{id}" d="{}" transform="translate(0 16) scale({scale:.10} -{scale:.10})"/>"#,
        path.0
    )?;
    Ok(())
}

#[test]
fn terminal_preview() -> anyhow::Result<()> {
    let (w, h) = (96, 22);
    let mut terminal = Terminal::new(TestBackend::new(w, h))?;
    let mut ui = example();
    terminal.draw(|f| render::draw(f, &mut ui))?;
    let cursor = terminal.get_cursor_position()?;
    let buf = terminal.backend().buffer();
    let regular = ttf_parser::Face::parse(dejavu::sans_mono::regular(), 0).unwrap();
    let bold = ttf_parser::Face::parse(dejavu::sans_mono::bold(), 0).unwrap();
    let mut defined = std::collections::BTreeSet::new();
    let mut svg = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 1000 480" width="1000" height="480" preserveAspectRatio="xMidYMid meet" role="img" aria-labelledby="title description">
<title id="title">chat · Night train</title>
<desc id="description">A 96 by 22 cell capture of the terminal client. Three friends discuss their train in an encrypted group. Each message has a time, and the station map is attached.</desc>
"##,
    );
    let license = include_str!("../../../../docs/assets/DejaVu-LICENSE.txt");
    writeln!(
        svg,
        "<metadata><![CDATA[DejaVu Sans Mono 2.37\n{license}]]></metadata>\n<defs>"
    )?;
    let mut body = format!(
        r#"<rect width="1000" height="480" rx="16" fill="{}"/>
"#,
        rgb(super::colors().background)
    );
    for row in 0..h {
        let y = 20 + row * 20;
        let mut start = 0;
        while start < w {
            let cell = &buf[(start, row)];
            let mut end = start + 1;
            while end < w && buf[(end, row)].style() == cell.style() {
                end += 1;
            }
            let x = 20 + start * 10;
            let width = (end - start) * 10;
            if cell.bg != super::colors().background && cell.bg != Color::Reset {
                writeln!(
                    body,
                    r#"<rect x="{x}" y="{y}" width="{width}" height="20" fill="{}"/>"#,
                    rgb(cell.bg)
                )?;
            }
            let mut group = false;
            for col in start..end {
                let symbol = buf[(col, row)].symbol();
                if symbol.trim().is_empty() {
                    continue;
                }
                assert_eq!(symbol.chars().count(), 1);
                let ch = symbol.chars().next().unwrap();
                let heavy = cell.modifier.contains(Modifier::BOLD);
                let id = format!("{}{:x}", if heavy { 'b' } else { 'r' }, ch as u32);
                if defined.insert(id.clone()) {
                    glyph(&mut svg, &id, ch, if heavy { &bold } else { &regular })?;
                }
                if !group {
                    let fg = rgb(cell.fg);
                    write!(
                        body,
                        r#"<g transform="translate(0 {y})" fill="{fg}" color="{fg}">"#
                    )?;
                    group = true;
                }
                write!(body, r##"<use xlink:href="#{id}" x="{}"/>"##, 20 + col * 10)?;
            }
            if group {
                body.push_str("</g>\n");
            }
            start = end;
        }
    }
    svg.push_str("</defs>\n");
    svg.push_str(&body);
    writeln!(
        svg,
        r##"<rect x="{}" y="{}" width="2" height="18" fill="{}"/>"##,
        20 + cursor.x * 10,
        21 + cursor.y * 20,
        rgb(super::colors().primary)
    )?;
    svg.push_str("</svg>\n");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/assets/terminal.svg");
    if std::env::var_os("UPDATE_TERMINAL_PREVIEW").is_some() {
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, &svg)?;
    }
    anyhow::ensure!(
        svg == std::fs::read_to_string(path)?,
        "TUI changed. Regenerate with UPDATE_TERMINAL_PREVIEW=1 cargo test -p chat terminal_preview"
    );
    Ok(())
}
