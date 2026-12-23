use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::{
    adb_connection::{adb_cmd, describe_result, run_command},
    meitu_control::{TouchAction, touch_packet},
    meitu_live_capture::TimedPixels,
    meitu_video::{self, LatestFrame},
};

use super::meitu_hierarchy::HierarchySession;
const STAY_AWAKE_SETTING: &str = "stay_on_while_plugged_in";
static STAY_AWAKE: Mutex<Option<(usize, String)>> = Mutex::new(None);

// Cached project frame: (width, height, rgba, sequence).
type CachedFrame = (u32, u32, Vec<u8>, u64);

// Aggregated device-side counters reported once after a benchmark run, not
// per frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DisplayCounters {
    pub acquired_frames: u64,
    pub converted_frames: u64,
    pub conversion_micros: u64,
}

// Parses a "STATS <acquired> <converted> <conversion_nanos>" response line.
fn parse_stats(header: &str) -> Result<DisplayCounters, String> {
    let fields = header
        .strip_prefix("STATS ")
        .ok_or_else(|| format!("Unexpected ImageReader stats response: {header:?}"))?;
    let mut fields = fields.split_whitespace();
    let acquired_frames = fields
        .next()
        .ok_or("Missing ImageReader acquired count")?
        .parse::<u64>()
        .map_err(|error| format!("Invalid ImageReader acquired count: {error}"))?;
    let converted_frames = fields
        .next()
        .ok_or("Missing ImageReader converted count")?
        .parse::<u64>()
        .map_err(|error| format!("Invalid ImageReader converted count: {error}"))?;
    let conversion_nanos = fields
        .next()
        .ok_or("Missing ImageReader conversion time")?
        .parse::<u64>()
        .map_err(|error| format!("Invalid ImageReader conversion time: {error}"))?;
    Ok(DisplayCounters {
        acquired_frames,
        converted_frames,
        conversion_micros: conversion_nanos / 1000,
    })
}

// Answer to a `latest` probe, filtered on the device side by the consumer's
// last seen sequence.
enum LatestSnapshot {
    // The display has not produced any frame yet.
    Empty,
    // The cached sequence is not newer than the consumer's last seen one.
    Unchanged,
    Frame(CachedFrame),
}

pub(super) enum ObservationRequest {
    Start,
    Snapshot(u64),
    Stop,
}

pub(super) enum ObservationResponse {
    Started(u64),
    Snapshot {
        published: u64,
        acquired: u64,
        rgba: Option<Vec<u8>>,
    },
    Stopped,
}

#[derive(Default)]
struct CaptureTrace {
    session: String,
    adb: Option<PathBuf>,
    display: u32,
    worker: usize,
    user: u32,
    helper_pid: Arc<std::sync::atomic::AtomicU32>,
    sequence: u64,
    command: &'static str,
    sent_unix_ms: u128,
    sent_at: Option<Instant>,
    last_header_unix_ms: u128,
    last_read_error: Option<(usize, bool)>,
    errors_logged: u8,
    probe_started: bool,
}

fn unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

impl CaptureTrace {
    fn send(&mut self, command: &'static str) {
        self.sequence += 1;
        self.command = command;
        self.sent_unix_ms = unix_ms();
        self.sent_at = Some(Instant::now());
    }

    fn header_error(&mut self, error: &std::io::Error, bytes: usize, pending: bool) {
        let (bytes, pending) = *self.last_read_error.insert((bytes, pending));
        let Some(adb) = self.adb.as_ref() else { return };
        if self.errors_logged == 8 {
            return;
        }
        self.errors_logged += 1;
        let observed_at = unix_ms();
        let helper = self.helper_pid.load(std::sync::atomic::Ordering::Relaxed);
        eprintln!(
            "[display.capture-trace] host_observed_unix_ms={observed_at} worker_id={} user_id={} display_id={} session={} helper_pid={helper} seq={} command={} send_unix_ms={} elapsed_ms={} last_header_unix_ms={} partial_header_bytes={bytes} pending={pending} errno={:?}",
            self.worker,
            self.user,
            self.display,
            self.session,
            self.sequence,
            self.command,
            self.sent_unix_ms,
            self.sent_at.map_or(0, |time| time.elapsed().as_millis()),
            self.last_header_unix_ms,
            error.raw_os_error(),
        );
        if self.probe_started || !is_read_timeout(error) {
            return;
        }
        self.probe_started = true;
        let adb = adb.clone();
        let session = self.session.clone();
        let display = self.display;
        let sequence = self.sequence;
        // Never delay the operation or join this failure-only status probe on teardown.
        let _ = thread::Builder::new().name("image-reader-status".into()).spawn(move || {
            let start = unix_ms();
            let state = run_command(adb_cmd(&adb).arg("get-state"), Duration::from_millis(650));
            let (transport, helper_status) = if state.success && state.stdout.trim() == "device" {
                let helper_status = if helper == 0 {
                    "unknown"
                } else {
                    let result = run_command(
                        adb_cmd(&adb).args(["shell", "ps", "-p", &helper.to_string(), "-o", "ARGS"]),
                        Duration::from_millis(650),
                    );
                    if result.success && result.stdout.lines().any(|line| {
                        line.split_whitespace().any(|word| word == "ApricotDisplay")
                            && line.split_whitespace().any(|word| word == session)
                    }) {
                        "observed"
                    } else if result.timed_out {
                        "unknown"
                    } else {
                        "not_observed"
                    }
                };
                ("online", helper_status)
            } else if state.timed_out {
                ("timeout", "unknown")
            } else {
                ("not_verified", "unknown")
            };
            eprintln!(
                "[display.capture-trace] phase=status session={session} display_id={display} seq={sequence} helper_pid={helper} host_timeout_unix_ms={observed_at} probe_start_unix_ms={start} probe_end_unix_ms={} adb={transport} helper={helper_status} teardown_may_have_started=true",
                unix_ms()
            );
        });
    }
}

struct ProjectChannel {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    broken: bool,
    // Set after a header timeout: the abandoned request may still deliver a
    // delayed response, so the next command must drain it before sending.
    pending_response: bool,
    trace: CaptureTrace,
}

// Header answers are tiny: one second is enough to decide the device is not
// going to answer this request right now.
const LATEST_HEADER_TIMEOUT: Duration = Duration::from_millis(1000);
// Per-read slice for RGBA payload transfers.
const PAYLOAD_READ_TIMEOUT: Duration = Duration::from_millis(500);
// A ~1.2MB payload must survive transient WSA stalls: keep reading while the
// transfer makes progress, and only fail when the whole budget is exhausted.
const PAYLOAD_TRANSFER_BUDGET: Duration = Duration::from_secs(5);

fn is_read_timeout(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

// Outcome of reading one response header line.
enum HeaderRead {
    Line(String),
    // Timed out before any byte of the response arrived: nothing was consumed
    // from the stream, so it stays protocol-synchronized and the request can
    // simply be abandoned without poisoning the channel.
    CleanTimeout(std::io::Error),
    Fatal(String),
}

impl ProjectChannel {
    // Reads one '\n'-terminated line manually: unlike `read_line`, the
    // per-byte progress stays visible when a socket timeout interrupts the
    // read, which is what makes the clean-timeout detection sound.
    fn read_header(&mut self) -> HeaderRead {
        let mut line = Vec::new();
        loop {
            match self.reader.fill_buf() {
                Ok([]) => {
                    return HeaderRead::Fatal("ImageReader latest channel closed".into());
                }
                Ok(available) => {
                    if let Some(pos) = available.iter().position(|&byte| byte == b'\n') {
                        line.extend_from_slice(&available[..pos]);
                        self.reader.consume(pos + 1);
                        self.trace.last_header_unix_ms = unix_ms();
                        return HeaderRead::Line(String::from_utf8_lossy(&line).into_owned());
                    }
                    line.extend_from_slice(available);
                    let consumed = available.len();
                    self.reader.consume(consumed);
                }
                Err(error) if is_read_timeout(&error) && line.is_empty() => {
                    self.trace.header_error(&error, 0, self.pending_response);
                    return HeaderRead::CleanTimeout(error);
                }
                Err(error) => {
                    self.trace
                        .header_error(&error, line.len(), self.pending_response);
                    let stage = if line.is_empty() {
                        "ImageReader latest read"
                    } else {
                        "ImageReader latest partial header"
                    };
                    return HeaderRead::Fatal(format!("{stage}: {error}"));
                }
            }
        }
    }

    // Parses the payload size of a FRAME header, if the header announces one.
    fn frame_payload_length(header: &str) -> Option<(u64, usize)> {
        let fields = header.strip_prefix("FRAME ")?.split_whitespace();
        let mut fields = fields;
        let sequence = fields.next()?.parse::<u64>().ok()?;
        let length = fields.nth(2)?.parse::<usize>().ok()?;
        Some((sequence, length))
    }

    // Drains the response of a request whose header already timed out. The
    // delayed answer must be consumed (without sending anything) before the
    // next command, or the connection is safely invalidated.
    fn resume_pending(&mut self) -> Result<(), String> {
        if !self.pending_response {
            return Ok(());
        }
        let _ = self
            .reader
            .get_ref()
            .set_read_timeout(Some(LATEST_HEADER_TIMEOUT));
        let header = match self.read_header() {
            HeaderRead::Line(header) => header,
            HeaderRead::CleanTimeout(_) => {
                self.pending_response = false;
                self.broken = true;
                return Err("ImageReader pending response timeout: channel invalidated".into());
            }
            HeaderRead::Fatal(error) => {
                self.pending_response = false;
                self.broken = true;
                return Err(error);
            }
        };
        self.pending_response = false;
        let header = header.trim_end();
        if let Some((sequence, length)) = Self::frame_payload_length(header) {
            // A delayed FRAME carries its RGBA payload on the same stream:
            // discard it too, or every later response would desynchronize.
            self.read_payload(length, sequence, PAYLOAD_TRANSFER_BUDGET)?;
        }
        Ok(())
    }

    fn read_payload(
        &mut self,
        length: usize,
        sequence: u64,
        budget: Duration,
    ) -> Result<Vec<u8>, String> {
        let mut rgba = vec![0; length];
        let mut transferred = 0;
        let deadline = Instant::now() + budget;
        while transferred < length {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.broken = true;
                return Err(format!(
                    "ImageReader payload read: transfer budget exhausted sequence={sequence} transferred={transferred} expected={length}"
                ));
            }
            let _ = self
                .reader
                .get_ref()
                .set_read_timeout(Some(remaining.min(PAYLOAD_READ_TIMEOUT)));
            match self.reader.read(&mut rgba[transferred..]) {
                Ok(0) => {
                    self.broken = true;
                    return Err(format!(
                        "ImageReader payload read: unexpected EOF sequence={sequence} transferred={transferred} expected={length}"
                    ));
                }
                Ok(count) => transferred += count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                // A timed-out read consumed no bytes from the stream: the same
                // request is still in flight, so keep reading until the budget
                // runs out instead of poisoning the channel.
                Err(error) if is_read_timeout(&error) => continue,
                Err(error) => {
                    self.broken = true;
                    return Err(format!(
                        "ImageReader payload read: {error} sequence={sequence} transferred={transferred} expected={length}"
                    ));
                }
            }
        }
        Ok(rgba)
    }

    fn observe(&mut self, request: ObservationRequest) -> Result<ObservationResponse, String> {
        if self.broken {
            return Err("ImageReader capture channel is closed".into());
        }
        self.resume_pending()?;
        let command = match request {
            ObservationRequest::Start => "observe start\n".into(),
            ObservationRequest::Snapshot(cursor) => format!("observe snapshot {cursor}\n"),
            ObservationRequest::Stop => "observe stop\n".into(),
        };
        self.trace.send(match request {
            ObservationRequest::Start => "observe-start",
            ObservationRequest::Snapshot(_) => "observe-snapshot",
            ObservationRequest::Stop => "observe-stop",
        });
        self.writer
            .write_all(command.as_bytes())
            .and_then(|_| self.writer.flush())
            .map_err(|error| {
                self.broken = true;
                format!("ImageReader observation write: {error}")
            })?;
        self.reader
            .get_ref()
            .set_read_timeout(Some(LATEST_HEADER_TIMEOUT))
            .map_err(|error| format!("ImageReader observation timeout: {error}"))?;
        let header = match self.read_header() {
            HeaderRead::Line(header) => header,
            HeaderRead::CleanTimeout(error) => {
                self.pending_response = true;
                return Err(format!(
                    "ImageReader observation header timeout: display={} session={} helper_pid={} seq={} cmd={} send_ms={} last_header_ms={} errno={:?}; {error}",
                    self.trace.display,
                    self.trace.session,
                    self.trace
                        .helper_pid
                        .load(std::sync::atomic::Ordering::Relaxed),
                    self.trace.sequence,
                    self.trace.command,
                    self.trace.sent_unix_ms,
                    self.trace.last_header_unix_ms,
                    error.raw_os_error(),
                ));
            }
            HeaderRead::Fatal(error) => {
                self.broken = true;
                return Err(error);
            }
        };
        let header = header.trim_end();
        if let Some(error) = header.strip_prefix("ERROR ") {
            return Err(error.into());
        }
        match request {
            ObservationRequest::Start => {
                if let Some(acquired) = header
                    .strip_prefix("OBSERVING ")
                    .and_then(|s| s.parse().ok())
                {
                    return Ok(ObservationResponse::Started(acquired));
                }
            }
            ObservationRequest::Stop if header == "OBSERVATION_STOPPED" => {
                return Ok(ObservationResponse::Stopped);
            }
            ObservationRequest::Snapshot(cursor) => {
                // Use the ordinary FRAME header prefix so resume_pending can
                // drain both capture and observation payloads after timeout.
                let mut fields = header.split_whitespace();
                let parsed = (|| {
                    if fields.next()? != "FRAME" {
                        return None;
                    }
                    let published = fields.next()?.parse::<u64>().ok()?;
                    let width = fields.next()?.parse::<u32>().ok()?;
                    let height = fields.next()?.parse::<u32>().ok()?;
                    let length = fields.next()?.parse::<usize>().ok()?;
                    let acquired = fields.next()?.parse::<u64>().ok()?;
                    let expected = (meitu_video::WIDTH * meitu_video::HEIGHT * 4) as usize;
                    (width == meitu_video::WIDTH
                        && height == meitu_video::HEIGHT
                        && published <= acquired
                        && length == if published > cursor { expected } else { 0 }
                        && fields.next().is_none())
                    .then_some((published, acquired, length))
                })();
                if let Some((published, acquired, length)) = parsed {
                    let rgba = if length == 0 {
                        None
                    } else {
                        Some(self.read_payload(length, published, PAYLOAD_TRANSFER_BUDGET)?)
                    };
                    return Ok(ObservationResponse::Snapshot {
                        published,
                        acquired,
                        rgba,
                    });
                }
            }
            _ => {}
        }
        // An invalid response could have an unread payload; fail closed.
        self.broken = true;
        Err(format!(
            "Unexpected ImageReader observation response: {header:?}"
        ))
    }

    // Reads the current cached frame without waiting for fresh content.
    // `last_sequence` is the consumer's last seen sequence: the device answers
    // with a lightweight UNCHANGED header when its cached sequence is not
    // newer, so a static screen costs no RGBA transfer. Returns
    // LatestSnapshot::Empty while the display has not produced any frame yet.
    fn latest(&mut self, last_sequence: u64) -> Result<LatestSnapshot, String> {
        if self.broken {
            return Err("ImageReader capture channel is closed".into());
        }
        self.resume_pending()?;
        self.trace.send("latest");
        self.writer
            .write_all(format!("latest {last_sequence}\n").as_bytes())
            .and_then(|_| self.writer.flush())
            .map_err(|error| {
                self.broken = true;
                format!("ImageReader latest write: {error}")
            })?;
        self.reader
            .get_ref()
            .set_read_timeout(Some(LATEST_HEADER_TIMEOUT))
            .map_err(|error| format!("ImageReader latest timeout: {error}"))?;
        let header = match self.read_header() {
            HeaderRead::Line(header) => header,
            HeaderRead::CleanTimeout(error) => {
                self.pending_response = true;
                return Err(format!("ImageReader latest header timeout: {error}"));
            }
            HeaderRead::Fatal(error) => {
                self.broken = true;
                return Err(error);
            }
        };
        let header = header.trim_end();
        if header == "EMPTY" {
            return Ok(LatestSnapshot::Empty);
        }
        if let Some(error) = header.strip_prefix("ERROR ") {
            return Err(error.to_owned());
        }
        if header.strip_prefix("UNCHANGED ").is_some() {
            return Ok(LatestSnapshot::Unchanged);
        }
        let fields = header
            .strip_prefix("FRAME ")
            .ok_or_else(|| format!("Unexpected ImageReader response: {header:?}"))?;
        let mut fields = fields.split_whitespace();
        let sequence = fields
            .next()
            .ok_or("Missing ImageReader sequence")?
            .parse::<u64>()
            .map_err(|error| format!("Invalid ImageReader sequence: {error}"))?;
        let width = fields
            .next()
            .ok_or("Missing ImageReader width")?
            .parse::<u32>()
            .map_err(|error| format!("Invalid ImageReader width: {error}"))?;
        let height = fields
            .next()
            .ok_or("Missing ImageReader height")?
            .parse::<u32>()
            .map_err(|error| format!("Invalid ImageReader height: {error}"))?;
        let length = fields
            .next()
            .ok_or("Missing ImageReader payload length")?
            .parse::<usize>()
            .map_err(|error| format!("Invalid ImageReader payload length: {error}"))?;
        if length > 16 * 1024 * 1024 {
            return Err(format!("ImageReader payload is too large: {length}"));
        }
        let rgba = self.read_payload(length, sequence, PAYLOAD_TRANSFER_BUDGET)?;
        Ok(LatestSnapshot::Frame((width, height, rgba, sequence)))
    }

    fn capture(&mut self, timeout: Duration) -> Result<(u32, u32, Vec<u8>, u64), String> {
        if self.broken {
            return Err("ImageReader capture channel is closed".into());
        }
        self.resume_pending()?;
        self.trace.send("capture");
        self.writer
            .write_all(b"capture\n")
            .and_then(|_| self.writer.flush())
            .map_err(|error| {
                self.broken = true;
                format!("ImageReader capture write: {error}")
            })?;
        self.reader
            .get_ref()
            .set_read_timeout(Some(timeout))
            .map_err(|error| format!("ImageReader capture timeout: {error}"))?;
        let header = match self.read_header() {
            HeaderRead::Line(header) => header,
            HeaderRead::CleanTimeout(error) => {
                self.pending_response = true;
                return Err(format!("ImageReader capture header timeout: {error}"));
            }
            HeaderRead::Fatal(error) => {
                self.broken = true;
                return Err(error);
            }
        };
        let header = header.trim_end();
        if let Some(error) = header.strip_prefix("ERROR ") {
            return Err(error.to_owned());
        }
        let fields = header
            .strip_prefix("FRAME ")
            .ok_or_else(|| format!("Unexpected ImageReader response: {header:?}"))?;
        let mut fields = fields.split_whitespace();
        let sequence = fields
            .next()
            .ok_or("Missing ImageReader sequence")?
            .parse::<u64>()
            .map_err(|error| format!("Invalid ImageReader sequence: {error}"))?;
        let width = fields
            .next()
            .ok_or("Missing ImageReader width")?
            .parse::<u32>()
            .map_err(|error| format!("Invalid ImageReader width: {error}"))?;
        let height = fields
            .next()
            .ok_or("Missing ImageReader height")?
            .parse::<u32>()
            .map_err(|error| format!("Invalid ImageReader height: {error}"))?;
        let length = fields
            .next()
            .ok_or("Missing ImageReader payload length")?
            .parse::<usize>()
            .map_err(|error| format!("Invalid ImageReader payload length: {error}"))?;
        if length > 16 * 1024 * 1024 {
            return Err(format!("ImageReader payload is too large: {length}"));
        }
        let rgba = self.read_payload(length, sequence, timeout)?;
        Ok((width, height, rgba, sequence))
    }

    // Fetches the device-side aggregated counters (acquired frames, converted
    // frames, total conversion time).
    fn stats(&mut self) -> Result<DisplayCounters, String> {
        if self.broken {
            return Err("ImageReader capture channel is closed".into());
        }
        self.resume_pending()?;
        self.trace.send("stats");
        self.writer
            .write_all(b"stats\n")
            .and_then(|_| self.writer.flush())
            .map_err(|error| {
                self.broken = true;
                format!("ImageReader stats write: {error}")
            })?;
        self.reader
            .get_ref()
            .set_read_timeout(Some(LATEST_HEADER_TIMEOUT))
            .map_err(|error| format!("ImageReader stats timeout: {error}"))?;
        let header = match self.read_header() {
            HeaderRead::Line(header) => header,
            HeaderRead::CleanTimeout(error) => {
                self.pending_response = true;
                return Err(format!("ImageReader stats header timeout: {error}"));
            }
            HeaderRead::Fatal(error) => {
                self.broken = true;
                return Err(error);
            }
        };
        parse_stats(header.trim_end())
    }
}

pub(super) struct AndroidDisplay {
    pub id: u32,
    pub user_id: u32,
    worker_id: usize,
    pub latest: Arc<Mutex<LatestFrame>>,
    adb: PathBuf,
    remote: String,
    port: Option<u16>,
    server: Option<Child>,
    socket: Option<TcpStream>,
    control: Option<TcpStream>,
    threads: Vec<JoinHandle<()>>,
    keeps_device_awake: bool,
    started: Instant,
    drop_reason: &'static str,
    project: bool,
    project_channel: Option<Mutex<ProjectChannel>>,
    pub(super) hierarchy: Option<Arc<HierarchySession>>,
}

impl AndroidDisplay {
    #[cfg(test)]
    pub(super) fn test_project_display(id: u32, user_id: u32, error: Option<&str>) -> Self {
        let latest = Arc::new(Mutex::new(LatestFrame::default()));
        latest.lock().unwrap().error = error.map(str::to_owned);
        Self {
            id,
            user_id,
            latest,
            adb: PathBuf::new(),
            remote: String::new(),
            port: None,
            server: None,
            socket: None,
            control: None,
            threads: Vec::new(),
            keeps_device_awake: false,
            started: Instant::now(),
            drop_reason: "test",
            worker_id: crate::commands::meitu_worker::index(),
            project: true,
            project_channel: None,
            hierarchy: None,
        }
    }

    pub fn start(adb: &Path, user_id: u32) -> Result<Self, String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .subsec_nanos()
            & 0x7fff_ffff;
        let scid = format!("{nonce:08x}");
        let mut display = Self {
            id: 0,
            user_id,
            latest: Arc::default(),
            adb: adb.to_owned(),
            remote: format!("/data/local/tmp/apricot-scrcpy-{scid}.jar"),
            port: None,
            server: None,
            socket: None,
            control: None,
            threads: Vec::new(),
            keeps_device_awake: false,
            started: Instant::now(),
            drop_reason: "initialization_incomplete",
            worker_id: crate::commands::meitu_worker::index(),
            project: false,
            project_channel: None,
            hierarchy: None,
        };
        let initialized: Result<(), String> = (|| {
            let resource = std::env::temp_dir().join(format!("apricot-scrcpy-{scid}.jar"));
            std::fs::write(
                &resource,
                include_bytes!("../../resources/scrcpy/scrcpy-server"),
            )
            .map_err(|error| error.to_string())?;
            let pushed = display.command(&["push", &resource.to_string_lossy(), &display.remote]);
            let _ = std::fs::remove_file(&resource);
            pushed?;
            let hierarchy = resource.with_extension("ui.jar");
            std::fs::write(
                &hierarchy,
                include_bytes!("../../resources/scrcpy/apricot-ui.jar"),
            )
            .map_err(|error| error.to_string())?;
            let pushed = display.command(&[
                "push",
                &hierarchy.to_string_lossy(),
                &display.hierarchy_path(),
            ]);
            let _ = std::fs::remove_file(hierarchy);
            pushed?;

            let port = display
                .command(&["forward", "tcp:0", &format!("localabstract:scrcpy_{scid}")])?
                .trim()
                .parse::<u16>()
                .map_err(|error| format!("ADB forward port: {error}"))?;
            display.port = Some(port);
            let mut server = adb_cmd(adb)
                .args([
                    "shell",
                    &format!("CLASSPATH={}", display.remote),
                    "app_process",
                    "/",
                    "com.genymobile.scrcpy.Server",
                    "5.1",
                    &format!("scid={scid}"),
                    "tunnel_forward=true",
                    "new_display=374x806/160",
                    "audio=false",
                    "control=true",
                    "clipboard_autosync=false",
                    "power_on=false",
                    "video_codec=h264",
                    "send_device_meta=false",
                    "send_dummy_byte=true",
                    "max_fps=30",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("Starting scrcpy: {error}"))?;
            let stdout = server.stdout.take().expect("piped scrcpy stdout");
            let stderr = server.stderr.take().expect("piped scrcpy stderr");
            display.server = Some(server);
            display.threads.push(thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    eprintln!("[android] scrcpy stderr: {line}");
                }
            }));
            let (send, receive) = mpsc::channel();
            display.threads.push(thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    eprintln!("[android] {line}");
                    if let Some(id) = line
                        .split_once("(id=")
                        .and_then(|(_, tail)| tail.strip_suffix(')'))
                        .and_then(|id| id.parse::<u32>().ok())
                        .filter(|id| *id != 0)
                    {
                        let _ = send.send(id);
                    }
                }
            }));
            let deadline = Instant::now() + Duration::from_secs(10);
            let socket = loop {
                let socket = TcpStream::connect_timeout(
                    &([127, 0, 0, 1], port).into(),
                    Duration::from_millis(300),
                );
                if let Ok(mut socket) = socket {
                    // ADB accepts before the Android endpoint exists. Wait for the scrcpy handshake.
                    socket
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .map_err(|e| e.to_string())?;
                    let mut dummy = [255];
                    if socket.read_exact(&mut dummy).is_ok() && dummy == [0] {
                        socket.set_read_timeout(None).map_err(|e| e.to_string())?;
                        break socket;
                    }
                }
                if Instant::now() >= deadline {
                    return Err("Timed out connecting to scrcpy video".into());
                }
                thread::sleep(Duration::from_millis(50));
            };
            display.socket = Some(socket.try_clone().map_err(|error| error.to_string())?);
            // The dummy byte is sent only on the first socket. The server accepts
            // control next, then starts the virtual display and video encoder.
            let control =
                TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2))
                    .map_err(|error| format!("Connecting to scrcpy control: {error}"))?;
            control
                .set_nodelay(true)
                .map_err(|error| error.to_string())?;
            control
                .set_write_timeout(Some(Duration::from_millis(250)))
                .map_err(|error| error.to_string())?;
            display.control = Some(control);
            display.id = receive
                .recv_timeout(Duration::from_secs(5))
                .map_err(|error| format!("scrcpy virtual display ID: {error}"))?;
            let latest = display.latest.clone();
            let id = display.id;
            display.threads.push(thread::spawn(move || {
                meitu_video::receive(socket, latest, id)
            }));
            display.hierarchy = Some(HierarchySession::start(
                adb,
                display.hierarchy_path(),
                display.worker_id,
                user_id,
                display.id,
            )?);
            display.keep_awake()?;
            Ok(())
        })();
        if let Err(error) = initialized {
            eprintln!(
                "[android] display={} user={} initialization failed before cleanup: {error}",
                display.id, display.user_id
            );
            return Err(error);
        }
        display.drop_reason = "session_released";
        Ok(display)
    }

    pub fn start_project(adb: &Path, user_id: u32) -> Result<Self, String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .subsec_nanos()
            & 0x7fff_ffff;
        let scid = format!("{nonce:08x}");
        let socket_name = format!("apricot_display_{scid}");
        let mut display = Self {
            id: 0,
            user_id,
            latest: Arc::default(),
            adb: adb.to_owned(),
            remote: format!("/data/local/tmp/apricot-scrcpy-{scid}.jar"),
            port: None,
            server: None,
            socket: None,
            control: None,
            threads: Vec::new(),
            keeps_device_awake: false,
            started: Instant::now(),
            drop_reason: "initialization_incomplete",
            worker_id: crate::commands::meitu_worker::index(),
            project: true,
            project_channel: None,
            hierarchy: None,
        };
        let initialized: Result<(), String> = (|| {
            let resource = std::env::temp_dir().join(format!("apricot-scrcpy-{scid}.jar"));
            std::fs::write(
                &resource,
                include_bytes!("../../resources/scrcpy/scrcpy-server"),
            )
            .map_err(|error| error.to_string())?;
            let pushed = display.command(&["push", &resource.to_string_lossy(), &display.remote]);
            let _ = std::fs::remove_file(&resource);
            pushed?;
            let hierarchy = resource.with_extension("ui.jar");
            std::fs::write(
                &hierarchy,
                include_bytes!("../../resources/scrcpy/apricot-ui.jar"),
            )
            .map_err(|error| error.to_string())?;
            let pushed = display.command(&[
                "push",
                &hierarchy.to_string_lossy(),
                &display.hierarchy_path(),
            ]);
            let _ = std::fs::remove_file(hierarchy);
            pushed?;

            let port = display
                .command(&["forward", "tcp:0", &format!("localabstract:{socket_name}")])
                .map_err(|error| format!("ADB forward: {error}"))?
                .trim()
                .parse::<u16>()
                .map_err(|error| format!("ADB forward port: {error}"))?;
            display.port = Some(port);
            let classpath = format!("{}:{}", display.hierarchy_path(), display.remote);
            let mut server = adb_cmd(adb)
                .args([
                    "shell",
                    &format!("CLASSPATH={classpath}"),
                    "app_process",
                    "/",
                    "ApricotDisplay",
                    &socket_name,
                    &super::meitu_worker::index().to_string(),
                    &user_id.to_string(),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("Starting ImageReader display: {error}"))?;
            let stderr = server.stderr.take().expect("piped display stderr");
            display.server = Some(server);
            let helper_pid = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let helper_pid_reader = helper_pid.clone();
            display.threads.push(thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if let Some(pid) = line
                        .strip_prefix("[display.capture-trace] helper_pid=")
                        .and_then(|line| line.split_whitespace().next())
                        .and_then(|pid| pid.parse().ok())
                    {
                        helper_pid_reader.store(pid, std::sync::atomic::Ordering::Relaxed);
                    }
                    eprintln!("[android] ImageReader display stderr: {line}");
                }
            }));

            let deadline = Instant::now() + Duration::from_secs(10);
            let (reader, writer, id) = loop {
                if let Ok(writer) = TcpStream::connect_timeout(
                    &([127, 0, 0, 1], port).into(),
                    Duration::from_millis(300),
                ) {
                    writer
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .map_err(|error| error.to_string())?;
                    let mut reader =
                        BufReader::new(writer.try_clone().map_err(|error| error.to_string())?);
                    let mut header = String::new();
                    if reader.read_line(&mut header).is_ok()
                        && let Some(id) = header
                            .trim_end()
                            .strip_prefix("APRICOT_DISPLAY ")
                            .and_then(|value| value.parse::<u32>().ok())
                            .filter(|id| *id != 0)
                    {
                        break (reader, writer, id);
                    }
                }
                if Instant::now() >= deadline {
                    return Err("Timed out connecting to ImageReader display".into());
                }
                thread::sleep(Duration::from_millis(50));
            };
            display.id = id;
            display.project_channel = Some(Mutex::new(ProjectChannel {
                reader,
                writer,
                broken: false,
                pending_response: false,
                trace: CaptureTrace {
                    session: socket_name,
                    adb: Some(adb.to_owned()),
                    worker: display.worker_id,
                    user: user_id,
                    display: id,
                    helper_pid,
                    ..Default::default()
                },
            }));
            display.hierarchy = Some(HierarchySession::start(
                adb,
                display.hierarchy_path(),
                display.worker_id,
                user_id,
                display.id,
            )?);
            display.keep_awake()?;
            Ok(())
        })();
        if let Err(error) = initialized {
            eprintln!(
                "[android] display={} user={} ImageReader initialization failed before cleanup: {error}",
                display.id, display.user_id
            );
            return Err(error);
        }
        display.drop_reason = "session_released";
        Ok(display)
    }

    pub fn is_project(&self) -> bool {
        self.project
    }

    // Non-blocking monitoring snapshot. Returns None when the shared channel
    // is busy with a diagnostic capture, so monitoring never queues behind it.
    // `last_sequence` is the consumer's last seen sequence; the device skips
    // the RGBA transfer when its cached frame is not newer. Fresh frames
    // update the shared `latest` cache reused by diagnostics.
    pub(super) fn visual_probe(&self, sequence: u64) -> Result<Option<TimedPixels>, String> {
        let mut channel = self
            .project_channel
            .as_ref()
            .ok_or("Нет канала захвата")?
            .lock()
            .map_err(|e| e.to_string())?;
        match channel.latest(sequence)? {
            LatestSnapshot::Empty => Err("Нет кадра Meitu".into()),
            LatestSnapshot::Unchanged => Ok(None),
            LatestSnapshot::Frame((w, h, data, next)) => {
                Ok(Some((w as i32, h as i32, data, next, Some(Instant::now()))))
            }
        }
    }

    pub fn try_latest_frame(
        &self,
        last_sequence: u64,
    ) -> Option<Result<Option<TimedPixels>, String>> {
        let channel = self.project_channel.as_ref()?;
        let mut guard = channel.try_lock().ok()?;
        let started = Instant::now();
        let result = guard.latest(last_sequence);
        if let Err(error) = &result {
            eprintln!(
                "[display.error] worker_id={} user_id={} display_id={} stage=latest elapsed_ms={} error={error}",
                self.worker_id,
                self.user_id,
                self.id,
                started.elapsed().as_millis()
            );
        }
        Some(match result {
            Ok(LatestSnapshot::Empty) => Ok(None),
            Ok(LatestSnapshot::Unchanged) => {
                // An unchanged response carries no pixels or timestamp, so the
                // cached frame (sequence, rgba, received) must stay as-is.
                if let Ok(mut latest) = self.latest.lock() {
                    latest.error = None;
                }
                Ok(None)
            }
            Ok(LatestSnapshot::Frame((width, height, rgba, sequence))) => {
                if let Ok(mut latest) = self.latest.lock() {
                    if latest.sequence < sequence {
                        latest.rgba = rgba.clone();
                        latest.sequence = sequence;
                        latest.received = Some(Instant::now());
                    }
                    latest.error = None;
                }
                Ok(Some((
                    width as i32,
                    height as i32,
                    rgba,
                    sequence,
                    Some(Instant::now()),
                )))
            }
            Err(error) => {
                if let Ok(mut latest) = self.latest.lock() {
                    latest.error.get_or_insert_with(|| error.clone());
                }
                Err(format!("display={} latest: {error}", self.id))
            }
        })
    }

    pub fn capture(&self, timeout: Duration) -> Result<(i32, i32, Vec<u8>, u64), String> {
        if !self.project {
            return Err("Live display does not use ImageReader capture".into());
        }
        let mut channel = self
            .project_channel
            .as_ref()
            .ok_or("ImageReader capture channel is unavailable")?
            .lock()
            .map_err(|error| error.to_string())?;
        let started = Instant::now();
        let result = channel.capture(timeout);
        if let Err(error) = &result {
            eprintln!(
                "[display.error] worker_id={} user_id={} display_id={} stage=capture elapsed_ms={} error={error}",
                self.worker_id,
                self.user_id,
                self.id,
                started.elapsed().as_millis()
            );
        }
        drop(channel);
        match result {
            Ok((width, height, rgba, sequence)) => {
                if let Ok(mut frame) = self.latest.lock() {
                    if frame.sequence != sequence {
                        frame.rgba = rgba.clone();
                        frame.sequence = sequence;
                        frame.received = Some(Instant::now());
                    } else if frame.rgba.is_empty() {
                        frame.rgba = rgba.clone();
                    }
                    frame.error = None;
                }
                Ok((width as i32, height as i32, rgba, sequence))
            }
            Err(error) => {
                if error == "timed out waiting for a fresh ImageReader frame"
                    || error == "timed out waiting for an ImageReader frame"
                {
                    return Err(format!("display={} capture: {error}", self.id));
                }
                if let Ok(mut frame) = self.latest.lock() {
                    frame.error.get_or_insert_with(|| error.clone());
                }
                Err(format!("display={} capture: {error}", self.id))
            }
        }
    }

    pub(super) fn observe(
        &self,
        request: ObservationRequest,
    ) -> Result<ObservationResponse, String> {
        self.project_channel
            .as_ref()
            .ok_or("ImageReader observation channel is unavailable")?
            .lock()
            .map_err(|error| error.to_string())?
            .observe(request)
    }

    pub(super) fn mark_stopped(&mut self) {
        self.drop_reason = "stop_display";
    }

    // Aggregated device-side counters for the project display; None when this
    // is not a project display.
    pub fn project_counters(&self) -> Option<Result<DisplayCounters, String>> {
        let channel = self.project_channel.as_ref()?;
        let mut guard = channel.lock().ok()?;
        let started = Instant::now();
        let result = guard.stats();
        if let Err(error) = &result {
            eprintln!(
                "[display.error] worker_id={} user_id={} display_id={} stage=stats elapsed_ms={} error={error}",
                self.worker_id,
                self.user_id,
                self.id,
                started.elapsed().as_millis()
            );
        }
        Some(result)
    }

    pub fn touch(&self, action: TouchAction, point: (i32, i32)) -> Result<(), String> {
        let mut socket = self.control.as_ref().ok_or("scrcpy control unavailable")?;
        socket
            .write_all(&touch_packet(action, point))
            .map_err(|error| {
                // A partial packet cannot be retried on this stream.
                let _ = socket.shutdown(Shutdown::Both);
                format!("scrcpy control: {error}")
            })
    }

    fn keep_awake(&mut self) -> Result<(), String> {
        let mut lease = STAY_AWAKE.lock().map_err(|error| error.to_string())?;
        if let Some((users, _)) = lease.as_mut() {
            *users += 1;
            self.keeps_device_awake = true;
            return Ok(());
        }
        let previous = self.command(&["shell", "settings", "get", "global", STAY_AWAKE_SETTING])?;
        let previous = previous.trim();
        if previous != "null" && previous.parse::<u32>().is_err() {
            return Err(format!("Unexpected WSA stay-awake setting: {previous:?}"));
        }
        *lease = Some((1, previous.to_owned()));
        self.keeps_device_awake = true;
        let wake = Instant::now();
        // WSA presents AC power to Android. The power service wakes Android
        // and keeps it interactive for the lifetime of the virtual display.
        self.command(&["shell", "svc", "power", "stayon", "true"])?;
        eprintln!(
            "[macro.perf] display={} session_wake_ms={}",
            self.id,
            wake.elapsed().as_millis()
        );
        Ok(())
    }

    pub fn hierarchy_path(&self) -> String {
        format!("{}.ui", self.remote)
    }

    fn command(&self, args: &[&str]) -> Result<String, String> {
        let mut command = adb_cmd(&self.adb);
        command.args(args);
        let result = run_command(&mut command, Duration::from_secs(8));
        if result.success {
            Ok(result.stdout)
        } else {
            Err(format!("ADB {args:?}: {}", describe_result(&result)))
        }
    }
}

impl Drop for AndroidDisplay {
    fn drop(&mut self) {
        let frame = self.latest.lock().ok().map(|frame| {
            (
                frame.sequence,
                frame.received.map(|time| time.elapsed().as_millis()),
                frame.error.clone(),
            )
        });
        eprintln!(
            "[android] display={} user={} drop reason={} lifetime_ms={} unix_ms={} frame={frame:?} panicking={}",
            self.id,
            self.user_id,
            self.drop_reason,
            self.started.elapsed().as_millis(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            std::thread::panicking()
        );
        if let Some(hierarchy) = self.hierarchy.take() {
            hierarchy.close();
        }
        if let Some(channel) = self.project_channel.take()
            && let Ok(channel) = channel.into_inner()
        {
            drop(channel);
        }
        if let Some(socket) = self.control.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(mut server) = self.server.take() {
            let _ = server.kill();
            let _ = server.wait();
        }
        if let Some(port) = self.port.take() {
            let _ = self.command(&["forward", "--remove", &format!("tcp:{port}")]);
        }
        let _ = self.command(&["shell", "rm", "-f", &self.remote, &self.hierarchy_path()]);
        for worker in self.threads.drain(..) {
            let _ = worker.join();
        }
        if self.keeps_device_awake
            && let Ok(mut lease) = STAY_AWAKE.lock()
            && let Some((users, _)) = lease.as_mut()
        {
            *users -= 1;
            if *users > 0 {
                return;
            }
            let (_, previous) = lease.take().expect("last stay-awake user");
            let mut args = vec!["shell", "settings"];
            if previous == "null" {
                args.extend(["delete", "global", STAY_AWAKE_SETTING]);
            } else {
                args.extend(["put", "global", STAY_AWAKE_SETTING, &previous]);
            }
            if let Err(error) = self.command(&args) {
                eprintln!(
                    "[android] display={} restoring stay-awake setting: {error}",
                    self.id
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    type ProbedFrame = Option<Result<Option<TimedPixels>, String>>;

    // Connects a ProjectChannel to a scripted peer and probes `latest` once
    // with the given consumer sequence.
    fn probe_latest(
        script: impl FnOnce(&mut TcpStream, &str) + Send + 'static,
        sequence: u64,
    ) -> (ProbedFrame, LatestFrame) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            script(&mut stream, &command);
            stream.flush().unwrap();
        });

        let client = TcpStream::connect(address).unwrap();
        let display = std::mem::ManuallyDrop::new(AndroidDisplay {
            id: 1,
            user_id: 0,
            latest: Arc::default(),
            adb: PathBuf::new(),
            remote: String::new(),
            port: None,
            server: None,
            socket: None,
            control: None,
            threads: Vec::new(),
            keeps_device_awake: false,
            started: Instant::now(),
            drop_reason: "test",
            worker_id: crate::commands::meitu_worker::index(),
            project: true,
            hierarchy: None,
            project_channel: Some(Mutex::new(ProjectChannel {
                reader: BufReader::new(client.try_clone().unwrap()),
                writer: client,
                broken: false,
                pending_response: false,
                trace: CaptureTrace::default(),
            })),
        });

        let result = display.try_latest_frame(sequence);
        let cached = display.latest.lock().unwrap().clone();
        server.join().unwrap();
        (result, cached)
    }

    #[test]
    fn observation_socket_transfers_new_frame_and_reuses_coherent_static_snapshot() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let bytes = (meitu_video::WIDTH * meitu_video::HEIGHT * 4) as usize;
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            for (command, header, payload) in [
                ("observe start\n", "OBSERVING 2\n".to_owned(), None),
                (
                    "observe snapshot 2\n",
                    format!("FRAME 3 374 806 {bytes} 4\n"),
                    Some(17),
                ),
                (
                    "observe snapshot 3\n",
                    "FRAME 3 374 806 0 4\n".to_owned(),
                    None,
                ),
                (
                    "observe snapshot 3\n",
                    format!("FRAME 4 374 806 {bytes} 4\n"),
                    Some(23),
                ),
                (
                    "observe snapshot 4\n",
                    "FRAME 4 374 806 0 4\n".to_owned(),
                    None,
                ),
                ("observe stop\n", "OBSERVATION_STOPPED\n".to_owned(), None),
            ] {
                let mut input = String::new();
                reader.read_line(&mut input).unwrap();
                assert_eq!(input, command);
                stream.write_all(header.as_bytes()).unwrap();
                if let Some(pixel) = payload {
                    stream.write_all(&vec![pixel; bytes]).unwrap();
                }
            }
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        assert!(matches!(
            channel.observe(ObservationRequest::Start).unwrap(),
            ObservationResponse::Started(2)
        ));
        for (cursor, seq, pixel) in [
            (2, 3, Some(17)),
            (3, 3, None),
            (3, 4, Some(23)),
            (4, 4, None),
        ] {
            let ObservationResponse::Snapshot {
                published,
                acquired,
                rgba,
            } = channel
                .observe(ObservationRequest::Snapshot(cursor))
                .unwrap()
            else {
                panic!("expected coherent snapshot")
            };
            assert_eq!((published, acquired), (seq, 4));
            assert_eq!(
                rgba.as_ref().map(|pixels| (pixels.len(), pixels[0])),
                pixel.map(|p| (bytes, p))
            );
        }
        assert!(matches!(
            channel.observe(ObservationRequest::Stop).unwrap(),
            ObservationResponse::Stopped
        ));
        assert_eq!(channel.trace.sequence, 6);
        assert_eq!(channel.trace.command, "observe-stop");
        assert!(channel.trace.last_header_unix_ms >= channel.trace.sent_unix_ms);
        assert_eq!(channel.trace.last_read_error, None);
        assert!(!channel.trace.probe_started);
        server.join().unwrap();
    }

    #[test]
    fn latest_unchanged_response_skips_payload_transfer() {
        let (result, cached) = probe_latest(
            |stream, command| {
                assert_eq!(command, "latest 42\n");
                stream.write_all(b"UNCHANGED 42\n").unwrap();
            },
            42,
        );
        // Unchanged is not an error and not an initial empty state: no pixels.
        assert!(matches!(result, Some(Ok(None))));
        // The cached frame must not advance without pixels and a timestamp.
        assert_eq!(cached.sequence, 0);
        assert!(cached.rgba.is_empty());
        assert!(cached.received.is_none());
        assert!(cached.error.is_none());
    }

    #[test]
    fn latest_newer_sequence_transfers_frame_and_updates_cache() {
        let (result, cached) = probe_latest(
            |stream, command| {
                assert_eq!(command, "latest 41\n");
                stream.write_all(b"FRAME 42 2 3 24\n").unwrap();
                let pixels: Vec<u8> = (0..24).collect();
                stream.write_all(&pixels).unwrap();
            },
            41,
        );
        let Some(Ok(Some((width, height, rgba, sequence, received)))) = result else {
            panic!("expected a frame, got {result:?}");
        };
        assert_eq!((width, height, sequence), (2, 3, 42));
        assert_eq!(rgba, (0..24).collect::<Vec<u8>>());
        assert!(received.is_some());
        assert_eq!(cached.sequence, 42);
        assert_eq!(cached.rgba, rgba);
    }

    #[test]
    fn latest_partial_payload_reports_transfer_progress() {
        let (result, _) = probe_latest(
            |stream, _| {
                stream.write_all(b"FRAME 42 2 3 24\n1234567").unwrap();
            },
            41,
        );
        let Some(Err(error)) = result else {
            panic!("expected a payload error");
        };
        assert!(error.contains("transferred=7 expected=24"), "{error}");
        assert!(error.contains("sequence=42"), "{error}");
    }

    #[test]
    fn delayed_stale_response_is_drained_before_the_next_request() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "latest 0\n");
            // The response for the abandoned request arrives only after the
            // client's header timeout has expired.
            thread::sleep(LATEST_HEADER_TIMEOUT + Duration::from_millis(400));
            stream.write_all(b"FRAME 7 1 1 4\nABCD").unwrap();
            stream.flush().unwrap();
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "latest 0\n");
            stream.write_all(b"UNCHANGED 8\n").unwrap();
            stream.flush().unwrap();
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.latest(0).err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(!channel.broken);
        assert!(channel.pending_response);
        // The next request must drain the stale FRAME (header and payload)
        // before sending its own command: it cannot be consumed as the fresh
        // answer, and no stale bytes may remain in the stream.
        assert!(matches!(channel.latest(0), Ok(LatestSnapshot::Unchanged)));
        assert!(!channel.broken);
        assert!(!channel.pending_response);
        server.join().unwrap();
    }

    #[test]
    fn pending_response_that_never_arrives_invalidates_the_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            // The abandoned request never produces a response: the second
            // timeout must invalidate the connection instead of resending.
            thread::sleep(LATEST_HEADER_TIMEOUT * 2 + Duration::from_millis(300));
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.latest(0).err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(channel.pending_response);
        let second = channel.latest(0).err().unwrap();
        assert!(second.contains("pending response timeout"), "{second}");
        assert_eq!(
            (channel.trace.sequence, channel.trace.command),
            (1, "latest")
        );
        assert_eq!(channel.trace.last_read_error, Some((0, true)));
        assert!(channel.broken);
        assert_eq!(
            channel.latest(0).err().unwrap(),
            "ImageReader capture channel is closed"
        );
        server.join().unwrap();
    }

    #[test]
    fn latest_partial_header_response_poisons_the_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            // A partial line without a newline desynchronizes the protocol:
            // after this the channel must refuse every further request.
            stream.write_all(b"FRAME 42").unwrap();
            stream.flush().unwrap();
            thread::sleep(LATEST_HEADER_TIMEOUT * 2);
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.latest(0).err().unwrap();
        assert!(
            first.contains("ImageReader latest partial header"),
            "{first}"
        );
        assert!(channel.broken);
        assert_eq!(
            (channel.trace.sequence, channel.trace.command),
            (1, "latest")
        );
        assert_eq!(channel.trace.last_read_error, Some((8, false)));
        assert_eq!(
            channel.latest(0).err().unwrap(),
            "ImageReader capture channel is closed"
        );
        server.join().unwrap();
    }

    #[test]
    fn payload_transfer_budget_exhaustion_breaks_channel_mid_frame() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            // A started but stalled payload can never resynchronize: the
            // budget must end the request and poison the channel.
            stream.write_all(b"FRAME 42 2 3 24\n1234").unwrap();
            stream.flush().unwrap();
            thread::sleep(PAYLOAD_TRANSFER_BUDGET + Duration::from_millis(500));
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let error = channel.latest(0).err().unwrap();
        assert!(error.contains("transfer budget exhausted"), "{error}");
        assert!(error.contains("transferred=4 expected=24"), "{error}");
        assert!(channel.broken);
        server.join().unwrap();
    }

    #[test]
    fn broken_channel_preserves_first_payload_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut command = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut command)
                .unwrap();
            stream.write_all(b"FRAME 42 2 3 24\n1234567").unwrap();
        });
        let client = TcpStream::connect(address).unwrap();
        let mut display =
            std::mem::ManuallyDrop::new(AndroidDisplay::test_project_display(88, 10, None));
        display.project_channel = Some(Mutex::new(ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        }));
        let first = display.try_latest_frame(0).unwrap().unwrap_err();
        assert!(first.contains("transferred=7 expected=24"), "{first}");
        let second = display.try_latest_frame(0).unwrap().unwrap_err();
        assert!(second.contains("channel is closed"));
        assert!(
            display
                .latest
                .lock()
                .unwrap()
                .error
                .as_deref()
                .unwrap()
                .contains("transferred=7 expected=24")
        );
        server.join().unwrap();
    }

    #[test]
    fn latest_before_first_frame_reports_empty_state() {
        let (result, cached) = probe_latest(
            |stream, command| {
                assert_eq!(command, "latest 0\n");
                stream.write_all(b"EMPTY\n").unwrap();
            },
            0,
        );
        assert!(matches!(result, Some(Ok(None))));
        assert_eq!(cached.sequence, 0);
        assert!(cached.error.is_none());
    }

    #[test]
    fn latest_capture_error_is_distinguished_from_unchanged() {
        let (result, cached) = probe_latest(
            |stream, command| {
                assert_eq!(command, "latest 7\n");
                stream.write_all(b"ERROR ImageReader: boom\n").unwrap();
            },
            7,
        );
        let Some(Err(error)) = result else {
            panic!("expected an error, got {result:?}");
        };
        assert_eq!(error, "display=1 latest: ImageReader: boom");
        assert_eq!(cached.error.as_deref(), Some("ImageReader: boom"));
    }

    #[test]
    fn static_image_reader_frame_preserves_metadata() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            for _ in 0..2 {
                let mut command = String::new();
                commands.read_line(&mut command).unwrap();
                assert_eq!(command, "capture\n");
                stream.write_all(b"FRAME 42 1 1 4\n").unwrap();
                stream.write_all(&[1, 2, 3, 4]).unwrap();
                stream.flush().unwrap();
            }
        });

        let client = TcpStream::connect(address).unwrap();
        let display = std::mem::ManuallyDrop::new(AndroidDisplay {
            id: 1,
            user_id: 0,
            latest: Arc::default(),
            adb: PathBuf::new(),
            remote: String::new(),
            port: None,
            server: None,
            socket: None,
            control: None,
            threads: Vec::new(),
            keeps_device_awake: false,
            started: Instant::now(),
            drop_reason: "test",
            worker_id: crate::commands::meitu_worker::index(),
            project: true,
            hierarchy: None,
            project_channel: Some(Mutex::new(ProjectChannel {
                reader: BufReader::new(client.try_clone().unwrap()),
                writer: client,
                broken: false,
                pending_response: false,
                trace: CaptureTrace::default(),
            })),
        });

        let first = display.capture(Duration::from_secs(1)).unwrap();
        let first_received = display.latest.lock().unwrap().received;
        assert!(first_received.is_some());
        thread::sleep(Duration::from_millis(20));
        let second = display.capture(Duration::from_secs(1)).unwrap();

        assert_eq!(first.3, 42);
        assert_eq!(second.3, 42);
        assert_eq!(first.2, second.2);
        assert_eq!(display.latest.lock().unwrap().received, first_received);
        server.join().unwrap();
    }

    #[test]
    fn stats_response_parses_aggregated_counters() {
        let counters = parse_stats("STATS 1200 47 153000000").unwrap();
        assert_eq!(counters.acquired_frames, 1200);
        assert_eq!(counters.converted_frames, 47);
        assert_eq!(counters.conversion_micros, 153_000);
    }

    #[test]
    fn stats_response_rejects_unexpected_lines() {
        for header in ["EMPTY", "UNCHANGED 5", "ERROR boom", "STATS 1 2"] {
            assert!(parse_stats(header).is_err(), "{header} must not parse");
        }
    }

    #[test]
    fn frame_baseline_available_before_first_image_and_on_reused_display() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            for response in ["STATS 0 0 0\n", "STATS 42 3 1000\n"] {
                let mut command = String::new();
                commands.read_line(&mut command).unwrap();
                assert_eq!(command, "stats\n");
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        assert_eq!(channel.stats().unwrap().acquired_frames, 0);
        assert_eq!(channel.stats().unwrap().acquired_frames, 42);
        server.join().unwrap();
    }

    #[test]
    fn project_counters_round_trip_over_scripted_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "stats\n");
            stream.write_all(b"STATS 10 3 4500000\n").unwrap();
            stream.flush().unwrap();
        });

        let client = TcpStream::connect(address).unwrap();
        let display = std::mem::ManuallyDrop::new(AndroidDisplay {
            id: 1,
            user_id: 0,
            latest: Arc::default(),
            adb: PathBuf::new(),
            remote: String::new(),
            port: None,
            server: None,
            socket: None,
            control: None,
            threads: Vec::new(),
            keeps_device_awake: false,
            started: Instant::now(),
            drop_reason: "test",
            worker_id: crate::commands::meitu_worker::index(),
            project: true,
            hierarchy: None,
            project_channel: Some(Mutex::new(ProjectChannel {
                reader: BufReader::new(client.try_clone().unwrap()),
                writer: client,
                broken: false,
                pending_response: false,
                trace: CaptureTrace::default(),
            })),
        });

        let counters = display.project_counters().unwrap().unwrap();
        assert_eq!(counters.acquired_frames, 10);
        assert_eq!(counters.converted_frames, 3);
        assert_eq!(counters.conversion_micros, 4_500);
        server.join().unwrap();
    }

    #[test]
    fn project_counters_absent_for_non_project_display() {
        let display = std::mem::ManuallyDrop::new(AndroidDisplay {
            id: 1,
            user_id: 0,
            latest: Arc::default(),
            adb: PathBuf::new(),
            remote: String::new(),
            port: None,
            server: None,
            socket: None,
            control: None,
            threads: Vec::new(),
            keeps_device_awake: false,
            started: Instant::now(),
            drop_reason: "test",
            worker_id: crate::commands::meitu_worker::index(),
            project: false,
            project_channel: None,
            hierarchy: None,
        });
        assert!(display.project_counters().is_none());
    }

    #[test]
    fn capture_uses_caller_timeout_not_latest_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "capture\n");
            // Never respond: the capture header read must time out at the
            // caller's timeout, not at LATEST_HEADER_TIMEOUT.
            thread::sleep(Duration::from_secs(2));
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let started = Instant::now();
        let error = channel.capture(Duration::from_millis(50)).err().unwrap();
        let elapsed = started.elapsed();
        assert!(error.contains("header timeout"), "{error}");
        // Should time out at ~50ms, not at 1s (LATEST_HEADER_TIMEOUT).
        assert!(elapsed < Duration::from_secs(1), "elapsed={elapsed:?}");
        assert!(channel.pending_response);
        server.join().unwrap();
    }

    #[test]
    fn capture_delayed_response_is_drained_before_next_capture() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "capture\n");
            // The response arrives only after the capture header timeout.
            thread::sleep(Duration::from_millis(100) + Duration::from_millis(400));
            stream.write_all(b"FRAME 7 1 1 4\nABCD").unwrap();
            stream.flush().unwrap();
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "capture\n");
            stream.write_all(b"FRAME 8 2 2 8\n12345678").unwrap();
            stream.flush().unwrap();
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.capture(Duration::from_millis(100)).err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(!channel.broken);
        assert!(channel.pending_response);
        // The next capture drains the stale FRAME (header + payload) before
        // sending its own command: no stale bytes may remain in the stream.
        let result = channel.capture(Duration::from_millis(100));
        assert!(matches!(result, Ok((_, _, _, 8))), "{result:?}");
        assert!(!channel.broken);
        assert!(!channel.pending_response);
        server.join().unwrap();
    }

    #[test]
    fn capture_header_timeout_never_arrives_invalidates_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            // The abandoned capture never produces a response: the second
            // timeout must invalidate the connection instead of resending.
            thread::sleep(LATEST_HEADER_TIMEOUT * 2 + Duration::from_millis(300));
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.capture(Duration::from_millis(100)).err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(channel.pending_response);
        let second = channel.capture(Duration::from_millis(100)).err().unwrap();
        assert!(second.contains("pending response timeout"), "{second}");
        assert!(channel.broken);
        assert_eq!(
            channel.capture(Duration::from_millis(100)).err().unwrap(),
            "ImageReader capture channel is closed"
        );
        server.join().unwrap();
    }

    #[test]
    fn capture_partial_header_poisons_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "capture\n");
            // A partial line without a newline desynchronizes the protocol:
            // after this the channel must refuse every further request.
            stream.write_all(b"FRAME 42").unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(100) * 2);
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.capture(Duration::from_millis(100)).err().unwrap();
        assert!(
            first.contains("ImageReader latest partial header"),
            "{first}"
        );
        assert!(channel.broken);
        assert_eq!(
            channel.capture(Duration::from_millis(100)).err().unwrap(),
            "ImageReader capture channel is closed"
        );
        server.join().unwrap();
    }

    #[test]
    fn capture_payload_eof_poisons_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "capture\n");
            // Announce a 24-byte payload but close after 4 bytes: incomplete
            // payload must invalidate the channel.
            stream.write_all(b"FRAME 42 2 3 24\n1234").unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(100));
            drop(stream);
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let error = channel.capture(Duration::from_secs(2)).err().unwrap();
        assert!(error.contains("unexpected EOF"), "{error}");
        assert!(channel.broken);
        assert_eq!(
            channel.capture(Duration::from_millis(100)).err().unwrap(),
            "ImageReader capture channel is closed"
        );
        server.join().unwrap();
    }

    #[test]
    fn stats_delayed_response_is_drained_before_next_stats() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "stats\n");
            // The response arrives only after the stats header timeout.
            thread::sleep(LATEST_HEADER_TIMEOUT + Duration::from_millis(400));
            stream.write_all(b"STATS 7 3 15000000\n").unwrap();
            stream.flush().unwrap();
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "stats\n");
            stream.write_all(b"STATS 8 4 20000000\n").unwrap();
            stream.flush().unwrap();
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.stats().err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(!channel.broken);
        assert!(channel.pending_response);
        // The next stats drains the stale STATS before sending its own command.
        let counters = channel.stats().unwrap();
        assert_eq!(counters.acquired_frames, 8);
        assert_eq!(counters.converted_frames, 4);
        assert_eq!(counters.conversion_micros, 20_000);
        assert!(!channel.broken);
        assert!(!channel.pending_response);
        server.join().unwrap();
    }

    #[test]
    fn stats_header_timeout_never_arrives_invalidates_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            // The abandoned stats never produces a response: the second
            // timeout must invalidate the connection instead of resending.
            thread::sleep(LATEST_HEADER_TIMEOUT * 2 + Duration::from_millis(300));
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.stats().err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(channel.pending_response);
        let second = channel.stats().err().unwrap();
        assert!(second.contains("pending response timeout"), "{second}");
        assert!(channel.broken);
        assert_eq!(
            channel.stats().err().unwrap(),
            "ImageReader capture channel is closed"
        );
        server.join().unwrap();
    }

    #[test]
    fn stats_partial_header_poisons_channel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "stats\n");
            // A partial line without a newline desynchronizes the protocol:
            // after this the channel must refuse every further request.
            stream.write_all(b"STATS 8").unwrap();
            stream.flush().unwrap();
            thread::sleep(LATEST_HEADER_TIMEOUT * 2);
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.stats().err().unwrap();
        assert!(
            first.contains("ImageReader latest partial header"),
            "{first}"
        );
        assert!(channel.broken);
        assert_eq!(
            channel.stats().err().unwrap(),
            "ImageReader capture channel is closed"
        );
        server.join().unwrap();
    }

    #[test]
    fn capture_then_stats_shares_pending_response() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "capture\n");
            // The capture response arrives only after the capture header
            // timeout: it must be drained before the stats command.
            thread::sleep(Duration::from_millis(100) + Duration::from_millis(400));
            stream.write_all(b"FRAME 7 1 1 4\nABCD").unwrap();
            stream.flush().unwrap();
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "stats\n");
            stream.write_all(b"STATS 8 4 20000000\n").unwrap();
            stream.flush().unwrap();
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.capture(Duration::from_millis(100)).err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(channel.pending_response);
        // stats drains the stale FRAME (header + payload) before sending
        // stats: at most one outstanding request across command types.
        let counters = channel.stats().unwrap();
        assert_eq!(counters.acquired_frames, 8);
        assert!(!channel.broken);
        assert!(!channel.pending_response);
        server.join().unwrap();
    }

    #[test]
    fn stats_then_capture_shares_pending_response() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "stats\n");
            // The stats response arrives only after the stats header timeout.
            thread::sleep(LATEST_HEADER_TIMEOUT + Duration::from_millis(400));
            stream.write_all(b"STATS 7 3 15000000\n").unwrap();
            stream.flush().unwrap();
            let mut command = String::new();
            commands.read_line(&mut command).unwrap();
            assert_eq!(command, "capture\n");
            stream.write_all(b"FRAME 8 2 2 8\n12345678").unwrap();
            stream.flush().unwrap();
        });
        let client = TcpStream::connect(address).unwrap();
        let mut channel = ProjectChannel {
            reader: BufReader::new(client.try_clone().unwrap()),
            writer: client,
            broken: false,
            pending_response: false,
            trace: CaptureTrace::default(),
        };
        let first = channel.stats().err().unwrap();
        assert!(first.contains("header timeout"), "{first}");
        assert!(channel.pending_response);
        // capture drains the stale STATS before sending capture.
        let result = channel.capture(Duration::from_millis(100));
        assert!(matches!(result, Ok((_, _, _, 8))), "{result:?}");
        assert!(!channel.broken);
        assert!(!channel.pending_response);
        server.join().unwrap();
    }
}
