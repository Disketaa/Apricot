use crate::models::PhotoItem;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

static PROJECT_IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
const FAVORITES_DIR: &str = "Понравившиеся";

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
    #[serde(default)]
    pub liked: bool,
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
    pub liked: bool,
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoritesUpdate {
    project: ProjectData,
    failures: Vec<String>,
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
/// Resolve the original from authoritative project metadata, never from a template IPC path.
pub(super) fn pin_project_original(
    project_id: &str,
    photo_id: &str,
) -> Result<(PathBuf, fs::File), String> {
    let _guard = PROJECT_IO_LOCK.lock().map_err(|error| error.to_string())?;
    checked_project_dir(project_id)?;
    let project = read(project_id)?;
    if project.id != project_id {
        return Err("Meitu: project metadata identity mismatch".into());
    }
    let mut matching = project.photos.iter().filter(|photo| photo.id == photo_id);
    let original = &matching
        .next()
        .ok_or("Meitu: project photo not found")?
        .original;
    if matching.next().is_some() {
        return Err("Meitu: ambiguous project photo identity".into());
    }
    let path = fs::canonicalize(dir(project_id)?.join(original))
        .map_err(|error| format!("Meitu: project original unavailable: {error}"))?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Read-only pin prevents replacement or writes between decoding the
        // reference and ADB reading the same original.
        options.share_mode(1);
    }
    let file = options
        .open(&path)
        .map_err(|error| format!("Meitu: project original unavailable: {error}"))?;
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
    {
        return Err("Meitu: project original is not a nonempty file".into());
    }
    Ok((path, file))
}

fn write(p: &Project) -> Result<(), String> {
    write_project(&dir(&p.id)?, p)
}

fn write_project(folder: &Path, p: &Project) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?;
    let temp = folder.join("project.json.tmp");
    fs::write(&temp, data).map_err(|e| e.to_string())?;
    let target = folder.join("project.json");
    if target.exists() {
        fs::write(&target, fs::read(&temp).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let _ = fs::remove_file(temp);
    } else {
        fs::rename(temp, &target).map_err(|e| e.to_string())?;
    }
    if let Err(error) = hide(&target) {
        eprintln!("Не удалось скрыть файл проекта: {error}");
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
                applied_signature: x.applied_signature,
                thumbnail_path: Some(path(&x.thumbnail)),
                liked: x.liked,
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
        fs::create_dir(folder.join(FAVORITES_DIR)).map_err(|e| e.to_string())?;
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
                liked: false,
            });
            write(&p)?;
        }
        view(p)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn cleanup_project_staging(source: &Path, staging_dir: Option<&Path>, preserve: bool) {
    if !preserve && staging_dir == source.parent() {
        let _ = fs::remove_file(source);
    }
}

#[tauri::command]
pub async fn save_project_result(
    project_id: String,
    photo_id: String,
    source: String,
    applied_signature: Option<String>,
) -> Result<ProjectData, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let started = std::time::Instant::now();
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let mut p = read(&project_id)?;
        let base = checked_project_dir(&project_id)?;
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
        let name = format!("{}_{}_{}.{}", stem, photo.id, unique_id(), ext);
        let original_copy = if photo.liked && photo.processed.is_none() {
            Some(favorite_original(&base, photo)?)
        } else {
            None
        };
        let result = if photo.liked {
            favorites_dir(&base)?;
            format!("{FAVORITES_DIR}/{name}")
        } else {
            name
        };
        fs::copy(&source, base.join(&result)).map_err(|e| e.to_string())?;
        let previous = photo.processed.replace(result.clone());
        photo.applied_signature = applied_signature;
        if let Err(error) = write(&p) {
            let _ = fs::remove_file(base.join(result));
            return Err(error);
        }
        let persisted_path = base.join(&result).to_string_lossy().into_owned();
        let project_root = root();
        let mut preserve_staging = false;
        match &project_root {
            Ok(root) => {
                match crate::commands::storage_hygiene::reconcile_export_journal_host_path(
                    root,
                    &source,
                    &persisted_path,
                ) {
                    Ok(true) => {}
                    Ok(false) => {
                        preserve_staging = true;
                        eprintln!(
                            "[storage] project export journal did not match; staging preserved"
                        );
                    }
                    Err(error) => {
                        preserve_staging = true;
                        eprintln!(
                            "[storage] project save could not update export journal: {error}"
                        );
                    }
                }
            }
            Err(error) => {
                preserve_staging = true;
                eprintln!("[storage] project save could not resolve export journal: {error}");
            }
        }
        if let Some(path) = previous
            .and_then(|path| checked_result(&base, &path).ok())
            .or(original_copy)
        {
            let _ = fs::remove_file(path);
        }
        let staging_dir = project_root
            .as_ref()
            .ok()
            .map(|root| root.join(".meitu-temp"));
        // A missing or failed journal reconciliation must leave the staging
        // file available for recovery instead of deleting the only copy.
        cleanup_project_staging(Path::new(&source), staging_dir.as_deref(), preserve_staging);
        let result = view(p);
        eprintln!(
            "[audit] photo.project_save_ms={}",
            started.elapsed().as_millis()
        );
        result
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

fn favorites_dir(base: &Path) -> Result<PathBuf, String> {
    let path = base.join(FAVORITES_DIR);
    fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    if fs::canonicalize(&path).map_err(|e| e.to_string())? != path {
        return Err("Некорректная папка понравившихся фото".into());
    }
    Ok(path)
}

fn favorite_original(base: &Path, photo: &ProjectPhoto) -> Result<PathBuf, String> {
    if !valid_id(&photo.id) {
        return Err("Некорректный идентификатор фотографии".into());
    }
    let name = Path::new(&photo.original)
        .file_name()
        .ok_or("Некорректное имя фото")?
        .to_string_lossy();
    Ok(favorites_dir(base)?.join(format!("{}_{name}", photo.id)))
}

fn checked_result(base: &Path, relative: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    let mut parts = Path::new(relative).components();
    if matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none() {
        return Ok(base.join(relative));
    }
    checked_photo_file(base, relative, FAVORITES_DIR)
}

fn copy_original(original: &Path, destination: &Path) -> Result<(), String> {
    let mut source = fs::File::open(original).map_err(|e| e.to_string())?;
    let mut target = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|e| e.to_string())?;
    if let Err(error) = std::io::copy(&mut source, &mut target) {
        drop(target);
        let _ = fs::remove_file(destination);
        return Err(error.to_string());
    }
    Ok(())
}

fn move_photo_file(source: &Path, target: &Path) -> Result<(), String> {
    if target.symlink_metadata().is_ok() {
        return Err("В папке назначения уже есть одноимённый файл".into());
    }
    fs::rename(source, target).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_project_photos_liked(
    project_id: String,
    photo_ids: Vec<String>,
    liked: bool,
) -> Result<FavoritesUpdate, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|e| e.to_string())?;
        let base = checked_project_dir(&project_id)?;
        let mut project = read(&project_id)?;
        if project.id != project_id {
            return Err("Данные проекта не соответствуют папке".into());
        }
        let mut failures = Vec::new();
        for photo_id in photo_ids {
            if let Err(error) = set_photo_liked(&base, &mut project, &photo_id, liked) {
                let name = project
                    .photos
                    .iter()
                    .find(|photo| photo.id == photo_id)
                    .map_or(photo_id.as_str(), |photo| photo.name.as_str());
                failures.push(format!("{name}: {error}"));
            }
        }
        Ok(FavoritesUpdate {
            project: view(project)?,
            failures,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn set_photo_liked(
    base: &Path,
    project: &mut Project,
    photo_id: &str,
    liked: bool,
) -> Result<(), String> {
    let index = project
        .photos
        .iter()
        .position(|photo| photo.id == photo_id)
        .ok_or("Фото не найдено")?;
    let mut photo = project.photos[index].clone();
    if photo.liked == liked {
        return Ok(());
    }

    let mut moved = None;
    let mut copied = None;
    let mut cleanup = None;
    if let Some(result) = &photo.processed {
        let source = checked_result(base, result)?;
        let name = source.file_name().ok_or("Некорректное имя фото")?;
        let target = if liked {
            favorites_dir(base)?
        } else {
            base.to_path_buf()
        }
        .join(name);
        let relative = target.strip_prefix(base).map_err(|e| e.to_string())?;
        if source != target {
            move_photo_file(&source, &target)?;
        }
        photo.processed = Some(relative.to_string_lossy().to_string());
        if source != target {
            moved = Some((source, target));
        }
    } else {
        let copy = favorite_original(base, &photo)?;
        if liked {
            copy_original(&base.join(&photo.original), &copy)?;
            copied = Some(copy);
        } else if copy.try_exists().map_err(|e| e.to_string())? {
            let staged = base.join(format!(".favorite-{}.tmp", unique_id()));
            move_photo_file(&copy, &staged)?;
            cleanup = Some(staged.clone());
            moved = Some((copy, staged));
        }
    }
    photo.liked = liked;
    let previous = std::mem::replace(&mut project.photos[index], photo);
    if let Err(error) = write_project(base, project) {
        project.photos[index] = previous;
        if let Some((source, target)) = moved {
            move_photo_file(&target, &source)
                .map_err(|rollback| format!("{error}. Не удалось вернуть файл: {rollback}"))?;
        }
        if let Some(path) = copied {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    if let Some(path) = cleanup {
        let _ = fs::remove_file(path);
    }
    Ok(())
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
        let mut moved = None;
        if photo.liked {
            let source = match &photo.processed {
                Some(result) => checked_result(&base, result)?,
                None => favorite_original(&base, photo)?,
            };
            if source.parent() != Some(&base) && source.try_exists().map_err(|e| e.to_string())? {
                let target = if photo.processed.is_some() {
                    base.join(source.file_name().ok_or("Некорректное имя фото")?)
                } else {
                    base.join(format!(".favorite-{}.tmp", unique_id()))
                };
                move_photo_file(&source, &target)?;
                moved = Some((source, target, photo.processed.is_none()));
            }
        }
        project.photos.remove(index);
        if let Err(error) = write(&project) {
            if let Some((source, target, _)) = moved {
                move_photo_file(&target, &source)
                    .map_err(|rollback| format!("{error}. Не удалось вернуть файл: {rollback}"))?;
            }
            return Err(error);
        }
        let _ = fs::remove_file(thumbnail);
        if let Some((_, target, true)) = moved {
            let _ = fs::remove_file(target);
        }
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
        let mut folders = vec![base.clone()];
        let original_copy = if photo.liked && photo.processed.is_some() {
            folders.push(favorites_dir(&base)?);
            let copy = favorite_original(&base, photo)?;
            copy_original(&base.join(&photo.original), &copy)?;
            Some(copy)
        } else {
            None
        };
        photo.processed = None;
        photo.applied_signature = None;
        if let Err(error) = write(&project) {
            if let Some(path) = original_copy {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
        for entry in folders
            .into_iter()
            .map(fs::read_dir)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
            .into_iter()
            .flatten()
        {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_is_preserved_when_journal_reconciliation_fails() -> Result<(), String> {
        let directory = std::env::temp_dir().join(format!("apricot-staging-test-{}", unique_id()));
        let staging = directory.join(".meitu-temp");
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let source = staging.join("scenario.jpg");
        fs::write(&source, b"export").map_err(|e| e.to_string())?;

        cleanup_project_staging(&source, Some(&staging), true);
        assert!(source.is_file());
        cleanup_project_staging(&source, Some(&staging), false);
        assert!(!source.exists());
        fs::remove_dir_all(&directory).map_err(|e| e.to_string())
    }

    #[test]
    fn favorite_files_follow_the_persisted_like_state() -> Result<(), String> {
        let directory =
            std::env::temp_dir().join(format!("apricot-favorites-test-{}", unique_id()));
        fs::create_dir(&directory).map_err(|e| e.to_string())?;
        let result = (|| {
            let base = fs::canonicalize(&directory).map_err(|e| e.to_string())?;
            let original = base.join("original.jpg");
            let processed = base.join("processed.jpg");
            fs::write(&original, b"original").map_err(|e| e.to_string())?;
            fs::write(&processed, b"processed").map_err(|e| e.to_string())?;
            let mut project = Project {
                id: "favorites-test".into(),
                name: "Favorites test".into(),
                photos: vec![
                    ProjectPhoto {
                        id: "1".into(),
                        name: "Original".into(),
                        original: original.to_string_lossy().into_owned(),
                        processed: None,
                        applied_signature: None,
                        thumbnail: ".thumbnails/1.png".into(),
                        liked: false,
                    },
                    ProjectPhoto {
                        id: "2".into(),
                        name: "Processed".into(),
                        original: original.to_string_lossy().into_owned(),
                        processed: Some("processed.jpg".into()),
                        applied_signature: None,
                        thumbnail: ".thumbnails/2.png".into(),
                        liked: false,
                    },
                ],
            };
            for id in ["1", "2"] {
                set_photo_liked(&base, &mut project, id, true)?;
            }
            let folder = base.join(FAVORITES_DIR);
            assert!(original.is_file());
            assert!(folder.join("1_original.jpg").is_file());
            assert!(folder.join("processed.jpg").is_file());
            assert!(!processed.exists());
            let manifest = fs::read(base.join("project.json")).map_err(|e| e.to_string())?;
            project = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
            assert!(project.photos.iter().all(|photo| photo.liked));
            for id in ["1", "2"] {
                set_photo_liked(&base, &mut project, id, false)?;
            }
            assert!(original.is_file());
            assert!(processed.is_file());
            assert_eq!(fs::read_dir(folder).map_err(|e| e.to_string())?.count(), 0);
            Ok(())
        })();
        let removal = fs::remove_dir_all(&directory).map_err(|e| e.to_string());
        result.and(removal)
    }
}
