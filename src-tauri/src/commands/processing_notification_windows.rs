use std::{
    collections::VecDeque,
    error::Error,
    ffi::{OsStr, OsString},
    fs,
    mem::ManuallyDrop,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use tauri::{AppHandle, Manager, Url};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    Win32::{
        Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage, CoTaskMemFree,
                IPersistFile, STGM_READ,
                StructuredStorage::{
                    InitPropVariantFromCLSID, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0,
                    PROPVARIANT_0_0_0, PropVariantClear, PropVariantToGUID, PropVariantToString,
                },
            },
            Variant::VT_LPWSTR,
            WinRT::{
                RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED, RO_INIT_TYPE, RoInitialize,
                RoUninitialize,
            },
        },
        UI::Shell::{
            FOLDERID_CommonPrograms, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT,
            PropertiesSystem::IPropertyStore, SHCNE_CREATE, SHCNE_UPDATEITEM, SHCNF_PATHW,
            SHChangeNotify, SHGetKnownFolderPath, SHStrDupW, SLGP_RAWPATH,
            SetCurrentProcessExplicitAppUserModelID, ShellLink,
        },
    },
    core::{GUID, HSTRING, IInspectable, Interface, PCWSTR, w},
};

const APP_ID: &str = "com.disketaa.apricot";
const APP_ID_WIDE: PCWSTR = w!("com.disketaa.apricot");
const LINK_FILE: &str = "Apricot.lnk";
const OWN_LINK_DESCRIPTION: &str = "Apricot notification identity";
const LOGO: &[u8] = include_bytes!("../../icons/128x128.png");
// A documented stub activator is for retention in Windows Notification Center;
// it is not a COM server and does not launch a second copy of Apricot.
const TOAST_HISTORY_STUB: GUID = GUID::from_u128(0x34563fb8_637a_4969_bb7f_28bcbeaa24aa);

type NativeResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

static LOGO_URI: Mutex<Option<String>> = Mutex::new(None);
static TOAST_MTA: OnceLock<Result<(), String>> = OnceLock::new();
static RECENT_TOASTS: Mutex<VecDeque<(ToastNotification, i64)>> = Mutex::new(VecDeque::new());
const MAX_RECENT_TOASTS: usize = 8;

pub(super) fn set_process_identity() {
    // Must run before presenting any window. The same ID is used by Tauri's
    // installers, the Start menu shortcut, and CreateToastNotifierWithId.
    if let Err(error) = unsafe { SetCurrentProcessExplicitAppUserModelID(APP_ID_WIDE) } {
        eprintln!("[processing.notification] Windows sender identity: {error}");
    }
}

struct Apartment;

impl Apartment {
    fn enter(mode: RO_INIT_TYPE) -> NativeResult<Self> {
        unsafe { RoInitialize(mode)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

struct Property(PROPVARIANT);

impl Property {
    fn app_id() -> NativeResult<Self> {
        let value = unsafe { SHStrDupW(APP_ID_WIDE)? };
        Ok(Self(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    Anonymous: PROPVARIANT_0_0_0 { pwszVal: value },
                    ..Default::default()
                }),
            },
        }))
    }
}

impl Drop for Property {
    fn drop(&mut self) {
        // SHStrDupW and the property store allocate strings with CoTaskMemAlloc.
        let _ = unsafe { PropVariantClear(&mut self.0) };
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn from_wide(buffer: &[u16]) -> OsString {
    OsString::from_wide(
        &buffer[..buffer
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(buffer.len())],
    )
}

fn program_menu(id: &GUID) -> NativeResult<PathBuf> {
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)? };
    // Known folders return a NUL-terminated buffer allocated by COM.
    let folder = unsafe { OsString::from_wide(path.as_wide()) };
    unsafe { CoTaskMemFree(Some(path.0.cast())) };
    Ok(folder.into())
}

fn same_target(left: &Path, right: &Path) -> bool {
    left.as_os_str().eq_ignore_ascii_case(right.as_os_str())
        || fs::canonicalize(left).is_ok_and(|left| {
            fs::canonicalize(right)
                .is_ok_and(|right| left.as_os_str().eq_ignore_ascii_case(right.as_os_str()))
        })
}

struct ExistingLink {
    path: PathBuf,
    target: PathBuf,
    shell: IShellLinkW,
    persist: IPersistFile,
    props: IPropertyStore,
    app_id: bool,
    has_activator: bool,
    created_by_apricot: bool,
}

impl ExistingLink {
    fn matching(path: PathBuf, current_exe: &Path) -> NativeResult<Option<Self>> {
        if !path.try_exists()? {
            return Ok(None);
        }
        let name = wide(path.as_os_str());
        let shell: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
        let persist = shell.cast::<IPersistFile>()?;
        unsafe { persist.Load(PCWSTR(name.as_ptr()), STGM_READ)? };
        let props = shell.cast::<IPropertyStore>()?;
        let mut target = [0; 32_768];
        unsafe { shell.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)? };
        let target = PathBuf::from(from_wide(&target));
        let id = Property(unsafe { props.GetValue(&PKEY_AppUserModel_ID)? });
        let mut value = [0; 128];
        let app_id = unsafe { PropVariantToString(&id.0, &mut value) }.is_ok()
            && from_wide(&value) == APP_ID;
        if !app_id && !same_target(&target, current_exe) {
            return Ok(None);
        }
        let mut description = [0; 128];
        let created_by_apricot = unsafe { shell.GetDescription(&mut description) }.is_ok()
            && from_wide(&description) == OWN_LINK_DESCRIPTION;
        let activation =
            Property(unsafe { props.GetValue(&PKEY_AppUserModel_ToastActivatorCLSID)? });
        let has_activator =
            unsafe { PropVariantToGUID(&activation.0) }.is_ok_and(|id| id != GUID::zeroed());
        Ok(Some(Self {
            path,
            target,
            shell,
            persist,
            props,
            app_id,
            has_activator,
            created_by_apricot,
        }))
    }
}

fn set_target(shell: &IShellLinkW, executable: &Path) -> NativeResult<()> {
    let path = wide(executable.as_os_str());
    unsafe {
        shell.SetPath(PCWSTR(path.as_ptr()))?;
        shell.SetIconLocation(PCWSTR(path.as_ptr()), 0)?;
    }
    if let Some(directory) = executable.parent() {
        let workdir = wide(directory.as_os_str());
        unsafe { shell.SetWorkingDirectory(PCWSTR(workdir.as_ptr()))? };
    }
    Ok(())
}

fn set_link_identity(
    props: &IPropertyStore,
    needs_id: bool,
    needs_history: bool,
) -> NativeResult<()> {
    if needs_id {
        let value = Property::app_id()?;
        unsafe { props.SetValue(&PKEY_AppUserModel_ID, &value.0)? };
    }
    if needs_history {
        let value = Property(unsafe { InitPropVariantFromCLSID(&TOAST_HISTORY_STUB)? });
        unsafe { props.SetValue(&PKEY_AppUserModel_ToastActivatorCLSID, &value.0)? };
    }
    if needs_id || needs_history {
        unsafe { props.Commit()? };
    }
    Ok(())
}

fn save_link(persist: &IPersistFile, path: &Path, created: bool) -> NativeResult<()> {
    let filename = wide(path.as_os_str());
    unsafe {
        persist.Save(PCWSTR(filename.as_ptr()), true)?;
        SHChangeNotify(
            if created {
                SHCNE_CREATE
            } else {
                SHCNE_UPDATEITEM
            },
            SHCNF_PATHW,
            Some(filename.as_ptr().cast()),
            None,
        );
    }
    Ok(())
}

fn ensure_shortcut() -> NativeResult<()> {
    let current_exe = std::env::current_exe()?;
    let user = program_menu(&FOLDERID_Programs)?;
    let own_path = user.join(LINK_FILE);
    let common = program_menu(&FOLDERID_CommonPrograms)?;
    // These are Tauri's default and product-folder MSI/NSIS placements.
    // Prefer a real installer shortcut so dev does not replace or duplicate it.
    let mut links = Vec::new();
    for path in [
        common.join(LINK_FILE),
        common.join("Apricot").join(LINK_FILE),
        user.join("Apricot").join(LINK_FILE),
        own_path.clone(),
    ] {
        match ExistingLink::matching(path, &current_exe) {
            Ok(Some(link)) => links.push(link),
            Ok(None) => {}
            Err(error) => {
                eprintln!("[processing.notification] skipped unreadable Start menu link: {error}")
            }
        }
    }
    if let Some(link) = links
        .iter()
        .filter(|link| link.target.is_file() || link.created_by_apricot)
        .min_by_key(|link| link.created_by_apricot)
    {
        let refresh_target = link.created_by_apricot && !link.target.is_file();
        let change = (|| -> NativeResult<()> {
            if refresh_target {
                set_target(&link.shell, &current_exe)?;
            }
            if refresh_target || !link.app_id || !link.has_activator {
                set_link_identity(&link.props, !link.app_id, !link.has_activator)?;
                save_link(&link.persist, &link.path, false)?;
            }
            Ok(())
        })();
        if let Err(error) = change {
            if !link.app_id {
                return Err(error);
            }
            // A read-only all-users shortcut may already identify Apricot, but
            // we cannot add the optional Center stub without installer rights.
            // Keep the existing link and ordinary toast rather than duplicating it.
            eprintln!(
                "[processing.notification] Start menu metadata could not be updated: {error}"
            );
        } else if link.path != own_path
            && links
                .iter()
                .any(|candidate| candidate.path == own_path && candidate.created_by_apricot)
            && let Err(error) = fs::remove_file(&own_path)
        {
            // Only remove this exact obsolete link that this feature created.
            eprintln!("[processing.notification] obsolete Apricot shortcut kept: {error}");
        }
        return Ok(());
    }

    if own_path.try_exists()? {
        return Err("An unrelated Apricot Start menu shortcut already exists".into());
    }
    fs::create_dir_all(&user)?;
    let shell: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    set_target(&shell, &current_exe)?;
    let description = wide(OsStr::new(OWN_LINK_DESCRIPTION));
    unsafe { shell.SetDescription(PCWSTR(description.as_ptr()))? };
    set_link_identity(&shell.cast::<IPropertyStore>()?, true, true)?;
    save_link(&shell.cast::<IPersistFile>()?, &own_path, true)
}

fn prepare_identity(app: &AppHandle) -> NativeResult<String> {
    if app.config().identifier != APP_ID {
        return Err("Tauri identifier does not match the Windows toast identity".into());
    }
    let mut cache = LOGO_URI.lock().map_err(|error| error.to_string())?;
    if let Some(uri) = cache.as_ref() {
        return Ok(uri.clone());
    }
    let assets = app.path().app_local_data_dir()?.join("notification-assets");
    fs::create_dir_all(&assets)?;
    let icon = assets.join("apricot.png");
    if fs::read(&icon).ok().as_deref() != Some(LOGO) {
        fs::write(&icon, LOGO)?;
    }
    let uri = Url::from_file_path(icon)
        .map_err(|()| "Could not resolve app icon URL")?
        .to_string();
    ensure_shortcut()?;
    *cache = Some(uri.clone());
    Ok(uri)
}

fn xml_escape(text: &str) -> String {
    text.chars().fold(String::new(), |mut xml, value| {
        match value {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\'' => xml.push_str("&apos;"),
            ch if !ch.is_control() || matches!(ch, '\n' | '\r' | '\t') => xml.push(ch),
            _ => {}
        }
        xml
    })
}

fn payload(title: &str, body: &str, logo_uri: &str) -> String {
    let mut text = format!("<text>{}</text>", xml_escape(title));
    for line in body.splitn(2, '\n') {
        text.push_str("<text>");
        text.push_str(&xml_escape(line));
        text.push_str("</text>");
    }
    format!(
        "<toast><visual><binding template=\"ToastGeneric\">{text}<image placement=\"appLogoOverride\" src=\"{}\"/></binding></visual><audio src=\"ms-winsoundevent:Notification.Default\"/></toast>",
        xml_escape(logo_uri),
    )
}

pub(super) fn show(app: AppHandle, title: &'static str, body: String) -> Result<(), String> {
    let send = || -> NativeResult<()> {
        let logo = {
            let _shell_apartment = Apartment::enter(RO_INIT_SINGLETHREADED)?;
            prepare_identity(&app)?
        };
        let _toast_apartment = Apartment::enter(RO_INIT_MULTITHREADED)?;
        // Keep the MTA alive until this process exits so a later click can
        // call the agile WinRT event handler after this sender thread exits.
        // The raw cookie has no Drop; deliberately do not decrement it.
        let keep_activation = TOAST_MTA
            .get_or_init(|| {
                unsafe { CoIncrementMTAUsage() }
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            })
            .is_ok();
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(payload(title, &body, &logo)))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        let click = TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
            let activate = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(window) = activate.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            });
            Ok(())
        });
        // Some registrations only support display and history. No focus or
        // new window unless Windows actually reports a click to this process.
        let activation = keep_activation
            .then(|| toast.Activated(&click).ok())
            .flatten();
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?;
        // Never consult or mutate user settings, or force a banner/priority;
        // the regular Windows toast pipeline honours Do Not Disturb and sound.
        notifier.Show(&toast)?;
        if let Some(token) = activation
            && let Ok(mut recent) = RECENT_TOASTS.lock()
        {
            if recent.len() == MAX_RECENT_TOASTS
                && let Some((old, token)) = recent.pop_front()
            {
                let _ = old.RemoveActivated(token);
            }
            recent.push_back((toast, token));
        }
        Ok(())
    };
    send().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_toast_uses_normal_banner_default_audio_and_escaped_content() {
        let xml = payload("Apricot & Co", "first\n<second>", "file:///Apricot/a&b.png");
        assert!(xml.contains("<toast>"));
        assert!(xml.contains("ToastGeneric"));
        assert!(xml.contains("Notification.Default"));
        assert!(xml.contains("<text>first</text><text>&lt;second&gt;</text>"));
        assert!(xml.contains("Apricot &amp; Co"));
        assert!(xml.contains("appLogoOverride"));
        assert!(xml.contains("a&amp;b.png"));
        assert!(!xml.contains("scenario="));
        assert!(!xml.contains("silent="));
    }
}
