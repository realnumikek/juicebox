//! Runs the [`Sfu`] on its own thread with its own UDP socket, so nothing that happens in chat, file
//! transfers or the database can ever make audio stutter.

use std::{
    io,
    net::{IpAddr, SocketAddr, UdpSocket as StdUdpSocket},
    panic::AssertUnwindSafe,
    time::{Duration, Instant},
};

use juicebox_proto::{ApiError, ErrorCode, UserId};
use tokio::{
    net::UdpSocket,
    sync::{mpsc, oneshot},
};

use crate::sfu::{Join, Notice, Sfu};

enum Command {
    Join(Box<Join>, oneshot::Sender<Result<String, ApiError>>),
    Leave(u64),
    Flags { session: u64, muted: bool, deafened: bool },
    Streaming { session: u64, on: bool },
    Watch { session: u64, user: UserId, on: bool },
    RepeatSlots(u64),
}

pub enum MediaEvent {
    Notice(u64, Notice),
    /// The relay hit a bug and restarted. Every call has to be joined again.
    Restarted,
}

#[derive(Clone)]
pub struct Media(mpsc::UnboundedSender<Command>);

impl Media {
    /// Starts the relay on an already bound socket.
    pub fn start(socket: StdUdpSocket) -> io::Result<(Self, mpsc::UnboundedReceiver<MediaEvent>)> {
        socket.set_nonblocking(true)?;
        let (commands_tx, mut commands) = mpsc::unbounded_channel();
        let (events, events_rx) = mpsc::unbounded_channel();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        std::thread::Builder::new().name("media".into()).spawn(move || {
            runtime.block_on(async {
                let socket = match UdpSocket::from_std(socket) {
                    Ok(socket) => socket,
                    Err(error) => return tracing::error!("voice is unavailable: {error}"),
                };
                loop {
                    let run = AssertUnwindSafe(run(&socket, &mut commands, &events));
                    match futures_util::FutureExt::catch_unwind(run).await {
                        Ok(()) => return,
                        Err(_) => {
                            tracing::error!("the media relay crashed and was restarted");
                            let _ = events.send(MediaEvent::Restarted);
                        }
                    }
                }
            });
        })?;
        Ok((Self(commands_tx), events_rx))
    }

    pub async fn join(&self, join: Join) -> Result<String, ApiError> {
        let (tx, rx) = oneshot::channel();
        let _ = self.0.send(Command::Join(Box::new(join), tx));
        rx.await
            .unwrap_or_else(|_| Err(ApiError::new(ErrorCode::Internal, "Voice is unavailable right now.")))
    }

    pub fn leave(&self, session: u64) {
        let _ = self.0.send(Command::Leave(session));
    }

    pub fn set_flags(&self, session: u64, muted: bool, deafened: bool) {
        let _ = self.0.send(Command::Flags { session, muted, deafened });
    }

    pub fn set_streaming(&self, session: u64, on: bool) {
        let _ = self.0.send(Command::Streaming { session, on });
    }

    pub fn watch(&self, session: u64, user: UserId, on: bool) {
        let _ = self.0.send(Command::Watch { session, user, on });
    }

    pub fn repeat_slots(&self, session: u64) {
        let _ = self.0.send(Command::RepeatSlots(session));
    }
}

async fn run(
    socket: &UdpSocket,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<MediaEvent>,
) {
    let Ok(local) = socket.local_addr() else { return };
    let mut sfu = Sfu::new(local.port());
    let mut buffer = vec![0u8; 2048];
    loop {
        // With nobody in a call there is no timer at all, and the thread sleeps.
        let wake = sfu.next_timeout();
        let timer = async {
            match wake {
                Some(at) => tokio::time::sleep_until(at.into()).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            ready = socket.readable() => {
                if ready.is_ok() {
                    receive_all(socket, &mut sfu, &mut buffer);
                }
            }
            command = commands.recv() => match command {
                Some(command) => handle(&mut sfu, command),
                None => return,
            },
            () = timer => {}
        }
        sfu.advance(Instant::now());
        while let Some((to, packet)) = sfu.next_transmit() {
            transmit(socket, local.is_ipv6(), to, &packet).await;
        }
        for (session, notice) in sfu.take_notices() {
            let _ = events.send(MediaEvent::Notice(session, notice));
        }
    }
}

/// Drains what has arrived, up to a limit so that a flood can't starve outgoing packets.
fn receive_all(socket: &UdpSocket, sfu: &mut Sfu, buffer: &mut [u8]) {
    for _ in 0..128 {
        match socket.try_recv_from(buffer) {
            Ok((len, from)) => {
                let from = SocketAddr::new(from.ip().to_canonical(), from.port());
                sfu.receive(Instant::now(), from, &buffer[..len]);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
            // Windows reports an earlier send to a closed port as an error on the next receive.
            Err(_) => {}
        }
    }
}

async fn transmit(socket: &UdpSocket, dual_stack: bool, to: SocketAddr, packet: &[u8]) {
    let to = match to.ip() {
        IpAddr::V4(ip) if dual_stack => SocketAddr::new(ip.to_ipv6_mapped().into(), to.port()),
        _ => to,
    };
    if let Err(error) = socket.try_send_to(packet, to)
        && error.kind() == io::ErrorKind::WouldBlock
    {
        // The kernel buffer is full. Wait a moment, then drop it like a busy network would.
        let _ = tokio::time::timeout(Duration::from_millis(5), socket.send_to(packet, to)).await;
    }
}

fn handle(sfu: &mut Sfu, command: Command) {
    let now = Instant::now();
    match command {
        Command::Join(join, reply) => {
            let session = join.session;
            if reply.send(sfu.join(now, *join)).is_err() {
                sfu.leave(now, session);
            }
        }
        Command::Leave(session) => sfu.leave(now, session),
        Command::Flags { session, muted, deafened } => sfu.set_flags(session, muted, deafened),
        Command::Streaming { session, on } => sfu.set_streaming(now, session, on),
        Command::Watch { session, user, on } => sfu.watch(now, session, user, on),
        Command::RepeatSlots(session) => sfu.repeat_slots(session),
    }
}
