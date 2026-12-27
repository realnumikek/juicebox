//! Live state: who is connected, who is in which call, and getting events to the right people.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

use axum::extract::ws::Utf8Bytes;
use juicebox_proto::*;
use tokio::sync::{mpsc, watch};

use crate::sfu::Notice;

pub type ConnId = u64;

/// Events a client may fall behind by before it is disconnected. It then reconnects and gets a
/// fresh snapshot, which beats buffering without limit for a dead connection.
const QUEUE: usize = 512;

#[derive(Default)]
struct Inner {
    next_conn: ConnId,
    conns: HashMap<ConnId, Conn>,
    /// Everyone who ever joined, kept in step with the database.
    users: HashMap<UserId, User>,
    /// In joining order.
    calls: Vec<Call>,
}

struct Conn {
    user: UserId,
    status: Status,
    queue: mpsc::Sender<Utf8Bytes>,
    close: watch::Sender<bool>,
}

#[derive(Debug, Clone)]
pub struct Call {
    pub session: u64,
    pub conn: ConnId,
    pub member: VoiceMember,
}

pub struct Registration {
    pub id: ConnId,
    pub queue: mpsc::Receiver<Utf8Bytes>,
    /// Turns true when the server wants this connection gone.
    pub close: watch::Receiver<bool>,
}

#[derive(Default, Clone)]
pub struct Hub(Arc<Mutex<Inner>>);

fn encode(event: &Event) -> Utf8Bytes {
    serde_json::to_string(event).expect("events always serialize").into()
}

impl Inner {
    fn post(&mut self, conn: ConnId, text: Utf8Bytes) {
        if let Some(target) = self.conns.get(&conn)
            && target.queue.try_send(text).is_err()
        {
            tracing::info!(user = target.user, "disconnecting a client that fell too far behind");
            let _ = target.close.send(true);
        }
    }

    /// Sends to every connection whose user passes `filter`, serializing only once.
    fn broadcast(&mut self, event: &Event, filter: impl Fn(UserId) -> bool) {
        let targets: Vec<ConnId> =
            self.conns.iter().filter(|(_, c)| filter(c.user)).map(|(id, _)| *id).collect();
        if targets.is_empty() {
            return;
        }
        let text = encode(event);
        for conn in targets {
            self.post(conn, text.clone());
        }
    }

    fn status(&self, user: UserId) -> Status {
        let mut statuses = self.conns.values().filter(|c| c.user == user).map(|c| c.status);
        let Some(first) = statuses.next() else { return Status::Offline };
        // With several devices, "do not disturb" wins, then the most active one.
        statuses.fold(first, |best, next| match (best, next) {
            (Status::Dnd, _) | (_, Status::Dnd) => Status::Dnd,
            (Status::Online, _) | (_, Status::Online) => Status::Online,
            _ => Status::Idle,
        })
    }

    fn refresh_status(&mut self, id: UserId) {
        let status = self.status(id);
        let Some(user) = self.users.get_mut(&id) else { return };
        if user.status != status {
            user.status = status;
            let event = Event::User { user: user.clone() };
            self.broadcast(&event, |_| true);
        }
    }

    fn voice(&self) -> Vec<VoiceMember> {
        self.calls.iter().map(|c| c.member.clone()).collect()
    }

    fn broadcast_voice(&mut self) {
        let event = Event::Voice { members: self.voice() };
        self.broadcast(&event, |_| true);
    }

    fn end_calls(&mut self, reason: VoiceEnd, which: impl Fn(&Call) -> bool) -> Vec<u64> {
        let (ended, kept): (Vec<_>, Vec<_>) = self.calls.drain(..).partition(|c| which(c));
        self.calls = kept;
        for call in &ended {
            self.post(call.conn, encode(&Event::VoiceEnded { session: call.session, reason }));
        }
        if !ended.is_empty() {
            self.broadcast_voice();
        }
        ended.into_iter().map(|c| c.session).collect()
    }
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // ---- connections ---------------------------------------------------------------------

    pub fn connect(&self, user: UserId, status: Status) -> Registration {
        let (queue_tx, queue) = mpsc::channel(QUEUE);
        let (close_tx, close) = watch::channel(false);
        let mut inner = self.lock();
        inner.next_conn += 1;
        let id = inner.next_conn;
        inner.conns.insert(id, Conn { user, status, queue: queue_tx, close: close_tx });
        inner.refresh_status(user);
        Registration { id, queue, close }
    }

    /// Any call stays up: the media connection is separate, and a brief network change shouldn't
    /// hang up on someone. The relay ends it when the audio itself goes quiet.
    pub fn disconnect(&self, conn: ConnId) {
        let mut inner = self.lock();
        if let Some(gone) = inner.conns.remove(&conn) {
            inner.refresh_status(gone.user);
        }
    }

    pub fn close_user(&self, user: UserId, except: Option<ConnId>) {
        for (id, conn) in &self.lock().conns {
            if conn.user == user && Some(*id) != except {
                let _ = conn.close.send(true);
            }
        }
    }

    pub fn close_all(&self) {
        for conn in self.lock().conns.values() {
            let _ = conn.close.send(true);
        }
    }

    pub fn set_status(&self, conn: ConnId, status: Status) {
        let mut inner = self.lock();
        if let Some(target) = inner.conns.get_mut(&conn) {
            target.status = status;
            let user = target.user;
            inner.refresh_status(user);
        }
    }

    pub fn reply(&self, conn: ConnId, reply: &Reply) {
        let text = serde_json::to_string(reply).expect("replies always serialize");
        self.lock().post(conn, text.into());
    }

    // ---- events --------------------------------------------------------------------------

    pub fn to_all(&self, event: &Event) {
        self.lock().broadcast(event, |_| true);
    }

    pub fn to_user(&self, user: UserId, event: &Event) {
        self.lock().broadcast(event, |u| u == user);
    }

    /// Reaches exactly the people who can see `channel`.
    pub fn to_channel(&self, channel: &Channel, event: &Event) {
        let dm = channel.kind == ChannelKind::Dm;
        self.lock().broadcast(event, |user| !dm || channel.members.contains(&user));
    }

    // ---- users ---------------------------------------------------------------------------

    pub fn load_users(&self, users: Vec<User>) {
        self.lock().users = users.into_iter().map(|u| (u.id, u)).collect();
    }

    pub fn users(&self) -> Vec<User> {
        let mut users: Vec<User> = self.lock().users.values().cloned().collect();
        users.sort_by_key(|u| u.id);
        users
    }

    /// Stores a changed user and tells everyone. The database doesn't know the live status, so
    /// that is filled in here.
    pub fn update_user(&self, mut user: User) {
        let mut inner = self.lock();
        user.status = inner.status(user.id);
        inner.users.insert(user.id, user.clone());
        inner.broadcast(&Event::User { user }, |_| true);
    }

    // ---- calls ---------------------------------------------------------------------------

    pub fn voice(&self) -> Vec<VoiceMember> {
        self.lock().voice()
    }

    pub fn call_of(&self, user: UserId) -> Option<Call> {
        self.lock().calls.iter().find(|c| c.member.user == user).cloned()
    }

    /// Registers a call, replacing the user's previous one. Returns sessions the relay should drop.
    pub fn start_call(&self, call: Call) -> Vec<u64> {
        let mut inner = self.lock();
        let (user, conn) = (call.member.user, call.conn);
        // Switching channels on the same device isn't news to that device.
        let elsewhere =
            inner.end_calls(VoiceEnd::JoinedElsewhere, |c| c.member.user == user && c.conn != conn);
        let mut replaced = elsewhere;
        inner.calls.retain(|c| {
            let same = c.member.user == user;
            if same {
                replaced.push(c.session);
            }
            !same
        });
        inner.calls.push(call);
        inner.broadcast_voice();
        replaced
    }

    /// Hands a running call to a new connection of the same user.
    pub fn resume_call(&self, user: UserId, session: u64, conn: ConnId) -> bool {
        let mut inner = self.lock();
        let call = inner.calls.iter_mut().find(|c| c.session == session && c.member.user == user);
        call.map(|c| c.conn = conn).is_some()
    }

    pub fn update_call(&self, session: u64, change: impl FnOnce(&mut VoiceMember)) {
        let mut inner = self.lock();
        let Some(call) = inner.calls.iter_mut().find(|c| c.session == session) else { return };
        let before = call.member.clone();
        change(&mut call.member);
        if call.member != before {
            inner.broadcast_voice();
        }
    }

    /// Removes a call without telling its owner, who asked for it.
    pub fn drop_call(&self, session: u64) {
        let mut inner = self.lock();
        let before = inner.calls.len();
        inner.calls.retain(|c| c.session != session);
        if inner.calls.len() != before {
            inner.broadcast_voice();
        }
    }

    /// Ends matching calls and returns their sessions so the relay can drop them too.
    pub fn end_calls(&self, reason: VoiceEnd, which: impl Fn(&Call) -> bool) -> Vec<u64> {
        self.lock().end_calls(reason, which)
    }

    /// Passes a message from the relay on to the client it concerns.
    pub fn relay_notice(&self, session: u64, notice: Notice) {
        let mut inner = self.lock();
        let event = match notice {
            Notice::Slots(slots) => Event::VoiceSlots { session, slots },
            Notice::Bitrate(max_bps) => Event::StreamBitrate { session, max_bps },
            Notice::Paused { user, paused } => Event::StreamPaused { session, user, paused },
            Notice::Ended(reason) => {
                inner.end_calls(reason, |c| c.session == session);
                return;
            }
        };
        if let Some(conn) = inner.calls.iter().find(|c| c.session == session).map(|c| c.conn) {
            inner.post(conn, encode(&event));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> Hub {
        let hub = Hub::default();
        let user = |id| User {
            id,
            username: format!("u{id}"),
            name: format!("U{id}"),
            role: Role::Member,
            avatar: None,
            status: Status::Offline,
            seat: id as u8,
            removed: false,
        };
        hub.load_users(vec![user(1), user(2), user(3)]);
        hub
    }

    fn call(user: UserId, session: u64, conn: ConnId) -> Call {
        let member = VoiceMember { user, channel: 5, muted: false, deafened: false, streaming: false };
        Call { session, conn, member }
    }

    fn drain(registration: &mut Registration) -> Vec<Event> {
        std::iter::from_fn(|| registration.queue.try_recv().ok())
            .map(|text| serde_json::from_str(&text).unwrap())
            .collect()
    }

    #[test]
    fn status_combines_devices_and_only_changes_are_announced() {
        let hub = hub();
        let mut observer = hub.connect(1, Status::Online);
        let laptop = hub.connect(2, Status::Idle);
        drain(&mut observer);
        let desktop = hub.connect(2, Status::Online);
        assert!(matches!(&drain(&mut observer)[..], [Event::User { user }] if user.status == Status::Online));
        hub.disconnect(laptop.id);
        assert!(drain(&mut observer).is_empty());
        hub.disconnect(desktop.id);
        assert!(
            matches!(&drain(&mut observer)[..], [Event::User { user }] if user.status == Status::Offline)
        );
    }

    #[test]
    fn dm_events_reach_only_the_two_people() {
        let hub = hub();
        let mut conns: Vec<_> = (1..=3).map(|u| hub.connect(u, Status::Online)).collect();
        conns.iter_mut().for_each(|c| drop(drain(c)));
        let dm = Channel {
            id: 9,
            kind: ChannelKind::Dm,
            name: String::new(),
            topic: String::new(),
            position: 0,
            members: vec![1, 3],
            last_message: 0,
        };
        hub.to_channel(&dm, &Event::Typing { channel: 9, user: 1 });
        let got: Vec<usize> = conns.iter_mut().map(|c| drain(c).len()).collect();
        assert_eq!(got, [1, 0, 1]);
    }

    #[test]
    fn a_stalled_client_is_cut_off_without_affecting_others() {
        let hub = hub();
        let stalled = hub.connect(1, Status::Online);
        let mut healthy = hub.connect(2, Status::Online);
        for _ in 0..QUEUE + 10 {
            hub.to_all(&Event::Typing { channel: 1, user: 3 });
            drain(&mut healthy);
        }
        assert!(*stalled.close.borrow());
        assert!(!*healthy.close.borrow());
    }

    #[test]
    fn joining_from_a_second_device_ends_the_first_call() {
        let hub = hub();
        let mut first = hub.connect(1, Status::Online);
        let second = hub.connect(1, Status::Online);
        hub.start_call(call(1, 100, first.id));
        drain(&mut first);
        assert_eq!(hub.start_call(call(1, 200, second.id)), [100]);
        assert!(
            drain(&mut first)
                .iter()
                .any(|e| matches!(e, Event::VoiceEnded { session: 100, reason: VoiceEnd::JoinedElsewhere }))
        );
        assert_eq!(hub.call_of(1).unwrap().session, 200);
        // Switching channels on one device replaces the call quietly.
        assert_eq!(hub.start_call(call(1, 300, second.id)), [200]);
        assert_eq!(hub.voice().len(), 1);
    }

    #[test]
    fn a_call_survives_a_websocket_reconnect() {
        let hub = hub();
        let old = hub.connect(1, Status::Online);
        hub.start_call(call(1, 100, old.id));
        hub.disconnect(old.id);
        let mut new = hub.connect(1, Status::Online);
        assert!(!hub.resume_call(2, 100, new.id), "someone else's session");
        assert!(hub.resume_call(1, 100, new.id));
        drain(&mut new);
        hub.relay_notice(100, Notice::Bitrate(5));
        assert!(matches!(drain(&mut new)[..], [Event::StreamBitrate { session: 100, max_bps: 5 }]));
    }
}
