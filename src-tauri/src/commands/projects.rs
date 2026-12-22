use crate::models::PhotoItem;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

static PROJECT_IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
const HISTORY_DIR: &str = ".history";
const MANIFEST_BACKUP: &str = ".project.json.backup";
const FAVORITES_DIR: &str = "Понравившиеся";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub photos: Vec<ProjectPhoto>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    history: Vec<ProjectRevision>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRevision {
    file: String,
    applied_signature: Option<String>,
}

impl ProjectPhoto {
    fn undo_count(&self) -> usize {
        if self.processed.is_some() {
            self.history.len() + 1
        } else {
            0
        }
    }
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
    pub undo_count: usize,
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
    read_project(&dir(id)?)
}

fn read_project(folder: &Path) -> Result<Project, String> {
    let path = folder.join("project.json");
    let json = match fs::read(&path) {
        Ok(json) => json,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // ReplaceFileW can be interrupted after giving the old manifest
            // its backup name. Do not select an uncommitted .tmp as current.
            fs::read(folder.join(MANIFEST_BACKUP)).map_err(|error| error.to_string())?
        }
        Err(error) => return Err(error.to_string()),
    };
    serde_json::from_slice(&json).map_err(|error| error.to_string())
}

fn photo_index(project: &Project, photo_id: &str) -> Result<usize, String> {
    let mut matching = project
        .photos
        .iter()
        .enumerate()
        .filter(|(_, photo)| photo.id == photo_id);
    let (index, _) = matching.next().ok_or("Project photo not found")?;
    if matching.next().is_some() {
        return Err("Ambiguous project photo identity".into());
    }
    Ok(index)
}

fn read_checked_project(base: &Path, project_id: &str) -> Result<Project, String> {
    let project = read_project(base)?;
    if project.id != project_id {
        return Err("Project metadata identity mismatch".into());
    }
    Ok(project)
}

/// Resolve the original from authoritative project metadata, never from a template IPC path.
pub(super) fn pin_project_original(
    project_id: &str,
    photo_id: &str,
) -> Result<(PathBuf, fs::File), String> {
    let _guard = PROJECT_IO_LOCK.lock().map_err(|error| error.to_string())?;
    let base = checked_project_dir(project_id)?;
    let project = read_checked_project(&base, project_id)?;
    let photo = &project.photos[photo_index(&project, photo_id)?];
    pin_project_file(resolve_original(&base, photo)?)
}

/// A manual editor uses the currently committed output, or the real original
/// when no edit is committed. A missing current output is an error, not a fallback.
pub(super) fn pin_project_current(
    project_id: &str,
    photo_id: &str,
) -> Result<(PathBuf, fs::File), String> {
    let _guard = PROJECT_IO_LOCK.lock().map_err(|error| error.to_string())?;
    let base = checked_project_dir(project_id)?;
    let project = read_checked_project(&base, project_id)?;
    let photo = &project.photos[photo_index(&project, photo_id)?];
    pin_project_file(resolve_current(&base, photo)?)
}

fn resolve_original(base: &Path, photo: &ProjectPhoto) -> Result<PathBuf, String> {
    fs::canonicalize(base.join(&photo.original))
        .map_err(|error| format!("Project original unavailable: {error}"))
}

fn resolve_current(base: &Path, photo: &ProjectPhoto) -> Result<PathBuf, String> {
    match &photo.processed {
        Some(relative) => existing_project_file(&checked_result(base, relative)?),
        None => resolve_original(base, photo),
    }
}

fn pin_project_file(path: PathBuf) -> Result<(PathBuf, fs::File), String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Hold the exact input read-only while ADB prepares the photo.
        options.share_mode(1);
    }
    let file = options
        .open(&path)
        .map_err(|error| format!("Project photo unavailable: {error}"))?;
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
    {
        return Err("Project photo is not a nonempty file".into());
    }
    Ok((path, file))
}

fn write(p: &Project) -> Result<(), String> {
    write_project(&dir(&p.id)?, p)
}

fn write_project(folder: &Path, project: &Project) -> Result<(), String> {
    write_project_with(folder, project, replace_manifest)
}

fn write_project_with(
    folder: &Path,
    project: &Project,
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(project).map_err(|error| error.to_string())?;
    let temp = folder.join(format!(
        ".project.{}.{}.tmp",
        std::process::id(),
        unique_id()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        options.attributes(FILE_ATTRIBUTE_HIDDEN.0);
    }
    let mut file = options.open(&temp).map_err(|error| error.to_string())?;
    let written = file.write_all(&data).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(format!("Project manifest staging failed: {error}"));
    }
    let target = folder.join("project.json");
    if let Err(error) = replace(&temp, &target) {
        // Do not roll back image files if a partial Windows error actually
        // installed this exact revision. Retain the temp on uncertain errors.
        if fs::read(&target).is_ok_and(|current| current == data) {
            let _ = fs::remove_file(&temp);
            return Ok(());
        }
        return Err(format!("Project manifest replacement failed: {error}"));
    }
    Ok(())
}

#[cfg(windows)]
fn replace_manifest(temp: &Path, target: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, os::windows::fs::MetadataExt};
    use windows::{
        Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, REPLACE_FILE_FLAGS, ReplaceFileW,
        },
        core::PCWSTR,
    };

    let backup = target.with_file_name(MANIFEST_BACKUP);
    let ordinary_file = |path: &Path| -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(metadata)
                if metadata.is_file()
                    && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 =>
            {
                Ok(true)
            }
            Ok(_) => Err(io::Error::other("Invalid project manifest or backup")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    };
    let backup_exists = ordinary_file(&backup)?;
    if !ordinary_file(target)? {
        if backup_exists {
            fs::rename(&backup, target)?;
        } else {
            return fs::rename(temp, target);
        }
    } else if backup_exists {
        // The live manifest won a prior replacement. Verify before retiring
        // its leftover backup (never discard the only readable manifest).
        let bytes = fs::read(target)?;
        serde_json::from_slice::<Project>(&bytes).map_err(io::Error::other)?;
        fs::remove_file(&backup)?;
    }
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let (target_wide, temp_wide, backup_wide) = (wide(target), wide(temp), wide(&backup));
    // Keep Windows ACLs and other attributes; do not ignore merge errors.
    // SAFETY: all three buffers are null-terminated and live for the call.
    let result = unsafe {
        ReplaceFileW(
            PCWSTR(target_wide.as_ptr()),
            PCWSTR(temp_wide.as_ptr()),
            PCWSTR(backup_wide.as_ptr()),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    };
    if let Err(error) = result {
        if matches!(ordinary_file(target), Ok(false)) && matches!(ordinary_file(&backup), Ok(true))
        {
            // The backup remains available to read_project if rename also fails.
            let _ = fs::rename(&backup, target);
        }
        return Err(io::Error::other(error));
    }
    let _ = fs::remove_file(backup);
    Ok(())
}

#[cfg(not(windows))]
fn replace_manifest(temp: &Path, target: &Path) -> io::Result<()> {
    fs::rename(temp, target)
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
            .map(|x| {
                let undo_count = x.undo_count();
                ProjectPhotoView {
                    undo_count,
                    id: x.id,
                    name: x.name,
                    path: path(&x.original),
                    processed_path: x.processed.as_deref().map(&path),
                    applied_signature: x.applied_signature,
                    thumbnail_path: Some(path(&x.thumbnail)),
                    liked: x.liked,
                    width: 0,
                    height: 0,
                }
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
            if item.path().join("project.json").is_file()
                || item.path().join(MANIFEST_BACKUP).is_file()
            {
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
                history: Vec::new(),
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
        save_project_result_inner(project_id, photo_id, source, applied_signature, None)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A result from manual retouch cannot overwrite a different edit made after
/// the editor was opened. Resolve the visible source again under the write lock.
pub(super) fn save_project_result_from_current(
    project_id: String,
    photo_id: String,
    source: String,
    expected_current: PathBuf,
) -> Result<ProjectData, String> {
    save_project_result_inner(project_id, photo_id, source, None, Some(expected_current))
}

fn save_project_result_inner(
    project_id: String,
    photo_id: String,
    source: String,
    applied_signature: Option<String>,
    expected_current: Option<PathBuf>,
) -> Result<ProjectData, String> {
    let started = std::time::Instant::now();
    let _guard = PROJECT_IO_LOCK.lock().map_err(|error| error.to_string())?;
    let base = checked_project_dir(&project_id)?;
    let mut project = read_checked_project(&base, &project_id)?;
    let index = photo_index(&project, &photo_id)?;
    if let Some(expected) = expected_current {
        ensure_current(&base, &project.photos[index], &expected)?;
    }
    let result = commit_project_result(
        &base,
        &mut project,
        index,
        Path::new(&source),
        applied_signature,
        write_project,
    )?;
    let persisted_path = result.to_string_lossy().into_owned();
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
                    eprintln!("[storage] project export journal did not match; staging preserved");
                }
                Err(error) => {
                    preserve_staging = true;
                    eprintln!("[storage] project save could not update export journal: {error}");
                }
            }
        }
        Err(error) => {
            preserve_staging = true;
            eprintln!("[storage] project save could not resolve export journal: {error}");
        }
    }
    let staging_dir = project_root
        .as_ref()
        .ok()
        .map(|root| root.join(".meitu-temp"));
    // A missing or failed journal reconciliation must leave the staging
    // file available for recovery instead of deleting the only copy.
    cleanup_project_staging(Path::new(&source), staging_dir.as_deref(), preserve_staging);
    let result = view(project);
    eprintln!(
        "[audit] photo.project_save_ms={}",
        started.elapsed().as_millis()
    );
    result
}

fn ensure_current(base: &Path, photo: &ProjectPhoto, expected: &Path) -> Result<(), String> {
    if resolve_current(base, photo)? != expected {
        return Err("The project photo changed while the Meitu editor was open".into());
    }
    Ok(())
}

fn commit_project_result(
    base: &Path,
    project: &mut Project,
    index: usize,
    source: &Path,
    signature: Option<String>,
    persist: impl FnOnce(&Path, &Project) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let mut photo = project.photos[index].clone();
    let mut staged = StagedFiles::default();
    let previous = if let Some(relative) = &photo.processed {
        let current = existing_project_file(&checked_result(base, relative)?)?;
        let file = result_name(&photo, &current)?;
        let archive = ensure_history_dir(base)?.join(&file);
        staged.copy(&current, archive)?;
        photo.history.push(ProjectRevision {
            file,
            applied_signature: photo.applied_signature.take(),
        });
        owned_result(&photo, &current).then_some(current)
    } else {
        if !photo.history.is_empty() {
            return Err("Project photo has history but no current version".into());
        }
        photo
            .liked
            .then(|| favorite_original(base, &photo))
            .transpose()?
    };
    let relative = result_relative(&photo, source)?;
    if photo.liked {
        favorites_dir(base)?;
    }
    let destination = base.join(&relative);
    staged.copy(source, destination.clone())?;
    photo.processed = Some(relative);
    photo.applied_signature = signature;
    commit_photo_change(base, project, index, photo, staged, persist)?;
    retire_project_files(base, project, previous);
    Ok(destination)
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

fn existing_project_file(path: &Path) -> Result<PathBuf, String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || fs::canonicalize(path).map_err(|error| error.to_string())? != path {
        return Err("Invalid project image path".into());
    }
    Ok(path.to_path_buf())
}

fn ensure_history_dir(base: &Path) -> Result<PathBuf, String> {
    let folder = base.join(HISTORY_DIR);
    match fs::create_dir(&folder) {
        Ok(()) => {
            if let Err(error) = hide(&folder) {
                let _ = fs::remove_dir(&folder);
                return Err(error);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.to_string()),
    }
    checked_history_dir(base)
}

fn checked_history_dir(base: &Path) -> Result<PathBuf, String> {
    let folder = base.join(HISTORY_DIR);
    let metadata = fs::symlink_metadata(&folder).map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || fs::canonicalize(&folder).map_err(|error| error.to_string())? != folder
    {
        return Err("Invalid project history directory".into());
    }
    Ok(folder)
}

fn revision_path(
    base: &Path,
    photo: &ProjectPhoto,
    revision: &ProjectRevision,
) -> Result<PathBuf, String> {
    let folder = checked_history_dir(base)?;
    if !valid_id(&revision.file) || !owned_result(photo, Path::new(&revision.file)) {
        return Err("Invalid project history entry".into());
    }
    Ok(folder.join(&revision.file))
}

fn result_prefix(photo: &ProjectPhoto) -> String {
    let stem = Path::new(&photo.original)
        .file_stem()
        .and_then(|part| part.to_str())
        .unwrap_or("photo");
    format!("{stem}_{}_", photo.id)
}

fn supported_result_extension(extension: &str) -> bool {
    !extension.is_empty()
        && extension.len() <= 12
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn owned_result(photo: &ProjectPhoto, path: &Path) -> bool {
    let prefix = result_prefix(photo);
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(&prefix))
        .and_then(|suffix| suffix.rsplit_once('.'))
        .is_some_and(|(stamp, extension)| {
            !stamp.is_empty()
                && stamp.bytes().all(|byte| byte.is_ascii_digit())
                && supported_result_extension(extension)
        })
}

fn result_name(photo: &ProjectPhoto, source: &Path) -> Result<String, String> {
    let extension = source
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| supported_result_extension(extension))
        .unwrap_or("jpg");
    let file = format!("{}{}.{extension}", result_prefix(photo), unique_id());
    if !valid_id(&file) {
        return Err("Invalid project result name".into());
    }
    Ok(file)
}

fn result_relative(photo: &ProjectPhoto, source: &Path) -> Result<String, String> {
    let file = result_name(photo, source)?;
    Ok(if photo.liked {
        format!("{FAVORITES_DIR}/{file}")
    } else {
        file
    })
}

#[derive(Default)]
struct StagedFiles(Vec<PathBuf>);

impl StagedFiles {
    fn retain_if_commit_uncertain(&mut self, base: &Path, previous: &Project) {
        if !read_project(base).is_ok_and(|current| &current == previous) {
            // The on-disk state may already refer to the new copies. Prefer
            // leaving an orphan to deleting a version that might be current.
            self.0.clear();
        }
    }

    fn copy(&mut self, source: &Path, destination: PathBuf) -> Result<(), String> {
        let mut source = fs::File::open(source).map_err(|error| error.to_string())?;
        let mut target = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
            .map_err(|error| error.to_string())?;
        self.0.push(destination);
        let count = io::copy(&mut source, &mut target).map_err(|error| error.to_string())?;
        if count == 0 {
            return Err("Project image is empty".into());
        }
        target.sync_all().map_err(|error| error.to_string())
    }
}

impl Drop for StagedFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn commit_photo_change(
    base: &Path,
    project: &mut Project,
    index: usize,
    next: ProjectPhoto,
    mut staged: StagedFiles,
    persist: impl FnOnce(&Path, &Project) -> Result<(), String>,
) -> Result<(), String> {
    let previous = std::mem::replace(&mut project.photos[index], next);
    if let Err(error) = persist(base, project) {
        project.photos[index] = previous;
        staged.retain_if_commit_uncertain(base, project);
        return Err(error);
    }
    staged.0.clear();
    Ok(())
}

fn protect_referenced_files(
    base: &Path,
    project: &Project,
    files: &mut std::collections::HashSet<PathBuf>,
) -> io::Result<()> {
    for photo in &project.photos {
        for path in std::iter::once(&photo.original)
            .chain(photo.processed.iter())
            .chain(std::iter::once(&photo.thumbnail))
            .map(|path| base.join(path))
            .chain(
                photo
                    .history
                    .iter()
                    .map(|revision| base.join(HISTORY_DIR).join(&revision.file)),
            )
        {
            if files.remove(&path) || files.is_empty() {
                continue;
            }
            match fs::canonicalize(&path) {
                Ok(path) => {
                    files.remove(&path);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn retire_project_files(
    base: &Path,
    project: &Project,
    candidates: impl IntoIterator<Item = PathBuf>,
) {
    let mut files: std::collections::HashSet<_> = candidates
        .into_iter()
        .filter_map(|path| existing_project_file(&path).ok())
        .collect();
    if files.is_empty() {
        return;
    }
    let protected = (|| -> Result<(), String> {
        protect_referenced_files(base, project, &mut files).map_err(|error| error.to_string())?;
        let root = base.parent().ok_or("Project has no parent")?;
        for entry in fs::read_dir(root).map_err(|error| error.to_string())? {
            if files.is_empty() {
                break;
            }
            let entry = entry.map_err(|error| error.to_string())?;
            let folder = entry.path();
            if folder == base
                || !entry
                    .file_type()
                    .map_err(|error| error.to_string())?
                    .is_dir()
            {
                continue;
            }
            match read_project(&folder) {
                Ok(other) => protect_referenced_files(&folder, &other, &mut files)
                    .map_err(|error| error.to_string())?,
                Err(error) => {
                    // Ignore nonprojects, but a manifest that exists and
                    // cannot be read is not proof that its originals are safe.
                    if folder
                        .join("project.json")
                        .try_exists()
                        .map_err(|error| error.to_string())?
                        || folder
                            .join(MANIFEST_BACKUP)
                            .try_exists()
                            .map_err(|error| error.to_string())?
                    {
                        return Err(error);
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = protected {
        eprintln!("[project history] old file preserved: {error}");
        return;
    }
    for path in files {
        if let Err(error) = fs::remove_file(path) {
            eprintln!("[project history] old file preserved: {error}");
        }
    }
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
    let index = photo_index(project, photo_id)?;
    let mut photo = project.photos[index].clone();
    if photo.liked == liked {
        return Ok(());
    }

    let mut staged = StagedFiles::default();
    let mut retire = None;
    if let Some(result) = &photo.processed {
        let source = existing_project_file(&checked_result(base, result)?)?;
        let name = source.file_name().ok_or("Invalid project image filename")?;
        let target = if liked {
            favorites_dir(base)?
        } else {
            base.to_path_buf()
        }
        .join(name);
        let relative = target
            .strip_prefix(base)
            .map_err(|error| error.to_string())?;
        if source != target {
            staged.copy(&source, target.clone())?;
            if owned_result(&photo, &source) {
                retire = Some(source);
            }
        }
        photo.processed = Some(relative.to_string_lossy().to_string());
    } else {
        let copy = favorite_original(base, &photo)?;
        if liked {
            staged.copy(&resolve_original(base, &photo)?, copy)?;
        } else {
            retire = Some(copy);
        }
    }
    photo.liked = liked;
    commit_photo_change(base, project, index, photo, staged, write_project)?;
    retire_project_files(base, project, retire);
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
        let _guard = PROJECT_IO_LOCK.lock().map_err(|error| error.to_string())?;
        let base = checked_project_dir(&project_id)?;
        let mut project = read_checked_project(&base, &project_id)?;
        let index = photo_index(&project, &photo_id)?;
        detach_project_photo(&base, &mut project, index)?;
        view(project)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn detach_project_photo(base: &Path, project: &mut Project, index: usize) -> Result<(), String> {
    let photo = &project.photos[index];
    let mut retire = Vec::new();
    if photo.thumbnail == format!(".thumbnails/{}.png", photo.id) {
        retire.push(checked_photo_file(base, &photo.thumbnail, ".thumbnails")?);
    }
    retire.extend(
        photo
            .history
            .iter()
            .filter_map(|revision| revision_path(base, photo, revision).ok()),
    );
    let mut staged = StagedFiles::default();
    if photo.liked {
        if let Some(result) = &photo.processed {
            let path = checked_result(base, result)?;
            if path.parent() != Some(base)
                && path.try_exists().map_err(|error| error.to_string())?
            {
                let source = existing_project_file(&path)?;
                let name = source.file_name().ok_or("Invalid project image filename")?;
                // Preserve the detached result in the main project folder as
                // before; a failed metadata write keeps the old visible file.
                staged.copy(&source, base.join(name))?;
                if owned_result(photo, &source) {
                    retire.push(source);
                }
            }
        } else {
            retire.push(favorite_original(base, photo)?);
        }
    }
    let previous = project.photos.remove(index);
    if let Err(error) = write_project(base, project) {
        project.photos.insert(index, previous);
        staged.retain_if_commit_uncertain(base, project);
        return Err(error);
    }
    staged.0.clear();
    retire_project_files(base, project, retire);
    Ok(())
}

#[tauri::command]
pub async fn restore_project_photo(
    project_id: String,
    photo_id: String,
) -> Result<ProjectData, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROJECT_IO_LOCK.lock().map_err(|error| error.to_string())?;
        let base = checked_project_dir(&project_id)?;
        let mut project = read_checked_project(&base, &project_id)?;
        let index = photo_index(&project, &photo_id)?;
        undo_project_photo(&base, &mut project, index, write_project)?;
        view(project)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn undo_project_photo(
    base: &Path,
    project: &mut Project,
    index: usize,
    persist: impl FnOnce(&Path, &Project) -> Result<(), String>,
) -> Result<(), String> {
    let mut photo = project.photos[index].clone();
    let Some(relative) = &photo.processed else {
        return Ok(());
    };
    let current = checked_result(base, relative)?;
    let mut staged = StagedFiles::default();
    let mut previous_archive = None;
    if let Some(revision) = photo.history.pop() {
        let archive = existing_project_file(&revision_path(base, &photo, &revision)?)?;
        let relative = result_relative(&photo, &archive)?;
        if photo.liked {
            favorites_dir(base)?;
        }
        staged.copy(&archive, base.join(&relative))?;
        photo.processed = Some(relative);
        photo.applied_signature = revision.applied_signature;
        previous_archive = Some(archive);
    } else {
        let original = resolve_original(base, &photo)?;
        if !fs::metadata(&original).is_ok_and(|metadata| metadata.is_file()) {
            return Err("Project original is not a file".into());
        }
        if photo.liked {
            staged.copy(&original, favorite_original(base, &photo)?)?;
        }
        photo.processed = None;
        photo.applied_signature = None;
    }
    let retired_current = owned_result(&photo, &current).then_some(current);
    commit_photo_change(base, project, index, photo, staged, persist)?;
    retire_project_files(
        base,
        project,
        retired_current.into_iter().chain(previous_archive),
    );
    Ok(())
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

    fn with_history_fixture(
        run: impl FnOnce(&Path, &Path, Project) -> Result<(), String>,
    ) -> Result<(), String> {
        let sandbox = std::env::temp_dir().join(format!(
            "apricot-project-history-{}-{}",
            std::process::id(),
            unique_id()
        ));
        fs::create_dir(&sandbox).map_err(|error| error.to_string())?;
        let result = (|| {
            let root = fs::canonicalize(&sandbox).map_err(|error| error.to_string())?;
            let base = root.join("project");
            fs::create_dir(&base).map_err(|error| error.to_string())?;
            let original = root.join("original.jpg");
            fs::write(&original, b"immutable original").map_err(|error| error.to_string())?;
            let project = Project {
                id: "project".into(),
                name: "Project history test".into(),
                photos: vec![ProjectPhoto {
                    id: "10".into(),
                    name: "Original".into(),
                    original: original.to_string_lossy().into_owned(),
                    processed: None,
                    applied_signature: None,
                    thumbnail: ".thumbnails/10.png".into(),
                    liked: false,
                    history: Vec::new(),
                }],
            };
            write_project(&base, &project)?;
            run(&base, &original, project)
        })();
        let cleanup = fs::remove_dir_all(&sandbox).map_err(|error| error.to_string());
        result.and(cleanup)
    }

    fn set_history_result(
        base: &Path,
        project: &mut Project,
        bytes: &[u8],
        signature: Option<&str>,
    ) -> Result<PathBuf, String> {
        let source = base.with_file_name("staged.jpg");
        fs::write(&source, bytes).map_err(|error| error.to_string())?;
        commit_project_result(
            base,
            project,
            0,
            &source,
            signature.map(str::to_owned),
            write_project,
        )
    }

    fn image_bytes(path: &Path) -> Result<Vec<u8>, String> {
        fs::read(path).map_err(|error| error.to_string())
    }

    #[test]
    fn project_history_steps_survive_restart_and_restore_exact_signature() -> Result<(), String> {
        with_history_fixture(|base, original, mut project| {
            let first =
                set_history_result(base, &mut project, b"first template", Some("template-A"))?;
            let second = set_history_result(base, &mut project, b"manual edit", None)?;
            assert!(!first.exists(), "only current output is visible");
            set_history_result(base, &mut project, b"second template", Some("template-B"))?;
            project = read_project(base)?;
            assert_eq!(project.photos[0].undo_count(), 3);
            assert!(!second.exists(), "manual previous version is archived");

            undo_project_photo(base, &mut project, 0, write_project)?;
            project = read_project(base)?;
            assert_eq!(project.photos[0].undo_count(), 2);
            assert_eq!(project.photos[0].applied_signature, None);
            assert_eq!(
                image_bytes(&resolve_current(base, &project.photos[0])?)?,
                b"manual edit"
            );
            undo_project_photo(base, &mut project, 0, write_project)?;
            project = read_project(base)?;
            assert_eq!(project.photos[0].undo_count(), 1);
            assert_eq!(
                project.photos[0].applied_signature.as_deref(),
                Some("template-A")
            );
            let restored = resolve_current(base, &project.photos[0])?;
            assert_eq!(image_bytes(&restored)?, b"first template");
            assert!(ensure_current(base, &project.photos[0], &first).is_err());
            assert!(ensure_current(base, &project.photos[0], &restored).is_ok());

            undo_project_photo(base, &mut project, 0, write_project)?;
            project = read_project(base)?;
            undo_project_photo(base, &mut project, 0, write_project)?;
            assert_eq!(project.photos[0].undo_count(), 0);
            assert!(project.photos[0].processed.is_none());
            assert!(project.photos[0].applied_signature.is_none());
            assert_eq!(resolve_current(base, &project.photos[0])?, original);
            assert_eq!(image_bytes(original)?, b"immutable original");
            assert_eq!(
                fs::read_dir(base.join(HISTORY_DIR))
                    .map_err(|error| error.to_string())?
                    .count(),
                0
            );
            Ok(())
        })
    }

    #[test]
    fn project_history_legacy_processed_has_one_undo() -> Result<(), String> {
        with_history_fixture(|base, original, mut project| {
            let active = set_history_result(base, &mut project, b"legacy edit", Some("old-chain"))?;
            let raw = image_bytes(&base.join("project.json"))?;
            let raw_manifest: serde_json::Value =
                serde_json::from_slice(&raw).map_err(|error| error.to_string())?;
            assert!(raw_manifest["photos"][0].get("history").is_none());
            let mut legacy: Project =
                serde_json::from_slice(&raw).map_err(|error| error.to_string())?;
            assert_eq!(legacy.photos[0].undo_count(), 1);
            undo_project_photo(base, &mut legacy, 0, write_project)?;
            assert!(!active.exists());
            assert_eq!(legacy.photos[0].undo_count(), 0);
            assert_eq!(image_bytes(original)?, b"immutable original");
            Ok(())
        })
    }

    #[test]
    fn project_history_follows_favorites_without_relocating_archive() -> Result<(), String> {
        with_history_fixture(|base, original, mut project| {
            set_photo_liked(base, &mut project, "10", true)?;
            let original_copy = favorite_original(base, &project.photos[0])?;
            assert!(original_copy.is_file());
            set_history_result(base, &mut project, b"first", Some("first"))?;
            assert!(!original_copy.exists());
            set_history_result(base, &mut project, b"second", Some("second"))?;
            let archive = revision_path(base, &project.photos[0], &project.photos[0].history[0])?;
            set_photo_liked(base, &mut project, "10", false)?;
            assert!(archive.is_file());
            set_photo_liked(base, &mut project, "10", true)?;
            undo_project_photo(base, &mut project, 0, write_project)?;
            let restored = resolve_current(base, &project.photos[0])?;
            assert_eq!(restored.parent(), Some(base.join(FAVORITES_DIR).as_path()));
            assert_eq!(image_bytes(&restored)?, b"first");
            assert!(!archive.exists());
            undo_project_photo(base, &mut project, 0, write_project)?;
            assert!(!restored.exists());
            assert_eq!(image_bytes(&original_copy)?, image_bytes(original)?);
            assert_eq!(
                fs::read_dir(base.join(FAVORITES_DIR))
                    .map_err(|error| error.to_string())?
                    .count(),
                1
            );
            Ok(())
        })
    }

    #[test]
    fn project_history_failed_manifest_write_keeps_previous_view_and_owned_files()
    -> Result<(), String> {
        with_history_fixture(|base, original, mut project| {
            set_history_result(base, &mut project, b"first", Some("first"))?;
            let current = set_history_result(base, &mut project, b"second", Some("second"))?;
            let source = base.with_file_name("staged.jpg");
            fs::write(&source, b"third").map_err(|error| error.to_string())?;
            let previous_manifest = image_bytes(&base.join("project.json"))?;
            let archive = revision_path(base, &project.photos[0], &project.photos[0].history[0])?;
            let fail = |base: &Path, next: &Project| {
                write_project_with(base, next, |temp, target| {
                    assert!(temp.is_file());
                    assert!(target.is_file());
                    Err(io::Error::other("simulated failed replacement"))
                })
            };
            assert!(commit_project_result(base, &mut project, 0, &source, None, fail).is_err());
            assert!(undo_project_photo(base, &mut project, 0, fail).is_err());
            assert_eq!(image_bytes(&base.join("project.json"))?, previous_manifest);
            assert_eq!(project.photos[0].undo_count(), 2);
            assert_eq!(image_bytes(&current)?, b"second");
            assert_eq!(image_bytes(&archive)?, b"first");
            assert_eq!(image_bytes(&source)?, b"third");
            assert_eq!(image_bytes(original)?, b"immutable original");
            assert_eq!(
                fs::read_dir(base.join(HISTORY_DIR))
                    .map_err(|error| error.to_string())?
                    .count(),
                1
            );
            Ok(())
        })
    }

    #[test]
    fn project_history_treats_exact_installed_manifest_as_committed_despite_replace_error()
    -> Result<(), String> {
        with_history_fixture(|base, _original, mut project| {
            let source = base.with_file_name("staged.jpg");
            fs::write(&source, b"saved").map_err(|error| error.to_string())?;
            let result =
                commit_project_result(base, &mut project, 0, &source, None, |folder, next| {
                    write_project_with(folder, next, |temp, target| {
                        replace_manifest(temp, target)?;
                        Err(io::Error::other(
                            "simulated replacement reporting error after install",
                        ))
                    })
                })?;
            assert_eq!(image_bytes(&result)?, b"saved");
            assert!(read_project(base)? == project);
            Ok(())
        })
    }

    #[test]
    fn project_history_never_retires_output_used_as_another_projects_original() -> Result<(), String>
    {
        with_history_fixture(|base, original, mut project| {
            let current = set_history_result(base, &mut project, b"external original", None)?;
            let mut other = project.clone();
            other.id = "other".into();
            let other_base = base.with_file_name("other");
            fs::create_dir(&other_base).map_err(|error| error.to_string())?;
            other.photos[0].original = current.to_string_lossy().into_owned();
            other.photos[0].processed = None;
            write_project(&other_base, &other)?;
            set_history_result(base, &mut project, b"new edit", None)?;
            assert_eq!(image_bytes(&current)?, b"external original");
            undo_project_photo(base, &mut project, 0, write_project)?;
            assert_eq!(image_bytes(&current)?, b"external original");
            assert_eq!(image_bytes(original)?, b"immutable original");
            Ok(())
        })
    }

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
            let processed = base.join("original_2_1.jpg");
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
                        history: Vec::new(),
                    },
                    ProjectPhoto {
                        id: "2".into(),
                        name: "Processed".into(),
                        original: original.to_string_lossy().into_owned(),
                        processed: Some("original_2_1.jpg".into()),
                        applied_signature: None,
                        thumbnail: ".thumbnails/2.png".into(),
                        liked: false,
                        history: Vec::new(),
                    },
                ],
            };
            for id in ["1", "2"] {
                set_photo_liked(&base, &mut project, id, true)?;
            }
            let folder = base.join(FAVORITES_DIR);
            assert!(original.is_file());
            assert!(folder.join("1_original.jpg").is_file());
            assert!(folder.join("original_2_1.jpg").is_file());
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
