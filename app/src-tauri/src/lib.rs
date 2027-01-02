//! Tauri shell: tray icon, main window, and the wiring of the app's parts.
//! Storage and accounts live in azure-blob-core.
//!
//! `commands` (the UI's API) call the core, `files` and `transfers`;
//! `files` queues downloads and uploads in `transfers`.

mod commands;
mod error;
mod files;
mod transfers;
mod updates;

use std::sync::Arc;

use azure_blob_core::{accounts::AccountService, backends::local::LocalDisk};

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WindowEvent,
};

use files::{settings::SettingsState, watch};

const MAIN_WINDOW: &str = "main";
const THIS_COMPUTER: &str = if cfg!(target_os = "macos") {
    "This Mac"
} else if cfg!(windows) {
    "This PC"
} else {
    "This computer"
};

/// The user's own folders, wherever the system keeps them, and the drives.
fn local_disk(app: &AppHandle) -> LocalDisk {
    let p = app.path();
    let folders = [
        ("Home", p.home_dir()),
        ("Desktop", p.desktop_dir()),
        ("Documents", p.document_dir()),
        ("Downloads", p.download_dir()),
    ];
    let there = folders.into_iter().filter_map(|(name, dir)| Some((name.to_string(), dir.ok().filter(|d| d.is_dir())?)));
    LocalDisk::new(there.collect(), true)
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
    // The updater would otherwise make its own TLS provider (ring) the default
    // for every connection of the app, including those to storage.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    tauri::Builder::default()
        // Must be registered first: a second launch exits and focuses this instance.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main_window(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            #[cfg(not(target_os = "macos"))]
            app.handle().plugin(tauri_plugin_notification::init())?;
            azure_blob_core::secrets::init_platform_store()?;
            let accounts_file = app.path().app_config_dir()?.join("accounts.json");
            let open_browser = Arc::new(|url: &url::Url| {
                tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(std::io::Error::other)
            });
            app.manage(AccountService::load(accounts_file, open_browser)?.with_local(THIS_COMPUTER, local_disk(app.handle())));
            transfers::clear_unfinished_copies(app.handle());
            app.manage(transfers::TransferManager::load(app.path().app_config_dir()?.join("transfers.json")));
            transfers::start_saving(app.handle().clone());
            app.manage(SettingsState::load(
                app.path().app_config_dir()?.join("settings.json"),
                app.path().app_cache_dir()?.join("Open Files"),
            ));
            app.manage(watch::OpenedFiles::default());
            app.manage(updates::FoundUpdate::default());
            app.manage(commands::current::Current::<commands::compare::Comparing>::default());
            app.manage(commands::current::Current::<commands::sync::Planning>::default());
            app.manage(commands::current::Current::<commands::usage::Counting>::default());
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
            commands::accounts::list_accounts,
            commands::accounts::add_connection_string_account,
            commands::accounts::add_entra_account,
            commands::accounts::add_s3_account,
            commands::accounts::add_onedrive_account,
            commands::accounts::open_sharepoint,
            commands::accounts::find_sharepoint_sites,
            commands::accounts::add_sharepoint_account,
            commands::accounts::cancel_sign_in,
            commands::accounts::admin_approval_link,
            commands::accounts::sign_in,
            commands::accounts::remove_account,
            commands::browse::list_containers,
            commands::browse::list_folder,
            commands::browse::folder_stats,
            commands::browse::search_page,
            commands::browse::read_blob_start,
            commands::browse::get_blob_properties,
            commands::browse::get_delete_policy,
            commands::browse::get_features,
            commands::browse::list_versions,
            commands::items::bulk_action,
            commands::items::plan_rename,
            commands::items::run_renames,
            commands::items::plan_paste,
            commands::items::run_paste,
            commands::between::plan_between_accounts,
            commands::between::start_between_accounts,
            commands::compare::compare_folders,
            commands::compare::stop_compare,
            commands::sync::plan_sync,
            commands::sync::stop_sync,
            commands::usage::folder_usage,
            commands::usage::stop_usage,
            commands::items::share_link,
            commands::items::set_tier,
            commands::items::get_details,
            commands::items::set_details,
            commands::items::rename_many,
            commands::items::restore_version,
            commands::items::create_folder,
            commands::items::create_container,
            commands::items::delete_container,
            commands::transfers::plan_upload,
            commands::transfers::plan_download,
            commands::transfers::start_transfers,
            commands::transfers::save_version,
            commands::transfers::cancel_transfer,
            commands::transfers::pause_transfer,
            commands::transfers::resume_all_transfers,
            commands::transfers::retry_transfer,
            commands::transfers::clear_finished,
            commands::transfers::list_transfers,
            commands::files::open_blob,
            commands::files::quick_look_blob,
            commands::files::drag_out,
            commands::files::save_back,
            commands::settings::get_settings,
            commands::settings::set_cache_dir,
            commands::settings::clear_cache,
            commands::settings::set_check_updates,
            commands::settings::set_speed_limits,
            commands::settings::set_notify_when_done,
            commands::updates::check_for_update,
            commands::updates::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            // Unfinished transfers come back, paused, the next time.
            if let tauri::RunEvent::Exit = _event {
                _app.state::<transfers::TransferManager>().close(_app);
            }
            // macOS: the Dock icon stays after the window hides to the menu bar;
            // clicking it should bring the window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { has_visible_windows: false, .. } = _event {
                show_main_window(_app);
            }
        });
}
