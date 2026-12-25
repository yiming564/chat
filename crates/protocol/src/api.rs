//! Request discriminants and reply types for POST /v1/rpc.
//! The WebSocket at /v1/notify carries Hint values only.
use crate::{ByteArray, Hash, Id, crypto::*, identity::*, message::*, proof::*, room::*};
use minicbor::{Decode, Encode};
use std::collections::BTreeMap;

pub const RPC: &str = "/v1/rpc";
pub const NOTIFY: &str = "/v1/notify";
pub const CHALLENGE_TTL: u64 = 60;
pub const OTP_TTL: u64 = 600;
pub const SIGNUP_TTL: u64 = 900;
pub const PREKEY_TARGET: usize = 32;
pub type Token = ByteArray<32>;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum Login {
    // 0 was device-only login, which could bypass a session cutoff.
    #[n(1)]
    Password(#[n(0)] String),
    #[n(2)]
    Resume(#[n(0)] Id, #[n(1)] Token),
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
    /// The password authorization epoch or the device session ID.
    #[n(5)]
    pub generation: Id,
    #[n(6)]
    pub wrapped: Option<Sealed>,
}

/// Authorized by both the password session and the device signature.
#[derive(Clone, Encode, Decode)]
pub struct Remember {
    #[n(0)]
    pub device: Id,
    #[n(1)]
    pub revision: Id,
    #[n(2)]
    pub selector_hash: Hash,
    #[n(3)]
    pub wrapped: Sealed,
}

#[derive(Clone, Encode, Decode)]
pub struct Access {
    #[n(0)]
    pub token: Token,
    #[n(1)]
    pub expires: u64,
    /// Absolute device session deadline, independent of bearer refresh.
    #[n(2)]
    pub until: Option<u64>,
}

#[derive(Clone, Encode, Decode)]
pub struct Settings {
    #[n(0)]
    pub open_registration: bool,
    #[n(1)]
    pub mail_ready: bool,
    #[n(2)]
    pub max_attachment_bytes: u64,
}

#[derive(Clone, Encode, Decode)]
pub struct RegistrationTicket {
    #[n(0)]
    pub account: Id,
    #[n(1)]
    pub proof: Token,
}

#[derive(Clone, Encode, Decode)]
pub struct Registration {
    #[n(0)]
    pub proof: Token,
    #[n(1)]
    pub vault: Signed<Vault>,
    #[n(2)]
    pub change: Update,
    #[n(3)]
    pub profile: Signed<Profile>,
}

#[derive(Clone, Encode, Decode)]
pub struct Update {
    #[n(0)]
    pub record: Record,
    #[n(1)]
    pub batch: Id,
    // Initial registration and roster resets install two grants inline.
    // Other transitions upload grants in pages and leave this empty.
    #[n(2)]
    pub grants: Vec<Part<Grant>>,
    #[n(3)]
    pub fallback: Option<Signed<Prekey>>,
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

/// Independent reads bundled into one authenticated round trip. As with
/// the individual calls, clients must verify all signed data and cursors.
#[derive(Encode, Decode)]
pub struct SyncPage {
    #[n(0)]
    pub inventory: Inventory,
    #[n(1)]
    pub rooms: Vec<RoomPage>,
    #[n(2)]
    pub profiles: BTreeMap<Id, u64>,
    #[n(3)]
    pub more: bool,
    #[n(4)]
    pub initial: Option<Materials>,
    #[n(5)]
    pub deliveries: Vec<Delivery>,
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
    #[n(1)]
    SignedOut,
}

/// Operation numbers are explicit so variants can be moved without changing the format.
#[derive(Clone, Encode, Decode)]
pub enum Call {
    // Public operations
    #[n(0)]
    Challenge(#[n(0)] Login), // Challenge
    #[n(1)]
    Authenticate(#[n(0)] Box<Signed<Challenge>>), // Access
    // 2, 5 and 9 were retired with activation codes and pairing.
    #[n(25)]
    Settings, // Settings
    #[n(26)]
    RequestOtp(#[n(0)] String, #[n(1)] Option<String>), // Token
    #[n(27)]
    VerifyOtp(#[n(0)] Token, #[n(1)] String), // RegistrationTicket
    #[n(28)]
    Register(#[n(0)] Box<Registration>), // ()
    // Password session only
    #[n(3)]
    Vault, // Signed<Vault>
    #[n(4)]
    Rewrap(#[n(0)] Id, #[n(1)] Box<Signed<Vault>>), // ()
    #[n(34)]
    Remember(#[n(0)] Box<Signed<Remember>>), // Access
    // Account recovery, sign-in and normal device sessions
    #[n(10)]
    StageGrants(#[n(0)] Id, #[n(1)] Vec<Part<Grant>>), // ()
    #[n(6)]
    Directory(#[n(0)] Vec<(Id, u64)>), // Vec<DirectoryPage>
    #[n(7)]
    Grant(#[n(0)] Hash), // Part<Grant>
    #[n(8)]
    Update(#[n(0)] Box<Update>), // ()
    // Active devices
    #[n(35)]
    Kick(#[n(0)] Id), // ()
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
    Post(
        #[n(0)] Box<Packet>,
        #[n(1)] Option<Box<Certificate>>,
        #[n(2)] Option<Vec<Part<Parcel>>>,
    ), // ()
    #[n(21)]
    Pull(#[n(0)] u64), // Vec<Delivery>
    #[n(22)]
    Materials(#[n(0)] Id), // Materials
    #[n(23)]
    Roster(#[n(0)] Id, #[n(1)] Hash, #[n(2)] Option<Hash>), // BTreeMap<Id, Hash>, empty on a match
    #[n(24)]
    Profiles(#[n(0)] Vec<Id>), // BTreeMap<Id, u64>
    #[n(29)]
    UploadStatus(#[n(0)] crate::attachment::Upload), // next chunk index
    #[n(30)]
    PutChunk(
        #[n(0)] crate::attachment::Upload,
        #[n(1)] u32,
        #[n(2)] Sealed,
    ), // ()
    #[n(31)]
    Download(#[n(0)] Id, #[n(1)] u32), // Sealed
    #[n(32)]
    PostAttachment(
        #[n(0)] Box<Packet>,
        #[n(1)] Option<Box<Certificate>>,
        #[n(2)] crate::attachment::Uploaded,
        #[n(3)] Option<Vec<Part<Parcel>>>,
    ), // ()
    #[n(33)]
    Sync(#[n(0)] u64, #[n(1)] Vec<Id>), // SyncPage
}
