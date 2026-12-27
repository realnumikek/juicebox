//! The app's half of signing in with Discord. See `juicebox_proto::discord` for how it works.

use std::time::Duration;

use juicebox_net::Api;
use juicebox_proto::{
    ApiError, ErrorCode,
    discord::{self, AUTHORIZE, DiscordBody, REDIRECT, REDIRECT_PORT},
};
use tauri::{AppHandle, Manager, Url};
use tauri_plugin_opener::OpenerExt;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    time::timeout,
};

use crate::{State, account, lock, show_window};

/// Long enough to look up a password and a phone for the second factor.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

fn error(code: ErrorCode, msg: &str) -> ApiError {
    ApiError::new(code, msg)
}

fn random() -> String {
    format!("{:032x}{:032x}", rand::random::<u128>(), rand::random::<u128>())
}

/// Opens Discord in the browser and waits until the person has approved, declined or given up.
#[tauri::command]
pub async fn discord_sign_in(app: AppHandle, link: String) -> Result<(), ApiError> {
    let link = account::parse(&link)?;
    let api = Api::new(&link)?;
    let client_id = api.info().await?.discord.filter(|id| discord::valid_id(id));
    let client_id =
        client_id.ok_or_else(|| error(ErrorCode::BadRequest, "This server doesn't use Discord."))?;

    // Replacing the sender ends an earlier attempt that is still waiting.
    let (cancel, cancelled) = oneshot::channel();
    *lock(&app.state::<State>().discord) = Some(cancel);
    let listener = listen().await?;

    let (state, seed) = (random(), random());
    let challenge = discord::challenge(&discord::verifier(&seed, &link.fingerprint));
    let url = Url::parse_with_params(
        &authorize_address(),
        [
            ("client_id", client_id.as_str()),
            ("response_type", "code"),
            // Shares only the account's name and picture.
            ("scope", "identify"),
            ("redirect_uri", REDIRECT),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            // People who agreed before aren't asked again.
            ("prompt", "none"),
        ],
    )
    .map_err(|_| error(ErrorCode::Internal, "Couldn't prepare the sign-in."))?;
    open_browser(&app, url)?;

    let (mut browser, answer) = tokio::select! {
        returned = wait_for_browser(listener, &state) => returned,
        _ = cancelled => return Err(error(ErrorCode::Conflict, "Cancelled.")),
        () = tokio::time::sleep(PATIENCE) => {
            return Err(error(ErrorCode::Internal, "Nothing came back from Discord. Try again."));
        }
    };
    let result = match answer {
        Ok(code) => api.discord(&DiscordBody { code, seed, invite: link.invite.clone() }).await,
        Err(error) => Err(error),
    };
    respond(&mut browser, if result.is_ok() { Page::Done } else { Page::Failed }).await;
    show_window(&app);
    let session = result?;
    let username = session.username.clone();
    app.state::<State>().sign_in(api, link, username, session)
}

#[tauri::command]
pub fn cancel_discord(state: tauri::State<State>) {
    *lock(&state.discord) = None;
}

async fn listen() -> Result<TcpListener, ApiError> {
    // An attempt that was just cancelled may need a moment to let go of the port.
    for _ in 0..20 {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).await {
            return Ok(listener);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(ApiError::new(
        ErrorCode::Internal,
        format!(
            "Another program is using port {REDIRECT_PORT}, which signing in needs. Close it and try again."
        ),
    ))
}

/// Accepts connections until one of them is Discord sending the person back. Returns it still open,
/// so that the page can say how things went.
async fn wait_for_browser(listener: TcpListener, state: &str) -> (TcpStream, Result<String, ApiError>) {
    let (found, mut results) = mpsc::channel(1);
    loop {
        tokio::select! {
            Some(result) = results.recv() => return result,
            Ok((stream, _)) = listener.accept() => {
                // Browsers like to open spare connections and leave them silent, so none may block
                // the others.
                let (found, state) = (found.clone(), state.to_owned());
                tokio::spawn(async move {
                    if let Ok(Some(result)) = timeout(Duration::from_secs(10), read_answer(stream, &state)).await {
                        let _ = found.send(result).await;
                    }
                });
            }
        }
    }
}

async fn read_answer(mut stream: TcpStream, state: &str) -> Option<(TcpStream, Result<String, ApiError>)> {
    let mut request = vec![];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let mut chunk = [0; 1024];
        let len = stream.read(&mut chunk).await.ok()?;
        if len == 0 || request.len() > 16 * 1024 {
            return None;
        }
        request.extend_from_slice(&chunk[..len]);
    }
    match parse_answer(&String::from_utf8_lossy(&request), state) {
        Some(answer) => Some((stream, answer)),
        None => {
            respond(&mut stream, Page::Unknown).await;
            None
        }
    }
}

/// `None` for anything that isn't the answer to this very attempt.
fn parse_answer(request: &str, state: &str) -> Option<Result<String, ApiError>> {
    let path = request.strip_prefix("GET ")?.split(' ').next()?;
    let url = Url::parse(REDIRECT).ok()?.join(path).ok()?;
    if url.path() != "/callback" || url.host_str() != Some("127.0.0.1") {
        return None;
    }
    let get =
        |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
    // Any website can send the browser here. Only Discord knows the state of this attempt.
    if get("state")? != state {
        return None;
    }
    Some(match (get("code"), get("error").as_deref()) {
        (Some(code), None) => Ok(code),
        (_, Some("access_denied")) => {
            Err(error(ErrorCode::Forbidden, "You cancelled signing in on Discord."))
        }
        _ => Err(error(ErrorCode::Internal, "Discord couldn't sign you in. Try again.")),
    })
}

enum Page {
    Done,
    Failed,
    Unknown,
}

async fn respond(stream: &mut TcpStream, page: Page) {
    let (status, title, text) = match page {
        Page::Done => ("200 OK", "You're in", "You can close this tab and go back to Juicebox."),
        Page::Failed => ("200 OK", "That didn't work", "Go back to Juicebox to see why."),
        Page::Unknown => {
            ("404 Not Found", "Nothing here", "This page only appears while signing in to Juicebox.")
        }
    };
    let logo = include_str!("../icons/juicebox-small.svg");
    let body = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><title>{title}</title>\
         <style>body{{margin:0;height:100vh;display:grid;place-content:center;justify-items:center;gap:12px;\
         background:#000;color:#f6ecdc;font:1rem/1.45 Bahnschrift,sans-serif}}svg{{width:150px}}\
         h1{{margin:14px 0 0;font-size:1.75rem;font-weight:600}}p{{margin:0;color:#b3a48b}}</style>\
         {logo}<h1>{title}</h1><p>{text}</p></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\n\
         cache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = timeout(Duration::from_secs(5), async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    })
    .await;
}

/// Development builds can be pointed at a stand-in for Discord, which the end-to-end test does.
fn stand_in() -> Option<String> {
    cfg!(debug_assertions).then(|| std::env::var("JUICEBOX_DISCORD").ok()).flatten()
}

fn authorize_address() -> String {
    stand_in().map_or(AUTHORIZE.to_owned(), |base| format!("{base}/oauth2/authorize"))
}

fn open_browser(app: &AppHandle, url: Url) -> Result<(), ApiError> {
    if stand_in().is_some() {
        // Curl plays the browser, so that tests don't open tabs in the real one.
        let browser = std::process::Command::new("curl").args(["-sL", "-o", "NUL", url.as_str()]).spawn();
        return browser.map(drop).map_err(|_| error(ErrorCode::Internal, "Couldn't start curl."));
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|_| error(ErrorCode::Internal, "Couldn't open your browser."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(path: &str) -> Option<Result<String, ApiError>> {
        parse_answer(&format!("GET {path} HTTP/1.1\r\nhost: 127.0.0.1:47613\r\n\r\n"), "right")
    }

    #[test]
    fn only_the_answer_to_this_attempt_counts() {
        assert_eq!(answer("/callback?code=abc%2B1&state=right").unwrap().unwrap(), "abc+1");
        for other in [
            "/",
            "/favicon.ico",
            "/callback",
            "/callback?code=abc",
            "/callback?code=abc&state=wrong",
            "/other?code=abc&state=right",
            "//evil.example/callback?code=abc&state=right",
        ] {
            assert!(answer(other).is_none(), "{other}");
        }
        assert!(parse_answer("POST /callback?code=a&state=right HTTP/1.1\r\n\r\n", "right").is_none());
    }

    #[test]
    fn declining_is_not_an_error_to_retry() {
        let declined = answer("/callback?error=access_denied&error_description=x&state=right").unwrap();
        assert_eq!(declined.unwrap_err().code, ErrorCode::Forbidden);
        assert!(answer("/callback?state=right").unwrap().is_err());
    }
}
