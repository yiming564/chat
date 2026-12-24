use crate::{
    App, Tx,
    auth::Session,
    web::{conflict, missing, unauthorized},
};
use anyhow::{Result, ensure};
use chat_protocol::{api::RoomPage, crypto::*, identity::Identity, room::*, *};
use std::collections::BTreeSet;
use uuid::Uuid;

pub async fn locked(tx: &mut Tx<'_>, id: Id) -> Result<Room> {
    let bytes: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT state FROM rooms WHERE id=$1 FOR UPDATE")
            .bind(id.uuid())
            .fetch_optional(&mut **tx)
            .await?;
    unpack(&bytes.ok_or_else(missing)?)
}

impl App {
    pub async fn rooms(&self, s: Session, after: Option<Id>) -> Result<Vec<RoomPage>> {
        let rows: Vec<(Uuid, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT room,through_revision,head FROM room_access WHERE account=$1
             AND ($2::uuid IS NULL OR room>$2) ORDER BY room LIMIT $3",
        )
        .bind(s.user.uuid())
        .bind(after.map(Id::uuid))
        .bind(MAX_PAGE as i64)
        .fetch_all(&self.db)
        .await?;
        rows.into_iter()
            .map(|(room, revision, bytes)| {
                let digest: [u8; 64] = bytes.as_slice().try_into()?;
                Ok(RoomPage {
                    id: room.try_into()?,
                    revision: revision as u64,
                    head: digest.into(),
                })
            })
            .collect()
    }

    pub async fn events(&self, s: Session, room: Id, after: u64) -> Result<Vec<RoomEvent>> {
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT e.event FROM room_access a JOIN room_events e ON e.room=a.room
             WHERE a.account=$1 AND a.room=$2 AND e.revision>$3 AND e.revision<=a.through_revision
             ORDER BY e.revision LIMIT $4",
        )
        .bind(s.user.uuid())
        .bind(room.uuid())
        .bind(i64::try_from(after)?)
        .bind(MAX_PAGE as i64)
        .fetch_all(&self.db)
        .await?;
        rows.iter().map(|raw| unpack(raw)).collect()
    }

    pub async fn change_room(&self, s: Session, event: RoomEvent) -> Result<Id> {
        let e = &event.body;
        ensure!(
            e.actor.user == s.user && e.actor.device == s.device()?,
            unauthorized()
        );
        let mut tx = self.db.begin().await?;
        let current = if e.previous.is_some() {
            Some(locked(&mut tx, e.room).await?)
        } else {
            None
        };
        let mut viewers = BTreeSet::new();
        if let Some(prior) = &current {
            if prior.head == hash("room-head", &event) {
                return Ok(prior.id);
            }
            ensure!(e.previous == Some(prior.head), conflict("room changed"));
            viewers.extend(
                prior
                    .members
                    .keys()
                    .chain(prior.invitations.keys())
                    .copied(),
            );
        }
        let (bytes, head): (Vec<u8>, Vec<u8>) =
            sqlx::query_as("SELECT identity,head FROM accounts WHERE id=$1 FOR UPDATE")
                .bind(s.user.uuid())
                .fetch_one(&mut *tx)
                .await?;
        ensure!(head == e.actor.head[..], conflict("device roster changed"));
        let device = s.lock(&mut tx).await?;
        event.verify("room-event", &device.key)?;
        let actor: Identity = unpack(&bytes)?;
        let next = Room::transition(current, &event, Target::from(&actor))?;
        if let Action::Direct(target) | Action::Invite(target) = &e.action {
            let bytes: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT identity FROM accounts WHERE id=$1 AND vault IS NOT NULL",
            )
            .bind(target.id.uuid())
            .fetch_optional(&mut *tx)
            .await?;
            ensure!(
                Target::from(&unpack::<Identity>(&bytes.ok_or_else(missing)?)?) == *target,
                conflict("recipient identity changed")
            );
        }
        if e.previous.is_none() {
            let pair = match &e.action {
                Action::Direct(target) => {
                    Some((s.user.min(target.id).uuid(), s.user.max(target.id).uuid()))
                }
                _ => None,
            };
            let inserted = sqlx::query(
                "INSERT INTO rooms(id,state,direct_low,direct_high)
                VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
            )
            .bind(next.id.uuid())
            .bind(pack(&next))
            .bind(pair.map(|p| p.0))
            .bind(pair.map(|p| p.1))
            .execute(&mut *tx)
            .await?;
            if inserted.rows_affected() == 0 {
                let (low, high) = pair.ok_or_else(|| conflict("room ID exists"))?;
                let existing: Vec<u8> = sqlx::query_scalar(
                    "SELECT state FROM rooms WHERE direct_low=$1 AND direct_high=$2",
                )
                .bind(low)
                .bind(high)
                .fetch_one(&mut *tx)
                .await?;
                let existing: Room = unpack(&existing)?;
                ensure!(
                    !existing.closed,
                    conflict("private conversation unavailable")
                );
                return Ok(existing.id);
            }
        } else {
            sqlx::query("UPDATE rooms SET state=$2 WHERE id=$1")
                .bind(next.id.uuid())
                .bind(pack(&next))
                .execute(&mut *tx)
                .await?;
        }
        // People removed by the transition also receive its final revision.
        viewers.extend(next.members.keys().chain(next.invitations.keys()).copied());
        let ids: Vec<Uuid> = viewers.iter().map(|v| v.uuid()).collect();
        let revision = i64::try_from(next.revision)?;
        sqlx::query("INSERT INTO room_events(room,revision,head,event) VALUES($1,$2,$3,$4)")
            .bind(next.id.uuid())
            .bind(revision)
            .bind(&next.head[..])
            .bind(pack(&event))
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO room_access(account,room,through_revision,head)
                     SELECT unnest($1::uuid[]),$2,$3,$4
                     ON CONFLICT(account,room) DO UPDATE SET through_revision=$3,head=$4",
        )
        .bind(&ids)
        .bind(next.id.uuid())
        .bind(revision)
        .bind(&next.head[..])
        .execute(&mut *tx)
        .await?;
        // No deliveries exist for a private recipient until they sign acceptance.
        if next.kind == RoomType::Direct && e.action == Action::Accept {
            let count = sqlx::query(
                "INSERT INTO deliveries(account,position,message)
                 SELECT a.id,a.delivered+m.room_position,m.id FROM accounts a
                 CROSS JOIN messages m WHERE a.id=$1 AND m.room=$2",
            )
            .bind(s.user.uuid())
            .bind(next.id.uuid())
            .execute(&mut *tx)
            .await?
            .rows_affected();
            sqlx::query("UPDATE accounts SET delivered=delivered+$2 WHERE id=$1")
                .bind(s.user.uuid())
                .bind(i64::try_from(count)?)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.wake(viewers);
        Ok(next.id)
    }
}
