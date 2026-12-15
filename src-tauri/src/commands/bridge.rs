use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::Emitter;

const ADB_TARGET: &str = "127.0.0.1:58526";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituProgress {
    pub stage: String,
    pub percent: u8,
    pub eta_seconds: u8,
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
            eta_seconds,
        },
    );
}

fn adb_path() -> Result<PathBuf, String> {
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("Project directory not found")?
        .join("platform-tools")
        .join("adb.exe"))
}

fn adb_cmd(adb: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(adb);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(["-s", ADB_TARGET]);
    cmd
}

// Raw adb without `-s`, used for `connect` before the device is available.
fn adb_raw(adb: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(adb);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Diagnostics written to the terminal running `cargo run` / the dev app.
fn diag(message: &str) {
    eprintln!("[Apricot][bridge] {message}");
}

/// Whether the WSA process is alive (even if its ADB bridge stopped listening).
fn wsa_running() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq WsaClient.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|out| {
            String::from_utf8_lossy(&out.stdout)
                .to_lowercase()
                .contains("wsaclient.exe")
        })
}

#[cfg(target_os = "windows")]
mod win32_window {
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Bool = i32;

    const SW_MAXIMIZE: i32 = 3;
    const HWND_BOTTOM: Hwnd = 1isize as Hwnd;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            lpEnumFunc: unsafe extern "system" fn(Hwnd, isize) -> Bool,
            lParam: isize,
        ) -> Bool;
        fn IsWindowVisible(hWnd: Hwnd) -> Bool;
        fn IsZoomed(hWnd: Hwnd) -> Bool;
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

    pub fn ensure_meitu_small() {
        unsafe {
            let mut target: Option<Hwnd> = None;
            EnumWindows(enum_cb, (&mut target as *mut Option<Hwnd>) as isize);
            if let Some(hwnd) = target {
                if IsZoomed(hwnd) != 0 {
                    ShowWindowAsync(hwnd, 9);
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                SetWindowPos(
                    hwnd,
                    HWND_BOTTOM,
                    0,
                    0,
                    960,
                    720,
                    SWP_NOMOVE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn ensure_meitu_maximized() {
        unsafe {
            let mut target: Option<Hwnd> = None;
            EnumWindows(enum_cb, (&mut target as *mut Option<Hwnd>) as isize);
            if let Some(hwnd) = target {
                if IsZoomed(hwnd) == 0 {
                    ShowWindowAsync(hwnd, SW_MAXIMIZE);
                }
                SetWindowPos(
                    hwnd,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

static AIRPLANE_MODE_APPLIED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static ADB_INIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ensure_airplane_mode(adb: &Path) {
    use std::sync::atomic::Ordering;
    if AIRPLANE_MODE_APPLIED.load(Ordering::Relaxed) {
        return;
    }
    let script = "cmd connectivity airplane-mode enable; \
        UID=$(dumpsys package com.mt.mtxx.mtxx | grep userId= | sed -n '1{s/.*userId=\\([0-9]*\\).*/\\1/;p;}'); \
        if [ -n \"$UID\" ]; then \
          su -c \"iptables -C OUTPUT -m owner --uid-owner $UID -j REJECT 2>/dev/null || iptables -I OUTPUT 1 -m owner --uid-owner $UID -j REJECT\"; \
        fi";
    let ok = adb_cmd(adb)
        .args(["shell", script])
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        AIRPLANE_MODE_APPLIED.store(true, Ordering::Relaxed);
    }
}

fn is_adb_device_ready(adb: &Path) -> bool {
    adb_cmd(adb)
        .args(["get-state"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "device")
}

fn ensure_adb_connected(adb: &Path) -> Result<(), String> {
    let _guard = ADB_INIT_LOCK.lock().map_err(|_| "ADB lock poisoned")?;

    if is_adb_device_ready(adb) {
        diag(&format!("ADB уже подключён ({ADB_TARGET})"));
        ensure_airplane_mode(adb);
        return Ok(());
    }

    diag(&format!(
        "ADB не готов, пробую connect {ADB_TARGET}; WSA: {}",
        wsa_running()
    ));
    let first = adb_raw(adb).args(["connect", ADB_TARGET]).output();
    diag(&format!(
        "connect #1: {:?}",
        first.as_ref().map(|out| format!(
            "exit={:?} stdout={:?} stderr={:?}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    ));
    if is_adb_device_ready(adb) {
        diag("connect #1 успешен");
        ensure_airplane_mode(adb);
        return Ok(());
    }

    let client = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("Project directory not found")?
        .join("wsa")
        .join("WsaClient")
        .join("WsaClient.exe");
    diag(&format!("Запуск WSA через {:?}", client));
    use std::os::windows::process::CommandExt;
    let launch = std::process::Command::new(client)
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/launch", "wsa://com.android.settings"])
        .spawn();
    diag(&format!(
        "WsaClient spawn: {:?}",
        launch.as_ref().map(|c| c.id())
    ));

    for attempt in 1..=25 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let out = adb_raw(adb).args(["connect", ADB_TARGET]).output();
        let ready = is_adb_device_ready(adb);
        diag(&format!(
            "connect #{}/25: ready={} {:?}",
            attempt + 1,
            ready,
            out.as_ref()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        ));
        if ready {
            ensure_airplane_mode(adb);
            let _ = adb_cmd(adb)
                .args(["shell", "am", "force-stop", "com.android.settings"])
                .status();
            diag("ADB подключён после ожидания WSA");
            return Ok(());
        }
    }

    let message = format!("Не удалось запустить WSA и подключиться к ADB ({ADB_TARGET})");
    diag(&format!("ОШИБКА: {message}; WSA запущен={}", wsa_running()));
    Err(message)
}

#[tauri::command]
pub async fn stop_meitu() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let adb = adb_path()?;
        if !is_adb_device_ready(&adb) {
            return Ok(());
        }
        let status = adb_cmd(&adb)
            .args(["shell", "am", "force-stop", "com.mt.mtxx.mtxx"])
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("Не удалось закрыть Meitu".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn shutdown_wsa() {
    use std::os::windows::process::CommandExt;
    if let Some(project) = Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
        let client = project.join("wsa").join("WsaClient").join("WsaClient.exe");
        let _ = std::process::Command::new(client)
            .creation_flags(CREATE_NO_WINDOW)
            .arg("/shutdown")
            .spawn();
    }
}

fn ensure_meitu_running(adb: &Path, small: bool) -> Result<bool, String> {
    ensure_adb_connected(adb)?;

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
            std::thread::sleep(std::time::Duration::from_millis(800));
            let _ = adb_cmd(adb)
                .args(["shell", "input", "keyevent", "4"])
                .status();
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
        ensure_airplane_mode(&adb);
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
pub fn check_bridge_status() -> Result<BridgeStatus, String> {
    let adb = adb_path()?;
    let adb_ready = is_adb_device_ready(&adb);
    let adb_connect_error = if adb_ready {
        String::new()
    } else {
        adb_raw(&adb)
            .args(["connect", ADB_TARGET])
            .output()
            .map(|out| {
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                )
                .trim()
                .to_string()
            })
            .unwrap_or_else(|e| e.to_string())
    };
    let meitu_pid = if adb_ready {
        adb_cmd(&adb)
            .args(["shell", "pidof", "com.mt.mtxx.mtxx"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .unwrap_or_default()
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
}

fn capture_rgba(adb: &Path) -> Option<(i32, i32, Vec<u8>)> {
    let out = adb_cmd(adb)
        .args(["exec-out", "screencap", "-p"])
        .output()
        .ok()?;
    if !out.status.success() || !out.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let decoder = png::Decoder::new(std::io::Cursor::new(&out.stdout));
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
    let (w, h, buf) = capture_rgba(adb)?;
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
    let windows = adb_cmd(adb)
        .args(["shell", "dumpsys", "window", "windows"])
        .output()
        .map_err(|e| format!("ADB: {e}"))?;
    if !windows.status.success() {
        return Err("Cannot read Android window bounds".into());
    }
    let dump = String::from_utf8_lossy(&windows.stdout);

    let mut main_frame: Option<[i32; 4]> = None;
    let mut main_area: i64 = 0;
    let mut dialog_frame: Option<[i32; 4]> = None;

    for section in dump.split("Window #") {
        let is_img = section
            .lines()
            .next()
            .is_some_and(|l| l.contains("com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity"));
        if !is_img || !section.contains("mViewVisibility=0x0") {
            continue;
        }
        let Some(frame) = parse_window_frame(section) else {
            continue;
        };
        let w = (frame[2] - frame[0]) as i64;
        let h = (frame[3] - frame[1]) as i64;
        let area = w * h;
        if w < 600 && h < 500 {
            dialog_frame = Some(frame);
        } else if h > 200 && area > main_area {
            main_area = area;
            main_frame = Some(frame);
        }
    }

    let main = main_frame.ok_or("Open the Meitu editor")?;
    Ok((main, dialog_frame))
}

fn get_meitu_frame(adb: &Path) -> Result<[i32; 4], String> {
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
    let status = adb_cmd(adb)
        .args(["shell", "input", "tap", &x.to_string(), &y.to_string()])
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

    let output_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("Project directory not found")?
        .join("projects")
        .join(".meitu-temp");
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
    path: String,
    params: AutoValues,
    calibration: Option<bool>,
) -> Result<MeituProcessResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut logs = Vec::new();
        let adb = adb_path()?;
        let small = calibration.unwrap_or(false);
        diag(&format!(
            "▶ open_photo_in_meitu: path={path:?} calibration={small} adb={adb:?}"
        ));

        emit_progress(&app, "Подключение к WSA и Meitu...", 10, 15);
        ensure_adb_connected(&adb)?;
        ensure_airplane_mode(&adb);
        diag("этап: ADB подключён, airplane mode применён");
        emit_progress(&app, "Проверка процесса Meitu...", 18, 12);
        if ensure_meitu_running(&adb, small)? {
            logs.push("Meitu был закрыт — выполнен автозапуск".to_string());
            diag("этап: Meitu был не запущен, выполнен автозапуск");
        } else {
            diag("этап: Meitu уже запущен");
        }

        emit_progress(&app, "Отправка фото в Android...", 25, 10);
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
        let remote_dir = "/storage/emulated/0/Pictures/Apricot";
        let remote_path = format!("{remote_dir}/{file_name}");

        let _ = adb_cmd(&adb)
            .args(["shell", &format!("rm -rf {remote_dir} && mkdir -p {remote_dir}")])
            .status();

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

        emit_progress(&app, "Открытие редактора Meitu...", 40, 8);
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

        let mut frame = None;
        for _ in 0..12 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Ok(f) = get_meitu_frame(&adb) {
                frame = Some(f);
                break;
            }
        }

        if small {
            let frame = frame.ok_or_else(|| {
                diag("ОШИБКА: границы окна Meitu не определены за 3 с");
                "Не удалось определить окно Meitu".to_string()
            })?;
            diag(&format!("этап (calibration): frame={frame:?}, готово"));
            return Ok(MeituProcessResult { processed_path: None, logs });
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
                        params,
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
    .map_err(|e| e.to_string())?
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
pub async fn save_meitu_photo() -> Result<MeituProcessResult, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut logs = Vec::new();
        let adb = adb_path()?;
        ensure_adb_connected(&adb)?;
        let frame = get_meitu_frame(&adb)?;
        let processed_path = save_meitu_photo_internal(&adb, frame, &mut logs)?;
        Ok(MeituProcessResult {
            processed_path,
            logs,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituPreview {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

#[tauri::command]
pub async fn meitu_preview() -> Result<MeituPreview, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let adb = adb_path()?;
        let frame = get_meitu_frame(&adb).map_err(|e| {
            diag(&format!("meitu_preview: ошибка границ окна: {e}"));
            e
        })?;
        let (w, h, rgba) = capture_rgba(&adb).ok_or_else(|| {
            diag("meitu_preview: capture_rgba вернул пустой результат");
            "Не удалось получить снимок Meitu".to_string()
        })?;
        if frame[0] < 0 || frame[1] < 0 || frame[2] > w || frame[3] > h {
            return Err("Окно Meitu за пределами экрана Android".into());
        }
        let image =
            image::RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or("Некорректный снимок")?;
        let width = (frame[2] - frame[0]) as u32;
        let height = (frame[3] - frame[1]) as u32;
        let crop =
            image::imageops::crop_imm(&image, frame[0] as u32, frame[1] as u32, width, height)
                .to_image();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(crop)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok(MeituPreview {
            bytes: bytes.into_inner(),
            width,
            height,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn meitu_preview_tap(x: f32, y: f32) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !x.is_finite()
            || !y.is_finite()
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return Err("Некорректные координаты".into());
        }
        let adb = adb_path()?;
        let frame = get_meitu_frame(&adb)?;
        adb_tap_rel(&adb, frame, x, y)?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituMacroStep {
    x: f32,
    y: f32,
    delay_ms: u64,
}

#[tauri::command]
pub async fn replay_meitu_macro(
    steps: Vec<MeituMacroStep>,
    width: i32,
    height: i32,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if steps.is_empty() || steps.len() > 200 {
            return Err("Макрос должен содержать от 1 до 200 шагов".into());
        }
        let adb = adb_path()?;
        for step in steps {
            if !step.x.is_finite()
                || !step.y.is_finite()
                || !(0.0..=1.0).contains(&step.x)
                || !(0.0..=1.0).contains(&step.y)
                || step.delay_ms > 30000
            {
                return Err("Некорректный шаг макроса".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(step.delay_ms));
            let frame = get_meitu_frame(&adb)?;
            if frame[2] - frame[0] != width || frame[3] - frame[1] != height {
                return Err("Размер окна Meitu изменился: повторите настройку макроса".into());
            }
            adb_tap_rel(&adb, frame, step.x, step.y)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
