//! Keeps the app up to date by itself.
//!
//! New versions come from the server that the person is signed in to. The server only passes them on:
//! each installer is signed with a key that stays with whoever makes the app, and anything else is
//! thrown away. The version is part of what is signed, so an old installer can't pose as a new one.
//!
//! An update that has been downloaded is installed the next time the app starts. Many people never quit
//! it, so it is also installed while the window is closed, as long as nothing is going on.

use std::{
    fs,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::{State, lock};

/// Written by `npx tauri signer generate`, like the signatures.
const PUBLIC_KEY: &str = include_str!("../update.pub");
const LIMIT: usize = 200 << 20;
const TICK: Duration = Duration::from_secs(15);
const CHECK_EVERY: Duration = Duration::from_secs(3 * 3600);
const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);
/// How long the window has to be closed before the app restarts in the background.
const CLOSED_FOR: Duration = Duration::from_secs(120);
/// Something on this PC may keep an installer from working. The app must still start then.
const MAX_TRIES: u32 = 2;

/// What is known about the downloaded installer next to it.
#[derive(Serialize, Deserialize)]
struct Ready {
    version: Version,
    signature: String,
    tries: u32,
}

struct Folder(PathBuf);

impl Folder {
    fn of(app: &AppHandle) -> Option<Self> {
        Some(Self(app.path().app_local_data_dir().ok()?.join("update")))
    }

    fn installer(&self) -> PathBuf {
        self.0.join("setup.exe")
    }

    fn ready(&self) -> Option<Ready> {
        serde_json::from_slice(&fs::read(self.0.join("ready.json")).ok()?).ok()
    }

    fn save(&self, ready: &Ready) -> std::io::Result<()> {
        fs::write(self.0.join("ready.json"), serde_json::to_vec(ready)?)
    }

    fn clear(&self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn current(app: &AppHandle) -> Version {
    app.package_info().version.clone()
}

/// Copies that were built for trying something out stay as they are.
fn installed() -> bool {
    let exe = std::env::current_exe();
    exe.is_ok_and(|exe| exe.parent().is_some_and(|dir| dir.join("uninstall.exe").exists()))
}

/// The version of an installer, if its signature is right.
fn verified(installer: &[u8], signature: &str, key: &str) -> Option<Version> {
    let text = |encoded: &str| String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok();
    let key = PublicKey::decode(&text(key)?).ok()?;
    let signature = Signature::decode(&text(signature)?).ok()?;
    key.verify(installer, &signature, true).ok()?;
    version_in(signature.trusted_comment())
}

/// The signed comment names the file: `timestamp:1798420000<tab>file:juicebox_0.2.0_x64-setup.exe`
fn version_in(comment: &str) -> Option<Version> {
    let file = comment.split('\t').find_map(|part| part.strip_prefix("file:"))?;
    let mut parts = file.split('_');
    parts.next().filter(|name| name.starts_with("juicebox"))?;
    Version::parse(parts.next()?).ok()
}

/// Starts the installer if there is an update. The app has to quit right after `true`, and the installer
/// opens it again.
pub fn install(app: &AppHandle, in_background: bool) -> bool {
    if !installed() {
        return false;
    }
    let Some(folder) = Folder::of(app) else { return false };
    let Some(mut ready) = folder.ready() else { return false };
    if ready.version <= current(app) || ready.tries >= MAX_TRIES {
        return false;
    }
    let intact = fs::read(folder.installer())
        .is_ok_and(|bytes| verified(&bytes, &ready.signature, PUBLIC_KEY).as_ref() == Some(&ready.version));
    ready.tries += 1;
    // Without a note of this try, a broken update could keep the app from ever starting.
    if !intact || folder.save(&ready).is_err() {
        folder.clear();
        return false;
    }
    let mut command = Command::new(folder.installer());
    // The last option passes everything after it on to the app.
    command.raw_arg(if in_background { "/S /UPDATE /R /ARGS --tray" } else { "/P /UPDATE /R" });
    command.spawn().inspect_err(|error| tracing::warn!("couldn't start the update: {error}")).is_ok()
}

/// Downloads a newer version, if the server has one.
async fn fetch(app: &AppHandle) -> Option<()> {
    let account = lock(&app.state::<State>().account).clone()?;
    let folder = Folder::of(app)?;
    let Some(update) = account.api.update(&account.token).await.ok()? else { return Some(()) };
    let known = folder.ready().map(|ready| ready.version);
    let newest = known.unwrap_or_else(|| current(app)).max(current(app));
    if Version::parse(&update.version).ok()? <= newest {
        return Some(());
    }
    let bytes = account.api.update_file(&account.token, LIMIT).await.ok()?;
    let Some(version) = verified(&bytes, &update.signature, PUBLIC_KEY) else {
        tracing::warn!("the server offered an update with a wrong signature");
        return None;
    };
    if version <= newest {
        return None;
    }
    folder.clear();
    fs::create_dir_all(&folder.0).ok()?;
    fs::write(folder.installer(), &bytes).ok()?;
    folder.save(&Ready { version, signature: update.signature, tries: 0 }).ok()
}

/// Looks for updates as long as the app runs.
pub fn watch(app: AppHandle) {
    if !installed() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        // What the last update left behind. Its installer may still be finishing when the app starts.
        tokio::time::sleep(TICK).await;
        if let Some(folder) = Folder::of(&app)
            && folder.ready().is_none_or(|ready| ready.version <= current(&app))
        {
            folder.clear();
        }
        let mut next_check = Instant::now();
        let mut closed_since = None;
        loop {
            if Instant::now() >= next_check {
                let done = fetch(&app).await.is_some();
                next_check = Instant::now() + if done { CHECK_EVERY } else { RETRY_AFTER };
            }
            let open = app.get_webview_window("main").is_none_or(|w| w.is_visible().unwrap_or(true));
            if open || app.state::<State>().busy.load(Ordering::Relaxed) {
                closed_since = None;
            } else if closed_since.get_or_insert_with(Instant::now).elapsed() >= CLOSED_FOR
                && install(&app, true)
            {
                return app.exit(0);
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

/// Told by the interface: a call, a draft, an upload or an unsent message must not be lost.
#[tauri::command]
pub fn set_busy(state: tauri::State<State>, busy: bool) {
    state.busy.store(busy, Ordering::Relaxed);
}

#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    current(&app).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = include_str!("../tests/update-test.pub");
    const INSTALLER: &[u8] = include_bytes!("../tests/juicebox_1.2.3_x64-setup.exe");
    const SIGNATURE: &str = include_str!("../tests/juicebox_1.2.3_x64-setup.exe.sig");

    #[test]
    fn only_the_signed_installer_is_accepted() {
        assert_eq!(verified(INSTALLER, SIGNATURE, KEY), Some(Version::new(1, 2, 3)));
        assert_eq!(verified(b"something else", SIGNATURE, KEY), None, "another file");
        assert_eq!(verified(INSTALLER, SIGNATURE, PUBLIC_KEY), None, "another key");
        assert_eq!(verified(INSTALLER, "", KEY), None);
        assert_eq!(verified(INSTALLER, "bm9uc2Vuc2U=", KEY), None);
    }

    #[test]
    fn the_version_in_the_signature_cannot_be_changed() {
        let text = String::from_utf8(STANDARD.decode(SIGNATURE.trim()).unwrap()).unwrap();
        assert!(text.contains("juicebox_1.2.3_"));
        let forged = STANDARD.encode(text.replace("juicebox_1.2.3_", "juicebox_9.9.9_"));
        assert_eq!(verified(INSTALLER, &forged, KEY), None);
    }

    #[test]
    fn versions_are_read_from_the_file_name() {
        let version = |file: &str| version_in(&format!("timestamp:1\tfile:{file}"));
        assert_eq!(version("juicebox_0.2.0_x64-setup.exe"), Some(Version::new(0, 2, 0)));
        for file in ["other_0.2.0_x64-setup.exe", "juicebox.exe", "juicebox_new_x64.exe", ""] {
            assert_eq!(version(file), None, "{file}");
        }
        assert_eq!(version_in("juicebox_0.2.0_x64-setup.exe"), None);
    }

    #[test]
    fn a_folder_remembers_the_tries() {
        let dir = std::env::temp_dir().join(format!("juicebox-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let folder = Folder(dir.clone());
        assert!(folder.ready().is_none());
        folder.save(&Ready { version: Version::new(1, 0, 0), signature: "s".into(), tries: 1 }).unwrap();
        assert_eq!(folder.ready().unwrap().tries, 1);
        folder.clear();
        assert!(!dir.exists());
    }
}
