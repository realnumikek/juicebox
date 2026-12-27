//! The voice and screen-share relay.
//!
//! Each participant has one WebRTC connection to the server, which forwards audio and video without
//! decoding it. This type never touches a socket or a clock: packets, commands and the current time
//! go in, packets and notices come out. That is what lets the tests run whole calls over simulated
//! bad networks in milliseconds.

use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use juicebox_proto::{ApiError, ChannelId, ErrorCode, Slot, SlotKind, UserId, VoiceEnd, VoiceLayout};
use str0m::{
    Candidate, Event, Input, Output, Rtc,
    bwe::{Bitrate, BweKind},
    change::SdpOffer,
    media::{KeyframeRequestKind, MediaData, MediaKind, MediaTime, Mid},
    net::{Protocol, Receive},
};

/// Below this, a shared screen is not worth looking at.
pub const MIN_STREAM_BPS: u64 = 1_000_000;
pub const MAX_STREAM_BPS: u64 = 12_000_000;
const INITIAL_ESTIMATE_BPS: u64 = 3_000_000;
/// Set aside per other participant when dividing a viewer's bandwidth between streams.
const VOICE_BPS: u64 = 80_000;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Browsers send connectivity checks every few seconds, so this much silence means they are gone.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_secs(1);
const KEYFRAME_RETRY: Duration = Duration::from_millis(700);
/// How long a connection must stay bad (or good) before a stream is paused (or resumed).
const PAUSE_AFTER: Duration = Duration::from_secs(4);
const RESUME_AFTER: Duration = Duration::from_secs(3);

pub struct Join {
    pub session: u64,
    pub user: UserId,
    pub channel: ChannelId,
    pub sdp: String,
    /// The server's address as this client sees it.
    pub host: IpAddr,
    pub layout: VoiceLayout,
    pub muted: bool,
    pub deafened: bool,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Slots(Vec<Slot>),
    Bitrate(u64),
    Paused { user: UserId, paused: bool },
    Ended(VoiceEnd),
}

pub struct Sfu {
    port: u16,
    crypto: Arc<str0m::crypto::CryptoProvider>,
    peers: Vec<Peer>,
    next_tick: Option<Instant>,
    transmits: VecDeque<(SocketAddr, Vec<u8>)>,
    notices: Vec<(u64, Notice)>,
}

struct Peer {
    session: u64,
    user: UserId,
    channel: ChannelId,
    rtc: Rtc,
    /// Our own address on this peer's path. ICE requires it to match the candidate we offered.
    local: SocketAddr,
    lines: Lines,
    muted: bool,
    deafened: bool,
    streaming: bool,
    /// Who is heard on each receive-only audio line.
    hears: Vec<Option<UserId>>,
    /// Whose streams this person asked for. Outlives the streams themselves, so that a picture comes
    /// back by itself when its owner reconnects.
    wants: Vec<UserId>,
    /// Which stream is shown on each receive-only video line.
    watches: Vec<Option<Watch>>,
    clocks: HashMap<Mid, Clock>,
    source: Source,
    estimate: u64,
    joined: Instant,
    last_packet: Instant,
    connected: bool,
    timeout: Instant,
}

struct Lines {
    mic: Mid,
    screen: Mid,
    screen_audio: Mid,
    mics: Vec<Mid>,
    screens: Vec<Mid>,
    screen_audios: Vec<Mid>,
}

struct Watch {
    user: UserId,
    /// Decoding can only start at a keyframe, so nothing is sent before one arrives.
    waiting: bool,
    paused: bool,
    /// Since when the connection has disagreed with `paused`.
    contradicted_since: Option<Instant>,
}

/// State of this peer's own screen share.
#[derive(Default)]
struct Source {
    wants_keyframe: bool,
    last_keyframe_request: Option<Instant>,
    /// Frames were lost on the way in. Later ones refer to them, so drop until the next keyframe.
    broken: bool,
    limit: Option<u64>,
    /// Video received since the last tick, and the bitrate that amounts to.
    bytes: u64,
    bps: u64,
}

/// Keeps timestamps on an outgoing line continuous when the person behind it changes.
#[derive(Default)]
struct Clock {
    source: u64,
    offset: u64,
    last: Option<(u64, Instant)>,
}

impl Clock {
    fn map(&mut self, source: u64, time: MediaTime, now: Instant) -> MediaTime {
        if self.source != source {
            self.source = source;
            self.offset = match self.last {
                Some((last, at)) => {
                    let elapsed = now.saturating_duration_since(at).as_secs_f64() * f64::from(time.denom());
                    last.wrapping_add((elapsed as u64).max(1)).wrapping_sub(time.numer())
                }
                None => 0,
            };
        }
        let mapped = time.numer().wrapping_add(self.offset);
        self.last = Some((mapped, now));
        MediaTime::new(mapped, time.frequency())
    }
}

fn bad_offer(detail: impl std::fmt::Display) -> ApiError {
    tracing::warn!("rejected voice offer: {detail}");
    ApiError::new(ErrorCode::BadRequest, "Couldn't set up the call. Try updating the app.")
}

impl Sfu {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            crypto: Arc::new(str0m::crypto::from_feature_flags()),
            peers: vec![],
            next_tick: None,
            transmits: VecDeque::new(),
            notices: vec![],
        }
    }

    // ---- output --------------------------------------------------------------------------

    pub fn next_transmit(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        self.transmits.pop_front()
    }

    pub fn take_notices(&mut self) -> Vec<(u64, Notice)> {
        std::mem::take(&mut self.notices)
    }

    /// When [`Sfu::advance`] must run next. `None` while nobody is in a call.
    pub fn next_timeout(&self) -> Option<Instant> {
        self.peers.iter().map(|p| p.timeout).chain(self.next_tick).min()
    }

    // ---- commands ------------------------------------------------------------------------

    /// Adds a participant and returns the SDP answer.
    pub fn join(&mut self, now: Instant, join: Join) -> Result<String, ApiError> {
        if join.host.is_unspecified() || join.host.is_multicast() {
            return Err(bad_offer("unusable host address"));
        }
        let offer = SdpOffer::from_sdp_string(&join.sdp).map_err(bad_offer)?;
        let mut rtc = Rtc::builder()
            .set_crypto_provider(self.crypto.clone())
            // The server's address is known and reachable, so clients do all the probing.
            .set_ice_lite(true)
            .clear_codecs()
            .enable_opus(true, false)
            .enable_h264(true)
            .enable_vp8(true)
            .enable_bwe(Some(Bitrate::bps(INITIAL_ESTIMATE_BPS)))
            // Large enough to resend lost packets of a big keyframe.
            .set_send_buffer_video(2000)
            .build(now);

        let local = SocketAddr::new(join.host, self.port);
        rtc.add_local_candidate(Candidate::host(local, Protocol::Udp).map_err(bad_offer)?);
        let answer = rtc.sdp_api().accept_offer(offer).map_err(bad_offer)?;
        let lines = Lines::resolve(&rtc, &join.layout)?;

        let (hears, watches) = (lines.mics.len(), lines.screens.len());
        self.remove(join.session);
        self.peers.push(Peer {
            session: join.session,
            user: join.user,
            channel: join.channel,
            rtc,
            local,
            lines,
            muted: join.muted,
            deafened: join.deafened,
            streaming: join.streaming,
            hears: vec![None; hears],
            wants: vec![],
            watches: std::iter::repeat_with(|| None).take(watches).collect(),
            clocks: HashMap::new(),
            source: Source::default(),
            estimate: INITIAL_ESTIMATE_BPS,
            joined: now,
            last_packet: now,
            connected: false,
            timeout: now,
        });
        self.next_tick.get_or_insert(now + TICK);
        self.assign_slots(join.channel);
        self.settle(now);
        Ok(answer.to_sdp_string())
    }

    pub fn leave(&mut self, now: Instant, session: u64) {
        if let Some(channel) = self.remove(session) {
            self.assign_slots(channel);
            self.settle(now);
        }
    }

    pub fn set_flags(&mut self, session: u64, muted: bool, deafened: bool) {
        if let Some(peer) = self.peer(session) {
            peer.muted = muted;
            peer.deafened = deafened;
        }
    }

    pub fn set_streaming(&mut self, now: Instant, session: u64, on: bool) {
        let Some(peer) = self.peer(session) else { return };
        if peer.streaming == on {
            return;
        }
        peer.streaming = on;
        peer.source = Source::default();
        let (channel, user) = (peer.channel, peer.user);
        if !on {
            // Stopped on purpose. Sharing again later is something new to be asked for.
            self.peers.iter_mut().for_each(|p| p.wants.retain(|wanted| *wanted != user));
        }
        self.assign_slots(channel);
        self.settle(now);
    }

    pub fn watch(&mut self, now: Instant, session: u64, user: UserId, on: bool) {
        let Some(viewer) = self.index(session) else { return };
        let peer = &mut self.peers[viewer];
        if on == peer.wants.contains(&user) {
            return;
        }
        if on {
            peer.wants.push(user);
        } else {
            peer.wants.retain(|wanted| *wanted != user);
        }
        self.assign(viewer);
        self.settle(now);
    }

    /// Sends the current slots again, for a client that reconnected its WebSocket mid-call.
    pub fn repeat_slots(&mut self, session: u64) {
        if let Some(index) = self.index(session) {
            self.announce_slots(index);
        }
    }

    // ---- network and time ----------------------------------------------------------------

    pub fn receive(&mut self, now: Instant, source: SocketAddr, packet: &[u8]) {
        let Ok(contents) = packet.try_into() else { return };
        let mut input = Input::Receive(
            now,
            Receive {
                proto: Protocol::Udp,
                source,
                destination: SocketAddr::new(source.ip(), self.port),
                contents,
            },
        );
        // Not finding anyone is normal: stray packets keep arriving for a moment after a call ends.
        let Some(index) = self.peers.iter().position(|p| p.rtc.accepts(&input)) else { return };
        let peer = &mut self.peers[index];
        if let Input::Receive(_, receive) = &mut input {
            receive.destination = peer.local;
        }
        peer.last_packet = now;
        if let Err(error) = peer.rtc.handle_input(input) {
            tracing::warn!(user = peer.user, "media connection failed: {error}");
            self.end(index, VoiceEnd::ConnectionLost);
        }
        self.settle(now);
    }

    /// Runs everything that is due at `now`.
    pub fn advance(&mut self, now: Instant) {
        if self.next_tick.is_some_and(|tick| tick <= now) {
            self.tick(now);
        }
        for index in (0..self.peers.len()).rev() {
            let peer = &mut self.peers[index];
            if peer.timeout > now {
                continue;
            }
            if let Err(error) = peer.rtc.handle_input(Input::Timeout(now)) {
                tracing::warn!(user = peer.user, "media connection failed: {error}");
                self.end(index, VoiceEnd::ConnectionLost);
            }
        }
        self.settle(now);
    }

    fn tick(&mut self, now: Instant) {
        for index in (0..self.peers.len()).rev() {
            let peer = &self.peers[index];
            let dead = if peer.connected {
                now.saturating_duration_since(peer.last_packet) > SILENCE_TIMEOUT
            } else {
                now.saturating_duration_since(peer.joined) > CONNECT_TIMEOUT
            };
            if dead || !peer.rtc.is_alive() {
                self.end(index, VoiceEnd::ConnectionLost);
            }
        }
        self.adapt(now);
        self.next_tick = (!self.peers.is_empty()).then_some(now + TICK);
    }

    // ---- forwarding ----------------------------------------------------------------------

    /// Polls every connection until all of them are idle. Forwarding media to one participant can
    /// give them something to send, hence the outer loop.
    fn settle(&mut self, now: Instant) {
        loop {
            let mut media = vec![];
            for index in 0..self.peers.len() {
                self.poll(index, now, &mut media);
            }
            self.request_keyframes(now);
            if media.is_empty() {
                return;
            }
            for (session, data) in media {
                self.forward(session, data, now);
            }
        }
    }

    fn poll(&mut self, index: usize, now: Instant, media: &mut Vec<(u64, MediaData)>) {
        loop {
            let peer = &mut self.peers[index];
            match peer.rtc.poll_output() {
                Ok(Output::Timeout(at)) => {
                    peer.timeout = at;
                    return;
                }
                Ok(Output::Transmit(packet)) => {
                    self.transmits.push_back((packet.destination, packet.contents.to_vec()));
                }
                Ok(Output::Event(event)) => match event {
                    Event::Connected => {
                        tracing::info!(user = peer.user, "media connected");
                        peer.connected = true;
                    }
                    Event::MediaData(data) => media.push((peer.session, data)),
                    Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                        peer.estimate = estimate.as_u64();
                    }
                    Event::KeyframeRequest(request) => {
                        let slot = peer.lines.screens.iter().position(|mid| *mid == request.mid);
                        let (channel, watch) = (peer.channel, slot.and_then(|s| peer.watches[s].as_ref()));
                        if let Some(user) = watch.map(|w| w.user) {
                            self.want_keyframe(channel, user);
                        }
                    }
                    _ => {}
                },
                Err(error) => {
                    // The next tick notices that it is no longer alive and ends the session.
                    tracing::warn!(user = peer.user, "media connection failed: {error}");
                    peer.rtc.disconnect();
                    peer.timeout = now + TICK;
                    return;
                }
            }
        }
    }

    fn forward(&mut self, session: u64, data: MediaData, now: Instant) {
        let Some(from) = self.index(session) else { return };
        let peer = &mut self.peers[from];
        let (user, channel) = (peer.user, peer.channel);

        if data.mid == peer.lines.mic {
            if peer.muted {
                return;
            }
            for to in self.others(from) {
                let peer = &self.peers[to];
                let line = peer.hears.iter().position(|h| *h == Some(user));
                if let (Some(line), false) = (line, peer.deafened) {
                    self.write(to, self.peers[to].lines.mics[line], session, &data, now);
                }
            }
        } else if !peer.streaming {
            // A few packets can still be in flight after a stream was stopped.
        } else if data.mid == peer.lines.screen {
            peer.source.bytes += data.data.len() as u64;
            let keyframe = data.is_keyframe();
            if keyframe {
                peer.source.broken = false;
                peer.source.wants_keyframe = false;
            } else if !data.contiguous || peer.source.broken {
                peer.source.broken = true;
                peer.source.wants_keyframe = true;
                return;
            }
            for to in self.others(from) {
                let peer = &mut self.peers[to];
                let Some(line) = peer.watching(user) else { continue };
                let Some(watch) = &mut peer.watches[line] else { continue };
                if watch.paused {
                    continue;
                }
                if watch.waiting && !keyframe {
                    self.want_keyframe(channel, user);
                    continue;
                }
                watch.waiting = false;
                let mid = peer.lines.screens[line];
                self.write(to, mid, session, &data, now);
            }
        } else if data.mid == peer.lines.screen_audio {
            for to in self.others(from) {
                let peer = &self.peers[to];
                if let (Some(line), false) = (peer.watching(user), peer.deafened) {
                    self.write(to, peer.lines.screen_audios[line], session, &data, now);
                }
            }
        }
    }

    fn write(&mut self, to: usize, mid: Mid, source: u64, data: &MediaData, now: Instant) {
        let peer = &mut self.peers[to];
        if !peer.connected {
            return;
        }
        let Some(mut writer) = peer.rtc.writer(mid) else { return };
        // `None` means this viewer can't decode the codec, which needs a very unusual PC.
        let Some(pt) = writer.match_params(data.params) else { return };
        if let Some(level) = data.ext_vals.audio_level {
            writer = writer.audio_level(level, data.ext_vals.voice_activity.unwrap_or(false));
        }
        let time = peer.clocks.entry(mid).or_default().map(source, data.time, now);
        if let Err(error) = writer.write(pt, data.network_time, time, data.data.clone()) {
            tracing::debug!(user = peer.user, "dropped a frame: {error}");
        }
    }

    fn want_keyframe(&mut self, channel: ChannelId, user: UserId) {
        if let Some(peer) =
            self.peers.iter_mut().find(|p| p.user == user && p.channel == channel && p.streaming)
        {
            peer.source.wants_keyframe = true;
        }
    }

    /// Asks sources for keyframes, repeating until one arrives but never flooding the encoder.
    fn request_keyframes(&mut self, now: Instant) {
        for peer in &mut self.peers {
            let due = peer.source.last_keyframe_request.is_none_or(|at| now >= at + KEYFRAME_RETRY);
            if !(peer.streaming && peer.connected && peer.source.wants_keyframe && due) {
                continue;
            }
            let Some(mut writer) = peer.rtc.writer(peer.lines.screen) else { continue };
            let kind = [KeyframeRequestKind::Pli, KeyframeRequestKind::Fir]
                .into_iter()
                .find(|kind| writer.is_request_keyframe_possible(*kind));
            if let Some(kind) = kind
                && writer.request_keyframe(None, kind).is_ok()
            {
                peer.source.last_keyframe_request = Some(now);
                peer.timeout = now;
            }
        }
    }

    // ---- bandwidth -----------------------------------------------------------------------

    /// Matches each stream's bitrate to its slowest viewer, and pauses video for viewers who can't
    /// sustain even the minimum. Their audio is unaffected.
    fn adapt(&mut self, now: Instant) {
        for source in 0..self.peers.len() {
            if !self.peers[source].streaming {
                continue;
            }
            let user = self.peers[source].user;
            let stream = &mut self.peers[source].source;
            // Falls off slowly, so that a short pause in the action doesn't count as low demand.
            stream.bps = (std::mem::take(&mut stream.bytes) * 8 / TICK.as_secs()).max(stream.bps * 3 / 4);
            // A quiet screen needs very little. The estimate can't rise far above what is actually
            // sent, so holding it against a fixed minimum would call good connections too slow.
            let needed = stream.bps.min(MIN_STREAM_BPS);
            let mut limit = None;
            for viewer in self.others(source) {
                let available = self.bandwidth_per_stream(viewer);
                let Some(line) = self.peers[viewer].watching(user) else { continue };
                let session = self.peers[viewer].session;
                let Some(watch) = &mut self.peers[viewer].watches[line] else { continue };
                tracing::debug!(
                    source = user,
                    viewer = session,
                    available,
                    needed,
                    paused = watch.paused,
                    "stream bandwidth"
                );

                // The gap between the two thresholds keeps a borderline connection from flapping.
                let (contradicts, patience) = if watch.paused {
                    (available > needed * 5 / 4, RESUME_AFTER)
                } else {
                    (available < needed * 3 / 4, PAUSE_AFTER)
                };
                let since = contradicts.then(|| watch.contradicted_since.unwrap_or(now));
                let flip = since.is_some_and(|since| now.saturating_duration_since(since) >= patience);
                watch.contradicted_since = if flip { None } else { since };
                if flip {
                    watch.paused = !watch.paused;
                    watch.waiting = true;
                }
                let paused = watch.paused;
                if flip {
                    self.notices.push((session, Notice::Paused { user, paused }));
                    self.peers[source].source.wants_keyframe |= !paused;
                    self.update_desired_bitrate(viewer);
                }
                // Someone who gets no video must not hold down the quality for everyone else.
                if paused {
                    continue;
                }
                let share = available.clamp(MIN_STREAM_BPS, MAX_STREAM_BPS);
                limit = Some(limit.map_or(share, |l: u64| l.min(share)));
            }

            let limit = limit.unwrap_or(MAX_STREAM_BPS);
            let peer = &mut self.peers[source];
            // Follow drops quickly but ignore small wobbles, since each change costs quality.
            let changed =
                peer.source.limit.is_none_or(|old| limit < old * 95 / 100 || limit > old * 115 / 100);
            if changed {
                peer.source.limit = Some(limit);
                self.notices.push((peer.session, Notice::Bitrate(limit)));
            }
        }
    }

    fn bandwidth_per_stream(&self, viewer: usize) -> u64 {
        let peer = &self.peers[viewer];
        let voices = peer.hears.iter().flatten().count() as u64;
        let streams = peer.watches.iter().flatten().count().max(1) as u64;
        peer.estimate.saturating_sub(voices * VOICE_BPS) * 9 / 10 / streams
    }

    /// Tells the bandwidth estimator how much we would like to send, so it probes for that much.
    fn update_desired_bitrate(&mut self, viewer: usize) {
        let peer = &mut self.peers[viewer];
        let streams = peer.watches.iter().flatten().count() as u64;
        // A paused stream sends nothing, so padding has to prove that the connection recovered.
        let paused = peer.watches.iter().flatten().any(|w| w.paused);
        let minimum = if paused { MIN_STREAM_BPS * 3 / 2 * streams } else { 0 };
        let desired = (streams * MAX_STREAM_BPS).max(500_000);
        peer.rtc.bwe().set_bitrate(Bitrate::bps(minimum), Bitrate::bps(desired));
    }

    // ---- slots ---------------------------------------------------------------------------

    fn assign_slots(&mut self, channel: ChannelId) {
        for index in 0..self.peers.len() {
            if self.peers[index].channel == channel {
                self.assign(index);
            }
        }
    }

    /// Gives this person a line for everyone they hear and every stream they want that is live.
    /// Existing pairings stay where they are.
    fn assign(&mut self, index: usize) {
        let others = self.others(index);
        let here: Vec<UserId> = others.iter().map(|i| self.peers[*i].user).collect();
        let live: Vec<UserId> =
            others.iter().filter(|i| self.peers[**i].streaming).map(|i| self.peers[*i].user).collect();

        let peer = &mut self.peers[index];
        let channel = peer.channel;
        for heard in &mut peer.hears {
            heard.take_if(|user| !here.contains(user));
        }
        for user in here {
            if !peer.hears.contains(&Some(user))
                && let Some(free) = peer.hears.iter_mut().find(|h| h.is_none())
            {
                *free = Some(user);
            }
        }

        let wants = &peer.wants;
        for watch in &mut peer.watches {
            watch.take_if(|w| !live.contains(&w.user) || !wants.contains(&w.user));
        }
        let watched_nothing = peer.watches.iter().flatten().next().is_none();
        let mut started = vec![];
        for user in peer.wants.iter().copied().filter(|user| live.contains(user)) {
            if peer.watches.iter().flatten().all(|w| w.user != user)
                && let Some(free) = peer.watches.iter_mut().find(|w| w.is_none())
            {
                *free = Some(Watch { user, waiting: true, paused: false, contradicted_since: None });
                started.push(user);
            }
        }
        if watched_nothing && !started.is_empty() {
            // Voice alone sends so little that a single hiccup leaves an estimate far below what the
            // connection can do. Starting over beats holding back the first seconds of video.
            peer.estimate = INITIAL_ESTIMATE_BPS;
            peer.rtc.bwe().reset(Bitrate::bps(INITIAL_ESTIMATE_BPS));
        }
        for user in started {
            self.want_keyframe(channel, user);
        }
        self.update_desired_bitrate(index);
        self.announce_slots(index);
    }

    fn announce_slots(&mut self, index: usize) {
        let peer = &self.peers[index];
        let mut slots = vec![];
        for (mid, user) in peer.lines.mics.iter().zip(&peer.hears) {
            if let Some(user) = *user {
                slots.push(Slot { mid: mid.to_string(), user, kind: SlotKind::Mic });
            }
        }
        let video = peer.lines.screens.iter().zip(&peer.lines.screen_audios).zip(&peer.watches);
        for ((screen, audio), watch) in video {
            if let Some(user) = watch.as_ref().map(|w| w.user) {
                slots.push(Slot { mid: screen.to_string(), user, kind: SlotKind::Screen });
                slots.push(Slot { mid: audio.to_string(), user, kind: SlotKind::ScreenAudio });
            }
        }
        self.notices.push((peer.session, Notice::Slots(slots)));
    }

    // ---- helpers -------------------------------------------------------------------------

    fn index(&self, session: u64) -> Option<usize> {
        self.peers.iter().position(|p| p.session == session)
    }

    fn peer(&mut self, session: u64) -> Option<&mut Peer> {
        self.peers.iter_mut().find(|p| p.session == session)
    }

    /// Everyone sharing a channel with the peer at `index`.
    fn others(&self, index: usize) -> Vec<usize> {
        let channel = self.peers[index].channel;
        (0..self.peers.len()).filter(|i| *i != index && self.peers[*i].channel == channel).collect()
    }

    fn remove(&mut self, session: u64) -> Option<ChannelId> {
        let mut peer = self.peers.remove(self.index(session)?);
        peer.rtc.disconnect();
        Some(peer.channel)
    }

    fn end(&mut self, index: usize, reason: VoiceEnd) {
        let session = self.peers[index].session;
        if let Some(channel) = self.remove(session) {
            self.notices.push((session, Notice::Ended(reason)));
            self.assign_slots(channel);
        }
    }
}

impl Peer {
    fn watching(&self, user: UserId) -> Option<usize> {
        self.watches.iter().position(|w| w.as_ref().is_some_and(|w| w.user == user))
    }
}

impl Lines {
    /// Checks that the client's description of its offer matches the offer itself.
    fn resolve(rtc: &Rtc, layout: &VoiceLayout) -> Result<Self, ApiError> {
        let line = |mid: &String, kind: MediaKind| {
            let parsed = Mid::from(mid.as_str());
            match rtc.media(parsed) {
                Some(media) if media.kind() == kind => Ok(parsed),
                _ => Err(bad_offer(format_args!("no {kind} line {mid:?}"))),
            }
        };
        let all =
            |mids: &[String], kind| mids.iter().map(|mid| line(mid, kind)).collect::<Result<Vec<_>, _>>();
        if layout.screens.len() != layout.screen_audios.len() {
            return Err(bad_offer("unpaired screen lines"));
        }
        Ok(Self {
            mic: line(&layout.mic, MediaKind::Audio)?,
            screen: line(&layout.screen, MediaKind::Video)?,
            screen_audio: line(&layout.screen_audio, MediaKind::Audio)?,
            mics: all(&layout.mics, MediaKind::Audio)?,
            screens: all(&layout.screens, MediaKind::Video)?,
            screen_audios: all(&layout.screen_audios, MediaKind::Audio)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use str0m::media::Frequency;

    #[test]
    fn clock_stays_continuous_when_the_speaker_changes() {
        let start = Instant::now();
        let mut clock = Clock::default();
        let at = |ts| MediaTime::new(ts, Frequency::FORTY_EIGHT_KHZ);
        assert_eq!(clock.map(1, at(1_000_000), start).numer(), 1_000_000);
        assert_eq!(clock.map(1, at(1_000_960), start).numer(), 1_000_960);
        // One second later someone else, with an unrelated timestamp, takes over the line.
        let later = start + Duration::from_secs(1);
        assert_eq!(clock.map(2, at(50), later).numer(), 1_048_960);
        assert_eq!(clock.map(2, at(1010), later).numer(), 1_049_920);
    }
}
