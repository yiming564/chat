//! Terminal presentation shared by chat and local preview tools.
//! Render with an explicit palette, without loading an account or a session.
pub mod document;
mod locale;
pub mod palette;
use chat_protocol::unsafe_char;
pub use locale::{tr, zh};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if (unsafe_char(c) && c != '\n') || c == '\u{10eeee}' {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

pub fn truncate(text: &str, width: usize) -> String {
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
