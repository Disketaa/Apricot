use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use super::{meitu_live_capture, meitu_worker};

struct TraceState {
    root: PathBuf,
    last_frames: Mutex<HashMap<FrameKey, LastFrame>>,
}

type FrameKey = (usize, u32);
type LastFrame = (u64, Option<Instant>);

static TRACE_STATE: OnceLock<TraceState> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(false);

pub(super) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

fn state() -> Option<&'static TraceState> {
    let opted_in = ENABLED.load(Ordering::Relaxed)
        || std::env::var("APRICOT_VISUAL_TRACE").as_deref() == Ok("1");
    if !opted_in || !meitu_worker::project_mode() {
        return None;
    }
    Some(TRACE_STATE.get_or_init(|| {
        let root = std::env::var_os("APRICOT_VISUAL_TRACE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("apricot-visual-trace"));
        let run = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        TraceState {
            root: root.join(format!("run-{run}")),
            last_frames: Mutex::new(HashMap::new()),
        }
    }))
}

fn frame_state(
    previous: Option<(u64, Option<Instant>)>,
    sequence: u64,
    received: Option<Instant>,
) -> &'static str {
    match previous {
        None => "initial",
        Some((previous_sequence, previous_received))
            if previous_sequence == sequence && previous_received == received =>
        {
            "cached"
        }
        _ => "new",
    }
}

pub(super) fn capture(group: &str, action_index: usize, phase: &str, label: &str) {
    let Some(state) = state() else {
        return;
    };
    let started = Instant::now();
    if let Err(error) = write_trace(state, group, action_index, phase, label, started) {
        eprintln!("[visual-trace] capture failed: {error}");
    }
}

fn write_trace(
    state: &TraceState,
    group: &str,
    action_index: usize,
    phase: &str,
    label: &str,
    started: Instant,
) -> Result<(), String> {
    let worker = meitu_worker::index();
    let display = meitu_live_capture::display_id().map_err(|error| error.to_string())?;
    let (width, height, rgba, sequence, received) = meitu_live_capture::timed_pixels()
        .ok_or_else(|| "no ImageReader frame available".to_string())?;
    let captured_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let previous = state
        .last_frames
        .lock()
        .map_err(|error| error.to_string())?
        .insert((worker, display), (sequence, received));
    let previous_sequence = previous.map(|(sequence, _)| sequence);
    let frame_kind = frame_state(previous, sequence, received);
    let received_age = received.map(|time| time.elapsed().as_millis() as u64);
    let directory = state
        .root
        .join(format!("worker-{worker}"))
        .join(format!("display-{display}"))
        .join(group)
        .join(format!("action-{action_index:02}"));
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let received_age_label =
        received_age.map_or_else(|| "unknown".to_string(), |age| age.to_string());
    let filename = format!(
        "{phase}-{label}-seq-{sequence}-t{captured_at}-age-{received_age_label}-{frame_kind}.png"
    );
    let path = directory.join(filename);
    let width = u32::try_from(width).map_err(|error| error.to_string())?;
    let height = u32::try_from(height).map_err(|error| error.to_string())?;
    image::save_buffer_with_format(
        &path,
        &rgba,
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|error| error.to_string())?;
    let manifest = serde_json::json!({
        "worker_id": worker,
        "display_id": display,
        "group": group,
        "action_index": action_index,
        "phase": phase,
        "label": label,
        "frame_sequence": sequence,
        "previous_sequence": previous_sequence,
        "frame_state": frame_kind,
        "captured_at_unix_ms": captured_at,
        "frame_received_age_ms": received_age,
        "capture_duration_ms": started.elapsed().as_millis() as u64,
        "screenshot": path.display().to_string(),
    });
    let mut manifest_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("manifest.jsonl"))
        .map_err(|error| error.to_string())?;
    writeln!(manifest_file, "{manifest}").map_err(|error| error.to_string())?;
    eprintln!(
        "[visual-trace] worker={worker} display={display} group={group} action={action_index} phase={phase} seq={sequence} frame={frame_kind} screenshot={}",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_state_distinguishes_cached_and_new_frames() {
        let received = Instant::now();
        assert_eq!(frame_state(None, 42, Some(received)), "initial");
        assert_eq!(
            frame_state(Some((42, Some(received))), 42, Some(received)),
            "cached"
        );
        assert_eq!(
            frame_state(Some((42, Some(received))), 43, Some(received)),
            "new"
        );
        assert_eq!(frame_state(Some((42, Some(received))), 42, None), "new");
    }
}
