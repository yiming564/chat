//! Store each ciphertext once. Access follows actual message deliveries,
//! including delayed acceptance and historical group membership.
use crate::{
    App, Tx,
    auth::Session,
    web::{conflict, invalid, missing},
};
use anyhow::{Result, ensure};
use chat_protocol::{
    attachment::*,
    crypto::{Sealed, sha},
    room::Room,
    *,
};

impl App {
    pub async fn upload_status(&self, session: Session, file: Upload) -> Result<u32> {
        let count = file.count()?;
        let n: Option<i32> = sqlx::query_scalar(
            "SELECT next_index FROM uploads WHERE id=$1 AND device=$2 AND room=$3 AND size_bytes=$4")
            .bind(file.message.uuid()).bind(session.device()?.uuid())
            .bind(file.room.uuid()).bind(file.size as i64).fetch_optional(&self.db).await?;
        let n = n.unwrap_or(0) as u32;
        ensure!(n <= count, conflict("invalid upload state"));
        Ok(n)
    }

    pub async fn put_chunk(
        &self,
        session: Session,
        file: Upload,
        index: u32,
        data: Sealed,
    ) -> Result<()> {
        ensure!(
            file.size <= self.settings.max_attachment_bytes,
            invalid("file exceeds the configured attachment limit")
        );
        file.check(index, &data)?;
        let mut tx = self.db.begin().await?;
        session.lock(&mut tx).await?;
        let room: Option<Vec<u8>> = sqlx::query_scalar("SELECT state FROM rooms WHERE id=$1")
            .bind(file.room.uuid())
            .fetch_optional(&mut *tx)
            .await?;
        ensure!(
            unpack::<Room>(&room.ok_or_else(missing)?)?.can_send(session.user),
            conflict("not an active sender")
        );
        let id = file.message.uuid();
        let device = session.device()?.uuid();
        if index == 0 {
            sqlx::query("INSERT INTO uploads(id,room,device,size_bytes) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
                .bind(id).bind(file.room.uuid()).bind(device).bind(file.size as i64).execute(&mut *tx).await?;
        }
        let next: Option<i32> = sqlx::query_scalar(
            "SELECT next_index FROM uploads WHERE id=$1 AND room=$2 AND device=$3
             AND size_bytes=$4 AND NOT committed FOR UPDATE",
        )
        .bind(id)
        .bind(file.room.uuid())
        .bind(device)
        .bind(file.size as i64)
        .fetch_optional(&mut *tx)
        .await?;
        let next = next.ok_or_else(|| conflict("upload unavailable"))? as u32;
        ensure!(index <= next, conflict("missing previous chunk"));
        let encoded = pack(&data);
        let digest = sha(&encoded);
        if index < next {
            let old: Vec<u8> = sqlx::query_scalar(
                "SELECT digest FROM attachment_chunks WHERE upload=$1 AND ordinal=$2",
            )
            .bind(id)
            .bind(index as i32)
            .fetch_one(&mut *tx)
            .await?;
            ensure!(old == digest[..], conflict("mismatched file chunk"));
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO attachment_chunks(upload,ordinal,digest,ciphertext) VALUES($1,$2,$3,$4)",
        )
        .bind(id)
        .bind(index as i32)
        .bind(&digest[..])
        .bind(encoded)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE uploads SET next_index=next_index+1,updated_at=now() WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn download(&self, session: Session, id: Id, index: u32) -> Result<Sealed> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT c.ciphertext FROM attachment_chunks c JOIN uploads u ON u.id=c.upload
             JOIN deliveries d ON d.message=u.id
             WHERE u.id=$1 AND u.committed AND c.ordinal=$2 AND d.account=$3",
        )
        .bind(id.uuid())
        .bind(i32::try_from(index)?)
        .bind(session.user.uuid())
        .fetch_optional(&self.db)
        .await?;
        unpack(&raw.ok_or_else(missing)?)
    }
}

/// Resolve the upload under the same transaction as the message and inboxes.
/// Recheck the complete, ordered list of digests without reading large blobs.
pub async fn commit(
    tx: &mut Tx<'_>,
    device: Id,
    room: Id,
    message: Id,
    uploaded: Uploaded,
) -> Result<()> {
    let file = Upload {
        room,
        message,
        size: uploaded.size,
    };
    let updated = sqlx::query(
        "UPDATE uploads SET committed=true WHERE id=$1 AND device=$2 AND room=$3
         AND size_bytes=$4 AND next_index=$5 AND NOT committed",
    )
    .bind(message.uuid())
    .bind(device.uuid())
    .bind(room.uuid())
    .bind(file.size as i64)
    .bind(file.count()? as i32)
    .execute(&mut **tx)
    .await?;
    ensure!(
        updated.rows_affected() == 1,
        conflict("incomplete attachment")
    );
    let raw: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT digest FROM attachment_chunks WHERE upload=$1 ORDER BY ordinal")
            .bind(message.uuid())
            .fetch_all(&mut **tx)
            .await?;
    let digests = raw
        .into_iter()
        .map(|bytes| {
            let digest: [u8; 64] = bytes.as_slice().try_into()?;
            Ok(Hash::from(digest))
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        file.digest(&digests)? == uploaded.digest,
        conflict("mismatched attachment digest")
    );
    Ok(())
}
