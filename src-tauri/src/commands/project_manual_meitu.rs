use super::*;
use crate::commands::projects;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectManualMeituRequest {
    session_id: String,
    project_id: String,
    photo_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct NativeEditor {
    boot: String,
    window: String,
    task: u32,
}

struct ManualSession {
    request: ProjectManualMeituRequest,
    source: PathBuf,
    editor: NativeEditor,
    input: String,
    save_started: bool,
    before_exports: Vec<String>,
    staged_export: Option<String>,
    // Holding this existing OS file lease keeps the Android animation queue
    // and other Apricot manual editors out until this session is released.
    _animation_lease: File,
}

static SESSION: Mutex<Option<ManualSession>> = Mutex::new(None);

fn session_slot() -> Result<MutexGuard<'static, Option<ManualSession>>, String> {
    SESSION.lock().map_err(|error| error.to_string())
}

pub(super) fn ensure_idle() -> Result<(), String> {
    if session_slot()?.is_some() {
        return Err("Meitu: закройте ручной редактор проекта перед продолжением.".into());
    }
    Ok(())
}

fn same_session(active: &ManualSession, request: &ProjectManualMeituRequest) -> bool {
    &active.request == request
}

fn needs_android_save(staged_export: Option<&str>, save_started: bool) -> Result<bool, String> {
    match (staged_export, save_started) {
        (Some(_), _) => Ok(false),
        (None, false) => Ok(true),
        (None, true) => Err(
            "Исход сохранения не подтверждён. Повторный экспорт заблокирован; закройте сеанс."
                .into(),
        ),
    }
}

fn valid_session_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn boot_id(adb: &Path) -> Result<String, String> {
    let output = run_command(
        adb_cmd(adb).args(["shell", "cat", "/proc/sys/kernel/random/boot_id"]),
        Duration::from_secs(3),
    );
    let boot = output.stdout.trim();
    if output.success && valid_session_id(boot) {
        Ok(boot.to_owned())
    } else {
        Err("Meitu: Android недоступен или его сеанс нельзя подтвердить.".into())
    }
}

fn live_editor(state: &CalibrationWindowState, boot: String) -> Option<NativeEditor> {
    if state.editor_exiting
        || !state.editor_surface
        || state.editor_frame.is_none()
        || matches!(
            state.state,
            EditorState::EditorMissing | EditorState::EditorInitializing
        )
    {
        return None;
    }
    Some(NativeEditor {
        boot,
        window: state.editor_window.clone()?,
        task: state.editor_root_task?,
    })
}

fn wait_for_native_storage(adb: &Path) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    wait_for_project_android_boot_until(adb, deadline, &|| false)?;
    let script = "if test -d /storage/emulated/0/Pictures/Apricot; then test -w /storage/emulated/0/Pictures/Apricot; elif test -d /storage/emulated/0/Pictures; then test -w /storage/emulated/0/Pictures; else test -d /storage/emulated/0 && test -w /storage/emulated/0; fi";
    loop {
        let remaining = check_runtime_recovery_budget(deadline, &|| false)?;
        let result = run_command(
            adb_cmd(adb).args(["shell", script]),
            remaining.min(Duration::from_secs(3)),
        );
        if result.success {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(
                "Meitu: хранилище Android ещё недоступно для записи. Повторите после запуска WSA."
                    .into(),
            );
        }
        sleep_recovery_poll(remaining.min(Duration::from_millis(500)), &|| false);
    }
}
fn inspect_default_editor(adb: &Path) -> Result<(CalibrationWindowState, String), String> {
    if worker::index() != 0 || worker::user() != 0 || worker::project_mode() {
        return Err("Meitu: ручной редактор доступен только на основном экране.".into());
    }
    let boot = boot_id(adb)?;
    let result = run_command(
        adb_cmd(adb).args(["shell", "dumpsys", "window", "windows"]),
        Duration::from_secs(3),
    );
    if !result.success {
        return Err(describe_result(&result));
    }
    let state = calibration_window_from_dump(&result.stdout, 0, 0, false);
    Ok((state, boot))
}

pub(super) struct NativeExport {
    adb: PathBuf,
    jar: String,
    hierarchy: Option<std::sync::Arc<crate::commands::meitu_hierarchy::HierarchySession>>,
    pub(super) screen: [i32; 4],
    pub(super) save_dispatched: std::cell::Cell<bool>,
}

fn native_screen_size(output: &str) -> Option<[i32; 4]> {
    let parse = |prefix: &str| {
        let size = output
            .lines()
            .find_map(|line| line.trim().strip_prefix(prefix))?;
        let (width, height) = size.trim().split_once('x')?;
        let width: i32 = width.parse().ok()?;
        let height: i32 = height.parse().ok()?;
        (width > 0 && height > 0).then_some([0, 0, width, height])
    };
    if output
        .lines()
        .any(|line| line.trim().starts_with("Override size:"))
    {
        parse("Override size:")
    } else {
        parse("Physical size:")
    }
}

impl NativeExport {
    fn start(adb: &Path, session: &str) -> Result<Self, String> {
        let size = run_command(
            adb_cmd(adb).args(["shell", "wm", "size"]),
            Duration::from_secs(3),
        );
        if !size.success {
            return Err(describe_result(&size));
        }
        let screen =
            native_screen_size(&size.stdout).ok_or("Cannot read native Meitu display size")?;
        let jar = format!("/data/local/tmp/apricot-manual-{session}.jar");
        let local = std::env::temp_dir().join(format!("apricot-manual-{session}.jar"));
        std::fs::write(
            &local,
            include_bytes!("../../resources/scrcpy/apricot-ui.jar"),
        )
        .map_err(|error| error.to_string())?;
        let mut export = Self {
            adb: adb.to_owned(),
            jar,
            hierarchy: None,
            screen,
            save_dispatched: std::cell::Cell::new(false),
        };
        let pushed = run_command(
            adb_cmd(adb).arg("push").arg(&local).arg(&export.jar),
            Duration::from_secs(8),
        );
        let _ = std::fs::remove_file(local);
        if !pushed.success {
            return Err(describe_result(&pushed));
        }
        export.hierarchy = Some(crate::commands::meitu_hierarchy::HierarchySession::start(
            adb,
            export.jar.clone(),
            0,
            0,
            0,
        )?);
        Ok(export)
    }

    pub(super) fn frame(&self) -> Result<[i32; 4], String> {
        let (state, _) = inspect_default_editor(&self.adb)?;
        if state.blocking_dialog.is_some() {
            return Err("Meitu editor is blocked by a dialog".into());
        }
        state
            .editor_frame
            .ok_or_else(|| "No native Meitu editor frame".into())
    }

    pub(super) fn hierarchy(&self, timeout: Duration) -> Result<String, String> {
        let started = Instant::now();
        self.hierarchy
            .as_ref()
            .ok_or("Native hierarchy helper unavailable")?
            .dump(started, started + timeout, false)
            .map_err(|error| error.to_string())
    }

    pub(super) fn tap(&self, x: i32, y: i32) -> Result<(), String> {
        if !(self.screen[0]..self.screen[2]).contains(&x)
            || !(self.screen[1]..self.screen[3]).contains(&y)
        {
            return Err("Native Meitu tap outside default display".into());
        }
        run_meitu_input(
            &self.adb,
            0,
            &["tap", &x.to_string(), &y.to_string()],
            Duration::from_secs(3),
        )
    }
}

impl Drop for NativeExport {
    fn drop(&mut self) {
        if let Some(hierarchy) = self.hierarchy.take() {
            hierarchy.close();
        }
        if let Err(error) = remove_android_file(&self.adb, &self.jar) {
            diag(&format!("manual hierarchy cleanup pending: {error}"));
        }
    }
}
fn owns_task(state: &CalibrationWindowState, boot: &str, expected: &NativeEditor) -> bool {
    boot == expected.boot
        && state.editor_window.as_deref() == Some(expected.window.as_str())
        && state.editor_root_task == Some(expected.task)
        && !state.editor_exiting
}

fn still_owns_task(adb: &Path, expected: &NativeEditor) -> Result<(), String> {
    let (state, boot) = inspect_default_editor(adb)?;
    if owns_task(&state, &boot, expected) {
        Ok(())
    } else {
        Err("Meitu: исходный редактор больше не принадлежит этой фотографии.".into())
    }
}

// Verify the exact newly indexed path and package owner before accepting a native
// user Save. A missing or ambiguous MediaStore response is not proof.
pub(super) fn native_export_owned(adb: &Path, remote: &str) -> Result<bool, String> {
    let relative = remote
        .strip_prefix("/sdcard/")
        .ok_or("Native export outside owner storage")?;
    let canonical = format!("/storage/emulated/0/{relative}");
    let predicate = worker::quote(&format!(
        "_data = '{}' AND owner_package_name = 'com.mt.mtxx.mtxx'",
        canonical.replace('\'', "''")
    ));
    let script = format!(
        "content query --user 0 --uri content://media/external/images/media --projection _id:_data --where {predicate}"
    );
    let result = run_command(
        adb_cmd(adb).args(["shell", &script]),
        Duration::from_secs(3),
    );
    let output = cleanup_media_inventory(&result)?;
    let mut rows = output
        .lines()
        .filter_map(storage_hygiene::media_inventory_row);
    Ok(rows.next().is_some_and(|(_, _, path)| path == canonical) && rows.next().is_none())
}
fn current_editor(adb: &Path) -> Result<Option<NativeEditor>, String> {
    let (state, boot) = inspect_default_editor(adb)?;
    Ok(live_editor(&state, boot))
}

fn still_owns_editor(adb: &Path, expected: &NativeEditor) -> Result<(), String> {
    if current_editor(adb)?.as_ref() == Some(expected) {
        Ok(())
    } else {
        Err(
            "Meitu: этот редактор уже закрыт или заменён другим. Фото проекта не изменилось."
                .into(),
        )
    }
}

fn cleanup_input(adb: &Path, path: &str) {
    match remove_android_file_media_aware(adb, path) {
        Ok(()) => {
            if let Ok(mut batch) = project_batch().lock() {
                batch.inputs.retain(|input| input != path);
            }
        }
        Err(error) => diag(&format!(
            "manual project staged input retained for cleanup: {error}"
        )),
    }
}

fn close_owned_editor(adb: &Path, active: &ManualSession) -> Result<(), String> {
    // When WSA is offline or was replaced, release the feature's lease but
    // don't touch a possibly different editor. The existing journal has the
    // owned input cleanup duty for later; no project metadata is edited.
    let Ok((state, boot)) = inspect_default_editor(adb) else {
        return Ok(());
    };
    if boot != active.editor.boot {
        return Ok(());
    }
    if owns_task(&state, &boot, &active.editor) {
        force_stop_meitu_for_user(adb, 0)?;
    } else if state.editor_window.as_deref() == Some(active.editor.window.as_str())
        || meitu_visible_on_default_display(adb)?
    {
        // Don't delete a staged input while another native activity may use it.
        return Ok(());
    }
    cleanup_input(adb, &active.input);
    Ok(())
}

#[tauri::command]
pub async fn get_project_manual_meitu_session() -> Result<Option<ProjectManualMeituRequest>, String>
{
    tauri::async_runtime::spawn_blocking(move || {
        Ok(session_slot()?
            .as_ref()
            .map(|session| session.request.clone()))
    })
    .await
    .map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn open_project_manual_meitu(
    app: tauri::AppHandle,
    request: ProjectManualMeituRequest,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !valid_session_id(&request.session_id) {
            return Err("Meitu: неверный номер ручного сеанса.".into());
        }
        let _operation = MEITU_OPERATION
            .try_lock()
            .map_err(|_| "Meitu: другая операция ещё выполняется.")?;
        let _system = lock_system_operation(true)?;
        android_animations::ensure_no_queue()?;
        ensure_idle()?;
        if meitu_live_capture::manual_session_active()? {
            return Err("Meitu: сначала закройте другое окно записи или предпросмотра.".into());
        }

        let adb = adb_path()?;
        ensure_adb_connected(&adb)?;
        wait_for_native_storage(&adb)?;
        let lease = android_animations::manual(&app, &adb)?;
        let (before, boot) = inspect_default_editor(&adb)?;
        if live_editor(&before, boot.clone()).is_some() {
            return Err("Meitu: сначала закройте уже открытый редактор.".into());
        }
        let (source, pin) = projects::pin_project_current(&request.project_id, &request.photo_id)?;
        let input = photo_prefetch::prepare_foreground(&adb, &source, false, true)?;
        drop(pin);
        let before_exports = recent_meitu_exports(&adb)?;
        let launched = run_command(
            adb_cmd(&adb).args([
                "shell",
                "am",
                "start",
                "--user",
                "0",
                "--display",
                "0",
                "-a",
                "android.intent.action.EDIT",
                "-n",
                "com.mt.mtxx.mtxx/com.meitu.mtxx.img.IMGMainActivity",
                "-d",
                &input.uri,
                "-t",
                "image/*",
                "-f",
                LEGACY_EDIT_FLAGS,
            ]),
            Duration::from_secs(8),
        );
        if !launched.success
            || edit_start_reported_warning_or_error(&launched.stdout)
            || edit_start_reported_warning_or_error(&launched.stderr)
        {
            return Err(format!(
                "Не удалось открыть Meitu: {}",
                describe_result(&launched)
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let (state, current_boot) = inspect_default_editor(&adb)?;
            if boot != current_boot {
                return Err("Meitu: Android перезапустился во время открытия фото.".into());
            }
            if state.blocking_dialog.is_none()
                && let Some(editor) = live_editor(&state, current_boot)
                && before.editor_window.as_deref() != Some(editor.window.as_str())
            {
                *session_slot()? = Some(ManualSession {
                    request,
                    source,
                    editor,
                    input: input.path,
                    save_started: false,
                    before_exports,
                    staged_export: None,
                    _animation_lease: lease,
                });
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err("Meitu не подтвердил открытие редактора. Фото проекта не изменилось.".into())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn project_manual_meitu_is_open(
    request: ProjectManualMeituRequest,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _system = lock_system_operation(false)?;
        let slot = session_slot()?;
        let Some(active) = slot
            .as_ref()
            .filter(|active| same_session(active, &request))
        else {
            return Ok(false);
        };
        // A staged export can still be imported after the native window closes.
        if active.staged_export.is_some() {
            return Ok(true);
        }
        let adb = adb_path()?;
        let (state, boot) = inspect_default_editor(&adb)?;
        // A temporary loss of visibility is not the same as closing Meitu.
        if boot != active.editor.boot {
            return Ok(false);
        }
        if state.editor_window.as_deref() == Some(active.editor.window.as_str())
            && state.editor_root_task == Some(active.editor.task)
            && !state.editor_exiting
        {
            return Ok(true);
        }
        meitu_visible_on_default_display(&adb)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn close_project_manual_meitu(request: ProjectManualMeituRequest) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = MEITU_OPERATION
            .try_lock()
            .map_err(|_| "Meitu: другая операция ещё выполняется.")?;
        let _system = lock_system_operation(true)?;
        let mut slot = session_slot()?;
        if let Some(active) = slot
            .as_ref()
            .filter(|active| same_session(active, &request))
        {
            if let Ok(adb) = adb_path()
                && let Err(error) = close_owned_editor(&adb, active)
            {
                diag(&format!(
                    "manual project editor could not be closed: {error}"
                ));
            }
            slot.take();
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn save_project_manual_meitu(
    request: ProjectManualMeituRequest,
    import_only: Option<bool>,
) -> Result<Option<projects::ProjectData>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = MEITU_OPERATION
            .try_lock()
            .map_err(|_| "Meitu: другая операция ещё выполняется.")?;
        let _system = lock_system_operation(true)?;
        android_animations::ensure_no_queue()?;
        let mut slot = session_slot()?;
        let active = slot
            .as_mut()
            .filter(|active| same_session(active, &request))
            .ok_or("Meitu: ручной сеанс больше не активен.")?;
        let (current, pin) = projects::pin_project_current(&request.project_id, &request.photo_id)?;
        if current != active.source {
            return Err(
                "Фото проекта изменилось после открытия. Закройте редактор и откройте его заново."
                    .into(),
            );
        }
        drop(pin);

        let adb = adb_path()?;
        if active.staged_export.is_none() {
            let import_only = import_only.unwrap_or(false);
            let candidate = project_export_candidate(
                &active.before_exports, recent_meitu_exports(&adb)?, &worker::storage(), None,
            )?;
            if let Some(candidate) = candidate {
                let remote = candidate.splitn(3, '|').nth(2).ok_or("Invalid native export candidate")?;
                if !native_export_owned(&adb, remote)? {
                    return Err("Meitu: фото ещё не зарегистрировано в MediaStore. Подождите и повторите.".into());
                }
                still_owns_task(&adb, &active.editor)?;
                let verify_task = || still_owns_task(&adb, &active.editor);
                active.staged_export = Some(export_scenario_photo(
                    &adb, &mut Vec::new(), false, None, Some(&verify_task), None, Some(&active.before_exports),
                )?);
            } else if import_only {
                return Ok(None);
            } else if needs_android_save(active.staged_export.as_deref(), active.save_started)? {
                still_owns_task(&adb, &active.editor)?;
                if current_editor(&adb)?.as_ref() != Some(&active.editor) {
                    return Err("Meitu: редактор скрыт. Откройте его окно и нажмите быстрое сохранение; Apricot импортирует результат автоматически.".into());
                }
                let native = NativeExport::start(&adb, &active.request.session_id)?;
                let verify_editor = || still_owns_editor(&adb, &active.editor);
                let result = export_scenario_photo(
                    &adb, &mut Vec::new(), false, None, Some(&verify_editor), Some(&native), None,
                );
                active.save_started |= native.save_dispatched.get();
                active.staged_export = Some(result?);
            }
        }
        let output = active
            .staged_export
            .clone()
            .ok_or("Meitu: экспорт отсутствует.")?;
        let project = projects::save_project_result_from_current(
            request.project_id,
            request.photo_id,
            output,
            active.source.clone(),
        )?;
        if let Err(error) = close_owned_editor(&adb, active) {
            diag(&format!(
                "manual project result saved, editor cleanup pending: {error}"
            ));
        }
        slot.take();
        Ok(Some(project))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_project_native_size_uses_override_and_rejects_invalid() {
        assert_eq!(
            native_screen_size("Physical size: 2560x1440\nOverride size: 1280x720"),
            Some([0, 0, 1280, 720])
        );
        assert_eq!(
            native_screen_size("Physical size: 2560x1440"),
            Some([0, 0, 2560, 1440])
        );
        assert_eq!(
            native_screen_size("Physical size: 2560x1440\nOverride size: invalid"),
            None
        );
    }

    #[test]
    fn manual_project_never_repeats_uncertain_or_staged_save() {
        assert_eq!(needs_android_save(None, false), Ok(true));
        assert_eq!(needs_android_save(Some("staged.jpg"), true), Ok(false));
        assert!(needs_android_save(None, true).is_err());
    }

    #[test]
    fn manual_project_session_token_is_exact() {
        assert!(valid_session_id("00112233-4455-6677-8899-aabbccddeeff"));
        assert!(!valid_session_id("00112233-4455-6677-8899-aabbccddeefg"));
        assert!(!valid_session_id("00112233445566778899aabbccddeeff"));
    }

    #[test]
    fn manual_project_native_identity_includes_boot_window_and_task() {
        let owner = NativeEditor {
            boot: "boot".into(),
            window: "window".into(),
            task: 3,
        };
        for other in [
            NativeEditor {
                boot: "another boot".into(),
                ..owner.clone()
            },
            NativeEditor {
                window: "other window".into(),
                ..owner.clone()
            },
            NativeEditor {
                task: 4,
                ..owner.clone()
            },
        ] {
            assert_ne!(other, owner);
        }
    }
}
