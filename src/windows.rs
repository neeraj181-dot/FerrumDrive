use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::Path,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_SHARE_NONE, GetLogicalDrives, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        ReadFile, WriteFile,
    },
    System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
    },
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey,
        RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    },
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
};
use zeroize::{Zeroize, Zeroizing};

pub fn dpapi(bytes: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let label = "FerrumDrive\0".encode_utf16().collect::<Vec<_>>();
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    let status = unsafe {
        if protect {
            CryptProtectData(
                &input,
                label.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if status == 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(!output.pbData.is_null(), "DPAPI returned no data");
    let result = unsafe {
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(output.pbData.cast());
        copy
    };
    Ok(result)
}
pub fn free_letter(letter: char) -> Result<()> {
    ensure!(
        ('E'..='Z').contains(&letter),
        "Choose a drive letter from E to Z"
    );
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(
        mask & (1 << (letter as u32 - 'A' as u32)) == 0,
        "This drive letter is already in use"
    );
    Ok(())
}
pub fn letter_present(letter: char) -> Result<bool> {
    ensure!(
        ('E'..='Z').contains(&letter),
        "Choose a drive letter from E to Z"
    );
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(mask & (1 << (letter as u32 - 'A' as u32)) != 0)
}

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0";
const RUN_VALUE: &str = "FerrumDrive\0";

pub fn startup_command(exe_path: &Path) -> String {
    format!("\"{}\" --tray", exe_path.display())
}

pub fn set_startup(enabled: bool, exe_path: &Path) -> Result<()> {
    let subkey: Vec<u16> = RUN_SUBKEY.encode_utf16().collect();
    let value_name: Vec<u16> = RUN_VALUE.encode_utf16().collect();
    let mut hkey: HKEY = ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32).into());
    }
    struct Guard(HKEY);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
    let _guard = Guard(hkey);
    if enabled {
        let cmd: Vec<u16> = startup_command(exe_path)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let byte_len = u32::try_from(cmd.len() * 2)?;
        let res = unsafe {
            RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                cmd.as_ptr().cast(),
                byte_len,
            )
        };
        if res != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(res as i32).into());
        }
    } else {
        let res = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
        if res != ERROR_SUCCESS && res != ERROR_FILE_NOT_FOUND {
            return Err(io::Error::from_raw_os_error(res as i32).into());
        }
    }
    Ok(())
}

pub fn startup_enabled() -> bool {
    let subkey: Vec<u16> = RUN_SUBKEY.encode_utf16().collect();
    let value_name: Vec<u16> = RUN_VALUE.encode_utf16().collect();
    let mut hkey: HKEY = ptr::null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) };
    if status != ERROR_SUCCESS {
        return false;
    }
    let mut kind = 0u32;
    let mut len = 0u32;
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            ptr::null_mut(),
            &mut kind,
            ptr::null_mut(),
            &mut len,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    res == ERROR_SUCCESS && kind == REG_SZ && len > 0
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn vault_tag(root: &Path) -> String {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let upper = canonical.to_string_lossy().to_ascii_uppercase();
    let digest = Sha256::digest(upper.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}
unsafe impl Sync for SendHandle {}

/// Enforces one running FerrumDrive process per vault directory and routes
/// secondary launch attempts to restore and focus the active window.
pub struct SingleInstance {
    mutex: SendHandle,
    pipe_name: String,
    closing: Arc<AtomicBool>,
}

impl SingleInstance {
    pub fn acquire(root: &Path, show_existing: bool) -> Result<Option<Self>> {
        let tag = vault_tag(root);
        let mutex_name = wide_null(&format!("Local\\FerrumDrive-Instance-{tag}"));
        let pipe_name = format!("\\\\.\\pipe\\FerrumDrive-Wake-{tag}");

        let handle = unsafe { CreateMutexW(ptr::null(), 0, mutex_name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already_exists {
            unsafe {
                CloseHandle(handle);
            }
            if show_existing {
                unsafe {
                    AllowSetForegroundWindow(ASFW_ANY);
                }
                let _ = signal_existing(&pipe_name, b"SHOW\n");
            }
            return Ok(None);
        }

        Ok(Some(Self {
            mutex: SendHandle(handle),
            pipe_name,
            closing: Arc::new(AtomicBool::new(false)),
        }))
    }

    pub fn start_listener<F>(&self, on_show: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        let pipe_name = self.pipe_name.clone();
        let closing = self.closing.clone();
        let callback = Arc::new(on_show);
        let _ = thread::Builder::new()
            .name("ferrum-instance-pipe".into())
            .spawn(move || {
                let pipe_wide = wide_null(&pipe_name);
                while !closing.load(Ordering::Acquire) {
                    let pipe = unsafe {
                        CreateNamedPipeW(
                            pipe_wide.as_ptr(),
                            PIPE_ACCESS_DUPLEX,
                            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                            4,
                            64,
                            64,
                            0,
                            ptr::null(),
                        )
                    };
                    if pipe == INVALID_HANDLE_VALUE {
                        thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                    let connected = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) } != 0
                        || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                    if closing.load(Ordering::Acquire) {
                        unsafe {
                            DisconnectNamedPipe(pipe);
                            CloseHandle(pipe);
                        }
                        break;
                    }
                    if connected {
                        let mut buf = [0u8; 64];
                        let mut read = 0u32;
                        let ok = unsafe {
                            ReadFile(
                                pipe,
                                buf.as_mut_ptr().cast(),
                                buf.len() as u32,
                                &mut read,
                                ptr::null_mut(),
                            )
                        } != 0;
                        if ok && buf[..read as usize].starts_with(b"SHOW") {
                            callback();
                        }
                        let ack = b"OK\n";
                        let mut written = 0u32;
                        unsafe {
                            WriteFile(
                                pipe,
                                ack.as_ptr().cast(),
                                ack.len() as u32,
                                &mut written,
                                ptr::null_mut(),
                            );
                        }
                    }
                    unsafe {
                        DisconnectNamedPipe(pipe);
                        CloseHandle(pipe);
                    }
                }
            });
    }

    pub fn shutdown(&self) {
        if !self.closing.swap(true, Ordering::AcqRel) {
            let _ = signal_existing(&self.pipe_name, b"EXIT\n");
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.shutdown();
        if !self.mutex.0.is_null() {
            unsafe {
                CloseHandle(self.mutex.0);
            }
            self.mutex.0 = ptr::null_mut();
        }
    }
}

fn signal_existing(pipe_name: &str, command: &[u8]) -> bool {
    let pipe_wide = wide_null(pipe_name);
    for _ in 0..25 {
        let handle = unsafe {
            CreateFileW(
                pipe_wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_NONE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            let mut written = 0u32;
            let _ = unsafe {
                WriteFile(
                    handle,
                    command.as_ptr().cast(),
                    command.len() as u32,
                    &mut written,
                    ptr::null_mut(),
                )
            };
            let mut reply = [0u8; 16];
            let mut read = 0u32;
            let _ = unsafe {
                ReadFile(
                    handle,
                    reply.as_mut_ptr().cast(),
                    reply.len() as u32,
                    &mut read,
                    ptr::null_mut(),
                )
            };
            unsafe {
                CloseHandle(handle);
            }
            return read > 0;
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_PIPE_BUSY {
            unsafe {
                WaitNamedPipeW(pipe_wide.as_ptr(), 150);
            }
        } else {
            thread::sleep(Duration::from_millis(80));
        }
    }
    false
}
