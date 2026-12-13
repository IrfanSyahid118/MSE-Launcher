use launcher_platform::DataPaths;
use launcher_types::LauncherErrorPayload;
use launcher_version::{is_library_allowed, MojangVersionDetail, VersionService};
use std::path::{Path, PathBuf};

pub fn extract_natives(
    detail: &MojangVersionDetail,
    paths: &DataPaths,
    instance_dir: &Path,
) -> Result<PathBuf, LauncherErrorPayload> {
    let current_os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "osx"
    };
    let arch_bits = if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    };
    let rule_arch = launcher_version::host_arch();
    let default_native_key = format!("natives-{}", current_os);

    let launch_nonce = uuid::Uuid::new_v4().simple().to_string();
    let natives_dir = instance_dir.join(format!("natives-{}", launch_nonce));
    launcher_security::ensure_dir_within(instance_dir, &natives_dir, true)?;

    struct CleanupGuard<'a> {
        root: &'a Path,
        dir: Option<PathBuf>,
    }
    impl Drop for CleanupGuard<'_> {
        fn drop(&mut self) {
            if let Some(dir) = self.dir.take() {
                let _ = launcher_security::safe_remove_dir_all_within(self.root, &dir);
            }
        }
    }
    let mut guard = CleanupGuard {
        root: instance_dir,
        dir: Some(natives_dir.clone()),
    };

    for lib in &detail.libraries {
        if !is_library_allowed(lib.rules.as_deref(), current_os, rule_arch) {
            continue;
        }

        if let Some(ref downloads) = lib.downloads {
            if let Some(ref classifiers) = downloads.classifiers {
                let native_key = match lib.natives.as_ref() {
                    Some(map) => map.get(current_os).map(|s| s.replace("${arch}", arch_bits)),
                    None => Some(default_native_key.clone()),
                };

                if let Some(native_key) = native_key {
                    if let Some(artifact) = classifiers.get(&native_key) {
                        let rel_path = artifact
                            .path
                            .clone()
                            .filter(|p| !p.trim().is_empty())
                            .unwrap_or_else(|| {
                                VersionService::maven_to_path(&format!(
                                    "{}:{}",
                                    lib.name, native_key
                                ))
                            });

                        let jar_path =
                            launcher_security::safe_subpath(&paths.libraries_dir, &rel_path)?;
                        if jar_path.exists() {
                            launcher_archive::extract_zip(
                                &jar_path,
                                &natives_dir,
                                &["META-INF/", ".git/"],
                            )?;
                        }
                    }
                }
            }
        }
    }

    guard.dir = None;
    Ok(natives_dir)
}
