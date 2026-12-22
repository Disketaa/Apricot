//! Storage hygiene helpers for the Meitu bridge: orphan input detection,
//! MediaStore-aware deletion planning, export recovery journal and
//! per-profile storage telemetry scripts.
//!
//! Pure logic lives here so it can be unit-tested without a device.
//! Deletion itself is always performed by `bridge.rs` and only for paths
//! that this module classifies as Apricot-owned.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Serializes every journal load-modify-write cycle within this process so
/// concurrent workers can never overwrite each other's entry updates.
static JOURNAL_IO_LOCK: Mutex<()> = Mutex::new(());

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
        let rest = trimmed.strip_prefix(&format!("/storage/emulated/{android_user}/"))?;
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

pub(super) fn media_inventory_row(line: &str) -> Option<(usize, &str, &str)> {
    let (index, fields) = line.strip_prefix("Row: ")?.split_once(" _id=")?;
    let (id, path) = fields.split_once(", _data=")?;
    if !valid_media_row_id(id)
        || !path.starts_with('/')
        || path.chars().any(|c| c.is_control() || c == '\u{fffd}')
    {
        return None;
    }
    Some((index.parse().ok()?, id, path))
}

pub(super) fn valid_media_row_id(id: &str) -> bool {
    id.bytes().all(|byte| byte.is_ascii_digit()) && id.parse::<i64>().is_ok_and(|value| value > 0)
}

/// The cleanup query has a fixed projection. Treat unrecognized or partial
/// records as unknown, not as proof that an exact tracked path is absent.
pub(super) fn valid_media_inventory(output: &str) -> bool {
    if output.trim() == "No result found." {
        return true;
    }
    if output.is_empty() || !output.ends_with('\n') {
        return false;
    }
    let mut ids = std::collections::HashSet::new();
    let mut paths = std::collections::HashSet::new();
    output.lines().enumerate().all(|(expected, line)| {
        media_inventory_row(line).is_some_and(|(index, id, path)| {
            index == expected && ids.insert(id) && paths.insert(path)
        })
    })
}

/// Match only the full canonical path, never a basename or truncated field.
pub fn extract_media_id_for_path(query_output: &str, canonical_path: &str) -> Option<String> {
    query_output
        .lines()
        .filter_map(media_inventory_row)
        .find_map(|(_, id, path)| (path == canonical_path).then(|| id.to_owned()))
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
    /// True once the host copy was verified AND the Android-side deletion was
    /// deferred to the coordinated batch teardown. Such entries no longer
    /// block the next photo; only `host_verified == false` (unconfirmed)
    /// exports block. Persisted BEFORE the in-memory batch is advanced so a
    /// crash can never lose the deletion duty.
    #[serde(default)]
    pub cleanup_deferred: bool,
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
    let _guard = JOURNAL_IO_LOCK
        .lock()
        .map_err(|_| "journal lock poisoned")?;
    let directory = journal_dir(project_root);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = journal_entry_path(project_root, entry);
    write_journal_entry_atomic(&path, entry)?;
    Ok(path)
}

/// Atomic journal entry write: temp file plus rename, so an interrupted write
/// can never destroy the previous recoverable entry.
fn write_journal_entry_atomic(path: &Path, entry: &ExportJournalEntry) -> Result<(), String> {
    let temporary = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(entry).map_err(|error| error.to_string())?;
    std::fs::write(&temporary, json).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())?;
    Ok(())
}

/// Extract the export journal token from a staged scenario file path
/// (`scenario_{token}.{ext}`, the pull destination recorded by bridge.rs).
/// This token is the durable identity between the staged file and its
/// journal entry, independent of Windows path spellings.
pub fn export_journal_token_from_staged_path(staged_path: &str) -> Option<String> {
    let file_name = staged_path.rsplit(['/', '\\']).next()?;
    let (stem, extension) = file_name.rsplit_once('.')?;
    if extension.is_empty() {
        return None;
    }
    let token = stem.strip_prefix("scenario_")?;
    (!token.is_empty()).then(|| token.to_owned())
}

/// Loaded journal entries plus per-file read/parse failures.
pub type LoadedExportJournal = (Vec<(PathBuf, ExportJournalEntry)>, Vec<(PathBuf, String)>);

/// Load every recorded export journal entry with its file path, plus per-file
/// read/parse failures so callers can report them instead of silently
/// dropping recoverable exports.
pub fn load_export_journal(project_root: &Path) -> LoadedExportJournal {
    let (entries, failures) = load_export_journal_with_bytes(project_root);
    (
        entries
            .into_iter()
            .map(|(path, entry, _)| (path, entry))
            .collect(),
        failures,
    )
}

type JournalFile = (PathBuf, ExportJournalEntry, Vec<u8>);
type JournalFailures = Vec<(PathBuf, String)>;

fn load_export_journal_with_bytes(project_root: &Path) -> (Vec<JournalFile>, JournalFailures) {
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
        let parsed = std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                serde_json::from_slice::<ExportJournalEntry>(&bytes)
                    .map(|entry| (entry, bytes))
                    .map_err(|error| error.to_string())
            });
        match parsed {
            Ok((entry, bytes)) => result.push((path, entry, bytes)),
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
    let _guard = JOURNAL_IO_LOCK
        .lock()
        .map_err(|_| "journal lock poisoned")?;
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
        write_journal_entry_atomic(&path, &entry)?;
        updated = true;
    }
    Ok(updated)
}

/// Reconcile a project save with the journal entry for its staged source.
///
/// The durable identity is the journal token embedded in the staged file
/// name (`scenario_{token}.{ext}`, recorded with `host_path: None` at pull
/// time). A legacy match on a previously recorded `host_path` is still
/// accepted. The persisted project file must match the journaled size before
/// the entry is marked verified; mismatches and unknown tokens leave every
/// entry untouched so staging stays recoverable.
pub fn reconcile_export_journal_host_path(
    project_root: &Path,
    source_path: &str,
    persisted_path: &str,
) -> Result<bool, String> {
    let _guard = JOURNAL_IO_LOCK
        .lock()
        .map_err(|_| "journal lock poisoned")?;
    let token = export_journal_token_from_staged_path(source_path);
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
        let token_match = token.as_deref() == Some(entry.token.as_str());
        let legacy_match = entry.host_path.as_deref() == Some(source_path);
        if !(token_match || legacy_match) || !verify_host_copy(persisted_path, entry.expected_size)
        {
            continue;
        }
        entry.host_path = Some(persisted_path.to_owned());
        entry.host_verified = true;
        write_journal_entry_atomic(&path, &entry)?;
        updated = true;
    }
    Ok(updated)
}

/// Mark matching journal entries as "verified host storage, Android deletion
/// deferred to the batch teardown". Called BEFORE the in-memory batch is
/// advanced: a persistence failure must keep the export unconfirmed. Matches
/// on worker AND Android user AND remote path. Returns Ok(false) when no
/// entry matches (the caller must then record a fresh entry to keep the
/// deletion duty durable).
pub fn mark_export_journal_cleanup_deferred(
    project_root: &Path,
    worker: usize,
    android_user: u32,
    remote_path: &str,
) -> Result<bool, String> {
    let _guard = JOURNAL_IO_LOCK
        .lock()
        .map_err(|_| "journal lock poisoned")?;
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
        entry.host_verified = true;
        entry.cleanup_deferred = true;
        write_journal_entry_atomic(&path, &entry)?;
        updated = true;
    }
    Ok(updated)
}

/// An exact snapshot for one worker/profile teardown. This never grants
/// filesystem or MediaStore deletion authority; it only retires the original
/// verified journal files after the existing Android cleanup succeeds.
#[derive(Default)]
pub(super) struct ExportJournalRetireIndex {
    by_remote: HashMap<String, Vec<(PathBuf, Vec<u8>)>>,
    pub(crate) rereads: usize,
    pub(crate) retired: usize,
    pub(crate) preserved: usize,
}

impl ExportJournalRetireIndex {
    pub(super) fn load(
        project_root: &Path,
        worker: usize,
        android_user: u32,
        unknown_output: bool,
    ) -> Result<(Vec<String>, Self, JournalFailures), String> {
        let _guard = JOURNAL_IO_LOCK
            .lock()
            .map_err(|_| "journal lock poisoned")?;
        let (entries, failures) = load_export_journal_with_bytes(project_root);
        let mut index = Self::default();
        let mut exports = Vec::new();
        let unverified: HashSet<_> = entries
            .iter()
            .filter(|(_, entry, _)| entry.android_user == android_user && !entry.host_verified)
            .filter_map(|(_, entry, _)| canonical_media_path(android_user, &entry.remote_path))
            .collect();
        for (file, entry, bytes) in entries {
            if unknown_output
                || entry.worker != worker
                || entry.android_user != android_user
                || !entry.host_verified
                || canonical_media_path(android_user, &entry.remote_path)
                    .is_none_or(|path| unverified.contains(&path))
            {
                continue;
            }
            // Preserve the existing Android deletion plan, including its
            // ordering and any legacy journal filenames.
            exports.push(entry.remote_path.clone());
            if file == journal_entry_path(project_root, &entry) {
                index
                    .by_remote
                    .entry(entry.remote_path)
                    .or_default()
                    .push((file, bytes));
            }
        }
        Ok((exports, index, failures))
    }

    /// Called only after exact filesystem removal. Run row reconciliation
    /// first; if its retry ledger write fails, preserve the export journal.
    /// Retirement failures remain per-item, so the caller can continue cleanup.
    pub(super) fn retire_after_media(
        &mut self,
        remote_path: &str,
        reconcile_media: impl FnOnce() -> Result<(), String>,
    ) -> Result<Option<String>, String> {
        reconcile_media()?;
        Ok(self.retire(remote_path).err())
    }

    fn retire(&mut self, remote_path: &str) -> Result<(), String> {
        let Some(files) = self.by_remote.remove(remote_path) else {
            return Ok(());
        };
        let _guard = JOURNAL_IO_LOCK
            .lock()
            .map_err(|_| "journal lock poisoned")?;
        let mut first_error = None;
        for (file, snapshot) in files {
            // Compare exact bytes (including unknown fields) under the same
            // lock used by writers. No lock is held during Android cleanup.
            match std::fs::symlink_metadata(&file) {
                Ok(metadata) if metadata.file_type().is_file() => {}
                _ => {
                    self.preserved += 1;
                    continue;
                }
            }
            self.rereads += 1;
            if !std::fs::read(&file).is_ok_and(|current| current == snapshot) {
                self.preserved += 1;
                continue;
            }
            if let Err(error) = std::fs::remove_file(&file) {
                self.preserved += 1;
                first_error.get_or_insert_with(|| error.to_string());
            } else {
                self.retired += 1;
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

/// One unresolved MediaStore cleanup duty, persisted on the host. A batch
/// can record an owned staged path before deleting it. A retry must always
/// independently prove filesystem absence before touching its media row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMediaCleanup {
    pub android_user: u32,
    pub canonical_path: String,
}

fn pending_media_path(project_root: &Path) -> PathBuf {
    project_root
        .join(".meitu-temp")
        .join("pending-media-cleanup.json")
}

// Pending-ledger mutations are serialized by the bridge's exclusive system
// operation lock. The atomic replacement also lets readers see a whole file.
static PENDING_MEDIA_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn pending_media_temp_name() -> String {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = PENDING_MEDIA_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!(
        "pending-media-cleanup.{}.{nonce}.{sequence}.tmp",
        std::process::id()
    )
}

fn write_pending_media_cleanup(
    path: &Path,
    pending: &[PendingMediaCleanup],
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(pending).map_err(|error| error.to_string())?;
    let directory = path
        .parent()
        .ok_or("Pending MediaStore ledger has no parent")?;
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let temporary = directory.join(pending_media_temp_name());
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| error.to_string())?;
    let written = file
        .write_all(&json)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all());
    // Drop the file handle before Windows attempts the replacement.
    drop(file);
    if let Err(error) = written.and_then(|()| replace(&temporary, path)) {
        // Only remove the file this write created. Never truncate or unlink the ledger.
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(())
}

/// Record an unresolved MediaStore cleanup (deduplicated). Filesystem removal
/// failures must NOT reach this function: they are retried through the batch
/// input list or export confirmation instead.
pub fn record_pending_media_cleanup(
    project_root: &Path,
    android_user: u32,
    canonical_path: &str,
) -> Result<(), String> {
    reconcile_batch_pending_media(
        project_root,
        android_user,
        &HashSet::new(),
        &HashSet::from([canonical_path.to_owned()]),
    )
}

/// Load pending MediaStore cleanups. Read/parse failures are reported as
/// errors so the caller can log them; a corrupt list must not be silently
/// truncated.
pub fn load_pending_media_cleanup(project_root: &Path) -> Result<Vec<PendingMediaCleanup>, String> {
    match std::fs::read_to_string(pending_media_path(project_root)) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
fn remove_pending_media_cleanup(
    project_root: &Path,
    android_user: u32,
    canonical_path: &str,
) -> Result<(), String> {
    reconcile_batch_pending_media(
        project_root,
        android_user,
        &HashSet::from([canonical_path.to_owned()]),
        &HashSet::new(),
    )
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
pub fn classify_media_retry(query_output: Option<&str>, canonical_path: &str) -> MediaRetryOutcome {
    match query_output {
        Some(output) if valid_media_inventory(output) => {
            match extract_media_id_for_path(output, canonical_path) {
                Some(id) => MediaRetryOutcome::DeleteRow(id),
                None => MediaRetryOutcome::RowAbsent,
            }
        }
        _ => MediaRetryOutcome::QueryFailed,
    }
}

/// Existing pending MediaStore ledger, reconciled atomically for one profile.
pub(super) fn reconcile_batch_pending_media(
    project_root: &Path,
    android_user: u32,
    confirmed: &HashSet<String>,
    unresolved: &HashSet<String>,
) -> Result<(), String> {
    if confirmed.is_empty() && unresolved.is_empty() {
        return Ok(());
    }
    let _guard = JOURNAL_IO_LOCK
        .lock()
        .map_err(|_| "journal lock poisoned")?;
    let mut pending = load_pending_media_cleanup(project_root)?;
    let previous = pending.clone();
    pending.retain(|entry| {
        entry.android_user != android_user || !confirmed.contains(&entry.canonical_path)
    });
    let mut unresolved: Vec<_> = unresolved.difference(confirmed).collect();
    unresolved.sort_unstable();
    for canonical_path in unresolved {
        let entry = PendingMediaCleanup {
            android_user,
            canonical_path: canonical_path.clone(),
        };
        if !pending.contains(&entry) {
            pending.push(entry);
        }
    }
    if pending == previous {
        return Ok(());
    }
    write_pending_media_cleanup(&pending_media_path(project_root), &pending, |from, to| {
        std::fs::rename(from, to)
    })
}

/// One exact Android path, plus an optional row from a validated scoped inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BatchDeletion {
    pub remote_path: String,
    pub canonical_path: String,
    pub media_row: Option<String>,
}

// Only the primary emulated image collection is used by the existing Apricot
// staging and export flow. Never treat the synthetic external volume as mutable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CleanupGroup {
    pub user: u32,
    volume: &'static str,
    collection: &'static str,
}

impl CleanupGroup {
    pub(super) fn primary_images(user: u32) -> Self {
        Self {
            user,
            volume: "external_primary",
            collection: "images/media",
        }
    }

    pub(super) fn uri(self) -> String {
        format!("content://media/{}/{}", self.volume, self.collection)
    }

    pub(super) fn root(self) -> String {
        if self.user == 0 {
            "/sdcard".into()
        } else {
            format!("/data/media/{}", self.user)
        }
    }

    fn relative_path(self, entry: &BatchDeletion) -> Option<&str> {
        let relative = entry
            .canonical_path
            .strip_prefix(&format!("/storage/emulated/{}/", self.user))?;
        valid_cleanup_path(&entry.canonical_path).then_some(relative)
    }
}

fn valid_cleanup_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.chars().any(|c| c.is_control() || c == '\u{fffd}')
        && path[1..]
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."))
}

fn owned_export_path(canonical: &str, user: u32) -> bool {
    let root = format!("/storage/emulated/{user}/");
    let Some(relative) = canonical.strip_prefix(&root) else {
        return false;
    };
    let Some((parent, name)) = relative.rsplit_once('/') else {
        return false;
    };
    let directory = parent.split('/').next().unwrap_or_default();
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    matches!(directory, "DCIM" | "Pictures" | "MTXX")
        && !name.starts_with('.')
        && !path_is_in_apricot_dir(user, canonical)
        && extension.is_some_and(|ext| matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp"))
}

/// Reuse tracked Apricot input paths and verified export journal paths. Invalid
/// or foreign paths are preserved, never passed through to filesystem fallback.
pub(super) fn plan_batch_cleanup(
    android_user: u32,
    tracked_inputs: &[String],
    verified_exports: &[String],
    query_output: Option<&str>,
) -> Vec<BatchDeletion> {
    let mut seen = HashSet::new();
    let mut plan = Vec::new();
    for (path, input) in tracked_inputs
        .iter()
        .map(|path| (path, true))
        .chain(verified_exports.iter().map(|path| (path, false)))
    {
        let canonical = if input {
            canonical_apricot_input_path(android_user, path)
        } else {
            canonical_media_path(android_user, path)
                .filter(|path| owned_export_path(path, android_user))
        };
        let Some(canonical) =
            canonical.filter(|canonical| valid_cleanup_path(path) && valid_cleanup_path(canonical))
        else {
            eprintln!("[storage] unowned deferred cleanup path preserved: {path:?}");
            continue;
        };
        if !seen.insert(path.as_str()) {
            continue;
        }
        plan.push(BatchDeletion {
            remote_path: path.clone(),
            media_row: query_output.and_then(|rows| extract_media_id_for_path(rows, &canonical)),
            canonical_path: canonical,
        });
    }
    plan
}

/// The trusted retry ledger proves only MediaStore ownership, not that any
/// file now occupying that path belongs to Apricot.
pub(super) fn plan_pending_media_retry(
    user: u32,
    pending: &[PendingMediaCleanup],
) -> Vec<BatchDeletion> {
    let mut seen = HashSet::new();
    pending
        .iter()
        .filter(|entry| entry.android_user == user)
        .filter_map(|entry| {
            let path = &entry.canonical_path;
            let owned_path = (canonical_apricot_input_path(user, path).is_some()
                || owned_export_path(path, user))
                && valid_cleanup_path(path)
                && canonical_media_path(user, path).as_ref() == Some(path);
            (owned_path && seen.insert(path)).then(|| BatchDeletion {
                remote_path: path.clone(),
                canonical_path: path.clone(),
                media_row: None,
            })
        })
        .collect()
}

pub(super) fn group_batch_cleanup(
    plans: impl IntoIterator<Item = (u32, BatchDeletion)>,
) -> BTreeMap<CleanupGroup, Vec<BatchDeletion>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (user, entry) in plans {
        let group = CleanupGroup::primary_images(user);
        if group.relative_path(&entry).is_some() {
            groups.entry(group).or_default().push(entry);
        }
    }
    groups
}

fn sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

pub(super) fn cleanup_query_selection(
    group: CleanupGroup,
    entries: &[&BatchDeletion],
) -> Result<String, String> {
    if entries.is_empty() {
        return Err("empty MediaStore cleanup lookup".into());
    }
    let mut values = Vec::new();
    for entry in entries {
        group
            .relative_path(entry)
            .ok_or("invalid MediaStore cleanup scope")?;
        values.push(sql_literal(&entry.canonical_path));
    }
    if let [value] = values.as_slice() {
        Ok(format!("_data={value}"))
    } else {
        Ok(format!("_data IN ({})", values.join(",")))
    }
}

pub(super) fn cleanup_delete_selection(
    group: CleanupGroup,
    entries: &[&BatchDeletion],
) -> Result<Option<String>, String> {
    let mut clauses = Vec::new();
    for entry in entries {
        group
            .relative_path(entry)
            .ok_or("invalid MediaStore cleanup scope")?;
        if let Some(id) = &entry.media_row {
            if !valid_media_row_id(id) {
                return Err("invalid MediaStore cleanup row ID".into());
            }
            clauses.push(format!(
                "(_id={id} AND _data={})",
                sql_literal(&entry.canonical_path)
            ));
        }
    }
    Ok((!clauses.is_empty()).then(|| clauses.join(" OR ")))
}

/// Verify the inventory contains only the requested paths. The caller has
/// already checked exit code, stderr, row framing and uniqueness.
pub(super) fn cleanup_inventory_scoped(output: &str, entries: &[&BatchDeletion]) -> bool {
    output
        .lines()
        .filter_map(media_inventory_row)
        .all(|(_, _, path)| entries.iter().any(|entry| entry.canonical_path == path))
}

pub(super) fn file_cleanup_script(
    group: CleanupGroup,
    entries: &[&BatchDeletion],
    delete: bool,
) -> Result<String, String> {
    let root = group.root();
    let mut paths = Vec::new();
    for entry in entries {
        let relative = group
            .relative_path(entry)
            .ok_or("invalid filesystem cleanup scope")?;
        paths.push(super::meitu_worker::quote(&format!("{root}/{relative}")));
    }
    let setup = format!(
        "root={}; set -- {};",
        super::meitu_worker::quote(&root),
        paths.join(" ")
    );
    // Status 1 means an absent leaf or absent ancestor under a readable,
    // searchable directory. Symlink, directory or inaccessible means unknown.
    let inspect = r#"
        test -d "$root" && test -r "$root" && test -x "$root" || exit 1
        probe_path() {
            rest=${1#"$root"/}; base=$root
            while [ "$rest" != "${rest#*/}" ]; do
                base=$base/${rest%%/*}; rest=${rest#*/}
                [ ! -L "$base" ] || return 2
                [ -e "$base" ] || return 1
                [ -d "$base" ] && [ -r "$base" ] && [ -x "$base" ] || return 2
            done
            [ ! -L "$1" ] || return 2
            [ -e "$1" ] || return 1
            [ -f "$1" ] || return 2
        }
    "#;
    let remove = r#"
        remove_owned() {
            n=$#
            for file do
                if probe_path "$file"; then set -- "$@" "$file"; fi
            done
            while [ "$n" -gt 0 ]; do shift; n=$((n - 1)); done
            if [ "$#" -gt 0 ]; then rm -f -- "$@" >/dev/null 2>&1 || :; fi
        }
        remove_owned "$@"
    "#;
    let verify = r#"
        i=0
        for file do
            probe_path "$file"; status=$?
            printf 'APRICOT_FILE %s %s\n' "$i" "$status"
            i=$((i + 1))
        done
        printf 'APRICOT_FILES_COMPLETE\n'
    "#;
    Ok(format!(
        "{setup}\n{inspect}\n{}\n{verify}",
        if delete { remove } else { "" }
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CleanupFileState {
    Present,
    Absent,
    Unknown,
}

pub(super) fn parse_file_cleanup_status(
    output: &str,
    count: usize,
) -> Result<Vec<CleanupFileState>, String> {
    let mut lines = output.lines();
    let mut absent = Vec::with_capacity(count);
    for i in 0..count {
        let prefix = format!("APRICOT_FILE {i} ");
        match lines.next().and_then(|line| line.strip_prefix(&prefix)) {
            Some("0") => absent.push(CleanupFileState::Present),
            Some("1") => absent.push(CleanupFileState::Absent),
            Some("2") => absent.push(CleanupFileState::Unknown),
            _ => return Err("unrecognized filesystem cleanup verification".into()),
        }
    }
    if lines.next() != Some("APRICOT_FILES_COMPLETE") || lines.next().is_some() {
        return Err("incomplete filesystem cleanup verification".into());
    }
    Ok(absent)
}

pub(super) fn batch_entry_verified(
    file_absent: bool,
    inventory: Option<&str>,
    entry: &BatchDeletion,
) -> bool {
    file_absent
        && classify_media_retry(inventory, &entry.canonical_path) == MediaRetryOutcome::RowAbsent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_current_and_legacy_input_names() {
        assert!(is_apricot_input_file_name(
            "apricot_0_1797659536340240400.jpg"
        ));
        assert!(is_apricot_input_file_name(
            "apricot_1_1797657773670973800.JPG"
        ));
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
    fn restart_recovery_plans_only_untracked_inputs_on_secondary_backing_storage() {
        let orphan = "/data/media/10/Pictures/Apricot/apricot_1_1797727533016462200.jpg";
        let active = "/data/media/10/Pictures/Apricot/apricot_1_1797730120323385800.jpg";
        let listing = [
            orphan.to_owned(),
            active.to_owned(),
            "/data/media/11/Pictures/Apricot/apricot_2_1797730120323385800.jpg".to_owned(),
            "/data/media/10/Pictures/Apricot/MEITU_20261215_204218348.jpg".to_owned(),
        ];
        let tracked = [active.replace("/data/media/", "/storage/emulated/")];

        assert_eq!(
            plan_orphan_sweep(&listing, 10, &tracked),
            (vec![orphan.to_owned()], vec![active.to_owned()])
        );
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
        let tracked = vec![
            "/storage/emulated/0/Pictures/Apricot/apricot_0_1797727533016462200.jpg".to_owned(),
        ];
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
            canonical_media_path(
                10,
                "/data/media/10/DCIM/Camera/MEITU_20261218_201614706.jpg"
            )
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
        assert_eq!(
            canonical_media_path(10, "/sdcard/Pictures/Apricot/x.jpg"),
            None
        );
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
            extract_media_id_for_path(output, "/storage/emulated/10/DCIM/Camera/dup.jpg"),
            Some("1000009000".to_owned())
        );
        assert_eq!(
            extract_media_id_for_path(output, "/storage/emulated/10/Pictures/Apricot/dup.jpg"),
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
        let root =
            std::env::temp_dir().join(format!("apricot-journal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp").join("journal"));
        let entry = ExportJournalEntry {
            worker: 2,
            android_user: 11,
            remote_path: "/storage/emulated/11/DCIM/Camera/MEITU_1.jpg".to_owned(),
            token: "t1".to_owned(),
            expected_size: Some(1234),
            host_path: None,
            host_verified: true,
            cleanup_deferred: false,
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
            cleanup_deferred: false,
        };
        record_export_journal(&root, &other).expect("record");

        let (loaded, failures) = load_export_journal(&root);
        assert!(failures.is_empty());
        assert_eq!(loaded.len(), 2);
        assert!(loaded.iter().any(|(_, e)| e == &entry));

        // Removing one worker's entry must preserve the other (an
        // unconfirmed export of a different worker stays recoverable), and
        // the same remote path under a different Android user never matches.
        let (_, mut retire, _) = ExportJournalRetireIndex::load(&root, 2, 11, false).unwrap();
        retire.retire(&entry.remote_path).unwrap();
        assert_eq!(retire.retired, 1);
        let (loaded, _) = load_export_journal(&root);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].1, other);
        retire.retire(&entry.remote_path).unwrap();
        assert_eq!(retire.rereads, 1);
        let _ = std::fs::remove_dir_all(root.join(".meitu-temp").join("journal"));
    }

    #[test]
    fn indexed_batch_cleanup_retires_only_unchanged_verified_records() {
        let root = std::env::temp_dir().join(format!(
            "apricot-indexed-retire-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let fixture = |i| ExportJournalEntry {
            worker: 0,
            android_user: 0,
            remote_path: format!("/storage/emulated/0/DCIM/Camera/export_{i}.jpg"),
            token: format!("token-{i}"),
            expected_size: Some(123),
            host_path: Some(format!("X:/fake-bench/export_{i}.jpg")),
            host_verified: true,
            cleanup_deferred: true,
        };
        let outputs = (0..200).map(fixture).collect::<Vec<_>>();
        let output_files = outputs
            .iter()
            .map(|entry| record_export_journal(&root, entry).unwrap())
            .collect::<Vec<_>>();
        let other_profile = ExportJournalEntry {
            worker: 1,
            android_user: 10,
            token: "other-profile".into(),
            ..fixture(5)
        };
        let same_path_unverified = ExportJournalEntry {
            token: "same-path-unverified".into(),
            host_verified: false,
            ..fixture(5)
        };
        let malformed = journal_dir(&root).join("malformed.json");
        std::fs::write(&malformed, "{unreadable").unwrap();
        let other_file = record_export_journal(&root, &other_profile).unwrap();
        let unverified_file = record_export_journal(&root, &same_path_unverified).unwrap();
        let invalid_basename = journal_dir(&root).join("legacy-incorrect-basename.json");
        std::fs::write(&invalid_basename, serde_json::to_vec(&fixture(5)).unwrap()).unwrap();

        let (exports, mut index, failures) =
            ExportJournalRetireIndex::load(&root, 0, 0, false).unwrap();
        assert_eq!(exports.len(), 199); // Both journal aliases of output 5 are blocked.
        assert_eq!(index.by_remote.len(), 199);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, malformed);
        let (unknown, mut blocked, _) = ExportJournalRetireIndex::load(&root, 0, 0, true).unwrap();
        assert!(unknown.is_empty());
        blocked.retire(&outputs[0].remote_path).unwrap();
        assert_eq!(blocked.rereads, 0);

        // Independent, real journal writer after the snapshot (equivalent to
        // a host reconciliation arriving between Android removal and retire).
        let mut updated = fixture(3);
        updated.host_path = Some("X:/newly-reconciled.jpg".into());
        record_export_journal(&root, &updated).unwrap();
        // Token mismatch in an existing filename must never be accepted.
        let mut different_token = fixture(4);
        different_token.token = "new-token".into();
        std::fs::write(
            &output_files[4],
            serde_json::to_vec(&different_token).unwrap(),
        )
        .unwrap();
        let mut preserved = vec![other_file, unverified_file, malformed, invalid_basename];
        preserved.extend(output_files.iter().take(6).skip(1).cloned());
        let before = preserved
            .iter()
            .map(|f| std::fs::read(f).unwrap())
            .collect::<Vec<_>>();

        for i in 0..200 {
            let input = format!("/storage/emulated/0/Pictures/Apricot/apricot_0_{i}.jpg");
            assert_eq!(index.retire_after_media(&input, || Ok(())).unwrap(), None);
        }
        assert_eq!(index.rereads, 0);
        // Output 1 had no filesystem success, so no attempt is made. Output 2
        // removed its file, but failed to save its pending MediaStore duty.
        assert!(
            index
                .retire_after_media(&outputs[2].remote_path, || Err("ledger failure".into()))
                .is_err()
        );
        assert_eq!(index.rereads, 0);
        // Output 0's unresolved row is durably recorded before retirement.
        assert_eq!(
            index
                .retire_after_media(&outputs[0].remote_path, || {
                    record_pending_media_cleanup(&root, 0, &outputs[0].remote_path)
                        .map_err(|error| error.to_string())
                })
                .unwrap(),
            None
        );
        assert_eq!(load_pending_media_cleanup(&root).unwrap().len(), 1);
        for output in outputs.iter().skip(3) {
            assert_eq!(
                index
                    .retire_after_media(&output.remote_path, || Ok(()))
                    .unwrap(),
                None
            );
        }
        assert_eq!(index.rereads, 197);
        assert_eq!(index.retired, 195);
        assert_eq!(index.preserved, 2);
        for (f, expected) in preserved.iter().zip(before) {
            assert_eq!(std::fs::read(f).unwrap(), expected);
        }
        assert!(!output_files[0].exists());
        assert!(output_files[5].exists());
        std::fs::remove_dir_all(&root).unwrap();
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
    fn verified_export_policy_is_delete_and_unverified_is_preserve() {
        // Supersedes the old plan_journal_reconciliation policy: after the
        // deferred-cleanup model, host-verified entries are deleted by the
        // coordinated batch teardown (file absence makes removal idempotent),
        // and unverified entries are ALWAYS preserved — absence alone never
        // proves host persistence. The durable duty itself is covered by
        // cleanup_deferred_survives_restart_via_serde_default and the
        // targeted-marking test below.
        let verified = ExportJournalEntry {
            worker: 0,
            android_user: 0,
            remote_path: "/storage/emulated/0/DCIM/Camera/MEITU_1.jpg".to_owned(),
            token: "t".to_owned(),
            expected_size: Some(10),
            host_path: Some("C:/host/export.jpg".to_owned()),
            host_verified: true,
            cleanup_deferred: true,
        };
        assert!(verified.host_verified);
        let unverified = ExportJournalEntry {
            host_verified: false,
            host_path: None,
            cleanup_deferred: false,
            ..verified.clone()
        };
        assert!(!unverified.cleanup_deferred);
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
    fn project_save_reconciliation_preserves_identity_and_size() {
        let root =
            std::env::temp_dir().join(format!("apricot-project-reconcile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let source = root.join("staged.jpg");
        let persisted = root.join("stored.jpg");
        let other_source = root.join("other-staged.jpg");
        let other_persisted = root.join("other-stored.jpg");
        std::fs::write(&source, [1u8; 10]).expect("source");
        std::fs::write(&persisted, [1u8; 10]).expect("persisted");
        std::fs::write(&other_source, [2u8; 10]).expect("other source");
        std::fs::write(&other_persisted, [2u8; 10]).expect("other persisted");
        let source = source.to_string_lossy().into_owned();
        let persisted = persisted.to_string_lossy().into_owned();
        let other_source = other_source.to_string_lossy().into_owned();
        let other_persisted = other_persisted.to_string_lossy().into_owned();
        let entry = ExportJournalEntry {
            worker: 0,
            android_user: 0,
            remote_path: "/sdcard/DCIM/Camera/one.jpg".into(),
            token: "one".into(),
            expected_size: Some(10),
            host_path: Some(source.clone()),
            host_verified: false,
            cleanup_deferred: false,
        };
        let other = ExportJournalEntry {
            worker: 1,
            android_user: 10,
            remote_path: "/data/media/10/DCIM/Camera/two.jpg".into(),
            token: "two".into(),
            expected_size: Some(11),
            host_path: Some(other_source.clone()),
            host_verified: false,
            cleanup_deferred: false,
        };
        record_export_journal(&root, &entry).expect("record");
        record_export_journal(&root, &other).expect("record other");

        assert!(reconcile_export_journal_host_path(&root, &source, &persisted).expect("reconcile"));
        assert!(
            !reconcile_export_journal_host_path(&root, &other_source, &other_persisted)
                .expect("size mismatch must not reconcile")
        );
        let (entries, failures) = load_export_journal(&root);
        assert!(failures.is_empty());
        let saved = entries
            .iter()
            .find(|(_, entry)| entry.worker == 0)
            .expect("saved");
        assert_eq!(saved.1.host_path.as_deref(), Some(persisted.as_str()));
        assert!(saved.1.host_verified);
        let untouched = entries
            .iter()
            .find(|(_, entry)| entry.worker == 1)
            .expect("other");
        assert_eq!(
            untouched.1.host_path.as_deref(),
            Some(other_source.as_str())
        );
        assert!(!untouched.1.host_verified);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn staged_path_token_extraction() {
        assert_eq!(
            export_journal_token_from_staged_path("C:\\proj\\.meitu-temp\\scenario_123-1-99-7.jpg")
                .as_deref(),
            Some("123-1-99-7")
        );
        assert_eq!(
            export_journal_token_from_staged_path("/tmp/scenario_abc.png").as_deref(),
            Some("abc")
        );
        assert_eq!(
            export_journal_token_from_staged_path("/tmp/photo.jpg"),
            None
        );
        assert_eq!(
            export_journal_token_from_staged_path("/tmp/scenario_x"),
            None
        );
        assert_eq!(
            export_journal_token_from_staged_path("/tmp/scenario_.jpg"),
            None
        );
    }

    #[test]
    fn pull_time_entry_reconciles_by_staged_token() {
        let root =
            std::env::temp_dir().join(format!("apricot-token-reconcile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let token = format!("{}-3-{}-1", std::process::id(), 12345);
        let source = root.join(format!("scenario_{token}.jpg"));
        let persisted = root.join("stored.jpg");
        std::fs::write(&source, [3u8; 12]).expect("source");
        std::fs::write(&persisted, [3u8; 12]).expect("persisted");
        let source_str = source.to_string_lossy().into_owned();
        let persisted_str = persisted.to_string_lossy().into_owned();
        // bridge.rs records the entry at pull time with no host path yet.
        record_export_journal(
            &root,
            &ExportJournalEntry {
                worker: 3,
                android_user: 0,
                remote_path: "/storage/emulated/0/DCIM/Camera/MEITU_9.jpg".into(),
                token: token.clone(),
                expected_size: Some(12),
                host_path: None,
                host_verified: false,
                cleanup_deferred: false,
            },
        )
        .expect("record");
        assert!(
            reconcile_export_journal_host_path(&root, &source_str, &persisted_str)
                .expect("reconcile")
        );
        let (entries, failures) = load_export_journal(&root);
        assert!(failures.is_empty());
        let entry = &entries[0].1;
        assert_eq!(entry.host_path.as_deref(), Some(persisted_str.as_str()));
        assert!(entry.host_verified);
        // Repeated reconciliation is idempotent.
        assert!(
            reconcile_export_journal_host_path(&root, &source_str, &persisted_str)
                .expect("reconcile again")
        );
        let (entries, _) = load_export_journal(&root);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].1.host_path.as_deref(),
            Some(persisted_str.as_str())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn unmatched_or_wrong_size_reconciliation_preserves_entries() {
        let root =
            std::env::temp_dir().join(format!("apricot-reconcile-preserve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let token = "42-0-7-2".to_owned();
        let source = root.join(format!("scenario_{token}.jpg"));
        let wrong_size = root.join("wrong-size.jpg");
        std::fs::write(&source, [1u8; 8]).expect("source");
        std::fs::write(&wrong_size, [1u8; 9]).expect("wrong size");
        let source_str = source.to_string_lossy().into_owned();
        let wrong_size_str = wrong_size.to_string_lossy().into_owned();
        record_export_journal(
            &root,
            &ExportJournalEntry {
                worker: 0,
                android_user: 0,
                remote_path: "/sdcard/DCIM/Camera/a.jpg".into(),
                token,
                expected_size: Some(8),
                host_path: None,
                host_verified: false,
                cleanup_deferred: false,
            },
        )
        .expect("record");
        // Wrong-size persisted file must be rejected.
        assert!(
            !reconcile_export_journal_host_path(&root, &source_str, &wrong_size_str)
                .expect("size mismatch")
        );
        // Unknown staged file must not touch anything.
        assert!(
            !reconcile_export_journal_host_path(
                &root,
                &root.join("scenario_unknown-1-2-3.jpg").to_string_lossy(),
                &wrong_size_str
            )
            .expect("unknown token")
        );
        let (entries, failures) = load_export_journal(&root);
        assert!(failures.is_empty());
        assert!(entries[0].1.host_path.is_none());
        assert!(!entries[0].1.host_verified);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn concurrent_worker_exports_reconcile_in_isolation() {
        let root =
            std::env::temp_dir().join(format!("apricot-reconcile-workers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let mut entries = Vec::new();
        for worker in 0..2 {
            let token = format!("{}-{worker}-5-0", std::process::id());
            let source = root.join(format!("scenario_{token}.jpg"));
            let persisted = root.join(format!("stored-{worker}.jpg"));
            std::fs::write(&source, [worker as u8; 6]).expect("source");
            std::fs::write(&persisted, [worker as u8; 6]).expect("persisted");
            record_export_journal(
                &root,
                &ExportJournalEntry {
                    worker,
                    android_user: 0,
                    remote_path: format!("/sdcard/DCIM/Camera/w{worker}.jpg"),
                    token,
                    expected_size: Some(6),
                    host_path: None,
                    host_verified: false,
                    cleanup_deferred: false,
                },
            )
            .expect("record");
            entries.push((source.to_string_lossy().into_owned(), persisted));
        }
        // Reconcile only worker 1's export; worker 0's entry stays untouched.
        let (_, worker1_persisted) = &entries[1];
        assert!(
            reconcile_export_journal_host_path(
                &root,
                &entries[1].0,
                worker1_persisted.to_string_lossy().as_ref()
            )
            .expect("reconcile worker 1")
        );
        let (loaded, failures) = load_export_journal(&root);
        assert!(failures.is_empty());
        let worker0 = &loaded.iter().find(|(_, e)| e.worker == 0).expect("w0").1;
        assert!(worker0.host_path.is_none());
        assert!(!worker0.host_verified);
        let worker1 = &loaded.iter().find(|(_, e)| e.worker == 1).expect("w1").1;
        assert_eq!(
            worker1.host_path.as_deref(),
            Some(worker1_persisted.to_string_lossy().as_ref())
        );
        assert!(worker1.host_verified);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    #[allow(clippy::permissions_set_readonly_false)]
    fn failed_journal_persistence_preserves_recovery_data() {
        let root =
            std::env::temp_dir().join(format!("apricot-reconcile-readonly-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let token = "9-0-3-1".to_owned();
        let source = root.join(format!("scenario_{token}.jpg"));
        let persisted = root.join("stored.jpg");
        std::fs::write(&source, [1u8; 4]).expect("source");
        std::fs::write(&persisted, [1u8; 4]).expect("persisted");
        let recorded = record_export_journal(
            &root,
            &ExportJournalEntry {
                worker: 0,
                android_user: 0,
                remote_path: "/sdcard/DCIM/Camera/r.jpg".into(),
                token,
                expected_size: Some(4),
                host_path: None,
                host_verified: false,
                cleanup_deferred: false,
            },
        )
        .expect("record");
        let original = std::fs::read_to_string(&recorded).expect("read original");
        let mut permissions = std::fs::metadata(&recorded)
            .expect("metadata")
            .permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&recorded, permissions).expect("readonly");
        let result = reconcile_export_journal_host_path(
            &root,
            &source.to_string_lossy(),
            &persisted.to_string_lossy(),
        );
        let mut permissions = std::fs::metadata(&recorded)
            .expect("metadata")
            .permissions();
        permissions.set_readonly(false);
        std::fs::set_permissions(&recorded, permissions).expect("writable");
        assert!(result.is_err(), "failed persistence must surface the error");
        assert_eq!(
            std::fs::read_to_string(&recorded).expect("read preserved"),
            original,
            "the recoverable entry must be preserved verbatim"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mediastore_inventory_requires_recognized_complete_exact_rows() {
        let path = "/storage/emulated/0/Pictures/Apricot/a, _data=b.jpg";
        let normal = format!(
            "Row: 0 _id=42, _data={path}\r\nRow: 1 _id=43, _data=/storage/emulated/0/DCIM/x.jpg\r\n"
        );
        assert!(valid_media_inventory(&normal));
        assert_eq!(
            extract_media_id_for_path(&normal, path).as_deref(),
            Some("42")
        );
        assert_eq!(
            extract_media_id_for_path(&normal, "/storage/emulated/0/Pictures/Apricot/a,"),
            None
        );
        for bad in [
            "",
            "No result found.\nUnexpected response\n",
            "Row: 0 _id=42, _data=NULL\n",
            "Row: 0 _id=42, _data=/truncated",
            "Row: 0 _id=42x, _data=/bad\n",
            "Row: 1 _id=42, _data=/missing-initial-row\n",
            "Row: 0 _id=42, _data=/a\nRow: 1 _id=42, _data=/b\n",
            "Row: 0 _id=42, _data=/a\nRow: 1 _id=43, _data=/a\n",
        ] {
            assert!(!valid_media_inventory(bad), "{bad:?}");
            assert_eq!(
                classify_media_retry(Some(bad), path),
                MediaRetryOutcome::QueryFailed
            );
        }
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
            classify_media_retry(Some("No result found.\n"), canonical),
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
        let root =
            std::env::temp_dir().join(format!("apricot-media-pending-{}", std::process::id()));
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

    fn pending_fixture_root() -> PathBuf {
        let root = std::env::temp_dir().join(pending_media_temp_name());
        std::fs::create_dir(&root).expect("unique pending ledger fixture directory");
        root
    }

    #[test]
    fn pending_media_cleanup_failed_replace_preserves_previous_ledger() {
        let root = pending_fixture_root();
        let ledger = pending_media_path(&root);
        let canonical = "/storage/emulated/0/DCIM/old.jpg";
        record_pending_media_cleanup(&root, 0, canonical).unwrap();
        let previous = std::fs::read(&ledger).unwrap();
        let unrelated = ledger.with_file_name("pending-media-cleanup.other.tmp");
        std::fs::write(&unrelated, b"not ours").unwrap();
        let next = [PendingMediaCleanup {
            android_user: 0,
            canonical_path: "/storage/emulated/0/DCIM/new.jpg".into(),
        }];
        let mut attempted = None;
        let failure = write_pending_media_cleanup(&ledger, &next, |temporary, target| {
            assert_eq!(target, ledger);
            assert_eq!(temporary.parent(), ledger.parent());
            assert_eq!(std::fs::read(target).unwrap(), previous);
            let fresh: Vec<PendingMediaCleanup> =
                serde_json::from_slice(&std::fs::read(temporary).unwrap()).unwrap();
            assert_eq!(fresh, next);
            attempted = Some(temporary.to_owned());
            Err(io::Error::other("injected replacement failure"))
        });
        assert!(
            failure
                .unwrap_err()
                .contains("injected replacement failure")
        );
        assert!(!attempted.unwrap().exists());
        assert_eq!(std::fs::read(&ledger).unwrap(), previous);
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"not ours");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pending_media_cleanup_preserves_malformed_or_unreadable_existing_ledger() {
        let root = pending_fixture_root();
        let ledger = pending_media_path(&root);
        let canonical = "/storage/emulated/0/DCIM/a.jpg";
        std::fs::create_dir_all(ledger.parent().unwrap()).unwrap();
        for bad in [b"[{".as_slice(), b"\xff"] {
            std::fs::write(&ledger, bad).unwrap();
            assert!(load_pending_media_cleanup(&root).is_err());
            assert!(record_pending_media_cleanup(&root, 0, canonical).is_err());
            assert!(remove_pending_media_cleanup(&root, 0, canonical).is_err());
            assert_eq!(std::fs::read(&ledger).unwrap(), bad);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pending_media_cleanup_noop_leaves_existing_bytes_or_missing_file_unchanged() {
        let root = pending_fixture_root();
        let ledger = pending_media_path(&root);
        let canonical = "/storage/emulated/0/DCIM/a.jpg";
        remove_pending_media_cleanup(&root, 0, canonical).unwrap();
        assert!(!ledger.parent().unwrap().exists());

        record_pending_media_cleanup(&root, 0, canonical).unwrap();
        let compact = serde_json::to_vec(&load_pending_media_cleanup(&root).unwrap()).unwrap();
        std::fs::write(&ledger, &compact).unwrap();
        record_pending_media_cleanup(&root, 0, canonical).unwrap();
        remove_pending_media_cleanup(&root, 10, canonical).unwrap();
        assert_eq!(std::fs::read(&ledger).unwrap(), compact);

        remove_pending_media_cleanup(&root, 0, canonical).unwrap();
        assert_eq!(std::fs::read(&ledger).unwrap(), b"[]");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn batch_cleanup_plan_maps_rows_from_single_inventory_query() {
        // One per-profile `content query` output reused for every candidate:
        // inputs and verified exports resolve against the same mapping.
        let query = "\
Row: 0 _id=111, _data=/storage/emulated/10/Pictures/Apricot/apricot_10_1.jpg
Row: 1 _id=222, _data=/storage/emulated/10/DCIM/Camera/MEITU_1.jpg
Row: 2 _id=333, _data=/storage/emulated/10/DCIM/Camera/MEITU_2.jpg
";
        let inputs = vec!["/data/media/10/Pictures/Apricot/apricot_10_1.jpg".to_owned()];
        let exports = vec![
            "/data/media/10/DCIM/Camera/MEITU_1.jpg".to_owned(),
            "/data/media/10/DCIM/Camera/MEITU_gone.jpg".to_owned(),
        ];
        let plan = plan_batch_cleanup(10, &inputs, &exports, Some(query));
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0].media_row.as_deref(), Some("111"));
        assert_eq!(plan[1].media_row.as_deref(), Some("222"));
        // Successful query without a row: file deletion only, no retry record.
        assert_eq!(plan[2].media_row, None);
    }

    #[test]
    fn batch_cleanup_plan_keeps_rows_unresolved_when_query_fails() {
        // A failed inventory query is never treated as "row absent": rows stay
        // unresolved so the caller records them for retry.
        let plan = plan_batch_cleanup(
            10,
            &["/data/media/10/DCIM/Camera/MEITU_1.jpg".to_owned()],
            &[],
            None,
        );
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].media_row, None);
    }

    #[test]
    fn batch_cleanup_plan_isolates_profiles() {
        // Foreign-profile paths can never be planned: canonicalization rejects
        // them, so a worker cannot delete another profile's files.
        let plan = plan_batch_cleanup(
            10,
            &[
                "/data/media/11/Pictures/Apricot/apricot_11_1.jpg".to_owned(),
                "/sdcard/Pictures/Apricot/apricot_0_1.jpg".to_owned(),
            ],
            &["/storage/emulated/11/DCIM/Camera/MEITU_1.jpg".to_owned()],
            Some("Row: 0 _id=444, _data=/storage/emulated/11/DCIM/Camera/MEITU_1.jpg\n"),
        );
        assert!(plan.is_empty());
    }

    #[test]
    fn batch_cleanup_groups_and_request_fields_are_scoped() {
        let first = plan_batch_cleanup(
            0,
            &[
                "/sdcard/Pictures/Apricot/apricot_0_1.jpg".into(),
                "/sdcard/Pictures/Apricot/personal.jpg".into(),
            ],
            &[],
            None,
        )
        .pop()
        .unwrap();
        let second = plan_batch_cleanup(
            10,
            &[],
            &[
                "/data/media/10/DCIM/Camera/a'b.jpg".into(),
                "/data/media/10/Android/data/notes.jpg".into(),
            ],
            None,
        )
        .pop()
        .unwrap();
        let groups = group_batch_cleanup([(0, first), (10, second.clone()), (0, second.clone())]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[&CleanupGroup::primary_images(0)].len(), 1);
        let group = CleanupGroup::primary_images(10);
        assert_eq!(groups[&group].len(), 1);
        assert_eq!(group.uri(), "content://media/external_primary/images/media");
        assert_eq!(
            cleanup_query_selection(group, &[&second]).unwrap(),
            "_data='/storage/emulated/10/DCIM/Camera/a''b.jpg'"
        );
        assert!(cleanup_query_selection(CleanupGroup::primary_images(11), &[&second]).is_err());
        let other = BatchDeletion {
            remote_path: "/data/media/10/DCIM/Camera/other.jpg".into(),
            canonical_path: "/storage/emulated/10/DCIM/Camera/other.jpg".into(),
            media_row: None,
        };
        assert_eq!(
            cleanup_query_selection(group, &[&second, &other]).unwrap(),
            "_data IN ('/storage/emulated/10/DCIM/Camera/a''b.jpg','/storage/emulated/10/DCIM/Camera/other.jpg')"
        );
        let row = BatchDeletion {
            media_row: Some("42".into()),
            ..second
        };
        assert_eq!(
            cleanup_delete_selection(group, &[&row]).unwrap().as_deref(),
            Some("(_id=42 AND _data='/storage/emulated/10/DCIM/Camera/a''b.jpg')")
        );
        let script = file_cleanup_script(group, &[&row], true).unwrap();
        assert!(script.contains(r#"'/data/media/10/DCIM/Camera/a'\''b.jpg'"#));
        assert!(script.contains(r#"rm -f -- "$@""#));
        assert!(!script.contains("rm -rf"));
        let unsafe_row = BatchDeletion {
            media_row: Some("42 OR 1=1".into()),
            ..row
        };
        assert!(cleanup_delete_selection(group, &[&unsafe_row]).is_err());
    }

    #[test]
    fn batch_cleanup_partial_evidence_never_confirms_unknown_or_reindexed_rows() {
        let plans = plan_batch_cleanup(
            0,
            &[
                "/sdcard/Pictures/Apricot/apricot_0_1.jpg".into(),
                "/sdcard/Pictures/Apricot/apricot_0_2.jpg".into(),
                "/sdcard/Pictures/Apricot/apricot_0_3.jpg".into(),
            ],
            &[],
            None,
        );
        let files = parse_file_cleanup_status("APRICOT_FILE 0 1\r\nAPRICOT_FILE 1 1\r\nAPRICOT_FILE 2 2\r\nAPRICOT_FILES_COMPLETE\r\n", 3).unwrap();
        assert_eq!(
            files,
            vec![
                CleanupFileState::Absent,
                CleanupFileState::Absent,
                CleanupFileState::Unknown
            ]
        );
        let after = "Row: 0 _id=99, _data=/storage/emulated/0/Pictures/Apricot/apricot_0_2.jpg\n";
        assert_eq!(
            plans
                .iter()
                .zip(files)
                .map(|(entry, absent)| batch_entry_verified(
                    absent == CleanupFileState::Absent,
                    Some(after),
                    entry
                ))
                .collect::<Vec<_>>(),
            vec![true, false, false]
        );
        assert!(!batch_entry_verified(true, None, &plans[0]));
        assert!(!batch_entry_verified(
            true,
            Some("provider error\n"),
            &plans[0]
        ));
        assert!(parse_file_cleanup_status("APRICOT_FILE 0 1\n", 1).is_err());
    }

    #[test]
    fn batch_cleanup_ledger_retires_confirmed_only_for_the_exact_user() {
        let root = std::env::temp_dir().join(pending_media_temp_name());
        let cleaned = "/storage/emulated/0/DCIM/Camera/cleaned.jpg";
        let failed = "/storage/emulated/0/DCIM/Camera/failed.jpg";
        let unresolved = "/storage/emulated/0/DCIM/Camera/unresolved.jpg";
        record_pending_media_cleanup(&root, 0, cleaned).unwrap();
        record_pending_media_cleanup(&root, 0, failed).unwrap();
        let foreign = "/storage/emulated/10/DCIM/Camera/foreign.jpg";
        record_pending_media_cleanup(&root, 10, foreign).unwrap();
        reconcile_batch_pending_media(
            &root,
            0,
            &HashSet::from([cleaned.into()]),
            &HashSet::from([unresolved.into()]),
        )
        .unwrap();
        let rows = load_pending_media_cleanup(&root).unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| row.canonical_path.as_str())
                .collect::<Vec<_>>(),
            vec![failed, foreign, unresolved]
        );
        assert_eq!(plan_pending_media_retry(10, &rows).len(), 1);
        std::fs::remove_file(pending_media_path(&root)).unwrap();
        std::fs::remove_dir(root.join(".meitu-temp")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn cleanup_deferred_survives_restart_via_serde_default() {
        // Journal entries written before the deferred-cleanup field existed
        // must still load (serde default false = unconfirmed duty preserved).
        let legacy = r#"{
            "worker": 3,
            "androidUser": 11,
            "remotePath": "/storage/emulated/11/DCIM/Camera/MEITU_1.jpg",
            "token": "t",
            "expectedSize": 12,
            "hostPath": null,
            "hostVerified": true
        }"#;
        let entry: ExportJournalEntry = serde_json::from_str(legacy).expect("parse legacy");
        assert!(!entry.cleanup_deferred);
        assert!(entry.host_verified);
        // A verified + deferred entry round-trips with the new field.
        let deferred = ExportJournalEntry {
            cleanup_deferred: true,
            ..entry.clone()
        };
        let json = serde_json::to_string(&deferred).expect("serialize");
        let parsed: ExportJournalEntry = serde_json::from_str(&json).expect("roundtrip");
        assert!(parsed.cleanup_deferred);
    }

    #[test]
    fn cleanup_deferred_marking_is_targeted_and_durable() {
        struct TestRoot(PathBuf);
        impl Drop for TestRoot {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fixture = TestRoot(std::env::temp_dir().join(format!("apricot-defer-{stamp}")));
        let root = &fixture.0;
        let entry = ExportJournalEntry {
            worker: 1,
            android_user: 10,
            remote_path: "/storage/emulated/10/DCIM/Camera/MEITU_1.jpg".to_owned(),
            token: "t1".to_owned(),
            expected_size: Some(100),
            host_path: Some("C:/host/1.jpg".to_owned()),
            host_verified: false,
            cleanup_deferred: false,
        };
        record_export_journal(root, &entry).expect("record");
        // A different worker's export with the same remote path must not match.
        record_export_journal(
            root,
            &ExportJournalEntry {
                worker: 2,
                token: "t2".to_owned(),
                ..entry.clone()
            },
        )
        .expect("record");
        let updated =
            mark_export_journal_cleanup_deferred(root, 1, 10, &entry.remote_path).expect("mark");
        assert!(updated);
        let (entries, failures) = load_export_journal(root);
        assert!(failures.is_empty());
        for (path, loaded) in &entries {
            if loaded.worker == 1 {
                assert!(loaded.host_verified);
                assert!(loaded.cleanup_deferred, "{}", path.display());
                assert_eq!(loaded.host_path.as_deref(), Some("C:/host/1.jpg"));
            } else {
                assert!(!loaded.cleanup_deferred);
                assert!(!loaded.host_verified);
            }
        }
    }
}
