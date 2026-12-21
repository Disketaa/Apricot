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
    meitu_live_capture::{EDITOR_FRAME, project_frame_baseline, timed_pixels_timeout},
    meitu_template_selector::{
        Control, MatchError, TemplateCard, find_control, find_template_card,
        find_template_card_for_apply, is_retouch_toolbar,
    },
};

const STAGE_TIMEOUT: Duration = Duration::from_secs(8);
const IO_TIMEOUT: Duration = Duration::from_secs(3);
// A hierarchy sample starts its own Android process. Do not start a
// final partial-budget process: an artificial timeout is not fresh UI evidence.
fn hierarchy_budget(remaining: Duration) -> Option<Duration> {
    (remaining >= IO_TIMEOUT).then_some(IO_TIMEOUT)
}

fn hierarchy_read_failure(last: Option<&MatchError>, error: &str) -> String {
    match last {
        None => error.into(),
        Some(last) => format!("{}; hierarchy: {error}", error_description(last)),
    }
}

const MAX_TITLE_BYTES: usize = 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeituTemplateProbe {
    display_id: u32,
    bounds: [i32; 4],
    already_applied: bool,
    application: Option<TemplateApplication>,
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
        let mut last_match = None;
        loop {
            let remaining = STAGE_TIMEOUT.saturating_sub(start.elapsed());
            let Some(timeout) = hierarchy_budget(remaining) else {
                let result = last_match.as_ref().map_or_else(
                    || "подтверждённый элемент не появился".into(),
                    error_description,
                );
                return Err(format!(
                    "Meitu, {stage}, display {}: {result}",
                    self.target.0
                ));
            };
            let xml = self.hierarchy(timeout).map_err(|error| {
                let detail = hierarchy_read_failure(last_match.as_ref(), &error);
                format!("Meitu, {stage}, display {}: {detail}", self.target.0)
            })?;
            match inspect(&xml) {
                Ok(result) => return Ok(result),
                Err(
                    error @ (MatchError::Missing
                    | MatchError::UnsupportedLayout
                    | MatchError::RetouchToolbarUnconfirmed
                    | MatchError::TemplatesControlMissing),
                ) => {
                    last_match = Some(error);
                }
                Err(error) if error.waits_for_activation() => {
                    // Re-read until actually enabled. Never tap a disabled sample.
                    last_match = Some(error);
                }
                Err(error) => {
                    return Err(format!(
                        "Meitu, {stage}, display {}: {}",
                        self.target.0,
                        error_description(&error)
                    ));
                }
            }
            thread::sleep(
                Duration::from_millis(120).min(STAGE_TIMEOUT.saturating_sub(start.elapsed())),
            );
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TemplateApplication {
    baseline_ms: u64,
    settled_ms: u64,
    marker_ms: u64,
    roi: [usize; 4],
    mean_delta: f64,
}

const GRID: usize = 10;
const SAMPLES: usize = GRID * GRID * 3;
type PhotoSample = [u8; SAMPLES];

fn sample_photo(roi: [usize; 4], pixel: impl Fn(usize, usize) -> [u8; 3]) -> PhotoSample {
    let [l, t, r, b] = roi;
    let mut sample = [0; SAMPLES];
    // Use the interior only; exclude letterboxing and the displayed image edges.
    for y in 0..GRID {
        for x in 0..GRID {
            let px = l + (x + 1) * (r - l) / (GRID + 1);
            let py = t + (y + 1) * (b - t) / (GRID + 1);
            let neighbors = [
                pixel(px, py),
                pixel(px - 1, py),
                pixel(px + 1, py),
                pixel(px, py - 1),
                pixel(px, py + 1),
            ];
            for c in 0..3 {
                sample[(y * GRID + x) * 3 + c] =
                    (neighbors.iter().map(|p| u16::from(p[c])).sum::<u16>() / 5) as u8;
            }
        }
    }
    sample
}

fn delta(a: &PhotoSample, b: &PhotoSample) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u32::from(x.abs_diff(y)))
        .sum::<u32>() as f64
        / SAMPLES as f64
}

fn material_photo_change(before: &PhotoSample, after: &PhotoSample) -> bool {
    if !(3.0..=45.0).contains(&delta(before, after)) {
        return false;
    }
    // A tone change can shift exposure and color. The spatial luminance
    // pattern must remain highly correlated; a modal/shifted canvas must not
    // be mistaken for an edited reference.
    let luminances = |sample: &PhotoSample| {
        std::array::from_fn::<_, { GRID * GRID }, _>(|i| {
            let [r, g, b] = [sample[i * 3], sample[i * 3 + 1], sample[i * 3 + 2]];
            0.21 * f64::from(r) + 0.72 * f64::from(g) + 0.07 * f64::from(b)
        })
    };
    let a = luminances(before);
    let b = luminances(after);
    let mean = |pixels: &[f64]| pixels.iter().sum::<f64>() / pixels.len() as f64;
    let (a_mean, b_mean) = (mean(&a), mean(&b));
    let (mut va, mut vb, mut covariance) = (0.0, 0.0, 0.0);
    for (&x, &y) in a.iter().zip(&b) {
        let (x, y) = (x - a_mean, y - b_mean);
        va += x * x;
        vb += y * y;
        covariance += x * y;
    }
    covariance > 0.0 && va > 1000.0 && vb > 1000.0 && covariance * covariance >= 0.94 * va * vb
}

fn display_photo_sample(frame: &[u8], roi: [usize; 4]) -> PhotoSample {
    sample_photo(roi, |x, y| {
        let at = (y * EDITOR_FRAME[2] as usize + x) * 4;
        [frame[at], frame[at + 1], frame[at + 2]]
    })
}

fn reference_pose(frame: &[u8], bottom: usize) -> Result<[usize; 4], String> {
    // This first Benchmark mode intentionally uses the bundled test image,
    // never a project photo. Derive the aspect ratio from the actual asset.
    let thumbnail = image::load_from_memory(include_bytes!("../../resources/macro-reference.jpg"))
        .map_err(|error| error.to_string())?
        .thumbnail(160, 200)
        .to_rgb8();
    let (source_w, source_h) = (thumbnail.width() as usize, thumbnail.height() as usize);
    let reference = sample_photo([0, 0, source_w, source_h], |x, y| {
        thumbnail.get_pixel(x as u32, y as u32).0
    });
    let width = EDITOR_FRAME[2] as usize;
    let mut plausible = Vec::new();
    for x in (0..=76).step_by(4) {
        let photo_width = width - 2 * x;
        let photo_height = (photo_width * source_h + source_w / 2) / source_w;
        for top in (20..=bottom.saturating_sub(photo_height)).step_by(4) {
            let roi = [x, top, width - x, top + photo_height];
            let error = delta(&reference, &display_photo_sample(frame, roi));
            if error <= 13.0 {
                plausible.push((roi, error));
            }
        }
    }
    plausible.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    let Some(&(best, error)) = plausible.first() else {
        return Err(
            "Эталонное фото не опознано в кадре: безопасная зона сравнения неизвестна".into(),
        );
    };
    if plausible.iter().skip(1).any(|(roi, score)| {
        *score <= error + 2.0 && roi.iter().zip(best).any(|(&a, b)| a.abs_diff(b) >= 16)
    }) {
        return Err("Положение эталонного фото неоднозначно".into());
    }
    Ok(best)
}

impl Probe<'_> {
    fn fresh_frame(&self, sequence: &mut u64, since: Instant) -> Result<Option<Vec<u8>>, String> {
        self.check()?;
        let captured = timed_pixels_timeout(IO_TIMEOUT);
        self.check()?;
        let Some((w, h, rgba, next, received)) = captured else {
            return Ok(None);
        };
        if !super::frame_is_newer(*sequence, since, next, received)
            || w != EDITOR_FRAME[2]
            || h != EDITOR_FRAME[3] + 1
            || rgba.len() != (w as usize) * (h as usize) * 4
        {
            return Ok(None);
        }
        *sequence = next;
        Ok(Some(rgba))
    }

    fn verify_application(
        &self,
        title: &str,
        card: &TemplateCard,
    ) -> Result<TemplateApplication, String> {
        let find = |xml: &str| find_template_card_for_apply(xml, title);
        let matching = |card: &TemplateCard, candidate: &TemplateCard| {
            card.bounds == candidate.bounds && !candidate.applied
        };
        // Prove no other viewport before even collecting the baseline.
        let current = self.wait_for("Безопасность карточки шаблона", find)?;
        if !matching(card, &current) {
            return Err("Карточка сместилась или шаблон уже применён. Экспорт не запущен".into());
        }
        let baseline_started = Instant::now();
        let mut sequence = project_frame_baseline()?;
        let mut pre = None;
        let mut roi = None;
        let baseline = loop {
            if baseline_started.elapsed() >= STAGE_TIMEOUT {
                return Err(
                    "Нет двух свежих стабильных кадров эталона до тапа. Экспорт не запущен".into(),
                );
            }
            if let Some(frame) = self.fresh_frame(&mut sequence, baseline_started)? {
                let area = match roi {
                    Some(area) => area,
                    None => {
                        let area = reference_pose(&frame, card.bounds[1] as usize)?;
                        roi = Some(area);
                        area
                    }
                };
                let sample = display_photo_sample(&frame, area);
                if pre
                    .as_ref()
                    .is_some_and(|prior| delta(prior, &sample) <= 1.0)
                {
                    break (area, sample);
                }
                pre = Some(sample);
            }
            thread::sleep(Duration::from_millis(120));
        };
        let latest = self.wait_for("Повторная проверка перед тапом", find)?;
        if !matching(card, &latest) {
            return Err("Карточка изменилась во время измерения. Экспорт не запущен".into());
        }
        let [l, t, r, b] = latest.bounds;
        let baseline_ms = baseline_started.elapsed().as_millis() as u64;
        self.tap_navigation(
            "Применить шаблон",
            Control {
                bounds: latest.bounds,
                tap: [l + (r - l) / 2, t + (b - t) / 2],
            },
        )?;
        let marker_started = Instant::now();
        // Fresh, display-scoped hierarchy: require the actual overlay inside
        // the exact re-resolved card, never selected text or an adjacent card.
        let marker = self.wait_for(
            "Маркер применения шаблона (экспорт не запущен)",
            |xml| {
                let candidate = find(xml)?;
                if candidate.bounds == latest.bounds && candidate.applied {
                    Ok(())
                } else {
                    Err(MatchError::Missing)
                }
            },
        );
        marker?;
        let marker_ms = marker_started.elapsed().as_millis() as u64;
        let post_started = Instant::now();
        // Measure only frames acquired after the marker was observed. This
        // excludes transient dimming while Meitu is applying the template.
        sequence = project_frame_baseline()?;
        let mut changed_sample = None;
        let mean_delta = loop {
            if post_started.elapsed() >= STAGE_TIMEOUT {
                return Err(
                    "Стабильное изменение эталонного фото не подтверждено. Экспорт не запущен"
                        .into(),
                );
            }
            if let Some(frame) = self.fresh_frame(&mut sequence, post_started)? {
                let sample = display_photo_sample(&frame, baseline.0);
                if material_photo_change(&baseline.1, &sample) {
                    if changed_sample
                        .as_ref()
                        .is_some_and(|prior| delta(prior, &sample) <= 1.0)
                    {
                        break delta(&baseline.1, &sample);
                    }
                    changed_sample = Some(sample);
                } else {
                    changed_sample = None;
                }
            }
            thread::sleep(Duration::from_millis(150));
        };
        let settled_ms = post_started.elapsed().as_millis() as u64;
        Ok(TemplateApplication {
            baseline_ms,
            settled_ms,
            marker_ms,
            roi: baseline.0,
            mean_delta,
        })
    }
}

fn error_description(error: &MatchError) -> String {
    match error {
        MatchError::InvalidName => "пустое имя шаблона",
        MatchError::InvalidHierarchy => "получено неполное дерево интерфейса",
        MatchError::UnsupportedLayout => "структура ленты шаблонов не подтверждена",
        MatchError::Missing => "карточка с полным точным именем не видна",
        MatchError::RetouchToolbarUnconfirmed => "панель ретуши не подтверждена: нужны «Редактор» и «Зубы» или «Макияж»",
        MatchError::TemplatesControlMissing => "панель ретуши подтверждена, но кнопка «Шаблоны» не найдена",
        MatchError::Ambiguous => "обнаружено несколько совпадений; ничего не выбрано",
        MatchError::CarouselCanScroll => "Карусель может прокручиваться или её пределы неизвестны; уникальность всей области не подтверждена",
        MatchError::UnsafeCard => "карточка частично скрыта или не имеет надёжной области",
        MatchError::UnsafeControl(detail) => {
            let flags = detail.path_flags.iter().map(|node| {
                let label = |value| match value {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "not-reported",
                };
                format!(
                    "{}[package={}, enabled={}, clickable={}, visible={}, bounds={:?}, blocked={}]",
                    node.role, node.package, label(node.enabled), label(node.clickable),
                    label(node.visible), node.bounds, node.blocked
                )
            }).collect::<Vec<_>>().join("; ");
            return format!(
                "контрол «{}»: {} (label={:?}, control={:?}, viewport={:?}, frame={:?}){}",
                detail.name,
                detail.reason,
                detail.label,
                detail.control,
                detail.viewport,
                detail.frame,
                if flags.is_empty() {
                    String::new()
                } else {
                    format!("; path: {flags}")
                }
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
        return Err(MatchError::RetouchToolbarUnconfirmed);
    }
    match find_template_card(xml, template_name) {
        Ok(_) | Err(MatchError::Missing | MatchError::Ambiguous | MatchError::UnsafeCard) => {
            Ok(RetouchNavigation::Carousel)
        }
        Err(MatchError::UnsupportedLayout) => {
            match find_control(xml, &["Шаблоны", "Templates"], EDITOR_FRAME) {
                Ok(control) => Ok(RetouchNavigation::Templates(control)),
                Err(MatchError::Missing) => Err(MatchError::TemplatesControlMissing),
                Err(error) => Err(error),
            }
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

/// Benchmark only. Optional application is gated by fresh visual evidence;
/// Save and export use the separate benchmark pipeline.
#[tauri::command]
pub async fn inspect_meitu_template(
    template_name: String,
    run_id: String,
    apply: bool,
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
        let application = if apply {
            Some(probe.verify_application(&template_name, &card)?)
        } else {
            None
        };
        Ok(MeituTemplateProbe {
            display_id: probe.target.0,
            bounds: card.bounds,
            already_applied: card.applied,
            application,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_photo_gate_accepts_tone_without_accepting_static_or_flat_frames() {
        let original: PhotoSample = std::array::from_fn(|i| (30 + (i * 43 % 160)) as u8);
        let toned = original.map(|value| value + 8);
        assert!(material_photo_change(&original, &toned));
        assert!(!material_photo_change(&original, &original));
        assert!(!material_photo_change(&original, &[110; SAMPLES]));
        let displaced: PhotoSample = std::array::from_fn(|i| original[(i + 45) % SAMPLES]);
        assert!(!material_photo_change(&original, &displaced));
    }

    #[test]
    fn distinguishes_unconfirmed_retouch_from_missing_templates_control() {
        let control = |title: &str, x: i32| {
            format!(
                r#"<node text="{title}" class="android.widget.Button" package="com.mt.mtxx.mtxx" enabled="true" clickable="true" bounds="[{x},700][{},748]"/>"#,
                x + 56
            )
        };
        let main = format!(
            "<hierarchy>{}{}</hierarchy>",
            control("Templates", 80),
            control("Retouch", 310)
        );
        assert!(matches!(
            discover_retouch(&main, "Test"),
            Err(MatchError::RetouchToolbarUnconfirmed)
        ));
        let retouch = format!(
            "<hierarchy>{}{}</hierarchy>",
            control("Editor", 12),
            control("Teeth", 74)
        );
        assert!(matches!(
            discover_retouch(&retouch, "Test"),
            Err(MatchError::TemplatesControlMissing)
        ));
        let ready = retouch.replace(
            "</hierarchy>",
            &format!("{}</hierarchy>", control("Templates", 145)),
        );
        assert!(matches!(
            discover_retouch(&ready, "Test"),
            Ok(RetouchNavigation::Templates(_))
        ));
    }

    #[test]
    fn final_partial_budget_cannot_start_another_hierarchy() {
        assert_eq!(hierarchy_budget(Duration::from_millis(643)), None);
        assert_eq!(hierarchy_budget(IO_TIMEOUT), Some(IO_TIMEOUT));
        assert_eq!(hierarchy_budget(STAGE_TIMEOUT), Some(IO_TIMEOUT));
    }

    #[test]
    fn transport_failure_keeps_previous_semantic_evidence_and_transport_detail() {
        let timeout = "hierarchy timed_out=true duration_ms=643";
        let error = MatchError::Missing;
        let detail = hierarchy_read_failure(Some(&error), timeout);
        assert!(detail.starts_with(&error_description(&error)));
        assert!(detail.ends_with(timeout));
        assert_eq!(hierarchy_read_failure(None, timeout), timeout);
    }
}
