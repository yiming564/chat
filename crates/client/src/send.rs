use super::*;
use crate::{account::refresh, store::Outbox};
use chat_protocol::{api::Call, message::*, proof::Part, ratchet::Ratchets};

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
        for batch in devices.chunks(MAX_PAGE) {
            let targets: Vec<_> = batch
                .iter()
                .map(|d| d.id)
                .filter(|&id| sessions.needs_prekey(room.id, id))
                .collect();
            let mut keys = BTreeMap::new();
            if !targets.is_empty() {
                let pks: Vec<Signed<Prekey>> =
                    self.api.call(Call::Claim(room.id, targets.clone())).await?;
                ensure!(pks.len() == targets.len(), "incomplete prekey reply");
                for key in pks {
                    ensure!(
                        targets.contains(&key.body.device)
                            && keys.insert(key.body.device, key).is_none(),
                        "unexpected prekey"
                    );
                }
            }
            for device in batch {
                distribution.add_device(&mut sessions, device, keys.get(&device.id))?;
            }
        }
        let (sender, parts) = distribution.finish(&self.state.keys.key)?;
        Ok((sender, sessions, parts))
    }

    pub async fn send(&mut self, id: Id, text: &str) -> Result<Id> {
        self.send_text(id, text, None).await
    }

    pub async fn send_text(&mut self, room: Id, text: &str, reply: Option<u64>) -> Result<Id> {
        let content = Content::text(text)?;
        self.sync().await?;
        self.send_content(room, Id::new(), content, reply, None)
            .await
    }

    pub async fn recall(&mut self, room: Id, position: u64) -> Result<()> {
        self.sync().await?;
        let target = self.message(room, position)?;
        ensure!(
            target.user == self.user(),
            "you can only recall your own messages"
        );
        self.send_content(room, Id::new(), Content::recall(target.id), None, None)
            .await?;
        Ok(())
    }

    pub(crate) async fn send_content(
        &mut self,
        id: Id,
        message: Id,
        content: Content,
        reply: Option<u64>,
        prepared: Option<crate::attachments::Prepared>,
    ) -> Result<Id> {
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
        let room = self.room(id)?;
        ensure!(
            room.can_send(self.user()),
            "accept this invitation before sending, or choose an active room"
        );
        let mut heads = BTreeMap::new();
        for &user in room.recipients().keys() {
            heads.insert(user, self.contact(user)?.directory.head()?);
        }
        let mut digest = hash("roster", &heads);
        // Do not download thousands of unchanged signed profiles per message.
        // A changed roster must still extend each locally verified device log.
        let roster: BTreeMap<Id, Hash> = self.api.call(Call::Roster(id, digest)).await?;
        if !roster.is_empty() {
            ensure!(
                roster.keys().eq(heads.keys()),
                "room recipients changed. Sync again"
            );
            let changed: Vec<_> = heads
                .iter()
                .filter_map(|(id, old)| (roster.get(id) != Some(old)).then_some(*id))
                .collect();
            refresh(&self.api, &mut self.state.contacts, &changed).await?;
            for user in changed {
                ensure!(
                    self.contact(user)?.directory.head()? == roster[&user],
                    "device list changed. Sync again"
                );
            }
            digest = hash("roster", &roster);
        }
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
        let attachment = if let Some(prepared) = prepared {
            prepared.temp.persist_noclobber(self.spool(message))?;
            crate::store::sync_dir(self.store.directory())?;
            Some(prepared.file)
        } else {
            None
        };
        self.state.pending = Some(Outbox {
            packet,
            sender,
            sessions,
            parts,
            attachment,
        });
        if let Err(e) = self.save() {
            self.state.pending = None;
            return Err(e);
        }
        self.flush().await?;
        Ok(message)
    }

    pub fn pending(&self) -> Option<Id> {
        self.state.pending.as_ref().map(|o| o.packet.body.header.id)
    }

    /// Never re-encrypt after an uncertain acknowledgement. The server
    /// matches message IDs against the exact byte representation.
    pub(crate) async fn flush(&mut self) -> Result<()> {
        let Some(item) = &self.state.pending else {
            return Ok(());
        };
        let binding = &item.sender.certificate.body.binding;
        let room = binding.room;
        let id = item.packet.body.header.id;
        let upload = item.attachment;
        let result = async {
            if let Some(file) = upload {
                self.upload(attachment::Upload {
                    room,
                    message: id,
                    size: file.size,
                })
                .await?;
            }
            for page in item.parts.chunks(MAX_PAGE) {
                self.api
                    .submit(Call::Stage(binding.id, page.to_vec()))
                    .await?;
            }
            let cert = item
                .sessions
                .is_some()
                .then(|| Box::new(item.sender.certificate.clone()));
            let packet = Box::new(item.packet.clone());
            self.api
                .submit(match upload {
                    Some(file) => Call::PostAttachment(packet, cert, file),
                    None => Call::Post(packet, cert),
                })
                .await
        }
        .await;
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
        self.save()?;
        if upload.is_some() {
            self.clear_spool(id);
        }
        Ok(())
    }
}
