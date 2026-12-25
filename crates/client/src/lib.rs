//! Stateful client shared by the CLI and TUI.
mod account;
mod attachments;
mod cache;
pub use attachments::{FileKind, ORIGINAL_LIMIT, Original, Progress, StagedFile, decode_image};
pub use cache::CacheUsage;
mod network;
mod profiles;
mod send;
mod session;
pub use send::{Checked, Draft, Publication};
mod store;
mod sync;
pub use sync::{SyncBatch, Synced};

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
                .filter(|(n, user)| *user != self.user() && !self.recalled(*n))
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
    pub fn recalled(&self, position: u64) -> bool {
        self.state
            .timeline
            .as_ref()
            .is_some_and(|t| t.recalled.contains(&position))
    }

    pub fn read_by_peer(&self, position: u64) -> bool {
        self.state
            .timeline
            .as_ref()
            .and_then(|t| t.read_by_peer.as_ref())
            .is_some_and(|set| set.contains(&position))
    }

    pub fn position(&self, id: Id) -> Option<u64> {
        self.state.timeline.as_ref()?.positions.get(&id).copied()
    }

    fn sender(&self, room: Id, position: u64) -> Option<Id> {
        let entries = self.state.index.get(&room)?;
        let i = entries.binary_search_by_key(&position, |e| e.0).ok()?;
        Some(entries[i].1)
    }

    /// Resolve only an earlier, locally delivered message in this room.
    pub fn quoted(&self, reply: &Line) -> Result<Option<Line>> {
        let Some(id) = reply.reply_to else {
            return Ok(None);
        };
        let Some(pos) = self.position(id).filter(|p| *p < reply.position) else {
            return Ok(None);
        };
        let Some(sender) = self.sender(reply.room, pos) else {
            return Ok(None);
        };
        let target = self.read_indexed(reply.room, pos, sender)?;
        ensure!(target.id == id, "history index mismatch");
        Ok(Some(target))
    }

    pub fn message(&self, room: Id, position: u64) -> Result<Line> {
        let sender = self
            .sender(room, position)
            .context("unknown message position in this room")?;
        self.read_indexed(room, position, sender)
    }

    fn read_indexed(&self, room: Id, position: u64, sender: Id) -> Result<Line> {
        let mut line = self.store.read_line(&self.storage_key, position)?;
        ensure!(
            line.position == position
                && line.room == room
                && line.user == sender
                && self.position(line.id) == Some(position),
            "history index mismatch"
        );
        if self.recalled(position) {
            line.content = message::Content::recall(line.id);
            line.reply_to = None;
        }
        Ok(line)
    }

    pub fn last_position(&self, room: Id) -> Option<u64> {
        self.state.index.get(&room)?.last().map(|e| e.0)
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
            .map(|&(position, user)| self.read_indexed(room, position, user))
            .collect()
    }
}
pub use account::Setup;

#[cfg(test)]
mod live_capacity;
