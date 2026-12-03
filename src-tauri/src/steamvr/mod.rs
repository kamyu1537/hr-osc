#[cfg(any(windows, test))]
mod manifest;
#[cfg(windows)]
mod openvr;

use serde::Serialize;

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

#[cfg(windows)]
mod platform {
    use super::manifest::{parse_manifest_binary_path, paths_equal, write_manifest_atomic};
    use super::openvr::OpenVr;
    use super::SteamVrAutostartState;
    use std::fs;
    use std::io;
    use std::path::PathBuf;
    use tauri::{AppHandle, Manager};

    const MANIFEST_FILE_NAME: &str = "hr-osc.vrmanifest";

    struct Registration {
        manifest: PathBuf,
        exe: PathBuf,
    }

    impl Registration {
        fn resolve(app: &AppHandle) -> Result<Self, String> {
            let config_dir = app.path().app_config_dir().map_err(|err| err.to_string())?;
            let exe = std::env::current_exe().map_err(|err| err.to_string())?;
            Ok(Self {
                manifest: config_dir.join(MANIFEST_FILE_NAME),
                exe,
            })
        }
    }

    fn register(
        openvr: &OpenVr,
        registration: &Registration,
        auto_launch: bool,
    ) -> Result<(), String> {
        write_manifest_atomic(&registration.manifest, &registration.exe)?;
        openvr.add_manifest(&registration.manifest)?;
        openvr.set_auto_launch(auto_launch)
    }

    pub async fn get_state() -> SteamVrAutostartState {
        tauri::async_runtime::spawn_blocking(|| match OpenVr::connect() {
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

    pub async fn set_enabled(
        app: &AppHandle,
        enabled: bool,
    ) -> Result<SteamVrAutostartState, String> {
        let registration = Registration::resolve(app)?;
        tauri::async_runtime::spawn_blocking(move || {
            let openvr = OpenVr::connect()?;
            if enabled {
                register(&openvr, &registration, true)?;
                return Ok(SteamVrAutostartState::Enabled);
            }

            if openvr.is_installed() {
                openvr.set_auto_launch(false)?;
            }
            if let Err(err) = openvr.remove_manifest(&registration.manifest) {
                log::warn!("{err}");
            }
            match fs::remove_file(&registration.manifest) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => {
                    Err(format!("{}: {err}", registration.manifest.display()))
                }
                _ => Ok(SteamVrAutostartState::Disabled),
            }
        })
        .await
        .map_err(|err| err.to_string())?
    }

    pub fn sync_registered_path(app: &AppHandle) {
        if cfg!(debug_assertions) {
            return;
        }
        let registration = Registration::resolve(app);
        tauri::async_runtime::spawn_blocking(move || {
            let synced = registration.and_then(|registration| sync(&registration));
            if let Err(err) = synced {
                log::error!("Error updating the SteamVR app path: {err}");
            }
        });
    }

    fn sync(registration: &Registration) -> Result<(), String> {
        let registered_path = match fs::read_to_string(&registration.manifest) {
            Ok(manifest) => parse_manifest_binary_path(&manifest),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(format!("{}: {err}", registration.manifest.display())),
        };
        if registered_path
            .is_some_and(|path| paths_equal(&path, &registration.exe.to_string_lossy()))
        {
            return Ok(());
        }

        let openvr = match OpenVr::connect() {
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
        register(&openvr, registration, auto_launch)
    }
}

#[cfg(not(windows))]
mod platform {
    use super::SteamVrAutostartState;
    use tauri::AppHandle;

    pub async fn get_state() -> SteamVrAutostartState {
        SteamVrAutostartState::Unsupported
    }

    pub async fn set_enabled(
        _app: &AppHandle,
        _enabled: bool,
    ) -> Result<SteamVrAutostartState, String> {
        Ok(SteamVrAutostartState::Unsupported)
    }

    pub fn sync_registered_path(_app: &AppHandle) {}
}

pub use platform::{get_state, set_enabled, sync_registered_path};

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn reports_unsupported_off_windows() {
        let state = tauri::async_runtime::block_on(get_state());
        assert_eq!(serde_json::to_value(state).unwrap(), "unsupported");
    }
}
