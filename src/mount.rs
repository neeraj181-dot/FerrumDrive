use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use ferrumdrive::{
    drive::{DirectoryView, Drive},
    storage::{self, Entry},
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
use sha2::{Digest, Sha256};
use std::{
    convert::Infallible,
    io::Read,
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
        ensure!(
            helper
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("rclone.exe")),
            "Select the reviewed rclone.exe"
        );
        ensure!(
            digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
            "Enter the verified SHA-256 of rclone.exe"
        );
        let helper = helper.canonicalize()?;
        // Deny writes and replacement while hashing and launching the same file.
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&helper)?;
        let mut file = file.take(128 * 1024 * 1024 + 1);
        let mut hash = Sha256::new();
        let total = std::io::copy(&mut file, &mut hash)?;
        ensure!(total <= 128 * 1024 * 1024, "Bridge executable is too large");
        ensure!(
            storage::hex(&hash.finalize()).eq_ignore_ascii_case(digest),
            "rclone.exe does not match its reviewed SHA-256"
        );
        let (root, directory, remote, channel) = {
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
                drive.directory.clone(),
                drive.connected_session()?.clone(),
                channel,
            )
        };
        tokio::time::timeout(Duration::from_secs(12), remote.verify_channel(&channel))
            .await
            .context("Telegram channel verification timed out")??;
        drop(remote);
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let token = Arc::new(storage::hex(&storage::random::<32>()?));
        let server_token = token.clone();
        let (clients, closing) = tokio::sync::watch::channel(false);
        let server_transfers = transfers.clone();
        let server = tokio::spawn(async move {
            let transfers = server_transfers;
            let permits = Arc::new(Semaphore::new(32));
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
                let directory = directory.clone();
                let transfers = transfers.clone();
                let mut closing = closing.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let connection = http1::Builder::new()
                        .keep_alive(false)
                        .timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(4))
                        .max_buf_size(16384)
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |request| {
                                let drive = drive.clone();
                                let token = token.clone();
                                let directory = directory.clone();
                                let transfers = transfers.clone();
                                async move {
                                    Ok::<_, Infallible>(
                                        response(request, drive, directory, &token, transfers)
                                            .await,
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
                "--read-only",
                "--contimeout",
                "3s",
                "--timeout",
                "15s",
                "--low-level-retries",
                "1",
                "--retries",
                "1",
                "--buffer-size",
                "0",
                "--vfs-read-chunk-size",
                "0",
                "--no-modtime",
                "--vfs-cache-mode",
                "off",
                "--dir-cache-time",
                "5s",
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
        for _ in 0..40 {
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
fn href(token: &str, entry: Option<&Entry>) -> String {
    match entry {
        Some(entry) => format!(
            "/{token}/{}",
            utf8_percent_encode(&entry.name, NON_ALPHANUMERIC)
        ),
        None => format!("/{token}/"),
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
fn property(token: &str, entry: Option<&Entry>) -> String {
    let path = href(token, entry);
    let (name, resource, meta) = if let Some(entry) = entry {
        (
            xml(&entry.name),
            "",
            format!(
                "<D:getcontentlength>{}</D:getcontentlength><D:getcontenttype>application/octet-stream</D:getcontenttype><D:getetag>&quot;{}&quot;</D:getetag>",
                entry.size,
                storage::hex(&entry.sha256)
            ),
        )
    } else {
        ("FerrumDrive".into(), "<D:collection/>", String::new())
    };
    format!(
        "<D:response><D:href>{path}</D:href><D:propstat><D:prop><D:displayname>{name}</D:displayname><D:resourcetype>{resource}</D:resourcetype>{meta}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    )
}

fn byte_range(value: Option<&str>, size: u64) -> std::result::Result<(u64, u64, StatusCode), ()> {
    let Some(value) = value else {
        return Ok((0, size, StatusCode::OK));
    };
    let value = value.strip_prefix("bytes=").ok_or(())?;
    let (start, end) = value.split_once('-').ok_or(())?;
    if size == 0 {
        return Err(());
    }
    if start.is_empty() {
        let suffix = end.parse::<u64>().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        return Ok((
            size.saturating_sub(suffix),
            size,
            StatusCode::PARTIAL_CONTENT,
        ));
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

fn metadata(
    method: &Method,
    headers: &hyper::HeaderMap,
    token: &str,
    name: &str,
    entries: &[Arc<Entry>],
) -> std::result::Result<Arc<Entry>, Response<Body>> {
    if *method == Method::OPTIONS {
        return Err(Response::builder()
            .header("DAV", "1")
            .header(header::ALLOW, "OPTIONS, PROPFIND, GET, HEAD")
            .body(full(Bytes::new()))
            .unwrap());
    }
    let listing = method.as_str() == "PROPFIND";
    if !listing && *method != Method::GET && *method != Method::HEAD {
        return Err(Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .header(header::ALLOW, "OPTIONS, PROPFIND, GET, HEAD")
            .body(full("This mount is read-only. Upload in FerrumDrive."))
            .unwrap());
    }
    let chosen = if name.is_empty() {
        None
    } else {
        let normalized = name.to_uppercase();
        entries
            .iter()
            .find(|entry| entry.name.to_uppercase() == normalized)
    };
    if !name.is_empty() && chosen.is_none() {
        return Err(empty(StatusCode::NOT_FOUND));
    }
    if listing {
        let depth = headers
            .get("depth")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("0");
        if depth != "0" && depth != "1" {
            return Err(empty(StatusCode::FORBIDDEN));
        }
        let mut body =
            String::from(r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#);
        body.push_str(&property(token, chosen.map(Arc::as_ref)));
        if chosen.is_none() && depth == "1" {
            for file in entries {
                body.push_str(&property(token, Some(file)));
            }
        }
        body.push_str("</D:multistatus>");
        return Err(Response::builder()
            .status(207)
            .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(full(body))
            .unwrap());
    }
    chosen
        .cloned()
        .ok_or_else(|| empty(StatusCode::METHOD_NOT_ALLOWED))
}
async fn response(
    request: Request<Incoming>,
    drive: Shared,
    directory: DirectoryView,
    token: &str,
    transfers: Transfers,
) -> Response<Body> {
    let mut parts = request.uri().path().splitn(3, '/');
    if parts.next() != Some("") || parts.next() != Some(token) {
        return empty(StatusCode::NOT_FOUND);
    }
    let raw = parts.next().unwrap_or_default();
    let Ok(name) = percent_decode_str(raw).decode_utf8() else {
        return empty(StatusCode::NOT_FOUND);
    };
    if name.contains(['/', '\\']) {
        return empty(StatusCode::NOT_FOUND);
    }
    let snapshot = directory.read().unwrap().clone();
    let entry = match metadata(request.method(), request.headers(), token, &name, &snapshot) {
        Ok(entry) => entry,
        Err(response) => return response,
    };
    drop(snapshot);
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
    let mut reply = Response::builder()
        .status(status)
        .header(header::CONTENT_LENGTH, end - start)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CACHE_CONTROL, "no-store");
    if status == StatusCode::PARTIAL_CONTENT {
        reply = reply.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{}", end - 1, entry.size),
        );
    }
    if request.method() == Method::HEAD {
        return reply.body(full(Bytes::new())).unwrap();
    }
    let read_key = format!("read:{}:", entry.id);
    if transfers.cancelled_recently(&read_key) {
        return empty(StatusCode::FORBIDDEN);
    }
    let mut job = match storage::random::<16>().and_then(|id| {
        transfers.start(
            format!("{read_key}{}", storage::hex(&id)),
            entry.name.clone(),
            "download",
            "explorer",
            Some(end - start),
        )
    }) {
        Ok(job) => job,
        Err(_) => return empty(StatusCode::SERVICE_UNAVAILABLE),
    };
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
    if start == end {
        if let Err(error) = job.commit(|| Ok(())).await {
            let response = transfer_failure(&job);
            job.finish_error(&error);
            return response;
        }
        return reply.body(full(Bytes::new())).unwrap();
    }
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
                        Duration::from_secs(10),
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
mod stability_tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::timeout,
    };

    async fn request(
        address: std::net::SocketAddr,
        method: &str,
        path: &str,
        extra: &str,
    ) -> Result<String> {
        let mut stream = TcpStream::connect(address).await?;
        stream.write_all(format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{extra}\r\n").as_bytes()).await?;
        let mut response = String::new();
        timeout(Duration::from_secs(2), stream.read_to_string(&mut response)).await??;
        Ok(response)
    }

    #[tokio::test]
    async fn mount_stability_metadata_ignores_busy_vault_and_rejects_put() -> Result<()> {
        let root = std::env::current_dir()?.join("target-lld").join(format!(
            "dav-test-{}",
            storage::hex(&storage::random::<16>()?)
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let drive = Arc::new(Mutex::new(Drive::new(root)?));
        let lock = drive.lock().await;
        let snapshot = lock.directory.clone();
        *snapshot.write().unwrap() = Arc::new(vec![Arc::new(Entry {
            name: "A & B.txt".into(),
            size: 7,
            sha256: [42; 32],
            id: "dummy".into(),
            parts: Vec::new(),
        })]);
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let fixture = drive.clone();
        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (tcp, _) = listener.accept().await?;
                http1::Builder::new()
                    .keep_alive(false)
                    .serve_connection(
                        TokioIo::new(tcp),
                        service_fn(|request| async {
                            Ok::<_, Infallible>(
                                response(
                                    request,
                                    fixture.clone(),
                                    snapshot.clone(),
                                    "dummy",
                                    Transfers::default(),
                                )
                                .await,
                            )
                        }),
                    )
                    .await?;
            }
            Ok::<_, anyhow::Error>(())
        });
        let root_only = request(address, "PROPFIND", "/dummy/", "Depth: 0\r\n").await?;
        assert!(
            root_only.starts_with("HTTP/1.1 207")
                && root_only.contains("collection")
                && !root_only.contains("A &amp; B")
        );
        let listing = request(address, "PROPFIND", "/dummy/", "Depth: 1\r\n").await?;
        assert!(
            listing.starts_with("HTTP/1.1 207")
                && listing.contains("/dummy/A%20%26%20B%2Etxt")
                && listing.contains("A &amp; B.txt")
        );
        let head = request(address, "HEAD", "/dummy/a%20%26%20b.txt", "").await?;
        assert!(head.starts_with("HTTP/1.1 200") && head.contains("content-length: 7"));
        let put = request(address, "PUT", "/dummy/new.txt", "Content-Length: 0\r\n").await?;
        assert!(put.starts_with("HTTP/1.1 405"));
        server.await??;
        assert!(lock.catalog.files.is_empty());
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
}

#[cfg(test)]
#[tokio::test]
async fn mount_stability_rclone_reads_depth_one_listing() -> Result<()> {
    use tokio::time::timeout;
    let exe = std::env::var_os("FERRUM_TEST_RCLONE")
        .context("Set the path to the approved rclone release")?;
    let digest = Sha256::digest(std::fs::read(&exe)?);
    ensure!(
        storage::hex(&digest) == "a85e45ea173c71fba29698c784a2af6173a3baafc522e67b409c3de6c4ad80c7",
        "rclone hash mismatch"
    );
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let listing = Arc::new(vec![Arc::new(Entry {
        name: "A & B.txt".into(),
        size: 7,
        sha256: [42; 32],
        id: "dummy".into(),
        parts: Vec::new(),
    })]);
    let server = tokio::spawn(async move {
        loop {
            let (tcp, _) = listener.accept().await?;
            let listing = listing.clone();
            tokio::spawn(async move {
                let connection = http1::Builder::new().keep_alive(false).serve_connection(
                    TokioIo::new(tcp),
                    service_fn(|request: Request<Incoming>| {
                        let listing = listing.clone();
                        async move {
                            let result = if request.uri().path().trim_end_matches('/') == "/fixture"
                            {
                                metadata(
                                    request.method(),
                                    request.headers(),
                                    "fixture",
                                    "",
                                    &listing,
                                )
                                .err()
                                .unwrap_or_else(|| empty(StatusCode::NOT_FOUND))
                            } else {
                                empty(StatusCode::NOT_FOUND)
                            };
                            Ok::<_, Infallible>(result)
                        }
                    }),
                );
                let _ = timeout(Duration::from_secs(5), connection).await;
            });
        }
        #[allow(unreachable_code)]
        Ok::<_, std::io::Error>(())
    });
    let mut command = Command::new(exe);
    let mut helper = command
        .env_clear()
        .env(
            "SystemRoot",
            std::env::var_os("SystemRoot").context("Windows SystemRoot missing")?,
        )
        .env("RCLONE_CONFIG_TEST_TYPE", "webdav")
        .env(
            "RCLONE_CONFIG_TEST_URL",
            format!("http://{address}/fixture/"),
        )
        .args([
            "lsf",
            "test:",
            "--config",
            "NUL",
            "--files-only",
            "--contimeout",
            "2s",
            "--timeout",
            "3s",
            "--retries",
            "1",
            "--low-level-retries",
            "1",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    // Output is one filename. Poll the owned process with a deadline before reading its pipe.
    let status = timeout(Duration::from_secs(7), async {
        loop {
            if let Some(status) = helper.try_wait()? {
                return Ok::<_, std::io::Error>(status);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    server.abort();
    if status.is_err() {
        let _ = helper.kill();
    }
    ensure!(
        status??.success(),
        "rclone failed to list the loopback fixture"
    );
    let mut stdout = String::new();
    helper
        .stdout
        .take()
        .context("rclone output was unavailable")?
        .read_to_string(&mut stdout)?;
    assert_eq!(stdout.trim(), "A & B.txt");
    Ok(())
}

