use super::*;
use crate::{account::refresh, store::Outbox};
use chat_protocol::{api::Call, message::*, proof::Part, ratchet::Ratchets};
use futures_util::{StreamExt, TryStreamExt, stream};

/// Plaintext inputs remain local. The checked snapshot is single-use,
/// and is checked again against any intervening local room updates.
pub struct Draft {
    pub(crate) room: Id,
    pub(crate) message: Id,
    pub(crate) content: Content,
    pub(crate) reply: Option<u64>,
    pub(crate) attachment: Option<attachment::Uploaded>,
    pub(crate) read_through: Option<u64>,
}

impl Draft {
    pub fn text(room: Id, message: Id, text: &str, reply: Option<u64>) -> Result<Self> {
        Ok(Self {
            room,
            message,
            content: Content::text(text)?,
            reply,
            attachment: None,
            read_through: None,
        })
    }
}

pub struct Checked {
    draft: Draft,
    head: Hash,
    roster: BTreeMap<Id, Hash>,
    inline: bool,
}

/// Can only be constructed by completing a real request for a durable outbox.
pub struct Publication {
    id: Id,
    result: Result<()>,
}

impl Client {
    async fn distribute(
        &self,
        room: &Room,
        roster: Hash,
    ) -> Result<(Sender, Ratchets, Vec<Part<Parcel>>)> {
        let binding = Binding {
            id: Id::new(),
            room: room.id,
            room_head: room.head,
            actor: self.actor()?,
            roster,
            created: now(),
        };
        let mut distribution = Distribution::new(binding);
        let mut devices = Vec::new();
        for (&user, &identity) in room.recipients().iter() {
            let directory = &self.contact(user)?.directory;
            ensure!(
                hash("identity", &directory.identity) == identity,
                "roster identity mismatch"
            );
            let head = directory.head()?;
            let active = directory.at(head)?.active;
            ensure!(!active.is_empty(), "room member has no receiving device");
            distribution.add_account(user, head, &directory.latest()?.body.archive)?;
            devices.extend(active.into_values().filter(|d| d.id != self.device()));
        }
        let mut sessions = self.state.sessions.stage_sends(room.id, &devices);
        let needs: Vec<_> = devices
            .iter()
            .map(|d| d.id)
            .filter(|&id| sessions.needs_prekey(room.id, id))
            .collect();
        let mut keys = BTreeMap::new();
        // Claims address disjoint devices. Bound the HTTP window and
        // retain the original distribution order for the ratchets.
        let mut pages = stream::iter(needs)
            .chunks(MAX_PAGE)
            .map(|targets| async move {
                let pks: Vec<Signed<Prekey>> = self
                    .api
                    .call(Call::Claim(room.id, targets.to_vec()))
                    .await?;
                ensure!(pks.len() == targets.len(), "incomplete prekey reply");
                Ok::<_, anyhow::Error>((targets, pks))
            })
            .buffer_unordered(4);
        while let Some((targets, pks)) = pages.try_next().await? {
            for key in pks {
                ensure!(
                    targets.contains(&key.body.device)
                        && keys.insert(key.body.device, key).is_none(),
                    "unexpected prekey"
                );
            }
        }
        for device in &devices {
            distribution.add_device(&mut sessions, device, keys.get(&device.id))?;
        }
        let (sender, parts) = distribution.finish(&self.state.keys.key)?;
        Ok((sender, sessions, parts))
    }

    pub async fn send(&mut self, id: Id, text: &str) -> Result<Id> {
        self.send_text(id, text, None).await
    }

    pub async fn send_text(&mut self, room: Id, text: &str, reply: Option<u64>) -> Result<Id> {
        let draft = Draft::text(room, Id::new(), text, reply)?;
        self.sync().await?;
        self.send_draft(draft).await
    }

    /// Only acknowledge rows actually presented by this client. A late
    /// timer must never read past the last rendered message.
    pub fn receipt(&mut self, room: Id, visible: &[Id]) -> Result<Option<Draft>> {
        let view = self.state.rooms.get(&room).context("unknown room")?;
        let mut through = view.read;
        let mut targets = Vec::new();
        for &id in visible.iter().rev().take(MAX_PAGE).rev() {
            if let Some(pos) = self.position(id)
                && pos > through
                && self
                    .sender(room, pos)
                    .is_some_and(|user| user != self.user())
                && !self.recalled(pos)
            {
                targets.push(id);
                through = pos;
            }
        }
        if targets.is_empty() {
            return Ok(None);
        }
        if !view.room.can_send(self.user()) || view.room.members.len() < 2 {
            self.state
                .rooms
                .get_mut(&room)
                .context("unknown room")?
                .read = through;
            self.save()?;
            return Ok(None);
        }
        Ok(Some(Draft {
            room,
            message: Id::new(),
            content: Content::read(&targets)?,
            reply: None,
            attachment: None,
            read_through: Some(through),
        }))
    }

    pub async fn send_read(&mut self, room: Id, visible: &[Id]) -> Result<()> {
        if let Some(draft) = self.receipt(room, visible)? {
            self.send_draft(draft).await?;
        }
        Ok(())
    }

    pub async fn recall(&mut self, room: Id, position: u64) -> Result<()> {
        self.sync().await?;
        let draft = self.recall_draft(room, position)?;
        self.send_draft(draft).await?;
        Ok(())
    }

    pub fn recall_draft(&self, room: Id, position: u64) -> Result<Draft> {
        let target = self.message(room, position)?;
        ensure!(
            target.user == self.user(),
            "you can only recall your own messages"
        );
        Ok(Draft {
            room,
            message: Id::new(),
            content: Content::recall(target.id),
            reply: None,
            attachment: None,
            read_through: None,
        })
    }

    pub(crate) async fn send_draft(&mut self, draft: Draft) -> Result<Id> {
        let uploaded = draft.attachment.is_some();
        let checked = self.check_send(draft)?.await?;
        self.stage_send(checked).await?;
        let publication = self.publish(uploaded).context("missing outbox")?.await;
        self.confirm(publication)
    }

    /// No profile borrow during the round trip. Roster answers are cache
    /// hints only. A changed directory must extend the verified local log.
    pub fn check_send(
        &self,
        draft: Draft,
    ) -> Result<impl Future<Output = Result<Checked>> + Send + 'static> {
        ensure!(
            self.pending().is_none(),
            "message pending. Sync to retry the identical ciphertext"
        );
        let room = self.room(draft.room)?;
        ensure!(
            room.can_send(self.user()),
            "accept this invitation before sending, or choose an active room"
        );
        let mut heads = BTreeMap::new();
        for &user in room.recipients().keys() {
            heads.insert(user, self.contact(user)?.directory.head()?);
        }
        let head = room.head;
        let api = self.api.clone();
        Ok(async move {
            let (roster, inline) = api.roster(draft.room, hash("roster", &heads), head).await?;
            ensure!(
                roster.is_empty() || roster.keys().eq(heads.keys()),
                "room recipients changed. Sync again"
            );
            let roster = if roster.is_empty() { heads } else { roster };
            Ok(Checked {
                draft,
                head,
                roster,
                inline,
            })
        })
    }

    pub async fn stage_send(&mut self, checked: Checked) -> Result<()> {
        let Checked {
            draft,
            head,
            roster,
            inline,
        } = checked;
        let Draft {
            room: id,
            message,
            content,
            reply,
            attachment,
            read_through,
        } = draft;
        ensure!(
            self.pending().is_none(),
            "message pending. Sync to retry the identical ciphertext"
        );
        ensure!(self.room(id)?.head == head, "room changed. Sync again");
        let content = if let Some(pos) = reply {
            let target = self.message(id, pos)?;
            ensure!(!self.recalled(pos), "message already recalled");
            content.replying_to(target.id)?
        } else {
            if let Some(target) = content.recall_target()? {
                ensure!(
                    self.position(target).is_some_and(|p| !self.recalled(p)),
                    "message already recalled"
                );
            }
            content
        };
        let mut changed = Vec::new();
        for (&user, &expected) in &roster {
            if self.contact(user)?.directory.head()? != expected {
                changed.push(user);
            }
        }
        if !changed.is_empty() {
            refresh(&self.api, &mut self.state.contacts, &changed).await?;
            for user in changed {
                ensure!(
                    self.contact(user)?.directory.head()? == roster[&user],
                    "device list changed. Sync again"
                );
            }
        }
        let digest = hash("roster", &roster);
        let room = self.room(id)?;
        let (mut sender, sessions, parts) = match self.state.senders.get(&id) {
            Some(sender) if sender.current(room, digest, now()) => {
                (sender.clone(), None, Vec::new())
            }
            _ => {
                let (sender, sessions, parts) = self.distribute(room, digest).await?;
                (sender, Some(sessions), parts)
            }
        };
        let packet = sender.encrypt(message, now(), &content)?;
        // Atomically replace the resumable transfer with the final signed
        // outbox. Text and read markers never consume a running transfer.
        if attachment.is_some() {
            ensure!(
                self.state
                    .transfer
                    .as_ref()
                    .is_some_and(|t| t.upload.message == message
                        && t.head == head
                        && t.upload.room == id),
                "room changed during upload"
            );
        }
        let transfer = attachment.and_then(|_| self.state.transfer.take());
        let inline = (inline && !parts.is_empty() && parts.len() <= MAX_PAGE).then_some(true);
        self.state.pending = Some(Outbox {
            packet,
            sender,
            sessions,
            parts,
            attachment,
            read_through,
            inline,
        });
        if let Err(e) = self.save() {
            self.state.pending = None;
            if transfer.is_some() {
                self.state.transfer = transfer;
            }
            return Err(e);
        }
        Ok(())
    }

    pub fn pending(&self) -> Option<Id> {
        self.state.pending.as_ref().map(|o| o.packet.body.header.id)
    }

    /// Never re-encrypt after an uncertain acknowledgement. The server
    /// matches message IDs against the exact byte representation.
    pub(crate) async fn flush(&mut self) -> Result<()> {
        if let Some(send) = self.publish(false) {
            self.confirm(send.await)?;
        }
        Ok(())
    }

    pub fn can_receive(&self) -> bool {
        self.state
            .pending
            .as_ref()
            .is_none_or(|item| item.sessions.is_none())
    }

    /// A fresh distribution must commit before receiving another ratchet
    /// control. Ordinary posts can overlap receiving and navigation.
    pub fn publish(
        &self,
        uploaded: bool,
    ) -> Option<impl Future<Output = Publication> + Send + 'static> {
        let item = self.state.pending.as_ref()?;
        let binding = &item.sender.certificate.body.binding;
        let period = binding.id;
        let id = item.packet.body.header.id;
        let api = self.api.clone();
        let upload = item.attachment;
        let resume = upload.filter(|_| !uploaded).map(|file| {
            self.upload(attachment::Upload {
                room: binding.room,
                message: id,
                size: file.size,
            })
        });
        let parts = item.parts.clone();
        let inline = item.inline == Some(true);
        let cert = item
            .sessions
            .is_some()
            .then(|| Box::new(item.sender.certificate.clone()));
        let packet = Box::new(item.packet.clone());
        Some(async move {
            let result = async {
                if let Some(resume) = resume {
                    resume.await?;
                }
                let initial = if inline {
                    Some(parts)
                } else {
                    stream::iter(parts)
                        .chunks(MAX_PAGE)
                        .map(|page| api.submit(Call::Stage(period, page)))
                        .buffer_unordered(4)
                        .try_collect::<Vec<_>>()
                        .await?;
                    None
                };
                api.submit(match upload {
                    Some(file) => Call::PostAttachment(packet, cert, file, initial),
                    None => Call::Post(packet, cert, initial),
                })
                .await
            }
            .await;
            Publication { id, result }
        })
    }

    pub fn confirm(&mut self, publication: Publication) -> Result<Id> {
        let Publication { id, result } = publication;
        let item = self.state.pending.as_ref().context("missing outbox")?;
        ensure!(id == item.packet.body.header.id, "stale publication");
        let room = item.sender.certificate.body.binding.room;
        let upload = item.attachment;
        if let Err(e) = result {
            if e.downcast_ref::<HttpError>()
                .is_some_and(|e| matches!(e.status, 400 | 403 | 409))
            {
                self.state.pending = None;
                self.state.senders.remove(&room);
                self.save()?;
                if upload.is_some() {
                    self.clear_spool(id);
                }
                return Err(e.context("send rejected. Synchronize and send again"));
            }
            return Err(e.context(format!(
                "message {id} pending. Sync to retry the identical ciphertext"
            )));
        }
        let item = self.state.pending.take().context("missing outbox")?;
        if let Some(pairs) = item.sessions {
            self.state.sessions.commit_sends(pairs);
        }
        self.state.senders.insert(room, item.sender);
        if let Some(through) = item.read_through
            && let Some(view) = self.state.rooms.get_mut(&room)
        {
            view.read = view.read.max(through);
        }
        self.save()?;
        if upload.is_some() {
            self.clear_spool(id);
        }
        Ok(id)
    }
}
