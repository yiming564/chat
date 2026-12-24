//! Stateful client shared by the CLI and TUI.
mod account;
mod attachments;
pub use attachments::{FileKind, ORIGINAL_LIMIT, Original, Progress, decode_image};
mod network;
mod profiles;
mod send;
mod store;
mod sync;

use anyhow::{Context, Result, ensure};
use chat_protocol::{crypto::*, identity::*, room::*, *};
use std::{collections::BTreeMap, path::Path};
use store::{Header, State, Store, local_key};

pub use network::{Api, HttpError, Notification, Transport};
pub use profiles::{ProfileInfo, profile_path, profiles, select_profile};
pub use store::{Contact, Conversation, Line};

pub struct Client {
    api: Api,
    progress: tokio::sync::watch::Sender<Option<Progress>>,
    store: Store,
    storage_key: Secret,
    header: Header,
    state: State,
}

impl Client {
    /// Open locally, including when offline. A password changed elsewhere
    /// requires fetching the newer slot once before the cache can unlock.
    pub async fn open(dir: &Path, password: &[u8], ca: Option<&Path>) -> Result<Self> {
        Self::unlock(dir, password, ca, true).await
    }

    /// An explicit offline read must not issue an account challenge, even after a failed unlock.
    pub async fn open_offline(dir: &Path, password: &[u8], ca: Option<&Path>) -> Result<Self> {
        Self::unlock(dir, password, ca, false).await
    }

    async fn unlock(
        dir: &Path,
        password: &[u8],
        ca: Option<&Path>,
        allow_refresh: bool,
    ) -> Result<Self> {
        let store = Store::lock(dir, false)?;
        let (mut header, sealed) = store.load()?;
        let transport = Transport::new(&header.server, ca)?;
        let slot = &header.slot;
        let mut newer = None;
        let master = match slot.open(&slot.kdf.derive(password)?) {
            Ok(master) => master,
            Err(e) if !allow_refresh => {
                return Err(e.context("could not unlock the local password slot"));
            }
            Err(_) => {
                let (_, vault, unlock) = transport
                    .unlock(&header.username, password)
                    .await
                    .context("unable to unlock this profile")?;
                ensure!(
                    vault.body.identity.id == slot.kdf.account,
                    "account changed"
                );
                let master = vault.body.slot.open(&unlock)?;
                newer = Some(vault.body);
                master
            }
        };
        let storage_key = local_key(&master, &header);
        let state: State = storage_key.open(&tagged("local-state", &header), &sealed)?;
        ensure!(state.keys.id == header.device, "profile mismatch");
        if let Some(vault) = newer {
            ensure!(
                state
                    .contacts
                    .get(&header.slot.kdf.account)
                    .is_some_and(|c| c.directory.identity == vault.identity),
                "account identity changed"
            );
            header.slot = vault.slot;
            store.save(&header, &storage_key, &state)?;
        }
        let api = Api::device(transport, &state.keys, &header.slot.kdf);
        Ok(Self {
            api,
            progress: tokio::sync::watch::channel(None).0,
            store,
            storage_key,
            header,
            state,
        })
    }

    fn save(&self) -> Result<()> {
        self.store
            .save(&self.header, &self.storage_key, &self.state)
    }
    pub fn api(&self) -> &Api {
        &self.api
    }
    pub fn user(&self) -> Id {
        self.header.slot.kdf.account
    }
    pub fn device(&self) -> Id {
        self.state.keys.id
    }
    pub fn username(&self) -> &str {
        &self.header.username
    }
    pub fn server(&self) -> &str {
        &self.header.server
    }
    pub fn contacts(&self) -> &BTreeMap<Id, Contact> {
        &self.state.contacts
    }
    pub fn contact(&self, id: Id) -> Result<&Contact> {
        self.state.contacts.get(&id).context("unknown account")
    }
    pub fn me(&self) -> Result<&Contact> {
        self.contact(self.user())
    }
    pub fn rooms(&self) -> &BTreeMap<Id, Conversation> {
        &self.state.rooms
    }
    pub fn room(&self, id: Id) -> Result<&Room> {
        Ok(&self.state.rooms.get(&id).context("unknown room")?.room)
    }
    pub fn actor(&self) -> Result<Actor> {
        Ok(Actor {
            user: self.user(),
            device: self.device(),
            head: self.me()?.directory.head()?,
        })
    }
    pub fn handle(&self, id: Id) -> String {
        self.contacts()
            .get(&id)
            .map(|c| format!("@{}", c.name()))
            .unwrap_or_else(|| id.to_string())
    }
    pub fn title(&self, room: &Room) -> String {
        if room.kind == RoomType::Direct {
            if let Some(id) = room.recipients().keys().find(|&&id| id != self.user())
                && let Some(c) = self.contacts().get(id)
            {
                return format!("{} @{}", c.display(), c.name());
            }
            return "Private conversation".into();
        }
        room.title.clone()
    }
    pub fn unread(&self, room: Id) -> usize {
        let read = self.rooms().get(&room).map_or(0, |r| r.read);
        self.state.index.get(&room).map_or(0, |lines| {
            lines
                .iter()
                .rev()
                .take_while(|(n, _)| *n > read)
                .filter(|(_, user)| *user != self.user())
                .count()
        })
    }
    pub fn mark_read(&mut self, room: Id) -> Result<()> {
        let view = self.state.rooms.get_mut(&room).context("unknown room")?;
        if view.read != self.state.cursor {
            view.read = self.state.cursor;
            self.save()?;
        }
        Ok(())
    }
    pub fn history_len(&self, room: Id) -> usize {
        self.state.index.get(&room).map_or(0, Vec::len)
    }
    pub fn history(&self, room: Id, offset: usize, limit: usize) -> Result<Vec<Line>> {
        self.room(room)?;
        let Some(index) = self.state.index.get(&room) else {
            return Ok(Vec::new());
        };
        let end = index.len().saturating_sub(offset);
        index[end.saturating_sub(limit)..end]
            .iter()
            .map(|(position, user)| {
                let line = self.store.read_line(&self.storage_key, *position)?;
                ensure!(
                    line.position == *position && line.room == room && line.user == *user,
                    "history index mismatch"
                );
                Ok(line)
            })
            .collect()
    }
}
pub use account::Setup;

#[cfg(test)]
mod live_capacity;
