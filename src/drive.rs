use crate::{
    storage::{self, Cache, Catalog, Entry, Key},
    telegram::Telegram,
    windows,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use zeroize::Zeroizing;

const CATALOG_AAD: &[u8] = b"FerrumDrive catalog v1";
const VAULT_LIMIT: u64 = storage::MAX_METADATA + 4096;

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub letter: char,
    pub cache_mib: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            letter: 'T',
            cache_mib: 512,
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
        Ok(())
    }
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

pub struct Drive {
    pub directory: DirectoryView,
    pub root: PathBuf,
    _lock: File,
    pub key: Key,
    pub catalog: Catalog,
    pub settings: Settings,
    pub cache: Cache,
    pub telegram: Option<Arc<Telegram>>,
}
impl Drive {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        for path in [&root, &root.join("cache"), &root.join("webview")] {
            if let Ok(meta) = fs::symlink_metadata(path) {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    meta.file_attributes() & 0x400 == 0,
                    "Application data requires ordinary directories on D:"
                );
            }
        }
        let location = root.canonicalize()?;
        ensure!(
            location
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with(r"\\?\D:\"),
            "Vault data must stay on D:"
        );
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
        Ok(Self {
            directory: Arc::new(RwLock::new(published(&catalog, &[]))),
            root,
            _lock: lock,
            key,
            catalog,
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
    pub fn checkpoint(&mut self, catalog: Catalog) -> Result<()> {
        Self::persist(&self.root.join("vault.fd"), &self.key, &catalog)?;
        let old = self.directory.read().unwrap().clone();
        *self.directory.write().unwrap() = published(&catalog, &old);
        self.catalog = catalog;
        Ok(())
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
