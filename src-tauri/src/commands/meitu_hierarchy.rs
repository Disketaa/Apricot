//! One binary-clean ADB stdio stream per display; no second forward or shared video socket.
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{Arc, Mutex, MutexGuard, TryLockError, mpsc},
    thread,
    time::{Duration, Instant},
};

use super::adb_connection::adb_cmd;

const MAX_HEADER: usize = 256;
const MAX_PAYLOAD: usize = 8 * 1024 * 1024;
// Android registers UiAutomation device-wide. Only the process/transport is persistent.
static AUTOMATION: Mutex<()> = Mutex::new(());

fn budget(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

pub(super) fn lock_until<T>(lock: &Mutex<T>, deadline: Instant) -> io::Result<MutexGuard<'_, T>> {
    loop {
        let left = budget(deadline)?;
        match lock.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => {
                return Err(io::Error::other("poisoned session lock"));
            }
            Err(TryLockError::WouldBlock) => thread::sleep(left.min(Duration::from_millis(2))),
        }
    }
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn field<T: std::str::FromStr>(value: Option<&str>) -> io::Result<T> {
    value
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| invalid("invalid hierarchy header field"))
}

fn header(reader: &mut impl BufRead) -> io::Result<String> {
    let mut bytes = Vec::new();
    let n = reader
        .take((MAX_HEADER + 1) as u64)
        .read_until(b'\n', &mut bytes)?;
    if n > MAX_HEADER {
        return Err(invalid("hierarchy header exceeds limit"));
    }
    if bytes.pop() != Some(b'\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    if !bytes.is_ascii() {
        return Err(invalid("non-ASCII hierarchy header"));
    }
    String::from_utf8(bytes).map_err(|_| invalid("invalid hierarchy header"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Owner {
    worker: usize,
    user: u32,
    display: u32,
}
impl std::fmt::Display for Owner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.worker, self.user, self.display)
    }
}

struct Response {
    result: Result<String, String>,
    split: [u64; 6],
    bytes: usize,
    write_us: u128,
    read_us: u128,
}
fn exchange(
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    owner: Owner,
    id: u64,
) -> io::Result<Response> {
    let start = Instant::now();
    writeln!(writer, "DUMP {id} {owner}")?;
    writer.flush()?;
    let read = Instant::now();
    let line = header(reader)?;
    let mut fields = line.split(' ');
    if fields.next() != Some("RESULT")
        || field::<u64>(fields.next())? != id
        || field::<usize>(fields.next())? != owner.worker
        || field::<u32>(fields.next())? != owner.user
        || field::<u32>(fields.next())? != owner.display
    {
        return Err(invalid("hierarchy response identity mismatch"));
    }
    let ok = match fields.next() {
        Some("OK") => true,
        Some("ERR") => false,
        _ => return Err(invalid("unknown hierarchy status")),
    };
    let bytes = field::<usize>(fields.next())?;
    if bytes > MAX_PAYLOAD {
        return Err(invalid("hierarchy payload exceeds limit"));
    }
    let mut split = [0; 6];
    for value in &mut split {
        *value = field(fields.next())?;
    }
    if fields.next().is_some() {
        return Err(invalid("extra hierarchy response fields"));
    }
    let mut data = vec![0; bytes];
    reader.read_exact(&mut data)?;
    let text = String::from_utf8(data).map_err(|_| invalid("invalid UTF-8 hierarchy payload"))?;
    if ok && !text.contains("</hierarchy>") {
        return Err(invalid("incomplete hierarchy XML"));
    }
    Ok(Response {
        result: if ok { Ok(text) } else { Err(text) },
        split,
        bytes,
        write_us: (read - start).as_micros(),
        read_us: read.elapsed().as_micros(),
    })
}

type Reply<T> = mpsc::Sender<io::Result<T>>;
type Request = (u64, Reply<Response>);
fn pump(
    owner: Owner,
    reader: impl Read,
    mut writer: impl Write,
    ready: Reply<()>,
    requests: mpsc::Receiver<Request>,
) {
    let mut reader = BufReader::new(reader);
    let handshake = header(&mut reader).and_then(|line| {
        if line == format!("READY 1 {owner}") {
            Ok(())
        } else {
            Err(invalid("hierarchy handshake mismatch"))
        }
    });
    let usable = handshake.is_ok();
    if ready.send(handshake).is_err() || !usable {
        return;
    }
    for (id, reply) in requests {
        let result = exchange(&mut reader, &mut writer, owner, id);
        let broken = result.is_err();
        if reply.send(result).is_err() || broken {
            break;
        }
    }
}

fn receive<T>(rx: &mpsc::Receiver<io::Result<T>>, deadline: Instant) -> io::Result<T> {
    rx.recv_timeout(budget(deadline)?).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => io::Error::from(io::ErrorKind::TimedOut),
        mpsc::RecvTimeoutError::Disconnected => {
            io::Error::new(io::ErrorKind::BrokenPipe, "hierarchy helper disconnected")
        }
    })?
}

struct Process {
    child: Option<Child>,
    // Keep only a bounded tail of adb stderr for the existing runtime-loss classifier.
    stderr: Arc<Mutex<Vec<u8>>>,
    requests: Option<mpsc::Sender<Request>>,
    io: Option<thread::JoinHandle<()>>,
}
impl Process {
    fn error(&self, error: io::Error) -> io::Error {
        let Ok(tail) = self.stderr.try_lock() else {
            return error;
        };
        if tail.is_empty() {
            return error;
        }
        io::Error::new(
            error.kind(),
            format!("{error}: {}", String::from_utf8_lossy(&tail).trim()),
        )
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.requests.take();
        // Closing the shell-v2 client terminates the remote foreground command; no forward exists.
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = child.kill();
        let io = self.io.take();
        // Do not add process reaping or a blocked pipe join to the request deadline.
        thread::spawn(move || {
            let _ = child.wait();
            if let Some(io) = io {
                let _ = io.join();
            }
        });
    }
}

struct State {
    process: Option<Process>,
    next_id: u64,
}
pub(super) struct HierarchySession {
    adb: PathBuf,
    jar: String,
    owner: Owner,
    state: Mutex<State>,
    closed: std::sync::atomic::AtomicBool,
}
impl HierarchySession {
    pub(super) fn start(
        adb: &Path,
        jar: String,
        worker: usize,
        user: u32,
        display: u32,
    ) -> Result<Arc<Self>, String> {
        let session = Arc::new(Self {
            adb: adb.to_owned(),
            jar,
            owner: Owner {
                worker,
                user,
                display,
            },
            closed: false.into(),
            state: Mutex::new(State {
                process: None,
                next_id: 0,
            }),
        });
        let process = session
            .open(Instant::now() + Duration::from_secs(10))
            .map_err(|e| format!("starting hierarchy helper: {e}"))?;
        session.state.lock().map_err(|e| e.to_string())?.process = Some(process);
        Ok(session)
    }
    fn open(&self, deadline: Instant) -> io::Result<Process> {
        budget(deadline)?;
        let start = Instant::now();
        let owner = self.owner;
        let mut child = adb_cmd(&self.adb)
            .args([
                "shell",
                "-T",
                "exec",
                "env",
                &format!("CLASSPATH={}", self.jar),
                "app_process",
                "/",
                "ApricotHierarchy",
                &owner.display.to_string(),
                &owner.worker.to_string(),
                &owner.user.to_string(),
                "serve",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let connect = Instant::now();
        let input = child.stdin.take().expect("piped hierarchy stdin");
        let output = child.stdout.take().expect("piped hierarchy stdout");
        let mut errors = child.stderr.take().expect("piped hierarchy stderr");
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let (ready, rx) = mpsc::channel();
        let (tx, requests) = mpsc::channel();
        let mut process = Process {
            child: Some(child),
            stderr: Arc::clone(&stderr),
            requests: Some(tx),
            io: None,
        };
        thread::Builder::new()
            .name("apricot-hierarchy-stderr".into())
            .spawn(move || {
                let mut chunk = [0; 512];
                while let Ok(n) = errors.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let Ok(mut tail) = stderr.lock() else {
                        break;
                    };
                    tail.extend_from_slice(&chunk[..n]);
                    let excess = tail.len().saturating_sub(2048);
                    tail.drain(..excess);
                }
            })?;
        process.io = Some(
            thread::Builder::new()
                .name("apricot-hierarchy".into())
                .spawn(move || pump(owner, output, input, ready, requests))?,
        );
        receive(&rx, deadline).map_err(|error| process.error(error))?;
        eprintln!(
            "[hierarchy.start] worker_id={} user_id={} display_id={} helper_start_ms={} transport_connect_ms={}",
            owner.worker,
            owner.user,
            owner.display,
            (connect - start).as_millis(),
            connect.elapsed().as_millis()
        );
        Ok(process)
    }
    pub(super) fn close(&self) {
        self.closed
            .store(true, std::sync::atomic::Ordering::Release);
        if let Ok(mut state) = self.state.lock() {
            state.process.take();
        }
    }
    pub(super) fn dump(
        &self,
        started: Instant,
        deadline: Instant,
        timed: bool,
    ) -> io::Result<String> {
        let _lease = lock_until(&AUTOMATION, deadline)?;
        let (tx, rx) = mpsc::channel();
        let id;
        {
            let mut state = lock_until(&self.state, deadline)?;
            if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "hierarchy display session closed",
                ));
            }
            // No replay on error: only a NEW caller may open a fresh transport for this display.
            if state.process.is_none() {
                state.process = Some(self.open(deadline)?);
            }
            state.next_id = state
                .next_id
                .checked_add(1)
                .ok_or_else(|| invalid("hierarchy request ID exhausted"))?;
            id = state.next_id;
            let sent = state
                .process
                .as_ref()
                .and_then(|p| p.requests.as_ref())
                .is_some_and(|requests| requests.send((id, tx)).is_ok());
            if !sent {
                state.process.take();
                return Err(io::ErrorKind::BrokenPipe.into());
            }
        }
        let response = match receive(&rx, deadline) {
            Ok(response) => response,
            Err(err) => {
                let process = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|mut state| state.process.take());
                return Err(match process {
                    Some(process) => process.error(err),
                    None => err,
                });
            }
        };
        budget(deadline)?;
        if self.closed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "hierarchy display session closed",
            ));
        }
        if timed {
            let [setup, connect, config, tree, disconnect, chars] = response.split;
            let host = started.elapsed().as_micros();
            eprintln!(
                "[hierarchy.split] setup_us={setup} connect_us={connect} config_us={config} tree_us={tree} disconnect_us={disconnect} chars={chars} host_us={host} request_id={id} request_write_us={} android_tree_us={tree} response_read_us={} host_total_us={host} payload_bytes={}",
                response.write_us, response.read_us, response.bytes
            );
        }
        response.result.map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    const OWNER: Owner = Owner {
        worker: 1,
        user: 10,
        display: 7,
    };
    const XML: &str = "<hierarchy>Молочный тон\n</hierarchy>\n";
    fn frame(id: u64, xml: &str) -> String {
        format!("RESULT {id} {OWNER} OK {} 1 2 3 4 5 6\n{xml}", xml.len())
    }
    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(3)
    }
    // Force short reads even when localhost TCP combines every write into one segment.
    struct Fragmented(TcpStream);
    impl Read for Fragmented {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(3);
            self.0.read(&mut buf[..n])
        }
    }
    fn peer(
        script: impl FnOnce(BufReader<TcpStream>, TcpStream) + Send + 'static,
    ) -> (
        mpsc::Sender<Request>,
        thread::JoinHandle<()>,
        thread::JoinHandle<()>,
    ) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let (ready, rx) = mpsc::channel();
        let (tx, requests) = mpsc::channel();
        let io = thread::spawn(move || {
            pump(
                OWNER,
                Fragmented(stream.try_clone().unwrap()),
                stream,
                ready,
                requests,
            )
        });
        let device = thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            writeln!(socket, "READY 1 {OWNER}").unwrap();
            script(BufReader::new(socket.try_clone().unwrap()), socket);
        });
        receive(&rx, deadline()).unwrap();
        (tx, io, device)
    }
    fn request(tx: &mpsc::Sender<Request>, id: u64) -> io::Result<Response> {
        let (reply, rx) = mpsc::channel();
        tx.send((id, reply))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        receive(&rx, deadline())
    }
    fn expect(reader: &mut impl BufRead, id: u64) {
        assert_eq!(header(reader).unwrap(), format!("DUMP {id} {OWNER}"));
    }
    #[test]
    fn hierarchy_sequential_and_fragmented_utf8_on_one_connection() {
        let second = "<hierarchy>новый</hierarchy>";
        let (tx, io, dev) = peer(move |mut r, mut w| {
            expect(&mut r, 1);
            for byte in frame(1, XML).as_bytes() {
                w.write_all(&[*byte]).unwrap();
            }
            expect(&mut r, 2);
            w.write_all(frame(2, second).as_bytes()).unwrap();
        });
        assert_eq!(request(&tx, 1).unwrap().result.unwrap(), XML);
        assert_eq!(request(&tx, 2).unwrap().result.unwrap(), second);
        drop(tx);
        io.join().unwrap();
        dev.join().unwrap();
    }
    #[test]
    fn hierarchy_rejects_mismatched_response_id_and_display() {
        for bad in [
            frame(2, XML),
            frame(1, XML).replacen("1 10 7", "1 10 8", 1),
            frame(1, XML).replacen("1 10 7", "1 11 7", 1),
            frame(1, XML).replacen("1 10 7", "2 10 7", 1),
        ] {
            let (tx, io, dev) = peer(move |mut r, mut w| {
                expect(&mut r, 1);
                w.write_all(bad.as_bytes()).unwrap()
            });
            assert_eq!(
                request(&tx, 1).err().unwrap().kind(),
                io::ErrorKind::InvalidData
            );
            io.join().unwrap();
            dev.join().unwrap();
        }
    }
    #[test]
    fn hierarchy_rejects_oversized_payload_before_reading_it() {
        let (tx, io, dev) = peer(|mut r, mut w| {
            expect(&mut r, 1);
            writeln!(w, "RESULT 1 {OWNER} OK {} 1 2 3 4 5 6", MAX_PAYLOAD + 1).unwrap()
        });
        assert_eq!(
            request(&tx, 1).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        io.join().unwrap();
        dev.join().unwrap();
    }
    #[test]
    fn hierarchy_disconnect_after_good_frame_never_returns_stale_xml() {
        let (tx, io, dev) = peer(|mut r, mut w| {
            expect(&mut r, 1);
            w.write_all(frame(1, XML).as_bytes()).unwrap();
            expect(&mut r, 2);
            w.write_all(format!("RESULT 2 {OWNER} OK 900 1 2 3 4 5 6\n<partial>").as_bytes())
                .unwrap();
        });
        assert_eq!(request(&tx, 1).unwrap().result.unwrap(), XML);
        assert_eq!(
            request(&tx, 2).err().unwrap().kind(),
            io::ErrorKind::UnexpectedEof
        );
        io.join().unwrap();
        assert_eq!(
            request(&tx, 3).err().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
        dev.join().unwrap();
    }
    #[test]
    fn hierarchy_device_error_keeps_message_and_does_not_cache_success() {
        let (tx, io, dev) = peer(|mut r, mut w| {
            expect(&mut r, 1);
            w.write_all(frame(1, XML).as_bytes()).unwrap();
            expect(&mut r, 2);
            w.write_all(format!("RESULT 2 {OWNER} ERR 7 0 0 0 0 0 0\nno root").as_bytes())
                .unwrap();
            expect(&mut r, 3);
            w.write_all(frame(3, XML).as_bytes()).unwrap();
        });
        assert!(request(&tx, 1).unwrap().result.is_ok());
        assert_eq!(request(&tx, 2).unwrap().result.unwrap_err(), "no root");
        assert!(request(&tx, 3).unwrap().result.is_ok());
        drop(tx);
        io.join().unwrap();
        dev.join().unwrap();
    }
    #[test]
    fn hierarchy_late_reply_is_not_forwarded_to_next_request() {
        let (release, gate) = mpsc::channel();
        let (tx, io, dev) = peer(move |mut r, mut w| {
            expect(&mut r, 1);
            gate.recv().unwrap();
            w.write_all(frame(1, XML).as_bytes()).unwrap()
        });
        let (reply, rx) = mpsc::channel();
        tx.send((1, reply)).unwrap();
        assert_eq!(
            receive(&rx, Instant::now() + Duration::from_millis(10))
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::TimedOut
        );
        drop(rx);
        release.send(()).unwrap();
        io.join().unwrap();
        assert_eq!(
            request(&tx, 2).err().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
        dev.join().unwrap();
    }
}
