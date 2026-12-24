//! Tauri shell: tray icon + main window; all Azure logic lives in azure-blob-core.

mod ops;
mod settings;
mod state;
mod transfers;
mod watch;

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WindowEvent,
};

const MAIN_WINDOW: &str = "main";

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
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            azure_blob_core::secrets::init_platform_store()?;
            let accounts_file = app.path().app_config_dir()?.join("accounts.json");
            app.manage(state::AppState::load(accounts_file)?);
            app.manage(transfers::TransferManager::default());
            app.manage(settings::SettingsState::load(
                app.path().app_config_dir()?.join("settings.json"),
                app.path().app_cache_dir()?.join("Open Files"),
            ));
            app.manage(watch::OpenedFiles::default());
            watch::start_watcher(app.handle().clone());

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
        .invoke_handler(tauri::generate_handler![
            state::list_accounts,
            state::add_connection_string_account,
            state::add_entra_account,
            state::add_s3_account,
            state::add_graph_account,
            state::sign_in,
            state::remove_account,
            state::list_containers,
            state::list_folder,
            state::folder_stats,
            transfers::plan_upload,
            transfers::plan_download,
            transfers::start_transfers,
            transfers::cancel_transfer,
            transfers::retry_transfer,
            transfers::clear_finished,
            transfers::list_transfers,
            transfers::open_blob,
            transfers::quick_look_blob,
            transfers::drag_out,
            watch::save_back,
            settings::get_settings,
            settings::set_cache_dir,
            settings::clear_cache,
            ops::get_blob_properties,
            ops::get_delete_policy,
            ops::bulk_action,
            ops::plan_rename,
            ops::run_renames,
            ops::plan_paste,
            ops::run_paste,
            ops::create_folder,
            ops::create_container,
            ops::delete_container,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            // macOS: the Dock icon stays after the window hides to the menu bar;
            // clicking it should bring the window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { has_visible_windows: false, .. } = _event {
                show_main_window(_app);
            }
        });
}
