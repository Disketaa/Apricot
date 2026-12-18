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
    #[serde(default)]
    pub applied_signature: Option<String>,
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
    pub applied_signature: Option<String>,
    pub thumbnail_path: Option<String>,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn root() -> Result<PathBuf, String> {
    dirs::picture_dir()
        .map(|path| path.join("Apricot"))
        .ok_or_else(|| "Не удалось найти папку изображений".to_string())
}

#[cfg(target_os = "windows")]
fn set_folder_icon(folder: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    fs::write(
        folder.join(".apricot.ico"),
        include_bytes!("../../resources/folder.ico"),
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        folder.join("desktop.ini"),
        "[.ShellClassInfo]\r\nIconResource=.apricot.ico,0\r\n",
    )
    .map_err(|e| e.to_string())?;
    for (flag, path) in [
        ("+s", folder.to_path_buf()),
        ("+h", folder.join("desktop.ini")),
        ("+s", folder.join("desktop.ini")),
        ("+h", folder.join(".apricot.ico")),
    ] {
        let status = std::process::Command::new("attrib")
            .arg(flag)
            .arg(path)
            .creation_flags(0x08000000)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Не удалось настроить значок папки".into());
        }
    }
    Ok(())
}
#[cfg(not(target_os = "windows"))]
fn set_folder_icon(_folder: &Path) -> Result<(), String> {
    Ok(())
}
#[cfg(target_os = "windows")]
fn hide(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let status = std::process::Command::new("attrib")
        .arg("+h")
        .arg(path)
        .creation_flags(0x08000000)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Не удалось скрыть служебный файл".into())
    }
}
#[cfg(not(target_os = "windows"))]
fn hide(_path: &Path) -> Result<(), String> {
    Ok(())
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
        fs::write(&target, fs::read(&temp).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        fs::remove_file(temp).map_err(|e| e.to_string())?;
    } else {
        fs::rename(temp, &target).map_err(|e| e.to_string())?;
    }
    hide(&target)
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
                applied_signature: x.applied_signature,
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
#[tauri::command]
pub async fn list_projects() -> Result<Vec<ProjectData>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let root = root()?;
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        if !root.join("desktop.ini").exists() {
            set_folder_icon(&root)?;
        }
        let mut projects = Vec::new();
        for item in fs::read_dir(root).map_err(|e| e.to_string())?.flatten() {
            if item.path().join("project.json").is_file() {
                let id = item.file_name().to_string_lossy().to_string();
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
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        fs::create_dir_all(folder.join(".thumbnails")).map_err(|e| e.to_string())?;
        hide(&folder.join(".thumbnails"))?;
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
            let source = PathBuf::from(&photo.path);
            if !source.is_absolute() || !source.is_file() {
                return Err("Исходный файл фотографии недоступен".into());
            }
            let original = photo.path;
            let thumbnail = format!(".thumbnails/{id}.png");
            thumb(&source, &base.join(&thumbnail))?;
            p.photos.push(ProjectPhoto {
                id,
                name: photo.name,
                original,
                processed: None,
                applied_signature: None,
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
    applied_signature: Option<String>,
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
        let result = format!("{}_{}_{}.{}", stem, photo.id, unique_id(), ext);
        fs::copy(&source, base.join(&result)).map_err(|e| e.to_string())?;
        let previous = photo.processed.replace(result);
        photo.applied_signature = applied_signature;
        write(&p)?;
        if let Some(previous) = previous {
            let path = Path::new(&previous);
            if path.components().count() == 1
                && matches!(
                    path.components().next(),
                    Some(std::path::Component::Normal(_))
                )
            {
                let _ = fs::remove_file(base.join(path));
            }
        }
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
        let thumbnail = checked_photo_file(&base, &photo.thumbnail, ".thumbnails")?;
        match fs::remove_file(&thumbnail) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Не удалось удалить миниатюру: {e}")),
        }
        project.photos.remove(index);
        write(&project)?;
        view(project)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn restore_project_photo(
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
        let photo = project
            .photos
            .iter_mut()
            .find(|photo| photo.id == photo_id)
            .ok_or("Фото не найдено")?;
        if photo.id.is_empty() || !photo.id.chars().all(|c| c.is_ascii_digit()) {
            return Err("Некорректный идентификатор фотографии".into());
        }
        let stem = Path::new(&photo.original)
            .file_stem()
            .and_then(|v| v.to_str())
            .ok_or("Некорректное имя фото")?;
        let prefix = format!("{stem}_{}_", photo.id);
        for entry in fs::read_dir(&base).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let generated = name
                .strip_prefix(&prefix)
                .and_then(|suffix| suffix.rsplit_once('.'))
                .is_some_and(|(timestamp, extension)| {
                    !timestamp.is_empty()
                        && timestamp.chars().all(|c| c.is_ascii_digit())
                        && !extension.is_empty()
                });
            if generated && entry.file_type().map_err(|e| e.to_string())?.is_file() {
                fs::remove_file(entry.path())
                    .map_err(|e| format!("Не удалось удалить обработанный файл: {e}"))?;
            }
        }
        photo.processed = None;
        photo.applied_signature = None;
        write(&project)?;
        view(project)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn open_project_folder(project_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let folder = checked_project_dir(&project_id)?;
        tauri_plugin_opener::open_path(folder, None::<&str>).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
