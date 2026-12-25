//! The Fernsicht app: the client UI (web/client-ui) in a window, with
//! the commands it calls. Sessions run in the native client's own window
//! (Vulkan, no webview in the picture's path); the app starts and ends
//! them and shows their overlay.

// No console window beside the app on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::sync::Arc;

use fernsicht_client::{Failure, FailureCode, failure_of};
use fernsicht_desktop::backend::{
    Backend, Device, SessionState, StreamSettings, ThisMachine, default_dir, keys_command,
};
use fernsicht_desktop::own_host::{self, PairingOpened};
use tauri::{Emitter, State};

type Shared<'a> = State<'a, Arc<Backend>>;

/// What a command answers: its value, or a failure with a code the UI
/// tells apart.
type Answer<T> = Result<T, Failure>;

/// Runs blocking work (network, processes) off the UI thread.
async fn blocking<T: Send + 'static>(
    backend: &Shared<'_>,
    f: impl FnOnce(&Backend) -> anyhow::Result<T> + Send + 'static,
) -> Answer<T> {
    let backend = Arc::clone(backend);
    tauri::async_runtime::spawn_blocking(move || f(&backend))
        .await
        .map_err(|e| Failure::new(FailureCode::Other, e.to_string()))?
        .map_err(|e| failure_of(&e))
}

#[tauri::command]
async fn devices(backend: Shared<'_>) -> Answer<Vec<Device>> {
    blocking(&backend, Backend::devices).await
}

#[tauri::command]
async fn pair(backend: Shared<'_>, address: String, pin: String) -> Answer<Device> {
    blocking(&backend, move |b| b.pair(&address, &pin)).await
}

#[tauri::command]
async fn wake(backend: Shared<'_>, id: String) -> Answer<()> {
    blocking(&backend, move |b| b.wake(&id)).await
}

#[tauri::command]
async fn open_releases(backend: Shared<'_>) -> Answer<()> {
    blocking(&backend, |_| fernsicht_desktop::links::open_releases()).await
}

#[tauri::command]
async fn forget(backend: Shared<'_>, id: String) -> Answer<()> {
    blocking(&backend, move |b| b.forget(&id)).await
}

#[tauri::command]
async fn connect(
    backend: Shared<'_>,
    id: String,
    settings: Option<StreamSettings>,
) -> Answer<SessionState> {
    blocking(&backend, move |b| {
        b.connect(&id, &settings.unwrap_or_default())
    })
    .await
}

#[tauri::command]
async fn set_muted(backend: Shared<'_>, muted: bool) -> Answer<()> {
    blocking(&backend, move |b| {
        b.command(if muted { "mute" } else { "unmute" })
    })
    .await
}

#[tauri::command]
async fn send_keys(backend: Shared<'_>, codes: Vec<u16>) -> Answer<()> {
    blocking(&backend, move |b| b.command(&keys_command(&codes)?)).await
}

#[tauri::command]
async fn select_monitor(backend: Shared<'_>, index: u8) -> Answer<()> {
    blocking(&backend, move |b| b.command(&format!("monitor {index}"))).await
}

#[tauri::command]
async fn set_mode(backend: Shared<'_>, gaming: bool) -> Answer<()> {
    blocking(&backend, move |b| {
        b.command(if gaming { "gaming" } else { "desktop" })
    })
    .await
}

#[tauri::command]
async fn session(backend: Shared<'_>) -> Answer<SessionState> {
    blocking(&backend, |b| Ok(b.session())).await
}

#[tauri::command]
async fn disconnect(backend: Shared<'_>) -> Answer<()> {
    blocking(&backend, |b| {
        b.disconnect();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn this_machine(backend: Shared<'_>) -> Answer<ThisMachine> {
    blocking(&backend, |b| Ok(b.this_machine())).await
}

#[tauri::command]
async fn open_pairing(backend: Shared<'_>) -> Answer<PairingOpened> {
    blocking(&backend, Backend::open_pairing).await
}

#[tauri::command]
async fn set_gpu_boost(backend: Shared<'_>, on: bool) -> Answer<()> {
    blocking(&backend, move |b| b.set_gpu_boost(on)).await
}

/// "Diesen Rechner freigeben": installs the host from the AppImage.
#[tauri::command]
async fn share_this_machine(backend: Shared<'_>) -> Answer<()> {
    blocking(&backend, |_| own_host::install()).await
}

/// "Freigabe beenden": removes the host service.
#[tauri::command]
async fn stop_sharing(backend: Shared<'_>) -> Answer<()> {
    blocking(&backend, |_| own_host::uninstall()).await
}

#[tauri::command]
async fn set_view_only(backend: Shared<'_>, device: String, on: bool) -> Answer<()> {
    blocking(&backend, move |b| b.set_view_only(&device, on)).await
}

#[tauri::command]
async fn unpair_from_host(backend: Shared<'_>, device: String) -> Answer<()> {
    blocking(&backend, move |b| b.unpair_from_host(&device)).await
}

fn main() {
    // WebKitGTK's DMA-BUF renderer shows an empty window with NVIDIA's
    // driver (tauri-apps/tauri#9394); its fallback renders fine.
    if std::path::Path::new("/proc/driver/nvidia").exists()
        && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
    {
        // SAFETY: first thing in main, before any other thread exists.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let backend = Arc::new(Backend::new(default_dir()));
    log::info!("client program: {}", backend.client.display());
    let on_exit = Arc::clone(&backend);
    let on_drop = Arc::clone(&backend);
    tauri::Builder::default()
        // The window comes back with the size and place it was closed with.
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .manage(backend)
        // Files dropped on the app go to the session's host, or to the
        // device connected with this computer.
        .on_window_event(move |window, event| {
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                // Not on the window's thread: a file on a network share or
                // a host that is slow to answer would freeze it.
                let (backend, window, paths) = (on_drop.clone(), window.clone(), paths.clone());
                tauri::async_runtime::spawn_blocking(move || {
                    let refused = backend.send_files(&paths);
                    // The UI listens for it (`onFilesNotSent` in api.ts).
                    if !refused.is_empty()
                        && let Err(e) = window.emit("files-not-sent", refused)
                    {
                        log::warn!("telling the page: {e}");
                    }
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            devices,
            wake,
            open_releases,
            pair,
            forget,
            connect,
            set_muted,
            set_mode,
            send_keys,
            select_monitor,
            session,
            disconnect,
            this_machine,
            open_pairing,
            set_view_only,
            unpair_from_host,
            share_this_machine,
            stop_sharing,
            set_gpu_boost,
        ])
        .build(tauri::generate_context!())
        .expect("starting the app")
        .run(move |_, event| {
            // Closing the app ends a session it started.
            if let tauri::RunEvent::Exit = event {
                on_exit.disconnect();
            }
        });
}
