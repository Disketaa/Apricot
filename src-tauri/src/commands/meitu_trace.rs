use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::meitu_video::{HEIGHT, LatestFrame, WIDTH};

static RUN: AtomicU64 = AtomicU64::new(0);
static EVENT: AtomicU64 = AtomicU64::new(0);

fn enabled() -> bool {
    std::env::var("APRICOT_RETOUCH_TRACE").as_deref() == Ok("1")
}

pub(super) fn start_run() {
    if enabled() {
        let run = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        RUN.store(run, Ordering::Relaxed);
        eprintln!(
            "[retouch-trace] run={run} root={}",
            std::env::temp_dir()
                .join("apricot-retouch-traces")
                .display()
        );
    }
}

struct Frame {
    rgba: Vec<u8>,
    sequence: u64,
    received: Instant,
}

fn snapshot(source: &Mutex<LatestFrame>) -> Option<Frame> {
    let frame = source.try_lock().ok()?;
    Some(Frame {
        rgba: (!frame.rgba.is_empty()).then(|| frame.rgba.clone())?,
        sequence: frame.sequence,
        received: frame.received?,
    })
}

pub(super) struct TapTrace {
    source: Arc<Mutex<LatestFrame>>,
    before: Option<Frame>,
    worker: usize,
    user: u32,
    display: u32,
    coords: (i32, i32),
    run: u64,
    event: u64,
}

pub(super) fn before_tap(worker: usize, coords: (i32, i32)) -> Option<TapTrace> {
    if !enabled() {
        return None;
    }
    let Some((user, display, source)) = super::meitu_live_capture::trace_source() else {
        eprintln!(
            "[retouch-trace] worker={worker} coordinates={coords:?} frame source unavailable"
        );
        return None;
    };
    let before = snapshot(&source);
    Some(TapTrace {
        source,
        before,
        worker,
        user,
        display,
        coords,
        run: RUN.load(Ordering::Relaxed),
        event: EVENT.fetch_add(1, Ordering::Relaxed),
    })
}

impl TapTrace {
    pub(super) fn after_tap(self, success: bool) {
        let completed = Instant::now();
        let worker = self.worker;
        if let Err(error) = std::thread::Builder::new().name("retouch-trace".into()).spawn(move || {
            let directory = std::env::temp_dir().join("apricot-retouch-traces")
                .join(format!("run-{}", self.run)).join(format!("worker-{}", self.worker))
                .join(format!("tap-{}", self.event));
            if let Err(error) = std::fs::create_dir_all(&directory) {
                eprintln!("[retouch-trace] worker={} display={} directory error={error}", self.worker, self.display);
                return;
            }
            let save = |label: &str, frame: Option<Frame>| {
                let Some(frame) = frame else {
                    eprintln!("[retouch-trace] worker={} user={} display={} tap={:?} {label} frame unavailable", self.worker, self.user, self.display, self.coords);
                    return;
                };
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                let unix_ms = now.saturating_sub(frame.received.elapsed()).as_millis();
                let path = directory.join(format!("{label}-seq-{}.png", frame.sequence));
                let result = image::save_buffer(&path, &frame.rgba, WIDTH, HEIGHT, image::ColorType::Rgba8);
                eprintln!("[retouch-trace] worker={} user={} display={} tap={:?} success={success} phase={label} sequence={} frame_unix_ms={unix_ms} path={} result={result:?}", self.worker, self.user, self.display, self.coords, frame.sequence, path.display());
            };
            save("before", self.before);
            for (label, delay) in [("after-300ms", 300), ("after-1000ms", 1000)] {
                let target = completed + Duration::from_millis(delay);
                let deadline = if delay == 300 {
                    completed + Duration::from_millis(1000)
                } else {
                    target + Duration::from_secs(2)
                };
                let mut found = None;
                while Instant::now() < deadline {
                    if Instant::now() < target {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    if let Some(frame) = snapshot(&self.source)
                        && frame.received >= target {
                            found = Some(frame);
                            break;
                        }
                    std::thread::sleep(Duration::from_millis(10));
                }
                save(label, found);
            }
        }) {
            eprintln!("[retouch-trace] worker={worker} thread error={error}");
        }
    }
}
