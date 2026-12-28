// No console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    path::PathBuf,
    sync::{Mutex, atomic::AtomicBool},
};

use juicebox_net::Connection;
use tauri::{
    AppHandle, DragDropEvent, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    menu::{Menu, MenuItem},
    tray::{MouseButton, TrayIconBuilder, TrayIconEvent},
    webview::{PermissionKind, PermissionResponse},
};

use tauri_plugin_window_state::StateFlags;

mod account;
mod discord;
mod files;
mod session;
mod system;
mod update;

use account::Account;
use files::{Cache, Picked};

/// Everything the commands share.
pub struct State {
    /// Set by `--profile NAME`, which runs a separate copy with its own account. For testing.
    profile: Option<String>,
    config_dir: PathBuf,
    account: Mutex<Option<Account>>,
    connection: Mutex<Option<Connection>>,
    /// Dropping this cancels a Discord sign-in that is waiting for the browser.
    discord: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    picked: Picked,
    cache: Cache,
    /// Whether closing the window keeps the app running in the tray.
    close_to_tray: Mutex<bool>,
    /// Whether something is going on that a restart would interrupt.
    busy: AtomicBool,
}

/// Locks without caring about poisoning: every value here is valid after any partial update.
pub fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn profile() -> Option<String> {
    let mut args = std::env::args().skip_while(|arg| arg != "--profile");
    args.next()?;
    args.next().filter(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let profile = profile();
    let mut builder = tauri::Builder::default();
    if profile.is_none() {
        // Starting the app again brings up the window that is already open.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            // Size and place, but not whether the window was open: the app decides that itself.
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(StateFlags::all() & !StateFlags::VISIBLE)
                .build(),
        )
        .register_asynchronous_uri_scheme_protocol("media", files::serve)
        .invoke_handler(tauri::generate_handler![
            account::current_account,
            account::home_server,
            account::check_link,
            account::register,
            account::login,
            discord::discord_sign_in,
            discord::cancel_discord,
            account::logout,
            session::connect,
            session::send,
            session::retry_now,
            files::pick_files,
            files::forget_files,
            files::upload_picked,
            files::upload_bytes,
            files::save_file,
            system::open_link,
            system::notify,
            system::set_push_to_talk,
            system::idle_seconds,
            system::set_close_to_tray,
            update::set_busy,
            update::app_version,
        ])
        .setup(move |app| {
            // An update that was installed in the background must not open the window.
            let in_tray = std::env::args().any(|arg| arg == "--tray");
            if profile.is_none() && update::install(app.handle(), in_tray) {
                std::process::exit(0);
            }
            let sub = |dir: PathBuf| match &profile {
                Some(name) => dir.join("profiles").join(name),
                None => dir,
            };
            let config_dir = sub(app.path().app_config_dir()?);
            let cache_dir = sub(app.path().app_cache_dir()?);
            let local_dir = sub(app.path().app_local_data_dir()?);
            std::fs::create_dir_all(&config_dir)?;
            app.manage(State {
                account: Mutex::new(account::load(&config_dir, profile.as_deref())),
                config_dir,
                connection: Mutex::default(),
                discord: Mutex::default(),
                picked: Picked::default(),
                cache: Cache::open(cache_dir.join("files")),
                close_to_tray: Mutex::new(true),
                busy: AtomicBool::new(false),
                profile: profile.clone(),
            });
            create_window(app.handle(), local_dir.join("webview"), profile.as_deref(), !in_tray)?;
            create_tray(app.handle(), profile.as_deref())?;
            if profile.is_none() {
                update::watch(app.handle().clone());
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the app failed to start");
}

fn create_window(
    app: &AppHandle,
    data_dir: PathBuf,
    profile: Option<&str>,
    visible: bool,
) -> tauri::Result<()> {
    let title = profile.map_or("juicebox".into(), |name| format!("juicebox ({name})"));
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title(title)
        .visible(visible)
        .inner_size(1120.0, 720.0)
        .min_inner_size(640.0, 460.0)
        .data_directory(data_dir)
        // Shown until the page has loaded, so starting up doesn't flash white.
        .background_color(tauri::webview::Color(0, 0, 0, 255))
        // The first flag set is Tauri's own default, which setting anything here would replace.
        // The second lets sounds and voices play before the first click.
        .additional_browser_args(
            "--disable-features=msWebOoUI,msPdfOoUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required",
        )
        .on_permission_request(|_, kind| match kind {
            PermissionKind::Microphone | PermissionKind::Autoplay => PermissionResponse::Allow,
            _ => PermissionResponse::Deny,
        })
        // The interface is a single page. Links open in the real browser instead.
        .on_navigation(|url| {
            url.host_str() == Some("tauri.localhost") || (cfg!(debug_assertions) && url.host_str() == Some("localhost"))
        })
        .build()?;

    let app = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            let state = app.state::<State>();
            let signed_in = lock(&state.account).is_some();
            if signed_in && *lock(&state.close_to_tray) {
                api.prevent_close();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
        }
        WindowEvent::DragDrop(DragDropEvent::Enter { .. }) => drop(app.emit("drag", true)),
        WindowEvent::DragDrop(DragDropEvent::Leave) => drop(app.emit("drag", false)),
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
            let _ = app.emit("drag", false);
            let files = app.state::<State>().picked.add(paths);
            let _ = app.emit("dropped", files);
        }
        _ => {}
    });
    Ok(())
}

fn create_tray(app: &AppHandle, profile: Option<&str>) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open juicebox", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut tray = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip(profile.map_or("juicebox".into(), |name| format!("juicebox ({name})")))
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, .. } = event {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}
