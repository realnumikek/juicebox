//! Small pieces of Windows integration.

use std::{
    sync::{
        OnceLock,
        atomic::{AtomicI32, Ordering},
    },
    thread::Thread,
    time::Duration,
};

use juicebox_proto::{ApiError, ErrorCode};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use windows::Win32::{
    System::SystemInformation::GetTickCount,
    UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO},
};

use crate::{State, lock, show_window};

/// Opens a link from a message in the default browser. Web links only: other schemes can start
/// arbitrary programs.
#[tauri::command]
pub fn open_link(app: AppHandle, url: String) -> Result<(), ApiError> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) || url.chars().any(char::is_control) {
        return Err(ApiError::new(ErrorCode::BadRequest, "Only web links can be opened."));
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|_| ApiError::new(ErrorCode::Internal, "Windows couldn't open that link."))
}

/// Shows a Windows notification. Clicking it brings up the window at the right channel.
#[tauri::command]
pub fn notify(app: AppHandle, title: String, body: String, channel: i64) {
    use tauri_winrt_notification::Toast;
    // Windows only accepts ids of installed apps, so development builds borrow PowerShell's.
    let id = if cfg!(debug_assertions) { Toast::POWERSHELL_APP_ID } else { app.config().identifier.as_str() };
    let handle = app.clone();
    let toast = Toast::new(id).title(&title).text1(&body).sound(None).on_activated(move |_| {
        show_window(&handle);
        let _ = handle.emit("open-channel", channel);
        Ok(())
    });
    if let Err(error) = toast.show() {
        tracing::warn!("couldn't show a notification: {error}");
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
}

#[tauri::command]
pub fn set_close_to_tray(state: tauri::State<State>, on: bool) {
    *lock(&state.close_to_tray) = on;
}

/// Seconds since the last key press or mouse movement anywhere in Windows.
#[tauri::command]
pub fn idle_seconds() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: `info` is a valid, correctly sized structure for the duration of the call.
    let (known, now) = unsafe { (GetLastInputInfo(&mut info).as_bool(), GetTickCount()) };
    // Both counters wrap around after 49 days, and the difference stays right when they do.
    if known { now.wrapping_sub(info.dwTime) / 1000 } else { 0 }
}

/// Virtual-key code of the push-to-talk key, or 0 while it isn't needed.
static KEY: AtomicI32 = AtomicI32::new(0);

/// Watches a key or mouse button system-wide and reports it as `ptt` events.
///
/// Checking the state of that one key, rather than registering a hotkey, means the game in front
/// still receives it. Nothing else that is typed is ever looked at.
#[tauri::command]
pub fn set_push_to_talk(app: AppHandle, key: i32) {
    static WATCHER: OnceLock<Thread> = OnceLock::new();
    KEY.store(if (1..=254).contains(&key) { key } else { 0 }, Ordering::Relaxed);
    let watcher = WATCHER.get_or_init(|| {
        let watch = move || {
            let mut down = false;
            loop {
                let key = KEY.load(Ordering::Relaxed);
                // SAFETY: takes a plain integer and has no preconditions.
                let pressed = key != 0 && unsafe { GetAsyncKeyState(key) } < 0;
                if pressed != down {
                    down = pressed;
                    let _ = app.emit("ptt", down);
                }
                if key == 0 {
                    std::thread::park();
                } else {
                    std::thread::sleep(Duration::from_millis(12));
                }
            }
        };
        let thread = std::thread::Builder::new().name("push-to-talk".into()).spawn(watch);
        thread.expect("threads can be created").thread().clone()
    });
    watcher.unpark();
}
