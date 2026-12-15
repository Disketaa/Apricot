#[cfg(target_os = "windows")]
mod win32_window {
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Bool = i32;

    const SW_MAXIMIZE: i32 = 3;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            lpEnumFunc: unsafe extern "system" fn(Hwnd, isize) -> Bool,
            lParam: isize,
        ) -> Bool;
        fn IsWindowVisible(hWnd: Hwnd) -> Bool;
        fn IsZoomed(hWnd: Hwnd) -> Bool;
        fn ShowWindowAsync(hWnd: Hwnd, nCmdShow: i32) -> Bool;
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

    pub fn ensure_meitu_maximized() {
        unsafe {
            let mut target: Option<Hwnd> = None;
            EnumWindows(enum_cb, (&mut target as *mut Option<Hwnd>) as isize);
            if let Some(hwnd) = target {
                if IsZoomed(hwnd) == 0 {
                    ShowWindowAsync(hwnd, SW_MAXIMIZE);
                }
            }
        }
    }
}

static AIRPLANE_MODE_APPLIED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn ensure_airplane_mode(adb: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    use std::sync::atomic::Ordering;
    if AIRPLANE_MODE_APPLIED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(status) = std::process::Command::new(adb)
        .creation_flags(0x08000000)
        .args(["-s", "127.0.0.1:58526", "shell", "cmd", "connectivity", "airplane-mode", "enable"])
        .status()
    {
        if status.success() {
            AIRPLANE_MODE_APPLIED.store(true, Ordering::Relaxed);
        }
    }
}

#[tauri::command]
pub fn check_bridge_status() -> Result<bool, String> {
    Ok(false)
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

fn inspect_meitu_windows(adb: &std::path::Path) -> Result<([i32; 4], Option<[i32; 4]>), String> {
    use std::os::windows::process::CommandExt;
    let windows = std::process::Command::new(adb)
        .creation_flags(0x08000000)
        .args(["-s", "127.0.0.1:58526", "shell", "dumpsys", "window", "windows"])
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

fn get_meitu_frame(adb: &std::path::Path) -> Result<[i32; 4], String> {
    let (main, _) = inspect_meitu_windows(adb)?;
    Ok(main)
}

fn dismiss_unsaved_dialog_if_present(adb: &std::path::Path) -> bool {
    if let Ok((_, Some(dialog))) = inspect_meitu_windows(adb) {
        if adb_tap_rel(adb, dialog, 0.28, 0.80).is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(250));
            return true;
        }
    }
    false
}

fn capture_rgba(adb: &std::path::Path) -> Option<(i32, i32, Vec<u8>)> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(adb)
        .creation_flags(0x08000000)
        .args(["-s", "127.0.0.1:58526", "exec-out", "screencap", "-p"])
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

fn find_retouch_button_center(
    adb: &std::path::Path,
    frame: [i32; 4],
) -> Option<(i32, i32)> {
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
            if idx + 2 < buf.len() {
                let r = buf[idx];
                let g = buf[idx + 1];
                let b = buf[idx + 2];
                if r > 150 && g < 60 && b < 60 {
                    sum_x += x as i64;
                    sum_y += y as i64;
                    count += 1;
                }
            }
        }
    }
    if count >= 15 {
        Some(((sum_x / count) as i32, (sum_y / count) as i32))
    } else {
        None
    }
}

fn is_auto_slider_visible(adb: &std::path::Path, frame: [i32; 4]) -> bool {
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

fn sample_center_patch(adb: &std::path::Path, frame: [i32; 4]) -> Option<Vec<u8>> {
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

fn wait_for_spinner_gone(adb: &std::path::Path, frame: [i32; 4]) {
    let mut prev = sample_center_patch(adb, frame);
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let curr = sample_center_patch(adb, frame);
        if let (Some(p), Some(c)) = (&prev, &curr) {
            let diff: usize = p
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

#[allow(dead_code)]
fn save_debug_screenshot(
    adb: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    mark: Option<(i32, i32)>,
) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let _ = std::fs::create_dir_all(dir);
    let out = std::process::Command::new(adb)
        .creation_flags(0x08000000)
        .args(["-s", "127.0.0.1:58526", "exec-out", "screencap", "-p"])
        .output()
        .ok()?;
    if !out.status.success() || !out.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }

    let file_path = dir.join(format!("{name}.png"));

    if let Some((mx, my)) = mark {
        let decoder = png::Decoder::new(std::io::Cursor::new(&out.stdout));
        if let Ok(mut reader) = decoder.read_info() {
            let mut buf = vec![0; reader.output_buffer_size()?];
            if let Ok(info) = reader.next_frame(&mut buf) {
                let bpp = match info.color_type {
                    png::ColorType::Rgba => 4,
                    png::ColorType::Rgb => 3,
                    _ => 0,
                };
                if bpp >= 3 {
                    let w = info.width as i32;
                    let h = info.height as i32;
                    let mut set_px = |px: i32, py: i32| {
                        if px >= 0 && px < w && py >= 0 && py < h {
                            let idx = ((py * w + px) as usize) * bpp;
                            if idx + 2 < buf.len() {
                                buf[idx] = 0;
                                buf[idx + 1] = 255;
                                buf[idx + 2] = 0;
                                if bpp == 4 {
                                    buf[idx + 3] = 255;
                                }
                            }
                        }
                    };
                    for d in -24..=24 {
                        for t in -1..=1 {
                            set_px(mx + d, my + t);
                            set_px(mx + t, my + d);
                        }
                    }
                    let mut encoded = Vec::new();
                    let ok = {
                        let mut encoder = png::Encoder::new(&mut encoded, info.width, info.height);
                        encoder.set_color(info.color_type);
                        encoder.set_depth(info.bit_depth);
                        match encoder.write_header() {
                            Ok(mut writer) => writer.write_image_data(&buf[..info.buffer_size()]).is_ok(),
                            Err(_) => false,
                        }
                    };
                    if ok {
                        std::fs::write(&file_path, &encoded).ok()?;
                        return Some(file_path.to_string_lossy().to_string());
                    }
                }
            }
        }
    }

    std::fs::write(&file_path, &out.stdout).ok()?;
    Some(file_path.to_string_lossy().to_string())
}

fn adb_tap_rel(
    adb: &std::path::Path,
    frame: [i32; 4],
    rx: f32,
    ry: f32,
) -> Result<(i32, i32), String> {
    use std::os::windows::process::CommandExt;
    let w = (frame[2] - frame[0]) as f32;
    let h = (frame[3] - frame[1]) as f32;
    let x = frame[0] + (w * rx).round() as i32;
    let y = frame[1] + (h * ry).round() as i32;
    let status = std::process::Command::new(adb)
        .creation_flags(0x08000000)
        .args([
            "-s",
            "127.0.0.1:58526",
            "shell",
            "input",
            "tap",
            &x.to_string(),
            &y.to_string(),
        ])
        .status()
        .map_err(|e| format!("ADB tap: {e}"))?;
    if !status.success() {
        return Err("ADB tap failed".into());
    }
    Ok((x, y))
}

fn rel_pt(frame: [i32; 4], rx: f32, ry: f32) -> (i32, i32) {
    let w = (frame[2] - frame[0]) as f32;
    let h = (frame[3] - frame[1]) as f32;
    (
        frame[0] + (w * rx).round() as i32,
        frame[1] + (h * ry).round() as i32,
    )
}

fn slider_pt(frame: [i32; 4], value: i32) -> (i32, i32) {
    let clamped = value.clamp(0, 100) as f32;
    let rx = 0.0078 + 0.9840 * (clamped / 100.0);
    rel_pt(frame, rx, 0.8094)
}

fn apply_auto_values(
    adb: &std::path::Path,
    frame: [i32; 4],
    face: i32,
    looks: i32,
    concealer: i32,
    texture: i32,
    filter: i32,
    _log_dir: Option<&std::path::Path>,
    logs: &mut Vec<String>,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let tab_y = 0.8415;

    let face_tab = rel_pt(frame, 0.0578, tab_y);
    let face_sl = slider_pt(frame, face);
    let looks_tab = rel_pt(frame, 0.2625, tab_y);
    let looks_sl = slider_pt(frame, looks);
    let tex_tab = rel_pt(frame, 0.3672, tab_y);
    let con_sl = slider_pt(frame, concealer);
    let tex_sub = rel_pt(frame, 0.3880, tab_y);
    let tex_sl = slider_pt(frame, texture);
    let flt_tab = rel_pt(frame, 0.4734, tab_y);
    let flt_sl = slider_pt(frame, filter);

    let pts = [
        face_tab, face_sl, looks_tab, looks_sl, tex_tab, con_sl, tex_sub, tex_sl, flt_tab, flt_sl,
    ];
    let script = pts
        .iter()
        .map(|(x, y)| format!("input tap {x} {y}"))
        .collect::<Vec<_>>()
        .join(" && sleep 0.14 && ");

    let status = std::process::Command::new(adb)
        .creation_flags(0x08000000)
        .args(["-s", "127.0.0.1:58526", "shell", &script])
        .status()
        .map_err(|e| format!("ADB batch tap: {e}"))?;
    if !status.success() {
        return Err("ADB batch tap failed".into());
    }

    logs.push(format!(
        "Лицо: {face}%, Образы: {looks}%, Консилер: {concealer}%, Текстура: {texture}%, Фильтры: {filter}%"
    ));
    Ok(())
}

#[tauri::command]
pub async fn capture_meitu_preview() -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(|| {
        use std::os::windows::process::CommandExt;

        #[cfg(target_os = "windows")]
        win32_window::ensure_meitu_maximized();

        let adb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent().ok_or("Project directory not found")?
            .join("platform-tools").join("adb.exe");
        ensure_airplane_mode(&adb);
        dismiss_unsaved_dialog_if_present(&adb);
        let values = get_meitu_frame(&adb)?;
        let result = std::process::Command::new(adb)
            .creation_flags(0x08000000)
            .args(["-s", "127.0.0.1:58526", "exec-out", "screencap", "-p"])
            .output().map_err(|e| format!("ADB: {e}"))?;
        if !result.status.success() || !result.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(format!("Screenshot failed: {}", String::from_utf8_lossy(&result.stderr)));
        }
        let mut frame = Vec::with_capacity(16 + result.stdout.len());
        for value in values { frame.extend_from_slice(&value.to_le_bytes()); }
        frame.extend_from_slice(&result.stdout);
        Ok(tauri::ipc::Response::new(frame))
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn open_photo_in_meitu(
    path: String,
    _retouch_rx: Option<f32>,
    _retouch_ry: Option<f32>,
) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use std::os::windows::process::CommandExt;
        let mut logs = Vec::new();

        let adb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("Project directory not found")?
            .join("platform-tools")
            .join("adb.exe");
        ensure_airplane_mode(&adb);
        logs.push("ADB готов, режим в самолёте проверен".to_string());

        let src_path = std::path::Path::new(&path);
        let ext = src_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg");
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

        let _ = std::process::Command::new(&adb)
            .creation_flags(0x08000000)
            .args([
                "-s",
                "127.0.0.1:58526",
                "shell",
                &format!("rm -rf {remote_dir} && mkdir -p {remote_dir}"),
            ])
            .status();

        let push = std::process::Command::new(&adb)
            .creation_flags(0x08000000)
            .args(["-s", "127.0.0.1:58526", "push", &path, &remote_path])
            .output()
            .map_err(|e| format!("ADB push: {e}"))?;
        if !push.status.success() {
            return Err(format!(
                "ADB push failed: {}",
                String::from_utf8_lossy(&push.stderr)
            ));
        }
        logs.push(format!("Файл отправлен в Android: {remote_path}"));

        let scan = std::process::Command::new(&adb)
            .creation_flags(0x08000000)
            .args([
                "-s",
                "127.0.0.1:58526",
                "shell",
                &format!(
                    "content call --uri content://media/external --method scan_file --arg {remote_path}"
                ),
            ])
            .output()
            .map_err(|e| format!("ADB scan: {e}"))?;
        logs.push(format!(
            "MediaStore scan_file: {}",
            String::from_utf8_lossy(&scan.stdout).trim()
        ));

        let mut media_id: Option<String> = None;
        for _ in 0..8 {
            let query = std::process::Command::new(&adb)
                .creation_flags(0x08000000)
                .args([
                    "-s",
                    "127.0.0.1:58526",
                    "shell",
                    "content query --uri content://media/external/images/media --projection _id:_display_name",
                ])
                .output();
            if let Ok(out) = query {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if line.contains(&file_name) {
                        if let Some(id_part) = line.split("_id=").nth(1) {
                            let id: String = id_part
                                .chars()
                                .take_while(|c| c.is_ascii_digit())
                                .collect();
                            if !id.is_empty() {
                                media_id = Some(id);
                                break;
                            }
                        }
                    }
                }
            }
            if media_id.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }

        if let Some(id) = media_id {
            let content_uri = format!("content://media/external/images/media/{id}");
            logs.push(format!("Найден MediaStore URI: {content_uri}"));

            let start = std::process::Command::new(&adb)
                .creation_flags(0x08000000)
                .args([
                    "-s",
                    "127.0.0.1:58526",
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
                    "--activity-clear-top",
                ])
                .output()
                .map_err(|e| format!("ADB start: {e}"))?;
            if !start.status.success() {
                return Err(format!(
                    "Failed to open photo in Meitu: {}",
                    String::from_utf8_lossy(&start.stderr)
                ));
            }
            logs.push("IMGMainActivity запущена с фото".to_string());
        } else {
            return Err("Photo was pushed, but MediaStore did not index it in time".into());
        }

        #[cfg(target_os = "windows")]
        win32_window::ensure_meitu_maximized();

        let mut frame = None;
        for _ in 0..12 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Ok(f) = get_meitu_frame(&adb) {
                frame = Some(f);
                break;
            }
        }

        if let Some(frame) = frame {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let log_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .ok_or("Project directory not found")?
                .join("logs")
                .join(format!("session_{ts}"));
            logs.push(format!("Окно Meitu: {:?}", frame));

            // Адаптивно ждём, пока прогрузится фото и появится красная кнопка «Ретушь»
            let mut retouch_pt = None;
            for _ in 0..16 {
                if dismiss_unsaved_dialog_if_present(&adb) {
                    logs.push("Диалог несохранённых фото: нажата «Отмена»".to_string());
                }
                if let Some(pt) = find_retouch_button_center(&adb, frame) {
                    retouch_pt = Some(pt);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }

            if let Some((rx, ry)) = retouch_pt {
                if let Some(p) = save_debug_screenshot(&adb, &log_dir, &format!("01_before_retouch_{rx}_{ry}"), Some((rx, ry))) {
                    logs.push(format!("Скрин 01: {p}"));
                }
                let status = std::process::Command::new(&adb)
                    .creation_flags(0x08000000)
                    .args([
                        "-s",
                        "127.0.0.1:58526",
                        "shell",
                        "input",
                        "tap",
                        &rx.to_string(),
                        &ry.to_string(),
                    ])
                    .status()
                    .map_err(|e| format!("ADB tap: {e}"))?;
                if !status.success() {
                    return Err("ADB retouch tap failed".into());
                }
                logs.push(format!("Клик: Ретушь ({rx}, {ry})"));
            } else {
                if let Some(p) = save_debug_screenshot(&adb, &log_dir, "01_retouch_not_found", None) {
                    logs.push(format!("Скрин 01: {p}"));
                }
                logs.push("Кнопка «Ретушь» не найдена по пикселям".to_string());
            }

            std::thread::sleep(std::time::Duration::from_millis(1200));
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

            if let Some(p) = save_debug_screenshot(&adb, &log_dir, "02_after_auto", None) {
                logs.push(format!("Скрин 02: {p}"));
            }

            if auto_ready {
                wait_for_spinner_gone(&adb, frame);
                apply_auto_values(&adb, frame, 100, 50, 100, 100, 50, None, &mut logs)?;
                if let Some(p) = save_debug_screenshot(&adb, &log_dir, "03_done", None) {
                    logs.push(format!("Скрин 03: {p}"));
                }
            } else {
                logs.push("Панель «Авто» не определилась — настройка ползунков пропущена".to_string());
            }
        }

        Ok(logs)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn apply_meitu_auto(
    face: i32,
    looks: i32,
    concealer: i32,
    texture: i32,
    filter: i32,
) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut logs = Vec::new();
        let adb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("Project directory not found")?
            .join("platform-tools")
            .join("adb.exe");
        let frame = get_meitu_frame(&adb)?;
        apply_auto_values(&adb, frame, face, looks, concealer, texture, filter, None, &mut logs)?;
        Ok(logs)
    })
    .await
    .map_err(|e| e.to_string())?
}
