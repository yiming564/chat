use super::*;
use crate::account::refresh;
use chat_protocol::{api::*, message::*, proof::Part, ratchet::*};
use std::collections::BTreeSet;

use futures_util::{StreamExt, TryStreamExt, stream};

/// A read-only network result. Only the owner of the profile can commit it.
pub struct SyncBatch {
    cursor: u64,
    page: SyncPage,
    profiles: BTreeSet<Id>,
    updates: Vec<Id>,
    materials: BTreeMap<Id, Materials>,
}

pub struct Synced {
    pub more: bool,
    pub changed: bool,
    pub received: usize,
}

impl Client {
    pub async fn sync(&mut self) -> Result<usize> {
        self.flush().await?;
        let mut count = 0;
        loop {
            let batch = self.fetch_sync().await?;
            let result = self.apply_sync(batch).await?;
            count += result.received;
            if !result.more {
                return Ok(count);
            }
        }
    }

    fn visible_contacts(&self) -> BTreeSet<Id> {
        let mut visible = BTreeSet::from([self.user()]);
        for view in self.rooms().values().filter(|view| !view.room.closed) {
            let room = &view.room;
            if room.kind == RoomType::Direct {
                visible.extend(room.recipients().keys().copied());
            } else if room.members.contains_key(&self.user())
                && let Some(rows) = self.state.index.get(&room.id)
            {
                // Refresh the latest speakers without polling 2,000 profiles per room.
                visible.extend(rows.iter().rev().take(12).map(|(_, user)| *user));
            }
        }
        visible
    }

    /// No borrow of the profile survives this call. In particular, a slow
    /// inbox request cannot monopolize the sending ratchet or history.
    pub fn fetch_sync(&self) -> impl Future<Output = Result<SyncBatch>> + Send + 'static {
        let api = self.api.clone();
        let cursor = self.state.cursor;
        let mut users = self.visible_contacts();
        let mut known = BTreeSet::new();
        for (&period, receiver) in &self.state.receivers {
            known.insert(period);
            if users.len() < MAX_PAGE {
                users.insert(receiver.certificate.body.binding.actor.user);
            }
        }
        // Cover first speakers in small groups without fetching every
        // profile in large rooms or adding a second round trip.
        for view in self
            .rooms()
            .values()
            .filter(|v| !v.room.closed && v.room.members.len() <= 16)
        {
            let remaining = MAX_PAGE.saturating_sub(users.len());
            if remaining == 0 {
                break;
            }
            users.extend(view.room.members.keys().copied().take(remaining));
        }
        let serials: BTreeMap<_, _> = users
            .into_iter()
            .take(MAX_PAGE)
            .filter_map(|id| {
                self.contacts()
                    .get(&id)
                    .map(|c| (id, c.profile.body.serial))
            })
            .collect();
        async move {
            let mut page = api
                .call::<SyncPage>(Call::Sync(cursor, serials.keys().copied().collect()))
                .await?;
            ensure!(
                page.rooms.len() <= MAX_PAGE
                    && page.deliveries.len() <= MAX_PAGE
                    && (!page.more || !page.deliveries.is_empty()),
                "invalid synchronization page"
            );
            let updates = check_profiles(&serials, &page.profiles)?;
            let mut missing = vec![];
            let mut materials = BTreeMap::new();
            if let Some(initial) = page.initial.take() {
                let period = initial.certificate.body.binding.id;
                ensure!(
                    page.deliveries
                        .iter()
                        .any(|row| row.packet.body.header.period == period
                            && row.packet.body.header.index == 0),
                    "unsolicited period"
                );
                known.insert(period);
                materials.insert(period, initial);
            }
            for (i, delivery) in page.deliveries.iter().enumerate() {
                ensure!(
                    cursor.checked_add(i as u64 + 1) == Some(delivery.position),
                    "non-contiguous inbox"
                );
                let id = delivery.packet.body.header.period;
                if known.insert(id) {
                    missing.push(id);
                }
            }
            // Network reads may finish in any order. Authentication and
            // ratchet updates below always follow the delivery cursor.
            let additional: Vec<_> = stream::iter(missing).map(|id| {
                let api = &api;
                async move { Ok::<_, anyhow::Error>((id, api.call(Call::Materials(id)).await?)) }
            }).buffer_unordered(4).try_collect().await?;
            materials.extend(additional);
            Ok(SyncBatch {
                cursor,
                page,
                profiles: serials.into_keys().collect(),
                updates,
                materials,
            })
        }
    }

    pub async fn apply_sync(&mut self, batch: SyncBatch) -> Result<Synced> {
        let SyncBatch {
            cursor,
            page,
            profiles,
            mut updates,
            mut materials,
        } = batch;
        ensure!(
            self.can_receive(),
            "resolve the outbox before committing deliveries"
        );
        if cursor != self.state.cursor {
            return Ok(Synced {
                more: true,
                changed: false,
                received: 0,
            });
        }
        let mut changed = self.apply_inventory(page.inventory).await?;
        changed |= self.apply_rooms(Some(page.rooms)).await?;
        let mut visible = self.visible_contacts();
        let mut received = 0;
        if !page.deliveries.is_empty() {
            for delivery in page.deliveries {
                let period = delivery.packet.body.header.period;
                let (author, shown) = self.receive(delivery, materials.remove(&period)).await?;
                visible.insert(author);
                received += usize::from(shown);
            }
            self.save()?;
            changed = true;
        }
        visible.retain(|id| !profiles.contains(id));
        updates.retain(|id| self.contacts()[id].profile.body.serial < page.profiles[id]);
        changed |= self.refresh_profiles(visible, updates).await?;
        Ok(Synced {
            more: page.more,
            changed,
            received,
        })
    }

    /// Reconciliation may need extra pages, grants or signed directories.
    /// Each await point is between complete verified transitions. If an
    /// interactive operation wins, persist the verified prefix and resume
    /// from its cursor. Never cancel an outgoing publication this way.
    pub async fn apply_until<T>(
        &mut self,
        batch: SyncBatch,
        priority: impl Future<Output = T>,
    ) -> Result<(Synced, Option<T>)> {
        let event = tokio::select! {
            biased;
            result = self.apply_sync(batch) => return result.map(|s| (s, None)),
            event = priority => event,
        };
        self.save()?;
        Ok((
            Synced {
                more: true,
                changed: true,
                received: 0,
            },
            Some(event),
        ))
    }

    async fn apply_inventory(&mut self, inventory: Inventory) -> Result<bool> {
        let me = self.user();
        let mut changed = false;
        if inventory.head != self.me()?.directory.head()? {
            refresh(&self.api, &mut self.state.contacts, &[me]).await?;
            let active = self.me()?.directory.verify()?;
            ensure!(
                active.get(self.device())?.key == self.state.keys.key.public()?,
                "device identity changed"
            );
            self.state.senders.clear();
            changed = true;
        }
        let head = self.me()?.directory.head()?;
        if !self.state.archives.contains_key(&head) {
            let grant: Part<Grant> = self.api.call(Call::Grant(head)).await?;
            let directory = &self.me()?.directory;
            let secret = directory.latest()?.unlock(
                &self.state.keys.encryption,
                Some(self.device()),
                &grant,
            )?;
            self.state.archives = directory.history_keys(secret)?;
            changed = true;
        }
        if changed {
            self.save()?;
        }
        if inventory.renew || inventory.count < PREKEY_TARGET as u64 / 2 {
            let mut upload = vec![];
            let needed = PREKEY_TARGET.saturating_sub(inventory.count as usize);
            for fallback in
                std::iter::repeat_n(false, needed).chain(inventory.renew.then_some(true))
            {
                let (public, private) = issue(&self.state.keys, fallback)?;
                self.state.prekeys.insert(public.body.id, private);
                upload.push(public);
            }
            // The private half must outlive even a lost upload response.
            self.save()?;
            self.api.submit(Call::Refill(upload)).await?;
        }
        Ok(changed)
    }

    /// Profile serials are just hints. Changed names and avatars require
    /// a valid signature linked to the locally pinned device directory.
    async fn refresh_profiles(
        &mut self,
        users: BTreeSet<Id>,
        mut changed: Vec<Id>,
    ) -> Result<bool> {
        let ids: Vec<_> = users.into_iter().collect();
        for batch in ids.chunks(MAX_PAGE) {
            let serials = batch
                .iter()
                .map(|&id| Ok((id, self.contact(id)?.profile.body.serial)))
                .collect::<Result<_>>()?;
            let found = self.api.call(Call::Profiles(batch.to_vec())).await?;
            changed.extend(check_profiles(&serials, &found)?);
        }
        if changed.is_empty() {
            return Ok(false);
        }
        refresh(&self.api, &mut self.state.contacts, &changed).await?;
        self.save()?;
        Ok(true)
    }

    pub async fn refresh_members(&mut self, id: Id) -> Result<()> {
        self.sync().await?;
        let room = self.room(id)?;
        let ids = room
            .members
            .keys()
            .chain(room.invitations.keys())
            .copied()
            .collect();
        self.refresh_profiles(ids, Vec::new()).await.map(|_| ())
    }

    pub(crate) async fn refresh_rooms(&mut self) -> Result<()> {
        self.apply_rooms(None).await.map(|_| ())
    }

    async fn apply_rooms(&mut self, mut first: Option<Vec<RoomPage>>) -> Result<bool> {
        let mut after = None;
        let mut changed = false;
        loop {
            let rows = match first.take() {
                Some(rows) => rows,
                None => self.api.call(Call::Rooms(after)).await?,
            };
            for row in &rows {
                ensure!(
                    after.is_none_or(|prev| row.id > prev),
                    "out-of-order room list"
                );
                after = Some(row.id);
                let old = self.state.rooms.get(&row.id);
                if let Some(old) = old {
                    ensure!(row.revision >= old.room.revision, "room rolled back");
                    if row.revision == old.room.revision {
                        ensure!(row.head == old.room.head, "room fork detected");
                        continue;
                    }
                }
                // Stage only new events. Move the working room through each
                // transition and keep the previous signed log intact on error.
                let mut room = old.map(|v| v.room.clone());
                let mut staged = Vec::new();
                while room.as_ref().is_none_or(|r| r.revision < row.revision) {
                    let since = room.as_ref().map_or(0, |r| r.revision);
                    let events: Vec<RoomEvent> = self.api.call(Call::Events(row.id, since)).await?;
                    ensure!(
                        !events.is_empty() && events.len() <= MAX_PAGE,
                        "incomplete room history"
                    );
                    let mut ids = BTreeSet::new();
                    for event in &events {
                        ids.insert(event.body.actor.user);
                        if let Action::Direct(target) | Action::Invite(target) = &event.body.action
                        {
                            ids.insert(target.id);
                        }
                    }
                    refresh(
                        &self.api,
                        &mut self.state.contacts,
                        &ids.into_iter().collect::<Vec<_>>(),
                    )
                    .await?;
                    for signed in events {
                        ensure!(signed.body.room == row.id, "wrong room history");
                        if let Action::Direct(target) | Action::Invite(target) = &signed.body.action
                        {
                            ensure!(
                                *target
                                    == Target::from(&self.contact(target.id)?.directory.identity),
                                "member identity substituted"
                            );
                        }
                        let actor = &self.contact(signed.body.actor.user)?.directory;
                        let next = Room::apply(room, &signed, actor)?;
                        let done = next.revision == row.revision;
                        staged.push(signed);
                        room = Some(next);
                        if done {
                            break;
                        }
                    }
                }
                let room = room.context("missing room")?;
                ensure!(
                    room.revision == row.revision && room.head == row.head,
                    "inconsistent room head"
                );
                if let Some(view) = self.state.rooms.get_mut(&row.id) {
                    view.room = room;
                    view.events.extend(staged);
                } else {
                    self.state.rooms.insert(
                        row.id,
                        Conversation {
                            room,
                            events: staged,
                            read: 0,
                        },
                    );
                }
                self.state.senders.remove(&row.id);
                changed = true;
            }
            if rows.len() < MAX_PAGE {
                break;
            }
        }
        if changed {
            self.save()?;
        }
        Ok(changed)
    }

    /// Replay only public, already authenticated events for a historical
    /// authorization check. Never apply today's roster to old deliveries.
    fn historical_room(&self, id: Id, head: Hash) -> Result<Room> {
        let view = self.rooms().get(&id).context("room not synchronized")?;
        if view.room.head == head {
            return Ok(view.room.clone());
        }
        let mut prior = None;
        for event in &view.events {
            let identity = &self.contact(event.body.actor.user)?.directory.identity;
            let next = Room::transition(prior, event, Target::from(identity))?;
            if next.head == head {
                return Ok(next);
            }
            prior = Some(next);
        }
        anyhow::bail!("room revision unavailable. Synchronize again")
    }

    async fn receive(
        &mut self,
        delivery: Delivery,
        materials: Option<Materials>,
    ) -> Result<(Id, bool)> {
        ensure!(
            self.state.cursor.checked_add(1) == Some(delivery.position),
            "non-contiguous inbox"
        );
        let packet = delivery.packet;
        ensure!(
            self.position(packet.body.header.id).is_none()
                && !self.state.controls.contains(&packet.body.header.id),
            "message already delivered"
        );
        let period = packet.body.header.period;
        let mut staged = None;
        let mut receiver = if let Some(existing) = self.state.receivers.get(&period) {
            existing.clone()
        } else {
            let materials = materials.context("missing period materials")?;
            let b = &materials.certificate.body.binding;
            ensure!(b.id == period, "wrong period certificate");
            let room = match self.historical_room(b.room, b.room_head) {
                Ok(room) => room,
                Err(_) => {
                    self.refresh_rooms().await?;
                    self.historical_room(b.room, b.room_head)?
                }
            };
            ensure!(
                room.kind != RoomType::Direct
                    || self.room(b.room)?.members.contains_key(&self.user()),
                "private request has not been accepted"
            );
            ensure!(
                room.recipients().get(&self.user())
                    == Some(&hash("identity", &self.me()?.directory.identity)),
                "message predates membership"
            );
            if self
                .contact(b.actor.user)?
                .directory
                .at(b.actor.head)
                .is_err()
            {
                refresh(&self.api, &mut self.state.contacts, &[b.actor.user]).await?;
            }
            let source = &self.contact(b.actor.user)?.directory;
            materials.certificate.check(&room, source)?;
            materials.certificate.check_packet(&packet)?;
            let Parcel::Archive { account, head, .. } = &materials.archive.value else {
                anyhow::bail!("missing archive")
            };
            ensure!(*account == self.user(), "wrong account");
            let originally_active = self
                .me()?
                .directory
                .at(*head)?
                .active
                .contains_key(&self.device());
            let live = if originally_active && b.actor.device != self.device() {
                let part = materials.live.context("missing live control")?;
                part.verify(&materials.certificate.body.commitment)?;
                let Parcel::Live(control) = part.value else {
                    anyhow::bail!("invalid live control")
                };
                let (secret, update) = self.state.sessions.prepare_receive(
                    &b.channel(self.device()),
                    &control,
                    &self.state.prekeys,
                )?;
                staged = Some(update);
                Some(secret)
            } else {
                ensure!(materials.live.is_none(), "unexpected live material");
                None
            };
            Receiver::new(
                materials.certificate,
                self.user(),
                self.state
                    .archives
                    .get(head)
                    .context("unknown archive key, sync again")?,
                &materials.archive,
                live,
            )?
        };
        let Opened { content, reply_to } = receiver.decrypt(&packet)?;
        let binding = &receiver.certificate.body.binding;
        let line = Line {
            id: packet.body.header.id,
            room: binding.room,
            user: binding.actor.user,
            position: delivery.position,
            sent: packet.body.header.sent,
            content,
            reply_to,
        };
        self.record(&line)?;
        if let Some(update) = staged {
            update.commit(&mut self.state.sessions, &mut self.state.prekeys);
        }
        if packet.body.header.index == 0 {
            self.state.receivers.retain(|_, r| {
                let old = &r.certificate.body.binding;
                old.room != binding.room || old.actor.device != binding.actor.device
            });
        }
        self.state.receivers.insert(period, receiver);
        self.state.cursor = line.position;
        Ok((line.user, !self.state.controls.contains(&line.id)))
    }

    fn record(&mut self, line: &Line) -> Result<()> {
        if let Some(targets) = line.content.read_targets()? {
            for id in targets {
                // Only earlier, locally authenticated rows of this room count.
                // Another device of ours can advance the local read cursor,
                // but it can never supply the second check for our messages.
                if let Some(pos) = self.position(id)
                    && let Some(author) = self.sender(line.room, pos)
                    && author != line.user
                {
                    if author == self.user() {
                        self.state
                            .timeline
                            .get_or_insert_default()
                            .read_by_peer
                            .get_or_insert_default()
                            .insert(pos);
                    } else if line.user == self.user()
                        && let Some(view) = self.state.rooms.get_mut(&line.room)
                    {
                        view.read = view.read.max(pos);
                    }
                }
            }
            self.state.controls.insert(line.id);
        } else if let Some(target) = line.content.recall_target()? {
            // The author's identity comes from the verified period. Ignore
            // unavailable, cross-room or foreign targets without blocking sync.
            if let Some(position) = self.position(target)
                && self.sender(line.room, position) == Some(line.user)
            {
                self.state
                    .timeline
                    .get_or_insert_default()
                    .recalled
                    .insert(position);
                self.store.cache.remove(target);
            }
            self.state.controls.insert(line.id);
        } else {
            self.store.write_line(&self.storage_key, line)?;
            self.state
                .index
                .entry(line.room)
                .or_default()
                .push((line.position, line.user));
            self.state
                .timeline
                .get_or_insert_default()
                .positions
                .insert(line.id, line.position);
        }
        Ok(())
    }

    pub async fn action(&mut self, room: Option<Id>, action: Action) -> Result<Id> {
        self.sync().await?;
        let previous = room.map(|id| self.room(id).map(|r| r.head)).transpose()?;
        let id = room.unwrap_or_else(Id::new);
        let body = Event {
            room: id,
            actor: self.actor()?,
            previous,
            action,
        };
        let event = Signed::new("room-event", body, &self.state.keys.key)?;
        Room::apply(
            room.map(|id| self.room(id).cloned()).transpose()?,
            &event,
            &self.me()?.directory,
        )?;
        let assigned: Id = self
            .api
            .call(Call::ChangeRoom(Box::new(event.clone())))
            .await?;
        self.refresh_rooms().await?;
        let stored = self
            .rooms()
            .get(&assigned)
            .context("room not returned by service")?;
        if assigned == id {
            ensure!(
                stored.events.contains(&event),
                "server omitted the signed room action"
            );
        } else {
            let Action::Direct(target) = &event.body.action else {
                anyhow::bail!("substituted room ID")
            };
            ensure!(
                stored.room.kind == RoomType::Direct
                    && stored.room.recipients().get(&target.id) == Some(&target.identity)
                    && stored.room.visible(self.user()),
                "wrong private room"
            );
        }
        Ok(assigned)
    }

    pub async fn direct(&mut self, name: &str) -> Result<Id> {
        let id = self.lookup(name).await?;
        let target = Target::from(&self.contact(id)?.directory.identity);
        self.action(None, Action::Direct(target)).await
    }

    pub async fn invite(&mut self, room: Id, name: &str) -> Result<()> {
        let id = self.lookup(name).await?;
        let target = Target::from(&self.contact(id)?.directory.identity);
        self.action(Some(room), Action::Invite(target)).await?;
        Ok(())
    }
}

fn check_profiles(known: &BTreeMap<Id, u64>, found: &BTreeMap<Id, u64>) -> Result<Vec<Id>> {
    ensure!(known.keys().eq(found.keys()), "unexpected profile list");
    let mut changed = Vec::new();
    for (&id, &serial) in found {
        let old = known[&id];
        ensure!(serial >= old, "profile rolled back");
        if serial > old {
            changed.push(id);
        }
    }
    Ok(changed)
}
