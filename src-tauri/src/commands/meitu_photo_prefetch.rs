use super::{
    AdbCommandResult, PROJECT_SYSTEM_OPERATION, ProjectEditorPhase, adb_cmd, android_runtime_lost,
    check_project_runtime, cleanup_media_inventory, describe_result, diag, hierarchy_target,
    meitu_benchmark_inputs::{self, BenchmarkInputRequest},
    project_batch, project_command_error, record_pending_media_cleanup, run_command,
    storage_hygiene, worker,
};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Target = (u32, u32, String);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
// Temporarily disable background preparation for the effect-verification control benchmark.
const BACKGROUND_PREFETCH_ENABLED: bool = false;
static INPUT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrefetchPhotoRequest {
    pub queue_id: String,
    pub job_id: usize,
    pub photo_id: String,
    pub path: String,
    pub benchmark_input: Option<BenchmarkInputRequest>,
}

impl PrefetchPhotoRequest {
    pub(super) fn matches_open(
        &self,
        path: &str,
        benchmark: Option<&BenchmarkInputRequest>,
    ) -> bool {
        !self.queue_id.is_empty()
            && self.queue_id.len() <= 96
            && self
                .queue_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            && self.job_id != 0
            && !self.photo_id.is_empty()
            && self.photo_id.len() <= 256
            && self.path == path
            && self.benchmark_input.as_ref() == benchmark
            && match benchmark {
                Some(bench) => {
                    self.path.is_empty()
                        && bench.run_id == self.queue_id
                        && bench.job.checked_add(1) == Some(self.job_id)
                        && bench.input_id == self.photo_id
                }
                None => !self.path.is_empty(),
            }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefetchReport {
    pub job_id: usize,
    pub preparation_started: bool,
    pub preparation_completed: bool,
    pub preparation_failed: bool,
    pub preparation_ms: u64,
    pub overlap_ms: u64,
    pub wait_for_prepared_ms: u64,
    pub reused_prepared: bool,
    pub fallback_reason: Option<String>,
    pub invalidated: bool,
}

struct FileStamp {
    size: u64,
    modified: SystemTime,
}

impl FileStamp {
    fn read(path: &Path) -> Result<Self, String> {
        let metadata = path.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("Meitu: input is not a nonempty file".into());
        }
        Ok(Self {
            size: metadata.len(),
            modified: metadata.modified().map_err(|error| error.to_string())?,
        })
    }

    fn matches(&self, path: &Path) -> bool {
        Self::read(path)
            .is_ok_and(|value| self.size == value.size && self.modified == value.modified)
    }
}

pub(super) struct InputLocation {
    pub(super) path: String,
    pub(super) media_id: String,
    pub(super) uri: String,
    pub(super) push_ms: u64,
    pub(super) index_ms: u64,
    pub(super) generation: Option<Target>,
}

struct PreparedPhoto {
    request: PrefetchPhotoRequest,
    worker: usize,
    generation: Target,
    input: InputLocation,
    source_stamp: FileStamp,
    preparation_ms: u64,
}

impl PreparedPhoto {
    fn belongs(
        &self,
        request: &PrefetchPhotoRequest,
        worker: usize,
        user: u32,
        generation: &Target,
    ) -> bool {
        self.request == *request
            && self.worker == worker
            && self.generation == *generation
            && self.generation.1 == user
            && storage_hygiene::canonical_apricot_input_path(user, &self.input.path).is_some()
            && !self.input.media_id.is_empty()
            && self
                .input
                .media_id
                .bytes()
                .all(|byte| byte.is_ascii_digit())
            && self.input.uri
                == format!(
                    "content://media/external/images/media/{}",
                    self.input.media_id
                )
    }
}

fn ms(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

struct PreparationBudget<'a> {
    deadline: Option<Instant>,
    cancel: Option<&'a AtomicBool>,
}

impl PreparationBudget<'_> {
    fn check(&self) -> Result<Duration, String> {
        if self
            .cancel
            .is_some_and(|cancel| cancel.load(Ordering::Acquire))
        {
            return Err("cancelled".into());
        }
        let remaining = self.deadline.map_or(IO_TIMEOUT, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        if remaining.is_zero() {
            return Err("preparation deadline exceeded".into());
        }
        Ok(remaining.min(IO_TIMEOUT))
    }
}

fn storage_shell(adb: &Path, script: &str, timeout: Duration) -> AdbCommandResult {
    let script = if worker::user() == 0 {
        script.to_owned()
    } else {
        format!("su -c {}", worker::quote(script))
    };
    run_command(adb_cmd(adb).args(["shell", &script]), timeout)
}

fn shell_success(result: &AdbCommandResult) -> Result<(), String> {
    if result.success {
        Ok(())
    } else {
        Err(describe_result(result))
    }
}

pub(super) fn prepare_foreground(
    adb: &Path,
    path: &Path,
    project: bool,
    strict_media: bool,
) -> Result<InputLocation, String> {
    prepare_photo(
        adb,
        path,
        project,
        strict_media,
        &PreparationBudget {
            deadline: None,
            cancel: None,
        },
    )
    .map_err(|error| {
        if project {
            project_command_error(error)
        } else {
            error
        }
    })
}

fn prepare_photo(
    adb: &Path,
    source: &Path,
    project: bool,
    strict_media: bool,
    budget: &PreparationBudget<'_>,
) -> Result<InputLocation, String> {
    budget.check()?;
    let push_started = Instant::now();
    let worker_id = worker::index();
    let user = worker::user();
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
    if ext.is_empty() || !ext.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Meitu: invalid input extension".into());
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = INPUT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    // Keep the existing owned filename grammar (worker + one numeric token).
    let file = format!("apricot_{worker_id}_{nanos}{sequence:020}.{ext}");
    let directory = format!("/storage/emulated/{user}/Pictures/Apricot");
    let canonical = format!("{directory}/{file}");
    let remote_dir = if worker_id == 0 {
        directory
    } else {
        format!("{}/Pictures/Apricot", worker::storage())
    };
    let remote = format!("{remote_dir}/{file}");
    // The WSA sync service may reject emulated storage writes even when shell can write.
    // Manual native editing uses the same temporary transfer route without root.
    let stage =
        (worker_id != 0 || (!project && strict_media)).then(|| format!("/data/local/tmp/{file}"));
    // The durable media duty is recorded before push/scan can be interrupted.
    // The existing orphan sweep owns surviving backing files; normal teardown
    // removes exact staged paths in a coordinated batch. Never clean here.
    if strict_media {
        let canonical = storage_hygiene::canonical_apricot_input_path(user, &remote)
            .ok_or("Meitu: input path outside the owned staging area")?;
        record_pending_media_cleanup(&canonical, user)?;
    }
    project_batch()
        .lock()
        .map_err(|error| error.to_string())?
        .inputs
        .push(remote.clone());
    let mkdir = if worker_id == 0 {
        format!("mkdir -p {remote_dir}")
    } else {
        format!("mkdir -p {remote_dir} && chown 1023:1023 {remote_dir} && chmod 775 {remote_dir}")
    };
    shell_success(&storage_shell(adb, &mkdir, budget.check()?))?;
    let destination = stage.as_deref().unwrap_or(&remote);
    let pushed = run_command(
        adb_cmd(adb).arg("push").arg(source).arg(destination),
        budget.check()?,
    );
    let pushed_ok = shell_success(&pushed).map_err(|error| format!("ADB push: {error}"));
    if let Some(stage) = stage {
        let copied = match pushed_ok {
            Err(error) => Err(error),
            Ok(()) => budget.check().and_then(|remaining| {
                let script = if worker_id == 0 {
                    format!("cp -- {stage} {remote}")
                } else {
                    format!(
                        "cp -- {stage} {remote} && chown 1023:1023 {remote} && chmod 664 {remote}"
                    )
                };
                shell_success(&storage_shell(adb, &script, remaining))
            }),
        };
        // Always release the exact transfer artifact, even
        // after cancellation. Reuse the existing bounded removal command.
        let removed = super::remove_android_file(adb, &stage);
        copied?;
        removed?;
    } else {
        pushed_ok?;
    }
    let push_ms = ms(push_started.elapsed());
    eprintln!(
        "[audit] photo.push_ms={push_ms} bytes={}",
        source.metadata().map(|m| m.len()).unwrap_or(0)
    );
    let index_started = Instant::now();
    let scan = format!(
        "content call --user {user} --uri content://media/external --method scan_file --arg {canonical}"
    );
    let scan_result = storage_shell(adb, &scan, budget.check()?);
    if !scan_result.success && android_runtime_lost(&describe_result(&scan_result)) {
        return Err(describe_result(&scan_result));
    }
    // A non-transport scan error can still index asynchronously. Require a
    // matching, clean MediaStore response, not scan command exit status.
    let selection = if strict_media {
        let predicate = worker::quote(&format!("_data = '{canonical}'"));
        format!("--projection _id:_data --where {predicate}")
    } else {
        "--projection _id:_display_name".to_owned()
    };
    let query = format!(
        "content query --user {user} --uri content://media/external/images/media {selection}"
    );
    let mut media_id = None;
    for _ in 0..8 {
        if project {
            check_project_runtime()?;
        }
        let result = storage_shell(adb, &query, budget.check()?);
        if !result.success && android_runtime_lost(&describe_result(&result)) {
            return Err(describe_result(&result));
        }
        if strict_media {
            if let Ok(output) = cleanup_media_inventory(&result) {
                let mut matches = output
                    .lines()
                    .filter_map(storage_hygiene::media_inventory_row)
                    .filter(|(_, _, path)| *path == canonical);
                media_id = matches
                    .next()
                    .filter(|_| matches.next().is_none())
                    .map(|(_, id, _)| id.to_owned());
            }
        } else if result.success {
            media_id = result.stdout.lines().find_map(|line| {
                if !line.trim_end().ends_with(&format!("_display_name={file}")) {
                    return None;
                }
                let id: String = line
                    .split("_id=")
                    .nth(1)?
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                (!id.is_empty()).then_some(id)
            });
        }
        if media_id.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(250).min(budget.check()?));
    }
    budget.check()?;
    let media_id = media_id.ok_or("Photo was pushed, but MediaStore did not index it in time")?;
    let uri = format!("content://media/external/images/media/{media_id}");
    let index_ms = ms(index_started.elapsed());
    eprintln!("[audit] photo.media_index_ms={index_ms}");
    Ok(InputLocation {
        path: remote,
        media_id,
        uri,
        push_ms,
        index_ms,
        generation: None,
    })
}

struct Flight {
    request: PrefetchPhotoRequest,
    cancel: Arc<AtomicBool>,
    task: Option<JoinHandle<Result<PreparedPhoto, String>>>,
    /// Timestamp fences use the same Rust monotonic clock in both threads.
    timing: Arc<Mutex<FlightTiming>>,
}

#[derive(Default)]
struct FlightTiming {
    preparation: Option<(Instant, Option<Instant>)>,
    applying: Option<(Instant, Option<Instant>)>,
    failed: bool,
}

impl FlightTiming {
    fn overlap(&self) -> Duration {
        match (self.preparation, self.applying) {
            (Some((prep, Some(prepared))), Some((apply, Some(applied)))) => prepared
                .min(applied)
                .saturating_duration_since(prep.max(apply)),
            _ => Duration::ZERO,
        }
    }
}

pub(super) struct ApplyOverlap(Arc<Mutex<FlightTiming>>);

impl Drop for ApplyOverlap {
    fn drop(&mut self) {
        if let Ok(mut timing) = self.0.lock()
            && let Some((_, end)) = timing.applying.as_mut()
        {
            *end = Some(Instant::now());
        }
    }
}

#[derive(Default)]
struct Slot {
    pending_cancel: Option<String>,
    flight: Option<Flight>,
    terminal: Option<(String, PrefetchReport)>,
}

static SLOTS: [Mutex<Slot>; worker::MAX_WORKERS] = [const {
    Mutex::new(Slot {
        pending_cancel: None,
        flight: None,
        terminal: None,
    })
}; worker::MAX_WORKERS];

pub(super) fn start(
    request: Option<PrefetchPhotoRequest>,
    run_id: Option<&str>,
    generation: &Target,
    adb: &Path,
) -> Option<ApplyOverlap> {
    if !BACKGROUND_PREFETCH_ENABLED {
        return None;
    }
    let request = request?;
    let id = worker::index();
    let user = worker::user();
    if run_id.is_some_and(|run| run != request.queue_id.as_str())
        || super::android_animations::ensure_owner(&request.queue_id).is_err()
        || id != 0 // This pipeline is admitted for the single-worker queue only.
        || generation.0 == 0
        || generation.1 != user
        || !request.matches_open(&request.path, request.benchmark_input.as_ref())
        || !project_batch().lock().ok().is_some_and(|batch| {
            batch.phase == ProjectEditorPhase::EditorActive
                && batch.prefetch_editor.as_ref().is_some_and(|current| {
                    current.queue_id == request.queue_id
                        && current.job_id.checked_add(1) == Some(request.job_id)
                })
        })
    {
        return None;
    }
    let mut slot = SLOTS[id].lock().ok()?;
    if slot.flight.is_some() || slot.pending_cancel.as_ref() == Some(&request.queue_id) {
        return None;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let timing = Arc::new(Mutex::new(FlightTiming {
        applying: Some((Instant::now(), None)),
        ..FlightTiming::default()
    }));
    let adb = adb.to_owned();
    let task_request = request.clone();
    let target = generation.clone();
    let task_cancel = Arc::clone(&cancel);
    let task_timing = Arc::clone(&timing);
    let started = Instant::now();
    let attempt = thread::Builder::new()
        .name("apricot-photo-prefetch".into())
        .spawn(move || {
            let preparation_started = Instant::now();
            if let Ok(mut timing) = task_timing.lock() {
                timing.preparation = Some((preparation_started, None));
            }
            let result: Result<PreparedPhoto, String> = (|| {
                let _scope = worker::enter_project(Some(id))?;
                worker::require_profile()?;
                // No editor mutex: this guard only excludes system mutations.
                // Never wait behind a writer while the applying worker owns a read guard.
                let _system = PROJECT_SYSTEM_OPERATION
                    .try_read()
                    .map_err(|_| "system-operation")?;
                let budget = PreparationBudget {
                    deadline: Some(started + IO_TIMEOUT),
                    cancel: Some(&task_cancel),
                };
                budget.check()?;
                if worker::user() != user || hierarchy_target().as_ref() != Some(&target) {
                    return Err("session-changed".into());
                }
                let staged = task_request
                    .benchmark_input
                    .as_ref()
                    .map(meitu_benchmark_inputs::peek)
                    .transpose()?;
                let source = staged.as_ref().map_or_else(
                    || Path::new(&task_request.path),
                    |stage| stage.path.as_path(),
                );
                let stamp = FileStamp::read(source)?;
                let input = prepare_photo(&adb, source, true, true, &budget)?;
                if !stamp.matches(source) {
                    return Err("source-changed".into());
                }
                budget.check()?;
                if hierarchy_target().as_ref() != Some(&target) {
                    return Err("session-changed".into());
                }
                Ok(PreparedPhoto {
                    request: task_request,
                    worker: id,
                    generation: target,
                    input,
                    source_stamp: stamp,
                    preparation_ms: ms(preparation_started.elapsed()),
                })
            })();
            if let Ok(mut timing) = task_timing.lock() {
                timing.preparation = Some((preparation_started, Some(Instant::now())));
                timing.failed = result.as_ref().is_err_and(|reason| {
                    !task_cancel.load(Ordering::Acquire)
                        && reason != "session-changed"
                        && !android_runtime_lost(reason)
                        && !reason.starts_with("Meitu Android runtime lost")
                });
            }
            if let Err(reason) = &result {
                diag(&format!(
                    "[prefetch] background preparation did not produce an input: {reason}"
                ));
            }
            result
        });
    let task = match attempt {
        Ok(task) => task,
        Err(_) => {
            slot.terminal = Some((
                request.queue_id.clone(),
                PrefetchReport {
                    job_id: request.job_id,
                    preparation_failed: true,
                    fallback_reason: Some("background-start-failed".into()),
                    ..Default::default()
                },
            ));
            return None;
        }
    };
    slot.flight = Some(Flight {
        request,
        cancel,
        task: Some(task),
        timing: Arc::clone(&timing),
    });
    Some(ApplyOverlap(timing))
}

fn log(report: &PrefetchReport) {
    eprintln!(
        "[prefetch] job_id={} preparation_started={} preparation_completed={} preparation_ms={} overlap_ms={} wait_for_prepared_ms={} reused_prepared={} fallback_reason={:?} invalidated={}",
        report.job_id,
        report.preparation_started,
        report.preparation_completed,
        report.preparation_ms,
        report.overlap_ms,
        report.wait_for_prepared_ms,
        report.reused_prepared,
        report.fallback_reason,
        report.invalidated,
    );
}

// Serialized by the existing per-worker operation guard. Keep the Flight
// visible during the join so cancel_meitu_replay can still wake its budget.
fn resolve(
    slot: &Mutex<Slot>,
    select: impl FnOnce(&PrefetchPhotoRequest) -> bool,
) -> Option<(Option<PreparedPhoto>, PrefetchReport, String)> {
    let (task, cancel, relevant) = {
        let mut slot = slot.lock().ok()?;
        let flight = slot.flight.as_mut()?;
        let relevant = select(&flight.request);
        if !relevant {
            flight.cancel.store(true, Ordering::Release);
        }
        (flight.task.take()?, Arc::clone(&flight.cancel), relevant)
    };
    let waited = Instant::now();
    let result = task.join();
    let wait = ms(waited.elapsed());
    let flight = slot.lock().ok()?.flight.take()?;
    let timing = flight.timing.lock().ok()?;
    let mut report = PrefetchReport {
        job_id: flight.request.job_id,
        preparation_started: timing.preparation.is_some(),
        preparation_completed: matches!(result, Ok(Ok(_))),
        preparation_failed: timing.failed || result.is_err(),
        preparation_ms: match &result {
            Ok(Ok(photo)) => photo.preparation_ms,
            _ => timing
                .preparation
                .and_then(|(start, end)| end.map(|end| ms(end.saturating_duration_since(start))))
                .unwrap_or_default(),
        },
        overlap_ms: ms(timing.overlap()),
        wait_for_prepared_ms: if relevant { wait } else { 0 },
        ..PrefetchReport::default()
    };
    let invalidated = !relevant
        || cancel.load(Ordering::Acquire)
        || matches!(&result, Ok(Err(reason)) if reason == "session-changed" || android_runtime_lost(reason) || reason.starts_with("Meitu Android runtime lost"));
    if invalidated {
        report.invalidated = true;
        report.fallback_reason = Some("cancelled-or-session-changed".into());
        return Some((None, report, flight.request.queue_id));
    }
    match result {
        Ok(Ok(photo)) => Some((Some(photo), report, flight.request.queue_id)),
        _ => {
            report.fallback_reason = Some("preparation-failed".into());
            Some((None, report, flight.request.queue_id))
        }
    }
}

pub(super) fn take(
    request: Option<&PrefetchPhotoRequest>,
    source: &Path,
    adb: &Path,
) -> (Option<InputLocation>, Option<PrefetchReport>) {
    let id = worker::index();
    let resolved = resolve(&SLOTS[id], |prepared| Some(prepared) == request);
    let Some((prepared, mut report, _)) = resolved else {
        let terminal = SLOTS[id].lock().ok().and_then(|mut slot| {
            request
                .filter(|request| {
                    slot.terminal.as_ref().is_some_and(|(queue, prior)| {
                        queue == &request.queue_id && prior.job_id == request.job_id
                    })
                })
                .and_then(|_| slot.terminal.take().map(|(_, report)| report))
        });
        if let Some(report) = &terminal {
            log(report);
        }
        return (None, terminal);
    };
    let input = prepared.and_then(|mut photo| {
        let matching = request
            .zip(hierarchy_target().as_ref())
            .is_some_and(|(request, target)| photo.belongs(request, id, worker::user(), target));
        if !matching || check_project_runtime().is_err() || !photo.source_stamp.matches(source) {
            report.invalidated = true;
            report.fallback_reason = Some("input-or-session-changed".into());
            return None;
        }
        if !exact_current_media(adb, &photo.input) {
            report.invalidated = true;
            report.fallback_reason = Some("input-mediastore-row-changed".into());
            return None;
        }
        photo.input.generation = Some(photo.generation);
        report.reused_prepared = true;
        Some(photo.input)
    });
    log(&report);
    (input, Some(report))
}

fn exact_current_media(adb: &Path, input: &InputLocation) -> bool {
    let user = worker::user();
    let Some(canonical) = storage_hygiene::canonical_apricot_input_path(user, &input.path) else {
        return false;
    };
    let predicate = worker::quote(&format!(
        "_id = {} AND _data = '{canonical}'",
        input.media_id
    ));
    let query = format!(
        "content query --user {user} --uri content://media/external/images/media --projection _id:_data --where {predicate}"
    );
    let result = storage_shell(
        adb,
        &query,
        Duration::from_secs(super::COMMAND_TIMEOUT_SECS),
    );
    if !result.success && android_runtime_lost(&describe_result(&result)) {
        let _ = project_command_error(describe_result(&result));
    }
    cleanup_media_inventory(&result).is_ok_and(|output| {
        output
            .lines()
            .filter_map(storage_hygiene::media_inventory_row)
            .map(|(_, id, path)| (id, path))
            .eq([(input.media_id.as_str(), canonical.as_str())])
    })
}

pub(super) fn ensure_not_cancelled(request: &PrefetchPhotoRequest) -> Result<(), String> {
    let slot = SLOTS[worker::index()]
        .lock()
        .map_err(|error| error.to_string())?;
    if slot.pending_cancel.as_ref() == Some(&request.queue_id) {
        return Err("Meitu: photo queue was cancelled".into());
    }
    Ok(())
}

pub(super) fn cancel(worker: Option<usize>, queue: Option<&str>) {
    for (id, slot) in SLOTS.iter().enumerate() {
        if worker.is_some_and(|worker| worker != id) {
            continue;
        }
        let cancelled = queue.map(str::to_owned).or_else(|| {
            super::PROJECT_BATCHES[id]
                .lock()
                .ok()?
                .prefetch_editor
                .as_ref()
                .map(|request| request.queue_id.clone())
        });
        if let Ok(mut slot) = slot.lock() {
            if cancelled.is_some() {
                slot.pending_cancel = cancelled;
            }
            if let Some(flight) = &slot.flight
                && queue.is_none_or(|queue| flight.request.queue_id == queue)
            {
                flight.cancel.store(true, Ordering::Release);
            }
        }
    }
}

pub(super) fn invalidate_runtime() {
    // Does not acquire a ProjectBatch or editor lock: a runtime failure can
    // be reported while an existing command already owns either of those.
    for slot in &SLOTS {
        if let Ok(slot) = slot.lock()
            && let Some(flight) = &slot.flight
        {
            flight.cancel.store(true, Ordering::Release);
        }
    }
}

pub(super) fn drain(id: usize) {
    if let Some((_, report, queue)) = resolve(&SLOTS[id], |_| false) {
        log(&report);
        if let Ok(mut slot) = SLOTS[id].lock() {
            slot.terminal = Some((queue, report));
        }
    }
}

pub(super) fn terminal(id: usize) -> Option<PrefetchReport> {
    SLOTS[id]
        .lock()
        .ok()?
        .terminal
        .take()
        .map(|(_, report)| report)
}

pub(super) fn finished(id: usize) -> bool {
    SLOTS[id].lock().is_ok_and(|slot| {
        slot.flight
            .as_ref()
            .is_none_or(|flight| flight.task.as_ref().is_some_and(JoinHandle::is_finished))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(job_id: usize) -> PrefetchPhotoRequest {
        PrefetchPhotoRequest {
            queue_id: "queue-fixture".into(),
            job_id,
            photo_id: "same-original".into(),
            path: "same.jpg".into(),
            benchmark_input: None,
        }
    }

    fn generation() -> Target {
        (8, 0, "generation-A".into())
    }

    fn prepared() -> PreparedPhoto {
        PreparedPhoto {
            request: request(2),
            worker: 0,
            generation: generation(),
            input: InputLocation {
                path: "/storage/emulated/0/Pictures/Apricot/apricot_0_999.jpg".into(),
                media_id: "2".into(),
                uri: "content://media/external/images/media/2".into(),
                push_ms: 10,
                index_ms: 5,
                generation: None,
            },
            preparation_ms: 25,
            source_stamp: FileStamp {
                size: 20,
                modified: UNIX_EPOCH,
            },
        }
    }

    fn flight(result: Result<PreparedPhoto, String>, cancelled: bool) -> Mutex<Slot> {
        let start = Instant::now();
        let timing = FlightTiming {
            preparation: Some((
                start + Duration::from_millis(5),
                Some(start + Duration::from_millis(30)),
            )),
            applying: Some((start, Some(start + Duration::from_millis(20)))),
            failed: result.as_ref().is_err_and(|reason| reason == "mock-error"),
        };
        Mutex::new(Slot {
            flight: Some(Flight {
                request: request(2),
                cancel: Arc::new(AtomicBool::new(cancelled)),
                task: Some(thread::spawn(move || result)),
                timing: Arc::new(Mutex::new(timing)),
            }),
            ..Slot::default()
        })
    }

    #[test]
    fn exact_owner_even_when_source_is_the_same() {
        let mut photo = prepared();
        assert!(photo.belongs(&request(2), 0, 0, &generation()));
        assert!(!photo.belongs(&request(3), 0, 0, &generation()));
        assert!(!photo.belongs(&request(2), 1, 0, &generation()));
        assert!(!photo.belongs(&request(2), 0, 10, &generation()));
        let mut other_queue = request(2);
        other_queue.queue_id.push_str("-other");
        assert!(!photo.belongs(&other_queue, 0, 0, &generation()));
        photo.input.media_id = "1".into();
        assert!(!photo.belongs(&request(2), 0, 0, &generation()));
    }

    #[test]
    fn result_is_consumed_once_and_reports_only_intersection() {
        let slot = flight(Ok(prepared()), false);
        let (photo, report, _) = resolve(&slot, |request| request.job_id == 2).unwrap();
        assert!(photo.is_some());
        assert_eq!(report.preparation_ms, 25);
        assert_eq!(report.overlap_ms, 15);
        assert!(resolve(&slot, |_| true).is_none());
    }

    #[test]
    fn cancelled_work_is_joined_and_not_returned() {
        let slot = flight(Ok(prepared()), true);
        let (photo, report, _) = resolve(&slot, |_| true).unwrap();
        assert!(photo.is_none());
        assert!(report.invalidated);
        assert!(!report.preparation_failed);
        assert!(resolve(&slot, |_| true).is_none());
    }

    #[test]
    fn failed_preparation_is_a_sequence_fallback_not_a_photo() {
        let slot = flight(Err("mock-error".into()), false);
        let (photo, report, _) = resolve(&slot, |_| true).unwrap();
        assert!(photo.is_none());
        assert!(report.preparation_failed);
        assert!(!report.invalidated);
    }

    #[test]
    fn reused_display_number_does_not_revalidate_a_lost_generation() {
        let photo = prepared();
        let mut next = generation();
        next.2 = "generation-B".into();
        assert!(!photo.belongs(&request(2), 0, 0, &next));
        let slot = flight(Err("session-changed".into()), false);
        let (photo, report, _) = resolve(&slot, |_| true).unwrap();
        assert!(photo.is_none());
        assert!(report.invalidated);
    }
}
