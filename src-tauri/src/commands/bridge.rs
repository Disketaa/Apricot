#[tauri::command]
pub fn check_bridge_status() -> Result<bool, String> {
    Ok(false)
}

#[tauri::command]
pub async fn capture_meitu_preview() -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(|| {
        use std::os::windows::process::CommandExt;
        let adb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent().ok_or("Project directory not found")?
            .join("platform-tools").join("adb.exe");
        let windows = std::process::Command::new(&adb)
            .creation_flags(0x08000000)
            .args(["-s", "127.0.0.1:58526", "shell", "dumpsys", "window", "windows"])
            .output().map_err(|e| format!("ADB: {e}"))?;
        if !windows.status.success() { return Err("Cannot read Android window bounds".into()); }
        let dump = String::from_utf8_lossy(&windows.stdout);
        let section = dump.split("Window #").find(|s| s.lines().next().is_some_and(|l| l.contains("com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity")))
            .ok_or("Open the Meitu editor")?;
        if !section.contains("mViewVisibility=0x0") { return Err("Meitu editor is not visible".into()); }
        let bounds = section.split("mBounds=Rect(").nth(1).and_then(|s| s.split(')').next()).ok_or("Cannot find Meitu bounds")?;
        let values: Vec<i32> = bounds.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|s| !s.is_empty() && *s != "-").map(str::parse).collect::<Result<_, _>>().map_err(|_| "Invalid Meitu bounds")?;
        if values.len() != 4 || values[0] < 0 || values[1] < 0 || values[2] <= values[0] || values[3] <= values[1] + 284 { return Err("Unsupported Meitu window bounds".into()); }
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
