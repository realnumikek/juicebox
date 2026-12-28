//! Joining, signing in and remembering who you are.

use std::path::Path;

use juicebox_net::Api;
use juicebox_proto::{ApiError, ErrorCode, JoinLink, LoginBody, RegisterBody, ServerInfo, Session};
use serde::{Deserialize, Serialize};

use crate::{State, lock};

/// The signed-in account. The token is a password equivalent, so it lives in the Windows
/// Credential Manager and only the harmless rest goes into a file.
#[derive(Clone)]
pub struct Account {
    pub api: Api,
    pub link: JoinLink,
    pub username: String,
    pub token: String,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    link: String,
    username: String,
}

#[derive(Serialize)]
pub struct AccountInfo {
    username: String,
    host: String,
    /// The join link without an invite. Admins add a code to it to invite people.
    link: String,
}

#[derive(Serialize)]
pub struct LinkInfo {
    #[serde(flatten)]
    server: ServerInfo,
    host: String,
    /// False for a link that only identifies the server: good for signing in, not for joining.
    has_invite: bool,
}

type Answer<T> = Result<T, ApiError>;

fn internal(msg: &str) -> ApiError {
    ApiError::new(ErrorCode::Internal, msg)
}

fn token_entry(profile: Option<&str>) -> keyring::Result<keyring::Entry> {
    // Saved sign-ins are filed under this name. Changing it would sign everybody out. Only a test that
    // installs a second app next to the real one is built with another.
    keyring::Entry::new(option_env!("JUICEBOX_VAULT").unwrap_or("Juicebox"), profile.unwrap_or("default"))
}

pub fn load(dir: &Path, profile: Option<&str>) -> Option<Account> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(dir.join("account.json")).ok()?).ok()?;
    let link: JoinLink = saved.link.parse().ok()?;
    let token = token_entry(profile).and_then(|entry| entry.get_password()).ok()?;
    Some(Account { api: Api::new(&link).ok()?, link, username: saved.username, token })
}

impl State {
    pub fn account(&self) -> Answer<Account> {
        lock(&self.account)
            .clone()
            .ok_or_else(|| ApiError::new(ErrorCode::Unauthorized, "You're not signed in."))
    }

    pub fn sign_in(&self, api: Api, mut link: JoinLink, username: String, session: Session) -> Answer<()> {
        link.invite.clear();
        let saved = Saved { link: link.to_string(), username: username.clone() };
        let json = serde_json::to_vec_pretty(&saved).map_err(|_| internal("Couldn't save your account."))?;
        token_entry(self.profile.as_deref())
            .and_then(|entry| entry.set_password(&session.token))
            .map_err(|_| internal("Windows refused to store your sign-in."))?;
        std::fs::write(self.config_dir.join("account.json"), json)
            .map_err(|_| internal("Couldn't save your account. Is the disk full?"))?;
        *lock(&self.account) = Some(Account { api, link, username, token: session.token });
        Ok(())
    }

    /// Forgets the account on this PC.
    pub fn forget_account(&self) -> Option<Account> {
        *lock(&self.connection) = None;
        let _ = std::fs::remove_file(self.config_dir.join("account.json"));
        let _ = token_entry(self.profile.as_deref()).and_then(|entry| entry.delete_credential());
        self.cache.clear();
        lock(&self.account).take()
    }
}

pub fn parse(link: &str) -> Answer<JoinLink> {
    link.parse().map_err(|error| ApiError::new(ErrorCode::BadRequest, format!("{error}.")))
}

#[tauri::command]
pub fn current_account(state: tauri::State<State>) -> Option<AccountInfo> {
    let account = lock(&state.account);
    account.as_ref().map(|a| AccountInfo {
        username: a.username.clone(),
        host: a.link.host.clone(),
        link: a.link.to_string(),
    })
}

/// The link of the server that this copy of the app was made for, if there is one.
#[tauri::command]
pub fn home_server() -> Option<String> {
    // For tests, which must never end up on the real server.
    let link = std::env::var("JUICEBOX_SERVER").unwrap_or_else(|_| env!("JUICEBOX_HOME").to_owned());
    let mut link: JoinLink = link.parse().ok()?;
    // Everybody gets the same app, and an invite would only work for the first of them.
    link.invite.clear();
    Some(link.to_string())
}

/// Contacts the server behind a link, which also proves that it is the right one.
#[tauri::command]
pub async fn check_link(link: String) -> Answer<LinkInfo> {
    let link = parse(&link)?;
    let server = Api::new(&link)?.info().await?;
    if server.protocol != juicebox_proto::PROTOCOL {
        let older = if server.protocol > juicebox_proto::PROTOCOL { "app" } else { "server" };
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!("The {older} is too old. Update it and try again."),
        ));
    }
    Ok(LinkInfo { server, host: link.host, has_invite: !link.invite.is_empty() })
}

#[tauri::command]
pub async fn register(
    state: tauri::State<'_, State>,
    link: String,
    username: String,
    password: String,
    name: String,
) -> Answer<()> {
    let link = parse(&link)?;
    let api = Api::new(&link)?;
    let body = RegisterBody { invite: link.invite.clone(), username: username.clone(), password, name };
    let session = api.register(&body).await?;
    state.sign_in(api, link, username.trim().to_lowercase(), session)
}

#[tauri::command]
pub async fn login(
    state: tauri::State<'_, State>,
    link: String,
    username: String,
    password: String,
) -> Answer<()> {
    let link = parse(&link)?;
    let api = Api::new(&link)?;
    let session = api.login(&LoginBody { username: username.clone(), password }).await?;
    state.sign_in(api, link, username.trim().to_lowercase(), session)
}

#[tauri::command]
pub async fn logout(state: tauri::State<'_, State>) -> Answer<()> {
    if let Some(account) = state.forget_account() {
        // Best effort: signing out has to work without a connection too.
        let _ =
            tokio::time::timeout(std::time::Duration::from_secs(4), account.api.logout(&account.token)).await;
    }
    Ok(())
}
