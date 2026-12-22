#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use http_server::HTTP_HEARTRATE_RECEIVER;
use rosc::{OscMessage, OscType};
use tauri::Manager;
use tauri_plugin_log::{Target, TargetKind};

use osc::send_osc_message;
use steamvr::SteamVrAutostartState;

mod avatar;
mod http_server;
mod osc;
mod steamvr;

#[tauri::command]
async fn send_float(host: String, port: u16, path: String, value: f32) -> Result<(), String> {
    let osc_message = OscMessage {
        addr: path,
        args: vec![OscType::Float(value)],
    };

    send_osc_message(&host, port, osc_message)
        .await
        .inspect_err(|err| log::error!("Error sending OSC message: {err}"))
}

#[tauri::command]
async fn send_bool(host: String, port: u16, path: String, value: bool) -> Result<(), String> {
    let osc_message = OscMessage {
        addr: path,
        args: vec![OscType::Bool(value)],
    };

    send_osc_message(&host, port, osc_message)
        .await
        .inspect_err(|err| log::error!("Error sending OSC message: {err}"))
}

#[tauri::command]
async fn start_http_server(port: u16, lan: bool) -> Result<(), String> {
    http_server::start_server(port, lan)
        .await
        .inspect_err(|err| log::error!("Error starting HTTP server: {err}"))
}

#[tauri::command]
async fn stop_http_server() {
    http_server::stop_server().await;
}

#[tauri::command]
async fn get_http_heartrate() -> i32 {
    HTTP_HEARTRATE_RECEIVER.get_heartrate().await
}

#[tauri::command]
async fn get_http_update_time() -> i64 {
    HTTP_HEARTRATE_RECEIVER.get_heartrate_update().await
}

fn pulsoid_token_entry() -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("me.kamyu.hr-osc", "pulsoid_token")
}

#[tauri::command]
async fn get_pulsoid_token() -> Result<String, String> {
    match pulsoid_token_entry().and_then(|entry| entry.get_password()) {
        Err(keyring::Error::NoEntry) => Ok(String::new()),
        result => result.map_err(|err| err.to_string()),
    }
    .inspect_err(|err| log::error!("Error reading Pulsoid token: {err}"))
}

#[tauri::command]
async fn set_pulsoid_token(token: String) -> Result<(), String> {
    pulsoid_token_entry()
        .and_then(|entry| match token.as_str() {
            "" => match entry.delete_credential() {
                Err(keyring::Error::NoEntry) => Ok(()),
                result => result,
            },
            token => entry.set_password(token),
        })
        .map_err(|err| err.to_string())
        .inspect_err(|err| log::error!("Error saving Pulsoid token: {err}"))
}

#[tauri::command]
async fn get_steamvr_autostart() -> SteamVrAutostartState {
    steamvr::get_state().await
}

#[tauri::command]
async fn set_steamvr_autostart(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<SteamVrAutostartState, String> {
    steamvr::set_enabled(&app, enabled)
        .await
        .inspect_err(|err| log::error!("Error saving SteamVR autostart: {err}"))
}

fn main() {
    let mut builder = tauri::Builder::default();
    if !cfg!(debug_assertions) {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                window
                    .unminimize()
                    .and_then(|()| window.show())
                    .and_then(|()| window.set_focus())
                    .unwrap_or_else(|err| log::error!("Error focusing the window: {err}"));
            }
        }));
    }

    builder
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_log::Builder::default()
                .targets([
                    Target::new(TargetKind::LogDir { file_name: None }),
                    Target::new(TargetKind::Stdout),
                    Target::new(TargetKind::Webview),
                ])
                .build(),
        )
        .setup(|app| {
            steamvr::sync_registered_path(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            avatar::avatar_max,
            send_float,
            send_bool,
            start_http_server,
            stop_http_server,
            get_http_heartrate,
            get_http_update_time,
            get_pulsoid_token,
            set_pulsoid_token,
            get_steamvr_autostart,
            set_steamvr_autostart,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
