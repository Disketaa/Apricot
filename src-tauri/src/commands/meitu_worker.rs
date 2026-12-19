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

const PROFILE_NAME: &str = "ApricotBatch";

fn discover_profile(dump: &str) -> Result<Option<u32>, String> {
    if !dump
        .lines()
        .any(|line| line.trim_start().starts_with("UserInfo{0:"))
    {
        return Err("Cannot verify Android users from dumpsys user".into());
    }
    let mut matches = Vec::new();
    let mut users = dump.lines().peekable();
    while let Some(line) = users.next() {
        let Some(info) = line.trim().strip_prefix("UserInfo{") else {
            continue;
        };
        let Some((fields, rest)) = info.split_once('}') else {
            continue;
        };
        let mut fields = fields.split(':');
        let (Some(id), Some(name)) = (fields.next(), fields.next()) else {
            continue;
        };
        if name != PROFILE_NAME {
            continue;
        }
        let id: u32 = id.parse().map_err(|_| "Invalid Apricot profile ID")?;
        let kind = users
            .peek()
            .and_then(|line| line.trim().strip_prefix("Type: "))
            .unwrap_or("");
        let parent = rest
            .split_whitespace()
            .find_map(|part| part.strip_prefix("parentId="));
        if id == 0 || kind != "android.os.usertype.profile.MANAGED" || parent != Some("0") {
            return Err(format!(
                "ApricotBatch user {id} has unexpected type or parent"
            ));
        }
        matches.push(id);
    }
    match matches.as_slice() {
        [] => Ok(None),
        [id] => Ok(Some(*id)),
        _ => Err(format!("Ambiguous ApricotBatch profiles: {matches:?}")),
    }
}

fn save_profile_mapping(id: u32) -> Result<(), String> {
    let root = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unavailable")?;
    let directory = std::path::PathBuf::from(root).join("Apricot");
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let mapping = serde_json::json!({"0": 0, "1": id});
    std::fs::write(directory.join("worker-profiles.json"), mapping.to_string())
        .map_err(|e| e.to_string())
}

pub(super) fn ensure_profile(adb: &Path) -> Result<(), String> {
    if index() == 0 {
        return Ok(());
    }
    let dump = command(adb, &["shell", "dumpsys", "user"])?;
    let id = if let Some(id) = discover_profile(&dump)? {
        id
    } else {
        let output = command(
            adb,
            &[
                "shell",
                "pm",
                "create-user",
                "--profileOf",
                "0",
                "--managed",
                PROFILE_NAME,
            ],
        )?;
        let id: u32 = output
            .lines()
            .find_map(|line| line.trim().strip_prefix("Success: created user id "))
            .and_then(|id| id.parse().ok())
            .filter(|id| *id != 0)
            .ok_or_else(|| format!("WSA не создал тестовый профиль Meitu: {output}"))?;
        let verified = command(adb, &["shell", "dumpsys", "user"])?;
        if discover_profile(&verified)? != Some(id) {
            return Err("Created profile could not be verified".into());
        }
        id
    };
    network_rule(adb, id, true)?;
    let id_text = id.to_string();
    command(adb, &["shell", "am", "start-user", "-w", &id_text])?;
    let installed = command(
        adb,
        &[
            "shell",
            "cmd",
            "package",
            "install-existing",
            "--user",
            &id_text,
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
            &id_text,
            "com.mt.mtxx.mtxx",
            "android.permission.READ_MEDIA_IMAGES",
        ],
    )?;
    let permission = command(adb, &["shell", "dumpsys", "package", "com.mt.mtxx.mtxx"])?;
    let user_header = format!("User {id}:");
    let granted = permission
        .lines()
        .skip_while(|line| !line.trim().starts_with(&user_header))
        .skip(1)
        .take_while(|line| !line.trim().starts_with("User "))
        .any(|line| {
            line.trim()
                .starts_with("android.permission.READ_MEDIA_IMAGES: granted=true")
        });
    if !granted {
        return Err(format!("Meitu media permission not granted for user {id}"));
    }
    save_profile_mapping(id)?;
    PROFILE.store(id, Ordering::Release);
    Ok(())
}

pub(super) fn release_profile() {
    if index() != 0 {
        PROFILE.store(0, Ordering::Release);
    }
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

    fn users(profiles: &str) -> String {
        format!(
            "UserInfo{{0:Owner:c13}} serialNo=0 isPrimary=true\n  Type: android.os.usertype.full.SYSTEM\n{profiles}"
        )
    }

    fn managed(id: u32) -> String {
        format!(
            "UserInfo{{{id}:ApricotBatch:1030}} serialNo=26 isPrimary=false parentId=0\n  Type: android.os.usertype.profile.MANAGED\n"
        )
    }

    #[test]
    fn discovers_existing_profile_without_fixed_id() {
        assert_eq!(discover_profile(&users(&managed(10))), Ok(Some(10)));
        assert_eq!(discover_profile(&users(&managed(27))), Ok(Some(27)));
        assert_eq!(discover_profile(&users("")), Ok(None));
    }

    #[test]
    fn rejects_ambiguous_or_unowned_profiles() {
        assert!(discover_profile(&users(&(managed(10) + &managed(11)))).is_err());
        assert!(
            discover_profile(&users(&managed(10).replace("parentId=0", "parentId=5"))).is_err()
        );
        assert!(
            discover_profile(&users(
                &managed(10).replace("profile.MANAGED", "full.SECONDARY")
            ))
            .is_err()
        );
        assert!(discover_profile("unexpected output").is_err());
    }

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
