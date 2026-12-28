#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod mount;

use anyhow::{Context, Result, ensure};
use ferrumdrive::{
    drive::{Drive, Settings},
    telegram::Telegram,
    transfer_io,
    transfers::{TransferRow, Transfers},
};
use serde::Serialize;
use std::{path::PathBuf, sync::Arc};
use tauri::{Manager, State, WebviewUrl, WebviewWindowBuilder, webview::NewWindowResponse};
use tokio::sync::{Mutex, MutexGuard};
use zeroize::Zeroizing;

const ROOT: &str = r"D:\FerrumDrive\data";
type Reply<T> = std::result::Result<T, String>;

struct App {
    drive: Result<Arc<Mutex<Drive>>, String>,
    mount: Mutex<Option<mount::Mount>>,
    transfers: Transfers,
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
    size: u64,
    parts: usize,
    uploaded: usize,
}
#[derive(Serialize)]
struct Snapshot {
    root: String,
    settings: Settings,
    session: bool,
    online: bool,
    channel: bool,
    mounted: Option<char>,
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
            Ok(Snapshot {
                root: drive.root.display().to_string(),
                settings: drive.settings.clone(),
                session: drive.saved_session().is_file(),
                online: drive.connection().is_ok(),
                channel: drive.catalog.channel.is_some(),
                mounted: mount.as_ref().map(|mount| mount.letter),
                files: drive
                    .catalog
                    .files
                    .values()
                    .map(|entry| FileRow {
                        id: entry.id.clone(),
                        name: entry.name.clone(),
                        size: entry.size,
                        parts: entry.parts.len(),
                        uploaded: entry
                            .parts
                            .iter()
                            .filter(|part| part.message.is_some())
                            .count(),
                    })
                    .collect(),
            })
        }
        .await,
    )
}

#[tauri::command]
async fn preferences(app: State<'_, App>, settings: Settings) -> Reply<()> {
    reply(
        async {
            let mount = app.mount.lock().await;
            ensure!(
                mount.is_none(),
                "Unmount the drive before changing settings"
            );
            app.ready()?.settings(settings)
        }
        .await,
    )
}

#[tauri::command]
async fn connect(app: State<'_, App>) -> Reply<()> {
    reply(
        async {
            let mut drive = app.ready()?;
            ensure!(
                !app.transfers.active(None),
                "Finish or cancel active transfers before changing the session"
            );
            let mut telegram = Telegram::new(&drive.saved_session(), None).await?;
            telegram.connect().await?;
            drive.telegram = Some(Arc::new(telegram));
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
    reply(async { app.ready()?.sign_in_session()?.code(code.trim()).await }.await)
}

#[tauri::command]
async fn two_factor(app: State<'_, App>, password: String) -> Reply<()> {
    let password = Zeroizing::new(password);
    reply(async { app.ready()?.sign_in_session()?.password(&password).await }.await)
}

#[tauri::command]
async fn disconnect(app: State<'_, App>) -> Reply<()> {
    reply(
        async {
            let mut mount = app.mount.lock().await;
            let mut drive = app.ready()?;
            ensure!(
                !app.transfers.active(None),
                "Finish or cancel active transfers before disconnecting"
            );
            *mount = None;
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
async fn mount_drive(app: State<'_, App>, helper: PathBuf, digest: String) -> Reply<()> {
    reply(
        async {
            let mut slot = app.mount.lock().await;
            if slot.as_mut().is_some_and(|mount| !mount.running()) {
                *slot = None;
            }
            ensure!(slot.is_none(), "FerrumDrive is already mounted");
            let letter = app.ready()?.settings.letter;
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
            Ok(())
        }
        .await,
    )
}

#[tauri::command]
async fn unmount_drive(app: State<'_, App>) -> Reply<()> {
    let mut slot = app.mount.lock().await;
    if let Some(mount) = slot.take() {
        reply(mount.shutdown().await)?;
    }
    Ok(())
}
#[tauri::command]
async fn open_explorer(app: State<'_, App>) -> Reply<()> {
    reply(
        async {
            let mut mount = app.mount.lock().await;
            let mount = mount
                .as_mut()
                .filter(|mount| ferrumdrive::windows::letter_present(mount.letter).unwrap_or(false))
                .context("Mount FerrumDrive first")?;
            ensure!(mount.running(), "The mount bridge is no longer running");
            let system_root =
                std::env::var_os("SystemRoot").context("Windows SystemRoot is missing")?;
            std::process::Command::new(PathBuf::from(system_root).join("explorer.exe"))
                .arg(format!("{}:\\", mount.letter))
                .spawn()
                .context("Could not open Windows Explorer")?;
            Ok(())
        }
        .await,
    )
}

fn main() {
    let root = PathBuf::from(ROOT);
    let drive = Drive::new(root.clone())
        .map(|drive| Arc::new(Mutex::new(drive)))
        .map_err(|err| format!("{err:#}"));
    let profile = root.join("webview");
    // Fail closed rather than allowing WebView2 to choose a profile outside D:.
    if std::fs::create_dir_all(&profile).is_err()
        || !profile.canonicalize().is_ok_and(|path| {
            path.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with(r"\\?\D:\")
        })
    {
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App { drive, mount: Mutex::new(None), transfers: Transfers::default() })
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("FerrumDrive").inner_size(1080.0, 730.0).min_inner_size(720.0, 570.0)
                .theme(Some(tauri::Theme::Dark)).data_directory(profile)
                .devtools(false)
                .additional_browser_args("--disable-background-networking --disable-component-update --disable-sync --no-first-run --disable-features=msWebOOUI,msPdfOOUI --host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE ipc.localhost, EXCLUDE tauri.localhost\"")
                .on_navigation(|url| {
                    matches!((url.scheme(), url.host_str()), ("tauri", Some("localhost")) | ("http", Some("tauri.localhost")))
                })
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status, preferences, connect, request_code, sign_in, two_factor, disconnect,
            create_channel, refresh_channel, upload, download, list_transfers, transfer_action, confirm_transfer_size, recovery, mount_drive, unmount_drive, open_explorer
        ])
        .build(tauri::generate_context!())
        .expect("FerrumDrive could not initialize Windows WebView2")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Ok(mut mount) = app.state::<App>().mount.try_lock() { *mount = None; }
            }
        });
}
