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
        master: Secret,
        slot: PasswordSlot,
        mut state: State,
        contact: Contact,
    ) -> Result<Client> {
        let header = Header {
            version: 1,
            server: self.transport.server().to_owned(),
            username: self.username.to_owned(),
            device: state.keys.id,
            slot,
        };
        state.contacts.insert(header.slot.kdf.account, contact);
        let storage_key = local_key(&master, &header);
        let api = Api::device(self.transport, &state.keys, &header.slot.kdf);
        let client = Client {
            api,
            store,
            header,
            storage_key,
            state,
        };
        client.save()?;
        Ok(client)
    }

    pub async fn activate(self, code: &str, display: &str) -> Result<Client> {
        let store = Store::lock(self.directory, true)?;
        let (account, secret) = code
            .trim()
            .split_once('.')
            .context("invalid activation code")?;
        let id = account.parse()?;
        let token: [u8; 32] = parse_bytes(secret)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid activation code"))?;
        label(display)?;
        let (identity, root) = Root::generate(id, self.username)?;
        let master = Secret::random();
        let vault = Vault::create(identity.clone(), self.password, &master, &root)?;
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
            pairing: None,
        };
        let slot = vault.body.slot.clone();
        let request = Activation {
            code: token.into(),
            vault,
            change,
            profile: profile.clone(),
        };
        self.transport
            .request::<()>(&Call::Activate(Box::new(request)), None)
            .await?;
        self.finish(
            store,
            master,
            slot,
            state,
            Contact {
                directory,
                profile,
                verified: true,
            },
        )
    }

    /// Linking never imports a session from another device. Recovery resets
    /// the device roster and requires a signature from the decrypted root.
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
        if recover {
            let root = v.root(&master)?;
            let latest = contact.directory.latest()?;
            let grant: Part<Grant> = api.call(Call::Grant(latest.digest())).await?;
            let old = latest.unlock(&root.recovery, None, &grant)?;
            let (record, grants, key) =
                contact
                    .directory
                    .rotate(Change::Reset(device), None, &root.key, Some(&old))?;
            let update = Update {
                record: record.clone(),
                batch: Id::new(),
                grants,
                fallback: Some(fallback),
                pairing: None,
            };
            api.submit(Call::Update(Box::new(update))).await?;
            contact.directory.log.push(record);
            state.archives = contact.directory.history_keys(key)?;
        } else {
            let pair = Signed::new(
                "pair",
                Pair {
                    account: hash("identity", &v.identity),
                    device,
                    fallback,
                    expires: now() + PAIR_TTL,
                },
                &state.keys.key,
            )?;
            api.submit(Call::Pair(Box::new(pair.clone()))).await?;
            state.pair = Some(pair);
        }
        self.finish(store, master, v.slot, state, contact)
    }
}

fn new_device() -> Result<(State, Signed<Prekey>)> {
    let keys = LocalKeys::fresh();
    let (fallback, private) = issue(&keys, true)?;
    let prekeys = Prekeys::from([(fallback.body.id, private)]);
    Ok((State::new(keys, prekeys), fallback))
}

impl Client {
    pub fn pairing_code(&self) -> Option<String> {
        self.state.pair.as_ref().map(Signed::<Pair>::code)
    }

    pub async fn renew_pairing(&mut self, password: &[u8]) -> Result<String> {
        let (api, vault, _) = self.api.transport.unlock(self.username(), password).await?;
        ensure!(
            self.me()?.directory.identity == vault.body.identity,
            "account identity changed"
        );
        let mut pair = self
            .state
            .pair
            .as_ref()
            .context("not awaiting approval")?
            .body
            .clone();
        pair.expires = now() + PAIR_TTL;
        let signed = Signed::new("pair", pair, &self.state.keys.key)?;
        api.submit(Call::Pair(Box::new(signed.clone()))).await?;
        let code = signed.code();
        self.state.pair = Some(signed);
        self.save()?;
        Ok(code)
    }

    pub async fn change_password(&mut self, current: &[u8], next: &[u8]) -> Result<()> {
        let (api, vault, unlock) = self.api.transport.unlock(self.username(), current).await?;
        ensure!(
            vault.body.identity == self.me()?.directory.identity,
            "account identity changed"
        );
        let (updated, _) = vault.rewrap(&unlock, next)?;
        let slot = updated.body.slot.clone();
        api.submit(Call::Rewrap(vault.body.revision, Box::new(updated)))
            .await?;
        self.header.slot = slot;
        self.api = Api::device(
            self.api.transport.clone(),
            &self.state.keys,
            &self.header.slot.kdf,
        );
        self.save()
    }

    pub async fn approve(&mut self, code: &str) -> Result<Id> {
        self.sync().await?;
        let request: Signed<Pair> = self.api.call(Call::GetPair(code.into())).await?;
        request.check(&self.me()?.directory.identity)?;
        ensure!(request.code() == code, "pairing code mismatch");
        let id = request.body.device.id;
        self.update_devices(
            Change::Add(request.body.device),
            Some(request.body.fallback),
            Some(code.to_owned()),
        )
        .await?;
        Ok(id)
    }

    pub async fn revoke(&mut self, id: Id) -> Result<()> {
        self.sync().await?;
        self.update_devices(Change::Revoke(id), None, None).await
    }

    async fn update_devices(
        &mut self,
        change: Change,
        fallback: Option<Signed<Prekey>>,
        pairing: Option<String>,
    ) -> Result<()> {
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
            fallback,
            pairing,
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
        let profile = Profile {
            actor: self.actor()?,
            display,
            serial: self
                .me()?
                .profile
                .body
                .serial
                .checked_add(1)
                .context("profile overflow")?,
        };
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
                if old.is_some_and(|c| {
                    c.profile == page.profile && c.directory.log.len() as u64 == page.total
                }) {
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
