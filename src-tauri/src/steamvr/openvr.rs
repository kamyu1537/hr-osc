use super::manifest::{find_vrclient_dll, parse_runtime_paths, APP_KEY};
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
            (self.vtable().get_generic_interface)(self.core.as_ptr(), version.as_ptr(), &mut error)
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
        let library = unsafe { Library::load_with_flags(&dll_path, LOAD_WITH_ALTERED_SEARCH_PATH) }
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
        let error =
            unsafe { (self.applications().remove_application_manifest)(manifest_path.as_ptr()) };
        self.check("RemoveApplicationManifest", error)
    }

    fn check(&self, operation: &str, error: i32) -> Result<(), String> {
        if error == 0 {
            return Ok(());
        }
        let name = unsafe { (self.applications().get_applications_error_name_from_enum)(error) };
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
