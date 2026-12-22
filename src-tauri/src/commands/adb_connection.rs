use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::TryLockError;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// The only allowed bridge address. No port/device discovery is performed.
pub const ADB_TARGET: &str = "127.0.0.1:58526";
pub const CONNECTION_TIMEOUT_SECS: u64 = 45;
pub const COMMAND_TIMEOUT_SECS: u64 = 5;
pub const RETRY_INTERVAL_MS: u64 = 1000;

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const POLL_INTERVAL_MS: u64 = 25;
const LOG_FILE_NAME: &str = "adb_connection.log";
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const MAX_LOG_FRAGMENT: usize = 300;
static ADB_INIT_LOCK: Mutex<()> = Mutex::new(());
static WSA_COMMAND_LOCK: Mutex<()> = Mutex::new(());
/// Lifecycle of application exit. A repeated ExitRequested while cleanup runs
/// must be suppressed (prevent_exit) without starting a second cleanup; once
/// cleanup finished, the following ExitRequested is allowed through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AppShutdownState {
    Running = 0,
    ShuttingDown = 1,
    ShutdownComplete = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitRequestDecision {
    /// First exit request: start cleanup exactly once.
    StartShutdown,
    /// Cleanup already running: call prevent_exit(), start nothing.
    SuppressExit,
    /// Cleanup finished: let this exit request proceed.
    AllowExit,
}

pub(crate) fn exit_request_transition(
    current: AppShutdownState,
) -> (ExitRequestDecision, AppShutdownState) {
    match current {
        AppShutdownState::Running => (
            ExitRequestDecision::StartShutdown,
            AppShutdownState::ShuttingDown,
        ),
        AppShutdownState::ShuttingDown => (
            ExitRequestDecision::SuppressExit,
            AppShutdownState::ShuttingDown,
        ),
        AppShutdownState::ShutdownComplete => (
            ExitRequestDecision::AllowExit,
            AppShutdownState::ShutdownComplete,
        ),
    }
}

static APP_SHUTDOWN_STATE: AtomicU8 = AtomicU8::new(AppShutdownState::Running as u8);
static LOG_FALLBACK_WARNED: AtomicBool = AtomicBool::new(false);
static CAPTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct AdbCommandResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u128,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdbConnectionState {
    Ready,
    Disconnected,
    Offline,
    Unauthorized,
    ConnectionRefused,
    CommandTimedOut,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionDecision {
    Success,
    LaunchWsa,
    Retry,
    Fail,
}

fn project_root() -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
}

pub fn adb_path() -> Result<PathBuf, String> {
    project_root()
        .map(|root| root.join("platform-tools").join("adb.exe"))
        .ok_or_else(|| "Project directory not found".to_string())
}

pub fn adb_cmd(adb: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(adb);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(["-s", ADB_TARGET]);
    cmd
}

// Raw adb without `-s`, used for `connect` before the device is available.
fn adb_raw(adb: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(adb);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub(crate) fn adb_executable_exists(adb: &Path) -> bool {
    adb.is_file()
}

fn failed_result(message: String, duration_ms: u128) -> AdbCommandResult {
    AdbCommandResult {
        success: false,
        exit_code: None,
        stdout: String::new(),
        stderr: message,
        duration_ms,
        timed_out: false,
    }
}

// Redirecting child output to files avoids blocking on full stdout/stderr pipes.
fn capture_paths() -> Result<(PathBuf, PathBuf), String> {
    let dir = std::env::temp_dir().join("apricot-adb");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let id = CAPTURE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let base = format!("{}_{}_{}", std::process::id(), nonce, id);
    Ok((
        dir.join(format!("{base}.out")),
        dir.join(format!("{base}.err")),
    ))
}

/// Capture binary stdout without converting it to text, with a bounded child lifetime.
/// Runs a command with a real deadline; the child is killed and reaped on timeout.
pub(crate) fn run_command(cmd: &mut Command, timeout: Duration) -> AdbCommandResult {
    let start = Instant::now();
    let (out_path, err_path) = match capture_paths() {
        Ok(paths) => paths,
        Err(e) => {
            return failed_result(
                format!("capture setup failed: {e}"),
                start.elapsed().as_millis(),
            );
        }
    };
    let (out_file, err_file) = match (
        std::fs::File::create(&out_path),
        std::fs::File::create(&err_path),
    ) {
        (Ok(out), Ok(err)) => (out, err),
        (Err(e), _) | (_, Err(e)) => {
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
            return failed_result(
                format!("capture file failed: {e}"),
                start.elapsed().as_millis(),
            );
        }
    };
    cmd.stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file));

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
            return failed_result(format!("spawn failed: {e}"), start.elapsed().as_millis());
        }
    };

    let mut status = None;
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                status = Some(exit);
                break;
            }
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&out_path);
                let _ = std::fs::remove_file(&err_path);
                return failed_result(format!("try_wait failed: {e}"), start.elapsed().as_millis());
            }
        }
        if start.elapsed() >= timeout {
            break;
        }
        std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
    }

    let timed_out = status.is_none();
    if timed_out {
        let _ = child.kill();
        let _ = child.wait();
    }

    let stdout = std::fs::read(&out_path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let stderr = std::fs::read(&err_path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let _ = std::fs::remove_file(&out_path);
    let _ = std::fs::remove_file(&err_path);

    AdbCommandResult {
        success: !timed_out && status.is_some_and(|s| s.success()),
        exit_code: status.and_then(|s| s.code()),
        stdout,
        stderr,
        duration_ms: start.elapsed().as_millis(),
        timed_out,
    }
}

fn combined_output(result: &AdbCommandResult) -> String {
    format!("{}\n{}", result.stdout, result.stderr).to_lowercase()
}

fn is_connection_refused(text: &str) -> bool {
    text.contains("connection refused")
        || text.contains("10061")
        || text.contains("отверг запрос на подключение")
}

/// State comes from actual command output, never from a generic error or exit code alone.
pub fn classify_get_state(result: &AdbCommandResult) -> AdbConnectionState {
    if result.timed_out {
        return AdbConnectionState::CommandTimedOut;
    }
    let text = combined_output(result);
    if result.success && result.stdout.trim() == "device" {
        AdbConnectionState::Ready
    } else if text.contains("unauthorized") {
        AdbConnectionState::Unauthorized
    } else if text.contains("offline") {
        AdbConnectionState::Offline
    } else if is_connection_refused(&text) {
        AdbConnectionState::ConnectionRefused
    } else if text.contains("not found") || text.contains("no devices") {
        AdbConnectionState::Disconnected
    } else {
        AdbConnectionState::Unknown
    }
}

/// `adb connect` printing "connected" is not proof that the device is ready.
pub fn classify_connect(result: &AdbCommandResult) -> AdbConnectionState {
    let state = classify_get_state(result);
    if state == AdbConnectionState::Ready {
        AdbConnectionState::Unknown
    } else {
        state
    }
}

pub(crate) fn decide(
    ready: bool,
    wsa_launch_attempted: bool,
    remaining: Duration,
) -> ConnectionDecision {
    if ready {
        ConnectionDecision::Success
    } else if remaining.is_zero() {
        ConnectionDecision::Fail
    } else if !wsa_launch_attempted {
        ConnectionDecision::LaunchWsa
    } else {
        ConnectionDecision::Retry
    }
}

pub(crate) fn budget_remaining(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

// Caps one command at COMMAND_TIMEOUT_SECS and leaves room for cleanup.
fn command_budget(remaining: Duration) -> Duration {
    remaining
        .saturating_sub(Duration::from_millis(100))
        .min(Duration::from_secs(COMMAND_TIMEOUT_SECS))
}

pub(crate) fn state_rank(state: AdbConnectionState) -> u8 {
    match state {
        AdbConnectionState::Unknown => 0,
        AdbConnectionState::Disconnected => 1,
        AdbConnectionState::CommandTimedOut => 2,
        AdbConnectionState::Offline => 3,
        AdbConnectionState::Unauthorized => 4,
        AdbConnectionState::ConnectionRefused => 5,
        AdbConnectionState::Ready => 6,
    }
}

fn sleep_bounded(duration: Duration) {
    if !duration.is_zero() {
        std::thread::sleep(duration);
    }
}

fn truncate(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() > MAX_LOG_FRAGMENT {
        let prefix: String = trimmed.chars().take(MAX_LOG_FRAGMENT).collect();
        format!("{prefix}…")
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn describe_result(result: &AdbCommandResult) -> String {
    if result.timed_out {
        return "command timed out".to_string();
    }
    [result.stdout.trim(), result.stderr.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn append_log(line: &str) {
    let Some(path) = project_root().map(|root| root.join("logs").join(LOG_FILE_NAME)) else {
        return;
    };
    if append_rotating_log(&path, line).is_ok() {
        return;
    }
    if !LOG_FALLBACK_WARNED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "[Apricot][adb] connection log unavailable at {:?}; console diagnostics only",
            path
        );
    }
}

fn append_rotating_log(path: &Path, line: &str) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Keep a separate lock so the log itself can be renamed while the lease is held.
    let rotation_lease = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("log.lock"))
        .ok()
        .filter(|lease| lease.try_lock().is_ok());

    let entry_size = line.len() as u64 + 1;
    if rotation_lease.is_some()
        && std::fs::metadata(path).is_ok_and(|metadata| {
            metadata.len() > 0 && metadata.len().saturating_add(entry_size) > MAX_LOG_BYTES
        })
    {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    // Deny delete sharing while appending so a concurrent rotation cannot move this file.
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .open(path)?;
    file.write_all(format!("{line}\n").as_bytes())
}

fn log_connection(tag: &str, message: &str) {
    let line = format!("[{tag}] {message}");
    eprintln!("[Apricot] {line}");
    append_log(&line);
}

fn log_probe(
    stage: &str,
    attempt: u32,
    start: Instant,
    state: AdbConnectionState,
    result: &AdbCommandResult,
) {
    log_connection(
        "ADB",
        &format!(
            "attempt={attempt} elapsed_ms={} stage={stage} state={state:?} exit_code={:?} duration_ms={} stdout={:?} stderr={:?}",
            start.elapsed().as_millis(),
            result.exit_code,
            result.duration_ms,
            truncate(&result.stdout),
            truncate(&result.stderr)
        ),
    );
}

pub(crate) fn probe_get_state(adb: &Path, timeout: Duration) -> AdbCommandResult {
    let mut cmd = adb_cmd(adb);
    cmd.arg("get-state");
    run_command(&mut cmd, timeout)
}

pub(crate) fn adb_connect_probe_with_timeout(adb: &Path, timeout: Duration) -> AdbCommandResult {
    let mut cmd = adb_raw(adb);
    cmd.args(["connect", ADB_TARGET]);
    let result = run_command(&mut cmd, timeout);
    log_connection(
        "ADB",
        &format!(
            "connect exit_code={:?} duration_ms={} state={:?} stdout={:?} stderr={:?}",
            result.exit_code,
            result.duration_ms,
            classify_connect(&result),
            truncate(&result.stdout),
            truncate(&result.stderr)
        ),
    );
    result
}

pub fn adb_connect_probe(adb: &Path) -> AdbCommandResult {
    adb_connect_probe_with_timeout(adb, Duration::from_secs(COMMAND_TIMEOUT_SECS))
}

pub fn is_adb_device_ready(adb: &Path) -> bool {
    let result = probe_get_state(adb, Duration::from_secs(COMMAND_TIMEOUT_SECS));
    classify_get_state(&result) == AdbConnectionState::Ready
}

fn wsa_client_direct_path() -> Option<PathBuf> {
    project_root().map(|root| root.join("wsa").join("WsaClient").join("WsaClient.exe"))
}

fn wsa_client_alias_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| {
        PathBuf::from(base)
            .join("Microsoft")
            .join("WindowsApps")
            .join("WsaClient.exe")
    })
}

fn app_shutdown_state() -> AppShutdownState {
    match APP_SHUTDOWN_STATE.load(Ordering::Acquire) {
        x if x == AppShutdownState::ShuttingDown as u8 => AppShutdownState::ShuttingDown,
        x if x == AppShutdownState::ShutdownComplete as u8 => AppShutdownState::ShutdownComplete,
        _ => AppShutdownState::Running,
    }
}

/// Applies one ExitRequested to the global state machine.
pub fn begin_exit_request() -> ExitRequestDecision {
    loop {
        let current = app_shutdown_state();
        let (decision, next) = exit_request_transition(current);
        if APP_SHUTDOWN_STATE
            .compare_exchange(
                current as u8,
                next as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            return decision;
        }
    }
}

/// Marks cleanup finished; the next ExitRequested (from app.exit()) is allowed.
pub fn complete_app_shutdown() {
    APP_SHUTDOWN_STATE.store(AppShutdownState::ShutdownComplete as u8, Ordering::Release);
}

pub(crate) fn app_shutting_down() -> bool {
    app_shutdown_state() != AppShutdownState::Running
}

/// Directly spawning the package exe bypasses WSA package activation and dies
/// with STATUS_DLL_NOT_FOUND; the WindowsApps execution alias activates the
/// package properly. Prefer the alias,
/// fall back to the extracted exe.
fn resolve_wsa_client(alias: Option<PathBuf>, direct: Option<PathBuf>) -> Option<PathBuf> {
    match alias {
        Some(path) if path.is_file() => Some(path),
        _ => direct.filter(|path| path.is_file()),
    }
}

/// The single WsaClient resolver for both launch and shutdown.
pub(crate) fn wsa_client_path() -> Option<PathBuf> {
    resolve_wsa_client(wsa_client_alias_path(), wsa_client_direct_path())
}

fn launch_wsa_once(alias_only: bool) {
    if app_shutting_down() {
        log_connection("WSA", "launch skipped: application shutting down");
        return;
    }
    let client = if alias_only {
        wsa_client_alias_path().filter(|path| path.is_file())
    } else {
        wsa_client_path()
    };
    let Some(client) = client else {
        log_connection(
            "WSA",
            "launch skipped: WsaClient.exe unavailable in the allowed location",
        );
        return;
    };
    let _guard = match WSA_COMMAND_LOCK.lock() {
        Ok(guard) => guard,
        Err(_) => {
            log_connection("WSA", "launch skipped: WSA command lock poisoned");
            return;
        }
    };
    if app_shutting_down() {
        log_connection("WSA", "launch skipped: application shutting down");
        return;
    }
    log_connection("WSA", &format!("launch requested client={client:?}"));
    use std::os::windows::process::CommandExt;
    // No arguments: starts the subsystem itself without opening any Android
    // app window. WSA graphics logs go to null so they don't flood the terminal.
    let mut cmd = Command::new(client);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match cmd.spawn() {
        Ok(child) => log_connection("WSA", &format!("launch spawned pid={}", child.id())),
        Err(e) => log_connection("WSA", &format!("launch failed: {e}")),
    }
}

pub(crate) fn wsa_running() -> bool {
    wsa_running_with_deadline(None).unwrap_or(false)
}

fn wsa_running_with_deadline(deadline: Option<Instant>) -> Option<bool> {
    let timeout = match deadline {
        Some(deadline) => command_budget(budget_remaining(deadline)),
        None => Duration::from_secs(COMMAND_TIMEOUT_SECS),
    };
    if timeout.is_zero() {
        log_connection("ADB", "wsa_running skipped: budget exhausted");
        return None;
    }
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", "IMAGENAME eq WsaClient.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW);
    let result = run_command(&mut cmd, timeout);
    result
        .success
        .then(|| result.stdout.to_lowercase().contains("wsaclient.exe"))
}

fn connected(
    adb: &Path,
    attempt: u32,
    start: Instant,
    deadline: Instant,
    recovery: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    wait_for_android_services(adb, deadline, recovery, cancelled)?;
    log_connection(
        "ADB",
        &format!(
            "connection established attempt={attempt} elapsed_ms={} target={ADB_TARGET}",
            start.elapsed().as_millis()
        ),
    );
    Ok(())
}

fn wait_for_android_services(
    adb: &Path,
    deadline: Instant,
    recovery: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    let mut last_error = String::new();
    loop {
        let remaining = command_budget(budget_remaining(deadline));
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        if remaining.is_zero() || app_shutting_down() {
            return Err(format!(
                "Службы Android package и activity не готовы: {last_error}"
            ));
        }
        let mut command = adb_cmd(adb);
        let services = if recovery {
            "service check package; service check activity; service check window"
        } else {
            "service check package; service check activity"
        };
        command.args(["shell", services]);
        let result = run_command(&mut command, remaining);
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        if result.success
            && android_services_ready(&result.stdout)
            && (!recovery
                || result
                    .stdout
                    .lines()
                    .any(|line| line.trim() == "Service window: found"))
        {
            return Ok(());
        }
        last_error = describe_result(&result);
        log_connection(
            "ADB",
            &format!("Waiting for Android services: {last_error}"),
        );
        sleep_recovery_poll(
            budget_remaining(deadline).min(Duration::from_millis(RETRY_INTERVAL_MS)),
            cancelled,
        );
    }
}

fn android_services_ready(output: &str) -> bool {
    ["Service package: found", "Service activity: found"]
        .iter()
        .all(|service| output.lines().any(|line| line.trim() == *service))
}

pub(crate) fn format_connection_error(
    state: AdbConnectionState,
    attempts: u32,
    elapsed_ms: u128,
    last_error: &str,
) -> String {
    let last = last_error.trim();
    format!(
        "Не удалось подключиться к WSA через ADB.\nАдрес: {ADB_TARGET}\nСостояние: {state:?}\nПопыток: {attempts}\nВремя: {elapsed_ms} мс\nПоследняя ошибка: {}",
        if last.is_empty() { "—" } else { last }
    )
}

pub fn ensure_adb_connected(adb: &Path) -> Result<(), String> {
    ensure_adb_connected_impl(
        adb,
        Instant::now() + Duration::from_secs(CONNECTION_TIMEOUT_SECS),
        false,
        true,
        &|| false,
    )
}

pub(crate) fn ensure_adb_connected_recovery(
    adb: &Path,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    ensure_adb_connected_impl(adb, deadline, true, true, cancelled)
}

/// Use the ordinary ADB reconnect/readiness path without ever launching WSA.
pub(crate) fn wait_for_adb_reconnect(adb: &Path, deadline: Instant) -> Result<(), String> {
    ensure_adb_connected_impl(adb, deadline, true, false, &|| false)
}

pub(crate) fn sleep_recovery_poll(duration: Duration, cancelled: &impl Fn() -> bool) {
    let deadline = Instant::now() + duration;
    while !app_shutting_down() && !cancelled() {
        let remaining = budget_remaining(deadline);
        if remaining.is_zero() {
            break;
        }
        sleep_bounded(remaining.min(Duration::from_millis(100)));
    }
}

fn ensure_adb_connected_impl(
    adb: &Path,
    deadline: Instant,
    recovery: bool,
    allow_launch: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    if cancelled() {
        return Err("WSA recovery cancelled".into());
    }
    if app_shutting_down() {
        log_connection("ADB", "connection refused: application shutting down");
        return Err("Application is shutting down".to_string());
    }
    let start = Instant::now();

    if !adb_executable_exists(adb) {
        let message = format!("ADB executable not found: {}", adb.display());
        log_connection(
            "ADB",
            &format!(
                "attempt=0 elapsed_ms={} state=Unknown error={message}",
                start.elapsed().as_millis()
            ),
        );
        return Err(message);
    }

    // Lock waiting is part of the same 45 s budget.
    let guard = loop {
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        let lock = &ADB_INIT_LOCK;
        match lock.try_lock() {
            Ok(held) => break held,
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    let message = format!(
                        "ADB init lock waited longer than {} ms",
                        CONNECTION_TIMEOUT_SECS * 1000
                    );
                    log_connection(
                        "ADB",
                        &format!("elapsed_ms={} {message}", start.elapsed().as_millis()),
                    );
                    return Err(message);
                }
                std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
            }
            Err(TryLockError::Poisoned(_)) => return Err("ADB lock poisoned".to_string()),
        }
    };
    let _guard = guard;

    let mut attempt = 0u32;
    let mut launched = false;
    let mut last_state = AdbConnectionState::Unknown;
    let mut last_error = String::new();

    loop {
        attempt += 1;
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        if app_shutting_down() {
            log_connection("ADB", "connection aborted: application shutting down");
            return Err("Application is shutting down".to_string());
        }

        // Step 1-3: check the existing connection.
        let remaining = command_budget(budget_remaining(deadline));
        if remaining.is_zero() {
            break;
        }
        let state_result = probe_get_state(adb, remaining);
        let state = classify_get_state(&state_result);
        if state_rank(state) >= state_rank(last_state) {
            last_state = state;
            last_error = describe_result(&state_result);
        }
        log_probe("initial-get-state", attempt, start, state, &state_result);
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        if state == AdbConnectionState::Ready {
            return connected(adb, attempt, start, deadline, recovery, cancelled);
        }

        // Step 4: connect to the single allowed target.
        let remaining = command_budget(budget_remaining(deadline));
        if remaining.is_zero() {
            break;
        }
        let connect = adb_connect_probe_with_timeout(adb, remaining);
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        let connect_state = classify_connect(&connect);
        if state_rank(connect_state) >= state_rank(last_state) {
            last_state = connect_state;
            last_error = describe_result(&connect);
        }
        log_connection(
            "ADB",
            &format!(
                "attempt={attempt} elapsed_ms={} stage=connect state={connect_state:?}",
                start.elapsed().as_millis()
            ),
        );

        // Step 5: only get-state == "device" confirms readiness.
        let remaining = command_budget(budget_remaining(deadline));
        if remaining.is_zero() {
            break;
        }
        let after = probe_get_state(adb, remaining);
        if cancelled() {
            return Err("WSA recovery cancelled".into());
        }
        let after_state = classify_get_state(&after);
        if state_rank(after_state) >= state_rank(last_state) {
            last_state = after_state;
            last_error = describe_result(&after);
        }
        log_probe(
            "post-connect-get-state",
            attempt,
            start,
            after_state,
            &after,
        );

        // Steps 6-7: request WSA launch at most once per cycle.
        match decide(
            after_state == AdbConnectionState::Ready,
            launched,
            command_budget(budget_remaining(deadline)),
        ) {
            ConnectionDecision::Success => {
                return connected(adb, attempt, start, deadline, recovery, cancelled);
            }
            ConnectionDecision::Fail => break,
            ConnectionDecision::LaunchWsa if allow_launch => {
                // A failed process query is not proof WSA needs launching.
                let needs_launch =
                    !recovery || wsa_running_with_deadline(Some(deadline)) == Some(false);
                if cancelled() {
                    return Err("WSA recovery cancelled".into());
                }
                if needs_launch {
                    launch_wsa_once(recovery);
                    launched = true;
                }
                log_connection(
                    "ADB",
                    &format!(
                        "wsa_running={:?} attempt={attempt} elapsed_ms={}",
                        wsa_running_with_deadline(Some(deadline)),
                        start.elapsed().as_millis()
                    ),
                );
            }
            ConnectionDecision::LaunchWsa | ConnectionDecision::Retry => {}
        }

        // Step 8: retry within the shared budget.
        let remaining = budget_remaining(deadline);
        if remaining.is_zero() {
            break;
        }
        sleep_recovery_poll(
            remaining.min(Duration::from_millis(RETRY_INTERVAL_MS)),
            cancelled,
        );
    }

    let message = format_connection_error(
        last_state,
        attempt,
        start.elapsed().as_millis(),
        &last_error,
    );
    log_connection(
        "ADB",
        &format!(
            "connection failed attempt={attempt} elapsed_ms={} state={last_state:?} error={}",
            start.elapsed().as_millis(),
            truncate(&last_error)
        ),
    );
    Err(message)
}

#[cfg(test)]
mod tests {
    #[test]
    fn adb_connection_log_replaces_its_single_archive() -> std::io::Result<()> {
        use std::io::{Read, Seek, SeekFrom};

        let directory = std::env::temp_dir().join(format!(
            "apricot-adb-log-test-{}-{}",
            std::process::id(),
            super::SystemTime::now()
                .duration_since(super::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory)?;
        let check = (|| {
            let log = directory.join(super::LOG_FILE_NAME);
            let archive = log.with_extension("log.1");
            std::fs::write(&archive, b"old archive")?;
            std::fs::File::create(&log)?.set_len(super::MAX_LOG_BYTES - 2)?;
            super::append_rotating_log(&log, "x")?;
            let at_limit = std::fs::metadata(&log)?.len();
            let lease = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(log.with_extension("log.lock"))?;
            lease.try_lock().map_err(std::io::Error::other)?;
            super::append_rotating_log(&log, "y")?;
            drop(lease);
            super::append_rotating_log(&log, "z")?;
            let mut archive = std::fs::File::open(archive)?;
            let mut tail = [0; 4];
            archive.seek(SeekFrom::End(-4))?;
            archive.read_exact(&mut tail)?;
            Ok::<_, std::io::Error>((
                at_limit,
                archive.metadata()?.len(),
                tail,
                std::fs::read(&log)?,
            ))
        })();
        std::fs::remove_dir_all(directory)?;
        let (at_limit, archived, tail, current) = check?;
        assert_eq!(at_limit, super::MAX_LOG_BYTES);
        assert_eq!(archived, super::MAX_LOG_BYTES + 2);
        assert_eq!(&tail, b"x\ny\n");
        assert_eq!(current, b"z\n");
        Ok(())
    }

    #[test]
    fn android_services_must_both_be_registered() {
        assert!(super::android_services_ready(
            "Service package: found\r\nService activity: found\r\n"
        ));
        assert!(!super::android_services_ready(
            "Service package: found\nService activity: not found\n"
        ));
        assert!(!super::android_services_ready(
            "Service package: not found\nService activity: found\n"
        ));
    }

    use super::*;

    fn result(
        success: bool,
        exit_code: Option<i32>,
        stdout: &str,
        stderr: &str,
        timed_out: bool,
    ) -> AdbCommandResult {
        AdbCommandResult {
            success,
            exit_code,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
            duration_ms: 42,
            timed_out,
        }
    }

    #[test]
    fn device_already_ready() {
        let r = result(true, Some(0), "device\n", "", false);
        assert_eq!(classify_get_state(&r), AdbConnectionState::Ready);
        assert_eq!(classify_connect(&r), AdbConnectionState::Unknown);
    }

    #[test]
    fn connection_refused_from_real_output() {
        let r = result(
            true,
            Some(0),
            "cannot connect to 127.0.0.1:58526: Подключение не установлено, т.к. конечный компьютер отверг запрос на подключение. (10061)\n",
            "",
            false,
        );
        assert_eq!(
            classify_get_state(&r),
            AdbConnectionState::ConnectionRefused
        );
        assert_eq!(classify_connect(&r), AdbConnectionState::ConnectionRefused);
    }

    #[test]
    fn device_not_found_is_not_connection_refused() {
        let r = result(
            false,
            Some(1),
            "",
            "error: device '127.0.0.1:58526' not found\n",
            false,
        );
        assert_eq!(classify_get_state(&r), AdbConnectionState::Disconnected);
    }

    #[test]
    fn device_offline() {
        let r = result(true, Some(0), "offline\n", "", false);
        assert_eq!(classify_get_state(&r), AdbConnectionState::Offline);
    }

    #[test]
    fn device_unauthorized() {
        let r = result(true, Some(0), "unauthorized\n", "", false);
        assert_eq!(classify_get_state(&r), AdbConnectionState::Unauthorized);
    }

    #[test]
    fn unknown_adb_response() {
        let r = result(true, Some(0), "something unexpected\n", "", false);
        assert_eq!(classify_get_state(&r), AdbConnectionState::Unknown);
        let empty = result(false, Some(1), "", "", false);
        assert_eq!(classify_get_state(&empty), AdbConnectionState::Unknown);
    }

    #[test]
    fn command_timed_out() {
        let r = result(false, None, "", "", true);
        assert_eq!(classify_get_state(&r), AdbConnectionState::CommandTimedOut);
        assert_eq!(classify_connect(&r), AdbConnectionState::CommandTimedOut);
    }

    #[test]
    fn adb_executable_missing() {
        let missing = std::env::temp_dir().join(format!("apricot-no-adb-{}", std::process::id()));
        assert!(!adb_executable_exists(&missing));
    }

    #[test]
    fn refusal_state_outlives_generic_disconnection() {
        assert!(
            state_rank(AdbConnectionState::ConnectionRefused)
                > state_rank(AdbConnectionState::Disconnected)
        );
        assert!(
            state_rank(AdbConnectionState::Ready)
                > state_rank(AdbConnectionState::ConnectionRefused)
        );
    }

    #[test]
    fn command_budget_caps_at_command_timeout() {
        assert_eq!(
            command_budget(Duration::from_secs(45)),
            Duration::from_secs(COMMAND_TIMEOUT_SECS)
        );
    }

    #[test]
    fn command_budget_uses_remaining_minus_guard() {
        assert_eq!(
            command_budget(Duration::from_secs(3)),
            Duration::from_millis(2900)
        );
    }

    #[test]
    fn command_budget_zero_when_remaining_too_small() {
        assert_eq!(command_budget(Duration::from_millis(50)), Duration::ZERO);
    }

    #[test]
    fn wsa_client_prefers_existing_alias() {
        let dir = std::env::temp_dir().join(format!("apricot-wsa-alias-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let alias = dir.join("alias-WsaClient.exe");
        let direct = dir.join("direct-WsaClient.exe");
        std::fs::write(&alias, b"").expect("alias file");
        std::fs::write(&direct, b"").expect("direct file");
        assert_eq!(
            resolve_wsa_client(Some(alias.clone()), Some(direct.clone())),
            Some(alias)
        );
        let missing = dir.join("nope.exe");
        assert_eq!(
            resolve_wsa_client(Some(missing), Some(direct.clone())),
            Some(direct)
        );
        assert_eq!(resolve_wsa_client(None, None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exit_request_transitions_cover_all_states() {
        assert_eq!(
            exit_request_transition(AppShutdownState::Running),
            (
                ExitRequestDecision::StartShutdown,
                AppShutdownState::ShuttingDown
            )
        );
        assert_eq!(
            exit_request_transition(AppShutdownState::ShuttingDown),
            (
                ExitRequestDecision::SuppressExit,
                AppShutdownState::ShuttingDown
            )
        );
        assert_eq!(
            exit_request_transition(AppShutdownState::ShutdownComplete),
            (
                ExitRequestDecision::AllowExit,
                AppShutdownState::ShutdownComplete
            )
        );
    }

    #[test]
    fn repeated_exit_requests_never_restart_cleanup() {
        // Simulate: first request starts cleanup, repeats are suppressed,
        // and only after ShutdownComplete is exit allowed.
        let mut state = AppShutdownState::Running;
        let (decision, next) = exit_request_transition(state);
        assert_eq!(decision, ExitRequestDecision::StartShutdown);
        state = next;
        for _ in 0..3 {
            let (decision, next) = exit_request_transition(state);
            assert_eq!(decision, ExitRequestDecision::SuppressExit);
            state = next;
            assert_eq!(state, AppShutdownState::ShuttingDown);
        }
        state = AppShutdownState::ShutdownComplete;
        let (decision, next) = exit_request_transition(state);
        assert_eq!(decision, ExitRequestDecision::AllowExit);
        assert_eq!(next, AppShutdownState::ShutdownComplete);
    }

    #[test]
    fn global_exit_request_sequence() {
        // Only this test touches the global state. It must restore `Running`
        // afterwards: the flag is process-global and parallel tests (e.g. the
        // Meitu shutdown orchestration tests) early-return while it reads
        // anything but `Running`.
        assert_eq!(begin_exit_request(), ExitRequestDecision::StartShutdown);
        assert!(app_shutting_down());
        assert_eq!(begin_exit_request(), ExitRequestDecision::SuppressExit);
        complete_app_shutdown();
        assert_eq!(begin_exit_request(), ExitRequestDecision::AllowExit);
        APP_SHUTDOWN_STATE.store(AppShutdownState::Running as u8, Ordering::Release);
    }

    #[test]
    fn total_budget_exhausted() {
        assert_eq!(
            decide(false, true, Duration::ZERO),
            ConnectionDecision::Fail
        );
        assert_eq!(
            decide(false, false, Duration::ZERO),
            ConnectionDecision::Fail
        );
    }

    #[test]
    fn wsa_launch_happens_once_and_only_when_needed() {
        let live = Duration::from_secs(1);
        assert_eq!(decide(false, false, live), ConnectionDecision::LaunchWsa);
        assert_eq!(decide(false, true, live), ConnectionDecision::Retry);
        assert_eq!(decide(true, false, live), ConnectionDecision::Success);
        assert_eq!(decide(true, true, live), ConnectionDecision::Success);
    }

    #[test]
    fn error_message_contains_diagnostics() {
        let message = format_connection_error(
            AdbConnectionState::ConnectionRefused,
            12,
            45_000,
            "connection refused (10061)",
        );
        assert!(message.contains(ADB_TARGET));
        assert!(message.contains("ConnectionRefused"));
        assert!(message.contains("12"));
        assert!(message.contains("45"));
        assert!(message.contains("10061"));
    }

    #[test]
    fn describe_result_keeps_stderr_and_timeout() {
        let r = result(false, Some(1), "", "error: device not found\n", false);
        assert_eq!(describe_result(&r), "error: device not found");
        let timed = result(false, None, "", "", true);
        assert_eq!(describe_result(&timed), "command timed out");
    }

    #[test]
    fn recovery_cancellation_is_checked_before_device_access() {
        let err = ensure_adb_connected_recovery(
            Path::new("unused-adb"),
            Instant::now() + Duration::from_secs(3),
            &|| true,
        )
        .unwrap_err();
        assert_eq!(err, "WSA recovery cancelled");
    }

    #[test]
    #[ignore = "requires running WSA; takes up to 3 * 45 s"]
    fn live_wsa_three_sequential_connections() {
        let adb = adb_path().expect("adb.exe must exist");
        eprintln!("[LIVE] wsa_running={} target={ADB_TARGET}", wsa_running());
        let mut successes = 0;
        for n in 1..=3 {
            let started = Instant::now();
            let outcome = ensure_adb_connected(&adb);
            let elapsed_ms = started.elapsed().as_millis();
            match outcome {
                Ok(()) => {
                    successes += 1;
                    eprintln!("[LIVE] connection {n}: ok elapsed_ms={elapsed_ms}");
                }
                Err(e) => eprintln!("[LIVE] connection {n}: failed elapsed_ms={elapsed_ms} {e}"),
            }
        }
        eprintln!(
            "[LIVE] successes={successes}/3 wsa_running={}",
            wsa_running()
        );
        assert_eq!(successes, 3, "Expected 3 successful WSA connections");
    }
}
