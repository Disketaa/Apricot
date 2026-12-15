mod commands;
mod models;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::projects::list_projects,
            commands::projects::delete_project,
            commands::projects::delete_project_photo,
            commands::projects::create_project,
            commands::projects::import_project_photos,
            commands::projects::save_project_result,
            commands::fs_io::list_photos,
            commands::fs_io::pick_photos,
            commands::thumbnails::generate_thumbnail,
            commands::bridge::stop_meitu,
            commands::bridge::check_bridge_status,
            commands::bridge::ensure_meitu_launched,
            commands::bridge::open_photo_in_meitu,
            commands::bridge::apply_meitu_auto,
            commands::bridge::save_meitu_photo,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                commands::bridge::shutdown_wsa();
            }
        });
}
