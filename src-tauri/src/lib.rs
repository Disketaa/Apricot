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
            commands::projects::open_project_folder,
            commands::projects::delete_project,
            commands::projects::delete_project_photo,
            commands::projects::restore_project_photo,
            commands::projects::create_project,
            commands::projects::import_project_photos,
            commands::projects::save_project_result,
            commands::fs_io::list_photos,
            commands::fs_io::pick_photos,
            commands::fs_io::macro_reference_photo,
            commands::thumbnails::generate_thumbnail,
            commands::bridge::refresh_meitu_capture_geometry,
            commands::meitu_live_capture::start_meitu_live_capture,
            commands::meitu_live_capture::meitu_live_frame,
            commands::meitu_live_capture::stop_meitu_live_capture,
            commands::bridge::meitu_preview_tap,
            commands::bridge::meitu_preview_swipe,
            commands::bridge::replay_meitu_macro,
            commands::bridge::cancel_meitu_replay,
            commands::bridge::stop_meitu,
            commands::bridge::start_meitu_project_batch,
            commands::bridge::confirm_meitu_project_export,
            commands::bridge::finish_meitu_project_batch,
            commands::bridge::check_bridge_status,
            commands::bridge::ensure_meitu_launched,
            commands::bridge::open_photo_in_meitu,
            commands::bridge::apply_meitu_auto,
            commands::bridge::save_meitu_photo,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                use commands::adb_connection::ExitRequestDecision;
                match commands::adb_connection::begin_exit_request() {
                    ExitRequestDecision::StartShutdown => {
                        #[cfg(not(debug_assertions))]
                        {
                            api.prevent_exit();
                            let app_handle = app.clone();
                            let exit_code = code.unwrap_or(0);
                            tauri::async_runtime::spawn_blocking(move || {
                                commands::bridge::stop_meitu_on_exit();
                                let result = commands::adb_connection::shutdown_wsa();
                                commands::adb_connection::complete_app_shutdown();
                                match result {
                                    Ok(elapsed_ms) => {
                                        commands::adb_connection::log_shutdown(&format!(
                                            "Apricot exit after WSA cleanup elapsed_ms={elapsed_ms}"
                                        ));
                                        app_handle.exit(exit_code);
                                    }
                                    Err(error) => {
                                        eprintln!("[Apricot][shutdown] {error}");
                                        app_handle.exit(1);
                                    }
                                }
                            });
                        }
                        #[cfg(debug_assertions)]
                        {
                            let _ = (api, code, app);
                            commands::bridge::stop_meitu_on_exit();
                            let _ = commands::adb_connection::shutdown_wsa();
                            commands::adb_connection::complete_app_shutdown();
                        }
                    }
                    ExitRequestDecision::SuppressExit => {
                        // Cleanup already running: hold the exit, start nothing.
                        #[cfg(not(debug_assertions))]
                        api.prevent_exit();
                        #[cfg(debug_assertions)]
                        let _ = &api;
                    }
                    ExitRequestDecision::AllowExit => {
                        // Cleanup finished: let this exit request proceed.
                    }
                }
            }
        });
}
