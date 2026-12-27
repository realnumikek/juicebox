//! Asks Discord who someone is. Discord only vouches for the account. Whether it may come in is
//! decided here, by invites.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use juicebox_proto::{
    ApiError, ErrorCode,
    discord::{self, REDIRECT},
};
use serde::Deserialize;

use crate::config::Config;

pub struct Discord {
    http: reqwest::Client,
    pub client_id: String,
    api: String,
    cdn: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// Never changes, unlike the names.
    pub id: String,
    pub username: String,
    pub name: String,
    /// Address of their picture, if they have one.
    pub picture: Option<String>,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Refusal {
    error: String,
    error_description: String,
}

#[derive(Deserialize)]
struct Account {
    id: String,
    username: String,
    global_name: Option<String>,
    avatar: Option<String>,
}

const PICTURE_LIMIT: usize = 2 << 20;

fn unreachable(error: reqwest::Error) -> ApiError {
    tracing::warn!("can't reach Discord: {error:?}");
    ApiError::new(ErrorCode::Internal, "The server can't reach Discord right now. Try again in a moment.")
}

impl Discord {
    /// `None` if Discord isn't set up, in which case people sign in with passwords.
    pub fn new(config: &Config) -> Result<Option<Self>> {
        let client_id = config.discord_client_id.trim().to_owned();
        if client_id.is_empty() {
            return Ok(None);
        }
        ensure!(
            discord::valid_id(&client_id),
            "discord_client_id should be the long number called \"Application ID\" in Discord's Developer Portal"
        );
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[expect(deprecated, reason = "same provider as the server's own TLS, see tls.rs")]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .https_only(config.discord_api.starts_with("https://"))
            .timeout(Duration::from_secs(15))
            // Discord blocks clients that don't introduce themselves in this form.
            .user_agent(concat!("DiscordBot (https://discord.com, ", env!("CARGO_PKG_VERSION"), ")"))
            .build()
            .context("preparing the connection to Discord")?;
        Ok(Some(Self { http, client_id, api: config.discord_api.clone(), cdn: config.discord_cdn.clone() }))
    }

    /// Trades the one-time code for the account it belongs to. The access token that comes with it
    /// could only read the same name and picture again, and is dropped right away.
    pub async fn identify(&self, code: &str, verifier: &str) -> Result<Identity, ApiError> {
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", &self.client_id),
            ("redirect_uri", REDIRECT),
            ("code", code),
            ("code_verifier", verifier),
        ];
        let request = self.http.post(format!("{}/oauth2/token", self.api)).form(&form);
        let answer = request.send().await.map_err(unreachable)?;
        if !answer.status().is_success() {
            let status = answer.status();
            let refusal: Refusal = answer.json().await.unwrap_or_default();
            tracing::warn!(
                "Discord refused a sign-in: {status} {} {}",
                refusal.error,
                refusal.error_description
            );
            if refusal.error == "invalid_client" {
                tracing::error!("Discord doesn't know the application in discord_client_id");
            }
            return Err(ApiError::new(
                ErrorCode::Unauthorized,
                "Discord didn't confirm the sign-in. Try again.",
            ));
        }
        let token: Token = answer.json().await.map_err(unreachable)?;

        let request = self.http.get(format!("{}/users/@me", self.api)).bearer_auth(token.access_token);
        let answer =
            request.send().await.and_then(reqwest::Response::error_for_status).map_err(unreachable)?;
        let account: Account = answer.json().await.map_err(unreachable)?;
        if !discord::valid_id(&account.id) {
            return Err(ApiError::new(ErrorCode::Internal, "Discord sent an answer that makes no sense."));
        }
        let picture = account
            .avatar
            .filter(|hash| hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .map(|hash| format!("{}/avatars/{}/{hash}.png?size=256", self.cdn, account.id));
        let name = account.global_name.filter(|n| !n.trim().is_empty()).unwrap_or(account.username.clone());
        Ok(Identity { id: account.id, username: account.username, name, picture })
    }

    /// Downloads a picture. People can set another one later, so a failure isn't worth more than a
    /// line in the log.
    pub async fn picture(&self, address: &str) -> Option<Vec<u8>> {
        let fetch = async {
            let mut answer = self.http.get(address).send().await?.error_for_status()?;
            let mut bytes = Vec::new();
            while let Some(chunk) = answer.chunk().await? {
                bytes.extend_from_slice(&chunk);
                if bytes.len() > PICTURE_LIMIT {
                    return Ok(None);
                }
            }
            Ok::<_, reqwest::Error>(Some(bytes))
        };
        let bytes = fetch.await.inspect_err(|e| tracing::info!("no Discord picture: {e}")).ok()??;
        bytes.starts_with(b"\x89PNG\r\n\x1a\n").then_some(bytes)
    }
}
