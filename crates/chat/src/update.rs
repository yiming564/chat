//! GitHub is the trust anchor for both release metadata and archive hashes.
//! No chat session, account data or server-specific CA reaches this client.
use crate::i18n::{tr, trf};
use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::digest::{SHA256, digest};
use reqwest::{Client, StatusCode, redirect};
use semver::Version;
use std::{
    fmt::Write as _,
    fs,
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
    time::Duration,
};
use tempfile::NamedTempFile;
use url::Url;

const REPO: &str = "yiming564/chat";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_ARCHIVE: usize = 64 * 1024 * 1024;
const MAX_BINARY: usize = 128 * 1024 * 1024;

struct Candidate {
    version: Version,
    archive: String,
    hash: String,
}

pub struct Package {
    candidate: Candidate,
    archive: Vec<u8>,
    target: PathBuf,
    previous: fs::Metadata,
}

fn platform() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("linux-x86_64"),
        ("linux", "aarch64") => Ok("linux-aarch64"),
        ("macos", "aarch64") => Ok("macos-aarch64"),
        ("windows", "x86_64") => Ok("windows-x86_64"),
        _ => bail!(tr(
            "No official client for this platform",
            "此平台没有官方客户端"
        )),
    }
}

// Resolve only official stable archives for our exact target. The version
// in the checksum list pins the download even if "latest" changes mid-flight.
fn select(manifest: &[u8], running: &Version) -> Result<Option<Candidate>> {
    let invalid = tr("Invalid release checksum list", "发布校验清单无效");
    let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
    let suffix = format!("-{}.{ext}", platform()?);
    let mut candidate = None;
    for line in std::str::from_utf8(manifest).context(invalid)?.lines() {
        let (hash, archive) = line.split_once("  ").context(invalid)?;
        let Some(tag) = archive
            .strip_prefix("chat-")
            .and_then(|s| s.strip_suffix(&suffix))
        else {
            continue;
        };
        let version = Version::parse(tag).context(invalid)?;
        ensure!(
            version.pre.is_empty()
                && version.build.is_empty()
                && version.to_string() == tag
                && candidate.is_none(),
            invalid
        );
        ensure!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            invalid
        );
        candidate = Some(Candidate {
            version,
            archive: archive.to_owned(),
            hash: hash.to_ascii_lowercase(),
        });
    }
    let found = candidate.context(tr("Missing client archive", "缺少对应平台的客户端压缩包"))?;
    Ok((found.version > *running).then_some(found))
}

fn github_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        )
}

fn github() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .user_agent(concat!("chat-updater/", env!("CARGO_PKG_VERSION")))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && github_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()?)
}

async fn get(client: &Client, url: String, max: usize) -> Result<Vec<u8>> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.without_url())
        .context(tr("Cannot contact GitHub", "无法连接 GitHub"))?;
    let status = response.status();
    ensure!(
        status == StatusCode::OK,
        trf!("GitHub returned {status}", "GitHub 返回 {status}")
    );
    let limit = tr("Update download exceeds size limit", "更新文件超过大小限制");
    let length = response.content_length().unwrap_or(0);
    ensure!(length <= max as u64, limit);
    let mut data = Vec::with_capacity(length as usize);
    while let Some(chunk) = response.chunk().await.map_err(|e| e.without_url())? {
        ensure!(data.len() + chunk.len() <= max, limit);
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn latest(client: &Client, running: &str) -> Result<Option<Candidate>> {
    let endpoint = format!("https://github.com/{REPO}/releases/latest/download/SHA256SUMS");
    let bytes = get(client, endpoint, 32 * 1024).await?;
    select(&bytes, &Version::parse(running)?)
}

fn sha256(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(64);
    for b in digest(&SHA256, bytes).as_ref() {
        write!(s, "{b:02x}").expect("string write");
    }
    s
}

impl Candidate {
    fn verify(&self, archive: &[u8]) -> Result<()> {
        ensure!(
            !archive.is_empty() && archive.len() <= MAX_ARCHIVE && sha256(archive) == self.hash,
            tr(
                "Update size or SHA-256 mismatch",
                "更新包大小或 SHA-256 不匹配"
            )
        );
        Ok(())
    }

    async fn download(self, client: &Client, target: PathBuf) -> Result<Package> {
        let previous = fs::metadata(&target)?;
        let url = format!(
            "https://github.com/{REPO}/releases/download/v{}/{}",
            self.version, self.archive
        );
        let archive = get(client, url, MAX_ARCHIVE).await?;
        self.verify(&archive)?;
        Ok(Package {
            candidate: self,
            archive,
            target,
            previous,
        })
    }
}

pub async fn download() -> Result<Option<Package>> {
    let client = github()?;
    let Some(candidate) = latest(&client, CURRENT).await? else {
        return Ok(None);
    };
    let path = std::env::current_exe()?.canonicalize()?;
    Ok(Some(candidate.download(&client, path).await?))
}

impl Package {
    pub fn version(&self) -> &Version {
        &self.candidate.version
    }

    pub fn details(&self) -> Vec<String> {
        vec![
            format!("chat {CURRENT} → {}", self.version()),
            format!("GitHub · {REPO}"),
            self.candidate.archive.clone(),
            format!("SHA-256  {}", self.candidate.hash),
            crate::clean(&self.target.to_string_lossy()),
            tr(
                "Restart chat after installing. Your profiles stay in place.",
                "安装后请重启 chat，本机账号数据保留。",
            )
            .into(),
        ]
    }

    /// Only the CLI confirmation and the TUI Confirm action call this.
    pub async fn install(self) -> Result<()> {
        tokio::task::spawn_blocking(move || self.replace()).await?
    }

    fn replace(self) -> Result<()> {
        let path = &self.target;
        let dir = path.parent().context("missing executable directory")?;
        let entry = format!(
            "chat-{}-{}/chat{}",
            self.version(),
            platform()?,
            std::env::consts::EXE_SUFFIX
        );
        let mut next = NamedTempFile::new_in(dir).context(tr(
            "Cannot write to the client directory",
            "客户端所在目录不可写",
        ))?;
        // Never extract an archive path, link or permission onto the filesystem.
        extract(&self.archive, &entry, &mut next)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            next.as_file().set_permissions(fs::Permissions::from_mode(
                self.previous.permissions().mode() & 0o777,
            ))?;
        }
        next.as_file().sync_all()?;
        let current = fs::symlink_metadata(path)?;
        ensure!(
            current.is_file()
                && current.len() == self.previous.len()
                && current.modified()? == self.previous.modified()?,
            tr(
                "Client changed during update. Restart chat.",
                "下载期间客户端已更改，请重启 chat。"
            )
        );
        let next = next.into_temp_path();
        #[cfg(unix)]
        next.persist(path)?;
        #[cfg(windows)]
        {
            // A running Windows executable can be renamed but not unlinked.
            // Keep the versioned backup. Restore it if installing fails.
            let backup = path.with_extension(format!("{CURRENT}.bak"));
            ensure!(
                !backup.try_exists()?,
                tr("A backup already exists", "备份文件已存在")
            );
            fs::rename(path, &backup)?;
            if let Err(err) = next.persist_noclobber(path) {
                fs::rename(&backup, path).with_context(|| {
                    trf!(
                        "Restore the previous binary from {}",
                        "请从 {} 恢复原程序",
                        backup.display()
                    )
                })?;
                return Err(err.into());
            }
        }
        Ok(())
    }
}

fn valid_header(header: &[u8]) -> bool {
    match platform() {
        Ok("linux-x86_64") => {
            header.starts_with(b"\x7fELF\x02\x01") && header.get(18..20) == Some(&[62, 0])
        }
        Ok("linux-aarch64") => {
            header.starts_with(b"\x7fELF\x02\x01") && header.get(18..20) == Some(&[183, 0])
        }
        Ok("macos-aarch64") => header.starts_with(b"\xcf\xfa\xed\xfe\x0c\0\0\x01"),
        Ok("windows-x86_64") if header.starts_with(b"MZ") && header.len() >= 64 => {
            let offset = u32::from_le_bytes(header[60..64].try_into().unwrap()) as usize;
            header.get(offset..offset.saturating_add(6)) == Some(b"PE\0\0\x64\x86")
        }
        _ => false,
    }
}

fn copy_binary(mut input: impl Read, size: u64, output: &mut impl Write) -> Result<()> {
    let invalid = tr(
        "Invalid client binary or architecture",
        "客户端程序或架构无效",
    );
    ensure!((64..=MAX_BINARY as u64).contains(&size), invalid);
    let mut header = vec![0; (size as usize).min(4096)];
    input.read_exact(&mut header)?;
    ensure!(valid_header(&header), invalid);
    output.write_all(&header)?;
    let copied = io::copy(&mut input.take(size + 1), output)?;
    ensure!(copied + header.len() as u64 == size, invalid);
    Ok(())
}

#[cfg(unix)]
fn extract(data: &[u8], entry: &str, output: &mut impl Write) -> Result<()> {
    let invalid = tr("Invalid client archive", "客户端压缩包无效");
    let mut archive =
        tar::Archive::new(flate2::read::GzDecoder::new(data).take(2 * MAX_BINARY as u64));
    let mut found = false;
    for (i, file) in archive.entries()?.enumerate() {
        let file = file?;
        ensure!(i < 32 && file.header().entry_type().is_file(), invalid);
        if file.path_bytes() == entry.as_bytes() {
            ensure!(!found && file.header().mode()? & 0o111 != 0, invalid);
            let size = file.size();
            copy_binary(file, size, output)?;
            found = true;
        }
    }
    ensure!(found, invalid);
    Ok(())
}

#[cfg(windows)]
fn extract(data: &[u8], entry: &str, output: &mut impl Write) -> Result<()> {
    let invalid = tr("Invalid client archive", "客户端压缩包无效");
    let mut archive = zip::ZipArchive::new(io::Cursor::new(data))?;
    ensure!(archive.len() <= 32, invalid);
    let mut found = false;
    for i in 0..archive.len() {
        let file = archive.by_index(i)?;
        ensure!(file.is_file(), invalid);
        if file.name_raw() == entry.as_bytes() {
            ensure!(!found, invalid);
            let size = file.size();
            copy_binary(file, size, output)?;
            found = true;
        }
    }
    ensure!(found, invalid);
    Ok(())
}

pub async fn command(check: bool, yes: bool) -> Result<()> {
    let client = github()?;
    let Some(candidate) = latest(&client, CURRENT).await? else {
        println!("{}", tr("Already up to date", "已是最新版本"));
        return Ok(());
    };
    if check {
        println!(
            "{}",
            trf!(
                "Update available · {}",
                "有可用更新 · {}",
                candidate.version
            )
        );
        return Ok(());
    }
    let package = candidate
        .download(&client, std::env::current_exe()?.canonicalize()?)
        .await?;
    for line in package.details() {
        println!("{line}");
    }
    if !yes {
        ensure!(
            io::stdin().is_terminal(),
            tr(
                "Use --yes to approve installation without a terminal",
                "非交互安装请使用 --yes 确认"
            )
        );
        let answer = crate::prompt(tr("Install update? [y/N]", "安装更新？[y/N]"))?;
        if !answer.eq_ignore_ascii_case("y") && !answer.eq_ignore_ascii_case("yes") {
            return Ok(());
        }
    }
    package.install().await?;
    println!(
        "{}",
        tr(
            "Update installed. Restart chat.",
            "更新已安装，请重启 chat。"
        )
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(version: &str, contents: &[u8]) -> Result<String> {
        let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
        Ok(format!(
            "{}  chat-{version}-{}.{ext}\n",
            sha256(contents),
            platform()?
        ))
    }

    #[test]
    fn only_a_unique_newer_stable_platform_archive_can_be_selected() -> Result<()> {
        let current = Version::parse("1.9.0")?;
        let row = line("1.10.0", b"archive")?;
        let selected = select(row.as_bytes(), &current)?.unwrap();
        selected.verify(b"archive")?;
        assert!(selected.verify(b"ARCHIVE").is_err());
        for v in ["1.9.0", "1.8.9"] {
            assert!(select(line(v, b"old")?.as_bytes(), &current)?.is_none());
        }
        for invalid in [
            row.repeat(2),
            row.replace("chat-", "chatd-"),
            row.replace("chat-", "../chat-"),
            row[1..].to_owned(),
            line("2.0.0-beta.1", b"beta")?,
            line("3.0.0+side", b"build")?,
        ] {
            assert!(select(invalid.as_bytes(), &current).is_err());
        }
        assert!(!valid_header(b"wrong executable"));
        assert!(!github_url(&Url::parse(
            "https://github.com.example.test/a"
        )?));
        assert!(!github_url(&Url::parse("http://github.com/a")?));
        assert!(!github_url(&Url::parse("https://github.com:8443/a")?));
        assert!(github_url(&Url::parse(
            "https://release-assets.githubusercontent.com/a"
        )?));
        Ok(())
    }

    #[cfg(unix)]
    fn pack_archive(entry: &str, bytes: &[u8]) -> Result<Vec<u8>> {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, entry, bytes)?;
        Ok(tar.into_inner()?.finish()?)
    }

    #[cfg(windows)]
    fn pack_archive(entry: &str, bytes: &[u8]) -> Result<Vec<u8>> {
        let mut archive = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        archive.start_file(entry, zip::write::SimpleFileOptions::default())?;
        archive.write_all(bytes)?;
        Ok(archive.finish()?.into_inner())
    }

    #[test]
    fn extraction_and_failed_install_preserve_the_original() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("chat");
        fs::write(&target, b"previous")?;
        let entry = format!(
            "chat-3.0.0-{}/chat{}",
            platform()?,
            std::env::consts::EXE_SUFFIX
        );
        let mut bytes = vec![0; 4096];
        fs::File::open(std::env::current_exe()?)?.read_exact(&mut bytes)?;
        let package = |entry, data: &[u8]| -> Result<Package> {
            let archive = pack_archive(entry, data)?;
            let candidate =
                select(line("3.0.0", &archive)?.as_bytes(), &Version::new(1, 0, 0))?.unwrap();
            candidate.verify(&archive)?;
            Ok(Package {
                candidate,
                archive,
                target: target.clone(),
                previous: fs::metadata(&target)?,
            })
        };
        assert!(package("other/chat", &bytes)?.replace().is_err());
        assert!(package(&entry, &[0; 4096])?.replace().is_err());
        assert_eq!(fs::read(&target)?, b"previous");
        let stale = package(&entry, &bytes)?;
        fs::write(&target, b"concurrently replaced")?;
        assert!(stale.replace().is_err());
        assert_eq!(fs::read(&target)?, b"concurrently replaced");
        package(&entry, &bytes)?.replace()?;
        assert_eq!(fs::read(target)?, bytes);
        Ok(())
    }

    #[tokio::test]
    #[ignore = "downloads the current public client archive to a disposable directory"]
    async fn public_archive() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("temporary-client");
        fs::write(&target, b"unchanged")?;
        let client = github()?;
        let candidate = latest(&client, "0.0.0").await?.context("no release")?;
        let package = candidate.download(&client, target.clone()).await?;
        assert_eq!(fs::read(&target)?, b"unchanged");
        eprintln!("Verified {}", package.candidate.archive);
        package.install().await?;
        let mut header = [0; 4096];
        fs::File::open(&target)?.read_exact(&mut header)?;
        assert!(valid_header(&header));
        Ok(())
    }
}
