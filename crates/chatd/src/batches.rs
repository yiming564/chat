//! Upload fan-out in bounded stages. Nothing is readable before commit.
use crate::{App, Tx, auth::Session, web::conflict};
use anyhow::{Result, ensure};
use chat_protocol::{identity::Grant, message::Parcel, proof::Part, *};
use minicbor::Encode;
use std::collections::BTreeSet;
use uuid::Uuid;

pub trait Item: Encode<()> {
    const KIND: i16;
    fn recipient(&self, account: Id) -> (Id, bool);
}

impl Item for Grant {
    const KIND: i16 = 1;
    fn recipient(&self, account: Id) -> (Id, bool) {
        (self.target.unwrap_or(account), self.target.is_some())
    }
}

impl Item for Parcel {
    const KIND: i16 = 2;
    fn recipient(&self, _: Id) -> (Id, bool) {
        match self {
            Self::Live(c) => (c.header.channel.to, true),
            Self::Archive { account, .. } => (*account, false),
        }
    }
}

impl App {
    pub async fn stage<T: Item>(&self, session: Session, id: Id, parts: &[Part<T>]) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let owner = if let Some(device) = session.device {
            session.lock(&mut tx).await?;
            device
        } else {
            // Password sessions can stage archive grants for their own account.
            ensure!(T::KIND == Grant::KIND, crate::web::unauthorized());
            let raw: Vec<u8> =
                sqlx::query_scalar("SELECT vault FROM accounts WHERE id=$1 FOR SHARE")
                    .bind(session.user.uuid())
                    .fetch_one(&mut *tx)
                    .await?;
            let vault: crypto::Signed<identity::Vault> = unpack(&raw)?;
            ensure!(
                session.password()? == vault.body.revision,
                crate::web::unauthorized()
            );
            session.user
        };
        insert(&mut tx, session.user, owner, id, parts).await?;
        tx.commit().await?;
        Ok(())
    }
}

pub async fn insert<T: Item>(
    tx: &mut Tx<'_>,
    account: Id,
    device: Id,
    batch: Id,
    parts: &[Part<T>],
) -> Result<()> {
    ensure!(
        !parts.is_empty() && parts.len() <= MAX_PAGE,
        "invalid batch size"
    );
    let result: Option<bool> = sqlx::query_scalar(
        "INSERT INTO batches(id,owner_device,purpose) VALUES ($1,$2,$3)
         ON CONFLICT(id) DO UPDATE SET id=EXCLUDED.id
         WHERE batches.owner_device=EXCLUDED.owner_device AND batches.purpose=EXCLUDED.purpose
         RETURNING committed",
    )
    .bind(batch.uuid())
    .bind(device.uuid())
    .bind(T::KIND)
    .fetch_optional(&mut **tx)
    .await?;
    if result == Some(true) {
        return Ok(());
    }
    ensure!(
        result == Some(false),
        conflict("distribution ID already in use")
    );
    let mut indices = Vec::new();
    let mut targets = Vec::new();
    let mut flags = Vec::new();
    let mut data = Vec::new();
    for part in parts {
        let (target, flag) = part.value.recipient(account);
        indices.push(i64::try_from(part.index)?);
        targets.push(target.uuid());
        flags.push(flag);
        let raw = pack(part);
        ensure!(raw.len() <= 12 * 1024, "oversized part");
        data.push(raw);
    }
    let inserted = sqlx::query(
        "INSERT INTO parts(batch,ordinal,target,per_device,part)
         SELECT $1,* FROM unnest($2::bigint[],$3::uuid[],$4::boolean[],$5::bytea[])
         ON CONFLICT(batch,ordinal) DO UPDATE SET ordinal=EXCLUDED.ordinal
         WHERE parts.part=EXCLUDED.part",
    )
    .bind(batch.uuid())
    .bind(&indices)
    .bind(&targets)
    .bind(&flags)
    .bind(&data)
    .execute(&mut **tx)
    .await?;
    ensure!(
        inserted.rows_affected() == parts.len() as u64,
        conflict("distribution changed during retry")
    );
    Ok(())
}

pub async fn finish<T: Item + for<'a> minicbor::Decode<'a, ()>>(
    tx: &mut Tx<'_>,
    owner: Id,
    batch: Id,
    mut expected: BTreeSet<(Id, bool)>,
    account: Id,
    check: impl Fn(&Part<T>) -> Result<()>,
) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE batches SET committed=true
         WHERE id=$1 AND owner_device=$2 AND purpose=$3 AND NOT committed",
    )
    .bind(batch.uuid())
    .bind(owner.uuid())
    .bind(T::KIND)
    .execute(&mut **tx)
    .await?;
    ensure!(
        changed.rows_affected() == 1,
        conflict("missing or committed distribution")
    );
    let mut cursor = -1i64;
    loop {
        let rows: Vec<(i64,Vec<u8>)> = sqlx::query_as(
            "SELECT ordinal,part FROM parts WHERE batch=$1 AND ordinal>$2 ORDER BY ordinal LIMIT $3",
        )
        .bind(batch.uuid())
        .bind(cursor)
        .bind(MAX_PAGE as i64)
        .fetch_all(&mut **tx)
        .await?;
        for (index, bytes) in &rows {
            let part: Part<T> = unpack(bytes)?;
            ensure!(
                *index == cursor + 1
                    && part.index == *index as u64
                    && expected.remove(&part.value.recipient(account)),
                "incorrect distribution recipients"
            );
            check(&part)?;
            cursor = *index;
        }
        if rows.len() < MAX_PAGE {
            break;
        }
    }
    ensure!(expected.is_empty(), conflict("incomplete distribution"));
    Ok(())
}

pub async fn read<T: Item + for<'a> minicbor::Decode<'a, ()>>(
    app: &App,
    batch: Uuid,
    target: Id,
    device: bool,
) -> Result<Option<Part<T>>> {
    let data: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT p.part FROM parts p JOIN batches b ON b.id=p.batch
         WHERE p.batch=$1 AND p.target=$2 AND p.per_device=$3 AND b.committed AND b.purpose=$4",
    )
    .bind(batch)
    .bind(target.uuid())
    .bind(device)
    .bind(T::KIND)
    .fetch_optional(&app.db)
    .await?;
    data.map(|bytes| unpack(&bytes)).transpose()
}
