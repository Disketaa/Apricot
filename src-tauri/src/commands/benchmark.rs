use std::path::Path;

#[tauri::command]
pub async fn store_benchmark_export(
    app: tauri::AppHandle,
    source: String,
    run_id: String,
    worker: usize,
) -> Result<String, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        if run_id.is_empty()
            || run_id.len() > 64
            || !run_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err("Некорректный идентификатор запуска benchmark".into());
        }
        let source_path = Path::new(&source);
        if !source_path.is_file() {
            return Err("Экспортированный файл Meitu не найден".into());
        }
        let directory = app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("benchmark")
            .join(&run_id);
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let extension = source_path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("jpg");
        let target = directory.join(format!("worker_{worker}.{extension}"));
        if std::fs::rename(source_path, &target).is_err() {
            std::fs::copy(source_path, &target).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(source_path);
        }
        Ok(target.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}
