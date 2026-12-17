use tauri::ipc::Response;

#[cfg(target_os = "windows")]
mod windows {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::{self, Frame};
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    };
    use windows_capture::window::Window;

    #[derive(Default)]
    struct FrameState {
        bytes: Vec<u8>,
        sequence: u64,
        captured_at: Option<Instant>,
    }
    type LatestFrame = Arc<Mutex<FrameState>>;
    static SESSION: Mutex<Option<Session>> = Mutex::new(None);
    static FRAME_SEQUENCE: AtomicU64 = AtomicU64::new(1);

    struct Session {
        id: String,
        latest: LatestFrame,
        capture: CaptureControl<MeituCapture, frame::Error>,
        delivered: u64,
        hwnd: usize,
        crop: Option<[usize; 4]>,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: *mut std::ffi::c_void,
            attribute: u32,
            value: *mut std::ffi::c_void,
            size: u32,
        ) -> i32;
    }

    struct MeituCapture {
        latest: LatestFrame,
        scratch: Vec<u8>,
        last_frame: Option<Instant>,
    }

    impl GraphicsCaptureApiHandler for MeituCapture {
        type Flags = LatestFrame;
        type Error = frame::Error;

        fn new(context: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self {
                latest: context.flags,
                scratch: Vec::new(),
                last_frame: None,
            })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame<'_>,
            _: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            if self
                .last_frame
                .is_some_and(|last| last.elapsed() < Duration::from_millis(32))
            {
                return Ok(());
            }
            self.last_frame = Some(Instant::now());
            let buffer = frame.buffer_without_title_bar()?;
            let pixels = buffer.as_nopadding_buffer(&mut self.scratch);
            if let Ok(mut latest) = self.latest.lock() {
                latest.bytes.clear();
                latest
                    .bytes
                    .extend_from_slice(&buffer.width().to_le_bytes());
                latest
                    .bytes
                    .extend_from_slice(&buffer.height().to_le_bytes());
                latest.bytes.extend_from_slice(pixels);
                latest.sequence = FRAME_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                latest.captured_at = Some(Instant::now());
            }
            Ok(())
        }
    }

    pub fn start(id: String) -> Result<(), String> {
        let mut session = SESSION.lock().map_err(|e| e.to_string())?;
        if let Some(previous) = session.take() {
            previous.capture.stop().map_err(|e| e.to_string())?;
        }
        let window = Window::enumerate()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|window| {
                window
                    .title()
                    .is_ok_and(|title| title.eq_ignore_ascii_case("Meitu") || title == "美图秀秀")
            })
            .ok_or("Окно Meitu не найдено")?;
        let hwnd = window.as_raw_hwnd() as usize;
        let latest = LatestFrame::default();
        let capture = MeituCapture::start_free_threaded(Settings::new(
            window,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::Default,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            latest.clone(),
        ))
        .map_err(|e| e.to_string())?;
        *session = Some(Session {
            id,
            latest,
            capture,
            delivered: 0,
            hwnd,
            crop: None,
        });
        Ok(())
    }

    pub fn frame(id: &str) -> Result<Vec<u8>, String> {
        let mut session = SESSION.lock().map_err(|e| e.to_string())?;
        let session = session
            .as_mut()
            .filter(|s| s.id == id && !s.capture.is_finished())
            .ok_or("Захват окна Meitu завершён")?;
        let latest = session.latest.lock().map_err(|e| e.to_string())?;
        if latest.sequence == session.delivered {
            return Ok(Vec::new());
        }
        session.delivered = latest.sequence;
        let pixels = match session.crop {
            Some(crop) => crop_frame(&latest.bytes, crop).ok_or("Некорректные границы захвата")?,
            None => latest.bytes.clone(),
        };
        let mut frame = Vec::with_capacity(pixels.len() + 8);
        frame.extend_from_slice(&pixels[..8]);
        frame.extend_from_slice(&latest.sequence.to_le_bytes());
        frame.extend_from_slice(&pixels[8..]);
        Ok(frame)
    }

    pub fn sequence(id: &str) -> Option<u64> {
        let session = SESSION.lock().ok()?;
        let session = session
            .as_ref()
            .filter(|s| s.id == id && !s.capture.is_finished())?;
        let latest = session.latest.lock().ok()?;
        Some(latest.sequence)
    }

    fn crop_frame(bytes: &[u8], crop: [usize; 4]) -> Option<Vec<u8>> {
        if bytes.len() < 8 {
            return None;
        }
        let width = u32::from_le_bytes(bytes[0..4].try_into().ok()?) as usize;
        let height = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
        let [left, top, right, bottom] = crop;
        if bytes.len() != 8 + width * height * 4
            || left >= right
            || top >= bottom
            || right > width
            || bottom > height
        {
            return None;
        }
        let mut result = Vec::with_capacity(8 + (right - left) * (bottom - top) * 4);
        result.extend_from_slice(&((right - left) as u32).to_le_bytes());
        result.extend_from_slice(&((bottom - top) as u32).to_le_bytes());
        for y in top..bottom {
            result
                .extend_from_slice(&bytes[8 + (y * width + left) * 4..8 + (y * width + right) * 4]);
        }
        Some(result)
    }

    pub fn set_editor_frame(id: &str, frame: [i32; 4]) -> Option<bool> {
        let mut session = SESSION.lock().ok()?;
        let session = session
            .as_mut()
            .filter(|s| s.id == id && !s.capture.is_finished())?;
        let mut bounds = Rect::default();
        let result = unsafe {
            DwmGetWindowAttribute(
                session.hwnd as *mut _,
                9,
                (&mut bounds as *mut Rect).cast(),
                std::mem::size_of::<Rect>() as u32,
            )
        };
        if result < 0 {
            return None;
        }
        let window = Window::from_raw_hwnd(session.hwnd as *mut _);
        let title = window.title_bar_height().ok()? as i32;
        let crop = [
            usize::try_from(frame[0] - bounds.left).ok()?,
            usize::try_from(frame[1] - bounds.top - title).ok()?,
            usize::try_from(frame[2] - bounds.left).ok()?,
            usize::try_from(frame[3] - bounds.top - title).ok()?,
        ];
        let latest = session.latest.lock().ok()?;
        crop_frame(&latest.bytes, crop)?;
        drop(latest);
        let changed = session.crop != Some(crop);
        if changed {
            session.crop = Some(crop);
            session.delivered = 0;
        }
        Some(changed)
    }

    pub fn center_patch(id: &str, not_before: Instant) -> Option<Vec<u8>> {
        let session = SESSION.lock().ok()?;
        let session = session
            .as_ref()
            .filter(|s| s.id == id && !s.capture.is_finished())?;
        let latest = session.latest.lock().ok()?;
        if latest.captured_at? < not_before || latest.bytes.len() < 8 {
            return None;
        }
        let bytes = crop_frame(&latest.bytes, session.crop?)?;
        let width = u32::from_le_bytes(bytes[0..4].try_into().ok()?) as usize;
        let height = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
        if width != 374 || height != 805 {
            return None;
        }
        let cx = width / 2;
        let cy = ((height as f32 * 0.42) as usize).clamp(30, height - 31);
        let mut patch = Vec::with_capacity(3600);
        for y in cy - 30..cy + 30 {
            for x in cx - 30..cx + 30 {
                patch.push(bytes[8 + (y * width + x) * 4]);
            }
        }
        Some(patch)
    }

    pub fn stop(id: &str) -> Result<(), String> {
        let mut session = SESSION.lock().map_err(|e| e.to_string())?;
        if session.as_ref().is_some_and(|s| s.id == id)
            && let Some(session) = session.take()
        {
            session.capture.stop().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn crop_preserves_pixel_coordinates_and_rejects_invalid_bounds() {
            let mut input = Vec::new();
            input.extend_from_slice(&4u32.to_le_bytes());
            input.extend_from_slice(&3u32.to_le_bytes());
            for value in 0..12u8 {
                input.extend_from_slice(&[value, 0, 0, 255]);
            }
            let cropped = crop_frame(&input, [1, 1, 3, 3]).unwrap();
            assert_eq!(&cropped[..8], &[2, 0, 0, 0, 2, 0, 0, 0]);
            assert_eq!(cropped[8], 5);
            assert_eq!(cropped[12], 6);
            assert_eq!(cropped[16], 9);
            assert_eq!(cropped[20], 10);
            assert!(crop_frame(&input, [0, 0, 5, 3]).is_none());
            assert!(crop_frame(&input[..input.len() - 1], [0, 0, 1, 1]).is_none());
        }

        #[test]
        #[ignore = "requires a running Meitu editor window"]
        fn captures_live_meitu_frame() {
            let id = "live-capture-test";
            let window = Window::enumerate()
                .unwrap()
                .into_iter()
                .find(|window| {
                    window
                        .title()
                        .is_ok_and(|title| title.eq_ignore_ascii_case("Meitu"))
                })
                .expect("Meitu window");
            let rect = window.rect().unwrap();
            eprintln!(
                "window rect: {},{}, {},{}; title bar: {:?}",
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                window.title_bar_height()
            );
            start(id.into()).expect("Meitu window capture should start");
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut captured = Vec::new();
            while Instant::now() < deadline {
                captured = frame(id).expect("capture should remain alive");
                if !captured.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(captured.len() > 16, "capture did not produce a frame");
            let adb = crate::commands::adb_connection::adb_path().expect("ADB path");
            let editor = crate::commands::bridge::get_meitu_frame(&adb).expect("editor frame");
            set_editor_frame(id, editor).expect("Android editor must fit in the captured window");
            captured = frame(id).expect("cropped frame");
            stop(id).expect("capture should stop");
            let width = u32::from_le_bytes(captured[0..4].try_into().unwrap());
            let height = u32::from_le_bytes(captured[4..8].try_into().unwrap());
            eprintln!("Meitu capture dimensions: {width}x{height}");
            assert_eq!(captured.len(), 16 + width as usize * height as usize * 4);
            assert_eq!(
                (width, height),
                (374, 805),
                "capture must match Android editor coordinates"
            );
            let screenshot =
                crate::commands::bridge::capture_rgba(&adb).expect("Android screenshot");
            let (screen_width, _, rgba) = screenshot;
            let mut diff = 0u64;
            let mut count = 0u64;
            for y in (0..height as usize).step_by(8) {
                for x in (0..width as usize).step_by(8) {
                    let src =
                        ((editor[1] as usize + y) * screen_width as usize + editor[0] as usize + x)
                            * 4;
                    let dst = 16 + (y * width as usize + x) * 4;
                    for channel in 0..3 {
                        diff += rgba[src + channel].abs_diff(captured[dst + channel]) as u64;
                        count += 1;
                    }
                }
            }
            eprintln!(
                "Mean RGB difference from Android screenshot: {:.2}",
                diff as f64 / count as f64
            );
            assert!(
                diff / count < 30,
                "captured pixels must align with Android editor"
            );
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn macro_capture_sequence(id: &str) -> Option<u64> {
    windows::sequence(id)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn macro_capture_sequence(_id: &str) -> Option<u64> {
    None
}

#[cfg(target_os = "windows")]
pub(crate) fn macro_capture_center_patch(
    id: &str,
    not_before: std::time::Instant,
) -> Option<Vec<u8>> {
    windows::center_patch(id, not_before)
}

#[cfg(target_os = "windows")]
pub(crate) fn macro_capture_set_editor_frame(id: &str, frame: [i32; 4]) -> Option<bool> {
    windows::set_editor_frame(id, frame)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn macro_capture_set_editor_frame(_id: &str, _frame: [i32; 4]) -> Option<bool> {
    None
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn macro_capture_center_patch(
    _id: &str,
    _not_before: std::time::Instant,
) -> Option<Vec<u8>> {
    None
}

#[tauri::command]
pub async fn start_meitu_live_capture(id: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return tauri::async_runtime::spawn_blocking(move || windows::start(id))
        .await
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        Err("Захват окна Meitu доступен в Windows".into())
    }
}

#[tauri::command]
pub fn meitu_live_frame(id: String) -> Result<Response, String> {
    #[cfg(target_os = "windows")]
    return windows::frame(&id).map(Response::new);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        Err("Захват окна Meitu доступен в Windows".into())
    }
}

#[tauri::command]
pub async fn stop_meitu_live_capture(id: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return tauri::async_runtime::spawn_blocking(move || windows::stop(&id))
        .await
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        Ok(())
    }
}
