use crate::{
    drive::Drive,
    storage::{self, CHUNK, Channel, Entry, Key, Part},
    transfers::{Job, Phase},
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Mutex,
};
use zeroize::Zeroizing;

pub type Shared = Arc<Mutex<Drive>>;

pub async fn authorize(drive: &Shared, job: &Job) -> Result<Channel> {
    let (channel, remote) = job
        .run(async {
            let guard = drive.lock().await;
            let channel = guard
                .catalog
                .channel
                .clone()
                .context("Configure a dedicated channel first")?;
            Ok((channel, Arc::clone(guard.connected_session()?)))
        })
        .await?;
    job.run(remote.verify_channel(&channel)).await?;
    Ok(channel)
}
fn matching_channel(drive: &Drive, channel: &Channel) -> Result<()> {
    ensure!(
        drive.catalog.channel.as_ref() == Some(channel),
        "The vault channel changed"
    );
    Ok(())
}
fn name_from(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("Unsupported source filename")?;
    storage::check_name(name)?;
    Ok(name.to_owned())
}
pub fn source_name(path: &Path) -> Result<String> {
    ensure!(path.metadata()?.is_file(), "Choose a regular file");
    name_from(path)
}

struct Fingerprint {
    entry: Entry,
    hash: Sha256,
}
impl Fingerprint {
    fn new(name: String) -> Result<Self> {
        storage::check_name(&name)?;
        Ok(Self {
            entry: Entry {
                name,
                size: 0,
                sha256: [0; 32],
                id: storage::hex(&storage::random::<16>()?),
                parts: Vec::new(),
                folder: String::new(),
                modified: storage::unix_now(),
                revision: 1,
            },
            hash: Sha256::new(),
        })
    }
    fn push(&mut self, bytes: &[u8]) {
        self.entry.size += bytes.len() as u64;
        self.hash.update(bytes);
        self.entry.parts.push(Part {
            size: bytes.len() as u32,
            sha256: storage::digest(bytes),
            message: None,
        });
    }
    fn finish(mut self) -> Entry {
        self.entry.sha256 = self.hash.finalize().into();
        self.entry
    }
}

enum UploadSource {
    Local(tokio::fs::File),
    Staged(StagedUpload),
}
impl UploadSource {
    async fn read(
        &mut self,
        job: &Job,
        entry: &Entry,
        index: usize,
        key: &Key,
    ) -> Result<Zeroizing<Vec<u8>>> {
        match self {
            Self::Local(file) => {
                let mut data = Zeroizing::new(vec![0; entry.parts[index].size as usize]);
                job.run(async {
                    file.seek(SeekFrom::Start(index as u64 * CHUNK as u64))
                        .await?;
                    file.read_exact(&mut data)
                        .await
                        .context("The source changed during upload")?;
                    Ok(())
                })
                .await?;
                entry.verify(index, &data)?;
                Ok(data)
            }
            Self::Staged(stage) => stage.read(entry, index, key),
        }
    }
}

pub async fn upload_local(drive: &Shared, job: &mut Job, path: &Path) -> Result<()> {
    job.gate(Phase::Preparing).await?;
    let channel = authorize(drive, job).await?;
    let mut file = job
        .run(async { Ok(tokio::fs::File::open(path).await?) })
        .await?;
    let mut fingerprint = Fingerprint::new(name_from(path)?)?;
    let mut bytes = Zeroizing::new(vec![0; CHUNK]);
    loop {
        job.gate(Phase::Preparing).await?;
        let count = job
            .run(async {
                let mut offset = 0;
                while offset < bytes.len() {
                    let read = file.read(&mut bytes[offset..]).await?;
                    if read == 0 {
                        break;
                    }
                    offset += read;
                }
                Ok(offset)
            })
            .await?;
        if count == 0 {
            break;
        }
        fingerprint.push(&bytes[..count]);
    }
    drop(bytes);
    let entry = fingerprint.finish();
    job.total(entry.size);
    upload(drive, job, channel, entry, UploadSource::Local(file)).await
}

fn owned_dir(root: &Path, name: &str) -> Result<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    let dir = root.join(name);
    fs::create_dir_all(&dir)?;
    ensure!(
        fs::symlink_metadata(&dir)?.file_attributes() & 0x400 == 0,
        "Transfer staging requires an ordinary directory on D:"
    );
    Ok(dir)
}
struct Temporary {
    path: PathBuf,
    file: Option<File>,
}
impl Temporary {
    fn new(path: PathBuf) -> Result<Self> {
        let file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)?;
        Ok(Self {
            path,
            file: Some(file),
        })
    }
    fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("staging file is open")
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

/// Explorer's streaming request has no reusable local source path. Stage only authenticated ciphertext.
pub struct StagedUpload {
    temporary: Temporary,
    fingerprint: Option<Fingerprint>,
    key: Key,
    buffer: Zeroizing<Vec<u8>>,
}
impl StagedUpload {
    pub async fn new(drive: &Shared, job: &Job, name: String) -> Result<Self> {
        let guard = job.run(async { Ok(drive.lock().await) }).await?;
        ensure!(
            !guard
                .catalog
                .files
                .values()
                .any(|entry| entry.complete() && entry.name.eq_ignore_ascii_case(&name)),
            "A completed vault file already uses that name"
        );
        let dir = owned_dir(&guard.root, "explorer-transfers")?;
        let fingerprint = Fingerprint::new(name)?;
        let temporary = Temporary::new(dir.join(format!("{}.fds", job.id())))?;
        Ok(Self {
            temporary,
            fingerprint: Some(fingerprint),
            key: guard.key.clone(),
            buffer: Zeroizing::new(Vec::with_capacity(CHUNK)),
        })
    }
    fn flush(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let fingerprint = self
            .fingerprint
            .as_mut()
            .expect("upload is still receiving");
        let index = fingerprint.entry.parts.len();
        fingerprint.push(&self.buffer);
        let ciphertext = fingerprint.entry.encrypt(&self.key, index, &self.buffer)?;
        self.temporary.file().write_all(&ciphertext)?;
        use zeroize::Zeroize;
        self.buffer.zeroize();
        self.buffer.clear();
        Ok(())
    }
    pub fn append(&mut self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            let size = bytes.len().min(CHUNK - self.buffer.len());
            self.buffer.extend_from_slice(&bytes[..size]);
            bytes = &bytes[size..];
            if self.buffer.len() == CHUNK {
                self.flush()?;
            }
        }
        Ok(())
    }
    fn read(&mut self, original: &Entry, index: usize, key: &Key) -> Result<Zeroizing<Vec<u8>>> {
        let mut bytes = vec![0; original.parts[index].size as usize + 44];
        self.temporary
            .file()
            .seek(SeekFrom::Start(index as u64 * (CHUNK as u64 + 44)))?;
        self.temporary.file().read_exact(&mut bytes)?;
        original.decrypt(key, index, &bytes)
    }
    pub async fn send(
        mut self,
        drive: &Shared,
        job: &mut Job,
        channel: Channel,
        expected: Option<u64>,
    ) -> Result<()> {
        self.flush()?;
        self.temporary.file().sync_data()?;
        let entry = self
            .fingerprint
            .take()
            .expect("receiving fingerprint")
            .finish();
        ensure!(
            expected.is_none_or(|size| size == entry.size),
            "Explorer sent an incomplete file"
        );
        job.total(entry.size);
        job.progress(0);
        upload(drive, job, channel, entry, UploadSource::Staged(self)).await
    }
}

async fn upload(
    drive: &Shared,
    job: &mut Job,
    channel: Channel,
    fingerprint: Entry,
    mut source: UploadSource,
) -> Result<()> {
    job.gate(Phase::Transferring).await?;
    let (mut entry, key) = {
        let mut guard = job.run(async { Ok(drive.lock().await) }).await?;
        matching_channel(&guard, &channel)?;
        let existing = guard.catalog.files.values().find(|entry| {
            entry.folder.eq_ignore_ascii_case(&fingerprint.folder)
                && entry.name.eq_ignore_ascii_case(&fingerprint.name)
        });
        if let Some(existing) = existing {
            ensure!(
                existing.size == fingerprint.size && existing.sha256 == fingerprint.sha256,
                "A different file uses this name"
            );
            let existing = existing.clone();
            if existing.complete() {
                ensure!(
                    matches!(source, UploadSource::Local(_)),
                    "A completed vault file already uses that name"
                );
                drop(guard);
                return job.commit(|| Ok(())).await;
            }
            (existing, guard.key.clone())
        } else {
            if !fingerprint.parts.is_empty() {
                let mut catalog = guard.catalog.clone();
                catalog
                    .files
                    .insert(fingerprint.id.clone(), fingerprint.clone());
                guard.checkpoint(catalog)?;
            }
            (fingerprint.clone(), guard.key.clone())
        }
    };
    let id = entry.id.clone();
    let result = async {
        let mut completed = entry
            .parts
            .iter()
            .filter(|p| p.message.is_some())
            .map(|p| u64::from(p.size))
            .sum::<u64>();
        job.progress(completed);
        for index in 0..entry.parts.len() {
            if entry.parts[index].message.is_some() {
                continue;
            }
            job.gate(Phase::Transferring).await?;
            let bytes = source.read(job, &fingerprint, index, &key).await?;
            let ciphertext = entry.encrypt(&key, index, &bytes)?;
            drop(bytes);
            let remote = job
                .run(async {
                    let guard = drive.lock().await;
                    matching_channel(&guard, &channel)?;
                    Ok(Arc::clone(guard.connected_session()?))
                })
                .await?;
            let mut remote_attempt = 0u32;
            let message = loop {
                match job
                    .run(remote.upload(&channel, &ciphertext, &format!("fd-{id}-{index}")))
                    .await
                {
                    Ok(msg) => break msg,
                    Err(err) if remote_attempt < 3 && !job.cancelled() => {
                        remote_attempt += 1;
                        job.run(async {
                            tokio::time::sleep(std::time::Duration::from_secs(
                                1 << (remote_attempt - 1),
                            ))
                            .await;
                            Ok(())
                        })
                        .await?;
                        let _ = err;
                    }
                    Err(err) => return Err(err),
                }
            };
            let mut guard = job.run(async { Ok(drive.lock().await) }).await?;
            matching_channel(&guard, &channel)?;
            entry.parts[index].message = Some(message);
            if !entry.complete() {
                let mut catalog = guard.catalog.clone();
                catalog.files.insert(id.clone(), entry.clone());
                guard.checkpoint(catalog)?;
            }
            let _ = guard.cache.put(&entry, index, &ciphertext);
            completed += u64::from(entry.parts[index].size);
            job.progress(completed);
        }
        loop {
            job.gate(Phase::Verifying).await?;
            let mut guard = job.run(async { Ok(drive.lock().await) }).await?;
            matching_channel(&guard, &channel)?;
            let mut catalog = guard.catalog.clone();
            catalog.files.insert(id.clone(), entry.clone());
            if job.try_commit(|| guard.checkpoint(catalog))? {
                break;
            }
        }
        Ok(())
    }
    .await;
    drop(source);
    if job.cancelled() {
        let mut guard = drive.lock().await;
        if guard
            .catalog
            .files
            .get(&id)
            .is_some_and(|entry| !entry.complete())
        {
            let mut catalog = guard.catalog.clone();
            let removed = catalog.files.remove(&id).expect("checked checkpoint");
            guard
                .checkpoint(catalog)
                .context("Could not discard this upload checkpoint")?;
            guard.cache.discard(&removed)?;
        }
    }
    result
}

pub async fn download(
    drive: &Shared,
    job: &mut Job,
    entry: &Entry,
    directory: &Path,
) -> Result<()> {
    job.gate(Phase::Preparing).await?;
    let channel = authorize(drive, job).await?;
    let output = directory.join(&entry.name);
    ensure!(
        !output.exists(),
        "A file with that name already exists at the destination"
    );
    let (pending, key) = {
        let guard = job.run(async { Ok(drive.lock().await) }).await?;
        let dir = owned_dir(&guard.root, "downloads")?;
        (dir.join(format!("{}.fdp", entry.id)), guard.key.clone())
    };
    let result = async {
        let mut full = Sha256::new();
        let mut offset = 0;
        for index in 0..entry.parts.len() {
            job.gate(Phase::Transferring).await?;
            let bytes = pending_chunk(drive, job, entry, index, &pending, &key, &channel).await?;
            full.update(&*bytes);
            offset += bytes.len() as u64;
            job.progress(offset);
        }
        ensure!(
            <[u8; 32]>::from(full.finalize()) == entry.sha256,
            "Full file integrity check failed"
        );
        job.gate(Phase::Verifying).await?;
        let mut temporary =
            Temporary::new(directory.join(format!(".ferrum-{}.partial", job.id())))?;
        for index in 0..entry.parts.len() {
            job.gate(Phase::Verifying).await?;
            let bytes = pending_chunk(drive, job, entry, index, &pending, &key, &channel).await?;
            temporary.file().write_all(&bytes)?;
        }
        temporary.file().sync_all()?;
        temporary.file.take();
        job.commit(|| storage::publish(&temporary.path, &output))
            .await
    }
    .await;
    if (result.is_ok() || job.cancelled()) && pending.is_file() {
        fs::remove_file(&pending).context("Could not discard this download checkpoint")?;
    }
    result
}

pub async fn read_chunk(
    drive: &Shared,
    job: &Job,
    entry: &Entry,
    index: usize,
    channel: &Channel,
) -> Result<Zeroizing<Vec<u8>>> {
    let (remote, key) = {
        let guard = job.run(async { Ok(drive.lock().await) }).await?;
        matching_channel(&guard, channel)?;
        if let Some(bytes) = guard.cache.read(&guard.key, entry, index) {
            return Ok(bytes);
        }
        (Arc::clone(guard.connected_session()?), guard.key.clone())
    };
    let part = entry.parts.get(index).context("Unknown chunk")?;
    let message = part.message.context("This upload has not completed")?;
    let mut attempt = 0u32;
    let ciphertext = loop {
        match job
            .run(remote.download(channel, message, part.size as usize + 44))
            .await
        {
            Ok(data) => break data,
            Err(err) if attempt < 2 && !job.cancelled() => {
                attempt += 1;
                job.run(async {
                    tokio::time::sleep(std::time::Duration::from_millis(
                        500 * u64::from(attempt),
                    ))
                    .await;
                    Ok(())
                })
                .await?;
                let _ = err;
            }
            Err(err) => return Err(err),
        }
    };
    let verified = entry.decrypt(&key, index, &ciphertext)?;
    let guard = job.run(async { Ok(drive.lock().await) }).await?;
    matching_channel(&guard, channel)?;
    let _ = guard.cache.put(entry, index, &ciphertext);
    Ok(verified)
}
async fn pending_chunk(
    drive: &Shared,
    job: &Job,
    entry: &Entry,
    index: usize,
    path: &Path,
    key: &Key,
    channel: &Channel,
) -> Result<Zeroizing<Vec<u8>>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .custom_flags(0x00200000)
        .open(path)?; // FILE_FLAG_OPEN_REPARSE_POINT
    ensure!(
        file.metadata()?.file_attributes() & 0x400 == 0,
        "Invalid download checkpoint path"
    );
    let offset = index as u64 * (CHUNK as u64 + 44);
    let mut encrypted = vec![0; entry.parts[index].size as usize + 44];
    file.seek(SeekFrom::Start(offset))?;
    if file.read_exact(&mut encrypted).is_ok()
        && let Ok(bytes) = entry.decrypt(key, index, &encrypted)
    {
        return Ok(bytes);
    }
    let bytes = read_chunk(drive, job, entry, index, channel).await?;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(&entry.encrypt(key, index, &bytes)?)?;
    file.sync_data()?;
    Ok(bytes)
}
