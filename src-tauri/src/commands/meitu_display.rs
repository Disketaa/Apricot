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
    meitu_video::{self, LatestFrame},
};

pub(super) const HIERARCHY_CLASS: &str = "ApricotHierarchy";
const STAY_AWAKE_SETTING: &str = "stay_on_while_plugged_in";
static STAY_AWAKE: Mutex<Option<(usize, String)>> = Mutex::new(None);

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
}

impl AndroidDisplay {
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

    pub(super) fn mark_stopped(&mut self) {
        self.drop_reason = "stop_display";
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
