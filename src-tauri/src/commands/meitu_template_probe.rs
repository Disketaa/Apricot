use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;

use super::{
    ActiveReplay, MEITU_OPERATION, PROJECT_SYSTEM_OPERATION, ProjectEditorPhase, adb_path,
    adb_tap_xy_with_timeout, check_project_transport, hierarchy_target, project_batch,
    project_command_error, read_macro_editor_ui_for_target, worker,
};
use crate::commands::{
    meitu_live_capture::EDITOR_FRAME,
    meitu_template_selector::{
        Control, MatchError, find_control, find_template_card, is_retouch_toolbar,
    },
};

const STAGE_TIMEOUT: Duration = Duration::from_secs(8);
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_TITLE_BYTES: usize = 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituTemplateProbe {
    display_id: u32,
    bounds: [i32; 4],
    already_applied: bool,
}

struct Probe<'a> {
    adb: &'a Path,
    target: (u32, u32, String),
    replay: &'a ActiveReplay,
}

impl Probe<'_> {
    fn check(&self) -> Result<(), String> {
        if self.replay.cancelled() {
            return Err("Meitu: проверка отменена".into());
        }
        if hierarchy_target().as_ref() != Some(&self.target) {
            return Err("Meitu: виртуальный дисплей изменился во время проверки".into());
        }
        Ok(())
    }

    fn hierarchy(&self, timeout: Duration) -> Result<String, String> {
        self.check()?;
        let xml = read_macro_editor_ui_for_target(self.adb, timeout, 0, self.target.clone())
            .map_err(project_command_error)?;
        self.check()?;
        Ok(xml)
    }

    fn wait_for<T>(
        &self,
        stage: &str,
        mut inspect: impl FnMut(&str) -> Result<T, MatchError>,
    ) -> Result<T, String> {
        let start = Instant::now();
        loop {
            let remaining = STAGE_TIMEOUT.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(format!(
                    "Meitu, {stage}, display {}: подтверждённый элемент не появился",
                    self.target.0
                ));
            }
            let xml = self
                .hierarchy(remaining.min(IO_TIMEOUT))
                .map_err(|error| format!("Meitu, {stage}, display {}: {error}", self.target.0))?;
            match inspect(&xml) {
                Ok(result) => return Ok(result),
                Err(MatchError::Missing | MatchError::UnsupportedLayout) => {
                    // Poll the hierarchy; elapsed time alone never makes a control ready.
                    thread::sleep(Duration::from_millis(120).min(remaining));
                }
                Err(error) => {
                    return Err(format!(
                        "Meitu, {stage}, display {}: {}",
                        self.target.0,
                        error_description(&error)
                    ));
                }
            }
        }
    }

    fn tap_navigation(&self, label: &str, control: Control) -> Result<(), String> {
        self.check()?;
        let [x, y] = control.tap;
        adb_tap_xy_with_timeout(self.adb, x, y, IO_TIMEOUT)
            .map_err(project_command_error)
            .map_err(|error| {
                format!(
                    "Meitu, {label}, display {}, control {:?}, tap ({x}, {y}): {error}",
                    self.target.0, control.bounds
                )
            })?;
        self.check()
    }
}

fn error_description(error: &MatchError) -> String {
    match error {
        MatchError::InvalidName => "пустое имя шаблона",
        MatchError::InvalidHierarchy => "получено неполное дерево интерфейса",
        MatchError::UnsupportedLayout => "структура ленты шаблонов не подтверждена",
        MatchError::Missing => "карточка с полным точным именем не видна",
        MatchError::Ambiguous => "обнаружено несколько совпадений; ничего не выбрано",
        MatchError::UnsafeCard => "карточка частично скрыта или не имеет надёжной области",
        MatchError::UnsafeControl(detail) => {
            return format!(
                "контрол «{}»: {} (label={:?}, control={:?}, viewport={:?}, frame={:?})",
                detail.name,
                detail.reason,
                detail.label,
                detail.control,
                detail.viewport,
                detail.frame
            );
        }
    }
    .into()
}

enum Navigation {
    Retouch(Control),
    Ready(RetouchNavigation),
}

enum RetouchNavigation {
    Carousel,
    Templates(Control),
}

fn discover_retouch(xml: &str, template_name: &str) -> Result<RetouchNavigation, MatchError> {
    if !is_retouch_toolbar(xml, EDITOR_FRAME)? {
        return Err(MatchError::Missing);
    }
    match find_template_card(xml, template_name) {
        Ok(_) | Err(MatchError::Missing | MatchError::Ambiguous | MatchError::UnsafeCard) => {
            Ok(RetouchNavigation::Carousel)
        }
        Err(MatchError::UnsupportedLayout) => {
            find_control(xml, &["Шаблоны", "Templates"], EDITOR_FRAME)
                .map(RetouchNavigation::Templates)
        }
        Err(error) => Err(error),
    }
}

fn discover(xml: &str, template_name: &str) -> Result<Navigation, MatchError> {
    if is_retouch_toolbar(xml, EDITOR_FRAME)? {
        return discover_retouch(xml, template_name).map(Navigation::Ready);
    }
    find_control(xml, &["Ретушь", "Retouch"], EDITOR_FRAME).map(Navigation::Retouch)
}

/// Diagnostic only. Navigation is permitted, but this command cannot tap a
/// template or call Save/confirm, even if the visible candidate is unique.
#[tauri::command]
pub async fn inspect_meitu_template(
    template_name: String,
    run_id: String,
) -> Result<MeituTemplateProbe, String> {
    if template_name.trim().is_empty() || template_name.len() > MAX_TITLE_BYTES {
        return Err("Meitu: недопустимое имя шаблона".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = worker::enter_project(Some(0))?;
        worker::require_profile()?;
        if worker::index() != 0 || worker::user() != 0 {
            return Err("Meitu: доступен только основной профиль u0".into());
        }
        let _operation = worker::operation(&MEITU_OPERATION)
            .try_lock().map_err(|_| "Meitu: другая операция уже запущена")?;
        let _system = PROJECT_SYSTEM_OPERATION.try_read()
            .map_err(|_| "Meitu: виртуальный дисплей занят системной операцией")?;
        let adb = adb_path()?;
        check_project_transport(&adb)?;
        if project_batch().lock().map_err(|e| e.to_string())?.phase != ProjectEditorPhase::EditorActive {
            return Err("Meitu: эталонное фото ещё не открыто".into());
        }
        let target = hierarchy_target().ok_or("Meitu: нет дерева для виртуального дисплея")?;
        if target.0 == 0 || target.1 != 0 {
            return Err("Meitu: дерево не относится к виртуальному дисплею u0".into());
        }
        let replay = ActiveReplay::start(Some(run_id))?;
        let probe = Probe { adb: &adb, target, replay: &replay };
        let navigation = probe.wait_for("Вход в ретушь", |xml| discover(xml, &template_name))?;
        let retouch = match navigation {
            Navigation::Ready(retouch) => retouch,
            Navigation::Retouch(control) => {
                probe.tap_navigation("Ретушь", control)?;
                probe.wait_for("Панель ретуши → Шаблоны", |xml| discover_retouch(xml, &template_name))?
            }
        };
        if let RetouchNavigation::Templates(control) = retouch {
            probe.tap_navigation("Шаблоны", control)?;
        }
        // Once the supported carousel exists, a missing card is a final
        // visible-viewport result, not a reason to guess a scrolling gesture.
        let card = probe.wait_for("Лента шаблонов", |xml| {
            match find_template_card(xml, &template_name) {
                Err(MatchError::Missing) => Ok(None),
                other => other.map(Some),
            }
        })?.ok_or("Meitu, лента шаблонов: полное имя не найдено в видимой области; прокрутка не запускалась")?;
        let [l, t, r, b] = card.bounds;
        let [fl, ft, fr, fb] = EDITOR_FRAME;
        if l < fl || t < ft || r > fr || b > fb {
            return Err("Meitu: карточка находится вне виртуального дисплея".into());
        }
        Ok(MeituTemplateProbe {
            display_id: probe.target.0,
            bounds: card.bounds,
            already_applied: card.applied,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
