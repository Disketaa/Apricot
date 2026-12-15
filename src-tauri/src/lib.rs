mod commands;
mod models;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::fs_io::list_photos,
            commands::fs_io::pick_photo,
            commands::thumbnails::generate_thumbnail,
            commands::bridge::check_bridge_status,
            commands::bridge::ensure_meitu_launched,
            commands::bridge::open_photo_in_meitu,
            commands::bridge::apply_meitu_auto,
            commands::bridge::save_meitu_photo,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
