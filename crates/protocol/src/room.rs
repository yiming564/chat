//! Application policy is separate from the common encrypted message path.
use crate::{Hash, Id, MAX_MEMBERS, crypto::*, identity::*, label};
use anyhow::{Result, ensure};
use minicbor::{Decode, Encode};
use std::{borrow::Cow, collections::BTreeMap};

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Target {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub identity: Hash,
}

impl From<&Identity> for Target {
    fn from(user: &Identity) -> Self {
        Self {
            id: user.id,
            identity: hash("identity", user),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum Action {
    #[n(0)]
    Direct(#[n(0)] Target),
    #[n(1)]
    Group(#[n(0)] String),
    #[n(2)]
    Invite(#[n(0)] Target),
    #[n(3)]
    Accept,
    #[n(4)]
    Block,
    #[n(5)]
    Decline,
    #[n(6)]
    Remove(#[n(0)] Id),
    #[n(7)]
    Leave,
    #[n(8)]
    Transfer(#[n(0)] Id),
    #[n(9)]
    Dissolve,
    #[n(10)]
    Rename(#[n(0)] String),
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Event {
    #[n(0)]
    pub room: Id,
    #[n(1)]
    pub previous: Option<Hash>,
    #[n(2)]
    pub actor: Actor,
    #[n(3)]
    pub action: Action,
}
pub type RoomEvent = Signed<Event>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub enum RoomType {
    #[n(0)]
    Direct,
    #[n(1)]
    Group,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Room {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub kind: RoomType,
    #[n(2)]
    pub owner: Id,
    #[n(3)]
    pub title: String,
    #[n(4)]
    pub members: BTreeMap<Id, Hash>,
    #[n(5)]
    pub invitations: BTreeMap<Id, Hash>,
    #[n(6)]
    pub closed: bool,
    #[n(7)]
    pub head: Hash,
    #[n(8)]
    pub revision: u64,
}

impl Room {
    pub fn recipients(&self) -> Cow<'_, BTreeMap<Id, Hash>> {
        // Only a pending private request routes to an invited account.
        // Groups can reuse the ordered membership map even at capacity.
        if self.kind != RoomType::Direct || self.invitations.is_empty() {
            return Cow::Borrowed(&self.members);
        }
        let mut all = self.members.clone();
        all.extend(&self.invitations);
        Cow::Owned(all)
    }
    pub fn can_send(&self, user: Id) -> bool {
        !self.closed && self.members.contains_key(&user)
    }
    pub fn visible(&self, user: Id) -> bool {
        self.members.contains_key(&user) || self.invitations.contains_key(&user)
    }

    /// Validate a historical event against an already verified account log.
    pub fn apply(previous: Option<Self>, event: &RoomEvent, directory: &Directory) -> Result<Self> {
        let actor = &event.body.actor;
        ensure!(directory.identity.id == actor.user, "wrong room actor");
        let roster = directory.at(actor.head)?;
        event.verify("room-event", &roster.get(actor.device)?.key)?;
        Self::transition(previous, event, Target::from(&directory.identity))
    }

    pub fn transition(previous: Option<Self>, event: &RoomEvent, actor: Target) -> Result<Self> {
        let body = &event.body;
        let user = body.actor.user;
        ensure!(actor.id == user, "wrong signer");
        let head = hash("room-head", event);
        ensure!(
            body.previous == previous.as_ref().map(|p| p.head),
            "stale room state"
        );
        let Some(mut next) = previous else {
            let (kind, title, invitations) = match &body.action {
                Action::Direct(target) => {
                    ensure!(
                        target.id != user,
                        "cannot request a conversation with yourself"
                    );
                    (
                        RoomType::Direct,
                        String::new(),
                        BTreeMap::from([(target.id, target.identity)]),
                    )
                }
                Action::Group(name) => {
                    label(name)?;
                    (RoomType::Group, name.clone(), BTreeMap::new())
                }
                _ => anyhow::bail!("missing room creation"),
            };
            return Ok(Self {
                id: body.room,
                kind,
                owner: user,
                title,
                members: BTreeMap::from([(user, actor.identity)]),
                invitations,
                closed: false,
                head,
                revision: 1,
            });
        };
        ensure!(
            !next.closed && body.room == next.id,
            "room closed or replaced"
        );
        ensure!(
            next.members.get(&user).or(next.invitations.get(&user)) == Some(&actor.identity),
            "actor is not in the room"
        );
        let owner = next.kind == RoomType::Group && next.owner == user;
        match &body.action {
            Action::Accept => {
                let digest = next
                    .invitations
                    .remove(&user)
                    .ok_or_else(|| anyhow::anyhow!("no invitation"))?;
                ensure!(next.members.len() < MAX_MEMBERS, "room is full");
                next.members.insert(user, digest);
            }
            Action::Block if next.kind == RoomType::Direct => {
                next.closed = true;
            }
            Action::Decline if next.kind == RoomType::Group => {
                ensure!(next.invitations.remove(&user).is_some(), "no invitation");
            }
            Action::Invite(target) if owner => {
                ensure!(!next.visible(target.id), "account already in room");
                ensure!(
                    next.members.len() + next.invitations.len() < MAX_MEMBERS,
                    "room is full"
                );
                next.invitations.insert(target.id, target.identity);
            }
            Action::Remove(id) if owner && *id != user => {
                ensure!(
                    next.members.remove(id).is_some() || next.invitations.remove(id).is_some(),
                    "unknown member"
                );
            }
            Action::Leave if next.kind == RoomType::Group && !owner => {
                ensure!(next.members.remove(&user).is_some(), "not a member");
            }
            Action::Transfer(id) if owner => {
                ensure!(
                    *id != user && next.members.contains_key(id),
                    "choose another member"
                );
                next.owner = *id;
            }
            Action::Dissolve if owner => next.closed = true,
            Action::Rename(name) if owner => {
                label(name)?;
                next.title.clone_from(name);
            }
            _ => anyhow::bail!("operation not allowed in this room"),
        }
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("revision overflow"))?;
        next.head = head;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advance(state: &Room, actor: &Target, action: Action, key: &SigningKey) -> Result<Room> {
        let event = Event {
            room: state.id,
            previous: Some(state.head),
            actor: Actor {
                user: actor.id,
                device: Id::new(),
                head: state.head,
            },
            action,
        };
        Room::transition(
            Some(state.clone()),
            &Signed::new("room-event", event, key)?,
            actor.clone(),
        )
    }

    #[test]
    fn membership_boundaries() -> Result<()> {
        let key = SigningKey::random();
        let owner = Target {
            id: Id::new(),
            identity: random().into(),
        };
        let other = Target {
            id: Id::new(),
            identity: random().into(),
        };
        let mut room = Room {
            id: Id::new(),
            kind: RoomType::Group,
            owner: owner.id,
            title: "Room".into(),
            members: BTreeMap::from([(owner.id, owner.identity)]),
            invitations: BTreeMap::new(),
            closed: false,
            head: random().into(),
            revision: 1,
        };
        for _ in 1..MAX_MEMBERS - 1 {
            room.members.insert(Id::new(), random().into());
        }
        let pending = advance(&room, &owner, Action::Invite(other.clone()), &key)?;
        assert!(!pending.can_send(other.id));
        assert!(!pending.recipients().contains_key(&other.id));
        let full = advance(&pending, &other, Action::Accept, &key)?;
        assert_eq!(full.recipients().len(), 2000);
        let extra = Target {
            id: Id::new(),
            identity: random().into(),
        };
        assert!(advance(&full, &owner, Action::Invite(extra), &key).is_err());
        assert!(advance(&full, &other, Action::Dissolve, &key).is_err());
        let transferred = advance(&full, &owner, Action::Transfer(other.id), &key)?;
        let left = advance(&transferred, &owner, Action::Leave, &key)?;
        assert!(!left.visible(owner.id));
        assert!(!advance(&left, &other, Action::Dissolve, &key)?.can_send(other.id));
        Ok(())
    }
}
