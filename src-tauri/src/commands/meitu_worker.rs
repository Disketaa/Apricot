use std::{
    cell::Cell,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use super::adb_connection::{adb_cmd, describe_result, run_command};

thread_local! {
    static WORKER: Cell<usize> = const { Cell::new(0) };
}
static PROFILE: AtomicU32 = AtomicU32::new(0);
static SECOND_OPERATION: Mutex<()> = Mutex::new(());

pub(super) fn index() -> usize {
    WORKER.get()
}

pub(super) fn user() -> u32 {
    if index() == 0 {
        0
    } else {
        PROFILE.load(Ordering::Acquire)
    }
}

pub(super) fn enter(worker: Option<usize>) -> Result<Scope, String> {
    let index = worker.unwrap_or(0);
    if index > 1 {
        return Err("Meitu: допустимы только два обработчика".into());
    }
    let previous = WORKER.replace(index);
    Ok(Scope(previous))
}

pub(super) struct Scope(usize);

impl Drop for Scope {
    fn drop(&mut self) {
        WORKER.set(self.0);
    }
}

pub(super) fn operation(primary: &Mutex<()>) -> &Mutex<()> {
    if index() == 0 {
        primary
    } else {
        &SECOND_OPERATION
    }
}

pub(super) fn ensure_operation_idle(primary: &Mutex<()>, worker_id: usize) -> Result<(), String> {
    if worker_id > 1 {
        return Err("Meitu: недопустимый worker_id".into());
    }
    let idle = if worker_id == 0 {
        primary.try_lock().is_ok()
    } else {
        SECOND_OPERATION.try_lock().is_ok()
    };
    if idle {
        Ok(())
    } else {
        Err(format!("Meitu worker_id={worker_id} is still active"))
    }
}

pub(super) fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(super) fn command(adb: &Path, args: &[&str]) -> Result<String, String> {
    let result = run_command(adb_cmd(adb).args(args), Duration::from_secs(30));
    if result.success {
        Ok(result.stdout)
    } else {
        Err(describe_result(&result))
    }
}

pub(super) fn root(adb: &Path, script: &str) -> Result<String, String> {
    command(adb, &["shell", &format!("su -c {}", quote(script))])
}

pub(super) fn require_profile() -> Result<(), String> {
    if index() == 1 && user() == 0 {
        return Err("Тестовый профиль Meitu не запущен".into());
    }
    Ok(())
}

fn network_rule(adb: &Path, user: u32, insert: bool) -> Result<(), String> {
    let packages = command(
        adb,
        &[
            "shell",
            "pm",
            "list",
            "packages",
            "-U",
            "--user",
            "0",
            "com.mt.mtxx.mtxx",
        ],
    )?;
    let app_id: u32 = packages
        .lines()
        .find_map(|line| line.trim().strip_prefix("package:com.mt.mtxx.mtxx uid:"))
        .and_then(|uid| uid.parse().ok())
        .filter(|uid| *uid < 100_000)
        .ok_or("Не найден UID основного пакета Meitu")?;
    let uid = user * 100_000 + app_id;
    for firewall in ["iptables", "ip6tables"] {
        let rule = format!("OUTPUT -m owner --uid-owner {uid} -j REJECT");
        let script = if insert {
            format!(
                "({firewall} -C {rule} 2>/dev/null || {firewall} -I OUTPUT 1 -m owner --uid-owner {uid} -j REJECT) && {firewall} -C {rule}"
            )
        } else {
            format!("if {firewall} -C {rule} 2>/dev/null; then {firewall} -D {rule}; fi")
        };
        root(adb, &script)?;
    }
    Ok(())
}

pub(super) fn create_profile(adb: &Path) -> Result<(), String> {
    if index() == 0 {
        return Ok(());
    }
    if user() != 0 {
        return Err("Тестовый профиль Meitu уже используется".into());
    }
    let output = command(
        adb,
        &[
            "shell",
            "pm",
            "create-user",
            "--profileOf",
            "0",
            "--managed",
            "ApricotBatch",
        ],
    )?;
    let id: u32 = output
        .lines()
        .find_map(|line| line.trim().strip_prefix("Success: created user id "))
        .and_then(|id| id.parse().ok())
        .filter(|id| *id != 0)
        .ok_or_else(|| format!("WSA не создал тестовый профиль Meitu: {output}"))?;
    PROFILE.store(id, Ordering::Release);
    network_rule(adb, id, true)?;
    let id = id.to_string();
    command(adb, &["shell", "am", "start-user", "-w", &id])?;
    let installed = command(
        adb,
        &[
            "shell",
            "cmd",
            "package",
            "install-existing",
            "--user",
            &id,
            "com.mt.mtxx.mtxx",
        ],
    )?;
    if !installed.contains("installed for user:") {
        return Err(format!(
            "WSA не подключил Meitu к тестовому профилю: {installed}"
        ));
    }
    command(
        adb,
        &[
            "shell",
            "pm",
            "grant",
            "--user",
            &id,
            "com.mt.mtxx.mtxx",
            "android.permission.READ_MEDIA_IMAGES",
        ],
    )?;
    Ok(())
}

pub(super) fn remove_profile(adb: &Path) -> Result<(), String> {
    let id = user();
    if index() == 0 || id == 0 {
        return Ok(());
    }
    command(adb, &["shell", "pm", "remove-user", "-w", &id.to_string()])?;
    PROFILE.store(0, Ordering::Release);
    network_rule(adb, id, false)
}

pub(super) fn storage() -> String {
    if index() == 0 {
        "/sdcard".to_owned()
    } else {
        format!("/data/media/{}", user())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_idle_check_rejects_busy_worker() {
        let primary = Mutex::new(());
        assert!(ensure_operation_idle(&primary, 0).is_ok());
        let _guard = primary.lock().unwrap();
        assert!(ensure_operation_idle(&primary, 0).is_err());
    }

    #[test]
    fn worker_scope_is_thread_local_and_restored() {
        let primary = Mutex::new(());
        let _primary_operation = operation(&primary).lock().unwrap();
        {
            let _secondary = enter(Some(1)).unwrap();
            assert!(operation(&primary).try_lock().is_ok());
            assert_eq!(std::thread::spawn(index).join().unwrap(), 0);
            assert!(enter(Some(2)).is_err());
            assert_eq!(index(), 1);
        }
        assert_eq!(index(), 0);
    }
}
