use std::fs;
use std::path::{Path, PathBuf};

use launcher_lib::commands::accounts::validate_and_normalize_texture_url;
use launcher_lib::commands::system::system_app_version;
use launcher_lib::commands::updater::{
    can_auto_install_asset, current_platform_key, parse_manifest_json,
};
use launcher_types::InstallMode;
use serde_json::{json, Value};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must sit directly under the workspace root")
        .to_path_buf()
}

fn read_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn read_json(path: &Path) -> Value {
    let raw = read_text(path);
    serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("failed to parse JSON {}: {e}", path.display()))
}

fn parse_workspace_package_field(cargo_toml: &str, key: &str) -> String {
    let mut in_workspace_package = false;
    for line in cargo_toml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_workspace_package = trimmed == "[workspace.package]";
            continue;
        }
        if !in_workspace_package || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((lhs, rhs)) = trimmed.split_once('=') {
            if lhs.trim() == key {
                return rhs.trim().trim_matches('"').to_string();
            }
        }
    }
    panic!("missing `[workspace.package]` field `{key}` in Cargo.toml");
}

#[test]
fn test_version_and_license_consistency() {
    let root = workspace_root();
    let cargo_toml = read_text(&root.join("Cargo.toml"));
    let workspace_version = parse_workspace_package_field(&cargo_toml, "version");
    let workspace_license = parse_workspace_package_field(&cargo_toml, "license");

    assert_eq!(workspace_license, "GPL-3.0-or-later");
    assert!(!workspace_version.is_empty());

    let numeric_base = workspace_version
        .split('-')
        .next()
        .expect("workspace version must contain a numeric base");
    let parts: Vec<&str> = numeric_base.split('.').collect();
    assert_eq!(
        parts.len(),
        3,
        "numeric base `{numeric_base}` must be X.Y.Z"
    );
    for part in parts {
        assert!(
            part.parse::<u64>().is_ok(),
            "numeric base segment `{part}` must be an integer"
        );
    }

    for rel in [
        "package.json",
        "apps/ui/package.json",
        "packages/shared/package.json",
    ] {
        let pkg = read_json(&root.join(rel));
        assert_eq!(
            pkg["version"].as_str(),
            Some(workspace_version.as_str()),
            "{rel} version must match Cargo.toml workspace version"
        );
        assert_eq!(
            pkg["license"].as_str(),
            Some("GPL-3.0-or-later"),
            "{rel} license must be GPL-3.0-or-later"
        );
    }

    for rel in [
        "src-tauri/tauri.conf.json",
        "crates/launcher-installer/tauri.conf.json",
    ] {
        let conf = read_json(&root.join(rel));
        assert_eq!(
            conf["version"].as_str(),
            Some(numeric_base),
            "{rel} version must match numeric X.Y.Z base for WiX MSI compatibility"
        );
    }

    let app_conf = read_json(&root.join("src-tauri/tauri.conf.json"));
    let bundle = &app_conf["bundle"];
    for field in ["publisher", "copyright", "shortDescription"] {
        let value = bundle[field]
            .as_str()
            .unwrap_or_else(|| panic!("src-tauri/tauri.conf.json bundle.{field} must be a string"));
        assert!(
            !value.trim().is_empty(),
            "src-tauri/tauri.conf.json bundle.{field} must not be empty"
        );
    }

    let changelog = read_text(&root.join("CHANGELOG.md"));
    let expected_header = format!("## v{workspace_version}");
    assert!(
        changelog.contains(&expected_header),
        "CHANGELOG.md must contain version header `{expected_header}`"
    );

    let license_text = read_text(&root.join("LICENSE"));
    assert!(license_text.contains("GNU GENERAL PUBLIC LICENSE"));
    assert!(license_text.contains("Version 3"));

    let runtime_version = system_app_version().expect("system_app_version must succeed");
    assert_eq!(runtime_version, workspace_version);
}

#[test]
fn test_texture_url_security_regressions() {
    assert!(
        validate_and_normalize_texture_url(
            "https://user:pass@textures.minecraft.net/skin.png",
            "skin"
        )
        .is_err(),
        "URLs with userinfo must be rejected"
    );
    assert!(
        validate_and_normalize_texture_url("file:///C:/Users/Public/skin.png", "skin").is_err(),
        "file:// URLs must be rejected"
    );
    assert!(
        validate_and_normalize_texture_url("javascript:alert(1)", "skin").is_err(),
        "javascript: URLs must be rejected"
    );

    let upgraded = validate_and_normalize_texture_url(
        "http://textures.minecraft.net/texture/abcdef123456",
        "skin",
    )
    .expect("public http texture URL should upgrade to https");
    assert_eq!(
        upgraded,
        "https://textures.minecraft.net/texture/abcdef123456"
    );

    let https_ok = validate_and_normalize_texture_url(
        "https://textures.minecraft.net/texture/abcdef123456",
        "cape",
    )
    .expect("public https texture URL should be accepted");
    assert_eq!(
        https_ok,
        "https://textures.minecraft.net/texture/abcdef123456"
    );

    for blocked in [
        "https://127.0.0.1/skin.png",
        "https://192.168.1.10/skin.png",
        "http://192.168.1.10/skin.png",
        "http://[::1]/skin.png",
    ] {
        assert!(
            validate_and_normalize_texture_url(blocked, "skin").is_err(),
            "private/loopback URL `{blocked}` must be rejected"
        );
    }

    for local_http in ["http://127.0.0.1/skin.png", "http://localhost/skin.png"] {
        let res = validate_and_normalize_texture_url(local_http, "skin");
        #[cfg(debug_assertions)]
        assert!(
            res.is_ok(),
            "`{local_http}` should be allowed in debug builds: {res:?}"
        );
        #[cfg(not(debug_assertions))]
        assert!(
            res.is_err(),
            "`{local_http}` must be rejected in release builds"
        );
    }
}

#[test]
fn test_updater_platform_and_auto_install_capability() {
    #[cfg(windows)]
    {
        assert!(can_auto_install_asset(
            InstallMode::Installer,
            Some("MSE.Launcher_9.9.9_x64-setup.exe")
        ));
        assert!(can_auto_install_asset(
            InstallMode::Portable,
            Some("MSE.Launcher_9.9.9_Portable.exe")
        ));
    }

    #[cfg(not(windows))]
    {
        assert!(!can_auto_install_asset(
            InstallMode::Installer,
            Some("MSE.Launcher_9.9.9_amd64.deb")
        ));
        assert!(!can_auto_install_asset(
            InstallMode::Portable,
            Some("MSE.Launcher_9.9.9_amd64.deb")
        ));
        assert!(!can_auto_install_asset(
            InstallMode::Portable,
            Some("MSE.Launcher_9.9.9_x86_64.rpm")
        ));
        assert!(!can_auto_install_asset(
            InstallMode::Portable,
            Some("MSE.Launcher_9.9.9_linux-x86_64.tar.gz")
        ));
        assert!(can_auto_install_asset(
            InstallMode::Portable,
            Some("MSE.Launcher_9.9.9_amd64.AppImage")
        ));
    }

    let platform_key = current_platform_key();
    let valid_sha = "a".repeat(64);
    let base_url = "https://github.com/IrfanSyahid118/MSE-Launcher/releases/download/v9.9.9";

    #[cfg(windows)]
    let (installer_name, portable_name) = (
        "MSE.Launcher_9.9.9_x64-setup.exe",
        "MSE.Launcher_9.9.9_Portable.exe",
    );
    #[cfg(not(windows))]
    let (installer_name, portable_name) = (
        "MSE.Launcher_9.9.9_amd64.deb",
        "MSE.Launcher_9.9.9_amd64.AppImage",
    );

    let valid_manifest = json!({
        "version": "9.9.9",
        "notes": "Test release",
        "platforms": {
            platform_key: {
                "installer": {
                    "name": installer_name,
                    "url": format!("{base_url}/{installer_name}"),
                    "sha256": valid_sha,
                    "size": 123456
                },
                "portable": {
                    "name": portable_name,
                    "url": format!("{base_url}/{portable_name}"),
                    "sha256": valid_sha,
                    "size": 123456
                }
            }
        }
    })
    .to_string();

    let installer_res = parse_manifest_json(&valid_manifest, "1.2.2-beta", InstallMode::Installer)
        .expect("installer manifest entry should parse");
    assert!(installer_res.update_available);
    assert_eq!(installer_res.asset_name.as_deref(), Some(installer_name));
    assert_eq!(
        installer_res.can_auto_install,
        cfg!(windows),
        "installer canAutoInstall must match platform capability"
    );

    let portable_res = parse_manifest_json(&valid_manifest, "1.2.2-beta", InstallMode::Portable)
        .expect("portable manifest entry should parse");
    assert!(portable_res.update_available);
    assert_eq!(portable_res.asset_name.as_deref(), Some(portable_name));
    assert!(portable_res.can_auto_install);

    #[cfg(not(windows))]
    {
        let tarball_name = "MSE.Launcher_9.9.9_linux-x86_64.tar.gz";
        let tarball_manifest = json!({
            "version": "9.9.9",
            "platforms": {
                platform_key: {
                    "portable": {
                        "name": tarball_name,
                        "url": format!("{base_url}/{tarball_name}"),
                        "sha256": valid_sha,
                        "size": 123456
                    }
                }
            }
        })
        .to_string();
        let tarball_res =
            parse_manifest_json(&tarball_manifest, "1.2.2-beta", InstallMode::Portable)
                .expect("tarball manifest entry should parse");
        assert!(tarball_res.update_available);
        assert!(!tarball_res.can_auto_install);
    }

    let invalid_sha_manifest = json!({
        "version": "9.9.9",
        "platforms": {
            platform_key: {
                "installer": {
                    "name": installer_name,
                    "url": format!("{base_url}/{installer_name}"),
                    "sha256": "not-a-valid-sha256",
                    "size": 123456
                }
            }
        }
    })
    .to_string();
    let bad_sha_res =
        parse_manifest_json(&invalid_sha_manifest, "1.2.2-beta", InstallMode::Installer)
            .expect("manifest with invalid sha256 should still parse to safe result");
    assert!(!bad_sha_res.update_available);
    assert!(bad_sha_res.download_url.is_none());
    assert!(bad_sha_res.sha256.is_none());

    let unofficial_url_manifest = json!({
        "version": "9.9.9",
        "platforms": {
            platform_key: {
                "portable": {
                    "name": portable_name,
                    "url": format!("https://evil.example.com/{portable_name}"),
                    "sha256": valid_sha,
                    "size": 123456
                }
            }
        }
    })
    .to_string();
    let bad_url_res = parse_manifest_json(
        &unofficial_url_manifest,
        "1.2.2-beta",
        InstallMode::Portable,
    )
    .expect("manifest with unofficial URL should still parse to safe result");
    assert!(!bad_url_res.update_available);
    assert!(bad_url_res.download_url.is_none());
    assert!(bad_url_res.sha256.is_none());
}

#[test]
fn test_release_workflow_and_tauri_capabilities() {
    let root = workspace_root();

    for cap_rel in [
        "src-tauri/capabilities/main.json",
        "crates/launcher-installer/capabilities/default.json",
    ] {
        let cap = read_json(&root.join(cap_rel));
        let perms = cap["permissions"]
            .as_array()
            .unwrap_or_else(|| panic!("{cap_rel} must have a permissions array"));
        assert!(!perms.is_empty(), "{cap_rel} permissions must not be empty");
        for perm in perms {
            let s = perm
                .as_str()
                .unwrap_or_else(|| panic!("{cap_rel} permission entry must be a string"));
            assert!(
                !s.contains('*'),
                "{cap_rel} must not grant wildcard permission `{s}`"
            );
        }
        let windows = cap["windows"]
            .as_array()
            .unwrap_or_else(|| panic!("{cap_rel} must have a windows array"));
        for win in windows {
            let w = win
                .as_str()
                .unwrap_or_else(|| panic!("{cap_rel} window entry must be a string"));
            assert!(
                !w.contains('*'),
                "{cap_rel} must not use wildcard window target `{w}`"
            );
        }
    }

    for wf_rel in [".github/workflows/ci.yml", ".github/workflows/release.yml"] {
        let yaml = read_text(&root.join(wf_rel));
        assert!(
            yaml.contains("actions/upload-artifact@"),
            "{wf_rel} must reference actions/upload-artifact"
        );
        if wf_rel.ends_with("release.yml") {
            assert!(
                yaml.contains("actions/download-artifact@"),
                "{wf_rel} must reference actions/download-artifact"
            );
        }

        for (idx, line) in yaml.lines().enumerate() {
            for action in ["actions/upload-artifact@", "actions/download-artifact@"] {
                if let Some(pos) = line.find(action) {
                    let after = &line[pos + action.len()..];
                    let ref_token = after.split_whitespace().next().unwrap_or("");
                    assert!(
                        !ref_token.starts_with('v'),
                        "{wf_rel}:{} uses unpinned tag `{action}{ref_token}`",
                        idx + 1
                    );
                    assert!(
                        ref_token.len() == 40
                            && ref_token.bytes().all(|b| b.is_ascii_hexdigit()),
                        "{wf_rel}:{} must pin `{action}` to a 40-char commit SHA, found `{ref_token}`",
                        idx + 1
                    );
                }
            }
        }
    }
}
