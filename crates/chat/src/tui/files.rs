//! Terminals deliver drops as pasted paths or local file URIs. Parse quoting
//! without a shell, then request explicit confirmation before reading bytes.
use crate::i18n::tr;
use anyhow::{Context, Result, ensure};
use chat_client::FileKind;
use std::path::{Path, PathBuf};
use url::Url;

pub struct Upload {
    pub paths: Vec<PathBuf>,
    pub kind: FileKind,
}

fn local(word: &str) -> Result<PathBuf> {
    let invalid = tr("Expected a local file path", "请输入本地文件路径");
    let path = if word.starts_with("file:") {
        let url = Url::parse(word).context(invalid)?;
        ensure!(
            url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url.host_str().is_none_or(|s| s == "localhost"),
            invalid
        );
        url.to_file_path().ok().context(invalid)?
    } else {
        PathBuf::from(word)
    };
    ensure!(
        !word.is_empty()
            && path
                .to_str()
                .is_some_and(|s| !s.chars().any(chat_protocol::unsafe_char)),
        invalid
    );
    Ok(path)
}

fn words(input: &str) -> Result<Vec<PathBuf>> {
    let s = input.trim();
    let invalid = tr(
        "Enter a local file path. Quote spaces if needed.",
        "请输入本地文件路径，必要时用引号包裹空格。",
    );
    ensure!(!s.is_empty() && s.len() <= 16384, invalid);
    // Some emulators paste a single path with unescaped spaces.
    if Path::new(s).is_file() {
        return Ok(vec![local(s)?]);
    }
    let words = shell_words::split(s).ok().context(invalid)?;
    ensure!(!words.is_empty(), invalid);
    words.iter().map(|w| local(w)).collect()
}

pub fn destination(input: &str) -> Result<PathBuf> {
    let s = input.trim();
    if !s.starts_with(['\'', '"']) && !s.contains("\\ ") {
        return local(s);
    }
    let mut paths = words(s)?;
    ensure!(
        paths.len() == 1,
        tr("Choose one destination", "请选择一个保存位置")
    );
    Ok(paths.remove(0))
}

impl Upload {
    pub fn requested(input: &str) -> Result<Option<Self>> {
        let (command, arg) = input.split_once(' ').unwrap_or((input, ""));
        let kind = match command {
            "/file" => FileKind::Auto,
            "/image" => FileKind::Image,
            "/binary" => FileKind::File,
            _ => return Ok(None),
        };
        let paths = words(arg)?;
        ensure!(
            paths.iter().all(|p| p.is_file()),
            tr("Choose an existing regular file", "请选择已存在的普通文件")
        );
        Ok(Some(Self { paths, kind }))
    }

    pub fn dropped(input: &str) -> Option<Self> {
        let s = input.trim_start();
        if !s.starts_with(['/', '\'', '"']) && !s.starts_with("file:") || s.starts_with("//") {
            return None;
        }
        let paths = words(s).ok()?;
        if !paths.iter().all(|p| p.is_absolute() && p.is_file()) {
            return None;
        }
        Some(Self {
            paths,
            kind: FileKind::Auto,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_regular_files_are_drops() {
        let here = std::env::current_exe().unwrap();
        let uri = Url::from_file_path(&here).unwrap().to_string();
        for input in [
            format!("'{}' ", here.display()),
            uri.clone(),
            here.display().to_string(),
        ] {
            assert_eq!(
                Upload::dropped(&input).unwrap().paths,
                std::slice::from_ref(&here)
            );
        }
        assert_eq!(
            Upload::dropped(&format!("{uri}\r\n{uri}"))
                .unwrap()
                .paths
                .len(),
            2
        );
        assert!(Upload::dropped("//literal").is_none());
        assert!(Upload::dropped("ordinary text").is_none());
        assert!(Upload::dropped("/").is_none());
        assert!(Upload::dropped("https://host/path").is_none());
        assert!(local("file://other/tmp/name").is_err());
        assert!(local("file:///tmp/name%0A").is_err());
        assert_eq!(
            destination("file:///tmp/a%20b").unwrap(),
            Path::new("/tmp/a b")
        );
        assert_eq!(
            destination("/tmp/new name").unwrap(),
            Path::new("/tmp/new name")
        );
    }
}
