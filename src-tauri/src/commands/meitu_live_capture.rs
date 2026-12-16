use tauri::ipc::Response;

#[cfg(target_os = "windows")]
mod windows {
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

    type LatestFrame = Arc<Mutex<Vec<u8>>>;
    static SESSION: Mutex<Option<Session>> = Mutex::new(None);

    struct Session {
        id: String,
        latest: LatestFrame,
        capture: CaptureControl<MeituCapture, frame::Error>,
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
                latest.clear();
                latest.extend_from_slice(&buffer.width().to_le_bytes());
                latest.extend_from_slice(&buffer.height().to_le_bytes());
                latest.extend_from_slice(pixels);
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
        });
        Ok(())
    }

    pub fn frame(id: &str) -> Result<Vec<u8>, String> {
        let session = SESSION.lock().map_err(|e| e.to_string())?;
        let session = session
            .as_ref()
            .filter(|s| s.id == id && !s.capture.is_finished())
            .ok_or("Захват окна Meitu завершён")?;
        let mut latest = session.latest.lock().map_err(|e| e.to_string())?;
        Ok(std::mem::take(&mut *latest))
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
