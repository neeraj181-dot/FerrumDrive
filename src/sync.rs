use crate::{
    drive::Drive,
    storage::{self, CHUNK, Catalog, Entry, Key, Part},
    transfers::{Job, Phase, Transfers},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::sync::{Mutex, Notify};
use zeroize::{Zeroize, Zeroizing};

const SYNC_QUEUE_AAD: &[u8] = b"FerrumDrive sync queue v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    Synced,
    Queued,
    Uploading,
    WaitingNetwork,
    Paused,
    Failed,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SyncRecord {
    pub op_id: String,
    pub stage_id: String,
    pub entry: Entry,
    pub status: SyncStatus,
    pub attempts: u32,
    pub next_retry_at: u64,
    pub last_error: Option<String>,
}

#[derive(Clone)]
pub struct VfsFile {
    pub entry: Arc<Entry>,
    pub stage_id: Option<String>,
    pub sync_state: SyncStatus,
}

#[derive(Clone, Default)]
pub struct VfsTree {
    pub folders: BTreeSet<String>,
    pub files: Vec<VfsFile>,
}

impl VfsTree {
    pub fn build(catalog: &Catalog, pending: &[SyncRecord]) -> Self {
        let mut folders: BTreeSet<String> = catalog.folders.clone();
        let mut by_path: BTreeMap<String, VfsFile> = BTreeMap::new();

        for entry in catalog.files.values() {
            if !entry.complete() {
                continue;
            }
            for ancestor in storage::parent_folders(&entry.folder) {
                if !folders.iter().any(|f| f.eq_ignore_ascii_case(&ancestor)) {
                    folders.insert(ancestor);
                }
            }
            by_path.insert(
                entry.rel_path().to_uppercase(),
                VfsFile {
                    entry: Arc::new(entry.clone()),
                    stage_id: None,
                    sync_state: SyncStatus::Synced,
                },
            );
        }

        for record in pending {
            for ancestor in storage::parent_folders(&record.entry.folder) {
                if !folders.iter().any(|f| f.eq_ignore_ascii_case(&ancestor)) {
                    folders.insert(ancestor);
                }
            }
            by_path.insert(
                record.entry.rel_path().to_uppercase(),
                VfsFile {
                    entry: Arc::new(record.entry.clone()),
                    stage_id: Some(record.stage_id.clone()),
                    sync_state: record.status,
                },
            );
        }

        Self {
            folders,
            files: by_path.into_values().collect(),
        }
    }

    pub fn has_folder(&self, folder: &str) -> bool {
        if folder.is_empty() {
            return true;
        }
        self.folders.iter().any(|f| f.eq_ignore_ascii_case(folder))
    }

    pub fn get_file(&self, folder: &str, name: &str) -> Option<&VfsFile> {
        self.files.iter().find(|item| {
            item.entry.folder.eq_ignore_ascii_case(folder)
                && item.entry.name.eq_ignore_ascii_case(name)
        })
    }

    pub fn list_dir(&self, folder: &str) -> (Vec<String>, Vec<VfsFile>) {
        let mut child_folders = Vec::new();
        for candidate in &self.folders {
            let parent = match candidate.rsplit_once('/') {
                Some((p, _)) => p,
                None => "",
            };
            if parent.eq_ignore_ascii_case(folder) {
                child_folders.push(candidate.clone());
            }
        }
        let child_files = self
            .files
            .iter()
            .filter(|item| item.entry.folder.eq_ignore_ascii_case(folder))
            .cloned()
            .collect();
        (child_folders, child_files)
    }
}

pub type VfsView = Arc<RwLock<Arc<VfsTree>>>;

pub fn write_cache_dir(root: &Path) -> Result<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    let dir = root.join("write-cache");
    fs::create_dir_all(&dir)?;
    ensure!(
        fs::symlink_metadata(&dir)?.file_attributes() & 0x400 == 0,
        "Write cache requires an ordinary directory on D:"
    );
    Ok(dir)
}

pub fn stage_path(root: &Path, stage_id: &str) -> PathBuf {
    root.join("write-cache").join(format!("{stage_id}.fdw"))
}

/// Encrypted local staging writer for write-back Explorer and app saves.
pub struct WriteStage {
    path: PathBuf,
    file: Option<File>,
    stage_id: String,
    key: Key,
    entry: Entry,
    buffer: Zeroizing<Vec<u8>>,
    full_hash: Sha256,
    committed: bool,
}

impl WriteStage {
    pub fn create(root: &Path, key: Key, folder: String, name: String) -> Result<Self> {
        let dir = write_cache_dir(root)?;
        let stage_id = storage::hex(&storage::random::<16>()?);
        let id = storage::hex(&storage::random::<16>()?);
        let path = dir.join(format!("{stage_id}.fdw"));
        let file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)?;
        Ok(Self {
            path,
            file: Some(file),
            stage_id,
            key,
            entry: Entry {
                name,
                size: 0,
                sha256: [0; 32],
                id,
                parts: Vec::new(),
                folder,
                modified: storage::unix_now(),
                revision: 1,
            },
            buffer: Zeroizing::new(Vec::with_capacity(CHUNK)),
            full_hash: Sha256::new(),
            committed: false,
        })
    }

    fn flush_chunk(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let index = self.entry.parts.len();
        let len = self.buffer.len() as u32;
        let part_hash = storage::digest(&self.buffer);
        self.full_hash.update(&self.buffer);
        self.entry.size += u64::from(len);
        self.entry.parts.push(Part {
            size: len,
            sha256: part_hash,
            message: None,
        });
        let ciphertext = self.entry.encrypt(&self.key, index, &self.buffer)?;
        self.file
            .as_mut()
            .expect("stage file open")
            .write_all(&ciphertext)?;
        self.buffer.zeroize();
        self.buffer.clear();
        Ok(())
    }

    pub fn append(&mut self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            let take = bytes.len().min(CHUNK - self.buffer.len());
            self.buffer.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.buffer.len() == CHUNK {
                self.flush_chunk()?;
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<(Entry, String)> {
        self.flush_chunk()?;
        if let Some(file) = self.file.as_mut() {
            file.sync_data()?;
        }
        self.file.take();
        self.entry.sha256 = self.full_hash.clone().finalize().into();
        self.entry.modified = storage::unix_now();
        self.committed = true;
        Ok((self.entry.clone(), self.stage_id.clone()))
    }
}

impl Drop for WriteStage {
    fn drop(&mut self) {
        self.file.take();
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn read_staged_ciphertext(
    root: &Path,
    stage_id: &str,
    entry: &Entry,
    index: usize,
) -> Result<Vec<u8>> {
    let info = entry.parts.get(index).context("Unknown staged chunk")?;
    let path = stage_path(root, stage_id);
    let mut file = File::open(&path).context("Local encrypted staging file is missing")?;
    let offset = index as u64 * (CHUNK as u64 + 44);
    file.seek(SeekFrom::Start(offset))?;
    let mut ciphertext = vec![0; info.size as usize + 44];
    file.read_exact(&mut ciphertext)
        .context("Staged encrypted chunk is truncated")?;
    Ok(ciphertext)
}

pub fn read_staged_plaintext(
    root: &Path,
    key: &Key,
    stage_id: &str,
    entry: &Entry,
    index: usize,
) -> Result<Zeroizing<Vec<u8>>> {
    let ciphertext = read_staged_ciphertext(root, stage_id, entry, index)?;
    entry.decrypt(key, index, &ciphertext)
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct SyncQueueFile {
    pub records: Vec<SyncRecord>,
}

pub fn load_sync_queue(root: &Path, key: &Key) -> Result<Vec<SyncRecord>> {
    let path = root.join("sync-queue.fd");
    let mut records = match storage::read_limited(&path, storage::MAX_METADATA) {
        Ok(bytes) => {
            let plain = storage::open(key, SYNC_QUEUE_AAD, &bytes)?;
            let parsed: SyncQueueFile = serde_json::from_slice(&plain)?;
            parsed.records
        }
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Vec::new()
        }
        Err(err) => return Err(err),
    };
    for record in &mut records {
        if record.status == SyncStatus::Uploading || record.status == SyncStatus::WaitingNetwork {
            record.status = SyncStatus::Queued;
            record.next_retry_at = 0;
        }
        if !record.entry.parts.is_empty() && !stage_path(root, &record.stage_id).is_file() {
            record.status = SyncStatus::Failed;
            record.last_error = Some("Local encrypted staging file was not found on disk".into());
        }
    }
    Ok(records)
}

pub fn save_sync_queue(root: &Path, key: &Key, records: &[SyncRecord]) -> Result<()> {
    let path = root.join("sync-queue.fd");
    let data = SyncQueueFile {
        records: records.to_vec(),
    };
    storage::save(key, &path, SYNC_QUEUE_AAD, &data)
}

pub fn is_transient_sync_error(err: &anyhow::Error) -> bool {
    let msg = format!("{err:#}").to_ascii_lowercase();
    msg.contains("connect to telegram")
        || msg.contains("interrupted")
        || msg.contains("timed out")
        || msg.contains("timeout")
        || msg.contains("did not confirm")
        || msg.contains("cannot validate")
        || msg.contains("connection")
        || msg.contains("busy")
        || msg.contains("flood")
        || msg.contains("reset")
}

#[derive(Clone)]
pub struct SyncCoordinator {
    pub notify: Arc<Notify>,
    active_ops: Arc<std::sync::Mutex<BTreeMap<String, tokio::sync::watch::Sender<bool>>>>,
}

impl Default for SyncCoordinator {
    fn default() -> Self {
        Self {
            notify: Arc::new(Notify::new()),
            active_ops: Arc::new(std::sync::Mutex::new(BTreeMap::new())),
        }
    }
}

impl SyncCoordinator {
    pub fn cancel_op(&self, op_id: &str) {
        if let Some(tx) = self.active_ops.lock().unwrap().get(op_id) {
            let _ = tx.send(true);
        }
    }

    pub fn cancel_all(&self) {
        for tx in self.active_ops.lock().unwrap().values() {
            let _ = tx.send(true);
        }
    }

    pub fn wake(&self) {
        self.notify.notify_one();
    }

    fn register_op(&self, op_id: &str) -> tokio::sync::watch::Receiver<bool> {
        let (tx, rx) = tokio::sync::watch::channel(false);
        self.active_ops
            .lock()
            .unwrap()
            .insert(op_id.to_owned(), tx);
        rx
    }

    fn unregister_op(&self, op_id: &str) {
        self.active_ops.lock().unwrap().remove(op_id);
    }
}

pub async fn run_sync_worker(
    drive: Arc<Mutex<Drive>>,
    transfers: Transfers,
    sync: SyncCoordinator,
) {
    loop {
        let next = {
            let mut guard = drive.lock().await;
            let now = storage::unix_now();
            let mut chosen: Option<SyncRecord> = None;
            for rec in &mut guard.sync_queue {
                if rec.status == SyncStatus::Queued
                    || (rec.status == SyncStatus::WaitingNetwork && rec.next_retry_at <= now)
                {
                    rec.status = SyncStatus::Uploading;
                    chosen = Some(rec.clone());
                    break;
                }
            }
            if chosen.is_some() {
                let _ = guard.save_sync_state();
            }
            chosen
        };

        let Some(mut record) = next else {
            tokio::select! {
                _ = sync.notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
            continue;
        };

        let mut cancel_rx = sync.register_op(&record.op_id);
        let op_id = record.op_id.clone();
        let job_res = transfers.start(
            format!("sync:{op_id}"),
            record.entry.rel_path(),
            "upload",
            "app",
            Some(record.entry.size),
        );

        let mut job = match job_res {
            Ok(job) => job,
            Err(_) => {
                sync.unregister_op(&op_id);
                tokio::time::sleep(Duration::from_millis(250)).await;
                continue;
            }
        };

        let result = process_sync_record(&drive, &mut job, &mut record, &mut cancel_rx).await;
        sync.unregister_op(&op_id);

        match result {
            Ok(()) => {}
            Err(error) => {
                let superseded_or_cancelled = *cancel_rx.borrow() || job.cancelled();
                if superseded_or_cancelled {
                    job.finish_error(&anyhow::anyhow!("Transfer cancelled"));
                    continue;
                }
                let transient = is_transient_sync_error(&error);
                let mut guard = drive.lock().await;
                if let Some(slot) = guard.sync_queue.iter_mut().find(|r| r.op_id == op_id) {
                    slot.attempts = slot.attempts.saturating_add(1);
                    slot.last_error = Some(format!("{error:#}"));
                    if transient {
                        let exp = slot.attempts.min(5);
                        let delay = (2u64 << exp).min(60);
                        slot.status = SyncStatus::WaitingNetwork;
                        slot.next_retry_at = storage::unix_now() + delay;
                    } else {
                        slot.status = SyncStatus::Failed;
                    }
                    let _ = guard.save_sync_state();
                }
                job.finish_error(&error);
            }
        }
    }
}

async fn process_sync_record(
    drive: &Arc<Mutex<Drive>>,
    job: &mut Job,
    record: &mut SyncRecord,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    job.gate(Phase::Preparing).await?;
    let (root, channel, remote) = {
        let guard = drive.lock().await;
        let channel = guard
            .catalog
            .channel
            .clone()
            .context("Configure a dedicated channel first")?;
        let remote = Arc::clone(guard.connected_session()?);
        (guard.root.clone(), channel, remote)
    };
    job.run(remote.verify_channel(&channel)).await?;

    let mut completed: u64 = record
        .entry
        .parts
        .iter()
        .filter(|p| p.message.is_some())
        .map(|p| u64::from(p.size))
        .sum();
    job.progress(completed);

    for index in 0..record.entry.parts.len() {
        if *cancel_rx.borrow() {
            anyhow::bail!("Sync operation superseded or deleted");
        }
        if record.entry.parts[index].message.is_some() {
            continue;
        }
        job.gate(Phase::Transferring).await?;
        let ciphertext =
            read_staged_ciphertext(&root, &record.stage_id, &record.entry, index)?;
        let remote = {
            let guard = drive.lock().await;
            ensure!(
                guard.catalog.channel.as_ref() == Some(&channel),
                "The vault channel changed"
            );
            Arc::clone(guard.connected_session()?)
        };
        let label = format!("fd-{}-{index}", record.entry.id);
        let msg_id = tokio::select! { biased;
            _ = cancel_rx.changed() => anyhow::bail!("Sync operation superseded or deleted"),
            res = job.run(remote.upload(&channel, &ciphertext, &label)) => res?,
        };

        record.entry.parts[index].message = Some(msg_id);
        {
            let mut guard = drive.lock().await;
            if let Some(slot) = guard
                .sync_queue
                .iter_mut()
                .find(|r| r.op_id == record.op_id)
            {
                slot.entry.parts[index].message = Some(msg_id);
                guard.save_sync_state()?;
            } else {
                anyhow::bail!("Sync operation superseded or deleted");
            }
            let _ = guard.cache.put(&record.entry, index, &ciphertext);
        }
        completed += u64::from(record.entry.parts[index].size);
        job.progress(completed);
    }

    loop {
        if *cancel_rx.borrow() {
            anyhow::bail!("Sync operation superseded or deleted");
        }
        job.gate(Phase::Verifying).await?;
        let mut guard = drive.lock().await;
        ensure!(
            guard.catalog.channel.as_ref() == Some(&channel),
            "The vault channel changed"
        );
        let Some(pos) = guard
            .sync_queue
            .iter()
            .position(|r| r.op_id == record.op_id)
        else {
            anyhow::bail!("Sync operation superseded or deleted");
        };
        // Pick up any rename/move applied while chunks were uploading.
        let latest_entry = guard.sync_queue[pos].entry.clone();
        let mut catalog = guard.catalog.clone();
        catalog.ensure_folder_chain(&latest_entry.folder)?;
        let stale_ids: Vec<String> = catalog
            .files
            .iter()
            .filter(|(_, e)| {
                e.folder.eq_ignore_ascii_case(&latest_entry.folder)
                    && e.name.eq_ignore_ascii_case(&latest_entry.name)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for stale_id in stale_ids {
            if let Some(old) = catalog.files.remove(&stale_id) {
                let _ = guard.cache.discard(&old);
            }
        }
        catalog
            .files
            .insert(latest_entry.id.clone(), latest_entry.clone());

        let stage_id = record.stage_id.clone();
        let committed = job.try_commit(|| {
            guard.checkpoint(catalog)?;
            guard.sync_queue.remove(pos);
            guard.save_sync_state()?;
            let _ = fs::remove_file(stage_path(&guard.root, &stage_id));
            Ok(())
        })?;
        if committed {
            break;
        }
    }
    Ok(())
}
