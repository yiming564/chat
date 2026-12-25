//! Streaming attachments. The durable outbox keeps ciphertext, never the
//! source path. A retry can finish after the original file disappears.
use super::*;
use chat_protocol::{api::Call, attachment::*, message::Content};
use futures_util::{StreamExt, stream};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Seek, Write},
    path::PathBuf,
};
use tempfile::NamedTempFile;
use tokio::sync::watch;
use zeroize::{Zeroize, Zeroizing};

fn write_chunk(out: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    out.write_all(&(bytes.len() as u32).to_be_bytes())?;
    out.write_all(bytes)
}

fn chunk_size(input: &mut File) -> Result<u32> {
    let mut length = [0u8; 4];
    input.read_exact(&mut length)?;
    let n = u32::from_be_bytes(length);
    ensure!(u64::from(n) <= CHUNK + 64, "invalid encrypted file chunk");
    Ok(n)
}

trait Destination: Write {
    fn restart(&mut self) -> Result<()>;
}

impl Destination for Vec<u8> {
    fn restart(&mut self) -> Result<()> {
        self.zeroize();
        Ok(())
    }
}

impl Destination for NamedTempFile {
    fn restart(&mut self) -> Result<()> {
        self.as_file().set_len(0)?;
        self.rewind()?;
        Ok(())
    }
}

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

struct Prepared {
    pub temp: NamedTempFile,
    pub file: Uploaded,
}

pub struct StagedFile {
    temp: NamedTempFile,
    transfer: store::Transfer,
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

pub(super) fn avatar(path: &Path) -> Result<Bytes> {
    let input = File::open(path).context("cannot open avatar")?;
    let metadata = input.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= ORIGINAL_LIMIT,
        "image exceeds preview limits"
    );
    let mut encoded = Zeroizing::new(Vec::new());
    input.take(ORIGINAL_LIMIT + 1).read_to_end(&mut encoded)?;
    let (_, image) = decode_image(&encoded).context("cannot decode avatar")?;
    let side = image.width().min(image.height());
    let square = image.crop_imm(
        (image.width() - side) / 2,
        (image.height() - side) / 2,
        side,
        side,
    );
    let mut pixels = square
        .resize_exact(
            AVATAR_SIDE,
            AVATAR_SIDE,
            image::imageops::FilterType::Lanczos3,
        )
        .into_rgba8();
    // Clear invisible RGB channels as well as dropping container metadata.
    for pixel in pixels.pixels_mut().filter(|p| p.0[3] == 0) {
        pixel.0 = [0; 4];
    }
    Ok(pixels.into_raw().into())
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
        write_chunk(&mut temp, &bytes)?;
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

    pub async fn send_file(
        &mut self,
        room: Id,
        path: &Path,
        kind: FileKind,
        reply: Option<u64>,
    ) -> Result<Id> {
        self.sync().await?;
        let file = self
            .prepare_file(room, path.to_owned(), kind, reply)?
            .await?;
        self.stage_file(file)?;
        self.resume_transfer().await?.context("missing upload")
    }

    pub fn prepare_file(
        &self,
        room: Id,
        path: PathBuf,
        kind: FileKind,
        reply: Option<u64>,
    ) -> Result<impl Future<Output = Result<StagedFile>> + Send + 'static> {
        ensure!(
            self.state.transfer.is_none(),
            "upload pending. Sync to retry"
        );
        let current = self.room(room)?;
        ensure!(current.can_send(self.user()), "choose an active room");
        let head = current.head;
        let message = Id::new();
        let dir = self.store.directory().to_owned();
        let transport = self.api.transport.clone();
        let progress = Reporter(self.progress.clone());
        Ok(async move {
            let max = transport
                .settings()
                .await?
                .max_attachment_bytes
                .min(MAX_FILE);
            let (content, prepared) = tokio::task::spawn_blocking(move || {
                prepare(&path, &dir, room, message, kind, max, progress)
            })
            .await??;
            let file = prepared.file;
            let upload = Upload {
                room,
                message,
                size: file.size,
            };
            Ok(StagedFile {
                temp: prepared.temp,
                transfer: store::Transfer {
                    upload,
                    head,
                    reply,
                    content,
                    file,
                },
            })
        })
    }

    pub fn stage_file(&mut self, file: StagedFile) -> Result<()> {
        let staged = file.transfer;
        ensure!(
            self.state.transfer.is_none(),
            "upload pending. Sync to retry"
        );
        ensure!(
            self.room(staged.upload.room)?.head == staged.head,
            "room changed during upload"
        );
        let id = staged.upload.message;
        file.temp.persist_noclobber(self.spool(id))?;
        self.state.transfer = Some(staged);
        if let Err(e) = crate::store::sync_dir(self.store.directory())
            .map_err(anyhow::Error::from)
            .and_then(|_| self.save())
        {
            self.state.transfer = None;
            self.clear_spool(id);
            return Err(e);
        }
        Ok(())
    }

    pub fn transfer(&self) -> Option<impl Future<Output = Result<()>> + Send + 'static> {
        let file = self.state.transfer.as_ref()?.upload;
        Some(self.upload(file))
    }

    pub async fn resume_transfer(&mut self) -> Result<Option<Id>> {
        let Some(tasks) = self.transfer() else {
            return Ok(None);
        };
        self.flush().await?;
        let draft = self.transfer_draft(tasks.await)?;
        self.send_draft(draft).await.map(Some)
    }

    pub fn transfer_draft(&mut self, result: Result<()>) -> Result<Draft> {
        let staged = self.state.transfer.as_ref().context("missing upload")?;
        let Upload { room, message, .. } = staged.upload;
        let stale =
            self.room(room)?.head != staged.head || staged.reply.is_some_and(|p| self.recalled(p));
        let rejected = result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<HttpError>())
            .is_some_and(|e| matches!(e.status, 400 | 403 | 409));
        if stale || rejected {
            self.state.transfer = None;
            self.save()?;
            self.clear_spool(message);
            result?;
            anyhow::bail!("room changed during upload");
        }
        result.context("upload pending. Sync to retry")?;
        Ok(Draft {
            room,
            message,
            content: staged.content.clone(),
            reply: staged.reply,
            attachment: Some(staged.file),
            read_through: None,
        })
    }

    pub(crate) fn spool(&self, id: Id) -> PathBuf {
        self.store.directory().join(format!("upload-{id}.vault"))
    }

    pub(crate) fn clear_spool(&self, id: Id) {
        let _ = fs::remove_file(self.spool(id));
    }

    pub(crate) fn upload(&self, file: Upload) -> impl Future<Output = Result<()>> + Send + 'static {
        let api = self.api.clone();
        let progress = Reporter(self.progress.clone());
        let path = self.spool(file.message);
        async move {
            let first: u32 = api.call(Call::UploadStatus(file)).await?;
            let count = file.count()?;
            ensure!(first <= count, "unexpected upload cursor");
            if first == count {
                return Ok(());
            }
            let mut input =
                File::open(path).context("cannot reopen the queued encrypted attachment")?;
            for index in 0..count {
                let n = chunk_size(&mut input)?;
                if index < first {
                    input.seek_relative(n.into())?;
                    continue;
                }
                progress.report("Uploading", u64::from(index) * CHUNK, file.size);
                let mut buf = vec![0u8; n as usize];
                input.read_exact(&mut buf)?;
                let part: Sealed = unpack(&buf)?;
                file.check(index, &part)?;
                api.submit(Call::PutChunk(file, index, part)).await?;
            }
            Ok(())
        }
    }

    pub async fn download(&self, room: Id, position: u64, dest: &Path) -> Result<u64> {
        self.save_file(room, position, dest.to_owned())?.await
    }

    pub fn original(&self, row: &Line) -> Result<Option<Original>> {
        if self.recalled(row.position) {
            return Ok(None);
        }
        let mut original = Original::from_line(row)?;
        if let Some(file) = &mut original {
            file.cache = Some(self.store.cache.entry(row.id));
        }
        Ok(original)
    }

    pub fn cache(&self, clear: bool) -> Result<CacheUsage> {
        self.store.cache.usage(clear)
    }

    pub fn save_file(
        &self,
        room: Id,
        position: u64,
        dest: PathBuf,
    ) -> Result<impl Future<Output = Result<u64>> + Send + 'static> {
        let row = self.message(room, position)?;
        let original = self.original(&row)?.context("select a file or image")?;
        let api = self.api.clone();
        let progress = Reporter(self.progress.clone());
        Ok(async move {
            ensure!(
                !dest.try_exists()?,
                "destination exists. Choose a new filename"
            );
            let parent = dest
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut tmp = NamedTempFile::new_in(parent)?;
            original
                .stream(&api, &mut tmp, |bytes| {
                    progress.report("Downloading", bytes, original.size());
                })
                .await?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&dest)
                .context("could not save without overwriting")?;
            crate::store::sync_dir(parent)?;
            Ok(original.size())
        })
    }
}

/// A read-only handle from a previously authenticated history entry.
/// This contains no device signing keys or mutable ratchet state.
pub struct Original {
    file: Upload,
    attachment: Attachment,
    cache: Option<cache::Entry>,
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
            cache: None,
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

    /// Recheck each ciphertext and the signed manifest even on a local hit.
    /// Destination errors are fatal. Only cache errors warrant a network retry.
    async fn replay(
        &self,
        mut input: File,
        output: &mut impl Destination,
        progress: &mut impl FnMut(u64),
    ) -> Result<bool> {
        let file = self.file;
        let mut hashes = vec![];
        let count = file.count()?;
        for index in 0..count {
            let key = self.attachment.key.clone();
            let chunk = tokio::task::spawn_blocking(move || -> Result<_> {
                let mut bytes = vec![0; chunk_size(&mut input)? as usize];
                input.read_exact(&mut bytes)?;
                if index + 1 == count {
                    ensure!(
                        input.read(&mut [0])? == 0,
                        "trailing data in attachment cache"
                    );
                }
                let plain = file.open(index, &key, &unpack(&bytes)?)?;
                Ok((input, sha(&bytes), Zeroizing::new(Vec::<u8>::from(plain))))
            })
            .await?;
            let Ok((next, digest, plain)) = chunk else {
                return Ok(false);
            };
            hashes.push(digest);
            output.write_all(&plain)?;
            progress((u64::from(index + 1) * CHUNK).min(file.size));
            input = next;
        }
        if file.digest(&hashes)? != self.attachment.file.digest {
            return Ok(false);
        }
        let _ = input.set_modified(std::time::SystemTime::now());
        Ok(true)
    }

    async fn stream(
        &self,
        api: &Api,
        output: &mut impl Destination,
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        let file = self.file;
        let mut staged = None;
        let _guard = if let Some(entry) = &self.cache {
            let guard = entry.gate.lock().await;
            if let Some(input) = entry.cache.open(file.message) {
                if self.replay(input, output, &mut progress).await? {
                    return Ok(());
                }
                entry.cache.discard(file.message);
                output.restart()?;
                progress(0);
            }
            staged = entry.cache.stage(file.size);
            Some(guard)
        } else {
            None
        };
        let mut hashes = Vec::new();
        // Keep a bounded window in flight. Verify, hash and write in order.
        let mut chunks = stream::iter(0..file.count()?)
            .map(|index| api.call::<Sealed>(Call::Download(file.message, index)))
            .buffered(3);
        while let Some(result) = chunks.next().await {
            let index = hashes.len() as u32;
            let part = result?;
            let bytes = pack(&part);
            hashes.push(sha(&bytes));
            let plain = Zeroizing::new(Vec::<u8>::from(file.open(
                index,
                &self.attachment.key,
                &part,
            )?));
            output.write_all(&plain)?;
            if let Some(mut temp) = staged.take() {
                staged = tokio::task::spawn_blocking(move || {
                    write_chunk(&mut temp, &bytes).ok().map(|()| temp)
                })
                .await
                .ok()
                .flatten();
            }
            progress((u64::from(index + 1) * CHUNK).min(file.size));
        }
        ensure!(
            file.digest(&hashes)? == self.attachment.file.digest,
            "file does not match signed message"
        );
        if let (Some(entry), Some(temp)) = (&self.cache, staged) {
            let cache = entry.cache.clone();
            let gate = entry.gate.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let path = temp.into_temp_path();
                cache.publish(file.message, &path, Some(&gate))
            })
            .await;
        }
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
