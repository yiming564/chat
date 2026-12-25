use super::*;
use chat_protocol::{
    api::*,
    proof::Part,
    ratchet::{Prekeys, issue},
};

pub struct Setup<'a> {
    pub directory: &'a Path,
    pub transport: Transport,
    pub username: &'a str,
    pub password: &'a [u8],
    pub device_name: String,
}

impl Setup<'_> {
    fn finish(
        self,
        store: Store,
        master: &Secret,
        kdf: Kdf,
        unlock: &Unlock,
        mut state: State,
        contact: Contact,
    ) -> Result<Client> {
        let storage_key = local_key(master, kdf.account, state.keys.id);
        let header = Header {
            version: 2,
            server: self.transport.server().to_owned(),
            username: self.username.to_owned(),
            device: state.keys.id,
            slot: store::LocalSlot::new(state.keys.id, kdf, unlock, &storage_key)?,
        };
        state.contacts.insert(header.slot.kdf.account, contact);
        let api = Api::offline(self.transport);
        let client = Client {
            api,
            progress: tokio::sync::watch::channel(None).0,
            store,
            header,
            storage_key,
            state,
        };
        client.save()?;
        Ok(client)
    }

    pub async fn register(self, ticket: &RegistrationTicket, display: &str) -> Result<Client> {
        let store = Store::lock(self.directory, true)?;
        let id = ticket.account;
        label(display)?;
        let (identity, root) = Root::generate(id, self.username)?;
        let master = Secret::random();
        let (vault, unlock) = Vault::create(identity.clone(), self.password, &master, &root)?;
        let mut directory = Directory::new(identity);
        let (mut state, fallback) = new_device()?;
        let device = state.keys.device(self.device_name.clone())?;
        let (record, grants, archive) =
            directory.rotate(Change::Reset(device), None, &root.key, None)?;
        let head = record.digest();
        let actor = Actor {
            user: id,
            device: state.keys.id,
            head,
        };
        let profile = Signed::new(
            "display-name",
            Profile {
                actor,
                display: display.into(),
                serial: 1,
                avatar: None,
            },
            &state.keys.key,
        )?;
        directory.log.push(record.clone());
        state.archives.insert(head, archive);
        let change = Update {
            record,
            batch: Id::new(),
            grants,
            fallback: Some(fallback),
        };
        let body = vault.body.clone();
        let request = Registration {
            proof: ticket.proof,
            vault,
            change,
            profile: profile.clone(),
        };
        self.transport
            .request::<()>(&Call::Register(Box::new(request)), None)
            .await?;
        let mut client = self.finish(
            store,
            &master,
            body.slot.kdf.clone(),
            &unlock,
            state,
            Contact {
                directory,
                profile,
                verified: true,
            },
        )?;
        client.remember_new(body, unlock, &master).await?;
        Ok(client)
    }

    /// Sign a new device with the account root. Only explicit recovery
    /// resets the other devices. No live session is copied between devices.
    pub async fn enroll(self, recover: bool) -> Result<Client> {
        let store = Store::lock(self.directory, true)?;
        let (api, vault, unlock) = self.transport.unlock(self.username, self.password).await?;
        let v = vault.body;
        let master = v.slot.open(&unlock)?;
        let id = v.identity.id;
        let mut contacts = BTreeMap::new();
        refresh(&api, &mut contacts, &[id]).await?;
        let mut contact = contacts.remove(&id).context("missing account")?;
        ensure!(
            contact.directory.identity == v.identity,
            "conflicting identity"
        );
        contact.verified = true;
        let (mut state, fallback) = new_device()?;
        let device = state.keys.device(self.device_name.clone())?;
        let root = v.root(&master)?;
        let latest = contact.directory.latest()?;
        let grant: Part<Grant> = api.call(Call::Grant(latest.digest())).await?;
        let old = latest.unlock(&root.recovery, None, &grant)?;
        let change = if recover {
            Change::Reset(device)
        } else {
            Change::Add(device)
        };
        let (record, mut grants, key) =
            contact
                .directory
                .rotate(change, None, &root.key, Some(&old))?;
        let batch = Id::new();
        if !recover {
            for page in grants.chunks(MAX_PAGE) {
                api.submit(Call::StageGrants(batch, page.to_vec())).await?;
            }
            grants.clear();
        }
        let update = Update {
            record: record.clone(),
            batch,
            grants,
            fallback: Some(fallback),
        };
        api.submit(Call::Update(Box::new(update))).await?;
        contact.directory.log.push(record);
        state.archives = contact.directory.history_keys(key)?;
        let mut client =
            self.finish(store, &master, v.slot.kdf.clone(), &unlock, state, contact)?;
        client.remember(api, v, unlock, &master).await?;
        Ok(client)
    }
}

fn new_device() -> Result<(State, Signed<Prekey>)> {
    let keys = LocalKeys::fresh();
    let (fallback, private) = issue(&keys, true)?;
    let prekeys = Prekeys::from([(fallback.body.id, private)]);
    Ok((State::new(keys, prekeys), fallback))
}

impl Client {
    pub async fn change_password(&mut self, current: &[u8], next: &[u8]) -> Result<()> {
        let (api, vault, unlock) = self.api.transport.unlock(self.username(), current).await?;
        ensure!(
            vault.body.identity == self.me()?.directory.identity,
            "account identity changed"
        );
        let (updated, master, unlock) = vault.rewrap(&unlock, next)?;
        let body = updated.body.clone();
        api.submit(Call::Rewrap(vault.body.revision, Box::new(updated)))
            .await?;
        self.store.forget()?;
        self.remember_new(body, unlock, &master).await
    }

    pub async fn revoke(&mut self, id: Id) -> Result<()> {
        self.sync().await?;
        let change = Change::Revoke(id);
        let me = self.user();
        let dir = &self.me()?.directory;
        let old = self
            .state
            .archives
            .get(&dir.head()?)
            .context("missing archive key")?;
        let (record, parts, secret) =
            dir.rotate(change, Some(self.device()), &self.state.keys.key, Some(old))?;
        let batch = Id::new();
        for page in parts.chunks(MAX_PAGE) {
            self.api
                .submit(Call::StageGrants(batch, page.to_vec()))
                .await?;
        }
        let update = Update {
            record: record.clone(),
            batch,
            grants: vec![],
            fallback: None,
        };
        self.api.submit(Call::Update(Box::new(update))).await?;
        self.state.archives.insert(record.digest(), secret);
        self.state
            .contacts
            .get_mut(&me)
            .context("missing self")?
            .directory
            .log
            .push(record);
        self.state.senders.clear();
        self.save()
    }

    pub async fn set_display(&mut self, display: String) -> Result<()> {
        label(&display)?;
        self.sync().await?;
        self.update_profile(display, self.me()?.profile.body.avatar.clone())
            .await
    }

    pub async fn set_avatar(&mut self, path: Option<std::path::PathBuf>) -> Result<()> {
        let pixels = if let Some(path) = path {
            Some(tokio::task::spawn_blocking(move || attachments::avatar(&path)).await??)
        } else {
            None
        };
        self.sync().await?;
        self.update_profile(self.me()?.display().to_owned(), pixels)
            .await
    }

    async fn update_profile(&mut self, display: String, avatar: Option<Bytes>) -> Result<()> {
        let current = &self.me()?.profile.body;
        if current.display == display && current.avatar == avatar {
            return Ok(());
        }
        let profile = Profile {
            actor: self.actor()?,
            display,
            avatar,
            serial: current.serial.checked_add(1).context("profile overflow")?,
        };
        profile.validate()?;
        let signed = Signed::new("display-name", profile, &self.state.keys.key)?;
        self.api
            .submit(Call::Profile(Box::new(signed.clone())))
            .await?;
        let user = self.user();
        self.state
            .contacts
            .get_mut(&user)
            .context("missing self")?
            .profile = signed;
        self.save()
    }

    pub async fn lookup(&mut self, name: &str) -> Result<Id> {
        username(name)?;
        let id: Id = self.api.call(Call::Lookup(name.into())).await?;
        ensure!(
            self.contacts()
                .iter()
                .all(|(known, c)| c.name() != name || *known == id),
            "account ID changed for pinned username"
        );
        refresh(&self.api, &mut self.state.contacts, &[id]).await?;
        ensure!(
            self.contact(id)?.name() == name,
            "directory returned the wrong username"
        );
        self.save()?;
        Ok(id)
    }

    pub async fn verify(&mut self, name: &str, fingerprint: &str) -> Result<()> {
        let id = self.lookup(name).await?;
        let contact = self
            .state
            .contacts
            .get_mut(&id)
            .context("unknown contact")?;
        ensure!(contact.fingerprint() == fingerprint, "fingerprint mismatch");
        contact.verified = true;
        self.save()
    }
}

/// Extend only a locally pinned prefix. A server cannot replace a known
/// username, identity, existing event or profile revision.
pub(crate) async fn refresh(
    api: &Api,
    contacts: &mut BTreeMap<Id, Contact>,
    ids: &[Id],
) -> Result<()> {
    for chunk in ids.chunks(MAX_PAGE) {
        let mut partial = BTreeMap::new();
        let mut pending: BTreeMap<Id, u64> = chunk
            .iter()
            .map(|&id| {
                (
                    id,
                    contacts
                        .get(&id)
                        .map_or(0, |c| c.directory.log.len() as u64),
                )
            })
            .collect();
        while !pending.is_empty() {
            let cursors = pending.iter().map(|(id, n)| (*id, *n)).collect();
            let pages: Vec<DirectoryPage> = api.call(Call::Directory(cursors)).await?;
            ensure!(pages.len() == pending.len(), "incomplete directory reply");
            let mut progress = false;
            let mut seen = std::collections::BTreeSet::new();
            for page in pages {
                let id = page.identity.id;
                ensure!(seen.insert(id), "duplicate directory page");
                let pos = *pending.get(&id).context("unsolicited account")?;
                let old = contacts.get(&id);
                if let Some(old) = old {
                    if page.total == old.directory.log.len() as u64 {
                        ensure!(page.head == old.directory.head()?, "device directory fork");
                    }
                    ensure!(
                        old.directory.identity == page.identity,
                        "pinned account identity changed"
                    );
                    ensure!(
                        page.profile.body.serial > old.profile.body.serial
                            || page.profile == old.profile,
                        "conflicting display name revision"
                    );
                } else {
                    ensure!(
                        contacts
                            .values()
                            .all(|c| c.name() != page.identity.username),
                        "pinned username returned with a new account ID"
                    );
                }
                let next = pos + page.records.len() as u64;
                ensure!(
                    next <= page.total && page.total > 0,
                    "directory rolled back"
                );
                progress |= next > pos;
                if next < page.total && next == pos {
                    continue;
                }
                if let Some(contact) = old
                    && contact.directory.log.len() as u64 == page.total
                {
                    // The pinned identity and head already match. Verify a
                    // changed profile against that log without copying it.
                    if contact.profile != page.profile {
                        page.profile.check(&contact.directory)?;
                        contacts.get_mut(&id).context("missing contact")?.profile = page.profile;
                    }
                    pending.remove(&id);
                    progress = true;
                    continue;
                }
                let mut dir = partial.remove(&id).unwrap_or_else(|| {
                    old.map(|c| c.directory.clone())
                        .unwrap_or_else(|| Directory::new(page.identity.clone()))
                });
                ensure!(dir.identity == page.identity, "inconsistent directory");
                dir.log.extend(page.records);
                if next < page.total {
                    partial.insert(id, dir);
                    pending.insert(id, next);
                } else {
                    dir.verify()?;
                    ensure!(page.head == dir.head()?, "device directory head mismatch");
                    page.profile.check(&dir)?;
                    let verified = old.is_some_and(|c| c.verified);
                    contacts.insert(
                        id,
                        Contact {
                            directory: dir,
                            profile: page.profile,
                            verified,
                        },
                    );
                    pending.remove(&id);
                    progress = true;
                }
            }
            ensure!(progress, "stalled directory pagination");
        }
    }
    Ok(())
}
