use crate::{
    App, Tx,
    auth::Session,
    batches, rooms,
    web::{conflict, missing, unauthorized},
};
use anyhow::{Result, ensure};
use chat_protocol::{api::*, crypto::*, identity::*, message::*, room::Room, *};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn directory_heads(rows: Vec<(Uuid, Vec<u8>)>) -> Result<BTreeMap<Id, Hash>> {
    let mut heads = BTreeMap::new();
    for (id, bytes) in rows {
        let digest: [u8; 64] = bytes.as_slice().try_into()?;
        heads.insert(Id::try_from(id)?, Hash::from(digest));
    }
    Ok(heads)
}

impl App {
    /// A cache hint only. Post still rechecks every head under the row locks.
    pub async fn roster(
        &self,
        s: Session,
        room: Id,
        known: Hash,
        head: Option<Hash>,
    ) -> Result<BTreeMap<Id, Hash>> {
        let state: Option<Vec<u8>> = sqlx::query_scalar("SELECT state FROM rooms WHERE id=$1")
            .bind(room.uuid())
            .fetch_optional(&self.db)
            .await?;
        let state: Room = unpack(&state.ok_or_else(missing)?)?;
        ensure!(state.can_send(s.user), unauthorized());
        ensure!(
            head.is_none_or(|h| h == state.head),
            conflict("room changed. Sync again")
        );
        let ids: Vec<_> = state.recipients().keys().map(|id| id.uuid()).collect();
        let rows = sqlx::query_as("SELECT id,head FROM accounts WHERE id=ANY($1)")
            .bind(&ids)
            .fetch_all(&self.db)
            .await?;
        let heads = directory_heads(rows)?;
        ensure!(heads.len() == ids.len(), missing());
        Ok(if hash("roster", &heads) == known {
            BTreeMap::new()
        } else {
            heads
        })
    }

    pub async fn claim(&self, s: Session, room: Id, ids: Vec<Id>) -> Result<Vec<Signed<Prekey>>> {
        ensure!(
            !ids.is_empty() && ids.len() <= MAX_PAGE,
            "invalid prekey page"
        );
        self.throttle(&format!("claim:{}", s.device()?), 600, 60)
            .await?;
        let mut tx = self.db.begin().await?;
        let state = rooms::locked(&mut tx, room).await?;
        ensure!(state.can_send(s.user), unauthorized());
        let recipients: Vec<Uuid> = state.recipients().keys().map(|id| id.uuid()).collect();
        let targets: Vec<Uuid> = ids.iter().map(|id| id.uuid()).collect();
        // Include the caller in the lock order. Claims in two different rooms
        // can otherwise lock one another's sender device in opposite order.
        let caller = s.device()?.uuid();
        ensure!(!targets.contains(&caller), "cannot claim own prekey");
        let eligible: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM devices WHERE active AND account=ANY($1) AND (id=ANY($2) OR id=$3)
             ORDER BY id FOR UPDATE",
        )
        .bind(&recipients)
        .bind(&targets)
        .bind(caller)
        .fetch_all(&mut *tx)
        .await?;
        ensure!(
            eligible.len() == ids.len() + 1 && eligible.contains(&caller),
            conflict("prekey recipients changed")
        );
        s.lock(&mut tx).await?;
        let mut rows: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
            "WITH chosen AS (
               SELECT chosen.id FROM unnest($1::uuid[]) AS d(device_id)
               CROSS JOIN LATERAL (SELECT id FROM prekeys WHERE device=d.device_id ORDER BY id LIMIT 1) chosen
             ) DELETE FROM prekeys p USING chosen c WHERE p.id=c.id RETURNING device,signed_key")
            .bind(&targets).fetch_all(&mut *tx).await?;
        let used: BTreeSet<_> = rows.iter().map(|r| r.0).collect();
        let fallback: Vec<Uuid> = targets
            .into_iter()
            .filter(|id| !used.contains(id))
            .collect();
        if !fallback.is_empty() {
            let fallback: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
                "UPDATE devices SET fallback_used=true WHERE id=ANY($1) RETURNING id,fallback",
            )
            .bind(&fallback)
            .fetch_all(&mut *tx)
            .await?;
            rows.extend(fallback);
        }
        tx.commit().await?;
        rows.iter().map(|(_, bytes)| unpack(bytes)).collect()
    }

    pub async fn post(
        &self,
        s: Session,
        packet: Packet,
        initial: Option<Box<Certificate>>,
        attachment: Option<attachment::Uploaded>,
        parts: Option<Vec<proof::Part<Parcel>>>,
    ) -> Result<()> {
        ensure!(
            parts.is_none() || initial.is_some(),
            "unexpected distribution"
        );
        let mut tx = self.db.begin().await?;
        let h = &packet.body.header;
        let first = initial.is_some();
        let certificate = match initial {
            Some(cert) => *cert,
            None => {
                let raw: Option<Vec<u8>> =
                    sqlx::query_scalar("SELECT certificate FROM periods WHERE id=$1")
                        .bind(h.period.uuid())
                        .fetch_optional(&mut *tx)
                        .await?;
                unpack(&raw.ok_or_else(|| conflict("unknown period"))?)?
            }
        };
        let b = &certificate.body.binding;
        ensure!(
            s.user == b.actor.user && s.device()? == b.actor.device,
            unauthorized()
        );
        certificate.check_packet(&packet)?;
        let room = rooms::locked(&mut tx, b.room).await?;
        let encoded = pack(&packet);
        // Serialize same-room retries before checking the idempotency key.
        let duplicate: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT m.packet FROM messages m JOIN periods p ON p.id=m.period WHERE m.id=$1 AND p.device=$2",
        )
            .bind(h.id.uuid()).bind(s.device()?.uuid()).fetch_optional(&mut *tx).await?;
        if let Some(previous) = duplicate {
            ensure!(previous == encoded, conflict("message ID reused"));
            return Ok(());
        }
        ensure!(room.can_send(s.user), conflict("not an active sender"));
        let recipients: Vec<Uuid> = room.recipients().keys().map(|id| id.uuid()).collect();
        // All sends that affect a common inbox take account locks in UUID
        // order. Delivery positions are visible in transaction commit order.
        let rows: Vec<(Uuid, Vec<u8>)> =
            sqlx::query_as("SELECT id,head FROM accounts WHERE id=ANY($1) ORDER BY id FOR UPDATE")
                .bind(&recipients)
                .fetch_all(&mut *tx)
                .await?;
        let heads = directory_heads(rows)?;
        ensure!(
            heads.get(&s.user) == Some(&b.actor.head)
                && b.current(&room, hash("roster", &heads), now()),
            conflict("room, device roster or key period changed")
        );
        let device = s.lock(&mut tx).await?;
        if first {
            ensure!(h.index == 0, conflict("a new period must start at zero"));
            certificate.verify("period", &device.key)?;
            if let Some(parts) = parts {
                batches::insert(&mut tx, s.user, device.id, b.id, &parts).await?;
            }
            commit_period(&mut tx, &room, &certificate, &heads, &recipients).await?;
        }
        let result = sqlx::query(
            "UPDATE periods SET next_index=next_index+1
            WHERE id=$1 AND device=$2 AND next_index=$3 AND room=$4",
        )
        .bind(h.period.uuid())
        .bind(device.id.uuid())
        .bind(i32::try_from(h.index)?)
        .bind(room.id.uuid())
        .execute(&mut *tx)
        .await?;
        ensure!(
            result.rows_affected() == 1,
            conflict("out-of-order sender index")
        );
        let pos: i64 =
            sqlx::query_scalar("UPDATE rooms SET sent=sent+1 WHERE id=$1 RETURNING sent")
                .bind(room.id.uuid())
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query(
            "INSERT INTO messages(id,room,room_position,period,packet) VALUES($1,$2,$3,$4,$5)",
        )
        .bind(h.id.uuid())
        .bind(room.id.uuid())
        .bind(pos)
        .bind(h.period.uuid())
        .bind(&encoded)
        .execute(&mut *tx)
        .await?;
        if let Some(file) = attachment {
            ensure!(
                file.size <= self.settings.max_attachment_bytes,
                crate::web::invalid("attachment too large")
            );
            crate::attachments::commit(&mut tx, device.id, room.id, h.id, file).await?;
        }
        // Pending direct requests include the invitee in key distribution,
        // but only members get inbox positions until the request is accepted.
        let visible = if recipients.len() == room.members.len() {
            recipients
        } else {
            room.members.keys().map(|id| id.uuid()).collect()
        };
        sqlx::query(
            "WITH inbox AS (
                UPDATE accounts SET delivered=delivered+1 WHERE id=ANY($1) RETURNING id,delivered
            ) INSERT INTO deliveries(account,position,message) SELECT id,delivered,$2 FROM inbox",
        )
        .bind(&visible)
        .bind(h.id.uuid())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.wake(room.members.keys().copied());
        Ok(())
    }

    pub async fn pull(&self, s: Session, after: u64) -> Result<(Vec<Delivery>, bool)> {
        // Leave room in the CBOR frame for delivery positions and envelopes.
        // Look one row ahead before filtering by bytes. Even a short page
        // can have a successor when messages approach the text size limit.
        let rows: Vec<(i64, Vec<u8>, bool)> = sqlx::query_as(
            "WITH page AS (
               SELECT d.position,m.packet FROM deliveries d JOIN messages m ON m.id=d.message
               WHERE d.account=$1 AND d.position>$2 ORDER BY d.position LIMIT $3
             ) SELECT position,packet,more FROM (
               SELECT position,packet,lead(position) OVER w IS NOT NULL AS more,
                      sum(octet_length(packet)) OVER w AS bytes FROM page WINDOW w AS (ORDER BY position)
             ) bounded WHERE bytes<=$4::bigint ORDER BY position LIMIT $5",
        )
        .bind(s.user.uuid())
        .bind(i64::try_from(after)?)
        .bind((MAX_PAGE + 1) as i64)
        .bind((MAX_FRAME * 3 / 4) as i64)
        .bind(MAX_PAGE as i64)
        .fetch_all(&self.db)
        .await?;
        let more = rows.last().is_some_and(|r| r.2);
        let deliveries = rows
            .into_iter()
            .map(|(position, bytes, _)| {
                Ok(Delivery {
                    position: position as u64,
                    packet: unpack(&bytes)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok((deliveries, more))
    }

    pub async fn materials(&self, s: Session, period: Id) -> Result<Materials> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT p.certificate FROM periods p WHERE p.id=$1 AND EXISTS (
                SELECT 1 FROM messages m JOIN deliveries d ON m.id=d.message WHERE m.period=p.id AND d.account=$2)",
        )
            .bind(period.uuid()).bind(s.user.uuid()).fetch_optional(&self.db).await?;
        let certificate = unpack(&raw.ok_or_else(missing)?)?;
        let archive = batches::read(self, period.uuid(), s.user, false)
            .await?
            .ok_or_else(missing)?;
        let live = batches::read(self, period.uuid(), s.device()?, true).await?;
        Ok(Materials {
            certificate,
            archive,
            live,
        })
    }
}

async fn commit_period(
    tx: &mut Tx<'_>,
    room: &Room,
    cert: &Certificate,
    heads: &BTreeMap<Id, Hash>,
    recipients: &[Uuid],
) -> Result<()> {
    let b = &cert.body.binding;
    let devices: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM devices WHERE account=ANY($1) AND active AND id<>$2")
            .bind(recipients)
            .bind(b.actor.device.uuid())
            .fetch_all(&mut **tx)
            .await?;
    let mut expected: BTreeSet<_> = heads.keys().map(|id| (*id, false)).collect();
    for device in devices {
        expected.insert((device.try_into()?, true));
    }
    ensure!(
        cert.body.commitment.count == expected.len() as u64,
        conflict("roster size changed")
    );
    batches::finish::<Parcel>(tx, b.actor.device, b.id, expected, b.actor.user, |part| {
        part.verify(&cert.body.commitment)?;
        match &part.value {
            Parcel::Live(control) => {
                ensure!(
                    control.header.channel == b.channel(control.header.channel.to),
                    "wrong control context"
                );
            }
            Parcel::Archive { account, head, .. } => {
                ensure!(heads.get(account) == Some(head), "wrong archive revision")
            }
        }
        Ok(())
    })
    .await?;
    sqlx::query("INSERT INTO periods(id,room,device,certificate) VALUES($1,$2,$3,$4)")
        .bind(b.id.uuid())
        .bind(room.id.uuid())
        .bind(b.actor.device.uuid())
        .bind(pack(cert))
        .execute(&mut **tx)
        .await?;
    Ok(())
}
