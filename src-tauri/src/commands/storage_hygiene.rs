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

/// Canonical MediaStore `_data` form of an Apricot storage path.
/// Accepts the host-side spellings Apricot itself produces
/// (`/sdcard/...`, `/data/media/{u}/...`, `/storage/emulated/{u}/...`) and
/// rejects anything else, including other profiles' paths, so a worker can
/// never plan deletion of a foreign profile's file.
pub fn canonical_media_path(android_user: u32, path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let canonical = if let Some(rest) = trimmed.strip_prefix("/sdcard/") {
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
    path_is_in_apricot_dir(android_user, &canonical).then_some(canonical)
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
        .map(|path| canonical_media_path(android_user, path))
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
        let Some(canonical) = canonical_media_path(android_user, path) else {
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportJournalEntry {
    pub worker: usize,
    pub android_user: u32,
    pub remote_path: String,
    pub token: String,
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

/// Load every recorded export journal entry with its file path.
pub fn load_export_journal(project_root: &Path) -> Vec<(PathBuf, ExportJournalEntry)> {
    let Ok(entries) = std::fs::read_dir(journal_dir(project_root)) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for file in entries.flatten() {
        let path = file.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(entry) = serde_json::from_str::<ExportJournalEntry>(&text)
        {
            result.push((path, entry));
        }
    }
    result.sort_by(|left, right| left.0.cmp(&right.0));
    result
}

/// Remove one journal entry after its export was confirmed: the host copy is
/// verified and the Android file is gone. Returns Ok(false) when no entry
/// matches, which is normal for a first confirmation.
pub fn remove_export_journal_entry(
    project_root: &Path,
    worker: usize,
    remote_path: &str,
) -> Result<bool, String> {
    let mut removed = false;
    for (path, entry) in load_export_journal(project_root) {
        if entry.worker == worker && entry.remote_path == remote_path {
            std::fs::remove_file(&path).map_err(|error| error.to_string())?;
            removed = true;
        }
    }
    Ok(removed)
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
    fn foreign_profile_paths_are_rejected() {
        assert_eq!(
            canonical_media_path(10, "/data/media/11/Pictures/Apricot/apricot_2_1.jpg"),
            None
        );
        assert_eq!(canonical_media_path(10, "/sdcard/Pictures/Apricot/x.jpg"), None);
        assert_eq!(
            canonical_media_path(10, "/data/media/10/DCIM/Camera/MEITU_1.jpg"),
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
        };
        record_export_journal(&root, &entry).expect("record");
        let other = ExportJournalEntry {
            worker: 1,
            android_user: 10,
            remote_path: "/storage/emulated/10/DCIM/Camera/MEITU_2.jpg".to_owned(),
            token: "t2".to_owned(),
        };
        record_export_journal(&root, &other).expect("record");

        let loaded = load_export_journal(&root);
        assert_eq!(loaded.len(), 2);
        assert!(loaded.iter().any(|(_, e)| e == &entry));

        // Removing one worker's entry must preserve the other (an
        // unconfirmed export of a different worker stays recoverable).
        assert!(remove_export_journal_entry(&root, 2, &entry.remote_path).expect("remove"));
        let loaded = load_export_journal(&root);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].1, other);
        assert!(!remove_export_journal_entry(&root, 2, &entry.remote_path).expect("remove"));
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp").join("journal"));
    }
}
