//! Uploads, downloads, and showing pictures and videos inside the app.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use futures_util::StreamExt;
use juicebox_net::{Upload, read_error};
use juicebox_proto::{ApiError, Attachment, ErrorCode};
use serde::Serialize;
use tauri::{
    AppHandle, Manager, UriSchemeContext, UriSchemeResponder,
    http::{Request, Response, StatusCode, header},
    ipc::{Channel, InvokeBody},
};
use tauri_plugin_dialog::DialogExt;
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::{State, lock};

type Answer<T> = Result<T, ApiError>;

fn failed(msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::Internal, msg)
}

/// Pictures larger than this are fetched every time instead of being cached.
const CACHEABLE: u64 = 25 << 20;
const CACHE_LIMIT: u64 = 300 << 20;
/// Videos are handed to the player in pieces of this size.
const CHUNK: u64 = 2 << 20;

// ---- files chosen by the user --------------------------------------------------------------

/// Files the user picked or dropped onto the window. The page only ever sees opaque tokens, so it
/// can never make the app read a file that wasn't chosen by hand.
#[derive(Default)]
pub struct Picked(Mutex<HashMap<String, PathBuf>>);

#[derive(Clone, Serialize)]
pub struct PickedFile {
    token: String,
    name: String,
    mime: String,
    size: u64,
}

impl Picked {
    pub fn add(&self, paths: &[PathBuf]) -> Vec<PickedFile> {
        let mut known = lock(&self.0);
        paths
            .iter()
            .filter_map(|path| {
                let metadata = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
                let token = format!("{:032x}", rand::random::<u128>());
                known.insert(token.clone(), path.clone());
                Some(PickedFile {
                    token,
                    name: path.file_name()?.to_string_lossy().into_owned(),
                    mime: mime_of(path),
                    size: metadata.len(),
                })
            })
            .collect()
    }

    fn get(&self, token: &str) -> Option<PathBuf> {
        lock(&self.0).get(token).cloned()
    }
}

fn mime_of(path: &Path) -> String {
    mime_guess::from_path(path).first_or_octet_stream().essence_str().to_owned()
}

#[tauri::command]
pub async fn pick_files(app: AppHandle, images_only: bool) -> Vec<PickedFile> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file();
    if images_only {
        dialog = dialog.add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "gif", "avif", "bmp"]);
    }
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_files(move |files| drop(tx.send(files)));
    let files = rx.await.ok().flatten().unwrap_or_default();
    let paths: Vec<PathBuf> = files.into_iter().filter_map(|f| f.into_path().ok()).collect();
    app.state::<State>().picked.add(&paths)
}

#[tauri::command]
pub fn forget_files(state: tauri::State<State>, tokens: Vec<String>) {
    let mut known = lock(&state.picked.0);
    for token in tokens {
        known.remove(&token);
    }
}

// ---- uploads -------------------------------------------------------------------------------

#[tauri::command]
pub async fn upload_picked(app: AppHandle, token: String, on_progress: Channel<u64>) -> Answer<Attachment> {
    let state = app.state::<State>();
    let account = state.account()?;
    let path = state.picked.get(&token).ok_or_else(|| failed("Pick that file again."))?;
    let unreadable = |_| failed("That file can't be read. Is it open in another program?");
    let file = tokio::fs::File::open(&path).await.map_err(unreadable)?;
    let size = file.metadata().await.map_err(unreadable)?.len();
    let dimensions = imagesize::size(&path).ok().map(|s| (s.width as u32, s.height as u32));

    let mut sent = 0u64;
    let mut reported = 0u64;
    let stream = ReaderStream::with_capacity(file, 64 * 1024).inspect(move |chunk| {
        sent += chunk.as_ref().map_or(0, |bytes| bytes.len() as u64);
        // Around a hundred updates per file is smooth enough.
        if sent - reported >= (size / 100).max(64 * 1024) || sent == size {
            reported = sent;
            let _ = on_progress.send(sent);
        }
    });
    let upload = Upload {
        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        mime: mime_of(&path),
        size,
        dimensions,
        body: reqwest::Body::wrap_stream(stream),
    };
    account.api.upload(&account.token, upload).await
}

/// Uploads data that only exists inside the page, such as a pasted screenshot or cropped avatar.
#[tauri::command]
pub async fn upload_bytes(
    state: tauri::State<'_, State>,
    request: tauri::ipc::Request<'_>,
) -> Answer<Attachment> {
    let account = state.account()?;
    let InvokeBody::Raw(bytes) = request.body() else { return Err(failed("Nothing to upload.")) };
    let text =
        |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let upload = Upload {
        name: text("x-name"),
        mime: text("x-mime"),
        size: bytes.len() as u64,
        dimensions: imagesize::blob_size(bytes).ok().map(|s| (s.width as u32, s.height as u32)),
        body: bytes.clone(),
    };
    account.api.upload(&account.token, upload).await
}

// ---- downloads -----------------------------------------------------------------------------

/// Asks where to save an attachment, then downloads it there. Returns false if cancelled.
#[tauri::command]
pub async fn save_file(app: AppHandle, id: String, name: String, on_progress: Channel<u64>) -> Answer<bool> {
    let account = app.state::<State>().account()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().set_file_name(safe_name(&name)).save_file(move |path| drop(tx.send(path)));
    let Some(path) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else { return Ok(false) };

    let response = account.api.download(&account.token, &id, None).await?;
    if !response.status().is_success() {
        return Err(read_error(response).await);
    }
    // Written under a temporary name, so an interrupted download never looks like a finished one.
    let mut partial = path.clone().into_os_string();
    partial.push(".part");
    let partial = PathBuf::from(partial);
    let result = write_download(response, &partial, &on_progress).await;
    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(error);
    }
    tokio::fs::rename(&partial, &path).await.map_err(|_| failed("Couldn't save the file there."))?;
    mark_as_downloaded(&path);
    Ok(true)
}

async fn write_download(response: reqwest::Response, path: &Path, on_progress: &Channel<u64>) -> Answer<()> {
    let unwritable = |_| failed("Couldn't write the file. Check free space and permissions.");
    let mut file = tokio::fs::File::create(path).await.map_err(unwritable)?;
    let mut stream = response.bytes_stream();
    let (mut written, mut reported) = (0u64, 0u64);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| failed("The download was interrupted. Try again."))?;
        file.write_all(&chunk).await.map_err(unwritable)?;
        written += chunk.len() as u64;
        if written - reported > 256 * 1024 {
            reported = written;
            let _ = on_progress.send(written);
        }
    }
    file.flush().await.map_err(unwritable)
}

/// Strips characters Windows doesn't allow, and anything resembling a path.
fn safe_name(name: &str) -> String {
    let cleaned: String =
        name.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let cleaned = cleaned.trim_matches(['.', ' ']);
    if cleaned.is_empty() { "file".into() } else { cleaned.to_owned() }
}

/// Marks the file as coming from the internet, exactly like a browser does, so that Windows warns
/// before running a program someone sent.
fn mark_as_downloaded(path: &Path) {
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

// ---- pictures and videos inside the page ---------------------------------------------------

/// Attachments never change, so a cached copy is valid forever. Each file starts with its media
/// type on the first line.
pub struct Cache(PathBuf);

impl Cache {
    pub fn open(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let cache = Self(dir);
        cache.trim();
        cache
    }

    /// Deletes the oldest files until the cache fits its limit.
    fn trim(&self) {
        let Ok(entries) = std::fs::read_dir(&self.0) else { return };
        let mut files: Vec<_> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let metadata = entry.metadata().ok()?;
                Some((metadata.modified().ok()?, metadata.len(), entry.path()))
            })
            .collect();
        files.sort_by_key(|(modified, ..)| std::cmp::Reverse(*modified));
        let mut total = 0;
        for (_, size, path) in files {
            total += size;
            if total > CACHE_LIMIT {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::create_dir_all(&self.0);
    }

    fn read(&self, id: &str) -> Option<(String, Vec<u8>)> {
        let mut bytes = std::fs::read(self.0.join(id)).ok()?;
        let end = bytes.iter().position(|b| *b == b'\n')?;
        let mime = String::from_utf8(bytes.drain(..=end).collect()).ok()?;
        Some((mime.trim_end().to_owned(), bytes))
    }

    fn write(&self, id: &str, mime: &str, bytes: &[u8]) {
        let partial = self.0.join(format!("{id}.{:08x}", rand::random::<u32>()));
        let content = [mime.as_bytes(), b"\n", bytes].concat();
        if std::fs::write(&partial, content).is_err() || std::fs::rename(&partial, self.0.join(id)).is_err() {
            let _ = std::fs::remove_file(&partial);
        }
    }
}

type MediaResponse = Response<Vec<u8>>;

fn status(code: StatusCode) -> MediaResponse {
    Response::builder().status(code).body(vec![]).expect("valid response")
}

/// Only real media is shown. Anything else, HTML above all, can be saved but never displayed.
fn is_media(mime: &str) -> bool {
    ["image/", "video/", "audio/"].iter().any(|kind| mime.starts_with(kind))
}

/// Answers `http://media.localhost/<id>` for attachments and `/local/<token>` for picked files.
pub fn serve(
    context: UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        let mut response = answer(&app, &request).await;
        let headers = response.headers_mut();
        // Lets the avatar editor read pixels back from a picture it shows.
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, header::HeaderValue::from_static("*"));
        headers.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
        responder.respond(response);
    });
}

async fn answer(app: &AppHandle, request: &Request<Vec<u8>>) -> MediaResponse {
    let state = app.state::<State>();
    let path = request.uri().path().trim_start_matches('/');
    let whole = |mime: &str, bytes: Vec<u8>| {
        Response::builder()
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, "max-age=31536000, immutable")
            .body(bytes)
            .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR))
    };

    if let Some(token) = path.strip_prefix("local/") {
        let Some(path) = state.picked.get(token) else { return status(StatusCode::NOT_FOUND) };
        let mime = mime_of(&path);
        return match tokio::fs::read(&path).await {
            Ok(bytes) if is_media(&mime) => whole(&mime, bytes),
            _ => status(StatusCode::NOT_FOUND),
        };
    }

    let id = path;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return status(StatusCode::NOT_FOUND);
    }
    let range = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok());
    if range.is_none()
        && let Some((mime, bytes)) = state.cache.read(id)
    {
        return whole(&mime, bytes);
    }

    let Ok(account) = state.account() else { return status(StatusCode::UNAUTHORIZED) };
    let range = range.map(limit_range);
    // A picture that fails to load looks broken for good, so ride out a brief hiccup.
    let mut attempt = 0;
    let remote = loop {
        match account.api.download(&account.token, id, range.as_deref()).await {
            Ok(response) => break response,
            Err(_) if attempt < 3 => {
                attempt += 1;
                tokio::time::sleep(Duration::from_secs(attempt)).await;
            }
            Err(_) => return status(StatusCode::BAD_GATEWAY),
        }
    };
    if !remote.status().is_success() {
        return status(StatusCode::from_u16(remote.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY));
    }
    let header_text =
        |name: &str| remote.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let mime = header_text("content-type").unwrap_or_default();
    if !is_media(&mime) {
        return status(StatusCode::FORBIDDEN);
    }
    let content_range = header_text("content-range");
    let Ok(bytes) = remote.bytes().await else { return status(StatusCode::BAD_GATEWAY) };
    match content_range {
        Some(content_range) => Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_RANGE, content_range)
            .body(bytes.to_vec())
            .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR)),
        None => {
            if bytes.len() as u64 <= CACHEABLE {
                state.cache.write(id, &mime, &bytes);
            }
            whole(&mime, bytes.to_vec())
        }
    }
}

/// Players ask for "everything from here on". Answering with one piece at a time keeps memory use
/// flat, and they simply ask for the next one.
fn limit_range(range: &str) -> String {
    let parsed = range.strip_prefix("bytes=").and_then(|r| r.split_once('-'));
    let Some((Ok(start), end)) = parsed.map(|(start, end)| (start.parse::<u64>(), end)) else {
        return range.to_owned();
    };
    let last = start.saturating_add(CHUNK - 1);
    let end = end.parse::<u64>().map_or(last, |end| end.min(last));
    format!("bytes={start}-{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_limited() {
        assert_eq!(limit_range("bytes=0-"), format!("bytes=0-{}", CHUNK - 1));
        assert_eq!(limit_range("bytes=100-199"), "bytes=100-199");
        assert_eq!(limit_range("bytes=-500"), "bytes=-500");
    }

    #[test]
    fn saved_names_are_harmless() {
        assert_eq!(safe_name("..\\..\\evil:stream.exe"), "_.._evil_stream.exe");
        assert_eq!(safe_name("photo.png"), "photo.png");
        assert_eq!(safe_name("..."), "file");
    }

    #[test]
    fn only_media_is_displayed() {
        assert!(is_media("image/png") && is_media("video/mp4"));
        assert!(!is_media("text/html") && !is_media("application/pdf"));
    }
}
