use crate::{
    App, Tx,
    auth::Session,
    batches,
    web::{conflict, missing, unauthorized},
};
use anyhow::{Context, Result, ensure};
use chat_protocol::{api::*, crypto::*, identity::*, proof::Part, *};
use redis::AsyncCommands;
use sqlx::Row;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub async fn load(tx: &mut Tx<'_>, user: Id) -> Result<Directory> {
    let identity: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT identity FROM accounts WHERE id=$1 AND vault IS NOT NULL")
            .bind(user.uuid())
            .fetch_optional(&mut **tx)
            .await?;
    let entries: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT event FROM device_events WHERE account=$1 ORDER BY revision")
            .bind(user.uuid())
            .fetch_all(&mut **tx)
            .await?;
    Ok(Directory {
        identity: unpack(&identity.ok_or_else(missing)?)?,
        log: entries.iter().map(|e| unpack(e)).collect::<Result<_>>()?,
    })
}

impl App {
    pub async fn register(&self, request: Registration) -> Result<()> {
        let Registration {
            vault,
            change,
            proof,
            profile,
        } = request;
        let identity = vault.body.identity.clone();
        let (ticket, verified) = self.verified(identity.id, proof).await?;
        vault.validate()?;
        let mut tx = self.db.begin().await?;
        let inserted = sqlx::query(
            "INSERT INTO accounts(id, username, email, vault, identity, profile)
             VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
        )
        .bind(identity.id.uuid())
        .bind(&identity.username)
        .bind(&verified.email)
        .bind(pack(&vault))
        .bind(pack(&identity))
        .bind(pack(&profile))
        .execute(&mut *tx)
        .await?;
        ensure!(
            inserted.rows_affected() == 1,
            conflict("username or email is already registered")
        );
        verified.consume(&mut tx, identity.id).await?;
        let mut directory = Directory::new(identity);
        self.commit_devices(&mut tx, &mut directory, change, None)
            .await?;
        ensure!(
            profile.body.serial == 1 && profile.body.actor.head == directory.head()?,
            "wrong profile revision"
        );
        profile.check(&directory)?;
        tx.commit().await?;
        // The account primary key already guarantees single consumption even
        // if Valkey is unavailable after commit. A rejected name can be retried.
        let _: redis::RedisResult<usize> = self.kv.clone().del(ticket).await;
        Ok(())
    }

    pub async fn rewrap(&self, session: Session, expected: Id, next: Signed<Vault>) -> Result<()> {
        ensure!(session.password()? == expected, unauthorized());
        next.validate()?;
        let current = self.vault(session.user).await?;
        ensure!(
            current.body.revision == expected
                && next.body.revision != expected
                && next.body.identity == current.body.identity
                && next.body.encrypted_root == current.body.encrypted_root
                && next.body.slot.kdf != current.body.slot.kdf,
            conflict("account vault changed")
        );
        let mut tx = self.db.begin().await?;
        let r = sqlx::query("UPDATE accounts SET vault=$1,auth_epoch=uuidv7() WHERE id=$2 AND vault=$3 AND auth_epoch=$4")
            .bind(pack(next))
            .bind(session.user.uuid())
            .bind(pack(current))
            .bind(session.generation.uuid())
            .execute(&mut *tx)
            .await?;
        ensure!(r.rows_affected() == 1, conflict("account vault changed"));
        crate::auth::remove_sessions(&mut tx, session.user, None).await?;
        tx.commit().await?;
        self.wake([session.user]);
        Ok(())
    }

    pub async fn update_devices(&self, session: Session, change: Update) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let (vault, epoch): (Vec<u8>, Uuid) =
            sqlx::query_as("SELECT vault,auth_epoch FROM accounts WHERE id=$1 FOR UPDATE")
                .bind(session.user.uuid())
                .fetch_one(&mut *tx)
                .await?;
        if let Some(revision) = session.vault {
            ensure!(
                epoch == session.generation.uuid()
                    && revision == unpack::<Signed<Vault>>(&vault)?.body.revision,
                unauthorized()
            );
        } else {
            session.lock(&mut tx).await?;
        }
        let mut dir = load(&mut tx, session.user).await?;
        if dir.head()? == change.record.digest() {
            return Ok(());
        }
        self.commit_devices(&mut tx, &mut dir, change, session.device)
            .await?;
        tx.commit().await?;
        self.wake([session.user]);
        Ok(())
    }

    async fn commit_devices(
        &self,
        tx: &mut Tx<'_>,
        dir: &mut Directory,
        update: Update,
        actor: Option<Id>,
    ) -> Result<()> {
        let Update {
            record,
            batch,
            grants,
            fallback,
        } = update;
        let account = dir.identity.id;
        let mut roster = dir.verify()?;
        ensure!(record.body.author == actor, unauthorized());
        ensure!(
            record.body.previous == roster.head,
            conflict("device directory changed")
        );
        roster.verify_next(&dir.identity, &record)?;
        let new = match &record.body.change {
            Change::Add(d) => {
                ensure!(actor.is_none() && grants.is_empty(), unauthorized());
                Some(d)
            }
            Change::Reset(d) => {
                ensure!(actor.is_none() && grants.len() == 2, unauthorized());
                sqlx::query("UPDATE devices SET active=false WHERE account=$1 AND active")
                    .bind(account.uuid())
                    .execute(&mut **tx)
                    .await?;
                batches::insert(tx, account, d.id, batch, &grants).await?;
                Some(d)
            }
            Change::Revoke(id) => {
                ensure!(
                    grants.is_empty() && fallback.is_none() && actor.is_some(),
                    "invalid revocation"
                );
                sqlx::query("UPDATE devices SET active=false WHERE id=$1 AND account=$2")
                    .bind(id.uuid())
                    .bind(account.uuid())
                    .execute(&mut **tx)
                    .await?;
                None
            }
        };
        if let Some(d) = new {
            let fallback = fallback.context("missing signed fallback prekey")?;
            ensure!(fallback.body.fallback, "not a fallback prekey");
            fallback.check(d)?;
            sqlx::query("INSERT INTO devices(id,account,public,fallback) VALUES ($1,$2,$3,$4)")
                .bind(d.id.uuid())
                .bind(account.uuid())
                .bind(pack(d))
                .bind(pack(fallback))
                .execute(&mut **tx)
                .await?;
        }
        let owner = match record.body.change {
            Change::Add(_) => account, // Staged with the password session.
            _ => actor
                .or_else(|| new.map(|d| d.id))
                .context("missing batch owner")?,
        };
        let mut targets: BTreeSet<_> = roster.active.keys().map(|id| (*id, true)).collect();
        targets.insert((account, false));
        batches::finish::<Grant>(tx, owner, batch, targets, account, |part| {
            part.verify(&record.body.commitment)
        })
        .await?;
        let digest = record.digest();
        let number: i64 = sqlx::query_scalar(
            "UPDATE accounts SET revision=revision+1,head=$2 WHERE id=$1 RETURNING revision",
        )
        .bind(account.uuid())
        .bind(&digest[..])
        .fetch_one(&mut **tx)
        .await?;
        sqlx::query(
            "INSERT INTO device_events(id,account,revision,head,event) VALUES($1,$2,$3,$4,$5)",
        )
        .bind(batch.uuid())
        .bind(account.uuid())
        .bind(number)
        .bind(&digest[..])
        .bind(pack(&record))
        .execute(&mut **tx)
        .await?;
        sqlx::query("DELETE FROM prekeys WHERE device IN (SELECT id FROM devices WHERE account=$1 AND NOT active)")
            .bind(account.uuid()).execute(&mut **tx).await?;
        sqlx::query("DELETE FROM device_sessions WHERE device IN (SELECT id FROM devices WHERE account=$1 AND NOT active)")
            .bind(account.uuid()).execute(&mut **tx).await?;
        dir.log.push(record);
        Ok(())
    }

    pub async fn grant(&self, session: Session, head: Hash) -> Result<Part<Grant>> {
        let batch: Uuid =
            sqlx::query_scalar("SELECT id FROM device_events WHERE account=$1 AND head=$2")
                .bind(session.user.uuid())
                .bind(&head[..])
                .fetch_one(&self.db)
                .await?;
        batches::read(
            self,
            batch,
            session.device.unwrap_or(session.user),
            session.device.is_some(),
        )
        .await?
        .ok_or_else(missing)
    }

    pub async fn lookup(&self, name: &str) -> Result<Id> {
        username(name)?;
        let id: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM accounts WHERE username=$1 AND vault IS NOT NULL")
                .bind(name)
                .fetch_optional(&self.db)
                .await?;
        id.ok_or_else(missing)?.try_into()
    }

    pub async fn profile(&self, session: Session, profile: Signed<Profile>) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let (serial, head): (i64, Vec<u8>) =
            sqlx::query_as("SELECT profile_serial,head FROM accounts WHERE id=$1 FOR UPDATE")
                .bind(session.user.uuid())
                .fetch_one(&mut *tx)
                .await?;
        let device = session.lock(&mut tx).await?;
        let p = &profile.body;
        ensure!(
            p.actor.user == session.user
                && p.actor.device == device.id
                && head == p.actor.head[..]
                && u64::try_from(serial)?.checked_add(1) == Some(p.serial),
            conflict("profile changed")
        );
        p.validate()?;
        profile.verify("display-name", &device.key)?;
        sqlx::query("UPDATE accounts SET profile=$1,profile_serial=$3 WHERE id=$2")
            .bind(pack(&profile))
            .bind(session.user.uuid())
            .bind(i64::try_from(p.serial)?)
            .execute(&mut *tx)
            .await?;
        // Notify current peers, including group speakers. Historical room
        // access on its own does not imply that a member is still present.
        let rooms: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT r.state FROM room_access a JOIN rooms r ON r.id=a.room WHERE a.account=$1",
        )
        .bind(session.user.uuid())
        .fetch_all(&mut *tx)
        .await?;
        let mut viewers = BTreeSet::from([session.user]);
        for bytes in rooms {
            let room: room::Room = unpack(&bytes)?;
            if !room.closed && room.recipients().contains_key(&session.user) {
                viewers.extend(room.recipients().keys().copied());
            }
        }
        tx.commit().await?;
        self.wake(viewers);
        Ok(())
    }

    pub async fn profiles(&self, ids: Vec<Id>) -> Result<BTreeMap<Id, u64>> {
        ensure!(
            !ids.is_empty() && ids.len() <= MAX_PAGE,
            "invalid profile page"
        );
        let keys: Vec<Uuid> = ids.iter().map(|id| id.uuid()).collect();
        let rows: Vec<(Uuid, i64)> = sqlx::query_as(
            "SELECT id,profile_serial FROM accounts WHERE id=ANY($1) AND profile IS NOT NULL",
        )
        .bind(&keys)
        .fetch_all(&self.db)
        .await?;
        ensure!(rows.len() == keys.len(), missing());
        rows.into_iter()
            .map(|(id, serial)| Ok((id.try_into()?, u64::try_from(serial)?)))
            .collect()
    }

    pub async fn directories(
        &self,
        s: Session,
        cursors: Vec<(Id, u64)>,
    ) -> Result<Vec<DirectoryPage>> {
        ensure!(
            !cursors.is_empty() && cursors.len() <= MAX_PAGE,
            "invalid directory page"
        );
        let mut ids = Vec::new();
        let mut offsets = Vec::new();
        for (id, pos) in cursors {
            ensure!(s.device.is_some() || id == s.user, unauthorized());
            ids.push(id.uuid());
            offsets.push(i64::try_from(pos)?);
        }
        let mut tx = self.db.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let mut pages = BTreeMap::new();
        let rows = sqlx::query(
            "SELECT id,identity,revision,profile,head FROM accounts
             WHERE id=ANY($1) AND vault IS NOT NULL",
        )
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await?;
        for row in rows {
            let id: Uuid = row.try_get("id")?;
            let head: [u8; 64] = row.try_get::<&[u8], _>("head")?.try_into()?;
            pages.insert(
                id,
                DirectoryPage {
                    identity: unpack(row.try_get("identity")?)?,
                    profile: unpack(row.try_get("profile")?)?,
                    records: Vec::new(),
                    total: u64::try_from(row.try_get::<i64, _>("revision")?)?,
                    head: head.into(),
                },
            );
        }
        ensure!(pages.len() == ids.len(), missing());
        let events: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
            "SELECT e.account,e.event FROM unnest($1::uuid[],$2::bigint[]) AS c(id,pos)
             JOIN device_events e ON e.account=c.id AND e.revision>c.pos
             ORDER BY account,revision LIMIT $3",
        )
        .bind(&ids)
        .bind(&offsets)
        .bind(MAX_PAGE as i64)
        .fetch_all(&mut *tx)
        .await?;
        for (id, event) in events {
            pages
                .get_mut(&id)
                .context("missing account")?
                .records
                .push(unpack(&event)?);
        }
        tx.commit().await?;
        Ok(pages.into_values().collect())
    }

    pub async fn inventory(&self, s: Session) -> Result<Inventory> {
        let (count, renew, head): (i64, bool, Vec<u8>) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM prekeys WHERE device=d.id),
             fallback_used OR fallback_updated < now() - interval '7 days', a.head
             FROM devices d JOIN accounts a ON a.id=d.account WHERE d.id=$1 AND active",
        )
        .bind(s.device()?.uuid())
        .fetch_one(&self.db)
        .await?;
        let bytes: [u8; 64] = head
            .try_into()
            .map_err(|_| anyhow::anyhow!("bad account digest"))?;
        Ok(Inventory {
            count: count as u64,
            renew,
            head: bytes.into(),
        })
    }

    pub async fn refill(&self, s: Session, keys: Vec<Signed<Prekey>>) -> Result<()> {
        ensure!(
            keys.len() <= PREKEY_TARGET + 1 && !keys.is_empty(),
            "invalid prekey count"
        );
        let mut tx = self.db.begin().await?;
        let device = s.lock(&mut tx).await?;
        let mut ids = Vec::new();
        let mut records = Vec::new();
        for key in keys {
            key.check(&device)?;
            if key.body.fallback {
                sqlx::query("UPDATE devices SET fallback=$1,fallback_used=false,fallback_updated=now() WHERE id=$2")
                    .bind(pack(key)).bind(device.id.uuid()).execute(&mut *tx).await?;
            } else {
                ids.push(key.body.id.uuid());
                records.push(pack(key));
            }
        }
        sqlx::query(
            "INSERT INTO prekeys(id,device,signed_key) SELECT id,$1,bytes
             FROM unnest($2::uuid[],$3::bytea[]) AS k(id,bytes) ON CONFLICT DO NOTHING",
        )
        .bind(device.id.uuid())
        .bind(&ids)
        .bind(&records)
        .execute(&mut *tx)
        .await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM prekeys WHERE device=$1")
            .bind(device.id.uuid())
            .fetch_one(&mut *tx)
            .await?;
        ensure!(count <= 2 * PREKEY_TARGET as i64, "too many prekeys");
        tx.commit().await?;
        Ok(())
    }
}
