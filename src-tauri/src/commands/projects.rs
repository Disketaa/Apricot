use crate::models::PhotoItem;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

static PROJECT_IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub photos: Vec<ProjectPhoto>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPhoto {
    pub id: String,
    pub name: String,
    pub original: String,
    pub processed: Option<String>,
    pub thumbnail: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectData {
    pub id: String,
    pub name: String,
    pub modified_at: u64,
    pub photos: Vec<ProjectPhotoView>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPhotoView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub processed_path: Option<String>,
    pub thumbnail_path: Option<String>,
    pub width: u32,
    pub height: u32,
}

fn root() -> Result<PathBuf, String> {
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("Project directory not found")?
        .join("projects"))
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.chars().any(|c| {
            matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        })
        && !id.ends_with([' ', '.'])
}
fn dir(id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("Некорректное имя проекта".into());
    }
    Ok(root()?.join(id))
}
fn unique_id() -> String {
    format!(
        "{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
fn read(id: &str) -> Result<Project, String> {
    let data = fs::read(dir(id)?.join("project.json")).map_err(|e| e.to_string())?;
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}
fn write(p: &Project) -> Result<(), String> {
    let folder = dir(&p.id)?;
    let data = serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?;
    let temp = folder.join("project.json.tmp");
    fs::write(&temp, data).map_err(|e| e.to_string())?;
    let target = folder.join("project.json");
    if target.exists() {
        fs::copy(&temp, &target).map_err(|e| e.to_string())?;
        fs::remove_file(temp).map_err(|e| e.to_string())?;
    } else {
        fs::rename(temp, target).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn modified_at_ms(id: &str) -> u64 {
    fs::metadata(dir(id).unwrap_or_default().join("project.json"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
fn view(p: Project) -> Result<ProjectData, String> {
    let base = dir(&p.id)?;
    let path = |s: &str| base.join(s).to_string_lossy().to_string();
    let modified_at = modified_at_ms(&p.id);
    Ok(ProjectData {
        id: p.id,
        name: p.name,
        modified_at,
        photos: p
            .photos
            .into_iter()
            .map(|x| ProjectPhotoView {
                id: x.id,
                name: x.name,
                path: path(&x.original),
                processed_path: x.processed.as_deref().map(&path),
                thumbnail_path: Some(path(&x.thumbnail)),
                width: 0,
                height: 0,
            })
            .collect(),
    })
}
fn thumb(src: &Path, dst: &Path) -> Result<(), String> {
    let img = image::open(src).map_err(|e| format!("Не удалось прочитать изображение: {e}"))?;
    img.thumbnail(256, 256).save(dst).map_err(|e| e.to_string())
}
fn migrate_legacy_projects() -> Result<(), String> {
    let new_root = root()?;
    fs::create_dir_all(&new_root).map_err(|e| e.to_string())?;
    let old_root = new_root
        .parent()
        .ok_or("Project directory not found")?
        .join("output");
    if !old_root.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(old_root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let old_dir = entry.path();
        let id = entry.file_name().to_string_lossy().to_string();
        if !valid_id(&id)
            || !entry.file_type().map_err(|e| e.to_string())?.is_dir()
            || !old_dir.join("project.json").is_file()
        {
            continue;
        }
        let target = new_root.join(&id);
        if target.exists() {
            return Err(format!(
                "Не удалось перенести проект «{id}»: папка уже существует в projects"
            ));
        }
        fs::rename(&old_dir, &target)
            .map_err(|e| format!("Не удалось перенести проект «{id}»: {e}"))?;
    }
    Ok(())
}

fn migrate_project_paths(id: &str) -> Result<(), String> {
    let base = dir(id)?;
    let mut project = read(id)?;
    let mut renamed = Vec::new();
    for (old, new) in [("До", "before"), ("После", "after")] {
        if base.join(old).exists() && base.join(new).exists() {
            return Err(format!(
                "Не удалось переименовать папку {old}: {new} уже существует"
            ));
        }
    }
    for (old, new) in [("До", "before"), ("После", "after")] {
        let from = base.join(old);
        let to = base.join(new);
        if from.exists() {
            if to.exists() {
                return Err(format!(
                    "Не удалось переименовать папку {old}: {new} уже существует"
                ));
            }
            if let Err(error) = fs::rename(&from, &to) {
                for (from, to) in renamed.into_iter().rev() {
                    let _ = fs::rename(to, from);
                }
                return Err(error.to_string());
            }
            renamed.push((from, to));
        }
        for photo in &mut project.photos {
            if let Some(tail) = photo.original.strip_prefix(&format!("{old}/")) {
                photo.original = format!("{new}/{tail}");
            }
            if let Some(path) = &mut photo.processed
                && let Some(tail) = path.strip_prefix(&format!("{old}/"))
            {
                *path = format!("{new}/{tail}");
            }
        }
    }
    if !renamed.is_empty()
        && let Err(error) = write(&project)
    {
        for (from, to) in renamed.into_iter().rev() {
            let _ = fs::rename(to, from);
        }
        return Err(error);
    }
    Ok(())
}
#[tauri::command]
pub async fn list_projects() -> Result<Vec<ProjectData>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        migrate_legacy_projects()?;
        let root = root()?;
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let mut projects = Vec::new();
        for item in fs::read_dir(root).map_err(|e| e.to_string())?.flatten() {
            if item.path().join("project.json").is_file() {
                let id = item.file_name().to_string_lossy().to_string();
                migrate_project_paths(&id)?;
                if let Ok(p) = read(&id) {
                    projects.push(view(p)?);
                }
            }
        }
        projects.sort_by_key(|a| a.name.to_lowercase());
        Ok(projects)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn create_project(name: String) -> Result<ProjectData, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let name = name.trim().to_string();
        let folder = dir(&name)?;
        if folder.exists() {
            return Err("Проект с таким именем уже существует".into());
        }
        fs::create_dir_all(folder.join("before")).map_err(|e| e.to_string())?;
        fs::create_dir_all(folder.join("after")).map_err(|e| e.to_string())?;
        fs::create_dir_all(folder.join(".thumbnails")).map_err(|e| e.to_string())?;
        let p = Project {
            id: name.clone(),
            name,
            photos: vec![],
        };
        write(&p)?;
        view(p)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn import_project_photos(
    project_id: String,
    photos: Vec<PhotoItem>,
) -> Result<ProjectData, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let mut p = read(&project_id)?;
        let base = dir(&project_id)?;
        for photo in photos {
            let id = unique_id();
            let ext = Path::new(&photo.path)
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("jpg");
            let stem = Path::new(&photo.name)
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or("photo");
            let stem: String = stem
                .chars()
                .map(|c| {
                    if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                        || c.is_control()
                    {
                        '_'
                    } else {
                        c
                    }
                })
                .take(80)
                .collect();
            let original = format!("before/{stem}_{id}.{ext}");
            let thumbnail = format!(".thumbnails/{id}.png");
            fs::copy(&photo.path, base.join(&original)).map_err(|e| e.to_string())?;
            thumb(&base.join(&original), &base.join(&thumbnail))?;
            p.photos.push(ProjectPhoto {
                id,
                name: photo.name,
                original,
                processed: None,
                thumbnail,
            });
            write(&p)?;
        }
        view(p)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn save_project_result(
    project_id: String,
    photo_id: String,
    source: String,
) -> Result<ProjectData, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let mut p = read(&project_id)?;
        let base = dir(&project_id)?;
        let photo = p
            .photos
            .iter_mut()
            .find(|x| x.id == photo_id)
            .ok_or("Фото не найдено в проекте")?;
        let ext = Path::new(&source)
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("jpg");
        let stem = Path::new(&photo.original)
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("photo");
        let result = format!("after/{}_{}.{}", stem, unique_id(), ext);
        fs::copy(&source, base.join(&result)).map_err(|e| e.to_string())?;
        photo.processed = Some(result);
        write(&p)?;
        if Path::new(&source).parent() == Some(root()?.join(".meitu-temp").as_path()) {
            let _ = fs::remove_file(&source);
        }
        view(p)
    })
    .await
    .map_err(|e| e.to_string())?
}

// Only operate on real project directories directly inside output, never on a junction.
fn checked_project_dir(id: &str) -> Result<PathBuf, String> {
    let folder = dir(id)?;
    let metadata = fs::symlink_metadata(&folder).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("Папка проекта недоступна или является ссылкой".into());
    }
    let resolved_root = fs::canonicalize(root()?).map_err(|e| e.to_string())?;
    let resolved_folder = fs::canonicalize(&folder).map_err(|e| e.to_string())?;
    if resolved_folder.parent() != Some(resolved_root.as_path()) {
        return Err("Папка проекта находится вне projects".into());
    }
    Ok(resolved_folder)
}

fn checked_photo_file(base: &Path, relative: &str, expected_dir: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    let mut parts = path.components();
    if parts.next() != Some(std::path::Component::Normal(expected_dir.as_ref()))
        || !matches!(parts.next(), Some(std::path::Component::Normal(_)))
        || parts.next().is_some()
    {
        return Err("Некорректный путь к файлу проекта".into());
    }
    let folder = base.join(expected_dir);
    let metadata = fs::symlink_metadata(&folder).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink()
        || fs::canonicalize(&folder)
            .map_err(|e| e.to_string())?
            .parent()
            != Some(base)
    {
        return Err("Некорректная папка фотографий".into());
    }
    Ok(base.join(path))
}

#[tauri::command]
pub async fn delete_project(project_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let folder = checked_project_dir(&project_id)?;
        let project = read(&project_id)?;
        if project.id != project_id {
            return Err("Данные проекта не соответствуют папке".into());
        }
        fs::remove_dir_all(folder).map_err(|e| format!("Не удалось удалить проект: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn delete_project_photo(
    project_id: String,
    photo_id: String,
) -> Result<ProjectData, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let base = checked_project_dir(&project_id)?;
        let mut project = read(&project_id)?;
        if project.id != project_id {
            return Err("Данные проекта не соответствуют папке".into());
        }
        let index = project
            .photos
            .iter()
            .position(|p| p.id == photo_id)
            .ok_or("Фото не найдено")?;
        let photo = &project.photos[index];
        let original = checked_photo_file(&base, &photo.original, "before")?;
        let thumbnail = checked_photo_file(&base, &photo.thumbnail, ".thumbnails")?;
        let mut files = vec![original.clone(), thumbnail];
        if let Some(result) = &photo.processed {
            files.push(checked_photo_file(&base, result, "after")?);
        }
        // Every exported version uses the original stem followed by an underscore and timestamp.
        let stem = original
            .file_stem()
            .and_then(|v| v.to_str())
            .ok_or("Некорректное имя фото")?;
        if photo.id.is_empty()
            || !photo.id.chars().all(|c| c.is_ascii_digit())
            || !stem.ends_with(&format!("_{}", photo.id))
        {
            return Err("Некорректный идентификатор фотографии".into());
        }
        let result_dir = base.join("after");
        if result_dir.exists() {
            let check = format!("after/{}_placeholder.jpg", stem);
            checked_photo_file(&base, &check, "after")?;
            let prefix = format!("{stem}_");
            for entry in fs::read_dir(result_dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if entry.file_name().to_string_lossy().starts_with(&prefix)
                    && entry.file_type().map_err(|e| e.to_string())?.is_file()
                {
                    files.push(entry.path());
                }
            }
        }
        files.sort();
        files.dedup();
        for path in files {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Не удалось удалить {}: {e}", path.display())),
            }
        }
        project.photos.remove(index);
        write(&project)?;
        view(project)
    })
    .await
    .map_err(|e| e.to_string())?
}
