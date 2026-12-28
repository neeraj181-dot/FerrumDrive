use ferrumdrive::storage::*;
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
};
use zeroize::Zeroizing;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> anyhow::Result<Self> {
        let root = PathBuf::from("target").join(format!("dummy-{}", hex(&random::<16>()?)));
        fs::create_dir(&root)?;
        Ok(Self(root))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn encrypted_multichunk_recovery_rejects_tampering_and_never_overwrites() -> anyhow::Result<()> {
    let tmp = Scratch::new()?;
    let source = tmp.0.join("harmless.txt");
    let dummy = b"FerrumDrive dummy data. No credentials or personal files.\n".repeat(170_000);
    fs::write(&source, &dummy)?;
    let mut entry = fingerprint(&source)?;
    assert!(entry.parts.len() > 2);
    let key = Zeroizing::new(random()?);
    let mut input = fs::File::open(&source)?;
    let mut chunks = Vec::new();
    for (index, part) in entry.parts.iter_mut().enumerate() {
        part.message = Some(index as i32 + 1);
    }
    for (index, part) in entry.parts.iter().enumerate() {
        let mut block = vec![0; part.size as usize];
        input.read_exact(&mut block)?;
        let encrypted = entry.encrypt(&key, index, &block)?;
        assert!(
            !encrypted
                .windows(21)
                .any(|span| span == b"FerrumDrive dummy dat")
        );
        chunks.push(encrypted);
    }
    let alternate = entry.encrypt(&key, 0, &dummy[..CHUNK])?;
    assert_ne!(alternate, chunks[0]);
    assert!(entry.decrypt(&key, 1, &chunks[0]).is_err());
    assert!(
        entry
            .decrypt(&Zeroizing::new(random()?), 0, &chunks[0])
            .is_err()
    );
    let mut damaged = chunks[0].clone();
    damaged[45] ^= 1;
    assert!(entry.decrypt(&key, 0, &damaged).is_err());
    assert!(
        entry
            .decrypt(&key, 0, &chunks[0][..chunks[0].len() - 1])
            .is_err()
    );

    let channel = Channel {
        id: 123,
        owner: 456,
        hash: 789,
    };
    let mut catalog = Catalog {
        channel: Some(channel),
        ..Default::default()
    };
    catalog.files.insert(entry.id.clone(), entry.clone());
    catalog.validate()?;
    let backup = tmp.0.join("dummy.fdr");
    export_recovery(
        &backup,
        &key,
        &catalog,
        "harmless dummy recovery passphrase",
    )?;
    let exported = fs::read(&backup)?;
    assert!(!exported.windows(12).any(|span| span == b"harmless.txt"));
    assert!(import_recovery(&backup, "incorrect dummy passphrase").is_err());
    let (restored_key, restored) = import_recovery(&backup, "harmless dummy recovery passphrase")?;
    let recovered = &restored.files[&entry.id];

    let cache = Cache::new(tmp.0.join("cache"), chunks[0].len() as u64)?;
    cache.put(recovered, 0, &chunks[0])?;
    cache.put(recovered, 1, &chunks[1])?;
    assert!(cache.read(&restored_key, recovered, 0).is_none());
    assert!(cache.read(&restored_key, recovered, 1).is_some());

    let pending = tmp.0.join("recovery.partial");
    let mut output = fs::File::create(&pending)?;
    for (index, bytes) in chunks.iter().enumerate() {
        output.write_all(&recovered.decrypt(&restored_key, index, bytes)?)?;
    }
    output.sync_all()?;
    drop(output);
    assert!(publish(&pending, &source).is_err());
    let output = tmp.0.join("recovered.txt");
    publish(&pending, &output)?;
    assert_eq!(fs::read(output)?, dummy);
    assert_eq!(fs::read(source)?, dummy);
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_dpapi_rejects_modified_data() -> anyhow::Result<()> {
    let bytes = b"Dummy Windows credential for a local test";
    let mut protected = ferrumdrive::windows::dpapi(bytes, true)?;
    assert_ne!(protected.as_slice(), bytes);
    assert_eq!(
        ferrumdrive::windows::dpapi(&protected, false)?.as_slice(),
        bytes
    );
    let middle = protected.len() / 2;
    protected[middle] ^= 1;
    assert!(ferrumdrive::windows::dpapi(&protected, false).is_err());
    Ok(())
}
