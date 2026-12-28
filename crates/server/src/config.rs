use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use juicebox_proto::DEFAULT_PORT;
use serde::Deserialize;

/// `juicebox.toml`. Every setting has a default, so an empty or missing file is fine.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Used for TCP (chat, files) and UDP (voice, video) alike.
    pub port: u16,
    pub data_dir: PathBuf,
    /// Address to print in the first join link. Guessed when empty.
    pub public_host: String,
    pub max_upload_mb: u64,
    /// Uploads are refused once all files together reach this size.
    pub max_storage_gb: u64,
    /// Daily database backups to keep. 0 turns them off.
    pub backups: usize,
    /// The "Application ID" from Discord's Developer Portal. It isn't secret. With it, people sign in
    /// with Discord. Without it, they choose a username and password.
    pub discord_client_id: String,
    /// The id of a Discord server. Its members get in without an invite while seats are free.
    pub discord_server_id: String,
    /// The Discord account id of the person who runs this. They always get in, as the owner.
    pub discord_owner_id: String,
    /// Where Discord is. Only the tests change this.
    pub discord_api: String,
    pub discord_cdn: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            data_dir: "data".into(),
            public_host: String::new(),
            max_upload_mb: 100,
            max_storage_gb: 10,
            backups: 7,
            discord_client_id: String::new(),
            discord_server_id: String::new(),
            discord_owner_id: String::new(),
            discord_api: "https://discord.com/api/v10".into(),
            discord_cdn: "https://cdn.discordapp.com".into(),
        }
    }
}

impl Config {
    /// Loads `path`, or `juicebox.toml` in the current directory if it exists.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let default = Path::new("juicebox.toml");
        let path = match path {
            Some(path) => path,
            None if default.exists() => default,
            None => return Ok(Self::default()),
        };
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("in {}", path.display()))
    }

    pub fn max_upload(&self) -> u64 {
        self.max_upload_mb.saturating_mul(1 << 20)
    }

    pub fn max_storage(&self) -> u64 {
        self.max_storage_gb.saturating_mul(1 << 30)
    }

    pub fn files_dir(&self) -> PathBuf {
        self.data_dir.join("files")
    }

    /// Holds the newest app for members: `update.json`, and the installer that it names.
    pub fn update_dir(&self) -> PathBuf {
        self.data_dir.join("update")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_files_keep_defaults_and_typos_are_errors() {
        let config: Config = toml::from_str("port = 9000").unwrap();
        assert_eq!((config.port, config.max_upload_mb), (9000, 100));
        assert!(toml::from_str::<Config>("prot = 9000").is_err());
    }
}
