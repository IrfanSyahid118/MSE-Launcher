#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod payload;
mod windows_ops;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::Emitter;

static PENDING_UNINSTALL_CLEANUP: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
static LAST_INSTALLED_EXE: Mutex<Option<PathBuf>> = Mutex::new(None);
static UNINSTALL_CLEANUP_SCHEDULED: AtomicBool = AtomicBool::new(false);

fn validate_installer_target_dir(target: &std::path::Path) -> Result<(), String> {
    if !target.is_absolute() {
        return Err("Target directory must be an absolute path.".to_string());
    }
    if target.parent().is_none() {
        return Err("Target directory cannot be a drive root.".to_string());
    }
    for comp in target.components() {
        match comp {
            std::path::Component::ParentDir => {
                return Err("Target directory cannot contain '..'.".to_string());
            }
            std::path::Component::Prefix(prefix)
                if !matches!(prefix.kind(), std::path::Prefix::Disk(_)) =>
            {
                return Err("Target directory must use a local disk drive.".to_string());
            }
            _ => {}
        }
    }
    let normalized = target
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let mut windows_dirs = vec!["c:\\windows".to_string()];
    let mut exact_forbidden = vec![
        "c:\\program files".to_string(),
        "c:\\program files (x86)".to_string(),
        "c:\\programdata".to_string(),
        "c:\\users".to_string(),
    ];
    for var in ["SystemRoot", "WINDIR"] {
        if let Ok(val) = std::env::var(var) {
            let norm = val
                .trim()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_ascii_lowercase();
            if !norm.is_empty() && !windows_dirs.contains(&norm) {
                windows_dirs.push(norm);
            }
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramData"] {
        if let Ok(val) = std::env::var(var) {
            let norm = val
                .trim()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_ascii_lowercase();
            if !norm.is_empty() && !exact_forbidden.contains(&norm) {
                exact_forbidden.push(norm);
            }
        }
    }
    if windows_dirs
        .iter()
        .any(|w| normalized == *w || normalized.starts_with(&format!("{w}\\")))
        || exact_forbidden.contains(&normalized)
    {
        return Err("Target directory cannot point to a protected system folder.".to_string());
    }
    let mut cur = PathBuf::new();
    for comp in target.components() {
        cur.push(comp.as_os_str());
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() {
                return Err(
                    "Target directory path cannot traverse a symlink or junction.".to_string(),
                );
            }
        }
    }
    if let Ok(meta) = std::fs::symlink_metadata(target) {
        if !meta.is_dir() {
            return Err("Target path exists and is not a directory.".to_string());
        }
    }
    Ok(())
}

fn maybe_schedule_uninstall_cleanup() {
    if !UNINSTALL_CLEANUP_SCHEDULED.swap(true, Ordering::SeqCst) {
        if let Ok(mut guard) = PENDING_UNINSTALL_CLEANUP.lock() {
            if let Some((current_exe, install_dir)) = guard.take() {
                windows_ops::schedule_self_cleanup(&current_exe, &install_dir);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallerState {
    mode: String,
    app_version: String,
    has_payload: bool,
    default_install_dir: String,
    default_portable_dir: String,
    uninstall_dir: Option<String>,
    user_data_dir: Option<String>,
    default_lang: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallOptions {
    install_mode: String,
    target_dir: String,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    percent: u8,
    stage: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoneEvent {
    installed_exe_path: Option<String>,
}

fn is_uninstall_invocation() -> bool {
    if std::env::args().any(|arg| arg.eq_ignore_ascii_case("--uninstall")) {
        return true;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_ascii_lowercase())
        })
        .is_some_and(|name| name.starts_with("unins"))
}

fn emit_progress(app: &tauri::AppHandle, percent: u8, stage: &str) {
    let _ = app.emit(
        "installer:progress",
        ProgressEvent {
            percent,
            stage: stage.to_string(),
        },
    );
}

#[tauri::command]
async fn installer_get_state() -> Result<InstallerState, String> {
    tokio::task::spawn_blocking(|| {
        let uninstall_mode = is_uninstall_invocation();
        let current_exe = std::env::current_exe().ok();

        let (has_payload, app_version) = current_exe
            .as_deref()
            .and_then(|exe| payload::read_payload_manifest(exe).ok())
            .map(|(_, manifest)| (true, manifest.version))
            .unwrap_or_else(|| (false, env!("CARGO_PKG_VERSION").to_string()));

        let uninstall_dir = if uninstall_mode {
            current_exe
                .as_deref()
                .and_then(|p| p.parent().map(PathBuf::from))
                .map(|p| p.to_string_lossy().to_string())
        } else {
            None
        };

        InstallerState {
            mode: if uninstall_mode {
                "uninstall".to_string()
            } else {
                "install".to_string()
            },
            app_version,
            has_payload,
            default_install_dir: windows_ops::default_install_dir()
                .to_string_lossy()
                .to_string(),
            default_portable_dir: windows_ops::default_portable_dir()
                .to_string_lossy()
                .to_string(),
            uninstall_dir,
            user_data_dir: windows_ops::user_data_dir().map(|p| p.to_string_lossy().to_string()),
            default_lang: windows_ops::detect_system_language(),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn installer_pick_folder(
    initial_path: Option<String>,
    title: String,
) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || {
        windows_ops::pick_folder_dialog(initial_path.as_deref(), &title)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn installer_run_install(
    app: tauri::AppHandle,
    options: InstallOptions,
) -> Result<DoneEvent, String> {
    let target_trimmed = options.target_dir.trim().to_string();
    if target_trimmed.is_empty() {
        return Err("Target directory cannot be empty.".to_string());
    }

    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;

    let result = tokio::task::spawn_blocking(move || -> Result<DoneEvent, String> {
        let (payload_offset, manifest) = payload::read_payload_manifest(&current_exe)
            .map_err(|e| format!("Payload error: {e}"))?;
        payload::validate_app_exe_name(&manifest.app_exe_name)
            .map_err(|e| format!("Invalid manifest executable name: {e}"))?;

        let target_dir = PathBuf::from(&target_trimmed);
        validate_installer_target_dir(&target_dir)?;
        let is_portable = options.install_mode == "portable";

        emit_progress(&app, 12, "closing");
        windows_ops::close_running_launcher();

        emit_progress(&app, 32, "extracting");
        std::fs::create_dir_all(&target_dir)
            .map_err(|e| format!("Failed to create target directory: {e}"))?;

        let exe_dest = target_dir.join(&manifest.app_exe_name);
        if std::fs::symlink_metadata(&exe_dest).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err("Refusing to overwrite symlinked executable destination.".to_string());
        }
        let _extracted_bytes = payload::extract_payload_app(
            &current_exe,
            payload_offset,
            &manifest.app_exe_name,
            &exe_dest,
        )
        .map_err(|e| format!("Failed to extract application: {e}"))?;

        emit_progress(
            &app,
            65,
            if is_portable {
                "portable"
            } else {
                "uninstaller"
            },
        );
        if is_portable {
            let stale_uninstaller = target_dir.join("uninstall.exe");
            if std::fs::symlink_metadata(&stale_uninstaller)
                .is_ok_and(|m| !m.file_type().is_symlink() && !m.is_dir())
            {
                let _ = std::fs::remove_file(&stale_uninstaller);
            }

            let marker = target_dir.join("portable.txt");
            if std::fs::symlink_metadata(&marker).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("Refusing to write portable marker through a symlink.".to_string());
            }
            std::fs::write(&marker, b"portable\n")
                .map_err(|e| format!("Failed to write portable marker: {e}"))?;
        } else {
            let stale_portable = target_dir.join("portable.txt");
            if std::fs::symlink_metadata(&stale_portable)
                .is_ok_and(|m| !m.file_type().is_symlink() && !m.is_dir())
            {
                let _ = std::fs::remove_file(&stale_portable);
            }

            let uninstaller_dest = target_dir.join("uninstall.exe");
            if std::fs::symlink_metadata(&uninstaller_dest)
                .is_ok_and(|m| m.file_type().is_symlink())
            {
                return Err("Refusing to overwrite symlinked uninstaller destination.".to_string());
            }
            payload::copy_stub_without_payload(&current_exe, payload_offset, &uninstaller_dest)
                .map_err(|e| format!("Failed to write uninstaller: {e}"))?;

            emit_progress(&app, 82, "shortcuts");
            if options.desktop_shortcut {
                if let Some(desktop_lnk) = windows_ops::desktop_shortcut_path() {
                    windows_ops::create_shortcut(&exe_dest, &desktop_lnk, "MSE Launcher")?;
                }
            }
            if options.start_menu_shortcut {
                if let Some(start_lnk) = windows_ops::start_menu_shortcut_path() {
                    windows_ops::create_shortcut(&exe_dest, &start_lnk, "MSE Launcher")?;
                }
            }
        }

        if is_portable && options.desktop_shortcut {
            emit_progress(&app, 85, "shortcuts");
            if let Some(desktop_lnk) = windows_ops::portable_desktop_shortcut_path() {
                windows_ops::create_shortcut(&exe_dest, &desktop_lnk, "MSE Launcher Portable")?;
            }
        }

        emit_progress(&app, 100, "done");
        if let Ok(mut guard) = LAST_INSTALLED_EXE.lock() {
            *guard = Some(exe_dest.clone());
        }
        Ok(DoneEvent {
            installed_exe_path: Some(exe_dest.to_string_lossy().to_string()),
        })
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(result)
}

#[tauri::command]
async fn installer_run_uninstall(
    app: tauri::AppHandle,
    remove_user_data: bool,
) -> Result<(), String> {
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let install_dir = current_exe
        .parent()
        .map(PathBuf::from)
        .ok_or_else(|| "Unable to determine install directory.".to_string())?;

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        emit_progress(&app, 15, "closing");
        windows_ops::close_running_launcher();

        emit_progress(&app, 45, "shortcuts");
        if let Some(desktop_lnk) = windows_ops::desktop_shortcut_path() {
            let _ = std::fs::remove_file(desktop_lnk);
        }
        if let Some(start_lnk) = windows_ops::start_menu_shortcut_path() {
            let _ = std::fs::remove_file(start_lnk);
        }

        emit_progress(&app, 80, "removing");
        for file_name in [
            "MSE Launcher.exe",
            "minecraft-launcher-desktop.exe",
            "portable.txt",
        ] {
            let candidate = install_dir.join(file_name);
            if candidate.exists() {
                std::fs::remove_file(&candidate)
                    .map_err(|e| format!("Failed to remove {file_name}: {e}"))?;
            }
        }

        if remove_user_data {
            if let Some(data_dir) = windows_ops::user_data_dir() {
                if let Ok(meta) = std::fs::symlink_metadata(&data_dir) {
                    if meta.file_type().is_symlink() {
                        return Err("Refusing to delete symlinked user data directory.".to_string());
                    }
                    if meta.is_dir() {
                        std::fs::remove_dir_all(&data_dir)
                            .map_err(|e| format!("Failed to remove user data: {e}"))?;
                    }
                }
            }
            // WebView2 profiles live outside the data root and were never removed.
            if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
                for identifier in ["com.mclauncher.desktop", "com.mclauncher.installer"] {
                    let dir = PathBuf::from(&local).join(identifier);
                    if let Ok(meta) = std::fs::symlink_metadata(&dir) {
                        if meta.is_dir() && !meta.file_type().is_symlink() {
                            let _ = std::fs::remove_dir_all(&dir);
                        }
                    }
                }
            }
        }

        emit_progress(&app, 100, "done");
        if let Ok(mut guard) = PENDING_UNINSTALL_CLEANUP.lock() {
            *guard = Some((current_exe, install_dir));
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn installer_launch_and_exit(
    app: tauri::AppHandle,
    launch_after: Option<bool>,
) -> Result<(), String> {
    if launch_after.unwrap_or(false) {
        let exe_to_launch = LAST_INSTALLED_EXE.lock().ok().and_then(|g| g.clone());
        if let Some(path) = exe_to_launch {
            windows_ops::launch_executable(&path)?;
        }
    }
    maybe_schedule_uninstall_cleanup();
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn installer_window_minimize(window: tauri::WebviewWindow) {
    let _ = window.minimize();
}

#[tauri::command]
fn installer_window_close(app: tauri::AppHandle) {
    maybe_schedule_uninstall_cleanup();
    app.exit(0);
}

fn main() {
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            installer_get_state,
            installer_pick_folder,
            installer_run_install,
            installer_run_uninstall,
            installer_launch_and_exit,
            installer_window_minimize,
            installer_window_close,
        ])
        .build(tauri::generate_context!())
        .expect("error while building MSE Launcher Setup");
    app.run(|_, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            maybe_schedule_uninstall_cleanup();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::validate_installer_target_dir;
    use std::path::Path;

    #[test]
    fn test_validate_installer_target_dir_rejects_protected_and_files() {
        let tmp = tempfile::tempdir().unwrap();
        let valid_dir = tmp.path().join("MSE Launcher");
        assert!(validate_installer_target_dir(&valid_dir).is_ok());

        let file_target = tmp.path().join("not-a-dir.txt");
        std::fs::write(&file_target, b"x").unwrap();
        assert!(validate_installer_target_dir(&file_target).is_err());

        assert!(validate_installer_target_dir(Path::new("relative/dir")).is_err());
        #[cfg(windows)]
        {
            assert!(validate_installer_target_dir(Path::new("C:\\")).is_err());
            assert!(validate_installer_target_dir(Path::new("C:\\Windows\\Temp")).is_err());
            assert!(validate_installer_target_dir(Path::new("C:\\ProgramData")).is_err());
            assert!(validate_installer_target_dir(Path::new("C:\\Users\\a\\..\\b")).is_err());
        }
    }
}
