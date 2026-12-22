//! Queue-scoped temporary Android animation settings and crash recovery.
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use super::{
    adb_connection::{
        ADB_TARGET, adb_cmd, adb_path, describe_result, run_command, wait_for_adb_reconnect,
    },
    meitu_worker::quote,
};

const KEYS: [&str; 3] = [
    "window_animation_scale",
    "transition_animation_scale",
    "animator_duration_scale",
];
const JOURNAL: &str = "android-animations-restore.json";
const MAX_RUNTIME_RECOVERIES: u8 = 3;
const VERSION: u32 = 1;
const TIMEOUT: Duration = Duration::from_secs(5);
const RESTORE_RECONNECT_BUDGET: Duration = Duration::from_secs(25);
type Scales = [Option<String>; 3];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Environment {
    adb_target: String,
    android_id: String,
    serial: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u32,
    environment: Environment,
    session: String,
    // None means absent. Some("null") is a literal present value.
    original: Scales,
}

struct Batch {
    session: String,
    data: PathBuf,
    prepared: bool,
    runtime_recoveries: u8,
    _lease: File,
}

static BATCH: Mutex<Option<Batch>> = Mutex::new(None);

fn data(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map_err(|error| error.to_string())
}

fn claim(data: &Path) -> Result<File, String> {
    fs::create_dir_all(data).map_err(|error| error.to_string())?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data.join("android-animations.lock"))
        .map_err(|error| error.to_string())?;
    file.try_lock()
        .map_err(|error| format!("Apricot: Android animation settings are in use: {error}"))?;
    Ok(file)
}

fn valid_session(session: &str) -> bool {
    !session.is_empty()
        && session.len() <= 100
        && session
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

pub(super) fn reserve(app: &tauri::AppHandle, session: String) -> Result<(), String> {
    let mut slot = BATCH.lock().map_err(|error| error.to_string())?;
    if slot.is_some() {
        return Err("Meitu: another processing queue is active".into());
    }
    if !valid_session(&session) {
        return Err("Meitu: invalid animation session".into());
    }
    let data = data(app)?;
    let lease = claim(&data)?;
    *slot = Some(Batch {
        session,
        data,
        prepared: false,
        runtime_recoveries: 0,
        _lease: lease,
    });
    Ok(())
}

pub(super) fn ensure_owner(session: &str) -> Result<(), String> {
    let slot = BATCH.lock().map_err(|error| error.to_string())?;
    if slot.as_ref().is_some_and(|batch| batch.session == session) {
        Ok(())
    } else {
        Err("Meitu: this queue does not own the Android animation session".into())
    }
}

pub(super) fn prepare(adb: &Path, session: &str) -> Result<Option<String>, String> {
    let mut slot = BATCH.lock().map_err(|error| error.to_string())?;
    let batch = slot
        .as_mut()
        .filter(|batch| batch.session == session)
        .ok_or("Meitu: this queue does not own the Android animation session")?;
    if batch.prepared {
        return Ok(None); // Existing queue re-preparing its workers after recovery.
    }
    let result = begin(&batch.data, session, &mut Adb(adb, None))?;
    batch.prepared = true;
    Ok(result)
}

pub(super) fn claim_runtime_recovery(session: &str) -> Result<u8, String> {
    let mut slot = BATCH.lock().map_err(|error| error.to_string())?;
    let batch = slot
        .as_mut()
        .filter(|batch| batch.session == session && batch.prepared)
        .ok_or("Meitu: no active prepared queue for runtime recovery")?;
    next_runtime_recovery(&mut batch.runtime_recoveries)
}

fn next_runtime_recovery(attempts: &mut u8) -> Result<u8, String> {
    if *attempts >= MAX_RUNTIME_RECOVERIES {
        return Err("[WSA recovery] recovery attempt limit reached (3)".into());
    }
    *attempts += 1;
    Ok(*attempts)
}

pub(super) fn reassert_after_runtime_loss(adb: &Path, session: &str) -> Result<(), String> {
    let slot = BATCH.lock().map_err(|error| error.to_string())?;
    let batch = slot
        .as_ref()
        .filter(|batch| batch.session == session && batch.prepared)
        .ok_or("Meitu: animation session changed during runtime recovery")?;
    reassert_journal(&batch.data, session, &mut Adb(adb, None)).map_err(pending)
}

fn reassert_journal(data: &Path, session: &str, device: &mut impl Settings) -> Result<(), String> {
    let Some(entry) = load(data)? else {
        // Initial prepare had already restored the baseline after animation-disable failure.
        return Ok(());
    };
    if entry.session != session || device.identity()? != entry.environment {
        return Err("runtime recovery does not own this Android animation journal".into());
    }
    let off: Scales = std::array::from_fn(|_| Some("0".into()));
    if device.read(&entry.environment)? != off {
        device.write(&entry.environment, &off, false)?;
        if device.read(&entry.environment)? != off {
            return Err("reapplied Android animation settings could not be verified".into());
        }
        log(session, "recovery-reassert", None);
    }
    // The pre-queue original snapshot survives until the usual finish/restore.
    Ok(())
}

pub(super) fn finish(session: &str) -> Result<(), String> {
    let mut slot = BATCH.lock().map_err(|error| error.to_string())?;
    if slot.as_ref().is_none_or(|batch| batch.session != session) {
        return Err("Meitu: this queue does not own the Android animation session".into());
    }
    let batch = slot.take().expect("checked session");
    // Release the lease even if ADB disappeared. Unverified state remains on disk.
    if let Some(entry) = load(&batch.data).map_err(pending)? {
        let adb = adb_path().map_err(pending)?;
        restore_at_queue_finish(&batch.data, &entry, &mut Adb(&adb, None)).map_err(pending)?;
    }
    Ok(())
}

pub(super) fn ensure_no_queue() -> Result<(), String> {
    if BATCH.lock().map_err(|error| error.to_string())?.is_some() {
        return Err(
            "Meitu: дождитесь завершения пакетной обработки, прежде чем открывать Meitu вручную"
                .into(),
        );
    }
    Ok(())
}

pub(super) fn manual(app: &tauri::AppHandle, adb: &Path) -> Result<File, String> {
    ensure_no_queue()?;
    let data = data(app)?;
    let lease = claim(&data)?;
    recover(&data, &mut Adb(adb, None), true)?;
    Ok(lease)
}

fn valid_environment(env: &Environment) -> bool {
    env.adb_target == ADB_TARGET
        && env.android_id.len() == 16
        && env.android_id.bytes().all(|c| c.is_ascii_hexdigit())
        && env.android_id.bytes().any(|c| c != b'0')
        // ro.serialno can be blank on WSA. The owner Android ID is mandatory.
        && env.serial.len() <= 128
        && env.serial.bytes().all(|c| c.is_ascii_graphic())
}

fn valid_value(value: &str) -> bool {
    value.len() <= 128 && !value.chars().any(char::is_control)
}

fn load(data: &Path) -> Result<Option<Journal>, String> {
    let bytes = match fs::read(data.join(JOURNAL)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("reading animation journal: {error}")),
    };
    let entry: Journal = serde_json::from_slice(&bytes)
        .map_err(|error| format!("invalid animation journal: {error}"))?;
    if entry.version != VERSION
        || !valid_environment(&entry.environment)
        || !valid_session(&entry.session)
        || entry
            .original
            .iter()
            .flatten()
            .any(|value| !valid_value(value))
    {
        return Err("unsupported or invalid animation journal".into());
    }
    Ok(Some(entry))
}

fn save(data: &Path, entry: &Journal) -> Result<(), String> {
    let pending = data.join(format!(".{JOURNAL}.{}", entry.session));
    let bytes = serde_json::to_vec_pretty(entry).map_err(|error| error.to_string())?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&pending)
        .map_err(|error| format!("creating temporary animation journal: {error}"))?;
    let written = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&pending, data.join(JOURNAL)));
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result.map_err(|error| format!("persisting animation journal: {error}"))
}

trait Settings {
    fn identity(&mut self) -> Result<Environment, String>;
    fn reconnect(&mut self, deadline: Instant) -> Result<(), String>;
    fn read(&mut self, environment: &Environment) -> Result<Scales, String>;
    fn write(
        &mut self,
        environment: &Environment,
        values: &Scales,
        restore: bool,
    ) -> Result<(), String>;
}

struct Adb<'a>(&'a Path, Option<Instant>);

impl Adb<'_> {
    fn shell(&self, script: &str) -> Result<String, String> {
        let timeout = self.1.map_or(TIMEOUT, |deadline| {
            deadline
                .saturating_duration_since(Instant::now())
                .min(TIMEOUT)
        });
        if timeout.is_zero() {
            return Err("animation restore reconnect budget exhausted".into());
        }
        let result = run_command(adb_cmd(self.0).args(["shell", script]), timeout);
        if result.success {
            Ok(result.stdout)
        } else {
            Err(describe_result(&result))
        }
    }

    fn scope(environment: &Environment) -> String {
        // Check the stable identity again *inside the same shell* as writes
        // or reads. A network reconnect must not replay old values on a peer.
        format!(
            "a=$(settings --user 0 get secure android_id) && s=$(getprop ro.serialno) && [ \"$a\" = {} ] && [ \"$s\" = {} ] || exit 81; ",
            quote(&environment.android_id),
            quote(&environment.serial)
        )
    }
}

impl Settings for Adb<'_> {
    fn reconnect(&mut self, deadline: Instant) -> Result<(), String> {
        self.1 = Some(deadline);
        wait_for_adb_reconnect(self.0, deadline)
    }

    fn identity(&mut self) -> Result<Environment, String> {
        let output = self.shell(r#"a=$(settings --user 0 get secure android_id) && s=$(getprop ro.serialno) && printf 'id=%s\nserial=%s\n' "$a" "$s""#)?;
        let mut lines = output.lines();
        let android_id = lines.next().and_then(|line| line.strip_prefix("id="));
        let serial = lines.next().and_then(|line| line.strip_prefix("serial="));
        let environment = Environment {
            adb_target: ADB_TARGET.into(),
            android_id: android_id.unwrap_or("").into(),
            serial: serial.ok_or("Android identity is unavailable")?.into(),
        };
        if !valid_environment(&environment) || lines.next().is_some() {
            return Err("Android identity is unavailable or ambiguous".into());
        }
        Ok(environment)
    }

    fn read(&mut self, environment: &Environment) -> Result<Scales, String> {
        let script = format!(
            "{}all=$(settings list global) || exit 82; for k in {}; do v=$(settings get global \"$k\") || exit 83; if printf '%s\\n' \"$all\" | grep -Fxq \"$k=$v\"; then printf '%s=present:%s\\n' \"$k\" \"$v\"; elif [ \"$v\" = null ]; then printf '%s=absent\\n' \"$k\"; else exit 84; fi; done",
            Self::scope(environment),
            KEYS.join(" ")
        );
        parse_scales(&self.shell(&script)?)
    }

    fn write(
        &mut self,
        environment: &Environment,
        values: &Scales,
        restore: bool,
    ) -> Result<(), String> {
        let mut script = Self::scope(environment);
        script.push_str("failed=0; ");
        for (key, value) in KEYS.iter().zip(values) {
            let cmd = match value {
                Some(value) => format!("settings put global {key} {}", quote(value)),
                None => format!("settings delete global {key}"),
            };
            script.push_str(&cmd);
            script.push_str(if restore {
                " >/dev/null || failed=1; "
            } else {
                " >/dev/null || exit 85; "
            });
        }
        script.push_str("exit \"$failed\"");
        self.shell(&script).map(|_| ())
    }
}

fn parse_scales(output: &str) -> Result<Scales, String> {
    let mut values = [None, None, None];
    let mut lines = output.lines();
    for (index, key) in KEYS.into_iter().enumerate() {
        let value = lines
            .next()
            .and_then(|line| line.split_once('='))
            .filter(|(candidate, _)| *candidate == key)
            .map(|(_, value)| value)
            .ok_or("Missing or unexpected Android animation setting")?;
        if value == "absent" {
            continue;
        }
        let value = value
            .strip_prefix("present:")
            .filter(|value| valid_value(value))
            .ok_or("Invalid Android animation scale")?;
        values[index] = Some(value.into());
    }
    if lines.next().is_some() {
        return Err("Unexpected Android animation settings output".into());
    }
    Ok(values)
}

struct RestoreFailure {
    message: String,
    retry: bool,
}

impl RestoreFailure {
    fn terminal(message: String) -> Self {
        Self {
            message,
            retry: false,
        }
    }

    fn readback(message: String) -> Self {
        Self {
            message,
            retry: true,
        }
    }
}

fn identity_read_failed(error: String) -> RestoreFailure {
    let lower = error.to_ascii_lowercase();
    let transport = [
        "device offline",
        "device '127.0.0.1:58526' not found",
        "no devices/emulators found",
        "adb disconnected",
        "transport is closing",
        "connection reset",
        "broken pipe",
        "deadobjectexception",
        "timed out",
    ]
    .iter()
    .any(|marker| lower.contains(marker));
    RestoreFailure {
        message: format!("animation restore device check failed: {error}"),
        retry: transport,
    }
}

fn restore_attempt(
    data: &Path,
    entry: &Journal,
    device: &mut impl Settings,
) -> Result<(), RestoreFailure> {
    if device.identity().map_err(identity_read_failed)? != entry.environment {
        return Err(RestoreFailure::terminal(
            "connected Android is not the environment that owns the journal".into(),
        ));
    }
    let started = Instant::now();
    if device.read(&entry.environment).map_err(|error| {
        RestoreFailure::readback(format!(
            "animation restore initial readback failed: {error}"
        ))
    })? != entry.original
    {
        let written = device.write(&entry.environment, &entry.original, true);
        let verification = match device.read(&entry.environment) {
            Ok(actual) if actual == entry.original => Ok(()),
            Ok(actual) => {
                let keys = KEYS
                    .into_iter()
                    .zip(actual.iter().zip(&entry.original))
                    .filter_map(|(key, (observed, expected))| (observed != expected).then_some(key))
                    .collect::<Vec<_>>()
                    .join(", ");
                Err(RestoreFailure::terminal(format!(
                    "animation restore readback differs for: {keys}"
                )))
            }
            Err(error) => Err(RestoreFailure::readback(format!(
                "animation restore readback failed: {error}"
            ))),
        };
        if let Err(mut failure) = verification {
            if let Err(write) = written {
                failure.message = format!(
                    "animation restore write failed: {write}; {}",
                    failure.message
                );
            }
            return Err(failure);
        }
    }
    fs::remove_file(data.join(JOURNAL))
        .map_err(|error| RestoreFailure::terminal(error.to_string()))?;
    log(&entry.session, "restore", Some(started));
    Ok(())
}

fn restore(data: &Path, entry: &Journal, device: &mut impl Settings) -> Result<(), String> {
    restore_attempt(data, entry, device).map_err(|failure| failure.message)
}

fn restore_at_queue_finish(
    data: &Path,
    entry: &Journal,
    device: &mut impl Settings,
) -> Result<(), String> {
    let failure = match restore_attempt(data, entry, device) {
        Ok(()) => return Ok(()),
        Err(failure) if !failure.retry => return Err(failure.message),
        Err(failure) => failure,
    };
    // Finish still owns the queue's OS lease. A new queue or manual editor
    // cannot race this one attempt at the fixed endpoint and same owner.
    log(&entry.session, "restore-reconnect", None);
    let deadline = Instant::now() + RESTORE_RECONNECT_BUDGET;
    device
        .reconnect(deadline)
        .map_err(|error| format!("{}; reconnect: {error}", failure.message))?;
    restore_attempt(data, entry, device)
        .map_err(|error| format!("{}; after reconnect: {}", failure.message, error.message))
}

fn pending(error: String) -> String {
    format!(
        "Meitu: не удалось восстановить анимации Android; журнал сохранён. Подключите исходную среду Android и повторите попытку. {error}"
    )
}

fn recover(data: &Path, device: &mut impl Settings, interrupted: bool) -> Result<(), String> {
    if let Some(entry) = load(data).map_err(pending)? {
        if interrupted {
            log(&entry.session, "recover", None);
        }
        restore(data, &entry, device).map_err(pending)?;
    }
    Ok(())
}

fn begin(data: &Path, session: &str, device: &mut impl Settings) -> Result<Option<String>, String> {
    recover(data, device, true)?;
    let environment = device.identity()?;
    let original = device.read(&environment)?;
    let entry = Journal {
        version: VERSION,
        environment,
        session: session.into(),
        original,
    };
    save(data, &entry)?;
    log(session, "backup", None);
    let off: Scales = std::array::from_fn(|_| Some("0".into()));
    let start = Instant::now();
    let disabled = device
        .write(&entry.environment, &off, false)
        .and_then(|()| {
            if device.read(&entry.environment)? == off {
                Ok(())
            } else {
                Err("disabled animation values could not be verified".into())
            }
        });
    log(session, "disable", Some(start));
    if let Err(error) = disabled {
        restore(data, &entry, device)
            .map_err(|failure| pending(format!("{failure}; disable: {error}")))?;
        return Ok(Some("Не удалось отключить анимации Android. Исходные значения восстановлены; обработка продолжится в обычном режиме.".into()));
    }
    Ok(None)
}

fn log(session: &str, action: &str, start: Option<Instant>) {
    // A disconnected console cannot abort settings recovery.
    let mut stderr = std::io::stderr().lock();
    if let Some(start) = start {
        let _ = writeln!(
            stderr,
            "[android.animations] session={session} action={action} elapsed_ms={}",
            start.elapsed().as_millis()
        );
    } else {
        let _ = writeln!(
            stderr,
            "[android.animations] session={session} action={action}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "apricot-animation-fixture-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join(JOURNAL));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn runtime_recovery_budget_is_per_queue_and_capped_at_three() {
        let mut attempts = 0;
        for expected in [1, 2, 3] {
            assert_eq!(next_runtime_recovery(&mut attempts), Ok(expected));
        }
        assert!(next_runtime_recovery(&mut attempts).is_err());
        let mut another_queue = 0;
        assert_eq!(next_runtime_recovery(&mut another_queue), Ok(1));
    }

    #[test]
    fn runtime_reassert_preserves_original_journal_and_requires_same_identity() {
        let fixture = Fixture::new();
        let mut device = Fake::new(&fixture.0);
        let original = device.values.clone();
        begin(&fixture.0, "queue", &mut device).unwrap();
        let snapshot = fs::read(fixture.0.join(JOURNAL)).unwrap();
        device.values = original.clone();
        reassert_journal(&fixture.0, "queue", &mut device).unwrap();
        let off: Scales = std::array::from_fn(|_| Some("0".into()));
        assert_eq!(device.values, off);
        assert_eq!(fs::read(fixture.0.join(JOURNAL)).unwrap(), snapshot);
        assert!(reassert_journal(&fixture.0, "other-queue", &mut device).is_err());
        let environment = device.env.clone();
        device.env.android_id = "aaaabbbbccccdddd".into();
        assert!(reassert_journal(&fixture.0, "queue", &mut device).is_err());
        assert_eq!(fs::read(fixture.0.join(JOURNAL)).unwrap(), snapshot);
        device.env = environment;
        restore(&fixture.0, &load(&fixture.0).unwrap().unwrap(), &mut device).unwrap();
        assert_eq!(device.values, original);
    }

    struct Fake {
        values: Scales,
        env: Environment,
        directory: PathBuf,
        writes: RefCell<Vec<bool>>,
        fail_disable: bool,
        fail_restore: bool,
        ignore_restore_write: bool,
        disconnect_after_restore: bool,
        offline: bool,
        reconnect_error: bool,
        reconnect_owner: Option<Environment>,
        reconnects: usize,
    }

    impl Fake {
        fn new(path: &Path) -> Self {
            Self {
                values: [Some("0.5".into()), None, Some("null".into())],
                env: Environment {
                    adb_target: ADB_TARGET.into(),
                    android_id: "abcd1234abcd1234".into(),
                    serial: "".into(),
                },
                directory: path.into(),
                writes: RefCell::default(),
                fail_disable: false,
                fail_restore: false,
                ignore_restore_write: false,
                disconnect_after_restore: false,
                offline: false,
                reconnect_error: false,
                reconnect_owner: None,
                reconnects: 0,
            }
        }
    }

    impl Settings for Fake {
        fn reconnect(&mut self, deadline: Instant) -> Result<(), String> {
            assert!(deadline > Instant::now());
            self.reconnects += 1;
            if self.reconnect_error {
                return Err("ADB still offline".into());
            }
            if let Some(environment) = self.reconnect_owner.take() {
                self.env = environment;
            }
            self.offline = false;
            Ok(())
        }

        fn identity(&mut self) -> Result<Environment, String> {
            if self.offline {
                Err("ADB disconnected".into())
            } else {
                Ok(self.env.clone())
            }
        }

        fn read(&mut self, env: &Environment) -> Result<Scales, String> {
            assert_eq!(env, &self.env);
            if self.offline {
                return Err("ADB disconnected".into());
            }
            Ok(self.values.clone())
        }

        fn write(
            &mut self,
            env: &Environment,
            values: &Scales,
            restore: bool,
        ) -> Result<(), String> {
            assert_eq!(env, &self.env);
            let entry = load(&self.directory)
                .unwrap()
                .expect("journal must exist before write");
            assert_eq!(&entry.environment, env);
            self.writes.borrow_mut().push(restore);
            if restore && self.fail_restore {
                return Err("restore failed".into());
            }
            if !restore && self.fail_disable {
                self.values[0] = values[0].clone();
                return Err("partial disable".into());
            }
            if restore && self.ignore_restore_write {
                return Ok(());
            }
            self.values.clone_from(values);
            if restore && self.disconnect_after_restore {
                self.offline = true;
            }
            Ok(())
        }
    }

    #[test]
    fn backups_preserve_exact_values_and_absence() {
        let fixture = Fixture::new();
        let mut fake = Fake::new(&fixture.0);
        let original = fake.values.clone();
        assert_eq!(begin(&fixture.0, "test-1", &mut fake).unwrap(), None);
        let journal = load(&fixture.0).unwrap().unwrap();
        assert_eq!(journal.original, original);
        assert!(fake.values.iter().all(|v| v.as_deref() == Some("0")));
        recover(&fixture.0, &mut fake, false).unwrap();
        assert_eq!(fake.values, original);
        assert!(!fixture.0.join(JOURNAL).exists());
        assert_eq!(&*fake.writes.borrow(), &[false, true]);
    }

    #[test]
    fn parse_distinguishes_absence_from_literal_null() {
        let parsed = parse_scales("window_animation_scale=present:0.50\r\ntransition_animation_scale=absent\r\nanimator_duration_scale=present:null\r\n").unwrap();
        assert_eq!(parsed, [Some("0.50".into()), None, Some("null".into())]);
        assert!(parse_scales("window_animation_scale=present:0\n").is_err());
    }

    #[test]
    fn partial_disable_restores_and_returns_warning() {
        let fixture = Fixture::new();
        let mut fake = Fake::new(&fixture.0);
        fake.fail_disable = true;
        let original = fake.values.clone();
        assert!(begin(&fixture.0, "test-2", &mut fake).unwrap().is_some());
        assert_eq!(fake.values, original);
        assert!(!fixture.0.join(JOURNAL).exists());
        assert_eq!(&*fake.writes.borrow(), &[false, true]);
    }

    #[test]
    fn lost_restore_readback_preserves_journal_until_same_android_confirms_without_rewrite() {
        let fixture = Fixture::new();
        let mut fake = Fake::new(&fixture.0);
        let original = fake.values.clone();
        begin(&fixture.0, "test-reconnect", &mut fake).unwrap();
        let snapshot = fs::read(fixture.0.join(JOURNAL)).unwrap();
        let entry = load(&fixture.0).unwrap().unwrap();
        fake.disconnect_after_restore = true;
        let error = restore(&fixture.0, &entry, &mut fake).unwrap_err();
        assert!(error.contains("animation restore readback failed: ADB disconnected"));
        assert_eq!(fs::read(fixture.0.join(JOURNAL)).unwrap(), snapshot);
        assert_eq!(fake.values, original);
        fake.offline = false;
        recover(&fixture.0, &mut fake, true).unwrap();
        assert!(!fixture.0.join(JOURNAL).exists());
        assert_eq!(&*fake.writes.borrow(), &[false, true]);
    }

    #[test]
    fn restore_exit_zero_with_different_values_keeps_the_journal() {
        let fixture = Fixture::new();
        let mut fake = Fake::new(&fixture.0);
        begin(&fixture.0, "test-mismatch", &mut fake).unwrap();
        let snapshot = fs::read(fixture.0.join(JOURNAL)).unwrap();
        let entry = load(&fixture.0).unwrap().unwrap();
        fake.ignore_restore_write = true;
        let error = restore(&fixture.0, &entry, &mut fake).unwrap_err();
        assert!(error.contains("animation restore readback differs for:"));
        assert!(error.contains("transition_animation_scale"));
        assert_eq!(fs::read(fixture.0.join(JOURNAL)).unwrap(), snapshot);
    }

    #[test]
    fn queue_finish_reconnects_once_and_verifies_original_values_without_rewrite() {
        let fixture = Fixture::new();
        let mut fake = Fake::new(&fixture.0);
        let original = fake.values.clone();
        begin(&fixture.0, "test-finish-reconnect", &mut fake).unwrap();
        fake.disconnect_after_restore = true;
        let entry = load(&fixture.0).unwrap().unwrap();
        restore_at_queue_finish(&fixture.0, &entry, &mut fake).unwrap();
        assert_eq!(fake.reconnects, 1);
        assert_eq!(fake.values, original);
        assert!(!fixture.0.join(JOURNAL).exists());
        assert_eq!(&*fake.writes.borrow(), &[false, true]);
    }

    #[test]
    fn queue_finish_retains_journal_if_reconnect_fails_or_returns_a_different_owner() {
        for wrong_owner in [true, false] {
            let fixture = Fixture::new();
            let mut fake = Fake::new(&fixture.0);
            begin(&fixture.0, "test-finish-reconnect-fails", &mut fake).unwrap();
            let entry = load(&fixture.0).unwrap().unwrap();
            let snapshot = fs::read(fixture.0.join(JOURNAL)).unwrap();
            fake.disconnect_after_restore = true;
            if wrong_owner {
                let mut other = fake.env.clone();
                other.android_id = "1234abcd1234abcd".into();
                fake.reconnect_owner = Some(other);
            } else {
                fake.reconnect_error = true;
            }
            let error = restore_at_queue_finish(&fixture.0, &entry, &mut fake).unwrap_err();
            assert!(error.contains(if wrong_owner {
                "not the environment that owns the journal"
            } else {
                "ADB still offline"
            }));
            assert_eq!(fake.reconnects, 1);
            assert_eq!(fs::read(fixture.0.join(JOURNAL)).unwrap(), snapshot);
            assert_eq!(&*fake.writes.borrow(), &[false, true]);
        }
    }

    #[test]
    fn failed_restore_retains_journal_until_same_environment_returns() {
        let fixture = Fixture::new();
        let mut fake = Fake::new(&fixture.0);
        let env = fake.env.clone();
        let original = fake.values.clone();
        fake.fail_disable = true;
        fake.fail_restore = true;
        assert!(begin(&fixture.0, "test-3", &mut fake).is_err());
        assert!(fixture.0.join(JOURNAL).exists());
        fake.fail_restore = false;
        fake.offline = true;
        assert!(recover(&fixture.0, &mut fake, true).is_err());
        fake.offline = false;
        fake.env.android_id = "1234abcd1234abcd".into();
        assert!(recover(&fixture.0, &mut fake, true).is_err());
        assert_eq!(&*fake.writes.borrow(), &[false, true]);
        assert!(fixture.0.join(JOURNAL).exists());
        fake.env = env;
        recover(&fixture.0, &mut fake, true).unwrap();
        recover(&fixture.0, &mut fake, true).unwrap();
        assert_eq!(fake.values, original);
        assert!(!fixture.0.join(JOURNAL).exists());
        assert_eq!(&*fake.writes.borrow(), &[false, true, true]);
    }
}
