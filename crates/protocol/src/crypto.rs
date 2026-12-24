//! Small adapters over AWS-LC and libcrux. No primitive is implemented here.
use anyhow::{Result, anyhow, ensure};
use aws_lc_rs::{
    aead, digest, hkdf, hmac, rand,
    signature::{self, KeyPair},
};
use libcrux_kem::{Algorithm::XWingKemDraft06 as XWING, Ct, PublicKey};
use minicbor::{Decode, Encode};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{ByteArray, Bytes, Hash, PROTOCOL, format_bytes, pack, unpack};

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    rand::fill(&mut bytes).expect("OS randomness unavailable");
    bytes
}

pub fn tagged(domain: &str, value: impl Encode<()>) -> Vec<u8> {
    pack((PROTOCOL, domain, value))
}

pub fn sha(data: &[u8]) -> Hash {
    let hash: [u8; 64] = digest::digest(&digest::SHA512, data)
        .as_ref()
        .try_into()
        .unwrap();
    hash.into()
}

pub fn hash(domain: &str, value: impl Encode<()>) -> Hash {
    sha(&tagged(domain, value))
}

#[derive(Clone, Encode, Decode, Zeroize, ZeroizeOnDrop)]
#[cbor(transparent)]
pub struct Secret(
    #[n(0)]
    #[cbor(with = "minicbor::bytes")]
    pub [u8; 32],
);

impl Secret {
    pub fn random() -> Self {
        Self(random())
    }

    pub fn derive(&self, domain: &str, context: impl Encode<()>) -> Self {
        self.extract(&[], domain, context)
    }

    pub fn extract(&self, input: &[u8], domain: &str, context: impl Encode<()>) -> Self {
        let salt = hkdf::Salt::new(
            hkdf::HKDF_SHA512,
            if input.is_empty() { &[] } else { &self.0 },
        );
        let prk = salt.extract(if input.is_empty() { &self.0 } else { input });
        let mut out = Zeroizing::new([0u8; 64]);
        prk.expand(&[&tagged(domain, context)], hkdf::HKDF_SHA512)
            .expect("valid HKDF length")
            .fill(out.as_mut())
            .expect("fixed HKDF output");
        Self(out[..32].try_into().unwrap())
    }

    pub fn advance(&mut self, domain: &str) -> Self {
        let key = hmac::Key::new(hmac::HMAC_SHA512, &self.0);
        let derive = |label: u8| {
            let mac = hmac::sign(&key, &tagged(domain, label));
            Self(mac.as_ref()[..32].try_into().unwrap())
        };
        let message = derive(1);
        *self = derive(2);
        message
    }

    fn aead(&self) -> Result<aead::LessSafeKey> {
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &self.0)
            .map_err(|_| anyhow!("invalid AEAD key"))?;
        Ok(aead::LessSafeKey::new(key))
    }

    pub fn seal(&self, ad: &[u8], plaintext: impl Encode<()>) -> Result<Sealed> {
        let nonce = random();
        let mut ciphertext = Zeroizing::new(pack(plaintext));
        self.aead()?
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(ad),
                &mut *ciphertext,
            )
            .map_err(|_| anyhow!("encryption failed"))?;
        Ok(Sealed {
            nonce: nonce.into(),
            data: std::mem::take(&mut *ciphertext).into(),
        })
    }

    pub fn open<T: for<'a> Decode<'a, ()> + Encode<()>>(
        &self,
        ad: &[u8],
        sealed: &Sealed,
    ) -> Result<T> {
        let mut buf = Zeroizing::new(sealed.data.to_vec());
        let value = self
            .aead()?
            .open_in_place(
                aead::Nonce::assume_unique_for_key(*sealed.nonce),
                aead::Aad::from(ad),
                &mut buf,
            )
            .map_err(|_| anyhow!("authentication failed"))?;
        unpack(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Sealed {
    #[n(0)]
    pub nonce: ByteArray<12>,
    #[n(1)]
    pub data: Bytes,
}

#[derive(Clone, Encode, Decode)]
pub struct SigningKey {
    #[n(0)]
    ed: Secret,
    #[n(1)]
    ml: Secret,
}

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
pub struct VerifyKey {
    #[n(0)]
    ed: ByteArray<32>,
    #[n(1)]
    ml: Bytes,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Signature {
    #[n(0)]
    ed: ByteArray<64>,
    #[n(1)]
    ml: Bytes,
}

impl SigningKey {
    pub fn random() -> Self {
        Self {
            ed: Secret::random(),
            ml: Secret::random(),
        }
    }

    pub fn from_secret(secret: &Secret) -> Self {
        Self {
            ed: secret.derive("proof-ed25519", ()),
            ml: secret.derive("proof-ml-dsa-65", ()),
        }
    }

    fn keys(&self) -> Result<(signature::Ed25519KeyPair, signature::PqdsaKeyPair)> {
        let ed = signature::Ed25519KeyPair::from_seed_unchecked(&self.ed.0)
            .map_err(|_| anyhow!("invalid Ed25519 seed"))?;
        let ml = signature::PqdsaKeyPair::from_seed(&signature::ML_DSA_65_SIGNING, &self.ml.0)
            .map_err(|_| anyhow!("invalid ML-DSA seed"))?;
        Ok((ed, ml))
    }

    pub fn public(&self) -> Result<VerifyKey> {
        let (ed, ml) = self.keys()?;
        let bytes: [u8; 32] = ed.public_key().as_ref().try_into()?;
        Ok(VerifyKey {
            ed: bytes.into(),
            ml: ml.public_key().as_ref().to_vec().into(),
        })
    }

    pub fn sign(&self, domain: &str, value: impl Encode<()>) -> Result<Signature> {
        let (ed, ml) = self.keys()?;
        let public = (
            <&minicbor::bytes::ByteSlice>::from(ed.public_key().as_ref()),
            <&minicbor::bytes::ByteSlice>::from(ml.public_key().as_ref()),
        );
        let data = tagged(domain, (public, value));
        let ed: [u8; 64] = ed.sign(&data).as_ref().try_into()?;
        let mut out = vec![0; signature::ML_DSA_65_SIGNING.signature_len()];
        let n = ml
            .sign(&data, &mut out)
            .map_err(|_| anyhow!("ML-DSA signing failed"))?;
        ensure!(n == out.len(), "unexpected ML-DSA signature length");
        Ok(Signature {
            ed: ed.into(),
            ml: out.into(),
        })
    }
}

impl VerifyKey {
    pub fn verify(&self, domain: &str, value: impl Encode<()>, sig: &Signature) -> Result<()> {
        ensure!(
            self.ml.len() == 1952 && sig.ml.len() == 3309,
            "invalid hybrid key or signature"
        );
        let data = tagged(domain, ((self.ed, &self.ml), value));
        signature::UnparsedPublicKey::new(&signature::ED25519, self.ed.as_ref())
            .verify(&data, &sig.ed[..])
            .map_err(|_| anyhow!("Ed25519 verification failed"))?;
        signature::UnparsedPublicKey::new(&signature::ML_DSA_65, self.ml.as_slice())
            .verify(&data, &sig.ml)
            .map_err(|_| anyhow!("ML-DSA verification failed"))?;
        Ok(())
    }

    pub fn fingerprint(&self) -> String {
        format_bytes(&hash("account-fingerprint", self)[..32])
    }
}

#[derive(Clone, Encode, Decode)]
#[cbor(transparent)]
pub struct KemKey(#[n(0)] Secret);

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
#[cbor(transparent)]
pub struct KemPublic(#[n(0)] Bytes);

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
pub struct Capsule {
    #[n(0)]
    pub ct: Bytes,
    #[n(1)]
    pub payload: Sealed,
}

fn kem_secret(ss: libcrux_kem::Ss) -> Result<Secret> {
    let bytes = Zeroizing::new(ss.encode());
    Ok(Secret(bytes.as_slice().try_into()?))
}

impl KemKey {
    pub fn random() -> Self {
        Self(Secret::random())
    }

    pub fn history_key(&self) -> Secret {
        self.0.derive("archive-backlink", ())
    }

    pub fn public(&self) -> Result<KemPublic> {
        let (_, pk) = libcrux_kem::key_gen_derand(XWING, &self.0.0)
            .map_err(|_| anyhow!("X-Wing key generation failed"))?;
        Ok(KemPublic(pk.encode().into()))
    }

    pub fn decapsulate(&self, ciphertext: &Bytes) -> Result<Secret> {
        let sk = libcrux_kem::PrivateKey::decode(XWING, &self.0.0)
            .map_err(|_| anyhow!("invalid X-Wing key"))?;
        let ct = Ct::decode(XWING, ciphertext).map_err(|_| anyhow!("invalid X-Wing ciphertext"))?;
        kem_secret(
            ct.decapsulate(&sk)
                .map_err(|_| anyhow!("X-Wing decapsulation failed"))?,
        )
    }

    pub fn open<T: for<'a> Decode<'a, ()> + Encode<()>>(
        &self,
        ad: &[u8],
        capsule: &Capsule,
    ) -> Result<T> {
        let secret = self.decapsulate(&capsule.ct)?;
        let key = secret.derive("capsule", (self.public()?, &capsule.ct, sha(ad)));
        key.open(ad, &capsule.payload)
    }
}

impl KemPublic {
    pub fn validate(&self) -> Result<()> {
        PublicKey::decode(XWING, &self.0).map_err(|_| anyhow!("invalid X-Wing public key"))?;
        Ok(())
    }

    pub fn encapsulate(&self) -> Result<(Bytes, Secret)> {
        let pk =
            PublicKey::decode(XWING, &self.0).map_err(|_| anyhow!("invalid X-Wing public key"))?;
        let randomness = Zeroizing::new(random::<64>());
        let (ss, ct) = pk
            .encapsulate_derand(&randomness[..])
            .map_err(|_| anyhow!("X-Wing encapsulation failed"))?;
        Ok((ct.encode().into(), kem_secret(ss)?))
    }

    pub fn seal(&self, ad: &[u8], value: impl Encode<()>) -> Result<Capsule> {
        let (ct, secret) = self.encapsulate()?;
        let key = secret.derive("capsule", (self, &ct, sha(ad)));
        Ok(Capsule {
            ct,
            payload: key.seal(ad, value)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_halves_and_context_required() -> Result<()> {
        let key = SigningKey::random();
        let public = key.public()?;
        let mut sig = key.sign("room", "content")?;
        public.verify("room", "content", &sig)?;
        assert!(public.verify("room", "changed", &sig).is_err());
        assert!(public.verify("message", "content", &sig).is_err());
        sig.ed[0] ^= 1;
        assert!(public.verify("room", "content", &sig).is_err());
        sig.ed[0] ^= 1;
        sig.ml[0] ^= 1;
        assert!(public.verify("room", "content", &sig).is_err());
        Ok(())
    }

    #[test]
    fn xwing_capsules_authenticate() -> Result<()> {
        let recipient = KemKey::random();
        let mut capsule = recipient.public()?.seal(b"context", "value")?;
        assert_eq!(capsule.ct.len(), 1120);
        assert_eq!(recipient.open::<String>(b"context", &capsule)?, "value");
        assert!(recipient.open::<String>(b"different", &capsule).is_err());
        assert!(
            KemKey::random()
                .open::<String>(b"context", &capsule)
                .is_err()
        );
        capsule.ct[0] ^= 1;
        assert!(recipient.open::<String>(b"context", &capsule).is_err());
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Encode, Decode)]
pub struct Signed<T> {
    #[n(0)]
    pub body: T,
    #[n(1)]
    pub sig: Signature,
}

impl<T: Encode<()>> Signed<T> {
    pub fn new(domain: &str, body: T, key: &SigningKey) -> Result<Self> {
        Ok(Self {
            sig: key.sign(domain, &body)?,
            body,
        })
    }

    pub fn verify(&self, domain: &str, key: &VerifyKey) -> Result<()> {
        key.verify(domain, &self.body, &self.sig)
    }
}
