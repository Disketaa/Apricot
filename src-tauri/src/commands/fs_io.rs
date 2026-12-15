use crate::models::PhotoItem;

#[tauri::command]
pub fn list_photos(_dir_path: String) -> Result<Vec<PhotoItem>, String> {
    Ok(Vec::new())
}
