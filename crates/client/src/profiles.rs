//! Each server and exact username gets its own independently locked device.
//! Discovery reads the existing public header. No second account index or
//! persistent default login is needed, even with multiple processes.
use crate::{
    Client,
    network::origin,
    store::{Header, Store, sync_dir},
};
use anyhow::{Result, ensure};
use chat_protocol::{Id, crypto::hash, format_bytes, username};
use minicbor::Decoder;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileInfo {
    pub username: String,
    pub server: String,
    pub directory: PathBuf,
    pub device: Id,
}

fn read_profile(dir: &Path) -> Result<ProfileInfo> {
    let mut data = vec![];
    fs::File::open(dir.join("device.vault"))?
        .take(16384)
        .read_to_end(&mut data)?;
    let mut decoder = Decoder::new(&data);
    ensure!(decoder.array()? == Some(2), "invalid profile");
    let header: Header = decoder.decode()?;
    header.validate()?;
    username(&header.username)?;
    Ok(ProfileInfo {
        server: origin(&header.server)?.to_string(),
        username: header.username,
        directory: dir.to_owned(),
        device: header.device,
    })
}

impl ProfileInfo {
    /// Do not follow a substituted directory or change a replacement login
    /// that appeared while confirmation was open.
    fn checked(&self, root: &Path) -> Result<Store> {
        let path = profile_path(root, &self.server, &self.username)?;
        ensure!(
            path == self.directory && fs::symlink_metadata(&path)?.is_dir(),
            "profile changed"
        );
        let lock = Store::lock(&path, false)?;
        ensure!(read_profile(&path)? == *self, "profile changed");
        Ok(lock)
    }

    pub fn remembered(&self) -> bool {
        Store::remembered(&self.directory)
    }

    pub fn lock(&self, root: &Path) -> Result<()> {
        self.checked(root)?.forget()
    }

    pub fn cache(&self, root: &Path, clear: bool) -> Result<crate::CacheUsage> {
        self.checked(root)?.cache.usage(clear)
    }

    pub fn logout(&self, root: &Path) -> Result<()> {
        let lock = self.checked(root)?;
        // Move the entire managed profile out of discovery before releasing
        // its lock. A concurrent new login gets a fresh directory.
        let accounts = root.join("accounts");
        let trash = tempfile::Builder::new()
            .prefix(".logout-")
            .tempdir_in(&accounts)?;
        fs::rename(&self.directory, trash.path().join("profile"))?;
        drop(lock);
        trash.close()?;
        sync_dir(&accounts)?;
        Ok(())
    }
}

impl Client {
    pub fn profile(&self) -> ProfileInfo {
        ProfileInfo {
            username: self.username().to_owned(),
            server: self.server().to_owned(),
            directory: self.store.directory().to_owned(),
            device: self.device(),
        }
    }
}

pub fn profiles(root: &Path) -> Result<Vec<ProfileInfo>> {
    let mut profiles = vec![];
    let accounts = root.join("accounts");
    if accounts.is_dir() {
        for entry in fs::read_dir(accounts)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() && entry.path().join("device.vault").is_file() {
                profiles.push(read_profile(&entry.path())?);
            }
        }
    }
    profiles.sort_by(|a, b| (&a.username, &a.server).cmp(&(&b.username, &b.server)));
    Ok(profiles)
}

pub fn select_profile(
    profiles: &[ProfileInfo],
    server: Option<&str>,
    name: Option<&str>,
) -> Result<Option<ProfileInfo>> {
    let server = server.map(origin).transpose()?;
    let mut matching = profiles.iter().filter(|p| {
        server.as_ref().is_none_or(|s| s.as_str() == p.server)
            && name.is_none_or(|n| n == p.username)
    });
    let first = matching.next();
    ensure!(
        matching.next().is_none(),
        "multiple accounts. Use chat accounts, --account USER and --server ORIGIN"
    );
    Ok(first.cloned())
}

pub fn profile_path(root: &Path, server: &str, name: &str) -> Result<PathBuf> {
    username(name)?;
    let server = origin(server)?;
    let digest = hash("local-profile", (server.as_str(), name));
    Ok(root.join("accounts").join(format_bytes(&digest[..32])))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_names_and_canonical_origins() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = |server, name| profile_path(dir.path(), server, name);
        let a = path("https://EXAMPLE.org:443", "May")?;
        assert_eq!(a, path("https://example.org/", "May")?);
        assert_ne!(a, path("https://example.org", "may")?);
        assert_ne!(a, path("https://two.example.org", "May")?);
        assert!(path("https://example.org", "../escape").is_err());
        assert!(path("http://example.org", "May").is_err());
        Ok(())
    }
}
