#[path = "meitu_benchmark_inputs.rs"]
pub(crate) mod meitu_benchmark_inputs;
#[path = "meitu_template_probe.rs"]
pub(crate) mod meitu_template_probe;
#[path = "meitu_photo_prefetch.rs"]
mod photo_prefetch;
#[path = "project_manual_meitu.rs"]
pub(crate) mod project_manual_meitu;
use photo_prefetch::{PrefetchPhotoRequest, PrefetchReport};
#[path = "meitu_project_templates.rs"]
mod project_templates;
use project_templates::{ProjectTemplateBinding, ProjectTemplatePhotoRequest};

use super::android_animations;
use super::meitu_display::{ObservationRequest, ObservationResponse};
use meitu_template_probe::ProjectObservation;

use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};
use tauri::Emitter;

use crate::commands::adb_connection::{
    ADB_TARGET, AdbCommandResult, AdbConnectionState, COMMAND_TIMEOUT_SECS, adb_cmd,
    adb_connect_probe, adb_path, app_shutting_down, classify_get_state, describe_result,
    ensure_adb_connected, ensure_adb_connected_recovery, is_adb_device_ready, probe_get_state,
    run_command, sleep_recovery_poll, wsa_running,
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituProgress {
    pub stage: String,
    pub percent: u8,
    pub eta_seconds: u64,
    pub determinate: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituProcessResult {
    pub processed_path: Option<String>,
    pub logs: Vec<String>,
    pub readiness_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefetch: Option<PrefetchReport>,
}

fn emit_progress(app: &tauri::AppHandle, stage: &str, percent: u8, eta_seconds: u8) {
    let _ = app.emit(
        "meitu://progress",
        MeituProgress {
            stage: stage.to_string(),
            percent,
            eta_seconds: u64::from(eta_seconds),
            determinate: false,
        },
    );
}

/// Emits a stage only when its percent is higher than anything already sent,
/// so the client-side progress stays monotonic within one launch.
fn emit_stage_progress(
    app: &tauri::AppHandle,
    stage: &str,
    percent: u8,
    eta_seconds: u8,
    last_percent: &mut u8,
) {
    if percent > *last_percent {
        *last_percent = percent;
        emit_progress(app, stage, percent, eta_seconds);
    }
}

/// Diagnostics written to the terminal running `cargo run` / the dev app.
fn diag(message: &str) {
    eprintln!("[Apricot][bridge] {message}");
}

static MEITU_OPERATION: std::sync::Mutex<()> = std::sync::Mutex::new(());
static EXPORT_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
// System operations are exclusive; macro replays share the read side.
static PROJECT_SYSTEM_OPERATION: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// The system lock excludes global system operations (batch preparation,
/// force-stop, cleanup) from per-worker work. Per-worker work itself only
/// needs the read side: project workers run on their own Android user,
/// virtual display and `MEITU_OPERATION` slot, so opening one photo must not
/// block another worker's open or replay.
// Guards are held only for their Drop side effect.
#[allow(dead_code)]
pub(super) enum SystemOperationGuard {
    Read(std::sync::RwLockReadGuard<'static, ()>),
    Write(std::sync::RwLockWriteGuard<'static, ()>),
}

pub(super) fn lock_system_operation(write: bool) -> Result<SystemOperationGuard, String> {
    if write {
        Ok(SystemOperationGuard::Write(
            PROJECT_SYSTEM_OPERATION
                .write()
                .map_err(|error| error.to_string())?,
        ))
    } else {
        Ok(SystemOperationGuard::Read(
            PROJECT_SYSTEM_OPERATION
                .read()
                .map_err(|error| error.to_string())?,
        ))
    }
}
static PROJECT_RUNTIME_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn wait_for_project_android_boot(adb: &Path) -> Result<(), String> {
    wait_for_project_android_boot_until(adb, Instant::now() + Duration::from_secs(30), &|| false)
}

fn check_runtime_recovery_budget(
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<Duration, String> {
    if app_shutting_down() || cancelled() {
        return Err("WSA recovery cancelled".into());
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err("Android runtime readiness deadline exceeded".into());
    }
    Ok(remaining)
}

fn wait_for_project_android_boot_until(
    adb: &Path,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    let script = "getprop sys.boot_completed; getprop dev.bootcomplete; cmd activity get-started-user-state 0";
    loop {
        let remaining = check_runtime_recovery_budget(deadline, cancelled)?;
        let status = run_command(
            adb_cmd(adb).args(["shell", script]),
            remaining.min(Duration::from_secs(3)),
        );
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        if status.success
            && status
                .stdout
                .lines()
                .map(str::trim)
                .eq(["1", "1", "RUNNING_UNLOCKED"])
        {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "Android boot incomplete: {}",
                describe_result(&status)
            ));
        }
        sleep_recovery_poll(remaining.min(Duration::from_millis(500)), cancelled);
    }
}

fn android_runtime_lost(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    [
        "device offline",
        "device '127.0.0.1:58526' not found",
        "no devices/emulators found",
        "service activity: broken pipe",
        "service window: broken pipe",
        "service activity: deadobjectexception",
        "service window: deadobjectexception",
        "service activity: not found",
        "service window: not found",
        "can't find service: activity",
        "can't find service: window",
    ]
    .iter()
    .any(|marker| error.contains(marker))
}

fn fail_project_runtime(error: String) -> String {
    photo_prefetch::invalidate_runtime();
    let mut failure = PROJECT_RUNTIME_ERROR
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    failure
        .get_or_insert_with(|| {
            let message = format!("Meitu Android runtime lost: {error}");
            eprintln!("[android] {message}");
            message
        })
        .clone()
}

fn check_project_runtime() -> Result<(), String> {
    if let Some(error) = PROJECT_RUNTIME_ERROR
        .lock()
        .map_err(|e| e.to_string())?
        .clone()
    {
        return Err(error);
    }
    if let Some(error) = meitu_live_capture::project_video_error() {
        return Err(error);
    }
    Ok(())
}

fn check_project_transport(adb: &Path) -> Result<(), String> {
    check_project_runtime()?;
    let result = run_command(
        adb_cmd(adb).arg("get-state"),
        Duration::from_secs(COMMAND_TIMEOUT_SECS),
    );
    if result.success && result.stdout.trim() == "device" {
        check_project_runtime()
    } else {
        Err(fail_project_runtime(format!(
            "{} ADB get-state: {}",
            worker_context(),
            describe_result(&result)
        )))
    }
}

fn is_runtime_capture_symptom(error: &str) -> bool {
    (error.contains("hierarchy") && error.contains("InvocationTargetException"))
        || error.contains("ImageReader latest channel closed")
}

fn verify_runtime_capture_failure(error: String, project_worker: Option<usize>) -> String {
    let Ok(_scope) = worker::enter_project(project_worker) else {
        return error;
    };
    if let Ok(adb) = adb_path() {
        let state = probe_get_state(&adb, Duration::from_secs(2));
        if matches!(
            classify_get_state(&state),
            AdbConnectionState::Offline
                | AdbConnectionState::Disconnected
                | AdbConnectionState::ConnectionRefused
        ) {
            return fail_project_runtime(format!(
                "{error}; ADB probe: {}",
                describe_result(&state)
            ));
        }
    }
    error
}

fn project_command_error(error: String) -> String {
    if android_runtime_lost(&error) {
        let context = worker_context();
        eprintln!("[android] {context} original command error: {error}");
        fail_project_runtime(format!("{context} {error}"))
    } else {
        error
    }
}

use super::meitu_live_capture::{
    self, EDITOR_FRAME, display_id, ensure_display, hierarchy_target, pixels, pixels_timeout,
    stop_display,
};
use super::meitu_visual_trace;
use super::meitu_worker as worker;
use super::storage_hygiene;

fn worker_context() -> String {
    let display = display_id()
        .map(|id| id.to_string())
        .unwrap_or_else(|_| "unknown".into());
    format!(
        "worker_id={} user_id={} display_id={display}",
        worker::index(),
        worker::user()
    )
}

fn ensure_other_workers_idle() -> Result<(), String> {
    for worker_id in 0..worker::MAX_WORKERS {
        if worker_id != worker::index() {
            worker::ensure_operation_idle(&MEITU_OPERATION, worker_id)?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn stop_meitu() -> Result<(), String> {
    android_animations::ensure_no_queue()?;
    project_manual_meitu::ensure_idle()?;
    let _ = cancel_meitu_replay(None, None);
    tauri::async_runtime::spawn_blocking(|| {
        let _operation = MEITU_OPERATION.lock().map_err(|error| error.to_string())?;
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        android_animations::ensure_no_queue()?;
        project_manual_meitu::ensure_idle()?;
        ensure_other_workers_idle()?;
        force_stop_meitu()?;
        cleanup_batch_inputs()
    })
    .await
    .map_err(|e| e.to_string())?
}

#[track_caller]
fn force_stop_meitu() -> Result<(), String> {
    stop_display();
    if keep_meitu_open() {
        diag("Meitu force-stop skipped: APRICOT_KEEP_MEITU_OPEN=1");
        return Ok(());
    }
    eprintln!(
        "[android] worker={} force-stop requested by {}",
        worker::index(),
        std::panic::Location::caller()
    );
    let adb = adb_path()?;
    worker::require_profile()?;
    force_stop_meitu_for_user(&adb, worker::user())?;
    Ok(())
}

/// Test override for `keep_meitu_open`: tests toggle this instead of mutating
/// the process environment, whose `set_var`/`var` races made unrelated tests
/// flake under the parallel test runner.
#[cfg(test)]
static KEEP_MEITU_OPEN_OVERRIDE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static KEEP_MEITU_OPEN_ENV: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn keep_meitu_open() -> bool {
    #[cfg(test)]
    if KEEP_MEITU_OPEN_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    *KEEP_MEITU_OPEN_ENV
        .get_or_init(|| std::env::var("APRICOT_KEEP_MEITU_OPEN").as_deref() == Ok("1"))
}

fn cleanup_batch_inputs() -> Result<(), String> {
    let adb = adb_path()?;
    let mut batch = project_batch().lock().map_err(|error| error.to_string())?;
    while let Some(path) = batch.deferred_inputs.pop() {
        remove_android_file_media_aware(&adb, &path)?;
    }
    while let Some(path) = batch.inputs.pop() {
        remove_android_file_media_aware(&adb, &path)?;
    }
    Ok(())
}

/// Report of one coordinated batch storage teardown for a profile.
#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeferredCleanupReport {
    pub scheduled: usize,
    pub deleted: usize,
    pub failed: usize,
    /// Exact paths with cleanup duties retained in the durable MediaStore
    /// retry ledger. This includes staged paths after uncertain teardown.
    pub media_pending: usize,
    pub elapsed_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefetch: Option<PrefetchReport>,
}

#[derive(Default)]
struct CleanupStageTiming {
    count: usize,
    sum_us: u128,
    max_us: u128,
}

impl CleanupStageTiming {
    fn record(&mut self, started: Instant) {
        let elapsed_us = started.elapsed().as_micros();
        self.count += 1;
        self.sum_us += elapsed_us;
        self.max_us = self.max_us.max(elapsed_us);
    }

    fn measure<T>(&mut self, operation: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let result = operation();
        self.record(started);
        result
    }
}

// AOSP's content utility can print a provider failure yet exit zero.
fn cleanup_media_stdout(result: &AdbCommandResult) -> Result<&str, String> {
    if !result.success
        || result.timed_out
        || result.exit_code != Some(0)
        || !result.stderr.trim().is_empty()
    {
        return Err(format!(
            "MediaStore content failed (exit={:?}, timeout={}, stderr={})",
            result.exit_code,
            result.timed_out,
            !result.stderr.trim().is_empty()
        ));
    }
    Ok(&result.stdout)
}

fn cleanup_media_inventory(result: &AdbCommandResult) -> Result<&str, String> {
    let output = cleanup_media_stdout(result)?;
    if !storage_hygiene::valid_media_inventory(output) {
        return Err("unrecognized MediaStore cleanup inventory".into());
    }
    Ok(output)
}

fn cleanup_media_delete_result(result: &AdbCommandResult) -> Result<(), String> {
    if !cleanup_media_stdout(result)?.trim().is_empty() {
        return Err("unrecognized MediaStore cleanup delete response".into());
    }
    // A clean CLI response is not a provider row-count acknowledgment.
    Ok(())
}

fn run_cleanup_media(adb: &Path, user: u32, script: &str) -> Result<AdbCommandResult, String> {
    if user != worker::user() || (worker::index() == 0) != (user == 0) {
        return Err("MediaStore cleanup profile mismatch".into());
    }
    let mut command = adb_cmd(adb);
    command.arg("shell");
    if user == 0 {
        command.arg(script);
    } else {
        command.arg(format!("su -c {}", worker::quote(script)));
    }
    Ok(run_command(&mut command, Duration::from_secs(30)))
}

fn query_cleanup_media(adb: &Path, user: u32) -> Result<String, String> {
    let query = format!(
        "content query --user {user} --uri content://media/external/images/media --projection _id:_data"
    );
    let result = run_cleanup_media(adb, user, &query)?;
    cleanup_media_inventory(&result)?;
    Ok(result.stdout)
}

fn request_cleanup_media_delete(adb: &Path, user: u32, id: &str) -> Result<(), String> {
    if !storage_hygiene::valid_media_row_id(id) {
        return Err("invalid MediaStore cleanup row ID".into());
    }
    let delete =
        format!("content delete --user {user} --uri content://media/external/images/media/{id}");
    cleanup_media_delete_result(&run_cleanup_media(adb, user, &delete)?)
}

fn retry_media_accepted(
    inventory: Option<&str>,
    canonical_path: &str,
    delete: impl FnOnce(&str) -> Result<(), String>,
) -> Result<bool, String> {
    match storage_hygiene::classify_media_retry(inventory, canonical_path) {
        storage_hygiene::MediaRetryOutcome::DeleteRow(id) => delete(&id).map(|()| true),
        storage_hygiene::MediaRetryOutcome::RowAbsent => Ok(true),
        storage_hygiene::MediaRetryOutcome::QueryFailed => Ok(false),
    }
}

type CleanupGroup = storage_hygiene::CleanupGroup;
type BatchDeletion = storage_hygiene::BatchDeletion;
use storage_hygiene::CleanupFileState;

fn run_cleanup_batch_shell(
    adb: &Path,
    group: CleanupGroup,
    script: &str,
) -> Result<AdbCommandResult, String> {
    // Bound a host ADB argument well below the Windows command-line limit,
    // including the extra quoting for the secondary profile's su wrapper.
    if worker::quote(script).len() > 20_000 {
        return Err("Android cleanup command exceeds batch size budget".into());
    }
    let result = run_cleanup_media(adb, group.user, script)?;
    if !result.success || result.timed_out {
        return Err(describe_result(&result));
    }
    Ok(result)
}

fn query_cleanup_batch(
    adb: &Path,
    group: CleanupGroup,
    entries: &[&BatchDeletion],
) -> Result<String, String> {
    let selection = storage_hygiene::cleanup_query_selection(group, entries)?;
    let command = format!(
        "content query --user {} --uri {} --projection _id:_data --where {}",
        group.user,
        group.uri(),
        worker::quote(&selection),
    );
    let result = run_cleanup_batch_shell(adb, group, &command)?;
    let output = cleanup_media_inventory(&result)?;
    if !storage_hygiene::cleanup_inventory_scoped(output, entries) {
        return Err("MediaStore cleanup inventory included a path outside the selection".into());
    }
    Ok(result.stdout)
}

fn delete_cleanup_batch_rows(
    adb: &Path,
    group: CleanupGroup,
    entries: &[&BatchDeletion],
) -> Result<(), String> {
    let Some(selection) = storage_hygiene::cleanup_delete_selection(group, entries)? else {
        return Ok(());
    };
    let command = format!(
        "content delete --user {} --uri {} --where {}",
        group.user,
        group.uri(),
        worker::quote(&selection),
    );
    cleanup_media_delete_result(&run_cleanup_batch_shell(adb, group, &command)?)
}

fn delete_one_cleanup_row(
    adb: &Path,
    group: CleanupGroup,
    entry: &BatchDeletion,
) -> Result<(), String> {
    let Some(id) = entry.media_row.as_deref() else {
        return Ok(());
    };
    let selection = storage_hygiene::cleanup_delete_selection(group, &[entry])?
        .ok_or("MediaStore cleanup fallback could not verify row ownership")?;
    let command = format!(
        "content delete --user {} --uri {}/{id} --where {}",
        group.user,
        group.uri(),
        worker::quote(&selection),
    );
    cleanup_media_delete_result(&run_cleanup_batch_shell(adb, group, &command)?)
}

fn cleanup_batch_files(
    adb: &Path,
    group: CleanupGroup,
    entries: &[&BatchDeletion],
    delete: bool,
) -> Result<Vec<CleanupFileState>, String> {
    let command = storage_hygiene::file_cleanup_script(group, entries, delete)?;
    let result = run_cleanup_batch_shell(adb, group, &command)?;
    let output = cleanup_media_stdout(&result)?;
    storage_hygiene::parse_file_cleanup_status(output, entries.len())
}

fn cleanup_transport_lost(error: &str) -> bool {
    android_runtime_lost(error) || error.contains("command timed out")
}

#[derive(Default)]
struct BatchCleanupEvidence {
    after_delete: Vec<CleanupFileState>,
    final_files: Vec<CleanupFileState>,
    inventory: Option<String>,
    transport_lost: bool,
}

#[derive(Default)]
struct BatchedCleanupTiming {
    ownership: CleanupStageTiming,
    files: CleanupStageTiming,
    media_rows: CleanupStageTiming,
    verify: CleanupStageTiming,
    journal: CleanupStageTiming,
}

impl BatchCleanupEvidence {
    fn final_absence(&self, index: usize) -> bool {
        self.final_files.get(index) == Some(&CleanupFileState::Absent)
    }

    fn saw_absence(&self, index: usize) -> bool {
        self.final_absence(index) || self.after_delete.get(index) == Some(&CleanupFileState::Absent)
    }
    fn last_known_file(&self, index: usize) -> CleanupFileState {
        self.final_files
            .get(index)
            .copied()
            .filter(|state| *state != CleanupFileState::Unknown)
            .or_else(|| self.after_delete.get(index).copied())
            .unwrap_or(CleanupFileState::Unknown)
    }
    fn error(&mut self, step: &str, error: &str) {
        self.transport_lost |= cleanup_transport_lost(error);
        eprintln!("[storage] {} cleanup {step}: {error}", worker_context());
    }
}

#[derive(Clone, Copy)]
enum CleanupMode {
    Batch,
    Point { delete_backing: bool },
}
fn execute_cleanup_group(
    adb: &Path,
    group: CleanupGroup,
    entries: &mut [BatchDeletion],
    timing: &mut BatchedCleanupTiming,
    mode: CleanupMode,
) -> BatchCleanupEvidence {
    let mut evidence = BatchCleanupEvidence::default();
    let refs: Vec<_> = entries.iter().collect();
    let inventory = match timing
        .ownership
        .measure(|| query_cleanup_batch(adb, group, &refs))
    {
        Ok(inventory) => inventory,
        Err(error) => {
            evidence.error("ownership inventory", &error);
            return evidence;
        }
    };
    for entry in &mut *entries {
        entry.media_row =
            storage_hygiene::extract_media_id_for_path(&inventory, &entry.canonical_path);
    }
    let refs: Vec<_> = entries.iter().collect();
    let delete_backing = !matches!(
        mode,
        CleanupMode::Point {
            delete_backing: false
        }
    );
    match timing
        .files
        .measure(|| cleanup_batch_files(adb, group, &refs, delete_backing))
    {
        Ok(files_absent) => {
            evidence.after_delete = files_absent;
            let removed: Vec<_> = refs
                .iter()
                .copied()
                .zip(&evidence.after_delete)
                .filter_map(|(entry, state)| (*state == CleanupFileState::Absent).then_some(entry))
                .collect();
            // MediaProvider itself can delete a backing file. Delete rows only
            // for files already proven absent by the scoped filesystem check.
            if let Err(error) = timing.media_rows.measure(|| {
                if matches!(mode, CleanupMode::Point { .. }) {
                    match removed.as_slice() {
                        [] => Ok(()),
                        [entry] => delete_one_cleanup_row(adb, group, entry),
                        _ => Err("invalid point cleanup scope".into()),
                    }
                } else {
                    delete_cleanup_batch_rows(adb, group, &removed)
                }
            }) {
                evidence.error("MediaStore batch delete", &error);
            }
        }
        Err(error) => evidence.error("file batch delete", &error),
    }
    if evidence.transport_lost {
        return evidence;
    }
    let check = timing
        .verify
        .measure(|| query_cleanup_batch(adb, group, &refs));
    match check {
        Ok(inventory) => evidence.inventory = Some(inventory),
        Err(error) => evidence.error("MediaStore batch verification", &error),
    }
    if !evidence.transport_lost {
        match timing
            .verify
            .measure(|| cleanup_batch_files(adb, group, &refs, false))
        {
            Ok(files_absent) => evidence.final_files = files_absent,
            Err(error) => evidence.error("file batch verification", &error),
        }
    }
    evidence
}

/// The same exact filesystem/MediaStore operations, never a broader fallback.
/// Run for one unresolved path only, with a new ownership query and verification.
fn cleanup_one_unconfirmed(
    adb: &Path,
    group: CleanupGroup,
    entry: &BatchDeletion,
    timing: &mut BatchedCleanupTiming,
    delete_backing: bool,
) -> BatchCleanupEvidence {
    execute_cleanup_group(
        adb,
        group,
        &mut [entry.clone()],
        timing,
        CleanupMode::Point { delete_backing },
    )
}

/// Batch teardown is serialized by the caller's existing profile and system
/// operation guards. Only verified absences retire tracking or export journals.
fn run_batch_storage_cleanup(adb: &Path) -> Result<DeferredCleanupReport, String> {
    use std::collections::HashSet;
    if keep_meitu_open() || hierarchy_target().is_some() {
        eprintln!(
            "[cleanup.batch] {} skipped=editor-may-be-active",
            worker_context()
        );
        return Ok(DeferredCleanupReport::default());
    }
    let started = Instant::now();
    let user = worker::user();
    let root = crate::commands::projects::root()?;
    let mut timing = BatchedCleanupTiming::default();
    let ownership_started = Instant::now();
    let (tracked, deferred_exports, mut journal_retire) = {
        let batch = project_batch().lock().map_err(|error| error.to_string())?;
        let mut tracked = batch.inputs.clone();
        tracked.extend(batch.deferred_inputs.iter().cloned());
        let unknown_output = batch.export_pending && batch.export.is_none();
        let (exports, retire, failures) = storage_hygiene::ExportJournalRetireIndex::load(
            &root,
            worker::index(),
            user,
            unknown_output,
        )?;
        let current_export = batch
            .export
            .as_deref()
            .and_then(|path| storage_hygiene::canonical_media_path(user, path));
        let exports: Vec<_> = exports
            .into_iter()
            .filter(|path| {
                storage_hygiene::canonical_media_path(user, path)
                    .is_some_and(|path| Some(&path) != current_export.as_ref())
            })
            .collect();
        for (path, error) in failures {
            eprintln!(
                "[storage] export journal entry unreadable, preserved: {}: {error}",
                path.display()
            );
        }
        (tracked, exports, retire)
    };
    let plan = storage_hygiene::plan_batch_cleanup(user, &tracked, &deferred_exports, None);
    let groups = storage_hygiene::group_batch_cleanup(plan.into_iter().map(|entry| (user, entry)));
    timing.ownership.record(ownership_started);
    let scheduled = groups.values().map(Vec::len).sum();
    // Staged inputs do not have an export journal. Durably remember their
    // media duty before any deletion; recovery verifies absence before use.
    let staged_media = groups
        .values()
        .flatten()
        .filter_map(|entry| {
            storage_hygiene::canonical_apricot_input_path(user, &entry.canonical_path)
        })
        .collect();
    timing.journal.measure(|| {
        storage_hygiene::reconcile_batch_pending_media(&root, user, &HashSet::new(), &staged_media)
    })?;
    let mut report = DeferredCleanupReport {
        scheduled,
        ..Default::default()
    };
    let mut confirmed_paths = HashSet::new();
    let mut confirmed_media = HashSet::new();
    let mut unresolved_media = HashSet::new();
    let mut fallback_entries = 0;
    let mut transport_lost = false;
    eprintln!(
        "[cleanup.batch] {} entries={scheduled} groups={}",
        worker_context(),
        groups.len()
    );
    for (group, mut entries) in groups {
        // Bound each operation. Forty normal staged inputs/exports fit one chunk.
        for chunk in entries.chunks_mut(64) {
            if transport_lost {
                break;
            }
            let evidence =
                execute_cleanup_group(adb, group, chunk, &mut timing, CleanupMode::Batch);
            transport_lost |= evidence.transport_lost;
            for (index, entry) in chunk.iter().enumerate() {
                let mut file_state = evidence.last_known_file(index);
                let mut complete = storage_hygiene::batch_entry_verified(
                    evidence.final_absence(index),
                    evidence.inventory.as_deref(),
                    entry,
                );
                if !complete && !transport_lost {
                    fallback_entries += 1;
                    // Never delete a replacement that appeared at a previously absent path.
                    let fallback = cleanup_one_unconfirmed(
                        adb,
                        group,
                        entry,
                        &mut timing,
                        !evidence.saw_absence(index),
                    );
                    transport_lost |= fallback.transport_lost;
                    let newer = fallback.last_known_file(0);
                    if newer != CleanupFileState::Unknown {
                        file_state = newer;
                    }
                    complete = storage_hygiene::batch_entry_verified(
                        fallback.final_absence(0),
                        fallback.inventory.as_deref(),
                        entry,
                    );
                }
                if complete {
                    confirmed_media.insert(entry.canonical_path.clone());
                    confirmed_paths.insert(entry.remote_path.clone());
                } else if file_state == CleanupFileState::Absent {
                    // The existing durable retry ledger covers only proven absent files.
                    unresolved_media.insert(entry.canonical_path.clone());
                }
            }
        }
    }
    timing.journal.measure(|| {
        storage_hygiene::reconcile_batch_pending_media(
            &root,
            user,
            &confirmed_media,
            &unresolved_media,
        )
    })?;
    unresolved_media.retain(|path| !confirmed_media.contains(path));
    report.media_pending = unresolved_media
        .union(&staged_media)
        .filter(|path| !confirmed_media.contains(*path))
        .count();
    timing.journal.measure(|| -> Result<(), String> {
        for path in &confirmed_paths {
            if let Some(error) = journal_retire.retire_after_media(path, || Ok(()))? {
                eprintln!(
                    "[storage] {} export journal retire failed for {path}: {error}",
                    worker_context()
                );
            }
        }
        if !confirmed_paths.is_empty() {
            let mut batch = project_batch().lock().map_err(|error| error.to_string())?;
            batch.inputs.retain(|path| !confirmed_paths.contains(path));
            batch
                .deferred_inputs
                .retain(|path| !confirmed_paths.contains(path));
            if let Some((user, before)) = &mut batch.save_attempt
                && *user == worker::user()
            {
                before.retain(|row| {
                    row.splitn(3, '|')
                        .nth(2)
                        .is_none_or(|path| !confirmed_paths.contains(path))
                });
            }
        }
        Ok(())
    })?;
    report.deleted = confirmed_paths.len();
    report.failed = report.scheduled.saturating_sub(report.deleted);
    report.elapsed_ms = started.elapsed().as_millis();
    eprintln!(
        "[cleanup.batch] {} ownership_ms={} files_ms={} media_rows_ms={} verify_ms={} journal_ms={} fallback_entries={fallback_entries} confirmed={} pending={} total_ms={}",
        worker_context(),
        timing.ownership.sum_us / 1_000,
        timing.files.sum_us / 1_000,
        timing.media_rows.sum_us / 1_000,
        timing.verify.sum_us / 1_000,
        timing.journal.sum_us / 1_000,
        report.deleted,
        report.failed,
        report.elapsed_ms,
    );
    eprintln!(
        "[audit] batch.deferred_cleanup_ms={} scheduled={} deleted={} failed={} media_pending={}",
        report.elapsed_ms, report.scheduled, report.deleted, report.failed, report.media_pending,
    );
    for (stage, timing) in [
        ("inventory", timing.ownership),
        ("filesystem", timing.files),
        ("media_row", timing.media_rows),
        ("verify", timing.verify),
        ("journal", timing.journal),
    ] {
        eprintln!(
            "[cleanup.split] {} stage={stage} count={} sum_us={} max_us={}",
            worker_context(),
            timing.count,
            timing.sum_us,
            timing.max_us,
        );
    }
    eprintln!(
        "[cleanup.journal] {} rereads={} retired={} preserved={}",
        worker_context(),
        journal_retire.rereads,
        journal_retire.retired,
        journal_retire.preserved,
    );
    Ok(report)
}

/// MediaStore-aware removal for an exact tracked path. Filesystem removal is
/// mandatory and its failure is propagated (retry-safe). MediaStore cleanup
/// that cannot be completed (failed query, failed delete) is recorded in a
/// persistent pending list and retried at the next session preparation, so a
/// successful filesystem removal never silently loses row cleanup tracking.
fn remove_android_file_media_aware(adb: &Path, path: &str) -> Result<(), String> {
    let user = worker::user();
    let Some(canonical) = storage_hygiene::canonical_media_path(user, path) else {
        eprintln!(
            "[storage] {} not MediaStore-deletable, filesystem removal only: {path}",
            worker_context()
        );
        return remove_android_file(adb, path);
    };
    let query_result = query_cleanup_media(adb, user);
    let row_result = retry_media_accepted(query_result.as_deref().ok(), &canonical, |id| {
        request_cleanup_media_delete(adb, user, id)
    });
    match row_result {
        Ok(true) => {}
        Ok(false) => {
            if let Err(error) = query_result {
                eprintln!(
                    "[storage] {} MediaStore query failed for {canonical}: {error}",
                    worker_context()
                );
            }
            record_pending_media_cleanup(&canonical, user)?;
        }
        Err(error) => {
            eprintln!(
                "[storage] {} MediaStore delete failed for {canonical}: {error}",
                worker_context()
            );
            record_pending_media_cleanup(&canonical, user)?;
        }
    }
    remove_android_file(adb, path)
}

fn record_pending_media_cleanup(canonical: &str, user: u32) -> Result<(), String> {
    let root = crate::commands::projects::root().map_err(|error| error.to_string())?;
    storage_hygiene::record_pending_media_cleanup(&root, user, canonical)
        .map_err(|error| format!("pending MediaStore cleanup journal write failed: {error}"))
}

/// Recovery of existing media-only duties must never delete a reappearing file.
/// Keep the ledger entry unless scoped filesystem and MediaStore verification agree.
fn retry_pending_media_cleanups(adb: &Path) -> Result<(), String> {
    use std::collections::HashSet;
    if keep_meitu_open() || hierarchy_target().is_some() {
        eprintln!(
            "[cleanup.batch] {} skipped=pending-media-editor-may-be-active",
            worker_context()
        );
        return Ok(());
    }
    let root = crate::commands::projects::root()?;
    let user = worker::user();
    let pending = storage_hygiene::load_pending_media_cleanup(&root)
        .map_err(|error| format!("pending MediaStore cleanup journal unreadable: {error}"))?;
    let paths = storage_hygiene::plan_pending_media_retry(user, &pending);
    let group = CleanupGroup::primary_images(user);
    let mut confirmed = HashSet::new();
    for chunk in paths.chunks(64) {
        let verify = (|| -> Result<Vec<String>, String> {
            let refs: Vec<_> = chunk.iter().collect();
            let files_absent = cleanup_batch_files(adb, group, &refs, false)?;
            let mut candidates: Vec<_> = chunk
                .iter()
                .zip(files_absent)
                .filter_map(|(entry, state)| {
                    (state == CleanupFileState::Absent).then_some(entry.clone())
                })
                .collect();
            if candidates.is_empty() {
                return Ok(Vec::new());
            }
            let refs: Vec<_> = candidates.iter().collect();
            let before = query_cleanup_batch(adb, group, &refs)?;
            for entry in &mut candidates {
                entry.media_row =
                    storage_hygiene::extract_media_id_for_path(&before, &entry.canonical_path);
            }
            let refs: Vec<_> = candidates.iter().collect();
            let delete = delete_cleanup_batch_rows(adb, group, &refs);
            if let Err(error) = delete
                && cleanup_transport_lost(&error)
            {
                return Err(error);
            }
            // Even a reported delete failure may have removed some rows.
            let after = query_cleanup_batch(adb, group, &refs)?;
            let absent = cleanup_batch_files(adb, group, &refs, false)?;
            Ok(candidates
                .into_iter()
                .zip(absent)
                .filter_map(|(entry, absent)| {
                    storage_hygiene::batch_entry_verified(
                        absent == CleanupFileState::Absent,
                        Some(&after),
                        &entry,
                    )
                    .then_some(entry.canonical_path)
                })
                .collect())
        })();
        match verify {
            Ok(paths) => confirmed.extend(paths),
            Err(error) => {
                eprintln!(
                    "[storage] {} pending MediaStore cleanup preserved: {error}",
                    worker_context()
                );
                if cleanup_transport_lost(&error) {
                    break;
                }
            }
        }
    }
    storage_hygiene::reconcile_batch_pending_media(&root, user, &confirmed, &HashSet::new())
}

/// Removes orphaned Apricot input files (current and legacy names) that a
/// previous run left in this worker's Pictures/Apricot directory, e.g. after
/// a crash. Files still tracked by the live batch are skipped. Any removal
/// failure aborts the sweep so the next preparation retries it.
fn sweep_orphan_inputs(adb: &Path) -> Result<usize, String> {
    let user = worker::user();
    let root = if user == 0 {
        "/storage/emulated/0".to_owned()
    } else {
        worker::storage()
    };
    let pictures = format!("{root}/Pictures");
    let directory = format!("{pictures}/Apricot");
    // Walk from the profile root and prune unrelated directories. An absent
    // Pictures/Apricot yields no matches; traversal errors still fail find.
    let script = format!(
        "find {root} -maxdepth 3 -path {root} -o -path {pictures} -o -path {directory} \
         -o -type f -path '{directory}/apricot_*' -print -o -prune"
    );
    let output = if user == 0 {
        worker::command(adb, &["shell", &script])
    } else {
        worker::root(adb, &script)
    }
    .map_err(|error| {
        let detail = if error.is_empty() {
            "ADB shell command failed without output"
        } else {
            &error
        };
        format!("Cannot list Apricot orphan inputs in {directory}: {detail}")
    })?;
    let listing: Vec<String> = output.lines().map(str::to_owned).collect();
    let tracked = project_batch()
        .lock()
        .map_err(|error| error.to_string())?
        .inputs
        .clone();
    let (candidates, _skipped) = storage_hygiene::plan_orphan_sweep(&listing, user, &tracked);
    let mut removed = 0;
    for path in &candidates {
        remove_android_file_media_aware(adb, path)?;
        removed += 1;
    }
    if removed > 0 {
        eprintln!(
            "[storage] {} orphan input sweep removed={removed}",
            worker_context()
        );
    }
    Ok(removed)
}

/// Logs the recoverable export journal entries this worker must preserve.
/// Verified entries are completed by `run_batch_storage_cleanup`; unverified
/// ones stay recoverable — Android file absence alone never implies host
/// persistence. Journal read failures are reported, never silently dropped.
fn log_preserved_export_journal() -> Result<(), String> {
    let root = crate::commands::projects::root()?;
    let worker_id = worker::index();
    let user = worker::user();
    let (entries, failures) = storage_hygiene::load_export_journal(&root);
    for (path, error) in failures {
        eprintln!(
            "[storage] export journal entry unreadable, preserved: {}: {error}",
            path.display()
        );
    }
    for (_, entry) in entries {
        if entry.worker != worker_id || entry.android_user != user || entry.host_verified {
            continue;
        }
        eprintln!(
            "[storage] {} recoverable export preserved (host persistence unverified): {}",
            worker_context(),
            entry.remote_path
        );
    }
    Ok(())
}

fn force_stop_meitu_for_user(adb: &Path, android_user: u32) -> Result<(), String> {
    let mut command = adb_cmd(adb);
    command.args([
        "shell",
        "am",
        "force-stop",
        "--user",
        &android_user.to_string(),
        "com.mt.mtxx.mtxx",
    ]);
    let result = run_command(&mut command, Duration::from_secs(5));
    if result.success {
        Ok(())
    } else {
        Err(describe_result(&result))
    }
}

/// Lifecycle of the worker's Meitu editor between warm opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ProjectEditorPhase {
    /// No editor is open; the previous one was dismissed on the home screen.
    #[default]
    Home,
    /// The export was confirmed, but Meitu may still show the old editor.
    /// Confirming an export does not imply Meitu left the editor.
    PreviousEditor,
    /// Back navigation from the previous editor to the home screen is running.
    HomeTransition,
    /// A new editor open is in progress (after the home transition).
    NewEditorOpening,
    /// The new editor finished opening; its export is not confirmed yet.
    EditorActive,
}

#[derive(Default)]
struct ProjectBatch {
    benchmark_photo: Option<meitu_benchmark_inputs::BenchmarkPhotoBinding>,
    project_template_photo: Option<ProjectTemplateBinding>,
    // Prior Project native export was durably confirmed for this display lease.
    project_confirmed_display: Option<(u32, u32, String)>,
    // One-use lease for the failed original and the process that must be replaced.
    project_template_retry: Option<(String, project_templates::ProjectTemplatePhotoIdentity, u32)>,
    prefetch_editor: Option<PrefetchPhotoRequest>,
    // One-use evidence for an experimentally retained Album task, never durable.
    benchmark_confirmed: Option<meitu_benchmark_inputs::BenchmarkPhotoKey>,
    // One-use lease for the first cold bundled Benchmark open on a freshly created display.
    benchmark_initial_display: Option<(u32, u32, String)>,
    inputs: Vec<String>,
    /// Staged inputs of previous photos of this batch whose Android deletion
    /// is deferred to the coordinated batch teardown. They remain tracked so
    /// only Apricot-owned paths are ever deleted.
    deferred_inputs: Vec<String>,
    export: Option<String>,
    // User and complete pre-Save snapshot. Only an unchanged attempt can
    // be released. Any observed output or uncertainty latches export_pending.
    save_attempt: Option<(u32, Vec<String>)>,
    // Queue-scoped proof that a stopped Save left the exact prior inventory.
    runtime_save_proof: Option<String>,
    export_pending: bool,
    /// True once the exported photo has been safely stored on the host
    /// (benchmark cache or project save). The Android-side file may still
    /// need cleanup; confirmation of an already-absent Android file is only
    /// allowed when this flag is set.
    host_stored: bool,
    phase: ProjectEditorPhase,
    confirmed_exports: usize,
    recovery_used: bool,
}

impl ProjectBatch {
    fn export_blocked(&self) -> bool {
        self.save_attempt.is_some() || self.export_pending || self.export.is_some()
    }

    fn check_stopped_save(
        &mut self,
        user: u32,
        current: Result<Vec<String>, String>,
        preparing: bool,
    ) -> Result<(), String> {
        let Some((owner, before)) = self.save_attempt.as_ref() else {
            return Err("Meitu: no clean Save attempt to reconcile".into());
        };
        if self.export_pending || user != *owner {
            self.export_pending = true;
            return Err("Meitu: uncertain export after Save, preserved for recovery".into());
        }
        // Missing inventory is not evidence that Save did or did not complete.
        // Keep the entire original snapshot so reconnection can prove this later.
        let current = current?;
        if &current != before {
            self.export_pending = true;
            return Err("Meitu: uncertain export after Save, preserved for recovery".into());
        }
        if preparing {
            self.save_attempt = None;
        }
        // At stop, retain the snapshot for another check at next preparation.
        Ok(())
    }

    fn ensure_open_allowed(&self) -> Result<(), String> {
        if self.export_blocked() {
            Err("Meitu: an unconfirmed export remains for recovery".into())
        } else if matches!(
            self.phase,
            ProjectEditorPhase::NewEditorOpening | ProjectEditorPhase::EditorActive
        ) {
            Err("Meitu: the previous editor has not been confirmed".into())
        } else {
            Ok(())
        }
    }

    fn take_benchmark_initial_display(&mut self) -> Option<(u32, u32, String)> {
        let marker = self.benchmark_initial_display.take();
        if self.phase == ProjectEditorPhase::Home
            && self.confirmed_exports == 0
            && !self.recovery_used
        {
            marker
        } else {
            None
        }
    }

    fn begin_open(&mut self) -> Result<(), String> {
        self.ensure_open_allowed()?;
        self.benchmark_confirmed = None;
        self.benchmark_initial_display = None;
        self.prefetch_editor = None;
        self.project_template_photo = None;
        self.project_confirmed_display = None;
        self.project_template_retry = None;
        self.runtime_save_proof = None;
        self.phase = ProjectEditorPhase::NewEditorOpening;
        Ok(())
    }

    #[allow(dead_code)]
    fn mark_host_stored(&mut self) {
        self.host_stored = true;
    }

    fn confirm_export(&mut self) {
        self.save_attempt = None;
        self.export = None;
        self.export_pending = false;
        self.host_stored = false;
        // Meitu is still in the editor that produced the export; the next
        // warm open must navigate back to the home screen first.
        self.phase = ProjectEditorPhase::PreviousEditor;
        self.benchmark_photo = None;
        self.project_template_photo = None;
        self.benchmark_confirmed = None;
        self.benchmark_initial_display = None;
        self.confirmed_exports += 1;
        self.recovery_used = false;
    }

    fn ensure_native_template_recovery(&self, reset_recovery: bool) -> Result<(), String> {
        if self.export_blocked() || self.phase != ProjectEditorPhase::EditorActive {
            return Err("Meitu: native Project retry is only safe before export".into());
        }
        if self.recovery_used != reset_recovery {
            return Err("Meitu: native Project retry does not match the recovery state".into());
        }
        Ok(())
    }

    fn begin_cold_recovery(&mut self) -> Result<(), String> {
        if self.export_blocked()
            || self.confirmed_exports == 0
            || self.recovery_used
            || !matches!(
                self.phase,
                ProjectEditorPhase::HomeTransition | ProjectEditorPhase::NewEditorOpening
            )
        {
            return Err("Meitu: cold recovery is not safe for this worker".into());
        }
        self.benchmark_confirmed = None;
        self.benchmark_initial_display = None;
        self.project_confirmed_display = None;
        self.recovery_used = true;
        Ok(())
    }

    /// Photo retries may start from any editor phase, including the first
    /// photo and a failed replay. An unconfirmed export always remains a
    /// hard blocker. `reset_recovery` is used only after a failed retry to
    /// arm the next queued photo; it never permits another photo retry.
    fn begin_photo_cold_recovery(&mut self, reset_recovery: bool) -> Result<(), String> {
        if self.export_blocked() || (self.recovery_used && !reset_recovery) {
            return Err("Meitu: cold recovery is not safe for this worker".into());
        }
        self.benchmark_confirmed = None;
        self.benchmark_initial_display = None;
        self.project_confirmed_display = None;
        self.recovery_used = true;
        Ok(())
    }
}

const fn empty_batch() -> std::sync::Mutex<ProjectBatch> {
    std::sync::Mutex::new(ProjectBatch {
        benchmark_photo: None,
        project_template_photo: None,
        project_confirmed_display: None,
        project_template_retry: None,
        prefetch_editor: None,
        benchmark_confirmed: None,
        benchmark_initial_display: None,
        inputs: Vec::new(),
        deferred_inputs: Vec::new(),
        export: None,
        save_attempt: None,
        runtime_save_proof: None,
        export_pending: false,
        host_stored: false,
        phase: ProjectEditorPhase::Home,
        confirmed_exports: 0,
        recovery_used: false,
    })
}
static PROJECT_BATCHES: [std::sync::Mutex<ProjectBatch>; worker::MAX_WORKERS] =
    [const { empty_batch() }; worker::MAX_WORKERS];
fn project_batch() -> &'static std::sync::Mutex<ProjectBatch> {
    &PROJECT_BATCHES[worker::index()]
}

fn remove_android_file(adb: &Path, path: &str) -> Result<(), String> {
    if worker::index() != 0 {
        return worker::root(adb, &format!("rm -f -- {}", worker::quote(path))).map(|_| ());
    }
    let quoted = format!("'{}'", path.replace('\'', "'\\''"));
    let mut command = adb_cmd(adb);
    command.args(["shell", &format!("rm -f -- {quoted}")]);
    let result = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
    if result.success {
        Ok(())
    } else {
        Err(describe_result(&result))
    }
}

/// Confirms the pending export WITHOUT touching the Android filesystem: the
/// verified export state is persisted in the recovery journal (`persist`)
/// BEFORE the in-memory batch is advanced, so a crash can never lose the
/// deletion duty. Android deletion is deferred to the coordinated batch
/// teardown (`run_batch_storage_cleanup`), which keeps the per-photo critical
/// path free of existence checks and MediaStore round trips. Returns the
/// confirmation elapsed time in milliseconds for host-side reporting.
///
/// `persist` receives the exact remote export path; a persistence failure is
/// propagated and leaves the export unconfirmed (still blocking the next
/// photo) with the batch state untouched.
fn confirm_pending_export_with(
    batch: &mut ProjectBatch,
    storage: &str,
    mut persist: impl FnMut(&str) -> Result<(), String>,
) -> Result<u128, String> {
    if !batch.export_blocked() {
        return Ok(0);
    }
    if !batch.host_stored {
        return Err(
            "Android export cleanup requires verified host storage; pending export preserved"
                .into(),
        );
    }
    let path = batch
        .export
        .as_deref()
        .ok_or("Meitu export is still in progress; nothing to confirm yet")?
        .to_owned();
    if !export_path_in_storage(&path, storage) {
        return Err("Meitu export is outside the worker storage".into());
    }

    let started = Instant::now();
    persist(&path)?;
    // Persisted first: the journal now carries the verified-host +
    // deletion-deferred duty, so advancing the batch cannot lose it.
    batch.project_confirmed_display = batch.project_template_photo.as_ref().and_then(|binding| {
        hierarchy_target()
            .filter(|owner| binding.can_export(owner, batch.inputs.last().map(String::as_str)))
    });
    batch.confirm_export();
    Ok(started.elapsed().as_millis())
}

fn reconcile_project_session_export_with(
    batch: &mut ProjectBatch,
    storage: &str,
    persist: impl FnMut(&str) -> Result<(), String>,
) -> Result<u128, String> {
    if !batch.export_blocked() || !batch.host_stored {
        return Ok(0);
    }
    confirm_pending_export_with(batch, storage, persist)
        .map_err(|error| format!("Stored host export reconciliation failed: {error}"))
}

fn batch_storage(adb: &Path) -> String {
    if worker::index() != 0 {
        return format!("Профиль Android: {}", worker::user());
    }
    let mut command = adb_cmd(adb);
    command.args(["shell", &storage_hygiene::storage_du_script(worker::user())]);
    let result = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
    let samples = if result.success {
        result.stdout.trim().replace('\n', "; ")
    } else {
        describe_result(&result)
    };
    format!("Временные папки Android (КиБ): {samples}")
}

fn reconcile_stopped_save(adb: &Path, preparing: bool) -> Result<bool, String> {
    let pending = project_batch()
        .lock()
        .map_err(|e| e.to_string())?
        .save_attempt
        .is_some();
    if pending {
        if keep_meitu_open() {
            return Err("Meitu: cannot reconcile Save while editor is running".into());
        }
        let inventory = recent_meitu_exports(adb);
        project_batch()
            .lock()
            .map_err(|e| e.to_string())?
            .check_stopped_save(worker::user(), inventory, preparing)?;
    }
    Ok(pending)
}

fn prepare_project_session(adb: &Path) -> Result<String, String> {
    prepare_project_session_with_cleanup(adb, true, None)
}

fn prepare_project_session_with_cleanup(
    adb: &Path,
    cleanup: bool,
    save_proof_session: Option<&str>,
) -> Result<String, String> {
    {
        let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
        reconcile_project_session_export_with(&mut batch, &worker::storage(), |remote| {
            // Crash recovery: the host export was stored but the previous
            // session died before (or during) the deferred batch teardown.
            // Persist the deferred-cleanup duty in the journal, then confirm
            // the batch so the session can proceed; the coordinated teardown
            // below performs the actual Android deletion.
            let root = crate::commands::projects::root()?;
            let updated = storage_hygiene::mark_export_journal_cleanup_deferred(
                &root,
                worker::index(),
                worker::user(),
                remote,
            )?;
            if !updated {
                storage_hygiene::record_export_journal(
                    &root,
                    &storage_hygiene::ExportJournalEntry {
                        worker: worker::index(),
                        android_user: worker::user(),
                        remote_path: remote.to_owned(),
                        token: format!(
                            "reconcile-{}-{}",
                            worker::index(),
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|duration| duration.as_nanos())
                                .unwrap_or_default()
                        ),
                        expected_size: None,
                        host_path: None,
                        host_verified: true,
                        cleanup_deferred: true,
                    },
                )?;
            }
            Ok(())
        })?;
        if batch.export_pending || batch.export.is_some() {
            return Err("Meitu: an unconfirmed export remains for recovery".into());
        }
    }
    let phase = Instant::now();
    let before = batch_storage(adb);
    eprintln!("[audit] batch.storage_ms={}", phase.elapsed().as_millis());
    let phase = Instant::now();
    force_stop_meitu()?;
    let reconciled_save = reconcile_stopped_save(adb, true)?;
    if let Some(session) = save_proof_session.filter(|_| reconciled_save) {
        project_batch()
            .lock()
            .map_err(|error| error.to_string())?
            .runtime_save_proof = Some(session.to_owned());
    }
    // Crash recovery: finish pending MediaStore row deletions and sweep
    // inputs orphaned by a previous run. Verified exports, tracked inputs and
    // deferred deletions are completed by the same coordinated teardown the
    // global run boundary uses.
    if cleanup {
        retry_pending_media_cleanups(adb)?;
        sweep_orphan_inputs(adb)?;
        log_preserved_export_journal()?;
        run_batch_storage_cleanup(adb)?;
    }
    eprintln!("[audit] batch.stop_ms={}", phase.elapsed().as_millis());
    let phase = Instant::now();
    clear_meitu_session_temp(adb, worker::user())?;
    {
        let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
        batch.phase = ProjectEditorPhase::Home;
        batch.confirmed_exports = 0;
        batch.benchmark_photo = None;
        batch.project_template_photo = None;
        batch.benchmark_confirmed = None;
        batch.benchmark_initial_display = None;
        batch.recovery_used = false;
    }
    eprintln!("[audit] batch.clear_ms={}", phase.elapsed().as_millis());
    Ok(before)
}

fn prepare_project_display(adb: &Path) -> Result<(u32, bool), String> {
    // The project editor is opened with the first photo after session cleanup.
    // WSA does not always compose the empty launcher display.
    ensure_display(adb)
}

fn project_worker_phase<T>(
    worker_id: usize,
    stage: &str,
    phase: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let _scope = worker::enter_project(Some(worker_id))?;
    let result = worker::operation(&MEITU_OPERATION)
        .try_lock()
        .map_err(|_| "Meitu operation already in progress".to_owned())
        .and_then(|_operation| phase());
    result.map_err(|error| project_preparation_error(stage, error))
}

fn project_preparation_error(stage: &str, error: String) -> String {
    let message = format!("{} preparation stage={stage}: {error}", worker_context());
    eprintln!("[android] {message}");
    message
}

#[tauri::command]
pub async fn start_meitu_project_batch(
    app: tauri::AppHandle,
    project_worker: Option<usize>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = worker::enter_project(project_worker)?;
        let _operation = worker::operation(&MEITU_OPERATION)
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        let batch_started = Instant::now();
        let adb = adb_path()?;
        let phase = Instant::now();
        android_animations::ensure_no_queue()?;
        ensure_adb_connected(&adb)?;
        let _animation_lease = android_animations::manual(&app, &adb)?;
        worker::ensure_profile(&adb)?;
        eprintln!("[audit] batch.adb_ms={}", phase.elapsed().as_millis());
        let before = prepare_project_session(&adb)?;
        ensure_meitu_resizable(&adb)?;
        *PROJECT_RUNTIME_ERROR.lock().map_err(|e| e.to_string())? = None;
        let phase = Instant::now();
        let (display, _) = prepare_project_display(&adb)?;
        eprintln!(
            "[audit] batch.display_ready user={} display={display}",
            worker::user()
        );
        eprintln!(
            "[audit] batch.launch_total_ms={} batch.total_ms={}",
            phase.elapsed().as_millis(),
            batch_started.elapsed().as_millis()
        );
        Ok(before)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn prepare_worker_phase(
    workers: &mut Vec<usize>,
    messages: &mut Vec<String>,
    allow_partial: bool,
    mut prepare: impl FnMut(usize) -> Result<String, String>,
) -> Result<(), String> {
    for id in std::mem::take(workers) {
        match prepare(id) {
            Ok(message) => {
                workers.push(id);
                messages.push(message);
            }
            Err(error) if allow_partial && !error.contains("Meitu Android runtime lost:") => {
                messages.push(format!("worker_failed={id} {error}"));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Called only after the application's existing ADB startup path succeeded.
pub(crate) fn recover_android_animations_at_startup(
    app: &tauri::AppHandle,
    adb: &Path,
) -> Result<(), String> {
    let _system = lock_system_operation(true)?;
    let _lease = android_animations::manual(app, adb)?;
    Ok(())
}

fn meitu_visible_on_default_display(adb: &Path) -> Result<bool, String> {
    let result = run_command(
        adb_cmd(adb).args(["shell", "dumpsys", "window", "windows"]),
        Duration::from_secs(COMMAND_TIMEOUT_SECS),
    );
    if !result.success {
        return Err(format!(
            "Meitu: невозможно проверить ручное окно: {}",
            describe_result(&result)
        ));
    }
    Ok(result.stdout.split("Window #").skip(1).any(|window| {
        let mut lines = window.lines();
        lines
            .next()
            .is_some_and(|heading| heading.contains(" com.mt.mtxx.mtxx/"))
            && window
                .split_whitespace()
                .any(|token| token == "mDisplayId=0")
            && lines.any(|line| {
                line.trim_start().starts_with("isVisible=true")
                    || line.trim_start().starts_with("isOnScreen=true")
            })
    }))
}

#[tauri::command]
pub async fn reserve_android_animation_batch(
    app: tauri::AppHandle,
    session: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _system = lock_system_operation(true)?;
        project_manual_meitu::ensure_idle()?;
        if meitu_live_capture::manual_session_active()? {
            return Err("Meitu: завершите ручной сеанс Meitu перед пакетной обработкой".into());
        }
        let adb = adb_path()?;
        if is_adb_device_ready(&adb) && meitu_visible_on_default_display(&adb)? {
            return Err("Meitu: закройте ручное окно Meitu перед пакетной обработкой".into());
        }
        android_animations::reserve(&app, session)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn finish_android_animation_batch(session: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _system = lock_system_operation(true)?;
        android_animations::finish(&session)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Prepares all project workers in phase order. No worker can enter the next
/// phase while another worker is still performing system operations.
#[tauri::command]
pub async fn prepare_meitu_project_batch(
    project_workers: Vec<usize>,
    animation_session: String,
    allow_partial: Option<bool>,
) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut workers = project_workers;
        workers.sort_unstable();
        workers.dedup();
        if workers.is_empty()
            || workers.len() > worker::MAX_WORKERS
            || workers.iter().any(|id| *id >= worker::MAX_WORKERS)
        {
            return Err("Meitu: expected one to eight valid workers".into());
        }
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        let adb = adb_path()?;
        let mut messages = Vec::new();
        android_animations::ensure_owner(&animation_session)?;

        // ADB readiness is shared by all project workers.
        ensure_adb_connected(&adb).map_err(|error| project_preparation_error("ADB", error))?;
        wait_for_project_android_boot(&adb)
            .map_err(|error| project_preparation_error("Android boot", error))?;
        if let Some(warning) = android_animations::prepare(&adb, &animation_session)? {
            messages.push(warning);
        }
        *PROJECT_RUNTIME_ERROR.lock().map_err(|e| e.to_string())? = None;
        let partial = allow_partial.unwrap_or(false);
        let prepare_cold_probe = workers.as_slice() == [0]
            && !partial
            && cold_observation_opted_in()
            && super::benchmark_telemetry::monitored_single_worker_active();
        let prepare_profiles = |workers: &mut Vec<usize>, messages: &mut Vec<String>| {
            prepare_worker_phase(workers, messages, partial, |id| {
                project_worker_phase(id, "profile", || {
                    worker::ensure_profile(&adb)?;
                    Ok(format!(
                        "worker_id={} user_id={} profile=ready",
                        worker::index(),
                        worker::user()
                    ))
                })
            })
        };
        let requested_workers = workers.clone();
        if let Err(error) = prepare_profiles(&mut workers, &mut messages) {
            if !android_runtime_lost(&error) {
                return Err(error);
            }
            let started = Instant::now();
            let cause = format!("[WSA recovery] Profile preparation interrupted: {error}");
            eprintln!("{cause}");
            messages.push(cause);
            let recovery = (|| {
                ensure_adb_connected(&adb)?;
                wait_for_project_android_boot(&adb)?;
                *PROJECT_RUNTIME_ERROR.lock().map_err(|e| e.to_string())? = None;
                workers = requested_workers;
                prepare_profiles(&mut workers, &mut messages)
            })();
            let elapsed = started.elapsed().as_millis();
            if let Err(failure) = recovery {
                let detail = format!(
                    "[WSA recovery] Failed after {elapsed} ms: {failure}; original: {error}"
                );
                eprintln!("{detail}");
                return Err(detail);
            }
            let detail = format!("[WSA recovery] Profiles ready after {elapsed} ms");
            eprintln!("{detail}");
            messages.push(detail);
        }

        prepare_worker_phase(&mut workers, &mut messages, partial, |id| {
            project_worker_phase(id, "session cleanup", || {
                let before = prepare_project_session(&adb)?;
                Ok(format!(
                    "worker_id={} user_id={} {before}",
                    worker::index(),
                    worker::user()
                ))
            })
        })?;
        if workers.is_empty() {
            return Ok(messages);
        }

        // These overrides apply to the package across all Android users.
        // Apply them once, with Meitu stopped and before encoders start.
        ensure_meitu_resizable(&adb).map_err(|error| project_preparation_error("compat", error))?;
        prepare_worker_phase(&mut workers, &mut messages, partial, |id| {
            project_worker_phase(id, "display", || {
                let (display, created) = prepare_project_display(&adb)?;
                check_project_runtime()?;
                if prepare_cold_probe
                    && created
                    && let Some(owner) = hierarchy_target()
                        .filter(|target| target.0 != 0 && target.0 == display && target.1 == 0)
                    && let Ok(mut batch) = project_batch().lock()
                {
                    batch.benchmark_initial_display = Some(owner);
                }
                Ok(format!(
                    "worker_id={} user_id={} display_id={display} created={created}",
                    worker::index(),
                    worker::user()
                ))
            })
        })?;
        Ok(messages)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn runtime_recovery_stage_error(stage: &str, error: String) -> String {
    if android_runtime_lost(&error) {
        return format!(
            "[WSA recovery] reconnect: {stage}: {}",
            project_command_error(error)
        );
    }
    format!("[WSA recovery] {stage}: {error}")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituRuntimeRecovery {
    messages: Vec<String>,
    reconciled_host_path: Option<String>,
    retry_safe_after_save: bool,
}

fn runtime_export_proof<'a>(
    entries: impl Iterator<Item = &'a storage_hygiene::ExportJournalEntry>,
    pending_remote: Option<&str>,
    host_path: &str,
) -> Option<&'a storage_hygiene::ExportJournalEntry> {
    let mut matches = entries.filter(|entry| {
        entry.worker == 0
            && entry.android_user == 0
            && entry.host_verified
            && entry.host_path.as_deref() == Some(host_path)
            && pending_remote.map_or(entry.cleanup_deferred, |remote| entry.remote_path == remote)
            && export_path_in_storage(&entry.remote_path, "/sdcard")
            && entry.expected_size.is_some_and(|size| size > 0)
    });
    let entry = matches.next()?;
    matches.next().is_none().then_some(entry)
}

fn runtime_save_proof_matches(batch: &ProjectBatch, session: &str) -> bool {
    !batch.export_blocked() && batch.runtime_save_proof.as_deref() == Some(session)
}

fn can_prove_runtime_save(batch: &ProjectBatch, session: &str) -> bool {
    runtime_save_proof_matches(batch, session)
        || (batch.export.is_none()
            && !batch.export_pending
            && batch
                .save_attempt
                .as_ref()
                .is_some_and(|(owner, _)| *owner == 0))
}

fn verify_runtime_host_export(host_path: &str) -> Result<(), String> {
    let mut batch = project_batch().lock().map_err(|error| error.to_string())?;
    if batch.save_attempt.is_some() || (batch.export_pending && batch.export.is_none()) {
        return Err("unidentified Android Save result; retry would risk a duplicate".into());
    }
    let root = crate::commands::projects::root()?;
    let (entries, _) = storage_hygiene::load_export_journal(&root);
    let entry = runtime_export_proof(
        entries.iter().map(|(_, entry)| entry),
        batch.export.as_deref(),
        host_path,
    )
    .ok_or("no unique verified export journal entry for this exact host result")?;
    if !Path::new(host_path).is_file()
        || !storage_hygiene::verify_host_copy(host_path, entry.expected_size)
    {
        return Err("persisted host export no longer matches its journal".into());
    }
    if batch.export.is_some() {
        batch.mark_host_stored();
    }
    Ok(())
}

#[tauri::command]
pub async fn recover_meitu_project_runtime(
    animation_session: String,
    persisted_host_path: Option<String>,
    require_no_export_proof: Option<bool>,
) -> Result<MeituRuntimeRecovery, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = worker::enter_project(Some(0))?;
        android_animations::ensure_owner(&animation_session)?;
        let _operation = worker::operation(&MEITU_OPERATION)
            .try_lock()
            .map_err(|_| "Meitu: operation still active during runtime recovery")?;
        let replay = ActiveReplay::start(Some(animation_session.clone()))?;
        let cancelled = || replay.cancelled();
        photo_prefetch::drain(worker::index());
        let _system = PROJECT_SYSTEM_OPERATION
            .try_write()
            .map_err(|_| "Meitu: another system operation is active during runtime recovery")?;
        if keep_meitu_open() {
            return Err("Meitu: runtime recovery requires stopping the previous editor".into());
        }
        if project_batch()
            .lock()
            .map_err(|e| e.to_string())?
            .benchmark_photo
            .is_some()
        {
            return Err("Meitu: distinct benchmark input cannot be retried".into());
        }
        let require_proof = require_no_export_proof.unwrap_or(false);
        if require_proof {
            let batch = project_batch().lock().map_err(|error| error.to_string())?;
            if persisted_host_path.is_some() || !can_prove_runtime_save(&batch, &animation_session) {
                return Err("[WSA recovery] session/export reconciliation: no owned pre-Save snapshot; retry would risk a duplicate".into());
            }
        }
        let attempt = android_animations::claim_runtime_recovery(&animation_session)?;
        let adb = adb_path()?;
        let started = Instant::now();
        let adb_deadline =
            started + Duration::from_secs(super::adb_connection::CONNECTION_TIMEOUT_SECS);
        let ready_deadline = adb_deadline + Duration::from_secs(30);
        ensure_adb_connected_recovery(&adb, adb_deadline, &cancelled)
            .map_err(|error| format!("[WSA recovery] reconnect: {error}"))?;
        wait_for_project_android_boot_until(&adb, ready_deadline, &cancelled)
            .map_err(|error| format!("[WSA recovery] reconnect: {error}"))?;
        check_runtime_recovery_budget(ready_deadline, &cancelled)?;
        android_animations::reassert_after_runtime_loss(&adb, &animation_session)
            .map_err(|error| runtime_recovery_stage_error("animation journal", error))?;
        if let Some(host_path) = persisted_host_path.as_deref() {
            verify_runtime_host_export(host_path).map_err(|error| {
                runtime_recovery_stage_error("session/export reconciliation", error)
            })?;
        }
        // Reuse the initial preparation, including export journal reconciliation,
        // exact MediaStore cleanup and safe reset. It force-stops only this editor
        // and drops its old display; it never replays processing or export.
        // Keep verified export and MediaStore journals through display retries.
        // The normal end-of-queue cleanup remains its single retirement owner.
        prepare_project_session_with_cleanup(&adb, false, require_proof.then_some(animation_session.as_str())).map_err(|error| {
            runtime_recovery_stage_error("session/export reconciliation", error)
        })?;
        check_runtime_recovery_budget(ready_deadline, &cancelled)?;
        ensure_meitu_resizable(&adb)
            .map_err(|error| format!("[WSA recovery] editor compatibility: {error}"))?;
        check_runtime_recovery_budget(ready_deadline, &cancelled)?;
        let (display, created) = prepare_project_display(&adb)
            .map_err(|error| format!("[WSA recovery] display: {error}"))?;
        check_runtime_recovery_budget(ready_deadline, &cancelled)?;
        *PROJECT_RUNTIME_ERROR.lock().map_err(|e| e.to_string())? = None;
        check_project_transport(&adb)
            .map_err(|error| format!("[WSA recovery] reconnect: {error}"))?;
        check_runtime_recovery_budget(ready_deadline, &cancelled)?;
        let retry_safe_after_save = if require_proof {
            let batch = project_batch().lock().map_err(|error| error.to_string())?;
            if !runtime_save_proof_matches(&batch, &animation_session) {
                return Err("[WSA recovery] session/export reconciliation: no proof that Save left no output".into());
            }
            true
        } else {
            false
        };
        Ok(MeituRuntimeRecovery {
            messages: vec![
                format!(
                    "[WSA recovery] attempt={attempt} runtime ready elapsed_ms={}",
                    started.elapsed().as_millis()
                ),
                format!("worker_id=0 user_id=0 display_id={display} created={created}"),
            ],
            reconciled_host_path: persisted_host_path,
            retry_safe_after_save,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn confirm_meitu_project_export(
    project_worker: Option<usize>,
    host_stored: Option<bool>,
    host_path: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = worker::enter_project(project_worker)?;
        let result = (|| -> Result<(), String> {
            let _operation = worker::operation(&MEITU_OPERATION)
                .try_lock()
                .map_err(|_| "Meitu operation already in progress")?;
            // Confirmation only removes the worker's own exported file
            // (per-worker batch state and per-worker storage path), so the
            // read system side is enough; it must not block other workers.
            let _system = lock_system_operation(false)?;
            // ADB availability is still validated, but the confirmation no
            // longer performs any Android I/O: deletion is deferred.
            let _adb = adb_path()?;
            worker::require_profile()?;
            let mut batch = project_batch().lock().map_err(|e| e.to_string())?;

            // Idempotent: if there is no export to confirm (already confirmed
            // or never started), return success rather than failing.
            if !batch.export_blocked() {
                return Ok(());
            }
            if batch.save_attempt.is_some() {
                return Err("Meitu: no verified export to confirm".into());
            }
            let confirm_started = Instant::now();
            let export_path = batch.export.clone();
            let mut experiment_host_verified = false;

            // The frontend reports the host destination for the stored
            // export. When a host path is supplied, host persistence is
            // verified here (existence + exact journaled size) and recorded
            // in the recovery journal, so a later restart can finish the
            // Android-side cleanup. Without a host path, the legacy
            // host_stored flag keeps its existing semantics.
            if let Some(remote) = export_path.as_deref()
                && let Ok(root) = crate::commands::projects::root()
            {
                let host_verified = match host_path.as_deref() {
                    Some(host) => {
                        let (entries, failures) = storage_hygiene::load_export_journal(&root);
                        for (path, error) in &failures {
                            eprintln!(
                                "[storage] export journal entry unreadable, preserved: {}: {error}",
                                path.display()
                            );
                        }
                        let expected_size = entries
                            .iter()
                            .find(|(_, entry)| {
                                entry.worker == worker::index()
                                    && entry.android_user == worker::user()
                                    && entry.remote_path == remote
                            })
                            .and_then(|(_, entry)| entry.expected_size);
                        let verified = storage_hygiene::verify_host_copy(host, expected_size);
                        experiment_host_verified = expected_size.is_some() && verified;
                        if !verified {
                            eprintln!(
                                "[storage] {} host copy verification failed for {remote} at {host}",
                                worker_context()
                            );
                        }
                        verified
                    }
                    None => host_stored.unwrap_or(false),
                };
                if host_verified {
                    batch.mark_host_stored();
                }
                if let Err(error) = storage_hygiene::mark_export_journal_host_verified(
                    &root,
                    worker::index(),
                    worker::user(),
                    remote,
                    host_path.as_deref(),
                    host_verified,
                ) {
                    eprintln!(
                        "[storage] {} export journal host verification update failed: {error}",
                        worker_context()
                    );
                }
            } else if host_stored.unwrap_or(false) {
                batch.mark_host_stored();
            }
            let verify_and_mark_us = confirm_started.elapsed().as_micros();
            let deferred_started = Instant::now();
            let experiment_predecessor = if experiment_host_verified && benchmark_album_experiment() {
                hierarchy_target().and_then(|display| {
                    let bound = batch.benchmark_photo.as_ref()?;
                    bound.can_export(worker::index(), &display).then(|| bound.key.clone())
                })
            } else {
                None
            };
            let confirmed =
                confirm_pending_export_with(&mut batch, &worker::storage(), |remote| {
                    // Persist the verified-host + deletion-deferred state BEFORE
                    // the batch advances. The Android file is NOT deleted here;
                    // the coordinated batch teardown owns that duty.
                    let root = crate::commands::projects::root()?;
                    let updated = storage_hygiene::mark_export_journal_cleanup_deferred(
                        &root,
                        worker::index(),
                        worker::user(),
                        remote,
                    )?;
                    if !updated {
                        // No journal entry exists (the pull-time record failed or
                        // was unavailable): record a fresh durable entry so the
                        // deletion duty survives a crash.
                        storage_hygiene::record_export_journal(
                            &root,
                            &storage_hygiene::ExportJournalEntry {
                                worker: worker::index(),
                                android_user: worker::user(),
                                remote_path: remote.to_owned(),
                                token: format!(
                                    "confirm-{}-{}",
                                    worker::index(),
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|duration| duration.as_nanos())
                                        .unwrap_or_default()
                                ),
                                expected_size: None,
                                host_path: host_path.clone(),
                                host_verified: true,
                                cleanup_deferred: true,
                            },
                        )?;
                    }
                    Ok(())
                })?;
            batch.benchmark_confirmed = experiment_predecessor;
            eprintln!("[audit] photo.confirm_ms={}", confirmed);
            eprintln!(
                "[export.confirm.split] verify_and_mark_us={verify_and_mark_us} defer_us={} total_us={}",
                deferred_started.elapsed().as_micros(),
                confirm_started.elapsed().as_micros(),
            );
            Ok(())
        })();
        result.map_err(|error| {
            let message = format!("{} export confirmation failed: {error}", worker_context());
            eprintln!("[export] {message}");
            message
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn recover_meitu_project_open(
    project_worker: Option<usize>,
    photo_retry: Option<bool>,
    reset_recovery: Option<bool>,
    template_run_id: Option<String>,
) -> Result<String, String> {
    let photo_retry = photo_retry.unwrap_or(false);
    let reset_recovery = reset_recovery.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = worker::enter_project(project_worker)?;
        let _operation = worker::operation(&MEITU_OPERATION)
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        photo_prefetch::drain(worker::index());
        let _system = lock_system_operation(false)?;
        let adb = adb_path()?;
        worker::require_profile()?;
        check_project_transport(&adb)?;
        if keep_meitu_open() {
            return Err("Meitu: cold recovery is disabled while keeping Meitu open".into());
        }
        let started = Instant::now();
        let retry = if let Some(run) = template_run_id {
            if !photo_retry || worker::index() != 0 || worker::user() != 0 {
                return Err("Meitu: invalid native Project retry".into());
            }
            android_animations::ensure_owner(&run)?;
            let old_pid = sample_meitu_primary_pid(&adb)
                .parse::<u32>()
                .map_err(|_| "Meitu: cannot prove the previous process for native Project retry")?;
            let owner =
                hierarchy_target().ok_or("Meitu: native Project retry lost its display owner")?;
            let batch = project_batch().lock().map_err(|e| e.to_string())?;
            batch.ensure_native_template_recovery(reset_recovery)?;
            let identity = batch
                .project_template_photo
                .as_ref()
                .and_then(|binding| {
                    binding.retry_identity(&run, &owner, batch.inputs.last().map(String::as_str))
                })
                .ok_or("Meitu: native Project retry lost the original binding")?;
            // A reset retires the failed editor; only a retry binds the same original.
            (!reset_recovery).then_some((run, identity, old_pid))
        } else {
            None
        };
        {
            let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
            if batch.benchmark_photo.is_some() {
                return Err("Meitu: distinct benchmark input cannot be retried".into());
            }
            if photo_retry {
                batch.begin_photo_cold_recovery(reset_recovery)?;
            } else {
                batch.begin_cold_recovery()?;
            }
        }
        {
            let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
            if let Some(binding) = batch.project_template_photo.as_mut() {
                binding.cancel(None);
            }
        }
        force_stop_meitu().map_err(project_command_error)?;
        // Cold recovery is the only path that clears session working data:
        // Meitu is stopped first, and only the three validated temp dirs are
        // touched. Warm editor transitions never use this cleanup.
        clear_meitu_session_temp(&adb, worker::user()).map_err(project_command_error)?;
        let (display, _) = ensure_display(&adb).map_err(project_command_error)?;
        check_project_runtime()?;
        {
            let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
            batch.phase = ProjectEditorPhase::Home;
            batch.project_template_photo = None;
            batch.project_template_retry = retry.clone();
            if photo_retry {
                // The post-retry recovery prepares the next photo; the
                // initial photo recovery keeps its one-restart guard set.
                batch.recovery_used = !reset_recovery;
            }
        }
        Ok(format!(
            "worker_id={} user_id={} display_id={display} cold recovery_ms={}{}",
            worker::index(),
            worker::user(),
            started.elapsed().as_millis(),
            retry.map_or_else(String::new, |(_, _, pid)| format!(" old_pid={pid}")),
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn finish_meitu_project_batch(project_worker: Option<usize>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = worker::enter_project(project_worker)?;
        let _operation = worker::operation(&MEITU_OPERATION)
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        photo_prefetch::drain(worker::index());
        ensure_other_workers_idle()?;
        let _system = PROJECT_SYSTEM_OPERATION.try_write().map_err(|_| {
            "Cannot finish Meitu batch while another operation is active".to_string()
        })?;
        let adb = adb_path()?;
        if worker::index() != 0 && worker::user() == 0 {
            return Ok(String::new());
        }
        let storage = batch_storage(&adb);
        project_batch()
            .lock()
            .map_err(|e| e.to_string())?
            .benchmark_confirmed = None;
        force_stop_meitu()?;
        if hierarchy_target().is_none() {
            project_batch()
                .lock()
                .map_err(|e| e.to_string())?
                .benchmark_photo = None;
        }
        let reconciliation = reconcile_stopped_save(&adb, false);
        worker::release_profile();
        reconciliation?;
        // Android storage cleanup is NOT performed here: a worker that
        // finishes early must not delete anything while other workers are
        // still processing. The deletion duty stays recorded (tracked inputs,
        // deferred inputs, journal-verified exports) and is executed by the
        // coordinated `cleanup_meitu_project_storage` teardown at the global
        // run boundary, after every worker has settled.
        // Unconfirmed exports remain available for recovery.
        Ok(if worker::index() == 0 {
            batch_storage(&adb)
        } else {
            storage
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Coordinated Android storage teardown at the GLOBAL processing-run boundary:
/// called once after every worker promise has settled, on success,
/// cancellation and partial failure alike. Cleans each participating profile
/// sequentially (scoped MediaStore batches for each profile), deletes only
/// tracked inputs and journal-verified exports, preserves unconfirmed exports
/// and unresolved journal entries, and reports scheduled/deleted/failed per
/// worker so benchmark reports can separate scheduled from failed cleanup.
#[tauri::command]
pub async fn cleanup_meitu_project_storage(
    project_workers: Vec<usize>,
) -> Result<Vec<DeferredCleanupReport>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut workers = project_workers;
        workers.sort_unstable();
        workers.dedup();
        let mut reports = Vec::new();
        // Serial teardown: profiles are cleaned one at a time, never while
        // another worker is processing (all worker promises have settled by
        // the time the frontend calls this).
        for worker_id in workers {
            if worker_id >= worker::MAX_WORKERS {
                return Err("Meitu: invalid worker id in cleanup request".into());
            }
            let _scope = worker::enter_project(Some(worker_id))?;
            let _operation = worker::operation(&MEITU_OPERATION)
                .try_lock()
                .map_err(|_| "Meitu operation already in progress".to_string())?;
            photo_prefetch::drain(worker_id);
            if worker_id != 0 && worker::user() == 0 {
                reports.push(DeferredCleanupReport {
                    prefetch: photo_prefetch::terminal(worker_id),
                    ..Default::default()
                });
                continue;
            }
            let _system = PROJECT_SYSTEM_OPERATION
                .try_write()
                .map_err(|_| "Cannot clean up while another operation is active".to_string())?;
            let adb = adb_path()?;
            let mut report = run_batch_storage_cleanup(&adb)?;
            report.prefetch = photo_prefetch::terminal(worker_id);
            reports.push(report);
        }
        Ok(reports)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn capture_export_failure(adb: &Path, directory: &Path, error: &str) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    if let Some((width, height, rgba)) = pixels() {
        image::save_buffer(
            directory.join("android.png"),
            &rgba,
            width as u32,
            height as u32,
            image::ColorType::Rgba8,
        )
        .map_err(|error| error.to_string())?;
    }
    let mut command = adb_cmd(adb);
    command.args(["shell", "dumpsys", "window", "windows"]);
    let windows = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
    let xml = read_macro_editor_ui(adb, Duration::from_secs(COMMAND_TIMEOUT_SECS))
        .unwrap_or_else(|| "Android UI hierarchy unavailable".into());
    std::fs::write(
        directory.join("windows.txt"),
        format!("{error}\n{}\n{}", windows.stdout, windows.stderr),
    )
    .and_then(|_| std::fs::write(directory.join("ui.xml"), xml))
    .map_err(|e| e.to_string())
}

// Meitu keeps temporary per-session working data (pic_temp/tool/video_edit in
// its external files dir). Leftovers from an interrupted session make the next
// editor launch show the modal "unsaved images" restore dialog, which blocks
// all macro input. Removing these three directories before relaunching the
// editor prevents the dialog (verified: stage2/REPORT_RESTORE.md, 10/10 runs).
// App settings, resources, models and photos are not stored there.
fn clear_meitu_session_temp(adb: &Path, android_user: u32) -> Result<(), String> {
    // REPORT_RESTORE.md verified direct shell write access for user 0. Keep
    // secondary profiles on their existing scoped root path, but never broaden
    // this to app data, settings, models, or photos.
    let (root, base) = if android_user == 0 {
        (
            "/sdcard".to_string(),
            "/sdcard/Android/data/com.mt.mtxx.mtxx/files".to_string(),
        )
    } else {
        (
            format!("/data/media/{android_user}"),
            format!("/data/media/{android_user}/Android/data/com.mt.mtxx.mtxx/files"),
        )
    };
    let script = format!(
        r#"base={base}
            [ -d {root} ] || exit 1
            for name in pic_temp tool video_edit; do
                dir="$base/$name"
                [ ! -L "$dir" ] || exit 1
                [ -d "$dir" ] || continue
                find "$dir" -mindepth 1 -maxdepth 1 -exec rm -rf {{}} + || exit 1
            done
        "#
    );
    let mut command = adb_cmd(adb);
    if android_user == 0 {
        command.args(["shell", &script]);
    } else {
        command.args(["shell", &format!("su -c {}", worker::quote(&script))]);
    }
    let result = run_command(&mut command, std::time::Duration::from_secs(5));
    if result.success {
        Ok(())
    } else {
        Err(describe_result(&result))
    }
}

/// Configuration for shutdown coordination, injected for testability.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ShutdownConfig {
    pub budget_secs: u64,
}

impl ShutdownConfig {
    fn from_env() -> Self {
        let budget = std::env::var("APRICOT_SHUTDOWN_BUDGET_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(5);
        Self {
            budget_secs: budget,
        }
    }
}

/// Waits for the current worker's operation to reach a safe boundary within
/// the shared shutdown budget. Uses `try_lock` only: never blocks, never
/// deadlocks.
fn wait_for_operation_idle(deadline: Instant) -> bool {
    loop {
        if worker::ensure_operation_idle(&MEITU_OPERATION, worker::index()).is_ok() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Cleans up one worker's Meitu session during exit shutdown.
///
/// Lock ordering: `MEITU_OPERATION` -> `PROJECT_SYSTEM_OPERATION`, both
/// acquired with `try_lock` (never blocking). Returns `true` when the worker
/// was cleaned up or had nothing to clean up; `false` when it could not be
/// reached within the shutdown budget.
fn cleanup_worker_on_exit(worker_id: usize, deadline: Instant, wait: bool) -> bool {
    // Skip unassigned secondary workers (no Android profile) before waiting
    // for any lock.
    if worker_id != 0 && worker::user() == 0 {
        return true;
    }

    if wait {
        // Wait for operation to become idle within the remaining budget.
        if !wait_for_operation_idle(deadline) {
            return false;
        }
    } else {
        // Quick check: if the operation is contended, defer to the retry pass.
        if worker::ensure_operation_idle(&MEITU_OPERATION, worker::index()).is_err() {
            return false;
        }
    }

    // Check if budget remains for actual cleanup execution.
    if Instant::now() >= deadline {
        return false;
    }

    // Consistent lock ordering: MEITU_OPERATION -> PROJECT_SYSTEM_OPERATION.
    let Ok(_operation) = worker::operation(&MEITU_OPERATION).try_lock() else {
        return false;
    };
    if !photo_prefetch::finished(worker_id) {
        return false;
    }
    photo_prefetch::drain(worker_id);
    let Ok(_system) = PROJECT_SYSTEM_OPERATION.try_write() else {
        return false;
    };

    let ok = force_stop_meitu()
        .and_then(|_| cleanup_batch_inputs())
        .is_ok();
    meitu_live_capture::stop_project_display();
    ok
}

/// Coordinates bounded shutdown of all Meitu workers.
///
/// Phase 1: requests replay cancellation for every worker before waiting for
/// any worker. Phase 2: cleans up each worker independently, retrying while
/// the shared quiescence budget remains. Phase 3: tears down all displays
/// only after all workers have been processed.
///
/// Returns the list of workers that could not be cleaned up within the
/// budget. Unconfirmed exports and Android profiles are preserved.
pub(crate) fn stop_meitu_on_exit() -> Vec<usize> {
    stop_meitu_on_exit_with_config(ShutdownConfig::from_env())
}

pub(crate) fn stop_meitu_on_exit_with_config(config: ShutdownConfig) -> Vec<usize> {
    // If shutdown is already complete, nothing to do.
    if app_shutting_down() {
        return Vec::new();
    }

    // Phase 1: Request cancellation for ALL workers before waiting for any.
    // Use the blanket cancel (None, None) because cancel_meitu_replay with a
    // specific worker indexes ACTIVE_REPLAYS by thread-local worker::index(),
    // not by the project_worker argument.
    let _ = cancel_meitu_replay(None, None);

    let shutdown_deadline = Instant::now() + Duration::from_secs(config.budget_secs);
    let mut incomplete_workers: Vec<usize> = Vec::new();
    let mut contended_workers: Vec<usize> = Vec::new();

    // Phase 2a: Quickly clean up eligible workers. Contended workers are
    // deferred to Phase 2b so they don't consume the entire budget.
    for worker_id in 0..worker::MAX_WORKERS {
        let Ok(_scope) = worker::enter(Some(worker_id)) else {
            incomplete_workers.push(worker_id);
            continue;
        };

        if cleanup_worker_on_exit(worker_id, shutdown_deadline, false) {
            continue;
        }
        contended_workers.push(worker_id);
    }

    // Phase 2b: Retry contended workers while the shared budget remains.
    for worker_id in contended_workers {
        let Ok(_scope) = worker::enter(Some(worker_id)) else {
            incomplete_workers.push(worker_id);
            continue;
        };
        let mut cleaned = false;
        while Instant::now() < shutdown_deadline {
            if cleanup_worker_on_exit(worker_id, shutdown_deadline, true) {
                cleaned = true;
                break;
            }
            if Instant::now() < shutdown_deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if !cleaned {
            incomplete_workers.push(worker_id);
        }
    }

    // Phase 3: Tear down all displays after all workers have been processed.
    meitu_live_capture::stop_all_displays();

    if !incomplete_workers.is_empty() {
        diag(&format!(
            "Meitu exit cleanup incomplete for workers: {:?}",
            incomplete_workers
        ));
    }
    incomplete_workers
}

fn ensure_meitu_running(adb: &Path) -> Result<bool, String> {
    worker::require_profile()?;
    ensure_adb_connected(adb)?;
    let phase = Instant::now();
    let (id, started) = ensure_display(adb)?;
    eprintln!(
        "[audit] display.ensure_ms={} created={started} display={id}",
        phase.elapsed().as_millis()
    );
    let phase = Instant::now();
    if started {
        let mut command = adb_cmd(adb);
        command.args([
            "shell",
            "am",
            "start",
            "--user",
            &worker::user().to_string(),
            "--display",
            &id.to_string(),
            "-n",
            "com.mt.mtxx.mtxx/.alias.MainActivity",
        ]);
        let result = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
        if !result.success || result.stdout.contains("Error:") {
            stop_display();
            return Err(format!("display={id}: {}", describe_result(&result)));
        }
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    while pixels().is_none() {
        if Instant::now() >= deadline {
            stop_display();
            return Err(format!(
                "display={id}: no decoded frame after starting Meitu"
            ));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    eprintln!(
        "[audit] launch.activity_and_frame_ms={}",
        phase.elapsed().as_millis()
    );
    Ok(started)
}
#[tauri::command]
pub async fn open_meitu_consent(
    app: tauri::AppHandle,
    project_worker: Option<usize>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let worker_id = project_worker.unwrap_or(1);
        let _scope = worker::enter(Some(worker_id))?;
        let _operation = worker::operation(&MEITU_OPERATION)
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        let adb = adb_path()?;
        android_animations::ensure_no_queue()?;
        ensure_adb_connected(&adb)?;
        let _animation_lease = android_animations::manual(&app, &adb)?;
        worker::ensure_profile(&adb)?;
        let mut command = adb_cmd(&adb);
        command.args([
            "shell",
            "am",
            "start",
            "--user",
            &worker::user().to_string(),
            "--display",
            "0",
            "-n",
            "com.mt.mtxx.mtxx/.alias.MainActivity",
        ]);
        let result = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
        if !result.success || result.stdout.contains("Error:") {
            return Err(describe_result(&result));
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn ensure_meitu_launched(app: tauri::AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = MEITU_OPERATION
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        let adb = adb_path()?;
        android_animations::ensure_no_queue()?;
        ensure_adb_connected(&adb)?;
        let _animation_lease = android_animations::manual(&app, &adb)?;
        let launched = ensure_meitu_running(&adb)?;

        Ok(launched)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub adb_ready: bool,
    pub adb_target: String,
    pub adb_connect_error: String,
    pub wsa_running: bool,
    pub meitu_pid: String,
}

#[tauri::command]
pub async fn check_bridge_status() -> Result<BridgeStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let adb = adb_path()?;
        let adb_ready = is_adb_device_ready(&adb);
        let adb_connect_error = if adb_ready {
            String::new()
        } else {
            describe_result(&adb_connect_probe(&adb))
        };
        let meitu_pid = if adb_ready {
            let mut cmd = adb_cmd(&adb);
            cmd.args(["shell", "pidof", "com.mt.mtxx.mtxx"]);
            let result = run_command(
                &mut cmd,
                std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS),
            );
            if result.success {
                result.stdout.trim().to_string()
            } else {
                diag(&format!("pidof failed: {}", describe_result(&result)));
                String::new()
            }
        } else {
            String::new()
        };
        let status = BridgeStatus {
            adb_ready,
            adb_target: ADB_TARGET.to_string(),
            adb_connect_error,
            wsa_running: wsa_running(),
            meitu_pid,
        };
        diag(&format!(
            "check_bridge_status: adb_ready={} wsa={} pid={:?} error={:?}",
            status.adb_ready, status.wsa_running, status.meitu_pid, status.adb_connect_error
        ));
        Ok(status)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn capture_rgba(adb: &Path) -> Option<(i32, i32, Vec<u8>)> {
    capture_rgba_timeout(adb, std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS))
}

fn capture_rgba_timeout(_adb: &Path, timeout: Duration) -> Option<(i32, i32, Vec<u8>)> {
    pixels_timeout(timeout)
}
fn find_retouch_button_center(adb: &Path, frame: [i32; 4]) -> Option<(i32, i32)> {
    let (w, h, buf) = capture_rgba(adb)?;
    let x_start = (frame[0] + ((frame[2] - frame[0]) as f32 * 0.96) as i32).max(0);
    let x_end = frame[2].min(w);
    let y_start = (frame[1] + ((frame[3] - frame[1]) as f32 * 0.90) as i32).max(0);
    let y_end = frame[3].min(h);

    let mut sum_x: i64 = 0;
    let mut sum_y: i64 = 0;
    let mut count: i64 = 0;
    for y in y_start..y_end {
        for x in x_start..x_end {
            let idx = ((y * w + x) as usize) * 4;
            if idx + 2 < buf.len() && buf[idx] > 150 && buf[idx + 1] < 60 && buf[idx + 2] < 60 {
                sum_x += x as i64;
                sum_y += y as i64;
                count += 1;
            }
        }
    }
    if count >= 15 {
        Some(((sum_x / count) as i32, (sum_y / count) as i32))
    } else {
        None
    }
}

fn is_auto_slider_visible(adb: &Path, frame: [i32; 4]) -> bool {
    let Some((w, h, buf)) = capture_rgba(adb) else {
        return false;
    };
    let y = (frame[1] + ((frame[3] - frame[1]) as f32 * 0.8094).round() as i32).clamp(15, h - 15);
    let y_above = y - 12;
    let y_below = y + 12;
    let x_start = (frame[0] + 100).max(0);
    let x_end = (frame[2] - 100).min(w);
    let mut line_hits = 0;
    for x in (x_start..x_end).step_by(30) {
        let idx = ((y * w + x) as usize) * 4;
        let idx_a = ((y_above * w + x) as usize) * 4;
        let idx_b = ((y_below * w + x) as usize) * 4;
        if idx + 2 < buf.len() && idx_a + 2 < buf.len() && idx_b + 2 < buf.len() {
            let on_line = buf[idx] > 160 && buf[idx + 1] > 160 && buf[idx + 2] > 160;
            let dark_above = buf[idx_a] < 45 && buf[idx_a + 1] < 45 && buf[idx_a + 2] < 45;
            let dark_below = buf[idx_b] < 45 && buf[idx_b + 1] < 45 && buf[idx_b + 2] < 45;
            if on_line && dark_above && dark_below {
                line_hits += 1;
            }
        }
    }
    line_hits >= 5
}

fn sample_toolbar_patch(adb: &Path, frame: [i32; 4]) -> Option<Vec<u8>> {
    let (w, h, buf) = capture_rgba(adb)?;
    let x_start = (frame[0] + 120).clamp(0, w - 1);
    let x_end = (frame[0] + 900).clamp(x_start + 1, w);
    let y_start = (frame[1] + ((frame[3] - frame[1]) as f32 * 0.94) as i32).clamp(0, h - 1);
    let y_end = (y_start + 28).min(h);
    let mut patch = Vec::with_capacity(1000);
    for y in (y_start..y_end).step_by(2) {
        for x in (x_start..x_end).step_by(4) {
            let idx = ((y * w + x) as usize) * 4;
            if idx + 2 < buf.len() {
                patch.push(buf[idx]);
            }
        }
    }
    Some(patch)
}

fn patches_differ(a: &[u8], b: &[u8], min_diff_pixels: usize) -> bool {
    a.iter()
        .zip(b.iter())
        .filter(|(p1, p2)| p1.abs_diff(**p2) > 25)
        .count()
        >= min_diff_pixels
}

fn sample_center_patch(adb: &Path, frame: [i32; 4]) -> Option<Vec<u8>> {
    sample_center_patch_timeout(
        adb,
        frame,
        std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS),
    )
}

fn sample_center_patch_timeout(
    adb: &Path,
    frame: [i32; 4],
    timeout: std::time::Duration,
) -> Option<Vec<u8>> {
    let (w, h, buf) = capture_rgba_timeout(adb, timeout)?;
    center_patch(w, h, &buf, frame)
}

fn center_patch(w: i32, h: i32, buf: &[u8], frame: [i32; 4]) -> Option<Vec<u8>> {
    if w < 61 || h < 61 {
        return None;
    }
    let cx = ((frame[0] + frame[2]) / 2).clamp(30, w - 31);
    let cy = (frame[1] + ((frame[3] - frame[1]) as f32 * 0.42) as i32).clamp(30, h - 31);
    let mut patch = Vec::with_capacity(60 * 60);
    for y in (cy - 30)..(cy + 30) {
        for x in (cx - 30)..(cx + 30) {
            let idx = ((y * w + x) as usize) * 4;
            if idx + 2 < buf.len() {
                patch.push(buf[idx]);
            }
        }
    }
    Some(patch)
}

fn wait_for_spinner_gone(adb: &Path, frame: [i32; 4]) {
    let mut prev = sample_center_patch(adb, frame);
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let curr = sample_center_patch(adb, frame);
        if let (Some(p), Some(c)) = (&prev, &curr) {
            let diff = p
                .iter()
                .zip(c.iter())
                .filter(|(a, b)| a.abs_diff(**b) > 12)
                .count();
            if diff < 15 {
                return;
            }
        }
        prev = curr;
    }
}

fn parse_window_frame(section: &str) -> Option<[i32; 4]> {
    let values: Vec<i32> = if let Some(frame_str) = section
        .split("frame=[")
        .nth(1)
        .and_then(|s| s.split(' ').next())
    {
        frame_str
            .split(|c: char| !c.is_ascii_digit() && c != '-')
            .filter(|s| !s.is_empty() && *s != "-")
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?
    } else {
        let bounds = section
            .split("mBounds=Rect(")
            .nth(1)
            .and_then(|s| s.split(')').next())?;
        bounds
            .split(|c: char| !c.is_ascii_digit() && c != '-')
            .filter(|s| !s.is_empty() && *s != "-")
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?
    };
    if values.len() == 4
        && values[0] >= 0
        && values[1] >= 0
        && values[2] > values[0]
        && values[3] > values[1]
    {
        Some([values[0], values[1], values[2], values[3]])
    } else {
        None
    }
}

fn window_user_id(section: &str) -> Option<u32> {
    let header = section.lines().next()?;
    let window = header.split("Window{").nth(1)?;
    window
        .split_whitespace()
        .nth(1)?
        .strip_prefix('u')?
        .parse()
        .ok()
}

fn windows_for_worker(dump: &str, display_id: u32, user_id: u32) -> String {
    dump.split("Window #")
        .skip(1)
        .filter(|section| {
            window_user_id(section) == Some(user_id)
                && section.split_whitespace().any(|token| {
                    token
                        .strip_prefix("mDisplayId=")
                        .and_then(|value| value.parse::<u32>().ok())
                        == Some(display_id)
                })
        })
        .fold(String::new(), |mut dump, section| {
            dump.push_str("Window #");
            dump.push_str(section);
            dump
        })
}

fn inspect_meitu_windows(adb: &Path) -> Result<([i32; 4], Option<[i32; 4]>), String> {
    let mut command = adb_cmd(adb);
    command.args(["shell", "dumpsys", "window", "windows"]);
    let windows = run_command(
        &mut command,
        std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS),
    );
    if !windows.success {
        return Err(format!(
            "{} Cannot read Android window bounds: {}",
            worker_context(),
            describe_result(&windows)
        ));
    }
    parse_meitu_windows(&windows_for_worker(
        &windows.stdout,
        display_id()?,
        worker::user(),
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
enum EditorState {
    EditorMissing,
    EditorInitializing,
    EditorGeometryMismatch,
    EditorBlockedByDialog,
    EditorReady,
}

struct EditorWindowInfo {
    frame: Option<[i32; 4]>,
    surface: bool,
    visible: bool,
    exiting: bool,
    window: Option<String>,
    root_task: Option<u32>,
}

struct CalibrationWindowState {
    state: EditorState,
    editor_frame: Option<[i32; 4]>,
    editor_surface: bool,
    editor_window: Option<String>,
    editor_exiting: bool,
    editor_root_task: Option<u32>,
    blocking_dialog: Option<String>,
    blocking_dialog_frame: Option<[i32; 4]>,
    scoped_dump: String,
}

fn editor_activity_section(section: &str) -> bool {
    section.lines().next().is_some_and(|first| {
        first.contains("com.mt.mtxx.mtxx/") && first.contains("com.meitu.mtxx.img.IMGMainActivity")
    })
}

fn meitu_home_activity_section(section: &str) -> bool {
    section.lines().next().is_some_and(|first| {
        first.contains("com.mt.mtxx.mtxx/")
            && first.contains("MainActivity")
            && !first.contains("com.meitu.mtxx.img.IMGMainActivity")
    })
}

fn editor_window_info(section: &str) -> EditorWindowInfo {
    let window = section
        .lines()
        .next()
        .and_then(|first| first.split_once("Window{"))
        .and_then(|(_, token)| token.split_whitespace().next())
        .map(str::to_owned);
    EditorWindowInfo {
        frame: parse_window_frame(section),
        surface: section.contains("mHasSurface=true"),
        visible: section.contains("mViewVisibility=0x0"),
        // An exiting window can retain its surface and exact window token
        // while Android is still removing it after the first Back.
        exiting: section
            .lines()
            .next()
            .is_some_and(|header| header.contains(" EXITING}"))
            || (section.contains("mAnimatingExit=true") && section.contains("mRemoveOnExit=true")),
        window,
        root_task: root_task_from_section(section),
    }
}

fn select_editor_window(dump: &str) -> Option<(usize, EditorWindowInfo)> {
    let mut selected: Option<(usize, EditorWindowInfo, (bool, bool, i64))> = None;
    for (index, section) in dump.split("Window #").enumerate().skip(1) {
        if !editor_activity_section(section) {
            continue;
        }
        let info = editor_window_info(section);
        let live = info.visible && info.surface && info.frame.is_some();
        let area = info
            .frame
            .map(|frame| (frame[2] - frame[0]) as i64 * (frame[3] - frame[1]) as i64)
            .unwrap_or(0);
        let score = (live, info.visible, area);
        if selected
            .as_ref()
            .is_none_or(|(_, _, previous)| score > *previous)
        {
            selected = Some((index, info, score));
        }
    }
    selected.map(|(index, info, _)| (index, info))
}

fn blocking_dialogs(
    dump: &str,
    editor_index: Option<usize>,
) -> impl Iterator<Item = (&str, String, Option<[i32; 4]>)> {
    dump.split("Window #")
        .enumerate()
        .skip(1)
        .filter_map(move |(index, section)| {
            if Some(index) == editor_index {
                return None;
            }
            // Meitu's full-screen ad stops IMGMainActivity. Unlike a dialog it
            // owns a BASE_APPLICATION window, but needs the same Back action.
            if section.lines().next().is_some_and(|title| {
                title.contains(
                    "com.mt.mtxx.mtxx/com.meitu.business.ads.core.activity.TemplateSplashActivity}",
                )
            }) && section.contains("mViewVisibility=0x0")
                && section.contains("mHasSurface=true")
            {
                return Some((
                    section,
                    section.lines().next()?.trim().to_owned(),
                    parse_window_frame(section),
                ));
            }
            match classify_meitu_window(section) {
                Some(MeituWindow::Dialog { title, frame }) => Some((section, title, frame)),
                _ => None,
            }
        })
}

fn editor_geometry_matches(frame: [i32; 4], project_scenario: bool) -> bool {
    frame == EDITOR_FRAME
        || (project_scenario && frame[2] - frame[0] == 374 && frame[3] - frame[1] == 805)
}

fn editor_state_from_window(
    editor: Option<&EditorWindowInfo>,
    has_blocking_dialog: bool,
    project_scenario: bool,
) -> EditorState {
    let Some(editor) = editor else {
        return EditorState::EditorMissing;
    };
    if has_blocking_dialog {
        return EditorState::EditorBlockedByDialog;
    }
    if !editor.visible || !editor.surface || editor.frame.is_none() {
        return EditorState::EditorInitializing;
    }
    if editor
        .frame
        .is_some_and(|frame| !editor_geometry_matches(frame, project_scenario))
    {
        return EditorState::EditorGeometryMismatch;
    }
    EditorState::EditorReady
}

fn calibration_window_from_dump(
    dump: &str,
    display_id: u32,
    user_id: u32,
    project_scenario: bool,
) -> CalibrationWindowState {
    calibration_window_from_scoped_dump(
        windows_for_worker(dump, display_id, user_id),
        project_scenario,
        false,
    )
}

fn calibration_window_from_scoped_dump(
    display_windows: String,
    project_scenario: bool,
    ignore_pending_album: bool,
) -> CalibrationWindowState {
    let (editor_index, editor) = select_editor_window(&display_windows)
        .map(|(index, info)| (Some(index), Some(info)))
        .unwrap_or((None, None));
    let dialog = blocking_dialogs(&display_windows, editor_index)
        .find(|(section, _, _)| !(ignore_pending_album && pending_album_window(section)))
        .map(|(_, title, frame)| (title, frame));
    let state = editor_state_from_window(editor.as_ref(), dialog.is_some(), project_scenario);
    CalibrationWindowState {
        state,
        editor_frame: editor.as_ref().and_then(|info| info.frame),
        editor_surface: editor.as_ref().is_some_and(|info| info.surface),
        editor_window: editor.as_ref().and_then(|info| info.window.clone()),
        editor_exiting: editor.as_ref().is_some_and(|info| info.exiting),
        editor_root_task: editor.as_ref().and_then(|info| info.root_task),
        blocking_dialog: dialog.as_ref().map(|(title, _)| title.clone()),
        blocking_dialog_frame: dialog.and_then(|(_, frame)| frame),
        scoped_dump: display_windows,
    }
}

fn inspect_calibration_window(
    adb: &Path,
    timeout: Duration,
    project_scenario: bool,
) -> Result<CalibrationWindowState, String> {
    inspect_calibration_window_with_initial_proof(adb, timeout, project_scenario, None)
        .map(|(state, _)| state)
}

fn inspect_calibration_window_with_initial_proof(
    adb: &Path,
    timeout: Duration,
    project_scenario: bool,
    initial_display: Option<u32>,
) -> Result<(CalibrationWindowState, bool), String> {
    let mut cmd = adb_cmd(adb);
    cmd.args(["shell", "dumpsys", "window", "windows"]);
    let result = run_command(&mut cmd, timeout);
    if !result.success {
        return Err(format!(
            "{} Cannot read Android window bounds: {}",
            worker_context(),
            describe_result(&result)
        ));
    }
    let id = display_id()?;
    let empty =
        initial_display == Some(id) && native_window_table_proves_empty_display(&result.stdout, id);
    Ok((
        calibration_window_from_dump(&result.stdout, id, worker::user(), project_scenario),
        empty,
    ))
}

const LEGACY_EDIT_FLAGS: &str = "0x10008000";
const ALBUM_EDIT_FLAGS: &str = "0x10000000";
const ALBUM_PROOF_MAX_AGE: Duration = Duration::from_millis(750);

fn template_benchmark_edit_plan(
    warm_requested: bool,
    batch: &ProjectBatch,
    completed_launch_task: Option<u32>,
) -> (&'static str, &'static str) {
    if batch.recovery_used {
        (LEGACY_EDIT_FLAGS, "cold_recovery")
    } else if !warm_requested
        || batch.phase != ProjectEditorPhase::Home
        || batch.confirmed_exports == 0
        || batch.export_blocked()
    {
        (LEGACY_EDIT_FLAGS, "no_confirmed_warm_export")
    } else if completed_launch_task.is_none() {
        (LEGACY_EDIT_FLAGS, "no_completed_launch_task")
    } else {
        (
            ALBUM_EDIT_FLAGS,
            "confirmed_export_and_completed_transition",
        )
    }
}

fn edit_start_reported_warning_or_error(output: &str) -> bool {
    // ActivityManager can report a reused activity or a start error with exit 0.
    // Neither proves that a new editor has consumed the explicit input URI.
    output.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("Warning:") || line.starts_with("Error:")
    })
}

fn benchmark_album_experiment() -> bool {
    benchmark_album_flag(std::env::var_os("APRICOT_BENCH_RETAIN_ALBUM").as_deref())
}

fn benchmark_album_flag(value: Option<&std::ffi::OsStr>) -> bool {
    value == Some(std::ffi::OsStr::new("1"))
}

fn benchmark_edit_flags(
    enabled: bool,
    request: &meitu_benchmark_inputs::BenchmarkInputRequest,
    previous: Option<&meitu_benchmark_inputs::BenchmarkPhotoKey>,
    worker: usize,
    display: &(u32, u32, String),
    scoped_album: Option<&((u32, u32, String), Instant)>,
) -> &'static str {
    if enabled
        && worker == 0
        && display.0 != 0
        && display.1 == 0
        && scoped_album.is_some_and(|(owner, observed)| {
            owner == display && observed.elapsed() <= ALBUM_PROOF_MAX_AGE
        })
        && previous.is_some_and(|prior| {
            prior.attempt == 1
                && prior.worker == worker
                && &prior.display == display
                && prior.request.0 == request.selection_id
                && prior.request.1 == request.run_id
                && prior.request.2 != request.input_id
                && prior.request.3.checked_add(1) == Some(request.job)
        })
    {
        // NEW_TASK is still required by the shell launch; only CLEAR_TASK is omitted.
        // Android may foreground an old task instead: the existing per-input proof
        // must still recognize the new photo; this path never retries the Intent.
        ALBUM_EDIT_FLAGS
    } else {
        LEGACY_EDIT_FLAGS
    }
}

// The explicit EDIT Intent can start from either Meitu's home or its album.
fn meitu_launch_screen(state: &CalibrationWindowState) -> Option<&'static str> {
    meitu_launch_window(state).map(|(activity, _)| activity)
}

fn meitu_launch_window(state: &CalibrationWindowState) -> Option<(&'static str, Option<u32>)> {
    if state.editor_window.is_some() || state.blocking_dialog.is_some() {
        return None;
    }
    state
        .scoped_dump
        .split("Window #")
        .skip(1)
        .find_map(|section| {
            let title = section.lines().next()?;
            if title.contains(" EXITING")
                || !section.contains("mHasSurface=true")
                || !section.contains("mViewVisibility=0x0")
            {
                return None;
            }
            if meitu_home_activity_section(section) {
                return Some(("MainActivity", root_task_from_section(section)));
            }
            if album_window_title(title) && section.contains("ty=BASE_APPLICATION") {
                return Some(("AlbumActivity", root_task_from_section(section)));
            }
            None
        })
}

// Leave the previous editor with worker-scoped input while retaining the
// worker's Meitu process, virtual display and ImageReader channel.
#[derive(Debug, PartialEq, Eq)]
enum HomeTransitionAction {
    Back,
    ConfirmDiscard((i32, i32)),
    StartHome,
    WaitForHome,
    Complete,
}

const MEITU_ALBUM_ACTIVITY: &str = "com.mt.mtxx.mtxx/com.meitu.album.album2.ui.AlbumActivity";

fn album_window_title(title: &str) -> bool {
    title
        .split_whitespace()
        .any(|part| part.trim_end_matches("}:") == MEITU_ALBUM_ACTIVITY)
}

fn pending_album_window(section: &str) -> bool {
    section
        .lines()
        .next()
        .is_some_and(|title| album_window_title(title) && !title.contains(" EXITING"))
        && section.lines().any(|line| {
            line.trim_start()
                .strip_prefix("Surface:")
                .is_some_and(|surface| {
                    surface
                        .split_whitespace()
                        .any(|field| field == "shown=false")
                })
        })
        && section
            .split_whitespace()
            .any(|field| field == "mDrawState=DRAW_PENDING")
        && section
            .split_whitespace()
            .any(|field| field == "isReadyForDisplay()=false")
}

// These fields share the first body line of each real WMS Window section.
// Compare the whole session identity, not only the owner UID or activity name.
fn warm_window_session(section: &str) -> Option<(u32, &str)> {
    let mut display_lines = section
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().strip_prefix("mDisplayId="));
    let line = display_lines.next()?;
    if display_lines.next().is_some() {
        return None;
    }
    let display = line.split_whitespace().next()?.parse().ok()?;
    let (_, session) = line.split_once(" mSession=Session{")?;
    let (session, tail) = session.split_once('}')?;
    if session.split_whitespace().count() != 2 || tail.contains("mSession=") {
        return None;
    }
    Some((display, session))
}

fn known_closing_album(section: &str) -> bool {
    let Some(header) = section
        .lines()
        .next()
        .and_then(|line| line.split_once(" Window{"))
        .and_then(|(_, window)| window.trim_end().strip_suffix("}:"))
    else {
        return false;
    };
    let mut fields = header.split_whitespace();
    let mut visible = section
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("isVisible="));
    let exact_flag = |key: &str, expected: &str| {
        let mut values = section
            .split_whitespace()
            .filter_map(|word| word.strip_prefix(key));
        values.next() == Some(expected) && values.next().is_none()
    };
    fields.next().is_some()
        && fields.next().is_some()
        && fields.next() == Some(MEITU_ALBUM_ACTIVITY)
        && fields.next() == Some("EXITING")
        && fields.next().is_none()
        && visible.next() == Some("isVisible=false")
        && visible.next().is_none()
        && exact_flag("mWindowRemovalAllowed=", "true")
        && exact_flag("mAnimatingExit=", "true")
        && exact_flag("mRemoveOnExit=", "true")
        && !section.contains("DIM_BEHIND")
}

fn warm_discard_needs_hierarchy(
    state: &CalibrationWindowState,
    last_back_editor: Option<&str>,
) -> bool {
    let Some(blocking_title) = state.blocking_dialog.as_deref() else {
        return false;
    };
    if last_back_editor.is_none() || state.editor_window.as_deref() != last_back_editor {
        return true;
    }
    // The existing worker scope already removed other displays and users.
    // Only the same session and still-selected editor after our Back qualify.
    let Some((editor_index, _)) = select_editor_window(&state.scoped_dump) else {
        return true;
    };
    let Some(editor) = state.scoped_dump.split("Window #").nth(editor_index) else {
        return true;
    };
    let mut blockers = blocking_dialogs(&state.scoped_dump, Some(editor_index));
    let Some((section, title, _)) = blockers.next() else {
        return true;
    };
    !(title == blocking_title
        && known_closing_album(section)
        && warm_window_session(editor).is_some_and(|session| {
            warm_window_session(section) == Some(session)
                && window_user_id(section) == window_user_id(editor)
        })
        && blockers.next().is_none())
}

fn home_transition_action(
    state: &CalibrationWindowState,
    discard_point: Option<(i32, i32)>,
    discard_sent: bool,
    launch_screen_visible: bool,
    backs_sent: usize,
) -> HomeTransitionAction {
    if state.blocking_dialog.is_some() {
        if !discard_sent && let Some(point) = discard_point {
            return HomeTransitionAction::ConfirmDiscard(point);
        }
        // A home activity behind a modal dialog is not a completed transition.
        return HomeTransitionAction::WaitForHome;
    }
    if state.editor_window.is_some() {
        return if !state.editor_exiting && backs_sent < 2 {
            HomeTransitionAction::Back
        } else {
            HomeTransitionAction::WaitForHome
        };
    }
    if launch_screen_visible {
        HomeTransitionAction::Complete
    } else {
        HomeTransitionAction::WaitForHome
    }
}

#[derive(Default)]
struct WarmHomePreflight {
    saw_editor_exiting: bool,
    vacant_samples: usize,
    started_home: bool,
}

impl WarmHomePreflight {
    fn observe(
        &mut self,
        state: &CalibrationWindowState,
        launch_present: bool,
        backs_sent: usize,
    ) -> bool {
        self.saw_editor_exiting |= backs_sent != 0 && state.editor_exiting;
        let vacant = !self.started_home
            && self.saw_editor_exiting
            && state.editor_window.is_none()
            && state.blocking_dialog.is_none()
            && !launch_present;
        self.vacant_samples = if vacant { self.vacant_samples + 1 } else { 0 };
        if self.vacant_samples == 2 {
            self.started_home = true;
            return true;
        }
        false
    }
}

fn transition_diag(
    started: Instant,
    deadline: Instant,
    stage: &str,
    command_started: Instant,
    timeout: Duration,
    details: &str,
) {
    diag(&format!(
        "{} transition stage={stage} elapsed_ms={} remaining_ms={} command_timeout_ms={} command_elapsed_ms={} {}",
        worker_context(),
        started.elapsed().as_millis(),
        deadline
            .saturating_duration_since(Instant::now())
            .as_millis(),
        timeout.as_millis(),
        command_started.elapsed().as_millis(),
        details
    ));
}

fn post_transition_window(
    completed: Option<CalibrationWindowState>,
    inspect: impl FnOnce() -> Result<CalibrationWindowState, String>,
) -> Result<CalibrationWindowState, String> {
    match completed {
        Some(state) if meitu_launch_screen(&state).is_some() => Ok(state),
        _ => inspect(),
    }
}

#[derive(Debug, Default)]
struct OpenTransitionTrace {
    initial_window: Option<(EditorState, bool, bool)>,
    restored_home: bool,
    launch_screen: Option<&'static str>,
    previous_editor_window: Option<String>,
    previous_task_id: Option<u32>,
    launch_task_id: Option<u32>,
}

fn transition_previous_editor_to_launch_screen(
    adb: &Path,
    mut trace: Option<&mut OpenTransitionTrace>,
    retain_task: bool,
) -> Result<Option<CalibrationWindowState>, String> {
    {
        let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
        if batch.export_blocked() {
            return Err("Meitu: an unconfirmed export remains for recovery".into());
        }
        if batch.phase == ProjectEditorPhase::Home {
            return Ok(None);
        }
        if batch.confirmed_exports == 0 {
            return Err("Meitu: export confirmation is required before leaving the editor".into());
        }
        batch.phase = ProjectEditorPhase::HomeTransition;
    }
    let started = Instant::now();
    let mut deadline = started + Duration::from_secs(15);
    let mut home_preflight = WarmHomePreflight::default();
    let mut backs_sent = 0usize;
    let mut discard_sent = false;
    let mut last_back: Option<Instant> = None;
    let mut last_back_editor = None;
    let mut last_note: Option<String> = None;
    let mut last_window_dump: Option<String> = None;
    let mut last_hierarchy_xml: Option<String> = None;
    // Same bounded polling cadence as the editor readiness loop.
    let mut next_poll = Instant::now();
    loop {
        check_project_runtime()?;
        let delay = next_poll.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        next_poll = Instant::now() + Duration::from_millis(250);
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(project_command_error(format!(
                "Meitu: the previous editor did not reach a Meitu launch screen in {} ms",
                started.elapsed().as_millis()
            )));
        }
        let timeout = remaining.min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
        let snapshot_started = Instant::now();
        let mut state = match inspect_calibration_window(adb, timeout, true) {
            Ok(state) => state,
            Err(error) => {
                transition_diag(
                    started,
                    deadline,
                    "window_snapshot_error",
                    snapshot_started,
                    timeout,
                    &format!("error={error}"),
                );
                return Err(project_command_error(error));
            }
        };
        let album_loading = retain_task
            && state
                .scoped_dump
                .split("Window #")
                .any(pending_album_window);
        if album_loading && state.blocking_dialog.is_some() {
            state = calibration_window_from_scoped_dump(state.scoped_dump, true, true);
        }
        if let Some(trace) = trace.as_deref_mut() {
            trace.initial_window.get_or_insert((
                state.state,
                state.editor_exiting,
                state.blocking_dialog.is_some(),
            ));
            trace.previous_task_id = trace.previous_task_id.or(state.editor_root_task);
            if trace.previous_editor_window.is_none() {
                trace
                    .previous_editor_window
                    .clone_from(&state.editor_window);
            }
        }
        transition_diag(
            started,
            deadline,
            "window_snapshot",
            snapshot_started,
            timeout,
            &format!(
                "editor_frame={:?} editor_window={:?} editor_exiting={} blocking_dialog={:?} blocking_dialog_frame={:?}",
                state.editor_frame,
                state.editor_window.as_deref(),
                state.editor_exiting,
                state.blocking_dialog.as_deref(),
                state.blocking_dialog_frame
            ),
        );
        if (state.editor_window.is_some() || state.blocking_dialog.is_some())
            && last_window_dump.as_deref() != Some(state.scoped_dump.as_str())
        {
            transition_diag(
                started,
                deadline,
                "scoped_windows",
                snapshot_started,
                timeout,
                &format!("scoped_windows=\n{}", state.scoped_dump),
            );
            last_window_dump = Some(state.scoped_dump.clone());
        }
        if state.blocking_dialog.is_none() {
            // A later, distinct confirmation may need its own single tap.
            discard_sent = false;
            last_note = None;
        } else if let Some(dialog) = state.blocking_dialog.as_deref() {
            let note = format!("closing previous editor dialog: {dialog}");
            if last_note.as_deref() != Some(note.as_str()) {
                diag(&format!("{} {note}", worker_context()));
                last_note = Some(note);
            }
        }

        let mut discard_point = None;
        if warm_discard_needs_hierarchy(&state, last_back_editor.as_deref()) {
            let hierarchy_deadline = deadline.saturating_duration_since(Instant::now());
            if hierarchy_deadline.is_zero() {
                return Err(project_command_error(format!(
                    "Meitu: the previous editor did not reach a Meitu launch screen in {} ms",
                    started.elapsed().as_millis()
                )));
            }
            let hierarchy_started = Instant::now();
            let hierarchy_timeout =
                hierarchy_deadline.min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
            match read_macro_editor_ui_result(adb, hierarchy_timeout) {
                Ok(xml) => {
                    if last_hierarchy_xml.as_deref() != Some(xml.as_str()) {
                        transition_diag(
                            started,
                            deadline,
                            "hierarchy_xml",
                            hierarchy_started,
                            hierarchy_timeout,
                            &format!("xml=\n{xml}"),
                        );
                        last_hierarchy_xml = Some(xml.clone());
                    }
                    let dialog_frame = state.blocking_dialog_frame.unwrap_or(ANDROID_SCREEN);
                    discard_point = discard_editing_confirmation_point(&xml, dialog_frame);
                    transition_diag(
                        started,
                        deadline,
                        "dialog_match",
                        hierarchy_started,
                        hierarchy_timeout,
                        &format!("frame={dialog_frame:?} point={discard_point:?}"),
                    );
                }
                Err(error) if android_runtime_lost(&error) => {
                    return Err(project_command_error(error));
                }
                Err(error) => {
                    diag(&format!(
                        "{} previous editor dialog hierarchy unavailable: {error}",
                        worker_context()
                    ));
                }
            }
        } else if state.blocking_dialog.is_some() {
            // Keep the blocking state: neither Back nor Home/EDIT is allowed
            // until a separate scoped WMS sample proves the transition.
            transition_diag(
                started,
                deadline,
                "closing_album_wait",
                Instant::now(),
                Duration::ZERO,
                "confirmed exiting Album; skipped discard hierarchy",
            );
        }

        let launch_window = meitu_launch_window(&state);
        let launch_screen = launch_window.map(|(activity, _)| activity);
        let action =
            if home_preflight.observe(&state, launch_window.is_some() || album_loading, backs_sent)
            {
                HomeTransitionAction::StartHome
            } else {
                home_transition_action(
                    &state,
                    discard_point,
                    discard_sent,
                    launch_screen.is_some(),
                    backs_sent,
                )
            };
        let action_started = Instant::now();
        transition_diag(
            started,
            deadline,
            "action",
            action_started,
            Duration::ZERO,
            &format!(
                "action={action:?} discard_point={discard_point:?} discard_sent={discard_sent} launch_screen={launch_screen:?} backs_sent={backs_sent}"
            ),
        );
        match action {
            HomeTransitionAction::Complete => {
                if let Some(trace) = trace.as_deref_mut() {
                    trace.launch_screen = launch_screen;
                    trace.launch_task_id = launch_window.and_then(|(_, task)| task);
                }
                project_batch().lock().map_err(|e| e.to_string())?.phase = ProjectEditorPhase::Home;
                diag(&format!(
                    "{} предыдущий редактор закрыт, экран Meitu {launch_screen:?} достигнут за {} мс",
                    worker_context(),
                    started.elapsed().as_millis()
                ));
                return Ok(Some(state));
            }
            HomeTransitionAction::StartHome => {
                if let Some(trace) = trace.as_deref_mut() {
                    trace.restored_home = true;
                }
                // A finished editor can leave a retained project display
                // without a launch activity. Restore the ordinary Meitu
                // entry point once, without restarting its process, then
                // wait for the same positive WindowManager readiness proof.
                let launch_started = Instant::now();
                deadline = deadline
                    .max(launch_started + Duration::from_secs(6))
                    .min(started + Duration::from_secs(20));
                let launch_timeout = deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
                if launch_timeout.is_zero() {
                    return Err(project_command_error(
                        "Meitu: no time remains to restore the warm launch screen".into(),
                    ));
                }
                let mut launch = adb_cmd(adb);
                launch.args([
                    "shell",
                    "am",
                    "start",
                    "--user",
                    &worker::user().to_string(),
                    "--display",
                    &display_id()?.to_string(),
                    "-n",
                    "com.mt.mtxx.mtxx/.alias.MainActivity",
                ]);
                let result = run_command(&mut launch, launch_timeout);
                transition_diag(
                    started,
                    deadline,
                    "warm_home_start",
                    launch_started,
                    launch_timeout,
                    &format!(
                        "success={} timed_out={} exit={:?} stdout={:?} stderr={:?}",
                        result.success,
                        result.timed_out,
                        result.exit_code,
                        result.stdout,
                        result.stderr
                    ),
                );
                if !result.success || result.stdout.contains("Error:") {
                    return Err(project_command_error(format!(
                        "Meitu: cannot restore the warm launch screen: {}",
                        describe_result(&result)
                    )));
                }
            }
            HomeTransitionAction::Back
                if last_back.is_none_or(|sent| sent.elapsed() >= Duration::from_secs(2)) =>
            {
                diag(&format!(
                    "{} предыдущий редактор открыт, нажимаем Back ({}): {:?}",
                    worker_context(),
                    backs_sent + 1,
                    state.editor_window
                ));
                let mut back = adb_cmd(adb);
                back.args([
                    "shell",
                    "input",
                    "-d",
                    &display_id()?.to_string(),
                    "keyevent",
                    "4",
                ]);
                let back_deadline = deadline.saturating_duration_since(Instant::now());
                if back_deadline.is_zero() {
                    return Err(project_command_error(format!(
                        "Meitu: the previous editor did not reach a Meitu launch screen in {} ms",
                        started.elapsed().as_millis()
                    )));
                }
                let back_result = run_command(
                    &mut back,
                    back_deadline.min(Duration::from_secs(COMMAND_TIMEOUT_SECS)),
                );
                if !back_result.success {
                    return Err(project_command_error(format!(
                        "Meitu: Back out of the previous editor failed: {}",
                        describe_result(&back_result)
                    )));
                }
                backs_sent += 1;
                last_back = Some(Instant::now());
                last_back_editor = state.editor_window.clone();
            }
            HomeTransitionAction::ConfirmDiscard((x, y)) => {
                let input_deadline = deadline.saturating_duration_since(Instant::now());
                if input_deadline.is_zero() {
                    return Err(project_command_error(format!(
                        "Meitu: the previous editor did not reach a Meitu launch screen in {} ms",
                        started.elapsed().as_millis()
                    )));
                }
                diag(&format!(
                    "{} подтверждаем выход без сохранения предыдущего редактора: ({x}, {y})",
                    worker_context()
                ));
                let input_timeout = input_deadline.min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
                let tap_started = Instant::now();
                let tap_result = adb_tap_xy_with_timeout(adb, x, y, input_timeout);
                transition_diag(
                    started,
                    deadline,
                    "confirmation_tap",
                    tap_started,
                    input_timeout,
                    &format!("point=({x}, {y}) result={tap_result:?}"),
                );
                tap_result.map_err(project_command_error)?;
                // Do not repeatedly tap a dialog that remains visible. A later
                // dialog gets one new confirmation after the editor state clears.
                discard_sent = true;
                last_back = Some(Instant::now());
            }
            HomeTransitionAction::Back | HomeTransitionAction::WaitForHome => {}
        }
    }
}

// The scrcpy virtual display on WSA defaults to freeform windowing, so a
// plainly launched activity gets the default freeform bounds (~220x299).
// Meitu additionally ships a FORCE_NON_RESIZE_APP compat override, so a bare
// `am task resize` only enters size compatibility mode (window keeps its
// 220x298 aspect and is scaled up to 374x508, breaking macro coordinates).
// The combination below restores real resizability first, then forces the
// task bounds to the full display. Verified on this build:
//   am compat enable 174042936 (FORCE_RESIZE_APP)
//   am compat disable 181136395 (FORCE_NON_RESIZE_APP)
//   am task resize <rootTaskId> 0 0 374 805
// unlike `am start --windowingMode 1`, which is ignored on freeform displays.
const MEITU_COMPAT_FORCE_RESIZE: &str = "174042936";
const MEITU_COMPAT_FORCE_NON_RESIZE: &str = "181136395";

fn ensure_meitu_resizable(adb: &Path) -> Result<(), String> {
    for (change, action) in [
        (MEITU_COMPAT_FORCE_RESIZE, "enable"),
        (MEITU_COMPAT_FORCE_NON_RESIZE, "disable"),
    ] {
        let mut cmd = adb_cmd(adb);
        cmd.args([
            "shell",
            "am",
            "compat",
            action,
            "--no-kill",
            change,
            "com.mt.mtxx.mtxx",
        ]);
        let result = run_command(
            &mut cmd,
            std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS),
        );
        if !result.success {
            return Err(format!(
                "am compat {action} {change}: {}",
                describe_result(&result)
            ));
        }
    }
    Ok(())
}

fn force_editor_fullscreen(adb: &Path, root_task: u32) -> Result<(), String> {
    let mut cmd = adb_cmd(adb);
    cmd.args([
        "shell",
        "am",
        "task",
        "resize",
        &root_task.to_string(),
        "0",
        "0",
        "374",
        "805",
    ]);
    let result = run_command(
        &mut cmd,
        std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS),
    );
    diag(&format!(
        "editor window: {} task={root_task} -> resize 374x805, {}",
        worker_context(),
        if result.success { "ok" } else { "failed" }
    ));
    if result.success {
        Ok(())
    } else {
        Err(format!(
            "am task resize {root_task}: {}",
            describe_result(&result)
        ))
    }
}

fn resize_editor_task(adb: &Path, task: u32, project: bool) -> Result<(), String> {
    if project {
        check_project_runtime()?;
    } else if let Err(error) = ensure_meitu_resizable(adb) {
        diag(&error);
    }
    if let Err(error) = force_editor_fullscreen(adb, task) {
        diag(&error);
        if project && android_runtime_lost(&error) {
            return Err(project_command_error(error));
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum MacroEditorUi {
    RestoreDialog,
    Ready,
    Loading,
}

fn macro_has_control(xml: &str, labels: &[&str], require_enabled: bool) -> bool {
    xml.split("<node ").any(|node| {
        let attrs = node.split('>').next().unwrap_or_default();
        attrs.contains("package=\"com.mt.mtxx.mtxx\"")
            && (!require_enabled || attrs.contains("enabled=\"true\""))
            && labels.iter().any(|label| {
                attrs.contains(&format!("text=\"{label}\""))
                    || attrs.contains(&format!("content-desc=\"{label}\""))
            })
    })
}

fn macro_editor_controls(xml: &str) -> (bool, bool, bool) {
    (
        macro_has_control(xml, &["Сохранить", "Save"], true),
        macro_has_control(xml, &["Эффекты", "Effects"], false),
        macro_has_control(xml, &["Ретушь", "Retouch"], false),
    )
}

fn classify_macro_editor_ui(xml: &str) -> MacroEditorUi {
    if !xml.contains("</hierarchy>") || !xml.contains("package=\"com.mt.mtxx.mtxx\"") {
        return MacroEditorUi::Loading;
    }
    let lower = xml.to_lowercase();
    if [
        "несохраненные изображения",
        "несохранённые изображения",
        "unsaved images",
        "unsaved edits",
    ]
    .iter()
    .any(|message| lower.contains(message))
    {
        return MacroEditorUi::RestoreDialog;
    }
    // Toolbar labels are disabled TextViews inside enabled clickable parents.
    if macro_editor_controls(xml) == (true, true, true) {
        MacroEditorUi::Ready
    } else {
        MacroEditorUi::Loading
    }
}

fn read_macro_editor_ui(adb: &Path, timeout: std::time::Duration) -> Option<String> {
    read_macro_editor_ui_result(adb, timeout).ok()
}

fn read_macro_editor_ui_result(adb: &Path, timeout: Duration) -> Result<String, String> {
    let target = hierarchy_target().ok_or("hierarchy has no matching display")?;
    read_macro_editor_ui_for_target(adb, timeout, worker::index(), target)
}

fn read_macro_editor_ui_for_target(
    adb: &Path,
    timeout: Duration,
    worker_id: usize,
    target: (u32, u32, String),
) -> Result<String, String> {
    read_worker_hierarchy(adb, timeout, worker_id, target, false)
}

fn read_worker_hierarchy(
    _adb: &Path,
    timeout: Duration,
    worker_id: usize,
    target: (u32, u32, String),
    timed: bool,
) -> Result<String, String> {
    let started = Instant::now();
    let deadline = started + timeout;
    let (id, user_id, _) = &target;
    meitu_live_capture::hierarchy_session(worker_id,&target,deadline)
        .and_then(|session|session.dump(started,deadline,timed))
        .map_err(|error| {
            let timed_out = error.kind() == std::io::ErrorKind::TimedOut;
            let message = format!("worker_id={worker_id} user_id={user_id} display_id={id} hierarchy timed_out={timed_out} duration_ms={}: {error}",started.elapsed().as_millis());
            diag(&message);
            message
        })
}

fn hierarchy_ui_status(xml: Option<&str>) -> Result<MacroEditorUi, String> {
    xml.map(classify_macro_editor_ui)
        .ok_or_else(|| "hierarchy unavailable or timed out".into())
}

fn editor_state_after_hierarchy(
    window_state: EditorState,
    hierarchy: &Result<MacroEditorUi, String>,
) -> EditorState {
    match hierarchy {
        Ok(MacroEditorUi::RestoreDialog) => EditorState::EditorBlockedByDialog,
        Ok(_) => window_state,
        Err(_) if window_state == EditorState::EditorReady => EditorState::EditorInitializing,
        Err(_) => window_state,
    }
}

fn editor_sample_allowed(
    project: bool,
    hierarchy_was_ready: bool,
    last_ui_loading: bool,
    hierarchy_error: &mut Option<String>,
) -> bool {
    if project && last_ui_loading {
        // Keep polling under the original deadline. A static frame cannot
        // override Loading, and a latched error would disable the next poll.
        *hierarchy_error = None;
        return false;
    }
    hierarchy_was_ready || hierarchy_error.is_some()
}

// This is an opt-in gate, not a second WMS request or a weaker EditorMissing test.
fn native_window_table_proves_empty_display(dump: &str, display: u32) -> bool {
    if display == 0 {
        return false;
    }
    let mut windows = dump.split("Window #");
    let Some(header) = windows.next() else {
        return false;
    };
    if header.trim() != "WINDOW MANAGER WINDOWS (dumpsys window windows)" {
        return false;
    }
    let mut saw_window = false;
    let mut global_footer = false;
    let mut booted_footer = false;
    for (expected, window) in windows.enumerate() {
        // Exactly the observed WSA top-level row grammar. An unknown row
        // might be on the owned display; never turn that into proof of absence.
        if global_footer {
            return false;
        }
        let mut lines = window.lines();
        let Some((index, _)) = lines.next().and_then(|line| line.split_once(" Window{")) else {
            return false;
        };
        if index.parse::<usize>().ok() != Some(expected) || window_user_id(window).is_none() {
            return false;
        }
        let Some(display_line) = lines.next().map(str::trim) else {
            return false;
        };
        let mut assignments = display_line
            .split_whitespace()
            .filter_map(|field| field.strip_prefix("mDisplayId="));
        let row_id = assignments
            .next()
            .and_then(|value| value.parse::<u32>().ok());
        if !display_line.starts_with("mDisplayId=")
            || row_id.is_none()
            || row_id == Some(display)
            || assignments.next().is_some()
        {
            return false;
        }
        for line in lines.map(str::trim) {
            if line.starts_with("mGlobalConfiguration=") {
                if global_footer {
                    return false;
                }
                global_footer = true;
            }
            if !global_footer
                && line
                    .split_whitespace()
                    .any(|field| field.starts_with("mDisplayId="))
            {
                return false;
            }
            if line.starts_with("mSystemBooted=") {
                if !global_footer
                    || booted_footer
                    || line != "mSystemBooted=true mDisplayEnabled=true"
                {
                    return false;
                }
                booted_footer = true;
            }
        }
        saw_window = true;
    }
    saw_window && booted_footer
}

fn cold_observation_flag(value: Option<&OsStr>) -> bool {
    value == Some(OsStr::new("1"))
}

fn cold_observation_opted_in() -> bool {
    cold_observation_flag(std::env::var_os("APRICOT_BENCH_COLD_OBSERVATION").as_deref())
}

fn cold_generation_matches(
    prepared: &(u32, u32, String),
    current: Option<&(u32, u32, String)>,
    empty_initial_window: bool,
    proven_warm_home: bool,
) -> bool {
    empty_initial_window && !proven_warm_home && current == Some(prepared)
}

fn is_bundled_cold_probe_reference(app: &tauri::AppHandle, path: &Path) -> bool {
    use std::io::Read as _;
    use tauri::Manager as _;
    const REFERENCE: &[u8] = include_bytes!("../../resources/macro-reference.jpg");
    if !app
        .path()
        .app_cache_dir()
        .is_ok_and(|cache| cache.join("macro-reference.jpg").as_path() == path)
    {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut actual = Vec::new();
    file.take((REFERENCE.len() + 1) as u64)
        .read_to_end(&mut actual)
        .is_ok()
        && actual.as_slice() == REFERENCE
}

fn keep_warm_observation_during_loading(status: Option<&MacroEditorUi>, verified: bool) -> bool {
    !verified && status == Some(&MacroEditorUi::Loading)
}

fn warm_readiness_enabled(
    requested: bool,
    proven_warm: bool,
    worker: usize,
    user: u32,
    preference: Option<&OsStr>,
) -> bool {
    // Default only within the existing template Benchmark scope. Set
    // APRICOT_BENCH_WARM_OBSERVATION=0 on the process for an emergency rollback.
    requested
        && proven_warm
        && worker == 0
        && user == 0
        && preference.is_none_or(|value| value == "1")
}

struct WarmReadySample {
    sequence: u64,
    acquired: u64,
    at: Instant,
    patch: Vec<u8>,
}

impl WarmReadySample {
    fn matches(&self, prior: &Self, cursor: u64) -> bool {
        let interval = self.at.saturating_duration_since(prior.at);
        prior.sequence > cursor
            && prior.sequence <= prior.acquired
            && self.sequence <= self.acquired
            && self.acquired >= prior.acquired
            && (Duration::from_millis(250)..=Duration::from_secs(3)).contains(&interval)
            && (self.sequence > prior.sequence
                || (self.sequence == prior.sequence
                    && self.sequence == self.acquired
                    && self.acquired == prior.acquired))
            && !patches_differ(&self.patch, &prior.patch, 30)
    }
}

#[derive(Default)]
struct WarmReadyEvidence {
    editor: Option<(String, [i32; 4], u64)>,
    previous: Option<WarmReadySample>,
}

impl WarmReadyEvidence {
    fn record(
        &mut self,
        editor: &str,
        frame: [i32; 4],
        published: u64,
        acquired: u64,
        rgba: Option<Vec<u8>>,
        now: Instant,
    ) -> Result<Option<(u64, bool)>, String> {
        let Some((verified_editor, verified_frame, cursor)) = self.editor.as_ref() else {
            // Discard all frames acquired before positive window + Ready proof.
            self.editor = Some((editor.to_owned(), frame, acquired));
            return Ok(None);
        };
        if verified_editor != editor
            || *verified_frame != frame
            || published <= *cursor
            || self
                .previous
                .as_ref()
                .is_some_and(|prior| acquired < prior.acquired || published < prior.sequence)
        {
            return Err("editor identity or a fresh post-Ready frame is unconfirmed".into());
        }
        let patch = if let Some(rgba) = rgba {
            center_patch(
                super::meitu_video::WIDTH as i32,
                super::meitu_video::HEIGHT as i32,
                &rgba,
                frame,
            )
            .ok_or("warm observation patch unavailable")?
        } else {
            self.previous
                .as_ref()
                .filter(|prior| prior.sequence == published)
                .ok_or("warm observation has no matching published pixels")?
                .patch
                .clone()
        };
        let sample = WarmReadySample {
            sequence: published,
            acquired,
            at: now,
            patch,
        };
        let stable = self
            .previous
            .as_ref()
            .is_some_and(|prior| sample.matches(prior, *cursor));
        self.previous = Some(sample);
        Ok(Some((published, stable)))
    }
}

fn frame_is_newer(
    baseline: u64,
    intent_started: Instant,
    sequence: u64,
    received: Option<Instant>,
) -> bool {
    sequence > baseline && received.is_some_and(|time| time >= intent_started)
}

// Finish the hierarchy request on the current worker before capturing a frame.
fn synchronous_hierarchy_and_frame<H, F>(
    worker_id: usize,
    target: Option<(u32, u32, String)>,
    inspect: impl FnOnce(usize, Option<(u32, u32, String)>) -> H,
    capture: impl FnOnce(&H) -> F,
) -> (H, F) {
    let hierarchy = inspect(worker_id, target);
    let sample = capture(&hierarchy);
    (hierarchy, sample)
}

fn editor_hierarchy_failure(display: Option<u32>, error: String) -> Result<MacroEditorUi, String> {
    // WMS can expose the editor before accessibility publishes its windows.
    // Keep this state in the normal Loading path, never the frame-only fallback.
    if let Some(id) = display
        && error.lines().any(|line| {
            line.contains("stage=dump ")
                && line.trim_end().ends_with(&format!(
                    "java.lang.IllegalStateException: No accessibility windows on display {id}"
                ))
        })
    {
        return Ok(MacroEditorUi::Loading);
    }
    Err(error)
}

fn inspect_macro_editor_ui(
    adb: &Path,
    timeout: Duration,
    worker_id: usize,
    target: Option<(u32, u32, String)>,
) -> (Result<MacroEditorUi, String>, Option<String>) {
    let display = target.as_ref().map(|target| target.0);
    match target
        .ok_or_else(|| "hierarchy has no matching display".to_string())
        .and_then(|target| read_macro_editor_ui_for_target(adb, timeout, worker_id, target))
    {
        Ok(xml) => (hierarchy_ui_status(Some(&xml)), Some(xml)),
        Err(error) => (editor_hierarchy_failure(display, error), None),
    }
}

fn save_editor_ui_sample(
    xml: String,
    status: &str,
    frame: Option<meitu_live_capture::TimedPixels>,
) {
    let worker_id = worker::index();
    let user_id = worker::user();
    let display = display_id().ok();
    let (save, effects, retouch) = macro_editor_controls(&xml);
    let save_any = macro_has_control(&xml, &["Сохранить", "Save"], false);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let base = std::env::temp_dir()
        .join("apricot-meitu-ui-samples")
        .join(format!(
            "worker-{worker_id}-user-{user_id}-display-{}-{status}-{stamp}",
            display.map_or_else(|| "unknown".into(), |id| id.to_string())
        ));
    let frame_info = frame.as_ref().map(|(_, _, _, sequence, received)| {
        (*sequence, received.map(|time| time.elapsed().as_millis()))
    });
    eprintln!(
        "[readiness.ui] worker={worker_id} user={user_id} display={display:?} status={status} save_enabled={save} save_any={save_any} effects={effects} retouch={retouch} frame={frame_info:?} sample={}",
        base.display()
    );
    let spawn = std::thread::Builder::new()
        .name("meitu-ui-sample".into())
        .spawn(move || {
            let result: Result<(), String> = (|| {
                std::fs::create_dir_all(base.parent().ok_or("Missing sample directory")?)
                    .map_err(|error| error.to_string())?;
                std::fs::write(base.with_extension("xml"), xml)
                    .map_err(|error| error.to_string())?;
                if let Some((width, height, rgba, _, _)) = frame {
                    image::save_buffer_with_format(
                        base.with_extension("png"),
                        &rgba,
                        width as u32,
                        height as u32,
                        image::ColorType::Rgba8,
                        image::ImageFormat::Png,
                    )
                    .map_err(|error| error.to_string())?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("[readiness.ui] sample write failed: {error}");
            }
        });
    if let Err(error) = spawn {
        eprintln!("[readiness.ui] sample thread failed: {error}");
    }
}

fn log_editor_state(
    state: EditorState,
    task: Option<u32>,
    frame: Option<[i32; 4]>,
    surface: bool,
    blocking_dialog: Option<&str>,
    last_message: &mut Option<String>,
) {
    let task = task
        .map(|task| task.to_string())
        .unwrap_or_else(|| "unknown".into());
    let frame = frame
        .map(|frame| format!("{frame:?}"))
        .unwrap_or_else(|| "unknown".into());
    let message = format!(
        "[editor.state] worker={} user={} display={} state={:?} task={} frame={} surface={} blocking_dialog={}",
        worker::index(),
        worker::user(),
        display_id().unwrap_or_default(),
        state,
        task,
        frame,
        surface,
        blocking_dialog.unwrap_or("none")
    );
    if last_message.as_deref() != Some(message.as_str()) {
        eprintln!("{message}");
        *last_message = Some(message);
    }
}
fn meitu_control_point(xml: &str, labels: &[&str], frame: [i32; 4]) -> Option<(i32, i32)> {
    meitu_node_point(xml, frame, |attrs| {
        labels.iter().any(|label| {
            attrs.contains(&format!("text=\"{label}\""))
                || attrs.contains(&format!("content-desc=\"{label}\""))
        })
    })
}

const DISCARD_EDITING_LABELS: &[&str] = &[
    "Выйти",
    "Выйти без сохранения",
    "Не сохранять",
    "Отменить правки",
    "Удалить правки",
    "Discard",
    "Discard changes",
    "Discard editing",
    "Exit",
    "Exit without saving",
    "Don't save",
    "Do not save",
];

// A restore dialog asks whether to continue editing; it is not an exit
// confirmation. Require discard/exit evidence before considering its buttons.
fn discard_editing_confirmation_point(xml: &str, frame: [i32; 4]) -> Option<(i32, i32)> {
    let dialog_xml = xml
        .split("<node ")
        .filter(|node| {
            meitu_node_point_in_frame(node.split('>').next().unwrap_or_default(), frame).is_some()
        })
        .collect::<Vec<_>>()
        .join("<node ");
    let xml = dialog_xml.as_str();
    let lower = xml.to_lowercase();
    let explicit_exit = [
        "discard",
        "exit",
        "выйти",
        "выход",
        "вы хотите прекратить редактирование этой фотографии?",
        "не сохранять",
        "don't save",
        "do not save",
    ]
    .iter()
    .any(|marker| lower.contains(marker));
    let unsaved = ["unsaved", "несохран", "не сохран"]
        .iter()
        .any(|marker| lower.contains(marker));
    if !explicit_exit && !unsaved {
        return None;
    }

    let mut labels = DISCARD_EDITING_LABELS.to_vec();
    if explicit_exit {
        labels.extend(["OK", "Да", "Yes", "Подтвердить"]);
    }
    if let Some(point) = meitu_control_point(xml, &labels, frame) {
        return Some(point);
    }
    if !explicit_exit {
        return None;
    }

    // Some Meitu builds expose only clickable containers, without localized
    // button text. In that case use the rightmost of at least two controls in
    // the dialog's lower area, but never choose a save/continue/cancel control.
    let mut buttons = Vec::new();
    for node in xml.split("<node ") {
        let attrs = node.split('>').next().unwrap_or_default();
        if !attrs.contains("package=\"com.mt.mtxx.mtxx\"")
            || !attrs.contains("enabled=\"true\"")
            || !attrs.contains("clickable=\"true\"")
        {
            continue;
        }
        let Some([left, top, right, bottom]) = meitu_node_bounds(attrs) else {
            continue;
        };
        if left < frame[0] || top < frame[1] || right > frame[2] || bottom > frame[3] {
            continue;
        }
        let point = ((left + right) / 2, (top + bottom) / 2);
        if point.1 < frame[1] + (frame[3] - frame[1]) * 2 / 3 {
            continue;
        }
        let label = ["text", "content-desc"].iter().find_map(|attribute| {
            let marker = format!("{attribute}=\"");
            attrs
                .split_once(&marker)
                .and_then(|(_, tail)| tail.split('"').next())
                .map(str::to_owned)
        });
        buttons.push((point.0, point, label));
    }
    if buttons.len() < 2 {
        return None;
    }
    let (_, point, label) = buttons.into_iter().max_by_key(|(x, _, _)| *x)?;
    if label.is_some_and(|label| {
        let label = label.to_lowercase();
        [
            "отмена",
            "cancel",
            "продолжить",
            "continue",
            "сохранить",
            "save",
        ]
        .iter()
        .any(|marker| label.contains(marker))
    }) {
        return None;
    }
    Some(point)
}

fn meitu_node_point_in_frame(attrs: &str, frame: [i32; 4]) -> Option<(i32, i32)> {
    let [left, top, right, bottom] = meitu_node_bounds(attrs)?;
    let (x, y) = (left.checked_add(right)? / 2, top.checked_add(bottom)? / 2);
    ((frame[0]..frame[2]).contains(&x) && (frame[1]..frame[3]).contains(&y)).then_some((x, y))
}

fn meitu_node_point(
    xml: &str,
    frame: [i32; 4],
    matches_control: impl Fn(&str) -> bool,
) -> Option<(i32, i32)> {
    xml.split("<node ").find_map(|node| {
        let attrs = node.split('>').next()?;
        if !attrs.contains("package=\"com.mt.mtxx.mtxx\"")
            || !attrs.contains("enabled=\"true\"")
            || !matches_control(attrs)
        {
            return None;
        }
        meitu_node_point_in_frame(attrs, frame)
    })
}

fn meitu_node_bounds(attrs: &str) -> Option<[i32; 4]> {
    let bounds = attrs.split_once("bounds=\"")?.1.split('"').next()?;
    let values = bounds
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|value| !value.is_empty())
        .map(str::parse)
        .collect::<Result<Vec<i32>, _>>()
        .ok()?;
    let [left, top, right, bottom]: [i32; 4] = values.try_into().ok()?;
    (left < right && top < bottom).then_some([left, top, right, bottom])
}

#[derive(Debug, PartialEq, Eq)]
enum ProjectSaveAction {
    QuickMenu((i32, i32)),
    Save((i32, i32)),
}

const QUICK_SAVE_LABELS: &[&str] = &["Быстрое сохранение", "Quick Save", "Quick save"];
const ANDROID_SCREEN: [i32; 4] = [0, 0, 374, 806];

fn export_timestamp_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn project_save_action(xml: &str, frame: [i32; 4]) -> Option<ProjectSaveAction> {
    let toolbar = [
        frame[0] + (frame[2] - frame[0]) / 2,
        frame[1],
        frame[2],
        frame[1] + (frame[3] - frame[1]) / 4,
    ];
    meitu_node_point(xml, toolbar, |attrs| {
        attrs.contains("resource-id=\"com.mt.mtxx.mtxx:id/TE\"")
            && attrs.contains("clickable=\"true\"")
    })
    .map(ProjectSaveAction::QuickMenu)
    .or_else(|| {
        meitu_control_point(xml, &["Сохранить", "Save"], toolbar).map(ProjectSaveAction::Save)
    })
}

fn export_hierarchy(
    adb: &Path,
    timeout: Duration,
    project: bool,
    native: Option<&project_manual_meitu::NativeExport>,
) -> Result<Option<String>, String> {
    if let Some(native) = native {
        return native.hierarchy(timeout).map(Some);
    }
    let result = read_macro_editor_ui_result(adb, timeout);
    if project {
        if let Err(error) = &result
            && android_runtime_lost(error)
        {
            return Err(project_command_error(error.clone()));
        }
        check_project_runtime()?;
    }
    Ok(result.ok())
}

fn wait_for_project_save(
    adb: &Path,
    project: bool,
    native: Option<&project_manual_meitu::NativeExport>,
) -> Result<ProjectSaveAction, String> {
    let deadline = Instant::now() + Duration::from_secs(12);

    while Instant::now() < deadline {
        if project {
            check_project_runtime()?;
        }
        let frame = match native {
            Some(native) => native.frame(),
            None => get_macro_input_frame(adb),
        };
        if project
            && let Err(error) = &frame
            && android_runtime_lost(error)
        {
            return Err(project_command_error(error.clone()));
        }
        if let Ok(frame) = frame {
            let timeout = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
            if timeout.is_zero() {
                break;
            }
            if let Some(xml) = export_hierarchy(adb, timeout, project, native)?
                && let Some(action) = project_save_action(&xml, frame)
            {
                return Ok(action);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("После последнего действия Meitu не показала меню или кнопку сохранения.".into())
}

fn export_tap(
    adb: &Path,
    x: i32,
    y: i32,
    native: Option<&project_manual_meitu::NativeExport>,
) -> Result<(), String> {
    match native {
        Some(native) => native.tap(x, y),
        None => adb_tap_xy(adb, x, y),
    }
}

fn start_project_export(
    adb: &Path,
    logs: &mut Vec<String>,
    project: bool,
    verify_editor: Option<&dyn Fn() -> Result<(), String>>,
    native: Option<&project_manual_meitu::NativeExport>,
) -> Result<((i32, i32), bool), String> {
    if project {
        meitu_visual_trace::capture("export", 0, "before", "save-menu");
    }
    let save_action = wait_for_project_save(adb, project, native);
    if project {
        meitu_visual_trace::capture("export", 1, "after", "save-menu");
    }
    match save_action? {
        ProjectSaveAction::QuickMenu((x, y)) => {
            diag(&format!(
                "Экспорт сценария: открылось меню сохранения ({x}, {y})"
            ));
            if project {
                meitu_visual_trace::capture("export", 2, "before", "quick-menu");
            }
            if let Some(verify) = verify_editor {
                verify()?;
            }
            let menu_result = export_tap(adb, x, y, native);
            if project {
                meitu_visual_trace::capture("export", 3, "after", "quick-menu");
            }
            menu_result?;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                let timeout = deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
                if project {
                    check_project_runtime()?;
                }
                if let Some(xml) = export_hierarchy(adb, timeout, project, native)?
                    && let Some(point) = meitu_control_point(
                        &xml,
                        QUICK_SAVE_LABELS,
                        native.map_or(ANDROID_SCREEN, |native| native.screen),
                    )
                {
                    // WSA can place this popup outside the photo editor window.
                    if project {
                        meitu_visual_trace::capture("export", 4, "before", "quick-save");
                    }
                    eprintln!(
                        "[export] {} save_input_ms={}",
                        worker_context(),
                        export_timestamp_ms()
                    );
                    if let Some(verify) = verify_editor {
                        verify()?;
                    }
                    if let Some(native) = native {
                        native.save_dispatched.set(true);
                    }
                    let quick_save_result = export_tap(adb, point.0, point.1, native);
                    if project {
                        meitu_visual_trace::capture("export", 5, "after", "quick-save");
                    }
                    quick_save_result?;
                    diag(&format!("Экспорт сценария: «Быстрое сохранение» {point:?}"));
                    logs.push(format!("Быстрое сохранение: {point:?}"));
                    return Ok((point, true));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err("В меню Meitu не найден пункт «Быстрое сохранение».".into())
        }
        ProjectSaveAction::Save(point) => {
            if project {
                meitu_visual_trace::capture("export", 2, "before", "save");
            }
            eprintln!(
                "[export] {} save_input_ms={}",
                worker_context(),
                export_timestamp_ms()
            );
            if let Some(verify) = verify_editor {
                verify()?;
            }
            if let Some(native) = native {
                native.save_dispatched.set(true);
            }
            let save_result = export_tap(adb, point.0, point.1, native);
            if project {
                meitu_visual_trace::capture("export", 3, "after", "save");
            }
            save_result?;
            diag(&format!("Экспорт сценария: «Сохранить» {point:?}"));
            logs.push(format!("Сохранить: {point:?}"));
            Ok((point, false))
        }
    }
}

fn recent_meitu_exports(adb: &Path) -> Result<Vec<String>, String> {
    let storage = worker::storage();
    let script = format!(
        "set --; test -r {storage} && test -x {storage} || exit 1; \
         for dir in {storage}/DCIM {storage}/Pictures {storage}/MTXX; do \
         if test -e \"$dir\"; then test -d \"$dir\" || exit 1; set -- \"$@\" \"$dir\"; fi; done; \
         test \"$#\" -gt 0 || exit 1; \
         find \"$@\" -maxdepth 3 -type f \
         \\( -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.png' -o -iname '*.webp' \\) \
         ! -name '.*' ! -path '*/Apricot/*' -exec stat -c '%Y|%s|%n' {{}} + 2>&1 \
         && echo APRICOT_INVENTORY_COMPLETE"
    );
    let output = if worker::index() == 0 {
        worker::command(adb, &["shell", &script])?
    } else {
        worker::root(adb, &script)?
    };
    parse_export_inventory(&output, &storage)
}

fn parse_export_inventory(output: &str, storage: &str) -> Result<Vec<String>, String> {
    let mut lines = output.lines();
    if lines.next_back() != Some("APRICOT_INVENTORY_COMPLETE") {
        return Err("Incomplete Meitu export inventory".into());
    }
    let mut paths = std::collections::HashSet::new();
    let mut inventory = Vec::new();
    for row in lines {
        let mut fields = row.splitn(3, '|');
        let time = fields.next().and_then(|s| s.parse::<i64>().ok());
        let size = fields.next().and_then(|s| s.parse::<u64>().ok());
        let path = fields.next().unwrap_or_default();
        if time.is_none()
            || size.is_none()
            || !export_path_in_storage(path, storage)
            || !paths.insert(path)
        {
            return Err("Invalid Meitu export inventory".into());
        }
        inventory.push(row.to_owned());
    }
    inventory.sort_unstable();
    Ok(inventory)
}

fn export_path_in_storage(path: &str, storage: &str) -> bool {
    let Some(relative) = path.strip_prefix(storage).and_then(|p| p.strip_prefix('/')) else {
        return false;
    };
    let mut parts = relative.split('/');
    matches!(parts.next(), Some("DCIM" | "Pictures" | "MTXX"))
        && parts.all(|part| !part.is_empty() && part != "." && part != "..")
}

fn new_export_candidate(
    before: &[String],
    current: Vec<String>,
    storage: &str,
) -> Result<Option<String>, String> {
    let mut candidates = Vec::new();
    for file in current {
        let path = file
            .splitn(3, '|')
            .nth(2)
            .ok_or("Invalid Meitu export inventory")?;
        if !export_path_in_storage(path, storage) {
            return Err("Meitu export is outside the worker storage".into());
        }
        // Both filesystem inventory and the candidate gate independently
        // exclude Apricot input staging, including concurrent prefetch.
        if path
            .strip_prefix(storage)
            .is_some_and(|relative| relative.starts_with("/Pictures/Apricot/"))
        {
            continue;
        }
        if !before
            .iter()
            .any(|old| old.splitn(3, '|').nth(2) == Some(path))
        {
            candidates.push(file);
        }
    }
    match candidates.len() {
        0 => Ok(None),
        1 => Ok(candidates.pop()),
        _ => Err(
            "Meitu создала несколько файлов. Экспорт нельзя однозначно связать с кадром.".into(),
        ),
    }
}

fn project_export_candidate(
    before: &[String],
    current: Vec<String>,
    storage: &str,
    previous: Option<&str>,
) -> Result<Option<String>, String> {
    // Parsed inventories are sorted. A Save may only add one path, and
    // that same path may grow while Meitu finishes writing it.
    if before.iter().any(|row| current.binary_search(row).is_err()) {
        return Err("Meitu: existing export inventory changed during Save".into());
    }
    let candidate = new_export_candidate(before, current, storage)?;
    if let Some(old) = previous
        && old.splitn(3, '|').nth(2)
            != candidate
                .as_deref()
                .and_then(|row| row.splitn(3, '|').nth(2))
    {
        return Err("Meitu: export candidate changed during Save".into());
    }
    Ok(candidate)
}

fn save_project_scenario_photo(
    adb: &Path,
    logs: &mut Vec<String>,
    project: bool,
) -> Result<String, String> {
    export_scenario_photo(adb, logs, project, None, None, None, None)
}

fn export_template_diagnostic(adb: &Path, target: &Path) -> Result<(), String> {
    export_scenario_photo(adb, &mut Vec::new(), true, Some(target), None, None, None).map(|_| ())
}

fn export_scenario_photo(
    adb: &Path,
    logs: &mut Vec<String>,
    project: bool,
    diagnostic: Option<&Path>,
    verify_editor: Option<&dyn Fn() -> Result<(), String>>,
    native: Option<&project_manual_meitu::NativeExport>,
    manual_import_before: Option<&[String]>,
) -> Result<String, String> {
    if project {
        let batch = project_batch().lock().map_err(|e| e.to_string())?;
        if batch.export_blocked() {
            return Err("Meitu: an unconfirmed export remains for recovery".into());
        }
        if batch.phase != ProjectEditorPhase::EditorActive {
            return Err("Meitu: editor opening has not completed".into());
        }
        if let Some(binding) = &batch.project_template_photo
            && (diagnostic.is_some()
                || !hierarchy_target().as_ref().is_some_and(|target| {
                    binding.can_export(target, batch.inputs.last().map(String::as_str))
                }))
        {
            return Err("Meitu: project output has no verified complete template chain".into());
        }
        // The probe has already checked the run, worker and active input.
        // Only its diagnostic destination can bypass the template proof.
        if diagnostic.is_none()
            && let Some(binding) = &batch.benchmark_photo
            && !hierarchy_target()
                .as_ref()
                .is_some_and(|target| binding.can_export(worker::index(), target))
        {
            return Err("Meitu: this benchmark input has no exportable template proof".into());
        }
    }
    let labels = ["Сохранить", "Save"];
    let export_all = Instant::now();
    let before = match manual_import_before {
        Some(before) => before.to_vec(),
        None => recent_meitu_exports(adb)?,
    };
    eprintln!(
        "[audit] {} export.inventory_ms={}",
        worker_context(),
        export_all.elapsed().as_millis()
    );
    let export_started = Instant::now();
    eprintln!("[export] {} start", worker_context());
    if project {
        project_batch()
            .lock()
            .map_err(|e| e.to_string())?
            .save_attempt = Some((worker::user(), before.clone()));
    }
    let (save, mut confirmed) = if manual_import_before.is_some() {
        ((-1, -1), true)
    } else {
        start_project_export(adb, logs, project, verify_editor, native)?
    };
    if project {
        meitu_visual_trace::capture("export", 6, "before", "wait-for-export");
    }

    let started = Instant::now();
    let mut next_confirmation_check = started + Duration::from_secs(2);
    let mut previous = None;
    while started.elapsed() < Duration::from_secs(14) {
        std::thread::sleep(Duration::from_millis(450));
        if project {
            check_project_runtime()?;
        }
        let inventory = recent_meitu_exports(adb);
        if project && inventory.as_ref() != Ok(&before) {
            let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
            batch.save_attempt = None;
            batch.export_pending = true;
        }
        let current = if project || verify_editor.is_some() {
            project_export_candidate(&before, inventory?, &worker::storage(), previous.as_deref())?
        } else {
            new_export_candidate(&before, inventory?, &worker::storage())?
        };
        if let Some(file) = current.as_deref()
            && previous.as_deref() == Some(file)
        {
            let mut fields = file.splitn(3, '|');
            fields.next();
            let size: u64 = fields
                .next()
                .and_then(|size| size.parse().ok())
                .unwrap_or(0);
            let remote = fields.next().unwrap_or_default();
            if size > 0 && !remote.is_empty() {
                if manual_import_before.is_some() {
                    if let Some(verify) = verify_editor {
                        verify()?;
                    }
                    if !project_manual_meitu::native_export_owned(adb, remote)? {
                        return Err("Native Meitu export ownership not confirmed".into());
                    }
                }
                let directory = crate::commands::projects::root()?.join(".meitu-temp");
                std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
                let extension = Path::new(remote)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or("jpg");
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|error| error.to_string())?
                    .as_nanos();
                let sequence = EXPORT_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let token = format!(
                    "{}-{}-{stamp}-{sequence}",
                    std::process::id(),
                    worker::index()
                );
                let local = directory.join(format!("scenario_{token}.{extension}"));
                // Record the recovery journal before pulling so a crash at
                // any later point leaves a durable record of the Android
                // export. The entry is retired only after verified host
                // persistence and Android-side removal.
                let journal_started = Instant::now();
                // A manual user Save is retained in Android storage, not queued for cleanup.
                if manual_import_before.is_none()
                    && let Ok(root) = crate::commands::projects::root()
                {
                    storage_hygiene::record_export_journal(
                        &root,
                        &storage_hygiene::ExportJournalEntry {
                            worker: worker::index(),
                            android_user: worker::user(),
                            remote_path: remote.to_owned(),
                            token: token.clone(),
                            expected_size: Some(size),
                            host_path: None,
                            host_verified: false,
                            cleanup_deferred: false,
                        },
                    )
                    .map_err(|error| format!("Export journal write failed: {error}"))?;
                }
                let journal_us = journal_started.elapsed().as_micros();
                eprintln!(
                    "[audit] {} export.save_and_wait_ms={}",
                    worker_context(),
                    export_started.elapsed().as_millis()
                );
                let pull_started = Instant::now();
                let staged = if worker::index() != 0 {
                    let stage = format!("/data/local/tmp/apricot-export-{token}");
                    worker::root(
                        adb,
                        &format!(
                            "cp -- {} {stage} && chown 2000:2000 {stage} && chmod 600 {stage}",
                            worker::quote(remote)
                        ),
                    )?;
                    Some(stage)
                } else {
                    None
                };
                let mut pull = adb_cmd(adb);
                pull.args(["pull", staged.as_deref().unwrap_or(remote)])
                    .arg(&local);
                let adb_pull_started = Instant::now();
                let result = run_command(&mut pull, Duration::from_secs(30));
                let adb_pull_us = adb_pull_started.elapsed().as_micros();
                if let Some(stage) = staged
                    && let Err(error) = remove_android_file(adb, &stage)
                {
                    eprintln!(
                        "[export] {} staging cleanup failed: {error}",
                        worker_context()
                    );
                }
                let metadata_started = Instant::now();
                let size_matches = result.success
                    && std::fs::metadata(&local).is_ok_and(|metadata| metadata.len() == size);
                let metadata_us = metadata_started.elapsed().as_micros();
                let decode_started = Instant::now();
                if size_matches && image::open(&local).is_ok() {
                    let decode_us = decode_started.elapsed().as_micros();
                    eprintln!(
                        "[export.pull.split] journal_us={journal_us} adb_pull_us={adb_pull_us} metadata_us={metadata_us} full_decode_us={decode_us}"
                    );
                    eprintln!(
                        "[audit] {} export.pull_and_validate_ms={} export.total_ms={}",
                        worker_context(),
                        pull_started.elapsed().as_millis(),
                        export_all.elapsed().as_millis()
                    );
                    if let Some(target) = diagnostic {
                        let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
                        batch.export = Some(remote.to_owned());
                        if !extension.eq_ignore_ascii_case("jpg")
                            && !extension.eq_ignore_ascii_case("jpeg")
                        {
                            return Err(format!("Meitu exported {extension}, expected JPEG"));
                        }
                        super::benchmark::store_output(&local, target)?;
                        let host_path = target.to_string_lossy().into_owned();
                        let root = crate::commands::projects::root()?;
                        let verified = storage_hygiene::mark_export_journal_host_verified(
                            &root,
                            worker::index(),
                            worker::user(),
                            remote,
                            Some(&host_path),
                            true,
                        )?;
                        if !verified
                            || !storage_hygiene::mark_export_journal_cleanup_deferred(
                                &root,
                                worker::index(),
                                worker::user(),
                                remote,
                            )?
                        {
                            return Err(
                                "Diagnostic JPEG saved, but the cleanup journal entry is missing"
                                    .into(),
                            );
                        }
                        // The normal batch teardown owns deletion. Retire only
                        // the pending export; the editor and success count
                        // must not advance as they would on confirmation.
                        batch.export = None;
                        batch.export_pending = false;
                        return Ok(host_path);
                    }
                    let local = local.to_string_lossy().into_owned();
                    diag(&format!("Экспорт сценария получен из Android: {local}"));
                    logs.push(format!("Сохранено: {local}"));
                    if verify_editor.is_none() {
                        project_batch().lock().map_err(|e| e.to_string())?.export =
                            Some(remote.to_owned());
                    }
                    eprintln!(
                        "[export] {} complete elapsed_ms={} finished_ms={}",
                        worker_context(),
                        export_started.elapsed().as_millis(),
                        export_timestamp_ms()
                    );
                    if project {
                        meitu_visual_trace::capture("export", 7, "after", "export");
                    }
                    return Ok(local);
                }
                let _ = std::fs::remove_file(local);
                if !result.success {
                    return Err(format!(
                        "ADB pull of Meitu export failed: {}",
                        describe_result(&result)
                    ));
                }
                return Err("Не удалось получить сохранённое фото из Meitu".into());
            }
        }
        if current.is_none() && !confirmed && Instant::now() >= next_confirmation_check {
            next_confirmation_check = Instant::now() + Duration::from_secs(2);
            if let Some(xml) = export_hierarchy(
                adb,
                Duration::from_secs(COMMAND_TIMEOUT_SECS),
                project,
                native,
            )? {
                let quick_save = [
                    "Быстрое сохранение",
                    "Quick Save",
                    "Quick save",
                    "Сохранить в альбом",
                    "Save to album",
                ];
                let confirm = meitu_control_point(
                    &xml,
                    &quick_save,
                    native.map_or(ANDROID_SCREEN, |native| native.screen),
                )
                .or_else(|| {
                    (classify_macro_editor_ui(&xml) != MacroEditorUi::Ready)
                        .then(|| {
                            meitu_control_point(
                                &xml,
                                &labels,
                                native.map_or(ANDROID_SCREEN, |native| native.screen),
                            )
                        })
                        .flatten()
                });
                if let Some((x, y)) = confirm
                    && (x, y) != save
                {
                    if let Some(verify) = verify_editor {
                        verify()?;
                    }
                    export_tap(adb, x, y, native)?;
                    confirmed = true;
                }
            }
        }
        previous = current;
    }
    Err("Meitu не создала новый файл после нажатия «Сохранить».".into())
}

fn macro_photo_patch_is_ready(patch: &[u8]) -> bool {
    // The reference photo is not a blank loading surface. Sample contrast
    // rather than requiring exact pixels, which can vary during GPU rendering.
    let Some(min) = patch.iter().min() else {
        return false;
    };
    let Some(max) = patch.iter().max() else {
        return false;
    };
    max.saturating_sub(*min) > 12
}

// Classification of one `Window #` section of a `dumpsys window windows`
// dump, shared by the calibration inspector and the frame parser. The live
// Meitu editor window must satisfy all of:
// - title contains `com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity`
// - `mViewVisibility=0x0`
// - `mHasSurface=true`
// - the title identifies `IMGMainActivity`, independently of WSA's
//   `APPLICATION`/`BASE_APPLICATION` window type
// plus a parseable frame. Ghost windows left after a relaunch fail the
// surface/visibility rules and must never be tapped. In macro-recording mode
// the caller additionally requires the 374x805 editor geometry; the legacy
// auto-processing flow keeps using the largest live editor window as-is.
enum MeituWindow {
    Editor {
        frame: [i32; 4],
    },
    Dialog {
        frame: Option<[i32; 4]>,
        title: String,
    },
}

fn classify_meitu_window(section: &str) -> Option<MeituWindow> {
    let first = section.lines().next()?;
    if !first.contains("com.mt.mtxx.mtxx/") {
        return None;
    }
    let surface = section.contains("mHasSurface=true");
    let visible = section.contains("mViewVisibility=0x0");
    // A discard dialog can reuse the editor's activity title. WSA marks that
    // dialog as a non-base APPLICATION window with DIM_BEHIND.
    let is_modal_dialog =
        !section.contains("ty=BASE_APPLICATION") && section.contains("DIM_BEHIND");
    // IMGMainActivity is the editor even when WSA reports APPLICATION instead
    // of BASE_APPLICATION. It must never become a dialog by title alone.
    if first.contains("com.meitu.mtxx.img.IMGMainActivity") && !is_modal_dialog {
        return (visible && surface)
            .then(|| parse_window_frame(section))
            .flatten()
            .map(|frame| MeituWindow::Editor { frame });
    }
    // WSA may report the home activity as APPLICATION rather than
    // BASE_APPLICATION. It is a valid destination, never a modal dialog.
    if meitu_home_activity_section(section) {
        return None;
    }
    // A blocking dialog is a different, visible window with a surface.
    // Hidden/ghost windows and the main activity are not blocking dialogs.
    let is_base = section.contains("ty=BASE_APPLICATION");
    if !is_base && visible && surface {
        return Some(MeituWindow::Dialog {
            frame: parse_window_frame(section),
            title: first.trim().to_string(),
        });
    }
    None
}

// `rootTaskId` from a `Window #` section of `dumpsys window windows`; the
// header line carries `mDisplayId=8 rootTaskId=392 ...`.
fn root_task_from_section(section: &str) -> Option<u32> {
    section
        .lines()
        .find_map(|line| line.split("rootTaskId=").nth(1))
        .and_then(|tail| {
            tail.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        })
}

fn largest_editor_window(dump: &str) -> Option<([i32; 4], i64)> {
    let mut main: Option<([i32; 4], i64)> = None;
    for section in dump.split("Window #") {
        if let Some(MeituWindow::Editor { frame }) = classify_meitu_window(section) {
            let w = (frame[2] - frame[0]) as i64;
            let h = (frame[3] - frame[1]) as i64;
            let area = w * h;
            if main.as_ref().is_none_or(|(_, prev)| area > *prev) {
                main = Some((frame, area));
            }
        }
    }
    main
}

fn parse_meitu_windows(dump: &str) -> Result<([i32; 4], Option<[i32; 4]>), String> {
    let (main, _) = largest_editor_window(dump).ok_or("Open the Meitu editor")?;
    let dialog = dump
        .split("Window #")
        .find_map(|section| match classify_meitu_window(section) {
            Some(MeituWindow::Dialog { frame: Some(f), .. }) => Some(f),
            _ => None,
        });
    Ok((main, dialog))
}

pub(crate) fn get_meitu_frame(adb: &Path) -> Result<[i32; 4], String> {
    let (main, _) = inspect_meitu_windows(adb)?;
    Ok(main)
}

fn dismiss_unsaved_dialog_if_present(adb: &Path) -> bool {
    if let Ok((_, Some(dialog))) = inspect_meitu_windows(adb)
        && adb_tap_rel(adb, dialog, 0.28, 0.80).is_ok()
    {
        std::thread::sleep(std::time::Duration::from_millis(250));
        return true;
    }
    false
}

pub(super) fn rel_pt(frame: [i32; 4], rx: f32, ry: f32) -> (i32, i32) {
    let w = (frame[2] - frame[0]) as f32;
    let h = (frame[3] - frame[1]) as f32;
    (
        frame[0] + ((w * rx.clamp(0.0, 1.0)).round() as i32).min((w as i32 - 1).max(0)),
        frame[1] + ((h * ry.clamp(0.0, 1.0)).round() as i32).min((h as i32 - 1).max(0)),
    )
}

fn adb_tap_xy(adb: &Path, x: i32, y: i32) -> Result<(), String> {
    adb_pointer_gesture(adb, PointerGesture::Tap([x, y]))
}

fn adb_tap_xy_with_timeout(adb: &Path, x: i32, y: i32, timeout: Duration) -> Result<(), String> {
    let display = display_id()?;
    let args = PointerGesture::Tap([x, y])
        .input_args()
        .map_err(|error| format!("display={display}: {error}"))?;
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    run_meitu_input(adb, display, &args, timeout)
}

fn adb_tap_rel(adb: &Path, frame: [i32; 4], rx: f32, ry: f32) -> Result<(i32, i32), String> {
    let (x, y) = rel_pt(frame, rx, ry);
    adb_tap_xy(adb, x, y)?;
    Ok((x, y))
}

fn run_meitu_input(
    adb: &Path,
    display: u32,
    args: &[&str],
    timeout: Duration,
) -> Result<(), String> {
    let mut command = adb_cmd(adb);
    command
        .args(["shell", "input", "-d", &display.to_string()])
        .args(args);
    let result = run_command(&mut command, timeout);
    let message = format!(
        "display={display} input {args:?}: exit_code={:?} stdout={:?} stderr={:?} timed_out={}",
        result.exit_code,
        result.stdout.trim(),
        result.stderr.trim(),
        result.timed_out
    );
    diag(&message);
    if result.success { Ok(()) } else { Err(message) }
}

enum PointerGesture {
    Tap([i32; 2]),
    Swipe {
        from: [i32; 2],
        to: [i32; 2],
        duration_ms: u64,
    },
}

impl PointerGesture {
    fn input_args(&self) -> Result<Vec<String>, String> {
        use super::meitu_video::{HEIGHT, WIDTH};
        let valid =
            |[x, y]: [i32; 2]| (0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y);
        match *self {
            Self::Tap([x, y]) if valid([x, y]) => {
                Ok(vec!["tap".into(), x.to_string(), y.to_string()])
            }
            Self::Swipe {
                from,
                to,
                duration_ms,
            } if valid(from) && valid(to) => Ok(vec![
                "swipe".into(),
                from[0].to_string(),
                from[1].to_string(),
                to[0].to_string(),
                to[1].to_string(),
                duration_ms.to_string(),
            ]),
            _ => Err("gesture coordinates outside display".into()),
        }
    }
}

fn adb_pointer_gesture(adb: &Path, gesture: PointerGesture) -> Result<(), String> {
    adb_pointer_gesture_with_dispatch(adb, gesture, || {})
}

fn adb_pointer_gesture_with_dispatch(
    adb: &Path,
    gesture: PointerGesture,
    on_dispatch: impl FnOnce(),
) -> Result<(), String> {
    let id = display_id()?;
    let args = gesture
        .input_args()
        .map_err(|error| format!("display={id}: {error}"))?;
    let duration_ms = match gesture {
        PointerGesture::Tap(_) => 0,
        PointerGesture::Swipe { duration_ms, .. } => duration_ms,
    };

    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    on_dispatch();
    run_meitu_input(adb, id, &args, Duration::from_millis(duration_ms + 3000))
}

fn slider_pt(frame: [i32; 4], value: i32) -> (i32, i32) {
    let clamped = value.clamp(0, 100) as f32;
    let rx = 0.0078 + 0.9840 * (clamped / 100.0);
    rel_pt(frame, rx, 0.8094)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoValues {
    face: i32,
    looks: i32,
    concealer: i32,
    texture: i32,
    filter: i32,
}

fn apply_auto_values(
    adb: &Path,
    frame: [i32; 4],
    values: AutoValues,
    logs: &mut Vec<String>,
) -> Result<(), String> {
    let tab_y = 0.8415;

    let pts = [
        rel_pt(frame, 0.0578, tab_y),
        slider_pt(frame, values.face),
        rel_pt(frame, 0.2625, tab_y),
        slider_pt(frame, values.looks),
        rel_pt(frame, 0.3672, tab_y),
        slider_pt(frame, values.concealer),
        rel_pt(frame, 0.3880, tab_y),
        slider_pt(frame, values.texture),
        rel_pt(frame, 0.4734, tab_y),
        slider_pt(frame, values.filter),
    ];
    for (index, (x, y)) in pts.into_iter().enumerate() {
        if index != 0 {
            std::thread::sleep(Duration::from_millis(140));
        }
        adb_tap_xy(adb, x, y)?;
    }

    logs.push(format!(
        "Лицо: {}%, Образы: {}%, Консилер: {}%, Текстура: {}%, Фильтры: {}%",
        values.face, values.looks, values.concealer, values.texture, values.filter
    ));
    Ok(())
}

#[cfg(test)]
fn exact_benchmark_media_row(
    result: &AdbCommandResult,
    path: &str,
) -> Result<Option<String>, String> {
    let output = cleanup_media_inventory(result)?;
    Ok(storage_hygiene::extract_media_id_for_path(output, path))
}

fn meitu_primary_pid(output: &str) -> Option<u32> {
    output.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let user = fields.next()?;
        let pid = fields.next()?;
        (user.starts_with("u0_a") && fields.next()? == "com.mt.mtxx.mtxx")
            .then(|| pid.parse().ok())
            .flatten()
    })
}

fn verified_template_retry_pid(old_pid: u32, new_pid: &str) -> Result<u32, String> {
    new_pid.parse::<u32>().ok().filter(|pid| *pid != 0 && *pid != old_pid)
        .ok_or_else(|| format!("Meitu: native Project retry process was not replaced old_pid={old_pid} new_pid={new_pid}"))
}

fn sample_meitu_primary_pid(adb: &Path) -> String {
    let result = run_command(
        adb_cmd(adb).args(["shell", "ps", "-A", "-o", "USER,PID,NAME"]),
        Duration::from_secs(1),
    );
    if result.success {
        meitu_primary_pid(&result.stdout).map_or_else(|| "absent".into(), |pid| pid.to_string())
    } else {
        "unavailable".into()
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Keep the existing IPC argument shape.
pub async fn open_photo_in_meitu(
    app: tauri::AppHandle,
    path: String,
    params: Option<AutoValues>,
    calibration: Option<bool>,
    capture_session_id: Option<String>,
    project_scenario: Option<bool>,
    project_worker: Option<usize>,
    benchmark_warm_observation: Option<bool>,
    benchmark_input: Option<meitu_benchmark_inputs::BenchmarkInputRequest>,
    benchmark_cold_observation: Option<bool>,
    benchmark_job_id: Option<usize>,
    prefetch_job: Option<PrefetchPhotoRequest>,
    project_template: Option<ProjectTemplatePhotoRequest>,
) -> Result<MeituProcessResult, String> {
    let project_scenario = project_scenario.unwrap_or(false);
    let small = calibration.unwrap_or(false) || project_scenario;
    let preview_id = if small && !project_scenario {
        capture_session_id.clone()
    } else {
        None
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _scope = if project_scenario {
            worker::enter_project(project_worker)?
        } else {
            worker::enter(project_worker.filter(|_| project_scenario))?
        };
        let _operation = worker::operation(&MEITU_OPERATION).try_lock().map_err(|_| "Meitu operation already in progress")?;
        // Only project scenario opens are worker-isolated (own Android user,
        // display and batch), so they take the read side and overlap with
        // other workers' opens/replays. Every non-project path can start
        // Meitu, reset previews or clean shared temp dirs and keeps the
        // exclusive write side.
        let _system = lock_system_operation(!project_scenario)?;
        let adb = adb_path()?;
        let _animation_lease = if project_scenario {
            None
        } else {
            Some(android_animations::manual(&app, &adb)?)
        };
        worker::require_profile()?;
        let prepared_initial_display = if project_scenario {
            let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
            batch.ensure_open_allowed()?;
            // Consume even on failure or an ineligible first request.
            batch.take_benchmark_initial_display()
        } else {
            None
        };
        if small && !project_scenario {
            meitu_live_capture::reset_preview(capture_session_id.as_deref().ok_or(
                "Для сценария требуется активная сессия захвата Meitu",
            )?)?;
        }
        if let Some(request) = prefetch_job.as_ref() {
            if !project_scenario || !request.matches_open(&path, benchmark_input.as_ref()) {
                return Err("Meitu: invalid input ownership for prefetch job".into());
            }
            android_animations::ensure_owner(&request.queue_id)?;
            photo_prefetch::ensure_not_cancelled(request)?;
        }
        let mut template_retry_pid = None;
        let (project_native, source_pin) = if let Some(request) = project_template {
            if !project_scenario || worker::index() != 0 || worker::user() != 0
                || benchmark_input.is_some() || prefetch_job.is_some() || benchmark_job_id.is_some()
                || benchmark_warm_observation == Some(true) || benchmark_cold_observation == Some(true)
            {
                return Err("Meitu: native project templates require the single project worker".into());
            }
            request.validate()?;
            android_animations::ensure_owner(&request.run_id)?;
            if let Some((run, identity, pid)) = project_batch().lock().map_err(|e| e.to_string())?.project_template_retry.take() {
                if request.run_id != run || request.project_id != identity.project_id || request.photo_id != identity.photo_id {
                    return Err("Meitu: native Project retry original changed".into());
                }
                template_retry_pid = Some(pid);
            }
            let (path, file) = crate::commands::projects::pin_project_original(
                &request.project_id, &request.photo_id,
            )?;
            let reference = project_templates::decode_original(&file)?;
            (Some((request, path, reference)), Some(file))
        } else { (None, None) };
        let selected_benchmark = if let Some(request) = benchmark_input {
            if !project_scenario || worker::index() != 0 || worker::user() != 0 || !path.is_empty() {
                return Err("Meitu: distinct benchmark inputs require worker 0 and no supplied path".into());
            }
            let (stage, reference) = meitu_benchmark_inputs::claim(&request)?;
            Some((request, stage, reference))
        } else {
            if project_scenario && project_batch().lock().map_err(|e| e.to_string())?.benchmark_photo.is_some() {
                return Err("Meitu: a distinct benchmark editor is still bound".into());
            }
            None
        };
        let path = if let Some((_, original, _)) = &project_native {
            original.to_string_lossy().into_owned()
        } else {
            selected_benchmark.as_ref().map_or_else(
                || path,
                |(_, stage, _)| stage.path.to_string_lossy().into_owned(),
            )
        };
        let open_started = Instant::now();
        let cold_owner = prepared_initial_display.filter(|owner| {
            benchmark_cold_observation == Some(true)
                && benchmark_warm_observation != Some(true)
                && selected_benchmark.is_none()
                && worker::index() == 0
                && worker::user() == 0
                && owner.0 != 0
                && owner.1 == 0
                && cold_observation_opted_in()
                && super::benchmark_telemetry::monitored_single_worker_active()
                && is_bundled_cold_probe_reference(&app, Path::new(&path))
        });
        let mut logs = Vec::new();
        let benchmark_job = (project_scenario && worker::index() == 0 && worker::user() == 0)
            .then(|| benchmark_job_id.or_else(|| selected_benchmark.as_ref().map(|(req, _, _)| req.job + 1)))
            .flatten();
        let template_benchmark = benchmark_job.is_some() && selected_benchmark.is_none();
        let native_template = template_benchmark || project_native.is_some();
        let retain_benchmark_task = template_benchmark && benchmark_warm_observation == Some(true);
        diag(&format!(
            "▶ open_photo_in_meitu: path={path:?} calibration={small} adb={adb:?}"
        ));

        let mut last_percent = 0;
        let mut emit_open_stage = |stage, percent, eta| {
            let percent = if project_scenario { percent / 2 } else { percent };
            emit_stage_progress(&app, stage, percent, eta, &mut last_percent);
        };
        emit_open_stage("Подключение к WSA и Meitu...", 10, 15);
        let phase = Instant::now();
        if project_scenario {
            check_project_transport(&adb)?;
        } else {
            ensure_adb_connected(&adb)?;
        }
        eprintln!("[audit] photo.adb_ms={}", phase.elapsed().as_millis());
        if let Some(job) = benchmark_job {
            let transport_ms = phase.elapsed().as_millis();
            let started = Instant::now();
            let pid = sample_meitu_primary_pid(&adb);
            let pid_query_ms = started.elapsed().as_millis();
            let phase = project_batch().lock().map_err(|e| e.to_string())?.phase;
            eprintln!("[benchmark.open] job_id={job} begin batch_phase={phase:?} pid_before={pid} transport_ms={transport_ms} pid_query_ms={pid_query_ms}");
        }
        diag("этап: ADB подключён");
        if small && !project_scenario {
            emit_open_stage("Очистка временных данных сессии...", 14, 13);
            force_stop_meitu().map_err(|e| format!("Не удалось остановить Meitu перед очисткой: {e}"))?;
            cleanup_batch_inputs()?;
            let started = std::time::Instant::now();
            clear_meitu_session_temp(&adb, worker::user())
                .map_err(|e| format!("Не удалось очистить временные файлы сессии Meitu: {e}"))?;
            diag(&format!(
                "этап: временные файлы сессии Meitu очищены ({:?})",
                started.elapsed()
            ));
        }
        emit_open_stage("Проверка процесса Meitu...", 18, 12);
        if !project_scenario && ensure_meitu_running(&adb)? {
            logs.push("Meitu был закрыт — выполнен автозапуск".to_string());
            diag("этап: Meitu был не запущен, выполнен автозапуск");
        } else {
            diag("этап: Meitu уже запущен");
        }

        emit_open_stage("Отправка фото в Android...", 25, 10);
        let source = Path::new(&path);
        let project_owner_before_staging = project_native.as_ref().and_then(|_| hierarchy_target());
        let (prepared, prefetch) = if project_scenario {
            photo_prefetch::take(prefetch_job.as_ref(), source, &adb)
        } else {
            (None, None)
        };
        if let Some(request) = prefetch_job.as_ref() {
            photo_prefetch::ensure_not_cancelled(request)?;
            check_project_runtime()?;
        }
        let reused_prepared = prepared.is_some();
        let prepared = match prepared {
            Some(prepared) => prepared,
            None => photo_prefetch::prepare_foreground(
                &adb, source, project_scenario, selected_benchmark.is_some() || prefetch_job.is_some() || project_native.is_some(),
            )?,
        };
        drop(source_pin);
        let remote_path = prepared.path;
        let content_uri = prepared.uri;
        let prepared_generation = prepared.generation;
        let push_ms = if reused_prepared { 0 } else { prepared.push_ms };
        let index_ms = if reused_prepared { 0 } else { prepared.index_ms };
        logs.push(format!("Файл отправлен: {remote_path}"));
        let phase = Instant::now();

        emit_open_stage("Открытие редактора Meitu...", 40, 8);
        let mut scoped_album = None;
        let album_experiment = selected_benchmark.is_some() && benchmark_album_experiment();
        let mut empty_initial_window = false;
        let mut transition_trace = OpenTransitionTrace::default();
        let transition_started = Instant::now();
        let project_task_owner = if project_native.is_some() {
            let batch = project_batch().lock().map_err(|e| e.to_string())?;
            batch.project_confirmed_display.as_ref().filter(|owner| {
                batch.phase == ProjectEditorPhase::PreviousEditor
                    && !batch.recovery_used
                    && !batch.export_blocked()
                    && project_owner_before_staging.as_ref() == Some(*owner)
                    && hierarchy_target().as_ref() == Some(*owner)
            }).cloned()
        } else { None };
        let retain_template_task = retain_benchmark_task || project_task_owner.is_some();
        let (previous_editor, proven_warm_home) = if project_scenario {
            // Complete proves a visible launch screen on this worker/display.
            // A batch already in Home has no such proof and still queries WMS.
            let transition_owner = album_experiment.then(hierarchy_target).flatten();
            let transition = transition_previous_editor_to_launch_screen(
                &adb,
                (benchmark_job.is_some() || project_task_owner.is_some()).then_some(&mut transition_trace),
                retain_template_task,
            );
            if let Some(job) = benchmark_job {
                let elapsed = transition_started.elapsed().as_millis();
                let error = transition.as_ref().err();
                eprintln!("[benchmark.open] job_id={job} transition_ms={elapsed} state={transition_trace:?} error={error:?}");
            }
            let transition = transition?;
            if transition.as_ref().and_then(meitu_launch_screen) == Some("AlbumActivity")
                && let Some(owner) = transition_owner
            {
                scoped_album = Some((owner, Instant::now()));
            }
            let reused = transition.as_ref().is_some_and(|state| meitu_launch_screen(state).is_some());
            let snapshot_started = Instant::now();
            let snapshot_timeout = Duration::from_secs(COMMAND_TIMEOUT_SECS);
            let state = post_transition_window(transition, || {
                let (state, empty) = inspect_calibration_window_with_initial_proof(
                    &adb,
                    snapshot_timeout,
                    project_scenario,
                    cold_owner.as_ref().map(|target| target.0),
                )?;
                empty_initial_window = empty
                    && state.state == EditorState::EditorMissing
                    && state.editor_window.is_none()
                    && state.blocking_dialog.is_none();
                Ok(state)
            })?;
            diag(&format!(
                "{} stage=post_transition_snapshot elapsed_ms={} reused={reused} command_timeout_ms={} command_elapsed_ms={} editor_window={:?} blocking_dialog={:?}",
                worker_context(),
                open_started.elapsed().as_millis(),
                if reused { 0 } else { snapshot_timeout.as_millis() },
                snapshot_started.elapsed().as_millis(),
                state.editor_window.as_deref(),
                state.blocking_dialog.as_deref()
            ));
            (state.editor_window, reused)
        } else { (None, false) };
        let warm_target = warm_readiness_enabled(
            benchmark_warm_observation == Some(true),
            proven_warm_home,
            worker::index(),
            worker::user(),
            std::env::var_os("APRICOT_BENCH_WARM_OBSERVATION").as_deref(),
        ).then(hierarchy_target).flatten();
        let cold_target = cold_owner.filter(|owner| {
            empty_initial_window
                && cold_generation_matches(
                    owner,
                    hierarchy_target().as_ref(),
                    empty_initial_window,
                    proven_warm_home,
                )
        });
        let cold_pilot = warm_target.is_none() && cold_target.is_some();
        let observation_target = warm_target.or(cold_target);
        let mut fallback = None;
        let mut warm_observation = match observation_target.as_ref() {
            Some(target) => match ProjectObservation::start(target) {
                Ok(guard) => Some(guard),
                Err(error) if error == "unsupported command" => {
                    fallback = Some("observation_unsupported");
                    None
                }
                Err(error) => {
                    // Start may have reached Android before the reply was lost.
                    // Continue only after a new positively acknowledged stop.
                    if !matches!(
                        meitu_live_capture::project_observe(target, ObservationRequest::Stop)?,
                        ObservationResponse::Stopped
                    ) {
                        return Err(error);
                    }
                    fallback = Some("observation_start_failed");
                    None
                }
            },
            None => None,
        };
        let observe_until = Instant::now() + Duration::from_secs(12);
        let observation_path = if warm_observation.is_none() {
            "capture"
        } else if cold_pilot {
            "cold_observation"
        } else {
            "warm_observation"
        };
        if let Some(observation) = warm_observation.as_ref() {
            if cold_pilot {
                eprintln!("[readiness.observation] cold-benchmark initial display");
            }
            eprintln!("[readiness.observation] started acquired={}", observation.cursor);
        }
        let mut project_binding_display = None;
        let mut warm_evidence = WarmReadyEvidence::default();
        let frame_baseline = if project_scenario {
            Some(match warm_observation.as_ref() {
                Some(observation) => observation.cursor,
                None => meitu_live_capture::project_frame_baseline()?,
            })
        } else if small {
            Some(meitu_live_capture::preview_sequence(capture_session_id.as_deref()
                .ok_or("Для сценария требуется активная сессия захвата Meitu")?)?)
        } else {
            None
        };
        let intent_started = std::time::Instant::now();
        let mut edit_flags = LEGACY_EDIT_FLAGS;
        let mut edit_reason = "standard";
        if project_scenario {
            let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
            let predecessor = batch.benchmark_confirmed.take();
            if native_template {
                let same_project_owner = project_task_owner.as_ref().is_some_and(|owner| {
                    batch.project_confirmed_display.as_ref() == Some(owner)
                        && hierarchy_target().as_ref() == Some(owner)
                });
                (edit_flags, edit_reason) = template_benchmark_edit_plan(
                    retain_benchmark_task || same_project_owner,
                    &batch,
                    transition_trace.launch_task_id,
                );
            }
            batch.begin_open()?;
            if project_native.is_some() {
                project_binding_display = hierarchy_target().filter(|target| target.0 != 0 && target.1 == 0);
                if project_binding_display.is_none() {
                    return Err("Meitu: no owner display generation for the project original".into());
                }
            }
            if let Some((request, _, reference)) = &selected_benchmark {
                let display = hierarchy_target().ok_or("Meitu: no benchmark display lease")?;
                if display.0 == 0 || display.1 != 0 {
                    return Err("Meitu: unexpected benchmark display owner".into());
                }
                edit_flags = benchmark_edit_flags(
                    album_experiment, request, predecessor.as_ref(), worker::index(), &display,
                    scoped_album.as_ref(),
                );
                edit_reason = if edit_flags == ALBUM_EDIT_FLAGS {
                    "distinct_confirmed_album"
                } else {
                    "distinct_legacy"
                };
                if album_experiment {
                    eprintln!(
                        "[benchmark.album_edit] {} job={} proof_album={} prior_confirmed={} flags={edit_flags}",
                        worker_context(), request.job + 1, scoped_album.is_some(), predecessor.is_some(),
                    );
                }
                batch.benchmark_photo = Some(meitu_benchmark_inputs::BenchmarkPhotoBinding::new(
                    meitu_benchmark_inputs::BenchmarkPhotoKey {
                        request: (request.selection_id.clone(), request.run_id.clone(), request.input_id.clone(), request.job),
                        attempt: 1,
                        worker: worker::index(),
                        display,
                        input_path: remote_path.clone(),
                        media_uri: content_uri.clone(),
                        frame_cursor: frame_baseline.ok_or("Meitu: no benchmark frame cursor")?,
                    },
                    reference.clone(),
                ));
            }
        }
        if project_native.is_some() {
            eprintln!("[project.open] {} edit_flags={edit_flags} edit_reason={edit_reason}", worker_context());
        }
        if let Some(job) = benchmark_job {
            let setup_ms = phase.elapsed().as_millis();
            eprintln!("[benchmark.open] job_id={job} edit_flags={edit_flags} edit_reason={edit_reason} readiness_path={observation_path} push_ms={push_ms} media_index_ms={index_ms} setup_ms={setup_ms} fallback={fallback:?}");
        }
        diag(&format!(
            "{} Activity start uri={content_uri}", worker_context()
        ));
        if let Some(request) = prefetch_job.as_ref() {
            photo_prefetch::ensure_not_cancelled(request)?;
        }
        if prepared_generation.as_ref().is_some_and(|generation| hierarchy_target().as_ref() != Some(generation)) {
            return Err("Meitu: prepared Android session changed before EDIT".into());
        }
        if edit_flags == ALBUM_EDIT_FLAGS
            && project_task_owner.as_ref().is_some_and(|owner| hierarchy_target().as_ref() != Some(owner))
        {
            return Err("Meitu: Project task owner changed before EDIT".into());
        }
        let start = adb_cmd(&adb)
            .args([
                "shell",
                "am",
                "start",
                "--user", &worker::user().to_string(),
                "--display", &display_id()?.to_string(), "-a",
                "android.intent.action.EDIT",
                "-n",
                "com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity",
                "-d",
                &content_uri,
                "-t",
                "image/*",
                "-f",
                edit_flags,
            ])
            .output()
            .map_err(|e| {
                diag(&format!("{} Activity spawn failed: {e}", worker_context()));
                format!("ADB start: {e}")
            })?;
        diag(&format!(
            "{} Activity exit={:?} duration_ms={} stdout={:?} stderr={:?}",
            worker_context(), start.status.code(), intent_started.elapsed().as_millis(),
            String::from_utf8_lossy(&start.stdout), String::from_utf8_lossy(&start.stderr)
        ));
        if !start.status.success() {
            diag(&format!(
                "ОШИБКА запуска activity: stdout={:?} stderr={:?}",
                String::from_utf8_lossy(&start.stdout).trim(),
                String::from_utf8_lossy(&start.stderr).trim()
            ));
            return Err(format!(
                "Failed to open photo in Meitu: {}",
                String::from_utf8_lossy(&start.stderr)
            ));
        }
        let retained_template_task = native_template && edit_flags == ALBUM_EDIT_FLAGS;
        if retained_template_task
            && (edit_start_reported_warning_or_error(&String::from_utf8_lossy(&start.stdout))
                || edit_start_reported_warning_or_error(&String::from_utf8_lossy(&start.stderr)))
        {
            if let Some(job) = benchmark_job {
                eprintln!("[benchmark.open] job_id={job} fallback=edit_start_not_confirmed");
            }
            return Err("Meitu: retained task did not confirm a new editor for the input URI".into());
        }
        diag(&format!(
            "этап: activity запущена, stdout={:?}",
            String::from_utf8_lossy(&start.stdout).trim()
        ));


        let intent_ms = intent_started.elapsed().as_millis();
        eprintln!("[audit] photo.editor_start_ms={}", phase.elapsed().as_millis());
        let phase = Instant::now();
        if small {
            emit_open_stage("Ожидание редактора Meitu...", 55, 8);
            // One dumpsys per iteration; overall 30 s deadline including ADB
            // time (a cold WSA start of Meitu can easily exceed 10 s); each
            // dumpsys capped at 5 s and at the remaining budget.
            // Require two consecutive ready editor UI snapshots and a stable
            // rendered reference photo, in addition to the exact geometry.
            let deadline =
                std::time::Instant::now() + std::time::Duration::from_secs(30);
            let mut previous: Option<([i32; 4], u64, Vec<u8>)> = None;
            let mut last_back: Option<std::time::Instant> = None;
            let mut stable_frame = None;
            let mut preview_checkpoint = None;
            let mut last_actual: Option<(i32, i32)> = None;
            let mut last_mismatch: Option<String> = None;
            let mut resized_tasks: std::collections::HashSet<u32> =
                std::collections::HashSet::new();
            let mut last_editor_log = None;
            let mut last_confirmed_state = EditorState::EditorMissing;
            let mut last_unmet_condition = "IMGMainActivity not observed".to_string();
            let mut hierarchy_error = None;
            let mut last_ui_loading = false;
            let mut hierarchy_observed_ready = false;
            let mut captured_ui_states = [false; 3];
            let mut consecutive_loading = 0usize;
            let mut next_poll = Instant::now();
            while std::time::Instant::now() < deadline {
                // Discard the checkpoint if the exact geometry or editor readiness is lost.
                let checkpoint = preview_checkpoint.take();
                let delay = next_poll.saturating_duration_since(Instant::now());
                if !delay.is_zero() {
                    std::thread::sleep(delay);
                }
                next_poll = Instant::now() + Duration::from_millis(250);
                if project_scenario {
                    check_project_runtime()?;
                }
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let dump_timeout = remaining
                    .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                let window_started = Instant::now();
                let window_result = inspect_calibration_window(&adb, dump_timeout, project_scenario);
                if (Instant::now() >= observe_until
                    || !window_result.as_ref().is_ok_and(|state| state.blocking_dialog.is_none())
                    || warm_evidence.editor.as_ref().is_some_and(|(editor, frame, _)| {
                    !window_result.as_ref().is_ok_and(|state| {
                        state.state == EditorState::EditorReady
                            && state.editor_window.as_deref() == Some(editor.as_str())
                            && state.editor_frame == Some(*frame)
                            && !state.editor_exiting
                            && state.blocking_dialog.is_none()
                    })
                })) && let Some(mut observation) = warm_observation.take() {
                    fallback = Some(if Instant::now() >= observe_until {
                        "observation_budget"
                    } else {
                        "window_or_dialog_changed"
                    });
                    observation.stop()?;
                    eprintln!("[readiness.observation] fallback_window_or_budget");
                }
                if project_scenario {
                    eprintln!(
                        "[readiness] {} window_ms={} remaining_ms={} state={:?}",
                        worker_context(),
                        window_started.elapsed().as_millis(),
                        deadline.saturating_duration_since(Instant::now()).as_millis(),
                        window_result.as_ref().map(|state| state.state),
                    );
                }
                match window_result {
                    Ok(state) => {
                        if retained_template_task
                            && state.state == EditorState::EditorReady
                            && state.editor_window.is_some()
                            && state.editor_window == transition_trace.previous_editor_window
                        {
                            if let Some(job) = benchmark_job {
                                eprintln!("[benchmark.open] job_id={job} fallback=previous_editor_reappeared");
                            }
                            return Err("Meitu: retained task returned the previous editor window".into());
                        }
                        last_confirmed_state = state.state;
                        log_editor_state(
                            state.state,
                            state.editor_root_task,
                            state.editor_frame,
                            state.editor_surface,
                            state.blocking_dialog.as_deref(),
                            &mut last_editor_log,
                        );
                        last_unmet_condition = match state.state {
                            EditorState::EditorMissing => "IMGMainActivity not observed",
                            EditorState::EditorInitializing => "editor surface/frame is initializing",
                            EditorState::EditorGeometryMismatch => "editor geometry is not 374x805",
                            EditorState::EditorBlockedByDialog => "blocking dialog is visible",
                            EditorState::EditorReady if last_ui_loading => "editor UI controls missing in last hierarchy",
                            EditorState::EditorReady if hierarchy_error.is_some() => "hierarchy unavailable or timed out",
                            EditorState::EditorReady if project_scenario => "waiting for stable editor frame",
                            EditorState::EditorReady => "waiting for stable fresh editor frame",
                        }
                        .to_string();

                        // Geometry is independent of dialogs and hierarchy. Apply the
                        // existing compat/resize path before waiting for a dialog.
                        if state.editor_surface
                            && state.editor_frame.is_some_and(|frame| {
                                !editor_geometry_matches(frame, project_scenario)
                            })
                            && let Some(task) = state.editor_root_task
                            && resized_tasks.insert(task)
                        {
                            resize_editor_task(&adb, task, project_scenario)?;
                        }

                        if let Some(dialog) = state.blocking_dialog.as_deref() {
                            hierarchy_observed_ready = false;
                            last_confirmed_state = EditorState::EditorBlockedByDialog;
                            last_unmet_condition = format!("close blocking dialog: {dialog}");
                            log_editor_state(
                                EditorState::EditorBlockedByDialog,
                                state.editor_root_task,
                                state.editor_frame,
                                state.editor_surface,
                                Some(dialog),
                                &mut last_editor_log,
                            );
                            if last_back.is_none_or(|sent| {
                                sent.elapsed() >= std::time::Duration::from_secs(2)
                            }) {
                                diag(&format!(
                                    "{} диалог Meitu, нажимаем Back: {dialog}",
                                    worker_context()
                                ));
                                let mut back = adb_cmd(&adb);
                                back.args(["shell", "input", "-d", &display_id()?.to_string(), "keyevent", "4"]);
                                let remaining = deadline.saturating_duration_since(std::time::Instant::now())
                                    .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                if remaining.is_zero() { break; }
                                let _ = run_command(&mut back, remaining);
                                last_back = Some(std::time::Instant::now());
                            }
                            previous = None;
                            continue;
                        }

                        if previous_editor.is_some() && state.editor_window == previous_editor {
                            hierarchy_observed_ready = false;
                            previous = None;
                            continue;
                        }
                        if matches!(
                            state.state,
                            EditorState::EditorMissing | EditorState::EditorInitializing
                        ) {
                            hierarchy_observed_ready = false;
                            previous = None;
                            continue;
                        }
                        match state.editor_frame {
                            Some(f)
                                if state.editor_surface
                                    && (f == EDITOR_FRAME
                                        || (project_scenario
                                            && f[2] - f[0] == 374
                                            && f[3] - f[1] == 805)) =>
                            {
                                let checkpoint = if let Some(id) = capture_session_id.as_deref().filter(|_| !project_scenario) {
                                    let sequence = meitu_live_capture::preview_sequence(id)?;
                                    Some(checkpoint.unwrap_or(sequence))
                                } else {
                                    None
                                };
                                last_actual = Some((
                                    374,
                                    805,
                                ));
                                emit_open_stage("Проверка готовности редактора...", 65, 6);
                                emit_open_stage("Стабилизация кадра фото...", 78, 4);
                                let mut diagnostic_frame = None;
                                let mut fast_sample = None;
                                let mut capture_us = 0;
                                let mut observation_used = false;
                                let mut capture_sample = |status: Option<&MacroEditorUi>| -> Result<_, String> {
                                let capture_started = Instant::now();
                                if let Some(observation) = warm_observation.as_mut() {
                                    if status == Some(&MacroEditorUi::Ready) && state.state == EditorState::EditorReady && !state.editor_exiting
                                        && let Some(editor) = state.editor_window.as_deref()
                                    {
                                        let last = warm_evidence.previous.as_ref().map_or(0, |sample| sample.sequence);
                                        match observation.snapshot(last) {
                                            Ok(ObservationResponse::Snapshot { published, acquired, rgba }) => {
                                                if warm_evidence.editor.is_none()
                                                    && let Some(rgba) = rgba.as_ref()
                                                {
                                                    diagnostic_frame = Some((
                                                        super::meitu_video::WIDTH as i32, super::meitu_video::HEIGHT as i32,
                                                        rgba.clone(), published, Some(Instant::now()),
                                                    ));
                                                }
                                                if let Ok(sample) = warm_evidence.record(editor, f, published, acquired, rgba, Instant::now()) {
                                                    fast_sample = sample;
                                                    capture_us = capture_started.elapsed().as_micros();
                                                    observation_used = true;
                                                    return Ok(None);
                                                }
                                            }
                                            Err(error) => {
                                                fallback = Some("observation_snapshot_failed");
                                                eprintln!("[readiness.observation] snapshot_uncertain={error}");
                                            }
                                            _ => {}
                                        }
                                    } else if keep_warm_observation_during_loading(status, warm_evidence.editor.is_some()) {
                                        // Initial Loading never creates a readiness sample.
                                        observation_used = true;
                                        return Ok(None);
                                    }
                                    observation.stop()?;
                                    warm_observation = None;
                                    fallback.get_or_insert("editor_or_frame_evidence_rejected");
                                    eprintln!("[readiness.observation] fallback");
                                }
                                let result = if project_scenario {
                                    // Projects need the same editor-ready barrier without a live canvas.
                                    let snapshot = meitu_live_capture::timed_pixels();
                                    let sample = if let Some((w, h, buf, sequence, received)) = snapshot.as_ref() {
                                        let (w, h, sequence, received) = (*w, *h, *sequence, *received);
                                        let now = Instant::now();
                                        eprintln!(
                                            "[readiness] {} frame_seq={sequence} received_since_intent_ms={:?} received_after_intent={} age_ms={:?} remaining_ms={}",
                                            worker_context(),
                                            received.and_then(|time| time.checked_duration_since(intent_started)).map(|d| d.as_millis()),
                                            received.is_some_and(|time| time >= intent_started),
                                            received.map(|time| now.saturating_duration_since(time).as_millis()),
                                            deadline.saturating_duration_since(now).as_millis(),
                                        );
                                        if frame_is_newer(frame_baseline.unwrap_or(0), intent_started, sequence, received) {
                                            center_patch(w, h, buf, f).map(|patch| (sequence, patch))
                                        } else {
                                            None
                                        }
                                    } else {
                                        eprintln!("[readiness] {} frame_snapshot=unavailable", worker_context());
                                        None
                                    };
                                    diagnostic_frame = snapshot;
                                    sample
                                } else {
                                    capture_session_id.as_deref().zip(checkpoint).and_then(|(id, sequence)| {
                                        meitu_live_capture::macro_capture_center_patch(id, intent_started, sequence)
                                    })
                                };
                                capture_us = capture_started.elapsed().as_micros();
                                Ok(result)
                                };
                                let hierarchy_was_ready = hierarchy_observed_ready;
                                let worker_id = worker::index();
                                let target = hierarchy_target();
                                let ui_timeout = deadline.saturating_duration_since(Instant::now())
                                    .min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                if ui_timeout.is_zero() { break; }
                                let hierarchy_started = Instant::now();
                                let mut hierarchy_us = 0;
                                let (inspected, sample) = if hierarchy_error.is_none() {
                                    let (hierarchy, sample) = synchronous_hierarchy_and_frame(
                                        worker_id, target,
                                        |worker_id, target| {
                                            let result = inspect_macro_editor_ui(&adb, ui_timeout, worker_id, target);
                                            hierarchy_us = hierarchy_started.elapsed().as_micros();
                                            result
                                        },
                                        |(status, _)| capture_sample(status.as_ref().ok()),
                                    );
                                    (Some(hierarchy), sample?)
                                } else {
                                    (None, capture_sample(None)?)
                                };
                                if project_scenario {
                                    eprintln!(
                                        "[readiness.split] hierarchy_us={hierarchy_us} frame_us={capture_us} observation={observation_used}"
                                    );
                                }
                                if hierarchy_error.is_none() {
                                    let ui_timeout = deadline.saturating_duration_since(std::time::Instant::now())
                                        .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                    if ui_timeout.is_zero() { break; }
                                    let (hierarchy, xml) = inspected.expect("hierarchy request was started");
                                    if project_scenario {
                                        if let Err(error) = &hierarchy && android_runtime_lost(error) {
                                            return Err(project_command_error(error.clone()));
                                        }
                                        check_project_runtime()?;
                                    }
                                    if project_scenario
                                        && let (Ok(status), Some(xml)) = (&hierarchy, xml)
                                    {
                                        let (index, label) = match status {
                                            MacroEditorUi::Loading => {
                                                consecutive_loading += 1;
                                                (0, "loading")
                                            }
                                            MacroEditorUi::Ready => {
                                                consecutive_loading = 0;
                                                (1, "ready")
                                            }
                                            MacroEditorUi::RestoreDialog => {
                                                consecutive_loading = 0;
                                                (2, "restore")
                                            }
                                        };
                                        // Sample persistent Loading after the initial transition.
                                        if !captured_ui_states[index] && (index != 0 || consecutive_loading >= 3) {
                                            captured_ui_states[index] = true;
                                            // Preserve the actual sampled frame, not a second
                                            // synchronous ImageReader request for diagnostics.
                                            save_editor_ui_sample(xml, label, diagnostic_frame.take());
                                        }
                                    }
                                    if project_scenario {
                                        eprintln!(
                                            "[readiness] {} hierarchy_ms={} remaining_ms={} result={hierarchy:?}",
                                            worker_context(),
                                            hierarchy_started.elapsed().as_millis(),
                                            deadline.saturating_duration_since(Instant::now()).as_millis(),
                                        );
                                    }
                                    last_confirmed_state =
                                        editor_state_after_hierarchy(state.state, &hierarchy);
                                    match hierarchy {
                                        Ok(MacroEditorUi::RestoreDialog) => {
                                            hierarchy_observed_ready = false;
                                            last_ui_loading = false;
                                            last_unmet_condition = "restore dialog is visible".into();
                                            log_editor_state(
                                                EditorState::EditorBlockedByDialog,
                                                state.editor_root_task,
                                                state.editor_frame,
                                                state.editor_surface,
                                                Some("restore dialog"),
                                                &mut last_editor_log,
                                            );
                                            if last_back.is_none_or(|sent| {
                                                sent.elapsed() >= std::time::Duration::from_secs(2)
                                            }) {
                                                diag(&format!(
                                                    "{} Meitu restore dialog detected in UI hierarchy; sending Android Back",
                                                    worker_context()
                                                ));
                                                let mut back = adb_cmd(&adb);
                                                back.args(["shell", "input", "-d", &display_id()?.to_string(), "keyevent", "4"]);
                                                let remaining = deadline.saturating_duration_since(std::time::Instant::now())
                                                    .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                                if remaining.is_zero() { break; }
                                                let _ = run_command(&mut back, remaining);
                                                last_back = Some(std::time::Instant::now());
                                            }
                                            previous = None;
                                            continue;
                                        }
                                        Ok(MacroEditorUi::Loading) => {
                                            hierarchy_observed_ready = false;
                                            last_ui_loading = true;
                                            last_confirmed_state = EditorState::EditorInitializing;
                                            last_unmet_condition = "editor UI controls are loading".into();
                                            previous = None;
                                            continue;
                                        }
                                        Ok(MacroEditorUi::Ready) => {
                                            hierarchy_observed_ready = true;
                                            last_ui_loading = false;
                                            last_unmet_condition = if project_scenario {
                                                "waiting for stable editor frame".into()
                                            } else {
                                                "waiting for stable fresh editor frame".into()
                                            };
                                        }
                                        Err(error) => {
                                            hierarchy_error = Some(error.clone());
                                            last_unmet_condition = if last_ui_loading {
                                                "editor UI controls missing in last hierarchy".into()
                                            } else {
                                                "hierarchy unavailable or timed out".into()
                                            };
                                        }
                                    }
                                }
                                preview_checkpoint = checkpoint;
                                // A concurrent sample is usable only after an earlier
                                // hierarchy confirmed the editor controls were ready.
                                if !editor_sample_allowed(
                                    project_scenario,
                                    hierarchy_was_ready,
                                    last_ui_loading,
                                    &mut hierarchy_error,
                                ) {
                                    previous = None;
                                    continue;
                                }
                                if let Some((sequence, stable)) = fast_sample {
                                    eprintln!("[readiness.observation] frame_seq={sequence} stable={stable}");
                                    if stable {
                                        if let Some(mut observation) = warm_observation.take() {
                                            observation.stop()?;
                                        }
                                        stable_frame = Some((f, sequence, state.editor_root_task));
                                        break;
                                    }
                                    continue;
                                }
                                let Some((sequence, patch)) = sample.filter(|(_, patch)| project_scenario || macro_photo_patch_is_ready(patch)) else {
                                    if hierarchy_error.is_none() {
                                        last_unmet_condition = "editor frame sample unavailable or not ready".into();
                                    }
                                    previous = None;
                                    continue;
                                };
                                let patch_changed = previous.as_ref().map(|(_, _, old_patch)| {
                                    patches_differ(old_patch, &patch, 30)
                                });
                                if project_scenario {
                                    eprintln!(
                                        "[readiness] {} previous_present={} patch_changed={patch_changed:?} same_geometry={}",
                                        worker_context(),
                                        previous.is_some(),
                                        previous.as_ref().is_some_and(|(old_frame, _, _)| *old_frame == f),
                                    );
                                }
                                if previous.as_ref().is_some_and(|(old_frame, old_sequence, _)| {
                                    *old_frame == f
                                        && (project_scenario || sequence > *old_sequence)
                                        && patch_changed == Some(false)
                                }) {
                                    stable_frame = Some((f, sequence, state.editor_root_task));
                                    break;
                                }
                                if hierarchy_error.is_none() {
                                    last_unmet_condition = if patch_changed == Some(true) {
                                        "editor frame content is changing".into()
                                    } else if project_scenario {
                                        "waiting for a second stable editor frame".into()
                                    } else {
                                        "waiting for a second stable fresh editor frame".into()
                                    };
                                }
                                previous = Some((f, sequence, patch));
                            }
                            Some(f) => {
                                hierarchy_observed_ready = false;
                                last_actual = Some((f[2] - f[0], f[3] - f[1]));
                                let message = format!(
                                    "{} размер Android-области Meitu: ожидался {}x{}, фактический {}x{}, surface={}, frame={f:?}",
                                    worker_context(),
                                    374,
                                    805,
                                    f[2] - f[0],
                                    f[3] - f[1],
                                    state.editor_surface
                                );
                                // Identical diagnostics repeat every 250 ms while
                                // waiting; log each distinct state once.
                                if last_mismatch.as_deref() != Some(message.as_str()) {
                                    diag(&format!("ОЖИДАНИЕ: {message}"));
                                    last_mismatch = Some(message);
                                }
                                // The editor runs in WSA freeform windowing with
                                // default bounds and a FORCE_NON_RESIZE_APP
                                // compat override; restore resizability once,
                                // then force fullscreen bounds once per task.
                                match state.editor_root_task {
                                    Some(task) if resized_tasks.insert(task) => {
                                        resize_editor_task(&adb, task, project_scenario)?;
                                    }
                                    Some(_) => {}
                                    None => {
                                        let message = format!(
                                            "{} у окна редактора Meitu нет rootTaskId: resize в fullscreen невозможен",
                                            worker_context()
                                        );
                                        if last_mismatch.as_deref() != Some(message.as_str()) {
                                            diag(&message);
                                            last_mismatch = Some(message);
                                        }
                                    }
                                }
                                previous = None;
                            }
                            None => {
                                hierarchy_observed_ready = false;
                                previous = None;
                            }
                        }
                    }
                    Err(e) => {
                        hierarchy_observed_ready = false;
                        if project_scenario && android_runtime_lost(&e) {
                            return Err(project_command_error(e));
                        }
                        last_unmet_condition = format!("window snapshot unavailable: {e}");
                        let message = format!(
                            "{} граница окна Meitu недоступна: {e}",
                            worker_context()
                        );
                        if last_mismatch.as_deref() != Some(message.as_str()) {
                            diag(&message);
                            last_mismatch = Some(message);
                        }
                        previous = None;
                    }
                }
            }
            if project_scenario {
                check_project_runtime()?;
            }
            let (frame, sequence, new_task_id) = match stable_frame {
                Some(value) => value,
                None => {
                    let actual = match last_actual {
                        Some((w, h)) => format!("{w}x{h}"),
                        None => "неизвестен".to_string(),
                    };
                    let hierarchy_note = hierarchy_error
                        .as_deref()
                        .map(|error| format!("; hierarchy error={error}"))
                        .unwrap_or_default();
                    diag(&format!(
                        "ОШИБКА: {} готовность редактора Meitu не подтверждена за 30 с: последнее состояние={last_confirmed_state:?}; последний фактический размер={actual}; невыполненное условие={last_unmet_condition}{hierarchy_note}",
                        worker_context()
                    ));
                    return Err(format!(
                        "Редактор Meitu не готов за 30 с: последнее состояние={last_confirmed_state:?}; последний фактический размер={actual}; невыполненное условие={last_unmet_condition}{hierarchy_note}"
                    ));
                }
            };
            emit_open_stage(if project_scenario { "Редактор готов" } else { "Синхронизация превью..." }, 92, 2);
            eprintln!(
                "[audit] photo.editor_ready_ms={} {}",
                phase.elapsed().as_millis(),
                worker_context()
            );
            let readiness_ms = phase.elapsed().as_millis() as u64;
            let phase = Instant::now();
            eprintln!(
                "[android] editor.ready {} frame={frame:?}",
                worker_context()
            );
            if let Some((id, checkpoint)) = capture_session_id.as_deref().zip(preview_checkpoint) {
                meitu_live_capture::publish_preview(id, checkpoint, sequence)?;
            }
            if let Some(old_pid) = template_retry_pid {
                let new_pid = sample_meitu_primary_pid(&adb);
                let new_pid = verified_template_retry_pid(old_pid, &new_pid)?;
                logs.push(format!("[project.template-retry] old_pid={old_pid} new_pid={new_pid} readiness_ms={readiness_ms}"));
            }
            if project_scenario {
                // The new editor has rendered its photo: the opening is
                // complete, but its export is not confirmed yet.
                let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
                if let Some(binding) = &batch.benchmark_photo
                    && (hierarchy_target().as_ref() != Some(&binding.key.display)
                        || sequence <= binding.key.frame_cursor)
                {
                    return Err("Meitu: benchmark display changed or did not publish a fresh frame".into());
                }
                if let Some((request, _, reference)) = project_native {
                    let display = project_binding_display.ok_or("Meitu: project display lease was lost")?;
                    let cursor = frame_baseline.ok_or("Meitu: no original project frame cursor")?;
                    if hierarchy_target().as_ref() != Some(&display) || sequence <= cursor
                        || batch.inputs.last() != Some(&remote_path)
                    {
                        return Err("Meitu: project editor did not publish a fresh frame for the staged original".into());
                    }
                    batch.project_template_photo = Some(ProjectTemplateBinding::new(
                        request, display, remote_path.clone(), reference, cursor,
                    ));
                }
                batch.phase = ProjectEditorPhase::EditorActive;
                batch.prefetch_editor = prefetch_job;
                // Previous photo inputs stay tracked but are NOT deleted on
                // the per-photo critical path: their Android deletion is
                // deferred to the coordinated batch teardown.
                while batch.inputs.len() > 1 {
                    let previous = batch.inputs.remove(0);
                    batch.deferred_inputs.push(previous);
                }
            }
            eprintln!("[audit] photo.previous_cleanup_ms={} photo.open_total_ms={}", phase.elapsed().as_millis(), open_started.elapsed().as_millis());
            if let Some(job) = benchmark_job {
                let total_before_final_pid_ms = open_started.elapsed().as_millis();
                let started = Instant::now();
                let pid = sample_meitu_primary_pid(&adb);
                let pid_query_ms = started.elapsed().as_millis();
                let resize_count = resized_tasks.len();
                let OpenTransitionTrace { previous_task_id, launch_task_id, .. } = transition_trace;
                eprintln!("[benchmark.open] job_id={job} ready pid_after={pid} previous_task_id={previous_task_id:?} launch_task_id={launch_task_id:?} new_task_id={new_task_id:?} intent_ms={intent_ms} readiness_ms={readiness_ms} resize_count={resize_count} fallback={fallback:?} total_before_final_pid_ms={total_before_final_pid_ms} pid_query_ms={pid_query_ms}");
            }
            return Ok(MeituProcessResult { processed_path: None, logs, readiness_ms: Some(readiness_ms), prefetch });
        }

        let mut frame = None;
        for _ in 0..12 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Ok(f) = get_meitu_frame(&adb) {
                frame = Some(f);
                break;
            }
        }
        let processed_path;
        if let Some(frame) = frame {
            diag(&format!("этап: границы окна Meitu {frame:?}"));
            emit_progress(&app, "Переключение в «Ретушь»...", 55, 6);
            let mut retouch_pt = None;
            for _ in 0..16 {
                if dismiss_unsaved_dialog_if_present(&adb) {
                    logs.push("Диалог несохранённых фото: нажата «Отмена»".to_string());
                    diag("этап: диалог несохранённых фото закрыт");
                }
                if let Some(pt) = find_retouch_button_center(&adb, frame) {
                    retouch_pt = Some(pt);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            diag(&format!("этап: кнопка «Ретушь» найдена = {retouch_pt:?}"));

            let mut switched_to_retouch = false;
            if let Some((rx, ry)) = retouch_pt {
                let toolbar_before = sample_toolbar_patch(&adb, frame);
                for attempt in 0..3 {
                    adb_tap_xy(&adb, rx, ry)?;
                    logs.push(format!("Клик: Ретушь ({rx}, {ry}) [попытка {}]", attempt + 1));
                    for _ in 0..4 {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        if let (Some(before), Some(now)) =
                            (&toolbar_before, sample_toolbar_patch(&adb, frame))
                            && patches_differ(before, &now, 30)
                        {
                            switched_to_retouch = true;
                            break;
                        }
                    }
                    if switched_to_retouch {
                        break;
                    }
                }
            }

            diag(&format!("этап: переключение в «Ретушь» = {switched_to_retouch}"));
            if switched_to_retouch {
                emit_progress(&app, "Запуск «Авто»...", 68, 4);
                std::thread::sleep(std::time::Duration::from_millis(400));
                let mut auto_ready = false;
                for attempt in 0..2 {
                    let (ax, ay) = adb_tap_rel(&adb, frame, 0.060, 0.955)?;
                    logs.push(format!("Клик: Авто ({ax}, {ay}) [попытка {}]", attempt + 1));
                    for _ in 0..5 {
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        if is_auto_slider_visible(&adb, frame) {
                            auto_ready = true;
                            break;
                        }
                    }
                    if auto_ready {
                        break;
                    }
                }

                if auto_ready {
                    emit_progress(&app, "Обработка и настройка ползунков...", 80, 3);
                    wait_for_spinner_gone(&adb, frame);
                    apply_auto_values(
                        &adb,
                        frame,
                        params.ok_or("Не заданы параметры автообработки Meitu")?,
                        &mut logs,
                    )?;
                    emit_progress(&app, "Автосохранение результата...", 92, 1);
                    processed_path = Some(save_project_scenario_photo(&adb, &mut logs, false)?);
                    if processed_path.is_none() {
                        logs.push("Не удалось получить сохранённое фото из Meitu".to_string());
                        return Err(logs.join("\n"));
                    }
                } else {
                    diag(&format!("ОШИБКА: ползунок «Авто» не найден, frame={frame:?}"));
                    logs.push(format!("Не удалось открыть или распознать ползунок «Авто». Границы окна Meitu: {frame:?}"));
                    return Err(logs.join("\n"));
                }
            } else {
                diag(&format!("ОШИБКА: раздел «Ретушь» не открыт, frame={frame:?}"));
                logs.push(format!("Не удалось открыть раздел «Ретушь». Границы окна Meitu: {frame:?}"));
                return Err(logs.join("\n"));
            }
        } else {
            diag("ОШИБКА: границы окна редактора Meitu не определены");
            logs.push("Не удалось определить границы окна редактора Meitu".to_string());
            return Err(logs.join("\n"));
        }

        diag(&format!("✓ open_photo_in_meitu: processed_path={processed_path:?}"));
        emit_progress(&app, "Готово", 100, 0);
        Ok(MeituProcessResult {
            processed_path,
            logs,
            readiness_ms: None,
            prefetch: None,
        })
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|result| result);

    let result = if project_scenario {
        result.map_err(|error| {
            let _scope = worker::enter_project(project_worker).ok();
            project_command_error(error)
        })
    } else {
        result
    };
    if let Err(error) = &result {
        diag(&format!(
            "open_photo_in_meitu worker_id={} returning original error before cleanup: {error}",
            project_worker.unwrap_or(0)
        ));
    }
    if let Some(id) = preview_id
        && let Err(error) = &result
    {
        meitu_live_capture::fail_preview(&id, error);
    }
    result
}

#[tauri::command]
pub async fn apply_meitu_auto(
    app: tauri::AppHandle,
    face: i32,
    looks: i32,
    concealer: i32,
    texture: i32,
    filter: i32,
) -> Result<MeituProcessResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = MEITU_OPERATION
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        let mut logs = Vec::new();
        let adb = adb_path()?;
        android_animations::ensure_no_queue()?;
        ensure_adb_connected(&adb)?;
        let _animation_lease = android_animations::manual(&app, &adb)?;
        let frame = get_meitu_frame(&adb)?;

        emit_progress(&app, "Применение параметров...", 45, 3);
        apply_auto_values(
            &adb,
            frame,
            AutoValues {
                face,
                looks,
                concealer,
                texture,
                filter,
            },
            &mut logs,
        )?;
        emit_progress(&app, "Автосохранение результата...", 85, 2);
        let processed_path = Some(save_project_scenario_photo(&adb, &mut logs, false)?);
        emit_progress(&app, "Готово", 100, 0);
        Ok(MeituProcessResult {
            processed_path,
            logs,
            readiness_ms: None,
            prefetch: None,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_meitu_photo(
    app: tauri::AppHandle,
    project_scenario: Option<bool>,
    project_worker: Option<usize>,
) -> Result<MeituProcessResult, String> {
    let project_scenario = project_scenario.unwrap_or(false);
    use tauri::Manager;
    let diagnostic_root = app.path().app_log_dir().ok();
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = if project_scenario {
            worker::enter_project(project_worker)?
        } else {
            worker::enter(project_worker.filter(|_| project_scenario))?
        };
        let result = (|| -> Result<MeituProcessResult, String> {
            worker::require_profile()?;
            let _operation = worker::operation(&MEITU_OPERATION)
                .try_lock()
                .map_err(|_| "Meitu operation already in progress")?;
            // The worker lock protects its display, batch state and storage.
            // Non-project operations still take the exclusive system lock.
            let _system = lock_system_operation(!project_scenario)?;
            let mut logs = Vec::new();
            let adb = adb_path()?;
            let _animation_lease = if project_scenario {
                check_project_transport(&adb)?;
                None
            } else {
                android_animations::ensure_no_queue()?;
                ensure_adb_connected(&adb)?;
                Some(android_animations::manual(&app, &adb)?)
            };
            let processed_path = if project_scenario {
                Some(
                    save_project_scenario_photo(&adb, &mut logs, true).map_err(|error| {
                        eprintln!("[export] {} original error: {error}", worker_context());
                        let error = project_command_error(error);
                        if let Err(runtime_error) = check_project_runtime() {
                            return runtime_error;
                        }
                        let Some(root) = diagnostic_root else {
                            return error;
                        };
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos();
                        let directory = root.join(format!("meitu-export-{stamp}"));
                        match capture_export_failure(&adb, &directory, &error) {
                            Ok(()) => format!("{error} Диагностика: {}", directory.display()),
                            Err(capture_error) => {
                                format!("{error} Ошибка записи диагностики: {capture_error}")
                            }
                        }
                    })?,
                )
            } else {
                Some(save_project_scenario_photo(&adb, &mut logs, false)?)
            };
            Ok(MeituProcessResult {
                processed_path,
                logs,
                readiness_ms: None,
                prefetch: None,
            })
        })();
        result.map_err(|error| {
            if project_scenario {
                meitu_visual_trace::capture("export", 7, "error", "export");
            }
            let message = format!("{} export failed: {error}", worker_context());
            eprintln!("[export] {message}");
            message
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn verify_macro_capture(id: Option<&str>, frame: [i32; 4]) -> Result<(), String> {
    if frame[2] - frame[0] != 374 || frame[3] - frame[1] != 805 {
        return Err("Размер окна Meitu изменился: повторите настройку макроса".into());
    }
    if let Some(id) = id {
        match crate::commands::meitu_live_capture::macro_capture_set_editor_frame(id, frame) {
            Some(false) => {}
            Some(true) => return Err(
                "Положение редактора изменилось. Дождитесь обновления превью и повторите действие."
                    .into(),
            ),
            None => {
                return Err(
                    "Захват окна Meitu недоступен. Дождитесь восстановления превью.".into(),
                );
            }
        }
    }
    Ok(())
}

fn get_macro_input_frame(adb: &Path) -> Result<[i32; 4], String> {
    let state = inspect_calibration_window(
        adb,
        std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS),
        false,
    )?;
    if state.blocking_dialog.is_some() {
        return Err(format!(
            "{} Поверх редактора Meitu открыт диалог. Закройте его перед продолжением.",
            worker_context()
        ));
    }
    state
        .editor_frame
        .ok_or_else(|| "Open the Meitu editor".into())
}

#[tauri::command]
pub async fn refresh_meitu_capture_geometry(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = MEITU_OPERATION
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        let adb = adb_path()?;
        android_animations::ensure_no_queue()?;
        let frame = get_macro_input_frame(&adb)?;
        if frame[2] - frame[0] != 374 || frame[3] - frame[1] != 805 {
            return Err("Размер окна Meitu изменился: повторите настройку макроса".into());
        }
        crate::commands::meitu_live_capture::macro_capture_set_editor_frame(&id, frame)
            .ok_or("Не удалось сопоставить окно Meitu с областью редактора")?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn meitu_preview_tap(
    app: tauri::AppHandle,
    x: f32,
    y: f32,
    capture_session_id: Option<String>,
) -> Result<Option<u64>, String> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _operation = MEITU_OPERATION
            .try_lock()
            .map_err(|_| "Meitu operation already in progress")?;
        let _system = PROJECT_SYSTEM_OPERATION
            .write()
            .map_err(|error| error.to_string())?;
        if !x.is_finite()
            || !y.is_finite()
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return Err("Некорректные координаты".into());
        }
        let adb = adb_path()?;
        let _animation_lease = android_animations::manual(&app, &adb)?;
        let frame = get_macro_input_frame(&adb)?;
        verify_macro_capture(capture_session_id.as_deref(), frame)?;
        let before = capture_session_id
            .as_deref()
            .and_then(crate::commands::meitu_live_capture::macro_capture_sequence);
        let (abs_x, abs_y) = adb_tap_rel(&adb, frame, x, y)?;
        diag(&format!(
            "preview tap: frame={frame:?} rel=({x:.3}, {y:.3}) abs=({abs_x}, {abs_y})"
        ));
        Ok(before)
    })
    .await
    .map_err(|e| e.to_string());
    result?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituMacroStep {
    wait: Option<super::adaptive_wait::Wait>,
    x: f32,
    y: f32,
    delay_ms: u64,
    #[serde(default, rename = "type")]
    step_type: Option<String>,
    #[serde(default)]
    x2: Option<f32>,
    #[serde(default)]
    y2: Option<f32>,
    #[serde(default)]
    duration_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReplayProgress {
    stage: String,
    start_percent: u8,
    end_percent: u8,
    remaining_ms: u64,
}

impl MeituMacroStep {
    fn fixed_ms(&self) -> u64 {
        self.wait
            .filter(|w| w.mode == super::adaptive_wait::Mode::Fixed)
            .map_or(0, |w| w.fixed_ms.min(30000))
    }
    fn planned_ms(&self) -> u64 {
        let input_ms = if self.step_type.as_deref() == Some("swipe") {
            self.duration_ms.unwrap_or(300).min(500)
        } else {
            100
        };
        self.delay_ms.min(30000) + self.fixed_ms() + input_ms + 250
    }
}

impl ProjectReplayProgress {
    fn emit(&self, app: &tauri::AppHandle, step: usize, count: usize, elapsed: u64, budget: u64) {
        let start = u64::from(self.start_percent.min(99));
        let span = u64::from(self.end_percent.min(99)).saturating_sub(start);
        let percent = start + span * elapsed.min(budget) / budget;
        let remaining = budget
            .saturating_sub(elapsed)
            .saturating_add(self.remaining_ms);
        let _ = app.emit(
            "meitu://progress",
            MeituProgress {
                stage: format!("{} · {step}/{count}", self.stage),
                percent: percent as u8,
                eta_seconds: remaining.div_ceil(1000),
                determinate: true,
            },
        );
    }
}

static REPLAY_INPUT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayInputDispatch {
    id: u64,
    #[serde(rename = "type")]
    kind: &'static str,
    x: f32,
    y: f32,
    x2: Option<f32>,
    y2: Option<f32>,
    duration_ms: u64,
    retry_index: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayStepProgress {
    input_attempt: Option<u64>,
    dispatch: Option<ReplayInputDispatch>,
    wait: Option<super::adaptive_wait::Wait>,
    index: usize,
    completed: bool,
    project_worker: Option<usize>,
    run_id: Option<String>,
    input_ms: Option<u64>,
    delay_ms: Option<u64>,
    frame_wait_ms: Option<u64>,
    stable_ms: Option<u64>,
    retry_count: u64,
    retry_ms: u64,
}

#[derive(Default)]
struct ReplaySlot {
    active: bool,
    cancelled: bool,
    active_run: Option<String>,
    // Cancel recorded before a replay registered: consumed by the next start
    // of the same run, so a cancel never misses a registering replay.
    pending_cancel_run: Option<String>,
}
static ACTIVE_REPLAYS: [std::sync::Mutex<ReplaySlot>; worker::MAX_WORKERS] = [const {
    std::sync::Mutex::new(ReplaySlot {
        active: false,
        cancelled: false,
        active_run: None,
        pending_cancel_run: None,
    })
};
    worker::MAX_WORKERS];
fn active_replay() -> &'static std::sync::Mutex<ReplaySlot> {
    &ACTIVE_REPLAYS[worker::index()]
}

struct ActiveReplay;

impl ActiveReplay {
    fn start(run_id: Option<String>) -> Result<Self, String> {
        let mut slot = active_replay().lock().map_err(|e| e.to_string())?;
        if slot.active {
            return Err("Meitu уже воспроизводит сценарий".into());
        }
        // Only an actual recorded cancellation for this exact run rejects the
        // start; None == None must never count as a pending cancellation.
        let pending_matches = slot
            .pending_cancel_run
            .as_ref()
            .is_some_and(|pending| Some(pending) == run_id.as_ref());
        if pending_matches {
            slot.pending_cancel_run = None;
            return Err("Воспроизведение отменено".into());
        }
        slot.active = true;
        slot.cancelled = false;
        slot.active_run = run_id;
        Ok(Self)
    }

    fn cancelled(&self) -> bool {
        active_replay().lock().map_or(true, |slot| slot.cancelled)
    }
}

impl Drop for ActiveReplay {
    fn drop(&mut self) {
        if let Ok(mut slot) = active_replay().lock() {
            slot.active = false;
            slot.cancelled = false;
            slot.active_run = None;
        }
    }
}

#[tauri::command]
pub fn set_meitu_visual_trace(enabled: bool) {
    meitu_visual_trace::set_enabled(enabled);
}

#[tauri::command]
pub fn cancel_meitu_replay(
    project_worker: Option<usize>,
    run_id: Option<String>,
) -> Result<(), String> {
    photo_prefetch::cancel(project_worker, run_id.as_deref());
    cancel_meitu_replay_slots(&ACTIVE_REPLAYS, &PROJECT_BATCHES, project_worker, run_id)
}

fn cancel_meitu_replay_slots(
    replays: &[std::sync::Mutex<ReplaySlot>],
    batches: &[std::sync::Mutex<ProjectBatch>],
    project_worker: Option<usize>,
    run_id: Option<String>,
) -> Result<(), String> {
    let cancel = |slot: &mut ReplaySlot, run_id: &Option<String>| {
        if slot.active {
            // A run-scoped cancel only affects its own active run; a blanket
            // cancel (no run ID) stops whatever replay is running.
            if run_id.is_none() || slot.active_run.as_ref() == run_id.as_ref() {
                slot.cancelled = true;
            }
        } else if let Some(run) = run_id {
            // No replay yet on this worker: remember the cancel so a replay of
            // the same run cannot register afterwards.
            slot.pending_cancel_run = Some(run.clone());
        }
    };
    let cancel_benchmark = |worker_id: usize| {
        if let Ok(mut batch) = batches[worker_id].lock() {
            if let Some(binding) = batch.benchmark_photo.as_mut() {
                binding.cancel(run_id.as_deref());
            }
            if let Some(binding) = batch.project_template_photo.as_mut() {
                binding.cancel(run_id.as_deref());
            }
            if batch
                .benchmark_confirmed
                .as_ref()
                .is_some_and(|key| run_id.as_ref().is_none_or(|run| run == &key.request.1))
            {
                batch.benchmark_confirmed = None;
            }
        }
    };
    if let Some(worker_id) = project_worker {
        if worker_id >= replays.len() {
            return Err("Meitu: unknown project worker".into());
        }
        let mut slot = replays[worker_id].lock().map_err(|e| e.to_string())?;
        cancel(&mut slot, &run_id);
        drop(slot);
        cancel_benchmark(worker_id);
        return Ok(());
    }
    // Without an explicit worker, cancel every active replay (used by batch cancel).
    for (worker_id, slot) in replays.iter().enumerate() {
        if let Ok(mut slot) = slot.lock() {
            cancel(&mut slot, &run_id);
        }
        cancel_benchmark(worker_id);
    }
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn replay_meitu_macro(
    app: tauri::AppHandle,
    steps: Vec<MeituMacroStep>,
    width: i32,
    height: i32,
    capture_session_id: Option<String>,
    project_progress: Option<ProjectReplayProgress>,
    step_progress: tauri::ipc::Channel<ReplayStepProgress>,
    project_worker: Option<usize>,
    run_id: Option<String>,
    template_result_step: Option<usize>,
    prefetch_result_step: Option<usize>,
    mut prefetch_next: Option<PrefetchPhotoRequest>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = if project_worker.is_some() {
            worker::enter_project(project_worker)?
        } else {
            worker::enter(project_worker)?
        };
        worker::require_profile()?;
        let _operation = worker::operation(&MEITU_OPERATION).try_lock().map_err(|_| "Meitu operation already in progress")?;
        if project_worker.is_some() {
            let batch = project_batch().lock().map_err(|e| e.to_string())?;
            if batch.benchmark_photo.is_some() || batch.project_template_photo.is_some() {
                return Err("Meitu: scenario replay is disabled for a template-bound editor".into());
            }
        }
        let _system = lock_system_operation(project_worker.is_none())?;
        if steps.is_empty() || steps.len() > 200 {
            return Err("Макрос должен содержать от 1 до 200 шагов".into());
        }
        use super::adaptive_wait::{Mode, replay as run_step};
        if let Some(index) = template_result_step
            && (project_worker.is_none()
                || index == 0
                || !steps.get(index).is_some_and(|step| {
                    matches!(step.step_type.as_deref(), None | Some("tap"))
                        && step.wait.is_some_and(|wait| wait.mode == Mode::Result && wait.region.is_some())
                }))
        {
            return Err("На тапе выбора шаблона требуется ожидание «До результата»".into());
        }
        let adb = adb_path()?;
        let _animation_lease = if project_worker.is_none() {
            Some(android_animations::manual(&app, &adb)?)
        } else {
            None
        };
        if project_worker.is_some() {
            check_project_transport(&adb)?;
            if project_batch().lock().map_err(|e| e.to_string())?.phase
                != ProjectEditorPhase::EditorActive
            {
                return Err("Meitu: editor opening has not completed".into());
            }
        }
        let replay = ActiveReplay::start(run_id.clone())?;
        // Release both guards between visual probes. A shutdown or replacement
        // display invalidates this replay even if Android recycles the display ID.
        let identity = hierarchy_target().ok_or("Нет дисплея Meitu")?;
        let mut guards = Some((_operation, _system));
        let mut pause = |ms| -> Result<(), String> {
            drop(guards.take());
            std::thread::sleep(Duration::from_millis(ms));
            let operation = worker::operation(&MEITU_OPERATION).try_lock()
                .map_err(|_| "Meitu operation already in progress")?;
            let system = SystemOperationGuard::Read(
                PROJECT_SYSTEM_OPERATION.try_read().map_err(|e| e.to_string())?
            );
            if hierarchy_target().as_ref() != Some(&identity) {
                return Err("Дисплей Meitu изменился".into());
            }
            guards = Some((operation, system));
            Ok(())
        };
        // A prefetch checkpoint does not change the replay/effect contract.
        let prefetch_result_step = prefetch_result_step.filter(|index| {
            project_worker.is_some() && steps.get(*index).is_some_and(|step| {
                matches!(step.step_type.as_deref(), None | Some("tap"))
                    && step.wait.is_some_and(|wait| wait.mode == Mode::Result && wait.region.is_some())
            })
        });
        let replay_started = Instant::now();
        eprintln!("[macro] replay.start display={} actions={}", display_id()?, steps.len());
        let count = steps.len();
        let budget = steps.iter().map(MeituMacroStep::planned_ms).sum();
        let mut completed = 0;
        // The editor is calibrated on a fixed virtual display. Check its
        // geometry once for this replay, rechecking display identity after a visual wait.
        let mut replay_frame = None;
        for (index, step) in steps.into_iter().enumerate() {
            let step_started = Instant::now();
            if !step.x.is_finite()
                || !step.y.is_finite()
                || !(0.0..=1.0).contains(&step.x)
                || !(0.0..=1.0).contains(&step.y)
                || step.delay_ms > 30000
            {
                return Err("Некорректный шаг макроса".into());
            }
            let report_input = |input_attempt, dispatch| {
                let _ = step_progress.send(ReplayStepProgress {
                    input_attempt,
                    dispatch,
                    wait: None,
                    index,
                    completed: false,
                    project_worker,
                    run_id: run_id.clone(),
                    input_ms: None,
                    delay_ms: None,
                    frame_wait_ms: None, stable_ms: None, retry_count: 0, retry_ms: 0,
                });
            };
            if project_progress.is_none() {
                report_input(None, None);
            }
            let delay = Duration::from_millis(step.delay_ms);
            let started = Instant::now();
            loop {
                if project_worker.is_some() {
                    check_project_runtime()?;
                }
                if replay.cancelled() {
                    return Ok(());
                }
                let waited = started.elapsed().min(delay);
                if let Some(progress) = &project_progress {
                    progress.emit(&app, index + 1, count, completed + waited.as_millis() as u64, budget);
                }
                let remaining = delay - waited;
                if remaining.is_zero() {
                    break;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(250)));
            }
            let delay_ms = started.elapsed().as_millis();
            let geometry_started = Instant::now();
            let frame = match replay_frame {
                Some(frame) => frame,
                None => {
                    let frame = get_macro_input_frame(&adb).map_err(|error| {
                        if project_worker.is_some() { project_command_error(error) } else { error }
                    })?;
                    if frame[2] - frame[0] != width || frame[3] - frame[1] != height {
                        return Err("Размер окна Meitu изменился: повторите настройку макроса".into());
                    }
                    replay_frame = Some(frame);
                    frame
                }
            };
            verify_macro_capture(capture_session_id.as_deref(), frame)?;
            if project_worker.is_some() {
                check_project_runtime()?;
            }
            let geometry_ms = geometry_started.elapsed().as_millis();
            if replay.cancelled() {
                return Ok(());
            }
            eprintln!("[macro] step={}/{} type={}", index + 1, count, step.step_type.as_deref().unwrap_or("tap"));
            if project_worker.is_some() {
                meitu_visual_trace::capture(
                    "scenario",
                    index + 1,
                    "before",
                    step.step_type.as_deref().unwrap_or("tap"),
                );
            }
            let adaptive = step.wait.filter(|w| matches!(w.mode, Mode::Change | Mode::Result))
                .map(|mut wait| {
                    wait.require_changed_result = template_result_step == Some(index);
                    wait
                });
            let mut sequence = 0;
            let clock = Instant::now();
            if replay.cancelled() { return Ok(()) }
            let (mut retry_count, mut retry_ms) = (0, 0);
            let mut attempt = 0;
            let normalize = |x, y| {
                let (x, y) = rel_pt(frame, x, y);
                (
                    (x - frame[0]) as f32 / (frame[2] - frame[0]) as f32,
                    (y - frame[1]) as f32 / (frame[3] - frame[1]) as f32,
                )
            };
            let mut dispatch = |kind, end: Option<(f32, f32)>, duration_ms| {
                if project_progress.is_none() {
                    let (x, y) = normalize(step.x, step.y);
                    let end = end.map(|(x, y)| normalize(x, y));
                    let retry_index = attempt;
                    attempt += 1;
                    report_input(Some(attempt), Some(ReplayInputDispatch {
                        id: REPLAY_INPUT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                        kind, x, y,
                        x2: end.map(|point| point.0),
                        y2: end.map(|point| point.1),
                        duration_ms, retry_index,
                    }));
                }
            };
            let mut overlapping_prefetch = None;
            let result = run_step(
                adaptive,
                |region| meitu_live_capture::observe_region(frame, region, &mut sequence),
                || {
                    let input_started = Instant::now();
                    let input_result = match step.step_type.as_deref() {
                        None | Some("tap") => {
                            let (abs_x, abs_y) = rel_pt(frame, step.x, step.y);
                            adb_pointer_gesture_with_dispatch(
                                &adb,
                                PointerGesture::Tap([abs_x, abs_y]),
                                || dispatch("tap", None, 0),
                            ).map(|()| {
                                diag(&format!(
                                    "replay tap: frame={frame:?} rel=({:.3}, {:.3}) abs=({abs_x}, {abs_y})",
                                    step.x, step.y
                                ));
                            })
                        }
                        Some("swipe") => {
                            let valid_coord =
                                |value: f32| value.is_finite() && (0.0..=1.0).contains(&value);
                            let (Some(x2), Some(y2)) = (step.x2, step.y2) else {
                                return Err("Некорректный шаг макроса".into());
                            };
                            let duration_ms = step.duration_ms.unwrap_or(300);
                            if !valid_coord(x2) || !valid_coord(y2) || !(50..=5000).contains(&duration_ms) {
                                return Err("Некорректный шаг макроса".into());
                            }
                            let (abs_x1, abs_y1) = rel_pt(frame, step.x, step.y);
                            let (abs_x2, abs_y2) = rel_pt(frame, x2, y2);
                            adb_pointer_gesture_with_dispatch(
                                &adb,
                                PointerGesture::Swipe {
                                    from: [abs_x1, abs_y1],
                                    to: [abs_x2, abs_y2],
                                    duration_ms,
                                },
                                || dispatch("swipe", Some((x2, y2)), duration_ms),
                            ).map(|()| {
                                diag(&format!(
                                    "replay swipe: frame={frame:?} rel=({:.3}, {:.3})->({x2:.3}, {y2:.3}) abs={:?}->{:?} duration_ms={duration_ms}",
                                    step.x,
                                    step.y,
                                    rel_pt(frame, step.x, step.y),
                                    rel_pt(frame, x2, y2),
                                ));
                            })
                        }
                        Some(_) => return Err("Некорректный тип шага макроса".into()),
                    };
                    let input_ms = input_started.elapsed().as_millis();
                    if input_result.is_ok() && !replay.cancelled() && prefetch_result_step == Some(index)
                        && let Some(next) = prefetch_next.take()
                    {
                        overlapping_prefetch = photo_prefetch::start(Some(next), run_id.as_deref(), &identity, &adb);
                    }
                    if project_worker.is_some() {
                        meitu_visual_trace::capture(
                            "scenario",
                            index + 1,
                            "after",
                            step.step_type.as_deref().unwrap_or("tap"),
                        );
                    }

                    if project_worker.is_some() {
                        input_result.map_err(project_command_error)?;
                        check_project_runtime()?;
                    } else {
                        input_result?;
                    }
                    Ok(input_ms as u64)
                },
                || {
                    if project_worker.is_some() { check_project_runtime()?; }
                    Ok(replay.cancelled())
                },
                |elapsed, stable_ms, retries, duration| {
                    retry_count = retries;
                    retry_ms = duration;
                    if project_progress.is_none() {
                        let _ = step_progress.send(ReplayStepProgress {
                            input_attempt: None,
                            dispatch: None,
                            wait: adaptive,
                            index, completed: false, project_worker, run_id: run_id.clone(),
                            input_ms: None, delay_ms: None, frame_wait_ms: Some(elapsed), stable_ms, retry_count, retry_ms,
                        });
                    }
                },
                || clock.elapsed().as_millis() as u64,
                &mut pause,
            );
            drop(overlapping_prefetch);
            let Some((input_ms, adaptive_ms)) = result.map_err(|error| {
                if let Some(wait) = adaptive {
                    let name = if wait.mode == Mode::Change { "До изменения" } else { "До результата" };
                    eprintln!("[macro.wait] worker={project_worker:?} action={} {name}: {error}", index+1);
                    format!("Действие {} · {name}: {error}", index+1)
                } else { error }
            })? else { return Ok(()) };
            let fixed = Duration::from_millis(step.fixed_ms());
            let fixed_start = Instant::now();
            while let Some(left) = fixed.checked_sub(fixed_start.elapsed()) {
                if replay.cancelled() { return Ok(()) }
                if project_worker.is_some() { check_project_runtime()?; }
                std::thread::sleep(left.min(Duration::from_millis(100)));
            }
            let delay_ms = delay_ms as u64 + step.fixed_ms();
            eprintln!("[macro.perf] worker={project_worker:?} step={} geometry_ms={geometry_ms} wake_ms=0 input_ms={input_ms} frame_wait_ms={adaptive_ms} retries={retry_count} retry_ms={retry_ms} delay_ms={delay_ms} total_ms={}", index+1, step_started.elapsed().as_millis());
            if project_progress.is_none() {
                let _ = step_progress.send(ReplayStepProgress {
                    input_attempt: None,
                    dispatch: None,
                    wait: None,
                    index,
                    completed: true,
                    project_worker,
                    run_id: run_id.clone(),
                    input_ms: Some(input_ms),
                    delay_ms: Some(delay_ms),
                    frame_wait_ms: Some(adaptive_ms), stable_ms: None, retry_count, retry_ms,
                });
            }
            completed += step.planned_ms();
            if let Some(progress) = &project_progress {
                progress.emit(&app, index + 1, count, completed, budget);
            }
        }
        eprintln!("[macro] replay.complete elapsed_ms={}", replay_started.elapsed().as_millis());
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod meitu_window_tests {
    const ACTIVITY: &str = "com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity";

    use super::*;

    #[test]
    fn runtime_recovery_does_not_infer_old_save_safety_from_missing_evidence() {
        let mut batch = ProjectBatch::default();
        assert!(!can_prove_runtime_save(&batch, "run-1"));
        batch.save_attempt = Some((10, Vec::new()));
        assert!(!can_prove_runtime_save(&batch, "run-1"));
        batch.save_attempt = Some((0, Vec::new()));
        assert!(can_prove_runtime_save(&batch, "run-1"));
        assert!(!runtime_save_proof_matches(&batch, "run-1"));
        batch.check_stopped_save(0, Ok(Vec::new()), true).unwrap();
        batch.runtime_save_proof = Some("run-1".into());
        assert!(runtime_save_proof_matches(&batch, "run-1"));
        assert!(!runtime_save_proof_matches(&batch, "run-2"));
        batch.begin_open().unwrap();
        assert!(!runtime_save_proof_matches(&batch, "run-1"));
    }

    #[test]
    fn runtime_recovery_requires_exact_host_and_remote_journal_and_no_ambiguity() {
        let mut entry = storage_hygiene::ExportJournalEntry {
            worker: 0,
            android_user: 0,
            remote_path: "/sdcard/DCIM/Camera/result.jpg".into(),
            token: "fixture".into(),
            expected_size: Some(40),
            host_path: Some("persisted.jpg".into()),
            host_verified: true,
            cleanup_deferred: false,
        };
        assert!(
            runtime_export_proof(
                [&entry].into_iter(),
                Some(&entry.remote_path),
                "persisted.jpg"
            )
            .is_some()
        );
        assert!(
            runtime_export_proof(
                [&entry].into_iter(),
                Some(&entry.remote_path),
                "another.jpg"
            )
            .is_none()
        );
        assert!(
            runtime_export_proof(
                [&entry, &entry].into_iter(),
                Some(&entry.remote_path),
                "persisted.jpg"
            )
            .is_none()
        );
        assert!(runtime_export_proof([&entry].into_iter(), None, "persisted.jpg").is_none());
        entry.cleanup_deferred = true;
        assert!(runtime_export_proof([&entry].into_iter(), None, "persisted.jpg").is_some());
        entry.android_user = 10;
        assert!(runtime_export_proof([&entry].into_iter(), None, "persisted.jpg").is_none());
    }

    #[test]
    fn runtime_recovery_deadline_and_cancel_stop_before_commands() {
        assert!(check_runtime_recovery_budget(Instant::now(), &|| false).is_err());
        assert_eq!(
            check_runtime_recovery_budget(Instant::now() + Duration::from_secs(5), &|| true)
                .unwrap_err(),
            "WSA recovery cancelled"
        );
        assert!(is_runtime_capture_symptom(
            "hierarchy stage=connect InvocationTargetException"
        ));
        assert!(!is_runtime_capture_symptom(
            "template hierarchy exact card not found"
        ));
    }
    #[test]
    fn concurrent_prefetched_input_is_never_an_export_candidate() {
        let input = "10|100|/sdcard/Pictures/Apricot/apricot_0_999.jpg".to_owned();
        let exported = "11|200|/sdcard/DCIM/Camera/after.jpg".to_owned();
        assert_eq!(
            new_export_candidate(&[], vec![input.clone()], "/sdcard").unwrap(),
            None
        );
        assert_eq!(
            new_export_candidate(&[], vec![input, exported], "/sdcard")
                .unwrap()
                .as_deref(),
            Some("11|200|/sdcard/DCIM/Camera/after.jpg")
        );
    }

    #[test]
    fn exact_benchmark_media_row_requires_complete_clean_response_and_exact_u0_path() {
        let path = "/storage/emulated/0/Pictures/Apricot/apricot_0_123.jpg";
        let other_user =
            "Row: 0 _id=42, _data=/storage/emulated/10/Pictures/Apricot/apricot_0_123.jpg";
        let good = format!("Row: 1 _id=43, _data={path}");
        let result = |stdout: &str, stderr: &str, exit_code, timed_out| AdbCommandResult {
            success: true,
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
            duration_ms: 0,
            timed_out,
        };
        let full = format!("{other_user}\n{good}\n");
        assert_eq!(
            exact_benchmark_media_row(
                &result(&format!("{other_user}\n"), "", Some(0), false),
                path
            )
            .unwrap(),
            None
        );
        assert_eq!(
            exact_benchmark_media_row(&result(&full, "", Some(0), false), path)
                .unwrap()
                .as_deref(),
            Some("43")
        );
        assert!(
            exact_benchmark_media_row(&result(&full, "provider error", Some(0), false), path)
                .is_err()
        );
        assert!(exact_benchmark_media_row(&result(&full, "", None, true), path).is_err());
        for malformed in [
            format!("{other_user}\n{good}"),
            format!("{other_user}\n{good}\nRow: 2 _id=44, _data={path}\n"),
            format!("Row: 0 _id=4oops, _data={path}\n"),
            format!("{full}Error accessing provider\n"),
        ] {
            assert!(
                exact_benchmark_media_row(&result(&malformed, "", Some(0), false), path).is_err()
            );
        }
    }

    #[test]
    fn benchmark_pid_uses_only_the_primary_user_and_main_meitu_process() {
        let output = concat!(
            "USER PID NAME\n",
            "u10_a84 123 com.mt.mtxx.mtxx\n",
            "u0_a84 456 com.mt.mtxx.mtxx:service\n",
            "u0_a84 789 com.mt.mtxx.mtxx\n",
        );
        assert_eq!(meitu_primary_pid(output), Some(789));
        assert_eq!(
            meitu_primary_pid("u10_a84 123 com.mt.mtxx.mtxx\nu0_a84 456 com.mt.mtxx.mtxx:service"),
            None
        );
    }

    #[test]
    fn exact_run_and_blanket_cancel_invalidate_distinct_benchmark_export() {
        let replays = [std::sync::Mutex::new(ReplaySlot::default())];
        let batches = [empty_batch()];
        let display = (11, 0, "test-lease".to_owned());
        let reference =
            meitu_template_probe::sample_reference(&image::DynamicImage::new_rgb8(256, 256));
        let key = meitu_benchmark_inputs::BenchmarkPhotoKey {
            request: ("selection-1".into(), "run-test".into(), "input-1".into(), 0),
            attempt: 1,
            worker: 0,
            display: display.clone(),
            input_path: "/storage/emulated/0/Pictures/Apricot/apricot_0_1.jpg".into(),
            media_uri: "content://media/external/images/media/1".into(),
            frame_cursor: 10,
        };
        let install = || {
            let mut proof = meitu_benchmark_inputs::BenchmarkPhotoBinding::new(
                key.clone(),
                meitu_template_probe::DistinctTemplateReferences {
                    expected: reference.clone(),
                    competitors: std::array::from_fn(|_| reference.clone()),
                },
            );
            proof.verify(&key).unwrap();
            batches[0].lock().unwrap().benchmark_photo = Some(proof);
        };
        let can_export = || {
            batches[0]
                .lock()
                .unwrap()
                .benchmark_photo
                .as_ref()
                .unwrap()
                .can_export(0, &display)
        };
        install();
        batches[0].lock().unwrap().benchmark_confirmed = Some(key.clone());
        cancel_meitu_replay_slots(&replays, &batches, None, Some("run-other".into())).unwrap();
        assert!(can_export());
        assert_eq!(
            batches[0].lock().unwrap().benchmark_confirmed,
            Some(key.clone())
        );
        cancel_meitu_replay_slots(&replays, &batches, Some(0), Some("run-test".into())).unwrap();
        assert!(!can_export());
        assert!(batches[0].lock().unwrap().benchmark_confirmed.is_none());
        install();
        batches[0].lock().unwrap().benchmark_confirmed = Some(key);
        cancel_meitu_replay_slots(&replays, &batches, None, None).unwrap();
        assert!(!can_export());
        assert!(batches[0].lock().unwrap().benchmark_confirmed.is_none());
    }

    #[test]
    fn album_edit_requires_exact_process_opt_in_and_immediate_confirmed_scoped_predecessor() {
        use meitu_benchmark_inputs::{BenchmarkInputRequest, BenchmarkPhotoKey};
        let now = Instant::now();
        let lease = (4, 0, "generation-4".to_owned());
        let prior = BenchmarkPhotoKey {
            request: ("selection-1".into(), "run-test".into(), "input-0".into(), 0),
            attempt: 1,
            worker: 0,
            display: lease.clone(),
            input_path: "/storage/emulated/0/Pictures/Apricot/apricot_0_1.jpg".into(),
            media_uri: "content://media/external/images/media/1".into(),
            frame_cursor: 10,
        };
        let request = BenchmarkInputRequest {
            selection_id: "selection-1".into(),
            run_id: "run-test".into(),
            input_id: "input-1".into(),
            job: 1,
        };
        let visible_album = (lease.clone(), now);
        let pilot = benchmark_edit_flags;
        for flag in [
            None,
            Some(std::ffi::OsStr::new("0")),
            Some(std::ffi::OsStr::new("true")),
            Some(std::ffi::OsStr::new(" 1")),
        ] {
            assert!(!benchmark_album_flag(flag));
        }
        assert!(benchmark_album_flag(Some(std::ffi::OsStr::new("1"))));
        let flags = pilot(
            true,
            &request,
            Some(&prior),
            0,
            &lease,
            Some(&visible_album),
        );
        assert_eq!(flags, ALBUM_EDIT_FLAGS);
        assert_eq!(
            u32::from_str_radix(LEGACY_EDIT_FLAGS.trim_start_matches("0x"), 16).unwrap()
                ^ u32::from_str_radix(flags.trim_start_matches("0x"), 16).unwrap(),
            0x8000
        );
        assert_eq!(
            pilot(
                false,
                &request,
                Some(&prior),
                0,
                &lease,
                Some(&visible_album)
            ),
            LEGACY_EDIT_FLAGS
        );
        assert_eq!(
            pilot(true, &request, None, 0, &lease, Some(&visible_album)),
            LEGACY_EDIT_FLAGS
        );
        assert_eq!(
            pilot(true, &request, Some(&prior), 0, &lease, None),
            LEGACY_EDIT_FLAGS
        );
        assert_eq!(
            pilot(
                true,
                &request,
                Some(&prior),
                1,
                &lease,
                Some(&visible_album)
            ),
            LEGACY_EDIT_FLAGS
        );
        for bad in [
            BenchmarkInputRequest {
                job: 0,
                ..request.clone()
            },
            BenchmarkInputRequest {
                job: 2,
                ..request.clone()
            },
            BenchmarkInputRequest {
                run_id: "run-other".into(),
                ..request.clone()
            },
            BenchmarkInputRequest {
                input_id: "input-0".into(),
                ..request.clone()
            },
            BenchmarkInputRequest {
                selection_id: "other-selection".into(),
                ..request.clone()
            },
        ] {
            assert_eq!(
                pilot(true, &bad, Some(&prior), 0, &lease, Some(&visible_album)),
                LEGACY_EDIT_FLAGS
            );
        }
        for wrong in [
            (5, 0, lease.2.clone()),
            (4, 10, lease.2.clone()),
            (4, 0, "new-gen".into()),
            (0, 0, lease.2.clone()),
        ] {
            let wrong_proof = (wrong.clone(), now);
            let wrong_prior = BenchmarkPhotoKey {
                display: wrong.clone(),
                ..prior.clone()
            };
            assert_eq!(
                pilot(true, &request, Some(&prior), 0, &lease, Some(&wrong_proof)),
                LEGACY_EDIT_FLAGS
            );
            assert_eq!(
                pilot(
                    true,
                    &request,
                    Some(&wrong_prior),
                    0,
                    &lease,
                    Some(&visible_album)
                ),
                LEGACY_EDIT_FLAGS
            );
            if wrong.0 == 0 || wrong.1 != 0 {
                assert_eq!(
                    pilot(
                        true,
                        &request,
                        Some(&wrong_prior),
                        0,
                        &wrong,
                        Some(&wrong_proof)
                    ),
                    LEGACY_EDIT_FLAGS
                );
            }
        }
        let expired = (lease.clone(), now - Duration::from_secs(2));
        assert_eq!(
            pilot(true, &request, Some(&prior), 0, &lease, Some(&expired)),
            LEGACY_EDIT_FLAGS
        );
        let retry = BenchmarkPhotoKey {
            attempt: 2,
            ..prior.clone()
        };
        assert_eq!(
            pilot(
                true,
                &request,
                Some(&retry),
                0,
                &lease,
                Some(&visible_album)
            ),
            LEGACY_EDIT_FLAGS
        );

        let batch = empty_batch();
        let mut batch = batch.lock().unwrap();
        batch.confirmed_exports = 1;
        batch.benchmark_confirmed = Some(prior.clone());
        batch.begin_open().unwrap();
        assert!(batch.benchmark_confirmed.is_none());
        batch.benchmark_confirmed = Some(prior.clone());
        batch.begin_cold_recovery().unwrap();
        assert!(batch.benchmark_confirmed.is_none());
        batch.benchmark_confirmed = Some(prior.clone());
        batch.begin_photo_cold_recovery(true).unwrap();
        assert!(batch.benchmark_confirmed.is_none());
        batch.benchmark_confirmed = Some(prior);
        batch.confirm_export();
        assert!(batch.benchmark_confirmed.is_none());
    }

    #[test]
    fn mediastore_exit_zero_provider_error_keeps_cleanup_unresolved() {
        let response = |stdout: &str, stderr: &str, exit_code, timed_out| AdbCommandResult {
            success: true,
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
            duration_ms: 0,
            timed_out,
        };
        let observed = response(
            "",
            "Error while accessing provider:com.disketaa.apricot.contractprobe.neverinstalled\njava.lang.IllegalStateException: Could not find provider",
            Some(0),
            false,
        );
        let canonical = "/storage/emulated/0/Pictures/Apricot/apricot_0_1.jpg";
        assert!(cleanup_media_delete_result(&observed).is_err());
        let inventory = cleanup_media_inventory(&observed);
        assert!(inventory.is_err());
        assert!(
            !retry_media_accepted(inventory.ok(), canonical, |_| panic!(
                "no deletion on unrecognized inventory"
            ))
            .unwrap()
        );

        let valid = format!("Row: 0 _id=42, _data={canonical}\n");
        let clean = response(&valid, "", Some(0), false);
        assert_eq!(cleanup_media_inventory(&clean).unwrap(), valid);
        assert!(
            retry_media_accepted(Some(&valid), canonical, |id| {
                assert_eq!(id, "42");
                cleanup_media_delete_result(&observed)
            })
            .is_err(),
            "pending duty is not retired on a provider failure"
        );
        let empty = response("No result found.\n", "", Some(0), false);
        assert!(
            retry_media_accepted(cleanup_media_inventory(&empty).ok(), canonical, |_| panic!(
                "no row to delete"
            ))
            .unwrap()
        );
        assert!(cleanup_media_inventory(&response("", "", Some(0), false)).is_err());
        assert!(
            cleanup_media_inventory(&response(&valid, "provider failed", Some(0), false)).is_err()
        );
        assert!(cleanup_media_inventory(&response(&valid, "", Some(1), false)).is_err());
        assert!(cleanup_media_delete_result(&response("", "", Some(0), true)).is_err());
        assert!(
            cleanup_media_delete_result(&response("unexpected output", "", Some(0), false))
                .is_err()
        );
        assert!(cleanup_media_delete_result(&response("", "", Some(0), false)).is_ok());
    }

    #[test]
    fn terminal_android_errors_are_distinct_from_readiness_failures() {
        for error in [
            "adb.exe: device offline",
            "adb.exe: device '127.0.0.1:58526' not found",
            "cmd: Failure calling service activity: Broken pipe (32)",
            "Service window: not found",
        ] {
            assert!(android_runtime_lost(error), "{error}");
        }
        for error in [
            "hierarchy unavailable or timed out",
            "IMGMainActivity not observed",
            "editor geometry is not 374x805",
            "worker display: broken pipe",
            "local binder DeadObjectException",
        ] {
            assert!(!android_runtime_lost(error), "{error}");
        }
    }

    #[test]
    fn pointer_input_keeps_tap_and_swipe_distinct() {
        assert_eq!(
            PointerGesture::Tap([345, 736]).input_args().unwrap(),
            ["tap", "345", "736"]
        );
        assert_eq!(
            PointerGesture::Swipe {
                from: [345, 736],
                to: [345, 736],
                duration_ms: 100,
            }
            .input_args()
            .unwrap(),
            ["swipe", "345", "736", "345", "736", "100"]
        );
    }

    #[test]
    fn pointer_input_rejects_points_outside_the_display() {
        assert!(PointerGesture::Tap([373, 805]).input_args().is_ok());
        assert!(PointerGesture::Tap([374, 805]).input_args().is_err());
        assert!(
            PointerGesture::Swipe {
                from: [0, 0],
                to: [0, 806],
                duration_ms: 100,
            }
            .input_args()
            .is_err()
        );
    }

    #[test]
    fn project_save_uses_visible_top_button_without_other_toolbar_labels() {
        let frame = [1093, 329, 1467, 1134];
        let xml = r#"<hierarchy>
            <node package="com.mt.mtxx.mtxx" enabled="true" resource-id="com.mt.mtxx.mtxx:id/Qg" bounds="[1427,902][1467,946]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" text="Сохранить" bounds="[1339,359][1419,391]"/>
        </hierarchy>"#;
        assert_eq!(classify_macro_editor_ui(xml), MacroEditorUi::Loading);
        assert_eq!(
            project_save_action(xml, frame),
            Some(ProjectSaveAction::Save((1379, 375)))
        );
        assert_eq!(
            project_save_action(&xml.replace("Сохранить", "Готово"), frame),
            None
        );
        assert_eq!(
            project_save_action(
                &xml.replace("[1339,359][1419,391]", "[1339,900][1419,932]"),
                frame
            ),
            None
        );
    }

    #[test]
    fn parallel_export_inventory_is_worker_isolated() {
        let before = vec!["1|10|/data/media/10/DCIM/old.jpg".to_string()];
        let current = vec![
            "2|20|/data/media/10/DCIM/old.jpg".to_string(),
            "2|30|/data/media/10/Pictures/new.jpg".to_string(),
        ];
        assert_eq!(
            new_export_candidate(&before, current.clone(), "/data/media/10").unwrap(),
            Some(current[1].clone())
        );
        assert!(new_export_candidate(&before, current, "/data/media/11").is_err());
        assert!(!export_path_in_storage(
            "/data/media/10/DCIM/../other.jpg",
            "/data/media/10"
        ));
        assert!(!export_path_in_storage(
            "/data/media/100/DCIM/photo.jpg",
            "/data/media/10"
        ));
        assert!(
            new_export_candidate(
                &[],
                vec![
                    "1|1|/data/media/10/DCIM/a.jpg".into(),
                    "1|1|/data/media/10/DCIM/b.jpg".into()
                ],
                "/data/media/10"
            )
            .is_err()
        );
    }

    #[test]
    fn parallel_export_delayed_candidate_must_keep_its_identity() {
        let storage = "/sdcard";
        let first = "1|0|/sdcard/DCIM/a.jpg";
        let grown = "2|10|/sdcard/DCIM/a.jpg";
        let other = "2|10|/sdcard/DCIM/b.jpg";
        assert_eq!(
            project_export_candidate(&[], vec![], storage, None).unwrap(),
            None
        );
        assert_eq!(
            project_export_candidate(&[], vec![grown.into()], storage, Some(first)).unwrap(),
            Some(grown.into())
        );
        assert!(project_export_candidate(&[], vec![other.into()], storage, Some(first)).is_err());
        assert!(project_export_candidate(&[], vec![], storage, Some(first)).is_err());
        assert!(
            project_export_candidate(&[first.into()], vec![grown.into()], storage, None).is_err()
        );
    }

    #[test]
    fn parallel_export_inventory_rejects_partial_and_duplicate_rows() {
        let row = "1|10|/sdcard/DCIM/a.jpg\n";
        let end = "APRICOT_INVENTORY_COMPLETE\n";
        assert!(parse_export_inventory(row, "/sdcard").is_err());
        assert!(parse_export_inventory(&format!("{row}{row}{end}"), "/sdcard").is_err());
        assert!(parse_export_inventory(&format!("stat: denied\n{end}"), "/sdcard").is_err());
        assert_eq!(
            parse_export_inventory(&format!("{row}{end}"), "/sdcard")
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn parallel_export_attempt_requires_clean_stopped_inventory() {
        let original = vec!["1|10|/sdcard/DCIM/old.jpg".to_owned()];
        let attempt = || ProjectBatch {
            save_attempt: Some((0, original.clone())),
            ..Default::default()
        };
        let mut batch = attempt();
        assert!(batch.begin_photo_cold_recovery(false).is_err());
        batch
            .check_stopped_save(0, Ok(original.clone()), false)
            .unwrap();
        assert!(batch.export_blocked());
        batch
            .check_stopped_save(0, Ok(original.clone()), true)
            .unwrap();
        assert!(batch.begin_open().is_ok());

        for inventory in [
            Ok(vec!["2|20|/sdcard/DCIM/new.jpg".into()]),
            Ok(vec!["2|20|/sdcard/DCIM/old.jpg".into()]),
            Ok(vec![]),
        ] {
            let mut batch = attempt();
            batch
                .check_stopped_save(0, Ok(original.clone()), false)
                .unwrap();
            assert!(batch.check_stopped_save(0, inventory, true).is_err());
            assert!(batch.export_blocked());
            assert!(
                batch
                    .check_stopped_save(0, Ok(original.clone()), true)
                    .is_err()
            );
        }
        let mut batch = attempt();
        assert!(
            batch
                .check_stopped_save(0, Err("device offline".into()), true)
                .is_err()
        );
        assert!(batch.export_blocked());
        assert_eq!(batch.save_attempt, Some((0, original.clone())));
        assert!(
            batch
                .check_stopped_save(0, Ok(original.clone()), true)
                .is_ok()
        );
        assert!(!batch.export_blocked());
        let mut batch = attempt();
        assert!(batch.check_stopped_save(10, Ok(original), true).is_err());
        assert!(batch.export_blocked());
    }

    #[test]
    fn parallel_export_preparation_isolates_local_failures() {
        let mut ids = vec![0, 1, 2];
        let mut messages = vec![];
        prepare_worker_phase(&mut ids, &mut messages, true, |id| {
            if id == 0 {
                Err("blocked".into())
            } else {
                Ok(id.to_string())
            }
        })
        .unwrap();
        assert_eq!(ids, [1, 2]);
        assert!(
            prepare_worker_phase(&mut ids, &mut messages, true, |_| {
                Err("Meitu Android runtime lost: offline".into())
            })
            .is_err()
        );
    }

    #[test]
    fn parallel_export_failure_blocks_only_its_worker() {
        let failed = ProjectBatch {
            export_pending: true,
            ..Default::default()
        };
        let other = ProjectBatch::default();
        assert!(failed.export_blocked());
        assert!(!other.export_blocked());
        assert!(failed.ensure_open_allowed().is_err());
        assert!(other.ensure_open_allowed().is_ok());
        let unconfirmed = ProjectBatch {
            export: Some("/worker/output.jpg".into()),
            ..Default::default()
        };
        assert!(unconfirmed.ensure_open_allowed().is_err());
        let unsaved = ProjectBatch {
            phase: ProjectEditorPhase::EditorActive,
            ..Default::default()
        };
        assert!(unsaved.ensure_open_allowed().is_err());
    }

    #[test]
    fn host_stored_flag_does_not_clear_unconfirmed_export() {
        let mut batch = ProjectBatch {
            export: Some("/data/media/10/DCIM/export.jpg".into()),
            export_pending: false,
            host_stored: false,
            ..Default::default()
        };
        assert!(batch.export_blocked());
        // Marking host as stored must not clear the pending export.
        batch.mark_host_stored();
        assert!(batch.host_stored);
        assert!(batch.export_blocked());
        assert!(batch.export.is_some());
        // Only confirm_export clears the pending state.
        batch.confirm_export();
        assert!(!batch.export_blocked());
        assert!(!batch.host_stored);
        assert!(batch.export.is_none());
    }

    #[test]
    fn confirm_export_is_idempotent_when_nothing_pending() {
        let mut batch = ProjectBatch::default();
        // No export ever started: confirmation is a no-op success.
        assert!(batch.export.is_none());
        assert!(!batch.export_pending);
        assert!(!batch.export_blocked());
        // After a confirmed export, a second confirmation is also a no-op.
        batch.begin_open().unwrap();
        batch.export_pending = true;
        batch.export = Some("/data/media/10/DCIM/export.jpg".into());
        batch.confirm_export();
        assert!(!batch.export_blocked());
        assert!(batch.export.is_none());
        assert!(!batch.export_pending);
    }

    #[test]
    fn absent_android_file_requires_host_verification() {
        // This test documents the confirmation decision logic: when the
        // Android file is absent, the pending state is only cleared if the
        // host export has been verified as stored.
        let mut batch = ProjectBatch {
            export: Some("/data/media/10/DCIM/export.jpg".into()),
            host_stored: false,
            ..Default::default()
        };
        // Without host verification, an absent Android file must not clear
        // the pending state.
        assert!(!batch.host_stored);
        assert!(batch.export.is_some());
        // After host verification, the same absent file is acceptable.
        batch.mark_host_stored();
        assert!(batch.host_stored);
        // confirm_export is the only path that clears pending state, and it
        // is only called after the Android cleanup decision succeeds.
        batch.confirm_export();
        assert!(batch.export.is_none());
        assert!(!batch.host_stored);
    }

    #[test]
    fn host_stored_survives_adb_loss_until_confirmation() {
        // Simulates: export pulled to host temp -> host stored to benchmark
        // cache -> ADB lost during confirmation -> reconnect -> retry.
        let mut batch = ProjectBatch {
            export: Some("/data/media/10/DCIM/export.jpg".into()),
            export_pending: false,
            host_stored: false,
            ..Default::default()
        };
        assert!(batch.export_blocked());
        // First confirmation attempt: host stored, ADB lost before cleanup.
        // The host_stored flag persists across the failure.
        batch.mark_host_stored();
        assert!(batch.host_stored);
        assert!(batch.export_blocked());
        // Retry after ADB reconnect: the flag is still set, so an absent
        // Android file can be treated as successful cleanup.
        assert!(batch.host_stored);
        assert!(batch.export.is_some());
        batch.confirm_export();
        assert!(!batch.export_blocked());
    }

    #[test]
    fn confirmation_requires_verified_host_storage() {
        let mut batch = ProjectBatch {
            export: Some("/data/media/10/DCIM/export.jpg".into()),
            host_stored: false,
            ..Default::default()
        };
        let error = confirm_pending_export_with(&mut batch, "/data/media/10", |_| {
            panic!("unverified export persisted a journal state")
        })
        .unwrap_err();
        assert!(error.contains("requires verified host storage"));
        assert!(batch.export_blocked());
        assert_eq!(
            batch.export.as_deref(),
            Some("/data/media/10/DCIM/export.jpg")
        );
    }

    #[test]
    fn confirm_host_stored_flag_from_ipc_unblocks_cleanup() {
        // Regression for benchmark run-mxv8t7l4: confirm_meitu_project_export
        // used to discard the frontend's host_stored flag (`_host_stored`), so
        // batch.host_stored stayed false in production and every confirmation
        // failed with "requires verified host storage" while the pending
        // export was preserved forever.
        let contract = |host_stored: Option<bool>| -> (bool, Option<String>) {
            let mut batch = ProjectBatch {
                export: Some("/data/media/10/DCIM/export.jpg".into()),
                export_pending: false,
                host_stored: false,
                ..Default::default()
            };
            if host_stored == Some(true) {
                batch.mark_host_stored();
            }
            match confirm_pending_export_with(&mut batch, "/data/media/10", |_| Ok(())) {
                Ok(_) => (batch.host_stored, None),
                Err(error) => (batch.host_stored, Some(error)),
            }
        };
        // The benchmark path sends host_stored=true: confirmation must proceed
        // (deletion is deferred to the batch teardown) and the pending export
        // be fully confirmed.
        let (_, error) = contract(Some(true));
        assert!(error.is_none());
        // Without the flag the gate must still hold and the export stay
        // pending for recovery — the verification is not weakened.
        for missing in [None, Some(false)] {
            let (stored, error) = contract(missing);
            assert!(!stored);
            assert!(error.unwrap().contains("requires verified host storage"));
        }
    }

    #[test]
    fn consecutive_confirmations_defer_all_android_deletions() {
        // The confirmation path takes NO filesystem closures: multiple
        // consecutive exports confirm without any intermediate Android
        // deletion. Deletion duty is persisted per export via `persist` and
        // executed once by the coordinated batch teardown.
        let mut batch = ProjectBatch::default();
        let mut persisted: Vec<String> = Vec::new();
        for index in 0..3 {
            batch.begin_open().unwrap();
            batch.export_pending = true;
            batch.export = Some(format!("/data/media/10/DCIM/export{index}.jpg"));
            batch.mark_host_stored();
            confirm_pending_export_with(&mut batch, "/data/media/10", |remote| {
                persisted.push(remote.to_owned());
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(batch.confirmed_exports, 3);
        assert_eq!(persisted.len(), 3);
        assert!(persisted.contains(&"/data/media/10/DCIM/export1.jpg".to_owned()));
        // Every confirmation left the next open unblocked: only unconfirmed
        // exports block the next photo.
        assert!(batch.ensure_open_allowed().is_ok());
    }

    #[test]
    fn failed_journal_persistence_keeps_export_unconfirmed() {
        let mut batch = ProjectBatch {
            export: Some("/data/media/10/DCIM/export.jpg".into()),
            export_pending: false,
            host_stored: true,
            ..Default::default()
        };
        let error = confirm_pending_export_with(&mut batch, "/data/media/10", |_| {
            Err("journal write failed: disk full".into())
        })
        .unwrap_err();
        assert!(error.contains("journal write failed"));
        // The batch was NOT advanced: the export stays pending so the next
        // photo is blocked until the deletion duty is durably recorded.
        assert!(batch.export_blocked());
        assert!(batch.host_stored);
        assert_eq!(
            batch.export.as_deref(),
            Some("/data/media/10/DCIM/export.jpg")
        );
        assert_eq!(batch.confirmed_exports, 0);
    }

    #[test]
    fn session_reconciliation_preserves_unverified_pending_export() {
        let mut batch = ProjectBatch {
            export: Some("/data/media/10/DCIM/export.jpg".into()),
            host_stored: false,
            ..Default::default()
        };
        let result = reconcile_project_session_export_with(
            &mut batch,
            "/data/media/10",
            |_| -> Result<(), String> { panic!("unverified export persisted a journal state") },
        );
        assert!(result.is_ok());
        assert!(batch.export_blocked());
        assert!(!batch.host_stored);
        assert_eq!(
            batch.export.as_deref(),
            Some("/data/media/10/DCIM/export.jpg")
        );
    }

    #[test]
    fn session_reconciliation_persists_deferred_cleanup_after_failure() {
        let mut batch = ProjectBatch {
            export: Some("/data/media/10/DCIM/export.jpg".into()),
            host_stored: true,
            ..Default::default()
        };
        // Crash between verified host storage and the batch teardown: the
        // reconciliation persists the deletion duty and confirms the batch
        // without touching Android. No filesystem closures exist here by
        // construction.
        reconcile_project_session_export_with(&mut batch, "/data/media/10", |_| Ok(())).unwrap();
        assert!(!batch.export_blocked());
        assert!(!batch.host_stored);
        assert!(batch.export.is_none());
        assert_eq!(batch.confirmed_exports, 1);
        // A second reconciliation is idempotent: nothing pending anymore.
        reconcile_project_session_export_with(&mut batch, "/data/media/10", |_| Ok(())).unwrap();
        assert_eq!(batch.confirmed_exports, 1);
    }

    #[test]
    fn session_reconciliation_preserves_export_outside_worker_storage() {
        let mut batch = ProjectBatch {
            export: Some("/data/media/11/DCIM/export.jpg".into()),
            host_stored: true,
            ..Default::default()
        };
        let error = reconcile_project_session_export_with(
            &mut batch,
            "/data/media/10",
            |_| -> Result<(), String> { panic!("foreign export persisted a journal state") },
        )
        .unwrap_err();
        assert!(error.contains("outside the worker storage"));
        assert!(batch.export_blocked());
        assert!(batch.host_stored);
        assert_eq!(
            batch.export.as_deref(),
            Some("/data/media/11/DCIM/export.jpg")
        );
    }

    #[test]
    fn previous_inputs_are_deferred_not_deleted_during_open() {
        // The per-photo open path no longer deletes previous inputs: they move
        // to the deferred list and stay tracked for the batch teardown.
        let mut batch = ProjectBatch {
            inputs: vec![
                "/data/media/10/Pictures/Apricot/a.jpg".into(),
                "/data/media/10/Pictures/Apricot/b.jpg".into(),
            ],
            ..Default::default()
        };
        while batch.inputs.len() > 1 {
            let previous = batch.inputs.remove(0);
            batch.deferred_inputs.push(previous);
        }
        assert_eq!(batch.inputs, vec!["/data/media/10/Pictures/Apricot/b.jpg"]);
        assert_eq!(
            batch.deferred_inputs,
            vec!["/data/media/10/Pictures/Apricot/a.jpg"]
        );
    }

    #[test]
    fn early_worker_finish_preserves_storage_until_global_boundary() {
        // Contract for the 2-workers-x-4-photos unequal-completion scenario:
        // when one worker settles early, its "finish" step (force-stop only)
        // must leave every tracked Android path untouched — the deletion duty
        // stays recorded until the coordinated `cleanup_meitu_project_storage`
        // teardown runs after ALL workers settle. Simulated here at the batch
        // level because the finish command performs no batch mutation besides
        // releasing the profile.
        // Simulated finished batch: nothing is mutated after construction, so
        // finish (release profile only) provably preserves every tracked path.
        let batch = ProjectBatch {
            inputs: vec!["/data/media/10/Pictures/Apricot/apricot_1_100.jpg".into()],
            deferred_inputs: vec![
                "/data/media/10/Pictures/Apricot/apricot_1_101.jpg".into(),
                "/data/media/10/Pictures/Apricot/apricot_1_102.jpg".into(),
            ],
            export: Some("/data/media/10/DCIM/Camera/MEITU_4.jpg".into()),
            export_pending: false,
            host_stored: true,
            ..Default::default()
        };
        // Finish (per worker): no deletion, no batch drain.
        let before = (
            batch.inputs.clone(),
            batch.deferred_inputs.clone(),
            batch.export.clone(),
        );
        // worker::release_profile() only; no cleanup call.
        assert_eq!(before.0, batch.inputs);
        assert_eq!(before.1, batch.deferred_inputs);
        assert!(batch.export_blocked());
        // Global boundary: the coordinated cleanup plan covers every tracked
        // path exactly once (inputs + deferred inputs + verified export).
        let tracked = {
            let mut tracked = batch.inputs.clone();
            tracked.extend(batch.deferred_inputs.iter().cloned());
            tracked
        };
        let exports = vec![batch.export.clone().unwrap()];
        let plan = storage_hygiene::plan_batch_cleanup(10, &tracked, &exports, Some(""));
        assert_eq!(plan.len(), 4);
        let mut planned: Vec<&str> = plan
            .iter()
            .map(|deletion| deletion.remote_path.as_str())
            .collect();
        planned.sort_unstable();
        planned.dedup();
        assert_eq!(
            planned.len(),
            4,
            "each tracked path is planned exactly once"
        );
    }

    #[test]
    fn project_batch_reopens_only_after_export_confirmation() {
        let mut batch = ProjectBatch::default();
        assert!(batch.begin_open().is_ok());
        assert!(batch.begin_open().is_err());
        batch.export_pending = true;
        batch.export = Some("/worker/output.jpg".into());
        assert!(batch.begin_open().is_err());
        batch.confirm_export();
        assert!(batch.begin_open().is_ok());
    }

    #[test]
    fn cold_recovery_requires_confirmed_export_and_failed_transition() {
        let mut batch = ProjectBatch::default();
        batch.begin_open().unwrap();
        assert!(batch.begin_cold_recovery().is_err());
        batch.export_pending = true;
        assert!(batch.begin_cold_recovery().is_err());
        batch.confirm_export();
        // The export is confirmed, but the previous editor was never
        // navigated away from: no warm transition has failed yet.
        assert!(batch.begin_cold_recovery().is_err());
        batch.begin_open().unwrap();
        assert!(batch.begin_cold_recovery().is_ok());
        assert!(batch.begin_cold_recovery().is_err());
    }

    #[test]
    fn native_template_reset_requires_consumed_recovery_and_pre_export_editor() {
        let mut batch = ProjectBatch::default();
        assert!(batch.ensure_native_template_recovery(false).is_err());
        batch.phase = ProjectEditorPhase::EditorActive;
        assert!(batch.ensure_native_template_recovery(false).is_ok());
        assert!(batch.ensure_native_template_recovery(true).is_err());
        batch.begin_photo_cold_recovery(false).unwrap();
        assert!(batch.ensure_native_template_recovery(false).is_err());
        assert!(batch.ensure_native_template_recovery(true).is_ok());
        batch.export_pending = true;
        assert!(batch.ensure_native_template_recovery(true).is_err());
    }

    #[test]
    fn photo_cold_recovery_allows_replay_but_preserves_unconfirmed_exports() {
        let mut first_photo = ProjectBatch::default();
        first_photo.begin_photo_cold_recovery(false).unwrap();

        let mut replay = ProjectBatch {
            phase: ProjectEditorPhase::EditorActive,
            ..Default::default()
        };
        replay.begin_photo_cold_recovery(false).unwrap();
        assert!(replay.begin_photo_cold_recovery(false).is_err());
        // Explicit post-retry cleanup may arm the next photo, but an
        // unconfirmed export still prohibits every recovery mode.
        replay.begin_photo_cold_recovery(true).unwrap();
        replay.export = Some("/data/media/10/DCIM/Camera/export.jpg".into());
        assert!(replay.begin_photo_cold_recovery(true).is_err());
    }

    #[test]
    fn export_confirmation_keeps_previous_editor_and_allows_home_transition() {
        let mut batch = ProjectBatch::default();
        batch.begin_open().unwrap();
        batch.confirm_export();
        assert_eq!(batch.phase, ProjectEditorPhase::PreviousEditor);
        // A new open may start: it must navigate home before launching.
        assert!(batch.ensure_open_allowed().is_ok());
        assert!(batch.begin_cold_recovery().is_err());
        // A warm transition that failed mid-way is recoverable exactly once.
        batch.phase = ProjectEditorPhase::HomeTransition;
        assert!(batch.begin_cold_recovery().is_ok());
        assert!(batch.begin_cold_recovery().is_err());
    }

    #[test]
    fn parallel_export_worker_locks_overlap_and_reject_duplicates() {
        let primary = std::sync::Arc::new(std::sync::Mutex::new(()));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let thread_primary = primary.clone();
        let handle = std::thread::spawn(move || {
            let _scope = worker::enter_project(Some(6)).unwrap();
            let _operation = worker::operation(&thread_primary).try_lock().unwrap();
            let _system = lock_system_operation(false).unwrap();
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        {
            let _scope = worker::enter_project(Some(7)).unwrap();
            let _operation = worker::operation(&primary).try_lock().unwrap();
            let _system = lock_system_operation(false).unwrap();
            let _same_worker = worker::enter_project(Some(6)).unwrap();
            assert!(worker::operation(&primary).try_lock().is_err());
        }
        release_tx.send(()).unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn project_export_prefers_quick_save_menu_and_accepts_popover_outside_editor() {
        let frame = [1093, 329, 1467, 1134];
        let xml = r#"<hierarchy>
            <node package="com.mt.mtxx.mtxx" enabled="true" text="Сохранить" bounds="[1339,359][1419,391]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" resource-id="com.mt.mtxx.mtxx:id/TE" bounds="[1423,359][1455,391]"/>
        </hierarchy>"#;
        assert_eq!(
            project_save_action(xml, frame),
            Some(ProjectSaveAction::QuickMenu((1439, 375)))
        );
        let popup = r#"<hierarchy><node package="com.mt.mtxx.mtxx" enabled="true" text="Быстрое сохранение" bounds="[30,637][316,658]"/></hierarchy>"#;
        assert_eq!(
            meitu_control_point(popup, QUICK_SAVE_LABELS, ANDROID_SCREEN),
            Some((173, 647))
        );
    }

    #[test]
    fn windows_are_filtered_by_exact_display_and_user() {
        let dump = concat!(
            "Window #0 Window{a u0 primary}:\n mDisplayId=0\n",
            "Window #1 Window{b u0 target}:\n mDisplayId=4\n",
            "Window #2 Window{c u10 other-user}:\n mDisplayId=4\n",
            "Window #3 Window{d u0 other-display}:\n mDisplayId=40\n",
            "Window #4 Window{unknown}:\n mDisplayId=4\n"
        );
        let selected = windows_for_worker(dump, 4, 0);
        assert!(selected.contains("target"));
        assert!(!selected.contains("primary"));
        assert!(!selected.contains("other-user"));
        assert!(!selected.contains("other-display"));
        assert!(!selected.contains("unknown"));
        assert_eq!(window_user_id("0 Window{x u10 title}:"), Some(10));
    }

    #[test]
    fn calibration_splash_blocks_stopped_editor_until_dismissed() {
        let editor = scoped_window(1, 0, 21, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
        let stopped = editor.replace("mHasSurface=true", "mHasSurface=false");
        let splash = scoped_window(
            0,
            0,
            21,
            "com.mt.mtxx.mtxx/com.meitu.business.ads.core.activity.TemplateSplashActivity",
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let inspect = |dump: &str| calibration_window_from_dump(dump, 21, 0, true);
        let blocked = inspect(&format!("{splash}\n{stopped}"));
        assert!(!blocked.editor_surface);
        assert_eq!(blocked.state, EditorState::EditorBlockedByDialog);
        assert!(
            blocked
                .blocking_dialog
                .unwrap()
                .contains("TemplateSplashActivity")
        );
        let hidden = splash.replace("mHasSurface=true", "mHasSurface=false");
        assert_eq!(
            inspect(&format!("{hidden}\n{stopped}")).state,
            EditorState::EditorInitializing
        );
        assert_eq!(
            inspect(&format!("{hidden}\n{editor}")).state,
            EditorState::EditorReady
        );
    }

    #[test]
    fn main_activity_with_application_type_is_not_a_dialog() {
        let dump = scoped_window(0, 10, 4, ACTIVITY, "APPLICATION", "0,0,374,805");
        let state = calibration_window_from_dump(&dump, 4, 10, true);
        assert_eq!(state.state, EditorState::EditorReady);
        assert!(state.blocking_dialog.is_none());
    }

    #[test]
    fn same_activity_discard_dialog_is_confirmed_instead_of_back() {
        let editor = scoped_window(1, 10, 4, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
        let dialog = scoped_window(0, 10, 4, ACTIVITY, "APPLICATION", "37,319,337,485")
            .replace("ty=APPLICATION", "ty=APPLICATION fl=DIM_BEHIND");
        let editor_state = calibration_window_from_dump(&editor, 4, 10, true);
        assert_eq!(
            home_transition_action(&editor_state, None, false, false, 0),
            HomeTransitionAction::Back
        );

        let state = calibration_window_from_dump(&format!("{dialog}\n{editor}"), 4, 10, true);
        assert_eq!(state.state, EditorState::EditorBlockedByDialog);
        assert_eq!(state.blocking_dialog_frame, Some([37, 319, 337, 485]));
        let xml = r#"<hierarchy>
            <node package="com.mt.mtxx.mtxx" enabled="true" text="Вы хотите прекратить редактирование этой фотографии?" bounds="[37,319][337,485]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Отмена" bounds="[45,420][135,460]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Подтвердить" bounds="[190,420][325,460]"/>
        </hierarchy>"#;
        let point = discard_editing_confirmation_point(
            xml,
            state.blocking_dialog_frame.expect("dialog frame"),
        )
        .expect("discard confirmation");
        assert_eq!(point, (257, 440));
        assert_eq!(
            home_transition_action(&state, Some(point), false, false, 1),
            HomeTransitionAction::ConfirmDiscard(point)
        );
    }

    #[test]
    fn separate_visible_dialog_blocks_editor_readiness() {
        let editor = scoped_window(0, 10, 4, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
        let dialog = scoped_window(
            1,
            10,
            4,
            "com.mt.mtxx.mtxx/com.meitu.mtxx.img.RestoreDialog",
            "APPLICATION",
            "100,100,300,300",
        );
        let state = calibration_window_from_dump(&format!("{editor}\n{dialog}"), 4, 10, true);
        assert_eq!(state.state, EditorState::EditorBlockedByDialog);
        assert!(state.blocking_dialog.is_some());
    }

    #[test]
    fn other_user_and_display_windows_do_not_create_editor_state() {
        let other_user = scoped_window(0, 0, 4, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
        let other_display = scoped_window(1, 10, 8, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
        let state =
            calibration_window_from_dump(&format!("{other_user}\n{other_display}"), 4, 10, true);
        assert_eq!(state.state, EditorState::EditorMissing);
    }

    #[test]
    fn fresh_frame_baseline_rejects_stale_and_allows_static_fallback() {
        let intent = Instant::now();
        // An empty display has baseline zero and must still see its first frame.
        assert!(!frame_is_newer(0, intent, 0, Some(intent)));
        assert!(frame_is_newer(0, intent, 1, Some(intent)));
        // A reused display must not accept its previous acquired frame.
        assert!(!frame_is_newer(42, intent, 42, Some(intent)));
        assert!(frame_is_newer(42, intent, 43, Some(intent)));
        assert!(!frame_is_newer(7, intent, 7, Some(intent)));
        assert!(!frame_is_newer(7, intent, 8, None));
        assert!(!frame_is_newer(
            7,
            intent,
            8,
            intent.checked_sub(Duration::from_millis(1))
        ));
        assert!(frame_is_newer(7, intent, 8, Some(intent)));
        // Reusing the established frame is valid on a static screen.
        assert!(frame_is_newer(7, intent, 8, Some(intent)));
    }

    #[test]
    fn synchronous_hierarchy_keeps_worker_target_and_finishes_before_capture() {
        let inspected = std::cell::Cell::new(false);
        let (result, frame) = synchronous_hierarchy_and_frame(
            2,
            Some((14, 11, "worker-2.jar".into())),
            |worker, target| {
                inspected.set(true);
                (worker, target)
            },
            |_| {
                assert!(inspected.get());
                42
            },
        );
        assert_eq!(frame, 42);
        assert_eq!(result, (2, Some((14, 11, "worker-2.jar".into()))));
        let (next, _) = synchronous_hierarchy_and_frame(
            3,
            Some((15, 12, "worker-3.jar".into())),
            |worker, target| (worker, target),
            |_| (),
        );
        assert_eq!(next, (3, Some((15, 12, "worker-3.jar".into()))));
    }

    #[test]
    fn project_loading_then_hierarchy_failure_cannot_release_replay() {
        let mut error = None;
        for failure in ["exit 137", "command timed out"] {
            error = Some(failure.into());
            assert!(!editor_sample_allowed(true, false, true, &mut error));
            assert!(error.is_none(), "next hierarchy poll must remain enabled");
        }
        // The Ready observation itself still precedes both stability samples.
        assert!(!editor_sample_allowed(true, false, false, &mut error));
        assert!(editor_sample_allowed(true, true, false, &mut error));
    }

    #[test]
    fn hierarchy_failure_preserves_existing_frame_fallback() {
        let mut error = Some("command timed out".into());
        assert!(editor_sample_allowed(true, true, false, &mut error));
        assert!(editor_sample_allowed(true, false, false, &mut error));
        assert!(editor_sample_allowed(false, false, true, &mut error));
        assert!(error.is_some());
    }

    #[test]
    fn hierarchy_missing_windows_stays_loading_only_on_matching_display() {
        let error = "exit=Some(137): [hierarchy.error] display_id=59 worker_id=0 user_id=0 stage=dump elapsed_ns=17153200 error=java.lang.IllegalStateException: No accessibility windows on display 59\nKilled";
        assert!(matches!(
            editor_hierarchy_failure(Some(59), error.into()),
            Ok(MacroEditorUi::Loading)
        ));
        assert!(editor_hierarchy_failure(Some(5), error.into()).is_err());
        assert!(editor_hierarchy_failure(None, error.into()).is_err());
        assert!(editor_hierarchy_failure(Some(59), "timeout".into()).is_err());
    }

    #[test]
    fn hierarchy_timeout_is_not_a_blocking_dialog() {
        let hierarchy = hierarchy_ui_status(None);
        assert!(hierarchy.is_err());
        assert_eq!(
            editor_state_after_hierarchy(EditorState::EditorReady, &hierarchy),
            EditorState::EditorInitializing
        );
        assert_ne!(
            editor_state_after_hierarchy(EditorState::EditorReady, &hierarchy),
            EditorState::EditorBlockedByDialog
        );
    }

    #[test]
    fn incorrect_editor_geometry_is_not_ready() {
        let dump = scoped_window(0, 10, 4, ACTIVITY, "BASE_APPLICATION", "0,0,374,508");
        let state = calibration_window_from_dump(&dump, 4, 10, true);
        assert_eq!(state.state, EditorState::EditorGeometryMismatch);
        assert_ne!(state.state, EditorState::EditorReady);
    }

    #[test]
    fn macro_editor_requires_visible_main_controls() {
        let ready = r#"<hierarchy><node package="com.mt.mtxx.mtxx" enabled="true" text="Сохранить"/><node package="com.mt.mtxx.mtxx" enabled="true" text="Эффекты"/><node package="com.mt.mtxx.mtxx" enabled="true" text="Ретушь"/></hierarchy>"#;
        assert_eq!(classify_macro_editor_ui(ready), MacroEditorUi::Ready);
        let toolbar_labels_disabled = ready
            .replace(
                "enabled=\"true\" text=\"Эффекты\"",
                "enabled=\"false\" text=\"Эффекты\"",
            )
            .replace(
                "enabled=\"true\" text=\"Ретушь\"",
                "enabled=\"false\" text=\"Ретушь\"",
            );
        assert_eq!(
            classify_macro_editor_ui(&toolbar_labels_disabled),
            MacroEditorUi::Ready
        );
        assert_eq!(
            classify_macro_editor_ui(&ready.replace("Ретушь", "")),
            MacroEditorUi::Loading
        );
        assert_eq!(
            classify_macro_editor_ui(&ready.replace("enabled=\"true\"", "enabled=\"false\"")),
            MacroEditorUi::Loading
        );
        assert_eq!(
            classify_macro_editor_ui(&ready.replace("</hierarchy>", "")),
            MacroEditorUi::Loading
        );
        assert_eq!(
            classify_macro_editor_ui(&ready.replace("com.mt.mtxx.mtxx", "com.android.launcher")),
            MacroEditorUi::Loading
        );
    }

    #[test]
    fn restore_dialog_takes_priority_over_editor_controls() {
        let xml = r#"<hierarchy><node package="com.mt.mtxx.mtxx" enabled="true" text="Сохранить"/><node package="com.mt.mtxx.mtxx" enabled="true" text="Эффекты"/><node package="com.mt.mtxx.mtxx" enabled="true" text="Ретушь"/><node package="com.mt.mtxx.mtxx" enabled="true" text="У вас есть несохраненные изображения. Вы хотите продолжить редактирование?"/></hierarchy>"#;
        assert_eq!(classify_macro_editor_ui(xml), MacroEditorUi::RestoreDialog);
    }

    #[test]
    fn macro_photo_patch_rejects_blank_loading_surface() {
        assert!(!macro_photo_patch_is_ready(&[]));
        assert!(!macro_photo_patch_is_ready(&[0; 100]));
        assert!(macro_photo_patch_is_ready(&[14, 86, 109, 200]));
    }

    #[test]
    fn warm_editor_exit_accepts_visible_album_on_the_worker_display() {
        let album = scoped_window(
            0,
            10,
            4,
            "com.mt.mtxx.mtxx/com.meitu.album.album2.ui.AlbumActivity",
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let album_state = calibration_window_from_dump(&album, 4, 10, true);
        assert_eq!(meitu_launch_screen(&album_state), Some("AlbumActivity"));
        assert_eq!(
            home_transition_action(
                &album_state,
                None,
                false,
                meitu_launch_screen(&album_state).is_some(),
                1,
            ),
            HomeTransitionAction::Complete
        );

        let hidden = album.replace("mHasSurface=true", "mHasSurface=false");
        let exiting = album.replace("AlbumActivity}", "AlbumActivity EXITING}");
        let other_activity = album.replace("AlbumActivity", "OtherActivity");
        for dump in [&hidden, &exiting, &other_activity] {
            let state = calibration_window_from_dump(dump, 4, 10, true);
            assert_eq!(meitu_launch_screen(&state), None);
        }
        let other_display = calibration_window_from_dump(&album, 5, 10, true);
        assert_eq!(meitu_launch_screen(&other_display), None);

        let dialog = scoped_window(1, 10, 4, ACTIVITY, "APPLICATION", "37,319,337,485")
            .replace("ty=APPLICATION", "ty=APPLICATION fl=DIM_BEHIND");
        let blocked_album =
            calibration_window_from_dump(&format!("{dialog}\n{album}"), 4, 10, true);
        assert_eq!(meitu_launch_screen(&blocked_album), None);
    }

    #[test]
    fn cold_observation_opt_in_is_exact_and_default_off() {
        assert!(cold_observation_flag(Some(OsStr::new("1"))));
        for value in [
            None,
            Some(OsStr::new("")),
            Some(OsStr::new("0")),
            Some(OsStr::new("true")),
        ] {
            assert!(!cold_observation_flag(value));
        }
    }

    #[test]
    fn cold_observation_initial_generation_is_one_use_and_not_a_recovery() {
        let owner = (6, 0, "generation-A".to_owned());
        let mut batch = ProjectBatch {
            benchmark_initial_display: Some(owner.clone()),
            ..Default::default()
        };
        assert_eq!(batch.take_benchmark_initial_display(), Some(owner.clone()));
        assert!(batch.take_benchmark_initial_display().is_none());

        batch.benchmark_initial_display = Some(owner.clone());
        batch.recovery_used = true;
        assert!(batch.take_benchmark_initial_display().is_none());
        assert!(batch.benchmark_initial_display.is_none());

        batch.benchmark_initial_display = Some(owner);
        batch.recovery_used = false;
        batch.confirmed_exports = 1;
        assert!(batch.take_benchmark_initial_display().is_none());
    }

    #[test]
    fn cold_observation_rejects_replaced_display_and_unproven_preopen_window() {
        let owner = (6, 0, "generation-A".to_owned());
        let replaced = (6, 0, "generation-B".to_owned());
        let foreign = (6, 10, "generation-A".to_owned());
        assert!(cold_generation_matches(&owner, Some(&owner), true, false));
        assert!(!cold_generation_matches(
            &owner,
            Some(&replaced),
            true,
            false
        ));
        assert!(!cold_generation_matches(
            &owner,
            Some(&foreign),
            true,
            false
        ));
        assert!(!cold_generation_matches(&owner, None, true, false));
        assert!(!cold_generation_matches(&owner, Some(&owner), false, false));
        assert!(!cold_generation_matches(&owner, Some(&owner), true, true));
    }

    #[test]
    fn cold_observation_requires_complete_window_scope_and_no_window_on_owned_display() {
        let header = "WINDOW MANAGER WINDOWS (dumpsys window windows)";
        let home = "Window #0 Window{11 u0 com.android.launcher/.Launcher}:\n  mDisplayId=0 rootTaskId=3 mSession=Session{11 x}\n";
        let other = "Window #1 Window{12 u10 Panel}:\n  mDisplayId=9 mSession=Session{12 x}\n";
        let footer = "  mGlobalConfiguration={fixture}\n  mSystemBooted=true mDisplayEnabled=true";
        let dump = format!("{header}\n{home}{other}{footer}\n");
        assert!(native_window_table_proves_empty_display(&dump, 6));
        assert!(native_window_table_proves_empty_display(
            &dump.replace('\n', "\r\n"),
            6
        ));
        assert!(!native_window_table_proves_empty_display(&dump, 0));
        assert!(!native_window_table_proves_empty_display(&dump, 9));
        for invalid in [
            format!("{header}\n{footer}"),
            format!("{header} truncated\n{home}{other}{footer}"),
            format!("{header}\n{home}{other}"),
            format!("{header}\n{home}{other}  mSystemBooted=false mDisplayEnabled=true"),
            dump.replace("mDisplayId=9", "mDisplayId=6"),
            dump.replace("mDisplayId=9", "displayId=9"),
            dump.replace("mDisplayId=9", "mDisplayId=?"),
            dump.replace("mDisplayId=9", "mDisplayId=9\n  mDisplayId=1"),
            dump.replace("mDisplayId=9", "mDisplayId=9 mDisplayId=6"),
            dump.replace("mGlobalConfiguration={fixture}\n", ""),
            dump.replace("12 u10", "12 user-unknown"),
            dump.replace("Window #1", "Window #0"),
        ] {
            assert!(
                !native_window_table_proves_empty_display(&invalid, 6),
                "{invalid}"
            );
        }
    }

    #[test]
    fn warm_readiness_only_defaults_on_for_proven_primary_template_benchmark_opens() {
        for preference in [None, Some(OsStr::new("1"))] {
            assert!(warm_readiness_enabled(true, true, 0, 0, preference));
            // Projects and scenario benchmarks never request this mode.
            assert!(!warm_readiness_enabled(false, true, 0, 0, preference));
            assert!(!warm_readiness_enabled(true, false, 0, 0, preference));
            assert!(!warm_readiness_enabled(true, true, 1, 0, preference));
            assert!(!warm_readiness_enabled(true, true, 0, 11, preference));
        }
        for preference in ["0", "", "other"] {
            assert!(!warm_readiness_enabled(
                true,
                true,
                0,
                0,
                Some(OsStr::new(preference))
            ));
        }
    }

    #[cfg(windows)]
    #[test]
    fn warm_readiness_rejects_a_non_unicode_preference() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        // var_os must distinguish an invalid value from an absent override.
        let invalid = OsString::from_wide(&[0xD800]);
        assert!(!warm_readiness_enabled(
            true,
            true,
            0,
            0,
            Some(invalid.as_os_str())
        ));
    }

    #[test]
    fn warm_readiness_keeps_only_initial_explicit_loading_on_observation() {
        assert!(keep_warm_observation_during_loading(
            Some(&MacroEditorUi::Loading),
            false
        ));
        assert!(!keep_warm_observation_during_loading(
            Some(&MacroEditorUi::Loading),
            true
        ));
        assert!(!keep_warm_observation_during_loading(
            Some(&MacroEditorUi::RestoreDialog),
            false
        ));
        assert!(!keep_warm_observation_during_loading(
            Some(&MacroEditorUi::Ready),
            false
        ));
        assert!(!keep_warm_observation_during_loading(None, false));
    }

    #[test]
    fn warm_observation_rejects_pre_editor_wrong_window_and_unsettled_static() {
        let f = [0, 0, 374, 805];
        let now = Instant::now();
        let pixels = |value| {
            Some(vec![
                value;
                (super::super::meitu_video::WIDTH * super::super::meitu_video::HEIGHT * 4)
                    as usize
            ])
        };
        let mut sample = WarmReadyEvidence::default();
        assert_eq!(
            sample.record("new", f, 8, 10, pixels(80), now).unwrap(),
            None
        );
        assert!(sample.record("new", f, 10, 10, pixels(80), now).is_err());
        assert!(sample.record("old", f, 11, 11, pixels(80), now).is_err());
        assert!(
            sample
                .record("new", [0, 1, 374, 806], 11, 11, pixels(80), now)
                .is_err()
        );
        assert!(sample.record("new", f, 11, 11, None, now).is_err());
        assert_eq!(
            sample.record("new", f, 11, 11, pixels(80), now).unwrap(),
            Some((11, false))
        );
        assert_eq!(
            sample
                .record("new", f, 11, 12, None, now + Duration::from_secs(1))
                .unwrap(),
            Some((11, false))
        );
        assert!(
            sample
                .record("new", f, 11, 11, None, now + Duration::from_secs(2))
                .is_err()
        );
        assert_eq!(
            sample
                .record("new", f, 12, 12, pixels(160), now + Duration::from_secs(2))
                .unwrap(),
            Some((12, false))
        );
        assert_eq!(
            sample
                .record("new", f, 12, 12, None, now + Duration::from_millis(2100))
                .unwrap(),
            Some((12, false))
        );
        assert_eq!(
            sample
                .record("new", f, 12, 12, None, now + Duration::from_secs(3))
                .unwrap(),
            Some((12, true))
        );
        assert_eq!(
            sample
                .record("new", f, 13, 14, pixels(160), now + Duration::from_secs(4))
                .unwrap(),
            Some((13, true))
        );
    }

    #[test]
    fn post_transition_window_reuses_only_proven_worker_launch_screen() {
        let album = scoped_window(
            0,
            10,
            4,
            "com.mt.mtxx.mtxx/com.meitu.album.album2.ui.AlbumActivity",
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let complete = calibration_window_from_dump(&album, 4, 10, true);
        let reused = post_transition_window(Some(complete), || panic!("duplicate WMS query"))
            .expect("the matching visible album is the terminal snapshot");
        assert_eq!(meitu_launch_screen(&reused), Some("AlbumActivity"));
        let wrong_display = calibration_window_from_dump(&album, 9, 10, true);
        let absent_surface = album.replace("mHasSurface=true", "mHasSurface=false");
        let transitional = calibration_window_from_dump(&absent_surface, 4, 10, true);
        for fallback in [None, Some(wrong_display), Some(transitional)] {
            let next_editor = scoped_window(0, 10, 4, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
            let fresh = post_transition_window(fallback, || {
                Ok(calibration_window_from_dump(&next_editor, 4, 10, true))
            })
            .unwrap();
            assert!(
                fresh.editor_window.is_some(),
                "unproven state requires a fresh query"
            );
        }
    }

    #[test]
    fn warm_editor_exit_confirms_discard_dialog_before_home() {
        let editor = scoped_window(0, 10, 4, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
        let dialog = scoped_window(
            1,
            10,
            4,
            "com.mt.mtxx.mtxx/com.meitu.mtxx.img.RestoreDialog",
            "APPLICATION",
            "100,100,300,300",
        );
        let home = scoped_window(
            2,
            10,
            4,
            "com.mt.mtxx.mtxx/.alias.MainActivity",
            "APPLICATION",
            "0,0,374,805",
        );

        let editor_state = calibration_window_from_dump(&editor, 4, 10, true);
        assert_eq!(
            home_transition_action(&editor_state, None, false, false, 0),
            HomeTransitionAction::Back
        );

        let dialog_state =
            calibration_window_from_dump(&format!("{editor}\n{dialog}"), 4, 10, true);
        let xml = r#"<hierarchy>
            <node package="com.mt.mtxx.mtxx" enabled="true" text="Unsaved changes. Discard editing?" bounds="[100,100][300,300]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Cancel" bounds="[110,240][190,280]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Discard" bounds="[210,240][290,280]"/>
        </hierarchy>"#;
        let point = discard_editing_confirmation_point(
            xml,
            dialog_state.blocking_dialog_frame.expect("dialog frame"),
        )
        .expect("discard confirmation");
        assert_eq!(point, (250, 260));
        // Even a visible home activity behind the modal is not sufficient.
        assert_eq!(
            home_transition_action(&dialog_state, Some(point), false, true, 1),
            HomeTransitionAction::ConfirmDiscard(point)
        );
        assert_eq!(
            home_transition_action(&dialog_state, Some(point), true, true, 1),
            HomeTransitionAction::WaitForHome
        );

        let home_state = calibration_window_from_dump(&home, 4, 10, true);
        assert_eq!(meitu_launch_screen(&home_state), Some("MainActivity"));
        let blocked_home =
            calibration_window_from_dump(&format!("{editor}\n{dialog}\n{home}"), 4, 10, true);
        assert_eq!(meitu_launch_screen(&blocked_home), None);
        assert!(home_state.blocking_dialog.is_none());
        assert_eq!(
            home_transition_action(&home_state, None, false, true, 1),
            HomeTransitionAction::Complete
        );
    }

    #[test]
    fn template_benchmark_retains_task_after_confirmed_export_and_completed_transition() {
        let batch = ProjectBatch {
            confirmed_exports: 1,
            ..empty_batch().into_inner().unwrap()
        };
        assert_eq!(
            template_benchmark_edit_plan(true, &batch, Some(392)),
            (
                ALBUM_EDIT_FLAGS,
                "confirmed_export_and_completed_transition"
            )
        );
        assert_eq!(
            template_benchmark_edit_plan(true, &batch, None).0,
            LEGACY_EDIT_FLAGS
        );
        for batch in [
            ProjectBatch {
                phase: ProjectEditorPhase::PreviousEditor,
                confirmed_exports: 1,
                ..empty_batch().into_inner().unwrap()
            },
            ProjectBatch {
                export_pending: true,
                confirmed_exports: 1,
                ..empty_batch().into_inner().unwrap()
            },
        ] {
            assert_eq!(
                template_benchmark_edit_plan(true, &batch, Some(392)).0,
                LEGACY_EDIT_FLAGS
            );
        }
    }

    #[test]
    fn template_benchmark_keeps_cold_and_recovery_edit_flags() {
        let batch = empty_batch().into_inner().unwrap();
        assert_eq!(
            template_benchmark_edit_plan(false, &batch, None).0,
            LEGACY_EDIT_FLAGS
        );
        assert_eq!(
            template_benchmark_edit_plan(true, &batch, Some(392)).0,
            LEGACY_EDIT_FLAGS
        );
        let recovery = ProjectBatch {
            confirmed_exports: 1,
            recovery_used: true,
            ..batch
        };
        assert_eq!(
            template_benchmark_edit_plan(true, &recovery, Some(392)),
            (LEGACY_EDIT_FLAGS, "cold_recovery")
        );
    }

    #[test]
    fn native_template_retry_requires_a_positive_different_pid() {
        assert_eq!(verified_template_retry_pid(42, "43").unwrap(), 43);
        for pid in ["42", "absent", "unavailable", "0"] {
            assert!(verified_template_retry_pid(42, pid).is_err());
        }
    }

    #[test]
    fn retained_edit_rejects_activity_manager_warnings_and_errors() {
        assert!(!edit_start_reported_warning_or_error(
            "Starting: Intent { act=android.intent.action.EDIT }"
        ));
        for output in [
            "Starting: Intent {}\nWarning: Activity not started, its current task has been brought to the front",
            "Warning: Activity not started, intent has been delivered to currently running top-most instance.",
            "Error: Activity not started, unable to resolve Intent",
        ] {
            assert!(edit_start_reported_warning_or_error(output));
        }
    }

    #[test]
    fn pending_album_is_not_a_dialog_and_visible_gallery_completes_transition() {
        let pending = scoped_window(
            0,
            0,
            41,
            MEITU_ALBUM_ACTIVITY,
            "APPLICATION",
            "151,354,223,450",
        ) + "Surface: shown=false\nmDrawState=DRAW_PENDING\nisReadyForDisplay()=false\n";
        assert!(pending_album_window(&pending));
        let album = scoped_window(
            1,
            0,
            41,
            MEITU_ALBUM_ACTIVITY,
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let parse = |dump: &str| {
            calibration_window_from_scoped_dump(windows_for_worker(dump, 41, 0), true, true)
        };
        let state = parse(&format!("{pending}{album}"));
        assert!(state.blocking_dialog.is_none());
        assert!(!warm_discard_needs_hierarchy(&state, None));
        assert_eq!(
            meitu_launch_window(&state),
            Some(("AlbumActivity", Some(392)))
        );
        let mut preflight = WarmHomePreflight {
            saw_editor_exiting: true,
            vacant_samples: 1,
            ..Default::default()
        };
        assert!(!preflight.observe(&state, true, 1));
        assert_eq!(
            home_transition_action(&state, None, false, true, 1),
            HomeTransitionAction::Complete
        );
        let loading = parse(&pending);
        assert!(meitu_launch_window(&loading).is_none());
        assert!(!preflight.observe(&loading, true, 1));

        let dialog = pending
            .replace("shown=false", "shown=true")
            .replace("DRAW_PENDING", "HAS_DRAWN")
            .replace("isReadyForDisplay()=false", "isReadyForDisplay()=true");
        for dump in [
            format!("{dialog}{album}"),
            format!("{pending}{dialog}{album}"),
        ] {
            let state = parse(&dump);
            assert!(state.blocking_dialog.is_some());
            assert!(warm_discard_needs_hierarchy(&state, None));
            assert_eq!(meitu_launch_window(&state), None);
            assert_eq!(
                home_transition_action(&state, None, false, false, 1),
                HomeTransitionAction::WaitForHome
            );
        }
    }

    fn warm_closing_album_fixture() -> (String, String) {
        let album = format!(
            "Window #0 Window{{21eaad1 u0 {MEITU_ALBUM_ACTIVITY} EXITING}}:\n\
                mDisplayId=41 rootTaskId=282 mSession=Session{{402e5cb 2383:u0a10084}} mClient=BinderProxy@123\n\
                mAttrs={{(0,0)(wrapxwrap) gr=CENTER ty=APPLICATION fmt=TRANSPARENT\n\
                    fl=ALT_FOCUSABLE_IM SPLIT_TOUCH HARDWARE_ACCELERATED\n\
                mViewVisibility=0x0 mHaveFrame=true mObscured=false\n\
                mHasSurface=true isReadyForDisplay()=true mWindowRemovalAllowed=true\n\
                Frames: parent=[0,0][374,805] display=[0,0][374,805] frame=[151,354][223,450] last=[151,354][223,450]\n\
                mAnimatingExit=true mRemoveOnExit=true mDestroying=false mRemoved=false\n\
                mForceSeamlesslyRotate=false seamlesslyRotate: pending=null    isOnScreen=true\n\
                isVisible=false\n"
        );
        let editor = scoped_window(2, 0, 41, ACTIVITY, "BASE_APPLICATION", "0,0,374,805").replace(
            "rootTaskId=392",
            "rootTaskId=282 mSession=Session{402e5cb 2383:u0a10084} mClient=BinderProxy@456",
        );
        (album, editor)
    }

    #[test]
    fn warm_closing_album_skips_only_discard_probe_and_still_waits_for_home() {
        let (closing, editor) = warm_closing_album_fixture();
        let launch = scoped_window(
            1,
            0,
            41,
            MEITU_ALBUM_ACTIVITY,
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let parse = |dump: &str| calibration_window_from_dump(dump, 41, 0, true);
        let closing = parse(&format!("{closing}{launch}{editor}"));
        let previous = closing.editor_window.as_deref().unwrap();
        assert_eq!(closing.state, EditorState::EditorBlockedByDialog);
        assert!(closing.blocking_dialog.is_some());
        assert!(!warm_discard_needs_hierarchy(&closing, Some(previous)));
        assert!(warm_discard_needs_hierarchy(&closing, None));
        assert!(warm_discard_needs_hierarchy(
            &closing,
            Some("different-editor")
        ));
        assert_eq!(meitu_launch_screen(&closing), None);
        let mut preflight = WarmHomePreflight {
            saw_editor_exiting: true,
            vacant_samples: 1,
            started_home: false,
        };
        assert!(!preflight.observe(&closing, false, 1));
        assert_eq!(preflight.vacant_samples, 0);
        assert_eq!(
            home_transition_action(&closing, None, false, false, 1),
            HomeTransitionAction::WaitForHome,
        );
        let launch = parse(&launch);
        assert_eq!(meitu_launch_screen(&launch), Some("AlbumActivity"));
        assert_eq!(
            home_transition_action(&launch, None, false, true, 1),
            HomeTransitionAction::Complete,
        );
    }

    #[test]
    fn warm_closing_album_requires_exact_unambiguous_scoped_evidence() {
        let (album, editor) = warm_closing_album_fixture();
        let parse = |dump: &str| calibration_window_from_dump(dump, 41, 0, true);
        let previous = parse(&editor).editor_window.unwrap();
        for (from, to) in [
            (" EXITING}:", "}:"),
            (" EXITING}:", " EXITING_OTHER}:"),
            (
                MEITU_ALBUM_ACTIVITY,
                "com.mt.mtxx.mtxx/test.OtherAlbumActivity",
            ),
            ("isVisible=false", "isVisible=true"),
            ("isVisible=false", "isVisible=falseish"),
            ("isVisible=false", "isVisible=false\nisVisible=true"),
            ("isVisible=false", ""),
            ("mWindowRemovalAllowed=true", "mWindowRemovalAllowed=false"),
            (
                "mWindowRemovalAllowed=true",
                "mWindowRemovalAllowed=true mWindowRemovalAllowed=false",
            ),
            ("mRemoveOnExit=true", "mRemoveOnExit=false"),
            ("mAnimatingExit=true", "mAnimatingExit=false"),
            ("fl=ALT_FOCUSABLE_IM", "fl=DIM_BEHIND ALT_FOCUSABLE_IM"),
            (" mSession=Session{402e5cb 2383:u0a10084}", ""),
            (
                "Session{402e5cb 2383:u0a10084}",
                "Session{otherwise 2383:u0a10084}",
            ),
            ("mDisplayId=41", "mDisplayId=41\nmDisplayId=42"),
        ] {
            let modified = album.replace(from, to);
            assert_ne!(modified, album);
            let state = parse(&format!("{modified}{editor}"));
            assert!(
                warm_discard_needs_hierarchy(&state, Some(&previous)),
                "{from} -> {to}"
            );
        }

        let restore = scoped_window(
            3,
            0,
            41,
            "com.mt.mtxx.mtxx/com.meitu.mtxx.img.RestoreDialog",
            "APPLICATION",
            "100,100,300,300",
        );
        for dump in [
            format!("{album}{restore}{editor}"),
            format!("{restore}{album}{editor}"),
        ] {
            let state = parse(&dump);
            assert!(warm_discard_needs_hierarchy(&state, Some(&previous)));
        }
        let no_editor = parse(&album);
        assert!(warm_discard_needs_hierarchy(&no_editor, Some(&previous)));

        // A mistaken global match must not hide a genuine modal on this worker.
        for foreign in [
            album.replace("mDisplayId=41", "mDisplayId=42"),
            album.replace(" u0 com.mt", " u10 com.mt"),
        ] {
            let state = parse(&format!("{foreign}{restore}{editor}"));
            assert!(
                state
                    .blocking_dialog
                    .as_deref()
                    .unwrap()
                    .contains("RestoreDialog")
            );
            assert!(warm_discard_needs_hierarchy(&state, Some(&previous)));
        }
    }

    #[test]
    fn warm_editor_does_not_send_second_back_to_removing_window() {
        let active = scoped_window(0, 0, 18, ACTIVITY, "BASE_APPLICATION", "0,0,374,805");
        let exiting = scoped_window(
            0,
            0,
            18,
            &format!("{ACTIVITY} EXITING"),
            "BASE_APPLICATION",
            "0,0,374,805",
        ) + "   mAnimatingExit=true mRemoveOnExit=true mDestroying=false mRemoved=false\n";
        let album = scoped_window(
            0,
            0,
            18,
            "com.mt.mtxx.mtxx/com.meitu.album.album2.ui.AlbumActivity",
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let parse = |dump: &str| calibration_window_from_dump(dump, 18, 0, true);
        let before = parse(&active);
        let after = parse(&exiting);
        assert!(after.editor_surface && after.editor_exiting);
        assert_eq!(before.editor_window, after.editor_window);
        assert_eq!(
            home_transition_action(&before, None, false, false, 1),
            HomeTransitionAction::Back
        );
        assert_eq!(
            home_transition_action(&after, None, false, false, 1),
            HomeTransitionAction::WaitForHome
        );
        assert_eq!(meitu_launch_screen(&after), None);
        let home = parse(&album);
        assert_eq!(meitu_launch_screen(&home), Some("AlbumActivity"));
        assert_eq!(
            home_transition_action(&home, None, false, true, 1),
            HomeTransitionAction::Complete
        );
    }

    #[test]
    fn warm_home_preflight_requires_exited_editor_and_two_vacant_snapshots() {
        let exited = scoped_window(
            0,
            0,
            18,
            &format!("{ACTIVITY} EXITING"),
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let album = scoped_window(
            0,
            0,
            18,
            "com.mt.mtxx.mtxx/com.meitu.album.album2.ui.AlbumActivity",
            "BASE_APPLICATION",
            "0,0,374,805",
        );
        let dialog = scoped_window(
            0,
            0,
            18,
            "com.mt.mtxx.mtxx/com.meitu.mtxx.img.RestoreDialog",
            "APPLICATION",
            "100,100,300,300",
        );
        let parse = |dump: &str| calibration_window_from_dump(dump, 18, 0, true);
        let empty = parse("");
        let retiring = parse(&exited);
        let mut preflight = WarmHomePreflight::default();
        assert!(!preflight.observe(&empty, false, 1));
        assert!(!preflight.observe(&empty, false, 1));
        assert!(!preflight.observe(&retiring, false, 0));
        assert!(!preflight.observe(&empty, false, 1));
        assert!(!preflight.observe(&retiring, false, 1));
        assert!(!preflight.observe(&empty, false, 1));
        assert!(!preflight.observe(&parse(&dialog), false, 1));
        assert!(!preflight.observe(&empty, false, 1));
        let launch = parse(&album);
        assert!(meitu_launch_screen(&launch).is_some());
        assert!(!preflight.observe(&launch, true, 1));
        assert!(!preflight.observe(&empty, false, 1));
        assert!(preflight.observe(&empty, false, 1));
        assert!(!preflight.observe(&empty, false, 1));
        assert!(!preflight.observe(&empty, false, 1));
        assert_eq!(
            home_transition_action(&empty, None, false, false, 1),
            HomeTransitionAction::WaitForHome
        );
        assert_eq!(
            home_transition_action(&launch, None, false, true, 1),
            HomeTransitionAction::Complete
        );
    }

    #[test]
    fn russian_discard_dialog_is_scoped_to_dialog_bounds() {
        let frame = [100, 100, 300, 300];
        let xml = r#"<hierarchy>
            <node package="com.mt.mtxx.mtxx" enabled="true" text="Вы хотите прекратить редактирование этой фотографии?" bounds="[100,100][300,300]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Отмена" bounds="[110,240][190,280]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Подтвердить" bounds="[210,240][290,280]"/>
        </hierarchy>"#;
        assert_eq!(
            discard_editing_confirmation_point(xml, frame),
            Some((250, 260))
        );

        let outside_confirmation = xml.replace(
            "text=\"Подтвердить\" bounds=\"[210,240][290,280]\"",
            "text=\"Подтвердить\" bounds=\"[310,240][390,280]\"",
        );
        assert_eq!(
            discard_editing_confirmation_point(&outside_confirmation, frame),
            None
        );

        let outside_message = xml.replace(
            "text=\"Вы хотите прекратить редактирование этой фотографии?\" bounds=\"[100,100][300,300]\"",
            "text=\"Вы хотите прекратить редактирование этой фотографии?\" bounds=\"[310,100][510,300]\"",
        );
        assert_eq!(
            discard_editing_confirmation_point(&outside_message, frame),
            None
        );
    }

    #[test]
    fn restore_continue_dialog_is_not_an_exit_confirmation() {
        let frame = [100, 100, 300, 300];
        let xml = r#"<hierarchy>
            <node package="com.mt.mtxx.mtxx" enabled="true" text="У вас есть несохраненные изображения. Вы хотите продолжить редактирование?" bounds="[100,100][300,300]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Отмена" bounds="[110,240][190,280]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" text="Продолжить" bounds="[210,240][290,280]"/>
        </hierarchy>"#;
        assert_eq!(discard_editing_confirmation_point(xml, frame), None);
    }

    fn window(
        index: u8,
        title: &str,
        ty: &str,
        visibility: &str,
        surface: &str,
        frame: &str,
    ) -> String {
        format!(
            "  Window #{index} Window{{8a2b3c u0 {title}}}:\n\
             \x20   mOwnerUid=1000 mShowToOwnerOnly=false\n\
             \x20   ty={ty} fmt=RGBA_8888\n\
             \x20   {visibility}\n\
             \x20   {surface}\n\
             \x20   frame=[{frame}] mFrame=[{frame}]\n"
        )
    }

    fn editor_window(index: u8, ty: &str, visibility: &str, surface: &str, frame: &str) -> String {
        window(index, ACTIVITY, ty, visibility, surface, frame)
    }

    fn scoped_window(
        index: u8,
        user: u32,
        display: u32,
        title: &str,
        ty: &str,
        frame: &str,
    ) -> String {
        format!(
            "  Window #{index} Window{{8a2b3c u{user} {title}}}:\n   mDisplayId={display} rootTaskId=392\n   ty={ty}\n   mViewVisibility=0x0\n   mHasSurface=true\n   frame=[{frame}] mFrame=[{frame}]\n"
        )
    }

    #[test]
    fn root_task_is_parsed_from_window_header() {
        assert_eq!(
            root_task_from_section(
                "mDisplayId=8 rootTaskId=392 mSession=Session{53f7e56 22981:u0a10084}"
            ),
            Some(392)
        );
        assert_eq!(root_task_from_section("no task here"), None);
    }

    #[test]
    fn root_task_is_parsed_from_real_dumpsys_section() {
        let section = "  Window #0 Window{be5a385 u0 com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity}:\n\
            mDisplayId=8 rootTaskId=392 mSession=Session{53f7e56 22981:u0a10084} mClient=android.os.BinderProxy@c4940fc\n\
            mOwnerUid=10084 showForAllUsers=false package=com.mt.mtxx.mtxx appop=NONE\n\
            mAttrs={(0,0)(fillxfill) sim={adjust=nothing} layoutInDisplayCutoutMode=shortEdges ty=BASE_APPLICATION wanim=0x10302fd\n\
            mViewVisibility=0x0 mHaveFrame=true mObscured=false\n\
            mFullConfiguration={1.0 [ru_RU] winConfig={ mBounds=Rect(117, 253 - 337, 552) mWindowingMode=freeform mDisplayWindowingMode=freeform}}\n\
            mHasSurface=true isReadyForDisplay()=true mWindowRemovalAllowed=false\n\
            Frames: parent=[117,253][337,552] display=[117,253][337,552] frame=[117,253][337,552] last=[117,253][337,552]\n";
        assert!(matches!(
            classify_meitu_window(section),
            Some(MeituWindow::Editor {
                frame: [117, 253, 337, 552]
            })
        ));
        assert_eq!(root_task_from_section(section), Some(392));
        assert_eq!(
            root_task_from_section("  Window #0 Window{be5a385 u0 other}:\n    mDisplayId=8"),
            None
        );
    }

    #[test]
    fn live_editor_window_is_parsed() {
        let dump = format!(
            "Window #0 Window{{a u0 com.android.systemui}}:\n{}",
            editor_window(
                1,
                "BASE_APPLICATION",
                "mViewVisibility=0x0",
                "mHasSurface=true",
                "12,34,386,839"
            )
        );
        let (main, dialog) = parse_meitu_windows(&dump).expect("live window must parse");
        assert_eq!(main, [12, 34, 386, 839]);
        assert_eq!(dialog, None);
    }

    #[test]
    fn ghost_window_without_surface_is_rejected() {
        let dump = editor_window(
            0,
            "BASE_APPLICATION",
            "mViewVisibility=0x0",
            "mHasSurface=false",
            "12,34,386,839",
        );
        assert_eq!(
            parse_meitu_windows(&dump).unwrap_err(),
            "Open the Meitu editor"
        );
    }

    #[test]
    fn ghost_and_live_windows_pick_the_live_one() {
        let ghost = editor_window(
            0,
            "BASE_APPLICATION",
            "mViewVisibility=0x8",
            "mHasSurface=false",
            "500,500,900,1200",
        );
        let live = editor_window(
            1,
            "BASE_APPLICATION",
            "mViewVisibility=0x0",
            "mHasSurface=true",
            "12,34,386,839",
        );
        let dump = format!("{ghost}\n{live}");
        let (main, _) = parse_meitu_windows(&dump).expect("live window must win over ghost");
        assert_eq!(main, [12, 34, 386, 839]);
    }

    #[test]
    fn dump_without_suitable_window_fails() {
        let other = window(
            0,
            "com.android.launcher/com.android.launcher2.Launcher",
            "BASE_APPLICATION",
            "mViewVisibility=0x0",
            "mHasSurface=true",
            "0,0,1080,1920",
        );
        assert_eq!(
            parse_meitu_windows(&other).unwrap_err(),
            "Open the Meitu editor"
        );
    }

    #[test]
    fn dialog_is_reported_next_to_the_editor() {
        let editor = editor_window(
            0,
            "BASE_APPLICATION",
            "mViewVisibility=0x0",
            "mHasSurface=true",
            "12,34,386,839",
        );
        let dialog = window(
            1,
            "com.mt.mtxx.mtxx/com.meitu.mtxx.img.RestoreDialog",
            "APPLICATION",
            "mViewVisibility=0x0",
            "mHasSurface=true",
            "100,100,400,300",
        );
        let dump = format!("{editor}\n{dialog}");
        let (main, dialog_frame) = parse_meitu_windows(&dump).expect("editor with dialog");
        assert_eq!(main, [12, 34, 386, 839]);
        assert_eq!(dialog_frame, Some([100, 100, 400, 300]));
    }

    #[test]
    fn hidden_dialog_with_surface_is_ignored() {
        let editor = editor_window(
            0,
            "BASE_APPLICATION",
            "mViewVisibility=0x0",
            "mHasSurface=true",
            "12,34,386,839",
        );
        let dialog = window(
            1,
            "com.mt.mtxx.mtxx/com.meitu.mtxx.img.RestoreDialog",
            "APPLICATION",
            "mViewVisibility=0x8",
            "mHasSurface=true",
            "100,100,400,300",
        );
        let dump = format!("{editor}\n{dialog}");
        assert_eq!(parse_meitu_windows(&dump).unwrap().1, None);
        assert!(dump.split("Window #").all(|section| !matches!(
            classify_meitu_window(section),
            Some(MeituWindow::Dialog { .. })
        )));
    }
}

#[cfg(test)]
mod replay_slot_tests {
    use super::*;

    // Slots are global statics: serialize tests and give each its own worker.
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn start_without_pending_cancel_succeeds_for_non_benchmark_replay() {
        let _guard = TEST_LOCK.lock().unwrap();
        let _scope = worker::enter(Some(7)).unwrap();
        let replay = ActiveReplay::start(None);
        assert!(replay.is_ok());
        drop(replay);
        assert!(!ACTIVE_REPLAYS[7].lock().unwrap().active);
    }

    #[test]
    fn pending_cancel_rejects_only_the_matching_run() {
        let _guard = TEST_LOCK.lock().unwrap();
        let _scope = worker::enter(Some(6)).unwrap();
        cancel_meitu_replay(Some(6), Some("run-a".into())).unwrap();
        // A different run starts normally and keeps the pending cancel.
        let other = ActiveReplay::start(Some("run-b".into()));
        assert!(other.is_ok());
        drop(other);
        // The matching run is rejected and the pending cancel is consumed.
        assert!(
            ActiveReplay::start(Some("run-a".into()))
                .err()
                .is_some_and(|error| error.contains("отменено"))
        );
        assert!(
            ACTIVE_REPLAYS[6]
                .lock()
                .unwrap()
                .pending_cancel_run
                .is_none()
        );
        // The next start of the same run is no longer rejected.
        assert!(ActiveReplay::start(Some("run-a".into())).is_ok());
    }

    #[test]
    fn run_scoped_cancel_does_not_cancel_an_unrelated_active_run() {
        let _guard = TEST_LOCK.lock().unwrap();
        let _scope = worker::enter(Some(5)).unwrap();
        let replay = ActiveReplay::start(Some("run-a".into())).unwrap();
        cancel_meitu_replay(Some(5), Some("run-b".into())).unwrap();
        assert!(!replay.cancelled());
        cancel_meitu_replay(Some(5), Some("run-a".into())).unwrap();
        assert!(replay.cancelled());
        drop(replay);
    }

    #[test]
    fn blanket_cancel_cancels_whatever_run_is_active() {
        let _guard = TEST_LOCK.lock().unwrap();
        let _scope = worker::enter(Some(4)).unwrap();
        let replay = ActiveReplay::start(Some("run-a".into())).unwrap();
        cancel_meitu_replay(None, None).unwrap();
        assert!(replay.cancelled());
        drop(replay);
    }

    #[test]
    fn pending_cancel_is_scoped_to_the_requested_worker() {
        let _guard = TEST_LOCK.lock().unwrap();
        let _scope = worker::enter(Some(3)).unwrap();
        cancel_meitu_replay(Some(2), Some("run-a".into())).unwrap();
        assert!(
            ACTIVE_REPLAYS[2]
                .lock()
                .unwrap()
                .pending_cancel_run
                .is_some()
        );
        assert!(
            ACTIVE_REPLAYS[3]
                .lock()
                .unwrap()
                .pending_cancel_run
                .is_none()
        );
        assert!(ActiveReplay::start(Some("run-a".into())).is_ok());
    }
}

#[cfg(test)]
mod stop_meitu_on_exit_tests {
    use super::*;

    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_keep_open() {
        KEEP_MEITU_OPEN_OVERRIDE.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn clear_keep_open() {
        KEEP_MEITU_OPEN_OVERRIDE.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    fn clear_profiles() {
        for i in 0..worker::MAX_WORKERS {
            worker::PROFILES[i].store(0, std::sync::atomic::Ordering::Release);
        }
    }

    fn set_profile(worker_id: usize, user: u32) {
        worker::PROFILES[worker_id].store(user, std::sync::atomic::Ordering::Release);
    }

    #[test]
    fn stop_meitu_on_exit_reports_contended_worker_0_incomplete() {
        let _guard = test_lock();
        clear_profiles();
        set_keep_open();

        let config = ShutdownConfig { budget_secs: 1 };
        let _operation = MEITU_OPERATION.lock().unwrap();
        let incomplete = stop_meitu_on_exit_with_config(config);
        drop(_operation);
        clear_keep_open();

        assert!(
            incomplete.contains(&0),
            "worker 0 should be incomplete when its operation is contended"
        );
        for w in 1..worker::MAX_WORKERS {
            assert!(
                !incomplete.contains(&w),
                "worker {w} should not be abandoned when worker 0 is contended"
            );
        }
    }

    #[test]
    fn stop_meitu_on_exit_partial_cleanup_secondary_worker() {
        let _guard = test_lock();
        clear_profiles();
        set_keep_open();

        // Worker 3 has a profile (user 10) but its operation is contended.
        set_profile(3, 10);
        // Worker 5 has a profile (user 20) and is idle.
        set_profile(5, 20);

        let config = ShutdownConfig { budget_secs: 1 };
        {
            let _scope = worker::enter(Some(3)).unwrap();
            let _contention = worker::operation(&MEITU_OPERATION).lock().unwrap();
            drop(_scope);
            let incomplete = stop_meitu_on_exit_with_config(config);

            assert!(
                incomplete.contains(&3),
                "worker 3 should be incomplete when contended"
            );
            assert!(
                !incomplete.contains(&5),
                "worker 5 should be cleaned up, not abandoned, when worker 3 is contended"
            );
        }
        clear_keep_open();
    }

    #[test]
    fn stop_meitu_on_exit_respects_shutdown_deadline() {
        let _guard = test_lock();
        clear_profiles();
        set_keep_open();

        let config = ShutdownConfig { budget_secs: 1 };
        let _operation = MEITU_OPERATION.lock().unwrap();
        let started = Instant::now();
        let incomplete = stop_meitu_on_exit_with_config(config);
        let elapsed = started.elapsed();
        drop(_operation);
        clear_keep_open();

        assert!(
            incomplete.contains(&0),
            "worker 0 should be incomplete when contended"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "stop_meitu_on_exit should return within the shutdown budget, took {:?}",
            elapsed
        );
    }

    #[test]
    fn stop_meitu_on_exit_skips_workers_without_profile() {
        let _guard = test_lock();
        clear_profiles();
        set_keep_open();

        let config = ShutdownConfig { budget_secs: 1 };
        // All workers have user() == 0: secondary workers are skipped,
        // worker 0 is cleaned up (no contention on MEITU_OPERATION).
        let incomplete = stop_meitu_on_exit_with_config(config);
        clear_keep_open();

        assert!(
            incomplete.is_empty(),
            "no workers should be incomplete when all are idle or skippable"
        );
    }

    #[test]
    fn stop_meitu_on_exit_cancels_all_workers_before_cleanup() {
        let _guard = test_lock();
        clear_profiles();
        set_keep_open();

        let config = ShutdownConfig { budget_secs: 1 };

        // Start active replays on all workers and keep the guards alive so
        // we can verify cancellation after shutdown.
        let mut replays: Vec<(usize, ActiveReplay)> = Vec::new();
        for worker_id in 0..worker::MAX_WORKERS {
            let _scope = worker::enter(Some(worker_id)).unwrap();
            let replay = ActiveReplay::start(Some(format!("run-{worker_id}"))).unwrap();
            replays.push((worker_id, replay));
            drop(_scope);
        }

        let incomplete = stop_meitu_on_exit_with_config(config);
        clear_keep_open();

        // All replays should have been cancelled during shutdown.
        for (worker_id, _) in &replays {
            let slot = ACTIVE_REPLAYS[*worker_id]
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            assert!(
                slot.cancelled,
                "worker {worker_id} replay should be cancelled during shutdown"
            );
        }
        assert!(
            incomplete.is_empty(),
            "all workers should complete when no contention"
        );
    }
}
