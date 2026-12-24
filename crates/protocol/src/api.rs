//! Request discriminants and reply types for POST /v1/rpc.
//! The WebSocket at /v1/notify carries Hint values only.
use crate::{
    ByteArray, Hash, Id, crypto::*, format_bytes, identity::*, message::*, now, proof::*, room::*,
};
use anyhow::{Result, ensure};
use minicbor::{Decode, Encode};

pub const RPC: &str = "/v1/rpc";
pub const NOTIFY: &str = "/v1/notify";
pub const CHALLENGE_TTL: u64 = 60;
pub const PAIR_TTL: u64 = 600;
pub const PREKEY_TARGET: usize = 32;
pub type Token = ByteArray<32>;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum Login {
    #[n(0)]
    Device(#[n(0)] Id),
    #[n(1)]
    Password(#[n(0)] String),
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Challenge {
    #[n(0)]
    pub nonce: Token,
    #[n(1)]
    pub login: Login,
    #[n(2)]
    pub account: Id,
    #[n(3)]
    pub slot: Option<Kdf>,
    #[n(4)]
    pub expires: u64,
}

#[derive(Clone, Encode, Decode)]
pub struct Access {
    #[n(0)]
    pub token: Token,
    #[n(1)]
    pub expires: u64,
}

#[derive(Clone, Encode, Decode)]
pub struct Activation {
    #[n(0)]
    pub code: Token,
    #[n(1)]
    pub vault: Signed<Vault>,
    #[n(2)]
    pub change: Update,
    #[n(3)]
    pub profile: Signed<Profile>,
}

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
pub struct Pair {
    #[n(0)]
    pub account: Hash,
    #[n(1)]
    pub device: Device,
    #[n(2)]
    pub fallback: Signed<Prekey>,
    #[n(3)]
    pub expires: u64,
}

impl Signed<Pair> {
    pub fn code(&self) -> String {
        format_bytes(&hash("pair-code", self)[..24])
    }
    pub fn check(&self, identity: &Identity) -> Result<()> {
        ensure!(
            self.body.account == hash("identity", identity)
                && (now()..=now() + PAIR_TTL + 60).contains(&self.body.expires),
            "wrong account or pairing expired"
        );
        ensure!(self.body.fallback.body.fallback, "missing signed fallback");
        self.body.fallback.check(&self.body.device)?;
        self.verify("pair", &self.body.device.key)
    }
}

#[derive(Clone, Encode, Decode)]
pub struct Update {
    #[n(0)]
    pub record: Record,
    #[n(1)]
    pub batch: Id,
    // Root-authorized transitions create a single device and two grants.
    // Other transitions upload grants in pages and leave this empty.
    #[n(2)]
    pub grants: Vec<Part<Grant>>,
    #[n(3)]
    pub fallback: Option<Signed<Prekey>>,
    #[n(4)]
    pub pairing: Option<String>,
}

#[derive(Clone, Encode, Decode)]
pub struct DirectoryPage {
    #[n(0)]
    pub identity: Identity,
    #[n(1)]
    pub records: Vec<Record>,
    #[n(2)]
    pub total: u64,
    #[n(3)]
    pub profile: Signed<Profile>,
    #[n(4)]
    pub head: Hash,
}

#[derive(Clone, Encode, Decode)]
pub struct Inventory {
    #[n(0)]
    pub count: u64,
    #[n(1)]
    pub renew: bool,
    #[n(2)]
    pub head: Hash,
}

#[derive(Clone, Encode, Decode)]
pub struct Delivery {
    #[n(0)]
    pub position: u64,
    #[n(1)]
    pub packet: Packet,
}

#[derive(Clone, Encode, Decode)]
pub struct Materials {
    #[n(0)]
    pub certificate: Certificate,
    #[n(1)]
    pub archive: Part<Parcel>,
    #[n(2)]
    pub live: Option<Part<Parcel>>,
}

#[derive(Clone, Encode, Decode)]
pub struct RoomPage {
    #[n(0)]
    pub id: Id,
    #[n(1)]
    pub revision: u64,
    #[n(2)]
    pub head: Hash,
}

#[derive(Clone, Encode, Decode)]
pub struct Fault {
    #[n(0)]
    pub message: String,
}

#[derive(Clone, Copy, Encode, Decode)]
#[cbor(index_only)]
pub enum Hint {
    #[n(0)]
    Sync,
}

/// Operation numbers are explicit so variants can be moved without changing the format.
#[derive(Clone, Encode, Decode)]
pub enum Call {
    // Public operations
    #[n(0)]
    Challenge(#[n(0)] Login), // Challenge
    #[n(1)]
    Authenticate(#[n(0)] Box<Signed<Challenge>>), // Access
    #[n(2)]
    Activate(#[n(0)] Box<Activation>), // ()
    // Password session only
    #[n(3)]
    Vault, // Signed<Vault>
    #[n(4)]
    Rewrap(#[n(0)] Id, #[n(1)] Box<Signed<Vault>>), // ()
    #[n(5)]
    Pair(#[n(0)] Box<Signed<Pair>>), // ()
    // Account recovery and normal device sessions
    #[n(6)]
    Directory(#[n(0)] Vec<(Id, u64)>), // Vec<DirectoryPage>
    #[n(7)]
    Grant(#[n(0)] Hash), // Part<Grant>
    #[n(8)]
    Update(#[n(0)] Box<Update>), // ()
    // Active devices
    #[n(9)]
    GetPair(#[n(0)] String), // Signed<Pair>
    #[n(10)]
    StageGrants(#[n(0)] Id, #[n(1)] Vec<Part<Grant>>), // ()
    #[n(11)]
    Profile(#[n(0)] Box<Signed<Profile>>), // ()
    #[n(12)]
    Lookup(#[n(0)] String), // Id
    #[n(13)]
    Inventory, // Inventory
    #[n(14)]
    Refill(#[n(0)] Vec<Signed<Prekey>>), // ()
    #[n(15)]
    Claim(#[n(0)] Id, #[n(1)] Vec<Id>), // Vec<Signed<Prekey>>
    #[n(16)]
    Rooms(#[n(0)] Option<Id>), // Vec<RoomPage>
    #[n(17)]
    Events(#[n(0)] Id, #[n(1)] u64), // Vec<RoomEvent>
    #[n(18)]
    ChangeRoom(#[n(0)] Box<RoomEvent>), // Id
    #[n(19)]
    Stage(#[n(0)] Id, #[n(1)] Vec<Part<Parcel>>), // ()
    #[n(20)]
    Post(#[n(0)] Box<Packet>, #[n(1)] Option<Box<Certificate>>), // ()
    #[n(21)]
    Pull(#[n(0)] u64), // Vec<Delivery>
    #[n(22)]
    Materials(#[n(0)] Id), // Materials
    #[n(23)]
    Roster(#[n(0)] Id, #[n(1)] Hash), // BTreeMap<Id, Hash>, empty on a match
    #[n(24)]
    Profiles(#[n(0)] Vec<Id>), // BTreeMap<Id, u64>
}
