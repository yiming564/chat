//! Negotiate once, before Crossterm starts consuming stdin. Only terminal
//! encoders see resampled pixels, never compressed attachment bytes.
use super::session::Message;
use crate::i18n::tr;
use image::{DynamicImage, RgbaImage};
use ratatui::layout::Size;
#[cfg(any(unix, test))]
use ratatui_image::picker::cap_parser::{Parser, Response};
use ratatui_image::{
    FontSize, Resize,
    picker::ProtocolType::{self, Halfblocks, Iterm2, Kitty, Sixel},
    protocol::{self, Protocol},
};
#[cfg(unix)]
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{collections::BTreeMap, env};
#[cfg(unix)]
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Capabilities {
    kitty: bool,
    iterm2: bool,
    sixel: bool,
    cell: Option<FontSize>,
    // The encoder places virtual images using Unicode placeholders. A
    // terminal can transmit pixels successfully but print these as text.
    placeholders: Option<bool>,
}

impl Capabilities {
    fn ordered(&self) -> Vec<ProtocolType> {
        let mut list = vec![];
        if self.placeholders == Some(true) {
            list.push(Kitty);
        }
        if self.iterm2 {
            list.push(Iterm2);
        }
        if self.sixel {
            list.push(Sixel);
        }
        list.push(Halfblocks);
        list
    }

    fn resolve(&mut self, native_kitty: bool, vscode: bool, windows_terminal: bool) {
        if vscode {
            self.iterm2 |= self.kitty || self.sixel;
            self.placeholders = Some(false);
        } else if native_kitty {
            self.placeholders.get_or_insert(true);
        } else if windows_terminal {
            self.sixel = true;
        }
    }

    #[cfg(any(unix, test))]
    fn parse(&mut self, data: &[u8]) {
        let mut parser = Parser::new();
        for &byte in data {
            for response in parser.push(char::from(byte)) {
                match response {
                    Response::Kitty => self.kitty = true,
                    Response::Sixel => self.sixel = true,
                    Response::CellSize(Some((w, h))) => self.cell = cell(w, h),
                    _ => {}
                }
            }
        }
        let text = String::from_utf8_lossy(data);
        for sequence in text.split('\x1b') {
            if let Some(value) = sequence.strip_prefix("]1337;ReportCellSize=") {
                let mut parts = value.trim_end_matches('\x07').split(';');
                let number = |s: Option<&str>| s?.parse::<f32>().ok().map(|n| n.round() as u16);
                if let (Some(h), Some(w)) = (number(parts.next()), number(parts.next()))
                    && let Some(size) = cell(w, h)
                {
                    self.iterm2 = true;
                    self.cell = Some(size);
                }
            }
            if let Some(fields) = sequence
                .strip_prefix("_G")
                .and_then(|s| s.strip_suffix(";OK"))
                && fields.split(',').any(|field| field == "i=34")
                && fields.split(',').any(|field| field == "e=T")
            {
                self.placeholders = Some(fields.split(',').any(|field| field == "U=1"));
            }
            if let Some(version) = sequence.strip_prefix("P>|kitty(")
                && let Some((major, rest)) = version.split_once('.')
                && let Some((minor, _)) = rest.split_once('.')
                && let (Ok(major), Ok(minor)) = (major.parse::<u16>(), minor.parse::<u16>())
            {
                self.placeholders = Some((major, minor) >= (0, 28));
            }
        }
    }
}

fn cell(width: u16, height: u16) -> Option<FontSize> {
    ((1..=128).contains(&width) && (1..=256).contains(&height))
        .then_some(FontSize::new(width, height))
}

#[cfg(any(unix, test))]
fn probe(tmux: bool, native_kitty: bool) -> String {
    let (start, esc, end) = Parser::tmux_start_escape_end(tmux);
    // Kitty added Unicode placeholders in 0.28 but only learned the feature
    // query in 0.50. Earlier releases log a parser error for the "e" field.
    // Ask native Kitty for XTVERSION and test other implementations directly.
    let placement = if native_kitty {
        format!("{esc}[>q")
    } else {
        format!("{esc}_Ga=q,i=34,e=T,U=1{esc}\\")
    };
    format!(
        "{start}{esc}_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA{esc}\\{placement}\
        {esc}]1337;ReportCellSize\x07{esc}[c{esc}[16t{esc}[5n{end}"
    )
}

#[cfg(unix)]
fn query(tmux: bool, native_kitty: bool) -> io::Result<Vec<u8>> {
    // A device status report terminates the batch.
    let request = probe(tmux, native_kitty);
    let mut out = io::stdout().lock();
    out.write_all(request.as_bytes())?;
    out.flush()?;
    let input = io::stdin();
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut data = Vec::new();
    let mut buf = [0u8; 512];
    while data.len() < 8192 && !data.ends_with(b"\x1b[0n") {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let wait = Timespec {
            tv_sec: 0,
            tv_nsec: left.subsec_nanos().into(),
        };
        if poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&wait))? == 0 {
            break;
        }
        let n = rustix::io::read(&input, &mut buf[..])?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
    }
    Ok(data)
}

#[cfg(windows)]
fn windows_capabilities() -> Capabilities {
    use ratatui_image::picker::{Capability, Picker, cap_parser::QueryStdioOptions};
    let Ok(picker) = Picker::from_query_stdio_with_options(QueryStdioOptions {
        timeout_ms: 500,
        ..Default::default()
    }) else {
        return Capabilities::default();
    };
    let font = picker.font_size();
    Capabilities {
        kitty: picker.capabilities().contains(&Capability::Kitty),
        sixel: picker.capabilities().contains(&Capability::Sixel),
        iterm2: picker.protocol_type() == Iterm2,
        cell: cell(font.width, font.height),
        placeholders: None,
    }
}

#[derive(Clone)]
pub struct Display {
    order: Vec<ProtocolType>,
    cell: FontSize,
    tmux: bool,
}

fn label(protocol: ProtocolType) -> &'static str {
    match protocol {
        Kitty => "Kitty",
        Iterm2 => "iTerm2",
        Sixel => "Sixel",
        Halfblocks => tr("Unicode blocks", "Unicode 色块"),
    }
}

impl Display {
    /// Bound the encoder's cell grid and pixel buffer even if terminal
    /// replies report unusual pixel dimensions. Keep the whole image in view.
    pub fn original(&self, image: &DynamicImage, area: Size) -> Option<(Protocol, &'static str)> {
        let available = Size::new(
            area.width.min(256).min(2560 / self.cell.width),
            area.height.min(160).min(1600 / self.cell.height),
        );
        if available.width == 0 || available.height == 0 {
            return None;
        }
        let filter = if image.width() > u32::from(available.width) * u32::from(self.cell.width) {
            image::imageops::FilterType::Lanczos3
        } else {
            image::imageops::FilterType::Triangle
        };
        let fit = Resize::Scale(Some(filter));
        let size = fit.size_for(image, self.cell, available);
        let pixels = fit.resize(image, self.cell, size, None);
        fallback(&self.order, |kind| {
            encode(kind, pixels.clone(), size, self.tmux).map(|p| (p, label(kind)))
        })
    }
}

pub fn detect() -> Option<Display> {
    let mode = env::var("CHAT_IMAGES").unwrap_or_default();
    if mode == "off" {
        return None;
    }
    let term = env::var("TERM").unwrap_or_default();
    let program = env::var("TERM_PROGRAM").unwrap_or_default();
    let tmux = term.starts_with("tmux") || program == "tmux" || env::var_os("TMUX").is_some();
    let vscode = !tmux
        && (program.eq_ignore_ascii_case("vscode")
            || (program.is_empty()
                && term != "xterm-kitty"
                && (env::var_os("VSCODE_INJECTION").is_some()
                    || env::var_os("VSCODE_SHELL_INTEGRATION").is_some()
                    || env::var_os("VSCODE_IPC_HOOK_CLI").is_some())));
    let mut caps = Capabilities::default();
    let order = match mode.as_str() {
        "blocks" => vec![Halfblocks],
        "sixel" => vec![Sixel, Halfblocks],
        "kitty" if vscode => vec![Iterm2, Halfblocks],
        "kitty" => vec![Kitty, Halfblocks],
        "iterm2" => vec![Iterm2, Halfblocks],
        _ => {
            if term == "dumb" {
                return None;
            }
            let native_kitty =
                term == "xterm-kitty" || (tmux && env::var_os("KITTY_WINDOW_ID").is_some());
            #[cfg(unix)]
            if let Ok(bytes) = query(tmux, native_kitty) {
                caps.parse(&bytes);
            }
            #[cfg(windows)]
            if !tmux {
                caps = windows_capabilities();
            }
            caps.resolve(
                native_kitty && !tmux,
                vscode,
                !tmux && program.is_empty() && env::var_os("WT_SESSION").is_some(),
            );
            // Environment hints are unreliable across multiplexers. Never
            // change a user's passthrough settings to force a positive probe.
            if !tmux {
                caps.iterm2 |= matches!(
                    program.as_str(),
                    "iTerm.app"
                        | "iTerm2"
                        | "WezTerm"
                        | "mintty"
                        | "Tabby"
                        | "rio"
                        | "WarpTerminal"
                ) || env::var("LC_TERMINAL").is_ok_and(|s| s.starts_with("iTerm"));
            }
            caps.ordered()
        }
    };
    let cell = caps
        .cell
        .or_else(|| {
            let win = crossterm::terminal::window_size().ok()?;
            cell(
                win.width.checked_div(win.columns)?,
                win.height.checked_div(win.rows)?,
            )
        })
        .unwrap_or(FontSize::new(10, 20));
    Some(Display { order, cell, tmux })
}

fn encode(kind: ProtocolType, img: DynamicImage, size: Size, tmux: bool) -> Option<Protocol> {
    Some(match kind {
        Kitty => {
            let id = u32::from_be_bytes(chat_protocol::crypto::random()).max(1);
            Protocol::Kitty(protocol::kitty::Kitty::new(img, size, id, tmux, false, false).ok()?)
        }
        Iterm2 => Protocol::ITerm2(protocol::iterm2::Iterm2::new(img, size, tmux).ok()?),
        Sixel => Protocol::Sixel(protocol::sixel::Sixel::new(img, size, tmux).ok()?),
        Halfblocks => Protocol::Halfblocks(protocol::halfblocks::Halfblocks::new(img, size).ok()?),
    })
}

fn fallback<T>(
    candidates: &[ProtocolType],
    encode: impl FnMut(ProtocolType) -> Option<T>,
) -> Option<T> {
    candidates.iter().copied().find_map(encode)
}

#[derive(Default)]
pub struct Graphics {
    pub display: Option<Display>,
    first: usize,
    size: Size,
    cache: BTreeMap<u64, Option<Protocol>>,
    avatars: BTreeMap<chat_protocol::Id, (u64, Option<Protocol>)>,
}

impl Graphics {
    pub fn avatar(&mut self, picture: &super::avatar::Picture) -> Option<&Protocol> {
        use chat_protocol::identity::AVATAR_SIDE;
        use image::imageops::{self, FilterType};
        let display = self.display.as_ref()?;
        let choices = &display.order[self.first..];
        if choices.is_empty() {
            return None;
        }
        if self.avatars.len() >= 128 && !self.avatars.contains_key(&picture.user) {
            self.avatars.clear();
        }
        let (revision, protocol) = self.avatars.entry(picture.user).or_insert((0, None));
        if *revision != picture.serial {
            *revision = picture.serial;
            let input = RgbaImage::from_raw(AVATAR_SIDE, AVATAR_SIDE, picture.pixels.clone())?;
            let width = u32::from(display.cell.width) * 2;
            let height = u32::from(display.cell.height);
            let side = width.min(height);
            let square = imageops::resize(&input, side, side, FilterType::Triangle);
            // Letterbox cells with a nonstandard aspect ratio. Never stretch
            // the square crop to make it fill a rectangular pixel grid.
            let mut canvas = RgbaImage::new(width, height);
            imageops::overlay(
                &mut canvas,
                &square,
                ((width - side) / 2).into(),
                ((height - side) / 2).into(),
            );
            let image = DynamicImage::ImageRgba8(canvas);
            *protocol = fallback(choices, |kind| {
                encode(kind, image.clone(), Size::new(2, 1), display.tmux)
            });
        }
        protocol.as_ref()
    }

    pub fn get(&self, position: u64) -> Option<&Protocol> {
        self.cache.get(&position).and_then(Option::as_ref)
    }

    pub fn cycle(&mut self) -> &'static str {
        let Some(display) = &self.display else {
            return tr("off", "关闭");
        };
        self.cache.clear();
        self.avatars.clear();
        self.first = (self.first + 1) % (display.order.len() + 1);
        self.current()
    }

    pub fn current(&self) -> &'static str {
        self.display
            .as_ref()
            .and_then(|d| d.order.get(self.first))
            .copied()
            .map(label)
            .unwrap_or_else(|| tr("off", "关闭"))
    }

    pub fn renderer(&self) -> Option<Display> {
        let mut display = self.display.clone()?;
        display.order.drain(..self.first);
        (!display.order.is_empty()).then_some(display)
    }

    pub fn layout(&mut self, messages: &[Message], size: Size) {
        let Some(display) = &self.display else { return };
        let choices = &display.order[self.first..];
        if size != self.size {
            self.size = size;
            self.cache.clear();
        }
        if choices.is_empty() || size.width == 0 || size.height == 0 {
            return;
        }
        // A recall keeps its delivery position but drops the attachment.
        self.cache.retain(|position, _| {
            messages
                .iter()
                .any(|m| m.position == *position && m.original.is_some())
        });
        for m in messages {
            let Some(preview) = m.original.as_ref().and_then(|file| file.preview()) else {
                continue;
            };
            self.cache.entry(m.position).or_insert_with(|| {
                let pixels =
                    RgbaImage::from_raw(preview.columns, preview.rows, preview.pixels.to_vec())?;
                let image = DynamicImage::ImageRgba8(pixels);
                let fit = Resize::Fit(Some(image::imageops::FilterType::Triangle));
                let target = fit.size_for(&image, display.cell, size);
                let resized = fit.resize(&image, display.cell, target, None);
                fallback(choices, |kind| {
                    encode(kind, resized.clone(), target, display.tmux)
                })
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_is_independent_of_reply_order() {
        let mut caps = Capabilities::default();
        caps.parse(b"\x1b[?64;4c\x1b]1337;ReportCellSize=17.50;8.00;2.0\x07\x1b_Gi=31;OK\x1b\\");
        assert_eq!(caps.ordered(), [Iterm2, Sixel, Halfblocks]);
        assert_eq!(caps.cell.unwrap().height, 18);
        caps.parse(b"\x1b_Gi=34,e=T;OK\x1b\\");
        assert_eq!(caps.ordered(), [Iterm2, Sixel, Halfblocks]);
        caps.parse(b"\x1b_GU=1,e=T,i=34;OK\x1b\\");
        assert_eq!(caps.ordered(), [Kitty, Iterm2, Sixel, Halfblocks]);
        assert_eq!(Capabilities::default().ordered(), [Halfblocks]);
    }

    #[test]
    fn partial_kitty_cannot_enable_virtual_images() {
        let mut caps = Capabilities::default();
        caps.parse(b"\x1b_Gi=31;OK\x1b\\\x1b[?64;4c");
        assert_eq!(caps.ordered(), [Sixel, Halfblocks]);
        caps.resolve(false, true, false);
        assert_eq!(caps.ordered(), [Iterm2, Sixel, Halfblocks]);
        let mut windows = Capabilities::default();
        windows.resolve(false, false, true);
        assert_eq!(windows.ordered(), [Sixel, Halfblocks]);
        let mut vscode_no_extension = Capabilities::default();
        vscode_no_extension.resolve(false, true, true);
        assert_eq!(vscode_no_extension.ordered(), [Halfblocks]);
    }

    #[test]
    fn native_kitty_uses_version_to_detect_unicode_placeholders() {
        let request = probe(false, true);
        assert!(request.contains("\x1b[>q"));
        assert!(!request.contains("e=T"));
        assert!(probe(false, false).contains("e=T,U=1"));
        for (version, first) in [
            ("0.27.1", Sixel),
            ("0.28.0", Kitty),
            ("0.32.2", Kitty),
            ("1.0.0", Kitty),
        ] {
            let mut caps = Capabilities::default();
            let reply = format!("\x1b_Gi=31;OK\x1b\\\x1bP>|kitty({version})\x1b\\\x1b[?64;4c");
            caps.parse(reply.as_bytes());
            assert_eq!(caps.ordered()[0], first);
        }
    }

    #[test]
    fn failed_encoder_continues_down_the_negotiated_list() {
        let choices = [Kitty, Iterm2, Sixel, Halfblocks];
        let mut attempted = vec![];
        assert_eq!(
            fallback(&choices, |p| {
                attempted.push(p);
                (p == Sixel).then_some(p)
            }),
            Some(Sixel)
        );
        assert_eq!(attempted, [Kitty, Iterm2, Sixel]);
        assert_eq!(fallback::<()>(&choices, |_| None), None);
    }
}
