//! The live connection, bridged to the interface.

use std::net::{IpAddr, UdpSocket};

use juicebox_net::ConnEvent;
use juicebox_proto::ApiError;
use serde_json::json;
use tauri::{AppHandle, Manager, ipc::Channel, ipc::InvokeResponseBody};

use crate::{State, lock};

/// Opens the connection. Replaces an earlier one, for example after the page was reloaded.
#[tauri::command]
pub async fn connect(app: AppHandle, on_event: Channel<InvokeResponseBody>) -> Result<(), ApiError> {
    let state = app.state::<State>();
    let account = state.account()?;
    let handle = app.clone();
    let connection = account.api.connect(account.token, move |event| {
        let message = match event {
            // The server's JSON is passed through untouched, so it is parsed only once, by the page.
            ConnEvent::Text(text) => format!(r#"{{"type":"event","data":{text}}}"#),
            ConnEvent::Open { server_ip } => {
                json!({ "type": "open", "host": media_host(server_ip).to_string() }).to_string()
            }
            ConnEvent::Lost { reason, retry_in } => {
                json!({ "type": "lost", "reason": reason, "retry_ms": retry_in.as_millis() as u64 })
                    .to_string()
            }
            ConnEvent::SignedOut => {
                // Dropping the connection from inside its own callback would cancel this very
                // code, so forgetting the account happens elsewhere.
                let app = handle.clone();
                tauri::async_runtime::spawn(async move { app.state::<State>().forget_account() });
                json!({ "type": "signed_out" }).to_string()
            }
        };
        let _ = on_event.send(InvokeResponseBody::Json(message));
    });
    *lock(&state.connection) = Some(connection);
    Ok(())
}

#[tauri::command]
pub fn send(state: tauri::State<State>, text: String) {
    if let Some(connection) = &*lock(&state.connection) {
        connection.send(text);
    }
}

#[tauri::command]
pub fn retry_now(state: tauri::State<State>) {
    if let Some(connection) = &*lock(&state.connection) {
        connection.retry_now();
    }
}

/// The address voice should use to reach the server.
///
/// Browsers never send call traffic to the loopback address, so someone running the server on their
/// own PC has to reach it through the PC's network address instead.
fn media_host(server: IpAddr) -> IpAddr {
    if !server.is_loopback() {
        return server;
    }
    let route = || {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        // Only selects a network interface. Nothing is sent.
        socket.connect("192.0.2.1:9").ok()?;
        Some(socket.local_addr().ok()?.ip())
    };
    route().unwrap_or(server)
}
