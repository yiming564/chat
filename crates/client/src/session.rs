//! An online session splits the device-specific resume key from the sealed master.
//! The password slot remains independent for explicitly requested offline history.
use super::*;
use chat_protocol::api::{Call, Login, Remember, Token};

fn selector(key: &Secret, device: Id) -> Token {
    key.derive("resume-lookup", device).0.into()
}

fn binding(header: &Header) -> Vec<u8> {
    tagged(
        "resume-master",
        (
            &header.server,
            &header.username,
            header.device,
            &header.slot.kdf,
        ),
    )
}

impl Client {
    fn load(
        store: Store,
        header: Header,
        sealed: Sealed,
        storage_key: Secret,
        transport: Transport,
    ) -> Result<Self> {
        let mut state: State = storage_key.open(&tagged("local-state", &header), &sealed)?;
        ensure!(state.keys.id == header.device, "profile mismatch");
        if state.timeline.is_none() {
            store.index_legacy(&storage_key, &mut state)?;
        }
        Ok(Self {
            api: Api::offline(transport),
            progress: tokio::sync::watch::channel(None).0,
            store,
            storage_key,
            header,
            state,
        })
    }

    /// Do not consult a saved credential or send a challenge, even on failure.
    pub fn open_offline(dir: &Path, password: &[u8], ca: Option<&Path>) -> Result<Self> {
        let store = Store::lock(dir, false)?;
        let (header, sealed) = store.load()?;
        let transport = Transport::new(&header.server, ca)?;
        let unlock = header.slot.kdf.derive(password)?;
        let storage = header
            .open_storage(&unlock)
            .context("could not unlock the local password slot")?;
        let mut client = Self::load(store, header, sealed, storage, transport)?;
        let kdf = client.header.slot.kdf.clone();
        client.update_offline(kdf, &unlock)?;
        Ok(client)
    }

    /// An explicit login proves the current password and starts a fresh deadline.
    pub async fn login(dir: &Path, password: &[u8], ca: Option<&Path>) -> Result<Self> {
        let store = Store::lock(dir, false)?;
        let (header, sealed) = store.load()?;
        let transport = Transport::new(&header.server, ca)?;
        let (api, vault, unlock) = transport.unlock(&header.username, password).await?;
        let master = vault.body.slot.open(&unlock)?;
        let storage = local_key(&master, header.slot.kdf.account, header.device);
        let mut client = Self::load(store, header, sealed, storage, transport)?;
        client.remember(api, vault.body, unlock, &master).await?;
        Ok(client)
    }

    fn update_offline(&mut self, kdf: Kdf, unlock: &Unlock) -> Result<()> {
        if self.header.version == 1 || self.header.slot.kdf != kdf {
            self.header.set_offline(kdf, unlock, &self.storage_key)?;
            self.save()?;
        }
        Ok(())
    }

    /// Reuse the password derivation from registration or password change.
    pub(super) async fn remember_new(
        &mut self,
        vault: Vault,
        unlock: Unlock,
        master: &Secret,
    ) -> Result<()> {
        self.update_offline(vault.slot.kdf.clone(), &unlock)?;
        let transport = &self.api.transport;
        let challenge = transport
            .challenge(Login::Password(self.username().to_owned()))
            .await?;
        let api = transport
            .password_session(challenge, &vault.slot.kdf, &unlock)
            .await?;
        self.remember(api, vault, unlock, master).await
    }

    pub(super) async fn remember(
        &mut self,
        api: Api,
        vault: Vault,
        unlock: Unlock,
        master: &Secret,
    ) -> Result<()> {
        ensure!(
            vault.identity == self.me()?.directory.identity,
            "account identity changed"
        );
        self.update_offline(vault.slot.kdf, &unlock)?;
        let device = self.device();
        let key = unlock.resume_key(device);
        let selector = selector(&key, device);
        let request = Remember {
            device,
            revision: vault.revision,
            selector_hash: hash("resume-selector", selector),
            wrapped: key
                .derive("resume-wrap", device)
                .seal(&binding(&self.header), master)?,
        };
        let signed = Signed::new("remember", request, &self.state.keys.key)?;
        let access = api.call(Call::Remember(Box::new(signed))).await?;
        self.store.remember(&key)?;
        self.api = Api::device(
            api.transport,
            &self.state.keys,
            &self.header.slot.kdf,
            selector,
            access,
        );
        Ok(())
    }

    /// A script that supplies a password file must still fail on a wrong password.
    /// Reuse a valid session without extending its lifetime for every CLI command.
    pub async fn open(dir: &Path, password: &[u8], ca: Option<&Path>) -> Result<Self> {
        if let Some(client) = Self::try_resume(dir, ca, Some(password)).await? {
            return Ok(client);
        }
        Self::login(dir, password, ca).await
    }

    pub async fn resume(dir: &Path, ca: Option<&Path>) -> Result<Option<Self>> {
        Self::try_resume(dir, ca, None).await
    }

    async fn try_resume(
        dir: &Path,
        ca: Option<&Path>,
        password: Option<&[u8]>,
    ) -> Result<Option<Self>> {
        let store = Store::lock(dir, false)?;
        let Some(key) = store.credential()? else {
            return Ok(None);
        };
        let (header, sealed) = store.load()?;
        if header.version != 2 {
            return Ok(None);
        }
        if let Some(password) = password
            && header
                .open_storage(&header.slot.kdf.derive(password)?)
                .is_err()
        {
            return Ok(None);
        }
        let transport = Transport::new(&header.server, ca)?;
        let device = header.device;
        let selector = selector(&key, device);
        let challenge = match transport.challenge(Login::Resume(device, selector)).await {
            Err(error) if network::unauthorized(&error) => {
                store.forget()?;
                return Ok(None);
            }
            result => result?,
        };
        ensure!(
            challenge.account == header.slot.kdf.account
                && challenge.slot.as_ref() == Some(&header.slot.kdf),
            "account or password slot changed"
        );
        let master: Secret = key.derive("resume-wrap", device).open(
            &binding(&header),
            challenge
                .wrapped
                .as_ref()
                .context("missing session envelope")?,
        )?;
        let storage = local_key(&master, header.slot.kdf.account, device);
        let mut client = Self::load(store, header, sealed, storage, transport.clone())?;
        // Never return a usable client until the server accepts the device proof.
        let access = match transport.prove(challenge, &client.state.keys.key).await {
            Err(error) if network::unauthorized(&error) => {
                client.store.forget()?;
                return Ok(None);
            }
            result => result?,
        };
        client.api = Api::device(
            transport,
            &client.state.keys,
            &client.header.slot.kdf,
            selector,
            access,
        );
        Ok(Some(client))
    }

    pub async fn kick(&self, device: Id) -> Result<()> {
        ensure!(device != self.device(), "use lock on the current device");
        ensure!(
            self.me()?.directory.verify()?.active.contains_key(&device),
            "unknown device"
        );
        self.api.submit(Call::Kick(device)).await
    }
}
