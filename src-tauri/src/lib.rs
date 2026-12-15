mod commands;
mod models;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::fs_io::list_photos,
            commands::thumbnails::generate_thumbnail,
            commands::bridge::check_bridge_status,
            commands::bridge::capture_meitu_preview,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
