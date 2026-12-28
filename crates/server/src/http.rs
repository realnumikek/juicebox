//! Signing in, and moving files up and down.

use std::{
    io::SeekFrom,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::StreamExt;
use juicebox_proto::{
    discord::{DiscordBody, verifier},
    *,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

use crate::{App, auth, db, ws};

pub fn router(app: App) -> Router {
    Router::new()
        .route("/api/info", get(info))
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/discord", post(discord_sign_in))
        .route("/api/logout", post(logout))
        .route("/api/files", post(upload).layer(DefaultBodyLimit::disable()))
        .route("/api/files/{id}", get(download))
        .route("/api/upload-check/{size}", get(upload_check))
        .route("/api/update", get(update))
        .route("/api/update/file", get(update_file))
        .route("/api/ws", get(ws::upgrade))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(app)
}

pub struct Failure(ApiError);

impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        Self(error)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let status = match self.0.code {
            ErrorCode::BadRequest => StatusCode::BAD_REQUEST,
            ErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
            ErrorCode::Forbidden => StatusCode::FORBIDDEN,
            ErrorCode::NotFound => StatusCode::NOT_FOUND,
            ErrorCode::Conflict => StatusCode::CONFLICT,
            ErrorCode::Full => StatusCode::INSUFFICIENT_STORAGE,
            ErrorCode::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(self.0)).into_response()
    }
}

type Answer<T> = Result<T, Failure>;

/// The signed-in user behind a request.
pub struct Auth {
    pub user: UserId,
    pub token: String,
}

impl FromRequestParts<App> for Auth {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Answer<Self> {
        let denied = || ApiError::new(ErrorCode::Unauthorized, "You've been signed out. Sign in again.");
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
            .ok_or_else(denied)?
            .to_owned();
        let lookup = token.clone();
        let user = app.db.call(move |tx| db::session_user(tx, &lookup)).await?.ok_or_else(denied)?;
        Ok(Self { user, token })
    }
}

/// Groups IPv6 addresses by /64, since one household gets a whole block of them.
fn limiter_key(addr: SocketAddr) -> IpAddr {
    match addr.ip().to_canonical() {
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            IpAddr::from([a, b, c, d, 0, 0, 0, 0])
        }
        v4 => v4,
    }
}

async fn info(State(app): State<App>) -> Answer<Json<ServerInfo>> {
    let name = app.db.call(|tx| db::server_name(tx)).await?;
    Ok(Json(ServerInfo {
        name,
        version: env!("CARGO_PKG_VERSION").into(),
        protocol: PROTOCOL,
        discord: app.discord.as_ref().map(|d| d.client_id.clone()),
        discord_members: app.discord.as_ref().is_some_and(|d| d.server_id.is_some()),
    }))
}

async fn register(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<RegisterBody>,
) -> Answer<Json<Session>> {
    app.sign_ins.check(limiter_key(addr))?;
    passwords_allowed(&app)?;
    let username = auth::clean_username(&body.username)?;
    let name = if body.name.trim().is_empty() { body.username.trim() } else { &body.name };
    let name = auth::clean_line(name, 32, "Your name")?;
    auth::check_password(&body.password)?;
    let hash = auth::hash_password(body.password).await?;
    let invite = body.invite.trim().to_lowercase();
    let token = auth::random_code(48);
    let new_token = token.clone();
    let user = app
        .db
        .call(move |tx| {
            let user = db::register(tx, &invite, &username, &name, &hash)?;
            db::create_session(tx, user.id, &new_token)?;
            Ok(user)
        })
        .await?;
    let session = Session { token, user: user.id, username: user.username.clone() };
    tracing::info!(user = user.id, "new member joined");
    app.hub.update_user(user);
    Ok(Json(session))
}

async fn login(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<LoginBody>,
) -> Answer<Json<Session>> {
    app.sign_ins.check(limiter_key(addr))?;
    passwords_allowed(&app)?;
    let username = body.username.trim().to_lowercase();
    let name = username.clone();
    let found = app.db.call(move |tx| db::credentials(tx, &name)).await?;
    let (user, hash) = found.unzip();
    let valid = auth::verify_password(body.password, hash).await?;
    let Some(user) = user.filter(|_| valid) else {
        return Err(ApiError::new(ErrorCode::Unauthorized, "Wrong username or password.").into());
    };
    let token = auth::random_code(48);
    let new_token = token.clone();
    app.db.call(move |tx| db::create_session(tx, user, &new_token)).await?;
    Ok(Json(Session { token, user, username }))
}

fn passwords_allowed(app: &App) -> Result<(), ApiError> {
    match app.discord {
        Some(_) => Err(ApiError::new(
            ErrorCode::Forbidden,
            "This server signs people in with Discord. Update the app and try again.",
        )),
        None => Ok(()),
    }
}

/// Signs a member in, or lets someone new in: with an invite, or because they are on the right Discord
/// server.
async fn discord_sign_in(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<DiscordBody>,
) -> Answer<Json<Session>> {
    app.sign_ins.check(limiter_key(addr))?;
    let Some(discord) = &app.discord else {
        return Err(
            ApiError::new(ErrorCode::BadRequest, "This server doesn't use Discord to sign in.").into()
        );
    };
    let who = discord.identify(&body.code, &verifier(&body.seed, &app.fingerprint)).await?;

    let (username, name) = (auth::username_from(&who.username), auth::name_from(&who.name));
    let invite = body.invite.trim().to_lowercase();
    let id = who.id.clone();
    let entry = if app.db.call(move |tx| db::discord_user(tx, &id)).await?.is_some() {
        None
    } else if discord.is_owner(&who) {
        Some(db::Entry::Owner)
    } else if !invite.is_empty() {
        Some(db::Entry::Invite(invite))
    } else if discord.is_member(&who).await? {
        Some(db::Entry::Member)
    } else {
        let msg = match discord.server_id {
            Some(_) => "You're not a valid member. Loser.",
            None => "Your Discord account isn't a member here yet. Ask for an invite link.",
        };
        return Err(ApiError::new(ErrorCode::Forbidden, msg).into());
    };

    let token = auth::random_code(48);
    let (new_token, id) = (token.clone(), who.id.clone());
    let (user, is_new) = app
        .db
        .call(move |tx| {
            // Looked up again, since the same person may have come in on another PC meanwhile.
            let (user, is_new) = match (db::discord_user(tx, &id)?, &entry) {
                (Some(user), _) => (user, false),
                (None, Some(entry)) => (db::join_with_discord(tx, entry, &id, &username, &name)?, true),
                (None, None) => {
                    let msg = "You were just removed from this server.";
                    return Err(ApiError::new(ErrorCode::Forbidden, msg).into());
                }
            };
            db::create_session(tx, user.id, &new_token)?;
            Ok((user, is_new))
        })
        .await?;

    let session = Session { token, user: user.id, username: user.username.clone() };
    if is_new {
        tracing::info!(user = user.id, "new member joined with Discord");
        if let Some(address) = who.picture.filter(|_| user.avatar.is_none()) {
            // Nobody should have to wait for a picture to get in.
            tokio::spawn(adopt_picture(app.clone(), user.id, address));
        }
        app.hub.update_user(user);
    }
    Ok(Json(session))
}

async fn adopt_picture(app: App, user: UserId, address: String) {
    let Some(discord) = &app.discord else { return };
    let Some(bytes) = discord.picture(&address).await else { return };
    let file = Attachment {
        id: auth::random_code(26),
        name: "discord.png".into(),
        mime: "image/png".into(),
        size: bytes.len() as u64,
        width: None,
        height: None,
    };
    if let Err(error) = tokio::fs::write(app.config.files_dir().join(&file.id), bytes).await {
        return tracing::warn!("couldn't store a picture: {error}");
    }
    match app.db.call(move |tx| db::first_avatar(tx, user, &file)).await {
        Ok(user) => app.hub.update_user(user),
        Err(error) => tracing::warn!("couldn't set a picture: {error}"),
    }
}

async fn logout(State(app): State<App>, auth: Auth) -> Answer<StatusCode> {
    app.db.call(move |tx| db::delete_session(tx, &auth.token)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes the partial file unless the upload finished.
struct Partial {
    path: PathBuf,
    done: bool,
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn too_large(app: &App) -> ApiError {
    ApiError::new(ErrorCode::TooLarge, format!("Files can be at most {} MB.", app.config.max_upload_mb))
}

async fn allow_upload(app: &App, user: UserId, size: u64) -> Result<(), ApiError> {
    if size > app.config.max_upload() {
        return Err(too_large(app));
    }
    app.uploads.check(user)?;
    let used = app.db.call(|tx| db::storage_used(tx)).await?;
    if used + size > app.config.max_storage() {
        return Err(ApiError::new(ErrorCode::Full, "The server is out of space for files."));
    }
    Ok(())
}

/// Clients ask here before sending a file. Refusing the upload itself ends the connection while the
/// file is still on its way, and the reason for it can get lost.
async fn upload_check(State(app): State<App>, auth: Auth, Path(size): Path<u64>) -> Answer<StatusCode> {
    allow_upload(&app, auth.user, size).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The body is the raw file. Its name comes percent-encoded in `x-file-name`, and for pictures the
/// client adds `x-image-size: WIDTHxHEIGHT` so the chat doesn't jump around while they load.
async fn upload(
    State(app): State<App>,
    auth: Auth,
    headers: HeaderMap,
    body: Body,
) -> Answer<Json<Attachment>> {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let announced: u64 = text("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    allow_upload(&app, auth.user, announced).await?;

    let name = percent_decode(text("x-file-name").unwrap_or("file"));
    // Keep only the last path component, in case a client sends a full path.
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = auth::clean_line(name, 200, "The file name").unwrap_or_else(|_| "file".into());
    let mime =
        text("content-type").filter(|m| valid_mime(m)).unwrap_or("application/octet-stream").to_owned();
    let dimensions = text("x-image-size").and_then(|v| {
        let (w, h) = v.split_once('x')?;
        let side = |s: &str| s.parse::<u32>().ok().filter(|n| (1..=100_000).contains(n));
        Some((side(w)?, side(h)?))
    });

    let id = auth::random_code(26);
    let path = app.config.files_dir().join(&id);
    let mut partial = Partial { path: path.with_extension("part"), done: false };
    let mut file = tokio::fs::File::create(&partial.path).await.map_err(storage_error)?;
    let mut stream = body.into_data_stream();
    let mut size = 0u64;
    loop {
        let chunk = match tokio::time::timeout(Duration::from_secs(60), stream.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(None) => break,
            Ok(Some(Err(_))) | Err(_) => {
                return Err(
                    ApiError::new(ErrorCode::BadRequest, "The upload was interrupted. Try again.").into()
                );
            }
        };
        size += chunk.len() as u64;
        if size > app.config.max_upload() {
            return Err(too_large(&app).into());
        }
        file.write_all(&chunk).await.map_err(storage_error)?;
    }
    if size == 0 {
        return Err(ApiError::new(ErrorCode::BadRequest, "That file is empty.").into());
    }
    file.sync_all().await.map_err(storage_error)?;
    drop(file);
    tokio::fs::rename(&partial.path, &path).await.map_err(storage_error)?;
    partial.path = path;

    let info =
        Attachment { id, name, mime, size, width: dimensions.map(|d| d.0), height: dimensions.map(|d| d.1) };
    let row = info.clone();
    app.db.call(move |tx| db::add_file(tx, auth.user, &row)).await?;
    partial.done = true;
    Ok(Json(info))
}

async fn download(
    State(app): State<App>,
    auth: Auth,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Answer<Response> {
    let info = app.db.call(move |tx| db::file(tx, &id, auth.user)).await?;
    // `info.id` comes from the database, so it is always a plain file name.
    let mut file = tokio::fs::File::open(app.config.files_dir().join(&info.id)).await.map_err(|error| {
        tracing::error!("file {} is missing on disk: {error}", info.id);
        ApiError::new(ErrorCode::NotFound, "That file is missing on the server.")
    })?;

    let response = Response::builder()
        .header(header::CONTENT_TYPE, &info.mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_DISPOSITION, "attachment")
        .header(header::CACHE_CONTROL, "private, max-age=31536000, immutable");

    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, len) = match range.map(|r| parse_range(r, info.size)) {
        None | Some(Range::Ignore) => (StatusCode::OK, 0, info.size),
        Some(Range::Part { start, len }) => (StatusCode::PARTIAL_CONTENT, start, len),
        Some(Range::Unsatisfiable) => {
            return Ok(response
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", info.size))
                .body(Body::empty())
                .expect("valid headers"));
        }
    };
    let mut response = response.status(status).header(header::CONTENT_LENGTH, len);
    if status == StatusCode::PARTIAL_CONTENT {
        file.seek(SeekFrom::Start(start)).await.map_err(storage_error)?;
        response = response
            .header(header::CONTENT_RANGE, format!("bytes {start}-{}/{}", start + len - 1, info.size));
    }
    let body = Body::from_stream(ReaderStream::with_capacity(file.take(len), 64 * 1024));
    Ok(response.body(body).expect("valid headers"))
}

/// `update.json` as `scripts/publish-update.ps1` writes it.
#[derive(serde::Deserialize)]
struct Published {
    #[serde(flatten)]
    update: AppUpdate,
    file: String,
}

/// Read again every time, so that a new version needs no restart.
async fn published(app: &App) -> Option<Published> {
    let text = tokio::fs::read(app.config.update_dir().join("update.json")).await.ok()?;
    let published: Published = serde_json::from_slice(&text)
        .inspect_err(|error| tracing::error!("update.json can't be read: {error}"))
        .ok()?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
    (!published.file.starts_with('.') && published.file.bytes().all(plain)).then_some(published)
}

async fn update(State(app): State<App>, _: Auth) -> Json<Option<AppUpdate>> {
    Json(published(&app).await.map(|published| published.update))
}

async fn update_file(State(app): State<App>, _: Auth) -> Answer<Response> {
    let missing = || ApiError::new(ErrorCode::NotFound, "There is no update.");
    let published = published(&app).await.ok_or_else(missing)?;
    let file = tokio::fs::File::open(app.config.update_dir().join(published.file)).await;
    let file = file.map_err(|error| {
        tracing::error!("the installer named in update.json is missing: {error}");
        missing()
    })?;
    let len = file.metadata().await.map_err(storage_error)?.len();
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, len)
        .body(Body::from_stream(ReaderStream::with_capacity(file, 64 * 1024)))
        .expect("valid headers"))
}

fn storage_error(error: std::io::Error) -> ApiError {
    tracing::error!("file storage error: {error}");
    ApiError::new(ErrorCode::Internal, "The server couldn't store or read that file.")
}

#[derive(Debug, PartialEq)]
enum Range {
    Part {
        start: u64,
        len: u64,
    },
    Unsatisfiable,
    /// Several ranges, or something malformed. Sending the whole file is always allowed.
    Ignore,
}

fn parse_range(header: &str, size: u64) -> Range {
    let Some((start, end)) = header.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else {
        return Range::Ignore;
    };
    let (start, end) = match (start.trim().parse::<u64>(), end.trim().parse::<u64>()) {
        (Ok(start), Ok(end)) if start <= end => (start, end),
        (Ok(start), Err(_)) if end.trim().is_empty() => (start, u64::MAX),
        // "bytes=-500" means the last 500 bytes.
        (Err(_), Ok(0)) if start.trim().is_empty() => return Range::Unsatisfiable,
        (Err(_), Ok(last)) if start.trim().is_empty() => (size.saturating_sub(last), u64::MAX),
        _ => return Range::Ignore,
    };
    if start >= size {
        return Range::Unsatisfiable;
    }
    Range::Part { start, len: end.min(size - 1) - start + 1 }
}

fn valid_mime(mime: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    mime.split_once('/').is_some_and(|(kind, sub)| token(kind) && token(sub))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let part = |start, len| Range::Part { start, len };
        for (header, want) in [
            ("bytes=0-99", part(0, 100)),
            ("bytes=0-", part(0, 1000)),
            ("bytes=990-5000", part(990, 10)),
            ("bytes=-5", part(995, 5)),
            ("bytes=-5000", part(0, 1000)),
            ("bytes=1000-", Range::Unsatisfiable),
            ("bytes=-0", Range::Unsatisfiable),
            ("bytes=5-1", Range::Ignore),
            ("bytes=0-1,5-6", Range::Ignore),
            ("items=0-1", Range::Ignore),
        ] {
            assert_eq!(parse_range(header, 1000), want, "{header}");
        }
    }

    #[test]
    fn decodes_file_names() {
        assert_eq!(percent_decode("caf%C3%A9%20100%25.png"), "café 100%.png");
        assert_eq!(percent_decode("50%"), "50%");
        assert_eq!(percent_decode("%é"), "%é");
    }

    #[test]
    fn mime_types_cannot_smuggle_headers() {
        assert!(valid_mime("image/svg+xml"));
        for bad in ["", "image", "text/html; charset=utf-8", "a/b\r\nx: y", "/png"] {
            assert!(!valid_mime(bad), "{bad:?}");
        }
    }
}
