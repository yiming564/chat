use std::{
    fmt,
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use minicbor::{Decode, Decoder, Encode, Encoder, decode, encode};
use uuid::{Uuid, Variant, Version};

pub use minicbor::bytes::{ByteArray, ByteVec as Bytes};
pub type Hash = ByteArray<64>;
pub const PROTOCOL: &str = "chat-v1";
pub const MEDIA: &str = "application/cbor";
pub const MAX_TEXT: usize = 1024 * 1024;
pub const MAX_MEMBERS: usize = 2_000;
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
pub const MAX_PAGE: usize = 128;
pub const ROTATE_AFTER: u32 = 100;
pub const ROTATE_SECS: u64 = 7 * 86_400;
pub const SESSION_SECS: u64 = 15 * 60;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// All wire types encode infallibly into an unbounded Vec.
pub fn pack<T: Encode<()>>(value: T) -> Vec<u8> {
    minicbor::to_vec(value).expect("encoding into a Vec")
}

/// Also rejects non-minimal integers, unknown struct fields and trailing bytes.
/// Callers cap transport sizes before invoking the decoder.
pub fn unpack<T: for<'b> Decode<'b, ()> + Encode<()>>(bytes: &[u8]) -> Result<T> {
    let mut decoder = Decoder::new(bytes);
    let value = decoder.decode::<T>()?;
    ensure!(
        decoder.position() == bytes.len()
            && zeroize::Zeroizing::new(pack(&value)).as_slice() == bytes,
        "non-canonical CBOR"
    );
    Ok(value)
}

pub fn format_bytes(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}
pub fn parse_bytes(value: &str) -> Result<Vec<u8>> {
    Ok(URL_SAFE_NO_PAD.decode(value)?)
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct Id(Uuid);

impl Id {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }

    pub fn uuid(self) -> Uuid {
        self.0
    }
}

impl TryFrom<Uuid> for Id {
    type Error = anyhow::Error;
    fn try_from(uuid: Uuid) -> Result<Self> {
        ensure!(
            uuid.get_variant() == Variant::RFC4122 && uuid.get_version() == Some(Version::SortRand),
            "expected a UUIDv7"
        );
        Ok(Self(uuid))
    }
}

impl FromStr for Id {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Uuid::parse_str(s)?.try_into()
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<C> Encode<C> for Id {
    fn encode<W: encode::Write>(
        &self,
        e: &mut Encoder<W>,
        _: &mut C,
    ) -> Result<(), encode::Error<W::Error>> {
        e.bytes(self.0.as_bytes())?;
        Ok(())
    }
}

impl<'b, C> Decode<'b, C> for Id {
    fn decode(d: &mut Decoder<'b>, _: &mut C) -> Result<Self, decode::Error> {
        Uuid::from_slice(d.bytes()?)
            .ok()
            .and_then(|u| u.try_into().ok())
            .ok_or_else(|| decode::Error::message("expected a 16-byte UUIDv7"))
    }
}

pub fn username(s: &str) -> Result<()> {
    ensure!(
        (1..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "username must start with a letter or digit and use 1-64 ASCII letters, digits, . _ or -"
    );
    Ok(())
}

pub fn label(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(unsafe_char),
        "name must contain 1-256 UTF-8 bytes without control characters"
    );
    Ok(())
}

pub fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_canonical_value() {
        let id: Id = "019535d9-3df7-79fb-b466-fa907fa17f9e".parse().unwrap();
        assert_eq!(
            pack(id),
            [
                0x50, 1, 0x95, 0x35, 0xd9, 0x3d, 0xf7, 0x79, 0xfb, 0xb4, 0x66, 0xfa, 0x90, 0x7f,
                0xa1, 0x7f, 0x9e
            ]
        );
        assert_eq!(unpack::<Id>(&pack(id)).unwrap(), id);
        assert!(unpack::<Id>(&[0u8; 17]).is_err());
        assert!(unpack::<u32>(&[0x18, 0]).is_err());
        assert!(unpack::<u32>(&[1, 2]).is_err());
        assert!(
            "019535d9-3df7-49fb-b466-fa907fa17f9e"
                .parse::<Id>()
                .is_err()
        );
        assert!(
            "019535d9-3df7-79fb-0466-fa907fa17f9e"
                .parse::<Id>()
                .is_err()
        );
    }

    #[test]
    fn names() {
        for name in ["Alice", "alice", "a.B_2-3", "0"] {
            username(name).unwrap();
        }
        for name in ["", "-bad", "A+", "~", "a/b", "test\u{1b}", "name@host"] {
            assert!(username(name).is_err());
        }
        label("Avery 🦉").unwrap();
        assert!(label("a\u{202e}b").is_err());
    }
}
