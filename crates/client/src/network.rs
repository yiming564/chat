use anyhow::{Context, Result, ensure};
use chat_protocol::{api::*, crypto::*, identity::*, *};
use futures_util::{SinkExt, StreamExt};
use minicbor::{Decode, Encode};
use rustls::{
    ClientConfig, RootCertStore,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, pem::PemObject},
};
use std::{
    fmt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex, mpsc},
    time::{sleep, timeout},
};
use tokio_tungstenite::{
    Connector, connect_async_tls_with_config,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};
use url::{Host, Url};

#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    message: String,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (HTTP {})", self.message, self.status)
    }
}
impl std::error::Error for HttpError {}

pub(crate) fn origin(server: &str) -> Result<Url> {
    let mut url = Url::parse(server)?;
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.has_host(),
        "use a server origin without credentials, path, query or fragment"
    );
    if url.scheme() == "http" && url.host() == Some(Host::Domain("localhost")) {
        url.set_host(Some("127.0.0.1"))?;
    }
    let local = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && local),
        "HTTPS is mandatory outside loopback"
    );
    Ok(url)
}

fn tls_config(ca: Option<&Path>) -> Result<ClientConfig> {
    let mut roots = RootCertStore::empty();
    if let Some(path) = ca {
        for cert in CertificateDer::pem_file_iter(path)? {
            roots.add(cert?)?;
        }
    } else {
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    }
    ensure!(!roots.is_empty(), "no trusted CA certificates");
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = vec![aws_lc_rs::kx_group::X25519MLKEM768];
    provider.cipher_suites = vec![aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384];
    Ok(ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

#[derive(Clone)]
pub struct Transport {
    url: Url,
    http: reqwest::Client,
    tls: Option<Arc<ClientConfig>>,
}

impl Transport {
    pub fn new(server: &str, ca: Option<&Path>) -> Result<Self> {
        let url = origin(server)?;
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(60))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        let tls = if url.scheme() == "https" {
            let mut http = tls_config(ca)?;
            let websocket = http.clone();
            http.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
            builder = builder.tls_backend_preconfigured(http);
            Some(Arc::new(websocket))
        } else {
            None
        };
        Ok(Self {
            url,
            http: builder.build()?,
            tls,
        })
    }

    pub async fn settings(&self) -> Result<Settings> {
        self.request(&Call::Settings, None).await
    }

    pub async fn request_otp(&self, email: &str, invitation: &str) -> Result<Token> {
        let invite = invitation.trim();
        self.request(
            &Call::RequestOtp(
                email.trim().to_owned(),
                (!invite.is_empty()).then(|| invite.to_owned()),
            ),
            None,
        )
        .await
    }

    pub async fn verify_otp(&self, token: Token, code: &str) -> Result<RegistrationTicket> {
        self.request(&Call::VerifyOtp(token, code.trim().to_owned()), None)
            .await
    }

    pub fn server(&self) -> &str {
        self.url.as_str()
    }

    pub async fn request<T: for<'b> Decode<'b, ()> + Encode<()>>(
        &self,
        call: &Call,
        token: Option<Token>,
    ) -> Result<T> {
        let bytes = pack(call);
        ensure!(
            bytes.len() <= MAX_FRAME,
            "request exceeds maximum CBOR frame"
        );
        let mut req = self
            .http
            .post(self.url.join(RPC)?)
            .header("Content-Type", MEDIA)
            .header("Accept", MEDIA)
            .body(bytes);
        if let Some(token) = token {
            req = req.bearer_auth(format_bytes(&token[..]));
        }
        let mut res = req.send().await.context("cannot contact chatd")?;
        let status = res.status();
        ensure!(
            res.headers()
                .get("Content-Type")
                .is_some_and(|v| v == MEDIA),
            "unexpected response type (HTTP {status})"
        );
        let limit = if matches!(call, Call::Materials(_)) {
            64 * 1024
        } else {
            MAX_FRAME
        };
        let mut data =
            Vec::with_capacity(res.content_length().unwrap_or(0).min(limit as u64) as usize);
        while let Some(chunk) = res.chunk().await? {
            ensure!(
                data.len() + chunk.len() <= limit,
                "reply exceeds maximum CBOR frame"
            );
            data.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let fault: Fault = unpack(&data)?;
            let message = fault
                .message
                .chars()
                .filter(|&c| !unsafe_char(c))
                .take(256)
                .collect();
            return Err(HttpError {
                status: status.as_u16(),
                message,
            }
            .into());
        }
        unpack(&data)
    }

    async fn challenge(&self, login: Login) -> Result<Challenge> {
        let value: Challenge = self.request(&Call::Challenge(login.clone()), None).await?;
        ensure!(
            value.login == login
                && value.expires > now()
                && value.expires <= now() + CHALLENGE_TTL + 60,
            "invalid server challenge or local clock"
        );
        Ok(value)
    }

    async fn prove(&self, challenge: Challenge, key: &SigningKey) -> Result<Access> {
        let proof = Signed::new("login", challenge, key)?;
        self.request(&Call::Authenticate(Box::new(proof)), None)
            .await
    }

    pub async fn unlock(
        &self,
        name: &str,
        password: &[u8],
    ) -> Result<(Api, Signed<Vault>, Unlock)> {
        username(name)?;
        let challenge = self.challenge(Login::Password(name.to_owned())).await?;
        let kdf = challenge.slot.clone().context("missing password slot")?;
        ensure!(challenge.account == kdf.account, "wrong account challenge");
        let unlock = kdf.derive(password)?;
        let proof = self
            .prove(challenge, &unlock.proof)
            .await
            .context("unable to unlock account")?;
        let api = Api {
            transport: self.clone(),
            device: None,
            access: Arc::new(Mutex::new(Some(proof))),
            legacy: Arc::default(),
        };
        let vault: Signed<Vault> = api.call(Call::Vault).await?;
        vault.validate()?;
        ensure!(
            vault.body.identity.username == name
                && vault.body.slot.kdf == kdf
                && vault.body.slot.verifier == unlock.proof.public()?,
            "vault substitution"
        );
        Ok((api, vault, unlock))
    }
}

#[derive(Clone)]
pub struct Api {
    pub transport: Transport,
    device: Option<(Id, SigningKey, Kdf)>,
    access: Arc<Mutex<Option<Access>>>,
    legacy: Arc<AtomicBool>,
}

pub enum Notification {
    Connected,
    Update,
    Offline,
}

impl Api {
    pub fn device(transport: Transport, keys: &LocalKeys, slot: &Kdf) -> Self {
        Self {
            transport,
            device: Some((keys.id, keys.key.clone(), slot.clone())),
            access: Arc::default(),
            legacy: Arc::default(),
        }
    }

    async fn token(&self, discard: Option<Token>) -> Result<Token> {
        let mut cache = self.access.lock().await;
        if let Some(access) = cache.as_ref()
            && access.expires > now() + 5
            && discard != Some(access.token)
        {
            return Ok(access.token);
        }
        let (device, key, slot) = self.device.as_ref().context("password session expired")?;
        let challenge = self.transport.challenge(Login::Device(*device)).await?;
        ensure!(
            challenge.account == slot.account && challenge.slot.as_ref() == Some(slot),
            "password slot changed. Reopen this profile with the current account password"
        );
        let access = self.transport.prove(challenge, key).await?;
        let token = access.token;
        *cache = Some(access);
        Ok(token)
    }

    pub async fn call<T: for<'a> Decode<'a, ()> + Encode<()>>(&self, call: Call) -> Result<T> {
        let token = self.token(None).await?;
        match self.transport.request(&call, Some(token)).await {
            Err(e)
                if self.device.is_some()
                    && e.downcast_ref::<HttpError>()
                        .is_some_and(|e| e.status == 401) =>
            {
                self.transport
                    .request(&call, Some(self.token(Some(token)).await?))
                    .await
            }
            result => result,
        }
    }

    pub async fn submit(&self, call: Call) -> Result<()> {
        self.call(call).await
    }

    /// Only the legacy relay's exact decode failure permits a retry via
    /// the original read-only operations. Never retry malformed responses,
    /// authorization failures or mutating calls through this path.
    async fn extended<T: for<'a> Decode<'a, ()> + Encode<()>>(
        &self,
        call: Call,
    ) -> Result<Option<T>> {
        if !self.legacy.load(Ordering::Relaxed) {
            match self.call(call).await {
                Err(e)
                    if e.downcast_ref::<HttpError>().is_some_and(|err| {
                        err.status == 400
                            && err.message == "invalid request or unauthorized operation"
                    }) =>
                {
                    self.legacy.store(true, Ordering::Relaxed)
                }
                result => return result.map(Some),
            }
        }
        Ok(None)
    }

    pub(crate) async fn roster(
        &self,
        id: Id,
        digest: Hash,
        head: Hash,
    ) -> Result<(std::collections::BTreeMap<Id, Hash>, bool)> {
        if let Some(found) = self.extended(Call::Roster(id, digest, Some(head))).await? {
            return Ok((found, true));
        }
        let verify_room = async {
            let mut after = None;
            loop {
                let rows: Vec<RoomPage> = self.call(Call::Rooms(after)).await?;
                if let Some(row) = rows.iter().find(|row| row.id == id) {
                    ensure!(row.head == head, "room changed. Sync again");
                    break;
                }
                let last = rows.last().context("unknown room")?.id;
                ensure!(
                    rows.len() == MAX_PAGE && after.is_none_or(|old| last > old),
                    "unknown room"
                );
                after = Some(last);
            }
            Ok::<_, anyhow::Error>(())
        };
        let (found, ()) = tokio::try_join!(self.call(Call::Roster(id, digest, None)), verify_room)?;
        Ok((found, false))
    }

    pub(crate) async fn sync_page(&self, cursor: u64, users: Vec<Id>) -> Result<SyncPage> {
        if let Some(page) = self.extended(Call::Sync(cursor, users.clone())).await? {
            return Ok(page);
        }
        let (inventory, rooms, profiles, deliveries) = tokio::try_join!(
            self.call(Call::Inventory),
            self.call(Call::Rooms(None)),
            self.call(Call::Profiles(users)),
            self.call::<Vec<Delivery>>(Call::Pull(cursor)),
        )?;
        // A legacy relay cuts pages at 3 MiB or MAX_PAGE. Below 1 MiB of
        // content, even 128 signed envelopes and another maximal packet
        // would still fit. Above it, conservatively fetch the next page.
        let more = deliveries.len() == MAX_PAGE
            || deliveries
                .iter()
                .map(|d| d.packet.body.content.data.len())
                .sum::<usize>()
                >= MAX_TEXT;
        Ok(SyncPage {
            inventory,
            rooms,
            profiles,
            more,
            initial: None,
            deliveries,
        })
    }

    async fn listen(&self, tx: &mpsc::Sender<Notification>) -> Result<()> {
        let mut url = self.transport.url.join(NOTIFY)?;
        url.set_scheme(if self.transport.tls.is_some() {
            "wss"
        } else {
            "ws"
        })
        .map_err(|_| anyhow::anyhow!("invalid notification URL"))?;
        let mut request = url.as_str().into_client_request()?;
        let token = self.token(None).await?;
        let mut auth = tokio_tungstenite::tungstenite::http::HeaderValue::from_str(&format!(
            "Bearer {}",
            format_bytes(&token[..])
        ))?;
        auth.set_sensitive(true);
        request.headers_mut().insert("Authorization", auth);
        let config = WebSocketConfig::default()
            .max_message_size(Some(256))
            .max_frame_size(Some(256));
        let connector = self.transport.tls.clone().map(Connector::Rustls);
        let connected = timeout(
            Duration::from_secs(12),
            connect_async_tls_with_config(request, Some(config), true, connector),
        )
        .await?;
        if let Err(tokio_tungstenite::tungstenite::Error::Http(response)) = &connected
            && response.status().as_u16() == 401
        {
            // The Valkey session may have disappeared during a restart.
            // Leave a credential already refreshed by HTTP in place.
            let mut access = self.access.lock().await;
            if access.as_ref().is_some_and(|a| a.token == token) {
                *access = None;
            }
        }
        let (mut socket, _) = connected?;
        tx.send(Notification::Connected).await?;
        while let Some(message) = timeout(Duration::from_secs(60), socket.next()).await? {
            match message? {
                Message::Binary(data) => {
                    let _: Hint = unpack(&data)?;
                    if tx.is_closed() {
                        break;
                    }
                    let _ = tx.try_send(Notification::Update);
                }
                Message::Ping(_) => socket.flush().await?,
                Message::Pong(_) => {}
                _ => break,
            }
        }
        Ok(())
    }

    pub fn notifications(&self) -> mpsc::Receiver<Notification> {
        let (tx, rx) = mpsc::channel(4);
        let api = self.clone();
        tokio::spawn(async move {
            let mut delay = 1;
            while !tx.is_closed() {
                let started = tokio::time::Instant::now();
                tokio::select! {
                    _=tx.closed()=>return,
                    _=api.listen(&tx)=>{}
                }
                if tx.send(Notification::Offline).await.is_err() {
                    break;
                }
                if started.elapsed().as_secs() > 10 {
                    delay = 1;
                }
                tokio::select! {
                    _ = tx.closed() => return,
                    _ = sleep(Duration::from_secs(delay)) => {}
                }
                delay = (delay * 2).min(30);
            }
        });
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport_policy() {
        for name in ["http://127.0.0.1", "http://[::1]:80", "https://example.com"] {
            assert!(origin(name).is_ok());
        }
        assert_eq!(
            origin("http://localhost:9876").unwrap().as_str(),
            "http://127.0.0.1:9876/"
        );
        for name in [
            "http://10.0.0.1",
            "http://localhost.example",
            "http://127.0.0.1@remote",
            "http://0.0.0.0",
            "https://host/path",
            "https://host/?token=oops",
            "ws://127.0.0.1",
        ] {
            assert!(origin(name).is_err(), "{name}");
        }
    }
}
