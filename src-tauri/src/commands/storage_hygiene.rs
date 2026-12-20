//! Storage hygiene helpers for the Meitu bridge: orphan input detection,
//! MediaStore-aware deletion planning, export recovery journal and
//! per-profile storage telemetry scripts.
//!
//! Pure logic lives here so it can be unit-tested without a device.
//! Deletion itself is always performed by `bridge.rs` and only for paths
//! that this module classifies as Apricot-owned.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// True when `file_name` was produced by Apricot input staging
/// (`bridge.rs` push): current `apricot_{worker}_{nanos}.{ext}` or the
/// legacy `apricot_{nanos}.{ext}` form. Nothing else is ever accepted.
pub fn is_apricot_input_file_name(file_name: &str) -> bool {
    let Some((stem, ext)) = file_name.rsplit_once('.') else {
        return false;
    };
    if ext.is_empty() || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    let Some(rest) = stem.strip_prefix("apricot_") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('_').collect();
    (1..=2).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// True when `path` is inside the dedicated per-profile `Pictures/Apricot`
/// directory on `/storage/emulated/{user}` (the canonical MediaStore view).
pub fn path_is_in_apricot_dir(android_user: u32, path: &str) -> bool {
    let prefix = format!("/storage/emulated/{android_user}/Pictures/Apricot/");
    path.starts_with(&prefix)
        && path[prefix.len()..]
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Canonical MediaStore `_data` form of a profile storage path.
/// Accepts the host-side spellings Apricot itself produces
/// (`/sdcard/...`, `/data/media/{u}/...`, `/storage/emulated/{u}/...`) and
/// rejects anything else, including other profiles' paths, so a worker can
/// never plan deletion of a foreign profile's file.
///
/// This is pure profile normalization: it deliberately does NOT restrict the
/// path to `Pictures/Apricot`, because Apricot-confirmed exports live in
/// `DCIM/Camera` and must also be MediaStore-deletable.
pub fn canonical_media_path(android_user: u32, path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let canonical = if let Some(rest) = trimmed.strip_prefix("/sdcard/") {
        // `/sdcard` is user 0's view; another profile must never adopt it.
        if android_user != 0 {
            return None;
        }
        format!("/storage/emulated/0/{rest}")
    } else if let Some(rest) = trimmed
        .strip_prefix("/data/media/")
        .and_then(|rest| rest.split_once('/'))
    {
        let (user, rest) = rest;
        if user.parse::<u32>().ok()? != android_user {
            return None;
        }
        format!("/storage/emulated/{android_user}/{rest}")
    } else {
        let rest = trimmed
            .strip_prefix(&format!("/storage/emulated/{android_user}/"))?;
        format!("/storage/emulated/{android_user}/{rest}")
    };
    // Reject traversal segments for any location.
    if canonical.split('/').any(|part| part == "..") {
        return None;
    }
    Some(canonical)
}

/// Canonical path plus orphan-input ownership validation: the path must be
/// inside the profile's dedicated `Pictures/Apricot` directory AND carry an
/// Apricot-generated input file name. Used exclusively for staged input
/// sweeps — never for exports.
pub fn canonical_apricot_input_path(android_user: u32, path: &str) -> Option<String> {
    let canonical = canonical_media_path(android_user, path)?;
    let file_name = canonical.rsplit('/').next()?;
    if !path_is_in_apricot_dir(android_user, &canonical) {
        return None;
    }
    is_apricot_input_file_name(file_name).then_some(canonical)
}

/// From a `find` listing, plan orphan-input removal: Apricot-owned names
/// inside the profile's `Pictures/Apricot` directory only, excluding paths
/// still tracked by the in-memory batch. Returns `(candidates, skipped)`.
pub fn plan_orphan_sweep(
    listing: &[String],
    android_user: u32,
    tracked: &[String],
) -> (Vec<String>, Vec<String>) {
    let tracked: Vec<Option<String>> = tracked
        .iter()
        .map(|path| canonical_apricot_input_path(android_user, path))
        .collect();
    let mut candidates = Vec::new();
    let mut skipped = Vec::new();
    for line in listing {
        let path = line.trim();
        if path.is_empty() {
            continue;
        }
        let file_name = path.rsplit('/').next().unwrap_or_default();
        if !is_apricot_input_file_name(file_name) {
            continue;
        }
        let Some(canonical) = canonical_apricot_input_path(android_user, path) else {
            continue;
        };
        if tracked.contains(&Some(canonical)) {
            skipped.push(path.to_owned());
        } else {
            candidates.push(path.to_owned());
        }
    }
    (candidates, skipped)
}

/// Extract the MediaStore `_id` of an image whose exact `_data` equals
/// `canonical_path`, from `content query --projection _id:_data` output.
/// Display names are ambiguous (duplicate file names in different
/// directories); only the exact canonical path identifies the row.
pub fn extract_media_id_for_path(query_output: &str, canonical_path: &str) -> Option<String> {
    for row in query_output.lines() {
        let id = row
            .split("_id=")
            .nth(1)
            .map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
            .filter(|id| !id.is_empty());
        let data = row
            .split("_data=")
            .nth(1)
            .map(str::trim)
            .filter(|data| !data.is_empty());
        if let (Some(id), Some(data)) = (id, data)
            && data == canonical_path
        {
            return Some(id);
        }
    }
    None
}

/// `du -sk` telemetry script for one profile's Apricot-owned locations.
/// Never includes Meitu settings, models or onboarding state.
pub fn storage_du_script(android_user: u32) -> String {
    let storage = if android_user == 0 {
        "/sdcard".to_owned()
    } else {
        format!("/data/media/{android_user}")
    };
    let base = format!("{storage}/Android/data/com.mt.mtxx.mtxx/files");
    format!(
        "for dir in {storage}/Pictures/Apricot {storage}/DCIM {base}/pic_temp {base}/tool {base}/video_edit; do \
         if [ -d \"$dir\" ]; then du -sk \"$dir\"; else echo \"0 $dir (absent)\"; fi; done"
    )
}

/// One recoverable Android export, persisted on the host before the file is
/// pulled from the device so a crash can never orphan it silently.
///
/// `host_path`/`expected_size`/`host_verified` record the host destination
/// and whether the stored output was actually verified after restart:
/// Android file absence alone NEVER implies host persistence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportJournalEntry {
    pub worker: usize,
    pub android_user: u32,
    pub remote_path: String,
    pub token: String,
    #[serde(default)]
    pub expected_size: Option<u64>,
    #[serde(default)]
    pub host_path: Option<String>,
    #[serde(default)]
    pub host_verified: bool,
}

/// Outcome of reconciling one journal entry at session preparation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalReconciliation {
    /// Host persistence was verified and the Android file still exists:
    /// remove the Android export (MediaStore-aware) and retire the entry.
    DeleteAndroidExport,
    /// The Android file is already gone and host persistence was verified
    /// earlier: the previous session confirmed storage but died before it
    /// could retire the entry. Nothing to delete; retire the entry.
    RetireEntry,
    /// Host persistence cannot be verified (never verified, or the Android
    /// file is absent without verified host storage). The export stays
    /// recoverable; the entry is preserved.
    Preserve,
}

/// Pure reconciliation policy. Android file absence without verified host
/// storage must preserve the entry — absence alone proves nothing.
pub fn plan_journal_reconciliation(
    entry: &ExportJournalEntry,
    android_file_exists: bool,
) -> JournalReconciliation {
    match (android_file_exists, entry.host_verified) {
        (true, true) => JournalReconciliation::DeleteAndroidExport,
        (false, true) => JournalReconciliation::RetireEntry,
        (_, false) => JournalReconciliation::Preserve,
    }
}

/// Verify a host copy of an export: it must exist and, when an expected size
/// is journaled, match it exactly.
pub fn verify_host_copy(host_path: &str, expected_size: Option<u64>) -> bool {
    match std::fs::metadata(host_path) {
        Ok(metadata) => expected_size.is_none_or(|size| metadata.len() == size),
        Err(_) => false,
    }
}

fn journal_dir(project_root: &Path) -> PathBuf {
    project_root.join(".meitu-temp").join("journal")
}

fn journal_entry_path(project_root: &Path, entry: &ExportJournalEntry) -> PathBuf {
    journal_dir(project_root).join(format!(
        "worker{}_user{}_{}.json",
        entry.worker, entry.android_user, entry.token
    ))
}

/// Record an export journal entry (write-then-rename so a torn write cannot
/// produce a partially readable entry).
pub fn record_export_journal(
    project_root: &Path,
    entry: &ExportJournalEntry,
) -> Result<PathBuf, String> {
    let directory = journal_dir(project_root);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = journal_entry_path(project_root, entry);
    let temporary = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(entry).map_err(|error| error.to_string())?;
    std::fs::write(&temporary, json).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, &path).map_err(|error| error.to_string())?;
    Ok(path)
}

/// Loaded journal entries plus per-file read/parse failures.
pub type LoadedExportJournal = (Vec<(PathBuf, ExportJournalEntry)>, Vec<(PathBuf, String)>);

/// Load every recorded export journal entry with its file path, plus per-file
/// read/parse failures so callers can report them instead of silently
/// dropping recoverable exports.
pub fn load_export_journal(project_root: &Path) -> LoadedExportJournal {
    let Ok(entries) = std::fs::read_dir(journal_dir(project_root)) else {
        return (Vec::new(), Vec::new());
    };
    let mut result = Vec::new();
    let mut failures = Vec::new();
    for file in entries.flatten() {
        let path = file.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let parsed = std::fs::read_to_string(&path)
            .map_err(|error| error.to_string())
            .and_then(|text| serde_json::from_str::<ExportJournalEntry>(&text).map_err(|error| error.to_string()));
        match parsed {
            Ok(entry) => result.push((path, entry)),
            Err(error) => failures.push((path, error)),
        }
    }
    result.sort_by(|left, right| left.0.cmp(&right.0));
    (result, failures)
}

/// Mark one journal entry as host-verified after the stored output was
/// confirmed on disk (existence + optional exact size). Matches on worker
/// AND Android user AND remote path. Reports `Ok(false)` when no entry
/// matches so the caller can log the anomaly.
pub fn mark_export_journal_host_verified(
    project_root: &Path,
    worker: usize,
    android_user: u32,
    remote_path: &str,
    host_path: Option<&str>,
    host_verified: bool,
) -> Result<bool, String> {
    let mut updated = false;
    let (entries, failures) = load_export_journal(project_root);
    for failure in &failures {
        eprintln!(
            "[storage] export journal entry unreadable, preserved: {}: {}",
            failure.0.display(),
            failure.1
        );
    }
    for (path, mut entry) in entries {
        if entry.worker != worker
            || entry.android_user != android_user
            || entry.remote_path != remote_path
        {
            continue;
        }
        if host_path.is_some() {
            entry.host_path = host_path.map(str::to_owned);
        }
        entry.host_verified = host_verified;
        let json = serde_json::to_string_pretty(&entry).map_err(|error| error.to_string())?;
        std::fs::write(&path, json).map_err(|error| error.to_string())?;
        updated = true;
    }
    Ok(updated)
}

/// Remove one journal entry after its export was confirmed: the host copy is
/// verified and the Android file is gone. Matching uses worker AND Android
/// user AND remote path. Returns Ok(false) when no entry matches, which is
/// normal for a first confirmation.
pub fn remove_export_journal_entry(
    project_root: &Path,
    worker: usize,
    android_user: u32,
    remote_path: &str,
) -> Result<bool, String> {
    let mut removed = false;
    let (entries, failures) = load_export_journal(project_root);
    for failure in &failures {
        eprintln!(
            "[storage] export journal entry unreadable, preserved: {}: {}",
            failure.0.display(),
            failure.1
        );
    }
    for (path, entry) in entries {
        if entry.worker == worker
            && entry.android_user == android_user
            && entry.remote_path == remote_path
        {
            std::fs::remove_file(&path).map_err(|error| error.to_string())?;
            removed = true;
        }
    }
    Ok(removed)
}

/// One MediaStore row whose backing file was already deleted but whose row
/// could not be removed (failed query or failed delete). Persisted on the
/// host so the cleanup is retried at the next session preparation instead of
/// being silently lost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMediaCleanup {
    pub android_user: u32,
    pub canonical_path: String,
}

fn pending_media_path(project_root: &Path) -> PathBuf {
    project_root.join(".meitu-temp").join("pending-media-cleanup.json")
}

/// Record an unresolved MediaStore cleanup (deduplicated). Filesystem removal
/// failures must NOT reach this function: they are retried through the batch
/// input list or export confirmation instead.
pub fn record_pending_media_cleanup(
    project_root: &Path,
    android_user: u32,
    canonical_path: &str,
) -> Result<(), String> {
    let directory = project_root.join(".meitu-temp");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let mut pending = match std::fs::read_to_string(pending_media_path(project_root)) {
        Ok(text) => serde_json::from_str::<Vec<PendingMediaCleanup>>(&text)
            .map_err(|error| error.to_string())?,
        Err(_) => Vec::new(),
    };
    let entry = PendingMediaCleanup {
        android_user,
        canonical_path: canonical_path.to_owned(),
    };
    if !pending.contains(&entry) {
        pending.push(entry);
    }
    let json = serde_json::to_string_pretty(&pending).map_err(|error| error.to_string())?;
    std::fs::write(pending_media_path(project_root), json).map_err(|error| error.to_string())
}

/// Load pending MediaStore cleanups. Read/parse failures are reported as
/// errors so the caller can log them; a corrupt list must not be silently
/// truncated.
pub fn load_pending_media_cleanup(
    project_root: &Path,
) -> Result<Vec<PendingMediaCleanup>, String> {
    match std::fs::read_to_string(pending_media_path(project_root)) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// Drop one pending entry after its row was deleted or confirmed absent.
pub fn remove_pending_media_cleanup(
    project_root: &Path,
    android_user: u32,
    canonical_path: &str,
) -> Result<(), String> {
    let pending = load_pending_media_cleanup(project_root)?;
    let remaining: Vec<PendingMediaCleanup> = pending
        .into_iter()
        .filter(|entry| {
            entry.android_user != android_user || entry.canonical_path != canonical_path
        })
        .collect();
    let json = serde_json::to_string_pretty(&remaining).map_err(|error| error.to_string())?;
    std::fs::write(pending_media_path(project_root), json).map_err(|error| error.to_string())
}

/// Outcome of one MediaStore retry attempt against a fresh query result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaRetryOutcome {
    /// Row found: delete this `_id`.
    DeleteRow(String),
    /// Query succeeded, no row for the canonical path: cleanup complete.
    RowAbsent,
    /// Query itself failed: unresolved, must be retried later.
    QueryFailed,
}

/// Classify a retry attempt. A failed query is never treated as "row
/// absent": only a successful query without a match proves the row is gone.
pub fn classify_media_retry(
    query_output: Option<&str>,
    canonical_path: &str,
) -> MediaRetryOutcome {
    match query_output {
        None => MediaRetryOutcome::QueryFailed,
        Some(output) => match extract_media_id_for_path(output, canonical_path) {
            Some(id) => MediaRetryOutcome::DeleteRow(id),
            None => MediaRetryOutcome::RowAbsent,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_current_and_legacy_input_names() {
        assert!(is_apricot_input_file_name("apricot_0_1797659536340240400.jpg"));
        assert!(is_apricot_input_file_name("apricot_1_1797657773670973800.JPG"));
        assert!(is_apricot_input_file_name("apricot_1797637876395.jpg"));
        assert!(is_apricot_input_file_name("apricot_123.webp"));
        assert!(!is_apricot_input_file_name("MEITU_20261215_204218348.jpg"));
        assert!(!is_apricot_input_file_name("apricot_notes.jpg"));
        assert!(!is_apricot_input_file_name("apricot_0_1_2.jpg"));
        assert!(!is_apricot_input_file_name("apricot_.jpg"));
        assert!(!is_apricot_input_file_name("photo.jpg"));
        assert!(is_apricot_input_file_name("apricot_0_1797.jpg"));
        assert!(!is_apricot_input_file_name("apricot_0_1797"));
    }

    #[test]
    fn restart_recovery_plans_legacy_and_current_orphans_only() {
        let listing = vec![
            "/storage/emulated/0/Pictures/Apricot/apricot_0_1797730120323385800.jpg".to_owned(),
            "/storage/emulated/0/Pictures/Apricot/apricot_1797637876395.jpg".to_owned(),
            "/storage/emulated/0/Pictures/Apricot/MEITU_20261215_204218348.jpg".to_owned(),
            "/storage/emulated/0/DCIM/Camera/MEITU_20261215_204218348.jpg".to_owned(),
            "/storage/emulated/0/Pictures/Apricot/vacation.jpg".to_owned(),
            "/storage/emulated/0/Pictures/Apricot/apricot_0_1797727533016462200.jpg".to_owned(),
        ];
        let tracked = vec!["/storage/emulated/0/Pictures/Apricot/apricot_0_1797727533016462200.jpg".to_owned()];
        let (candidates, skipped) = plan_orphan_sweep(&listing, 0, &tracked);
        assert_eq!(
            candidates,
            vec![
                "/storage/emulated/0/Pictures/Apricot/apricot_0_1797730120323385800.jpg".to_owned(),
                "/storage/emulated/0/Pictures/Apricot/apricot_1797637876395.jpg".to_owned(),
            ]
        );
        assert_eq!(skipped.len(), 1);
    }

    #[test]
    fn dcim_export_paths_canonicalize_for_mediastore_deletion() {
        // Confirmed exports live in DCIM/Camera and MUST be MediaStore-
        // deletable: canonicalization is profile normalization only.
        assert_eq!(
            canonical_media_path(10, "/data/media/10/DCIM/Camera/MEITU_20261218_201614706.jpg")
                .as_deref(),
            Some("/storage/emulated/10/DCIM/Camera/MEITU_20261218_201614706.jpg")
        );
        assert_eq!(
            canonical_media_path(0, "/sdcard/DCIM/Camera/MEITU_1.jpg").as_deref(),
            Some("/storage/emulated/0/DCIM/Camera/MEITU_1.jpg")
        );
        assert_eq!(
            canonical_media_path(0, "/storage/emulated/0/MTXX/export.jpg").as_deref(),
            Some("/storage/emulated/0/MTXX/export.jpg")
        );
        // Ownership validation still rejects non-input files for sweeps.
        assert_eq!(
            canonical_apricot_input_path(10, "/data/media/10/DCIM/Camera/MEITU_1.jpg"),
            None
        );
    }

    #[test]
    fn foreign_profile_paths_are_rejected() {
        assert_eq!(
            canonical_media_path(10, "/data/media/11/Pictures/Apricot/apricot_2_1.jpg"),
            None
        );
        assert_eq!(canonical_media_path(10, "/sdcard/Pictures/Apricot/x.jpg"), None);
        assert_eq!(
            canonical_media_path(10, "/storage/emulated/11/DCIM/Camera/MEITU_1.jpg"),
            None
        );
        assert_eq!(
            canonical_media_path(0, "/sdcard/Pictures/Apricot/apricot_1.jpg").as_deref(),
            Some("/storage/emulated/0/Pictures/Apricot/apricot_1.jpg")
        );
        assert_eq!(
            canonical_media_path(
                10,
                "/data/media/10/Pictures/Apricot/apricot_1_1797657773670973800.jpg"
            )
            .as_deref(),
            Some("/storage/emulated/10/Pictures/Apricot/apricot_1_1797657773670973800.jpg")
        );
        // Traversal must never plan a deletion outside the Apricot directory.
        assert_eq!(
            canonical_media_path(0, "/sdcard/Pictures/Apricot/../../DCIM/Camera/MEITU_1.jpg"),
            None
        );
        // Sweep ownership validation rejects the traversing path even though
        // plain canonicalization normalizes foreign profiles only.
        assert_eq!(
            canonical_apricot_input_path(
                0,
                "/sdcard/Pictures/Apricot/../../DCIM/Camera/MEITU_1.jpg"
            ),
            None
        );
    }

    #[test]
    fn duplicate_display_names_resolve_by_exact_path() {
        let output = "\
Row: 0 _id=1000008020, _data=/storage/emulated/10/Pictures/Apricot/dup.jpg
Row: 1 _id=1000009000, _data=/storage/emulated/10/DCIM/Camera/dup.jpg
";
        assert_eq!(
            extract_media_id_for_path(
                output,
                "/storage/emulated/10/DCIM/Camera/dup.jpg"
            ),
            Some("1000009000".to_owned())
        );
        assert_eq!(
            extract_media_id_for_path(
                output,
                "/storage/emulated/10/Pictures/Apricot/dup.jpg"
            ),
            Some("1000008020".to_owned())
        );
        assert_eq!(
            extract_media_id_for_path(output, "/storage/emulated/11/Pictures/Apricot/dup.jpg"),
            None
        );
    }

    #[test]
    fn telemetry_script_covers_every_profile_without_private_dirs() {
        for user in [0u32, 10, 11] {
            let script = storage_du_script(user);
            assert!(script.contains("/Pictures/Apricot"));
            assert!(script.contains("/pic_temp"));
            assert!(!script.contains("/cache"));
            if user == 0 {
                assert!(script.contains("/sdcard/Pictures/Apricot"));
            } else {
                assert!(script.contains(&format!("/data/media/{user}/Pictures/Apricot")));
            }
        }
    }

    #[test]
    fn journal_roundtrip_and_targeted_removal() {
        let root = std::env::temp_dir().join(format!("apricot-journal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp").join("journal"));
        let entry = ExportJournalEntry {
            worker: 2,
            android_user: 11,
            remote_path: "/storage/emulated/11/DCIM/Camera/MEITU_1.jpg".to_owned(),
            token: "t1".to_owned(),
            expected_size: Some(1234),
            host_path: None,
            host_verified: false,
        };
        record_export_journal(&root, &entry).expect("record");
        let other = ExportJournalEntry {
            worker: 1,
            android_user: 10,
            remote_path: "/storage/emulated/10/DCIM/Camera/MEITU_2.jpg".to_owned(),
            token: "t2".to_owned(),
            expected_size: None,
            host_path: None,
            host_verified: false,
        };
        record_export_journal(&root, &other).expect("record");

        let (loaded, failures) = load_export_journal(&root);
        assert!(failures.is_empty());
        assert_eq!(loaded.len(), 2);
        assert!(loaded.iter().any(|(_, e)| e == &entry));

        // Removing one worker's entry must preserve the other (an
        // unconfirmed export of a different worker stays recoverable), and
        // the same remote path under a different Android user never matches.
        assert!(
            remove_export_journal_entry(&root, 2, 11, &entry.remote_path).expect("remove")
        );
        let (loaded, _) = load_export_journal(&root);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].1, other);
        assert!(
            !remove_export_journal_entry(&root, 2, 11, &entry.remote_path).expect("remove")
        );
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp").join("journal"));
    }

    #[test]
    fn journal_read_failures_are_reported_not_dropped() {
        let root = std::env::temp_dir().join(format!("apricot-journal-bad-{}", std::process::id()));
        let directory = root.join(".meitu-temp").join("journal");
        std::fs::create_dir_all(&directory).expect("mkdir");
        std::fs::write(directory.join("worker0_user0_broken.json"), "{not json").expect("write");
        let (entries, failures) = load_export_journal(&root);
        assert!(entries.is_empty());
        assert_eq!(failures.len(), 1);
        assert!(failures[0].0.ends_with("worker0_user0_broken.json"));
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp").join("journal"));
    }

    #[test]
    fn restart_recovery_after_host_storage_before_android_confirmation() {
        let verified = ExportJournalEntry {
            worker: 0,
            android_user: 0,
            remote_path: "/storage/emulated/0/DCIM/Camera/MEITU_1.jpg".to_owned(),
            token: "t".to_owned(),
            expected_size: Some(10),
            host_path: Some("C:/host/export.jpg".to_owned()),
            host_verified: true,
        };
        // Crash between verified host storage and Android confirmation: the
        // next preparation must finish the Android-side cleanup.
        assert_eq!(
            plan_journal_reconciliation(&verified, true),
            JournalReconciliation::DeleteAndroidExport
        );
        // The Android file is already gone and host storage was verified:
        // retire the entry, delete nothing.
        assert_eq!(
            plan_journal_reconciliation(&verified, false),
            JournalReconciliation::RetireEntry
        );
        let unverified = ExportJournalEntry {
            host_verified: false,
            host_path: None,
            ..verified.clone()
        };
        // Unverified: always preserve, even when the Android file appears
        // absent — absence alone never proves host persistence.
        assert_eq!(
            plan_journal_reconciliation(&unverified, true),
            JournalReconciliation::Preserve
        );
        assert_eq!(
            plan_journal_reconciliation(&unverified, false),
            JournalReconciliation::Preserve
        );
    }

    #[test]
    fn host_copy_verification_requires_exact_size() {
        let root = std::env::temp_dir().join(format!("apricot-host-verify-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("mkdir");
        let host = root.join("stored.jpg");
        std::fs::write(&host, [0u8; 10]).expect("write");
        let path = host.to_string_lossy().into_owned();
        assert!(verify_host_copy(&path, Some(10)));
        assert!(!verify_host_copy(&path, Some(11)));
        assert!(verify_host_copy(&path, None));
        assert!(!verify_host_copy(&path_with_missing(&root), None));
        let _ = std::fs::remove_dir_all(root);
    }

    fn path_with_missing(root: &std::path::Path) -> String {
        root.join("missing.jpg").to_string_lossy().into_owned()
    }

    #[test]
    fn mediastore_retry_distinguishes_missing_rows_from_failures() {
        let canonical = "/storage/emulated/10/DCIM/Camera/MEITU_1.jpg";
        let output = "Row: 0 _id=42, _data=/storage/emulated/10/DCIM/Camera/MEITU_1.jpg\n";
        assert_eq!(
            classify_media_retry(Some(output), canonical),
            MediaRetryOutcome::DeleteRow("42".to_owned())
        );
        // A successful query without a match proves the row is gone.
        assert_eq!(
            classify_media_retry(Some(""), canonical),
            MediaRetryOutcome::RowAbsent
        );
        // A failed query is unresolved, never "row absent".
        assert_eq!(
            classify_media_retry(None, canonical),
            MediaRetryOutcome::QueryFailed
        );
    }

    #[test]
    fn pending_media_cleanup_roundtrip_and_dedup() {
        let root = std::env::temp_dir().join(format!("apricot-media-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp"));
        record_pending_media_cleanup(&root, 10, "/storage/emulated/10/DCIM/a.jpg").expect("record");
        record_pending_media_cleanup(&root, 10, "/storage/emulated/10/DCIM/a.jpg").expect("dup");
        record_pending_media_cleanup(&root, 11, "/storage/emulated/10/DCIM/a.jpg").expect("other");
        let pending = load_pending_media_cleanup(&root).expect("load");
        assert_eq!(pending.len(), 2);
        remove_pending_media_cleanup(&root, 10, "/storage/emulated/10/DCIM/a.jpg").expect("drop");
        let pending = load_pending_media_cleanup(&root).expect("load");
        assert_eq!(
            pending,
            vec![PendingMediaCleanup {
                android_user: 11,
                canonical_path: "/storage/emulated/10/DCIM/a.jpg".to_owned(),
            }]
        );
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp"));
    }
}
