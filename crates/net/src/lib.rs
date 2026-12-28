//! Client networking: certificate pinning, a WebSocket that heals itself, and file transfer.

use std::{
    error::Error as StdError,
    io,
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt, stream::FuturesUnordered};
use juicebox_proto::{
    ApiError, AppUpdate, Attachment, ErrorCode, JoinLink, LoginBody, RegisterBody, ServerInfo, Session,
    discord::DiscordBody,
};
use rand::Rng;
use tokio::{net::TcpStream, sync::mpsc, task::JoinHandle};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream,
    tungstenite::{self, Message, client::IntoClientRequest, http},
};

mod pin;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

const PING_EVERY: Duration = Duration::from_secs(10);
/// No traffic for this long, not even a pong, means the connection is dead.
const DEAD_AFTER: Duration = Duration::from_secs(25);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_BACKOFF: Duration = Duration::from_secs(15);

/// One server, identified by address and certificate fingerprint.
#[derive(Clone)]
pub struct Api {
    http: reqwest::Client,
    /// Without the read timeout, which would also count the time spent sending the file.
    uploads: reqwest::Client,
    tls: Arc<rustls::ClientConfig>,
    host: String,
    port: u16,
    base: String,
}

fn error(code: ErrorCode, msg: &str) -> ApiError {
    ApiError::new(code, msg)
}

/// Finds an error of type `T` anywhere in a chain of causes.
fn find_cause<'a, T: StdError + 'static>(error: &'a (dyn StdError + 'static)) -> Option<&'a T> {
    let mut current = Some(error);
    while let Some(error) = current {
        if let Some(found) = error.downcast_ref::<T>() {
            return Some(found);
        }
        // An `io::Error` hides what it wraps from `source()`, so look inside explicitly.
        if let Some(inner) = error.downcast_ref::<io::Error>().and_then(io::Error::get_ref)
            && let Some(found) = find_cause::<T>(inner)
        {
            return Some(found);
        }
        current = error.source();
    }
    None
}

/// Turns a low-level failure into something worth showing to a person.
fn explain(cause: &(dyn StdError + 'static)) -> ApiError {
    tracing::debug!("connection failed: {cause:?}");
    if find_cause::<rustls::Error>(cause).is_some_and(pin::is_mismatch) {
        return error(
            ErrorCode::Forbidden,
            "This isn't the server your link was made for. Ask for a new link, and don't enter your password.",
        );
    }
    error(
        ErrorCode::Internal,
        "Can't reach the server. Check your internet connection, or ask if it's running.",
    )
}

async fn read_json<T: serde::de::DeserializeOwned>(response: reqwest::Response) -> Result<T, ApiError> {
    if !response.status().is_success() {
        return Err(read_error(response).await);
    }
    response.json().await.map_err(|e| explain(&e))
}

/// Reads the server's own explanation out of a failed response.
pub async fn read_error(response: reqwest::Response) -> ApiError {
    let status = response.status();
    response.json().await.unwrap_or_else(|_| {
        error(ErrorCode::Internal, &format!("The server answered with an error ({status})."))
    })
}

pub struct Upload<B> {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub dimensions: Option<(u32, u32)>,
    pub body: B,
}

impl Api {
    pub fn new(link: &JoinLink) -> Result<Self, ApiError> {
        Self::with_read_timeout(link, Duration::from_secs(60))
    }

    /// `read_timeout` is how long the server may stay silent when it is its turn to answer.
    pub fn with_read_timeout(link: &JoinLink, read_timeout: Duration) -> Result<Self, ApiError> {
        let tls = pin::client_config(link.fingerprint);
        let client = || {
            reqwest::Client::builder()
                .tls_backend_preconfigured(tls.clone())
                .https_only(true)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(CONNECT_TIMEOUT)
                .tcp_nodelay(true)
                // Notices a connection that died in the middle of a transfer.
                .tcp_keepalive(Duration::from_secs(20))
                .tcp_keepalive_interval(Duration::from_secs(5))
        };
        Ok(Self {
            http: client().read_timeout(read_timeout).build().map_err(|e| explain(&e))?,
            uploads: client().build().map_err(|e| explain(&e))?,
            tls: Arc::new(tls),
            host: link.host.clone(),
            port: link.port,
            base: format!("https://{}/api", link.authority()),
        })
    }

    pub async fn info(&self) -> Result<ServerInfo, ApiError> {
        read_json(self.http.get(format!("{}/info", self.base)).send().await.map_err(|e| explain(&e))?).await
    }

    pub async fn register(&self, body: &RegisterBody) -> Result<Session, ApiError> {
        let request = self.http.post(format!("{}/register", self.base)).json(body);
        read_json(request.send().await.map_err(|e| explain(&e))?).await
    }

    pub async fn login(&self, body: &LoginBody) -> Result<Session, ApiError> {
        let request = self.http.post(format!("{}/login", self.base)).json(body);
        read_json(request.send().await.map_err(|e| explain(&e))?).await
    }

    pub async fn discord(&self, body: &DiscordBody) -> Result<Session, ApiError> {
        let request = self.http.post(format!("{}/discord", self.base)).json(body);
        read_json(request.send().await.map_err(|e| explain(&e))?).await
    }

    pub async fn logout(&self, token: &str) -> Result<(), ApiError> {
        let request = self.http.post(format!("{}/logout", self.base)).bearer_auth(token);
        let response = request.send().await.map_err(|e| explain(&e))?;
        if response.status().is_success() { Ok(()) } else { Err(read_error(response).await) }
    }

    pub async fn upload(
        &self,
        token: &str,
        upload: Upload<impl Into<reqwest::Body>>,
    ) -> Result<Attachment, ApiError> {
        let check = self.http.get(format!("{}/upload-check/{}", self.base, upload.size)).bearer_auth(token);
        let answer = check.send().await.map_err(|e| explain(&e))?;
        if !answer.status().is_success() {
            return Err(read_error(answer).await);
        }
        let mut request = self
            .uploads
            .post(format!("{}/files", self.base))
            .bearer_auth(token)
            .header("x-file-name", percent_encode(&upload.name))
            .header("content-type", upload.mime)
            .header("content-length", upload.size)
            .body(upload.body);
        if let Some((width, height)) = upload.dimensions {
            request = request.header("x-image-size", format!("{width}x{height}"));
        }
        read_json(request.send().await.map_err(|e| explain(&e))?).await
    }

    /// Starts a download. `range` is a raw HTTP `Range` value. The caller checks the status.
    pub async fn download(
        &self,
        token: &str,
        id: &str,
        range: Option<&str>,
    ) -> Result<reqwest::Response, ApiError> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(error(ErrorCode::NotFound, "That file doesn't exist."));
        }
        let mut request = self.http.get(format!("{}/files/{id}", self.base)).bearer_auth(token);
        if let Some(range) = range {
            request = request.header("range", range);
        }
        request.send().await.map_err(|e| explain(&e))
    }

    /// The newest app that the server has for its members.
    pub async fn update(&self, token: &str) -> Result<Option<AppUpdate>, ApiError> {
        let request = self.http.get(format!("{}/update", self.base)).bearer_auth(token);
        read_json(request.send().await.map_err(|e| explain(&e))?).await
    }

    /// Downloads the installer that belongs to `update`. Whether it can be trusted is for the caller to
    /// check, with the signature.
    pub async fn update_file(&self, token: &str, limit: usize) -> Result<Vec<u8>, ApiError> {
        let request = self.http.get(format!("{}/update/file", self.base)).bearer_auth(token);
        let mut response = request.send().await.map_err(|e| explain(&e))?;
        if !response.status().is_success() {
            return Err(read_error(response).await);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| explain(&e))? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > limit {
                return Err(error(ErrorCode::Internal, "The update is far too large to be one."));
            }
        }
        Ok(bytes)
    }

    /// Opens a connection that keeps itself alive until it is dropped or the session ends.
    pub fn connect(&self, token: String, on_event: impl Fn(ConnEvent) + Send + Sync + 'static) -> Connection {
        let (commands, inbox) = mpsc::unbounded_channel();
        let task = tokio::spawn(keep_connected(self.clone(), token, inbox, on_event));
        Connection { commands, task }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnEvent {
    /// `server_ip` is the address actually reached, which voice then uses too.
    Open {
        server_ip: IpAddr,
    },
    Text(String),
    /// Trying again by itself after `retry_in`.
    Lost {
        reason: String,
        retry_in: Duration,
    },
    /// The session is no longer valid. No further attempts are made.
    SignedOut,
}

enum Command {
    Send(String),
    RetryNow,
}

pub struct Connection {
    commands: mpsc::UnboundedSender<Command>,
    task: JoinHandle<()>,
}

impl Connection {
    /// Sends a text frame if currently connected. While disconnected it is discarded, because the
    /// app decides what is still worth sending after the next `Ready`.
    pub fn send(&self, text: String) {
        let _ = self.commands.send(Command::Send(text));
    }

    /// Skips the rest of the current retry delay.
    pub fn retry_now(&self) {
        let _ = self.commands.send(Command::RetryNow);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

enum Failure {
    SignedOut,
    Other(String),
}

fn backoff(failures: u32) -> Duration {
    let base = Duration::from_millis(500).saturating_mul(1 << failures.min(10)).min(MAX_BACKOFF);
    // Random spread, so that everyone doesn't hit a restarted server at the same instant.
    base.mul_f64(rand::rng().random_range(0.7..1.3))
}

async fn keep_connected(
    api: Api,
    token: String,
    mut inbox: mpsc::UnboundedReceiver<Command>,
    on_event: impl Fn(ConnEvent),
) {
    let mut failures = 0;
    loop {
        let attempt = tokio::time::timeout(CONNECT_TIMEOUT, open(&api, &token)).await;
        let reason = match attempt {
            Ok(Ok((socket, server_ip))) => {
                // Anything queued while offline is out of date by now.
                while inbox.try_recv().is_ok() {}
                on_event(ConnEvent::Open { server_ip });
                let opened = Instant::now();
                let reason = run(socket, &mut inbox, &on_event).await;
                // A connection that drops right away doesn't count as a success, or a server that
                // is failing would be hammered without any delay.
                if opened.elapsed() > Duration::from_secs(10) {
                    failures = 0;
                }
                reason
            }
            Ok(Err(Failure::SignedOut)) => return on_event(ConnEvent::SignedOut),
            Ok(Err(Failure::Other(reason))) => reason,
            Err(_) => "The server isn't answering.".into(),
        };
        let retry_in = backoff(failures);
        failures += 1;
        on_event(ConnEvent::Lost { reason, retry_in });

        let delay = tokio::time::sleep(retry_in);
        tokio::pin!(delay);
        loop {
            tokio::select! {
                () = &mut delay => break,
                command = inbox.recv() => match command {
                    Some(Command::RetryNow) => break,
                    Some(Command::Send(_)) => {}
                    None => return,
                },
            }
        }
    }
}

/// Tries every address of the host, starting a new attempt each 250 ms, and takes the first success.
/// A broken IPv6 route then costs a blink instead of a timeout.
async fn dial(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut attempts: FuturesUnordered<_> = tokio::net::lookup_host((host, port))
        .await?
        .enumerate()
        .map(|(index, addr)| async move {
            tokio::time::sleep(Duration::from_millis(250) * index as u32).await;
            TcpStream::connect(addr).await
        })
        .collect();
    let mut last = io::Error::new(io::ErrorKind::NotFound, "the server's name has no address");
    while let Some(result) = attempts.next().await {
        match result {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

async fn open(api: &Api, token: &str) -> Result<(Socket, IpAddr), Failure> {
    let other = |cause: &(dyn StdError + 'static)| Failure::Other(explain(cause).msg);
    let stream = dial(&api.host, api.port).await.map_err(|e| other(&e))?;
    let server_ip = stream.peer_addr().map_err(|e| other(&e))?.ip().to_canonical();

    let url = format!("{}/ws", api.base.replacen("https", "wss", 1));
    let mut request = url.into_client_request().map_err(|e| other(&e))?;
    let bearer = http::HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| Failure::SignedOut)?;
    request.headers_mut().insert(http::header::AUTHORIZATION, bearer);

    let connector = Connector::Rustls(api.tls.clone());
    match tokio_tungstenite::client_async_tls_with_config(request, stream, None, Some(connector)).await {
        Ok((socket, _)) => Ok((socket, server_ip)),
        Err(tungstenite::Error::Http(response)) if response.status() == http::StatusCode::UNAUTHORIZED => {
            Err(Failure::SignedOut)
        }
        Err(error) => Err(other(&error)),
    }
}

/// Runs an open connection and returns why it ended.
async fn run(
    mut socket: Socket,
    inbox: &mut mpsc::UnboundedReceiver<Command>,
    on_event: &impl Fn(ConnEvent),
) -> String {
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_seen = Instant::now();
    loop {
        let outgoing = tokio::select! {
            frame = socket.next() => {
                last_seen = Instant::now();
                match frame {
                    Some(Ok(Message::Text(text))) => on_event(ConnEvent::Text(text.as_str().to_owned())),
                    Some(Ok(Message::Close(_))) | None => return "The server closed the connection.".into(),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return explain(&error).msg,
                }
                continue;
            }
            command = inbox.recv() => match command {
                Some(Command::Send(text)) => Message::text(text),
                Some(Command::RetryNow) => continue,
                None => return String::new(),
            },
            _ = ping.tick() => {
                if last_seen.elapsed() > DEAD_AFTER {
                    return "The connection went silent.".into();
                }
                Message::Ping(Default::default())
            }
        };
        match tokio::time::timeout(DEAD_AFTER, socket.send(outgoing)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return explain(&error).msg,
            Err(_) => return "The connection went silent.".into(),
        }
    }
}

fn percent_encode(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_is_capped() {
        assert!(backoff(0) < Duration::from_millis(700));
        for failures in [6, 20, u32::MAX] {
            assert!(backoff(failures) <= MAX_BACKOFF.mul_f64(1.3));
            assert!(backoff(failures) >= MAX_BACKOFF.mul_f64(0.7));
        }
    }

    #[test]
    fn file_names_are_header_safe() {
        assert_eq!(percent_encode("café 100%.png"), "caf%C3%A9%20100%25.png");
        assert_eq!(percent_encode("a\r\nb"), "a%0D%0Ab");
    }
}
