//! The Juicebox server: chat, files, voice and screen sharing for up to ten people.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket},
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use axum_server::{
    Handle,
    accept::NoDelayAcceptor,
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use juicebox_proto::{JoinLink, UserId, VoiceEnd};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::task::{JoinHandle, JoinSet};

pub mod auth;
pub mod config;
pub mod db;
pub mod discord;
mod http;
mod hub;
mod media;
pub mod sfu;
pub mod tls;
mod ws;

use auth::Limiter;
use config::Config;
use db::Db;
use discord::Discord;
use hub::Hub;
use media::{Media, MediaEvent};

const OWNER_INVITE_TTL_MS: i64 = 30 * 24 * 3600 * 1000;
const DAY: Duration = Duration::from_secs(24 * 3600);

/// Everything request handlers need. Cloning only bumps reference counts.
#[derive(Clone)]
pub struct App(Arc<AppState>);

pub struct AppState {
    config: Config,
    db: Db,
    hub: Hub,
    media: Media,
    discord: Option<Discord>,
    fingerprint: [u8; 32],
    sign_ins: Limiter<IpAddr>,
    messages: Limiter<UserId>,
    uploads: Limiter<UserId>,
    password_changes: Limiter<UserId>,
}

impl std::ops::Deref for App {
    type Target = AppState;

    fn deref(&self) -> &AppState {
        &self.0
    }
}

impl AppState {
    async fn delete_files(&self, ids: Vec<String>) {
        for id in ids {
            // A leftover is harmless; the daily cleanup retries.
            let _ = tokio::fs::remove_file(self.config.files_dir().join(id)).await;
        }
    }
}

pub struct Server {
    pub port: u16,
    pub fingerprint: [u8; 32],
    app: App,
    handle: Handle<SocketAddr>,
    serving: JoinHandle<io::Result<()>>,
    /// Stopped when the server is dropped.
    _background: JoinSet<()>,
}

/// Opens the data directory, creating it on first use.
pub fn open_data(config: &Config) -> Result<Db> {
    std::fs::create_dir_all(config.files_dir())
        .with_context(|| format!("creating {}", config.data_dir.display()))?;
    Db::open(&config.data_dir.join("juicebox.db")).context("opening the database")
}

impl Server {
    pub async fn start(config: Config) -> Result<Self> {
        let db = open_data(&config)?;
        let identity = tls::load_or_create(&config.data_dir)?;
        let discord = Discord::new(&config)?;
        let (listener, udp) = bind(config.port)?;
        let port = listener.local_addr()?.port();

        let (media, mut media_events) = Media::start(udp).context("starting the voice relay")?;
        let hub = Hub::default();
        hub.load_users(db.call(|tx| db::users(tx)).await?);
        let app = App(Arc::new(AppState {
            config,
            db,
            hub,
            media,
            discord,
            fingerprint: identity.fingerprint,
            sign_ins: Limiter::new(10, 0.2),
            messages: Limiter::new(15, 3.0),
            // Every file counts twice: once for asking, once for sending.
            uploads: Limiter::new(60, 2.0),
            password_changes: Limiter::new(5, 0.02),
        }));

        let mut background = JoinSet::new();
        let relay_hub = app.hub.clone();
        background.spawn(async move {
            while let Some(event) = media_events.recv().await {
                match event {
                    MediaEvent::Notice(session, notice) => relay_hub.relay_notice(session, notice),
                    MediaEvent::Restarted => drop(relay_hub.end_calls(VoiceEnd::ConnectionLost, |_| true)),
                }
            }
        });
        background.spawn(maintenance(app.clone()));

        let handle = Handle::new();
        let tls = RustlsAcceptor::new(RustlsConfig::from_config(identity.config))
            .handshake_timeout(Duration::from_secs(10))
            .acceptor(NoDelayAcceptor::new());
        let service = http::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let server = axum_server::from_tcp(listener)?.acceptor(tls).handle(handle.clone());
        let serving = tokio::spawn(server.serve(service));

        Ok(Self { port, fingerprint: identity.fingerprint, app, handle, serving, _background: background })
    }

    /// A link that makes whoever uses it the owner, or `None` once the server has members.
    pub async fn owner_link(&self) -> Result<Option<JoinLink>> {
        owner_link(&self.app.db, &self.app.config, self.port, self.fingerprint).await
    }

    /// Identifies this server without letting anyone in. Members sign in with it, and an app can be built
    /// for it.
    pub fn address_link(&self) -> JoinLink {
        let host = guess_host(&self.app.config);
        JoinLink { host, port: self.port, invite: String::new(), fingerprint: self.fingerprint }
    }

    /// Runs until the listener fails.
    pub async fn wait(&mut self) -> Result<()> {
        (&mut self.serving).await?.context("serving")
    }

    /// Tells clients to reconnect, then finishes what is in progress.
    pub async fn shutdown(self) {
        self.app.hub.close_all();
        self.handle.graceful_shutdown(Some(Duration::from_secs(3)));
        let _ = self.serving.await;
    }
}

pub async fn owner_link(
    db: &Db,
    config: &Config,
    port: u16,
    fingerprint: [u8; 32],
) -> Result<Option<JoinLink>> {
    // Already settled in the configuration, so no link may hand it out to someone else.
    if !config.discord_client_id.trim().is_empty() && !config.discord_owner_id.trim().is_empty() {
        return Ok(None);
    }
    let code = auth::random_code(12);
    let invite = db
        .call(move |tx| {
            if db::has_users(tx)? {
                return Ok(None);
            }
            // Only the newest owner link works, so an old terminal log can't be used to take over.
            tx.execute("DELETE FROM invites WHERE owner = 1", [])?;
            Ok(Some(db::create_invite(tx, &code, None, true, OWNER_INVITE_TTL_MS)?))
        })
        .await?;
    Ok(invite.map(|invite| JoinLink { host: guess_host(config), port, invite: invite.code, fingerprint }))
}

/// The configured address, or the one this machine uses towards the internet.
pub fn guess_host(config: &Config) -> String {
    if !config.public_host.is_empty() {
        return config.public_host.clone();
    }
    // Connecting a UDP socket only picks a route. No packet is sent.
    let route = |bind: &str, to: &str| -> io::Result<IpAddr> {
        let socket = UdpSocket::bind(bind)?;
        socket.connect(to)?;
        Ok(socket.local_addr()?.ip())
    };
    route("0.0.0.0:0", "192.0.2.1:9")
        .or_else(|_| route("[::]:0", "[2001:db8::1]:9"))
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        .to_string()
}

/// Binds TCP and UDP to the same port, for IPv4 and IPv6 alike where the machine has both.
fn bind(port: u16) -> Result<(TcpListener, UdpSocket)> {
    // Port 0 (used by tests) means any port that is free for both. Windows keeps blocks of the ports it
    // would hand out for itself, so pick from below that range.
    let attempts = if port == 0 { 20 } else { 1 };
    let mut last = None;
    for _ in 0..attempts {
        let port = if port == 0 { rand::random_range(20_000..45_000) } else { port };
        let result = bind_socket(port, Type::STREAM, Protocol::TCP).and_then(|tcp| {
            let tcp: TcpListener = tcp.into();
            let udp = bind_socket(port, Type::DGRAM, Protocol::UDP)?;
            Ok((tcp, udp.into()))
        });
        match result {
            Ok(sockets) => return Ok(sockets),
            Err(error) => last = Some(error),
        }
    }
    Err(last.expect("at least one attempt"))
        .with_context(|| format!("opening port {port}. Is another copy of juicebox-server running?"))
}

fn bind_socket(port: u16, kind: Type, protocol: Protocol) -> io::Result<Socket> {
    let open = |domain: Domain, ip: IpAddr| -> io::Result<Socket> {
        let socket = Socket::new(domain, kind, Some(protocol))?;
        if domain == Domain::IPV6 {
            socket.set_only_v6(false)?;
        }
        if kind == Type::DGRAM {
            // Room for bursts such as video keyframes. The OS may grant less.
            let _ = socket.set_recv_buffer_size(4 << 20);
            let _ = socket.set_send_buffer_size(4 << 20);
        } else {
            // Lets a restarted server have its port back at once. On Windows the same option would
            // let two servers share a port, so it stays off there.
            #[cfg(unix)]
            socket.set_reuse_address(true)?;
        }
        socket.set_nonblocking(true)?;
        socket.bind(&SocketAddr::new(ip, port).into())?;
        if kind == Type::STREAM {
            socket.listen(128)?;
        }
        Ok(socket)
    };
    match open(Domain::IPV6, Ipv6Addr::UNSPECIFIED.into()) {
        Err(error) if error.kind() != io::ErrorKind::AddrInUse => {
            open(Domain::IPV4, Ipv4Addr::UNSPECIFIED.into())
        }
        result => result,
    }
}

/// Backs up the database once a day and removes files nobody refers to.
async fn maintenance(app: App) {
    let mut hourly = tokio::time::interval(Duration::from_secs(3600));
    hourly.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        hourly.tick().await;
        match app.db.call(|tx| db::take_stale_files(tx, DAY.as_millis() as i64)).await {
            Ok(stale) => app.delete_files(stale).await,
            Err(error) => tracing::warn!("cleanup failed: {error}"),
        }
        if let Err(error) = remove_orphans(&app).await {
            tracing::warn!("cleanup failed: {error:#}");
        }
        if app.config.backups > 0
            && let Err(error) =
                daily_backup(&app.db, &app.config.data_dir.join("backups"), app.config.backups).await
        {
            tracing::error!("backup failed: {error:#}");
        }
    }
}

/// Deletes stored files the database doesn't know, such as uploads cut short by a crash.
async fn remove_orphans(app: &App) -> Result<()> {
    let known = app.db.call(|tx| db::file_ids(tx)).await?;
    let mut entries = tokio::fs::read_dir(app.config.files_dir()).await?;
    while let Some(entry) = entries.next_entry().await? {
        let old = age(&entry.metadata().await?).is_some_and(|age| age > DAY);
        if old && !known.contains(entry.file_name().to_string_lossy().as_ref()) {
            tokio::fs::remove_file(entry.path()).await?;
        }
    }
    Ok(())
}

fn age(metadata: &std::fs::Metadata) -> Option<Duration> {
    SystemTime::now().duration_since(metadata.modified().ok()?).ok()
}

/// Writes a backup unless the newest one is less than a day old, then deletes all but `keep`.
async fn daily_backup(db: &Db, dir: &Path, keep: usize) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let list = || -> Result<Vec<std::path::PathBuf>> {
        let mut found: Vec<_> = std::fs::read_dir(dir)?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|e| e == "db"))
            .collect();
        // The names contain a fixed-width timestamp, so they sort by age.
        found.sort();
        Ok(found)
    };
    if let Some(newest) = list()?.last()
        && age(&newest.metadata()?).is_some_and(|age| age < DAY - Duration::from_secs(1800))
    {
        return Ok(());
    }
    db.backup(dir.join(format!("juicebox-{:013}.db", db::now_ms()))).await?;
    let found = list()?;
    for old in &found[..found.len().saturating_sub(keep)] {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_the_newest_backups_and_skips_fresh_ones() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("live.db")).unwrap();
        let backups = dir.path().join("backups");
        std::fs::create_dir(&backups).unwrap();
        for n in 1..=3 {
            let path = backups.join(format!("juicebox-{n:013}.db"));
            let old = SystemTime::now() - DAY * 2;
            std::fs::File::create(path).unwrap().set_modified(old).unwrap();
        }
        daily_backup(&db, &backups, 2).await.unwrap();
        daily_backup(&db, &backups, 2).await.unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&backups)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2);
        assert_eq!(names[0], "juicebox-0000000000003.db");
    }
}
