//! Keep a byte cursor on extended grapheme boundaries.
use chat_protocol::MAX_TEXT;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers as Mod};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Editor {
    pub text: String,
    cursor: usize,
}

impl Editor {
    pub fn insert(&mut self, value: &str) -> bool {
        if self.text.len().saturating_add(value.len()) > MAX_TEXT {
            return false;
        }
        self.text.insert_str(self.cursor, value);
        self.cursor += value.len();
        // An inserted combining mark or joiner can merge adjacent clusters.
        if self.cursor < self.text.len() {
            self.cursor = self
                .text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .find(|&i| i >= self.cursor)
                .unwrap_or(self.text.len());
        }
        true
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    pub fn edit(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            KeyCode::Left => self.cursor = self.previous(),
            KeyCode::Right => self.cursor = self.next(),
            KeyCode::Backspace => {
                let end = self.cursor;
                self.cursor = self.previous();
                self.text.drain(self.cursor..end);
            }
            KeyCode::Delete => {
                self.text.drain(self.cursor..self.next());
            }
            KeyCode::Char('u') if key.modifiers.contains(Mod::CONTROL) => *self = Self::default(),
            KeyCode::Enter if key.modifiers.intersects(Mod::SHIFT | Mod::ALT) => {
                return self.insert("\n");
            }
            KeyCode::Char(c)
                if !c.is_control() && !key.modifiers.intersects(Mod::CONTROL | Mod::ALT) =>
            {
                return self.insert(c.encode_utf8(&mut [0; 4]));
            }
            _ => {}
        }
        true
    }

    /// Crop from the left when the cursor moves past the right edge.
    pub fn visible(&self, width: u16) -> (String, u16) {
        let mut left = 0;
        let mut start = self.cursor;
        for (position, cluster) in self.text[..self.cursor].grapheme_indices(true).rev() {
            let span = cluster.width().max(1);
            if left + span >= width as usize {
                break;
            }
            left += span;
            start = position;
        }
        let mut shown = String::new();
        let mut used = 0;
        for cluster in self.text[start..].graphemes(true) {
            used += cluster.width().max(1);
            if used > width as usize {
                break;
            }
            if cluster == "\n" {
                shown.push('↵');
            } else {
                shown.push_str(cluster);
            }
        }
        (shown, left as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, Mod::NONE)
    }

    #[test]
    fn edit_clusters_and_clip_to_cells() {
        let mut e = Editor::default();
        assert!(e.insert("文e\u{301}👨‍👩‍👧‍👦"));
        assert_eq!(e.visible(4).1, 3);
        e.edit(key(KeyCode::Left));
        e.edit(key(KeyCode::Backspace));
        assert_eq!(e.text, "文👨‍👩‍👧‍👦");
        e.edit(key(KeyCode::Delete));
        assert_eq!(e.visible(4), ("文".to_owned(), 2));
        assert!(!e.insert(&"a".repeat(MAX_TEXT)));
        e.insert("\n");
        assert_eq!(e.visible(4).0, "文↵");
    }
}
