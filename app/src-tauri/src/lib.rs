//! Tauri shell: tray icon + main window; all Azure logic lives in azure-blob-core.

use std::sync::Arc;

use azure_blob_core::{
    list_container_names, service_client_from_conn_string, service_client_from_entra, ConnectionString,
    EntraConfig, EntraCredential,
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WindowEvent,
};

const MAIN_WINDOW: &str = "main";

/// M0 smoke command: list containers for a connection string.
#[tauri::command]
async fn list_containers_conn(connection_string: String) -> Result<Vec<String>, String> {
    let cs = ConnectionString::parse(&connection_string).map_err(|e| e.to_string())?;
    let client = service_client_from_conn_string(&cs).map_err(|e| e.to_string())?;
    list_container_names(&client).await.map_err(|e| e.to_string())
}

/// M0 smoke command: Entra browser sign-in, then list containers.
#[tauri::command]
async fn list_containers_entra(tenant_id: String, client_id: String, account: String) -> Result<Vec<String>, String> {
    let cfg = EntraConfig { tenant_id, client_id };
    let cred = EntraCredential::sign_in_interactive(cfg, |url| {
        tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(std::io::Error::other)
    })
    .await
    .map_err(|e| e.to_string())?;
    let endpoint = url::Url::parse(&format!("https://{account}.blob.core.windows.net/")).map_err(|e| e.to_string())?;
    let client = service_client_from_entra(endpoint, Arc::new(cred)).map_err(|e| e.to_string())?;
    list_container_names(&client).await.map_err(|e| e.to_string())
}

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be registered first: a second launch exits and focuses this instance.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main_window(app)))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let open = MenuItem::with_id(app, "open", "Open Azure Blob Client", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;

            let tray = TrayIconBuilder::with_id("main-tray");
            // macOS: black template image, recoloured by the menu bar for light/dark.
            #[cfg(target_os = "macos")]
            let tray = tray.icon_templated(tauri::include_image!("icons/tray-template.png"));
            // Windows/Linux: blue glyph, readable on light and dark taskbars.
            #[cfg(not(target_os = "macos"))]
            let tray = tray.icon(tauri::include_image!("icons/tray.png"));

            tray.tooltip("Azure Blob Client")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_main_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window hides it to the tray; Quit is in the tray menu.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == MAIN_WINDOW {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![list_containers_conn, list_containers_entra])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
