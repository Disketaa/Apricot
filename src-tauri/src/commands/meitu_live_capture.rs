use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::bridge::rel_pt;
use super::meitu_control::TouchAction;
use super::meitu_display::{AndroidDisplay, ProjectObservation};
use super::meitu_video::{HEIGHT, WIDTH};

static DISPLAY: Mutex<Option<AndroidDisplay>> = Mutex::new(None);
static SECONDARY_DISPLAYS: [Mutex<Option<AndroidDisplay>>; super::meitu_worker::MAX_WORKERS - 1] =
    [const { Mutex::new(None) }; super::meitu_worker::MAX_WORKERS - 1];
static PROJECT_DISPLAYS: [Mutex<Option<AndroidDisplay>>; super::meitu_worker::MAX_WORKERS] =
    [const { Mutex::new(None) }; super::meitu_worker::MAX_WORKERS];
static PREVIEW: Mutex<Option<Preview>> = Mutex::new(None);

struct BenchmarkPreviewSession {
    hierarchy_path: String,
    reset_pending: bool,
}

static PROJECT_PREVIEW_SESSIONS: [Mutex<Option<BenchmarkPreviewSession>>;
    super::meitu_worker::MAX_WORKERS] =
    [const { Mutex::new(None) }; super::meitu_worker::MAX_WORKERS];
fn live_display_slot(index: usize) -> &'static Mutex<Option<AndroidDisplay>> {
    if index == 0 {
        &DISPLAY
    } else {
        &SECONDARY_DISPLAYS[index - 1]
    }
}
fn project_display_slot(index: usize) -> &'static Mutex<Option<AndroidDisplay>> {
    &PROJECT_DISPLAYS[index]
}
fn display_slot() -> &'static Mutex<Option<AndroidDisplay>> {
    let index = super::meitu_worker::index();
    if super::meitu_worker::project_mode() {
        project_display_slot(index)
    } else {
        live_display_slot(index)
    }
}

pub(super) const EDITOR_FRAME: [i32; 4] = [0, 0, WIDTH as i32, HEIGHT as i32 - 1];

enum PreviewState {
    Starting,
    Ready,
    Failed(String),
}

struct Preview {
    id: String,
    crop: [usize; 4],
    delivered: u64,
    state: PreviewState,
    touch: Option<((i32, i32), u64)>,
}

impl Preview {
    fn new(id: String) -> Self {
        Self {
            id,
            crop: EDITOR_FRAME.map(|value| value as usize),
            delivered: 0,
            state: PreviewState::Starting,
            touch: None,
        }
    }

    fn publish_after(&mut self, checkpoint: u64, sequence: u64) -> Result<(), String> {
        match &self.state {
            PreviewState::Starting if sequence > checkpoint => {
                self.delivered = checkpoint;
                self.state = PreviewState::Ready;
                Ok(())
            }
            PreviewState::Failed(error) => Err(error.clone()),
            _ => Err("Не получен свежий кадр редактора Meitu".into()),
        }
    }

    fn frame_pending(&self, sequence: u64) -> Result<bool, String> {
        match &self.state {
            PreviewState::Starting => Ok(false),
            PreviewState::Ready => Ok(sequence > self.delivered),
            PreviewState::Failed(error) => Err(error.clone()),
        }
    }

    fn cancel_touch(&mut self) {
        if let Some((point, _)) = self.touch.take()
            && let Ok(slot) = DISPLAY.lock()
            && let Some(display) = slot.as_ref()
            && let Err(error) = display.touch(TouchAction::Cancel, point)
        {
            eprintln!("[android] cancel preview touch: {error}");
        }
    }
}

pub(super) fn reset_preview(id: &str) -> Result<(), String> {
    let mut slot = PREVIEW.lock().map_err(|e| e.to_string())?;
    let preview = slot
        .as_mut()
        .filter(|preview| preview.id == id)
        .ok_or("Preview closed")?;
    preview.cancel_touch();
    *preview = Preview::new(id.to_owned());
    Ok(())
}

pub(super) fn publish_preview(id: &str, checkpoint: u64, sequence: u64) -> Result<(), String> {
    PREVIEW
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .filter(|preview| preview.id == id)
        .ok_or("Preview closed")?
        .publish_after(checkpoint, sequence)
}

pub(super) fn fail_preview(id: &str, error: &str) {
    if let Ok(mut slot) = PREVIEW.lock()
        && let Some(preview) = slot.as_mut().filter(|preview| preview.id == id)
    {
        preview.cancel_touch();
        preview.state = PreviewState::Failed(error.to_owned());
    }
}

pub(super) fn preview_sequence(id: &str) -> Result<u64, String> {
    let preview = PREVIEW.lock().map_err(|e| e.to_string())?;
    let preview = preview
        .as_ref()
        .filter(|preview| preview.id == id)
        .ok_or("Preview closed")?;
    if let PreviewState::Failed(error) = &preview.state {
        return Err(error.clone());
    }
    let slot = DISPLAY.lock().map_err(|e| e.to_string())?;
    let display = slot.as_ref().ok_or("No active Meitu virtual display")?;
    let latest = display.latest.lock().map_err(|e| e.to_string())?;
    if let Some(error) = &latest.error {
        return Err(format!("display={} video: {error}", display.id));
    }
    Ok(latest.sequence)
}

pub(super) fn ensure_display(adb: &std::path::Path) -> Result<(u32, bool), String> {
    super::meitu_worker::require_profile()?;
    let mut slot = display_slot().lock().map_err(|e| e.to_string())?;
    if let Some(display) = slot.as_ref() {
        let user_id = super::meitu_worker::user();
        if display.user_id != user_id {
            return Err(format!(
                "display={} user_id={} does not match worker user_id={user_id}",
                display.id, display.user_id
            ));
        }
        if display.is_project() != super::meitu_worker::project_mode() {
            return Err(format!(
                "display={} backend does not match worker mode",
                display.id
            ));
        }
        let frame = display.latest.lock().map_err(|e| e.to_string())?;
        if let Some(error) = &frame.error {
            return Err(format!("display={} video: {error}", display.id));
        }
        return Ok((display.id, false));
    }
    let display = if super::meitu_worker::project_mode() {
        AndroidDisplay::start_project(adb, super::meitu_worker::user())?
    } else {
        AndroidDisplay::start(adb, super::meitu_worker::user())?
    };
    let id = display.id;
    *slot = Some(display);
    Ok((id, true))
}

pub(super) fn display_id() -> Result<u32, String> {
    display_slot()
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map(|display| display.id)
        .ok_or_else(|| "No active Meitu virtual display".into())
}

fn display_video_error(
    slot: &Mutex<Option<AndroidDisplay>>,
    worker_id: usize,
    project: bool,
) -> Option<String> {
    let slot = slot.lock().ok()?;
    let display = slot.as_ref()?;
    let frame = display.latest.lock().ok()?;
    let error = frame.error.as_deref()?;
    Some(format!(
        "worker_id={worker_id} user_id={} display_id={} {} ended: {error}",
        display.user_id,
        display.id,
        if project { "capture" } else { "video" }
    ))
}

pub(super) fn project_video_error() -> Option<String> {
    let worker_id = super::meitu_worker::index();
    project_video_error_for(&PROJECT_DISPLAYS, worker_id)
}

fn project_video_error_for(
    slots: &[Mutex<Option<AndroidDisplay>>],
    worker_id: usize,
) -> Option<String> {
    display_video_error(slots.get(worker_id)?, worker_id, true)
}

pub(super) fn hierarchy_session(
    worker: usize,
    target: &(u32, u32, String),
    deadline: Instant,
) -> std::io::Result<std::sync::Arc<super::meitu_hierarchy::HierarchySession>> {
    if worker != super::meitu_worker::index() || target.1 != super::meitu_worker::user() {
        return Err(std::io::Error::other("hierarchy worker or profile changed"));
    }
    let slot = super::meitu_hierarchy::lock_until(display_slot(), deadline)?;
    slot.as_ref()
        .filter(|display| {
            display.id == target.0
                && display.user_id == target.1
                && display.hierarchy_path() == target.2
        })
        .and_then(|display| display.hierarchy.clone())
        .ok_or_else(|| std::io::Error::other("hierarchy display session changed"))
}

pub(super) fn hierarchy_target() -> Option<(u32, u32, String)> {
    let slot = display_slot().lock().ok()?;
    let display = slot.as_ref()?;
    let user_id = super::meitu_worker::user();
    if display.user_id != user_id {
        return None;
    }
    // The hierarchy jar and virtual display are owned by this user's slot.
    Some((display.id, user_id, display.hierarchy_path()))
}

#[track_caller]
fn stop_slot(slot: &Mutex<Option<AndroidDisplay>>) -> bool {
    let display = slot.lock().ok().and_then(|mut slot| {
        let mut display = slot.take()?;
        display.mark_stopped();
        Some(display)
    });
    if let Some(display) = display {
        eprintln!(
            "[android] display={} stop requested by {}",
            display.id,
            std::panic::Location::caller()
        );
        true
    } else {
        false
    }
}

pub(super) fn stop_display() -> bool {
    stop_slot(display_slot())
}

pub(super) fn stop_project_display() -> bool {
    stop_slot(project_display_slot(super::meitu_worker::index()))
}

#[allow(dead_code)]
pub(super) fn has_display() -> bool {
    (0..super::meitu_worker::MAX_WORKERS).any(|worker_id| {
        live_display_slot(worker_id)
            .lock()
            .is_ok_and(|slot| slot.is_some())
            || project_display_slot(worker_id)
                .lock()
                .is_ok_and(|slot| slot.is_some())
    })
}

pub(super) fn stop_all_displays() {
    for worker_id in 0..super::meitu_worker::MAX_WORKERS {
        stop_slot(live_display_slot(worker_id));
        stop_slot(project_display_slot(worker_id));
    }
}

// Aggregated counters across all project displays, summed for the benchmark
// telemetry summary. None when no project display is active (for example when
// benchmark monitoring is disabled or the session is not in project mode).
pub(super) fn project_display_counters() -> Option<super::meitu_display::DisplayCounters> {
    let mut total = super::meitu_display::DisplayCounters::default();
    let mut found = false;
    for slot in PROJECT_DISPLAYS.iter() {
        let Ok(slot) = slot.lock() else {
            continue;
        };
        let Some(display) = slot.as_ref() else {
            continue;
        };
        match display.project_counters() {
            Some(Ok(counters)) => {
                total.acquired_frames += counters.acquired_frames;
                total.converted_frames += counters.converted_frames;
                total.conversion_micros += counters.conversion_micros;
                found = true;
            }
            Some(Err(error)) => {
                eprintln!("[android] display={} project counters: {error}", display.id);
            }
            None => {}
        }
    }
    found.then_some(total)
}

// The acquired counter is also the ImageReader frame sequence. Unlike a
// capture it is available before the display has produced its first frame.
pub(super) fn project_frame_baseline() -> Result<u64, String> {
    let slot = display_slot().lock().map_err(|error| error.to_string())?;
    let display = slot.as_ref().ok_or("No active Meitu virtual display")?;
    if !display.is_project() || display.user_id != super::meitu_worker::user() {
        return Err("Meitu project display does not match worker".into());
    }
    let counters = display
        .project_counters()
        .ok_or("ImageReader counters unavailable")??;
    Ok(counters.acquired_frames)
}

// Keep the pixels and their decoder metadata from the same frame.
pub(super) type TimedPixels = (i32, i32, Vec<u8>, u64, Option<Instant>);

fn display_pixels(display: &AndroidDisplay, timeout: Duration) -> Option<TimedPixels> {
    if display.is_project() {
        let (width, height, rgba, sequence) = display.capture(timeout).ok()?;
        if let Ok(latest) = display.latest.lock()
            && !latest.rgba.is_empty()
        {
            return Some((width, height, rgba, sequence, latest.received));
        }
        return None;
    }
    let latest = display.latest.lock().ok()?;
    (!latest.rgba.is_empty()).then(|| {
        (
            WIDTH as i32,
            HEIGHT as i32,
            latest.rgba.clone(),
            latest.sequence,
            latest.received,
        )
    })
}

pub(super) fn pixels_timeout(timeout: Duration) -> Option<(i32, i32, Vec<u8>)> {
    let slot = display_slot().lock().ok()?;
    display_pixels(slot.as_ref()?, timeout).map(|(width, height, rgba, _, _)| (width, height, rgba))
}

pub(super) fn pixels() -> Option<(i32, i32, Vec<u8>)> {
    pixels_timeout(Duration::from_secs(10))
}

pub(super) fn timed_pixels() -> Option<TimedPixels> {
    let slot = display_slot().lock().ok()?;
    display_pixels(slot.as_ref()?, Duration::from_secs(10))
}

pub(super) fn project_observation(
    target: &(u32, u32, String),
) -> Result<ProjectObservation, String> {
    if !super::meitu_worker::project_mode() {
        return Err("Meitu: no active project worker scope".into());
    }
    let worker = super::meitu_worker::index();
    let user = super::meitu_worker::user();
    let slot = project_display_slot(worker)
        .try_lock()
        .map_err(|error| format!("Meitu: observation display slot unavailable: {error}"))?;
    slot.as_ref()
        .filter(|display| {
            display.id == target.0
                && display.user_id == user
                && user == target.1
                && display.hierarchy_path() == target.2
        })
        .and_then(|display| display.observation_handle(worker))
        .ok_or_else(|| "Meitu: display changed during navigation observation".into())
}

pub(super) fn project_observe(
    target: &(u32, u32, String),
    request: super::meitu_display::ObservationRequest,
) -> Result<super::meitu_display::ObservationResponse, String> {
    let slot = display_slot().lock().map_err(|error| error.to_string())?;
    let display = slot.as_ref().ok_or("No active Meitu virtual display")?;
    if !display.is_project()
        || display.id != target.0
        || display.user_id != target.1
        || display.hierarchy_path() != target.2
    {
        return Err("Meitu: display changed during template observation".into());
    }
    display.observe(request)
}

pub(crate) fn macro_capture_set_editor_frame(id: &str, frame: [i32; 4]) -> Option<bool> {
    let [l, t, r, b] = frame;
    if l < 0 || t < 0 || r <= l || b <= t || r > WIDTH as i32 || b > HEIGHT as i32 {
        return None;
    }
    let crop = frame.map(|value| value as usize);
    let mut preview = PREVIEW.lock().ok()?;
    let preview = preview.as_mut().filter(|preview| preview.id == id)?;
    let changed = preview.crop != crop;
    if changed {
        preview.crop = crop;
        preview.delivered = 0;
    }
    Some(changed)
}

pub(crate) fn macro_capture_sequence(id: &str) -> Option<u64> {
    PREVIEW
        .lock()
        .ok()?
        .as_ref()
        .filter(|preview| preview.id == id)?;
    let slot = DISPLAY.lock().ok()?;
    let frame = slot.as_ref()?.latest.lock().ok()?;
    Some(frame.sequence)
}

pub(super) fn macro_capture_center_patch(
    id: &str,
    not_before: Instant,
    checkpoint: u64,
) -> Option<(u64, Vec<u8>)> {
    let preview = PREVIEW.lock().ok()?;
    let [left, top, right, bottom] = preview.as_ref().filter(|p| p.id == id)?.crop;
    let slot = DISPLAY.lock().ok()?;
    let frame = slot.as_ref()?.latest.lock().ok()?;
    if frame.sequence <= checkpoint
        || frame.received? < not_before
        || right - left < 60
        || bottom - top < 60
    {
        return None;
    }
    let cx = (left + right) / 2;
    let cy = (top + ((bottom - top) as f32 * 0.42) as usize).clamp(top + 30, bottom - 30);
    let mut patch = Vec::with_capacity(3600);
    for y in cy - 30..cy + 30 {
        for x in cx - 30..cx + 30 {
            patch.push(*frame.rgba.get((y * WIDTH as usize + x) * 4)?);
        }
    }
    Some((frame.sequence, patch))
}

fn preview_cursor_for_display(
    current: &mut Option<BenchmarkPreviewSession>,
    hierarchy_path: String,
    last_sequence: u64,
) -> u64 {
    match current {
        Some(session) if session.hierarchy_path == hierarchy_path => {
            if session.reset_pending {
                0
            } else {
                last_sequence
            }
        }
        _ => {
            *current = Some(BenchmarkPreviewSession {
                hierarchy_path,
                reset_pending: true,
            });
            0
        }
    }
}

fn preview_cursor_delivered(current: &mut Option<BenchmarkPreviewSession>, sequence: u64) {
    if let Some(session) = current
        && session.reset_pending
        && sequence > 0
    {
        session.reset_pending = false;
    }
}

#[tauri::command]
pub async fn benchmark_preview_frame(
    project_worker: usize,
    last_sequence: u64,
) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        benchmark_preview_frame_sync(project_worker, last_sequence)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn benchmark_preview_frame_sync(
    project_worker: usize,
    last_sequence: u64,
) -> Result<tauri::ipc::Response, String> {
    if project_worker >= super::meitu_worker::MAX_WORKERS {
        return Err("Meitu: unknown project worker".into());
    }
    // Preview polling is optional: while a worker holds its display slot for a
    // critical capture operation, skip the request entirely instead of
    // queueing behind it or injecting traffic into the shared channel.
    let Ok(slot) = project_display_slot(project_worker).try_lock() else {
        return Ok(tauri::ipc::Response::new(Vec::<u8>::new()));
    };
    let Some(display) = slot.as_ref() else {
        return Ok(tauri::ipc::Response::new(Vec::<u8>::new()));
    };
    // A replacement ImageReader process starts its published sequence at zero.
    // Keep using sequence zero until that display's first frame reaches the
    // frontend, otherwise its newer frames look older than the previous display.
    let mut session = PROJECT_PREVIEW_SESSIONS[project_worker]
        .lock()
        .map_err(|error| error.to_string())?;
    let last_sequence =
        preview_cursor_for_display(&mut session, display.hierarchy_path(), last_sequence);
    // Reuse a fresh navigation sample if available, without another transfer or
    // RGBA clone. The frontend keeps asking at its ordinary cadence.
    if display.observed_preview_frame(last_sequence)
        && let Ok(latest) = display.latest.try_lock()
        && latest.error.is_none()
        && !latest.rgba.is_empty()
        && latest.sequence > last_sequence
    {
        let bytes = preview_frame_bytes(WIDTH, HEIGHT, latest.sequence, &latest.rgba);
        preview_cursor_delivered(&mut session, latest.sequence);
        display.record_preview_delivery();
        return Ok(tauri::ipc::Response::new(bytes));
    }
    // The device skips the RGBA transfer when its cached sequence is not newer
    // than the worker preview's last seen one; an empty payload means
    // "unchanged".
    let frame = match display.try_latest_frame(last_sequence) {
        Some(Ok(Some(frame))) => Some(frame),
        Some(Ok(None)) => None,
        Some(Err(error)) => return Err(error),
        // The channel is busy with a diagnostic capture: reuse its cached
        // frame instead of queueing another request behind it.
        None => display.latest.lock().ok().and_then(|latest| {
            latest
                .error
                .is_none()
                .then(|| {
                    (!latest.rgba.is_empty()).then(|| {
                        (
                            WIDTH as i32,
                            HEIGHT as i32,
                            latest.rgba.clone(),
                            latest.sequence,
                            latest.received,
                        )
                    })
                })
                .flatten()
        }),
    };
    // Skip frames the caller already saw: an empty payload means "unchanged".
    let bytes = if let Some((width, height, rgba, sequence, _)) = frame
        && sequence > last_sequence
    {
        preview_cursor_delivered(&mut session, sequence);
        display.record_preview_delivery();
        preview_frame_bytes(width as u32, height as u32, sequence, &rgba)
    } else {
        Vec::new()
    };
    Ok(tauri::ipc::Response::new(bytes))
}

fn preview_frame_bytes(width: u32, height: u32, sequence: u64, rgba: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(16 + rgba.len());
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(&sequence.to_le_bytes());
    bytes.extend_from_slice(rgba);
    bytes
}

#[tauri::command]
pub async fn start_meitu_live_capture(id: String) -> Result<(), String> {
    let mut slot = PREVIEW.lock().map_err(|e| e.to_string())?;
    if let Some(preview) = slot.as_mut() {
        preview.cancel_touch();
    }
    *slot = Some(Preview::new(id));
    Ok(())
}

#[tauri::command]
pub(crate) async fn meitu_preview_touch(
    id: String,
    action: TouchAction,
    x: f32,
    y: f32,
) -> Result<Option<u64>, String> {
    tauri::async_runtime::spawn_blocking(move || preview_touch(&id, action, x, y))
        .await
        .map_err(|error| error.to_string())?
}

fn preview_touch(id: &str, action: TouchAction, x: f32, y: f32) -> Result<Option<u64>, String> {
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return Err("Некорректные координаты".into());
    }
    let mut preview = PREVIEW.lock().map_err(|e| e.to_string())?;
    let preview = preview
        .as_mut()
        .filter(|p| p.id == id)
        .ok_or("Preview closed")?;
    if action == TouchAction::Down && !matches!(preview.state, PreviewState::Ready) {
        return Err("Превью Meitu недоступно".into());
    }
    let slot = DISPLAY.lock().map_err(|e| e.to_string())?;
    let display = slot.as_ref().ok_or("No active Meitu virtual display")?;
    let (point, before) = if action == TouchAction::Down {
        if preview.touch.is_some() {
            return Err("Meitu touch already active".into());
        }
        let frame = preview.crop.map(|value| value as i32);
        let latest = display.latest.lock().map_err(|e| e.to_string())?;
        (rel_pt(frame, x, y), latest.sequence)
    } else {
        let (last, before) = preview.touch.ok_or("No active Meitu touch")?;
        let point = if action == TouchAction::Cancel {
            last
        } else {
            rel_pt(preview.crop.map(|value| value as i32), x, y)
        };
        (point, before)
    };
    if let Err(error) = display.touch(action, point) {
        preview.touch = None;
        return Err(error);
    }
    match action {
        TouchAction::Down | TouchAction::Move => preview.touch = Some((point, before)),
        TouchAction::Up | TouchAction::Cancel => preview.touch = None,
    }
    Ok((action == TouchAction::Up).then_some(before))
}

#[tauri::command]
pub fn meitu_live_frame(id: String) -> Result<tauri::ipc::Response, String> {
    let mut preview = PREVIEW.lock().map_err(|e| e.to_string())?;
    let preview = preview
        .as_mut()
        .filter(|p| p.id == id)
        .ok_or("Preview closed")?;
    match &preview.state {
        PreviewState::Starting => return Ok(tauri::ipc::Response::new(Vec::<u8>::new())),
        PreviewState::Failed(error) => return Err(error.clone()),
        PreviewState::Ready => {}
    }
    let slot = DISPLAY.lock().map_err(|e| e.to_string())?;
    let Some(display) = slot.as_ref() else {
        return Ok(tauri::ipc::Response::new(Vec::<u8>::new()));
    };
    let frame = display.latest.lock().map_err(|e| e.to_string())?;
    if let Some(error) = &frame.error {
        let error = format!("display={} video: {error}", display.id);
        preview.state = PreviewState::Failed(error.clone());
        return Err(error);
    }
    let mut bytes = Vec::new();
    if preview.frame_pending(frame.sequence)? {
        let [left, top, right, bottom] = preview.crop;
        bytes.reserve(16 + (right - left) * (bottom - top) * 4);
        bytes.extend_from_slice(&((right - left) as u32).to_le_bytes());
        bytes.extend_from_slice(&((bottom - top) as u32).to_le_bytes());
        bytes.extend_from_slice(&frame.sequence.to_le_bytes());
        for y in top..bottom {
            let start = y * WIDTH as usize;
            bytes.extend_from_slice(&frame.rgba[(start + left) * 4..(start + right) * 4]);
        }
        preview.delivered = frame.sequence;
    }
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn stop_meitu_live_capture(id: String) -> Result<(), String> {
    let mut preview = PREVIEW.lock().map_err(|e| e.to_string())?;
    if let Some(active) = preview.as_mut().filter(|p| p.id == id) {
        active.cancel_touch();
        *preview = None;
    }
    Ok(())
}

pub(super) fn observe_region(
    frame: [i32; 4],
    region: super::adaptive_wait::Region,
    seq: &mut u64,
) -> Result<super::adaptive_wait::Observation, String> {
    use super::adaptive_wait::Observation;
    let slot = display_slot().lock().map_err(|e| e.to_string())?;
    let display = slot.as_ref().ok_or("Нет дисплея Meitu")?;
    if display.is_project() {
        let Some((w, h, data, next, _)) = display.visual_probe(*seq)? else {
            return Ok(Observation::Unchanged);
        };
        if next <= *seq {
            return Err("Устаревший кадр".into());
        }
        *seq = next;
        return region.sample(frame, w, h, &data).map(Observation::Frame);
    }
    let latest = display.latest.lock().map_err(|e| e.to_string())?;
    if let Some(error) = &latest.error {
        return Err(error.clone());
    }
    if latest
        .received
        .is_none_or(|t| t.elapsed() > Duration::from_secs(2))
    {
        return Err("Поток кадров остановлен".into());
    }
    if latest.sequence <= *seq {
        return Ok(Observation::Missing);
    }
    *seq = latest.sequence;
    region
        .sample(frame, WIDTH as i32, HEIGHT as i32, &latest.rgba)
        .map(Observation::Frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_video_error_is_confined_to_its_worker() {
        let slots = [
            Mutex::new(Some(AndroidDisplay::test_project_display(87, 0, None))),
            Mutex::new(Some(AndroidDisplay::test_project_display(
                88,
                10,
                Some("read timeout"),
            ))),
            Mutex::new(Some(AndroidDisplay::test_project_display(89, 11, None))),
        ];
        assert_eq!(project_video_error_for(&slots, 0), None);
        let error = project_video_error_for(&slots, 1).unwrap();
        assert!(error.contains("worker_id=1 user_id=10 display_id=88"));
        assert!(error.contains("read timeout"));
        assert_eq!(project_video_error_for(&slots, 2), None);
        for slot in slots {
            if let Some(display) = slot.into_inner().unwrap() {
                std::mem::forget(display);
            }
        }
    }

    #[test]
    fn preview_waits_for_a_frame_after_geometry_confirmation() {
        let mut preview = Preview::new("first".into());
        assert!(!preview.frame_pending(42).unwrap());
        assert!(preview.publish_after(42, 41).is_err());
        assert!(preview.publish_after(42, 42).is_err());
        assert!(!preview.frame_pending(42).unwrap());

        preview.publish_after(42, 43).unwrap();
        assert!(!preview.frame_pending(42).unwrap());
        assert!(preview.frame_pending(43).unwrap());
        preview.delivered = 43;
        assert!(!preview.frame_pending(43).unwrap());
        assert!(preview.frame_pending(44).unwrap());
        assert_eq!(preview.crop, [0, 0, 374, 805]);
    }

    #[test]
    fn failure_hides_frames_and_new_session_starts_closed() {
        let mut preview = Preview::new("first".into());
        preview.publish_after(41, 42).unwrap();
        preview.state = PreviewState::Failed("video disconnected".into());
        assert_eq!(preview.frame_pending(43).unwrap_err(), "video disconnected");
        assert!(preview.publish_after(42, 43).is_err());

        let mut next = Preview::new("next".into());
        assert!(!next.frame_pending(43).unwrap());
        assert!(next.publish_after(43, 43).is_err());
        next.publish_after(43, 44).unwrap();
        assert!(next.frame_pending(44).unwrap());
    }

    #[test]
    fn preview_cursor_resets_for_replacement_display_until_first_frame() {
        let mut session = None;
        assert_eq!(
            preview_cursor_for_display(&mut session, "display-a".into(), 41),
            0
        );
        assert_eq!(
            preview_cursor_for_display(&mut session, "display-a".into(), 41),
            0
        );
        preview_cursor_delivered(&mut session, 1);
        assert_eq!(
            preview_cursor_for_display(&mut session, "display-a".into(), 1),
            1
        );

        assert_eq!(
            preview_cursor_for_display(&mut session, "display-b".into(), 1),
            0
        );
        assert_eq!(
            preview_cursor_for_display(&mut session, "display-b".into(), 1),
            0
        );
        preview_cursor_delivered(&mut session, 2);
        assert_eq!(
            preview_cursor_for_display(&mut session, "display-b".into(), 2),
            2
        );
    }
}
