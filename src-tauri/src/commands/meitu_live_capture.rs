use std::sync::Mutex;
use std::time::Instant;

use super::meitu_display::AndroidDisplay;
use super::meitu_video::{HEIGHT, WIDTH};

static DISPLAY: Mutex<Option<AndroidDisplay>> = Mutex::new(None);
static PREVIEW: Mutex<Option<Preview>> = Mutex::new(None);

struct Preview {
    id: String,
    crop: [usize; 4],
    delivered: u64,
}

pub(super) fn ensure_display(adb: &std::path::Path) -> Result<(u32, bool), String> {
    let mut slot = DISPLAY.lock().map_err(|e| e.to_string())?;
    if let Some(display) = slot.as_ref() {
        let frame = display.latest.lock().map_err(|e| e.to_string())?;
        if let Some(error) = &frame.error {
            return Err(format!("display={} video: {error}", display.id));
        }
        return Ok((display.id, false));
    }
    let display = AndroidDisplay::start(adb)?;
    let id = display.id;
    *slot = Some(display);
    Ok((id, true))
}

pub(super) fn display_id() -> Result<u32, String> {
    DISPLAY
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map(|display| display.id)
        .ok_or_else(|| "No active Meitu virtual display".into())
}

pub(super) fn hierarchy_target() -> Option<(u32, String)> {
    let slot = DISPLAY.lock().ok()?;
    let display = slot.as_ref()?;
    Some((display.id, display.hierarchy_path()))
}

pub(super) fn stop_display() -> bool {
    DISPLAY
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .is_some()
}

pub(super) fn pixels() -> Option<(i32, i32, Vec<u8>)> {
    let slot = DISPLAY.lock().ok()?;
    let latest = slot.as_ref()?.latest.lock().ok()?;
    (!latest.rgba.is_empty()).then(|| (WIDTH as i32, HEIGHT as i32, latest.rgba.clone()))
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

pub(crate) fn macro_capture_center_patch(id: &str, not_before: Instant) -> Option<Vec<u8>> {
    let preview = PREVIEW.lock().ok()?;
    let [left, top, right, bottom] = preview.as_ref().filter(|p| p.id == id)?.crop;
    let slot = DISPLAY.lock().ok()?;
    let frame = slot.as_ref()?.latest.lock().ok()?;
    if frame.received? < not_before || right - left < 60 || bottom - top < 60 {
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
    Some(patch)
}

#[tauri::command]
pub async fn start_meitu_live_capture(id: String) -> Result<(), String> {
    *PREVIEW.lock().map_err(|e| e.to_string())? = Some(Preview {
        id,
        crop: [0, 0, WIDTH as usize, HEIGHT as usize],
        delivered: 0,
    });
    Ok(())
}

#[tauri::command]
pub fn meitu_live_frame(id: String) -> Result<tauri::ipc::Response, String> {
    let mut preview = PREVIEW.lock().map_err(|e| e.to_string())?;
    let preview = preview
        .as_mut()
        .filter(|p| p.id == id)
        .ok_or("Preview closed")?;
    let slot = DISPLAY.lock().map_err(|e| e.to_string())?;
    let Some(display) = slot.as_ref() else {
        return Ok(tauri::ipc::Response::new(Vec::<u8>::new()));
    };
    let frame = display.latest.lock().map_err(|e| e.to_string())?;
    if let Some(error) = &frame.error {
        return Err(format!("display={} video: {error}", display.id));
    }
    let mut bytes = Vec::new();
    if frame.sequence != preview.delivered {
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
    if preview.as_ref().is_some_and(|p| p.id == id) {
        *preview = None;
    }
    Ok(())
}
