//! Shared by the terminal renderer and standalone local palette editor.
use anyhow::{Context, Result, ensure};
use ratatui::style::Color;
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

pub fn default_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    if let Some(path) = env::var_os("LOCALAPPDATA").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path).join("chat"));
    }
    if let Some(path) = env::var_os("XDG_DATA_HOME").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path).join("chat"));
    }
    let base = std::env::home_dir().context("set --dir for the device")?;
    let subpath = if cfg!(target_os = "macos") {
        "Library/Application Support/chat"
    } else if cfg!(windows) {
        "AppData/Local/chat"
    } else {
        ".local/share/chat"
    };
    Ok(base.join(subpath))
}

pub fn theme_path(root: &Path) -> PathBuf {
    env::var_os("CHAT_THEME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("theme.conf"))
}

macro_rules! palette {
    ($($name:ident: $hex:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct Palette { $(pub $name: Color,)+ }

        impl Default for Palette {
            fn default() -> Self {
                let rgb = |hex: u32| Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
                Self { $($name: rgb($hex),)+ }
            }
        }

        impl Palette {
            pub fn roles(&self) -> impl Iterator<Item = (&'static str, Color)> {
                [$( (stringify!($name), self.$name), )+].into_iter()
            }

            pub fn set(&mut self, name: &str, color: Color) -> Result<()> {
                match name {
                    $(stringify!($name) => self.$name = color,)+
                    _ => anyhow::bail!("unknown theme role"),
                }
                Ok(())
            }
        }

        impl std::fmt::Display for Palette {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                for (name, value) in self.roles() { writeln!(f, "{name} = {value}")?; }
                Ok(())
            }
        }
    };
}

palette! {
    background: 0x161a22,
    surface: 0x202632,
    foreground: 0xeff4ff,
    muted: 0xa4b1c9,
    border: 0x495873,
    primary: 0x95bfff,
    primary_text: 0x131e32,
    secondary: 0xffb1b1,
    active: 0x2e3e59,
    hover: 0x253247,
    selection: 0x475f89,
    success: 0x9ddeaf,
    warning: 0xf8cb8d,
    danger: 0xff969f,
    table_frame: 0xffffff,
}

impl Palette {
    pub fn parse(text: &str) -> Result<Self> {
        let mut result = Self::default();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parse = || -> Result<(&str, Color)> {
                let (name, value) = line.split_once('=').context("expected name = #RRGGBB")?;
                let value = value.trim();
                ensure!(
                    value.len() == 7
                        && value.starts_with('#')
                        && value[1..].bytes().all(|c| c.is_ascii_hexdigit()),
                    "expected #RRGGBB"
                );
                Ok((
                    name.trim(),
                    value
                        .parse()
                        .map_err(|_| anyhow::anyhow!("invalid color"))?,
                ))
            };
            parse()
                .and_then(|(name, color)| result.set(name, color))
                .with_context(|| format!("invalid theme at line {}", index + 1))?;
        }
        Ok(result)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let file = match fs::File::open(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut data = String::new();
        file.take(16385).read_to_string(&mut data)?;
        ensure!(data.len() <= 16384, "theme file exceeds 16 KiB");
        Self::parse(&data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_round_trip_and_strict_overrides() -> Result<()> {
        let p = Palette::parse("# Example\nprimary = #ff006A\n")?;
        assert_eq!(p.primary, Color::Rgb(255, 0, 106));
        assert_eq!(p.border, Palette::default().border);
        assert_eq!(Palette::parse(&p.to_string())?, p);
        for bad in ["primary = #FFF", "missing = #ffffff", "hover = #abcdex"] {
            assert!(Palette::parse(bad).is_err());
        }
        Ok(())
    }
}
