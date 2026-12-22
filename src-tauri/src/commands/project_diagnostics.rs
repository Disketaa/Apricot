//! Small, atomic snapshots of Projects runs; never part of photo persistence.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};
use tauri::Manager;

const MAX_REPORT_BYTES: usize = 16 * 1024;
const MAX_FILE_BYTES: u64 = 36 * 1024;
const KEEP: usize = 8;
const TEMP: &str = ".snapshot.tmp";
static WRITERS: Mutex<()> = Mutex::new(());

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectDiagnosticSnapshot {
    run_id: String,
    started_at_ms: u64,
    revision: u32,
    report: String,
}

fn valid_run_id(value: &str) -> bool {
    value.strip_prefix("project-").is_some_and(|id| {
        id.len() == 36
            && id.bytes().enumerate().all(|(index, byte)| {
                if matches!(index, 8 | 13 | 18 | 23) {
                    byte == b'-'
                } else {
                    byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
                }
            })
    })
}

fn validate(snapshot: &ProjectDiagnosticSnapshot) -> Result<(), String> {
    if !valid_run_id(&snapshot.run_id)
        || snapshot.revision == 0
        || snapshot.started_at_ms == 0
        || snapshot.report.is_empty()
        || snapshot.report.len() > MAX_REPORT_BYTES
        || snapshot.report.chars().any(|c| c != '\n' && c.is_control())
    {
        return Err("Invalid Projects diagnostic snapshot".into());
    }
    Ok(())
}

fn folder(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map(|path| path.join("project-diagnostics"))
        .map_err(|error| error.to_string())
}

fn verify_directory(path: &Path) -> Result<(), String> {
    let attributes = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !attributes.is_dir()
        || fs::canonicalize(path).map_err(|error| error.to_string())?
            != fs::canonicalize(path.parent().ok_or("Missing report parent")?)
                .map_err(|error| error.to_string())?
                .join(path.file_name().ok_or("Missing report folder")?)
    {
        return Err("Invalid Projects diagnostic directory".into());
    }
    Ok(())
}

fn owned_file(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(io::Error::other("Not a regular Projects diagnostic file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn open_snapshot(path: &Path, run_id: &str) -> Result<ProjectDiagnosticSnapshot, String> {
    if !owned_file(path).map_err(|error| error.to_string())? {
        return Err("Projects diagnostic report no longer exists".into());
    }
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("Projects diagnostic report is too large".into());
    }
    let snapshot: ProjectDiagnosticSnapshot =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    validate(&snapshot)?;
    if snapshot.run_id != run_id {
        return Err("Projects diagnostic report identity mismatch".into());
    }
    Ok(snapshot)
}

type Archive = Vec<(PathBuf, ProjectDiagnosticSnapshot)>;

fn snapshots(directory: &Path) -> Result<(Archive, usize), String> {
    let mut output = Vec::new();
    let mut unreadable = 0;
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|value| value.to_str())
            .filter(|id| valid_run_id(id))
        else {
            continue;
        };
        match open_snapshot(&path, id) {
            Ok(report) => output.push((path, report)),
            // Preserve unparseable or unsafe artifacts; they count against retention.
            Err(_) => unreadable += 1,
        }
    }
    output
        .sort_by(|(_, a), (_, b)| (a.started_at_ms, &a.run_id).cmp(&(b.started_at_ms, &b.run_id)));
    Ok((output, unreadable))
}

fn save(
    directory: &Path,
    snapshot: &ProjectDiagnosticSnapshot,
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    validate(snapshot)?;
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    verify_directory(directory)?;
    let _writer = WRITERS.lock().map_err(|error| error.to_string())?;
    let lock = directory.join("writer.lock");
    owned_file(&lock).map_err(|error| error.to_string())?;
    let lease = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)
        .map_err(|error| error.to_string())?;
    lease.try_lock().map_err(|error| error.to_string())?;
    let target = directory.join(format!("{}.json", snapshot.run_id));
    let (archive, unreadable) = snapshots(directory)?;
    let count = archive.len() + unreadable;
    if let Some((_, existing)) = archive.iter().find(|(path, _)| path == &target) {
        if existing.started_at_ms != snapshot.started_at_ms {
            return Err("Projects diagnostic run start changed".into());
        }
        if snapshot.revision <= existing.revision {
            return Ok(());
        }
    } else if owned_file(&target).map_err(|error| error.to_string())?
        || count > KEEP
        || unreadable >= KEEP
    {
        // A prior rotation was blocked. Do not accumulate unbounded reports.
        // Old snapshots are never removed to make room for an uncommitted write.
        return Err("Projects diagnostic rotation is pending".into());
    }
    // A delayed update from a previously pruned run cannot evict newer reports.
    if count >= KEEP
        && !target.exists()
        && archive.first().is_some_and(|(_, oldest)| {
            (snapshot.started_at_ms, &snapshot.run_id) <= (oldest.started_at_ms, &oldest.run_id)
        })
    {
        return Ok(());
    }

    let temp = directory.join(TEMP);
    if owned_file(&temp).map_err(|error| error.to_string())? {
        fs::remove_file(&temp).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec(snapshot).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("Projects diagnostic snapshot is too large".into());
    }
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|error| error.to_string())?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| replace(&temp, &target)) {
        let _ = fs::remove_file(&temp);
        return Err(error.to_string());
    }
    let (archive, unreadable) = snapshots(directory)?;
    for (path, _) in archive
        .iter()
        .take((archive.len() + unreadable).saturating_sub(KEEP))
    {
        fs::remove_file(path).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn save_project_diagnostic(
    app: tauri::AppHandle,
    snapshot: ProjectDiagnosticSnapshot,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        save(&folder(&app)?, &snapshot, |from, to| fs::rename(from, to))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn read_latest_project_diagnostic(
    app: tauri::AppHandle,
) -> Result<Option<ProjectDiagnosticSnapshot>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let directory = folder(&app)?;
        if !directory.try_exists().map_err(|error| error.to_string())? {
            return Ok(None);
        }
        verify_directory(&directory)?;
        let (mut archive, unreadable) = snapshots(&directory)?;
        if archive.is_empty() && unreadable != 0 {
            return Err("Saved Projects diagnostic reports could not be read".into());
        }
        Ok(archive.pop().map(|(_, snapshot)| snapshot))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!(
                "apricot-project-diag-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            )))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample(started: u64, revision: u32) -> ProjectDiagnosticSnapshot {
        ProjectDiagnosticSnapshot {
            run_id: format!("project-00112233-4455-6677-8899-{started:012}"),
            started_at_ms: started,
            revision,
            report: format!("stage=open revision={revision}"),
        }
    }

    fn store(dir: &Path, snapshot: &ProjectDiagnosticSnapshot) {
        save(dir, snapshot, |from, to| fs::rename(from, to)).unwrap();
    }

    #[test]
    fn diagnostic_atomic_failure_and_stale_revision_keep_saved_report() {
        let fixture = Fixture::new();
        store(&fixture.0, &sample(1, 2));
        store(&fixture.0, &sample(1, 1));
        assert!(
            save(&fixture.0, &sample(1, 3), |_, _| Err(io::Error::other(
                "fixture replace failed"
            )))
            .is_err()
        );
        assert_eq!(
            snapshots(&fixture.0).unwrap().0.pop().unwrap().1.revision,
            2
        );
    }

    #[test]
    fn diagnostic_latest_after_restart_and_rotation_use_run_start_not_update_order() {
        let fixture = Fixture::new();
        for start in 1..=12 {
            store(&fixture.0, &sample(start, 1));
        }
        store(&fixture.0, &sample(8, 2));
        store(&fixture.0, &sample(1, 2));
        let stored = snapshots(&fixture.0).unwrap().0;
        assert_eq!(stored.len(), KEEP);
        assert_eq!(stored.last().unwrap().1.started_at_ms, 12);
        assert_eq!(stored.first().unwrap().1.started_at_ms, 5);
    }

    #[test]
    fn diagnostic_preserves_corrupt_report_without_blocking_a_new_run() {
        let fixture = Fixture::new();
        store(&fixture.0, &sample(1, 1));
        let broken = fixture.0.join(format!("{}.json", sample(1, 1).run_id));
        fs::write(&broken, b"corrupted").unwrap();
        store(&fixture.0, &sample(2, 1));
        let (new, unreadable) = snapshots(&fixture.0).unwrap();
        assert_eq!(unreadable, 1);
        assert_eq!(new[0].1.started_at_ms, 2);
        assert_eq!(fs::read(broken).unwrap(), b"corrupted");
    }

    #[test]
    fn diagnostic_rejects_external_path_and_oversize() {
        let fixture = Fixture::new();
        let mut invalid = sample(1, 1);
        invalid.run_id = "../escape".into();
        assert!(save(&fixture.0, &invalid, |_, _| unreachable!()).is_err());
        let mut invalid = sample(1, 1);
        invalid.report = "a".repeat(MAX_REPORT_BYTES + 1);
        assert!(save(&fixture.0, &invalid, |_, _| unreachable!()).is_err());
        assert!(!fixture.0.exists());
    }
}
