//! Keep each identity tile exactly two columns wide and one row high.
use super::{colors, graphics::Graphics};
use chat_client::Contact;
use chat_protocol::Id;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    widgets::Paragraph,
};
use std::{collections::BTreeMap, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub struct Avatar {
    letter: String,
    picture: Option<Arc<Picture>>,
}

pub struct Picture {
    pub user: Id,
    pub serial: u64,
    pub pixels: Vec<u8>,
}

#[derive(Default)]
pub struct Pictures(BTreeMap<Id, Arc<Picture>>);

impl Pictures {
    pub fn get(&mut self, contact: &Contact) -> Avatar {
        let mut avatar = Avatar::initial(contact.display(), contact.name());
        let profile = &contact.profile.body;
        let id = profile.actor.user;
        if let Some(bytes) = &profile.avatar {
            let picture = self
                .0
                .get(&id)
                .filter(|p| p.serial == profile.serial)
                .cloned()
                .unwrap_or_else(|| {
                    let fresh = Arc::new(Picture {
                        user: id,
                        serial: profile.serial,
                        pixels: bytes.to_vec(),
                    });
                    self.0.insert(id, fresh.clone());
                    fresh
                });
            avatar.picture = Some(picture);
        } else {
            self.0.remove(&id);
        }
        avatar
    }
}

impl Avatar {
    pub fn initial(display: &str, fallback: &str) -> Self {
        let letter = display
            .graphemes(true)
            .chain(fallback.graphemes(true))
            .filter(|s| s.chars().any(char::is_alphanumeric))
            .map(str::to_uppercase)
            .find(|s| (1..=2).contains(&s.width()))
            .unwrap_or_else(|| "#".to_owned());
        Self {
            letter,
            picture: None,
        }
    }

    pub fn draw(
        &self,
        frame: &mut Frame<'_>,
        graphics: &mut Graphics,
        x: u16,
        y: u16,
        images: bool,
    ) {
        let area = Rect::new(x, y, 2, 1);
        if images
            && let Some(picture) = &self.picture
            && let Some(protocol) = graphics.avatar(picture)
        {
            frame.render_widget(ratatui_image::Image::new(protocol), area);
            return;
        }
        let c = colors();
        let accents = [c.primary, c.warning, c.secondary, c.success];
        let code = self.letter.chars().next().unwrap_or('#') as usize;
        let color = accents[(code ^ (code >> 2)) % accents.len()];
        let background = match (c.background, color) {
            (Color::Rgb(r, g, b), Color::Rgb(red, green, blue)) => {
                let shade = |a: u8, b: u8| ((3 * u16::from(a) + u16::from(b)) / 4) as u8;
                Color::Rgb(shade(r, red), shade(g, green), shade(b, blue))
            }
            _ => c.surface,
        };
        frame.render_widget(
            Paragraph::new(self.letter.as_str())
                .bold()
                .fg(color)
                .bg(background)
                .centered(),
            area,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initials_fit_even_when_uppercase_expands() {
        for (display, fallback, wanted) in [
            ("álice", "user", "Á"),
            ("小李", "lee", "小"),
            ("🌒", "mo", "M"),
            ("ß", "user", "SS"),
        ] {
            let avatar = Avatar::initial(display, fallback);
            assert_eq!(avatar.letter, wanted);
            assert!(avatar.letter.width() <= 2);
        }
    }
}
