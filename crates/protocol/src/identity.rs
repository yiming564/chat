//! Password envelopes and signed device logs.
use anyhow::{Result, anyhow, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use minicbor::{Decode, Encode};
use std::collections::{BTreeMap, BTreeSet};

use crate::{ByteArray, Hash, Id, crypto::*, label, proof::*, username};

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
pub struct Identity {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub username: String,
    #[n(2)]
    pub root: VerifyKey,
    #[n(3)]
    pub recovery: KemPublic,
}

#[derive(Encode, Decode)]
pub struct Root {
    #[n(0)]
    pub key: SigningKey,
    #[n(1)]
    pub recovery: KemKey,
}

impl Root {
    pub fn generate(id: Id, name: &str) -> Result<(Identity, Self)> {
        username(name)?;
        let root = Self {
            key: SigningKey::random(),
            recovery: KemKey::random(),
        };
        Ok((
            Identity {
                id,
                username: name.into(),
                root: root.key.public()?,
                recovery: root.recovery.public()?,
            },
            root,
        ))
    }
}

#[derive(Clone, Debug, Encode, Decode, Eq, PartialEq)]
pub struct Kdf {
    #[n(0)]
    pub account: Id,
    #[n(1)]
    version: u8,
    #[n(2)]
    memory_kib: u32,
    #[n(3)]
    passes: u32,
    #[n(4)]
    lanes: u32,
    #[n(5)]
    salt: ByteArray<16>,
}

pub struct Unlock {
    pub proof: SigningKey,
    wrapping: Secret,
}

impl Unlock {
    pub fn offline_key(&self, device: Id) -> Secret {
        self.wrapping.derive("offline-history", device)
    }

    /// A fresh key per sign-in. This child cannot open the password slot.
    pub fn resume_key(&self, device: Id) -> Secret {
        let salt = ByteArray::from(random::<32>());
        self.wrapping.derive("device-resume", (device, salt))
    }
}

impl Kdf {
    pub fn fresh(account: Id) -> Self {
        Self {
            account,
            version: 1,
            memory_kib: 65_536,
            passes: 3,
            lanes: 4,
            salt: random().into(),
        }
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            (self.version, self.memory_kib, self.passes, self.lanes) == (1, 65536, 3, 4),
            "unsupported password slot"
        );
        Ok(())
    }

    pub fn derive(&self, password: &[u8]) -> Result<Unlock> {
        self.check()?;
        ensure!(!password.is_empty(), "empty password");
        let params = Params::new(self.memory_kib, self.passes, self.lanes, Some(32))
            .map_err(|_| anyhow!("invalid Argon2id parameters"))?;
        let mut secret = Secret([0; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password, &self.salt[..], &mut secret.0)
            .map_err(|_| anyhow!("Argon2id failed"))?;
        Ok(Unlock {
            proof: SigningKey::from_secret(&secret.derive("account-vault-proof", self)),
            wrapping: secret.derive("password-slot", self),
        })
    }
}

#[derive(Clone, Debug, Encode, Decode, Eq, PartialEq)]
pub struct PasswordSlot {
    #[n(0)]
    pub kdf: Kdf,
    #[n(1)]
    pub verifier: VerifyKey,
    #[n(2)]
    pub wrapped: Sealed,
}

impl PasswordSlot {
    fn create(account: Id, password: &[u8], master: &Secret) -> Result<(Self, Unlock)> {
        let kdf = Kdf::fresh(account);
        let unlock = kdf.derive(password)?;
        let verifier = unlock.proof.public()?;
        let wrapped = unlock
            .wrapping
            .seal(&tagged("master", (&kdf, &verifier)), master)?;
        Ok((
            Self {
                kdf,
                verifier,
                wrapped,
            },
            unlock,
        ))
    }

    pub fn open(&self, unlock: &Unlock) -> Result<Secret> {
        unlock.wrapping.open(
            &tagged("master", (&self.kdf, &self.verifier)),
            &self.wrapped,
        )
    }
}

#[derive(Clone, Debug, Encode, Decode, Eq, PartialEq)]
pub struct Vault {
    #[n(0)]
    pub identity: Identity,
    #[n(1)]
    pub slot: PasswordSlot,
    #[n(2)]
    pub encrypted_root: Sealed,
    #[n(3)]
    pub revision: Id,
}

impl Vault {
    pub fn create(
        identity: Identity,
        password: &[u8],
        master: &Secret,
        root: &Root,
    ) -> Result<(Signed<Self>, Unlock)> {
        let (slot, unlock) = PasswordSlot::create(identity.id, password, master)?;
        let encrypted_root = master
            .derive("root-data", &identity)
            .seal(&tagged("account-root", &identity), root)?;
        let vault = Signed::new(
            "vault",
            Self {
                identity,
                slot,
                encrypted_root,
                revision: Id::new(),
            },
            &root.key,
        )?;
        Ok((vault, unlock))
    }

    pub fn root(&self, master: &Secret) -> Result<Root> {
        let root: Root = master.derive("root-data", &self.identity).open(
            &tagged("account-root", &self.identity),
            &self.encrypted_root,
        )?;
        ensure!(
            root.key.public()? == self.identity.root
                && root.recovery.public()? == self.identity.recovery,
            "account secret mismatch"
        );
        Ok(root)
    }
}

impl Signed<Vault> {
    pub fn rewrap(&self, current: &Unlock, password: &[u8]) -> Result<(Self, Secret, Unlock)> {
        self.validate()?;
        let master = self.body.slot.open(current)?;
        let root = self.body.root(&master)?;
        let mut vault = self.body.clone();
        let (slot, unlock) = PasswordSlot::create(vault.identity.id, password, &master)?;
        vault.slot = slot;
        vault.revision = Id::new();
        Ok((Signed::new("vault", vault, &root.key)?, master, unlock))
    }

    pub fn validate(&self) -> Result<()> {
        let v = &self.body;
        username(&v.identity.username)?;
        v.identity.recovery.validate()?;
        v.slot.kdf.check()?;
        ensure!(v.slot.kdf.account == v.identity.id, "wrong account slot");
        self.verify("vault", &v.identity.root)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Device {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub key: VerifyKey,
    #[n(2)]
    pub encryption: KemPublic,
    #[n(3)]
    pub name: String,
}

#[derive(Clone, Encode, Decode)]
pub struct LocalKeys {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub key: SigningKey,
    #[n(2)]
    pub encryption: KemKey,
}

impl LocalKeys {
    pub fn fresh() -> Self {
        Self {
            id: Id::new(),
            key: SigningKey::random(),
            encryption: KemKey::random(),
        }
    }

    pub fn device(&self, name: String) -> Result<Device> {
        label(&name)?;
        Ok(Device {
            id: self.id,
            key: self.key.public()?,
            encryption: self.encryption.public()?,
            name,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum Change {
    #[n(0)]
    Reset(#[n(0)] Device),
    #[n(1)]
    Add(#[n(0)] Device),
    #[n(2)]
    Revoke(#[n(0)] Id),
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Revision {
    #[n(0)]
    pub identity: Hash,
    #[n(1)]
    pub previous: Option<Hash>,
    #[n(2)]
    pub author: Option<Id>,
    #[n(3)]
    pub change: Change,
    #[n(4)]
    pub archive: KemPublic,
    #[n(5)]
    pub backlink: Option<Sealed>,
    #[n(6)]
    pub commitment: Commitment,
}

pub type Record = Signed<Revision>;

impl Signed<Revision> {
    pub fn digest(&self) -> Hash {
        hash("device-head", self)
    }

    fn context(&self) -> Vec<u8> {
        tagged(
            "account-archive",
            (self.body.identity, self.body.previous, &self.body.archive),
        )
    }

    pub fn unlock(&self, key: &KemKey, target: Option<Id>, grant: &Part<Grant>) -> Result<KemKey> {
        grant.verify(&self.body.commitment)?;
        ensure!(grant.value.target == target, "wrong archive recipient");
        let secret: KemKey = key.open(&self.context(), &grant.value.capsule)?;
        ensure!(
            secret.public()? == self.body.archive,
            "archive key mismatch"
        );
        Ok(secret)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Grant {
    #[n(0)]
    pub target: Option<Id>,
    #[n(1)]
    pub capsule: Capsule,
}

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
pub struct Directory {
    #[n(0)]
    pub identity: Identity,
    #[n(1)]
    pub log: Vec<Record>,
}

#[derive(Default, Clone)]
pub struct Roster {
    pub active: BTreeMap<Id, Device>,
    seen: BTreeSet<Id>,
    pub head: Option<Hash>,
}

impl Roster {
    pub fn get(&self, device: Id) -> Result<&Device> {
        self.active
            .get(&device)
            .ok_or_else(|| anyhow!("inactive device {device}"))
    }

    fn apply(&mut self, change: &Change, author: Option<Id>) -> Result<()> {
        match change {
            Change::Reset(device) | Change::Add(device) => {
                if matches!(change, Change::Reset(_)) {
                    ensure!(author.is_none(), "only the account root may reset devices");
                    self.active.clear();
                } else {
                    ensure!(
                        self.head.is_some(),
                        "the first revision must initialize the roster"
                    );
                    // A root signature adds a device without retiring earlier ones.
                    // Old logs may also contain a signature from a then-active device.
                    if let Some(id) = author {
                        self.get(id)?;
                    }
                }
                label(&device.name)?;
                device.encryption.validate()?;
                ensure!(self.seen.insert(device.id), "duplicate device identity");
                self.active.insert(device.id, device.clone());
            }
            Change::Revoke(id) => {
                self.get(author.ok_or_else(|| anyhow!("missing revoker"))?)?;
                ensure!(author != Some(*id), "cannot revoke the current device");
                ensure!(self.active.remove(id).is_some(), "device already inactive");
            }
        }
        Ok(())
    }

    pub fn verify_next(&mut self, identity: &Identity, entry: &Record) -> Result<()> {
        let rev = &entry.body;
        ensure!(
            rev.previous == self.head
                && rev.identity == hash("identity", identity)
                && rev.backlink.is_some() == self.head.is_some(),
            "conflicting device log"
        );
        let key = match rev.author {
            Some(id) => &self.get(id)?.key,
            None => &identity.root,
        };
        entry.verify("device-revision", key)?;
        rev.archive.validate()?;
        self.apply(&rev.change, rev.author)?;
        ensure!(
            rev.commitment.count == self.active.len() as u64 + 1,
            "invalid grant count"
        );
        self.head = Some(entry.digest());
        Ok(())
    }
}

impl Directory {
    pub fn new(identity: Identity) -> Self {
        Self {
            identity,
            log: Vec::new(),
        }
    }

    pub fn head(&self) -> Result<Hash> {
        Ok(self.latest()?.digest())
    }

    pub fn latest(&self) -> Result<&Record> {
        self.log
            .last()
            .ok_or_else(|| anyhow!("empty account directory"))
    }

    pub fn verify(&self) -> Result<Roster> {
        username(&self.identity.username)?;
        self.identity.recovery.validate()?;
        let mut roster = Roster::default();
        for entry in &self.log {
            roster.verify_next(&self.identity, entry)?;
        }
        Ok(roster)
    }

    /// Call on a log whose prefix has already been verified.
    pub fn at(&self, head: Hash) -> Result<Roster> {
        let mut roster = Roster::default();
        for entry in &self.log {
            roster.apply(&entry.body.change, entry.body.author)?;
            roster.head = Some(entry.digest());
            if roster.head == Some(head) {
                return Ok(roster);
            }
        }
        anyhow::bail!("unknown account revision")
    }

    pub fn rotate(
        &self,
        change: Change,
        signer: Option<Id>,
        key: &SigningKey,
        old: Option<&KemKey>,
    ) -> Result<(Record, Vec<Part<Grant>>, KemKey)> {
        let mut verified = self.verify()?;
        let previous = verified.head;
        let identity = hash("identity", &self.identity);
        // Project the change to build the grants, then verify the new signed
        // record against the same validated prefix.
        let mut roster = verified.clone();
        roster.apply(&change, signer)?;
        let secret = KemKey::random();
        let archive = secret.public()?;
        let context = tagged("account-archive", (identity, previous, &archive));
        let mut grants = Vec::new();
        for (target, kem) in std::iter::once((None, &self.identity.recovery))
            .chain(roster.active.values().map(|d| (Some(d.id), &d.encryption)))
        {
            grants.push(Grant {
                target,
                capsule: kem.seal(&context, &secret)?,
            });
        }
        let (commitment, parts) = distribute(grants)?;
        if let Some(old) = old {
            ensure!(
                old.public()? == self.latest()?.body.archive,
                "wrong previous archive key"
            );
        }
        let backlink = old
            .map(|old| secret.history_key().seal(&context, old))
            .transpose()?;
        let record = Signed::new(
            "device-revision",
            Revision {
                identity,
                previous,
                author: signer,
                change,
                archive,
                backlink,
                commitment,
            },
            key,
        )?;
        verified.verify_next(&self.identity, &record)?;
        Ok((record, parts, secret))
    }

    pub fn history_keys(&self, mut secret: KemKey) -> Result<BTreeMap<Hash, KemKey>> {
        let mut result = BTreeMap::new();
        for entry in self.log.iter().rev() {
            ensure!(
                secret.public()? == entry.body.archive,
                "archive backlink mismatch"
            );
            result.insert(entry.digest(), secret.clone());
            if let Some(link) = &entry.body.backlink {
                secret = secret.history_key().open(&entry.context(), link)?;
            }
        }
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Actor {
    #[n(0)]
    pub user: Id,
    #[n(1)]
    pub device: Id,
    #[n(2)]
    pub head: Hash,
}

/// A profile carries decoded public pixels, never an untrusted image container.
pub const AVATAR_SIDE: u32 = 32;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Profile {
    #[n(0)]
    pub actor: Actor,
    #[n(1)]
    pub display: String,
    #[n(2)]
    pub serial: u64,
    #[n(3)]
    pub avatar: Option<crate::Bytes>,
}

impl Profile {
    pub fn validate(&self) -> Result<()> {
        label(&self.display)?;
        ensure!(
            self.avatar
                .as_ref()
                .is_none_or(|a| a.len() == (AVATAR_SIDE * AVATAR_SIDE * 4) as usize),
            "invalid avatar dimensions"
        );
        Ok(())
    }
}

impl Signed<Profile> {
    pub fn check(&self, directory: &Directory) -> Result<()> {
        let actor = &self.body.actor;
        self.body.validate()?;
        ensure!(directory.identity.id == actor.user, "wrong profile owner");
        self.verify(
            "display-name",
            &directory.at(actor.head)?.get(actor.device)?.key,
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
pub struct Prekey {
    #[n(0)]
    pub device: Id,
    #[n(1)]
    pub id: Id,
    #[n(2)]
    pub key: KemPublic,
    #[n(3)]
    pub fallback: bool,
}

impl Signed<Prekey> {
    pub fn check(&self, device: &Device) -> Result<()> {
        ensure!(device.id == self.body.device, "wrong prekey owner");
        self.body.key.validate()?;
        self.verify("prekey", &device.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn password_slot_and_rewrap() -> Result<()> {
        let (identity, root) = Root::generate(Id::new(), "Alice")?;
        let master = Secret::random();
        let (vault, unlock) = Vault::create(identity.clone(), b"one", &master, &root)?;
        vault.validate()?;
        let slot = &vault.body.slot;
        assert!(slot.open(&slot.kdf.derive(b"wrong")?).is_err());
        let master = slot.open(&unlock)?;
        let (changed, _, next) = vault.rewrap(&unlock, b"changed")?;
        changed.validate()?;
        assert!(vault.rewrap(&slot.kdf.derive(b"bad")?, b"changed").is_err());
        let new_slot = &changed.body.slot;
        let new_master = new_slot.open(&new_slot.kdf.derive(b"changed")?)?;
        assert!(new_slot.open(&next)?.0 == new_master.0);
        assert!(master.0 == new_master.0);
        changed.body.root(&new_master)?;
        let mut invalid = slot.kdf.clone();
        invalid.memory_kib = u32::MAX;
        assert!(invalid.derive(b"x").is_err());
        Ok(())
    }

    #[test]
    fn sealed_history_and_revocation() -> Result<()> {
        let (identity, root) = Root::generate(Id::new(), "Alice")?;
        let mut dir = Directory::new(identity);
        let a = LocalKeys::fresh();
        let b = LocalKeys::fresh();
        let (initial, grants, first) = dir.rotate(
            Change::Reset(a.device("one".into())?),
            None,
            &root.key,
            None,
        )?;
        initial.unlock(&a.encryption, Some(a.id), &grants[1])?;
        dir.log.push(initial);
        let (add, _, second) = dir.rotate(
            Change::Add(b.device("two".into())?),
            Some(a.id),
            &a.key,
            Some(&first),
        )?;
        dir.log.push(add);
        let (revoke, grants, _) =
            dir.rotate(Change::Revoke(a.id), Some(b.id), &b.key, Some(&second))?;
        assert!(
            revoke
                .unlock(&a.encryption, Some(a.id), &grants[1])
                .is_err()
        );
        let latest = revoke.unlock(&root.recovery, None, &grants[0])?;
        dir.log.push(revoke);
        assert_eq!(dir.history_keys(latest)?.len(), 3);
        assert!(dir.verify()?.get(a.id).is_err());
        assert!(
            dir.rotate(Change::Revoke(b.id), Some(a.id), &a.key, Some(&first))
                .is_err()
        );
        dir.log.remove(1);
        assert!(dir.verify().is_err());
        Ok(())
    }
}
