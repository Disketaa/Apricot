mod commands;
mod models;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|_app| {
            tauri::async_runtime::spawn_blocking(|| {
                use commands::adb_connection::{adb_path, ensure_adb_connected};

                let result = adb_path().and_then(|adb| ensure_adb_connected(&adb));

                match result {
                    Ok(()) => eprintln!("[Apricot][startup] ADB ready"),
                    Err(error) => {
                        eprintln!("[Apricot][startup] {error}");
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::projects::list_projects,
            commands::projects::delete_project,
            commands::projects::delete_project_photo,
            commands::projects::create_project,
            commands::projects::import_project_photos,
            commands::projects::save_project_result,
            commands::fs_io::list_photos,
            commands::fs_io::pick_photos,
            commands::fs_io::macro_reference_photo,
            commands::thumbnails::generate_thumbnail,
            commands::bridge::meitu_preview,
            commands::bridge::meitu_preview_tap,
            commands::bridge::replay_meitu_macro,
            commands::bridge::stop_meitu,
            commands::bridge::check_bridge_status,
            commands::bridge::ensure_meitu_launched,
            commands::bridge::open_photo_in_meitu,
            commands::bridge::apply_meitu_auto,
            commands::bridge::save_meitu_photo,
        ])
        .on_window_event(|window, event| {
            if window.label() == "main"
                && matches!(event, tauri::WindowEvent::CloseRequested { .. })
            {
                commands::adb_connection::begin_app_shutdown();
                commands::bridge::shutdown_wsa();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
