// A detached Windows dev console may close its output pipe while an operation
// owns a runtime lock. Standard print macros panic on I/O errors; diagnostics
// must never poison processing state. Keep the existing call sites and output.
macro_rules! eprintln {
    () => { $crate::console_log::stderr(format_args!("")) };
    ($($arg:tt)*) => { $crate::console_log::stderr(format_args!($($arg)*)) };
}

mod commands;
mod console_log;
mod models;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    commands::processing_notification::set_process_identity();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            use tauri::Manager;

            if let Some(window) = app.get_webview_window("main") {
                window.set_title("Apricot")?;
            }
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                use commands::adb_connection::{adb_path, ensure_adb_connected};

                let result = adb_path().and_then(|adb| {
                    ensure_adb_connected(&adb)?;
                    commands::bridge::recover_android_animations_at_startup(&app_handle, &adb)
                });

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
            commands::project_diagnostics::save_project_diagnostic,
            commands::project_diagnostics::read_latest_project_diagnostic,
            commands::projects::list_projects,
            commands::projects::open_project_folder,
            commands::projects::delete_project,
            commands::projects::delete_project_photo,
            commands::projects::restore_project_photo,
            commands::projects::create_project,
            commands::projects::import_project_photos,
            commands::projects::save_project_result,
            commands::projects::set_project_photos_liked,
            commands::fs_io::list_photos,
            commands::fs_io::pick_photos,
            commands::fs_io::macro_reference_photo,
            commands::thumbnails::generate_thumbnail,
            commands::bridge::refresh_meitu_capture_geometry,
            commands::meitu_live_capture::start_meitu_live_capture,
            commands::meitu_live_capture::meitu_live_frame,
            commands::meitu_live_capture::stop_meitu_live_capture,
            commands::bridge::meitu_preview_tap,
            commands::meitu_live_capture::meitu_preview_touch,
            commands::bridge::replay_meitu_macro,
            commands::bridge::meitu_template_probe::inspect_meitu_template,
            commands::bridge::meitu_benchmark_inputs::pick_meitu_benchmark_inputs,
            commands::bridge::meitu_benchmark_inputs::release_meitu_benchmark_inputs,
            commands::bridge::set_meitu_visual_trace,
            commands::bridge::cancel_meitu_replay,
            commands::bridge::stop_meitu,
            commands::bridge::project_manual_meitu::get_project_manual_meitu_session,
            commands::bridge::project_manual_meitu::open_project_manual_meitu,
            commands::bridge::project_manual_meitu::project_manual_meitu_is_open,
            commands::bridge::project_manual_meitu::save_project_manual_meitu,
            commands::bridge::project_manual_meitu::close_project_manual_meitu,
            commands::bridge::start_meitu_project_batch,
            commands::bridge::reserve_android_animation_batch,
            commands::bridge::finish_android_animation_batch,
            commands::bridge::prepare_meitu_project_batch,
            commands::bridge::confirm_meitu_project_export,
            commands::bridge::recover_meitu_project_open,
            commands::bridge::recover_meitu_project_runtime,
            commands::bridge::finish_meitu_project_batch,
            commands::processing_notification::notify_processing_terminal,
            commands::processing_notification::test_processing_notification,
            commands::bridge::cleanup_meitu_project_storage,
            commands::bridge::check_bridge_status,
            commands::bridge::ensure_meitu_launched,
            commands::bridge::open_meitu_consent,
            commands::bridge::open_photo_in_meitu,
            commands::bridge::apply_meitu_auto,
            commands::bridge::save_meitu_photo,
            commands::benchmark::store_benchmark_export,
            commands::meitu_live_capture::benchmark_preview_frame,
            commands::benchmark_telemetry::benchmark_telemetry_start,
            commands::benchmark_telemetry::benchmark_telemetry_sample,
            commands::benchmark_telemetry::benchmark_telemetry_stop,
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
                                commands::meitu_visual_trace::finish_on_exit();
                                commands::adb_connection::complete_app_shutdown();
                                app_handle.exit(exit_code);
                            });
                        }
                        #[cfg(debug_assertions)]
                        {
                            let _ = (api, code, app);
                            commands::bridge::stop_meitu_on_exit();
                            commands::meitu_visual_trace::finish_on_exit();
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
