//! Only the opaque upload coordinates and ciphertext travel outside the
//! signed Sender Keys message. The manifest is encrypted like ordinary text.
use crate::{
    crypto::{Sealed, Secret, hash, tagged},
    message::Content,
    *,
};
use anyhow::{Result, ensure};
use minicbor::{Decode, Encode};

pub const FILE: u16 = 2;
pub const IMAGE: u16 = 3;
pub const CHUNK: u64 = 2 * 1024 * 1024;
pub const MAX_FILE: u64 = 64 * 1024 * 1024 * 1024;
pub const PREVIEW_WIDTH: u32 = 320;
pub const PREVIEW_HEIGHT: u32 = 192;

#[derive(Clone, Copy, Encode, Decode)]
pub struct Upload {
    #[n(0)]
    pub room: Id,
    #[n(1)]
    pub message: Id,
    #[n(2)]
    pub size: u64,
}

impl Upload {
    pub fn count(self) -> Result<u32> {
        ensure!(self.size <= MAX_FILE, "invalid file size");
        // An empty file still authenticates one empty chunk.
        Ok(self.size.div_ceil(CHUNK).max(1) as u32)
    }

    pub fn length(self, index: u32) -> Result<usize> {
        ensure!(index < self.count()?, "invalid file chunk number");
        Ok((self.size - u64::from(index) * CHUNK).min(CHUNK) as usize)
    }

    pub fn check(self, index: u32, part: &Sealed) -> Result<()> {
        let bytes = self.length(index)?;
        // AEAD covers a canonical CBOR byte string, with a 16-byte GCM tag.
        let header = match bytes {
            0..=23 => 1,
            24..=255 => 2,
            256..=65535 => 3,
            _ => 5,
        };
        ensure!(
            part.data.len() == bytes + header + 16,
            "wrong encrypted chunk size"
        );
        Ok(())
    }

    pub fn seal(self, index: u32, key: &Secret, plaintext: &Bytes) -> Result<Sealed> {
        ensure!(plaintext.len() == self.length(index)?, "wrong chunk length");
        key.seal(&tagged("attachment-chunk", (self, index)), plaintext)
    }

    pub fn open(self, index: u32, key: &Secret, ciphertext: &Sealed) -> Result<Bytes> {
        self.check(index, ciphertext)?;
        let bytes: Bytes = key.open(&tagged("attachment-chunk", (self, index)), ciphertext)?;
        ensure!(
            bytes.len() == self.length(index)?,
            "wrong decrypted chunk size"
        );
        Ok(bytes)
    }

    pub fn digest(self, parts: &[Hash]) -> Result<Hash> {
        ensure!(
            parts.len() == self.count()? as usize,
            "incomplete attachment"
        );
        Ok(hash("attachment-digests", (self, parts)))
    }
}

#[derive(Clone, Copy, Encode, Decode)]
pub struct Uploaded {
    #[n(0)]
    pub size: u64,
    #[n(1)]
    pub digest: Hash,
}

/// A bounded RGBA thumbnail. Recipients can draw it without running an
/// arbitrary attachment through a file decoder or invoking an external viewer.
#[derive(Encode, Decode)]
pub struct Preview {
    #[n(0)]
    pub format: String,
    #[n(1)]
    pub width: u32,
    #[n(2)]
    pub height: u32,
    #[n(3)]
    pub columns: u32,
    #[n(4)]
    pub rows: u32,
    #[n(5)]
    pub pixels: Bytes,
}

#[derive(Encode, Decode)]
pub struct Attachment {
    #[n(0)]
    pub name: String,
    #[n(1)]
    pub file: Uploaded,
    #[n(2)]
    pub key: Secret,
    #[n(3)]
    pub preview: Option<Preview>,
}

impl Attachment {
    pub fn validate(&self) -> Result<()> {
        label(&self.name)?;
        ensure!(
            !self.name.contains(['/', '\\']) && !matches!(self.name.as_str(), "." | ".."),
            "invalid attachment name"
        );
        ensure!(self.file.size <= MAX_FILE, "invalid file size");
        if let Some(p) = &self.preview {
            ensure!(
                self.file.size > 0
                    && matches!(p.format.as_str(), "PNG" | "JPEG" | "GIF" | "WebP" | "BMP")
                    && (1..=16384).contains(&p.width)
                    && (1..=16384).contains(&p.height)
                    && (1..=PREVIEW_WIDTH).contains(&p.columns)
                    && (1..=PREVIEW_HEIGHT).contains(&p.rows)
                    && p.pixels.len() == (p.columns * p.rows * 4) as usize,
                "invalid image preview"
            );
        }
        Ok(())
    }

    pub fn description(&self) -> String {
        let kind = match &self.preview {
            Some(p) => format!("[image] {} {}×{}", p.format, p.width, p.height),
            None => "[file]".into(),
        };
        format!("{kind} {} ({} bytes)", self.name, self.file.size)
    }

    pub fn content(&self) -> Result<Content> {
        self.validate()?;
        Ok(Content {
            r#type: if self.preview.is_some() { IMAGE } else { FILE },
            body: pack(self).into(),
        })
    }
}

impl Content {
    pub fn attachment(&self) -> Result<Option<Attachment>> {
        if !matches!(self.r#type, FILE | IMAGE) {
            return Ok(None);
        }
        ensure!(
            self.body.len() <= MAX_TEXT,
            "attachment descriptor too large"
        );
        let manifest: Attachment = unpack(&self.body)?;
        manifest.validate()?;
        ensure!(
            manifest.preview.is_some() == (self.r#type == IMAGE),
            "inconsistent attachment type"
        );
        Ok(Some(manifest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunk_length_and_context() -> Result<()> {
        let key = Secret::random();
        for size in [0, 1, 23, 24, 255, 256, 65535, 65536, CHUNK, CHUNK + 1] {
            let upload = Upload {
                room: Id::new(),
                message: Id::new(),
                size,
            };
            let index = upload.count()? - 1;
            let mut part = upload.seal(index, &key, &vec![42; upload.length(index)?].into())?;
            upload.check(index, &part)?;
            assert!(pack(&part).len() + 256 < MAX_FRAME);
            assert_eq!(
                upload.open(index, &key, &part)?.len(),
                upload.length(index)?
            );
            assert!(
                Upload {
                    room: Id::new(),
                    ..upload
                }
                .open(index, &key, &part)
                .is_err()
            );
            assert!(
                Upload {
                    message: Id::new(),
                    ..upload
                }
                .open(index, &key, &part)
                .is_err()
            );
            part.data[0] ^= 1;
            assert!(upload.open(index, &key, &part).is_err());
            assert!(upload.length(index + 1).is_err());
        }
        Ok(())
    }
    #[test]
    fn manifest_kind_and_basename() -> Result<()> {
        let mut file = Attachment {
            name: "photo.jpeg".into(),
            file: Uploaded {
                size: 233,
                digest: crypto::random().into(),
            },
            key: Secret::random(),
            preview: None,
        };
        let mut body = file.content()?;
        assert_eq!(body.r#type, FILE);
        body.r#type = IMAGE;
        assert!(body.attachment().is_err());
        for invalid in ["../local", "..", "a\\b", "bad\nfile"] {
            file.name = invalid.into();
            assert!(file.content().is_err());
        }
        Ok(())
    }
}
