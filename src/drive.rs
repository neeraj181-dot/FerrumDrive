use crate::{
    storage::{self, Cache, Catalog, Entry, Key},
    sync::{self, SyncCoordinator, SyncRecord, SyncStatus, VfsTree, VfsView},
    telegram::Telegram,
    windows,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use zeroize::Zeroizing;

const CATALOG_AAD: &[u8] = b"FerrumDrive catalog v1";
const VAULT_LIMIT: u64 = storage::MAX_METADATA + 4096;

fn default_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub letter: char,
    pub cache_mib: u32,
    #[serde(default)]
    pub bridge_path: Option<String>,
    #[serde(default)]
    pub bridge_hash: Option<String>,
    #[serde(default)]
    pub start_with_windows: bool,
    #[serde(default)]
    pub auto_mount: bool,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            letter: 'T',
            cache_mib: 512,
            bridge_path: None,
            bridge_hash: None,
            start_with_windows: false,
            auto_mount: false,
            auto_reconnect: true,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            ('E'..='Z').contains(&self.letter),
            "Choose a drive letter from E to Z"
        );
        ensure!(
            self.cache_mib <= 32768,
            "Cache limit must be 0 to 32768 MiB"
        );
        match (&self.bridge_path, &self.bridge_hash) {
            (None, None) => {}
            (Some(path), Some(hash)) => {
                ensure!(!path.trim().is_empty(), "Select the reviewed rclone.exe");
                ensure!(
                    Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("rclone.exe")),
                    "Select the reviewed rclone.exe"
                );
                ensure!(
                    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Enter the verified 64-character SHA-256 of rclone.exe"
                );
            }
            _ => anyhow::bail!("Both the rclone.exe path and its verified SHA-256 are required"),
        }
        Ok(())
    }
}

/// Verify an external `rclone.exe` executable against its expected 64-hex SHA-256 digest.
/// Returns `(canonical_path, normalized_lowercase_hex, display_path, read_handle)`.
pub fn verify_bridge_executable(
    helper: &Path,
    digest: &str,
) -> Result<(PathBuf, String, String, File)> {
    let digest = digest.trim();
    ensure!(
        helper
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("rclone.exe")),
        "Select the reviewed rclone.exe"
    );
    ensure!(
        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "Enter the verified 64-character SHA-256 of rclone.exe"
    );
    let canonical = helper
        .canonicalize()
        .context("Selected rclone.exe could not be found")?;
    // Deny writes and replacement while hashing (and launching) the executable.
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let file = options
        .open(&canonical)
        .context("Could not open the selected rclone.exe")?;
    let mut reader = (&file).take(128 * 1024 * 1024 + 1);
    let mut hasher = Sha256::new();
    let total = std::io::copy(&mut reader, &mut hasher)?;
    ensure!(total <= 128 * 1024 * 1024, "Bridge executable is too large");
    let actual = storage::hex(&hasher.finalize());
    ensure!(
        actual.eq_ignore_ascii_case(digest),
        "rclone.exe does not match its reviewed SHA-256"
    );
    let raw = canonical.to_string_lossy();
    let display = raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned();
    Ok((canonical, actual, display, file))
}
pub type DirectoryView = Arc<RwLock<Arc<Vec<Arc<Entry>>>>>;

fn published(catalog: &Catalog, old: &[Arc<Entry>]) -> Arc<Vec<Arc<Entry>>> {
    let previous: std::collections::BTreeMap<_, _> =
        old.iter().map(|entry| (&entry.id, entry)).collect();
    Arc::new(
        catalog
            .files
            .values()
            .filter(|entry| entry.complete())
            .map(|entry| {
                previous
                    .get(&entry.id)
                    .map(|item| Arc::clone(item))
                    .unwrap_or_else(|| Arc::new(entry.clone()))
            })
            .collect(),
    )
}

/// Verify that `path` exists as an ordinary directory on a local Windows drive
/// (rejecting symlinks/junctions and UNC network paths).
pub fn validate_local_dir(path: &Path) -> Result<PathBuf> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Application data requires ordinary directories (symlinks and junctions are not supported)"
        );
    }
    let location = path.canonicalize()?;
    let raw = location.to_string_lossy();
    let bytes = raw.as_bytes();
    let is_local_drive = bytes.starts_with(br"\\?\")
        && bytes.get(4).is_some_and(|b| b.is_ascii_alphabetic())
        && bytes.get(5) == Some(&b':')
        && bytes.get(6) == Some(&b'\\');
    ensure!(
        is_local_drive,
        "Vault data must stay on a local drive (network UNC paths are not supported)"
    );
    Ok(location)
}

pub struct Drive {
    pub directory: DirectoryView,
    pub vfs: VfsView,
    pub root: PathBuf,
    _lock: File,
    pub key: Key,
    pub catalog: Catalog,
    pub sync_queue: Vec<SyncRecord>,
    pub sync: SyncCoordinator,
    pub settings: Settings,
    pub cache: Cache,
    pub telegram: Option<Arc<Telegram>>,
}
impl Drive {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        for path in [
            &root,
            &root.join("cache"),
            &root.join("write-cache"),
            &root.join("webview"),
        ] {
            if let Ok(meta) = fs::symlink_metadata(path) {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    meta.file_attributes() & 0x400 == 0,
                    "Application data requires ordinary directories (symlinks and junctions are not supported)"
                );
            }
        }
        let _location = validate_local_dir(&root)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("vault.lock"))?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .context("FerrumDrive is already using this vault")?;
        let vault = root.join("vault.fd");
        let (key, catalog) = match storage::read_limited(&vault, VAULT_LIMIT) {
            Ok(bytes) => Self::decode(&bytes)?,
            Err(err)
                if err
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                let key = Zeroizing::new(storage::random()?);
                let catalog = Catalog::default();
                Self::persist(&vault, &key, &catalog)?;
                (key, catalog)
            }
            Err(err) => return Err(err),
        };
        let sync_queue = sync::load_sync_queue(&root, &key)?;
        let settings: Settings = match storage::read_limited(&root.join("settings.json"), 4096) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(err)
                if err
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Settings::default()
            }
            Err(err) => return Err(err),
        };
        settings.validate()?;
        let cache = Cache::new(root.join("cache"), settings.cache_mib as u64 * 1024 * 1024)?;
        let vfs_tree = Arc::new(VfsTree::build(&catalog, &sync_queue));
        Ok(Self {
            directory: Arc::new(RwLock::new(published(&catalog, &[]))),
            vfs: Arc::new(RwLock::new(vfs_tree)),
            root,
            _lock: lock,
            key,
            catalog,
            sync_queue,
            sync: SyncCoordinator::default(),
            settings,
            cache,
            telegram: None,
        })
    }

    fn decode(bytes: &[u8]) -> Result<(Key, Catalog)> {
        ensure!(
            bytes.len() >= 8 && bytes.starts_with(b"FDV1"),
            "Vault header is invalid"
        );
        let length = u32::from_le_bytes(bytes[4..8].try_into()?) as usize;
        ensure!(
            length > 0 && length <= 4000 && bytes.len() > 8 + length,
            "Vault record is incomplete"
        );
        let secret = windows::dpapi(&bytes[8..8 + length], false)
            .context("Windows could not unlock this vault")?;
        let key = Zeroizing::new(secret.as_slice().try_into().context("Invalid vault key")?);
        let plaintext = storage::open(&key, CATALOG_AAD, &bytes[8 + length..])?;
        let catalog: Catalog = serde_json::from_slice(&plaintext)?;
        catalog.validate()?;
        Ok((key, catalog))
    }
    fn persist(path: &Path, key: &Key, catalog: &Catalog) -> Result<()> {
        catalog.validate()?;
        let wrapped = windows::dpapi(key.as_ref(), true)?;
        let encrypted = storage::seal(
            key,
            CATALOG_AAD,
            &Zeroizing::new(serde_json::to_vec(catalog)?),
        )?;
        let mut bytes = b"FDV1".to_vec();
        bytes.extend(u32::try_from(wrapped.len())?.to_le_bytes());
        bytes.extend_from_slice(&wrapped);
        bytes.extend(encrypted);
        ensure!(
            bytes.len() as u64 <= VAULT_LIMIT,
            "Vault catalog exceeds its size limit"
        );
        storage::atomic(path, &bytes, true)
    }
    pub fn refresh_vfs(&self) {
        let tree = Arc::new(VfsTree::build(&self.catalog, &self.sync_queue));
        *self.vfs.write().unwrap() = tree;
    }
    pub fn save_sync_state(&self) -> Result<()> {
        sync::save_sync_queue(&self.root, &self.key, &self.sync_queue)?;
        self.refresh_vfs();
        Ok(())
    }
    pub fn checkpoint(&mut self, catalog: Catalog) -> Result<()> {
        Self::persist(&self.root.join("vault.fd"), &self.key, &catalog)?;
        let old = self.directory.read().unwrap().clone();
        *self.directory.write().unwrap() = published(&catalog, &old);
        self.catalog = catalog;
        self.refresh_vfs();
        Ok(())
    }
    pub fn enqueue_write(&mut self, entry: Entry, stage_id: String) -> Result<String> {
        let op_id = storage::hex(&storage::random::<16>()?);
        let mut catalog = self.catalog.clone();
        let before_folders = catalog.folders.len();
        catalog.ensure_folder_chain(&entry.folder)?;
        let rel_upper = entry.rel_path().to_uppercase();
        ensure!(
            !catalog
                .folders
                .iter()
                .any(|f| f.to_uppercase() == rel_upper),
            "A folder already uses that path"
        );
        if catalog.folders.len() != before_folders {
            self.checkpoint(catalog)?;
        }

        // Supersede any existing queued/uploading entry for the same destination path.
        let mut i = 0;
        while i < self.sync_queue.len() {
            if self.sync_queue[i]
                .entry
                .folder
                .eq_ignore_ascii_case(&entry.folder)
                && self.sync_queue[i]
                    .entry
                    .name
                    .eq_ignore_ascii_case(&entry.name)
            {
                let old = self.sync_queue.remove(i);
                self.sync.cancel_op(&old.op_id);
                let _ = fs::remove_file(sync::stage_path(&self.root, &old.stage_id));
            } else {
                i += 1;
            }
        }

        self.sync_queue.push(SyncRecord {
            op_id: op_id.clone(),
            stage_id,
            entry,
            status: SyncStatus::Queued,
            attempts: 0,
            next_retry_at: 0,
            last_error: None,
        });
        self.save_sync_state()?;
        self.sync.wake();
        Ok(op_id)
    }

    pub fn create_folder(&mut self, folder: &str) -> Result<bool> {
        let normalized = storage::normalize_folder(folder)?;
        ensure!(!normalized.is_empty(), "Folder path cannot be empty");
        let tree = self.vfs.read().unwrap().clone();
        if tree.has_folder(&normalized) {
            return Ok(false);
        }
        let (parent, name) = storage::split_rel_path(&normalized)?;
        ensure!(
            tree.get_file(&parent, &name).is_none(),
            "A file already uses that name"
        );
        let mut catalog = self.catalog.clone();
        catalog.ensure_folder_chain(&normalized)?;
        self.checkpoint(catalog)?;
        Ok(true)
    }

    pub fn delete_path(&mut self, rel: &str) -> Result<bool> {
        let normalized = storage::normalize_folder(rel)?;
        ensure!(!normalized.is_empty(), "Cannot delete root folder");
        let (parent, name) = storage::split_rel_path(&normalized)?;
        let prefix_upper = format!("{}/", normalized.to_uppercase());
        let target_upper = normalized.to_uppercase();

        let mut changed_sync = false;
        let mut i = 0;
        while i < self.sync_queue.len() {
            let e = &self.sync_queue[i].entry;
            let is_target_file = e.folder.eq_ignore_ascii_case(&parent)
                && e.name.eq_ignore_ascii_case(&name);
            let is_under_folder = e.folder.to_uppercase() == target_upper
                || e.folder.to_uppercase().starts_with(&prefix_upper);
            if is_target_file || is_under_folder {
                let removed = self.sync_queue.remove(i);
                self.sync.cancel_op(&removed.op_id);
                let _ = fs::remove_file(sync::stage_path(&self.root, &removed.stage_id));
                changed_sync = true;
            } else {
                i += 1;
            }
        }

        let mut catalog = self.catalog.clone();
        let mut changed_catalog = false;
        let remove_ids: Vec<String> = catalog
            .files
            .iter()
            .filter(|(_, e)| {
                (e.folder.eq_ignore_ascii_case(&parent) && e.name.eq_ignore_ascii_case(&name))
                    || e.folder.to_uppercase() == target_upper
                    || e.folder.to_uppercase().starts_with(&prefix_upper)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in remove_ids {
            if let Some(removed) = catalog.files.remove(&id) {
                let _ = self.cache.discard(&removed);
                changed_catalog = true;
            }
        }
        let remove_folders: Vec<String> = catalog
            .folders
            .iter()
            .filter(|f| {
                let fu = f.to_uppercase();
                fu == target_upper || fu.starts_with(&prefix_upper)
            })
            .cloned()
            .collect();
        for folder in remove_folders {
            catalog.folders.remove(&folder);
            changed_catalog = true;
        }

        if changed_catalog {
            self.checkpoint(catalog)?;
        }
        if changed_sync {
            self.save_sync_state()?;
        }
        Ok(changed_catalog || changed_sync)
    }

    pub fn rename_or_move(&mut self, src_rel: &str, dst_rel: &str, overwrite: bool) -> Result<bool> {
        let src_norm = storage::normalize_folder(src_rel)?;
        let dst_norm = storage::normalize_folder(dst_rel)?;
        ensure!(
            !src_norm.is_empty() && !dst_norm.is_empty(),
            "Invalid source or destination path"
        );
        if src_norm == dst_norm {
            return Ok(false);
        }
        let (src_parent, src_name) = storage::split_rel_path(&src_norm)?;
        let (dst_parent, dst_name) = storage::split_rel_path(&dst_norm)?;

        let tree = self.vfs.read().unwrap().clone();
        let src_is_folder = tree.has_folder(&src_norm);
        let src_is_file = tree.get_file(&src_parent, &src_name).is_some();
        ensure!(src_is_folder || src_is_file, "Source path does not exist");

        let dst_exists_folder = tree.has_folder(&dst_norm);
        let dst_exists_file = tree.get_file(&dst_parent, &dst_name).is_some();
        if src_is_folder {
            let src_prefix = format!("{}/", src_norm.to_uppercase());
            ensure!(
                !dst_norm.to_uppercase().starts_with(&src_prefix),
                "Cannot move a folder into itself"
            );
            ensure!(
                !dst_exists_folder && !dst_exists_file,
                "Destination already exists"
            );
        } else {
            ensure!(!dst_exists_folder, "Destination is a folder");
            if dst_exists_file {
                ensure!(overwrite, "Destination file already exists");
                self.delete_path(&dst_norm)?;
            }
        }

        let mut catalog = self.catalog.clone();
        catalog.ensure_folder_chain(&dst_parent)?;
        let mut changed_catalog = !dst_parent.is_empty();
        let mut changed_sync = false;

        if src_is_folder {
            let src_upper = src_norm.to_uppercase();
            let src_prefix = format!("{src_upper}/");
            let old_folders: Vec<String> = catalog
                .folders
                .iter()
                .filter(|f| {
                    let fu = f.to_uppercase();
                    fu == src_upper || fu.starts_with(&src_prefix)
                })
                .cloned()
                .collect();
            for old in old_folders {
                catalog.folders.remove(&old);
                let suffix = &old[src_norm.len()..];
                catalog.folders.insert(format!("{dst_norm}{suffix}"));
                changed_catalog = true;
            }
            if !catalog
                .folders
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&dst_norm))
            {
                catalog.folders.insert(dst_norm.clone());
                changed_catalog = true;
            }
            for entry in catalog.files.values_mut() {
                let fu = entry.folder.to_uppercase();
                if fu == src_upper || fu.starts_with(&src_prefix) {
                    let suffix = &entry.folder[src_norm.len()..];
                    entry.folder = format!("{dst_norm}{suffix}");
                    entry.modified = storage::unix_now();
                    changed_catalog = true;
                }
            }
            for rec in &mut self.sync_queue {
                let fu = rec.entry.folder.to_uppercase();
                if fu == src_upper || fu.starts_with(&src_prefix) {
                    let suffix = &rec.entry.folder[src_norm.len()..];
                    rec.entry.folder = format!("{dst_norm}{suffix}");
                    rec.entry.modified = storage::unix_now();
                    changed_sync = true;
                }
            }
        } else {
            for entry in catalog.files.values_mut() {
                if entry.folder.eq_ignore_ascii_case(&src_parent)
                    && entry.name.eq_ignore_ascii_case(&src_name)
                {
                    entry.folder = dst_parent.clone();
                    entry.name = dst_name.clone();
                    entry.modified = storage::unix_now();
                    entry.revision = entry.revision.saturating_add(1);
                    changed_catalog = true;
                }
            }
            for rec in &mut self.sync_queue {
                if rec.entry.folder.eq_ignore_ascii_case(&src_parent)
                    && rec.entry.name.eq_ignore_ascii_case(&src_name)
                {
                    rec.entry.folder = dst_parent.clone();
                    rec.entry.name = dst_name.clone();
                    rec.entry.modified = storage::unix_now();
                    rec.entry.revision = rec.entry.revision.saturating_add(1);
                    changed_sync = true;
                }
            }
        }

        if changed_catalog {
            self.checkpoint(catalog)?;
        }
        if changed_sync {
            self.save_sync_state()?;
        }
        Ok(dst_exists_file)
    }

    pub fn settings(&mut self, settings: Settings) -> Result<()> {
        settings.validate()?;
        let cache = Cache::new(
            self.root.join("cache"),
            settings.cache_mib as u64 * 1024 * 1024,
        )?;
        storage::atomic(
            &self.root.join("settings.json"),
            &serde_json::to_vec(&settings)?,
            true,
        )?;
        self.settings = settings;
        self.cache = cache;
        Ok(())
    }
    pub fn update_local_settings(
        &mut self,
        letter: char,
        cache_mib: u32,
        start_with_windows: bool,
        auto_mount: bool,
        auto_reconnect: bool,
    ) -> Result<()> {
        let updated = Settings {
            letter,
            cache_mib,
            bridge_path: self.settings.bridge_path.clone(),
            bridge_hash: self.settings.bridge_hash.clone(),
            start_with_windows,
            auto_mount,
            auto_reconnect,
        };
        self.settings(updated)
    }
    pub fn save_bridge(&mut self, helper: Option<&Path>, digest: Option<&str>) -> Result<()> {
        let (bridge_path, bridge_hash) = match (helper, digest) {
            (None, None) => (None, None),
            (Some(path), Some(hash)) => {
                let (_, normalized_hash, display_path, _) = verify_bridge_executable(path, hash)?;
                (Some(display_path), Some(normalized_hash))
            }
            _ => anyhow::bail!("Both the rclone.exe path and its verified SHA-256 are required"),
        };
        let mut updated = self.settings.clone();
        updated.bridge_path = bridge_path;
        updated.bridge_hash = bridge_hash;
        updated.validate()?;
        storage::atomic(
            &self.root.join("settings.json"),
            &serde_json::to_vec(&updated)?,
            true,
        )?;
        self.settings = updated;
        Ok(())
    }
    pub fn recovery_export(&self, path: &Path, password: &str) -> Result<()> {
        storage::export_recovery(path, &self.key, &self.catalog, password)
    }
    pub fn recovery_import(&mut self, path: &Path, password: &str) -> Result<()> {
        ensure!(
            self.catalog.channel.is_none() && self.catalog.files.is_empty(),
            "Recovery import requires an empty vault"
        );
        let (key, catalog) = storage::import_recovery(path, password)?;
        Self::persist(&self.root.join("vault.fd"), &key, &catalog)?;
        self.key = key;
        *self.directory.write().unwrap() = published(&catalog, &[]);
        self.catalog = catalog;
        self.refresh_vfs();
        Ok(())
    }
    pub fn connection(&self) -> Result<&Telegram> {
        Ok(self.connected_session()?.as_ref())
    }
    pub fn connected_session(&self) -> Result<&Arc<Telegram>> {
        self.telegram
            .as_ref()
            .filter(|telegram| telegram.owner.is_some())
            .context("Connect to Telegram first")
    }
    pub fn sign_in_session(&mut self) -> Result<&mut Telegram> {
        self.telegram
            .as_mut()
            .and_then(Arc::get_mut)
            .context("Start a new sign-in first")
    }
    pub fn saved_session(&self) -> PathBuf {
        self.root.join("telegram.dpapi")
    }
}
