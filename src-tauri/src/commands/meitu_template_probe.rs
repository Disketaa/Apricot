use std::{
    path::{Path, PathBuf},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;

use super::{
    ActiveReplay, MEITU_OPERATION, PROJECT_SYSTEM_OPERATION, ProjectEditorPhase, adb_path,
    adb_tap_xy_with_timeout, check_project_transport, hierarchy_target, project_batch,
    project_command_error, read_worker_hierarchy, worker,
};
use crate::commands::{
    meitu_display::{ObservationRequest, ObservationResponse},
    meitu_live_capture::{
        EDITOR_FRAME, project_frame_baseline, project_observe, with_cached_project_rgba,
    },
    meitu_template_selector::{
        Control, MatchError, NavigationWindow, TemplateCard, find_control, find_template_card,
        find_template_card_for_apply, is_retouch_toolbar, navigation_window,
    },
    meitu_video::{HEIGHT, WIDTH},
};

const STAGE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_BASELINE_MEASUREMENTS: usize = 3;
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const POLL_INTERVAL: Duration = Duration::from_millis(120);
const NAVIGATION_TAP_INTERVAL: Duration = Duration::from_millis(100);
// A navigation read now uses a persistent helper. Use the existing stage's
// remainder rather than reserving three seconds for a fresh Android process.
fn navigation_hierarchy_budget(remaining: Duration) -> Option<Duration> {
    bounded_timeout(IO_TIMEOUT, Some(remaining))
}

fn bounded_timeout(cap: Duration, remaining: Option<Duration>) -> Option<Duration> {
    let timeout = remaining.map_or(cap, |remaining| remaining.min(cap));
    (!timeout.is_zero()).then_some(timeout)
}

const NAV_SAMPLE_STEP: usize = 8;
const NAV_SAMPLE_TOOLBAR_HEIGHT: usize = 120;
const NAV_SAMPLE_CAPACITY: usize = (WIDTH as usize).div_ceil(NAV_SAMPLE_STEP)
    * NAV_SAMPLE_TOOLBAR_HEIGHT.div_ceil(NAV_SAMPLE_STEP);
const NAV_TRANSITION_DELTA: f32 = 6.0;
const NAV_RETURN_DELTA: f32 = 2.0;
const NAV_STATIC_RETURN_INTERVAL: Duration = Duration::from_millis(200);
// The normal preview polls at 200 ms. An old cached frame must not seed a new tap.
const NAV_MAX_FRAME_AGE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
enum NavigationToolbar {
    Retouch,
    Templates,
}

impl NavigationToolbar {
    fn fingerprint(self, rgba: &[u8]) -> Option<ToolbarFingerprint> {
        let stride = WIDTH as usize * 4;
        if rgba.len() != stride * HEIGHT as usize {
            return None;
        }
        let [left, _, right, bottom] = EDITOR_FRAME.map(|value| value as usize);
        // Keep above the system navigation inset and below the photo. The
        // open Retouch entry occupies the bottom 100 px; Templates also watches
        // the first 20 px of the dark toolbar surface (carousel footer).
        let top = bottom
            - match self {
                Self::Retouch => 100,
                Self::Templates => NAV_SAMPLE_TOOLBAR_HEIGHT,
            };
        let bottom = bottom - 24;
        let mut sample = ToolbarFingerprint {
            cells: [0; NAV_SAMPLE_CAPACITY],
            len: 0,
        };
        for y in (top..bottom).step_by(NAV_SAMPLE_STEP) {
            let y_end = (y + NAV_SAMPLE_STEP).min(bottom);
            for x in (left..right).step_by(NAV_SAMPLE_STEP) {
                let x_end = (x + NAV_SAMPLE_STEP).min(right);
                let mut luminance = 0;
                for row in y..y_end {
                    let span = &rgba[row * stride + x * 4..row * stride + x_end * 4];
                    for &[r, g, b, _] in span.as_chunks::<4>().0 {
                        luminance += 77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b);
                    }
                }
                let pixel_count = ((x_end - x) * (y_end - y)) as u32;
                sample.cells[sample.len] = (luminance / (256 * pixel_count)) as u8;
                sample.len += 1;
            }
        }
        Some(sample)
    }
}

#[derive(Clone, Copy)]
struct ToolbarFingerprint {
    cells: [u8; NAV_SAMPLE_CAPACITY],
    len: usize,
}

impl ToolbarFingerprint {
    fn delta(&self, after: &Self) -> Option<f32> {
        if self.len == 0 || self.len != after.len {
            return None;
        }
        let sum: u32 = self.cells[..self.len]
            .iter()
            .zip(&after.cells[..after.len])
            .map(|(&a, &b)| u32::from(a.abs_diff(b)))
            .sum();
        Some(sum as f32 / self.len as f32)
    }
}

struct VisualFrame {
    sequence: u64,
    received: Instant,
    sample: ToolbarFingerprint,
}

struct VisualTap {
    sent: Instant,
    cursor: u64,
    before: ToolbarFingerprint,
    holding: bool,
    return_since: Option<Instant>,
    returned_at: Option<Instant>,
    last_delta: f32,
}

#[derive(Default)]
struct NavigationVisual {
    latest: Option<VisualFrame>,
    tap: Option<VisualTap>,
    first_transition: Option<(Instant, Duration)>,
    transitions: usize,
    suppressed: usize,
    unavailable_taps: usize,
    analysis_us: u128,
}

impl NavigationVisual {
    fn dispatched(&mut self, sent: Instant, cache_current: bool) {
        self.tap = self
            .latest
            .as_ref()
            .filter(|frame| {
                cache_current
                    && frame.received <= sent
                    && sent.duration_since(frame.received) <= NAV_MAX_FRAME_AGE
            })
            .map(|frame| VisualTap {
                sent,
                cursor: frame.sequence,
                before: frame.sample,
                holding: false,
                return_since: None,
                returned_at: None,
                last_delta: 0.0,
            });
        self.unavailable_taps += self.tap.is_none() as usize;
    }

    fn observe(&mut self, frame: VisualFrame) -> Option<f32> {
        if self
            .latest
            .as_ref()
            .is_some_and(|last| frame.sequence <= last.sequence)
        {
            return None;
        }
        let transition = self.tap.as_mut().and_then(|tap| {
            if frame.sequence <= tap.cursor || frame.received < tap.sent {
                return None;
            }
            let delta = tap.before.delta(&frame.sample)?;
            tap.last_delta = delta;
            if !tap.holding && delta >= NAV_TRANSITION_DELTA {
                tap.holding = true;
                self.transitions += 1;
                self.first_transition
                    .get_or_insert((frame.received, frame.received.duration_since(tap.sent)));
                return Some(delta);
            }
            if tap.holding {
                if delta <= NAV_RETURN_DELTA {
                    if tap.return_since.is_some() {
                        tap.returned_at.get_or_insert(frame.received);
                    } else {
                        tap.return_since = Some(frame.received);
                    }
                } else {
                    tap.return_since = None;
                    tap.returned_at = None;
                }
            }
            None
        });
        self.latest = Some(frame);
        transition
    }

    fn holding(&self) -> bool {
        self.tap.as_ref().is_some_and(|tap| tap.holding)
    }

    fn resume_on_source(&mut self, xml_started: Instant, cache_current: bool) -> Option<f32> {
        let tap = self.tap.as_mut()?;
        // ImageReader may produce only one frame after returning to a static
        // toolbar. Accept that new frame after it stays current for a normal
        // preview interval, but still require a later independent source XML.
        let stable = tap
            .returned_at
            .is_some_and(|returned| xml_started >= returned)
            || tap.return_since.is_some_and(|returned| {
                xml_started.saturating_duration_since(returned) >= NAV_STATIC_RETURN_INTERVAL
            });
        if tap.holding && cache_current && stable {
            tap.holding = false;
            tap.return_since = None;
            tap.returned_at = None;
            return Some(tap.last_delta);
        }
        None
    }

    fn tap_allowed(&self, now: Instant, deadline: Instant) -> bool {
        now < deadline && !self.holding()
    }
}

struct NavigationStage<T> {
    id: &'static str,
    expected: &'static str,
    source: &'static str,
    tap_id_offset: usize,
    toolbar: NavigationToolbar,
    resolved: fn(&T) -> (&'static str, Option<[i32; 4]>),
}

enum RapidNavigation<T> {
    Reached(T),
    Source(Control),
}

#[derive(Default)]
struct NavigationEvidence {
    reads: usize,
    taps: usize,
    last_started: Option<Instant>,
    last_bounds: Option<[i32; 4]>,
    last_source: bool,
    last_match: Option<MatchError>,
    last_xml: Option<(String, Instant)>,
    visual: NavigationVisual,
}

fn navigation_failure_state(error: Option<&MatchError>, xml: Option<&str>) -> &'static str {
    match error {
        None => "no-confirmed-hierarchy",
        Some(MatchError::RetouchToolbarUnconfirmed) => "retouch-panel-unconfirmed",
        Some(MatchError::TemplatesControlMissing) => "retouch-panel-without-templates-control",
        Some(MatchError::UnsupportedLayout) => {
            match xml.map(|xml| is_retouch_toolbar(xml, EDITOR_FRAME)) {
                Some(Ok(true)) => "retouch-panel-without-confirmed-carousel",
                Some(Ok(false)) => "carousel-unconfirmed-and-retouch-panel-absent",
                _ => "carousel-unconfirmed",
            }
        }
        Some(MatchError::Missing) => "control-missing",
        Some(MatchError::Ambiguous) => "ambiguous",
        Some(MatchError::UnsafeControl(detail)) => detail.reason,
        Some(_) => "rejected",
    }
}

fn hierarchy_read_failure(last: Option<&MatchError>, error: &str) -> String {
    match last {
        None => error.into(),
        Some(last) => format!("{}; hierarchy: {error}", error_description(last)),
    }
}

// Preserve the full-call budget for navigation. After the one authorized
// tap, a final bounded read can confirm the marker without another action.
fn marker_budget(remaining: Duration) -> Option<Duration> {
    (remaining > POLL_INTERVAL).then_some(remaining.min(IO_TIMEOUT))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MarkerState {
    NameMissing,
    MarkerPending,
    Processing,
    Applied,
}

fn template_marker_state(xml: &str, title: &str, bounds: [i32; 4]) -> Result<MarkerState, String> {
    match find_template_card_for_apply(xml, title) {
        Ok(candidate) if candidate.bounds != bounds => {
            Err("Карточка шаблона сместилась после нажатия".into())
        }
        // The confirmed overlay can coexist with the progress node in the tree.
        // Export still requires the subsequent fresh, stable photo evidence.
        Ok(candidate) if candidate.applied => Ok(MarkerState::Applied),
        Ok(candidate) if candidate.processing => Ok(MarkerState::Processing),
        Ok(_) => Ok(MarkerState::MarkerPending),
        Err(MatchError::Missing) => Ok(MarkerState::NameMissing),
        Err(error) => Err(error_description(&error)),
    }
}

#[derive(Default)]
struct MarkerEvidence {
    attempts: usize,
    missing_name: usize,
    pending_marker: usize,
    processing_reads: usize,
    hierarchy_timeouts: usize,
    last: Option<MarkerState>,
}

impl MarkerEvidence {
    fn remaining(&self, elapsed: Duration) -> Duration {
        // Keep processing inside the display's 45 s observation window,
        // reserving time for baseline and post-application verification.
        // The spinner can disappear before the next tree exposes the applied marker.
        // Keep the original processing deadline once this card has shown progress.
        let budget = if self.processing_reads > 0 {
            Duration::from_secs(24)
        } else {
            STAGE_TIMEOUT
        };
        budget.saturating_sub(elapsed)
    }

    fn record(&mut self, state: MarkerState) -> bool {
        self.last = Some(state);
        match state {
            MarkerState::NameMissing => self.missing_name += 1,
            MarkerState::MarkerPending => self.pending_marker += 1,
            MarkerState::Processing => self.processing_reads += 1,
            MarkerState::Applied => return true,
        }
        false
    }

    fn detail(&self, elapsed: Duration) -> String {
        let last = match self.last {
            Some(MarkerState::NameMissing) => "точное полное имя не найдено",
            Some(MarkerState::Processing) => {
                "Meitu всё ещё показывает индикатор обработки на выбранной карточке"
            }
            Some(MarkerState::MarkerPending) => {
                "точная карточка найдена, но маркер применения отсутствует"
            }
            Some(MarkerState::Applied) => "маркер точной карточки подтверждён",
            None => "нет валидного снимка иерархии",
        };
        format!(
            "{last}; elapsed={} ms; reads={}; name_missing={}; marker_pending={}; processing_reads={}; hierarchy_timeouts={}",
            elapsed.as_millis(),
            self.attempts,
            self.missing_name,
            self.pending_marker,
            self.processing_reads,
            self.hierarchy_timeouts
        )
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
    diagnostic: Option<DiagnosticJob>,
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
        self.hierarchy_with_deadline(timeout, None)
    }

    fn hierarchy_with_deadline(
        &self,
        timeout: Duration,
        deadline: Option<Instant>,
    ) -> Result<String, String> {
        self.check()?;
        let timeout = bounded_timeout(
            timeout,
            deadline.map(|at| at.saturating_duration_since(Instant::now())),
        )
        .ok_or("navigation deadline reached before hierarchy read")?;
        let xml = read_worker_hierarchy(
            self.adb,
            timeout,
            worker::index(),
            self.target.clone(),
            true,
        )
        .map_err(project_command_error)?;
        self.check()?;
        Ok(xml)
    }

    fn resolve_card_for_baseline(
        &self,
        title: &str,
        deadline: Instant,
        last_xml: &mut Option<(String, Instant)>,
    ) -> Result<TemplateCard, String> {
        let mut last_match = None;
        let failed = |detail: &str| {
            format!(
                "Meitu, повторная проверка перед тапом, display {}: {detail}",
                self.target.0
            )
        };
        loop {
            if Instant::now() >= deadline {
                let detail = last_match.as_ref().map_or_else(
                    || "Исчерпан общий бюджет проверки до тапа".into(),
                    error_description,
                );
                return Err(failed(&detail));
            }
            let xml = self
                .hierarchy_with_deadline(IO_TIMEOUT, Some(deadline))
                .map_err(|error| failed(&hierarchy_read_failure(last_match.as_ref(), &error)))?;
            let card = find_template_card_for_apply(&xml, title);
            *last_xml = Some((xml, Instant::now()));
            match card {
                Ok(card) if Instant::now() < deadline => {
                    let [l, t, r, b] = card.bounds;
                    let [fl, ft, fr, fb] = EDITOR_FRAME;
                    if l < fl || t < ft || r > fr || b > fb {
                        return Err(failed("Карточка выходит за границы виртуального дисплея"));
                    }
                    return Ok(card);
                }
                Ok(_) => return Err(failed("Исчерпан общий бюджет проверки до тапа")),
                Err(error)
                    if matches!(
                        error,
                        MatchError::Missing
                            | MatchError::UnsupportedLayout
                            | MatchError::RetouchToolbarUnconfirmed
                            | MatchError::TemplatesControlMissing
                    ) || error.waits_for_activation() =>
                {
                    last_match = Some(error)
                }
                Err(error) => return Err(failed(&error_description(&error))),
            }
            thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
        }
    }

    fn poll_navigation_visual<T>(
        &self,
        navigation: &NavigationStage<T>,
        visual: &mut NavigationVisual,
    ) -> bool {
        let started = Instant::now();
        let cursor = visual.latest.as_ref().map_or(0, |frame| frame.sequence);
        let cached = with_cached_project_rgba(&self.target, |sequence, received, rgba| {
            if sequence < cursor || received.elapsed() > NAV_MAX_FRAME_AGE {
                return None;
            }
            if sequence == cursor {
                return Some(None);
            }
            Some(Some(VisualFrame {
                sequence,
                received,
                sample: navigation.toolbar.fingerprint(rgba)?,
            }))
        });
        let cache_current = cached.is_some();
        let change = cached.flatten().and_then(|frame| {
            let frame_seq = frame.sequence;
            visual.observe(frame).map(|delta| (frame_seq, delta))
        });
        let analysis_us = started.elapsed().as_micros();
        visual.analysis_us += analysis_us;
        if let Some((frame_seq, delta)) = change {
            eprintln!(
                "[rapid.visual] stage={} display_id={} frame_seq={frame_seq} delta={delta:.2} state=transition-detected analysis_us={analysis_us}",
                navigation.id, self.target.0,
            );
        }
        cache_current
    }

    fn rapid_navigation<T>(
        &self,
        navigation: NavigationStage<T>,
        progress: &tauri::ipc::Channel<MeituTemplateNavigationProgress>,
        mut inspect: impl FnMut(&str) -> Result<RapidNavigation<T>, MatchError>,
    ) -> Result<T, String> {
        let start = Instant::now();
        let deadline = start + STAGE_TIMEOUT;
        let remaining = || deadline.saturating_duration_since(Instant::now());
        let mut evidence = NavigationEvidence::default();
        let stage = navigation.id;
        let failed = |detail: &str| format!("Meitu, {stage}, display {}: {detail}", self.target.0);
        let outcome = loop {
            let Some(timeout) = navigation_hierarchy_budget(remaining()) else {
                let detail = evidence.last_match.as_ref().map_or_else(
                    || "Подтверждённое состояние не достигнуто".into(),
                    error_description,
                );
                break Err(failed(&detail));
            };
            evidence.reads += 1;
            let xml_started = Instant::now();
            let xml = match self.hierarchy_with_deadline(timeout, Some(deadline)) {
                Ok(xml) => xml,
                Err(error) => {
                    break Err(failed(&hierarchy_read_failure(
                        evidence.last_match.as_ref(),
                        &error,
                    )));
                }
            };
            let state = inspect(&xml);
            evidence.last_xml = Some((xml, Instant::now()));
            let cache_current = self.poll_navigation_visual(&navigation, &mut evidence.visual);
            match state {
                Ok(RapidNavigation::Reached(result)) => break Ok(result),
                Ok(RapidNavigation::Source(control)) => {
                    evidence.last_match = None;
                    evidence.last_source = true;
                    let analysis_started = Instant::now();
                    let resumed = evidence.visual.resume_on_source(xml_started, cache_current);
                    let analysis_us = analysis_started.elapsed().as_micros();
                    evidence.visual.analysis_us += analysis_us;
                    if let Some(delta) = resumed {
                        let frame_seq = evidence
                            .visual
                            .latest
                            .as_ref()
                            .map_or(0, |frame| frame.sequence);
                        eprintln!(
                            "[rapid.visual] stage={stage} display_id={} frame_seq={frame_seq} delta={delta:.2} state=source-restored analysis_us={analysis_us}",
                            self.target.0,
                        );
                    }
                    let cooldown = evidence.last_started.map_or(Duration::ZERO, |started| {
                        NAVIGATION_TAP_INTERVAL.saturating_sub(started.elapsed())
                    });
                    if !cooldown.is_zero() {
                        thread::sleep(cooldown.min(remaining()));
                        // The paced tap must be resolved from a new XML, not the pre-sleep sample.
                        continue;
                    }
                    if !evidence.visual.tap_allowed(Instant::now(), deadline) {
                        evidence.visual.suppressed += evidence.visual.holding() as usize;
                        continue;
                    }
                    let Some(timeout) = navigation_hierarchy_budget(remaining()) else {
                        continue;
                    };
                    let tap_started = Instant::now();
                    evidence.last_started = Some(tap_started);
                    evidence.last_bounds = Some(control.bounds);
                    evidence.taps += 1;
                    let [x, y] = control.tap;
                    let result = self.tap_control(stage, control, timeout, Some(deadline));
                    eprintln!(
                        "[rapid.tap] stage={stage} display_id={} attempt={} input_ms={} control_bounds={:?} input_ok={}",
                        self.target.0,
                        evidence.taps,
                        tap_started.elapsed().as_millis(),
                        evidence.last_bounds,
                        result.is_ok(),
                    );
                    let sent = match result {
                        Ok(sent) => sent,
                        // Failed input might still have executed. Do not send another tap.
                        Err(error) => break Err(error),
                    };
                    evidence.visual.dispatched(sent, cache_current);
                    let [l, t, r, b] = EDITOR_FRAME;
                    let _ = progress.send(MeituTemplateNavigationProgress::Tap {
                        id: evidence.taps * 2 + navigation.tap_id_offset,
                        attempt: evidence.taps,
                        x: (x - l) as f32 / (r - l) as f32,
                        y: (y - t) as f32 / (b - t) as f32,
                    });
                }
                Err(error) => {
                    evidence.last_match = Some(error);
                    evidence.last_source = false;
                    thread::sleep(NAVIGATION_TAP_INTERVAL.min(remaining()));
                }
            }
        };
        self.finish_rapid_navigation(navigation, &evidence, start.elapsed(), &outcome);
        outcome
    }

    fn finish_rapid_navigation<T>(
        &self,
        navigation: NavigationStage<T>,
        evidence: &NavigationEvidence,
        elapsed: Duration,
        outcome: &Result<T, String>,
    ) {
        let stage = navigation.id;
        let elapsed_ms = elapsed.as_millis();
        let (observed, resolved_bounds) = match outcome {
            Ok(result) => (navigation.resolved)(result),
            Err(_) if evidence.last_source => (navigation.source, evidence.last_bounds),
            Err(_) => (
                navigation_failure_state(
                    evidence.last_match.as_ref(),
                    evidence.last_xml.as_ref().map(|(xml, _)| xml.as_str()),
                ),
                match evidence.last_match.as_ref() {
                    Some(MatchError::UnsafeControl(detail)) => detail.control,
                    _ => None,
                },
            ),
        };
        let bounds = resolved_bounds.or(evidence.last_bounds);
        let visual = &evidence.visual;
        let tap_to_first_visual_ms = visual.first_transition.map(|(_, delay)| delay.as_millis());
        let first_visual_to_xml_ms = visual.first_transition.and_then(|(first, _)| {
            evidence
                .last_xml
                .as_ref()
                .filter(|_| outcome.is_ok())
                .map(|(_, xml_at)| xml_at.saturating_duration_since(first).as_millis())
        });
        eprintln!(
            "[rapid.summary] stage={stage} display_id={} taps={} visual_suppressed={} visual_transitions={} visual_unavailable_taps={} xml_confirmations={} elapsed_ms={elapsed_ms} tap_to_first_visual_ms={tap_to_first_visual_ms:?} first_visual_to_xml_ms={first_visual_to_xml_ms:?} analysis_us={}",
            self.target.0,
            evidence.taps,
            visual.suppressed,
            visual.transitions,
            visual.unavailable_taps,
            outcome.is_ok() as usize,
            visual.analysis_us,
        );
        eprintln!(
            "[rapid.tap] stage={stage} display_id={} confirmed={} attempts={} elapsed_ms={elapsed_ms}",
            self.target.0,
            outcome.is_ok(),
            evidence.taps,
        );
        eprintln!(
            "[template.navigation] display_id={} stage={stage} elapsed_ms={elapsed_ms} attempts={} expected_state={} observed_state={observed} control_bounds={bounds:?} previous_tap_bounds={:?}",
            self.target.0, evidence.reads, navigation.expected, evidence.last_bounds,
        );
        if let (Err(error), Some(job)) = (outcome, &self.diagnostic)
            && let Err(diagnostic) =
                self.save_navigation_failure(job, stage, evidence.last_xml.as_ref(), error)
        {
            eprintln!(
                "[template.navigation] display_id={} stage={stage} diagnostic={diagnostic}",
                self.target.0
            );
        }
    }

    fn wait_for_applied_marker(&self, title: &str, bounds: [i32; 4]) -> Result<u64, String> {
        let started = Instant::now();
        let mut evidence = MarkerEvidence::default();
        let failed = |detail: &str| {
            format!(
                "Meitu, Маркер применения шаблона (экспорт не запущен), display {}: {detail}",
                self.target.0
            )
        };
        loop {
            self.check()?;
            let remaining = evidence.remaining(started.elapsed());
            let Some(timeout) = marker_budget(remaining) else {
                return Err(failed(&evidence.detail(started.elapsed())));
            };
            evidence.attempts += 1;
            match self.hierarchy(timeout) {
                Ok(xml) => {
                    let state = template_marker_state(&xml, title, bounds).map_err(|error| {
                        failed(&format!("{error}; {}", evidence.detail(started.elapsed())))
                    })?;
                    if evidence.record(state) {
                        let elapsed = started.elapsed();
                        eprintln!(
                            "[template.marker] display_id={} {}",
                            self.target.0,
                            evidence.detail(elapsed)
                        );
                        return Ok(elapsed.as_millis() as u64);
                    }
                }
                // A short remaining read may time out. Do not invent a
                // new UI state or retry a dead/changed display.
                Err(error)
                    if !error.contains("Meitu Android runtime lost:")
                        && error.contains(" hierarchy timed_out=true ") =>
                {
                    evidence.hierarchy_timeouts += 1;
                }
                Err(error) => {
                    return Err(failed(&format!(
                        "{error}; {}",
                        evidence.detail(started.elapsed())
                    )));
                }
            }
            thread::sleep(POLL_INTERVAL.min(evidence.remaining(started.elapsed())));
        }
    }

    fn tap_control(
        &self,
        label: &str,
        control: Control,
        timeout: Duration,
        deadline: Option<Instant>,
    ) -> Result<Instant, String> {
        self.check()?;
        let [x, y] = control.tap;
        let timeout = bounded_timeout(
            timeout,
            deadline.map(|at| at.saturating_duration_since(Instant::now())),
        )
        .ok_or("navigation deadline reached before input")?;
        let sent = Instant::now();
        adb_tap_xy_with_timeout(self.adb, x, y, timeout)
            .map_err(project_command_error)
            .map_err(|error| {
                format!(
                    "Meitu, {label}, display {}, control {:?}, tap ({x}, {y}): {error}",
                    self.target.0, control.bounds
                )
            })?;
        self.check()?;
        Ok(sent)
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

#[derive(Clone)]
pub(super) struct SampledReference(usize, usize, PhotoSample);

#[derive(Clone)]
pub(super) struct DistinctTemplateReferences {
    pub expected: SampledReference,
    pub competitors: [SampledReference; 3],
}

pub(super) fn sample_reference(image: &image::DynamicImage) -> SampledReference {
    let thumbnail = image.thumbnail(160, 200).to_rgb8();
    let (width, height) = (thumbnail.width() as usize, thumbnail.height() as usize);
    let sample = sample_photo([0, 0, width, height], |x, y| {
        thumbnail.get_pixel(x as u32, y as u32).0
    });
    SampledReference(width, height, sample)
}

pub(super) fn separate_benchmark_references(
    left: &SampledReference,
    right: &SampledReference,
) -> bool {
    // The pose matcher permits a mean absolute difference of 13. Two
    // selected inputs inside twice that error cannot be safely distinguished.
    delta(&left.2, &right.2) > 26.0
}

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

const MIN_EFFECT_DELTA: f64 = 3.0;
const MAX_EFFECT_DELTA: f64 = 45.0;
const MAX_STABILITY_DELTA: f64 = 1.0;

fn material_photo_change(before: &PhotoSample, after: &PhotoSample) -> bool {
    if !(MIN_EFFECT_DELTA..=MAX_EFFECT_DELTA).contains(&delta(before, after)) {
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

#[derive(Clone, Copy, Debug)]
struct FrameObservation {
    sequence: u64,
    acquired: u64,
}

impl FrameObservation {
    fn stable_with(self, prior: Self) -> bool {
        // Acquired advances before conversion; an increasing delivered
        // sequence is evidence even if one more image is awaiting conversion.
        // An identical sequence can only prove stillness if no acquisition
        // occurred between observations.
        self.acquired >= prior.acquired
            && self.sequence <= self.acquired
            && prior.sequence <= prior.acquired
            && (self.sequence > prior.sequence
                || (self.sequence == prior.sequence && self.sequence == self.acquired))
    }

    fn beyond(self, cursor: u64) -> bool {
        self.sequence > cursor && self.sequence <= self.acquired
    }
}

#[derive(Debug, Default)]
struct FrameEvidence {
    reads: usize,
    missing: usize,
    outside_cursor: usize,
    samples: usize,
    last: Option<FrameObservation>,
    score: Option<f64>,
    last_delta: Option<f64>,
}

// Lifetime is nested inside the exact worker/display scope. Stop on success,
// early return or cancellation; the device also has its own hard deadline.
pub(super) struct ProjectObservation<'a> {
    target: &'a (u32, u32, String),
    pub(super) cursor: u64,
    active: bool,
}

impl<'a> ProjectObservation<'a> {
    pub(super) fn start(target: &'a (u32, u32, String)) -> Result<Self, String> {
        let mut guard = Self {
            target,
            cursor: 0,
            active: true,
        };
        match project_observe(target, ObservationRequest::Start)? {
            ObservationResponse::Started(cursor) => {
                guard.cursor = cursor;
                Ok(guard)
            }
            _ => Err("ImageReader did not acknowledge observation".into()),
        }
    }

    pub(super) fn snapshot(&self, cursor: u64) -> Result<ObservationResponse, String> {
        project_observe(self.target, ObservationRequest::Snapshot(cursor))
    }

    pub(super) fn stop(&mut self) -> Result<(), String> {
        if self.active {
            self.active = false;
            if !matches!(
                project_observe(self.target, ObservationRequest::Stop)?,
                ObservationResponse::Stopped
            ) {
                return Err("ImageReader did not acknowledge observation stop".into());
            }
        }
        Ok(())
    }
}

impl Drop for ProjectObservation<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("[observation] display_id={} stop={error}", self.target.0);
        }
    }
}

#[derive(Default)]
struct ObservationFrame {
    sequence: u64,
    rgba: Rc<Vec<u8>>,
    received: Option<Instant>,
}

#[derive(Serialize)]
struct DiagnosticFrame {
    sequence: u64,
    received_us: u128,
    observed_us: u128,
    delta: Option<f64>,
    #[serde(skip)]
    rgba: Rc<Vec<u8>>,
}

impl ObservationFrame {
    fn diagnostic(&self, start: Instant, delta: Option<f64>) -> DiagnosticFrame {
        DiagnosticFrame {
            sequence: self.sequence,
            received_us: self
                .received
                .expect("sampled frame has a receipt time")
                .duration_since(start)
                .as_micros(),
            observed_us: start.elapsed().as_micros(),
            delta,
            rgba: Rc::clone(&self.rgba),
        }
    }
}

struct DiagnosticJob {
    directory: PathBuf,
    run_id: String,
    job_id: usize,
}

#[derive(Serialize)]
struct DiagnosticSample {
    sequence: u64,
    received_us: u128,
    observed_us: u128,
    delta: f64,
}

struct EffectEvidence {
    baseline: DiagnosticFrame,
    first: Option<DiagnosticFrame>,
    last: Option<DiagnosticFrame>,
    samples: Vec<DiagnosticSample>,
    command_sent_us: u128,
    marker_confirmed_us: u128,
}

impl EffectEvidence {
    fn record(&mut self, frame: &ObservationFrame, start: Instant, delta: f64) {
        let frame = frame.diagnostic(start, Some(delta));
        self.samples.push(DiagnosticSample {
            sequence: frame.sequence,
            received_us: frame.received_us,
            observed_us: frame.observed_us,
            delta,
        });
        if self.first.is_none() {
            self.first = Some(frame);
        } else {
            self.last = Some(frame);
        }
    }
}

fn save_diagnostic_png(path: &Path, rgba: &[u8]) -> image::ImageResult<()> {
    image::save_buffer_with_format(
        path,
        rgba,
        WIDTH,
        HEIGHT,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
}

// Only the embedded JPEG is invariant. Locate it again in each fresh display frame.
static REFERENCE: std::sync::LazyLock<Result<SampledReference, String>> =
    std::sync::LazyLock::new(|| {
        image::load_from_memory(include_bytes!("../../resources/macro-reference.jpg"))
            .map(|decoded| sample_reference(&decoded))
            .map_err(|error| error.to_string())
    });

const MAX_POSE_ERROR: f64 = 13.0;

fn pose_candidates(bottom: usize, source: &SampledReference) -> impl Iterator<Item = [usize; 4]> {
    let &SampledReference(source_w, source_h, _) = source;
    let width = EDITOR_FRAME[2] as usize;
    (0..=76).step_by(4).flat_map(move |x| {
        let photo_width = width - 2 * x;
        let photo_height = (photo_width * source_h + source_w / 2) / source_w;
        (20..=bottom.saturating_sub(photo_height))
            .step_by(4)
            .map(move |top| [x, top, width - x, top + photo_height])
    })
}

fn reject_competing_pose(
    frame: &[u8],
    bottom: usize,
    competitors: &[SampledReference],
) -> Result<(), String> {
    for competitor in competitors {
        // Any supported pose is contradictory evidence, even if the competitor's
        // own best pose is ambiguous or at a different scale or aspect ratio.
        if pose_candidates(bottom, competitor)
            .any(|roi| delta(&competitor.2, &display_photo_sample(frame, roi)) <= MAX_POSE_ERROR)
        {
            return Err(
                "Meitu: another selected input matches the current photo; export denied".into(),
            );
        }
    }
    Ok(())
}

fn reference_pose(
    frame: &[u8],
    bottom: usize,
    source: &SampledReference,
) -> Result<([usize; 4], f64), String> {
    let mut plausible = Vec::new();
    let mut top_score = f64::INFINITY;
    for roi in pose_candidates(bottom, source) {
        let error = delta(&source.2, &display_photo_sample(frame, roi));
        top_score = top_score.min(error);
        if error <= MAX_POSE_ERROR {
            plausible.push((roi, error));
        }
    }
    plausible.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    let Some(&(best, error)) = plausible.first() else {
        return Err(format!(
            "Эталонное фото не опознано: score={top_score:.2}, порог ≤13; безопасная зона неизвестна"
        ));
    };
    if plausible.iter().skip(1).any(|(roi, score)| {
        *score <= error + 2.0 && roi.iter().zip(best).any(|(&a, b)| a.abs_diff(b) >= 16)
    }) {
        return Err(format!(
            "Положение эталонного фото неоднозначно: score={error:.2}"
        ));
    }
    Ok((best, error))
}

impl Probe<'_> {
    fn save_navigation_failure(
        &self,
        job: &DiagnosticJob,
        stage: &str,
        last_xml: Option<&(String, Instant)>,
        error: &str,
    ) -> Result<(), String> {
        // Sample only on failure, before teardown, and verify scope on both
        // sides of the snapshot. Record skew rather than imply simultaneity.
        let snapshot = self.check().and_then(|()| {
            let result = project_observe(&self.target, ObservationRequest::Snapshot(0));
            self.check()?;
            result
        });
        let sampled_at = Instant::now();
        let directory = job.directory.with_extension(format!("{stage}.navigation"));
        std::fs::create_dir_all(directory.parent().expect("diagnostic directory has a parent"))
            .map_err(|error| error.to_string())?;
        std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
        if let Some((xml, _)) = last_xml {
            std::fs::write(directory.join("last.xml"), xml).map_err(|error| error.to_string())?;
        }
        let frame = match snapshot {
            Ok(ObservationResponse::Snapshot { published, acquired, rgba }) => {
                let status = match rgba {
                    Some(rgba) => match save_diagnostic_png(&directory.join("frame.png"), &rgba) {
                        Ok(()) => "saved".into(),
                        Err(error) => error.to_string(),
                    },
                    None => "no frame available".into(),
                };
                serde_json::json!({"published": published, "acquired": acquired, "status": status})
            }
            Ok(_) => serde_json::json!({"status": "unexpected observation response"}),
            Err(error) => serde_json::json!({"status": error}),
        };
        let metadata = serde_json::json!({
            "run_id": job.run_id,
            "job_id": job.job_id,
            "worker_id": worker::index(),
            "user_id": self.target.1,
            "display_id": self.target.0,
            "stage": stage,
            "original_error": error,
            "xml_to_snapshot_read_ms": last_xml.map(|(_, at)| sampled_at.duration_since(*at).as_millis()),
            "frame": frame,
        });
        let bytes = serde_json::to_vec_pretty(&metadata).map_err(|error| error.to_string())?;
        std::fs::write(directory.join("metadata.json"), bytes).map_err(|error| error.to_string())
    }
    fn pre_tap_failure(&self, last_xml: Option<&(String, Instant)>, error: String) -> String {
        let Some(job) = &self.diagnostic else {
            return error;
        };
        let directory = job.directory.with_extension("card-baseline.navigation");
        match self.save_navigation_failure(job, "card-baseline", last_xml, &error) {
            Ok(()) => format!("{error} Диагностика: {}", directory.display()),
            Err(failure) => format!("{error} Диагностика ({}): {failure}", directory.display()),
        }
    }
    fn save_effect_failure(
        &self,
        job: &DiagnosticJob,
        title: &str,
        roi: [usize; 4],
        evidence: &EffectEvidence,
        error: &str,
    ) -> Result<(), String> {
        // Keep any existing evidence for this job if the caller runs it twice.
        let directory = &job.directory;
        std::fs::create_dir_all(
            directory
                .parent()
                .expect("diagnostic directory has a parent"),
        )
        .map_err(|error| error.to_string())?;
        std::fs::create_dir(directory).map_err(|error| error.to_string())?;
        let last = evidence.last.as_ref().or(evidence.first.as_ref());
        let mut frame_errors = Vec::new();
        for (name, frame) in [
            ("01_baseline.png", Some(&evidence.baseline)),
            ("02_after_marker.png", evidence.first.as_ref()),
            ("03_last_frame.png", last),
        ] {
            match frame {
                Some(frame) => {
                    if let Err(error) = save_diagnostic_png(&directory.join(name), &frame.rgba) {
                        frame_errors.push(format!("{name}: {error}"));
                    }
                }
                None => frame_errors.push(format!("{name}: no eligible frame observed")),
            }
        }
        let export = self.check().and_then(|()| {
            super::export_template_diagnostic(self.adb, &directory.join("04_diagnostic_export.jpg"))
        });
        let metadata = serde_json::json!({
            "run_id": job.run_id,
            "job_id": job.job_id,
            "worker_id": worker::index(),
            "user_id": self.target.1,
            "display_id": self.target.0,
            "template_name": title,
            "roi": roi,
            "min_effect_delta": MIN_EFFECT_DELTA,
            "max_effect_delta": MAX_EFFECT_DELTA,
            "max_stability_delta": MAX_STABILITY_DELTA,
            "time_base": "monotonic host microseconds since baseline verification started",
            "baseline": evidence.baseline,
            "command_sent_us": evidence.command_sent_us,
            "marker_confirmed_us": evidence.marker_confirmed_us,
            "first_after_marker": evidence.first,
            "last_checked_frame": last,
            "checked_frames": evidence.samples,
            "frame_errors": frame_errors,
            "diagnostic_export": match export {
                Ok(()) => serde_json::json!({"status": "saved", "file": "04_diagnostic_export.jpg"}),
                Err(error) => serde_json::json!({"status": "failed", "error": error}),
            },
            "original_error": error,
        });
        let bytes = serde_json::to_vec_pretty(&metadata).map_err(|error| error.to_string())?;
        std::fs::write(directory.join("metadata.json"), bytes).map_err(|error| error.to_string())
    }

    fn observe_frame<'a>(
        &self,
        after: u64,
        stats: &mut FrameEvidence,
        cache: &'a mut ObservationFrame,
    ) -> Result<Option<(FrameObservation, &'a ObservationFrame)>, String> {
        self.check()?;
        let response = project_observe(&self.target, ObservationRequest::Snapshot(cache.sequence))?;
        self.check()?;
        stats.reads += 1;
        let ObservationResponse::Snapshot {
            published,
            acquired,
            rgba,
        } = response
        else {
            return Err("ImageReader returned no template observation".into());
        };
        let observed = FrameObservation {
            sequence: published,
            acquired,
        };
        stats.last = Some(observed);
        if let Some(rgba) = rgba {
            cache.sequence = published;
            cache.received = Some(Instant::now());
            cache.rgba = Rc::new(rgba);
        }
        if !observed.beyond(after) {
            stats.outside_cursor += 1;
            return Ok(None);
        }
        if cache.sequence != published || cache.rgba.is_empty() {
            stats.missing += 1;
            return Ok(None);
        }
        stats.samples += 1;
        Ok(Some((observed, cache)))
    }

    fn verify_application(
        &self,
        title: &str,
        card: &TemplateCard,
        source: &SampledReference,
        competitors: &[SampledReference],
        frame_cursor: u64,
    ) -> Result<TemplateApplication, String> {
        let matching = |card: &TemplateCard, candidate: &TemplateCard| {
            card.bounds == candidate.bounds && !candidate.applied && !candidate.processing
        };
        if card.applied || card.processing {
            return Err("Шаблон уже применён или занят. Экспорт не запущен".into());
        }
        let baseline_started = Instant::now();
        let deadline = baseline_started + STAGE_TIMEOUT;
        let mut last_xml = None;
        let remaining = || deadline.saturating_duration_since(Instant::now());
        let check_deadline = || {
            if remaining().is_zero() {
                Err("Исчерпан общий бюджет проверки до тапа. Экспорт не запущен".to_string())
            } else {
                Ok(())
            }
        };
        let prepared = (|| {
            // Every candidate, including the first, comes from the exact scoped selector.
            let mut candidate = self.resolve_card_for_baseline(title, deadline, &mut last_xml)?;
            let mut after = frame_cursor;
            for attempt in 1..=MAX_BASELINE_MEASUREMENTS {
                check_deadline()?;
                if candidate.applied || candidate.processing {
                    return Err("Шаблон уже применён или занят. Экспорт не запущен".into());
                }
                let mut cache = ObservationFrame::default();
                let mut pre_frames = FrameEvidence::default();
                let mut pre: Option<(FrameObservation, PhotoSample)> = None;
                let mut roi = None;
                let mut checked_competitors_at = None;
                let (baseline_roi, baseline_sample, diagnostic_baseline) = loop {
                    let timeout_error = |frames| {
                        format!(
                            "Стабильный кадр эталона до тапа не подтверждён ({frames:?}). Экспорт не запущен"
                        )
                    };
                    if remaining().is_zero() {
                        return Err(timeout_error(&pre_frames));
                    }
                    let observed_frame = self.observe_frame(after, &mut pre_frames, &mut cache)?;
                    if remaining().is_zero() {
                        return Err(timeout_error(&pre_frames));
                    }
                    if let Some((observed, frame)) = observed_frame {
                        let area = match roi {
                            Some(area) => area,
                            None => {
                                let (area, score) = reference_pose(
                                    &frame.rgba,
                                    candidate.bounds[1] as usize,
                                    source,
                                )
                                .map_err(|error| {
                                    format!("{error} ({pre_frames:?}). Экспорт не запущен")
                                })?;
                                pre_frames.score = Some(score);
                                roi = Some(area);
                                area
                            }
                        };
                        if !competitors.is_empty()
                            && checked_competitors_at != Some(observed.sequence)
                        {
                            reject_competing_pose(
                                &frame.rgba,
                                candidate.bounds[1] as usize,
                                competitors,
                            )?;
                            checked_competitors_at = Some(observed.sequence);
                        }
                        let sample = display_photo_sample(&frame.rgba, area);
                        if let Some((prior, pixels)) = &pre {
                            let pair_delta = delta(pixels, &sample);
                            pre_frames.last_delta = Some(pair_delta);
                            if observed.stable_with(*prior) && pair_delta <= MAX_STABILITY_DELTA {
                                break (
                                    area,
                                    sample,
                                    self.diagnostic
                                        .as_ref()
                                        .map(|_| frame.diagnostic(baseline_started, None)),
                                );
                            }
                        }
                        pre = Some((observed, sample));
                    }
                    thread::sleep(POLL_INTERVAL.min(remaining()));
                };
                let latest = self.resolve_card_for_baseline(title, deadline, &mut last_xml)?;
                if matching(&candidate, &latest) {
                    // Preserve the acquisition fence for post-tap evidence, not the timestamp
                    // of a buffer read after the action.
                    check_deadline()?;
                    let before_tap = project_frame_baseline()?;
                    check_deadline()?;
                    return Ok((
                        latest,
                        baseline_roi,
                        baseline_sample,
                        diagnostic_baseline,
                        before_tap,
                        cache,
                        pre_frames,
                    ));
                }
                let reason = if latest.applied {
                    "already-applied"
                } else if latest.processing {
                    "processing"
                } else {
                    "bounds-changed"
                };
                let retry = !latest.applied
                    && !latest.processing
                    && attempt < MAX_BASELINE_MEASUREMENTS
                    && !remaining().is_zero();
                eprintln!(
                    "[template.card.retry] display_id={} reason={reason} previous_bounds={:?} new_bounds={:?} attempt={attempt} elapsed_ms={} retry={retry}",
                    self.target.0,
                    candidate.bounds,
                    latest.bounds,
                    baseline_started.elapsed().as_millis(),
                );
                if !retry {
                    break;
                }
                candidate = latest;
                // On retries do not measure cached pixels from before this card resolution.
                check_deadline()?;
                after = frame_cursor.max(project_frame_baseline()?);
                check_deadline()?;
            }
            Err("Карточка изменилась во время измерения. Экспорт не запущен".into())
        })();
        let (
            latest,
            baseline_roi,
            baseline_sample,
            diagnostic_baseline,
            before_tap,
            mut cache,
            pre_frames,
        ) = prepared.map_err(|error: String| self.pre_tap_failure(last_xml.as_ref(), error))?;
        let [l, t, r, b] = latest.bounds;
        let baseline_ms = baseline_started.elapsed().as_millis() as u64;
        eprintln!(
            "[template.frames] display_id={} stage=pre elapsed_ms={baseline_ms} {pre_frames:?}",
            self.target.0
        );
        let command_sent = self
            .tap_control(
                "Применить шаблон",
                Control {
                    bounds: latest.bounds,
                    tap: [l + (r - l) / 2, t + (b - t) / 2],
                },
                IO_TIMEOUT,
                Some(deadline),
            )
            .map_err(|error| self.pre_tap_failure(last_xml.as_ref(), error))?;
        // Fresh, display-scoped hierarchy: require the actual overlay inside
        // the exact re-resolved card, never selected text or an adjacent card.
        let marker_ms = self.wait_for_applied_marker(title, latest.bounds)?;
        let post_started = Instant::now();
        let mut evidence = diagnostic_baseline.map(|baseline| EffectEvidence {
            baseline,
            first: None,
            last: None,
            samples: Vec::new(),
            command_sent_us: command_sent.duration_since(baseline_started).as_micros(),
            marker_confirmed_us: post_started.duration_since(baseline_started).as_micros(),
        });
        // Check the marker first, then verify the latest post-tap image.
        let mut post_frames = FrameEvidence::default();
        let mut changed_sample: Option<(FrameObservation, PhotoSample)> = None;
        let mean_delta = loop {
            if post_started.elapsed() >= STAGE_TIMEOUT {
                let error = format!(
                    "Маркер подтверждён ({marker_ms} мс), но стабильное изменение эталона не подтверждено (cursor={before_tap}; {post_frames:?}). Экспорт не запущен"
                );
                return Err(match (&self.diagnostic, evidence) {
                    (Some(job), Some(evidence)) => {
                        let path = job.directory.display();
                        match self.save_effect_failure(job, title, baseline_roi, &evidence, &error)
                        {
                            Ok(()) => format!("{error} Диагностика: {path}"),
                            Err(failure) => format!("{error} Диагностика ({path}): {failure}"),
                        }
                    }
                    _ => error,
                });
            }
            if let Some((observed, frame)) =
                self.observe_frame(before_tap, &mut post_frames, &mut cache)?
            {
                let sample = display_photo_sample(&frame.rgba, baseline_roi);
                let change = delta(&baseline_sample, &sample);
                post_frames.last_delta = Some(change);
                if let Some(evidence) = &mut evidence {
                    evidence.record(frame, baseline_started, change);
                }
                if material_photo_change(&baseline_sample, &sample) {
                    if changed_sample.as_ref().is_some_and(|(prior, pixels)| {
                        observed.stable_with(*prior)
                            && delta(pixels, &sample) <= MAX_STABILITY_DELTA
                    }) {
                        break change;
                    }
                    changed_sample = Some((observed, sample));
                } else {
                    changed_sample = None;
                }
            }
            thread::sleep(Duration::from_millis(150));
        };
        let settled_ms = post_started.elapsed().as_millis() as u64;
        eprintln!(
            "[template.frames] display_id={} stage=post elapsed_ms={settled_ms} cursor={before_tap} {post_frames:?}",
            self.target.0
        );
        Ok(TemplateApplication {
            baseline_ms,
            settled_ms,
            marker_ms,
            roi: baseline_roi,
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

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MeituTemplateNavigationStage {
    OpeningRetouch,
    OpeningTemplates,
    Applying,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MeituTemplateNavigationProgress {
    Stage {
        stage: MeituTemplateNavigationStage,
    },
    Tap {
        id: usize,
        attempt: usize,
        x: f32,
        y: f32,
    },
}

fn retouch_navigation(xml: &str) -> Result<RapidNavigation<()>, MatchError> {
    let window = navigation_window(xml)?;
    if window == NavigationWindow::Covered {
        return Err(MatchError::RetouchToolbarUnconfirmed);
    }
    if is_retouch_toolbar(xml, EDITOR_FRAME)? {
        return Ok(RapidNavigation::Reached(()));
    }
    if window != NavigationWindow::Toolbar
        || super::classify_macro_editor_ui(xml) != super::MacroEditorUi::Ready
    {
        return Err(MatchError::RetouchToolbarUnconfirmed);
    }
    find_control(xml, &["Ретушь", "Retouch"], EDITOR_FRAME).map(RapidNavigation::Source)
}

fn templates_navigation(
    xml: &str,
    template_name: &str,
    apply: bool,
) -> Result<RapidNavigation<Option<TemplateCard>>, MatchError> {
    let window = navigation_window(xml)?;
    if window == NavigationWindow::Covered {
        return Err(MatchError::UnsupportedLayout);
    }
    let card = if apply {
        find_template_card_for_apply
    } else {
        find_template_card
    };
    match card(xml, template_name) {
        Ok(card) => Ok(RapidNavigation::Reached(Some(card))),
        // Missing is reported only after the existing selector proves the carousel.
        Err(MatchError::Missing) => Ok(RapidNavigation::Reached(None)),
        Err(MatchError::UnsupportedLayout) if window == NavigationWindow::Toolbar => {
            if !is_retouch_toolbar(xml, EDITOR_FRAME)? {
                return Err(MatchError::RetouchToolbarUnconfirmed);
            }
            match find_control(xml, &["Шаблоны", "Templates"], EDITOR_FRAME) {
                Ok(control) => Ok(RapidNavigation::Source(control)),
                Err(MatchError::Missing) => Err(MatchError::TemplatesControlMissing),
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

fn valid_template_target(
    worker_id: usize,
    user: u32,
    display: u32,
    owner: u32,
    apply: bool,
) -> bool {
    display != 0
        && user == owner
        && match worker_id {
            0 => user == 0,
            1 | 2 => apply && user != 0,
            _ => false,
        }
}

/// Benchmark only. Optional application is gated by fresh visual evidence.
/// Save and export use the separate benchmark pipeline.
#[tauri::command]
pub async fn inspect_meitu_template(
    app: tauri::AppHandle,
    template_name: String,
    run_id: String,
    apply: bool,
    worker_id: Option<usize>,
    job_id: Option<usize>,
    navigation_progress: tauri::ipc::Channel<MeituTemplateNavigationProgress>,
) -> Result<MeituTemplateProbe, String> {
    if template_name.trim().is_empty() || template_name.len() > MAX_TITLE_BYTES {
        return Err("Meitu: недопустимое имя шаблона".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _scope = worker::enter_project(worker_id)?;
        worker::require_profile()?;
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
        if !valid_template_target(worker::index(), worker::user(), target.0, target.1, apply) {
            return Err("Meitu: недопустимый профиль или виртуальный дисплей для шаблона".into());
        }
        let binding = {
            let batch = project_batch().lock().map_err(|e| e.to_string())?;
            if let Some(binding) = &batch.benchmark_photo {
                if !apply || !binding.for_apply(&run_id, worker::index(), &target) {
                    return Err("Meitu: distinct benchmark input is not bound to this run".into());
                }
                Some((binding.key.clone(), binding.reference.clone()))
            } else {
                None
            }
        };
        let diagnostic = match job_id.filter(|_| apply) {
            Some(job_id) => {
                let directory = crate::commands::benchmark::run_directory(&app, &run_id)?
                    .join("diagnostics")
                    .join(format!("job_{job_id}_worker_{}", worker::index()));
                Some(DiagnosticJob { directory, run_id: run_id.clone(), job_id })
            }
            None => None,
        };
        let replay = ActiveReplay::start(Some(run_id))?;
        // Decode in parallel with navigation. The first baseline joins via LazyLock.
        if apply && binding.is_none() && std::sync::LazyLock::get(&REFERENCE).is_none() {
            drop(tauri::async_runtime::spawn_blocking(|| {
                std::sync::LazyLock::force(&REFERENCE);
            }));
        }
        let probe = Probe { adb: &adb, target, replay: &replay, diagnostic };
        let _observation = if apply {
            let guard = ProjectObservation::start(&probe.target)?;
            eprintln!("[template.frames] display_id={} observation_started acquired={}", probe.target.0, guard.cursor);
            Some(guard)
        } else { None };
        let _ = navigation_progress.send(MeituTemplateNavigationProgress::Stage {
            stage: MeituTemplateNavigationStage::OpeningRetouch,
        });
        probe.rapid_navigation(
            NavigationStage {
                id: "retouch",
                expected: "confirmed-retouch-panel",
                source: "main-editor",
                tap_id_offset: 0,
                toolbar: NavigationToolbar::Retouch,
                resolved: |()| ("retouch-panel", None),
            },
            &navigation_progress,
            retouch_navigation,
        )?;
        let _ = navigation_progress.send(MeituTemplateNavigationProgress::Stage {
            stage: MeituTemplateNavigationStage::OpeningTemplates,
        });
        let card = probe.rapid_navigation(
            NavigationStage {
                id: "templates",
                expected: "confirmed-template-carousel",
                source: "retouch-panel",
                tap_id_offset: 1,
                toolbar: NavigationToolbar::Templates,
                resolved: |card: &Option<TemplateCard>| match card {
                    Some(card) => ("carousel-with-exact-card", Some(card.bounds)),
                    None => ("carousel-without-exact-card", None),
                },
            },
            &navigation_progress,
            |xml| templates_navigation(xml, &template_name, apply),
        )?
        .ok_or("Meitu, лента шаблонов: полное имя не найдено в видимой области; прокрутка не запускалась")?;
        let [l, t, r, b] = card.bounds;
        let [fl, ft, fr, fb] = EDITOR_FRAME;
        if l < fl || t < ft || r > fr || b > fb {
            return Err("Meitu: карточка находится вне виртуального дисплея".into());
        }
        let application = if apply {
            let (source, competitors, cursor) = match &binding {
                Some((key, references)) => (&references.expected, references.competitors.as_slice(), key.frame_cursor),
                None => (REFERENCE.as_ref().map_err(Clone::clone)?, &[][..], 0),
            };
            let _ = navigation_progress.send(MeituTemplateNavigationProgress::Stage {
                stage: MeituTemplateNavigationStage::Applying,
            });
            let verified = probe.verify_application(&template_name, &card, source, competitors, cursor)?;
            if let Some((key, _)) = binding {
                probe.check()?;
                let mut batch = project_batch().lock().map_err(|e| e.to_string())?;
                batch.benchmark_photo.as_mut().ok_or("Meitu: benchmark input was replaced")?.verify(&key)?;
            }
            Some(verified)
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
    fn diagnostic_png_preserves_the_full_comparison_frame() {
        let rgba: Vec<u8> = (0..WIDTH * HEIGHT * 4).map(|i| (i % 251) as u8).collect();
        let path =
            std::env::temp_dir().join(format!("apricot-template-frame-{}.png", std::process::id()));
        save_diagnostic_png(&path, &rgba).unwrap();
        let loaded = image::open(&path).unwrap().into_rgba8();
        std::fs::remove_file(path).unwrap();
        assert_eq!(loaded.dimensions(), (WIDTH, HEIGHT));
        assert_eq!(loaded.into_raw(), rgba);
    }

    #[test]
    fn template_probe_requires_own_virtual_display() {
        assert!(valid_template_target(0, 0, 8, 0, false));
        assert!(valid_template_target(1, 10, 9, 10, true));
        assert!(valid_template_target(2, 11, 10, 11, true));
        assert!(!valid_template_target(1, 10, 9, 11, true));
        assert!(!valid_template_target(1, 10, 0, 10, true));
        assert!(!valid_template_target(1, 0, 9, 0, true));
        assert!(!valid_template_target(2, 11, 10, 11, false));
    }

    #[test]
    fn distinct_sample_rejects_other_image_and_accepts_fresh_matching_roi() {
        let first = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(374, 400, |x, y| {
            let (a, b) = (x / 21, y / 23);
            let shade = ((a * 823 + b * 1741 + a * b * 59) % 201 + 16) as u8;
            image::Rgb([shade, 237 - shade, (a * 19 + b * 23) as u8])
        }));
        let other = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            374,
            400,
            image::Rgb([200, 190, 190]),
        ));
        let expected = sample_reference(&first);
        let different = sample_reference(&other);
        assert!(separate_benchmark_references(&expected, &different));
        assert!(!separate_benchmark_references(&expected, &expected));
        let current = FrameObservation {
            sequence: 10,
            acquired: 10,
        };
        assert!(!current.beyond(10));
        assert!(current.beyond(9));
        let [_, _, width, height] = EDITOR_FRAME;
        let mut frame = vec![255; width as usize * height as usize * 4];
        let first = first.to_rgb8();
        for (x, y, pixel) in first.enumerate_pixels() {
            let i = ((y + 80) as usize * width as usize + x as usize) * 4;
            frame[i..i + 3].copy_from_slice(&pixel.0);
        }
        let (roi, _) = reference_pose(&frame, 620, &expected).unwrap();
        assert_eq!(roi[1], 80);
        assert!(reference_pose(&frame, 620, &different).is_err());
    }

    fn place_test_photo(frame: &mut [u8], rgb: &image::RgbImage, left: u32, top: u32) {
        for (x, y, pixel) in rgb.enumerate_pixels() {
            let at = (((y + top) * EDITOR_FRAME[2] as u32 + x + left) * 4) as usize;
            frame[at..at + 3].copy_from_slice(&pixel.0);
        }
    }

    #[test]
    fn distinct_pose_rejects_stale_inset_even_with_separated_inputs() {
        let inset = image::RgbImage::from_fn(222, 240, |x, y| {
            let (a, b) = (x / 20, y / 22);
            let shade = ((a * 823 + b * 1741 + a * b * 59) % 161 + 16) as u8;
            image::Rgb([shade, 197 - shade, 40 + (a * 19 + b * 23) as u8 % 120])
        });
        let mut stale = image::RgbImage::from_fn(374, 520, |x, y| {
            image::Rgb([205 + ((x / 39 + y / 43) % 2) as u8 * 35, 205, 225])
        });
        image::imageops::replace(&mut stale, &inset, 76, 240);
        let expected = sample_reference(&image::DynamicImage::ImageRgb8(inset));
        let competing = sample_reference(&image::DynamicImage::ImageRgb8(stale.clone()));
        assert!(separate_benchmark_references(&expected, &competing));
        let mut frame = vec![255; EDITOR_FRAME[2] as usize * EDITOR_FRAME[3] as usize * 4];
        place_test_photo(&mut frame, &stale, 0, 40);
        let (inset_roi, _) = reference_pose(&frame, 620, &expected).unwrap();
        assert_eq!(inset_roi[0], 76);
        assert!(reject_competing_pose(&frame, 620, &[competing]).is_err());
    }

    #[test]
    fn distinct_pose_rejects_even_when_competitors_own_pose_is_ambiguous() {
        let rgb = image::RgbImage::from_pixel(374, 400, image::Rgb([210, 220, 230]));
        let competitor = sample_reference(&image::DynamicImage::ImageRgb8(rgb.clone()));
        let mut frame = vec![255; EDITOR_FRAME[2] as usize * EDITOR_FRAME[3] as usize * 4];
        place_test_photo(&mut frame, &rgb, 0, 40);
        assert!(
            reference_pose(&frame, 620, &competitor)
                .unwrap_err()
                .contains("score=0.00")
        );
        assert!(reject_competing_pose(&frame, 620, &[competitor]).is_err());
    }

    #[test]
    fn distinct_pose_accepts_each_of_four_nonoverlapping_synthetic_photos() {
        let inputs = [
            [38u8, 40, 190],
            [210, 36, 45],
            [26, 193, 46],
            [182, 170, 35],
        ]
        .map(|palette| {
            image::RgbImage::from_fn(374, 496, |x, y| {
                let (a, b) = (x / 23, y / 29);
                let shade = ((a * 179 + b * 31 + a * b * 17) % 61) as u8;
                image::Rgb(palette.map(|base| base - base.min(30) + shade))
            })
        });
        let references = inputs
            .iter()
            .map(|pic| sample_reference(&image::DynamicImage::ImageRgb8(pic.clone())))
            .collect::<Vec<_>>();
        let mut scan_time = Duration::ZERO;
        for (n, pic) in inputs.iter().enumerate() {
            let mut frame = vec![255; EDITOR_FRAME[2] as usize * EDITOR_FRAME[3] as usize * 4];
            place_test_photo(&mut frame, pic, 0, 104);
            let (roi, _) = reference_pose(&frame, 620, &references[n]).unwrap();
            assert_eq!(roi[1], 104);
            let others = references
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != n)
                .map(|(_, source)| source.clone())
                .collect::<Vec<_>>();
            let started = Instant::now();
            assert!(reject_competing_pose(&frame, 620, &others).is_ok());
            scan_time += started.elapsed();
        }
        eprintln!(
            "four valid synthetic frames: competing pose scan total {:.2?}",
            scan_time
        );
    }

    #[test]
    fn repeated_buffer_confirms_static_content_only_if_latest_acquisition_is_published() {
        let first = FrameObservation {
            sequence: 42,
            acquired: 42,
        };
        let dropped = FrameObservation {
            sequence: 42,
            acquired: 43,
        };
        assert!(first.stable_with(first));
        assert!(!dropped.stable_with(first));
        assert!(!first.stable_with(dropped));
        assert!(
            FrameObservation {
                sequence: 43,
                acquired: 43
            }
            .stable_with(first)
        );
        assert!(
            !FrameObservation {
                sequence: 41,
                acquired: 42
            }
            .stable_with(first)
        );
    }

    #[test]
    fn stable_registered_roi_accepts_progress_despite_one_acquisition_lag() {
        // Published/acquired can differ both while converting and while a
        // producer renders UI outside the already registered photo region.
        let roi = [0, 104, 374, 603];
        let width = EDITOR_FRAME[2] as usize;
        let mut frame = vec![40; width * (EDITOR_FRAME[3] as usize + 1) * 4];
        for (i, sample) in frame.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            sample[0] = (i % 173) as u8;
        }
        let first = display_photo_sample(&frame, roi);
        frame[..104 * width * 4].fill(200);
        let same_photo = display_photo_sample(&frame, roi);
        assert!(delta(&first, &same_photo) <= 1.0);

        let observed = [
            FrameObservation {
                sequence: 345,
                acquired: 346,
            },
            FrameObservation {
                sequence: 346,
                acquired: 347,
            },
            FrameObservation {
                sequence: 347,
                acquired: 348,
            },
        ];
        for pair in observed.windows(2) {
            assert_ne!(pair[1].sequence, pair[1].acquired);
            assert!(pair[1].stable_with(pair[0]));
        }

        let last = observed[2];
        assert!(
            !last.stable_with(last),
            "an old repeated buffer cannot certify an unobserved acquisition"
        );
        assert!(
            !last.beyond(last.acquired),
            "an already-acquired buffer cannot count after tap"
        );
        assert!(
            FrameObservation {
                sequence: 349,
                acquired: 350
            }
            .beyond(last.acquired)
        );
        assert!(
            !FrameObservation {
                sequence: 350,
                acquired: 349
            }
            .beyond(last.acquired)
        );
    }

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

    fn rapid_visual_frame(sequence: u64, received: Instant, luma: u8) -> VisualFrame {
        VisualFrame {
            sequence,
            received,
            sample: ToolbarFingerprint {
                cells: [luma; NAV_SAMPLE_CAPACITY],
                len: NAV_SAMPLE_CAPACITY,
            },
        }
    }

    #[test]
    fn rapid_visual_averages_entire_blocks_and_excludes_photo_and_navigation_inset() {
        let toolbar = NavigationToolbar::Templates;
        let width = WIDTH as usize;
        let mut pixels = vec![40; width * HEIGHT as usize * 4];
        let original = toolbar.fingerprint(&pixels).unwrap();
        assert_eq!(original.delta(&original), Some(0.0));
        let [_, _, _, bottom] = EDITOR_FRAME.map(|value| value as usize);
        let top = bottom - NAV_SAMPLE_TOOLBAR_HEIGHT;
        pixels[..top * width * 4].fill(200);
        pixels[(bottom - 24) * width * 4..].fill(200);
        assert_eq!(
            original.delta(&toolbar.fingerprint(&pixels).unwrap()),
            Some(0.0)
        );

        // In the first 8x8 block, only its second row changes from 40 to 120.
        let row_start = (top + 1) * width * 4;
        pixels[row_start..row_start + NAV_SAMPLE_STEP * 4].fill(120);
        let one_row = toolbar.fingerprint(&pixels).unwrap();
        assert_eq!(one_row.cells[0], 50);
        assert!(original.delta(&one_row).unwrap() < NAV_RETURN_DELTA);
        assert!(toolbar.fingerprint(&[160; 4]).is_none());
        pixels[top * width * 4..(bottom - 24) * width * 4].fill(60);
        let changed = toolbar.fingerprint(&pixels).unwrap();
        assert_eq!(original.delta(&changed), Some(20.0));
    }

    #[test]
    fn rapid_visual_holds_only_for_a_fresh_substantial_change() {
        let start = Instant::now();
        let tapped = start + Duration::from_millis(10);
        let deadline = start + STAGE_TIMEOUT;
        let mut state = NavigationVisual::default();
        assert_eq!(state.observe(rapid_visual_frame(10, start, 30)), None);
        state.dispatched(tapped, true);
        assert_eq!(state.observe(rapid_visual_frame(10, tapped, 210)), None);
        assert_eq!(state.observe(rapid_visual_frame(9, tapped, 210)), None);
        assert_eq!(state.observe(rapid_visual_frame(11, start, 210)), None);
        assert!(state.tap_allowed(tapped, deadline));
        assert_eq!(state.observe(rapid_visual_frame(12, tapped, 35)), None);
        assert!(state.tap_allowed(tapped, deadline));
        assert_eq!(state.observe(rapid_visual_frame(13, tapped, 36)), Some(6.0));
        assert!(!state.tap_allowed(tapped, deadline));
        assert_eq!(state.transitions, 1);
    }

    #[test]
    fn rapid_visual_resumes_only_after_distinct_return_frames_then_source_xml() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut state = NavigationVisual::default();
        state.observe(rapid_visual_frame(2, at(0), 30));
        state.dispatched(at(10), true);
        state.observe(rapid_visual_frame(3, at(20), 80));
        state.observe(rapid_visual_frame(4, at(30), 32));
        state.observe(rapid_visual_frame(4, at(40), 30));
        assert_eq!(
            state.resume_on_source(at(40), true),
            None,
            "duplicate frame is not a return"
        );
        state.observe(rapid_visual_frame(5, at(50), 33));
        state.observe(rapid_visual_frame(6, at(60), 30));
        assert_eq!(
            state.resume_on_source(at(60), true),
            None,
            "intervening change resets return"
        );
        state.observe(rapid_visual_frame(7, at(70), 31));
        assert_eq!(
            state.resume_on_source(at(69), true),
            None,
            "older XML is not source proof"
        );
        assert!(state.holding());
        assert_eq!(
            state.resume_on_source(at(71), false),
            None,
            "busy cache cannot clear a hold"
        );
        assert_eq!(state.resume_on_source(at(71), true), Some(1.0));
        assert!(state.tap_allowed(at(71), start + STAGE_TIMEOUT));
    }

    #[test]
    fn rapid_visual_missing_cache_falls_back_but_never_clears_a_hold_or_extends_deadline() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let deadline = start + STAGE_TIMEOUT;
        let mut state = NavigationVisual::default();
        state.dispatched(at(10), false);
        assert_eq!(state.unavailable_taps, 1);
        assert!(state.tap_allowed(at(11), deadline));
        state.observe(rapid_visual_frame(2, at(20), 30));
        state.dispatched(at(700), true);
        assert_eq!(state.unavailable_taps, 2, "stale baseline");
        assert!(state.tap_allowed(at(701), deadline));
        assert!(!state.tap_allowed(deadline, deadline));

        state.observe(rapid_visual_frame(3, at(710), 30));
        state.dispatched(at(720), true);
        assert!(
            state.tap_allowed(at(721), deadline),
            "no new frame falls back to XML"
        );
        state.observe(rapid_visual_frame(4, at(730), 150));
        assert_eq!(
            state.resume_on_source(at(900), false),
            None,
            "absence is not a visual return"
        );
        assert!(!state.tap_allowed(at(900), deadline));
        assert!(!state.tap_allowed(deadline, deadline));
        assert_eq!(navigation_hierarchy_budget(Duration::ZERO), None);

        state.observe(rapid_visual_frame(5, at(910), 31));
        assert_eq!(state.resume_on_source(at(1109), true), None);
        assert_eq!(state.resume_on_source(at(1110), false), None);
        assert_eq!(
            state.resume_on_source(at(1110), true),
            Some(1.0),
            "a new static return may persist"
        );
    }

    #[test]
    fn rapid_navigation_only_clicks_in_confirmed_source_and_reresolves_bounds() {
        let control = |title: &str, x: i32| {
            format!(
                r#"<node text="{title}" class="android.widget.Button" package="com.mt.mtxx.mtxx" enabled="true" clickable="true" bounds="[{x},700][{},748]"/>"#,
                x + 56
            )
        };
        let window = |children: &str| {
            format!(
                r#"<hierarchy><node package="com.mt.mtxx.mtxx" enabled="true">{children}</node></hierarchy>"#
            )
        };
        let main = window(&format!(
            "{}{}{}{}",
            control("Save", 1),
            control("Effects", 80),
            control("Templates", 136),
            control("Retouch", 310)
        ));
        assert!(matches!(
            retouch_navigation(&main),
            Ok(RapidNavigation::Source(_))
        ));
        assert!(matches!(
            templates_navigation(&main, "Test", true),
            Err(MatchError::RetouchToolbarUnconfirmed)
        ));
        let retouch = format!("{}{}", control("Editor", 12), control("Teeth", 74));
        assert!(matches!(
            templates_navigation(&window(&retouch), "Test", true),
            Err(MatchError::TemplatesControlMissing)
        ));
        let panel = |x| window(&format!("{retouch}{}", control("Templates", x)));
        let tap_x = |x| match templates_navigation(&panel(x), "Test", true).unwrap() {
            RapidNavigation::Source(control) => control.tap[0],
            RapidNavigation::Reached(_) => panic!("expected a toolbar control"),
        };
        assert_ne!(tap_x(145), tap_x(205));
        assert!(matches!(
            retouch_navigation(&panel(145)),
            Ok(RapidNavigation::Reached(()))
        ));
        let overlay = main.replace(
            "</hierarchy>",
            r#"<node package="android" enabled="true"/></hierarchy>"#,
        );
        assert!(retouch_navigation(&overlay).is_err());
        let carousel = |enabled| {
            format!(
                r#"<node resource-id="com.mt.mtxx.mtxx:id/BF`" class="androidx.recyclerview.widget.RecyclerView" package="com.mt.mtxx.mtxx" enabled="{enabled}" scrollable="false" bounds="[0,600][374,707]"/>"#
            )
        };
        let feed = |enabled| {
            window(&format!(
                "{retouch}{}{}",
                control("Templates", 145),
                carousel(enabled)
            ))
        };
        assert!(matches!(
            templates_navigation(&feed(true), "Test", true),
            Ok(RapidNavigation::Reached(None))
        ));
        assert!(matches!(
            templates_navigation(&feed(false), "Test", true),
            Err(MatchError::UnsupportedLayout)
        ));
    }

    #[test]
    fn post_tap_retries_only_the_exact_card_until_its_marker_appears() {
        let carousel = |cards: &str| {
            format!(
                r#"<hierarchy><node resource-id="com.mt.mtxx.mtxx:id/BF`" class="androidx.recyclerview.widget.RecyclerView" package="com.mt.mtxx.mtxx" enabled="true" scrollable="false" bounds="[0,600][374,707]">{cards}</node></hierarchy>"#
            )
        };
        let card = |name: &str, left: i32, applied| {
            let right = left + 55;
            let name_left = left + 2;
            let name_right = right - 2;
            let overlay = if applied {
                format!(
                    r#"<node resource-id="com.mt.mtxx.mtxx:id/aK" class="android.widget.ImageView" package="com.mt.mtxx.mtxx" enabled="true" bounds="[{left},629][{right},697]"/>"#
                )
            } else {
                String::new()
            };
            format!(
                r#"<node class="android.widget.FrameLayout" package="com.mt.mtxx.mtxx" enabled="true" clickable="true" bounds="[{left},629][{right},697]"><node text="{name}" resource-id="com.mt.mtxx.mtxx:id/Bxv" class="android.widget.TextView" package="com.mt.mtxx.mtxx" enabled="true" bounds="[{name_left},680][{name_right},693]"/>{overlay}</node>"#
            )
        };
        let bounds = [64, 629, 119, 697];
        let exact_without_marker = carousel(&card("Milk tone", 64, false));
        // Busy placeholder must not acquire identity from a clipped caption
        // or a marker on a neighboring card.
        let transient = carousel(&format!(
            "{}{}",
            card("Milk…", 64, false),
            card("Other", 124, true)
        ));
        let recovered = carousel(&card("Milk tone", 64, true));
        let check = |xml: &str| template_marker_state(xml, "Milk tone", bounds);
        let busy = r#"<node resource-id="com.mt.mtxx.mtxx:id/progress_bar" class="android.widget.ProgressBar" package="com.mt.mtxx.mtxx" enabled="true" clickable="false" bounds="[70,641][114,685]"/>"#;
        let processing = exact_without_marker.replacen("</node>", &format!("{busy}</node>"), 1);
        assert_eq!(check(&processing), Ok(MarkerState::Processing));
        let applied_with_progress = recovered.replacen("</node>", &format!("{busy}</node>"), 1);
        assert_eq!(check(&applied_with_progress), Ok(MarkerState::Applied));
        let mut active = MarkerEvidence::default();
        assert!(!active.record(MarkerState::Processing));
        assert!(!active.remaining(STAGE_TIMEOUT).is_zero());
        assert!(active.remaining(Duration::from_secs(24)).is_zero());
        assert!(!active.record(MarkerState::MarkerPending));
        assert_eq!(
            active.remaining(Duration::from_millis(10_384)),
            Duration::from_millis(13_616)
        );
        assert!(active.remaining(Duration::from_secs(24)).is_zero());
        let mut poll = MarkerEvidence::default();
        for xml in [&exact_without_marker, &transient, &transient] {
            poll.attempts += 1;
            assert!(!poll.record(check(xml).unwrap()));
        }
        assert_eq!((poll.pending_marker, poll.missing_name), (1, 2));
        assert_eq!(poll.last, Some(MarkerState::NameMissing));
        assert_eq!(check(&transient), Ok(MarkerState::NameMissing));
        assert!(poll.record(check(&recovered).unwrap()));
        let duplicate = carousel(&format!(
            "{}{}",
            card("Milk tone", 64, true),
            card("Milk tone", 124, false)
        ));
        assert!(check(&duplicate).is_err());
        assert!(check(&carousel(&card("Milk tone", 124, true))).is_err());
    }

    #[test]
    fn marker_poll_uses_remainder_without_extending_the_stage_deadline() {
        assert_eq!(
            marker_budget(Duration::from_millis(643)),
            Some(Duration::from_millis(643))
        );
        assert_eq!(marker_budget(STAGE_TIMEOUT), Some(IO_TIMEOUT));
        assert_eq!(marker_budget(Duration::ZERO), None);
    }

    #[test]
    fn navigation_polls_into_last_three_seconds_without_extending_deadline() {
        assert_eq!(navigation_hierarchy_budget(STAGE_TIMEOUT), Some(IO_TIMEOUT));
        assert_eq!(
            navigation_hierarchy_budget(Duration::from_millis(643)),
            Some(Duration::from_millis(643))
        );
        assert_eq!(
            navigation_hierarchy_budget(POLL_INTERVAL),
            Some(POLL_INTERVAL)
        );
        assert_eq!(navigation_hierarchy_budget(Duration::ZERO), None);
    }

    #[test]
    fn navigation_diagnostic_distinguishes_retained_retouch_panel() {
        let panel = r#"<hierarchy><node text="Editor" package="com.mt.mtxx.mtxx" enabled="true" clickable="true" bounds="[12,700][68,748]"/><node text="Teeth" package="com.mt.mtxx.mtxx" enabled="true" clickable="true" bounds="[74,700][130,748]"/></hierarchy>"#;
        let error = Some(&MatchError::UnsupportedLayout);
        assert_eq!(navigation_failure_state(error, Some(panel)), "retouch-panel-without-confirmed-carousel");
        assert_eq!(navigation_failure_state(error, Some("<hierarchy></hierarchy>")), "carousel-unconfirmed-and-retouch-panel-absent");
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
