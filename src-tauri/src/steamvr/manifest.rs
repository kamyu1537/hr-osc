use std::fs;
use std::path::{Path, PathBuf};

pub const APP_KEY: &str = "me.kamyu.hr-osc";

pub fn parse_runtime_paths(vrpath_json: &str) -> Result<Vec<PathBuf>, String> {
    #[derive(serde::Deserialize)]
    struct VrPaths {
        runtime: Vec<PathBuf>,
    }

    serde_json::from_str::<VrPaths>(vrpath_json)
        .map(|paths| paths.runtime)
        .map_err(|err| err.to_string())
}

pub fn find_vrclient_dll(runtime_dirs: &[PathBuf]) -> Option<PathBuf> {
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

fn strip_verbatim_prefix(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    }
}

pub fn build_manifest_json(exe_path: &Path) -> Result<String, String> {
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

pub fn parse_manifest_binary_path(manifest_json: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(manifest_json).ok()?;
    manifest["applications"]
        .as_array()?
        .iter()
        .find(|application| application["app_key"] == APP_KEY)?["binary_path_windows"]
        .as_str()
        .map(str::to_owned)
}

pub fn paths_equal(a: &str, b: &str) -> bool {
    let normalize = |path: &str| strip_verbatim_prefix(path).replace('/', "\\");
    normalize(a).eq_ignore_ascii_case(&normalize(b))
}

pub fn write_manifest_atomic(manifest_path: &Path, exe_path: &Path) -> Result<(), String> {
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
}
