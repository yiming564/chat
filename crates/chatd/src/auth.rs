use crate::{
    App, Tx,
    web::{limit, unauthorized},
};
use anyhow::{Context, Result, ensure};
use chat_protocol::{api::*, crypto::*, identity::*, *};
use minicbor::{Decode, Encode};
use redis::AsyncCommands;
use uuid::Uuid;

#[derive(Clone, Copy, Encode, Decode)]
pub struct Session {
    #[n(0)]
    pub user: Id,
    #[n(1)]
    pub device: Option<Id>,
    #[n(2)]
    pub vault: Option<Id>,
    #[n(3)]
    pub expires: u64,
}

impl Session {
    pub fn device(&self) -> Result<Id> {
        self.device.ok_or_else(unauthorized)
    }
    pub fn password(&self) -> Result<Id> {
        self.vault.ok_or_else(unauthorized)
    }

    pub async fn check(&self, app: &App) -> Result<()> {
        ensure!(self.expires > now(), unauthorized());
        if let Some(device) = self.device {
            let active: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM devices WHERE id=$1 AND account=$2 AND active)",
            )
            .bind(device.uuid())
            .bind(self.user.uuid())
            .fetch_one(&app.db)
            .await?;
            ensure!(active, unauthorized());
        } else {
            let vault = app.vault(self.user).await?;
            ensure!(Some(vault.body.revision) == self.vault, unauthorized());
        }
        Ok(())
    }

    /// Lock the caller's authorization until a mutating transaction commits.
    pub async fn lock(&self, tx: &mut Tx<'_>) -> Result<Device> {
        let bytes: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT public FROM devices WHERE id=$1 AND account=$2 AND active FOR SHARE",
        )
        .bind(self.device()?.uuid())
        .bind(self.user.uuid())
        .fetch_optional(&mut **tx)
        .await?;
        unpack(&bytes.ok_or_else(unauthorized)?)
    }
}

fn key(prefix: &str, secret: Token) -> String {
    format!("chat:{prefix}:{}", format_bytes(&hash(prefix, secret)[..]))
}

impl App {
    pub async fn throttle(&self, scope: &str, budget: u64, seconds: u64) -> Result<()> {
        let mut kv = self.kv.clone();
        let script = "local n=redis.call('INCR',KEYS[1]); if n==1 then redis.call('EXPIRE',KEYS[1],ARGV[1]) end; return n";
        let n: u64 = redis::cmd("EVAL")
            .arg(script)
            .arg(1)
            .arg(format!("chat:limit:{scope}"))
            .arg(seconds)
            .query_async(&mut kv)
            .await?;
        ensure!(n <= budget, limit());
        Ok(())
    }

    pub async fn vault(&self, user: Id) -> Result<Signed<Vault>> {
        let raw: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT vault FROM accounts WHERE id=$1 AND vault IS NOT NULL")
                .bind(user.uuid())
                .fetch_optional(&self.db)
                .await?;
        unpack(&raw.ok_or_else(unauthorized)?)
    }

    pub async fn challenge(&self, login: Login) -> Result<Challenge> {
        let (account, slot) = match &login {
            Login::Password(name) => {
                username(name)?;
                self.throttle(&format!("unlock:{name}"), 30, 60).await?;
                let raw: Option<Vec<u8>> = sqlx::query_scalar(
                    "SELECT vault FROM accounts WHERE username=$1 AND vault IS NOT NULL",
                )
                .bind(name)
                .fetch_optional(&self.db)
                .await?;
                let vault: Signed<Vault> = unpack(&raw.ok_or_else(unauthorized)?)?;
                (vault.body.identity.id, Some(vault.body.slot.kdf))
            }
            Login::Device(id) => {
                let user: Option<Uuid> =
                    sqlx::query_scalar("SELECT account FROM devices WHERE id=$1 AND active")
                        .bind(id.uuid())
                        .fetch_optional(&self.db)
                        .await?;
                let user = user.ok_or_else(unauthorized)?.try_into()?;
                let slot = self.vault(user).await?.body.slot.kdf;
                (user, Some(slot))
            }
        };
        let challenge = Challenge {
            login,
            account,
            slot,
            nonce: random().into(),
            expires: now() + CHALLENGE_TTL,
        };
        let _: () = self
            .kv
            .clone()
            .set_ex(
                key("nonce", challenge.nonce),
                pack(&challenge),
                CHALLENGE_TTL,
            )
            .await?;
        Ok(challenge)
    }

    pub async fn authenticate(&self, proof: Signed<Challenge>) -> Result<Access> {
        let body = &proof.body;
        let mut kv = self.kv.clone();
        let raw: Option<Vec<u8>> = kv.get_del(key("nonce", body.nonce)).await?;
        ensure!(
            body.expires > now() && raw.as_deref() == Some(pack(body).as_slice()),
            unauthorized()
        );
        let (verifier, device, vault) = match body.login {
            Login::Device(id) => {
                ensure!(
                    body.slot.as_ref() == Some(&self.vault(body.account).await?.body.slot.kdf),
                    unauthorized()
                );
                let bytes: Option<Vec<u8>> = sqlx::query_scalar(
                    "SELECT public FROM devices WHERE id=$1 AND active AND account=$2",
                )
                .bind(id.uuid())
                .bind(body.account.uuid())
                .fetch_optional(&self.db)
                .await?;
                (
                    unpack::<Device>(&bytes.ok_or_else(unauthorized)?)?.key,
                    Some(id),
                    None,
                )
            }
            Login::Password(_) => {
                let vault = self.vault(body.account).await?.body;
                ensure!(body.slot.as_ref() == Some(&vault.slot.kdf), unauthorized());
                (vault.slot.verifier, None, Some(vault.revision))
            }
        };
        proof
            .verify("login", &verifier)
            .map_err(|_| unauthorized())?;
        let access = Access {
            token: random().into(),
            expires: now() + SESSION_SECS,
        };
        let session = Session {
            user: body.account,
            device,
            vault,
            expires: access.expires,
        };
        let _: () = kv
            .set_ex(key("session", access.token), pack(session), SESSION_SECS)
            .await?;
        Ok(access)
    }

    pub async fn authorize(&self, token: Token) -> Result<Session> {
        let bytes: Option<Vec<u8>> = self.kv.clone().get(key("session", token)).await?;
        let session: Session = unpack(&bytes.ok_or_else(unauthorized)?).context("session data")?;
        session.check(self).await?;
        Ok(session)
    }
}
