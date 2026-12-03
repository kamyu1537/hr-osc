use serde::Serialize;
#[cfg(any(windows, test))]
use std::fs;
#[cfg(windows)]
use std::io;
#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};
use tauri::AppHandle;

#[cfg(any(windows, test))]
const APP_KEY: &str = "me.kamyu.hr-osc";

#[cfg(windows)]
const MANIFEST_FILE_NAME: &str = "hr-osc.vrmanifest";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SteamVrAutostartState {
    #[cfg(not(windows))]
    Unsupported,
    #[cfg(windows)]
    Unavailable,
    #[cfg(windows)]
    Disabled,
    #[cfg(windows)]
    Enabled,
}

#[cfg(any(windows, test))]
fn parse_runtime_paths(vrpath_json: &str) -> Result<Vec<PathBuf>, String> {
    #[derive(serde::Deserialize)]
    struct VrPaths {
        runtime: Vec<PathBuf>,
    }

    serde_json::from_str::<VrPaths>(vrpath_json)
        .map(|paths| paths.runtime)
        .map_err(|err| err.to_string())
}

#[cfg(any(windows, test))]
fn find_vrclient_dll(runtime_dirs: &[PathBuf]) -> Option<PathBuf> {
    runtime_dirs
        .iter()
        .flat_map(|runtime| {
            let bin = runtime.join("bin");
            [
                bin.join("vrclient_x64.dll"),
                bin.join("win64").join("vrclient_x64.dll"),
            ]
        })
        .find(|dll| dll.is_file())
}

#[cfg(any(windows, test))]
fn strip_verbatim_prefix(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    }
}

#[cfg(any(windows, test))]
fn build_manifest_json(exe_path: &Path) -> Result<String, String> {
    let exe_path = exe_path
        .to_str()
        .ok_or_else(|| format!("{} is not valid UTF-8", exe_path.display()))?;
    let manifest = serde_json::json!({
        "source": "builtin",
        "applications": [{
            "app_key": APP_KEY,
            "launch_type": "binary",
            "binary_path_windows": strip_verbatim_prefix(exe_path),
            "is_dashboard_overlay": true,
            "strings": {
                "en_us": { "name": "hr-osc", "description": "Heartrate program for OSC" }
            }
        }]
    });
    serde_json::to_string_pretty(&manifest).map_err(|err| err.to_string())
}

#[cfg(any(windows, test))]
fn parse_manifest_binary_path(manifest_json: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(manifest_json).ok()?;
    manifest["applications"]
        .as_array()?
        .iter()
        .find(|application| application["app_key"] == APP_KEY)?["binary_path_windows"]
        .as_str()
        .map(str::to_owned)
}

#[cfg(any(windows, test))]
fn paths_equal(a: &str, b: &str) -> bool {
    let normalize = |path: &str| strip_verbatim_prefix(path).replace('/', "\\");
    normalize(a).eq_ignore_ascii_case(&normalize(b))
}

#[cfg(any(windows, test))]
fn write_manifest_atomic(manifest_path: &Path, exe_path: &Path) -> Result<(), String> {
    let manifest = build_manifest_json(exe_path)?;
    let error = |err: std::io::Error| format!("{}: {err}", manifest_path.display());

    if let Some(dir) = manifest_path.parent() {
        fs::create_dir_all(dir).map_err(error)?;
    }

    let mut temp_path = manifest_path.as_os_str().to_owned();
    temp_path.push(format!(".{}.tmp", std::process::id()));
    fs::write(&temp_path, manifest)
        .and_then(|()| fs::rename(&temp_path, manifest_path))
        .inspect_err(|_| {
            fs::remove_file(&temp_path).ok();
        })
        .map_err(error)
}

#[cfg(windows)]
mod openvr {
    use super::{find_vrclient_dll, parse_runtime_paths, APP_KEY};
    use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::{Path, PathBuf};
    use std::ptr::{self, NonNull};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::{env, fs};

    const VR_APPLICATION_UTILITY: i32 = 4;

    static SESSION_LOCK: Mutex<()> = Mutex::new(());

    type ClientCoreFactory = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut ClientCore;

    #[repr(C)]
    struct ClientCore {
        vtable: *const ClientCoreVtable,
    }

    #[repr(C)]
    struct ClientCoreVtable {
        init: unsafe extern "system" fn(*mut ClientCore, i32, *const c_char) -> i32,
        cleanup: unsafe extern "system" fn(*mut ClientCore),
        _is_interface_version_valid: *const c_void,
        get_generic_interface:
            unsafe extern "system" fn(*mut ClientCore, *const c_char, *mut i32) -> *mut c_void,
    }

    #[repr(C)]
    struct Applications {
        add_application_manifest: unsafe extern "system" fn(*const c_char, bool) -> i32,
        remove_application_manifest: unsafe extern "system" fn(*const c_char) -> i32,
        is_application_installed: unsafe extern "system" fn(*const c_char) -> bool,
        _launch: [*const c_void; 10],
        get_applications_error_name_from_enum: unsafe extern "system" fn(i32) -> *const c_char,
        _properties: [*const c_void; 3],
        set_application_auto_launch: unsafe extern "system" fn(*const c_char, bool) -> i32,
        get_application_auto_launch: unsafe extern "system" fn(*const c_char) -> bool,
    }

    struct Session {
        core: NonNull<ClientCore>,
        _library: Library,
    }

    impl Session {
        fn vtable(&self) -> &ClientCoreVtable {
            unsafe { &*self.core.as_ref().vtable }
        }

        fn interface(&self, version: &CStr) -> *mut c_void {
            let mut error = 0;
            let ptr = unsafe {
                (self.vtable().get_generic_interface)(
                    self.core.as_ptr(),
                    version.as_ptr(),
                    &mut error,
                )
            };
            if error == 0 {
                ptr
            } else {
                ptr::null_mut()
            }
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            unsafe { (self.vtable().cleanup)(self.core.as_ptr()) }
        }
    }

    pub struct OpenVr {
        applications: NonNull<Applications>,
        app_key: CString,
        _session: Session,
        _lock: MutexGuard<'static, ()>,
    }

    impl OpenVr {
        pub fn connect() -> Result<Self, String> {
            let lock = SESSION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
            let dll_path = vrclient_dll_path()?;
            let library =
                unsafe { Library::load_with_flags(&dll_path, LOAD_WITH_ALTERED_SEARCH_PATH) }
                    .map_err(|err| format!("{}: {err}", dll_path.display()))?;
            let factory = unsafe { library.get::<ClientCoreFactory>(c"VRClientCoreFactory") }
                .map_err(|err| err.to_string())?;

            let mut error = 0;
            let core = NonNull::new(unsafe { factory(c"IVRClientCore_003".as_ptr(), &mut error) })
                .ok_or_else(|| format!("VRClientCoreFactory failed: {error}"))?;
            let init = unsafe { (*core.as_ref().vtable).init };
            let error = unsafe { init(core.as_ptr(), VR_APPLICATION_UTILITY, ptr::null()) };
            if error != 0 {
                return Err(format!("IVRClientCore::Init failed: {error}"));
            }

            let session = Session {
                core,
                _library: library,
            };
            let applications = [
                c"FnTable:IVRApplications_007",
                c"FnTable:IVRApplications_008",
            ]
            .into_iter()
            .find_map(|version| NonNull::new(session.interface(version).cast()))
            .ok_or("IVRApplications is unavailable")?;

            Ok(Self {
                applications,
                app_key: c_string(APP_KEY)?,
                _session: session,
                _lock: lock,
            })
        }

        fn applications(&self) -> &Applications {
            unsafe { self.applications.as_ref() }
        }

        pub fn is_installed(&self) -> bool {
            unsafe { (self.applications().is_application_installed)(self.app_key.as_ptr()) }
        }

        pub fn auto_launch(&self) -> bool {
            unsafe { (self.applications().get_application_auto_launch)(self.app_key.as_ptr()) }
        }

        pub fn set_auto_launch(&self, enabled: bool) -> Result<(), String> {
            let error = unsafe {
                (self.applications().set_application_auto_launch)(self.app_key.as_ptr(), enabled)
            };
            self.check("SetApplicationAutoLaunch", error)
        }

        pub fn add_manifest(&self, manifest_path: &Path) -> Result<(), String> {
            let manifest_path = c_path(manifest_path)?;
            let error = unsafe {
                (self.applications().add_application_manifest)(manifest_path.as_ptr(), false)
            };
            self.check("AddApplicationManifest", error)
        }

        pub fn remove_manifest(&self, manifest_path: &Path) -> Result<(), String> {
            let manifest_path = c_path(manifest_path)?;
            let error = unsafe {
                (self.applications().remove_application_manifest)(manifest_path.as_ptr())
            };
            self.check("RemoveApplicationManifest", error)
        }

        fn check(&self, operation: &str, error: i32) -> Result<(), String> {
            if error == 0 {
                return Ok(());
            }
            let name =
                unsafe { (self.applications().get_applications_error_name_from_enum)(error) };
            let name = if name.is_null() {
                error.to_string()
            } else {
                unsafe { CStr::from_ptr(name) }
                    .to_string_lossy()
                    .into_owned()
            };
            Err(format!("{operation} failed: {name}"))
        }
    }

    fn vrclient_dll_path() -> Result<PathBuf, String> {
        let vrpath = match env::var_os("VR_PATHREG_OVERRIDE").filter(|path| !path.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?)
                .join("openvr")
                .join("openvrpaths.vrpath"),
        };
        let runtime_dirs = fs::read_to_string(&vrpath)
            .map_err(|err| err.to_string())
            .and_then(|json| parse_runtime_paths(&json))
            .map_err(|err| format!("{}: {err}", vrpath.display()))?;
        find_vrclient_dll(&runtime_dirs).ok_or_else(|| "vrclient_x64.dll was not found".to_owned())
    }

    fn c_string(value: &str) -> Result<CString, String> {
        CString::new(value).map_err(|err| err.to_string())
    }

    fn c_path(path: &Path) -> Result<CString, String> {
        path.to_str()
            .ok_or_else(|| format!("{} is not valid UTF-8", path.display()))
            .and_then(c_string)
    }
}

#[cfg(windows)]
fn registration_paths(app: &AppHandle) -> Result<(PathBuf, PathBuf), String> {
    use tauri::Manager;

    let config_dir = app.path().app_config_dir().map_err(|err| err.to_string())?;
    let exe_path = std::env::current_exe().map_err(|err| err.to_string())?;
    Ok((config_dir.join(MANIFEST_FILE_NAME), exe_path))
}

#[cfg(windows)]
pub async fn get_state() -> SteamVrAutostartState {
    tauri::async_runtime::spawn_blocking(|| match openvr::OpenVr::connect() {
        Ok(openvr) if openvr.is_installed() && openvr.auto_launch() => {
            SteamVrAutostartState::Enabled
        }
        Ok(_) => SteamVrAutostartState::Disabled,
        Err(err) => {
            log::debug!("SteamVR is unavailable: {err}");
            SteamVrAutostartState::Unavailable
        }
    })
    .await
    .unwrap_or_else(|err| {
        log::error!("Error reading SteamVR autostart: {err}");
        SteamVrAutostartState::Unavailable
    })
}

#[cfg(windows)]
pub async fn set_enabled(app: &AppHandle, enabled: bool) -> Result<SteamVrAutostartState, String> {
    let (manifest_path, exe_path) = registration_paths(app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let openvr = openvr::OpenVr::connect()?;
        if enabled {
            write_manifest_atomic(&manifest_path, &exe_path)?;
            openvr.add_manifest(&manifest_path)?;
            openvr.set_auto_launch(true)?;
            return Ok(SteamVrAutostartState::Enabled);
        }

        if openvr.is_installed() {
            openvr.set_auto_launch(false)?;
        }
        if let Err(err) = openvr.remove_manifest(&manifest_path) {
            log::warn!("{err}");
        }
        match fs::remove_file(&manifest_path) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => {
                Err(format!("{}: {err}", manifest_path.display()))
            }
            _ => Ok(SteamVrAutostartState::Disabled),
        }
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(windows)]
pub fn sync_registered_path(app: &AppHandle) {
    let paths = registration_paths(app);
    tauri::async_runtime::spawn_blocking(move || {
        let synced = paths.and_then(|(manifest_path, exe_path)| sync(&manifest_path, &exe_path));
        if let Err(err) = synced {
            log::error!("Error updating the SteamVR app path: {err}");
        }
    });
}

#[cfg(windows)]
fn sync(manifest_path: &Path, exe_path: &Path) -> Result<(), String> {
    let registered_path = match fs::read_to_string(manifest_path) {
        Ok(manifest) => parse_manifest_binary_path(&manifest),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("{}: {err}", manifest_path.display())),
    };
    if registered_path.is_some_and(|path| paths_equal(&path, &exe_path.to_string_lossy())) {
        return Ok(());
    }

    let openvr = match openvr::OpenVr::connect() {
        Ok(openvr) => openvr,
        Err(err) => {
            log::debug!("SteamVR is unavailable: {err}");
            return Ok(());
        }
    };
    if !openvr.is_installed() {
        return Ok(());
    }

    let auto_launch = openvr.auto_launch();
    write_manifest_atomic(manifest_path, exe_path)?;
    openvr.add_manifest(manifest_path)?;
    openvr.set_auto_launch(auto_launch)
}

#[cfg(not(windows))]
pub async fn get_state() -> SteamVrAutostartState {
    SteamVrAutostartState::Unsupported
}

#[cfg(not(windows))]
pub async fn set_enabled(
    _app: &AppHandle,
    _enabled: bool,
) -> Result<SteamVrAutostartState, String> {
    Ok(SteamVrAutostartState::Unsupported)
}

#[cfg(not(windows))]
pub fn sync_registered_path(_app: &AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hr-osc-steamvr-{name}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn reads_runtime_dirs_from_vrpath() {
        let vrpath = r#"{
            "config": ["C:\\Program Files (x86)\\Steam\\config"],
            "external_drivers": null,
            "jsonid": "vrpathreg",
            "log": ["C:\\Program Files (x86)\\Steam\\logs"],
            "runtime": [
                "C:\\Program Files (x86)\\Steam\\steamapps\\common\\SteamVR",
                "D:\\SteamVR"
            ],
            "version": 1
        }"#;

        assert_eq!(
            parse_runtime_paths(vrpath),
            Ok(vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\SteamVR"),
                PathBuf::from(r"D:\SteamVR"),
            ])
        );
    }

    #[test]
    fn rejects_vrpath_without_runtime() {
        for vrpath in [
            r#"{ "jsonid": "vrpathreg", "version": 1 }"#,
            r#"{ "runtime": null }"#,
            r#"{ "runtime": "C:\\SteamVR" }"#,
            "",
            "not json",
        ] {
            assert!(parse_runtime_paths(vrpath).is_err(), "{vrpath}");
        }
    }

    #[test]
    fn finds_vrclient_in_bin_then_win64_then_next_runtime() {
        let dir = temp_dir("vrclient");
        let missing = dir.join("missing");
        let win64_only = dir.join("win64-only");
        let both = dir.join("both");
        touch(
            &win64_only
                .join("bin")
                .join("win64")
                .join("vrclient_x64.dll"),
        );
        touch(&both.join("bin").join("vrclient_x64.dll"));
        touch(&both.join("bin").join("win64").join("vrclient_x64.dll"));
        fs::create_dir_all(missing.join("bin").join("vrclient_x64.dll")).unwrap();

        assert_eq!(find_vrclient_dll(&[]), None);
        assert_eq!(find_vrclient_dll(std::slice::from_ref(&missing)), None);
        assert_eq!(
            find_vrclient_dll(&[missing.clone(), win64_only.clone()]),
            Some(
                win64_only
                    .join("bin")
                    .join("win64")
                    .join("vrclient_x64.dll")
            )
        );
        assert_eq!(
            find_vrclient_dll(&[both.clone(), win64_only.clone()]),
            Some(both.join("bin").join("vrclient_x64.dll"))
        );
        assert_eq!(
            find_vrclient_dll(&[win64_only.clone(), both.clone()]),
            Some(
                win64_only
                    .join("bin")
                    .join("win64")
                    .join("vrclient_x64.dll")
            )
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn manifest_registers_exe_as_dashboard_overlay() {
        let manifest = build_manifest_json(Path::new(r"C:\Games\hr-osc\hr-osc.exe")).unwrap();

        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&manifest).unwrap(),
            serde_json::json!({
                "source": "builtin",
                "applications": [{
                    "app_key": "me.kamyu.hr-osc",
                    "launch_type": "binary",
                    "binary_path_windows": "C:\\Games\\hr-osc\\hr-osc.exe",
                    "is_dashboard_overlay": true,
                    "strings": {
                        "en_us": { "name": "hr-osc", "description": "Heartrate program for OSC" }
                    }
                }]
            })
        );
    }

    #[test]
    fn manifest_drops_verbatim_prefix() {
        for (exe_path, binary_path) in [
            (r"\\?\C:\Games\hr-osc.exe", r"C:\Games\hr-osc.exe"),
            (r"\\?\UNC\nas\games\hr-osc.exe", r"\\nas\games\hr-osc.exe"),
            (r"\\nas\games\hr-osc.exe", r"\\nas\games\hr-osc.exe"),
        ] {
            let manifest = build_manifest_json(Path::new(exe_path)).unwrap();
            assert_eq!(
                parse_manifest_binary_path(&manifest).as_deref(),
                Some(binary_path),
                "{exe_path}"
            );
        }
    }

    #[test]
    fn reads_binary_path_of_hr_osc_app() {
        let manifest = r#"{
            "applications": [
                { "app_key": "other.app", "binary_path_windows": "C:\\other.exe" },
                { "app_key": "me.kamyu.hr-osc", "binary_path_windows": "D:\\hr-osc.exe" }
            ]
        }"#;
        assert_eq!(
            parse_manifest_binary_path(manifest).as_deref(),
            Some(r"D:\hr-osc.exe")
        );

        for manifest in [
            r#"{ "applications": [{ "app_key": "other.app", "binary_path_windows": "C:\\other.exe" }] }"#,
            r#"{ "applications": [{ "app_key": "me.kamyu.hr-osc" }] }"#,
            r#"{ "applications": {} }"#,
            "{}",
            "not json",
        ] {
            assert_eq!(parse_manifest_binary_path(manifest), None, "{manifest}");
        }
    }

    #[test]
    fn compares_windows_paths() {
        for (a, b) in [
            (r"C:\Games\hr-osc.exe", r"C:\Games\hr-osc.exe"),
            (r"C:\Games\hr-osc.exe", r"c:\GAMES\HR-OSC.EXE"),
            (r"C:\Games\hr-osc.exe", "C:/Games/hr-osc.exe"),
            (r"\\?\C:\Games\hr-osc.exe", r"C:\Games\hr-osc.exe"),
            (r"\\?\UNC\nas\games\hr-osc.exe", r"\\NAS\games\hr-osc.exe"),
        ] {
            assert!(paths_equal(a, b), "{a} == {b}");
            assert!(paths_equal(b, a), "{b} == {a}");
        }

        for (a, b) in [
            (r"C:\Games\hr-osc.exe", r"D:\Games\hr-osc.exe"),
            (r"C:\Games\hr-osc.exe", r"C:\Games\old\hr-osc.exe"),
            (r"C:\Games\hr-osc.exe", r"C:\Games\hr-osc.exe.bak"),
        ] {
            assert!(!paths_equal(a, b), "{a} != {b}");
        }
    }

    #[test]
    fn writes_and_replaces_manifest() {
        let dir = temp_dir("write");
        let config_dir = dir.join("me.kamyu.hr-osc");
        let manifest_path = config_dir.join("hr-osc.vrmanifest");

        write_manifest_atomic(&manifest_path, Path::new(r"C:\old\hr-osc.exe")).unwrap();
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        assert_eq!(
            parse_manifest_binary_path(&manifest).as_deref(),
            Some(r"C:\old\hr-osc.exe")
        );

        write_manifest_atomic(&manifest_path, Path::new(r"D:\new\hr-osc.exe")).unwrap();
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        assert_eq!(
            parse_manifest_binary_path(&manifest).as_deref(),
            Some(r"D:\new\hr-osc.exe")
        );
        assert_eq!(file_names(&config_dir), ["hr-osc.vrmanifest"]);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn manifest_write_failure_leaves_no_temp_file() {
        let dir = temp_dir("write-failure");
        let blocked = dir.join("blocked");
        fs::create_dir_all(&blocked).unwrap();

        let err = write_manifest_atomic(&blocked, Path::new(r"C:\hr-osc.exe")).unwrap_err();
        assert!(err.starts_with(&blocked.display().to_string()), "{err}");
        assert_eq!(file_names(&dir), ["blocked"]);
        assert!(file_names(&blocked).is_empty());

        let not_a_dir = dir.join("file");
        fs::write(&not_a_dir, "").unwrap();
        let manifest_path = not_a_dir.join("hr-osc.vrmanifest");
        assert!(write_manifest_atomic(&manifest_path, Path::new(r"C:\hr-osc.exe")).is_err());
        assert_eq!(file_names(&dir), ["blocked", "file"]);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn reports_unsupported_off_windows() {
        let state = tauri::async_runtime::block_on(get_state());
        assert_eq!(serde_json::to_value(state).unwrap(), "unsupported");
    }
}
