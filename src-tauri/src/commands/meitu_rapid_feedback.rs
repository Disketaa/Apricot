use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::commands::{
    meitu_display::{ObservationResponse, ProjectObservation},
    meitu_live_capture::{EDITOR_FRAME, project_observation},
    meitu_video::{HEIGHT, WIDTH},
};

const BLOCK: usize = 8;
const COLS: usize = (WIDTH as usize).div_ceil(BLOCK);
const ROWS: usize = (HEIGHT as usize - 1).div_ceil(BLOCK);
const POLL_INTERVAL: Duration = Duration::from_nanos(33_333_334);
const MAX_FRAME_AGE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
pub(super) enum Toolbar {
    Retouch,
    Templates,
}

impl Toolbar {
    fn first_row(self) -> usize {
        let inset = match self {
            Self::Retouch => 100,
            Self::Templates => 176,
        };
        (EDITOR_FRAME[3] as usize - inset).div_ceil(BLOCK)
    }
}

struct Fingerprint(Box<[[u8; COLS]; ROWS]>);

impl Fingerprint {
    fn from_rgba(rgba: &[u8]) -> Option<Self> {
        let width = WIDTH as usize;
        let height = EDITOR_FRAME[3] as usize;
        if rgba.len() != width * HEIGHT as usize * 4 {
            return None;
        }
        let mut sample = Box::new([[0; COLS]; ROWS]);
        for (row, cells) in sample.iter_mut().enumerate() {
            let top = row * BLOCK;
            let bottom = (top + BLOCK).min(height);
            for (col, cell) in cells.iter_mut().enumerate() {
                let left = col * BLOCK;
                let right = (left + BLOCK).min(width);
                let mut sum = 0;
                for y in top..bottom {
                    let span = &rgba[(y * width + left) * 4..(y * width + right) * 4];
                    for &[r, g, b, _] in span.as_chunks::<4>().0 {
                        sum += 77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b);
                    }
                }
                *cell = (sum / ((bottom - top) * (right - left) * 256) as u32) as u8;
            }
        }
        Some(Self(sample))
    }

    fn compare(&self, after: &Self, toolbar: Toolbar, [x, y]: [i32; 2]) -> Delta {
        let top = toolbar.first_row();
        // Keep the system bar outside toolbar/local metrics.
        let bottom = (EDITOR_FRAME[3] as usize - 24) / BLOCK;
        let mut differences = [[0; COLS]; ROWS];
        let (mut full_sum, mut toolbar_sum) = (0_u32, 0_u32);
        for (row, spans) in differences.iter_mut().enumerate() {
            for (col, cell) in spans.iter_mut().enumerate() {
                *cell = self.0[row][col].abs_diff(after.0[row][col]);
                full_sum += u32::from(*cell);
                if (top..bottom).contains(&row) {
                    toolbar_sum += u32::from(*cell);
                }
            }
        }
        let mut local = 0.0_f32;
        // Overlapping 32x24 px tiles avoid losing a changed control on a
        // grid boundary. Discount tiles close to the tapped control so a
        // compact touch highlight alone is less likely to trigger a hold.
        for row in (top..=bottom - 3).step_by(2) {
            for col in (0..=COLS - 4).step_by(2).chain([COLS - 4]) {
                let mut sum = 0_u32;
                for spans in &differences[row..row + 3] {
                    sum += spans[col..col + 4]
                        .iter()
                        .map(|&v| u32::from(v))
                        .sum::<u32>();
                }
                let near_tap = ((col * BLOCK + 16) as i32 - x).abs() <= 28
                    && ((row * BLOCK + 12) as i32 - y).abs() <= 28;
                let weight = if near_tap { 0.5 } else { 1.0 };
                local = local.max(weight * sum as f32 / 12.0);
            }
        }
        Delta {
            full: full_sum as f32 / (ROWS * COLS) as f32,
            toolbar: toolbar_sum as f32 / ((bottom - top) * COLS) as f32,
            local,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Delta {
    full: f32,
    toolbar: f32,
    local: f32,
}

impl Delta {
    fn changed(self) -> bool {
        self.full >= 2.0 || self.toolbar >= 4.0 || self.local >= 8.0
    }

    fn at_source(self) -> bool {
        self.full <= 1.0 && self.toolbar <= 1.5 && self.local <= 3.0
    }
}

struct Frame {
    seq: u64,
    received: Instant,
    sample: Arc<Fingerprint>,
}

struct Tap {
    sent: Instant,
    completed: Option<Instant>,
    before: Option<Arc<Fingerprint>>,
    acquisition_before_send: u64,
    fence: Option<u64>,
    point: [i32; 2],
    holding: bool,
    return_frames: u8,
    source_since: Option<Instant>,
    fresh_after_input: bool,
}

struct Stage {
    toolbar: Toolbar,
    id: &'static str,
    started: Instant,
    deadline: Instant,
    preview_start: Option<u64>,
    acquired_first: Option<(u64, Instant)>,
    acquired_last: Option<(u64, Instant)>,
    frames: u64,
    fingerprint_total_us: u128,
    fingerprint_max_us: u128,
    pre_tap_age: Option<Duration>,
    first_new: Option<Duration>,
    first_fresh: Option<Duration>,
    first_transition: Option<(Instant, Duration)>,
    visual_prevented: usize,
    no_fresh_suppressed: usize,
    proof_pending: usize,
    tap: Option<Tap>,
}

#[derive(Default)]
struct State {
    stage: Option<Stage>,
    latest: Option<Frame>,
    acquired: u64,
    reading: bool,
}

impl State {
    fn reserve(&mut self, now: Instant, xml_started: Instant, point: [i32; 2]) -> Option<Instant> {
        let stage = self.stage.as_mut()?;
        if now >= stage.deadline {
            return None;
        }
        let reference = self.latest.as_ref().filter(|frame| {
            frame.received >= stage.started && now.duration_since(frame.received) <= MAX_FRAME_AGE
        });
        if let Some(tap) = &stage.tap {
            if tap.holding {
                stage.visual_prevented += 1;
                return None;
            }
            if reference.is_none() || !tap.fresh_after_input {
                stage.no_fresh_suppressed += 1;
                return None;
            }
            if self.reading || tap.source_since.is_none_or(|since| xml_started < since) {
                stage.proof_pending += 1;
                return None;
            }
        }

        // Linearization point: reserve and invalidate the preceding proof under
        // the same mutex used to publish frames, before starting the ADB input.
        stage.pre_tap_age = reference.map(|frame| now.duration_since(frame.received));
        stage.tap = Some(Tap {
            sent: now,
            completed: None,
            before: reference.map(|frame| frame.sample.clone()),
            acquisition_before_send: self.acquired.max(reference.map_or(0, |frame| frame.seq)),
            fence: None,
            point,
            holding: false,
            return_frames: 0,
            source_since: None,
            fresh_after_input: false,
        });
        Some(now)
    }

    fn completed(&mut self, ticket: Instant, completed: Instant) {
        if let Some(tap) = self.stage.as_mut().and_then(|stage| stage.tap.as_mut())
            && tap.sent == ticket
        {
            tap.completed = Some(completed);
        }
    }

    fn observe(
        &mut self,
        requested: Instant,
        received: Instant,
        acquired: u64,
        frame: Option<Frame>,
        fingerprint_us: u128,
    ) -> Option<(u64, &'static str, Delta, &'static str)> {
        self.reading = false;
        if acquired < self.acquired {
            return None;
        }
        self.acquired = acquired;
        let frame = frame.filter(|frame| {
            frame.seq <= acquired && self.latest.as_ref().is_none_or(|last| frame.seq > last.seq)
        });
        let mut event = None;
        let active = self
            .stage
            .as_ref()
            .is_some_and(|stage| requested >= stage.started && received < stage.deadline);
        if let Some(stage) = &mut self.stage
            && active
        {
            stage.acquired_first.get_or_insert((acquired, received));
            stage.acquired_last = Some((acquired, received));
            if let Some(frame) = &frame {
                stage.frames += 1;
                stage.fingerprint_total_us += fingerprint_us;
                stage.fingerprint_max_us = stage.fingerprint_max_us.max(fingerprint_us);
            }
            if let Some(tap) = &mut stage.tap {
                // Capture time is not on the existing wire. The first snapshot
                // requested AFTER the input completed supplies an acquired
                // fence. A later published sequence beyond it is required to
                // authorize a repeat, but an earlier cue can safely veto one.
                if tap.completed.is_some_and(|done| requested >= done) {
                    tap.fence.get_or_insert(acquired);
                }
                if let Some(frame) = &frame
                    && requested >= tap.sent
                    && frame.seq > tap.acquisition_before_send
                {
                    stage
                        .first_new
                        .get_or_insert(received.duration_since(tap.sent));
                    let fresh = tap.fence.is_some_and(|fence| frame.seq > fence);
                    if fresh {
                        tap.fresh_after_input = true;
                        stage
                            .first_fresh
                            .get_or_insert(received.duration_since(tap.sent));
                    }
                    if let Some(before) = &tap.before {
                        let delta = before.compare(&frame.sample, stage.toolbar, tap.point);
                        if delta.changed() {
                            if !tap.holding {
                                stage
                                    .first_transition
                                    .get_or_insert((received, received.duration_since(tap.sent)));
                                event = Some((frame.seq, stage.id, delta, "transition-detected"));
                            }
                            tap.holding = true;
                        }
                        if !delta.at_source() {
                            tap.return_frames = 0;
                            tap.source_since = None;
                        } else if fresh {
                            tap.return_frames = tap.return_frames.saturating_add(1);
                            if !tap.holding || tap.return_frames >= 2 {
                                tap.source_since.get_or_insert(received);
                                if tap.holding {
                                    tap.holding = false;
                                    event = Some((frame.seq, stage.id, delta, "source-restored"));
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(frame) = frame
            && active
        {
            self.latest = Some(frame);
        }
        event
    }
}

pub(super) struct Feedback {
    state: Arc<Mutex<State>>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    source: Option<Arc<ProjectObservation>>,
    owns_observation: bool,
}

impl Feedback {
    pub(super) fn start(target: &(u32, u32, String), owns_observation: bool) -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let stopping = Arc::new(AtomicBool::new(false));
        let mut feedback = Self {
            state,
            stopping,
            worker: None,
            source: None,
            owns_observation,
        };
        let source = match project_observation(target) {
            Ok(source) => source,
            Err(error) => {
                eprintln!(
                    "[rapid.visual] display_id={} state=unavailable error={error}",
                    target.0
                );
                return feedback;
            }
        };
        if owns_observation && let Err(error) = source.start() {
            eprintln!(
                "[rapid.visual] display_id={} state=unavailable error={error}",
                target.0
            );
            return feedback;
        }
        let source = Arc::new(source);
        feedback.source = Some(source.clone());
        let state = feedback.state.clone();
        let stopping = feedback.stopping.clone();
        let display = target.0;
        // This is a pull on the same display socket/observation, not another
        // ImageReader or capture stream. Frontend IPC remains independent.
        match thread::Builder::new().name("apricot-rapid-visual".into()).spawn(move || {
            let mut cursor = 0;
            while !stopping.load(Ordering::Acquire) {
                let requested = Instant::now();
                let active = {
                    let Ok(mut state) = state.lock() else { break };
                    let deadline = state.stage.as_ref().map(|stage| stage.deadline).filter(|deadline| requested < *deadline);
                    state.reading = deadline.is_some();
                    deadline
                };
                if let Some(deadline) = active {
                    let snapshot = source.try_snapshot(cursor, deadline);
                    let received = Instant::now();
                    match snapshot {
                        Ok(Some(ObservationResponse::Snapshot { published, acquired, rgba })) => {
                            let started = Instant::now();
                            let frame = rgba.as_deref().and_then(Fingerprint::from_rgba).map(|sample| {
                                Frame { seq: published, received, sample: Arc::new(sample) }
                            });
                            let fingerprint_us = started.elapsed().as_micros();
                            if frame.is_some() {
                                cursor = published;
                            }
                            let event = state.lock().ok().and_then(|mut state| {
                                state.observe(requested, received, acquired, frame, fingerprint_us)
                            });
                            if let Some((frame_seq, stage, delta, status)) = event {
                                eprintln!(
                                    "[rapid.visual] stage={stage} display_id={display} frame_seq={frame_seq} full_delta={:.2} toolbar_delta={:.2} local_delta={:.2} state={status} analysis_us={fingerprint_us}",
                                    delta.full, delta.toolbar, delta.local,
                                );
                            }
                            if let Some(rgba) = rgba {
                                source.publish(published, rgba, received);
                            }
                        }
                        Ok(None) => {
                            if let Ok(mut state) = state.lock() {
                                state.reading = false;
                            }
                        }
                        other => {
                            if let Ok(mut state) = state.lock() {
                                state.reading = false;
                                // Do not authorize repeats from cached proof
                                // after the shared source reports a failure.
                                state.latest = None;
                            }
                            let reason = match other {
                                Err(error) => error,
                                _ => "unexpected snapshot response".into(),
                            };
                            eprintln!("[rapid.visual] display_id={display} state=unavailable error={reason}");
                            break;
                        }
                    }
                }
                let next_poll = requested + POLL_INTERVAL;
                while !stopping.load(Ordering::Acquire) {
                    let until_next = next_poll.saturating_duration_since(Instant::now());
                    if until_next.is_zero() {
                        break;
                    }
                    thread::park_timeout(until_next);
                }
            }
        }) {
            Ok(worker) => feedback.worker = Some(worker),
            Err(error) => eprintln!("[rapid.visual] display_id={display} state=unavailable error={error}"),
        }
        feedback
    }

    pub(super) fn begin(
        &self,
        id: &'static str,
        toolbar: Toolbar,
        started: Instant,
        deadline: Instant,
    ) {
        if let Ok(mut state) = self.state.lock() {
            state.stage = Some(Stage {
                toolbar,
                id,
                started,
                deadline,
                preview_start: self
                    .source
                    .as_ref()
                    .map(|source| source.preview_deliveries()),
                acquired_first: None,
                acquired_last: None,
                frames: 0,
                fingerprint_total_us: 0,
                fingerprint_max_us: 0,
                pre_tap_age: None,
                first_new: None,
                first_fresh: None,
                first_transition: None,
                visual_prevented: 0,
                no_fresh_suppressed: 0,
                proof_pending: 0,
                tap: None,
            });
        }
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }

    pub(super) fn reserve(&self, xml_started: Instant, point: [i32; 2]) -> Option<Instant> {
        self.state
            .lock()
            .ok()?
            .reserve(Instant::now(), xml_started, point)
    }

    pub(super) fn completed(&self, ticket: Instant) {
        if let Ok(mut state) = self.state.lock() {
            state.completed(ticket, Instant::now());
        }
    }

    pub(super) fn summarize(
        &self,
        display: u32,
        taps: usize,
        elapsed: Duration,
        xml: Option<Instant>,
    ) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let Some(stage) = state.stage.take() else {
            return;
        };
        let source_fps =
            stage
                .acquired_first
                .zip(stage.acquired_last)
                .and_then(|((first, t0), (last, t1))| {
                    let span = t1.saturating_duration_since(t0);
                    (!span.is_zero())
                        .then(|| last.saturating_sub(first) as f64 / span.as_secs_f64())
                });
        let seconds = elapsed.as_secs_f64().max(0.001);
        let analysis_fps = stage.frames as f64 / seconds;
        let preview_delivered_fps =
            stage
                .preview_start
                .zip(self.source.as_ref())
                .map(|(before, source)| {
                    source.preview_deliveries().saturating_sub(before) as f64 / seconds
                });
        let avg_fingerprint_us = stage
            .fingerprint_total_us
            .checked_div(u128::from(stage.frames));
        let max_fingerprint_us = (stage.frames > 0).then_some(stage.fingerprint_max_us);
        let pre_tap_frame_age_ms = stage.pre_tap_age.map(|d| d.as_millis());
        let tap_to_first_new_ms = stage.first_new.map(|d| d.as_millis());
        let tap_to_post_input_proof_ms = stage.first_fresh.map(|d| d.as_millis());
        let tap_to_visual_ms = stage.first_transition.map(|(_, delay)| delay.as_millis());
        let visual_to_xml_ms =
            stage
                .first_transition
                .zip(xml)
                .and_then(|((first, _), confirmed)| {
                    confirmed
                        .checked_duration_since(first)
                        .map(|d| d.as_millis())
                });
        eprintln!(
            "[rapid.summary] stage={} display_id={display} taps={taps} visual_prevented={} no_fresh_suppressed={} proof_pending={} xml_confirmations={} elapsed_ms={} source_acquired_fps={source_fps:?} analysis_fps={analysis_fps:.2} preview_delivered_fps={preview_delivered_fps:?} fingerprint_avg_us={avg_fingerprint_us:?} fingerprint_max_us={max_fingerprint_us:?} pre_tap_frame_age_ms={pre_tap_frame_age_ms:?} tap_to_first_new_ms={tap_to_first_new_ms:?} tap_to_post_input_proof_ms={tap_to_post_input_proof_ms:?} tap_to_visual_ms={tap_to_visual_ms:?} visual_to_xml_ms={visual_to_xml_ms:?}",
            stage.id,
            stage.visual_prevented,
            stage.no_fresh_suppressed,
            stage.proof_pending,
            xml.is_some() as usize,
            elapsed.as_millis(),
        );
    }
}

impl Drop for Feedback {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
        if self.owns_observation
            && let Some(source) = &self.source
            && let Err(error) = source.stop()
        {
            eprintln!("[rapid.visual] state=observation-stop-failed error={error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Barrier, thread};

    fn uniform(luma: u8) -> Fingerprint {
        Fingerprint(Box::new([[luma; COLS]; ROWS]))
    }

    fn frame(seq: u64, received: Instant, sample: Fingerprint) -> Frame {
        Frame {
            seq,
            received,
            sample: Arc::new(sample),
        }
    }

    fn setup(start: Instant) -> State {
        let mut state = State {
            stage: Some(Stage {
                toolbar: Toolbar::Templates,
                id: "templates",
                started: start,
                deadline: start + Duration::from_secs(8),
                preview_start: None,
                acquired_first: None,
                acquired_last: None,
                frames: 0,
                fingerprint_total_us: 0,
                fingerprint_max_us: 0,
                pre_tap_age: None,
                first_new: None,
                first_fresh: None,
                first_transition: None,
                visual_prevented: 0,
                no_fresh_suppressed: 0,
                proof_pending: 0,
                tap: None,
            }),
            ..State::default()
        };
        state.observe(start, start, 10, Some(frame(10, start, uniform(40))), 1);
        state
    }

    #[test]
    fn rapid_feedback_averages_full_editor_and_detects_local_changes() {
        let mut rgba = vec![40; WIDTH as usize * HEIGHT as usize * 4];
        let before = Fingerprint::from_rgba(&rgba).unwrap();
        assert_eq!((COLS, ROWS), (47, 101));
        rgba[WIDTH as usize * 4..(WIDTH as usize + 8) * 4].fill(120);
        assert_eq!(Fingerprint::from_rgba(&rgba).unwrap().0[0][0], 50);

        let mut after = uniform(40);
        let top = Toolbar::Templates.first_row();
        for row in &mut after.0[top + 2..top + 5] {
            row[2..6].fill(60);
        }
        let far = before.compare(&after, Toolbar::Templates, [350, 750]);
        assert!(far.full < 2.0 && far.toolbar < 4.0 && far.changed());
        let near = before.compare(&after, Toolbar::Templates, [32, ((top + 3) * 8) as i32]);
        assert!(near.local < far.local);
        assert!(
            before
                .compare(&before, Toolbar::Templates, [0, 0])
                .at_source()
        );
    }

    #[test]
    fn rapid_feedback_rejects_stale_frames_missing_frames_and_old_xml() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut state = setup(start);
        let ticket = state.reserve(at(10), at(0), [100, 750]).unwrap();
        state.completed(ticket, at(40));
        state.observe(at(9), at(30), 11, Some(frame(11, at(30), uniform(40))), 1);
        assert!(state.reserve(at(110), at(50), [100, 750]).is_none());
        state.observe(at(42), at(51), 12, Some(frame(12, at(51), uniform(40))), 1);
        state.observe(at(60), at(65), 12, None, 0);
        assert!(state.reserve(at(112), at(100), [100, 750]).is_none());
        state.observe(at(75), at(81), 13, Some(frame(13, at(81), uniform(40))), 1);
        assert!(state.reserve(at(115), at(80), [100, 750]).is_none());
        assert!(state.reserve(at(116), at(100), [100, 750]).is_some());
        assert!(state.reserve(at(8_000), at(7_999), [100, 750]).is_none());
    }

    #[test]
    fn rapid_feedback_does_not_attribute_old_stage_requests_to_the_new_stage() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut state = setup(start);
        state.stage.as_mut().unwrap().started = at(50);
        state.observe(at(45), at(60), 11, Some(frame(11, at(60), uniform(60))), 1);
        assert_eq!(state.latest.as_ref().unwrap().seq, 10);
        assert_eq!(state.stage.as_ref().unwrap().frames, 1);
        assert_eq!(state.acquired, 11);
    }

    #[test]
    fn rapid_feedback_holds_transition_and_resumes_with_return_then_xml() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut state = setup(start);
        let ticket = state.reserve(at(10), at(0), [100, 750]).unwrap();
        state.observe(at(12), at(20), 11, Some(frame(11, at(20), uniform(60))), 1);
        state.completed(ticket, at(30));
        state.observe(at(32), at(40), 12, Some(frame(12, at(40), uniform(60))), 1);
        state.observe(at(50), at(55), 13, Some(frame(13, at(55), uniform(40))), 1);
        assert!(state.reserve(at(110), at(100), [100, 750]).is_none());
        state.observe(at(60), at(70), 14, Some(frame(14, at(70), uniform(40))), 1);
        assert!(state.reserve(at(111), at(69), [100, 750]).is_none());
        assert!(state.reserve(at(112), at(100), [100, 750]).is_some());
        assert!(state.reserve(at(213), at(200), [100, 750]).is_none());
    }

    #[test]
    fn rapid_feedback_cannot_reserve_input_while_a_new_frame_is_in_flight_or_vetoes() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut ready = setup(start);
        let ticket = ready.reserve(at(10), at(0), [100, 750]).unwrap();
        ready.completed(ticket, at(30));
        ready.observe(at(31), at(40), 11, None, 0);
        ready.observe(at(42), at(50), 12, Some(frame(12, at(50), uniform(40))), 1);
        let shared = Arc::new(Mutex::new(ready));
        let reading = Arc::new(Barrier::new(2));
        let proceed = Arc::new(Barrier::new(2));
        thread::scope(|scope| {
            let state = shared.clone();
            let reading_on_worker = reading.clone();
            let proceed_on_worker = proceed.clone();
            scope.spawn(move || {
                state.lock().unwrap().reading = true;
                reading_on_worker.wait();
                proceed_on_worker.wait();
                state.lock().unwrap().observe(
                    at(90),
                    at(105),
                    13,
                    Some(frame(13, at(105), uniform(60))),
                    1,
                );
            });
            reading.wait();
            let during_read = shared.lock().unwrap().reserve(at(111), at(80), [100, 750]);
            proceed.wait();
            assert!(during_read.is_none());
        });
        assert!(
            shared
                .lock()
                .unwrap()
                .reserve(at(112), at(106), [100, 750])
                .is_none()
        );
    }
}
