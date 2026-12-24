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

fn drive_path(s: &str) -> bool {
    matches!(s.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
}

// Shell escaping would turn an unquoted C:\Users\me\picture.png into one
// component. Preserve Windows separators in both Explorer and terminal drops.
fn windows_words(mut s: &str) -> Option<Vec<&str>> {
    let mut result = Vec::new();
    while !s.is_empty() {
        if let Some(quote @ ('\'' | '"')) = s.chars().next() {
            let (part, rest) = s[1..].split_once(quote)?;
            if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                return None;
            }
            result.push(part);
            s = rest.trim_start();
        } else {
            let (part, rest) = s.split_once(char::is_whitespace).unwrap_or((s, ""));
            result.push(part);
            s = rest.trim_start();
        }
    }
    Some(result)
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
    if cfg!(windows) || drive_path(s.trim_start_matches(['"', '\''])) {
        return windows_words(s)
            .context(invalid)?
            .into_iter()
            .map(local)
            .collect();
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

    pub fn dropped(input: &str) -> Result<Option<Self>> {
        let s = input.trim();
        let unquoted = s.trim_start_matches(['"', '\'']);
        let network = unquoted.starts_with(r"\\") && !unquoted.starts_with(r"\\?\");
        let windows = drive_path(unquoted) || unquoted.starts_with(r"\\");
        let uri = unquoted.starts_with("file:");
        if s.starts_with("//") || !(windows || uri || unquoted.starts_with('/')) {
            return Ok(None);
        }
        let missing = tr(
            "Path unavailable here. Run chat on the file's computer or transfer it over SSH first.",
            "当前主机无法访问该路径。请在文件所在电脑运行 chat，或先通过 SSH 传输文件。",
        );
        // Do not turn a pasted local path into a chat message on an SSH host.
        ensure!(!(network || windows && cfg!(unix)), missing);
        let paths = words(s);
        if let Ok(paths) = paths
            && paths.iter().all(|p| p.is_absolute() && p.is_file())
        {
            return Ok(Some(Self {
                paths,
                kind: FileKind::Auto,
            }));
        }
        let first = unquoted.split_whitespace().next().unwrap_or_default();
        let absolute = first.strip_prefix('/').is_some_and(|p| p.contains('/'));
        ensure!(!windows && !uri && !absolute, missing);
        Ok(None)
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
            format!("\"{}\"", here.display()),
            here.display().to_string(),
        ] {
            assert_eq!(
                Upload::dropped(&input).unwrap().unwrap().paths,
                std::slice::from_ref(&here)
            );
        }
        assert_eq!(
            Upload::dropped(&format!("{uri}\r\n{uri}"))
                .unwrap()
                .unwrap()
                .paths
                .len(),
            2
        );
        assert!(Upload::dropped("//literal").unwrap().is_none());
        assert!(Upload::dropped("ordinary text").unwrap().is_none());
        assert!(Upload::dropped("/").unwrap().is_none());
        assert!(Upload::dropped("https://host/path").unwrap().is_none());
        assert!(local("file://other/tmp/name").is_err());
        assert!(local("file:///tmp/name%0A").is_err());
        assert!(Upload::dropped("file:///missing/host/drop.png").is_err());
        #[cfg(unix)]
        assert!(Upload::dropped(r#""C:\Users\Lin Yu\photo.jpg""#).is_err());
        let path = std::env::temp_dir().join("a b");
        let uri = Url::from_file_path(&path).unwrap();
        assert_eq!(destination(uri.as_str()).unwrap(), path);
        assert_eq!(
            windows_words(r#""C:\Users\Lin Yu\photo.jpg" D:\a\b.txt"#).unwrap(),
            [r"C:\Users\Lin Yu\photo.jpg", r"D:\a\b.txt"]
        );
        assert_eq!(
            destination("/tmp/new name").unwrap(),
            Path::new("/tmp/new name")
        );
    }
}
