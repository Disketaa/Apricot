use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Immediate,
    Fixed,
    Change,
    Result,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Wait {
    pub mode: Mode,
    pub fixed_ms: u64,
    pub region: Option<Region>,
    pub stability_ms: u64,
    pub timeout_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_interval_ms: Option<u64>,
    #[serde(skip)]
    pub(super) require_changed_result: bool,
}

pub type Sample = Vec<[u8; 3]>;
pub enum Observation {
    Frame(Sample),
    Unchanged,
    Missing,
}

impl From<Option<Sample>> for Observation {
    fn from(sample: Option<Sample>) -> Self {
        sample.map_or(Self::Missing, Self::Frame)
    }
}
const CHANGE: f64 = 0.03;
const MOTION: f64 = 0.01;
impl Region {
    pub fn sample(self, frame: [i32; 4], w: i32, h: i32, data: &[u8]) -> Result<Sample, String> {
        let [l, t, r, b] = frame;
        if l < 0
            || t < 0
            || r > w
            || b > h
            || r <= l
            || b <= t
            || data.len() != w as usize * h as usize * 4
        {
            return Err("Неверный размер кадра".into());
        }
        let axis = |a: f64, d: f64, start: i32, end: i32| {
            let lo = a.clamp(0., 1.);
            let hi = (a + d).clamp(0., 1.);
            if !a.is_finite() || !d.is_finite() || hi <= lo {
                return Err("Некорректная область ожидания");
            }
            Ok(std::array::from_fn::<_, 64, _>(|i| {
                (start + ((lo + (hi - lo) * (i as f64 + 0.5) / 64.) * (end - start) as f64) as i32)
                    .min(end - 1) as usize
            }))
        };
        let xs = axis(self.x, self.width, l, r)?;
        let ys = axis(self.y, self.height, t, b)?;
        let mut out = Vec::with_capacity(4096);
        for y in ys {
            for x in xs {
                let i = (y * w as usize + x) * 4;
                out.push([data[i], data[i + 1], data[i + 2]])
            }
        }
        Ok(out)
    }
}
// Fraction of pixels with a visible channel shift, ignoring decoder noise.
fn diff(a: &Sample, b: &Sample) -> f64 {
    a.iter()
        .zip(b)
        .filter(|(p, q)| (0..3).any(|i| p[i].abs_diff(q[i]) > 12))
        .count() as f64
        / a.len() as f64
}
pub struct Detector {
    base: Sample,
    last: Sample,
    anchor: Sample,
    candidate: bool,
    pub changed: Option<u64>,
    pub resets: u32,
    since: u64,
}
impl Detector {
    pub fn new(base: Sample) -> Self {
        Self {
            base,
            last: vec![],
            anchor: vec![],
            candidate: false,
            changed: None,
            resets: 0,
            since: 0,
        }
    }
    pub fn stable(&self, now: u64) -> Option<u64> {
        self.changed.map(|_| now - self.since)
    }
    pub fn observe(&mut self, wait: Wait, now: u64, fresh: Option<Sample>) -> Result<bool, String> {
        if now >= wait.timeout_ms.clamp(1000, 60_000) {
            return Err(if self.changed.is_none() {
                "область не изменилась"
            } else {
                "область не стабилизировалась"
            }
            .into());
        }
        if let Some(s) = fresh {
            if self.changed.is_none() {
                let hit = diff(&self.base, &s) >= CHANGE;
                if !hit || !self.candidate {
                    self.candidate = hit;
                    return Ok(false);
                }
                self.changed = Some(now);
                self.since = now;
                self.anchor = s.clone();
            } else if wait.require_changed_result && diff(&self.base, &s) < CHANGE {
                self.changed = None;
                self.candidate = false;
                return Ok(false);
            } else if diff(&self.last, &s) >= MOTION || diff(&self.anchor, &s) >= MOTION {
                self.resets += 1;
                self.since = now;
                self.anchor = s.clone();
            }
            self.last = s;
        }
        Ok(self.changed.is_some()
            && (wait.mode == Mode::Change
                || now - self.since >= wait.stability_ms.clamp(300, 3000)))
    }
}

pub fn replay<T: Into<Observation>>(
    wait: Option<Wait>,
    mut capture: impl FnMut(Region) -> Result<T, String>,
    mut input: impl FnMut() -> Result<u64, String>,
    mut cancelled: impl FnMut() -> Result<bool, String>,
    mut progress: impl FnMut(u64, Option<u64>, u64, u64),
    mut clock: impl FnMut() -> u64,
    mut pause: impl FnMut(u64) -> Result<(), String>,
) -> Result<Option<(u64, u64)>, String> {
    let Some(w) = wait else {
        return input().map(|ms| Some((ms, 0)));
    };
    let region = w.region.ok_or("Выберите область")?;
    let Observation::Frame(baseline) = capture(region)?.into() else {
        return Err("Нет исходного кадра".into());
    };
    let mut state = Detector::new(baseline);
    if cancelled()? {
        return Ok(None);
    }
    let input_ms = input()?;
    let start = clock();
    let limit = w.retry_count.unwrap_or(0).min(10);
    let interval = w
        .retry_interval_ms
        .unwrap_or(2000)
        .clamp(500, 5000)
        .next_multiple_of(500);
    let mut next_retry = interval;
    let mut retries = 0;
    let mut retry_ms = 0;
    let mut last_update = None;
    loop {
        if cancelled()? {
            return Ok(None);
        }
        let tick = clock();
        let sample = capture(region).map(Into::into);
        let now = clock() - start;
        if cancelled()? {
            return Ok(None);
        }
        // A successful project probe can confirm the cached frame is still current.
        // Only a new frame can provide another observation of a visual change.
        let current = matches!(&sample, Ok(Observation::Frame(_) | Observation::Unchanged));
        let result = sample.and_then(|s| match s {
            Observation::Frame(pixels) => state.observe(w, now, Some(pixels)),
            Observation::Unchanged => state.observe(w, now, None),
            Observation::Missing => state
                .observe(w, now, None)
                .map(|done| done && !w.require_changed_result),
        });
        if !matches!(result, Ok(false)) {
            eprintln!(
                "[macro.wait] mode={:?} first_ms={:?} resets={} retries={retries} retry_ms={retry_ms} elapsed_ms={now} result={result:?}",
                w.mode, state.changed, state.resets
            );
            result?;
            return Ok(Some((input_ms, now)));
        }
        if retries < limit
            && now >= next_retry
            && current
            && !state.candidate
            && state.changed.is_none()
        {
            if cancelled()? {
                return Ok(None);
            }
            if clock() - start >= w.timeout_ms.clamp(1000, 60_000) {
                continue;
            }
            retries += 1;
            let duration = input()?;
            retry_ms += duration;
            next_retry = clock() - start + interval;
            eprintln!("[macro.wait] retry={retries}/{limit} at_ms={now} input_ms={duration}");
        }
        let stable = state.stable(now);
        let update = (now / 250, stable.is_some(), state.resets, retries);
        if last_update != Some(update) {
            last_update = Some(update);
            progress(now, stable, retries, retry_ms);
        }
        pause(100u64.saturating_sub(clock() - tick))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait() -> Wait {
        serde_json::from_str(r#"{"mode":"result","fixedMs":2000,"timeoutMs":15000,"stabilityMs":1500,"region":{"x":0.5,"y":0,"width":0.5,"height":1}}"#).unwrap()
    }
    fn image(v: u8) -> Sample {
        vec![[v; 3]; 1000]
    }

    #[test]
    fn template_result_times_out_after_return_to_baseline() {
        let w = Wait {
            require_changed_result: true,
            ..wait()
        };
        let mut detector = Detector::new(image(0));
        assert!(!detector.observe(w, 100, Some(image(100))).unwrap());
        assert!(!detector.observe(w, 200, Some(image(100))).unwrap());
        assert!(!detector.observe(w, 300, Some(image(0))).unwrap());
        assert!(!detector.observe(w, 2000, None).unwrap());
        assert_eq!(
            detector.observe(w, 15000, None),
            Err("область не изменилась".into())
        );
    }

    #[test]
    fn template_result_requires_change_and_stability() {
        let w = Wait {
            require_changed_result: true,
            ..wait()
        };
        let mut detector = Detector::new(image(0));
        assert!(!detector.observe(w, 100, Some(image(100))).unwrap());
        assert!(!detector.observe(w, 200, Some(image(100))).unwrap());
        assert!(!detector.observe(w, 1699, None).unwrap());
        assert!(detector.observe(w, 1700, None).unwrap());
    }
    #[test]
    fn retry_configuration_round_trip() {
        let mut w = wait();
        assert_eq!((w.retry_count, w.retry_interval_ms), (None, None));
        w.retry_count = Some(2);
        w.retry_interval_ms = Some(500);
        let json = serde_json::to_value(w).unwrap();
        assert_eq!(json["retryCount"], 2);
        assert_eq!(json["retryIntervalMs"], 500);
        let decoded: Wait = serde_json::from_value(json).unwrap();
        assert_eq!(
            (decoded.retry_count, decoded.retry_interval_ms),
            (Some(2), Some(500))
        );
    }

    #[test]
    fn slow_retry_uses_the_original_deadline_and_transport_errors_stop_replay() {
        use std::cell::Cell;
        for fail in [false, true] {
            let time = Cell::new(0);
            let mut attempts = Vec::new();
            let mut metrics = (0, 0);
            let result = replay(
                Some(Wait {
                    mode: Mode::Change,
                    retry_count: Some(10),
                    timeout_ms: 3000,
                    ..wait()
                }),
                |_| Ok(Some(image(0))),
                || {
                    attempts.push(time.get());
                    if attempts.len() == 1 {
                        return Ok(0);
                    }
                    if fail {
                        return Err("transport".into());
                    }
                    time.set(time.get() + 400);
                    Ok(400)
                },
                || Ok(false),
                |_, _, count, duration| metrics = (count, duration),
                || time.get(),
                |ms| {
                    time.set(time.get() + ms);
                    Ok(())
                },
            );
            assert_eq!(attempts, [0, 2000]);
            if fail {
                assert_eq!(result.unwrap_err(), "transport");
                assert_eq!(time.get(), 2000);
            } else {
                assert_eq!(result.unwrap_err(), "область не изменилась");
                assert_eq!(metrics, (1, 400));
                assert_eq!(time.get(), 3000);
            }
        }
    }

    #[test]
    fn adaptive_retry() {
        use std::cell::Cell;
        let legacy = serde_json::to_value(wait()).unwrap();
        assert!(legacy.get("retryCount").is_none());
        let run = |mode: Mode, limit: u64, change: u64, cancel: u64, failure: u64, stale: bool| {
            let mut config = legacy.clone();
            config["mode"] = serde_json::json!(mode);
            config["retryCount"] = limit.into();
            config["retryIntervalMs"] = 500.into();
            config["timeoutMs"] = 3000.into();
            let time = Cell::new(0);
            let mut taps = Vec::new();
            let result = replay(
                Some(serde_json::from_value(config).unwrap()),
                |_| {
                    let t = time.get();
                    if t == failure {
                        return Err("capture".into());
                    }
                    if stale && t >= 500 {
                        return Ok(None);
                    }
                    // Motion after confirmation resets stability at 900 ms.
                    Ok(Some(image(if t < change {
                        0
                    } else if t < 900 {
                        100
                    } else {
                        200
                    })))
                },
                || {
                    taps.push(time.get());
                    Ok(25)
                },
                || Ok(time.get() >= cancel),
                |_, _, _, _| {},
                || time.get(),
                |ms| {
                    time.set(time.get() + ms);
                    Ok(())
                },
            );
            (taps, time.get(), result)
        };
        let never = u64::MAX;
        let play = |limit, change| run(Mode::Change, limit, change, never, never, false);
        assert_eq!(play(0, 1200).0, [0]);
        assert_eq!(
            play(2, 1700),
            (vec![0, 500, 1000], 1800, Ok(Some((25, 1800))))
        );
        assert_eq!(play(2, 700).0, [0, 500]);
        assert_eq!(play(2, 300).0, [0]);
        assert_eq!(play(2, 500).0, [0]);
        assert_eq!(
            run(Mode::Result, 5, 600, never, never, false),
            (vec![0, 500], 2400, Ok(Some((25, 2400))))
        );
        let (taps, elapsed, result) = play(10, never);
        assert_eq!(taps, [0, 500, 1000, 1500, 2000, 2500]);
        assert_eq!(elapsed, 3000);
        assert!(result.is_err());
        assert_eq!(
            run(Mode::Change, 2, never, 500, never, false),
            (vec![0], 500, Ok(None))
        );
        assert_eq!(
            run(Mode::Change, 2, never, never, 500, false),
            (vec![0], 500, Err("capture".into()))
        );
        assert_eq!(run(Mode::Change, 2, never, never, never, true).0, [0]);
    }

    #[test]
    fn project_unchanged_allows_retry_but_does_not_confirm_change() {
        use std::cell::Cell;
        let time = Cell::new(0);
        let mut taps = Vec::new();
        let result = replay(
            Some(Wait {
                mode: Mode::Change,
                retry_count: Some(2),
                retry_interval_ms: Some(500),
                timeout_ms: 3000,
                ..wait()
            }),
            |_| {
                Ok(match time.get() {
                    0 => Observation::Frame(image(0)),
                    600 | 1200 => Observation::Frame(image(100)),
                    _ => Observation::Unchanged,
                })
            },
            || {
                taps.push(time.get());
                Ok(0)
            },
            || Ok(false),
            |_, _, _, _| {},
            || time.get(),
            |ms| {
                time.set(time.get() + ms);
                Ok(())
            },
        );
        assert_eq!(taps, [0, 500]);
        assert_eq!(result, Ok(Some((0, 1200))));
    }

    #[test]
    fn replay_pipeline() {
        use std::cell::Cell;
        for (cancel_at, fail_at) in [
            (0, 9999),
            (100, 9999),
            (400, 9999),
            (9999, 1600),
            (9999, 9999),
        ] {
            let time = Cell::new(0);
            let taps = Cell::new(0);
            let result = replay(
                Some(wait()),
                |_| {
                    if taps.get() == 0 {
                        return Ok(Some(image(0)));
                    }
                    if time.get() == fail_at {
                        return Err("capture".into());
                    }
                    Ok((time.get() < 200).then(|| image(100)))
                },
                || {
                    taps.set(taps.get() + 1);
                    Ok(25)
                },
                || Ok(time.get() >= cancel_at),
                |_, _, _, _| {},
                || time.get(),
                |ms| {
                    time.set(time.get() + ms);
                    Ok(())
                },
            );
            assert_eq!(taps.get(), u32::from(cancel_at > 0));
            if fail_at == 1600 {
                assert_eq!(result.unwrap_err(), "capture")
            } else if cancel_at < 9999 {
                assert!(result.unwrap().is_none())
            } else {
                assert_eq!(result.unwrap(), Some((25, 1600)))
            }
        }
    }
    #[test]
    fn mapping() {
        let w: Wait = serde_json::from_str(&serde_json::to_string(&wait()).unwrap()).unwrap();
        let mut r = w.region.unwrap();
        let data = [0, 0, 0, 0, 1, 1, 1, 0, 2, 2, 2, 0];
        assert_eq!(
            r.sample([1, 0, 3, 1], 3, 1, &data).unwrap(),
            vec![[2; 3]; 4096]
        );
        r.width = 0.;
        assert!(r.sample([1, 0, 3, 1], 3, 1, &data).is_err());
    }
    #[test]
    fn delayed_change_and_drift() {
        let mut d = Detector::new(image(0));
        let mut other = Detector::new(image(0));
        let w = wait();
        for (t, v) in [
            (0, 0),
            (500, 3),
            (600, 255),
            (700, 0),
            (1500, 100),
            (1600, 100),
            (2300, 160),
            (3400, 200),
            (4000, 0),
            (5000, 50),
            (5300, 100),
            (6000, 108),
            (6600, 116),
        ] {
            assert!(!d.observe(w, t, Some(image(v))).unwrap());
        }
        assert_eq!(d.changed, Some(1600));
        assert_eq!(d.resets, 6);
        assert!(!d.observe(w, 8000, None).unwrap());
        assert!(d.observe(w, 8100, None).unwrap());
        assert!(!other.observe(w, 8100, None).unwrap());
        assert!(
            other
                .observe(w, 15000, None)
                .unwrap_err()
                .contains("изменилась")
        );
        assert!(
            d.observe(w, 15000, None)
                .unwrap_err()
                .contains("стабилизировалась")
        );
    }
    #[test]
    fn adaptive_timeout_caps_at_one_minute() {
        let mut w = wait();
        w.timeout_ms = 61_000;
        let mut d = Detector::new(image(0));
        assert!(!d.observe(w, 59_999, None).unwrap());
        assert!(d.observe(w, 60_000, None).is_err());
    }

    #[test]
    fn change_needs_confirmation() {
        let mut d = Detector::new(image(0));
        let mut w = wait();
        w.mode = Mode::Change;
        assert!(!d.observe(w, 0, Some(image(100))).unwrap());
        assert!(!d.observe(w, 500, None).unwrap());
        assert!(d.observe(w, 600, Some(image(100))).unwrap());
    }
}
