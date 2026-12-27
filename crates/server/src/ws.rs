//! One task pair per connected client: a reader that handles requests in order, and a writer.

use std::time::Duration;

use axum::{
    extract::{
        State, WebSocketUpgrade,
        ws::{CloseFrame, Message as Frame, Utf8Bytes, WebSocket, close_code},
    },
    response::Response,
};
use futures_util::{SinkExt, StreamExt, stream::SplitSink};
use juicebox_proto::*;
use rand::Rng;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use crate::{
    App,
    auth::{self, Limiter},
    db::{self, NewMessage, Page, Sent},
    http::Auth,
    hub::{Call, ConnId},
    sfu::Join,
};

/// Clients ping every 10 seconds, so this much silence means the connection is dead.
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
const SEND_TIMEOUT: Duration = Duration::from_secs(20);
const INVITE_TTL_MS: i64 = 7 * 24 * 3600 * 1000;

pub async fn upgrade(State(app): State<App>, auth: Auth, upgrade: WebSocketUpgrade) -> Response {
    upgrade.max_message_size(256 * 1024).on_upgrade(move |socket| async move {
        let registration = app.hub.connect(auth.user, Status::Online);
        let client = Client {
            app: app.clone(),
            conn: registration.id,
            me: auth.user,
            token: auth.token,
            requests: Limiter::new(60, 20.0),
        };
        client.run(socket, registration.queue, registration.close).await;
        app.hub.disconnect(client.conn);
    })
}

struct Client {
    app: App,
    conn: ConnId,
    me: UserId,
    token: String,
    requests: Limiter<()>,
}

type Outcome = Result<Value, ApiError>;

fn ok() -> Outcome {
    Ok(Value::Null)
}

fn to_value(value: impl serde::Serialize) -> Outcome {
    serde_json::to_value(value).map_err(|_| ApiError::new(ErrorCode::Internal, "Something went wrong."))
}

fn invalid<T>(msg: &str) -> Result<T, ApiError> {
    Err(ApiError::new(ErrorCode::BadRequest, msg))
}

impl Client {
    async fn run(
        &self,
        socket: WebSocket,
        queue: mpsc::Receiver<Utf8Bytes>,
        mut close: watch::Receiver<bool>,
    ) {
        let (mut sink, mut stream) = socket.split();
        // This connection is already registered, so anything that changes while the snapshot is
        // being read waits in the queue and is replayed after it. Nothing can fall in between.
        let ready = match self.ready().await {
            Ok(ready) => serde_json::to_string(&ready).expect("events always serialize"),
            Err(error) => return tracing::error!("couldn't build the initial state: {error}"),
        };
        if sink.send(Frame::Text(ready.into())).await.is_err() {
            return;
        }
        let mut writer = tokio::spawn(write_all(sink, queue, close.clone()));
        loop {
            let frame = tokio::select! {
                frame = tokio::time::timeout(IDLE_TIMEOUT, stream.next()) => frame,
                _ = close.wait_for(|closed| *closed) => break,
                _ = &mut writer => return,
            };
            match frame {
                Ok(Some(Ok(Frame::Text(text)))) => self.on_text(&text).await,
                // Replying to pings is handled by the WebSocket library.
                Ok(Some(Ok(Frame::Ping(_) | Frame::Pong(_) | Frame::Binary(_)))) => {}
                Ok(Some(Ok(Frame::Close(_)) | Err(_)) | None) | Err(_) => break,
            }
        }
        // Give the writer a moment to deliver the close frame.
        self.app.hub.disconnect(self.conn);
        if tokio::time::timeout(Duration::from_secs(2), &mut writer).await.is_err() {
            writer.abort();
        }
    }

    async fn ready(&self) -> Result<Event, ApiError> {
        let me = self.me;
        let (server_name, channels, reads) = self
            .app
            .db
            .call(move |tx| Ok((db::server_name(tx)?, db::channels_for(tx, me)?, db::reads(tx, me)?)))
            .await?;
        Ok(Event::Ready {
            protocol: PROTOCOL,
            server_version: env!("CARGO_PKG_VERSION").into(),
            server_name,
            me,
            users: self.app.hub.users(),
            channels,
            reads,
            voice: self.app.hub.voice(),
            max_upload: self.app.config.max_upload(),
            discord: self.app.discord.is_some(),
        })
    }

    async fn on_text(&self, text: &str) {
        #[derive(serde::Deserialize)]
        struct IdOnly {
            id: u32,
        }
        let (id, outcome) = match serde_json::from_str::<ClientFrame>(text) {
            Ok(frame) => {
                let outcome = match self.requests.check(()) {
                    Ok(()) => self.handle(frame.request).await,
                    Err(error) => Err(error),
                };
                (frame.id, outcome)
            }
            // Probably a newer client using something this server doesn't know yet.
            Err(error) => match serde_json::from_str::<IdOnly>(text) {
                Ok(IdOnly { id }) => {
                    tracing::debug!("unreadable request: {error}");
                    (id, invalid("This server doesn't support that. It may need an update."))
                }
                Err(_) => return,
            },
        };
        let (ok, err) = match outcome {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error)),
        };
        self.app.hub.reply(self.conn, &Reply { re: id, ok, err });
    }

    async fn handle(&self, request: Request) -> Outcome {
        let (app, me) = (&self.app, self.me);
        match request {
            Request::Send { channel, nonce, body, attachments, reply_to } => {
                app.messages.check(me)?;
                let body = clean_body(&body)?;
                if body.is_empty() && attachments.is_empty() {
                    return invalid("A message can't be empty.");
                }
                if attachments.len() > MAX_ATTACHMENTS {
                    return invalid("A message can have at most 10 files.");
                }
                if nonce.is_empty() || nonce.len() > 64 {
                    return invalid("Invalid message id.");
                }
                let new = NewMessage { channel, author: me, nonce, body, attachments, reply_to };
                match app.db.call(move |tx| db::send(tx, &new)).await? {
                    Sent::New(channel, message) => {
                        app.hub.to_channel(&channel, &Event::Message { message: message.clone() });
                        to_value(message)
                    }
                    Sent::Duplicate(message) => to_value(message),
                }
            }
            Request::Edit { message, body } => {
                let body = clean_body(&body)?;
                let (channel, message) = app.db.call(move |tx| db::edit(tx, message, me, &body)).await?;
                app.hub.to_channel(&channel, &Event::MessageUpdated { message });
                ok()
            }
            Request::Delete { message } => {
                let (channel, files) = app
                    .db
                    .call(move |tx| {
                        let role = db::user(tx, me)?.role;
                        db::delete(tx, message, me, role)
                    })
                    .await?;
                app.hub.to_channel(&channel, &Event::MessageDeleted { channel: channel.id, message });
                app.delete_files(files).await;
                ok()
            }
            Request::React { message, emoji, on } => {
                let plausible = !emoji.is_empty()
                    && emoji.len() <= 40
                    && !emoji.chars().any(|c| c.is_control() || c.is_whitespace() || c.is_ascii_alphabetic());
                if !plausible {
                    return invalid("That isn't an emoji.");
                }
                let (channel, message) =
                    app.db.call(move |tx| db::react(tx, message, me, &emoji, on)).await?;
                app.hub.to_channel(&channel, &Event::MessageUpdated { message });
                ok()
            }
            Request::History { channel, before, after, around, limit } => {
                let limit = limit.unwrap_or(50).clamp(1, 100);
                let page = match (before, after, around) {
                    (_, _, Some(id)) => Page::Around(id),
                    (_, Some(id), _) => Page::After(id),
                    (before, None, None) => Page::Before(before.unwrap_or(MessageId::MAX)),
                };
                let messages = app
                    .db
                    .call(move |tx| {
                        db::channel(tx, channel, me)?;
                        db::history(tx, channel, page, limit)
                    })
                    .await?;
                to_value(messages)
            }
            Request::Search { query, channel, before } => {
                let query: String = query.chars().take(200).collect();
                to_value(app.db.call(move |tx| db::search(tx, me, &query, channel, before)).await?)
            }
            Request::Typing { channel } => {
                let channel = app.db.call(move |tx| db::channel(tx, channel, me)).await?;
                app.hub.to_channel(&channel, &Event::Typing { channel: channel.id, user: me });
                ok()
            }
            Request::Ack { channel, message } => {
                let moved = app
                    .db
                    .call(move |tx| {
                        db::channel(tx, channel, me)?;
                        db::set_read(tx, me, channel, message)
                    })
                    .await?;
                if moved {
                    app.hub.to_user(me, &Event::Read { channel, message });
                }
                ok()
            }
            Request::SetStatus { status } => {
                // "Offline" would mean appearing offline, which isn't a feature (yet).
                app.hub.set_status(self.conn, if status == Status::Offline { Status::Idle } else { status });
                ok()
            }
            Request::OpenDm { user } => {
                let channel = app.db.call(move |tx| db::open_dm(tx, me, user)).await?;
                app.hub.to_channel(&channel, &Event::Channel { channel: channel.clone() });
                to_value(channel)
            }

            Request::CreateChannel { name, kind } => {
                let name = auth::clean_line(&name, 40, "The channel name")?;
                if kind == ChannelKind::Dm {
                    return invalid("Pick text or voice.");
                }
                let channel = self.as_admin(move |tx, _| db::create_channel(tx, &name, kind)).await?;
                app.hub.to_all(&Event::Channel { channel: channel.clone() });
                to_value(channel)
            }
            Request::UpdateChannel { channel, name, topic } => {
                let name = auth::clean_line(&name, 40, "The channel name")?;
                let topic = if topic.trim().is_empty() {
                    String::new()
                } else {
                    auth::clean_line(&topic, 200, "The topic")?
                };
                let channel =
                    self.as_admin(move |tx, _| db::update_channel(tx, channel, &name, &topic)).await?;
                app.hub.to_all(&Event::Channel { channel });
                ok()
            }
            Request::ReorderChannels { order } => {
                if order.len() > 100 {
                    return invalid("Too many channels.");
                }
                for channel in self.as_admin(move |tx, _| db::reorder_channels(tx, &order)).await? {
                    app.hub.to_all(&Event::Channel { channel });
                }
                ok()
            }
            Request::DeleteChannel { channel } => {
                let files = self.as_admin(move |tx, _| db::delete_channel(tx, channel)).await?;
                self.end_calls(|call| call.member.channel == channel);
                app.hub.to_all(&Event::ChannelDeleted { channel });
                app.delete_files(files).await;
                ok()
            }
            Request::RenameServer { name } => {
                let name = auth::clean_line(&name, 40, "The server name")?;
                let new = name.clone();
                self.as_admin(move |tx, _| db::set_server_name(tx, &new)).await?;
                app.hub.to_all(&Event::ServerRenamed { name });
                ok()
            }
            Request::CreateInvite => {
                let code = auth::random_code(12);
                to_value(
                    self.as_admin(move |tx, _| db::create_invite(tx, &code, Some(me), false, INVITE_TTL_MS))
                        .await?,
                )
            }
            Request::ListInvites => to_value(self.as_admin(|tx, _| db::invites(tx)).await?),
            Request::RevokeInvite { code } => {
                self.as_admin(move |tx, _| db::revoke_invite(tx, &code)).await?;
                ok()
            }
            Request::RemoveMember { user } => {
                let removed = self
                    .as_admin(move |tx, role| {
                        outranks(tx, role, user)?;
                        db::remove_user(tx, user)
                    })
                    .await?;
                self.end_calls(|call| call.member.user == user);
                app.hub.close_user(user, None);
                app.hub.update_user(removed);
                ok()
            }
            Request::SetRole { user, role } => {
                let changed = self
                    .as_admin(move |tx, my_role| {
                        if my_role != Role::Owner || role == Role::Owner || user == me {
                            return Err(ApiError::new(
                                ErrorCode::Forbidden,
                                "Only the owner can change roles.",
                            )
                            .into());
                        }
                        db::set_role(tx, user, role)
                    })
                    .await?;
                app.hub.update_user(changed);
                ok()
            }
            Request::ResetPassword { .. } | Request::ChangePassword { .. } if app.discord.is_some() => {
                invalid("People sign in with Discord here, so there are no passwords.")
            }
            Request::ResetPassword { user } => {
                let password = auth::random_code(12);
                let hash = auth::hash_password(password.clone()).await?;
                self.as_admin(move |tx, role| {
                    outranks(tx, role, user)?;
                    db::set_password(tx, user, &hash, None)
                })
                .await?;
                app.hub.close_user(user, None);
                Ok(json!({ "password": password }))
            }
            Request::UpdateProfile { name, avatar } => {
                let name = auth::clean_line(&name, 32, "Your name")?;
                let user =
                    app.db.call(move |tx| db::update_profile(tx, me, &name, avatar.as_deref())).await?;
                app.hub.update_user(user);
                ok()
            }
            Request::ChangePassword { old, new } => {
                auth::check_password(&new)?;
                app.password_changes.check(me)?;
                let current = app.db.call(move |tx| db::pass_hash(tx, me)).await?;
                if !auth::verify_password(old, Some(current)).await? {
                    return Err(ApiError::new(ErrorCode::Forbidden, "Your current password is wrong."));
                }
                let hash = auth::hash_password(new).await?;
                let token = self.token.clone();
                app.db.call(move |tx| db::set_password(tx, me, &hash, Some(&token))).await?;
                app.hub.close_user(me, Some(self.conn));
                ok()
            }

            Request::VoiceJoin { channel, sdp, host, layout, muted, deafened, streaming } => {
                let target = app.db.call(move |tx| db::channel(tx, channel, me)).await?;
                if target.kind != ChannelKind::Voice {
                    return invalid("That isn't a voice channel.");
                }
                let Ok(host) = host.parse() else { return invalid("Invalid server address.") };
                // Kept below 2^53 so it survives JavaScript's number type.
                let session = rand::rng().random_range(1..1u64 << 53);
                let member = VoiceMember { user: me, channel, muted, deafened, streaming };
                // Registered before the relay knows it, so that no notice can arrive unannounced.
                for replaced in app.hub.start_call(Call { session, conn: self.conn, member }) {
                    app.media.leave(replaced);
                }
                let join = Join { session, user: me, channel, sdp, host, layout, muted, deafened, streaming };
                match app.media.join(join).await {
                    Ok(sdp) => Ok(json!({ "session": session, "sdp": sdp })),
                    Err(error) => {
                        app.hub.drop_call(session);
                        Err(error)
                    }
                }
            }
            Request::VoiceResume { session } => {
                if !app.hub.resume_call(me, session, self.conn) {
                    return Err(ApiError::new(ErrorCode::NotFound, "That call has ended."));
                }
                app.media.repeat_slots(session);
                ok()
            }
            Request::VoiceLeave => {
                if let Some(call) = self.my_call() {
                    app.hub.drop_call(call.session);
                    app.media.leave(call.session);
                }
                ok()
            }
            Request::VoiceFlags { muted, deafened } => {
                let call = self.require_call()?;
                app.media.set_flags(call.session, muted, deafened);
                app.hub.update_call(call.session, |m| (m.muted, m.deafened) = (muted, deafened));
                ok()
            }
            Request::SetStreaming { on } => {
                let call = self.require_call()?;
                app.media.set_streaming(call.session, on);
                app.hub.update_call(call.session, |m| m.streaming = on);
                ok()
            }
            Request::Watch { user, on } => {
                app.media.watch(self.require_call()?.session, user, on);
                ok()
            }
        }
    }

    /// The call this connection is in. Another device's call is off limits.
    fn my_call(&self) -> Option<Call> {
        self.app.hub.call_of(self.me).filter(|call| call.conn == self.conn)
    }

    fn require_call(&self) -> Result<Call, ApiError> {
        self.my_call().ok_or_else(|| ApiError::new(ErrorCode::NotFound, "You're not in a call."))
    }

    fn end_calls(&self, which: impl Fn(&Call) -> bool) {
        for session in self.app.hub.end_calls(VoiceEnd::Closed, which) {
            self.app.media.leave(session);
        }
    }

    /// Runs `work` only if this user is an admin or the owner right now, checked in the same
    /// transaction as the work itself.
    async fn as_admin<T: Send + 'static>(
        &self,
        work: impl FnOnce(&rusqlite::Transaction, Role) -> db::DbResult<T> + Send + 'static,
    ) -> Result<T, ApiError> {
        let me = self.me;
        self.app
            .db
            .call(move |tx| {
                let user = db::user(tx, me)?;
                if user.removed || user.role < Role::Admin {
                    return Err(ApiError::new(ErrorCode::Forbidden, "Only admins can do that.").into());
                }
                work(tx, user.role)
            })
            .await
    }
}

fn outranks(tx: &rusqlite::Transaction, mine: Role, target: UserId) -> db::DbResult<()> {
    if db::user(tx, target)?.role >= mine {
        return Err(
            ApiError::new(ErrorCode::Forbidden, "You can only do that to people with a lower role.").into()
        );
    }
    Ok(())
}

fn clean_body(body: &str) -> Result<String, ApiError> {
    let body = body.trim_end().trim_start_matches(['\n', '\r']);
    if body.chars().count() > MAX_BODY {
        return invalid("That message is too long. The limit is 4000 characters.");
    }
    Ok(body.replace('\0', ""))
}

async fn write_all(
    mut sink: SplitSink<WebSocket, Frame>,
    mut queue: mpsc::Receiver<Utf8Bytes>,
    mut close: watch::Receiver<bool>,
) {
    loop {
        let next = tokio::select! {
            biased;
            _ = close.wait_for(|closed| *closed) => None,
            text = queue.recv() => text,
        };
        let Some(text) = next else { break };
        match tokio::time::timeout(SEND_TIMEOUT, sink.send(Frame::Text(text))).await {
            Ok(Ok(())) => {}
            _ => return,
        }
    }
    let frame = CloseFrame { code: close_code::RESTART, reason: Utf8Bytes::from_static("reconnect") };
    let _ = tokio::time::timeout(Duration::from_secs(1), sink.send(Frame::Close(Some(frame)))).await;
}
