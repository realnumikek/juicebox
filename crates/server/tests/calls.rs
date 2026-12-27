//! Whole calls over simulated networks, in virtual time.
//!
//! Each participant is a complete WebRTC client. Packets travel through links with a bandwidth,
//! delay, loss rate and queue, so a minute on a terrible connection takes well under a second.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use juicebox_proto::{SlotKind, UserId, VoiceEnd, VoiceLayout};
use juicebox_server::sfu::{Join, MAX_STREAM_BPS, MIN_STREAM_BPS, Notice, Sfu};
use str0m::{
    Candidate, Event, Input, Output, Rtc,
    change::SdpAnswer,
    format::Codec,
    media::{Direction, Frequency, MediaKind, MediaTime, Mid},
    net::{Protocol, Receive},
};

const PORT: u16 = 7700;
const CHANNEL: i64 = 1;
const VIDEO_FRAME: Duration = Duration::from_millis(33);
const AUDIO_FRAME: Duration = Duration::from_millis(20);

#[derive(Clone, Copy)]
struct Link {
    bps: u64,
    delay: Duration,
    /// Packets lost per thousand.
    loss: u32,
    /// Every packet is held up by a random time up to this, like on busy Wi-Fi.
    jitter: Duration,
}

const FAST: Link =
    Link { bps: 100_000_000, delay: Duration::from_millis(15), loss: 0, jitter: Duration::ZERO };

/// One direction of a connection: a bottleneck with a 200 ms queue, like a typical home router.
struct Pipe {
    link: Link,
    busy_until: Instant,
    last_arrival: Instant,
}

impl Pipe {
    fn send(&mut self, now: Instant, bytes: usize, random: &mut u32) -> Option<Instant> {
        let mut roll = || {
            *random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (*random >> 16) % 1000
        };
        if roll() < self.link.loss {
            return None;
        }
        let start = self.busy_until.max(now);
        if start - now > Duration::from_millis(200) {
            return None;
        }
        self.busy_until = start + Duration::from_secs_f64(bytes as f64 * 8.0 / self.link.bps as f64);
        // Held-up packets still arrive in order.
        let arrival = self.busy_until + self.link.delay + self.link.jitter * roll() / 1000;
        self.last_arrival = arrival.max(self.last_arrival);
        Some(self.last_arrival)
    }
}

struct Frame {
    at: Instant,
    /// Who sent it, and its number, both read back from the payload.
    from: UserId,
    number: u32,
    keyframe: bool,
    contiguous: bool,
}

struct Person {
    user: UserId,
    session: u64,
    rtc: Rtc,
    addr: SocketAddr,
    up: Pipe,
    down: Pipe,
    timeout: Instant,
    layout: VoiceLayout,
    slots: HashMap<String, (UserId, SlotKind)>,
    heard: Vec<Frame>,
    seen: Vec<Frame>,
    paused: bool,
    ended: Option<VoiceEnd>,
    online: bool,
    talking: bool,
    /// Bitrate of the shared screen, or 0. Follows the server's limit like the real client does.
    wanted_bps: u64,
    limit_bps: u64,
    video_number: u32,
    audio_number: u32,
    keyframe_due: bool,
    keyframe_requests: u32,
}

type Packet = (Option<usize>, SocketAddr, Vec<u8>);

struct World {
    start: Instant,
    now: Instant,
    sfu: Sfu,
    people: Vec<Person>,
    /// In flight, by arrival time. The index is the person it goes to, or `None` for the server.
    wire: BTreeMap<(Instant, u64), Packet>,
    order: u64,
    random: u32,
    next_audio: Instant,
    next_video: Instant,
}

/// Marks payloads so tests can tell exactly which frame of whom arrived. Avoids zero bytes, which
/// would look like H.264 start codes.
fn stamp(user: UserId, number: u32) -> [u8; 6] {
    let digit = |shift: u32| 0x80 | (number >> shift & 0x7f) as u8;
    [0x80 | user as u8, digit(28), digit(21), digit(14), digit(7), digit(0)]
}

fn read_stamp(bytes: &[u8]) -> (UserId, u32) {
    let number = bytes[1..6].iter().fold(0, |n, b| n << 7 | u32::from(b & 0x7f));
    (i64::from(bytes[0] & 0x7f), number)
}

fn h264_frame(user: UserId, number: u32, keyframe: bool, size: usize) -> Vec<u8> {
    let mut data = vec![];
    if keyframe {
        data.extend([0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x1f, 0xda, 0x01, 0x40, 0x16, 0xe8]);
        data.extend([0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]);
    }
    data.extend([0, 0, 0, 1, if keyframe { 0x65 } else { 0x41 }]);
    data.extend(stamp(user, number));
    data.resize(data.len() + size, 0xab);
    data
}

fn read_h264(data: &[u8]) -> Option<(UserId, u32, bool)> {
    let slice = data.windows(5).position(|w| w[..4] == [0, 0, 0, 1] && matches!(w[4] & 0x1f, 1 | 5))?;
    let (user, number) = read_stamp(&data[slice + 5..]);
    Some((user, number, data[slice + 4] & 0x1f == 5))
}

impl World {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            start: now,
            now,
            sfu: Sfu::new(PORT),
            people: vec![],
            wire: BTreeMap::new(),
            order: 0,
            random: 7,
            next_audio: now,
            next_video: now,
        }
    }

    fn join(&mut self, user: UserId, down: Link) -> usize {
        self.join_with(user, FAST, down)
    }

    fn join_with(&mut self, user: UserId, up: Link, down: Link) -> usize {
        self.join_streaming(user, up, down, false)
    }

    fn join_streaming(&mut self, user: UserId, up: Link, down: Link, streaming: bool) -> usize {
        let addr = SocketAddr::new(IpAddr::from([10, 0, 0, user as u8]), 5000 + self.people.len() as u16);
        let mut rtc =
            Rtc::builder().set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags())).build(self.now);
        rtc.add_local_candidate(Candidate::host(addr, Protocol::Udp).unwrap());
        let mut api = rtc.sdp_api();
        let mut line = |kind, direction| api.add_media(kind, direction, None, None, None).to_string();
        use {Direction::*, MediaKind::*};
        let layout = VoiceLayout {
            mic: line(Audio, SendOnly),
            screen: line(Video, SendOnly),
            screen_audio: line(Audio, SendOnly),
            mics: (0..9).map(|_| line(Audio, RecvOnly)).collect(),
            screens: (0..4).map(|_| line(Video, RecvOnly)).collect(),
            screen_audios: (0..4).map(|_| line(Audio, RecvOnly)).collect(),
        };
        let (offer, pending) = api.apply().unwrap();
        let session = 1000 + user as u64;
        let answer = self
            .sfu
            .join(
                self.now,
                Join {
                    session,
                    user,
                    channel: CHANNEL,
                    sdp: offer.to_sdp_string(),
                    host: IpAddr::from([203, 0, 113, 1]),
                    layout: layout.clone(),
                    muted: false,
                    deafened: false,
                    streaming,
                },
            )
            .unwrap();
        rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap()).unwrap();
        let pipe = |link| Pipe { link, busy_until: self.now, last_arrival: self.now };
        self.people.push(Person {
            user,
            session,
            rtc,
            addr,
            up: pipe(up),
            down: pipe(down),
            timeout: self.now,
            layout,
            slots: HashMap::new(),
            heard: vec![],
            seen: vec![],
            paused: false,
            ended: None,
            online: true,
            talking: true,
            wanted_bps: 0,
            limit_bps: MAX_STREAM_BPS,
            video_number: 0,
            audio_number: 0,
            keyframe_due: false,
            keyframe_requests: 0,
        });
        self.people.len() - 1
    }

    fn share(&mut self, who: usize, bps: u64) {
        self.people[who].wanted_bps = bps;
        self.people[who].keyframe_due = true;
        self.sfu.set_streaming(self.now, self.people[who].session, bps > 0);
    }

    fn watch(&mut self, viewer: usize, source: usize) {
        let user = self.people[source].user;
        self.sfu.watch(self.now, self.people[viewer].session, user, true);
    }

    fn run(&mut self, duration: Duration) {
        let end = self.now + duration;
        while self.now < end {
            self.produce();
            self.sfu.advance(self.now);
            for index in 0..self.people.len() {
                self.poll_person(index);
            }
            self.flush_server();

            let mut next = end.min(self.next_audio).min(self.next_video);
            if let Some(((arrival, _), _)) = self.wire.first_key_value() {
                next = next.min(*arrival);
            }
            next = self
                .people
                .iter()
                .filter(|p| p.online)
                .map(|p| p.timeout)
                .chain(self.sfu.next_timeout())
                .fold(next, Instant::min);
            // Virtual time has to move, even if something asks to be woken "now" again.
            self.now = next.max(self.now + Duration::from_micros(100));

            while let Some(entry) = self.wire.first_entry() {
                if entry.key().0 > self.now {
                    break;
                }
                let (to, from, packet) = entry.remove();
                self.deliver(to, from, &packet);
            }
        }
    }

    fn deliver(&mut self, to: Option<usize>, from: SocketAddr, packet: &[u8]) {
        let Some(index) = to else { return self.sfu.receive(self.now, from, packet) };
        let person = &mut self.people[index];
        if !person.online {
            return;
        }
        let receive = Receive {
            proto: Protocol::Udp,
            source: from,
            destination: person.addr,
            contents: packet.try_into().unwrap(),
        };
        person.rtc.handle_input(Input::Receive(self.now, receive)).unwrap();
        self.poll_person(index);
    }

    /// Everybody's microphone and screen encoder.
    fn produce(&mut self) {
        let (audio, video) = (self.now >= self.next_audio, self.now >= self.next_video);
        let elapsed = self.now - self.start;
        for person in self.people.iter_mut().filter(|p| p.online && p.rtc.is_connected()) {
            if audio && person.talking {
                person.audio_number += 1;
                let mut data = stamp(person.user, person.audio_number).to_vec();
                data.resize(120, 0xcd);
                let time = MediaTime::new(elapsed.as_millis() as u64 * 48, Frequency::FORTY_EIGHT_KHZ);
                write(&mut person.rtc, &person.layout.mic, Codec::Opus, self.now, time, data);
                person.timeout = self.now;
            }
            if video && person.wanted_bps > 0 {
                person.video_number += 1;
                let keyframe = std::mem::take(&mut person.keyframe_due);
                let bps = person.wanted_bps.min(person.limit_bps);
                let size =
                    (bps as f64 / 8.0 * VIDEO_FRAME.as_secs_f64()) as usize * if keyframe { 5 } else { 1 };
                let data = h264_frame(person.user, person.video_number, keyframe, size);
                let time = MediaTime::from_90khz(elapsed.as_millis() as u64 * 90);
                write(&mut person.rtc, &person.layout.screen, Codec::H264, self.now, time, data);
                person.timeout = self.now;
            }
        }
        if audio {
            self.next_audio = self.now + AUDIO_FRAME;
        }
        if video {
            self.next_video = self.now + VIDEO_FRAME;
        }
    }

    fn poll_person(&mut self, index: usize) {
        let person = &mut self.people[index];
        if !person.online {
            return;
        }
        if person.timeout <= self.now {
            person.rtc.handle_input(Input::Timeout(self.now)).unwrap();
        }
        loop {
            match person.rtc.poll_output().unwrap() {
                Output::Timeout(at) => {
                    person.timeout = at;
                    return;
                }
                Output::Transmit(packet) => {
                    if let Some(arrival) = person.up.send(self.now, packet.contents.len(), &mut self.random) {
                        self.order += 1;
                        self.wire
                            .insert((arrival, self.order), (None, person.addr, packet.contents.to_vec()));
                    }
                }
                Output::Event(Event::MediaData(data)) => {
                    let frame = |(from, number, keyframe)| Frame {
                        at: self.now,
                        from,
                        number,
                        keyframe,
                        contiguous: data.contiguous,
                    };
                    let mid = data.mid.to_string();
                    // Without a slot these are the last packets in flight after someone left or
                    // stopped sharing, which clients ignore.
                    let Some(slot) = person.slots.get(&mid) else { continue };
                    if person.layout.mics.contains(&mid) {
                        let (from, number) = read_stamp(&data.data);
                        assert_eq!(slot, &(from, SlotKind::Mic), "audio on the wrong line");
                        person.heard.push(frame((from, number, false)));
                    } else if let Some(stamp) = read_h264(&data.data) {
                        assert_eq!(slot, &(stamp.0, SlotKind::Screen), "video on the wrong line");
                        person.seen.push(frame(stamp));
                    }
                }
                Output::Event(Event::KeyframeRequest(_)) => {
                    person.keyframe_due = true;
                    person.keyframe_requests += 1;
                }
                Output::Event(_) => {}
            }
        }
    }

    fn flush_server(&mut self) {
        while let Some((to, packet)) = self.sfu.next_transmit() {
            let Some(index) = self.people.iter().position(|p| p.addr == to) else { continue };
            let pipe = &mut self.people[index].down;
            if let Some(arrival) = pipe.send(self.now, packet.len(), &mut self.random) {
                let from = SocketAddr::new(IpAddr::from([203, 0, 113, 1]), PORT);
                self.order += 1;
                self.wire.insert((arrival, self.order), (Some(index), from, packet));
            }
        }
        // Notices travel over the WebSocket, which is assumed to be quick here.
        for (session, notice) in self.sfu.take_notices() {
            let Some(person) = self.people.iter_mut().find(|p| p.session == session) else { continue };
            match notice {
                Notice::Slots(slots) => {
                    person.slots = slots.into_iter().map(|s| (s.mid, (s.user, s.kind))).collect()
                }
                Notice::Bitrate(bps) => person.limit_bps = bps,
                Notice::Paused { paused, .. } => person.paused = paused,
                Notice::Ended(reason) => person.ended = Some(reason),
            }
        }
    }
}

fn write(rtc: &mut Rtc, mid: &str, codec: Codec, now: Instant, time: MediaTime, data: Vec<u8>) {
    let Some(writer) = rtc.writer(Mid::from(mid)) else { return };
    let pt = writer.payload_params().find(|p| p.spec().codec == codec).expect("codec was negotiated").pt();
    writer.write(pt, now, time, data).unwrap();
}

impl Person {
    /// How many audio frames of `from` arrived since `since`.
    fn heard_from(&self, from: UserId, since: Instant) -> usize {
        self.heard.iter().filter(|f| f.from == from && f.at >= since).count()
    }

    fn seen_since(&self, since: Instant) -> usize {
        self.seen.iter().filter(|f| f.at >= since).count()
    }

    /// Fails if a frame was presented as decodable although a frame it depends on never came.
    fn assert_video_decodable(&self) {
        let mut previous: Option<u32> = None;
        for frame in &self.seen {
            if frame.keyframe {
                previous = Some(frame.number);
            } else if !frame.contiguous {
                previous = None;
            } else if let Some(last) = previous {
                assert_eq!(frame.number, last + 1, "frame {} was silently skipped", last + 1);
                previous = Some(frame.number);
            }
        }
    }
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn everyone_hears_everyone_in_a_full_channel() {
    let mut world = World::new();
    for user in 1..=10 {
        world.join(user, FAST);
    }
    world.run(SECOND * 2);
    let since = world.now;
    world.run(SECOND * 3);
    for listener in &world.people {
        for speaker in 1..=10 {
            let frames = listener.heard_from(speaker, since);
            let expected = if speaker == listener.user { 0..=0 } else { 145..=155 };
            assert!(expected.contains(&frames), "{} heard {frames} frames of {speaker}", listener.user);
        }
    }
}

#[test]
fn people_can_come_and_go_and_mute() {
    let mut world = World::new();
    let [a, b, c] = [1, 2, 3].map(|user| world.join(user, FAST));
    world.run(SECOND * 2);

    world.sfu.set_flags(world.people[b].session, true, false);
    world.run(SECOND / 10);
    let since = world.now;
    world.run(SECOND);
    assert_eq!(world.people[a].heard_from(2, since), 0, "muted");
    assert!(world.people[a].heard_from(3, since) > 45);

    // Someone else takes over the line of a person who left.
    let line = world.people[a].slots.iter().find(|(_, (user, _))| *user == 2).unwrap().0.clone();
    world.sfu.leave(world.now, world.people[b].session);
    world.people[b].online = false;
    world.join(4, FAST);
    world.run(SECOND * 2);
    assert_eq!(world.people[a].slots[&line], (4, SlotKind::Mic));
    let since = world.now;
    world.run(SECOND);
    assert!(world.people[a].heard_from(4, since) > 45);
    assert!(world.people[c].heard_from(4, since) > 45);
}

#[test]
fn a_vanished_client_is_noticed_and_reported() {
    let mut world = World::new();
    let [a, b] = [1, 2].map(|user| world.join(user, FAST));
    world.run(SECOND * 2);
    world.people[b].online = false;
    world.run(SECOND * 10);
    assert_eq!(world.people[b].ended, None, "a short outage must not end the call");
    world.run(SECOND * 8);
    assert_eq!(world.people[b].ended, Some(VoiceEnd::ConnectionLost));
    assert!(world.people[a].slots.is_empty());
    assert_eq!(world.people[a].ended, None);
}

#[test]
fn a_call_survives_ten_seconds_without_network() {
    let mut world = World::new();
    let [a, b] = [1, 2].map(|user| world.join(user, FAST));
    world.run(SECOND * 2);
    let dead = Link { loss: 1000, ..FAST };
    (world.people[b].up.link, world.people[b].down.link) = (dead, dead);
    world.run(SECOND * 10);
    (world.people[b].up.link, world.people[b].down.link) = (FAST, FAST);
    world.run(SECOND * 6);
    let since = world.now;
    world.run(SECOND);
    assert_eq!(world.people[b].ended, None);
    assert!(world.people[a].heard_from(2, since) > 45);
    assert!(world.people[b].heard_from(1, since) > 45);
}

#[test]
fn streams_reach_only_viewers_and_start_with_a_keyframe() {
    let mut world = World::new();
    let [source, viewer, other] = [1, 2, 3].map(|user| world.join(user, FAST));
    world.run(SECOND * 2);
    world.share(source, 4_000_000);
    world.run(SECOND);
    assert_eq!(world.people[viewer].seen.len(), 0, "nobody pressed watch yet");
    let asked = world.now;
    world.watch(viewer, source);
    world.run(SECOND * 3);
    let seen = &world.people[viewer].seen;
    assert!(seen[0].keyframe);
    assert!(seen[0].at - asked < Duration::from_millis(400), "took {:?}", seen[0].at - asked);
    assert!(seen.len() > 75, "only {} frames", seen.len());
    assert!(world.people[other].seen.is_empty());
    world.people[viewer].assert_video_decodable();

    world.share(source, 0);
    world.run(SECOND);
    assert!(!world.people[viewer].slots.values().any(|(_, kind)| *kind == SlotKind::Screen));
}

#[test]
fn a_picture_returns_by_itself_when_its_owner_reconnects() {
    let mut world = World::new();
    let source = world.join(1, FAST);
    let viewer = world.join(2, FAST);
    // Asking before there is anything to see is fine too.
    world.watch(viewer, source);
    world.run(SECOND * 2);
    world.share(source, 4_000_000);
    world.run(SECOND * 2);
    assert!(world.people[viewer].seen.len() > 40);

    world.sfu.leave(world.now, world.people[source].session);
    world.people[source].online = false;
    world.run(SECOND * 2);
    world.people[viewer].seen.clear();
    let source = world.join_streaming(1, FAST, FAST, true);
    world.people[source].wanted_bps = 4_000_000;
    world.run(SECOND * 3);
    let person = &world.people[viewer];
    assert!(person.seen.len() > 60, "only {} frames", person.seen.len());
    assert!(person.seen[0].keyframe);
    person.assert_video_decodable();

    // Stopping on purpose is different: sharing again later has to be asked for again.
    world.share(source, 0);
    world.run(SECOND);
    world.people[viewer].seen.clear();
    world.share(source, 4_000_000);
    world.run(SECOND * 2);
    assert!(world.people[viewer].seen.is_empty());
}

#[test]
fn a_lossy_uplink_never_produces_garbled_video() {
    let mut world = World::new();
    let source = world.join_with(1, Link { loss: 50, ..FAST }, FAST);
    let viewer = world.join(2, FAST);
    world.run(SECOND * 3);
    world.share(source, 3_000_000);
    world.watch(viewer, source);
    world.run(SECOND * 20);
    let person = &world.people[viewer];
    person.assert_video_decodable();
    assert!(person.seen.len() > 400, "only {} of about 600 frames", person.seen.len());
}

#[test]
fn a_hopeless_viewer_loses_video_but_keeps_audio_and_does_not_hurt_others() {
    let mut world = World::new();
    let source = world.join(1, FAST);
    let good = world.join(2, FAST);
    let bad = world.join(3, Link { bps: 500_000, ..FAST });
    world.run(SECOND * 2);
    world.share(source, 6_000_000);
    world.watch(good, source);
    world.watch(bad, source);
    world.run(SECOND * 20);
    assert!(world.people[bad].paused);
    let since = world.now;
    world.run(SECOND * 5);
    let (good_frames, voice) = (world.people[good].seen_since(since), world.people[bad].heard_from(1, since));
    assert!(good_frames > 140, "good viewer got {good_frames} frames");
    assert!(voice > 235, "bad viewer heard {voice} of 250 audio frames");
    assert!(world.people[source].limit_bps > MIN_STREAM_BPS, "stuck at {}", world.people[source].limit_bps);

    // Their connection recovers, and the video comes back by itself.
    world.people[bad].down.link = FAST;
    world.run(SECOND * 30);
    assert!(!world.people[bad].paused);
    let since = world.now;
    world.run(SECOND * 2);
    assert!(world.people[bad].seen_since(since) > 50);
    world.people[bad].assert_video_decodable();
}

#[test]
fn quality_adapts_to_a_modest_connection_and_uses_a_fast_one() {
    for (bps, expected) in [(3_000_000, 1_200_000..3_000_000), (100_000_000, 7_000_000..MAX_STREAM_BPS + 1)] {
        let mut world = World::new();
        let source = world.join(1, FAST);
        let viewer = world.join(2, Link { bps, ..FAST });
        world.run(SECOND * 2);
        world.share(source, 8_000_000);
        world.watch(viewer, source);
        world.run(SECOND * 30);
        let since = world.now;
        // Estimates swing around the true capacity, so judge the average.
        let mut limit = 0;
        for _ in 0..10 {
            world.run(SECOND);
            limit += world.people[source].limit_bps / 10;
        }
        assert!(expected.contains(&limit), "{bps} bps link: limited to {limit} on average");
        let viewer = &world.people[viewer];
        assert!(!viewer.paused);
        let frames = viewer.seen_since(since);
        assert!(frames > 250, "{bps} bps link: {frames} of about 300 frames");
        viewer.assert_video_decodable();
        assert!(viewer.heard_from(1, since) > 480);
    }
}

#[test]
fn a_stream_starts_well_after_a_long_voice_call() {
    for quiet_seconds in [1, 3, 5, 10, 60, 180] {
        let mut world = World::new();
        let source = world.join(1, FAST);
        let viewer = world.join(2, FAST);
        world.run(SECOND * quiet_seconds);
        world.share(source, 8_000_000);
        world.watch(viewer, source);
        let since = world.now;
        let mut limits = vec![];
        let mut paused = false;
        for _ in 0..12 {
            world.run(SECOND);
            paused |= world.people[viewer].paused;
            limits.push(world.people[source].limit_bps / 1000);
        }
        let frames = world.people[viewer].seen_since(since);
        assert!(!paused, "a perfect connection was called too slow after {quiet_seconds} s of voice");
        assert!(frames > 330, "only {frames} of about 360 frames after {quiet_seconds} s of voice");
        assert!(limits[4] > 4000, "still at {} kbps after five seconds", limits[4]);
    }
}

/// Voice alone says little about a connection. A hiccup during it, or a PC that is busy with a game,
/// must not make the server hold back or pause the screen that is shared next.
#[test]
fn a_stream_starts_well_after_hiccups_during_the_voice_call() {
    for (jitter, lasting) in [(60, false), (150, false), (300, false), (60, true), (120, true), (250, true)] {
        for (calm_seconds, bps) in [(0, 400_000), (1, 3_000_000), (3, 8_000_000)] {
            let mut world = World::new();
            let source = world.join(1, FAST);
            let viewer = world.join(2, FAST);
            world.run(SECOND * 6);
            world.people[viewer].down.link.jitter = Duration::from_millis(jitter);
            world.run(SECOND * 2);
            if !lasting {
                world.people[viewer].down.link.jitter = Duration::ZERO;
            }
            world.run(SECOND * calm_seconds);
            world.share(source, bps);
            world.watch(viewer, source);
            let what =
                format!("{jitter} ms of jitter (lasting: {lasting}), {bps} bps after {calm_seconds} s");
            let since = world.now;
            world.run(SECOND * 2);
            let frames = world.people[viewer].seen_since(since);
            assert!(frames >= 45, "{what}: only {frames} of about 60 frames at the start");
            for second in 2..20 {
                world.run(SECOND);
                assert!(!world.people[viewer].paused, "{what}: paused after {second} s");
            }
        }
    }
}

/// A window nobody is typing in needs very little data. That must not be mistaken for a connection
/// that can't deliver more.
#[test]
fn a_quiet_screen_on_a_jittery_connection_is_not_paused() {
    for jitter in [0, 10, 30, 60] {
        let mut world = World::new();
        let source = world.join(1, FAST);
        let viewer = world.join(2, Link { bps: 20_000_000, jitter: Duration::from_millis(jitter), ..FAST });
        world.run(SECOND * 5);
        world.share(source, 120_000);
        world.watch(viewer, source);
        let mut paused = 0;
        for _ in 0..60 {
            world.run(SECOND);
            paused += u32::from(world.people[viewer].paused);
        }
        assert_eq!(paused, 0, "with {jitter} ms of jitter");
    }
}

#[test]
fn garbage_packets_and_offers_are_harmless() {
    let mut world = World::new();
    let [a, b] = [1, 2].map(|user| world.join(user, FAST));
    world.run(SECOND * 2);
    let stranger = "198.51.100.9:1234".parse().unwrap();
    let spoofed = world.people[b].addr;
    let mut junk = VecDeque::from(vec![0u8; 1500]);
    for round in 0..3000u32 {
        junk.rotate_left(1);
        junk[0] = (round * 31 % 256) as u8;
        junk[(round % 200) as usize] = (round * 17 % 256) as u8;
        let bytes = junk.make_contiguous();
        let len = (round as usize * 7) % 1500;
        world.sfu.receive(world.now, stranger, &bytes[..len]);
        world.sfu.receive(world.now, spoofed, &bytes[..len]);
    }
    let since = world.now;
    world.run(SECOND);
    assert!(world.people[a].heard_from(2, since) > 40);

    let layout = world.people[a].layout.clone();
    for sdp in ["", "v=0", "v=0\r\no=- 0 0 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n"] {
        let join = Join {
            session: 5,
            user: 5,
            channel: CHANNEL,
            sdp: sdp.into(),
            host: IpAddr::from([203, 0, 113, 1]),
            layout: layout.clone(),
            muted: false,
            deafened: false,
            streaming: false,
        };
        assert!(world.sfu.join(world.now, join).is_err());
    }
}
