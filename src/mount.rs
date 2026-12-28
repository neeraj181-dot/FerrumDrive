use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use ferrumdrive::{
    drive::{Drive, verify_bridge_executable},
    storage,
    sync::{self, VfsFile, VfsView, WriteStage},
    transfer_io,
    transfers::{Job, Phase, Transfers},
    windows,
};
use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Frame, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::{
    convert::Infallible,
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, Semaphore},
    task::JoinHandle,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

type Shared = Arc<Mutex<Drive>>;
type Body = UnsyncBoxBody<Bytes, std::io::Error>;

pub struct Mount {
    pub letter: char,
    child: Child,
    server: JoinHandle<()>,
    clients: tokio::sync::watch::Sender<bool>,
    transfers: Transfers,
}
impl Drop for Mount {
    fn drop(&mut self) {
        self.stop_listening();
        let _ = self.child.kill();
    }
}
impl Mount {
    fn stop_listening(&mut self) {
        self.transfers.stop_explorer();
        self.clients.send_replace(true);
        self.server.abort();
    }

    pub async fn shutdown(mut self) -> Result<()> {
        self.stop_listening();
        if self.child.try_wait()?.is_none() {
            self.child
                .kill()
                .context("Could not stop the Explorer bridge")?;
        }
        tokio::time::timeout(Duration::from_secs(3), async {
            while self.child.try_wait()?.is_none() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Ok::<_, std::io::Error>(())
        })
        .await
        .context("Windows did not confirm bridge exit within three seconds")??;
        Ok(())
    }
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub async fn start(
        drive: Shared,
        transfers: Transfers,
        letter: char,
        helper: &Path,
        digest: &str,
    ) -> Result<Self> {
        windows::free_letter(letter)?;
        let (helper, _, _, file) = verify_bridge_executable(helper, digest)?;
        let (root, vfs, remote, channel) = {
            let drive = tokio::time::timeout(Duration::from_secs(2), drive.lock())
                .await
                .context("The vault is busy")?;
            let channel = drive
                .catalog
                .channel
                .clone()
                .context("Create or restore your dedicated private channel first")?;
            (
                drive.root.clone(),
                drive.vfs.clone(),
                drive.connected_session()?.clone(),
                channel,
            )
        };
        tokio::time::timeout(Duration::from_secs(12), remote.verify_channel(&channel))
            .await
            .context("Telegram channel verification timed out")??;
        drop(remote);
        let rclone_cache = root.join("rclone-vfs");
        std::fs::create_dir_all(&rclone_cache)?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let token = Arc::new(storage::hex(&storage::random::<32>()?));
        let server_token = token.clone();
        let (clients, closing) = tokio::sync::watch::channel(false);
        let server_transfers = transfers.clone();
        let server = tokio::spawn(async move {
            let transfers = server_transfers;
            let permits = Arc::new(Semaphore::new(48));
            loop {
                let (stream, _) = match listener.accept().await {
                    Ok(value) => value,
                    Err(_) => break,
                };
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    continue;
                };
                let drive = drive.clone();
                let token = server_token.clone();
                let vfs = vfs.clone();
                let transfers = transfers.clone();
                let mut closing = closing.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let connection = http1::Builder::new()
                        .keep_alive(false)
                        .timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(5))
                        .max_buf_size(32768)
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |request| {
                                let drive = drive.clone();
                                let token = token.clone();
                                let vfs = vfs.clone();
                                let transfers = transfers.clone();
                                async move {
                                    Ok::<_, Infallible>(
                                        response(request, drive, vfs, &token, transfers).await,
                                    )
                                }
                            }),
                        );
                    run_connection(&mut closing, connection).await;
                });
            }
        });
        let mut command = Command::new(&helper);
        command.env_clear();
        for name in [
            "SystemRoot",
            "WINDIR",
            "SystemDrive",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "ProgramFiles",
            "ProgramFiles(x86)",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command
            .env("TEMP", &root)
            .env("TMP", &root)
            .env("RCLONE_CONFIG_FERRUM_TYPE", "webdav")
            .env(
                "RCLONE_CONFIG_FERRUM_URL",
                format!("http://{address}/{token}/"),
            )
            .args([
                "mount",
                "ferrum:",
                &format!("{letter}:"),
                "--config",
                "NUL",
                "--cache-dir",
                &rclone_cache.to_string_lossy(),
                "--vfs-cache-mode",
                "writes",
                "--vfs-write-back",
                "500ms",
                "--vfs-cache-max-age",
                "10m",
                "--vfs-cache-poll-interval",
                "30s",
                "--dir-cache-time",
                "2s",
                "--contimeout",
                "5s",
                "--timeout",
                "30s",
                "--low-level-retries",
                "2",
                "--retries",
                "2",
                "--volname",
                "FerrumDrive",
                "--log-level",
                "ERROR",
            ])
            .current_dir(&root)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                server.abort();
                return Err(error).context("Could not launch the verified mount bridge");
            }
        };
        drop(file);
        let mut mount = Self {
            letter,
            child,
            server,
            clients,
            transfers,
        };
        for _ in 0..48 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            ensure!(
                mount.running(),
                "Mount bridge exited. Check WinFsp and the selected drive letter."
            );
            if windows::letter_present(letter)? {
                return Ok(mount);
            }
        }
        anyhow::bail!("Windows did not expose the mounted drive");
    }
}

async fn run_connection(
    closing: &mut tokio::sync::watch::Receiver<bool>,
    connection: impl std::future::Future,
) {
    tokio::select! { biased;
        _ = closing.wait_for(|closed| *closed) => {}
        _ = tokio::time::timeout(Duration::from_secs(3600), connection) => {}
    }
}

fn full(bytes: impl Into<Bytes>) -> Body {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed_unsync()
}

fn empty(status: StatusCode) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(full(Bytes::new()))
        .unwrap()
}

fn text_response(status: StatusCode, msg: impl Into<Bytes>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(full(msg))
        .unwrap()
}

fn encode_segment(seg: &str) -> String {
    utf8_percent_encode(seg, NON_ALPHANUMERIC).to_string()
}

fn href_path(token: &str, rel_path: &str, is_dir: bool) -> String {
    if rel_path.is_empty() {
        return format!("/{token}/");
    }
    let encoded: Vec<String> = rel_path.split('/').map(encode_segment).collect();
    if is_dir {
        format!("/{token}/{}/", encoded.join("/"))
    } else {
        format!("/{token}/{}", encoded.join("/"))
    }
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn format_http_date(unix_secs: u64) -> String {
    let days = (unix_secs / 86400) as i64;
    let rem = unix_secs % 86400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days.rem_euclid(7)) as usize];
    // Howard Hinnant civil-from-days algorithm
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(m - 1) as usize];
    format!("{weekday}, {d:02} {month} {year:04} {hour:02}:{minute:02}:{second:02} GMT")
}

fn prop_folder(token: &str, folder_path: &str) -> String {
    let href = href_path(token, folder_path, true);
    let name = folder_path
        .rsplit_once('/')
        .map(|(_, n)| n)
        .unwrap_or(folder_path);
    let display = if name.is_empty() {
        String::from("FerrumDrive")
    } else {
        xml(name)
    };
    format!(
        "<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:displayname>{display}</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    )
}

fn prop_file(token: &str, file: &VfsFile) -> String {
    let entry = &file.entry;
    let href = href_path(token, &entry.rel_path(), false);
    let modified = if entry.modified > 0 {
        format!(
            "<D:getlastmodified>{}</D:getlastmodified>",
            format_http_date(entry.modified)
        )
    } else {
        String::new()
    };
    let etag = format!("{}-{}", storage::hex(&entry.sha256), entry.revision);
    format!(
        "<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname><D:resourcetype/><D:getcontentlength>{}</D:getcontentlength><D:getcontenttype>application/octet-stream</D:getcontenttype><D:getetag>&quot;{etag}&quot;</D:getetag>{modified}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
        xml(&entry.name),
        entry.size
    )
}

fn byte_range(header: Option<&str>, size: u64) -> std::result::Result<(u64, u64, StatusCode), ()> {
    let Some(header) = header else {
        return Ok((0, size, StatusCode::OK));
    };
    let spec = header.trim().strip_prefix("bytes=").ok_or(())?;
    if spec.contains(',') {
        return Err(());
    }
    let (start, end) = spec.split_once('-').ok_or(())?;
    if start.is_empty() {
        let suffix = end.parse::<u64>().map_err(|_| ())?;
        if suffix == 0 || size == 0 {
            return Err(());
        }
        return Ok((size.saturating_sub(suffix), size, StatusCode::PARTIAL_CONTENT));
    }
    let start = start.parse::<u64>().map_err(|_| ())?;
    let end = if end.is_empty() {
        size
    } else {
        end.parse::<u64>()
            .map_err(|_| ())?
            .saturating_add(1)
            .min(size)
    };
    if start >= end {
        return Err(());
    }
    Ok((start, end, StatusCode::PARTIAL_CONTENT))
}

fn decode_dav_path(uri_path: &str, token: &str) -> Option<String> {
    let mut parts = uri_path.splitn(3, '/');
    if parts.next() != Some("") || parts.next() != Some(token) {
        return None;
    }
    let raw = parts.next().unwrap_or_default();
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    let trimmed = decoded.trim_matches('/');
    if trimmed.is_empty() {
        return Some(String::new());
    }
    storage::normalize_folder(trimmed).ok()
}

fn parse_destination(headers: &hyper::HeaderMap, token: &str) -> Option<String> {
    let raw = headers.get("destination")?.to_str().ok()?.trim();
    let path_part = if let Some(idx) = raw.find("://") {
        let rest = &raw[idx + 3..];
        match rest.find('/') {
            Some(slash) => &rest[slash..],
            None => "/",
        }
    } else {
        raw
    };
    let clean = path_part.split(['?', '#']).next().unwrap_or(path_part);
    decode_dav_path(clean, token)
}

async fn response(
    request: Request<Incoming>,
    drive: Shared,
    vfs: VfsView,
    token: &str,
    transfers: Transfers,
) -> Response<Body> {
    let Some(rel_path) = decode_dav_path(request.uri().path(), token) else {
        return empty(StatusCode::NOT_FOUND);
    };

    let method = request.method().clone();
    match method {
        Method::OPTIONS => {
            return Response::builder()
                .header("DAV", "1, 2")
                .header(
                    header::ALLOW,
                    "OPTIONS, PROPFIND, PROPPATCH, GET, HEAD, PUT, DELETE, MKCOL, MOVE, COPY",
                )
                .body(full(Bytes::new()))
                .unwrap();
        }
        m if m.as_str() == "PROPFIND" => {
            let depth = request
                .headers()
                .get("depth")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("0");
            if depth != "0" && depth != "1" {
                return empty(StatusCode::FORBIDDEN);
            }
            let tree = vfs.read().unwrap().clone();
            if rel_path.is_empty() {
                let mut body = String::from(
                    r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#,
                );
                body.push_str(&prop_folder(token, ""));
                if depth == "1" {
                    let (folders, files) = tree.list_dir("");
                    for f in folders {
                        body.push_str(&prop_folder(token, &f));
                    }
                    for file in &files {
                        body.push_str(&prop_file(token, file));
                    }
                }
                body.push_str("</D:multistatus>");
                return Response::builder()
                    .status(207)
                    .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
                    .body(full(body))
                    .unwrap();
            }
            if tree.has_folder(&rel_path) {
                let canonical_folder = tree
                    .folders
                    .iter()
                    .find(|f| f.eq_ignore_ascii_case(&rel_path))
                    .cloned()
                    .unwrap_or(rel_path);
                let mut body = String::from(
                    r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#,
                );
                body.push_str(&prop_folder(token, &canonical_folder));
                if depth == "1" {
                    let (folders, files) = tree.list_dir(&canonical_folder);
                    for f in folders {
                        body.push_str(&prop_folder(token, &f));
                    }
                    for file in &files {
                        body.push_str(&prop_file(token, file));
                    }
                }
                body.push_str("</D:multistatus>");
                return Response::builder()
                    .status(207)
                    .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
                    .body(full(body))
                    .unwrap();
            }
            let Ok((folder, name)) = storage::split_rel_path(&rel_path) else {
                return empty(StatusCode::NOT_FOUND);
            };
            let Some(file) = tree.get_file(&folder, &name) else {
                return empty(StatusCode::NOT_FOUND);
            };
            let mut body = String::from(
                r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#,
            );
            body.push_str(&prop_file(token, file));
            body.push_str("</D:multistatus>");
            return Response::builder()
                .status(207)
                .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
                .body(full(body))
                .unwrap();
        }
        m if m.as_str() == "PROPPATCH" => {
            let href = href_path(token, &rel_path, false);
            let body = format!(
                r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>{href}</D:href><D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#
            );
            return Response::builder()
                .status(207)
                .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
                .body(full(body))
                .unwrap();
        }
        m if m.as_str() == "MKCOL" => {
            if rel_path.is_empty() {
                return empty(StatusCode::METHOD_NOT_ALLOWED);
            }
            let mut guard = drive.lock().await;
            return match guard.create_folder(&rel_path) {
                Ok(true) => empty(StatusCode::CREATED),
                Ok(false) => empty(StatusCode::METHOD_NOT_ALLOWED),
                Err(err) => text_response(StatusCode::CONFLICT, format!("{err:#}")),
            };
        }
        Method::DELETE => {
            if rel_path.is_empty() {
                return empty(StatusCode::METHOD_NOT_ALLOWED);
            }
            let mut guard = drive.lock().await;
            return match guard.delete_path(&rel_path) {
                Ok(true) => empty(StatusCode::NO_CONTENT),
                Ok(false) => empty(StatusCode::NOT_FOUND),
                Err(err) => text_response(StatusCode::CONFLICT, format!("{err:#}")),
            };
        }
        m if m.as_str() == "MOVE" => {
            let Some(dst_path) = parse_destination(request.headers(), token) else {
                return empty(StatusCode::BAD_REQUEST);
            };
            let overwrite = request
                .headers()
                .get("overwrite")
                .and_then(|v| v.to_str().ok())
                .is_none_or(|v| !v.eq_ignore_ascii_case("F"));
            let mut guard = drive.lock().await;
            return match guard.rename_or_move(&rel_path, &dst_path, overwrite) {
                Ok(true) => empty(StatusCode::NO_CONTENT),
                Ok(false) => empty(StatusCode::CREATED),
                Err(err) => {
                    let msg = format!("{err:#}");
                    let status = if msg.contains("does not exist") {
                        StatusCode::NOT_FOUND
                    } else if msg.contains("already exists") {
                        StatusCode::PRECONDITION_FAILED
                    } else {
                        StatusCode::CONFLICT
                    };
                    text_response(status, msg)
                }
            };
        }
        m if m.as_str() == "COPY" => {
            let Some(dst_path) = parse_destination(request.headers(), token) else {
                return empty(StatusCode::BAD_REQUEST);
            };
            let overwrite = request
                .headers()
                .get("overwrite")
                .and_then(|v| v.to_str().ok())
                .is_none_or(|v| !v.eq_ignore_ascii_case("F"));
            return handle_copy(drive, vfs, &rel_path, &dst_path, overwrite).await;
        }
        Method::PUT => {
            return handle_put(request, drive, vfs, &rel_path).await;
        }
        Method::GET | Method::HEAD => {}
        _ => {
            return empty(StatusCode::METHOD_NOT_ALLOWED);
        }
    }

    // GET / HEAD
    if rel_path.is_empty() {
        return empty(StatusCode::METHOD_NOT_ALLOWED);
    }
    let tree = vfs.read().unwrap().clone();
    if tree.has_folder(&rel_path) {
        return empty(StatusCode::METHOD_NOT_ALLOWED);
    }
    let Ok((folder, name)) = storage::split_rel_path(&rel_path) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let Some(vfs_file) = tree.get_file(&folder, &name).cloned() else {
        return empty(StatusCode::NOT_FOUND);
    };
    let entry = vfs_file.entry.clone();
    drop(tree);

    let range = request.headers().get(header::RANGE);
    let parsed = match range {
        Some(value) => value
            .to_str()
            .map_err(|_| ())
            .and_then(|s| byte_range(Some(s), entry.size)),
        None => byte_range(None, entry.size),
    };
    let Ok((start, end, status)) = parsed else {
        return Response::builder()
            .status(416)
            .header(header::CONTENT_RANGE, format!("bytes */{}", entry.size))
            .body(full(Bytes::new()))
            .unwrap();
    };
    let etag = format!("{}-{}", storage::hex(&entry.sha256), entry.revision);
    let mut reply = Response::builder()
        .status(status)
        .header(header::CONTENT_LENGTH, end - start)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::ETAG, format!("\"{etag}\""))
        .header(header::CACHE_CONTROL, "no-store");
    if status == StatusCode::PARTIAL_CONTENT {
        reply = reply.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{}", end - 1, entry.size),
        );
    }
    if method == Method::HEAD {
        return reply.body(full(Bytes::new())).unwrap();
    }

    let read_key = format!("read:{}:", entry.id);
    if transfers.cancelled_recently(&read_key) {
        return empty(StatusCode::FORBIDDEN);
    }
    let mut job = match storage::random::<16>().and_then(|id| {
        transfers.start(
            format!("{read_key}{}", storage::hex(&id)),
            entry.rel_path(),
            "download",
            "explorer",
            Some(end - start),
        )
    }) {
        Ok(job) => job,
        Err(_) => return empty(StatusCode::SERVICE_UNAVAILABLE),
    };

    if start == end {
        if let Err(error) = job.commit(|| Ok(())).await {
            let response = transfer_failure(&job);
            job.finish_error(&error);
            return response;
        }
        return reply.body(full(Bytes::new())).unwrap();
    }

    if let Some(stage_id) = vfs_file.stage_id {
        let (root, key) = {
            let guard = drive.lock().await;
            (guard.root.clone(), guard.key.clone())
        };
        let provider = (root, key, stage_id, entry);
        return reply
            .body(explorer_body(
                job,
                start,
                end,
                provider,
                |(root, key, stage_id, entry), _, index| {
                    let root = root.clone();
                    let key = key.clone();
                    let stage_id = stage_id.clone();
                    let entry = entry.clone();
                    Box::pin(async move {
                        tokio::task::spawn_blocking(move || {
                            sync::read_staged_plaintext(&root, &key, &stage_id, &entry, index)
                        })
                        .await
                        .context("Staged chunk read panicked")?
                    })
                },
            ))
            .unwrap();
    }

    let authorized = async {
        job.gate(Phase::Preparing).await?;
        tokio::time::timeout(
            Duration::from_secs(10),
            transfer_io::authorize(&drive, &job),
        )
        .await
        .context("Explorer read authorization timed out")?
    }
    .await;
    let channel = match authorized {
        Ok(channel) => channel,
        Err(error) => {
            let response = transfer_failure(&job);
            job.finish_error(&error);
            return response;
        }
    };
    let provider = (drive, entry, channel);
    reply
        .body(explorer_body(
            job,
            start,
            end,
            provider,
            |(drive, entry, channel), job, index| {
                Box::pin(transfer_io::read_chunk(drive, job, entry, index, channel))
            },
        ))
        .unwrap()
}

async fn handle_put(
    mut request: Request<Incoming>,
    drive: Shared,
    vfs: VfsView,
    rel_path: &str,
) -> Response<Body> {
    if rel_path.is_empty() {
        return empty(StatusCode::METHOD_NOT_ALLOWED);
    }
    let Ok((folder, name)) = storage::split_rel_path(rel_path) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let tree = vfs.read().unwrap().clone();
    if tree.has_folder(rel_path) {
        return empty(StatusCode::METHOD_NOT_ALLOWED);
    }
    if !folder.is_empty() && !tree.has_folder(&folder) {
        return text_response(StatusCode::CONFLICT, "Parent folder does not exist");
    }
    let existed = tree.get_file(&folder, &name).is_some();
    drop(tree);

    let (root, key) = {
        let guard = drive.lock().await;
        (guard.root.clone(), guard.key.clone())
    };
    let mut stage = match WriteStage::create(&root, key, folder, name) {
        Ok(stage) => stage,
        Err(err) => return text_response(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")),
    };

    let body = request.body_mut();
    while let Some(frame_res) = body.frame().await {
        match frame_res {
            Ok(frame) => {
                if let Some(data) = frame.data_ref() {
                    if let Err(err) = stage.append(data) {
                        return text_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            format!("{err:#}"),
                        );
                    }
                }
            }
            Err(err) => {
                return text_response(StatusCode::BAD_REQUEST, format!("Upload stream failed: {err}"));
            }
        }
    }

    let (mut entry, stage_id) = match stage.finish() {
        Ok(res) => res,
        Err(err) => return text_response(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")),
    };

    let mut guard = drive.lock().await;
    if let Some(prev) = guard
        .vfs
        .read()
        .unwrap()
        .get_file(&entry.folder, &entry.name)
    {
        entry.revision = prev.entry.revision.saturating_add(1);
    }
    match guard.enqueue_write(entry, stage_id) {
        Ok(_) => empty(if existed {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::CREATED
        }),
        Err(err) => text_response(StatusCode::CONFLICT, format!("{err:#}")),
    }
}

async fn handle_copy(
    drive: Shared,
    vfs: VfsView,
    src_rel: &str,
    dst_rel: &str,
    overwrite: bool,
) -> Response<Body> {
    if src_rel.is_empty() || dst_rel.is_empty() {
        return empty(StatusCode::BAD_REQUEST);
    }
    let tree = vfs.read().unwrap().clone();
    if tree.has_folder(src_rel) {
        return empty(StatusCode::NOT_IMPLEMENTED);
    }
    let Ok((src_folder, src_name)) = storage::split_rel_path(src_rel) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let Ok((dst_folder, dst_name)) = storage::split_rel_path(dst_rel) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let Some(src_file) = tree.get_file(&src_folder, &src_name).cloned() else {
        return empty(StatusCode::NOT_FOUND);
    };
    if tree.has_folder(dst_rel) {
        return empty(StatusCode::CONFLICT);
    }
    let existed = tree.get_file(&dst_folder, &dst_name).is_some();
    if existed && !overwrite {
        return empty(StatusCode::PRECONDITION_FAILED);
    }
    drop(tree);

    let (root, key, channel) = {
        let guard = drive.lock().await;
        (
            guard.root.clone(),
            guard.key.clone(),
            guard.catalog.channel.clone(),
        )
    };
    let mut stage = match WriteStage::create(&root, key.clone(), dst_folder, dst_name) {
        Ok(s) => s,
        Err(err) => return text_response(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")),
    };
    for idx in 0..src_file.entry.parts.len() {
        let chunk_res = if let Some(ref stage_id) = src_file.stage_id {
            sync::read_staged_plaintext(&root, &key, stage_id, &src_file.entry, idx)
        } else {
            let cached = {
                let guard = drive.lock().await;
                guard.cache.read(&guard.key, &src_file.entry, idx)
            };
            if let Some(bytes) = cached {
                Ok(bytes)
            } else {
                let Some(ref ch) = channel else {
                    return text_response(
                        StatusCode::BAD_GATEWAY,
                        "Connect Telegram to copy uncached cloud file",
                    );
                };
                let remote = {
                    let guard = drive.lock().await;
                    match guard.connected_session() {
                        Ok(r) => Arc::clone(r),
                        Err(e) => return text_response(StatusCode::BAD_GATEWAY, format!("{e:#}")),
                    }
                };
                let part = &src_file.entry.parts[idx];
                let Some(msg_id) = part.message else {
                    return text_response(StatusCode::BAD_GATEWAY, "Source upload incomplete");
                };
                match remote.download(ch, msg_id, part.size as usize + 44).await {
                    Ok(ct) => src_file.entry.decrypt(&key, idx, &ct),
                    Err(e) => return text_response(StatusCode::BAD_GATEWAY, format!("{e:#}")),
                }
            }
        };
        match chunk_res {
            Ok(plain) => {
                if let Err(err) = stage.append(&plain) {
                    return text_response(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}"));
                }
            }
            Err(err) => return text_response(StatusCode::BAD_GATEWAY, format!("{err:#}")),
        }
    }
    let (entry, stage_id) = match stage.finish() {
        Ok(res) => res,
        Err(err) => return text_response(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")),
    };
    let mut guard = drive.lock().await;
    match guard.enqueue_write(entry, stage_id) {
        Ok(_) => empty(if existed {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::CREATED
        }),
        Err(err) => text_response(StatusCode::CONFLICT, format!("{err:#}")),
    }
}

fn transfer_failure(job: &Job) -> Response<Body> {
    let (status, text) = if job.cancelled() {
        (StatusCode::CONFLICT, "FerrumDrive transfer cancelled")
    } else {
        (StatusCode::BAD_GATEWAY, "FerrumDrive transfer failed")
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(full(text))
        .unwrap()
}

type Fetch<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<zeroize::Zeroizing<Vec<u8>>>> + Send + 'a>,
>;

fn explorer_body<T: Send + Sync + 'static>(
    job: Job,
    start: u64,
    end: u64,
    provider: T,
    fetch: impl for<'a> Fn(&'a T, &'a Job, usize) -> Fetch<'a> + Send + Sync + 'static,
) -> Body {
    let fetch = Arc::new(fetch);
    let stream = futures_util::stream::unfold(
        (provider, job, start),
        move |(provider, mut job, position)| {
            let fetch = fetch.clone();
            async move {
                if position >= end {
                    return None;
                }
                let result = async {
                    tokio::time::timeout(Duration::from_secs(12), job.gate(Phase::Transferring))
                        .await
                        .context("Explorer read stayed paused too long")??;
                    let index = (position / storage::CHUNK as u64) as usize;
                    let offset = (position % storage::CHUNK as u64) as usize;
                    let chunk = tokio::time::timeout(
                        Duration::from_secs(15),
                        job.run(fetch(&provider, &job, index)),
                    )
                    .await
                    .context("Explorer chunk timed out")??;
                    ensure!(offset < chunk.len(), "Invalid Explorer chunk offset");
                    let count = (chunk.len() - offset).min((end - position) as usize);
                    let next = position + count as u64;
                    tokio::time::timeout(Duration::from_secs(12), job.gate(Phase::Transferring))
                        .await
                        .context("Explorer read stayed paused too long")??;
                    job.progress(next - start);
                    if next == end {
                        job.commit(|| Ok(())).await?;
                    }
                    Ok::<_, anyhow::Error>((
                        Frame::data(Bytes::copy_from_slice(&chunk[offset..offset + count])),
                        next,
                    ))
                }
                .await;
                let (frame, next) = match result {
                    Ok((frame, next)) => (Ok(frame), next),
                    Err(error) => {
                        let kind = if job.cancelled() {
                            std::io::ErrorKind::ConnectionAborted
                        } else {
                            std::io::ErrorKind::Other
                        };
                        job.finish_error(&error);
                        (Err(std::io::Error::new(kind, error.to_string())), end)
                    }
                };
                Some((frame, (provider, job, next)))
            }
        },
    );
    StreamBody::new(stream).boxed_unsync()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        sync::Notify,
        time::{sleep, timeout},
    };

    #[tokio::test]
    async fn interrupted_explorer_download_ends_http_body_and_stops_fetching() -> Result<()> {
        let transfers = Transfers::default();
        let length = 3 * storage::CHUNK;
        let job = transfers.start(
            "read:dummy:copy".into(),
            "dummy.bin".into(),
            "download",
            "explorer",
            Some(length as u64),
        )?;
        let id = job.id();
        transfers.action(&id, "pause", false)?;
        let third = Arc::new(Notify::new());
        let provider = (third.clone(), Arc::new(Notify::new()));
        let waiting = provider.1.clone();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            let job = Mutex::new(Some(job));
            http1::Builder::new()
                .keep_alive(false)
                .serve_connection(
                    TokioIo::new(stream),
                    service_fn(|_: Request<Incoming>| async {
                        let job = job.lock().await.take().expect("one test download");
                        let body = explorer_body(
                            job,
                            0,
                            length as u64,
                            provider.clone(),
                            |state, _, index| {
                                Box::pin(async move {
                                    if index == 2 {
                                        state.0.notify_one();
                                        state.1.notified().await;
                                    }
                                    Ok(zeroize::Zeroizing::new(vec![0x5a; storage::CHUNK]))
                                })
                            },
                        );
                        Ok::<_, Infallible>(
                            Response::builder()
                                .header(header::CONTENT_LENGTH, length)
                                .body(body)
                                .unwrap(),
                        )
                    }),
                )
                .await?;
            Ok::<_, anyhow::Error>(())
        });
        let mut client = TcpStream::connect(address).await?;
        client
            .write_all(b"GET /dummy.bin HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await?;
        timeout(Duration::from_secs(2), async {
            while !matches!(transfers.list()[0].phase, Phase::Paused) {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        assert!(transfers.action(&id, "cancel", false).is_err());
        transfers.action(&id, "resume", false)?;
        let reader = tokio::spawn(async move {
            let mut response = Vec::new();
            let result = client.read_to_end(&mut response).await;
            (result, response)
        });
        timeout(Duration::from_secs(5), third.notified()).await?;
        transfers.action(&id, "cancel", true)?;
        let (_, response) = timeout(Duration::from_secs(5), reader).await??;
        let header_end = response
            .windows(4)
            .position(|part| part == b"\r\n\r\n")
            .context("No test HTTP headers")?;
        assert!(response.starts_with(b"HTTP/1.1 200"));
        let body = &response[header_end + 4..];
        assert!(!body.is_empty() && body.len() < length && body.iter().all(|byte| *byte == 0x5a));
        assert!(matches!(transfers.list()[0].phase, Phase::Cancelled));
        assert!(transfers.cancelled_recently("read:dummy:"));
        assert!(timeout(Duration::from_secs(5), server).await?.is_ok());
        drop(waiting);
        Ok(())
    }
}

#[cfg(test)]
mod rw_tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::timeout,
    };

    async fn http_req(
        address: std::net::SocketAddr,
        method: &str,
        path: &str,
        headers: &str,
        body: &[u8],
    ) -> Result<Vec<u8>> {
        let mut stream = TcpStream::connect(address).await?;
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n",
            body.len()
        );
        stream.write_all(req.as_bytes()).await?;
        stream.write_all(body).await?;
        let mut resp = Vec::new();
        timeout(Duration::from_secs(3), stream.read_to_end(&mut resp)).await??;
        Ok(resp)
    }

    #[tokio::test]
    async fn full_rw_webdav_folders_rename_delete_and_restart_recovery() -> Result<()> {
        let root = std::env::current_dir()?.join("target-lld").join(format!(
            "dav-rw-{}",
            storage::hex(&storage::random::<16>()?)
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());

        let drive = Arc::new(Mutex::new(Drive::new(root.clone())?));
        let vfs = drive.lock().await.vfs.clone();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let fixture = drive.clone();
        let vfs_clone = vfs.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    break;
                };
                let fixture = fixture.clone();
                let vfs = vfs_clone.clone();
                tokio::spawn(async move {
                    let _ = http1::Builder::new()
                        .keep_alive(false)
                        .serve_connection(
                            TokioIo::new(tcp),
                            service_fn(move |request| {
                                let fixture = fixture.clone();
                                let vfs = vfs.clone();
                                async move {
                                    Ok::<_, Infallible>(
                                        response(
                                            request,
                                            fixture,
                                            vfs,
                                            "tok",
                                            Transfers::default(),
                                        )
                                        .await,
                                    )
                                }
                            }),
                        )
                        .await;
                });
            }
        });

        // 1. Create folder via MKCOL
        let mk = http_req(address, "MKCOL", "/tok/Projects", "", b"").await?;
        assert!(mk.starts_with(b"HTTP/1.1 201"));

        // 2. Write file via PUT (writes to encrypted write-cache even when Telegram is offline)
        let payload = b"FerrumDrive R/W SSD test payload 0123456789".repeat(4096);
        let put = http_req(address, "PUT", "/tok/Projects/note.txt", "", &payload).await?;
        assert!(put.starts_with(b"HTTP/1.1 201"));

        // 3. PROPFIND depth 1 sees folder and file immediately
        let list = http_req(address, "PROPFIND", "/tok/Projects/", "Depth: 1\r\n", b"").await?;
        let list_str = String::from_utf8_lossy(&list);
        assert!(list_str.contains("note.txt") && list_str.contains(&format!("<D:getcontentlength>{}</D:getcontentlength>", payload.len())));

        // 4. GET reads exact plaintext back from encrypted write-cache
        let got = http_req(address, "GET", "/tok/Projects/note.txt", "", b"").await?;
        let hdr_end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert!(got.starts_with(b"HTTP/1.1 200"));
        assert_eq!(&got[hdr_end..], payload.as_slice());

        // 5. MOVE renames file while queued
        let mv = http_req(
            address,
            "MOVE",
            "/tok/Projects/note.txt",
            "Destination: http://localhost/tok/Projects/final.txt\r\nOverwrite: T\r\n",
            b"",
        )
        .await?;
        assert!(mv.starts_with(b"HTTP/1.1 201"));

        // 6. COPY duplicates file inside drive
        let cp = http_req(
            address,
            "COPY",
            "/tok/Projects/final.txt",
            "Destination: http://localhost/tok/Projects/copy.txt\r\nOverwrite: T\r\n",
            b"",
        )
        .await?;
        assert!(cp.starts_with(b"HTTP/1.1 201"));

        server.abort();
        let _ = server.await;
        for _ in 0..50 {
            if Arc::strong_count(&drive) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        drop(vfs);
        drop(drive);

        // 7. Simulate app restart: Drive::new recovers pending SyncQueue + VfsTree intact!
        let restarted = Arc::new(Mutex::new(Drive::new(root.clone())?));
        {
            let mut guard = restarted.lock().await;
            assert_eq!(guard.sync_queue.len(), 2);
            let tree = guard.vfs.read().unwrap().clone();
            assert!(tree.has_folder("Projects"));
            assert!(tree.get_file("Projects", "final.txt").is_some());
            assert!(tree.get_file("Projects", "copy.txt").is_some());

            // 8. Recursive folder DELETE removes folder, files, and staging files
            assert!(guard.delete_path("Projects")?);
            assert!(guard.sync_queue.is_empty());
            assert!(!guard.vfs.read().unwrap().has_folder("Projects"));
        }
        Ok(())
    }

    #[tokio::test]
    async fn mount_stability_shutdown_closes_pending_connection() -> Result<()> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let transfers = Transfers::default();
        let job = transfers.start(
            "read:fixture:0".into(),
            "fixture".into(),
            "download",
            "explorer",
            Some(8),
        )?;
        let (signal, mut closed) = tokio::sync::watch::channel(false);
        let entered = Arc::new(tokio::sync::Notify::new());
        let observer = entered.clone();
        let task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await?;
            let connection = http1::Builder::new().serve_connection(
                TokioIo::new(tcp),
                service_fn(|_| async {
                    entered.notify_one();
                    std::future::pending::<std::result::Result<Response<Body>, Infallible>>().await
                }),
            );
            run_connection(&mut closed, connection).await;
            drop(job);
            Ok::<_, anyhow::Error>(())
        });
        let mut client = TcpStream::connect(address).await?;
        client
            .write_all(b"GET /fixture HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await?;
        timeout(Duration::from_secs(2), observer.notified()).await?;
        transfers.stop_explorer();
        signal.send_replace(true);
        let mut byte = [0];
        assert!(matches!(
            timeout(Duration::from_secs(2), client.read(&mut byte)).await?,
            Ok(0) | Err(_)
        ));
        timeout(Duration::from_secs(2), task).await???;
        assert_eq!(transfers.list()[0].phase, Phase::Cancelled);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rclone_rw_operations_over_loopback() -> Result<()> {
        let Some(exe) = std::env::var_os("FERRUM_TEST_RCLONE") else {
            return Ok(());
        };
        let root = std::env::current_dir()?.join("target-lld").join(format!(
            "rclone-rw-{}",
            storage::hex(&storage::random::<16>()?)
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let vault_root = root.join("vault");
        let work_dir = root.join("work");
        std::fs::create_dir_all(&work_dir)?;

        let drive = Arc::new(Mutex::new(Drive::new(vault_root)?));
        let vfs = drive.lock().await.vfs.clone();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let fixture = drive.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    break;
                };
                let fixture = fixture.clone();
                let vfs = vfs.clone();
                tokio::spawn(async move {
                    let _ = http1::Builder::new()
                        .keep_alive(false)
                        .serve_connection(
                            TokioIo::new(tcp),
                            service_fn(move |request| {
                                let fixture = fixture.clone();
                                let vfs = vfs.clone();
                                async move {
                                    Ok::<_, Infallible>(
                                        response(
                                            request,
                                            fixture,
                                            vfs,
                                            "tok",
                                            Transfers::default(),
                                        )
                                        .await,
                                    )
                                }
                            }),
                        )
                        .await;
                });
            }
        });

        let run_rclone = |args: &[&str]| -> Result<String> {
            let out = Command::new(&exe)
                .env_clear()
                .env(
                    "SystemRoot",
                    std::env::var_os("SystemRoot").context("SystemRoot missing")?,
                )
                .env("RCLONE_CONFIG_TEST_TYPE", "webdav")
                .env("RCLONE_CONFIG_TEST_URL", format!("http://{address}/tok/"))
                .args(args)
                .creation_flags(CREATE_NO_WINDOW)
                .output()?;
            ensure!(
                out.status.success(),
                "rclone {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        };

        let sample = work_dir.join("sample.txt");
        let sample_bytes = b"FerrumDrive rclone WebDAV R/W roundtrip payload\n".repeat(1024);
        std::fs::write(&sample, &sample_bytes)?;

        run_rclone(&["mkdir", "test:Docs", "--config", "NUL"])?;
        run_rclone(&[
            "copyto",
            &sample.to_string_lossy(),
            "test:Docs/sample.txt",
            "--config",
            "NUL",
        ])?;
        let listed = run_rclone(&["lsf", "test:Docs", "--config", "NUL"])?;
        assert!(listed.contains("sample.txt"));

        let fetched = work_dir.join("fetched.txt");
        run_rclone(&[
            "copyto",
            "test:Docs/sample.txt",
            &fetched.to_string_lossy(),
            "--config",
            "NUL",
        ])?;
        assert_eq!(std::fs::read(&fetched)?, sample_bytes);

        run_rclone(&[
            "moveto",
            "test:Docs/sample.txt",
            "test:Docs/renamed.txt",
            "--config",
            "NUL",
        ])?;
        let listed2 = run_rclone(&["lsf", "test:Docs", "--config", "NUL"])?;
        assert!(listed2.contains("renamed.txt") && !listed2.contains("sample.txt"));

        run_rclone(&["deletefile", "test:Docs/renamed.txt", "--config", "NUL"])?;
        run_rclone(&["rmdir", "test:Docs", "--config", "NUL"])?;
        let root_list = run_rclone(&["lsf", "test:", "--config", "NUL"])?;
        assert!(root_list.trim().is_empty());

        server.abort();
        let _ = server.await;
        Ok(())
    }
}
