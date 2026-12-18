use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, Instant};
use tauri::Emitter;

use crate::commands::adb_connection::{
    ADB_TARGET, COMMAND_TIMEOUT_SECS, adb_cmd, adb_connect_probe, adb_path, describe_result,
    ensure_adb_connected, is_adb_device_ready, run_binary_command, run_command, wsa_running,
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

#[cfg(target_os = "windows")]
mod win32_window {
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Bool = i32;

    pub const MEITU_WINDOW_WIDTH: i32 = 390;
    pub const MEITU_WINDOW_HEIGHT: i32 = 844;
    pub const MEITU_EDITOR_WIDTH: i32 = 374;
    pub const MEITU_EDITOR_HEIGHT: i32 = 805;

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    const SW_MAXIMIZE: i32 = 3;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const HWND_TOPMOST: Hwnd = -1isize as Hwnd;
    const HWND_NOTOPMOST: Hwnd = -2isize as Hwnd;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const GWL_STYLE: i32 = -16;
    const GWL_EXSTYLE: i32 = -20;
    const WS_THICKFRAME: isize = 0x0004_0000;
    const WS_MAXIMIZEBOX: isize = 0x0001_0000;
    const WS_MINIMIZEBOX: isize = 0x0002_0000;
    const SWP_NOZORDER: u32 = 0x0004;
    static GUARD_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            lpEnumFunc: unsafe extern "system" fn(Hwnd, isize) -> Bool,
            lParam: isize,
        ) -> Bool;
        fn IsWindowVisible(hWnd: Hwnd) -> Bool;
        fn IsZoomed(hWnd: Hwnd) -> Bool;
        fn IsIconic(hWnd: Hwnd) -> Bool;
        fn ShowWindowAsync(hWnd: Hwnd, nCmdShow: i32) -> Bool;
        fn SetWindowPos(
            hWnd: Hwnd,
            hWndInsertAfter: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            uFlags: u32,
        ) -> Bool;
        fn GetWindowTextW(hWnd: Hwnd, lpString: *mut u16, nMaxCount: i32) -> i32;
        fn GetWindowRect(hWnd: Hwnd, lpRect: *mut Rect) -> Bool;
        fn GetWindowLongPtrW(hWnd: Hwnd, index: i32) -> isize;
        fn SetWindowLongPtrW(hWnd: Hwnd, index: i32, value: isize) -> isize;
        fn AdjustWindowRectEx(rect: *mut Rect, style: u32, menu: Bool, ex_style: u32) -> Bool;
        fn GetSystemMetrics(nIndex: i32) -> i32;
        fn SetForegroundWindow(hWnd: Hwnd) -> Bool;
    }

    unsafe extern "system" fn enum_cb(hwnd: Hwnd, lparam: isize) -> Bool {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            let lower = title.to_lowercase();
            if lower.contains("meitu") || title.contains("美图秀秀") {
                let out = &mut *(lparam as *mut Option<Hwnd>);
                *out = Some(hwnd);
                return 0;
            }
            1
        }
    }

    pub fn focus_meitu() -> bool {
        unsafe {
            let mut target: Option<Hwnd> = None;
            EnumWindows(enum_cb, (&mut target as *mut Option<Hwnd>) as isize);
            target.is_some_and(|hwnd| SetForegroundWindow(hwnd) != 0)
        }
    }

    unsafe fn lock_editor_size(hwnd: Hwnd) -> Option<(i32, i32)> {
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            if style == 0 {
                return None;
            }
            let locked = style & !(WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX);
            let mut bounds = Rect {
                left: 0,
                top: 0,
                right: MEITU_EDITOR_WIDTH,
                bottom: MEITU_EDITOR_HEIGHT,
            };
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if AdjustWindowRectEx(&mut bounds, locked as u32, 0, ex_style) == 0 {
                super::diag("Could not calculate fixed Meitu window geometry");
                return None;
            }
            if style != locked && SetWindowLongPtrW(hwnd, GWL_STYLE, locked) == 0 {
                super::diag(&format!(
                    "Could not lock Meitu window size: {}",
                    std::io::Error::last_os_error()
                ));
                return None;
            }
            Some((bounds.right - bounds.left, bounds.bottom - bounds.top))
        }
    }

    pub fn stop_window_guard() {
        GUARD_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn start_window_guard(small: bool) {
        use std::sync::atomic::Ordering;
        let generation = GUARD_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        std::thread::spawn(move || {
            let mut last_window = 0isize;
            while GUARD_GENERATION.load(Ordering::SeqCst) == generation {
                unsafe {
                    let mut target: Option<Hwnd> = None;
                    EnumWindows(enum_cb, (&mut target as *mut Option<Hwnd>) as isize);
                    if let Some(hwnd) = target {
                        if IsIconic(hwnd) != 0 {
                            ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                        }
                        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                        let needs_lock =
                            style & (WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX) != 0;
                        if (hwnd as isize != last_window || needs_lock)
                            && let Some((width, height)) = lock_editor_size(hwnd)
                        {
                            let flags =
                                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
                            let flags = if small { flags } else { flags | SWP_NOSIZE };
                            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, width, height, flags);
                        }
                        last_window = hwnd as isize;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        });
    }

    pub fn ensure_meitu_small() {
        unsafe {
            let mut target: Option<Hwnd> = None;
            EnumWindows(enum_cb, (&mut target as *mut Option<Hwnd>) as isize);
            if let Some(hwnd) = target {
                if IsZoomed(hwnd) != 0 {
                    ShowWindowAsync(hwnd, 9);
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                let (width, height) =
                    lock_editor_size(hwnd).unwrap_or((MEITU_WINDOW_WIDTH, MEITU_WINDOW_HEIGHT));
                // Center the capture window without keeping it above Apricot.
                let x = ((GetSystemMetrics(SM_CXSCREEN) - width) / 2).max(0);
                let y = ((GetSystemMetrics(SM_CYSCREEN) - height) / 2).max(0);
                let ok = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    x,
                    y,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
                if ok == 0 {
                    super::diag(&format!(
                        "meitu window resize failed: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                let mut rect = Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetWindowRect(hwnd, &mut rect) != 0 {
                    super::diag(&format!(
                        "meitu window geometry: requested={}x{}, actual={}x{} rect=[{},{},{},{}]",
                        MEITU_WINDOW_WIDTH,
                        MEITU_WINDOW_HEIGHT,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        rect.left,
                        rect.top,
                        rect.right,
                        rect.bottom
                    ));
                } else {
                    super::diag(&format!(
                        "meitu window GetWindowRect failed: {}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
        }
    }

    pub fn ensure_meitu_maximized() {
        unsafe {
            let mut target: Option<Hwnd> = None;
            EnumWindows(enum_cb, (&mut target as *mut Option<Hwnd>) as isize);
            if let Some(hwnd) = target {
                let _ = lock_editor_size(hwnd);
                if IsZoomed(hwnd) == 0 {
                    ShowWindowAsync(hwnd, SW_MAXIMIZE);
                }
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
                );
            }
        }
    }
}

#[tauri::command]
pub async fn stop_meitu() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(force_stop_meitu)
        .await
        .map_err(|e| e.to_string())?
}

fn force_stop_meitu() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    win32_window::stop_window_guard();
    let adb = adb_path()?;
    let mut command = adb_cmd(&adb);
    command.args(["shell", "am", "force-stop", "com.mt.mtxx.mtxx"]);
    let result = run_command(&mut command, std::time::Duration::from_secs(5));
    if result.success {
        Ok(())
    } else {
        Err(describe_result(&result))
    }
}

const PROJECT_INPUT_DIR: &str = "/storage/emulated/0/Pictures/Apricot";

#[derive(Default)]
struct ProjectBatch {
    inputs: Vec<String>,
    export: Option<String>,
}

static PROJECT_BATCH: std::sync::Mutex<ProjectBatch> = std::sync::Mutex::new(ProjectBatch {
    inputs: Vec::new(),
    export: None,
});

fn remove_android_file(adb: &Path, path: &str) -> Result<(), String> {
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

fn batch_storage(adb: &Path) -> String {
    let mut command = adb_cmd(adb);
    command.args(["shell", r#"for dir in /sdcard/Pictures/Apricot /sdcard/Android/data/com.mt.mtxx.mtxx/files/pic_temp /sdcard/Android/data/com.mt.mtxx.mtxx/files/tool /sdcard/Android/data/com.mt.mtxx.mtxx/files/video_edit; do if [ -d "$dir" ]; then du -sk "$dir"; else echo "0 $dir (absent)"; fi; done"#]);
    let result = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
    let samples = if result.success {
        result.stdout.trim().replace('\n', "; ")
    } else {
        describe_result(&result)
    };
    format!("Временные папки Android (КиБ): {samples}")
}

#[tauri::command]
pub async fn start_meitu_project_batch() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let adb = adb_path()?;
        ensure_adb_connected(&adb)?;
        let before = batch_storage(&adb);
        let mut command = adb_cmd(&adb);
        command.args(["shell", "pidof", "com.mt.mtxx.mtxx"]);
        let running = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
        if running.success || running.exit_code != Some(1) {
            force_stop_meitu()?;
        }
        let mut batch = PROJECT_BATCH.lock().map_err(|e| e.to_string())?;
        *batch = ProjectBatch::default();
        clear_meitu_session_temp(&adb)?;
        ensure_meitu_running(&adb, true)?;
        Ok(before)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn confirm_meitu_project_export() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let adb = adb_path()?;
        let mut batch = PROJECT_BATCH.lock().map_err(|e| e.to_string())?;
        let path = batch
            .export
            .as_deref()
            .ok_or("Нет экспорта Meitu для подтверждения")?;
        remove_android_file(&adb, path)?;
        batch.export = None;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn finish_meitu_project_batch() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        force_stop_meitu()?;
        let adb = adb_path()?;
        let mut batch = PROJECT_BATCH.lock().map_err(|e| e.to_string())?;
        for path in batch.inputs.drain(..) {
            remove_android_file(&adb, &path)?;
        }
        // An unconfirmed Android export is preserved for recovery.
        batch.export = None;
        Ok(batch_storage(&adb))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn capture_export_failure(adb: &Path, directory: &Path, error: &str) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let mut command = adb_cmd(adb);
    command.args(["exec-out", "screencap", "-p"]);
    if let Some(png) = run_binary_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS)) {
        std::fs::write(directory.join("android.png"), png).map_err(|e| e.to_string())?;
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
fn clear_meitu_session_temp(adb: &Path) -> Result<(), String> {
    let mut command = adb_cmd(adb);
    command.args([
        "shell",
        "rm -rf /sdcard/Android/data/com.mt.mtxx.mtxx/files/pic_temp/* \
         /sdcard/Android/data/com.mt.mtxx.mtxx/files/tool/* \
         /sdcard/Android/data/com.mt.mtxx.mtxx/files/video_edit/*",
    ]);
    let result = run_command(&mut command, std::time::Duration::from_secs(5));
    if result.success {
        Ok(())
    } else {
        Err(describe_result(&result))
    }
}

pub(crate) fn stop_meitu_on_exit() {
    match force_stop_meitu() {
        Ok(()) => diag("Meitu stopped on Apricot exit"),
        Err(error) => diag(&format!("Meitu stop on exit failed: {error}")),
    }
}

fn ensure_meitu_running(adb: &Path, small: bool) -> Result<bool, String> {
    ensure_adb_connected(adb)?;
    #[cfg(target_os = "windows")]
    win32_window::start_window_guard(small);

    let pid = adb_cmd(adb)
        .args(["shell", "pidof", "com.mt.mtxx.mtxx"])
        .output();
    let is_running = pid
        .as_ref()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty());
    diag(&format!(
        "pidof com.mt.mtxx.mtxx: running={is_running} out={:?}",
        pid.as_ref()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    ));
    if is_running {
        return Ok(false);
    }

    let start = adb_cmd(adb)
        .args([
            "shell",
            "am",
            "start",
            "-n",
            "com.mt.mtxx.mtxx/.alias.MainActivity",
        ])
        .status();
    diag(&format!(
        "am start MainActivity: {:?}",
        start.as_ref().map(|s| s.to_string())
    ));

    for _ in 0..16 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        #[cfg(target_os = "windows")]
        if small {
            win32_window::ensure_meitu_small();
        } else {
            win32_window::ensure_meitu_maximized();
        }
        let check = adb_cmd(adb)
            .args(["shell", "pidof", "com.mt.mtxx.mtxx"])
            .output();
        if check.as_ref().is_ok_and(|o| {
            o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty()
        }) {
            // Legacy presses Back to leave the splash; calibration must keep
            // the predictable initial editor state untouched.
            if !small {
                std::thread::sleep(std::time::Duration::from_millis(800));
                let _ = adb_cmd(adb)
                    .args(["shell", "input", "keyevent", "4"])
                    .status();
            }
            return Ok(true);
        }
    }
    Err("Не удалось дождаться запуска процесса Meitu".into())
}

#[tauri::command]
pub async fn ensure_meitu_launched() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let adb = adb_path()?;
        ensure_adb_connected(&adb)?;
        let launched = ensure_meitu_running(&adb, false)?;
        #[cfg(target_os = "windows")]
        win32_window::ensure_meitu_maximized();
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

fn capture_rgba_timeout(adb: &Path, timeout: std::time::Duration) -> Option<(i32, i32, Vec<u8>)> {
    let mut command = adb_cmd(adb);
    command.args(["exec-out", "screencap", "-p"]);
    let out = run_binary_command(&mut command, timeout)?;
    if !out.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let decoder = png::Decoder::new(std::io::Cursor::new(&out));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    Some((info.width as i32, info.height as i32, buf))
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

fn inspect_meitu_windows(adb: &Path) -> Result<([i32; 4], Option<[i32; 4]>), String> {
    let mut command = adb_cmd(adb);
    command.args(["shell", "dumpsys", "window", "windows"]);
    let windows = run_command(
        &mut command,
        std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS),
    );
    if !windows.success {
        return Err(format!(
            "Cannot read Android window bounds: {}",
            describe_result(&windows)
        ));
    }
    parse_meitu_windows(&windows.stdout)
}

// One bounded dumpsys snapshot for calibration: editor visibility/surface,
// its frame, and any other visible Meitu window (unknown dialog).
struct CalibrationWindowState {
    editor_frame: Option<[i32; 4]>,
    editor_surface: bool,
    editor_window: Option<String>,
    unknown_dialog: Option<String>,
}

fn inspect_calibration_window(
    adb: &Path,
    timeout: std::time::Duration,
) -> Result<CalibrationWindowState, String> {
    let mut cmd = adb_cmd(adb);
    cmd.args(["shell", "dumpsys", "window", "windows"]);
    let result = run_command(&mut cmd, timeout);
    if !result.success {
        return Err(format!(
            "Cannot read Android window bounds: {}",
            describe_result(&result)
        ));
    }
    // Same live-window rules as parse_meitu_windows, via the shared classifier.
    let editor = largest_editor_window(&result.stdout);
    let editor_window = editor.and_then(|(selected, _)| {
        result
            .stdout
            .split("Window #")
            .find_map(|section| match classify_meitu_window(section) {
                Some(MeituWindow::Editor { frame }) if frame == selected => {
                    let (_, token) = section.lines().next()?.split_once("Window{")?;
                    token.split_whitespace().next().map(str::to_owned)
                }
                _ => None,
            })
    });
    let mut unknown_dialog: Option<String> = None;
    for section in result.stdout.split("Window #") {
        if let Some(MeituWindow::Dialog { title, .. }) = classify_meitu_window(section) {
            unknown_dialog = Some(title);
            break;
        }
    }
    Ok(CalibrationWindowState {
        editor_frame: editor.map(|(frame, _)| frame),
        editor_surface: editor.is_some(),
        editor_window,
        unknown_dialog,
    })
}

#[derive(Debug, PartialEq, Eq)]
enum MacroEditorUi {
    RestoreDialog,
    Ready,
    Loading,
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
    let has_control = |labels: &[&str], require_enabled: bool| {
        xml.split("<node ").any(|node| {
            let attrs = node.split('>').next().unwrap_or_default();
            attrs.contains("package=\"com.mt.mtxx.mtxx\"")
                && (!require_enabled || attrs.contains("enabled=\"true\""))
                && labels.iter().any(|label| {
                    attrs.contains(&format!("text=\"{label}\""))
                        || attrs.contains(&format!("content-desc=\"{label}\""))
                })
        })
    };
    // Toolbar labels are disabled TextViews inside enabled clickable parents.
    if has_control(&["Сохранить", "Save"], true)
        && has_control(&["Эффекты", "Effects"], false)
        && has_control(&["Ретушь", "Retouch"], false)
    {
        MacroEditorUi::Ready
    } else {
        MacroEditorUi::Loading
    }
}

fn read_macro_editor_ui(adb: &Path, timeout: std::time::Duration) -> Option<String> {
    let mut cmd = adb_cmd(adb);
    cmd.args(["shell", "rm -f /data/local/tmp/apricot-meitu-ready.xml; uiautomator dump /data/local/tmp/apricot-meitu-ready.xml && cat /data/local/tmp/apricot-meitu-ready.xml; rm -f /data/local/tmp/apricot-meitu-ready.xml"]);
    let result = run_command(&mut cmd, timeout);
    (result.success && result.stdout.contains("</hierarchy>")).then_some(result.stdout)
}

fn inspect_macro_editor_ui(adb: &Path, timeout: std::time::Duration) -> MacroEditorUi {
    let started = std::time::Instant::now();
    let inspect = |budget| {
        read_macro_editor_ui(adb, budget)
            .map_or(MacroEditorUi::Loading, |xml| classify_macro_editor_ui(&xml))
    };
    let state = inspect(timeout);
    if state != MacroEditorUi::Loading {
        return state;
    }
    #[cfg(target_os = "windows")]
    {
        let remaining = timeout.saturating_sub(started.elapsed());
        if !remaining.is_zero() && win32_window::focus_meitu() {
            return inspect(remaining);
        }
    }
    let _ = started;
    state
}

fn meitu_control_point(xml: &str, labels: &[&str], frame: [i32; 4]) -> Option<(i32, i32)> {
    meitu_node_point(xml, frame, |attrs| {
        labels.iter().any(|label| {
            attrs.contains(&format!("text=\"{label}\""))
                || attrs.contains(&format!("content-desc=\"{label}\""))
        })
    })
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
        let [left, top, right, bottom] = meitu_node_bounds(attrs)?;
        let (x, y) = (left.checked_add(right)? / 2, top.checked_add(bottom)? / 2);
        ((frame[0]..frame[2]).contains(&x) && (frame[1]..frame[3]).contains(&y)).then_some((x, y))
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
const ANDROID_SCREEN: [i32; 4] = [0, 0, i32::MAX, i32::MAX];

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

fn meitu_confirmation_at(
    xml: &str,
    frame: [i32; 4],
    point: (i32, i32),
) -> Option<(&str, [i32; 4])> {
    if point.0 < frame[0] + (frame[2] - frame[0]) * 3 / 4
        || project_save_action(xml, frame).is_some()
    {
        return None;
    }
    let controls = || {
        xml.split("<node ")
            .filter_map(|node| node.split('>').next())
            .filter(|attrs| {
                attrs.contains("package=\"com.mt.mtxx.mtxx\"")
                    && attrs.contains("enabled=\"true\"")
                    && attrs.contains("clickable=\"true\"")
            })
    };
    let cancel_bounds = controls().find_map(|attrs| {
        let id = attrs.split_once("resource-id=\"")?.1.split('"').next()?;
        if !["btn_cancel", "iv_cancel"].contains(&id.rsplit('/').next()?) {
            return None;
        }
        let bounds = meitu_node_bounds(attrs)?;
        (bounds[0] <= frame[0] + (frame[2] - frame[0]) / 4).then_some(bounds)
    });
    controls().find_map(|attrs| {
        let id = attrs.split_once("resource-id=\"")?.1.split('"').next()?;
        if id.is_empty() {
            return None;
        }
        let [left, top, right, bottom] = meitu_node_bounds(attrs)?;
        if !(left..right).contains(&point.0)
            || !(top..bottom).contains(&point.1)
            || left < frame[0] + (frame[2] - frame[0]) * 3 / 4
            || right - left > (frame[2] - frame[0]) / 5
        {
            return None;
        }
        let explicit_confirm = ["Qg", "btn_ok", "btn_confirm", "iv_confirm", "btn_apply"]
            .contains(&id.rsplit('/').next()?);
        let paired_with_cancel = cancel_bounds
            .is_some_and(|cancel| cancel[1].abs_diff(top) <= 8 && cancel[3].abs_diff(bottom) <= 8);
        (explicit_confirm || paired_with_cancel).then_some((id, [left, top, right, bottom]))
    })
}

fn replay_project_final_tap(
    adb: &Path,
    frame: [i32; 4],
    x: f32,
    y: f32,
) -> Result<(i32, i32), String> {
    let point = rel_pt(frame, x, y);
    if x < 0.75 {
        return adb_macro_tap_rel(adb, frame, x, y);
    }
    let before = read_macro_editor_ui(adb, Duration::from_secs(3));
    let confirmation = before
        .as_deref()
        .and_then(|xml| meitu_confirmation_at(xml, frame, point));
    let tapped = adb_macro_tap_rel(adb, frame, x, y)?;
    if let Some(control) = confirmation {
        std::thread::sleep(Duration::from_millis(450));
        #[cfg(target_os = "windows")]
        win32_window::focus_meitu();
        if let Some(after) = read_macro_editor_ui(adb, Duration::from_secs(3))
            && meitu_confirmation_at(&after, frame, point) == Some(control)
            && get_macro_input_frame(adb).is_ok_and(|current| current == frame)
        {
            // Retry the recorded touch only if the same confirmation control remains.
            let mut command = adb_cmd(adb);
            command.args([
                "shell",
                "input",
                "tap",
                &point.0.to_string(),
                &point.1.to_string(),
            ]);
            let result = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
            if !result.success {
                return Err(describe_result(&result));
            }
            diag(&format!(
                "replay: repeated recorded confirmation at {point:?}"
            ));
        }
    }
    Ok(tapped)
}

fn wait_for_project_save(adb: &Path) -> Result<ProjectSaveAction, String> {
    let deadline = Instant::now() + Duration::from_secs(12);
    #[cfg(target_os = "windows")]
    win32_window::focus_meitu();
    while Instant::now() < deadline {
        if let Ok(frame) = get_macro_input_frame(adb) {
            let timeout = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
            if timeout.is_zero() {
                break;
            }
            if let Some(xml) = read_macro_editor_ui(adb, timeout)
                && let Some(action) = project_save_action(&xml, frame)
            {
                return Ok(action);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("После последнего действия Meitu не показала меню или кнопку сохранения.".into())
}

fn start_project_export(adb: &Path, logs: &mut Vec<String>) -> Result<((i32, i32), bool), String> {
    match wait_for_project_save(adb)? {
        ProjectSaveAction::QuickMenu((x, y)) => {
            diag(&format!(
                "Экспорт сценария: открылось меню сохранения ({x}, {y})"
            ));
            adb_tap_xy(adb, x, y)?;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                let timeout = deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(COMMAND_TIMEOUT_SECS));
                if let Some(xml) = read_macro_editor_ui(adb, timeout)
                    && let Some(point) =
                        meitu_control_point(&xml, QUICK_SAVE_LABELS, ANDROID_SCREEN)
                {
                    // WSA can place this popup outside the photo editor window.
                    adb_tap_xy(adb, point.0, point.1)?;
                    diag(&format!("Экспорт сценария: «Быстрое сохранение» {point:?}"));
                    logs.push(format!("Быстрое сохранение: {point:?}"));
                    return Ok((point, true));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err("В меню Meitu не найден пункт «Быстрое сохранение».".into())
        }
        ProjectSaveAction::Save(point) => {
            adb_tap_xy(adb, point.0, point.1)?;
            diag(&format!("Экспорт сценария: «Сохранить» {point:?}"));
            logs.push(format!("Сохранить: {point:?}"));
            Ok((point, false))
        }
    }
}

fn recent_meitu_exports(adb: &Path) -> Result<Vec<String>, String> {
    let mut command = adb_cmd(adb);
    command.args([
        "shell",
        "find /sdcard/DCIM /sdcard/Pictures /sdcard/MTXX -maxdepth 3 -type f \
         \\( -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.png' -o -iname '*.webp' \\) \
         ! -name '.*' ! -path '*/Apricot/*' -exec stat -c '%Y|%s|%n' {} + 2>/dev/null \
         | sort -t '|' -k1,1nr | head -n 16",
    ]);
    let result = run_command(&mut command, Duration::from_secs(COMMAND_TIMEOUT_SECS));
    if !result.success {
        return Err(describe_result(&result));
    }
    Ok(result.stdout.lines().map(str::to_owned).collect())
}

fn save_project_scenario_photo(adb: &Path, logs: &mut Vec<String>) -> Result<String, String> {
    let labels = ["Сохранить", "Save"];
    let before = recent_meitu_exports(adb)?;
    let (save, mut confirmed) = start_project_export(adb, logs)?;

    let started = Instant::now();
    let mut next_confirmation_check = started + Duration::from_secs(2);
    let mut previous = None;
    while started.elapsed() < Duration::from_secs(14) {
        std::thread::sleep(Duration::from_millis(450));
        let current = recent_meitu_exports(adb)?
            .into_iter()
            .find(|file| !before.contains(file));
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
                let local = directory.join(format!("scenario_{stamp}.{extension}"));
                let mut pull = adb_cmd(adb);
                pull.args(["pull", remote]).arg(&local);
                let result = run_command(&mut pull, Duration::from_secs(30));
                if result.success
                    && std::fs::metadata(&local).is_ok_and(|metadata| metadata.len() == size)
                {
                    let local = local.to_string_lossy().into_owned();
                    diag(&format!("Экспорт сценария получен из Android: {local}"));
                    logs.push(format!("Сохранено: {local}"));
                    PROJECT_BATCH.lock().map_err(|e| e.to_string())?.export =
                        Some(remote.to_owned());
                    return Ok(local);
                }
                let _ = std::fs::remove_file(local);
                return Err("Не удалось получить сохранённое фото из Meitu".into());
            }
        }
        if current.is_none() && !confirmed && Instant::now() >= next_confirmation_check {
            next_confirmation_check = Instant::now() + Duration::from_secs(2);
            if let Some(xml) = read_macro_editor_ui(adb, Duration::from_secs(COMMAND_TIMEOUT_SECS))
            {
                let quick_save = [
                    "Быстрое сохранение",
                    "Quick Save",
                    "Quick save",
                    "Сохранить в альбом",
                    "Save to album",
                ];
                let confirm =
                    meitu_control_point(&xml, &quick_save, ANDROID_SCREEN).or_else(|| {
                        (classify_macro_editor_ui(&xml) != MacroEditorUi::Ready)
                            .then(|| meitu_control_point(&xml, &labels, ANDROID_SCREEN))
                            .flatten()
                    });
                if let Some((x, y)) = confirm
                    && (x, y) != save
                {
                    adb_tap_xy(adb, x, y)?;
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
// - `ty=BASE_APPLICATION` (activity window, not a dialog)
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
    // Dialogs are APPLICATION-type windows (wrapxwrap/CENTER); activities of
    // the task stack (MainActivity, splash, editor) are BASE_APPLICATION.
    // Window size is not used for identification.
    let is_base = section.contains("ty=BASE_APPLICATION");
    let surface = section.contains("mHasSurface=true");
    if !is_base && section.contains("mViewVisibility=0x0") {
        return surface.then(|| MeituWindow::Dialog {
            frame: parse_window_frame(section),
            title: first.trim().to_string(),
        });
    }
    if first.contains("com.meitu.mtxx.img.IMGMainActivity")
        && section.contains("mViewVisibility=0x0")
        && surface
    {
        parse_window_frame(section).map(|frame| MeituWindow::Editor { frame })
    } else {
        None
    }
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

fn rel_pt(frame: [i32; 4], rx: f32, ry: f32) -> (i32, i32) {
    let w = (frame[2] - frame[0]) as f32;
    let h = (frame[3] - frame[1]) as f32;
    (
        frame[0] + (w * rx).round() as i32,
        frame[1] + (h * ry).round() as i32,
    )
}

fn adb_tap_xy(adb: &Path, x: i32, y: i32) -> Result<(), String> {
    // `input tap` produces a near-zero-duration touch that Meitu's editor
    // periodically drops; a short same-point press reads as a real tap.
    let status = adb_cmd(adb)
        .args([
            "shell",
            "input",
            "swipe",
            &x.to_string(),
            &y.to_string(),
            &x.to_string(),
            &y.to_string(),
            "100",
        ])
        .status()
        .map_err(|e| format!("ADB tap: {e}"))?;
    if !status.success() {
        return Err("ADB tap failed".into());
    }
    Ok(())
}

fn adb_tap_rel(adb: &Path, frame: [i32; 4], rx: f32, ry: f32) -> Result<(i32, i32), String> {
    let (x, y) = rel_pt(frame, rx, ry);
    adb_tap_xy(adb, x, y)?;
    Ok((x, y))
}

fn adb_macro_tap_rel(adb: &Path, frame: [i32; 4], rx: f32, ry: f32) -> Result<(i32, i32), String> {
    adb_tap_rel(adb, frame, rx, ry)
}

fn adb_swipe_xy(
    adb: &Path,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u64,
) -> Result<(), String> {
    let status = adb_cmd(adb)
        .args([
            "shell",
            "input",
            "swipe",
            &x1.to_string(),
            &y1.to_string(),
            &x2.to_string(),
            &y2.to_string(),
            &duration_ms.to_string(),
        ])
        .status()
        .map_err(|e| format!("ADB swipe: {e}"))?;
    if !status.success() {
        return Err("ADB swipe failed".into());
    }
    Ok(())
}

fn adb_swipe_rel(
    adb: &Path,
    frame: [i32; 4],
    rx1: f32,
    ry1: f32,
    rx2: f32,
    ry2: f32,
    duration_ms: u64,
) -> Result<(), String> {
    let (x1, y1) = rel_pt(frame, rx1, ry1);
    let (x2, y2) = rel_pt(frame, rx2, ry2);
    // Clamp long recorded durations: slow injected drags can snap back in the target app.
    adb_swipe_xy(adb, x1, y1, x2, y2, duration_ms.min(500))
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
    let script = pts
        .iter()
        .map(|(x, y)| format!("input tap {x} {y}"))
        .collect::<Vec<_>>()
        .join(" && sleep 0.14 && ");

    let status = adb_cmd(adb)
        .args(["shell", &script])
        .status()
        .map_err(|e| format!("ADB batch tap: {e}"))?;
    if !status.success() {
        return Err("ADB batch tap failed".into());
    }

    logs.push(format!(
        "Лицо: {}%, Образы: {}%, Консилер: {}%, Текстура: {}%, Фильтры: {}%",
        values.face, values.looks, values.concealer, values.texture, values.filter
    ));
    Ok(())
}

fn save_meitu_photo_internal(
    adb: &Path,
    frame: [i32; 4],
    logs: &mut Vec<String>,
) -> Result<Option<String>, String> {
    let find_cmd = "find /sdcard/DCIM /sdcard/Pictures /sdcard/MTXX -maxdepth 3 -type f -not -name '.*' 2>/dev/null | grep -v '/Apricot/' | xargs -r ls -t 2>/dev/null | head -n 1";
    let before_out = adb_cmd(adb).args(["shell", find_cmd]).output().ok();
    let before_file = before_out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    if is_auto_slider_visible(adb, frame) {
        let (cx, cy) = adb_tap_rel(adb, frame, 0.9922, 0.9759)?;
        logs.push(format!("Клик: Галочка ✓ ({cx}, {cy})"));
        std::thread::sleep(std::time::Duration::from_millis(700));
    }

    let (mx, my) = adb_tap_rel(adb, frame, 0.9893, 0.0343)?;
    logs.push(format!("Клик: Меню ⋮ ({mx}, {my})"));
    std::thread::sleep(std::time::Duration::from_millis(450));

    let (sx, sy) = adb_tap_rel(adb, frame, 0.8650, 0.2440)?;
    logs.push(format!("Клик: Быстрое сохранение ({sx}, {sy})"));

    let mut remote_file = String::new();
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let out = adb_cmd(adb)
            .args(["shell", find_cmd])
            .output()
            .map_err(|e| format!("ADB find saved: {e}"))?;
        let candidate = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !candidate.is_empty() && candidate != before_file {
            remote_file = candidate;
            break;
        }
    }

    if remote_file.is_empty() {
        logs.push("Новый сохранённый файл не обнаружен в DCIM/Pictures/MTXX".to_string());
        return Ok(None);
    }

    let output_dir = crate::commands::projects::root()?.join(".meitu-temp");
    let _ = std::fs::create_dir_all(&output_dir);
    let file_name = Path::new(&remote_file)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("meitu_saved.jpg");
    let local_path = output_dir.join(file_name);

    let pull = adb_cmd(adb)
        .args(["pull", &remote_file, &local_path.to_string_lossy()])
        .output()
        .map_err(|e| format!("ADB pull: {e}"))?;
    if pull.status.success() {
        let local_str = local_path.to_string_lossy().to_string();
        logs.push(format!("Сохранено: {local_str}"));
        let _ = adb_cmd(adb)
            .args(["shell", "input", "keyevent", "4"])
            .status();
        Ok(Some(local_str))
    } else {
        logs.push(format!(
            "Ошибка adb pull: {}",
            String::from_utf8_lossy(&pull.stderr)
        ));
        Ok(None)
    }
}

#[tauri::command]
pub async fn open_photo_in_meitu(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    path: String,
    params: Option<AutoValues>,
    calibration: Option<bool>,
    capture_session_id: Option<String>,
    project_scenario: Option<bool>,
) -> Result<MeituProcessResult, String> {
    let project_scenario = project_scenario.unwrap_or(false);
    let small = calibration.unwrap_or(false) || project_scenario;
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut logs = Vec::new();
        let adb = adb_path()?;
        if small && !project_scenario && capture_session_id.is_none() {
            return Err("Для сценария требуется активная сессия захвата Meitu".into());
        }
        diag(&format!(
            "▶ open_photo_in_meitu: path={path:?} calibration={small} adb={adb:?}"
        ));

        let mut last_percent = 0;
        let mut emit_open_stage = |stage, percent, eta| {
            let percent = if project_scenario { percent / 2 } else { percent };
            emit_stage_progress(&app, stage, percent, eta, &mut last_percent);
        };
        emit_open_stage("Подключение к WSA и Meitu...", 10, 15);
        ensure_adb_connected(&adb)?;
        diag("этап: ADB подключён");
        if small && !project_scenario {
            emit_open_stage("Очистка временных данных сессии...", 14, 13);
            force_stop_meitu().map_err(|e| format!("Не удалось остановить Meitu перед очисткой: {e}"))?;
            let started = std::time::Instant::now();
            clear_meitu_session_temp(&adb)
                .map_err(|e| format!("Не удалось очистить временные файлы сессии Meitu: {e}"))?;
            diag(&format!(
                "этап: временные файлы сессии Meitu очищены ({:?})",
                started.elapsed()
            ));
        }
        emit_open_stage("Проверка процесса Meitu...", 18, 12);
        if !project_scenario && ensure_meitu_running(&adb, small)? {
            logs.push("Meitu был закрыт — выполнен автозапуск".to_string());
            diag("этап: Meitu был не запущен, выполнен автозапуск");
        } else {
            diag("этап: Meitu уже запущен");
        }

        emit_open_stage("Отправка фото в Android...", 25, 10);
        let src_path = Path::new(&path);
        let ext = src_path.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
        let file_name = format!(
            "apricot_{}.{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            ext
        );
        let remote_dir = PROJECT_INPUT_DIR;
        let remote_path = format!("{remote_dir}/{file_name}");

        if project_scenario {
            if !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err("Недопустимое расширение входного файла".into());
            }
            let mut mkdir = adb_cmd(&adb);
            mkdir.args(["shell", "mkdir", "-p", remote_dir]);
            let result = run_command(&mut mkdir, Duration::from_secs(COMMAND_TIMEOUT_SECS));
            if !result.success { return Err(describe_result(&result)); }
            PROJECT_BATCH.lock().map_err(|e| e.to_string())?.inputs.push(remote_path.clone());
        } else {
            let _ = adb_cmd(&adb)
                .args(["shell", &format!("rm -rf {remote_dir} && mkdir -p {remote_dir}")])
                .status();
        }

        let push = adb_cmd(&adb)
            .args(["push", &path, &remote_path])
            .output()
            .map_err(|e| format!("ADB push: {e}"))?;
        if !push.status.success() {
            diag(&format!(
                "ОШИБКА adb push: {}",
                String::from_utf8_lossy(&push.stderr).trim()
            ));
            return Err(format!(
                "ADB push failed: {}",
                String::from_utf8_lossy(&push.stderr)
            ));
        }
        logs.push(format!("Файл отправлен: {remote_path}"));
        diag(&format!("этап: файл отправлен {remote_path}"));

        let _ = adb_cmd(&adb)
            .args([
                "shell",
                &format!(
                    "content call --uri content://media/external --method scan_file --arg {remote_path}"
                ),
            ])
            .output();

        let mut media_id: Option<String> = None;
        for _ in 0..8 {
            if let Ok(out) = adb_cmd(&adb)
                .args([
                    "shell",
                    "content query --uri content://media/external/images/media --projection _id:_display_name",
                ])
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if line.contains(&file_name)
                        && let Some(id_part) = line.split("_id=").nth(1)
                    {
                        let id: String = id_part.chars().take_while(|c| c.is_ascii_digit()).collect();
                        if !id.is_empty() {
                            media_id = Some(id);
                            break;
                        }
                    }
                }
            }
            if media_id.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }

        let id = media_id.ok_or_else(|| {
            diag("ОШИБКА: MediaStore не проиндексировал фото вовремя");
            "Photo was pushed, but MediaStore did not index it in time".to_string()
        })?;
        let content_uri = format!("content://media/external/images/media/{id}");
        diag(&format!("этап: MediaStore id={id}, uri={content_uri}"));

        emit_open_stage("Открытие редактора Meitu...", 40, 8);
        let previous_editor = if project_scenario {
            let state = inspect_calibration_window(&adb, Duration::from_secs(COMMAND_TIMEOUT_SECS))?;
            state.editor_window
        } else { None };
        let intent_started = std::time::Instant::now();
        let start = adb_cmd(&adb)
            .args([
                "shell",
                "am",
                "start",
                "-a",
                "android.intent.action.EDIT",
                "-n",
                "com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity",
                "-d",
                &content_uri,
                "-t",
                "image/*",
                "-f",
                "0x10008000",
            ])
            .output()
            .map_err(|e| format!("ADB start: {e}"))?;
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
        diag(&format!(
            "этап: activity запущена, stdout={:?}",
            String::from_utf8_lossy(&start.stdout).trim()
        ));

        #[cfg(target_os = "windows")]
        if small { win32_window::ensure_meitu_small(); } else { win32_window::ensure_meitu_maximized(); }

        if small {
            emit_open_stage("Ожидание редактора Meitu...", 55, 8);
            // One dumpsys per iteration; overall 30 s deadline including ADB
            // time (a cold WSA start of Meitu can easily exceed 10 s); each
            // dumpsys capped at 5 s and at the remaining budget.
            // Require two consecutive ready editor UI snapshots and a stable
            // rendered reference photo, in addition to the exact geometry.
            let deadline =
                std::time::Instant::now() + std::time::Duration::from_secs(30);
            let mut previous: Option<([i32; 4], Vec<u8>)> = None;
            let mut last_back: Option<std::time::Instant> = None;
            let mut stable_frame = None;
            let mut last_actual: Option<(i32, i32)> = None;
            while std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let dump_timeout = remaining
                    .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                match inspect_calibration_window(&adb, dump_timeout) {
                    Ok(state) => {
                        if previous_editor.is_some() && state.editor_window == previous_editor {
                            previous = None;
                            continue;
                        }
                        if let (Some(_), Some(dialog)) =
                            (state.editor_frame, &state.unknown_dialog)
                        {
                            let remaining = deadline.saturating_duration_since(std::time::Instant::now())
                                .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                            if remaining.is_zero() { break; }
                            #[cfg(target_os = "windows")]
                            win32_window::focus_meitu();
                            let ui = inspect_macro_editor_ui(&adb, remaining);
                            if ui == MacroEditorUi::RestoreDialog
                                && last_back.is_none_or(|sent| sent.elapsed() >= std::time::Duration::from_secs(2)) {
                                diag(&format!("диалог восстановления Meitu, нажимаем Back: {dialog}"));
                                let mut back = adb_cmd(&adb);
                                back.args(["shell", "input", "keyevent", "4"]);
                                let remaining = deadline.saturating_duration_since(std::time::Instant::now())
                                    .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                if remaining.is_zero() { break; }
                                let _ = run_command(&mut back, remaining);
                                last_back = Some(std::time::Instant::now());
                            } else if ui != MacroEditorUi::RestoreDialog {
                                diag(&format!("ожидаем закрытия диалога Meitu: {dialog}"));
                            }
                            previous = None;
                            continue;
                        }
                        match state.editor_frame {
                            Some(f)
                                if state.editor_surface
                                    && f[2] - f[0] == win32_window::MEITU_EDITOR_WIDTH
                                    && f[3] - f[1] == win32_window::MEITU_EDITOR_HEIGHT =>
                            {
                                last_actual = Some((
                                    win32_window::MEITU_EDITOR_WIDTH,
                                    win32_window::MEITU_EDITOR_HEIGHT,
                                ));
                                emit_open_stage("Проверка готовности редактора...", 65, 6);
                                let ui_timeout = deadline.saturating_duration_since(std::time::Instant::now())
                                    .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                if ui_timeout.is_zero() { break; }
                                match inspect_macro_editor_ui(&adb, ui_timeout) {
                                    MacroEditorUi::RestoreDialog => {
                                        if last_back.is_none_or(|sent| sent.elapsed() >= std::time::Duration::from_secs(2)) {
                                            diag("Meitu restore dialog detected in UI hierarchy; sending Android Back");
                                            let mut back = adb_cmd(&adb);
                                            back.args(["shell", "input", "keyevent", "4"]);
                                            let remaining = deadline.saturating_duration_since(std::time::Instant::now())
                                                .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                            if remaining.is_zero() { break; }
                                            let _ = run_command(&mut back, remaining);
                                            last_back = Some(std::time::Instant::now());
                                        }
                                        previous = None;
                                        continue;
                                    }
                                    MacroEditorUi::Loading => {
                                        previous = None;
                                        continue;
                                    }
                                    MacroEditorUi::Ready => {}
                                }
                                emit_open_stage("Стабилизация кадра фото...", 78, 4);
                                let remaining = deadline.saturating_duration_since(std::time::Instant::now())
                                    .min(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS));
                                if remaining.is_zero() { break; }
                                let patch = if project_scenario {
                                    // Projects need the same editor-ready barrier without a live canvas.
                                    sample_center_patch_timeout(&adb, f, remaining)
                                } else {
                                    capture_session_id.as_deref().and_then(|id| {
                                        crate::commands::meitu_live_capture::macro_capture_set_editor_frame(id, f)
                                            .and_then(|_| crate::commands::meitu_live_capture::macro_capture_center_patch(id, intent_started))
                                    })
                                };
                                let Some(patch) = patch.filter(|p| project_scenario || macro_photo_patch_is_ready(p)) else {
                                    previous = None;
                                    continue;
                                };
                                if previous.as_ref().is_some_and(|(old_frame, old_patch)| *old_frame == f && !patches_differ(old_patch, &patch, 30)) {
                                    stable_frame = Some(f);
                                    break;
                                }
                                previous = Some((f, patch));
                            }
                            Some(f) => {
                                last_actual = Some((f[2] - f[0], f[3] - f[1]));
                                diag(&format!(
                                    "ОШИБКА: размер Android-области Meitu: ожидался {}x{}, фактический {}x{}, surface={}, frame={f:?}",
                                    win32_window::MEITU_EDITOR_WIDTH,
                                    win32_window::MEITU_EDITOR_HEIGHT,
                                    f[2] - f[0],
                                    f[3] - f[1],
                                    state.editor_surface
                                ));
                                // WSA may (re)create the editor window at a
                                // default landscape size; re-apply the target
                                // size only on geometry mismatch.
                                #[cfg(target_os = "windows")]
                                win32_window::ensure_meitu_small();
                                previous = None;
                            }
                            None => {
                                diag("редактор Meitu ещё не видим");
                                previous = None;
                            }
                        }
                    }
                    Err(e) => {
                        diag(&format!("граница окна Meitu недоступна: {e}"));
                        previous = None;
                    }
                }
            }
            let frame = stable_frame.ok_or_else(|| {
                let actual = match last_actual {
                    Some((w, h)) => format!("{w}x{h}"),
                    None => "неизвестен".to_string(),
                };
                diag(&format!(
                    "ОШИБКА: готовность редактора Meitu не подтверждена за 30 с: ожидался {}x{}, последний фактический размер {actual}",
                    win32_window::MEITU_EDITOR_WIDTH,
                    win32_window::MEITU_EDITOR_HEIGHT
                ));
                format!(
                    "Редактор Meitu не готов за 30 с (ожидалось {}x{}, фактический размер: {actual})",
                    win32_window::MEITU_EDITOR_WIDTH,
                    win32_window::MEITU_EDITOR_HEIGHT
                )
            })?;
            emit_open_stage(if project_scenario { "Редактор готов" } else { "Синхронизация превью..." }, 92, 2);
            diag(&format!(
                "этап (calibration): requested_window='' ''{}x{}, android_frame={frame:?}, android_size={}x{}, готово",
                win32_window::MEITU_WINDOW_WIDTH,
                win32_window::MEITU_WINDOW_HEIGHT,
                frame[2] - frame[0],
                frame[3] - frame[1]
            ));
            if project_scenario {
                // CLEAR_TASK replaced the old editor and the new one has rendered its photo.
                let mut batch = PROJECT_BATCH.lock().map_err(|e| e.to_string())?;
                while batch.inputs.len() > 1 {
                    remove_android_file(&adb, &batch.inputs[0])?;
                    batch.inputs.remove(0);
                }
            }
            return Ok(MeituProcessResult { processed_path: None, logs });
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
                    processed_path = save_meitu_photo_internal(&adb, frame, &mut logs)?;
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
        })
    })
    .await
    .map_err(|e| e.to_string());
    if small
        && !project_scenario
        && let Err(error) = window.set_focus()
    {
        diag(&format!("Could not restore Apricot focus: {error}"));
    }
    result?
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
        let mut logs = Vec::new();
        let adb = adb_path()?;
        ensure_adb_connected(&adb)?;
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
        let processed_path = save_meitu_photo_internal(&adb, frame, &mut logs)?;
        emit_progress(&app, "Готово", 100, 0);
        Ok(MeituProcessResult {
            processed_path,
            logs,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_meitu_photo(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    project_scenario: Option<bool>,
) -> Result<MeituProcessResult, String> {
    let project_scenario = project_scenario.unwrap_or(false);
    use tauri::Manager;
    let diagnostic_root = app.path().app_log_dir().ok();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut logs = Vec::new();
        let adb = adb_path()?;
        ensure_adb_connected(&adb)?;
        let processed_path = if project_scenario {
            Some(
                save_project_scenario_photo(&adb, &mut logs).map_err(|error| {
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
            let frame = get_meitu_frame(&adb)?;
            save_meitu_photo_internal(&adb, frame, &mut logs)?
        };
        Ok(MeituProcessResult {
            processed_path,
            logs,
        })
    })
    .await
    .map_err(|e| e.to_string())?;
    if project_scenario {
        let _ = window.set_focus();
    }
    result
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
    let state =
        inspect_calibration_window(adb, std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS))?;
    if state.unknown_dialog.is_some() {
        return Err(
            "Поверх редактора Meitu открыт диалог. Закройте его перед продолжением.".into(),
        );
    }
    state
        .editor_frame
        .ok_or_else(|| "Open the Meitu editor".into())
}

#[tauri::command]
pub async fn refresh_meitu_capture_geometry(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let adb = adb_path()?;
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

fn focus_macro_input() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    if !win32_window::focus_meitu() {
        return Err("Не удалось активировать окно Meitu для воспроизведения".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn meitu_preview_tap(
    window: tauri::WebviewWindow,
    x: f32,
    y: f32,
    capture_session_id: Option<String>,
) -> Result<Option<u64>, String> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        if !x.is_finite()
            || !y.is_finite()
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return Err("Некорректные координаты".into());
        }
        let adb = adb_path()?;
        focus_macro_input()?;
        let frame = get_macro_input_frame(&adb)?;
        verify_macro_capture(capture_session_id.as_deref(), frame)?;
        let before = capture_session_id
            .as_deref()
            .and_then(crate::commands::meitu_live_capture::macro_capture_sequence);
        let (abs_x, abs_y) = adb_macro_tap_rel(&adb, frame, x, y)?;
        diag(&format!(
            "preview tap: frame={frame:?} rel=({x:.3}, {y:.3}) abs=({abs_x}, {abs_y})"
        ));
        Ok(before)
    })
    .await
    .map_err(|e| e.to_string());
    let _ = window.set_focus();
    result?
}

#[tauri::command]
pub async fn meitu_preview_swipe(
    window: tauri::WebviewWindow,
    x: f32,
    y: f32,
    x2: f32,
    y2: f32,
    duration_ms: u64,
    capture_session_id: Option<String>,
) -> Result<Option<u64>, String> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        let valid_coord = |value: f32| value.is_finite() && (0.0..=1.0).contains(&value);
        if !valid_coord(x)
            || !valid_coord(y)
            || !valid_coord(x2)
            || !valid_coord(y2)
            || !(50..=5000).contains(&duration_ms)
        {
            return Err("Некорректные координаты".into());
        }
        let adb = adb_path()?;
        focus_macro_input()?;
        let frame = get_macro_input_frame(&adb)?;
        verify_macro_capture(capture_session_id.as_deref(), frame)?;
        let before = capture_session_id.as_deref().and_then(crate::commands::meitu_live_capture::macro_capture_sequence);
        adb_swipe_rel(&adb, frame, x, y, x2, y2, duration_ms)?;
        diag(&format!(
            "preview swipe: frame={frame:?} rel=({x:.3}, {y:.3})->({x2:.3}, {y2:.3}) abs={:?}->{:?} duration_ms={}",
            rel_pt(frame, x, y),
            rel_pt(frame, x2, y2),
            duration_ms.min(500)
        ));
        Ok(before)
    })
    .await
    .map_err(|e| e.to_string());
    let _ = window.set_focus();
    result?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituMacroStep {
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
    fn planned_ms(&self) -> u64 {
        let input_ms = if self.step_type.as_deref() == Some("swipe") {
            self.duration_ms.unwrap_or(300).min(500)
        } else {
            100
        };
        self.delay_ms.min(30000) + input_ms + 250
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

#[derive(Clone, Serialize)]
pub struct ReplayStepProgress {
    index: usize,
    completed: bool,
}

static ACTIVE_REPLAY: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

struct ActiveReplay;

impl ActiveReplay {
    fn start() -> Result<Self, String> {
        let mut active = ACTIVE_REPLAY.lock().map_err(|e| e.to_string())?;
        if active.is_some() {
            return Err("Meitu уже воспроизводит сценарий".into());
        }
        *active = Some(false);
        Ok(Self)
    }

    fn cancelled(&self) -> bool {
        ACTIVE_REPLAY
            .lock()
            .map_or(true, |active| *active == Some(true))
    }
}

impl Drop for ActiveReplay {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE_REPLAY.lock() {
            *active = None;
        }
    }
}

#[tauri::command]
pub fn cancel_meitu_replay() -> Result<(), String> {
    let mut active = ACTIVE_REPLAY.lock().map_err(|e| e.to_string())?;
    if let Some(cancelled) = active.as_mut() {
        *cancelled = true;
    }
    Ok(())
}

#[tauri::command]
pub async fn replay_meitu_macro(
    app: tauri::AppHandle,
    steps: Vec<MeituMacroStep>,
    width: i32,
    height: i32,
    capture_session_id: Option<String>,
    project_progress: Option<ProjectReplayProgress>,
    step_progress: tauri::ipc::Channel<ReplayStepProgress>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if steps.is_empty() || steps.len() > 200 {
            return Err("Макрос должен содержать от 1 до 200 шагов".into());
        }
        let adb = adb_path()?;
        let replay = ActiveReplay::start()?;
        focus_macro_input()?;
        let count = steps.len();
        let budget = steps.iter().map(MeituMacroStep::planned_ms).sum();
        let mut completed = 0;
        for (index, step) in steps.into_iter().enumerate() {
            if !step.x.is_finite()
                || !step.y.is_finite()
                || !(0.0..=1.0).contains(&step.x)
                || !(0.0..=1.0).contains(&step.y)
                || step.delay_ms > 30000
            {
                return Err("Некорректный шаг макроса".into());
            }
            if project_progress.is_none() {
                let _ = step_progress.send(ReplayStepProgress { index, completed: false });
            }
            let delay = Duration::from_millis(step.delay_ms);
            let started = Instant::now();
            loop {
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
            let frame = get_macro_input_frame(&adb)?;
            if frame[2] - frame[0] != width || frame[3] - frame[1] != height {
                return Err("Размер окна Meitu изменился: повторите настройку макроса".into());
            }
            verify_macro_capture(capture_session_id.as_deref(), frame)?;
            if replay.cancelled() {
                return Ok(());
            }
            match step.step_type.as_deref() {
                None | Some("tap") => {
                    let (abs_x, abs_y) = if project_progress.is_some() && index + 1 == count {
                        replay_project_final_tap(&adb, frame, step.x, step.y)?
                    } else {
                        adb_macro_tap_rel(&adb, frame, step.x, step.y)?
                    };
                    diag(&format!(
                        "replay tap: frame={frame:?} rel=({:.3}, {:.3}) abs=({abs_x}, {abs_y})",
                        step.x, step.y
                    ));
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
                    adb_swipe_rel(&adb, frame, step.x, step.y, x2, y2, duration_ms)?;
                    diag(&format!(
                        "replay swipe: frame={frame:?} rel=({:.3}, {:.3})->({x2:.3}, {y2:.3}) abs={:?}->{:?} duration_ms={}",
                        step.x,
                        step.y,
                        rel_pt(frame, step.x, step.y),
                        rel_pt(frame, x2, y2),
                        duration_ms.min(500)
                    ));
                }
                Some(_) => return Err("Некорректный тип шага макроса".into()),
            }
            if project_progress.is_none() {
                let _ = step_progress.send(ReplayStepProgress { index, completed: true });
            }
            completed += step.planned_ms();
            if let Some(progress) = &project_progress {
                progress.emit(&app, index + 1, count, completed, budget);
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod meitu_window_tests {
    use super::*;

    const ACTIVITY: &str = "com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity";

    #[test]
    fn project_retries_only_the_recorded_confirmation_control() {
        let frame = [1093, 329, 1467, 1134];
        let xml = r#"<hierarchy>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" resource-id="com.mt.mtxx.mtxx:id/btn_cancel" bounds="[1093,902][1133,946]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" resource-id="com.mt.mtxx.mtxx:id/Qg" bounds="[1427,902][1467,946]"/>
            <node package="com.mt.mtxx.mtxx" enabled="true" clickable="true" resource-id="com.mt.mtxx.mtxx:id/filter" bounds="[1370,986][1455,1118]"/>
        </hierarchy>"#;
        assert_eq!(
            meitu_confirmation_at(xml, frame, (1447, 924)),
            Some(("com.mt.mtxx.mtxx:id/Qg", [1427, 902, 1467, 946]))
        );
        assert_eq!(meitu_confirmation_at(xml, frame, (1447, 1090)), None);
        assert_eq!(meitu_confirmation_at(xml, frame, (1112, 924)), None);
        assert_eq!(
            meitu_confirmation_at(
                &xml.replace("enabled=\"true\"", "enabled=\"false\""),
                frame,
                (1447, 924)
            ),
            None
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
        let popup = r#"<hierarchy><node package="com.mt.mtxx.mtxx" enabled="true" text="Быстрое сохранение" bounds="[1829,637][2115,658]"/></hierarchy>"#;
        assert_eq!(
            meitu_control_point(popup, QUICK_SAVE_LABELS, ANDROID_SCREEN),
            Some((1972, 647))
        );
    }

    #[test]
    #[ignore = "requires Meitu's unsaved-images dialog"]
    fn live_restore_dialog_can_be_identified_and_dismissed() {
        let adb = adb_path().expect("ADB path");
        assert_eq!(
            inspect_macro_editor_ui(&adb, std::time::Duration::from_secs(8)),
            MacroEditorUi::RestoreDialog
        );
        let mut back = adb_cmd(&adb);
        back.args(["shell", "input", "keyevent", "4"]);
        assert!(run_command(&mut back, std::time::Duration::from_secs(5)).success);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let mut ui = MacroEditorUi::Loading;
        while std::time::Instant::now() < deadline {
            ui = inspect_macro_editor_ui(&adb, std::time::Duration::from_secs(5));
            if ui == MacroEditorUi::Ready {
                break;
            }
        }
        assert_eq!(ui, MacroEditorUi::Ready);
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
            ACTIVITY,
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
            ACTIVITY,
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
