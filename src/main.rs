#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod mount;

use anyhow::{Context, Result, ensure};
use ferrumdrive::{
    drive::{Drive, Settings},
    sync::{self, SyncStatus},
    telegram::Telegram,
    transfer_io,
    transfers::{TransferRow, Transfers},
    windows,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{
    Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    webview::NewWindowResponse,
};
use tokio::sync::{Mutex, MutexGuard};
use zeroize::Zeroizing;

const LEGACY_ROOT: &str = r"D:\FerrumDrive\data";
type Reply<T> = std::result::Result<T, String>;

struct App {
    drive: Result<Arc<Mutex<Drive>>, String>,
    mount: Mutex<Option<mount::Mount>>,
    transfers: Transfers,
    want_mounted: AtomicBool,
    user_disconnected: AtomicBool,
    reconnecting: AtomicBool,
    instance: Arc<windows::SingleInstance>,
}

impl App {
    fn get(&self) -> Result<&Arc<Mutex<Drive>>> {
        self.drive
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
    }
    fn ready(&self) -> Result<MutexGuard<'_, Drive>> {
        self.get()?
            .try_lock()
            .map_err(|_| anyhow::anyhow!("A vault operation is in progress"))
    }
}

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|err| format!("{err:#}"))
}

#[derive(Serialize)]
struct FileRow {
    id: String,
    name: String,
    folder: String,
    size: u64,
    parts: usize,
    uploaded: usize,
    sync_state: SyncStatus,
    modified: u64,
}

#[derive(Serialize)]
struct Snapshot {
    root: String,
    settings: Settings,
    session: bool,
    online: bool,
    channel: bool,
    mounted: Option<char>,
    reconnecting: bool,
    sync_pending: usize,
    startup_registered: bool,
    folders: Vec<String>,
    files: Vec<FileRow>,
}

#[tauri::command]
async fn status(app: State<'_, App>) -> Reply<Snapshot> {
    reply(
        async {
            let mut mount = app.mount.lock().await;
            if mount.as_mut().is_some_and(|mount| !mount.running()) {
                *mount = None;
            }
            let drive = app.ready()?;
            let vfs = drive.vfs.read().unwrap().clone();
            let folders: Vec<String> = vfs.folders.iter().cloned().collect();
            let sync_pending = drive.sync_queue.len();
            let files = vfs
                .files
                .iter()
                .map(|vf| FileRow {
                    id: vf.entry.id.clone(),
                    name: vf.entry.name.clone(),
                    folder: vf.entry.folder.clone(),
                    size: vf.entry.size,
                    parts: vf.entry.parts.len(),
                    uploaded: vf
                        .entry
                        .parts
                        .iter()
                        .filter(|part| part.message.is_some())
                        .count(),
                    sync_state: vf.sync_state,
                    modified: vf.entry.modified,
                })
                .collect();
            Ok(Snapshot {
                root: drive.root.display().to_string(),
                settings: drive.settings.clone(),
                session: drive.saved_session().is_file(),
                online: drive.connection().is_ok(),
                channel: drive.catalog.channel.is_some(),
                mounted: mount.as_ref().map(|mount| mount.letter),
                reconnecting: app.reconnecting.load(Ordering::Relaxed),
                sync_pending,
                startup_registered: windows::startup_enabled(),
                folders,
                files,
            })
        }
        .await,
    )
}

#[derive(Deserialize)]
struct LocalPreferences {
    letter: char,
    cache_mib: u32,
    #[serde(default)]
    start_with_windows: bool,
    #[serde(default)]
    auto_mount: bool,
    #[serde(default = "default_true")]
    auto_reconnect: bool,
}
fn default_true() -> bool {
    true
}

#[tauri::command]
async fn preferences(app: State<'_, App>, settings: LocalPreferences) -> Reply<()> {
    reply(
        async {
            let mount = app.mount.lock().await;
            ensure!(
                mount.is_none(),
                "Unmount the drive before changing settings"
            );
            let exe = std::env::current_exe().context("Could not locate application executable")?;
            windows::set_startup(settings.start_with_windows, &exe)?;
            app.ready()?.update_local_settings(
                settings.letter,
                settings.cache_mib,
                settings.start_with_windows,
                settings.auto_mount,
                settings.auto_reconnect,
            )
        }
        .await,
    )
}

#[tauri::command]
async fn bridge_settings(
    app: State<'_, App>,
    helper: Option<PathBuf>,
    digest: Option<String>,
) -> Reply<()> {
    reply(
        async {
            let mount = app.mount.lock().await;
            ensure!(
                mount.is_none(),
                "Unmount the drive before changing Explorer bridge settings"
            );
            let helper = helper.filter(|p| !p.as_os_str().is_empty());
            let digest = digest
                .map(|d| d.trim().to_owned())
                .filter(|d| !d.is_empty());
            app.ready()?
                .save_bridge(helper.as_deref(), digest.as_deref())
        }
        .await,
    )
}

#[tauri::command]
async fn connect(app: State<'_, App>) -> Reply<()> {
    reply(
        async {
            app.user_disconnected.store(false, Ordering::Relaxed);
            let mut drive = app.ready()?;
            ensure!(
                !app.transfers.active(None),
                "Finish or cancel active transfers before changing the session"
            );
            let mut telegram = Telegram::new(&drive.saved_session(), None).await?;
            telegram.connect().await?;
            drive.telegram = Some(Arc::new(telegram));
            drive.sync.wake();
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn request_code(
    app: State<'_, App>,
    api_id: i32,
    api_hash: String,
    phone: String,
) -> Reply<()> {
    let hash = Zeroizing::new(api_hash);
    let phone = Zeroizing::new(phone);
    reply(
        async {
            app.user_disconnected.store(false, Ordering::Relaxed);
            let mount = app.mount.lock().await;
            ensure!(mount.is_none(), "Unmount the drive before signing in again");
            let mut drive = app.ready()?;
            ensure!(
                !app.transfers.active(None),
                "Finish or cancel active transfers before changing the session"
            );
            let mut telegram = Telegram::new(&drive.saved_session(), Some(api_id)).await?;
            telegram.request_code(&phone, &hash).await?;
            drive.telegram = Some(Arc::new(telegram));
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn sign_in(app: State<'_, App>, code: String) -> Reply<bool> {
    let code = Zeroizing::new(code);
    reply(
        async {
            let mut drive = app.ready()?;
            let signed_in = drive.sign_in_session()?.code(code.trim()).await?;
            if signed_in {
                drive.sync.wake();
            }
            Ok(signed_in)
        }
        .await,
    )
}

#[tauri::command]
async fn two_factor(app: State<'_, App>, password: String) -> Reply<()> {
    let password = Zeroizing::new(password);
    reply(
        async {
            let mut drive = app.ready()?;
            drive.sign_in_session()?.password(&password).await?;
            drive.sync.wake();
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn disconnect(app: State<'_, App>) -> Reply<()> {
    reply(
        async {
            app.user_disconnected.store(true, Ordering::Relaxed);
            app.want_mounted.store(false, Ordering::Relaxed);
            let mut mount = app.mount.lock().await;
            if let Some(active) = mount.take() {
                active.shutdown().await?;
            }
            let mut drive = app.ready()?;
            ensure!(
                !app.transfers.active(None),
                "Finish or cancel active transfers before disconnecting"
            );
            drive.telegram = None;
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn create_channel(app: State<'_, App>) -> Reply<()> {
    reply(
        async {
            let mut drive = app.ready()?;
            ensure!(
                drive.catalog.channel.is_none(),
                "This vault already has a dedicated channel"
            );
            let channel = drive.connection()?.create_channel().await?;
            let mut catalog = drive.catalog.clone();
            catalog.channel = Some(channel);
            drive.checkpoint(catalog)?;
            let channel = drive
                .catalog
                .channel
                .as_ref()
                .context("Channel checkpoint failed")?;
            drive.connection()?.verify_channel(channel).await
        }
        .await,
    )
}

#[tauri::command]
async fn refresh_channel(app: State<'_, App>, invite: String) -> Reply<()> {
    let invite = Zeroizing::new(invite);
    reply(
        async {
            let mut drive = app.ready()?;
            let mut catalog = drive.catalog.clone();
            let channel = catalog
                .channel
                .as_ref()
                .context("Import the recovery file first")?;
            catalog.channel = Some(
                drive
                    .connection()?
                    .refresh_channel(channel, invite.trim())
                    .await?,
            );
            drive.checkpoint(catalog)
        }
        .await,
    )
}

#[tauri::command]
async fn create_folder(app: State<'_, App>, folder: String) -> Reply<bool> {
    reply(async { app.ready()?.create_folder(&folder) }.await)
}

#[tauri::command]
async fn rename_path(app: State<'_, App>, src: String, dst: String) -> Reply<()> {
    reply(
        async {
            app.ready()?.rename_or_move(&src, &dst, false)?;
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn delete_path(app: State<'_, App>, path: String) -> Reply<bool> {
    reply(async { app.ready()?.delete_path(&path) }.await)
}

#[tauri::command]
fn confirm_transfer_size(app: State<'_, App>, id: String, bytes: u64) -> Reply<()> {
    reply(app.transfers.confirm_size(&id, bytes))
}

#[tauri::command]
fn list_transfers(app: State<'_, App>) -> Vec<TransferRow> {
    app.transfers.list()
}

#[tauri::command]
fn transfer_action(app: State<'_, App>, id: String, action: String, confirmed: bool) -> Reply<()> {
    reply(app.transfers.action(&id, &action, confirmed))
}

#[tauri::command]
async fn upload(app: State<'_, App>, path: PathBuf) -> Reply<()> {
    reply(
        async {
            let drive = app.get()?.clone();
            let path = path.canonicalize()?;
            let name = transfer_io::source_name(&path)?;
            let total = path.metadata()?.len();
            let mut job = app.transfers.start(
                format!("upload:{}", name.to_uppercase()),
                name,
                "upload",
                "app",
                Some(total),
            )?;
            tokio::spawn(async move {
                if let Err(error) = transfer_io::upload_local(&drive, &mut job, &path).await {
                    job.finish_error(&error);
                }
            });
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn download(app: State<'_, App>, id: String, directory: PathBuf) -> Reply<()> {
    reply(
        async {
            let drive = app.get()?.clone();
            let entry = app
                .ready()?
                .catalog
                .files
                .get(&id)
                .filter(|entry| entry.complete())
                .cloned()
                .context("Choose a completed vault file")?;
            let directory = directory.canonicalize()?;
            let mut job = app.transfers.start(
                format!("copy:{id}"),
                entry.name.clone(),
                "download",
                "app",
                Some(entry.size),
            )?;
            tokio::spawn(async move {
                if let Err(error) =
                    transfer_io::download(&drive, &mut job, &entry, &directory).await
                {
                    job.finish_error(&error);
                }
            });
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn recovery(
    app: State<'_, App>,
    path: PathBuf,
    password: String,
    restore: bool,
) -> Reply<()> {
    let password = Zeroizing::new(password);
    reply(
        async {
            let drive = app.get()?.clone();
            tokio::task::spawn_blocking(move || {
                let mut drive = drive
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("A vault operation is in progress"))?;
                if restore {
                    drive.recovery_import(&path, &password)
                } else {
                    drive.recovery_export(&path, &password)
                }
            })
            .await?
        }
        .await,
    )
}

#[tauri::command]
async fn cached_preview(app: State<'_, App>, id: String) -> Reply<tauri::ipc::Response> {
    let Ok(drive) = app.get().cloned() else {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    };
    let bytes = tokio::task::spawn_blocking(move || -> Vec<u8> {
        let Ok(drive) = drive.try_lock() else {
            return Vec::new();
        };
        let vfs = drive.vfs.read().unwrap().clone();
        let Some(vf) = vfs.files.iter().find(|f| f.entry.id == id) else {
            return Vec::new();
        };
        let entry = &vf.entry;
        if entry.size == 0 || entry.parts.is_empty() {
            return Vec::new();
        }
        let lower = entry.name.to_ascii_lowercase();
        let is_image = [
            ".png", ".jpg", ".jpeg", ".webp", ".avif", ".gif", ".bmp", ".ico",
        ]
        .iter()
        .any(|ext| lower.ends_with(ext));
        let is_video = [".mp4", ".mov", ".m4v", ".webm", ".mkv", ".avi"]
            .iter()
            .any(|ext| lower.ends_with(ext));
        if is_image && entry.size <= 16 * 1024 * 1024 {
            let mut out = Vec::with_capacity(entry.size as usize);
            for index in 0..entry.parts.len() {
                let chunk = if let Some(ref stage_id) = vf.stage_id {
                    sync::read_staged_plaintext(&drive.root, &drive.key, stage_id, entry, index)
                        .ok()
                } else {
                    drive.cache.read(&drive.key, entry, index)
                };
                let Some(chunk) = chunk else {
                    return Vec::new();
                };
                out.extend_from_slice(&chunk);
            }
            return out;
        }
        if is_video {
            let chunk = if let Some(ref stage_id) = vf.stage_id {
                sync::read_staged_plaintext(&drive.root, &drive.key, stage_id, entry, 0).ok()
            } else {
                drive.cache.read(&drive.key, entry, 0)
            };
            if let Some(chunk) = chunk {
                return chunk.to_vec();
            }
        }
        Vec::new()
    })
    .await
    .unwrap_or_default();
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn mount_drive(app: State<'_, App>, helper: PathBuf, digest: String) -> Reply<()> {
    reply(
        async {
            let mut slot = app.mount.lock().await;
            if slot.as_mut().is_some_and(|mount| !mount.running()) {
                *slot = None;
            }
            ensure!(slot.is_none(), "FerrumDrive is already mounted");
            let letter = {
                let mut drive = app.ready()?;
                drive.save_bridge(Some(&helper), Some(digest.trim()))?;
                drive.settings.letter
            };
            *slot = Some(
                mount::Mount::start(
                    app.get()?.clone(),
                    app.transfers.clone(),
                    letter,
                    &helper,
                    digest.trim(),
                )
                .await?,
            );
            app.want_mounted.store(true, Ordering::Relaxed);
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn unmount_drive(app: State<'_, App>) -> Reply<()> {
    app.want_mounted.store(false, Ordering::Relaxed);
    let mut slot = app.mount.lock().await;
    if let Some(mount) = slot.take() {
        reply(mount.shutdown().await)?;
    }
    Ok(())
}

#[tauri::command]
async fn open_explorer(app: State<'_, App>) -> Reply<()> {
    reply(open_explorer_inner(&app).await)
}

async fn open_explorer_inner(app: &App) -> Result<()> {
    let mut mount = app.mount.lock().await;
    let mount = mount
        .as_mut()
        .filter(|mount| ferrumdrive::windows::letter_present(mount.letter).unwrap_or(false))
        .context("Mount FerrumDrive first")?;
    ensure!(mount.running(), "The mount bridge is no longer running");
    let system_root = std::env::var_os("SystemRoot").context("Windows SystemRoot is missing")?;
    std::process::Command::new(PathBuf::from(system_root).join("explorer.exe"))
        .arg(format!("{}:\\", mount.letter))
        .spawn()
        .context("Could not open Windows Explorer")?;
    Ok(())
}

#[tauri::command]
async fn quit_app(app_handle: tauri::AppHandle) -> Reply<()> {
    shutdown_and_exit(app_handle);
    Ok(())
}

fn shutdown_and_exit(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let state = app_handle.state::<App>();
        state.want_mounted.store(false, Ordering::Relaxed);
        state.instance.shutdown();
        if let Ok(drive) = state.get() {
            drive.lock().await.sync.cancel_all();
        }
        let mut slot = state.mount.lock().await;
        if let Some(mount) = slot.take() {
            let _ = mount.shutdown().await;
        }
        drop(slot);
        app_handle.exit(0);
    });
}

fn show_main_window(app_handle: &tauri::AppHandle) {
    if let Some(win) = app_handle.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn spawn_supervisor(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut backoff_secs = 2u64;
        // Initial startup auto-connect / auto-remount pass
        tokio::time::sleep(Duration::from_millis(600)).await;
        loop {
            let state = app_handle.state::<App>();
            let Ok(drive_arc) = state.get().cloned() else {
                break;
            };

            let (auto_mount, auto_reconnect, has_session, has_channel, online, bridge, letter, has_pending) = {
                let guard = drive_arc.lock().await;
                (
                    guard.settings.auto_mount,
                    guard.settings.auto_reconnect,
                    guard.saved_session().is_file(),
                    guard.catalog.channel.is_some(),
                    guard.connection().is_ok(),
                    guard
                        .settings
                        .bridge_path
                        .clone()
                        .zip(guard.settings.bridge_hash.clone()),
                    guard.settings.letter,
                    !guard.sync_queue.is_empty(),
                )
            };

            let user_disconnected = state.user_disconnected.load(Ordering::Relaxed);
            if auto_mount && !user_disconnected {
                state.want_mounted.store(true, Ordering::Relaxed);
            }
            let want_mounted = state.want_mounted.load(Ordering::Relaxed);

            let should_connect = !user_disconnected
                && has_session
                && !online
                && (want_mounted || (auto_reconnect && (has_pending || auto_mount)));

            if should_connect {
                state.reconnecting.store(true, Ordering::Relaxed);
                let session_path = { drive_arc.lock().await.saved_session() };
                if let Ok(mut tg) = Telegram::new(&session_path, None).await {
                    if tg.connect().await.is_ok() {
                        let mut guard = drive_arc.lock().await;
                        guard.telegram = Some(Arc::new(tg));
                        guard.sync.wake();
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(30);
                    }
                } else {
                    backoff_secs = (backoff_secs * 2).min(30);
                }
                state.reconnecting.store(false, Ordering::Relaxed);
            } else if online && auto_reconnect && !user_disconnected {
                // Verify active session hasn't gone stale when there is sync/mount activity
                if has_pending || want_mounted {
                    let remote_opt = {
                        let guard = drive_arc.lock().await;
                        let ch = guard.catalog.channel.clone();
                        let tg = guard.connected_session().ok().cloned();
                        ch.zip(tg)
                    };
                    if let Some((ch, tg)) = remote_opt {
                        if tg.verify_channel(&ch).await.is_err() {
                            let mut guard = drive_arc.lock().await;
                            guard.telegram = None;
                        }
                    }
                }
            }

            // Auto-mount or remount if mount bridge dropped unexpectedly
            let is_online_now = { drive_arc.lock().await.connection().is_ok() };
            if want_mounted && is_online_now && has_channel {
                if let Some((helper, digest)) = bridge {
                    let mut slot = state.mount.lock().await;
                    if slot.as_mut().is_some_and(|m| !m.running()) {
                        *slot = None;
                    }
                    if slot.is_none() {
                        if let Ok(m) = mount::Mount::start(
                            drive_arc.clone(),
                            state.transfers.clone(),
                            letter,
                            Path::new(&helper),
                            &digest,
                        )
                        .await
                        {
                            *slot = Some(m);
                            backoff_secs = 2;
                        }
                    }
                }
            }

            let sleep_for = if should_connect { backoff_secs } else { 8 };
            tokio::time::sleep(Duration::from_secs(sleep_for)).await;
        }
    });
}

fn resolve_root_with(
    env_override: Option<std::ffi::OsString>,
    legacy_root: &Path,
    local_app_data: Option<std::ffi::OsString>,
    user_profile: Option<std::ffi::OsString>,
    exe_dir: Option<PathBuf>,
) -> PathBuf {
    if let Some(custom) = env_override.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(custom);
        if std::fs::create_dir_all(&p).is_ok()
            && ferrumdrive::drive::validate_local_dir(&p).is_ok()
        {
            return p;
        }
    }
    if legacy_root.is_dir() {
        return legacy_root.to_path_buf();
    }
    if let Some(local) = local_app_data.filter(|v| !v.is_empty()) {
        return PathBuf::from(local).join("FerrumDrive").join("data");
    }
    if let Some(profile) = user_profile.filter(|v| !v.is_empty()) {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Local")
            .join("FerrumDrive")
            .join("data");
    }
    if let Some(dir) = exe_dir {
        return dir.join("data");
    }
    legacy_root.to_path_buf()
}

fn resolve_root() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    resolve_root_with(
        std::env::var_os("FERRUMDRIVE_DATA_DIR"),
        Path::new(LEGACY_ROOT),
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("USERPROFILE"),
        exe_dir,
    )
}

fn main() {
    let start_in_tray = std::env::args().any(|arg| arg == "--tray" || arg == "--minimized");
    let root = resolve_root();
    if std::fs::create_dir_all(&root).is_err() {
        return;
    }
    let instance = match windows::SingleInstance::acquire(&root, !start_in_tray) {
        Ok(Some(instance)) => Arc::new(instance),
        Ok(None) => return,
        Err(_) => return,
    };
    let drive = Drive::new(root.clone())
        .map(|drive| Arc::new(Mutex::new(drive)))
        .map_err(|err| format!("{err:#}"));
    let profile = root.join("webview");
    // Fail closed rather than allowing WebView2 to choose an unsafe or symlinked profile directory.
    if std::fs::create_dir_all(&profile).is_err()
        || ferrumdrive::drive::validate_local_dir(&profile).is_err()
    {
        return;
    }

    let transfers = Transfers::default();
    let sync_drive = drive.as_ref().ok().cloned();
    let sync_transfers = transfers.clone();
    let setup_instance = Arc::clone(&instance);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App {
            drive,
            mount: Mutex::new(None),
            transfers,
            want_mounted: AtomicBool::new(false),
            user_disconnected: AtomicBool::new(false),
            reconnecting: AtomicBool::new(false),
            instance,
        })
        .setup(move |app| {
            let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("FerrumDrive")
                .inner_size(1160.0, 640.0)
                .min_inner_size(720.0, 560.0)
                .visible(!start_in_tray)
                .theme(Some(tauri::Theme::Dark))
                .data_directory(profile)
                .devtools(false)
                .additional_browser_args("--disable-background-networking --disable-component-update --disable-sync --no-first-run --disable-features=msWebOOUI,msPdfOOUI --host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE ipc.localhost, EXCLUDE tauri.localhost\"")
                .on_navigation(|url| {
                    matches!(
                        (url.scheme(), url.host_str()),
                        ("tauri", Some("localhost")) | ("http", Some("tauri.localhost"))
                    )
                })
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .build()?;
            if start_in_tray {
                let _ = win.hide();
            }

            let wake_handle = app.handle().clone();
            setup_instance.start_listener(move || {
                let h = wake_handle.clone();
                let _ = wake_handle.run_on_main_thread(move || {
                    show_main_window(&h);
                });
            });

            let open_item = MenuItemBuilder::with_id("open", "Open FerrumDrive").build(app)?;
            let explorer_item = MenuItemBuilder::with_id("explorer", "Open Drive").build(app)?;
            let mount_item = MenuItemBuilder::with_id("mount", "Mount Drive").build(app)?;
            let unmount_item = MenuItemBuilder::with_id("unmount", "Unmount Drive").build(app)?;
            let exit_item = MenuItemBuilder::with_id("exit", "Exit FerrumDrive").build(app)?;
            let tray_menu = MenuBuilder::new(app)
                .item(&open_item)
                .item(&explorer_item)
                .separator()
                .item(&mount_item)
                .item(&unmount_item)
                .separator()
                .item(&exit_item)
                .build()?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&tray_menu)
                .tooltip("FerrumDrive · Encrypted Cloud Drive")
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .on_menu_event(|app_handle, event| match event.id().as_ref() {
                    "open" => show_main_window(app_handle),
                    "explorer" => {
                        let handle = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = handle.state::<App>();
                            let _ = open_explorer_inner(&state).await;
                        });
                    }
                    "mount" => {
                        let handle = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = handle.state::<App>();
                            let Ok(drive) = state.get() else { return };
                            let (bridge, letter) = {
                                let guard = drive.lock().await;
                                (
                                    guard.settings.bridge_path.clone().zip(guard.settings.bridge_hash.clone()),
                                    guard.settings.letter,
                                )
                            };
                            if let Some((helper, digest)) = bridge {
                                let mut slot = state.mount.lock().await;
                                if slot.is_none() {
                                    if let Ok(m) = mount::Mount::start(
                                        drive.clone(),
                                        state.transfers.clone(),
                                        letter,
                                        Path::new(&helper),
                                        &digest,
                                    )
                                    .await
                                    {
                                        *slot = Some(m);
                                        state.want_mounted.store(true, Ordering::Relaxed);
                                    }
                                }
                            } else {
                                show_main_window(&handle);
                            }
                        });
                    }
                    "unmount" => {
                        let handle = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = handle.state::<App>();
                            state.want_mounted.store(false, Ordering::Relaxed);
                            let mut slot = state.mount.lock().await;
                            if let Some(m) = slot.take() {
                                let _ = m.shutdown().await;
                            }
                        });
                    }
                    "exit" => shutdown_and_exit(app_handle.clone()),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _tray = tray_builder.build(app)?;

            let _win_ref = win;
            if let Some(drive_arc) = sync_drive {
                let coordinator = {
                    let guard = drive_arc.blocking_lock();
                    guard.sync.clone()
                };
                tauri::async_runtime::spawn(sync::run_sync_worker(
                    drive_arc,
                    sync_transfers,
                    coordinator,
                ));
            }
            spawn_supervisor(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            status,
            preferences,
            bridge_settings,
            connect,
            request_code,
            sign_in,
            two_factor,
            disconnect,
            create_channel,
            refresh_channel,
            create_folder,
            rename_path,
            delete_path,
            upload,
            download,
            list_transfers,
            transfer_action,
            confirm_transfer_size,
            recovery,
            cached_preview,
            mount_drive,
            unmount_drive,
            open_explorer,
            quit_app
        ])
        .build(tauri::generate_context!())
        .expect("FerrumDrive could not initialize Windows WebView2")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<App>();
                state.instance.shutdown();
                if let Ok(mut mount) = state.mount.try_lock() {
                    *mount = None;
                }
            }
        });
}

#[cfg(test)]
mod root_tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn resolve_root_prefers_env_then_existing_legacy_then_local_appdata() {
        let base = std::env::temp_dir().join(format!(
            "ferrumdrive-root-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let legacy = base.join("legacy_d_data");
        let missing = base.join("missing_legacy");
        let custom = base.join("custom_data");
        std::fs::create_dir_all(&legacy).unwrap();

        // 1. Explicit env override takes precedence when valid.
        let picked = resolve_root_with(
            Some(OsString::from(&custom)),
            &legacy,
            Some(OsString::from(r"C:\Users\Alice\AppData\Local")),
            None,
            None,
        );
        assert_eq!(picked, custom);

        // 2. Existing legacy D:\FerrumDrive\data directory is preserved when no override is set.
        let picked = resolve_root_with(
            None,
            &legacy,
            Some(OsString::from(r"C:\Users\Alice\AppData\Local")),
            None,
            None,
        );
        assert_eq!(picked, legacy);

        // 3. New users without legacy D:\FerrumDrive\data default to %LOCALAPPDATA%\FerrumDrive\data.
        let picked = resolve_root_with(
            None,
            &missing,
            Some(OsString::from(r"C:\Users\Alice\AppData\Local")),
            Some(OsString::from(r"C:\Users\Alice")),
            None,
        );
        assert_eq!(
            picked,
            PathBuf::from(r"C:\Users\Alice\AppData\Local")
                .join("FerrumDrive")
                .join("data")
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
