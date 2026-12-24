//! Only render the bounded RGBA preview from an authenticated message.
//! Cache the encoded protocol for one page. Never pass a file to the shell.
use super::session::Message;
use image::{DynamicImage, RgbaImage};
use ratatui::layout::Size;
use ratatui_image::{
    Resize,
    picker::{Picker, ProtocolType, cap_parser::QueryStdioOptions},
    protocol::Protocol,
};
use std::collections::BTreeMap;

pub fn detect() -> Option<Picker> {
    let protocol = match std::env::var("CHAT_IMAGES").as_deref() {
        Ok("off") => return None,
        Ok("sixel") => ProtocolType::Sixel,
        Ok("kitty") => ProtocolType::Kitty,
        Ok("iterm2") => ProtocolType::Iterm2,
        Ok("blocks") => ProtocolType::Halfblocks,
        _ => {
            // Must own stdin exclusively until capability negotiation ends.
            let options = QueryStdioOptions {
                timeout_ms: 500,
                ..Default::default()
            };
            return Some(
                Picker::from_query_stdio_with_options(options)
                    .unwrap_or_else(|_| Picker::halfblocks()),
            );
        }
    };
    let mut picker = Picker::halfblocks();
    picker.set_protocol_type(protocol);
    Some(picker)
}

#[derive(Default)]
pub struct Graphics {
    pub picker: Option<Picker>,
    size: Size,
    cache: BTreeMap<u64, Option<Protocol>>,
}

impl Graphics {
    pub fn get(&self, position: u64) -> Option<&Protocol> {
        self.cache.get(&position).and_then(Option::as_ref)
    }

    pub fn layout(&mut self, messages: &[Message], size: Size) {
        let Some(picker) = &self.picker else { return };
        if size != self.size {
            self.size = size;
            self.cache.clear();
        }
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.cache
            .retain(|position, _| messages.iter().any(|m| m.position == *position));
        for m in messages {
            let Some(preview) = &m.preview else { continue };
            self.cache.entry(m.position).or_insert_with(|| {
                let pixels =
                    RgbaImage::from_raw(preview.columns, preview.rows, preview.pixels.to_vec())?;
                let image = DynamicImage::ImageRgba8(pixels);
                picker
                    .new_protocol(
                        image,
                        size,
                        Resize::Fit(Some(image::imageops::FilterType::Triangle)),
                    )
                    .ok()
            });
        }
    }
}
