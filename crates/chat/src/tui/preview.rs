//! Reproduce the README preview with the same renderer as the interactive client.
use super::{
    Connection, Ui, render,
    session::{Card, Focus, Message, View},
};
use chat_protocol::Id;
use ratatui::{
    Terminal,
    backend::TestBackend,
    style::{Color, Modifier},
};
use std::{fmt::Write, path::Path};

fn example() -> Ui {
    let room = Id::new();
    let mut ui = Ui::new(View {
        name: "@maya".into(),
        focus: Focus {
            room: Some(room),
            skip: 0,
        },
        pending: false,
        cards: vec![
            Card {
                id: room,
                title: "Night train".into(),
                state: "active",
                direct: false,
                unread: 0,
                detail: "3 members · owner @maya".into(),
            },
            Card {
                id: Id::new(),
                title: "Ren @ren".into(),
                state: "active",
                direct: true,
                unread: 2,
                detail: "verified".into(),
            },
            Card {
                id: Id::new(),
                title: "Listening club".into(),
                state: "active",
                direct: false,
                unread: 0,
                detail: "4 members · owner @jo".into(),
            },
            Card {
                id: Id::new(),
                title: "Jo @jo".into(),
                state: "request",
                direct: true,
                unread: 0,
                detail: "unverified".into(),
            },
        ],
        messages: [
            ("ren", "19:03", "Found three window seats in carriage 8."),
            ("maya", "19:04", "Nice. Which platform?"),
            ("jo", "19:05", "Platform 4, at the far end of the station."),
            (
                "ren",
                "19:06",
                "I'll wait under the clock. Look for a yellow scarf.",
            ),
        ]
        .into_iter()
        .map(|(who, time, text)| Message {
            heading: format!("@{who}   2026-12-24 {time} UTC"),
            text: text.into(),
            mine: who == "maya",
            breaks: vec![],
        })
        .collect(),
        total: 4,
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

#[test]
fn terminal_preview() -> anyhow::Result<()> {
    let (w, h) = (96, 22);
    let mut terminal = Terminal::new(TestBackend::new(w, h))?;
    let mut ui = example();
    terminal.draw(|f| render::draw(f, &mut ui))?;
    let buf = terminal.backend().buffer();
    let mut svg = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 502" role="img" aria-labelledby="title" color="#e2ebf5">
<title id="title">chat terminal showing an encrypted group conversation and a private request</title>
<rect width="1000" height="502" rx="18" fill="#0f1623"/>
<g font-family="DejaVu Sans Mono, SFMono-Regular, Consolas, monospace" font-size="16.6" xml:space="preserve">
"##,
    );
    for row in 0..h {
        let top = 20 + row * 21;
        let mut start = 0;
        while start < w {
            let cell = &buf[(start, row)];
            let mut end = start;
            let mut text = String::new();
            while end < w && buf[(end, row)].style() == cell.style() {
                text.push_str(buf[(end, row)].symbol());
                end += 1;
            }
            let x = 20 + start * 10;
            let width = (end - start) * 10;
            if !matches!(cell.bg, Color::Rgb(15, 22, 35) | Color::Reset) {
                writeln!(
                    svg,
                    r#"<rect x="{x}" y="{top}" width="{width}" height="21" fill="{}"/>"#,
                    rgb(cell.bg)
                )?;
            }
            if !text.trim().is_empty() {
                let text = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let bold = if cell.modifier.contains(Modifier::BOLD) {
                    r#" font-weight="bold""#
                } else {
                    ""
                };
                writeln!(
                    svg,
                    r#"<text x="{x}" y="{}" fill="{}"{bold} textLength="{width}" lengthAdjust="spacingAndGlyphs">{text}</text>"#,
                    top + 16,
                    rgb(cell.fg)
                )?;
            }
            start = end;
        }
    }
    svg.push_str("</g>\n</svg>\n");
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
