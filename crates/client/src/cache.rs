//! A disposable, per-profile cache of the same length-prefixed ciphertext
//! used by the resumable upload spool. Neither paths nor names come from senders.
use anyhow::{Result, ensure};
use chat_protocol::Id;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::SystemTime,
};
use tempfile::NamedTempFile;
use tokio::sync::Mutex as Gate;

const MIB: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 2048;

// Windows needs write access on the handle to refresh its modification time.
// A read-only copy is still usable even if the timestamp cannot be refreshed.
fn open_entry(path: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    if let Ok(file) = File::options().read(true).write(true).open(path) {
        return Ok(file);
    }
    File::open(path)
}

#[derive(Default)]
pub struct CacheUsage {
    pub files: usize,
    pub bytes: u64,
    pub limit: u64,
}

pub(crate) struct Cache {
    directory: PathBuf,
    limit: u64,
    // A preview and a simultaneous Save As share the first successful fetch.
    // Removing a gate also prevents republishing after a recall or clear.
    gates: Mutex<BTreeMap<Id, Weak<Gate<()>>>>,
}

pub(crate) struct Entry {
    pub cache: Arc<Cache>,
    pub gate: Arc<Gate<()>>,
}

impl Cache {
    pub fn new(profile: &Path) -> Arc<Self> {
        let limit = std::env::var("CHAT_CACHE_MIB")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(2048);
        let cache = Arc::new(Self {
            directory: profile.join("attachments"),
            limit: limit.saturating_mul(MIB),
            gates: Mutex::default(),
        });
        // The exclusive profile lock means partial downloads can only be
        // leftovers from a previous process. Keep the upload spool separate.
        let _ = cache.scan(cache.limit, true);
        cache
    }

    fn path(&self, id: Id) -> PathBuf {
        self.directory.join(format!("{id}.vault"))
    }

    fn directory(&self) -> Result<()> {
        if !self.directory.try_exists()? {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            if let Err(e) = builder.create(&self.directory)
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(e.into());
            }
        }
        ensure!(
            fs::symlink_metadata(&self.directory)?.is_dir(),
            "invalid attachment cache"
        );
        Ok(())
    }

    pub fn entry(self: &Arc<Self>, id: Id) -> Entry {
        Entry {
            cache: self.clone(),
            gate: self.gate(id),
        }
    }

    fn gate(&self, id: Id) -> Arc<Gate<()>> {
        let mut gates = self.gates.lock().unwrap();
        if let Some(gate) = gates.get(&id).and_then(Weak::upgrade) {
            return gate;
        }
        gates.retain(|_, g| g.strong_count() > 0);
        let gate = Arc::new(Gate::new(()));
        gates.insert(id, Arc::downgrade(&gate));
        gate
    }

    pub fn remove(&self, id: Id) {
        let mut gates = self.gates.lock().unwrap();
        gates.remove(&id);
        self.discard(id);
    }

    pub fn discard(&self, id: Id) {
        if fs::symlink_metadata(&self.directory).is_ok_and(|meta| meta.is_dir()) {
            let _ = fs::remove_file(self.path(id));
        }
    }

    pub fn open(&self, id: Id) -> Option<File> {
        if self.limit == 0 || !fs::symlink_metadata(&self.directory).ok()?.is_dir() {
            return None;
        }
        let path = self.path(id);
        let meta = fs::symlink_metadata(&path).ok()?;
        (meta.is_file() && meta.len() <= self.limit)
            .then(|| open_entry(&path).ok())
            .flatten()
    }

    pub fn stage(&self, size: u64) -> Option<NamedTempFile> {
        if size >= self.limit {
            return None;
        }
        self.directory().ok()?;
        tempfile::Builder::new()
            .prefix(".part-")
            .tempfile_in(&self.directory)
            .ok()
    }

    /// Best effort. Never lose a successful download or upload to cache I/O.
    pub fn publish(&self, id: Id, source: &Path, gate: Option<&Arc<Gate<()>>>) -> Result<()> {
        if self.limit == 0 || fs::symlink_metadata(source)?.len() > self.limit {
            return Ok(());
        }
        self.directory()?;
        let gates = self.gates.lock().unwrap();
        if let Some(gate) = gate
            && !gates
                .get(&id)
                .is_some_and(|g| g.ptr_eq(&Arc::downgrade(gate)))
        {
            return Ok(());
        }
        let path = self.path(id);
        fs::rename(source, &path)?;
        if let Ok(file) = open_entry(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        self.scan(self.limit, false)?;
        Ok(())
    }

    pub fn usage(&self, clear: bool) -> Result<CacheUsage> {
        let mut gates = self.gates.lock().unwrap();
        if clear {
            gates.clear();
        }
        self.scan(if clear { 0 } else { self.limit }, false)
    }

    fn scan(&self, limit: u64, startup: bool) -> Result<CacheUsage> {
        let mut usage = CacheUsage {
            limit: self.limit,
            ..Default::default()
        };
        if !self.directory.try_exists()? {
            return Ok(usage);
        }
        self.directory()?;
        let mut files = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let path = entry.path();
            if startup && entry.file_name().to_string_lossy().starts_with(".part-") {
                let _ = fs::remove_file(path);
                continue;
            }
            if path.extension().is_none_or(|s| s != "vault")
                || path
                    .file_stem()
                    .and_then(|s| s.to_str()?.parse::<Id>().ok())
                    .is_none()
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            let meta = entry.metadata()?;
            files.push((meta.modified()?, path, meta.len()));
        }
        files.sort_unstable();
        for (_, path, bytes) in files.into_iter().rev() {
            if limit == 0 || usage.files >= MAX_ENTRIES || usage.bytes.saturating_add(bytes) > limit
            {
                fs::remove_file(path)?;
            } else {
                usage.files += 1;
                usage.bytes += bytes;
            }
        }
        Ok(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn evicts_oldest_and_does_not_republish_after_recall_or_clear() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut cache = Cache::new(root.path());
        Arc::get_mut(&mut cache).unwrap().limit = 16;
        let (a, b, c) = (Id::new(), Id::new(), Id::new());
        let publish = |id, gate| -> Result<()> {
            let file = root.path().join("upload");
            fs::write(&file, [0; 8])?;
            cache.publish(id, &file, gate)
        };
        publish(a, None)?;
        publish(b, None)?;
        cache.open(b).unwrap().set_modified(UNIX_EPOCH)?;
        publish(c, None)?;
        assert!(cache.open(a).is_some() && cache.open(c).is_some());
        assert!(cache.open(b).is_none());
        let other = cache.gate(a);
        assert!(Arc::ptr_eq(&other, &cache.gate(a)));
        cache.remove(a);
        publish(a, Some(&other))?;
        assert!(cache.open(a).is_none());
        let gate = cache.gate(c);
        cache.usage(true)?;
        publish(c, Some(&gate))?;
        assert_eq!(cache.usage(false)?.files, 0);
        Ok(())
    }
}
