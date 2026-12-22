use std::path::{Path, PathBuf};

pub(super) fn run_directory(app: &tauri::AppHandle, run_id: &str) -> Result<PathBuf, String> {
    use tauri::Manager;
    if run_id.is_empty()
        || run_id.len() > 64
        || !run_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err("Некорректный идентификатор запуска benchmark".into());
    }
    Ok(app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("benchmark")
        .join(run_id))
}

#[tauri::command]
pub async fn store_benchmark_export(
    app: tauri::AppHandle,
    source: String,
    run_id: String,
    worker: usize,
    job_id: usize,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let directory = run_directory(&app, &run_id)?;
        let source_path = Path::new(&source);
        if !source_path.is_file() {
            return Err("Экспортированный файл Meitu не найден".into());
        }
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let extension = source_path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("jpg");
        let target = directory.join(format!("job_{job_id}_worker_{worker}.{extension}"));
        let store_started = std::time::Instant::now();
        store_output(source_path, &target)?;
        let host_store_us = store_started.elapsed().as_micros();
        let persisted = target.to_string_lossy().into_owned();
        // Same staged-token identity as a saved Project. If confirmation IPC
        // is interrupted, recovery can prove this exact stored benchmark job.
        if let Err(error) = crate::commands::projects::root().and_then(|root| {
            super::storage_hygiene::reconcile_export_journal_host_path(&root, &source, &persisted)
                .and_then(|matched| {
                    matched
                        .then_some(())
                        .ok_or("export journal did not match".into())
                })
        }) {
            eprintln!("[storage] benchmark host result saved; export journal update: {error}");
        }
        eprintln!("[export.store.split] host_store_us={host_store_us}");
        Ok(persisted)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(super) fn store_output(source_path: &Path, target: &Path) -> Result<(), String> {
    let mut input = std::fs::File::open(source_path).map_err(|e| e.to_string())?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|e| e.to_string())?;
    if let Err(error) = std::io::copy(&mut input, &mut output) {
        drop(output);
        let _ = std::fs::remove_file(target);
        return Err(error.to_string());
    }
    drop(output);
    drop(input);
    let _ = std::fs::remove_file(source_path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_output_is_never_overwritten() {
        let directory = std::env::temp_dir().join(format!(
            "apricot-output-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let source = directory.join("source.jpg");
        let target = directory.join("job_1_worker_0.jpg");
        std::fs::write(&source, b"new").unwrap();
        std::fs::write(&target, b"original").unwrap();
        assert!(store_output(&source, &target).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        assert_eq!(std::fs::read(&source).unwrap(), b"new");
        std::fs::remove_file(source).unwrap();
        std::fs::remove_file(target).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
}
