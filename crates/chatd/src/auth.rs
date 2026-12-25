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
    #[n(4)]
    pub generation: Id,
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
                "SELECT EXISTS(SELECT 1 FROM devices d JOIN device_sessions s ON s.device=d.id
                 WHERE d.id=$1 AND d.account=$2 AND d.active AND s.id=$3
                 AND (s.expires_at IS NULL OR s.expires_at > now()))",
            )
            .bind(device.uuid())
            .bind(self.user.uuid())
            .bind(self.generation.uuid())
            .fetch_one(&app.db)
            .await?;
            ensure!(active, unauthorized());
        } else {
            let vault = app.password_vault(self.user, self.generation).await?;
            ensure!(Some(vault.body.revision) == self.vault, unauthorized());
        }
        Ok(())
    }

    /// Lock the caller's authorization until a mutating transaction commits.
    pub async fn lock(&self, tx: &mut Tx<'_>) -> Result<Device> {
        let bytes: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT d.public FROM devices d JOIN device_sessions s ON s.device=d.id
             WHERE d.id=$1 AND d.account=$2 AND d.active AND s.id=$3
             AND (s.expires_at IS NULL OR s.expires_at > clock_timestamp()) FOR SHARE",
        )
        .bind(self.device()?.uuid())
        .bind(self.user.uuid())
        .bind(self.generation.uuid())
        .fetch_optional(&mut **tx)
        .await?;
        unpack(&bytes.ok_or_else(unauthorized)?)
    }
}

pub(super) fn key(prefix: &str, secret: impl Encode<()>) -> String {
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

    async fn password_vault(&self, user: Id, epoch: Id) -> Result<Signed<Vault>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT vault FROM accounts WHERE id=$1 AND auth_epoch=$2 AND vault IS NOT NULL",
        )
        .bind(user.uuid())
        .bind(epoch.uuid())
        .fetch_optional(&self.db)
        .await?;
        unpack(&raw.ok_or_else(unauthorized)?)
    }

    pub async fn challenge(&self, login: Login) -> Result<Challenge> {
        let (raw, generation, wrapped) = match &login {
            Login::Password(name) => {
                username(name)?;
                self.throttle(&format!("unlock:{name}"), 30, 60).await?;
                let (vault, epoch): (Vec<u8>, Uuid) = sqlx::query_as(
                    "SELECT vault,auth_epoch FROM accounts WHERE username=$1 AND vault IS NOT NULL",
                )
                .bind(name)
                .fetch_optional(&self.db)
                .await?
                .ok_or_else(unauthorized)?;
                (vault, epoch, None)
            }
            Login::Resume(id, selector) => {
                let (vault, session, wrapped): (Vec<u8>, Uuid, Vec<u8>) = sqlx::query_as(
                    "SELECT a.vault,s.id,s.wrapped FROM device_sessions s
                     JOIN devices d ON d.id=s.device JOIN accounts a ON a.id=d.account
                     WHERE d.id=$1 AND d.active AND s.selector_hash=$2
                     AND (s.expires_at IS NULL OR s.expires_at > now())",
                )
                .bind(id.uuid())
                .bind(&hash("resume-selector", selector)[..])
                .fetch_optional(&self.db)
                .await?
                .ok_or_else(unauthorized)?;
                (vault, session, Some(unpack(&wrapped)?))
            }
        };
        let vault: Signed<Vault> = unpack(&raw)?;
        let challenge = Challenge {
            login,
            account: vault.body.identity.id,
            slot: Some(vault.body.slot.kdf),
            nonce: random().into(),
            expires: now() + CHALLENGE_TTL,
            generation: generation.try_into()?,
            wrapped,
        };
        let _: () = self
            .kv
            .clone()
            .set_ex(
                key("nonce", challenge.nonce),
                &hash("challenge", &challenge)[..],
                CHALLENGE_TTL,
            )
            .await?;
        Ok(challenge)
    }

    pub async fn authenticate(&self, proof: Signed<Challenge>) -> Result<Access> {
        let body = &proof.body;
        let raw: Option<Vec<u8>> = self.kv.clone().get_del(key("nonce", body.nonce)).await?;
        ensure!(
            body.expires > now() && raw.as_deref() == Some(&hash("challenge", body)[..]),
            unauthorized()
        );
        let (verifier, device, vault, until) = match body.login {
            Login::Resume(id, _) => {
                let (public, until): (Vec<u8>, Option<i64>) = sqlx::query_as(
                    "SELECT d.public,floor(extract(epoch FROM s.expires_at))::bigint
                     FROM devices d JOIN device_sessions s ON s.device=d.id
                     WHERE d.id=$1 AND d.active AND d.account=$2 AND s.id=$3
                     AND (s.expires_at IS NULL OR s.expires_at > now())",
                )
                .bind(id.uuid())
                .bind(body.account.uuid())
                .bind(body.generation.uuid())
                .fetch_optional(&self.db)
                .await?
                .ok_or_else(unauthorized)?;
                (unpack::<Device>(&public)?.key, Some(id), None, until)
            }
            Login::Password(_) => {
                let vault = self
                    .password_vault(body.account, body.generation)
                    .await?
                    .body;
                ensure!(body.slot.as_ref() == Some(&vault.slot.kdf), unauthorized());
                (vault.slot.verifier, None, Some(vault.revision), None)
            }
        };
        proof
            .verify("login", &verifier)
            .map_err(|_| unauthorized())?;
        self.issue(body.account, device, vault, body.generation, until)
            .await
    }

    async fn issue(
        &self,
        user: Id,
        device: Option<Id>,
        vault: Option<Id>,
        generation: Id,
        until: Option<i64>,
    ) -> Result<Access> {
        let until = until.map(u64::try_from).transpose()?;
        let expires = (now() + SESSION_SECS).min(until.unwrap_or(u64::MAX));
        ensure!(expires > now(), unauthorized());
        let access = Access {
            token: random().into(),
            expires,
            until,
        };
        let session = Session {
            user,
            device,
            vault,
            expires,
            generation,
        };
        let _: () = self
            .kv
            .clone()
            .set_ex(key("session", access.token), pack(session), SESSION_SECS)
            .await?;
        Ok(access)
    }

    pub async fn authorize(&self, token: Token) -> Result<Session> {
        let bytes: Option<Vec<u8>> = self.kv.clone().get(key("session", token)).await?;
        let session: Session =
            unpack(&bytes.ok_or_else(unauthorized)?).map_err(|_| unauthorized())?;
        session.check(self).await?;
        Ok(session)
    }

    pub async fn remember(&self, s: Session, request: Signed<Remember>) -> Result<Access> {
        let r = &request.body;
        ensure!(
            s.password()? == r.revision && r.wrapped.data.len() == 34 + 16,
            unauthorized()
        );
        let mut tx = self.db.begin().await?;
        let (vault, public): (Vec<u8>, Vec<u8>) = sqlx::query_as(
            "SELECT a.vault,d.public FROM accounts a JOIN devices d ON d.account=a.id
             WHERE a.id=$1 AND a.auth_epoch=$2 AND d.id=$3 AND d.active FOR UPDATE OF a",
        )
        .bind(s.user.uuid())
        .bind(s.generation.uuid())
        .bind(r.device.uuid())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(unauthorized)?;
        ensure!(
            unpack::<Signed<Vault>>(&vault)?.body.revision == r.revision,
            unauthorized()
        );
        request
            .verify("remember", &unpack::<Device>(&public)?.key)
            .map_err(|_| unauthorized())?;
        let (id, until): (Uuid, Option<i64>) = sqlx::query_as(
            "INSERT INTO device_sessions(device,selector_hash,wrapped,expires_at)
             VALUES ($1,$2,$3,now()+NULLIF($4::int,0)*interval '24 hours')
             ON CONFLICT (device) DO UPDATE SET id=EXCLUDED.id,selector_hash=EXCLUDED.selector_hash,
              wrapped=EXCLUDED.wrapped,signed_in_at=EXCLUDED.signed_in_at,expires_at=EXCLUDED.expires_at
             RETURNING id,floor(extract(epoch FROM expires_at))::bigint",
        )
        .bind(r.device.uuid()).bind(&r.selector_hash[..]).bind(pack(&r.wrapped))
        .bind(self.session_days).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        self.wake([s.user]);
        self.issue(s.user, Some(r.device), None, id.try_into()?, until)
            .await
    }

    pub async fn kick(&self, caller: Session, device: Id) -> Result<()> {
        ensure!(caller.device()? != device, "use lock on the current device");
        let mut tx = self.db.begin().await?;
        // All sign-in changes lock the account first, including two devices kicking one another.
        invalidate_passwords(&mut tx, caller.user).await?;
        caller.lock(&mut tx).await?;
        remove_sessions(&mut tx, caller.user, Some(device)).await?;
        tx.commit().await?;
        self.wake([caller.user]);
        Ok(())
    }
}

async fn invalidate_passwords(tx: &mut Tx<'_>, user: Id) -> Result<()> {
    sqlx::query("UPDATE accounts SET auth_epoch=uuidv7() WHERE id=$1")
        .bind(user.uuid())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn remove_sessions(tx: &mut Tx<'_>, user: Id, device: Option<Id>) -> Result<u64> {
    let deleted = sqlx::query(
        "DELETE FROM device_sessions s USING devices d WHERE d.account=$1 AND s.device=d.id
         AND ($2::uuid IS NULL OR d.id=$2)",
    )
    .bind(user.uuid())
    .bind(device.map(Id::uuid))
    .execute(&mut **tx)
    .await?;
    Ok(deleted.rows_affected())
}

pub async fn admin_kick(db: &sqlx::PgPool, name: &str, device: Option<Id>) -> Result<()> {
    username(name)?;
    let mut tx = db.begin().await?;
    let account: Uuid = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE username=$1 AND vault IS NOT NULL FOR UPDATE",
    )
    .bind(name)
    .fetch_optional(&mut *tx)
    .await?
    .context("unknown account")?;
    let user = account.try_into()?;
    invalidate_passwords(&mut tx, user).await?;
    let count = remove_sessions(&mut tx, user, device).await?;
    sqlx::query("SELECT pg_notify('chat_kick',$1)")
        .bind(account.to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    println!("{count} device session(s) ended for @{name}");
    Ok(())
}

/// Notifications accelerate logout. Authorization always checks PostgreSQL
/// even when the listener is reconnecting or a notification is lost.
pub async fn watch_kicks(app: App) {
    loop {
        let listen = async {
            let mut listener = sqlx::postgres::PgListener::connect_with(&app.db).await?;
            listener.listen("chat_kick").await?;
            loop {
                if let Ok(id) = listener.recv().await?.payload().parse::<Id>() {
                    app.wake([id]);
                }
            }
        };
        let _: Result<(), sqlx::Error> = listen.await;
        tracing::warn!("reconnecting to the session notification channel");
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}
