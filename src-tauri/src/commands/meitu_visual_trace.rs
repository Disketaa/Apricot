use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use super::{meitu_live_capture, meitu_worker};

struct TraceState {
    root: PathBuf,
    last_frames: Mutex<HashMap<FrameKey, LastFrame>>,
}

type FrameKey = (usize, u32);
type LastFrame = (u64, Option<Instant>);

const COMPLETE: &str = ".complete";
const KEEP_RUNS: usize = 3;

struct TraceSession {
    enabled: bool,
    closed: bool,
    run: Option<Arc<TraceState>>,
}

static TRACE_SESSION: Mutex<TraceSession> = Mutex::new(TraceSession {
    enabled: false,
    closed: false,
    run: None,
});

fn enabled_by_environment() -> bool {
    std::env::var("APRICOT_VISUAL_TRACE").as_deref() == Ok("1")
}

pub(super) fn set_enabled(enabled: bool) {
    let finished = TRACE_SESSION.lock().ok().and_then(|mut session| {
        session.enabled = enabled;
        if !enabled && !enabled_by_environment() {
            return session.run.take();
        }
        None
    });
    drop(finished);
}

pub(crate) fn finish_on_exit() {
    let finished = TRACE_SESSION.lock().ok().and_then(|mut session| {
        session.closed = true;
        session.run.take()
    });
    drop(finished);
}

fn state() -> Option<Arc<TraceState>> {
    if !meitu_worker::project_mode() {
        return None;
    }
    let mut session = TRACE_SESSION.lock().ok()?;
    if session.closed || !(session.enabled || enabled_by_environment()) {
        return None;
    }
    Some(Arc::clone(session.run.get_or_insert_with(|| {
        let root = std::env::var_os("APRICOT_VISUAL_TRACE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("apricot-visual-trace"));
        let run = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        schedule_prune(root.clone());
        Arc::new(TraceState {
            root: root.join(format!("run-{run}-{}", std::process::id())),
            last_frames: Mutex::new(HashMap::new()),
        })
    })))
}

impl Drop for TraceState {
    fn drop(&mut self) {
        // The last capture has released its reference, so no frame can still be writing.
        if fs::write(self.root.join(COMPLETE), []).is_ok()
            && let Some(parent) = self.root.parent()
        {
            schedule_prune(parent.to_owned());
        }
    }
}

fn schedule_prune(root: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("visual-trace-retention".into())
        .spawn(move || prune_completed_runs(&root));
}

fn prune_completed_runs(root: &Path) {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;

    if !fs::symlink_metadata(root)
        .is_ok_and(|metadata| metadata.is_dir() && metadata.file_attributes() & REPARSE_POINT == 0)
    {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut completed: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let (stamp, pid) = name.to_str()?.strip_prefix("run-")?.split_once('-')?;
            stamp.parse::<u128>().ok()?;
            pid.parse::<u32>().ok()?;
            let path = entry.path();
            let info = fs::symlink_metadata(&path).ok()?;
            if !info.is_dir() || info.file_attributes() & REPARSE_POINT != 0 {
                return None;
            }
            let marker = fs::symlink_metadata(path.join(COMPLETE)).ok()?;
            if !marker.is_file() || marker.file_attributes() & REPARSE_POINT != 0 {
                return None;
            }
            Some((marker.modified().ok()?, path))
        })
        .collect();
    completed.sort_unstable();
    for (_, path) in completed.into_iter().rev().skip(KEEP_RUNS) {
        let _ = fs::remove_dir_all(path);
    }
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
    if let Err(error) = write_trace(&state, group, action_index, phase, label, started) {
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
    fn visual_trace_retention_preserves_active_and_legacy_runs() -> std::io::Result<()> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!("apricot-trace-test-{}", stamp.as_nanos()));
        fs::create_dir(&root)?;
        let check = (|| {
            for name in [
                "run-1-2", "run-2-2", "run-3-2", "run-4-2", "run-5-2", "run-0",
            ] {
                fs::create_dir(root.join(name))?;
            }
            for index in 1..=4 {
                let marker = fs::File::create(root.join(format!("run-{index}-2")).join(COMPLETE))?;
                marker.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(index))?;
            }
            prune_completed_runs(&root);
            let mut retained = fs::read_dir(&root)?
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<std::io::Result<Vec<_>>>()?;
            retained.sort_unstable();
            Ok::<_, std::io::Error>(retained)
        })();
        fs::remove_dir_all(root)?;
        assert_eq!(
            check?,
            ["run-0", "run-2-2", "run-3-2", "run-4-2", "run-5-2"]
        );
        Ok(())
    }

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
