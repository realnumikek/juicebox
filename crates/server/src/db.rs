//! SQLite storage. One connection behind a mutex is plenty for ten people and keeps writes ordered.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use juicebox_proto::*;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, params_from_iter};
use sha2::{Digest, Sha256};

pub type DbResult<T> = Result<T, DbError>;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error("database: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

impl From<DbError> for ApiError {
    fn from(error: DbError) -> Self {
        match error {
            DbError::Api(error) => error,
            DbError::Sqlite(error) => {
                tracing::error!("database error: {error}");
                ApiError::new(ErrorCode::Internal, "The server had a storage problem. Try again.")
            }
        }
    }
}

fn fail<T>(code: ErrorCode, msg: &str) -> DbResult<T> {
    Err(ApiError::new(code, msg).into())
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Schema versions, applied in order. Only ever append to this list.
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

CREATE TABLE users (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    username   TEXT NOT NULL UNIQUE COLLATE NOCASE,
    name       TEXT NOT NULL,
    pass_hash  TEXT NOT NULL,
    role       INTEGER NOT NULL DEFAULT 0,
    avatar     TEXT,
    seat       INTEGER NOT NULL,
    removed    INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX users_seat ON users(seat) WHERE removed = 0;

CREATE TABLE sessions (
    token_hash BLOB PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    last_seen  INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE invites (
    code       TEXT PRIMARY KEY,
    created_by INTEGER REFERENCES users(id) ON DELETE CASCADE,
    owner      INTEGER NOT NULL DEFAULT 0,
    expires_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE channels (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    kind       INTEGER NOT NULL,
    name       TEXT NOT NULL,
    topic      TEXT NOT NULL DEFAULT '',
    position   INTEGER NOT NULL DEFAULT 0,
    -- DMs only: the two user ids, smaller first.
    dm_a       INTEGER REFERENCES users(id),
    dm_b       INTEGER REFERENCES users(id),
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX channels_dm ON channels(dm_a, dm_b) WHERE dm_a IS NOT NULL;

CREATE TABLE messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    author_id  INTEGER NOT NULL REFERENCES users(id),
    body       TEXT NOT NULL,
    nonce      TEXT NOT NULL,
    reply_to   INTEGER,
    created_at INTEGER NOT NULL,
    edited_at  INTEGER,
    UNIQUE (author_id, nonce)
);
CREATE INDEX messages_channel ON messages(channel_id, id);

CREATE TABLE files (
    id         TEXT PRIMARY KEY,
    uploader   INTEGER NOT NULL REFERENCES users(id),
    -- NULL until a message uses it. Leftovers are cleaned up after a day.
    message_id INTEGER REFERENCES messages(id) ON DELETE SET NULL,
    position   INTEGER NOT NULL DEFAULT 0,
    name       TEXT NOT NULL,
    mime       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    width      INTEGER,
    height     INTEGER,
    created_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX files_message ON files(message_id);

CREATE TABLE reactions (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    emoji      TEXT NOT NULL,
    user_id    INTEGER NOT NULL REFERENCES users(id),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (message_id, emoji, user_id)
) WITHOUT ROWID;

CREATE TABLE reads (
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    message_id INTEGER NOT NULL,
    PRIMARY KEY (user_id, channel_id)
) WITHOUT ROWID;

CREATE VIRTUAL TABLE messages_fts USING fts5(body, content='messages', content_rowid='id', tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, body) VALUES (new.id, new.body);
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, body) VALUES ('delete', old.id, old.body);
END;
CREATE TRIGGER messages_au AFTER UPDATE OF body ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, body) VALUES ('delete', old.id, old.body);
    INSERT INTO messages_fts(rowid, body) VALUES (new.id, new.body);
END;

INSERT INTO settings VALUES ('name', 'juicebox');
INSERT INTO channels (kind, name, position, created_at) VALUES
    (0, 'general', 0, unixepoch() * 1000),
    (1, 'Lounge', 1, unixepoch() * 1000);
"#,
    r#"
ALTER TABLE users ADD COLUMN discord_id TEXT;
CREATE UNIQUE INDEX users_discord ON users(discord_id) WHERE discord_id IS NOT NULL;
"#,
];

/// Cheap to clone. Every call runs on tokio's blocking pool, so SQLite never stalls the network.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // FULL sync: once a sender sees "sent", the message survives a power cut.
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY; PRAGMA recursive_triggers = ON;",
        )?;
        conn.set_prepared_statement_cache_capacity(64);
        let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        anyhow::ensure!(
            version <= MIGRATIONS.len(),
            "this database was made by a newer version of juicebox-server; update the server first"
        );
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", index as i64 + 1)?;
            tx.commit()?;
        }
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// Runs `work` in a transaction that commits only if it succeeds.
    pub async fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Transaction) -> DbResult<T> + Send + 'static,
    ) -> Result<T, ApiError> {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.call_blocking(work)).await.unwrap_or_else(|_| {
            Err(ApiError::new(ErrorCode::Internal, "The server hit a bug handling that."))
        })
    }

    pub fn call_blocking<T>(&self, work: impl FnOnce(&Transaction) -> DbResult<T>) -> Result<T, ApiError> {
        // A panic mid-transaction rolls back on drop, so a poisoned lock is still consistent.
        let mut conn = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let run = || -> DbResult<T> {
            let tx = conn.transaction()?;
            let value = work(&tx)?;
            tx.commit()?;
            Ok(value)
        };
        run().map_err(ApiError::from)
    }

    /// Writes a consistent copy of the live database to `path`.
    pub async fn backup(&self, path: std::path::PathBuf) -> anyhow::Result<()> {
        let db = self.clone();
        tokio::task::spawn_blocking(move || {
            let partial = path.with_extension("partial");
            let _ = std::fs::remove_file(&partial);
            let conn = db.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            conn.execute("VACUUM INTO ?1", [partial.to_string_lossy()])?;
            drop(conn);
            std::fs::rename(&partial, &path)?;
            Ok(())
        })
        .await?
    }
}

// ---- settings ------------------------------------------------------------------------------

pub fn server_name(tx: &Connection) -> DbResult<String> {
    Ok(tx.query_row("SELECT value FROM settings WHERE key = 'name'", [], |r| r.get(0))?)
}

pub fn set_server_name(tx: &Connection, name: &str) -> DbResult<()> {
    tx.execute("UPDATE settings SET value = ?1 WHERE key = 'name'", [name])?;
    Ok(())
}

// ---- users and sessions --------------------------------------------------------------------

fn role_from(value: i64) -> Role {
    match value {
        2 => Role::Owner,
        1 => Role::Admin,
        _ => Role::Member,
    }
}

fn user_from(row: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        name: row.get(2)?,
        role: role_from(row.get(3)?),
        avatar: row.get(4)?,
        seat: row.get(5)?,
        removed: row.get(6)?,
        status: Status::Offline,
    })
}

const USER_COLUMNS: &str = "id, username, name, role, avatar, seat, removed";

pub fn users(tx: &Connection) -> DbResult<Vec<User>> {
    let mut stmt = tx.prepare_cached(&format!("SELECT {USER_COLUMNS} FROM users ORDER BY id"))?;
    Ok(stmt.query_map([], user_from)?.collect::<Result<_, _>>()?)
}

pub fn user(tx: &Connection, id: UserId) -> DbResult<User> {
    tx.prepare_cached(&format!("SELECT {USER_COLUMNS} FROM users WHERE id = ?1"))?
        .query_row([id], user_from)
        .optional()?
        .map_or_else(|| fail(ErrorCode::NotFound, "That person isn't on this server."), Ok)
}

pub fn has_users(tx: &Connection) -> DbResult<bool> {
    Ok(tx.query_row("SELECT EXISTS (SELECT 1 FROM users)", [], |r| r.get(0))?)
}

/// Uses up an invite. Returns the role it gives and the seat to take.
fn claim_seat(tx: &Connection, invite: &str) -> DbResult<(Role, u8)> {
    let owner: Option<bool> = tx
        .query_row(
            "SELECT owner FROM invites WHERE code = ?1 AND expires_at > ?2",
            params![invite, now_ms()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(owner) = owner else {
        return fail(ErrorCode::Forbidden, "This invite was already used or has expired. Ask for a new one.");
    };
    let seat = free_seat(tx)?;
    tx.execute("DELETE FROM invites WHERE code = ?1", [invite])?;
    Ok((if owner { Role::Owner } else { Role::Member }, seat))
}

fn free_seat(tx: &Connection) -> DbResult<u8> {
    let taken: Vec<u8> = tx
        .prepare("SELECT seat FROM users WHERE removed = 0")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    match (0..MAX_MEMBERS as u8).find(|seat| !taken.contains(seat)) {
        Some(seat) => Ok(seat),
        None => fail(ErrorCode::Full, "This server is full. It holds 10 people."),
    }
}

/// Why someone new may come in with their Discord account.
pub enum Entry {
    Invite(String),
    /// On the Discord server whose members are welcome.
    Member,
    /// The person who runs this.
    Owner,
}

fn username_taken(tx: &Connection, username: &str) -> DbResult<bool> {
    Ok(tx.query_row("SELECT EXISTS (SELECT 1 FROM users WHERE username = ?1)", [username], |r| r.get(0))?)
}

pub fn register(
    tx: &Connection,
    invite: &str,
    username: &str,
    name: &str,
    pass_hash: &str,
) -> DbResult<User> {
    let (role, seat) = claim_seat(tx, invite)?;
    if username_taken(tx, username)? {
        return fail(ErrorCode::Conflict, "That username is taken.");
    }
    add_user(tx, username, name, pass_hash, role, seat)
}

fn add_user(
    tx: &Connection,
    username: &str,
    name: &str,
    pass_hash: &str,
    role: Role,
    seat: u8,
) -> DbResult<User> {
    tx.execute(
        "INSERT INTO users (username, name, pass_hash, role, seat, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![username, name, pass_hash, role as i64, seat, now_ms()],
    )?;
    let id = tx.last_insert_rowid();
    // Someone new shouldn't face a wall of unread channels.
    tx.execute(
        "INSERT INTO reads (user_id, channel_id, message_id)
         SELECT ?1, channel_id, max(id) FROM messages
         WHERE channel_id IN (SELECT id FROM channels WHERE dm_a IS NULL) GROUP BY channel_id",
        [id],
    )?;
    user(tx, id)
}

/// The active member with this Discord account.
pub fn discord_user(tx: &Connection, discord_id: &str) -> DbResult<Option<User>> {
    let sql = format!("SELECT {USER_COLUMNS} FROM users WHERE discord_id = ?1 AND removed = 0");
    Ok(tx.prepare_cached(&sql)?.query_row([discord_id], user_from).optional()?)
}

/// Lets a Discord account in. Someone who was removed earlier needs an invite, and then gets their old
/// account back, so that their messages are theirs again.
pub fn join_with_discord(
    tx: &Connection,
    entry: &Entry,
    discord_id: &str,
    username: &str,
    name: &str,
) -> DbResult<User> {
    let before: Option<UserId> =
        tx.query_row("SELECT id FROM users WHERE discord_id = ?1", [discord_id], |r| r.get(0)).optional()?;
    let (role, seat) = match entry {
        Entry::Invite(code) => claim_seat(tx, code)?,
        Entry::Member if before.is_some() => {
            return fail(ErrorCode::Forbidden, "You were removed from this server. Ask for an invite link.");
        }
        Entry::Member => (Role::Member, free_seat(tx)?),
        Entry::Owner => (Role::Owner, free_seat(tx)?),
    };
    if let Some(id) = before {
        tx.execute(
            "UPDATE users SET removed = 0, role = ?2, seat = ?3 WHERE id = ?1",
            params![id, role as i64, seat],
        )?;
        return user(tx, id);
    }
    // Discord allows longer names, and someone may have the same one here already.
    let base: String = username.chars().take(17).collect();
    let mut free = username.to_owned();
    let mut n = 2;
    while username_taken(tx, &free)? {
        free = format!("{base}{n}");
        n += 1;
    }
    // Not a valid hash, so no password ever matches it.
    let user = add_user(tx, &free, name, "", role, seat)?;
    link_discord(tx, user.id, discord_id)?;
    Ok(user)
}

/// Ties an existing account to a Discord account.
pub fn link_discord(tx: &Connection, id: UserId, discord_id: &str) -> DbResult<()> {
    let other: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE discord_id = ?1 AND id <> ?2)",
        params![discord_id, id],
        |r| r.get(0),
    )?;
    if other {
        return fail(ErrorCode::Conflict, "That Discord account already belongs to someone else here.");
    }
    tx.execute("UPDATE users SET discord_id = ?2 WHERE id = ?1", params![id, discord_id])?;
    Ok(())
}

/// Sets a picture for someone who doesn't have one yet.
pub fn first_avatar(tx: &Connection, id: UserId, file: &Attachment) -> DbResult<User> {
    add_file(tx, id, file)?;
    tx.execute("UPDATE users SET avatar = ?2 WHERE id = ?1 AND avatar IS NULL", params![id, file.id])?;
    user(tx, id)
}

/// The user id and password hash for a sign-in attempt.
pub fn credentials(tx: &Connection, username: &str) -> DbResult<Option<(UserId, String)>> {
    Ok(tx
        .query_row("SELECT id, pass_hash FROM users WHERE username = ?1 AND removed = 0", [username], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?)
}

pub fn pass_hash(tx: &Connection, id: UserId) -> DbResult<String> {
    Ok(tx.query_row("SELECT pass_hash FROM users WHERE id = ?1", [id], |r| r.get(0))?)
}

/// Changes the password and signs out every session except `keep`.
pub fn set_password(tx: &Connection, id: UserId, hash: &str, keep: Option<&str>) -> DbResult<()> {
    tx.execute("UPDATE users SET pass_hash = ?2 WHERE id = ?1", params![id, hash])?;
    let keep = keep.map(token_hash).unwrap_or_default();
    tx.execute("DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2", params![id, keep])?;
    Ok(())
}

pub fn create_session(tx: &Connection, id: UserId, token: &str) -> DbResult<()> {
    let now = now_ms();
    tx.execute("INSERT INTO sessions VALUES (?1, ?2, ?3, ?3)", params![token_hash(token), id, now])?;
    Ok(())
}

pub fn session_user(tx: &Connection, token: &str) -> DbResult<Option<UserId>> {
    let hash = token_hash(token);
    let found: Option<(UserId, i64)> = tx
        .prepare_cached(
            "SELECT s.user_id, s.last_seen FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND u.removed = 0",
        )?
        .query_row([&hash], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((user, last_seen)) = found else { return Ok(None) };
    let now = now_ms();
    // Once an hour is precise enough, and avoids a disk write per request.
    if now - last_seen > 3_600_000 {
        tx.execute("UPDATE sessions SET last_seen = ?2 WHERE token_hash = ?1", params![hash, now])?;
    }
    Ok(Some(user))
}

pub fn delete_session(tx: &Connection, token: &str) -> DbResult<()> {
    tx.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash(token)])?;
    Ok(())
}

pub fn update_profile(tx: &Connection, id: UserId, name: &str, avatar: Option<&str>) -> DbResult<User> {
    if let Some(file) = avatar {
        let own: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM files WHERE id = ?1 AND uploader = ?2 AND mime LIKE 'image/%')",
            params![file, id],
            |r| r.get(0),
        )?;
        if !own {
            return fail(ErrorCode::BadRequest, "That picture isn't available any more. Upload it again.");
        }
    }
    tx.execute("UPDATE users SET name = ?2, avatar = ?3 WHERE id = ?1", params![id, name, avatar])?;
    user(tx, id)
}

pub fn set_role(tx: &Connection, id: UserId, role: Role) -> DbResult<User> {
    tx.execute("UPDATE users SET role = ?2 WHERE id = ?1", params![id, role as i64])?;
    user(tx, id)
}

pub fn remove_user(tx: &Connection, id: UserId) -> DbResult<User> {
    tx.execute("UPDATE users SET removed = 1, role = 0 WHERE id = ?1", [id])?;
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [id])?;
    tx.execute("DELETE FROM invites WHERE created_by = ?1", [id])?;
    user(tx, id)
}

// ---- invites -------------------------------------------------------------------------------

pub fn create_invite(
    tx: &Connection,
    code: &str,
    by: Option<UserId>,
    owner: bool,
    ttl_ms: i64,
) -> DbResult<Invite> {
    let expires_at = now_ms() + ttl_ms;
    tx.execute("DELETE FROM invites WHERE expires_at < ?1", [now_ms()])?;
    tx.execute("INSERT INTO invites VALUES (?1, ?2, ?3, ?4)", params![code, by, owner, expires_at])?;
    Ok(Invite { code: code.to_owned(), created_by: by, expires_at })
}

pub fn invites(tx: &Connection) -> DbResult<Vec<Invite>> {
    let mut stmt = tx.prepare(
        "SELECT code, created_by, expires_at FROM invites WHERE owner = 0 AND expires_at > ?1 ORDER BY expires_at DESC",
    )?;
    let rows = stmt.query_map([now_ms()], |r| {
        Ok(Invite { code: r.get(0)?, created_by: r.get(1)?, expires_at: r.get(2)? })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn revoke_invite(tx: &Connection, code: &str) -> DbResult<()> {
    tx.execute("DELETE FROM invites WHERE code = ?1 AND owner = 0", [code])?;
    Ok(())
}

// ---- channels ------------------------------------------------------------------------------

const CHANNEL_SELECT: &str = "SELECT c.id, c.kind, c.name, c.topic, c.position, c.dm_a, c.dm_b,
    coalesce((SELECT max(m.id) FROM messages m WHERE m.channel_id = c.id), 0) FROM channels c";

fn channel_from(row: &Row) -> rusqlite::Result<Channel> {
    let pair: (Option<UserId>, Option<UserId>) = (row.get(5)?, row.get(6)?);
    Ok(Channel {
        id: row.get(0)?,
        kind: match row.get::<_, i64>(1)? {
            1 => ChannelKind::Voice,
            2 => ChannelKind::Dm,
            _ => ChannelKind::Text,
        },
        name: row.get(2)?,
        topic: row.get(3)?,
        position: row.get(4)?,
        members: pair.0.into_iter().chain(pair.1).collect(),
        last_message: row.get(7)?,
    })
}

/// Shared channels plus this user's own DMs.
pub fn channels_for(tx: &Connection, user: UserId) -> DbResult<Vec<Channel>> {
    let mut stmt = tx.prepare_cached(&format!(
        "{CHANNEL_SELECT} WHERE c.dm_a IS NULL OR c.dm_a = ?1 OR c.dm_b = ?1 ORDER BY c.position, c.id"
    ))?;
    Ok(stmt.query_map([user], channel_from)?.collect::<Result<_, _>>()?)
}

/// Loads a channel if `user` may see it. Someone else's DM looks exactly like a missing channel.
pub fn channel(tx: &Connection, id: ChannelId, user: UserId) -> DbResult<Channel> {
    let found = tx
        .prepare_cached(&format!("{CHANNEL_SELECT} WHERE c.id = ?1"))?
        .query_row([id], channel_from)
        .optional()?;
    match found {
        Some(c) if c.kind != ChannelKind::Dm || c.members.contains(&user) => Ok(c),
        _ => fail(ErrorCode::NotFound, "That channel doesn't exist any more."),
    }
}

fn shared_channel(tx: &Connection, id: ChannelId) -> DbResult<Channel> {
    // User id 0 never exists, so DMs are always filtered out here.
    channel(tx, id, 0)
}

pub fn create_channel(tx: &Connection, name: &str, kind: ChannelKind) -> DbResult<Channel> {
    let count: i64 = tx.query_row("SELECT count(*) FROM channels WHERE dm_a IS NULL", [], |r| r.get(0))?;
    if count >= 100 {
        return fail(ErrorCode::Full, "This server already has 100 channels.");
    }
    tx.execute(
        "INSERT INTO channels (kind, name, position, created_at)
         VALUES (?1, ?2, (SELECT coalesce(max(position), 0) + 1 FROM channels WHERE dm_a IS NULL), ?3)",
        params![kind as i64, name, now_ms()],
    )?;
    shared_channel(tx, tx.last_insert_rowid())
}

pub fn update_channel(tx: &Connection, id: ChannelId, name: &str, topic: &str) -> DbResult<Channel> {
    shared_channel(tx, id)?;
    tx.execute("UPDATE channels SET name = ?2, topic = ?3 WHERE id = ?1", params![id, name, topic])?;
    shared_channel(tx, id)
}

/// Returns every shared channel with its new position.
pub fn reorder_channels(tx: &Connection, order: &[ChannelId]) -> DbResult<Vec<Channel>> {
    for (position, id) in order.iter().enumerate() {
        tx.execute(
            "UPDATE channels SET position = ?2 WHERE id = ?1 AND dm_a IS NULL",
            params![id, position as i64],
        )?;
    }
    channels_for(tx, 0)
}

/// Returns the ids of files that nothing refers to any more.
pub fn delete_channel(tx: &Connection, id: ChannelId) -> DbResult<Vec<String>> {
    let target = shared_channel(tx, id)?;
    if target.kind == ChannelKind::Text {
        let others: i64 =
            tx.query_row("SELECT count(*) FROM channels WHERE kind = 0 AND id <> ?1", [id], |r| r.get(0))?;
        if others == 0 {
            return fail(ErrorCode::Conflict, "Keep at least one text channel.");
        }
    }
    let files = take_files(tx, "message_id IN (SELECT id FROM messages WHERE channel_id = ?1)", id)?;
    tx.execute("DELETE FROM channels WHERE id = ?1", [id])?;
    Ok(files)
}

pub fn open_dm(tx: &Connection, me: UserId, other: UserId) -> DbResult<Channel> {
    if me == other {
        return fail(ErrorCode::BadRequest, "You can't message yourself.");
    }
    user(tx, other)?;
    let (a, b) = (me.min(other), me.max(other));
    tx.execute(
        "INSERT INTO channels (kind, name, dm_a, dm_b, created_at) VALUES (2, '', ?1, ?2, ?3)
         ON CONFLICT DO NOTHING",
        params![a, b, now_ms()],
    )?;
    let id = tx.query_row("SELECT id FROM channels WHERE dm_a = ?1 AND dm_b = ?2", [a, b], |r| r.get(0))?;
    channel(tx, id, me)
}

// ---- messages ------------------------------------------------------------------------------

pub struct NewMessage {
    pub channel: ChannelId,
    pub author: UserId,
    pub nonce: String,
    pub body: String,
    pub attachments: Vec<String>,
    pub reply_to: Option<MessageId>,
}

pub enum Sent {
    New(Channel, Message),
    /// The same nonce again: the client retried after losing our reply. Nothing to broadcast.
    Duplicate(Message),
}

pub fn send(tx: &Connection, new: &NewMessage) -> DbResult<Sent> {
    let target = channel(tx, new.channel, new.author)?;
    if target.kind == ChannelKind::Voice {
        return fail(ErrorCode::BadRequest, "Voice channels don't have text chat.");
    }
    let existing: Option<MessageId> = tx
        .query_row(
            "SELECT id FROM messages WHERE author_id = ?1 AND nonce = ?2",
            params![new.author, new.nonce],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(Sent::Duplicate(message(tx, id)?));
    }
    if let Some(reply) = new.reply_to {
        let same_channel: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1 AND channel_id = ?2)",
            [reply, new.channel],
            |r| r.get(0),
        )?;
        if !same_channel {
            return fail(ErrorCode::NotFound, "The message you're replying to was deleted.");
        }
    }
    tx.execute(
        "INSERT INTO messages (channel_id, author_id, body, nonce, reply_to, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![new.channel, new.author, new.body, new.nonce, new.reply_to, now_ms()],
    )?;
    let id = tx.last_insert_rowid();
    for (position, file) in new.attachments.iter().enumerate() {
        let claimed = tx.execute(
            "UPDATE files SET message_id = ?1, position = ?2 WHERE id = ?3 AND uploader = ?4 AND message_id IS NULL",
            params![id, position as i64, file, new.author],
        )?;
        if claimed == 0 {
            return fail(ErrorCode::NotFound, "An attached file is no longer available. Attach it again.");
        }
    }
    set_read(tx, new.author, new.channel, id)?;
    Ok(Sent::New(target, message(tx, id)?))
}

const MESSAGE_SELECT: &str = "SELECT m.id, m.channel_id, m.author_id, m.body, m.created_at, m.edited_at,
    m.reply_to, m.nonce, r.id, r.author_id, substr(r.body, 1, 200)
    FROM messages m LEFT JOIN messages r ON r.id = m.reply_to";

fn message_from(row: &Row) -> rusqlite::Result<Message> {
    let reply = match row.get::<_, Option<MessageId>>(8)? {
        Some(id) => Some(ReplyPreview { id, author: row.get(9)?, body: row.get(10)? }),
        None => None,
    };
    Ok(Message {
        id: row.get(0)?,
        channel: row.get(1)?,
        author: row.get(2)?,
        body: row.get(3)?,
        created_at: row.get(4)?,
        edited_at: row.get(5)?,
        reply_to: row.get(6)?,
        nonce: row.get(7)?,
        reply,
        attachments: vec![],
        reactions: vec![],
    })
}

/// Adds attachments and reactions with one query each, however many messages there are.
fn hydrate(tx: &Connection, messages: &mut [Message]) -> DbResult<()> {
    if messages.is_empty() {
        return Ok(());
    }
    let index: HashMap<MessageId, usize> = messages.iter().enumerate().map(|(i, m)| (m.id, i)).collect();
    let marks = vec!["?"; messages.len()].join(",");

    let mut stmt = tx.prepare(&format!(
        "SELECT message_id, id, name, mime, size, width, height FROM files
         WHERE message_id IN ({marks}) ORDER BY message_id, position"
    ))?;
    let mut rows = stmt.query(params_from_iter(index.keys()))?;
    while let Some(row) = rows.next()? {
        messages[index[&row.get(0)?]].attachments.push(attachment_from(row, 1)?);
    }

    let mut stmt = tx.prepare(&format!(
        "SELECT message_id, emoji, user_id FROM reactions WHERE message_id IN ({marks}) ORDER BY message_id, created_at"
    ))?;
    let mut rows = stmt.query(params_from_iter(index.keys()))?;
    while let Some(row) = rows.next()? {
        let reactions = &mut messages[index[&row.get(0)?]].reactions;
        let (emoji, user): (String, UserId) = (row.get(1)?, row.get(2)?);
        match reactions.iter_mut().find(|r| r.emoji == emoji) {
            Some(reaction) => reaction.users.push(user),
            None => reactions.push(Reaction { emoji, users: vec![user] }),
        }
    }
    Ok(())
}

pub fn message(tx: &Connection, id: MessageId) -> DbResult<Message> {
    let found = tx
        .prepare_cached(&format!("{MESSAGE_SELECT} WHERE m.id = ?1"))?
        .query_row([id], message_from)
        .optional()?;
    let Some(message) = found else {
        return fail(ErrorCode::NotFound, "That message was deleted.");
    };
    let mut one = [message];
    hydrate(tx, &mut one)?;
    let [message] = one;
    Ok(message)
}

/// Loads a message together with its channel, if `user` may see it.
pub fn visible_message(tx: &Connection, id: MessageId, user: UserId) -> DbResult<(Channel, Message)> {
    let message = message(tx, id)?;
    match channel(tx, message.channel, user) {
        Ok(channel) => Ok((channel, message)),
        Err(_) => fail(ErrorCode::NotFound, "That message was deleted."),
    }
}

pub enum Page {
    Before(MessageId),
    After(MessageId),
    Around(MessageId),
}

/// One page of messages, always oldest first.
pub fn history(tx: &Connection, channel_id: ChannelId, page: Page, limit: u32) -> DbResult<Vec<Message>> {
    let older = |before: MessageId, limit: u32| -> DbResult<Vec<Message>> {
        let sql =
            format!("{MESSAGE_SELECT} WHERE m.channel_id = ?1 AND m.id < ?2 ORDER BY m.id DESC LIMIT ?3");
        let mut stmt = tx.prepare_cached(&sql)?;
        let mut rows: Vec<Message> =
            stmt.query_map(params![channel_id, before, limit], message_from)?.collect::<Result<_, _>>()?;
        rows.reverse();
        Ok(rows)
    };
    let newer = |after: MessageId, limit: u32| -> DbResult<Vec<Message>> {
        let sql = format!("{MESSAGE_SELECT} WHERE m.channel_id = ?1 AND m.id > ?2 ORDER BY m.id LIMIT ?3");
        let mut stmt = tx.prepare_cached(&sql)?;
        Ok(stmt.query_map(params![channel_id, after, limit], message_from)?.collect::<Result<_, _>>()?)
    };
    let mut messages = match page {
        Page::Before(id) => older(id, limit)?,
        Page::After(id) => newer(id, limit)?,
        Page::Around(id) => {
            let mut messages = older(id, limit / 2)?;
            messages.extend(newer(id - 1, limit - limit / 2)?);
            messages
        }
    };
    hydrate(tx, &mut messages)?;
    Ok(messages)
}

/// Newest matches first. Every word must appear; the last one may be a prefix.
pub fn search(
    tx: &Connection,
    user: UserId,
    query: &str,
    channel: Option<ChannelId>,
    before: Option<MessageId>,
) -> DbResult<Vec<Message>> {
    // Quoting each word keeps FTS5 operators typed by accident from being parsed as syntax.
    let words: Vec<String> = query
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
        .collect();
    if words.is_empty() {
        return Ok(vec![]);
    }
    let mut stmt = tx.prepare_cached(&format!(
        "{MESSAGE_SELECT} JOIN channels c ON c.id = m.channel_id
         WHERE m.id IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?1)
           AND (c.dm_a IS NULL OR c.dm_a = ?2 OR c.dm_b = ?2)
           AND (?3 IS NULL OR m.channel_id = ?3) AND m.id < ?4
         ORDER BY m.id DESC LIMIT 25"
    ))?;
    let matcher = format!("{}*", words.join(" "));
    let mut messages: Vec<Message> = stmt
        .query_map(params![matcher, user, channel, before.unwrap_or(i64::MAX)], message_from)?
        .collect::<Result<_, _>>()?;
    hydrate(tx, &mut messages)?;
    Ok(messages)
}

pub fn edit(tx: &Connection, id: MessageId, user: UserId, body: &str) -> DbResult<(Channel, Message)> {
    let (channel, old) = visible_message(tx, id, user)?;
    if old.author != user {
        return fail(ErrorCode::Forbidden, "You can only edit your own messages.");
    }
    if body.is_empty() && old.attachments.is_empty() {
        return fail(ErrorCode::BadRequest, "A message can't be empty.");
    }
    if old.body != body {
        tx.execute(
            "UPDATE messages SET body = ?2, edited_at = ?3 WHERE id = ?1",
            params![id, body, now_ms()],
        )?;
    }
    Ok((channel, message(tx, id)?))
}

/// Returns the channel it was in and the ids of its files.
pub fn delete(tx: &Connection, id: MessageId, user: UserId, role: Role) -> DbResult<(Channel, Vec<String>)> {
    let (channel, old) = visible_message(tx, id, user)?;
    // Admin powers stop at DMs, which they can't see anyway unless they are in them.
    let moderator = role >= Role::Admin && channel.kind != ChannelKind::Dm;
    if old.author != user && !moderator {
        return fail(ErrorCode::Forbidden, "You can only delete your own messages.");
    }
    let files = take_files(tx, "message_id = ?1", id)?;
    tx.execute("DELETE FROM messages WHERE id = ?1", [id])?;
    Ok((channel, files))
}

pub fn react(
    tx: &Connection,
    id: MessageId,
    user: UserId,
    emoji: &str,
    on: bool,
) -> DbResult<(Channel, Message)> {
    let (channel, old) = visible_message(tx, id, user)?;
    if on {
        let known = old.reactions.iter().any(|r| r.emoji == emoji);
        if !known && old.reactions.len() >= 20 {
            return fail(ErrorCode::Full, "That message already has 20 different reactions.");
        }
        tx.execute(
            "INSERT OR IGNORE INTO reactions VALUES (?1, ?2, ?3, ?4)",
            params![id, emoji, user, now_ms()],
        )?;
    } else {
        tx.execute(
            "DELETE FROM reactions WHERE message_id = ?1 AND emoji = ?2 AND user_id = ?3",
            params![id, emoji, user],
        )?;
    }
    Ok((channel, message(tx, id)?))
}

// ---- read markers --------------------------------------------------------------------------

/// Read markers only move forward, so a lagging second device can't mark things unread again.
pub fn set_read(tx: &Connection, user: UserId, channel: ChannelId, message: MessageId) -> DbResult<bool> {
    let changed = tx.execute(
        "INSERT INTO reads VALUES (?1, ?2, ?3)
         ON CONFLICT DO UPDATE SET message_id = excluded.message_id WHERE excluded.message_id > message_id",
        [user, channel, message],
    )?;
    Ok(changed > 0)
}

pub fn reads(tx: &Connection, user: UserId) -> DbResult<Vec<ReadMarker>> {
    let mut stmt = tx.prepare_cached("SELECT channel_id, message_id FROM reads WHERE user_id = ?1")?;
    let rows = stmt.query_map([user], |r| Ok(ReadMarker { channel: r.get(0)?, message: r.get(1)? }))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

// ---- files ---------------------------------------------------------------------------------

fn attachment_from(row: &Row, at: usize) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get(at)?,
        name: row.get(at + 1)?,
        mime: row.get(at + 2)?,
        size: row.get::<_, i64>(at + 3)? as u64,
        width: row.get(at + 4)?,
        height: row.get(at + 5)?,
    })
}

pub fn add_file(tx: &Connection, uploader: UserId, file: &Attachment) -> DbResult<()> {
    tx.execute(
        "INSERT INTO files (id, uploader, name, mime, size, width, height, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![file.id, uploader, file.name, file.mime, file.size as i64, file.width, file.height, now_ms()],
    )?;
    Ok(())
}

/// Loads a file's details if `user` may see it: their own upload, any avatar, or an attachment in a
/// channel they can read.
pub fn file(tx: &Connection, id: &str, user: UserId) -> DbResult<Attachment> {
    let found = tx
        .prepare_cached(
            "SELECT f.id, f.name, f.mime, f.size, f.width, f.height FROM files f
             LEFT JOIN messages m ON m.id = f.message_id
             LEFT JOIN channels c ON c.id = m.channel_id
             WHERE f.id = ?1 AND (
                 f.uploader = ?2
                 OR (c.id IS NOT NULL AND (c.dm_a IS NULL OR c.dm_a = ?2 OR c.dm_b = ?2))
                 OR EXISTS (SELECT 1 FROM users WHERE avatar = f.id))",
        )?
        .query_row(params![id, user], |r| attachment_from(r, 0))
        .optional()?;
    found.map_or_else(|| fail(ErrorCode::NotFound, "That file was deleted."), Ok)
}

pub fn storage_used(tx: &Connection) -> DbResult<u64> {
    Ok(tx.query_row("SELECT coalesce(sum(size), 0) FROM files", [], |r| r.get::<_, i64>(0))? as u64)
}

/// Forgets matching files (avatars in use excepted) and returns their ids for deletion from disk.
fn take_files(tx: &Connection, condition: &str, value: i64) -> DbResult<Vec<String>> {
    let mut stmt = tx.prepare(&format!(
        "DELETE FROM files WHERE {condition}
         AND NOT EXISTS (SELECT 1 FROM users WHERE avatar = files.id) RETURNING id"
    ))?;
    Ok(stmt.query_map([value], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

/// Uploads that never ended up in a message, and replaced avatars.
pub fn take_stale_files(tx: &Connection, older_than_ms: i64) -> DbResult<Vec<String>> {
    take_files(tx, "message_id IS NULL AND created_at < ?1", now_ms() - older_than_ms)
}

pub fn file_ids(tx: &Connection) -> DbResult<std::collections::HashSet<String>> {
    let mut stmt = tx.prepare("SELECT id FROM files")?;
    Ok(stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        (dir, db)
    }

    fn add_user(db: &Db, name: &str) -> Result<UserId, ApiError> {
        db.call_blocking(|tx| {
            create_invite(tx, name, None, false, 60_000)?;
            Ok(register(tx, name, name, name, "x")?.id)
        })
    }

    fn post(channel: ChannelId, author: UserId, nonce: &str, body: &str) -> NewMessage {
        NewMessage {
            channel,
            author,
            nonce: nonce.into(),
            body: body.into(),
            attachments: vec![],
            reply_to: None,
        }
    }

    fn say(db: &Db, channel: ChannelId, author: UserId, body: &str) -> MessageId {
        match db.call_blocking(|tx| send(tx, &post(channel, author, body, body))).unwrap() {
            Sent::New(_, m) => m.id,
            Sent::Duplicate(_) => panic!("unexpected duplicate"),
        }
    }

    #[test]
    fn eleventh_member_is_refused_until_a_seat_frees_up() {
        let (_dir, db) = db();
        let ids: Vec<_> = (0..MAX_MEMBERS).map(|i| add_user(&db, &format!("u{i}")).unwrap()).collect();
        assert_eq!(add_user(&db, "late").unwrap_err().code, ErrorCode::Full);
        db.call_blocking(|tx| remove_user(tx, ids[3])).unwrap();
        let late = add_user(&db, "late").unwrap();
        // The newcomer takes the free seat, and nobody else moves.
        let seats: Vec<_> = db
            .call_blocking(|tx| users(tx))
            .unwrap()
            .iter()
            .filter(|u| !u.removed)
            .map(|u| (u.id, u.seat))
            .collect();
        let expected = (0..10).filter(|i| *i != 3).map(|i| (ids[i], i as u8)).chain([(late, 3)]);
        assert_eq!(seats, expected.collect::<Vec<_>>());
    }

    #[test]
    fn invites_work_once_and_expire() {
        let (_dir, db) = db();
        db.call_blocking(|tx| create_invite(tx, "once", None, false, 60_000)).unwrap();
        db.call_blocking(|tx| register(tx, "once", "a", "a", "x")).unwrap();
        let again = db.call_blocking(|tx| register(tx, "once", "b", "b", "x"));
        assert_eq!(again.unwrap_err().code, ErrorCode::Forbidden);
        db.call_blocking(|tx| create_invite(tx, "old", None, false, -1)).unwrap();
        let expired = db.call_blocking(|tx| register(tx, "old", "c", "c", "x"));
        assert_eq!(expired.unwrap_err().code, ErrorCode::Forbidden);
    }

    #[test]
    fn a_failed_registration_does_not_burn_the_invite() {
        let (_dir, db) = db();
        add_user(&db, "sam").unwrap();
        db.call_blocking(|tx| create_invite(tx, "inv", None, false, 60_000)).unwrap();
        let taken = db.call_blocking(|tx| register(tx, "inv", "SAM", "Sam", "x"));
        assert_eq!(taken.unwrap_err().code, ErrorCode::Conflict);
        db.call_blocking(|tx| register(tx, "inv", "sam2", "Sam", "x")).unwrap();
    }

    #[test]
    fn resending_the_same_nonce_does_not_duplicate() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        let first = say(&db, 1, user, "hello");
        match db.call_blocking(|tx| send(tx, &post(1, user, "hello", "hello"))).unwrap() {
            Sent::Duplicate(m) => assert_eq!(m.id, first),
            Sent::New(..) => panic!("stored twice"),
        }
    }

    #[test]
    fn dms_are_invisible_to_everyone_else() {
        let (_dir, db) = db();
        let [a, b, c] = ["a", "b", "c"].map(|n| add_user(&db, n).unwrap());
        let dm = db.call_blocking(|tx| open_dm(tx, a, b)).unwrap();
        assert_eq!(dm.id, db.call_blocking(|tx| open_dm(tx, b, a)).unwrap().id);
        let secret = say(&db, dm.id, a, "surprise party");

        assert_eq!(db.call_blocking(|tx| channel(tx, dm.id, c)).unwrap_err().code, ErrorCode::NotFound);
        assert!(db.call_blocking(|tx| visible_message(tx, secret, c)).is_err());
        assert!(db.call_blocking(|tx| react(tx, secret, c, "👀", true)).is_err());
        assert!(db.call_blocking(|tx| delete(tx, secret, c, Role::Owner)).is_err());
        assert!(!db.call_blocking(|tx| channels_for(tx, c)).unwrap().iter().any(|x| x.id == dm.id));
        assert!(db.call_blocking(|tx| search(tx, c, "party", None, None)).unwrap().is_empty());
        assert_eq!(db.call_blocking(|tx| search(tx, b, "party", None, None)).unwrap().len(), 1);
    }

    #[test]
    fn dm_files_follow_dm_visibility() {
        let (_dir, db) = db();
        let [a, b, c] = ["a", "b", "c"].map(|n| add_user(&db, n).unwrap());
        let dm = db.call_blocking(|tx| open_dm(tx, a, b)).unwrap();
        let info = Attachment {
            id: "f1".into(),
            name: "x.png".into(),
            mime: "image/png".into(),
            size: 5,
            width: None,
            height: None,
        };
        db.call_blocking(|tx| add_file(tx, a, &info)).unwrap();
        assert!(db.call_blocking(|tx| file(tx, "f1", b)).is_err(), "not sent yet");
        let mut msg = post(dm.id, a, "n", "");
        msg.attachments = vec!["f1".into()];
        db.call_blocking(|tx| send(tx, &msg)).unwrap();
        assert!(db.call_blocking(|tx| file(tx, "f1", b)).is_ok());
        assert!(db.call_blocking(|tx| file(tx, "f1", c)).is_err());
    }

    #[test]
    fn a_message_with_a_missing_file_is_not_stored() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        let mut msg = post(1, user, "n", "look");
        msg.attachments = vec!["nope".into()];
        assert!(db.call_blocking(|tx| send(tx, &msg)).is_err());
        assert!(db.call_blocking(|tx| history(tx, 1, Page::Before(i64::MAX), 50)).unwrap().is_empty());
    }

    #[test]
    fn history_pages_are_ordered_and_complete() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        let ids: Vec<_> = (0..20).map(|i| say(&db, 1, user, &format!("m{i}"))).collect();
        let page = |p| -> Vec<MessageId> {
            db.call_blocking(|tx| history(tx, 1, p, 6)).unwrap().iter().map(|m| m.id).collect()
        };
        assert_eq!(page(Page::Before(i64::MAX)), ids[14..]);
        assert_eq!(page(Page::Before(ids[14])), ids[8..14]);
        assert_eq!(page(Page::After(ids[3])), ids[4..10]);
        assert_eq!(page(Page::Around(ids[10])), ids[7..13]);
    }

    #[test]
    fn search_survives_fts_syntax_and_tracks_edits() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        let id = say(&db, 1, user, "the quick brown fox");
        let hits = |q: &'static str| db.call_blocking(|tx| search(tx, user, q, None, None)).unwrap().len();
        assert_eq!((hits("quick"), hits("bro"), hits("fox quick")), (1, 1, 1));
        for nasty in ["\"", "AND", "fox\" OR \"x", "*", "NEAR(", "-", "body:fox", ""] {
            hits(nasty);
        }
        db.call_blocking(|tx| edit(tx, id, user, "a slow turtle")).unwrap();
        assert_eq!((hits("quick"), hits("turtle")), (0, 1));
    }

    #[test]
    fn deleting_a_message_releases_its_files_and_keeps_replies() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        let original = say(&db, 1, user, "original");
        let mut reply = post(1, user, "r", "reply");
        reply.reply_to = Some(original);
        let Sent::New(_, reply) = db.call_blocking(|tx| send(tx, &reply)).unwrap() else { panic!() };
        assert_eq!(reply.reply.unwrap().body, "original");
        db.call_blocking(|tx| delete(tx, original, user, Role::Member)).unwrap();
        let after = db.call_blocking(|tx| message(tx, reply.id)).unwrap();
        assert_eq!((after.reply_to, after.reply), (Some(original), None));
    }

    #[test]
    fn read_markers_never_go_back() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        assert!(db.call_blocking(|tx| set_read(tx, user, 1, 10)).unwrap());
        assert!(!db.call_blocking(|tx| set_read(tx, user, 1, 5)).unwrap());
        assert_eq!(db.call_blocking(|tx| reads(tx, user)).unwrap()[0].message, 10);
    }

    #[test]
    fn sessions_end_on_password_change_and_removal() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        let who = |t: &'static str| db.call_blocking(|tx| session_user(tx, t)).unwrap();
        db.call_blocking(|tx| {
            create_session(tx, user, "t1")?;
            create_session(tx, user, "t2")
        })
        .unwrap();
        db.call_blocking(|tx| set_password(tx, user, "y", Some("t1"))).unwrap();
        assert_eq!((who("t1"), who("t2")), (Some(user), None));
        db.call_blocking(|tx| remove_user(tx, user)).unwrap();
        assert_eq!(who("t1"), None);
    }

    #[test]
    fn stale_files_are_collected_but_avatars_in_use_are_not() {
        let (_dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        for id in ["old", "face"] {
            let info = Attachment {
                id: id.into(),
                name: id.into(),
                mime: "image/webp".into(),
                size: 1,
                width: None,
                height: None,
            };
            db.call_blocking(|tx| add_file(tx, user, &info)).unwrap();
        }
        db.call_blocking(|tx| update_profile(tx, user, "A", Some("face"))).unwrap();
        assert_eq!(db.call_blocking(|tx| take_stale_files(tx, -1000)).unwrap(), ["old"]);
    }

    #[tokio::test]
    async fn backups_are_complete_databases() {
        let (dir, db) = db();
        let user = add_user(&db, "a").unwrap();
        say(&db, 1, user, "keep me");
        let copy = dir.path().join("copy.db");
        db.backup(copy.clone()).await.unwrap();
        let restored = Db::open(&copy).unwrap();
        assert_eq!(restored.call_blocking(|tx| search(tx, user, "keep", None, None)).unwrap().len(), 1);
    }
}
