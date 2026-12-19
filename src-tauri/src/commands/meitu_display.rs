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

pub(super) const HIERARCHY_CLASS: &str = "ApricotHierarchy";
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

struct ProjectChannel {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    broken: bool,
    request_id: u64,
}

impl ProjectChannel {
    fn trace(&self, stage: &str, detail: &str) {
        if self.request_id <= 32 {
            eprintln!(
                "[display.host.stage] local={:?} request_id={} instant={:?} stage={stage} {detail}",
                self.writer.local_addr(),
                self.request_id,
                Instant::now()
            );
        }
    }

    fn read_payload(&mut self, length: usize, sequence: u64) -> Result<Vec<u8>, String> {
        self.trace(
            "payload_read_start",
            &format!("sequence={sequence} expected={length}"),
        );
        let mut rgba = vec![0; length];
        let mut transferred = 0;
        while transferred < length {
            match self.reader.read(&mut rgba[transferred..]) {
                Ok(0) => {
                    self.broken = true;
                    return Err(format!(
                        "ImageReader payload read: unexpected EOF sequence={sequence} transferred={transferred} expected={length}"
                    ));
                }
                Ok(count) => transferred += count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    self.broken = true;
                    return Err(format!(
                        "ImageReader payload read: {error} sequence={sequence} transferred={transferred} expected={length}"
                    ));
                }
            }
        }
        self.trace(
            "payload_read_done",
            &format!("sequence={sequence} transferred={transferred}"),
        );
        Ok(rgba)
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
        self.trace("command_write_start", "type=latest");
        self.writer
            .write_all(format!("latest {last_sequence}\n").as_bytes())
            .and_then(|_| self.writer.flush())
            .map_err(|error| {
                self.broken = true;
                format!("ImageReader latest write: {error}")
            })?;
        self.trace("command_write_done", "type=latest");
        self.reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(1000)))
            .map_err(|error| format!("ImageReader latest timeout: {error}"))?;
        let mut header = String::new();
        self.trace("header_read_start", "type=latest");
        let read = self.reader.read_line(&mut header).map_err(|error| {
            self.broken = true;
            format!("ImageReader latest read: {error}")
        })?;
        self.trace("header_read_done", "type=latest");
        if read == 0 {
            self.broken = true;
            return Err("ImageReader latest channel closed".into());
        }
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
        let rgba = self.read_payload(length, sequence)?;
        Ok(LatestSnapshot::Frame((width, height, rgba, sequence)))
    }

    fn capture(&mut self, timeout: Duration) -> Result<(u32, u32, Vec<u8>, u64), String> {
        if self.broken {
            return Err("ImageReader capture channel is closed".into());
        }
        self.trace("command_write_start", "type=capture");
        self.writer
            .write_all(b"capture\n")
            .and_then(|_| self.writer.flush())
            .map_err(|error| {
                self.broken = true;
                format!("ImageReader capture write: {error}")
            })?;
        self.trace("command_write_done", "type=capture");
        self.reader
            .get_ref()
            .set_read_timeout(Some(timeout))
            .map_err(|error| format!("ImageReader capture timeout: {error}"))?;
        let mut header = String::new();
        self.trace("header_read_start", "type=capture");
        let read = self.reader.read_line(&mut header).map_err(|error| {
            self.broken = true;
            format!("ImageReader capture read: {error}")
        })?;
        self.trace("header_read_done", "type=capture");
        if read == 0 {
            self.broken = true;
            return Err("ImageReader capture channel closed".into());
        }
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
        let rgba = self.read_payload(length, sequence)?;
        Ok((width, height, rgba, sequence))
    }

    // Fetches the device-side aggregated counters (acquired frames, converted
    // frames, total conversion time).
    fn stats(&mut self) -> Result<DisplayCounters, String> {
        if self.broken {
            return Err("ImageReader capture channel is closed".into());
        }
        self.trace("command_write_start", "type=stats");
        self.writer
            .write_all(b"stats\n")
            .and_then(|_| self.writer.flush())
            .map_err(|error| {
                self.broken = true;
                format!("ImageReader stats write: {error}")
            })?;
        self.trace("command_write_done", "type=stats");
        self.reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(1000)))
            .map_err(|error| format!("ImageReader stats timeout: {error}"))?;
        let mut header = String::new();
        self.trace("header_read_start", "type=stats");
        let read = self.reader.read_line(&mut header).map_err(|error| {
            self.broken = true;
            format!("ImageReader stats read: {error}")
        })?;
        self.trace("header_read_done", "type=stats");
        if read == 0 {
            self.broken = true;
            return Err("ImageReader stats channel closed".into());
        }
        parse_stats(header.trim_end())
    }
}

pub(super) struct AndroidDisplay {
    pub id: u32,
    pub user_id: u32,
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
            project: true,
            project_channel: None,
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
            project: false,
            project_channel: None,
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
            project: true,
            project_channel: None,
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
            display.threads.push(thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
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
                request_id: 0,
            }));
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
    pub fn try_latest_frame(
        &self,
        last_sequence: u64,
    ) -> Option<Result<Option<TimedPixels>, String>> {
        let channel = self.project_channel.as_ref()?;
        let lock_started = Instant::now();
        let mut guard = channel.try_lock().ok()?;
        guard.request_id += 1;
        let request_id = guard.request_id;
        let started = Instant::now();
        let result = guard.latest(last_sequence);
        if request_id <= 32 || result.is_err() {
            eprintln!(
                "[display.host] local={:?} user_id={} display_id={} request_id={} type=latest lock_us={} elapsed_ms={} start={started:?} sequence={} error={:?}",
                guard.writer.local_addr(),
                self.user_id,
                self.id,
                request_id,
                started.duration_since(lock_started).as_micros(),
                started.elapsed().as_millis(),
                last_sequence,
                result.as_ref().err()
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
        let lock_started = Instant::now();
        let mut channel = self
            .project_channel
            .as_ref()
            .ok_or("ImageReader capture channel is unavailable")?
            .lock()
            .map_err(|error| error.to_string())?;
        channel.request_id += 1;
        let request_id = channel.request_id;
        let started = Instant::now();
        let result = channel.capture(timeout);
        if request_id <= 32 || result.is_err() {
            eprintln!(
                "[display.host] local={:?} user_id={} display_id={} request_id={} type=capture lock_us={} elapsed_ms={} start={started:?} error={:?}",
                channel.writer.local_addr(),
                self.user_id,
                self.id,
                request_id,
                started.duration_since(lock_started).as_micros(),
                started.elapsed().as_millis(),
                result.as_ref().err()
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

    pub(super) fn mark_stopped(&mut self) {
        self.drop_reason = "stop_display";
    }

    // Aggregated device-side counters for the project display; None when this
    // is not a project display.
    pub fn project_counters(&self) -> Option<Result<DisplayCounters, String>> {
        let channel = self.project_channel.as_ref()?;
        let lock_started = Instant::now();
        let mut guard = channel.lock().ok()?;
        guard.request_id += 1;
        let request_id = guard.request_id;
        let started = Instant::now();
        let result = guard.stats();
        if request_id <= 32 || result.is_err() {
            eprintln!(
                "[display.host] local={:?} user_id={} display_id={} request_id={} type=stats lock_us={} elapsed_ms={} start={started:?} error={:?}",
                guard.writer.local_addr(),
                self.user_id,
                self.id,
                request_id,
                started.duration_since(lock_started).as_micros(),
                started.elapsed().as_millis(),
                result.as_ref().err()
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
            project: true,
            project_channel: Some(Mutex::new(ProjectChannel {
                reader: BufReader::new(client.try_clone().unwrap()),
                writer: client,
                broken: false,
                request_id: 0,
            })),
        });

        let result = display.try_latest_frame(sequence);
        let cached = display.latest.lock().unwrap().clone();
        server.join().unwrap();
        (result, cached)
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
            request_id: 0,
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
            project: true,
            project_channel: Some(Mutex::new(ProjectChannel {
                reader: BufReader::new(client.try_clone().unwrap()),
                writer: client,
                broken: false,
                request_id: 0,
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
            request_id: 0,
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
            project: true,
            project_channel: Some(Mutex::new(ProjectChannel {
                reader: BufReader::new(client.try_clone().unwrap()),
                writer: client,
                broken: false,
                request_id: 0,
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
            project: false,
            project_channel: None,
        });
        assert!(display.project_counters().is_none());
    }
}
