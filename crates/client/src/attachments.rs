//! Streaming attachments. The durable outbox keeps ciphertext, never the
//! source path. A retry can finish after the original file disappears.
use super::*;
use chat_protocol::{api::Call, attachment::*, message::Content};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Seek, Write},
    path::PathBuf,
};
use tempfile::NamedTempFile;
use tokio::sync::watch;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Auto,
    File,
    Image,
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub stage: &'static str,
    pub bytes: u64,
    pub total: u64,
}

struct Reporter(watch::Sender<Option<Progress>>);
impl Reporter {
    fn report(&self, stage: &'static str, bytes: u64, total: u64) {
        self.0.send_replace(Some(Progress {
            stage,
            bytes,
            total,
        }));
    }
}
impl Drop for Reporter {
    fn drop(&mut self) {
        self.0.send_replace(None);
    }
}

pub(crate) struct Prepared {
    pub temp: NamedTempFile,
    pub file: Uploaded,
}

pub const ORIGINAL_LIMIT: u64 = 64 * 1024 * 1024;

/// Only decode locally supported image types with a bounded pixel budget.
/// Both the sender's thumbnail and the recipient's reader honor orientation.
pub fn decode_image(encoded: &[u8]) -> Result<(&'static str, DynamicImage)> {
    ensure!(
        encoded.len() as u64 <= ORIGINAL_LIMIT,
        "image exceeds preview limits"
    );
    let mut reader = ImageReader::new(Cursor::new(encoded)).with_guessed_format()?;
    let format = match reader.format() {
        Some(ImageFormat::Png) => "PNG",
        Some(ImageFormat::Jpeg) => "JPEG",
        Some(ImageFormat::Gif) => "GIF",
        Some(ImageFormat::WebP) => "WebP",
        Some(ImageFormat::Bmp) => "BMP",
        _ => anyhow::bail!("unsupported image format"),
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0
            && h > 0
            && u64::from(w) * u64::from(h) <= 32_000_000
            && decoder.total_bytes() <= 160 * 1024 * 1024,
        "image exceeds preview limits"
    );
    let orientation = decoder.orientation()?;
    let mut decoded = DynamicImage::from_decoder(decoder)?;
    decoded.apply_orientation(orientation);
    Ok((format, decoded))
}

fn preview(encoded: &[u8]) -> Result<Preview> {
    let (format, decoded) = decode_image(encoded)?;
    let (width, height) = (decoded.width(), decoded.height());
    let thumbnail = if width <= PREVIEW_WIDTH && height <= PREVIEW_HEIGHT {
        decoded
    } else {
        decoded.thumbnail(PREVIEW_WIDTH, PREVIEW_HEIGHT)
    }
    .into_rgba8();
    Ok(Preview {
        format: format.into(),
        width,
        height,
        columns: thumbnail.width(),
        rows: thumbnail.height(),
        pixels: thumbnail.into_raw().into(),
    })
}

fn prepare(
    path: &Path,
    dir: &Path,
    room: Id,
    message: Id,
    kind: FileKind,
    max: u64,
    progress: Reporter,
) -> Result<(Content, Prepared)> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("expected a UTF-8 filename")?
        .to_owned();
    label(&name)?;
    ensure!(fs::metadata(path)?.is_file(), "choose a regular file");
    let mut input = File::open(path)?;
    let info = input.metadata()?;
    ensure!(
        info.is_file() && info.len() <= max,
        "file exceeds the server limit of {} MiB",
        max / 1024 / 1024
    );
    let upload = Upload {
        room,
        message,
        size: info.len(),
    };
    let key = Secret::random();
    let mut parts = vec![];
    let mut image_bytes = None;
    let mut temp = NamedTempFile::new_in(dir)?;
    progress.report("Encrypting", 0, upload.size);
    for index in 0..upload.count()? {
        let mut chunk: Bytes = vec![0; upload.length(index)?].into();
        input.read_exact(&mut chunk)?;
        if index == 0
            && kind != FileKind::File
            && upload.size <= ORIGINAL_LIMIT
            && image::guess_format(&chunk).is_ok()
        {
            image_bytes = Some(Zeroizing::new(Vec::with_capacity(upload.size as usize)));
        }
        if let Some(encoded) = &mut image_bytes {
            encoded.extend_from_slice(&chunk);
        }
        let sealed = upload.seal(index, &key, &chunk)?;
        chunk.zeroize();
        let bytes = pack(sealed);
        parts.push(sha(&bytes));
        temp.write_all(&(bytes.len() as u32).to_be_bytes())?;
        temp.write_all(&bytes)?;
        progress.report(
            "Encrypting",
            (u64::from(index + 1) * CHUNK).min(upload.size),
            upload.size,
        );
    }
    ensure!(
        input.read(&mut [0; 1])? == 0 && input.metadata()?.modified()? == info.modified()?,
        "source changed while preparing the attachment"
    );
    let preview = image_bytes.as_ref().and_then(|bytes| preview(bytes).ok());
    ensure!(
        kind != FileKind::Image || preview.is_some(),
        "not a supported, decodable image within preview limits. Use the file command to send the original"
    );
    let file = Uploaded {
        size: upload.size,
        digest: upload.digest(&parts)?,
    };
    let manifest = Attachment {
        name,
        file,
        key,
        preview,
    };
    temp.as_file().sync_all()?;
    Ok((manifest.content()?, Prepared { temp, file }))
}

impl Client {
    pub fn transfers(&self) -> watch::Receiver<Option<Progress>> {
        self.progress.subscribe()
    }

    pub async fn send_file(&mut self, room: Id, path: &Path, kind: FileKind) -> Result<Id> {
        self.sync().await?;
        ensure!(
            self.room(room)?.can_send(self.user()),
            "choose an active room"
        );
        let message = Id::new();
        let dir = self.store.directory().to_owned();
        let path = path.to_owned();
        let max = self
            .api
            .transport
            .settings()
            .await?
            .max_attachment_bytes
            .min(MAX_FILE);
        let progress = Reporter(self.progress.clone());
        let (content, prepared) = tokio::task::spawn_blocking(move || {
            prepare(&path, &dir, room, message, kind, max, progress)
        })
        .await??;
        self.send_content(room, message, content, Some(prepared))
            .await
    }

    pub(crate) fn spool(&self, id: Id) -> PathBuf {
        self.store.directory().join(format!("upload-{id}.vault"))
    }

    pub(crate) fn clear_spool(&self, id: Id) {
        let _ = fs::remove_file(self.spool(id));
    }

    pub(crate) async fn upload(&self, file: Upload) -> Result<()> {
        let first: u32 = self.api.call(Call::UploadStatus(file)).await?;
        let count = file.count()?;
        ensure!(first <= count, "unexpected upload cursor");
        if first == count {
            return Ok(());
        }
        let progress = Reporter(self.progress.clone());
        let mut input = File::open(self.spool(file.message))
            .context("cannot reopen the queued encrypted attachment")?;
        for index in 0..count {
            let mut length = [0u8; 4];
            input.read_exact(&mut length)?;
            let n = u32::from_be_bytes(length);
            ensure!(u64::from(n) <= CHUNK + 64, "invalid encrypted file chunk");
            if index < first {
                input.seek_relative(n.into())?;
                continue;
            }
            progress.report("Uploading", u64::from(index) * CHUNK, file.size);
            let mut buf = vec![0u8; n as usize];
            input.read_exact(&mut buf)?;
            let part: Sealed = unpack(&buf)?;
            file.check(index, &part)?;
            self.api.submit(Call::PutChunk(file, index, part)).await?;
        }
        Ok(())
    }

    pub async fn download(&self, room: Id, position: u64, dest: &Path) -> Result<u64> {
        let entries = self
            .state
            .index
            .get(&room)
            .context("room has no messages")?;
        let item = entries
            .binary_search_by_key(&position, |e| e.0)
            .map_err(|_| anyhow::anyhow!("unknown message position in this room"))?;
        let row = self.store.read_line(&self.storage_key, position)?;
        ensure!(
            row.position == position && row.room == room && row.user == entries[item].1,
            "history index mismatch"
        );
        let original = Original::from_line(&row)?.context("select a file or image")?;
        ensure!(
            !dest.try_exists()?,
            "destination exists. Choose a new filename"
        );
        let parent = dest
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = NamedTempFile::new_in(parent)?;
        let progress = Reporter(self.progress.clone());
        original
            .stream(&self.api, &mut tmp, |bytes| {
                progress.report("Downloading", bytes, original.size());
            })
            .await?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(dest)
            .context("could not save without overwriting")?;
        crate::store::sync_dir(parent)?;
        Ok(original.size())
    }
}

/// A read-only handle from a previously authenticated history entry.
/// This contains no device signing keys or mutable ratchet state.
pub struct Original {
    file: Upload,
    attachment: Attachment,
}

impl Original {
    pub fn from_line(line: &Line) -> Result<Option<Self>> {
        Ok(line.content.attachment()?.map(|attachment| Self {
            file: Upload {
                room: line.room,
                message: line.id,
                size: attachment.file.size,
            },
            attachment,
        }))
    }

    pub fn name(&self) -> &str {
        &self.attachment.name
    }

    pub fn size(&self) -> u64 {
        self.file.size
    }

    pub fn preview(&self) -> Option<&Preview> {
        self.attachment.preview.as_ref()
    }

    /// Never expose a prefix to a decoder. In addition to per-chunk AEAD,
    /// verify the ordered ciphertext digest from the signed room message.
    pub async fn read_verified(
        &self,
        api: &Api,
        progress: impl FnMut(u64),
    ) -> Result<Zeroizing<Vec<u8>>> {
        ensure!(self.size() <= ORIGINAL_LIMIT, "file exceeds preview limit");
        let mut data = Zeroizing::new(Vec::with_capacity(self.size() as usize));
        self.stream(api, &mut *data, progress).await?;
        Ok(data)
    }

    async fn stream(
        &self,
        api: &Api,
        output: &mut impl Write,
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        let file = self.file;
        let mut hashes = Vec::new();
        for index in 0..file.count()? {
            progress(u64::from(index) * CHUNK);
            let part: Sealed = api.call(Call::Download(file.message, index)).await?;
            hashes.push(sha(&pack(&part)));
            let plain = Zeroizing::new(Vec::<u8>::from(file.open(
                index,
                &self.attachment.key,
                &part,
            )?));
            output.write_all(&plain)?;
        }
        ensure!(
            file.digest(&hashes)? == self.attachment.file.digest,
            "file does not match signed message"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_verified_content_is_an_image() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("notes.dat");
        let make = |kind| {
            prepare(
                &path,
                dir.path(),
                Id::new(),
                Id::new(),
                kind,
                10_000,
                Reporter(watch::channel(None).0),
            )
        };
        DynamicImage::new_rgb8(15, 9).write_to(&mut File::create(&path)?, ImageFormat::Png)?;
        assert_eq!(make(FileKind::Auto)?.0.r#type, IMAGE);
        assert_eq!(make(FileKind::File)?.0.r#type, FILE);
        File::create(&path)?.write_all(b"\x89PNG\r\n\x1a\nbroken")?;
        assert_eq!(make(FileKind::Auto)?.0.r#type, FILE);
        assert!(make(FileKind::Image).is_err());
        Ok(())
    }
}
