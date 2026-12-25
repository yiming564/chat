//! Sender Keys for both kinds of room. The archive never supplies a live chain.
use anyhow::{Result, ensure};
use minicbor::{Decode, Encode};

use crate::{
    Bytes, Hash, Id, MAX_TEXT, ROTATE_AFTER, ROTATE_SECS, crypto::*, identity::*, proof::*,
    ratchet::*, room::Room,
};

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Binding {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub room: Id,
    #[n(2)]
    pub room_head: Hash,
    #[n(3)]
    pub actor: Actor,
    #[n(4)]
    pub roster: Hash,
    #[n(5)]
    pub created: u64,
}

impl Binding {
    pub fn channel(&self, to: Id) -> Channel {
        Channel {
            room: self.room,
            period: self.id,
            from: self.actor.device,
            to,
        }
    }

    pub fn current(&self, room: &Room, roster: Hash, time: u64) -> bool {
        self.room == room.id
            && self.room_head == room.head
            && self.roster == roster
            && room.can_send(self.actor.user)
            && self.created <= time.saturating_add(120)
            && time.saturating_sub(self.created) < ROTATE_SECS
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum Parcel {
    #[n(0)]
    Live(#[n(0)] Control),
    #[n(1)]
    Archive {
        #[n(0)]
        account: Id,
        #[n(1)]
        head: Hash,
        #[n(2)]
        capsule: Capsule,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Period {
    #[n(0)]
    pub binding: Binding,
    #[n(1)]
    pub signing: VerifyKey,
    #[n(2)]
    pub commitment: Commitment,
}
pub type Certificate = Signed<Period>;

impl Signed<Period> {
    pub fn check(&self, room: &Room, directory: &Directory) -> Result<()> {
        let b = &self.body.binding;
        ensure!(
            room.id == b.room
                && room.head == b.room_head
                && room.can_send(b.actor.user)
                && directory.identity.id == b.actor.user
                && room.members.get(&b.actor.user) == Some(&hash("identity", &directory.identity)),
            "invalid sender membership"
        );
        self.verify(
            "period",
            &directory.at(b.actor.head)?.get(b.actor.device)?.key,
        )
    }

    pub fn check_packet(&self, packet: &Packet) -> Result<()> {
        let p = &packet.body;
        ensure!(
            p.header.period == self.body.binding.id && p.header.index < ROTATE_AFTER,
            "invalid period or message index"
        );
        ensure!(
            p.content.data.len() <= MAX_TEXT + 64 && p.wrapped.data.len() == 50,
            "invalid message size"
        );
        packet.verify("message", &self.body.signing)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct MessageHeader {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub period: Id,
    #[n(2)]
    pub index: u32,
    #[n(3)]
    pub sent: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Encrypted {
    #[n(0)]
    pub header: MessageHeader,
    #[n(1)]
    pub content: Sealed,
    #[n(2)]
    pub wrapped: Sealed,
}

pub type Packet = Signed<Encrypted>;

// References live inside the signed, encrypted payload. A position in one
// account's inbox is never meaningful to another account.
pub const TEXT: u16 = 1;
pub const REPLY: u16 = 4;
pub const RECALL: u16 = 5;
pub const READ: u16 = 6;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Content {
    #[n(0)]
    pub r#type: u16,
    #[n(1)]
    pub body: Bytes,
}

impl Content {
    pub fn text(value: &str) -> Result<Self> {
        ensure!(
            !value.is_empty() && value.len() <= MAX_TEXT,
            "text must be 1 byte to 1 MiB"
        );
        Ok(Self {
            r#type: TEXT,
            body: value.as_bytes().to_vec().into(),
        })
    }
    pub fn replying_to(self, target: Id) -> Result<Self> {
        ensure!(self.can_reply(), "invalid reply body");
        Ok(Self {
            r#type: REPLY,
            body: crate::pack((target, self)).into(),
        })
    }

    fn can_reply(&self) -> bool {
        matches!(
            self.r#type,
            TEXT | crate::attachment::FILE | crate::attachment::IMAGE
        )
    }

    pub fn recall(target: Id) -> Self {
        Self {
            r#type: RECALL,
            body: crate::pack(target).into(),
        }
    }

    pub fn recall_target(&self) -> Result<Option<Id>> {
        (self.r#type == RECALL)
            .then(|| crate::unpack(&self.body))
            .transpose()
    }

    /// Account inbox positions are private and differ between members.
    /// Explicit references also avoid acknowledging gaps across a rejoin.
    pub fn read(ids: &[Id]) -> Result<Self> {
        ensure!(
            (1..=crate::MAX_PAGE).contains(&ids.len()),
            "invalid receipt size"
        );
        Ok(Self {
            r#type: READ,
            body: crate::pack(ids).into(),
        })
    }

    pub fn read_targets(&self) -> Result<Option<Vec<Id>>> {
        if self.r#type != READ {
            return Ok(None);
        }
        ensure!(
            self.body.len() <= 3 + 17 * crate::MAX_PAGE,
            "receipt too large"
        );
        let targets: Vec<Id> = crate::unpack(&self.body)?;
        ensure!(
            (1..=crate::MAX_PAGE).contains(&targets.len()),
            "invalid receipt size"
        );
        Ok(Some(targets))
    }

    fn reply(&self) -> Result<Option<(Id, Self)>> {
        if self.r#type != REPLY {
            return Ok(None);
        }
        // One CBOR pair with a UUID and one ordinary, non-nested payload.
        ensure!(self.body.len() <= MAX_TEXT + 32, "reply is too large");
        let (id, body): (Id, Self) = crate::unpack(&self.body)?;
        ensure!(body.can_reply(), "invalid reply body");
        Ok(Some((id, body)))
    }

    // Preserve the validated inner payload for the inbox. Formatting a
    // wrapped reply here would allocate another copy of up to 1 MiB.
    fn validate(&self) -> Result<Option<(Id, Self)>> {
        let reply = self.reply()?;
        let body = reply.as_ref().map_or(self, |(_, body)| body);
        body.display()?;
        Ok(reply)
    }

    pub fn display(&self) -> Result<std::borrow::Cow<'_, str>> {
        if let Some((_, inner)) = self.reply()? {
            return Ok(inner.display()?.into_owned().into());
        }
        ensure!(self.body.len() <= MAX_TEXT, "message is too large");
        match self.r#type {
            READ => {
                self.read_targets()?;
                Ok("[read]".into())
            }
            RECALL => {
                self.recall_target()?;
                Ok("[recalled]".into())
            }
            TEXT => {
                ensure!(!self.body.is_empty(), "empty text");
                Ok(std::str::from_utf8(&self.body)?.into())
            }
            crate::attachment::FILE | crate::attachment::IMAGE => Ok(self
                .attachment()?
                .ok_or_else(|| anyhow::anyhow!("invalid attachment"))?
                .description()
                .into()),
            _ => Ok("[unsupported message type]".into()),
        }
    }
}

pub struct Distribution {
    binding: Binding,
    chain: Secret,
    archive: Secret,
    parcels: Vec<Parcel>,
}

impl Distribution {
    pub fn new(binding: Binding) -> Self {
        Self {
            binding,
            chain: Secret::random(),
            archive: Secret::random(),
            parcels: vec![],
        }
    }

    pub fn add_account(&mut self, account: Id, head: Hash, key: &KemPublic) -> Result<()> {
        let capsule = key.seal(
            &tagged("period-archive", (&self.binding, account, head)),
            &self.archive,
        )?;
        self.parcels.push(Parcel::Archive {
            account,
            head,
            capsule,
        });
        Ok(())
    }

    pub fn add_device(
        &mut self,
        sessions: &mut Ratchets,
        device: &Device,
        pk: Option<&Signed<Prekey>>,
    ) -> Result<()> {
        let control = sessions.send(self.binding.channel(device.id), pk, device, &self.chain)?;
        self.parcels.push(Parcel::Live(control));
        Ok(())
    }

    pub fn finish(self, key: &SigningKey) -> Result<(Sender, Vec<Part<Parcel>>)> {
        let signing = SigningKey::random();
        let (commitment, parts) = distribute(self.parcels)?;
        let certificate = Signed::new(
            "period",
            Period {
                binding: self.binding,
                signing: signing.public()?,
                commitment,
            },
            key,
        )?;
        Ok((
            Sender {
                certificate,
                signing,
                chain: self.chain,
                archive: self.archive,
                index: 0,
            },
            parts,
        ))
    }
}

#[derive(Clone, Encode, Decode)]
pub struct Sender {
    #[n(0)]
    pub certificate: Certificate,
    #[n(1)]
    signing: SigningKey,
    #[n(2)]
    chain: Secret,
    #[n(3)]
    archive: Secret,
    #[n(4)]
    pub index: u32,
}

impl Sender {
    pub fn current(&self, room: &Room, roster: Hash, time: u64) -> bool {
        self.index < ROTATE_AFTER && self.certificate.body.binding.current(room, roster, time)
    }

    pub fn encrypt(&mut self, id: Id, time: u64, content: &Content) -> Result<Packet> {
        ensure!(self.index < ROTATE_AFTER, "rotate sender keys");
        content.validate()?;
        let header = MessageHeader {
            id,
            period: self.certificate.body.binding.id,
            index: self.index,
            sent: time,
        };
        let context = (hash("certificate", &self.certificate), &header);
        let mut chain = self.chain.clone();
        let message = chain.advance("sender-chain");
        let content = message.seal(&tagged("payload", context), content)?;
        let wrapped = self
            .archive
            .seal(&tagged("message-key", context), &message)?;
        let packet = Signed::new(
            "message",
            Encrypted {
                header,
                content,
                wrapped,
            },
            &self.signing,
        )?;
        self.chain = chain;
        self.index += 1;
        Ok(packet)
    }
}

#[derive(Clone, Encode, Decode)]
pub struct Receiver {
    #[n(0)]
    pub certificate: Certificate,
    #[n(1)]
    chain: Option<Secret>,
    #[n(2)]
    archive: Secret,
    #[n(3)]
    index: u32,
}

/// Decrypted, validated payload. The reply wrapper is a wire detail.
pub struct Opened {
    pub content: Content,
    pub reply_to: Option<Id>,
}

impl Receiver {
    /// The live path must never silently downgrade to an archived message.
    pub fn new(
        certificate: Certificate,
        account: Id,
        archive_key: &KemKey,
        part: &Part<Parcel>,
        live: Option<Secret>,
    ) -> Result<Self> {
        part.verify(&certificate.body.commitment)?;
        let Parcel::Archive {
            account: owner,
            head,
            capsule,
        } = &part.value
        else {
            anyhow::bail!("expected an archive wrap")
        };
        ensure!(account == *owner, "wrong archive recipient");
        let ad = tagged("period-archive", (&certificate.body.binding, account, head));
        let archive = archive_key.open(&ad, capsule)?;
        Ok(Self {
            certificate,
            chain: live,
            archive,
            index: 0,
        })
    }

    pub fn decrypt(&mut self, packet: &Packet) -> Result<Opened> {
        let p = &packet.body;
        self.certificate.check_packet(packet)?;
        ensure!(self.index == p.header.index, "unexpected sender index");
        let context = (hash("certificate", &self.certificate), &p.header);
        let archived: Secret = self
            .archive
            .open(&tagged("message-key", context), &p.wrapped)?;
        let mut chain = self.chain.clone();
        let key = if let Some(chain) = &mut chain {
            let key = chain.advance("sender-chain");
            ensure!(
                aws_lc_rs::constant_time::verify_slices_are_equal(&key.0, &archived.0).is_ok(),
                "archive does not match live chain"
            );
            key
        } else {
            archived
        };
        let content: Content = key.open(&tagged("payload", context), &p.content)?;
        let opened = match content.validate()? {
            Some((id, inner)) => Opened {
                content: inner,
                reply_to: Some(id),
            },
            None => Opened {
                content,
                reply_to: None,
            },
        };
        self.chain = chain;
        self.index += 1;
        Ok(opened)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{now, pack, unpack};
    #[test]
    fn sending_period_boundaries_and_unknown_content() -> Result<()> {
        let owner = Id::new();
        let room = Room {
            id: Id::new(),
            kind: crate::room::RoomType::Group,
            owner,
            title: "test".into(),
            members: std::collections::BTreeMap::from([(owner, random().into())]),
            invitations: Default::default(),
            closed: false,
            head: random().into(),
            revision: 1,
        };
        let roster = random().into();
        let created = now();
        let binding = Binding {
            id: Id::new(),
            room: room.id,
            room_head: room.head,
            actor: Actor {
                user: owner,
                device: Id::new(),
                head: random().into(),
            },
            roster,
            created,
        };
        let mut period = Distribution::new(binding);
        let archive = KemKey::random();
        period.add_account(owner, random().into(), &archive.public()?)?;
        let (mut sender, parts) = period.finish(&SigningKey::random())?;
        assert!(sender.current(&room, roster, created + ROTATE_SECS - 1));
        assert!(!sender.current(&room, roster, created + ROTATE_SECS));
        assert!(!sender.current(&room, random().into(), created));
        assert!(!sender.current(
            &Room {
                head: random().into(),
                ..room.clone()
            },
            roster,
            created
        ));
        assert!(!sender.current(
            &Room {
                closed: true,
                ..room.clone()
            },
            roster,
            created
        ));
        let future = Content {
            r#type: 42,
            body: vec![255].into(),
        };
        let packet = sender.encrypt(Id::new(), created, &future)?;
        let mut receiver =
            Receiver::new(sender.certificate.clone(), owner, &archive, &parts[0], None)?;
        assert_eq!(
            receiver.decrypt(&packet)?.content.display()?,
            "[unsupported message type]"
        );
        // A reference must still fit the packet limit at the text boundary.
        let target = packet.body.header.id;
        let reply = Content::text(&"a".repeat(MAX_TEXT))?.replying_to(target)?;
        assert!(reply.clone().replying_to(target).is_err());
        assert!(Content::recall(target).replying_to(target).is_err());
        let packet = sender.encrypt(Id::new(), created, &reply)?;
        let opened = receiver.decrypt(&packet)?;
        assert_eq!(
            (opened.reply_to, opened.content.body.len()),
            (Some(target), MAX_TEXT)
        );
        let packet = sender.encrypt(Id::new(), created, &Content::recall(target))?;
        assert_eq!(
            receiver.decrypt(&packet)?.content.recall_target()?,
            Some(target)
        );
        sender.index = ROTATE_AFTER;
        assert!(!sender.current(&room, roster, created));
        Ok(())
    }

    #[test]
    fn one_ciphertext_live_and_backup() -> Result<()> {
        let alice = LocalKeys::fresh();
        let bob = LocalKeys::fresh();
        let archive = KemKey::random();
        let user = Id::new();
        let a = Actor {
            user: Id::new(),
            device: alice.id,
            head: random().into(),
        };
        let binding = Binding {
            id: Id::new(),
            room: Id::new(),
            actor: a,
            room_head: random().into(),
            roster: random().into(),
            created: now(),
        };
        let mut distribution = Distribution::new(binding.clone());
        distribution.add_account(user, random().into(), &archive.public()?)?;
        let (pk, sk) = issue(&bob, true)?;
        let mut keys = Prekeys::from([(pk.body.id, sk)]);
        distribution.add_device(
            &mut Ratchets::default(),
            &bob.device("bob".into())?,
            Some(&pk),
        )?;
        let (mut sender, parts) = distribution.finish(&alice.key)?;
        let cert = sender.certificate.clone();
        parts[1].verify(&cert.body.commitment)?;
        let Parcel::Live(control) = &parts[1].value else {
            unreachable!()
        };
        let live = Ratchets::default().receive(&binding.channel(bob.id), control, &mut keys)?;
        assert_eq!(keys.len(), 1);
        let mut current = Receiver::new(cert.clone(), user, &archive, &parts[0], Some(live))?;
        let mut restored = Receiver::new(cert, user, &archive, &parts[0], None)?;
        let content = Content::text("hello")?;
        for i in 0..ROTATE_AFTER {
            let packet = sender.encrypt(Id::new(), now(), &content)?;
            if i == 0 {
                let mut corrupt = packet.clone();
                corrupt.body.wrapped.data[0] ^= 1;
                assert!(current.decrypt(&corrupt).is_err());
            }
            let opened = current.decrypt(&unpack(&pack(&packet))?)?;
            assert_eq!(opened.reply_to, None);
            assert_eq!(opened.content, content);
            assert_eq!(restored.decrypt(&packet)?.content, content);
            if i == 0 {
                assert!(current.decrypt(&packet).is_err());
            }
        }
        assert!(sender.encrypt(Id::new(), now(), &content).is_err());
        assert!(Content::text(&"a".repeat(MAX_TEXT + 1)).is_err());
        Ok(())
    }
}
