//! Shows every screen of Juicebox with made-up data. Just a window: the demo itself is a web page that
//! needs nothing from Rust.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    tauri::Builder::default().run(tauri::generate_context!()).expect("the demo failed to start");
}
