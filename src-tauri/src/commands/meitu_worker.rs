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
    static PROJECT_MODE: Cell<bool> = const { Cell::new(false) };
}
pub(super) const MAX_WORKERS: usize = 8;
pub(super) static PROFILES: [AtomicU32; MAX_WORKERS] = [const { AtomicU32::new(0) }; MAX_WORKERS];
static SECONDARY_OPERATIONS: [Mutex<()>; MAX_WORKERS - 1] =
    [const { Mutex::new(()) }; MAX_WORKERS - 1];

pub(super) fn index() -> usize {
    WORKER.get()
}

pub(super) fn user() -> u32 {
    PROFILES[index()].load(Ordering::Acquire)
}

pub(super) fn project_mode() -> bool {
    PROJECT_MODE.get()
}

pub(super) fn enter(worker: Option<usize>) -> Result<Scope, String> {
    enter_mode(worker, PROJECT_MODE.get())
}

pub(super) fn enter_project(worker: Option<usize>) -> Result<Scope, String> {
    enter_mode(worker, true)
}

fn enter_mode(worker: Option<usize>, project: bool) -> Result<Scope, String> {
    let index = worker.unwrap_or(0);
    if index >= MAX_WORKERS {
        return Err("Meitu: допустимы только восемь обработчиков".into());
    }
    let previous_worker = WORKER.replace(index);
    let previous_project = PROJECT_MODE.replace(project);
    Ok(Scope {
        worker: previous_worker,
        project: previous_project,
    })
}

pub(super) struct Scope {
    worker: usize,
    project: bool,
}

impl Drop for Scope {
    fn drop(&mut self) {
        WORKER.set(self.worker);
        PROJECT_MODE.set(self.project);
    }
}

pub(super) fn operation(primary: &Mutex<()>) -> &Mutex<()> {
    if index() == 0 {
        primary
    } else {
        &SECONDARY_OPERATIONS[index() - 1]
    }
}

pub(super) fn ensure_operation_idle(primary: &Mutex<()>, worker_id: usize) -> Result<(), String> {
    if worker_id >= MAX_WORKERS {
        return Err("Meitu: недопустимый worker_id".into());
    }
    let idle = if worker_id == 0 {
        primary.try_lock().is_ok()
    } else {
        SECONDARY_OPERATIONS[worker_id - 1].try_lock().is_ok()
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
    if index() != 0 && user() == 0 {
        return Err("Тестовый профиль Meitu не запущен".into());
    }
    Ok(())
}

const MANAGED: &str = "android.os.usertype.profile.MANAGED";
const SECONDARY: &str = "android.os.usertype.full.SECONDARY";

fn profile_name(worker: usize) -> String {
    if worker == 1 {
        "ApricotBatch".into()
    } else {
        format!("ApricotBatch{worker}")
    }
}

fn type_has_capacity(dump: &str, user_type: &str) -> bool {
    let count = dump
        .lines()
        .filter(|line| line.trim().strip_prefix("Type: ") == Some(user_type))
        .count();
    let details: Vec<_> = dump
        .lines()
        .map(str::trim)
        .skip_while(|line| line.strip_prefix("mName: ") != Some(user_type))
        .skip(1)
        .take_while(|line| !line.starts_with("mName: "))
        .collect();
    let value = |field| details.iter().find_map(|line| line.strip_prefix(field));
    let capacity = |field| {
        value(field)
            .and_then(|limit| limit.parse::<i32>().ok())
            .is_some_and(|max| max == -1 || (max > 0 && count < max as usize))
    };
    value("mEnabled: ") == Some("true")
        && capacity("mMaxAllowed: ")
        && (user_type != MANAGED || capacity("mMaxAllowedPerParent: "))
}

fn creation_type(adb: &Path, dump: &str, worker: usize) -> Result<&'static str, String> {
    let max = command(adb, &["shell", "pm", "get-max-users"])?;
    let limit = max
        .split_whitespace()
        .last()
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| format!("Cannot verify Android user limit: {max}"))?;
    let count = dump
        .lines()
        .filter(|line| line.trim_start().starts_with("UserInfo{"))
        .count();
    // Android permits one managed profile on single-user builds.
    if count < limit.max(2) && type_has_capacity(dump, MANAGED) {
        return Ok(MANAGED);
    }
    if worker > 1 && count < limit && type_has_capacity(dump, SECONDARY) {
        return Ok(SECONDARY);
    }
    Err(format!(
        "Android has no verified user capacity for {} ({count} users, limit {limit})",
        profile_name(worker)
    ))
}

fn discover_profile(dump: &str, expected_name: &str) -> Result<Option<u32>, String> {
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
        if name != expected_name {
            continue;
        }
        let id: u32 = id.parse().map_err(|_| "Invalid Apricot profile ID")?;
        let mut kind = None;
        while let Some(next) = users.peek() {
            if next.trim_start().starts_with("UserInfo{") {
                break;
            }
            if let Some(value) = next.trim().strip_prefix("Type: ") {
                kind = Some(value);
            }
            users.next();
        }
        let parent = rest
            .split_whitespace()
            .find_map(|part| part.strip_prefix("parentId="));
        let valid = match kind {
            Some(MANAGED) => parent == Some("0"),
            Some(SECONDARY) if expected_name != "ApricotBatch" => parent.is_none(),
            _ => false,
        };
        if id == 0 || !valid {
            return Err(format!(
                "Apricot profile {expected_name} user {id} has unexpected type or parent"
            ));
        }
        matches.push(id);
    }
    match matches.as_slice() {
        [] => Ok(None),
        [id] => Ok(Some(*id)),
        _ => Err(format!(
            "Ambiguous Apricot profiles named {expected_name}: {matches:?}"
        )),
    }
}

pub(super) fn ensure_profile(adb: &Path) -> Result<(), String> {
    if index() == 0 {
        return Ok(());
    }
    let expected_name = profile_name(index());
    let dump = command(adb, &["shell", "dumpsys", "user"])
        .map_err(|error| format!("dumpsys user: {error}"))?;
    let id = if let Some(id) = discover_profile(&dump, &expected_name)? {
        id
    } else {
        let user_type = creation_type(adb, &dump, index())?;
        let mut args = vec!["shell", "pm", "create-user", "--user-type", user_type];
        if user_type == MANAGED {
            args.extend(["--profileOf", "0"]);
        }
        args.push(&expected_name);
        let output = command(adb, &args)?;
        let id: u32 = output
            .lines()
            .find_map(|line| line.trim().strip_prefix("Success: created user id "))
            .and_then(|id| id.parse().ok())
            .filter(|id| *id != 0)
            .ok_or_else(|| format!("WSA не создал тестовый профиль Meitu: {output}"))?;
        let verified = command(adb, &["shell", "dumpsys", "user"])?;
        if discover_profile(&verified, &expected_name)? != Some(id) {
            return Err("Created profile could not be verified".into());
        }
        id
    };
    let id_text = id.to_string();
    let stopped = command(
        adb,
        &["shell", "cmd", "activity", "is-user-stopped", &id_text],
    )
    .map_err(|error| format!("read Android user {id} state: {error}"))?;
    match stopped.trim() {
        "true" => {
            command(adb, &["shell", "am", "start-user", "-w", &id_text])
                .map_err(|error| format!("start Android user {id}: {error}"))?;
        }
        "false" => {}
        _ => return Err(format!("Unexpected Android user {id} state: {stopped}")),
    }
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
    )
    .map_err(|error| format!("install-existing Meitu for Android user {id}: {error}"))?;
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
    )
    .map_err(|error| format!("grant Meitu photo permission for Android user {id}: {error}"))?;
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
    PROFILES[index()].store(id, Ordering::Release);
    Ok(())
}

pub(super) fn release_profile() {
    if index() != 0 {
        PROFILES[index()].store(0, Ordering::Release);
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
        managed_named(id, "ApricotBatch")
    }

    fn managed_named(id: u32, name: &str) -> String {
        format!(
            "UserInfo{{{id}:{name}:1030}} serialNo=26 isPrimary=false parentId=0\n  Type: android.os.usertype.profile.MANAGED\n"
        )
    }

    #[test]
    fn managed_capacity_and_secondary_identity_are_independent() {
        let dump = users(&format!(
            "{}UserInfo{{27:ApricotBatch7:400}} serialNo=27\n  Type: {SECONDARY}\n",
            managed(10)
        ));
        let dump = format!(
            "{dump}mName: {MANAGED}\nmEnabled: true\nmMaxAllowed: -1\nmMaxAllowedPerParent: 1\n\
             mName: {SECONDARY}\nmEnabled: true\nmMaxAllowed: -1\nmMaxAllowedPerParent: -1\n"
        );
        assert!(!type_has_capacity(&dump, MANAGED));
        assert!(type_has_capacity(&dump, SECONDARY));
        assert_eq!(discover_profile(&dump, "ApricotBatch7"), Ok(Some(27)));
        assert!(
            discover_profile(&dump.replace("serialNo=27", "parentId=0"), "ApricotBatch7").is_err()
        );
    }

    #[test]
    fn discovers_existing_profile_without_fixed_id() {
        assert_eq!(
            discover_profile(&users(&managed(10)), "ApricotBatch"),
            Ok(Some(10))
        );
        assert_eq!(
            discover_profile(&users(&managed(27)), "ApricotBatch"),
            Ok(Some(27))
        );
        assert_eq!(discover_profile(&users(""), "ApricotBatch"), Ok(None));
        assert_eq!(
            discover_profile(
                &users(&managed(10).replace("  Type:", "  extra: value\n  Type:")),
                "ApricotBatch"
            ),
            Ok(Some(10))
        );
    }

    #[test]
    fn discovers_named_profiles_independently() {
        let dump = users(&(managed(10) + &managed_named(11, "ApricotBatch2")));
        assert_eq!(discover_profile(&dump, "ApricotBatch"), Ok(Some(10)));
        assert_eq!(discover_profile(&dump, "ApricotBatch2"), Ok(Some(11)));
        assert_eq!(discover_profile(&dump, "ApricotBatch3"), Ok(None));
    }

    #[test]
    fn rejects_ambiguous_or_unowned_profiles() {
        assert!(discover_profile(&users(&(managed(10) + &managed(11))), "ApricotBatch").is_err());
        assert!(
            discover_profile(
                &users(&managed(10).replace("parentId=0", "parentId=5")),
                "ApricotBatch"
            )
            .is_err()
        );
        assert!(
            discover_profile(
                &users(&managed(10).replace("profile.MANAGED", "full.SECONDARY")),
                "ApricotBatch"
            )
            .is_err()
        );
        assert!(discover_profile("unexpected output", "ApricotBatch").is_err());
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
            {
                let _eighth = enter(Some(7)).unwrap();
                assert_eq!(index(), 7);
                assert!(operation(&primary).try_lock().is_ok());
            }
            assert_eq!(index(), 1);
            assert!(enter(Some(8)).is_err());
        }
        assert_eq!(index(), 0);
    }
}
