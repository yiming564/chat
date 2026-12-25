use anyhow::{Context, Result, ensure};
use chat_protocol::{crypto::*, identity::*, message::*, proof::Part, ratchet::*, room::*, *};
use minicbor::{Decode, Encode};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

fn private_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(dir)?;
    Ok(())
}

// On Unix, persist the directory entry as well as the file contents. Windows
// inherits the profile parent's ACLs and cannot open a directory as a File.
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

#[derive(Clone, Encode, Decode)]
pub struct Contact {
    #[n(0)]
    pub directory: Directory,
    #[n(1)]
    pub profile: Signed<Profile>,
    #[n(2)]
    pub verified: bool,
}

impl Contact {
    pub fn name(&self) -> &str {
        &self.directory.identity.username
    }
    pub fn display(&self) -> &str {
        &self.profile.body.display
    }
    pub fn fingerprint(&self) -> String {
        self.directory.identity.root.fingerprint()
    }
}

#[derive(Clone, Encode, Decode)]
pub struct Conversation {
    #[n(0)]
    pub room: Room,
    #[n(1)]
    pub events: Vec<RoomEvent>,
    #[n(2)]
    pub read: u64,
}

#[derive(Encode, Decode)]
pub struct Outbox {
    #[n(0)]
    pub packet: Packet,
    #[n(1)]
    pub sender: Sender,
    #[n(2)]
    pub sessions: Option<Ratchets>,
    #[n(3)]
    pub parts: Vec<Part<Parcel>>,
    #[n(4)]
    pub attachment: Option<attachment::Uploaded>,
    #[n(5)]
    pub read_through: Option<u64>,
    #[n(6)]
    pub inline: Option<bool>,
}

/// Encrypted as part of the profile before uploading the first chunk.
/// No sender chain index is reserved until the upload is complete.
#[derive(Encode, Decode)]
pub struct Transfer {
    #[n(0)]
    pub upload: attachment::Upload,
    #[n(1)]
    pub head: Hash,
    #[n(2)]
    pub reply: Option<u64>,
    #[n(3)]
    pub content: Content,
    #[n(4)]
    pub file: attachment::Uploaded,
}

#[derive(Clone, Encode, Decode)]
pub struct Line {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub room: Id,
    #[n(2)]
    pub user: Id,
    #[n(3)]
    pub position: u64,
    #[n(4)]
    pub sent: u64,
    #[n(5)]
    pub content: Content,
    #[n(6)]
    pub reply_to: Option<Id>,
}

#[derive(Default, Encode, Decode)]
pub struct Timeline {
    #[n(0)]
    pub positions: BTreeMap<Id, u64>,
    #[n(1)]
    pub recalled: BTreeSet<u64>,
    /// Positions of our own messages read by another account.
    #[n(2)]
    pub read_by_peer: Option<BTreeSet<u64>>,
}

#[derive(Encode, Decode)]
pub struct State {
    #[n(0)]
    pub keys: LocalKeys,
    #[n(1)]
    pub contacts: BTreeMap<Id, Contact>,
    #[n(2)]
    pub rooms: BTreeMap<Id, Conversation>,
    #[n(3)]
    pub prekeys: Prekeys,
    #[n(4)]
    pub archives: BTreeMap<Hash, KemKey>,
    #[n(5)]
    pub sessions: Ratchets,
    #[n(6)]
    pub senders: BTreeMap<Id, Sender>,
    #[n(7)]
    pub receivers: BTreeMap<Id, Receiver>,
    #[n(8)]
    pub cursor: u64,
    #[n(9)]
    pub index: BTreeMap<Id, Vec<(u64, Id)>>,
    #[n(10)]
    pub pending: Option<Outbox>,
    #[n(11)]
    pub controls: BTreeSet<Id>,
    // Absent in 0.3.x profiles where field 11 tracked every message ID.
    #[n(12)]
    pub timeline: Option<Timeline>,
    #[n(13)]
    pub transfer: Option<Transfer>,
}

impl State {
    pub fn new(keys: LocalKeys, prekeys: Prekeys) -> Self {
        Self {
            keys,
            prekeys,
            contacts: BTreeMap::new(),
            rooms: BTreeMap::new(),
            archives: BTreeMap::new(),
            sessions: Ratchets::default(),
            senders: BTreeMap::new(),
            receivers: BTreeMap::new(),
            cursor: 0,
            index: BTreeMap::new(),
            pending: None,
            controls: BTreeSet::new(),
            timeline: Some(Timeline::default()),
            transfer: None,
        }
    }
}

/// Preserve the field numbers of v1's PasswordSlot for authenticated migration.
/// v2 omits the account verifier and wraps only this device's storage key.
#[derive(Clone, Encode, Decode)]
pub struct LocalSlot {
    #[n(0)]
    pub kdf: Kdf,
    #[n(1)]
    legacy_verifier: Option<VerifyKey>,
    #[n(2)]
    wrapped: Sealed,
}

impl LocalSlot {
    pub fn new(device: Id, kdf: Kdf, unlock: &Unlock, storage: &Secret) -> Result<Self> {
        let ad = tagged("offline-storage", (device, &kdf));
        let wrapped = unlock.offline_key(device).seal(&ad, storage)?;
        Ok(Self {
            kdf,
            legacy_verifier: None,
            wrapped,
        })
    }
}

#[derive(Clone, Encode, Decode)]
pub struct Header {
    #[n(0)]
    pub version: u16,
    #[n(1)]
    pub server: String,
    #[n(2)]
    pub username: String,
    #[n(3)]
    pub device: Id,
    #[n(4)]
    pub slot: LocalSlot,
}

impl Header {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(
                (self.version, self.slot.legacy_verifier.is_some()),
                (1, true) | (2, false)
            ),
            "unsupported profile version"
        );
        Ok(())
    }

    pub fn open_storage(&self, unlock: &Unlock) -> Result<Secret> {
        let slot = &self.slot;
        if let Some(verifier) = &slot.legacy_verifier {
            let legacy = PasswordSlot {
                kdf: slot.kdf.clone(),
                verifier: verifier.clone(),
                wrapped: slot.wrapped.clone(),
            };
            let master = legacy.open(unlock)?;
            return Ok(local_key(&master, slot.kdf.account, self.device));
        }
        let ad = tagged("offline-storage", (self.device, &slot.kdf));
        unlock.offline_key(self.device).open(&ad, &slot.wrapped)
    }

    pub fn set_offline(&mut self, kdf: Kdf, unlock: &Unlock, storage: &Secret) -> Result<()> {
        self.slot = LocalSlot::new(self.device, kdf, unlock, storage)?;
        self.version = 2;
        Ok(())
    }
}

#[derive(Encode, Decode)]
struct FileData {
    #[n(0)]
    header: Header,
    #[n(1)]
    state: Sealed,
}

pub struct Store {
    dir: PathBuf,
    pub cache: std::sync::Arc<crate::cache::Cache>,
    _lock: File,
}

impl Store {
    pub fn lock(dir: &Path, create: bool) -> Result<Self> {
        if create {
            private_dir(dir)?;
        }
        ensure!(
            dir.is_dir(),
            "no device at {}. Register or log in first",
            dir.display()
        );
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        let lock = options
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("device.lock"))?;
        lock.try_lock().context("this profile is already open")?;
        let store = Self {
            dir: dir.to_owned(),
            cache: crate::cache::Cache::new(dir),
            _lock: lock,
        };
        if create {
            ensure!(
                !store.path().exists(),
                "use an empty profile directory for a new device"
            );
            private_dir(&dir.join("history"))?;
        }
        Ok(store)
    }

    pub fn directory(&self) -> &Path {
        &self.dir
    }

    pub fn remembered(dir: &Path) -> bool {
        let Ok(meta) = fs::symlink_metadata(dir.join("resume.key")) else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return false;
            }
        }
        meta.is_file() && meta.len() == 32
    }

    pub fn credential(&self) -> Result<Option<Secret>> {
        if !Self::remembered(&self.dir) {
            return Ok(None);
        }
        let mut key = Secret([0; 32]);
        File::open(self.dir.join("resume.key"))?.read_exact(&mut key.0)?;
        Ok(Some(key))
    }

    pub fn remember(&self, key: &Secret) -> Result<()> {
        atomic(&self.dir.join("resume.key"), &key.0)
    }

    pub fn forget(&self) -> Result<()> {
        match fs::remove_file(self.dir.join("resume.key")) {
            Ok(()) => sync_dir(&self.dir)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn path(&self) -> PathBuf {
        self.dir.join("device.vault")
    }
    fn message_path(&self, position: u64) -> PathBuf {
        self.dir
            .join("history")
            .join(format!("{position:020}.vault"))
    }
    pub fn load(&self) -> Result<(Header, Sealed)> {
        let record: FileData =
            unpack(&fs::read(self.path()).context("cannot read encrypted device")?)?;
        record.header.validate()?;
        Ok((record.header, record.state))
    }
    pub fn index_legacy(&self, key: &Secret, state: &mut State) -> Result<()> {
        let mut timeline = Timeline::default();
        for (&room, entries) in &state.index {
            for &(position, sender) in entries {
                let row = self.read_line(key, position)?;
                ensure!(
                    row.position == position
                        && row.room == room
                        && row.user == sender
                        && state.controls.remove(&row.id),
                    "history index mismatch"
                );
                timeline.positions.insert(row.id, position);
            }
        }
        ensure!(state.controls.is_empty(), "incomplete legacy history");
        state.timeline = Some(timeline);
        Ok(())
    }

    pub fn save(&self, header: &Header, key: &Secret, state: &State) -> Result<()> {
        let sealed = key.seal(&tagged("local-state", header), state)?;
        atomic(
            &self.path(),
            &pack(FileData {
                header: header.clone(),
                state: sealed,
            }),
        )
    }
    pub fn write_line(&self, key: &Secret, line: &Line) -> Result<()> {
        let sealed = key.seal(&tagged("history-row", line.position), line)?;
        atomic(&self.message_path(line.position), &pack(sealed))
    }
    pub fn read_line(&self, key: &Secret, position: u64) -> Result<Line> {
        let sealed = unpack(&fs::read(self.message_path(position))?)?;
        key.open(&tagged("history-row", position), &sealed)
    }
}

pub fn local_key(master: &Secret, account: Id, device: Id) -> Secret {
    master.derive("device-storage", (account, device))
}

fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing profile directory")?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    sync_dir(parent)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_offline_unlock_replaces_legacy_master_wrap() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let id = Id::new();
        let (identity, root) = Root::generate(id, "Alice")?;
        let master = Secret::random();
        let (vault, unlock) = Vault::create(identity, b"password", &master, &root)?;
        let state = State::new(LocalKeys::fresh(), Prekeys::new());
        let storage = local_key(&master, id, state.keys.id);
        let legacy = Header {
            version: 1,
            server: "http://127.0.0.1".into(),
            username: "Alice".into(),
            device: state.keys.id,
            slot: unpack(&pack(&vault.body.slot))?,
        };
        Store::lock(dir.path(), true)?.save(&legacy, &storage, &state)?;

        let client = crate::Client::open_offline(dir.path(), b"password", None)?;
        let (header, sealed) = client.store.load()?;
        assert_eq!(header.version, 2);
        let recovered = header.open_storage(&unlock)?;
        assert!(recovered.0 == storage.0);
        let restored: State = recovered.open(&tagged("local-state", &header), &sealed)?;
        assert_eq!(restored.keys.id, legacy.device);
        assert!(client.store.credential()?.is_none());
        let bytes = fs::read(client.store.path())?;
        for secret in [&master.0[..], &storage.0[..], &legacy.slot.wrapped.data[..]] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret));
        }
        Ok(())
    }

    #[test]
    fn exclusive_profile_and_history_integrity() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::lock(dir.path(), true)?;
        assert!(Store::lock(dir.path(), false).is_err());
        let key = Secret::random();
        let line = Line {
            id: Id::new(),
            room: Id::new(),
            user: Id::new(),
            position: 1,
            sent: now(),
            content: Content::text("confidential text")?,
            reply_to: None,
        };
        store.write_line(&key, &line)?;
        assert_eq!(store.read_line(&key, 1)?.id, line.id);
        let bytes = fs::read(store.message_path(1))?;
        assert!(!bytes.windows(12).any(|w| w == b"confidential"));
        fs::write(store.message_path(2), bytes)?;
        assert!(store.read_line(&key, 2).is_err());
        Ok(())
    }
}
