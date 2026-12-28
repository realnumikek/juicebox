//! Wire types shared by the Juicebox server and client.
//!
//! Everything is JSON over one WebSocket. Unknown fields are ignored on both sides, so a newer
//! server can add fields without breaking older clients. Bump [`PROTOCOL`] only for changes an
//! old client could not survive.

use serde::{Deserialize, Serialize};

pub mod discord;
mod link;
pub use link::{JoinLink, LinkError};

/// Incremented on incompatible protocol changes only.
pub const PROTOCOL: u32 = 1;
/// Hard cap on active members. Voice relies on it: every media slot is negotiated up front.
pub const MAX_MEMBERS: usize = 10;
/// Screen shares one person can watch at once.
pub const MAX_WATCHED: usize = 4;
/// TCP (chat, files) and UDP (voice, video) both use this port number.
pub const DEFAULT_PORT: u16 = 7700;
/// Longest message body, in characters.
pub const MAX_BODY: usize = 4000;
/// Most files on a single message.
pub const MAX_ATTACHMENTS: usize = 10;

pub type UserId = i64;
pub type ChannelId = i64;
pub type MessageId = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Member,
    Admin,
    Owner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Online,
    Idle,
    Dnd,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub name: String,
    pub role: Role,
    pub avatar: Option<String>,
    pub status: Status,
    /// 0 to 9. Decides the person's place and colour, and never changes while they are a member.
    #[serde(default)]
    pub seat: u8,
    /// Removed members stay listed so their old messages still have an author.
    #[serde(default)]
    pub removed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Text,
    Voice,
    Dm,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    pub kind: ChannelKind,
    pub name: String,
    #[serde(default)]
    pub topic: String,
    pub position: i64,
    /// The two participants of a DM; empty for shared channels.
    #[serde(default)]
    pub members: Vec<UserId>,
    /// Newest message id, or 0. Compared with the read marker to show unread channels.
    #[serde(default)]
    pub last_message: MessageId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    pub users: Vec<UserId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplyPreview {
    pub id: MessageId,
    pub author: UserId,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub channel: ChannelId,
    pub author: UserId,
    pub body: String,
    /// Milliseconds since the Unix epoch.
    pub created_at: i64,
    pub edited_at: Option<i64>,
    /// Set when this is a reply. `reply` is `None` if the original was deleted.
    pub reply_to: Option<MessageId>,
    pub reply: Option<ReplyPreview>,
    pub attachments: Vec<Attachment>,
    pub reactions: Vec<Reaction>,
    /// Client-chosen id that makes sending idempotent across reconnects.
    pub nonce: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Invite {
    pub code: String,
    pub created_by: Option<UserId>,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceMember {
    pub user: UserId,
    pub channel: ChannelId,
    pub muted: bool,
    pub deafened: bool,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadMarker {
    pub channel: ChannelId,
    pub message: MessageId,
}

/// Which SDP m-line plays which role. The client creates them all when it joins, so people coming
/// and going never requires another offer/answer round.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceLayout {
    pub mic: String,
    pub screen: String,
    pub screen_audio: String,
    /// Receive-only audio lines, one per possible other participant.
    pub mics: Vec<String>,
    /// Receive-only video lines, one per stream that can be watched at once.
    pub screens: Vec<String>,
    /// Receive-only audio lines paired by index with `screens`.
    pub screen_audios: Vec<String>,
}

/// Client to server, wrapped in [`ClientFrame`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Send {
        channel: ChannelId,
        nonce: String,
        body: String,
        #[serde(default)]
        attachments: Vec<String>,
        #[serde(default)]
        reply_to: Option<MessageId>,
    },
    Edit {
        message: MessageId,
        body: String,
    },
    Delete {
        message: MessageId,
    },
    React {
        message: MessageId,
        emoji: String,
        on: bool,
    },
    History {
        channel: ChannelId,
        #[serde(default)]
        before: Option<MessageId>,
        #[serde(default)]
        after: Option<MessageId>,
        #[serde(default)]
        around: Option<MessageId>,
        #[serde(default)]
        limit: Option<u32>,
    },
    Search {
        query: String,
        #[serde(default)]
        channel: Option<ChannelId>,
        #[serde(default)]
        before: Option<MessageId>,
    },
    Typing {
        channel: ChannelId,
    },
    Ack {
        channel: ChannelId,
        message: MessageId,
    },
    SetStatus {
        status: Status,
    },
    OpenDm {
        user: UserId,
    },
    CreateChannel {
        name: String,
        kind: ChannelKind,
    },
    UpdateChannel {
        channel: ChannelId,
        name: String,
        #[serde(default)]
        topic: String,
    },
    ReorderChannels {
        order: Vec<ChannelId>,
    },
    DeleteChannel {
        channel: ChannelId,
    },
    RenameServer {
        name: String,
    },
    CreateInvite,
    ListInvites,
    RevokeInvite {
        code: String,
    },
    RemoveMember {
        user: UserId,
    },
    SetRole {
        user: UserId,
        role: Role,
    },
    ResetPassword {
        user: UserId,
    },
    UpdateProfile {
        name: String,
        avatar: Option<String>,
    },
    ChangePassword {
        old: String,
        new: String,
    },
    VoiceJoin {
        channel: ChannelId,
        sdp: String,
        /// The server address this client reached over TCP. Media is sent to the same address,
        /// so the server never has to know its own public IP.
        host: String,
        layout: VoiceLayout,
        #[serde(default)]
        muted: bool,
        #[serde(default)]
        deafened: bool,
        /// Already sharing, which happens when rejoining after a dropped connection. Said here so that
        /// viewers never see a moment that looks like "stopped sharing".
        #[serde(default)]
        streaming: bool,
    },
    /// Reclaims a call after the WebSocket dropped and came back while audio kept flowing.
    VoiceResume {
        session: u64,
    },
    VoiceLeave,
    VoiceFlags {
        muted: bool,
        deafened: bool,
    },
    SetStreaming {
        on: bool,
    },
    /// Asks for someone's shared screen. Also valid before they start sharing.
    Watch {
        user: UserId,
        on: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientFrame {
    /// Echoed back in the matching [`Reply`].
    pub id: u32,
    #[serde(flatten)]
    pub request: Request,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict,
    /// All seats, or the server's storage, are used up.
    Full,
    TooLarge,
    RateLimited,
    Internal,
}

/// An error that is safe to show to the person using the app.
#[derive(Debug, Clone, Serialize, Deserialize, thiserror::Error)]
#[error("{msg}")]
pub struct ApiError {
    pub code: ErrorCode,
    pub msg: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, msg: impl Into<String>) -> Self {
        Self { code, msg: msg.into() }
    }
}

/// Answer to one [`ClientFrame`]. Exactly one of `ok` and `err` is set.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    pub re: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<ApiError>,
}

/// Server to client, unprompted.
///
/// State events carry the whole new state rather than a delta wherever it is small. That makes them
/// idempotent, so a client can never drift out of sync.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum Event {
    /// Always the first event on a connection: the complete current state.
    Ready {
        protocol: u32,
        server_version: String,
        server_name: String,
        me: UserId,
        users: Vec<User>,
        channels: Vec<Channel>,
        reads: Vec<ReadMarker>,
        voice: Vec<VoiceMember>,
        max_upload: u64,
        /// People sign in with Discord here, so passwords don't exist.
        #[serde(default)]
        discord: bool,
    },
    ServerRenamed {
        name: String,
    },
    Message {
        message: Message,
    },
    MessageUpdated {
        message: Message,
    },
    MessageDeleted {
        channel: ChannelId,
        message: MessageId,
    },
    Typing {
        channel: ChannelId,
        user: UserId,
    },
    /// This user's read marker moved, possibly on another device.
    Read {
        channel: ChannelId,
        message: MessageId,
    },
    User {
        user: User,
    },
    Channel {
        channel: Channel,
    },
    ChannelDeleted {
        channel: ChannelId,
    },
    /// Everyone currently in a voice channel.
    Voice {
        members: Vec<VoiceMember>,
    },
    /// Who is playing on which of this client's receive lines.
    VoiceSlots {
        session: u64,
        slots: Vec<Slot>,
    },
    /// Upper bound for this client's screen-share bitrate, set by its slowest viewer.
    StreamBitrate {
        session: u64,
        max_bps: u64,
    },
    /// The viewer's connection cannot sustain this stream, so video is on hold (or back on).
    StreamPaused {
        session: u64,
        user: UserId,
        paused: bool,
    },
    /// The call ended on the server's side.
    VoiceEnded {
        session: u64,
        reason: VoiceEnd,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEnd {
    /// No media traffic for a while. The client should rejoin.
    ConnectionLost,
    /// The same account joined from another device.
    JoinedElsewhere,
    /// The channel was deleted or the member removed.
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub mid: String,
    pub user: UserId,
    pub kind: SlotKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    Mic,
    Screen,
    ScreenAudio,
}

/// `GET /api/info`, readable without signing in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    /// Id of the Discord application to sign in with. `None` means usernames and passwords.
    #[serde(default)]
    pub discord: Option<String>,
    /// Whoever is on a certain Discord server gets in without an invite.
    #[serde(default)]
    pub discord_members: bool,
}

/// `GET /api/update`: the newest app that the server has for its members, or `null`. The installer itself
/// is at `/api/update/file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppUpdate {
    /// Only a hint. What counts is the version inside the signature.
    pub version: String,
    /// Made with a key that the server doesn't have, so it can pass updates on but not make any.
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterBody {
    pub invite: String,
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginBody {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub token: String,
    pub user: UserId,
    #[serde(default)]
    pub username: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_frame_is_flat_json() {
        let text = r#"{"id":7,"op":"send","channel":3,"nonce":"a","body":"hi","future_field":1}"#;
        let frame: ClientFrame = serde_json::from_str(text).unwrap();
        assert_eq!(frame.id, 7);
        match frame.request {
            Request::Send { channel, body, attachments, reply_to, .. } => {
                assert_eq!((channel, body.as_str()), (3, "hi"));
                assert!(attachments.is_empty() && reply_to.is_none());
            }
            other => panic!("wrong request: {other:?}"),
        }
    }

    #[test]
    fn unit_requests_need_only_an_op() {
        let frame: ClientFrame = serde_json::from_str(r#"{"id":1,"op":"voice_leave"}"#).unwrap();
        assert!(matches!(frame.request, Request::VoiceLeave));
    }

    #[test]
    fn roles_are_ordered_by_power() {
        assert!(Role::Owner > Role::Admin && Role::Admin > Role::Member);
    }
}
