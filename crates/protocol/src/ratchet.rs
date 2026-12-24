//! Per-room device sessions. The delivery log orders each sender's controls.
//! A receive chain survives a reply so crossed same-turn sends still work.
use crate::{Bytes, Id, crypto::*, identity::*};
use anyhow::{Context, Result, ensure};
use minicbor::{Decode, Encode};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Step {
    #[n(0)]
    pub prekey: Option<Id>,
    #[n(1)]
    pub ciphertext: Bytes,
    #[n(2)]
    pub next: KemPublic,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Channel {
    #[n(0)]
    pub room: Id,
    #[n(1)]
    pub period: Id,
    #[n(2)]
    pub from: Id,
    #[n(3)]
    pub to: Id,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Header {
    #[n(0)]
    pub channel: Channel,
    #[n(1)]
    pub session: Id,
    #[n(2)]
    pub turn: u64,
    #[n(3)]
    pub index: u64,
    #[n(4)]
    pub step: Option<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Control {
    #[n(0)]
    pub header: Header,
    #[n(1)]
    pub sealed: Sealed,
}

#[derive(Clone, Encode, Decode)]
pub struct PrivatePrekey {
    #[n(0)]
    pub key: KemKey,
    #[n(1)]
    pub fallback: bool,
}

pub type Prekeys = BTreeMap<Id, PrivatePrekey>;

pub fn issue(keys: &LocalKeys, fallback: bool) -> Result<(Signed<Prekey>, PrivatePrekey)> {
    let key = KemKey::random();
    let prekey = Prekey {
        device: keys.id,
        id: Id::new(),
        key: key.public()?,
        fallback,
    };
    Ok((
        Signed::new("prekey", prekey, &keys.key)?,
        PrivatePrekey { key, fallback },
    ))
}

#[derive(Clone, Encode, Decode)]
struct Chain {
    #[n(0)]
    turn: u64,
    #[n(1)]
    index: u64,
    #[n(2)]
    chain: Secret,
}

impl Chain {
    fn advance(&mut self) -> Result<Secret> {
        self.index = self
            .index
            .checked_add(1)
            .context("control counter overflow")?;
        Ok(self.chain.advance("control-chain"))
    }
}

#[derive(Clone, Encode, Decode)]
struct Session {
    #[n(0)]
    root: Secret,
    #[n(1)]
    send: Option<Chain>,
    #[n(2)]
    recv: Option<Chain>,
    #[n(3)]
    local: Option<KemKey>,
    #[n(4)]
    remote: Option<KemPublic>,
}

impl Session {
    fn empty() -> Self {
        Self {
            root: Secret([0; 32]),
            send: None,
            recv: None,
            local: None,
            remote: None,
        }
    }

    fn step(&mut self, h: &Header, shared: &Secret) -> Chain {
        let input = self.root.extract(&shared.0, "control-step", h);
        self.root = input.derive("control-root", h.session);
        Chain {
            turn: h.turn,
            index: 0,
            chain: input.derive("control-turn", h.session),
        }
    }

    fn send(
        &mut self,
        channel: Channel,
        session: Id,
        initial: Option<&Prekey>,
        value: &Secret,
    ) -> Result<Control> {
        let mut header = Header {
            channel,
            session,
            turn: 0,
            index: 0,
            step: None,
        };
        if let Some(pk) = initial.map(|p| &p.key).or(self.remote.as_ref()) {
            let (ciphertext, shared) = pk.encapsulate()?;
            let local = KemKey::random();
            header.turn = match &self.recv {
                Some(r) => r.turn.checked_add(1).context("turn overflow")?,
                None => 0,
            };
            header.step = Some(Step {
                prekey: initial.map(|p| p.id),
                ciphertext,
                next: local.public()?,
            });
            self.send = Some(self.step(&header, &shared));
            self.local = Some(local);
            self.remote = None;
        }
        let send = self.send.as_mut().context("missing send chain")?;
        header.turn = send.turn;
        header.index = send.index;
        let sealed = send.advance()?.seal(&tagged("control", &header), value)?;
        Ok(Control { header, sealed })
    }

    fn receive(&mut self, control: &Control, first: Option<&PrivatePrekey>) -> Result<Secret> {
        let h = &control.header;
        if let Some(step) = &h.step {
            ensure!(h.index == 0, "invalid turn start");
            step.next.validate()?;
            let local = if let Some(first) = first {
                ensure!(
                    h.turn == 0 && step.prekey.is_some(),
                    "invalid initial control"
                );
                &first.key
            } else {
                ensure!(
                    step.prekey.is_none()
                        && self.send.as_ref().and_then(|s| s.turn.checked_add(1)) == Some(h.turn),
                    "unexpected control turn"
                );
                self.local.as_ref().context("unsolicited ratchet step")?
            };
            let secret = local.decapsulate(&step.ciphertext)?;
            self.recv = Some(self.step(h, &secret));
            self.local = None;
            self.remote = Some(step.next.clone());
        }
        let recv = self.recv.as_mut().context("missing receive chain")?;
        ensure!(
            recv.turn == h.turn && recv.index == h.index,
            "duplicate or out-of-order control"
        );
        recv.advance()?.open(&tagged("control", h), &control.sealed)
    }
}

type Peer = (Id, Id);

#[derive(Clone, Default, Encode, Decode)]
pub struct Ratchets {
    // Concurrent first messages can establish two sessions. Both peers choose
    // the smallest session ID for subsequent sends and can receive either.
    #[n(0)]
    peers: BTreeMap<Peer, BTreeMap<Id, Session>>,
}

/// Only this device session changes when a control arrives. Keep that
/// change tentative until the encrypted message has also been recorded.
#[must_use]
pub struct PendingReceive {
    peer: Peer,
    id: Id,
    session: Session,
    consume: Option<Id>,
}

impl PendingReceive {
    pub fn commit(self, pairs: &mut Ratchets, keys: &mut Prekeys) {
        if let Some(id) = self.consume {
            keys.remove(&id);
        }
        pairs
            .peers
            .entry(self.peer)
            .or_default()
            .insert(self.id, self.session);
    }
}

impl Ratchets {
    /// The durable outbox needs speculative copies for this distribution only.
    /// Preserve both sessions when two first messages crossed in flight.
    pub fn stage_sends(&self, room: Id, devices: &[Device]) -> Self {
        let peers = devices
            .iter()
            .filter_map(|device| {
                let key = (room, device.id);
                self.peers.get(&key).map(|sessions| (key, sessions.clone()))
            })
            .collect();
        Self { peers }
    }

    /// The client serializes sends and flushes the outbox before receiving.
    /// Older outboxes include the full set of peers and merge the same way.
    pub fn commit_sends(&mut self, staged: Self) {
        self.peers.extend(staged.peers);
    }

    pub fn needs_prekey(&self, room: Id, peer: Id) -> bool {
        self.peers.get(&(room, peer)).is_none_or(BTreeMap::is_empty)
    }

    pub fn send(
        &mut self,
        channel: Channel,
        initial: Option<&Signed<Prekey>>,
        peer: &Device,
        value: &Secret,
    ) -> Result<Control> {
        ensure!(
            channel.to == peer.id && channel.from != peer.id,
            "wrong device"
        );
        let sessions = self.peers.entry((channel.room, channel.to)).or_default();
        let (id, mut session, pk) = if let Some((id, state)) = sessions.first_key_value() {
            (*id, state.clone(), None)
        } else {
            let initial = initial.context("signed prekey required")?;
            initial.check(peer)?;
            (Id::new(), Session::empty(), Some(&initial.body))
        };
        let control = session.send(channel, id, pk, value)?;
        sessions.insert(id, session);
        Ok(control)
    }

    /// Process only after checking the distribution signature and proof.
    pub fn prepare_receive(
        &self,
        expected: &Channel,
        control: &Control,
        keys: &Prekeys,
    ) -> Result<(Secret, PendingReceive)> {
        let h = &control.header;
        ensure!(
            &h.channel == expected && expected.from != expected.to,
            "misdirected control"
        );
        let peer = (expected.room, expected.from);
        let existing = self
            .peers
            .get(&peer)
            .and_then(|sessions| sessions.get(&h.session));
        let mut consume = None;
        let (mut session, first) = if let Some(session) = existing {
            (session.clone(), None)
        } else {
            let id = h
                .step
                .as_ref()
                .and_then(|s| s.prekey)
                .context("unknown session")?;
            let prekey = keys.get(&id).context("required prekey unavailable")?;
            if !prekey.fallback {
                consume = Some(id);
            }
            (Session::empty(), Some(prekey))
        };
        let result = session.receive(control, first)?;
        Ok((
            result,
            PendingReceive {
                peer,
                id: h.session,
                session,
                consume,
            },
        ))
    }

    #[cfg(test)]
    pub(crate) fn receive(
        &mut self,
        expected: &Channel,
        control: &Control,
        keys: &mut Prekeys,
    ) -> Result<Secret> {
        let (result, update) = self.prepare_receive(expected, control, keys)?;
        update.commit(self, keys);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternating_turns_and_crossed_controls() -> Result<()> {
        for concurrent in [false, true] {
            let a = LocalKeys::fresh();
            let b = LocalKeys::fresh();
            let (pa, sa) = issue(&a, false)?;
            let (pb, sb) = issue(&b, false)?;
            let mut ka = BTreeMap::from([(pa.body.id, sa)]);
            let mut kb = BTreeMap::from([(pb.body.id, sb)]);
            let (mut ar, mut br) = (Ratchets::default(), Ratchets::default());
            let room = Id::new();
            let ab = || Channel {
                room,
                period: Id::new(),
                from: a.id,
                to: b.id,
            };
            let ba = || Channel {
                room,
                period: Id::new(),
                from: b.id,
                to: a.id,
            };
            let ad = a.device("A".into())?;
            let bd = b.device("B".into())?;
            let secret = Secret::random();
            let one = ar.send(ab(), Some(&pb), &bd, &secret)?;
            let two = ar.send(ab(), None, &bd, &secret)?;
            assert!(two.header.step.is_none());
            let crossed = if concurrent {
                Some(br.send(ba(), Some(&pa), &ad, &secret)?)
            } else {
                None
            };
            let mut invalid = one.clone();
            invalid.sealed.data[0] ^= 1;
            assert!(br.receive(&one.header.channel, &invalid, &mut kb).is_err());
            // A later failure (e.g. saving the row) discards the staged
            // session. Retrying the same delivery must still be possible.
            let before = crate::pack(&br);
            drop(br.prepare_receive(&one.header.channel, &one, &kb)?);
            assert_eq!(crate::pack(&br), before);
            assert_eq!(kb.len(), 1);
            assert!(br.receive(&one.header.channel, &one, &mut kb)?.0 == secret.0);
            assert!(kb.is_empty());
            assert!(br.receive(&one.header.channel, &one, &mut kb).is_err());
            if let Some(other) = crossed {
                ar.receive(&other.header.channel, &other, &mut ka)?;
            }
            let reply = br.send(ba(), None, &ad, &secret)?;
            assert!(br.receive(&two.header.channel, &two, &mut kb)?.0 == secret.0);
            ar.receive(&reply.header.channel, &reply, &mut ka)?;
            let other_room = Id::new();
            let (other, _) = issue(&b, false)?;
            ar.send(
                Channel {
                    room: other_room,
                    ..ab()
                },
                Some(&other),
                &bd,
                &secret,
            )?;
            let other_before = crate::pack(&ar.peers[&(other_room, b.id)]);
            for _ in 0..4 {
                let mut staged = ar.stage_sends(room, std::slice::from_ref(&bd));
                assert_eq!(staged.peers.len(), 1);
                let msg = staged.send(ab(), None, &bd, &secret)?;
                ar.commit_sends(staged);
                assert_eq!(crate::pack(&ar.peers[&(other_room, b.id)]), other_before);
                assert!(msg.header.step.is_some());
                assert!(br.receive(&msg.header.channel, &msg, &mut kb)?.0 == secret.0);
                let msg = br.send(ba(), None, &ad, &secret)?;
                assert!(ar.receive(&msg.header.channel, &msg, &mut ka)?.0 == secret.0);
            }
        }
        Ok(())
    }
}
