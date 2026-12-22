use super::*;
use crate::commands::projects;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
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

fn inspect_default_editor(adb: &Path) -> Result<(CalibrationWindowState, String), String> {
    if worker::index() != 0 || worker::user() != 0 || display_id()? != 0 {
        return Err("Meitu: ручной редактор доступен только на основном экране.".into());
    }
    let boot = boot_id(adb)?;
    let state = inspect_calibration_window(adb, Duration::from_secs(3), false)?;
    Ok((state, boot))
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
    if live_editor(&state, boot).as_ref() == Some(&active.editor) {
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
        let lease = android_animations::manual(&app, &adb)?;
        let (before, boot) = inspect_default_editor(&adb)?;
        if live_editor(&before, boot.clone()).is_some() {
            return Err("Meitu: сначала закройте уже открытый редактор.".into());
        }
        let (source, pin) = projects::pin_project_current(&request.project_id, &request.photo_id)?;
        let input = photo_prefetch::prepare_foreground(&adb, &source, false, true)?;
        drop(pin);
        record_pending_media_cleanup(&input.path, 0)?;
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
) -> Result<projects::ProjectData, String> {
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
        if needs_android_save(active.staged_export.as_deref(), active.save_started)? {
            still_owns_editor(&adb, &active.editor)?;
            active.save_started = true;
            let verify_editor = || still_owns_editor(&adb, &active.editor);
            active.staged_export = Some(export_scenario_photo(
                &adb,
                &mut Vec::new(),
                false,
                None,
                Some(&verify_editor),
            )?);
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
        Ok(project)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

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
