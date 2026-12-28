use anyhow::{Context, Result, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

pub const CHUNK: usize = 4 * 1024 * 1024;
pub const MAX_METADATA: u64 = 32 * 1024 * 1024;
pub type Key = Zeroizing<[u8; 32]>;

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Windows random generator failed"))?;
    Ok(bytes)
}
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
pub fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
pub fn seal(key: &Key, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let nonce = random::<24>()?;
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_ref()).expect("fixed key size");
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("Encryption failed"))?;
    let mut record = b"FD1\0".to_vec();
    record.extend(nonce);
    record.extend(ciphertext);
    Ok(record)
}
pub fn open(key: &Key, aad: &[u8], record: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(
        record.len() >= 44 && record.starts_with(b"FD1\0"),
        "Invalid encrypted record"
    );
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_ref()).expect("fixed key size");
    cipher
        .decrypt(
            XNonce::from_slice(&record[4..28]),
            Payload {
                msg: &record[28..],
                aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| anyhow::anyhow!("Encrypted record failed authentication"))
}
pub fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "File exceeds the supported size"
    );
    Ok(bytes)
}
pub fn atomic(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let temporary = path.with_file_name(format!(".ferrum-{}.tmp", hex(&random::<16>()?)));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if replace {
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                use windows_sys::Win32::Storage::FileSystem::{
                    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
                };
                let wide = |p: &Path| {
                    p.as_os_str()
                        .encode_wide()
                        .chain(Some(0))
                        .collect::<Vec<u16>>()
                };
                let from = wide(&temporary);
                let to = wide(path);
                if unsafe {
                    MoveFileExW(
                        from.as_ptr(),
                        to.as_ptr(),
                        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                    )
                } == 0
                {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
            #[cfg(not(windows))]
            fs::rename(&temporary, path)?;
        } else {
            publish(&temporary, path)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
pub fn publish(temporary: &Path, output: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<u16>>()
        };
        let from = wide(temporary);
        let to = wide(output);
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(std::io::Error::last_os_error())
                .context("Could not publish without overwriting");
        }
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(temporary, output).context("Could not publish without overwriting")?;
        let _ = fs::remove_file(temporary);
    }
    Ok(())
}
pub fn load<T: DeserializeOwned>(key: &Key, path: &Path, aad: &[u8]) -> Result<T> {
    Ok(serde_json::from_slice(&open(
        key,
        aad,
        &read_limited(path, MAX_METADATA)?,
    )?)?)
}
pub fn save<T: Serialize>(key: &Key, path: &Path, aad: &[u8], value: &T) -> Result<()> {
    let data = Zeroizing::new(serde_json::to_vec(value)?);
    ensure!(
        (data.len() + 44) as u64 <= MAX_METADATA,
        "Vault catalog exceeds its size limit"
    );
    atomic(path, &seal(key, aad, &data)?, true)
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Channel {
    pub id: i64,
    pub hash: i64,
    pub owner: i64,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Part {
    pub size: u32,
    pub sha256: [u8; 32],
    pub message: Option<i32>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub sha256: [u8; 32],
    pub id: String,
    pub parts: Vec<Part>,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub modified: u64,
    #[serde(default)]
    pub revision: u64,
}
impl Entry {
    pub fn complete(&self) -> bool {
        self.parts.iter().all(|part| part.message.is_some())
    }
    pub fn rel_path(&self) -> String {
        if self.folder.is_empty() {
            self.name.clone()
        } else {
            format!("{}/{}", self.folder, self.name)
        }
    }
    fn aad(&self, index: usize) -> Vec<u8> {
        format!("FerrumDrive chunk v1/{}/{index}", self.id).into_bytes()
    }
    pub fn encrypt(&self, key: &Key, index: usize, plaintext: &[u8]) -> Result<Vec<u8>> {
        self.verify(index, plaintext)?;
        seal(key, &self.aad(index), plaintext)
    }
    pub fn decrypt(&self, key: &Key, index: usize, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let plaintext = open(key, &self.aad(index), bytes)?;
        self.verify(index, &plaintext)?;
        Ok(plaintext)
    }
    pub fn verify(&self, index: usize, bytes: &[u8]) -> Result<()> {
        let info = self.parts.get(index).context("Unknown chunk")?;
        ensure!(
            bytes.len() == info.size as usize && digest(bytes) == info.sha256,
            "Chunk integrity check failed"
        );
        Ok(())
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub channel: Option<Channel>,
    pub files: BTreeMap<String, Entry>,
    #[serde(default)]
    pub folders: BTreeSet<String>,
}
impl Catalog {
    pub fn ensure_folder_chain(&mut self, folder: &str) -> Result<String> {
        let normalized = normalize_folder(folder)?;
        for ancestor in parent_folders(&normalized) {
            if !self
                .folders
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&ancestor))
            {
                self.folders.insert(ancestor);
            }
        }
        Ok(normalized)
    }

    pub fn validate(&self) -> Result<()> {
        let mut names = HashSet::new();
        let mut folder_names = HashSet::new();
        let mut ids = HashSet::new();
        for folder in &self.folders {
            ensure!(!folder.is_empty(), "Folder path cannot be empty");
            let normalized = normalize_folder(folder)?;
            ensure!(normalized == *folder, "Unnormalized folder path");
            ensure!(
                folder_names.insert(folder.to_uppercase()),
                "Duplicate folder"
            );
        }
        for (id, entry) in &self.files {
            ensure!(
                id == &entry.id
                    && id.len() == 32
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "Invalid file identifier"
            );
            let normalized_folder = normalize_folder(&entry.folder)?;
            ensure!(
                normalized_folder == entry.folder,
                "Unnormalized entry folder"
            );
            check_name(&entry.name)?;
            let rel_upper = entry.rel_path().to_uppercase();
            ensure!(
                !folder_names.contains(&rel_upper),
                "File path collides with a folder"
            );
            ensure!(
                names.insert((entry.folder.to_uppercase(), entry.name.to_uppercase())),
                "Duplicate filename"
            );
            ensure!(
                entry.parts.len() as u64 == entry.size.div_ceil(CHUNK as u64),
                "Invalid chunk count"
            );
            let mut remaining = entry.size;
            for part in &entry.parts {
                let expected = remaining.min(CHUNK as u64);
                ensure!(part.size as u64 == expected, "Invalid chunk length");
                remaining -= expected;
                if let Some(message) = part.message {
                    ensure!(
                        message > 0 && ids.insert(message),
                        "Invalid or repeated Telegram message"
                    );
                }
            }
        }
        if let Some(channel) = &self.channel {
            ensure!(
                channel.id > 0 && channel.owner > 0 && channel.hash != 0,
                "Invalid dedicated channel"
            );
        } else {
            ensure!(ids.is_empty(), "Catalog has messages without a channel");
        }
        Ok(())
    }
}

pub fn normalize_folder(raw: &str) -> Result<String> {
    let cleaned = raw.replace('\\', "/");
    let trimmed = cleaned.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let mut segments = Vec::new();
    for seg in trimmed.split('/') {
        ensure!(
            !seg.is_empty() && seg != "." && seg != "..",
            "Invalid folder path segment"
        );
        check_name(seg)?;
        segments.push(seg);
    }
    Ok(segments.join("/"))
}

pub fn split_rel_path(raw: &str) -> Result<(String, String)> {
    let cleaned = raw.replace('\\', "/");
    let trimmed = cleaned.trim_start_matches('/');
    ensure!(
        !trimmed.is_empty() && !trimmed.ends_with('/'),
        "Invalid file path"
    );
    match trimmed.rsplit_once('/') {
        Some((folder, name)) => {
            let folder = normalize_folder(folder)?;
            check_name(name)?;
            Ok((folder, name.to_owned()))
        }
        None => {
            check_name(trimmed)?;
            Ok((String::new(), trimmed.to_owned()))
        }
    }
}

pub fn parent_folders(folder: &str) -> Vec<String> {
    if folder.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    for seg in folder.split('/') {
        if !cur.is_empty() {
            cur.push('/');
        }
        cur.push_str(seg);
        out.push(cur.clone());
    }
    out
}
pub fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.encode_utf16().count() <= 220 && !name.ends_with(['.', ' ']),
        "Unsupported Windows filename"
    );
    ensure!(
        !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)),
        "Unsupported Windows filename"
    );
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    ensure!(
        !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].chars().count() == 1
            && "123456789¹²³".contains(&stem[3..])),
        "Reserved Windows filename"
    );
    Ok(())
}
pub fn fingerprint(path: &Path) -> Result<Entry> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("Unsupported source filename")?;
    check_name(name)?;
    let mut file = File::open(path)?;
    let mut parts = Vec::new();
    let mut full = Sha256::new();
    let mut data = Zeroizing::new(vec![0; CHUNK]);
    let mut size = 0;
    loop {
        let count = (&mut file).take(CHUNK as u64).read(&mut data)?;
        if count == 0 {
            break;
        }
        let mut used = count;
        while used < CHUNK {
            let additional = file.read(&mut data[used..])?;
            if additional == 0 {
                break;
            }
            used += additional;
        }
        full.update(&data[..used]);
        size += used as u64;
        parts.push(Part {
            size: used as u32,
            sha256: digest(&data[..used]),
            message: None,
        });
    }
    Ok(Entry {
        name: name.to_owned(),
        size,
        sha256: full.finalize().into(),
        id: hex(&random::<16>()?),
        parts,
        folder: String::new(),
        modified: unix_now(),
        revision: 1,
    })
}

#[derive(Serialize, Deserialize)]
struct Backup {
    version: u32,
    master: [u8; 32],
    catalog: Catalog,
}
impl Drop for Backup {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.master.zeroize();
    }
}
fn backup_key(password: &str, salt: &[u8]) -> Result<Key> {
    ensure!(
        password.chars().count() >= 16 && password.len() <= 1024,
        "Use a recovery passphrase of 16 to 1,024 characters"
    );
    let params = Params::new(65536, 3, 1, Some(32)).expect("fixed Argon2 parameters");
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|_| anyhow::anyhow!("Could not derive recovery key"))?;
    Ok(key)
}
pub fn export_recovery(path: &Path, master: &Key, catalog: &Catalog, password: &str) -> Result<()> {
    let salt = random::<16>()?;
    let mut blob = b"FDR1".to_vec();
    blob.extend(salt);
    let record = Backup {
        version: 1,
        master: **master,
        catalog: catalog.clone(),
    };
    let bytes = Zeroizing::new(serde_json::to_vec(&record)?);
    blob.extend(seal(
        &backup_key(password, &salt)?,
        b"FerrumDrive recovery v1",
        &bytes,
    )?);
    ensure!(
        blob.len() as u64 <= MAX_METADATA,
        "Recovery file exceeds its size limit"
    );
    atomic(path, &blob, false)
}
pub fn import_recovery(path: &Path, password: &str) -> Result<(Key, Catalog)> {
    let blob = read_limited(path, MAX_METADATA)?;
    ensure!(
        blob.len() > 20 && blob.starts_with(b"FDR1"),
        "Invalid recovery file"
    );
    let bytes = open(
        &backup_key(password, &blob[4..20])?,
        b"FerrumDrive recovery v1",
        &blob[20..],
    )?;
    let mut backup: Backup = serde_json::from_slice(&bytes)?;
    ensure!(backup.version == 1, "Unsupported recovery version");
    backup.catalog.validate()?;
    Ok((
        Zeroizing::new(backup.master),
        std::mem::take(&mut backup.catalog),
    ))
}

pub struct Cache {
    directory: PathBuf,
    cap: u64,
}
impl Cache {
    pub fn new(directory: PathBuf, cap: u64) -> Result<Self> {
        fs::create_dir_all(&directory)?;
        let cache = Self { directory, cap };
        cache.trim(0)?;
        Ok(cache)
    }
    fn path(&self, entry: &Entry, index: usize) -> PathBuf {
        self.directory.join(format!("{}-{index}.fdc", entry.id))
    }
    fn trim(&self, reserve: u64) -> Result<()> {
        let mut files = Vec::new();
        let mut size = 0u64;
        for file in fs::read_dir(&self.directory)? {
            let file = file?;
            let name = file.file_name().to_string_lossy().into_owned();
            let ours = name
                .strip_suffix(".fdc")
                .and_then(|name| name.split_once('-'))
                .is_some_and(|(id, index)| {
                    id.len() == 32
                        && id.bytes().all(|b| b.is_ascii_hexdigit())
                        && index.parse::<usize>().is_ok()
                });
            if !file.file_type()?.is_file() || !ours {
                continue;
            }
            let meta = file.metadata()?;
            size = size.saturating_add(meta.len());
            files.push((meta.modified()?, meta.len(), file.path()));
        }
        files.sort_by_key(|file| file.0);
        for (_, bytes, path) in files {
            if size.saturating_add(reserve) <= self.cap {
                break;
            }
            fs::remove_file(path)?;
            size -= bytes;
        }
        Ok(())
    }
    pub fn read(&self, key: &Key, entry: &Entry, index: usize) -> Option<Zeroizing<Vec<u8>>> {
        let bytes = read_limited(&self.path(entry, index), CHUNK as u64 + 44).ok()?;
        entry.decrypt(key, index, &bytes).ok()
    }
    pub fn discard(&self, entry: &Entry) -> Result<()> {
        for index in 0..entry.parts.len() {
            match fs::remove_file(self.path(entry, index)) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(err).context("Could not discard this transfer's cached chunk");
                }
            }
        }
        Ok(())
    }
    pub fn put(&self, entry: &Entry, index: usize, ciphertext: &[u8]) -> Result<()> {
        if ciphertext.len() as u64 > self.cap {
            return Ok(());
        }
        self.trim(ciphertext.len() as u64)?;
        atomic(&self.path(entry, index), ciphertext, true)
    }
}
