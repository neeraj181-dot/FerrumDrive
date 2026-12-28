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

#[cfg(all(windows, feature = "telegram"))]
#[test]
fn explorer_bridge_settings_verify_and_persist_across_restart() -> anyhow::Result<()> {
    let tmp = Scratch::new()?;
    let vault_root = tmp.0.join("vault-data");
    fs::create_dir_all(&vault_root)?;
    // Legacy settings.json without bridge fields must load cleanly.
    fs::write(vault_root.join("settings.json"), br#"{"letter":"T","cache_mib":512}"#)?;

    let bridge_dir = tmp.0.join("bridge");
    fs::create_dir_all(&bridge_dir)?;
    let rclone = bridge_dir.join("rclone.exe");
    let payload = b"dummy rclone executable payload for sha256 verification";
    fs::write(&rclone, payload)?;
    let expected_hash = hex(&digest(payload));

    let wrong_exe = bridge_dir.join("other.exe");
    fs::write(&wrong_exe, payload)?;
    let wrong_hash = "0".repeat(64);

    {
        let mut drive = ferrumdrive::drive::Drive::new(vault_root.clone())?;
        assert_eq!(drive.settings.letter, 'T');
        assert_eq!(drive.settings.cache_mib, 512);
        assert_eq!(drive.settings.bridge_path, None);
        assert_eq!(drive.settings.bridge_hash, None);

        // Reject invalid filename, malformed digest, and mismatched SHA-256.
        assert!(drive.save_bridge(Some(&wrong_exe), Some(&expected_hash)).is_err());
        assert!(drive.save_bridge(Some(&rclone), Some("not-hex")).is_err());
        assert!(drive.save_bridge(Some(&rclone), Some(&wrong_hash)).is_err());
        assert_eq!(drive.settings.bridge_path, None);
        assert_eq!(drive.settings.bridge_hash, None);

        // Save valid bridge settings with uppercase hex digest; stored normalized lowercase.
        let upper_hash = expected_hash.to_ascii_uppercase();
        drive.save_bridge(Some(&rclone), Some(&upper_hash))?;
        assert!(drive.settings.bridge_path.as_deref().is_some_and(|p| p.ends_with("rclone.exe")));
        assert_eq!(drive.settings.bridge_hash.as_deref(), Some(expected_hash.as_str()));
    }

    // Reopen Drive (simulates full app restart) and confirm bridge settings persist.
    {
        let mut drive = ferrumdrive::drive::Drive::new(vault_root.clone())?;
        let saved_path = drive.settings.bridge_path.clone();
        assert!(saved_path.as_deref().is_some_and(|p| p.ends_with("rclone.exe")));
        assert_eq!(drive.settings.bridge_hash.as_deref(), Some(expected_hash.as_str()));

        // Updating local storage preferences must preserve bridge settings.
        drive.update_local_settings('U', 256, true, true, false)?;
    }

    {
        let mut drive = ferrumdrive::drive::Drive::new(vault_root.clone())?;
        assert_eq!(drive.settings.letter, 'U');
        assert_eq!(drive.settings.cache_mib, 256);
        assert!(drive.settings.start_with_windows);
        assert!(drive.settings.auto_mount);
        assert!(!drive.settings.auto_reconnect);
        assert!(drive.settings.bridge_path.as_deref().is_some_and(|p| p.ends_with("rclone.exe")));
        assert_eq!(drive.settings.bridge_hash.as_deref(), Some(expected_hash.as_str()));

        // Clearing bridge settings persists across restart.
        drive.save_bridge(None, None)?;
    }

    let reopened = ferrumdrive::drive::Drive::new(vault_root)?;
    assert_eq!(reopened.settings.bridge_path, None);
    assert_eq!(reopened.settings.bridge_hash, None);
    Ok(())
}

#[cfg(windows)]
#[test]
fn single_instance_prevents_duplicate_and_signals_primary() -> anyhow::Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let tmp = Scratch::new()?;
    let vault_root = tmp.0.join("single-instance-vault");
    fs::create_dir_all(&vault_root)?;

    let primary = ferrumdrive::windows::SingleInstance::acquire(&vault_root, true)?
        .expect("primary instance must acquire lock");
    let show_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&show_calls);
    primary.start_listener(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });

    // Secondary instance with show_existing=true must fail to acquire and wake primary.
    let secondary = ferrumdrive::windows::SingleInstance::acquire(&vault_root, true)?;
    assert!(secondary.is_none());
    for _ in 0..20 {
        if show_calls.load(Ordering::SeqCst) >= 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(show_calls.load(Ordering::SeqCst), 1);

    // Secondary instance with show_existing=false (--tray) must not wake window.
    let tray_dup = ferrumdrive::windows::SingleInstance::acquire(&vault_root, false)?;
    assert!(tray_dup.is_none());
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert_eq!(show_calls.load(Ordering::SeqCst), 1);

    // Dropping primary releases mutex & closes listener so a new primary can start.
    drop(primary);
    let restarted = ferrumdrive::windows::SingleInstance::acquire(&vault_root, true)?;
    assert!(restarted.is_some());
    Ok(())
}

#[cfg(all(windows, feature = "telegram"))]
#[test]
fn vault_initializes_on_non_d_local_drive() -> anyhow::Result<()> {
    let temp_root = std::env::temp_dir().join(format!(
        "ferrumdrive-portable-{}",
        hex(&random::<8>()?)
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(temp_root.clone());
    let vault_root = temp_root.join("vault-data");
    {
        let mut drive = ferrumdrive::drive::Drive::new(vault_root.clone())?;
        drive.settings(ferrumdrive::drive::Settings {
            letter: 'T',
            cache_mib: 128,
            ..Default::default()
        })?;
    }
    let reopened = ferrumdrive::drive::Drive::new(vault_root)?;
    assert_eq!(reopened.settings.cache_mib, 128);
    Ok(())
}
