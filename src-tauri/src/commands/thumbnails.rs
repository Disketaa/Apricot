#[tauri::command]
pub fn generate_thumbnail(_source_path: String) -> Result<String, String> {
    Ok(String::new())
}
