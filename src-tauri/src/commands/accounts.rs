use crate::state::AppState;
use launcher_security::{decode_base64, encode_base64};
use launcher_types::{
    Account, AccountType, DeviceCodeInfo, LauncherErrorPayload, SetActiveCapeRequest,
    SettingsPatch, SyncMinecraftProfileRequest, UpdateAccountSkinRequest,
};

const MAX_SKIN_PNG_BYTES: usize = 2 * 1024 * 1024;
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn validate_png_bytes(bytes: &[u8]) -> Result<(), LauncherErrorPayload> {
    if bytes.is_empty() || bytes.len() > MAX_SKIN_PNG_BYTES {
        return Err(LauncherErrorPayload::invalid_input(
            "Ukuran berkas PNG skin/jubah tidak valid (maksimum 2 MB).",
        ));
    }
    if !bytes.starts_with(PNG_MAGIC) {
        return Err(LauncherErrorPayload::invalid_input(
            "Berkas skin/jubah harus berformat PNG yang valid.",
        ));
    }
    Ok(())
}

pub fn validate_and_normalize_texture_url(
    raw: &str,
    field_label: &str,
) -> Result<String, LauncherErrorPayload> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed).map_err(|_| {
        LauncherErrorPayload::invalid_input(format!("URL {field_label} tidak valid."))
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LauncherErrorPayload::invalid_input(format!(
            "URL {field_label} tidak boleh mengandung kredensial."
        )));
    }
    let host = parsed.host_str().filter(|h| !h.is_empty()).ok_or_else(|| {
        LauncherErrorPayload::invalid_input(format!("URL {field_label} tidak memiliki host."))
    })?;
    match parsed.scheme() {
        "https" => {
            #[cfg(not(test))]
            if launcher_net::HttpClient::is_private_or_loopback_host(host) {
                return Err(LauncherErrorPayload::invalid_input(format!(
                    "URL {field_label} tidak boleh mengarah ke host privat atau loopback."
                )));
            }
            let _ = host;
            Ok(parsed.to_string())
        }
        "http" => {
            #[cfg(any(test, debug_assertions))]
            if host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost") {
                return Ok(parsed.to_string());
            }
            let mut upgraded = parsed;
            if upgraded.set_scheme("https").is_err() {
                return Err(LauncherErrorPayload::invalid_input(format!(
                    "URL {field_label} tidak valid."
                )));
            }
            #[cfg(not(test))]
            if let Some(upgraded_host) = upgraded.host_str() {
                if launcher_net::HttpClient::is_private_or_loopback_host(upgraded_host) {
                    return Err(LauncherErrorPayload::invalid_input(format!(
                        "URL {field_label} tidak boleh mengarah ke host privat atau loopback."
                    )));
                }
            }
            Ok(upgraded.to_string())
        }
        _ => Err(LauncherErrorPayload::invalid_input(format!(
            "Sumber {field_label} harus berupa data URL PNG atau URL HTTP(S), bukan path file lokal."
        ))),
    }
}

fn remove_cached_skin_file(skins_dir: &std::path::Path, account_id: &str, suffix: &str) {
    if launcher_security::validate_instance_id(account_id).is_ok() {
        if let Ok(path) =
            launcher_security::safe_subpath(skins_dir, &format!("{account_id}{suffix}"))
        {
            let _ = launcher_security::safe_remove_file_within(skins_dir, &path);
        }
    }
}

fn read_cached_skin_file(
    skins_dir: &std::path::Path,
    account_id: &str,
    suffix: &str,
) -> Option<Vec<u8>> {
    launcher_security::validate_instance_id(account_id).ok()?;
    let target =
        launcher_security::safe_subpath(skins_dir, &format!("{}{}", account_id, suffix)).ok()?;
    launcher_security::ensure_descendants_no_symlink(skins_dir, &target).ok()?;
    let meta = std::fs::symlink_metadata(&target).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let bytes = std::fs::read(&target).ok()?;
    validate_png_bytes(&bytes).ok()?;
    Some(bytes)
}

fn write_skin_file_safe(
    skins_dir: &std::path::Path,
    target: &std::path::Path,
    bytes: &[u8],
) -> Result<(), LauncherErrorPayload> {
    launcher_security::ensure_secure_dir(skins_dir, true)?;
    launcher_security::ensure_descendants_no_symlink(skins_dir, target)?;
    let tmp = skins_dir.join(format!(".skin.tmp-{}", uuid::Uuid::new_v4().simple()));
    {
        use std::io::Write;
        let mut f = launcher_security::safe_create_new_file(&tmp, true)?;
        if let Err(e) = f.write_all(bytes) {
            let _ = std::fs::remove_file(&tmp);
            return Err(LauncherErrorPayload::file_system(format!(
                "Gagal menulis berkas skin sementara: {}",
                e
            )));
        }
    }
    std::fs::rename(&tmp, target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        LauncherErrorPayload::file_system(format!("Gagal menyimpan berkas skin: {}", e))
    })
}

pub fn enrich_account(acc: &mut Account, skins_dir: &std::path::Path) {
    if acc.skin_url.is_some() {
        if let Some(bytes) = read_cached_skin_file(skins_dir, &acc.id, ".png") {
            acc.skin_url = Some(format!("data:image/png;base64,{}", encode_base64(&bytes)));
        } else if let Some(ref mut url) = acc.skin_url {
            if let Some(rest) = url.strip_prefix("http://") {
                *url = format!("https://{}", rest);
            } else if !url.starts_with("data:") && !url.starts_with("https://") {
                acc.skin_url = None;
            }
        }
    }

    if acc.cape_url.is_some() {
        if let Some(bytes) = read_cached_skin_file(skins_dir, &acc.id, "_cape.png") {
            acc.cape_url = Some(format!("data:image/png;base64,{}", encode_base64(&bytes)));
        } else if let Some(ref mut url) = acc.cape_url {
            if let Some(rest) = url.strip_prefix("http://") {
                *url = format!("https://{}", rest);
            } else if !url.starts_with("data:") && !url.starts_with("https://") {
                acc.cape_url = None;
            }
        }
    }

    for c in &mut acc.capes {
        if let Some(rest) = c.url.strip_prefix("http://") {
            c.url = format!("https://{}", rest);
        } else if !c.url.starts_with("https://") {
            c.url.clear();
        }
    }
}

#[tauri::command]
pub async fn accounts_list(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<Account>, LauncherErrorPayload> {
    let accounts = state.accounts.clone();
    let skins_dir = state.paths.root.join("skins");
    tokio::task::spawn_blocking(move || {
        let mut list = accounts.list();
        for acc in &mut list {
            enrich_account(acc, &skins_dir);
        }
        list
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal memuat akun: {}", e)))
}

#[tauri::command]
pub async fn accounts_set_active(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), LauncherErrorPayload> {
    launcher_security::validate_instance_id(&id)?;
    let accounts = state.accounts.clone();
    let settings = state.settings.clone();
    tokio::task::spawn_blocking(move || {
        if accounts.get(&id).is_none() {
            return Err(LauncherErrorPayload::not_found("Akun tidak ditemukan."));
        }
        settings.set(SettingsPatch {
            active_account_id: Some(Some(id)),
            ..Default::default()
        })?;
        Ok(())
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal mengatur akun aktif: {}", e)))?
}

pub(crate) fn update_skin_with_store(
    accounts: &launcher_storage::AccountsStore,
    skins_dir: &std::path::Path,
    req: UpdateAccountSkinRequest,
) -> Result<Account, LauncherErrorPayload> {
    launcher_security::validate_instance_id(&req.account_id)?;
    let existing = accounts
        .get(&req.account_id)
        .ok_or_else(|| LauncherErrorPayload::not_found("Akun tidak ditemukan."))?;
    launcher_security::validate_instance_id(&existing.id)?;

    let skin_path = launcher_security::safe_subpath(skins_dir, &format!("{}.png", existing.id))?;
    let cape_path =
        launcher_security::safe_subpath(skins_dir, &format!("{}_cape.png", existing.id))?;

    let (skin_bytes, saved_url) = if req.skin_data.starts_with("data:image/") {
        let (_, b64) = req.skin_data.split_once(',').ok_or_else(|| {
            LauncherErrorPayload::invalid_input("Format data URL skin tidak valid.")
        })?;
        let bytes = decode_base64(b64).ok_or_else(|| {
            LauncherErrorPayload::invalid_input("Payload base64 skin tidak valid.")
        })?;
        validate_png_bytes(&bytes)?;
        let data_url = format!("data:image/png;base64,{}", encode_base64(&bytes));
        (Some(bytes), data_url)
    } else if req.skin_data.starts_with("https://") || req.skin_data.starts_with("http://") {
        let normalized = validate_and_normalize_texture_url(&req.skin_data, "skin")?;
        (None, normalized)
    } else {
        return Err(LauncherErrorPayload::invalid_input(
            "Sumber skin harus berupa data URL PNG atau URL HTTP(S), bukan path file lokal.",
        ));
    };

    enum CapeUpdate {
        Keep,
        Clear,
        SetBytes(Vec<u8>, String),
        SetUrl(String),
    }

    let cape_update = if let Some(ref cape_data) = req.cape_data {
        let trimmed_cape = cape_data.trim();
        if trimmed_cape.is_empty() {
            CapeUpdate::Clear
        } else if trimmed_cape.starts_with("data:image/") {
            let (_, b64) = trimmed_cape.split_once(',').ok_or_else(|| {
                LauncherErrorPayload::invalid_input("Format data URL cape tidak valid.")
            })?;
            let bytes = decode_base64(b64).ok_or_else(|| {
                LauncherErrorPayload::invalid_input("Payload base64 cape tidak valid.")
            })?;
            validate_png_bytes(&bytes)?;
            let data_url = format!("data:image/png;base64,{}", encode_base64(&bytes));
            CapeUpdate::SetBytes(bytes, data_url)
        } else if trimmed_cape.starts_with("https://") || trimmed_cape.starts_with("http://") {
            let normalized = validate_and_normalize_texture_url(trimmed_cape, "jubah")?;
            CapeUpdate::SetUrl(normalized)
        } else {
            return Err(LauncherErrorPayload::invalid_input(
                "Sumber jubah harus berupa data URL PNG atau URL HTTP(S), bukan path file lokal.",
            ));
        }
    } else {
        CapeUpdate::Keep
    };

    if let Some(ref bytes) = skin_bytes {
        write_skin_file_safe(skins_dir, &skin_path, bytes)?;
    } else {
        let _ = launcher_security::safe_remove_file_within(skins_dir, &skin_path);
    }

    let saved_cape = match cape_update {
        CapeUpdate::Keep => None,
        CapeUpdate::Clear => {
            let _ = launcher_security::safe_remove_file_within(skins_dir, &cape_path);
            None
        }
        CapeUpdate::SetBytes(ref bytes, ref data_url) => {
            write_skin_file_safe(skins_dir, &cape_path, bytes)?;
            Some(data_url.clone())
        }
        CapeUpdate::SetUrl(ref url) => {
            let _ = launcher_security::safe_remove_file_within(skins_dir, &cape_path);
            Some(url.clone())
        }
    };

    let clear_cape = matches!(cape_update, CapeUpdate::Clear);
    let mut updated =
        accounts.update_skin(&existing.id, Some(saved_url), req.skin_variant, saved_cape)?;
    if clear_cape {
        updated = accounts.update_cape(&existing.id, None, None)?;
    }
    enrich_account(&mut updated, skins_dir);

    Ok(updated)
}

#[tauri::command]
pub async fn accounts_update_skin(
    state: tauri::State<'_, AppState>,
    req: UpdateAccountSkinRequest,
) -> Result<Account, LauncherErrorPayload> {
    launcher_security::validate_instance_id(&req.account_id)?;
    let existing = state
        .accounts
        .get(&req.account_id)
        .ok_or_else(|| LauncherErrorPayload::not_found("Akun tidak ditemukan."))?;

    let accounts = state.accounts.clone();
    let skins_dir = state.paths.root.join("skins");

    if existing.account_type == AccountType::Microsoft {
        let variant = req
            .skin_variant
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("classic");
        let mut cached_png_update: Option<Vec<u8>> = None;
        let mut updated = if req.skin_data.starts_with("data:image/") {
            let (_, b64) = req.skin_data.split_once(',').ok_or_else(|| {
                LauncherErrorPayload::invalid_input("Format data URL skin tidak valid.")
            })?;
            let bytes = decode_base64(b64).ok_or_else(|| {
                LauncherErrorPayload::invalid_input("Payload base64 skin tidak valid.")
            })?;
            validate_png_bytes(&bytes)?;
            let res = state
                .auth
                .upload_skin(
                    &existing.id,
                    variant,
                    launcher_auth::MicrosoftSkinSource::PngBytes(&bytes),
                )
                .await?;
            cached_png_update = Some(bytes);
            res
        } else if req.skin_data.starts_with("https://") || req.skin_data.starts_with("http://") {
            let normalized = validate_and_normalize_texture_url(&req.skin_data, "skin")?;
            state
                .auth
                .upload_skin(
                    &existing.id,
                    variant,
                    launcher_auth::MicrosoftSkinSource::Url(&normalized),
                )
                .await?
        } else {
            return Err(LauncherErrorPayload::invalid_input(
                "Sumber skin harus berupa data URL PNG atau URL HTTP(S).",
            ));
        };

        let acc_id = existing.id.clone();
        let prev_skin_url = existing.skin_url.clone();
        let prev_cape_url = existing.cape_url.clone();
        let prev_snapshot = if cached_png_update.is_none() {
            let skins_dir_snap = skins_dir.clone();
            let acc_id_snap = acc_id.clone();
            tokio::task::spawn_blocking(move || {
                capture_cached_skin_snapshot(
                    &skins_dir_snap,
                    &acc_id_snap,
                    prev_skin_url,
                    prev_cape_url,
                )
            })
            .await
            .ok()
        } else {
            None
        };
        return tokio::task::spawn_blocking(move || {
            if let Some(bytes) = cached_png_update {
                if let Ok(skin_path) =
                    launcher_security::safe_subpath(&skins_dir, &format!("{}.png", acc_id))
                {
                    let _ = write_skin_file_safe(&skins_dir, &skin_path, &bytes);
                }
                if updated.cape_url.is_none() {
                    remove_cached_skin_file(&skins_dir, &acc_id, "_cape.png");
                }
                enrich_account(&mut updated, &skins_dir);
            } else {
                reconcile_synced_account_cache(&mut updated, &skins_dir, prev_snapshot.as_ref());
            }
            updated
        })
        .await
        .map_err(|e| {
            LauncherErrorPayload::internal(format!("Gagal memproses data skin akun: {}", e))
        });
    }

    tokio::task::spawn_blocking(move || update_skin_with_store(&accounts, &skins_dir, req))
        .await
        .map_err(|e| LauncherErrorPayload::internal(format!("Gagal memperbarui skin: {}", e)))?
}

#[tauri::command]
pub async fn auth_create_offline(
    state: tauri::State<'_, AppState>,
    username: String,
) -> Result<Account, LauncherErrorPayload> {
    let accounts = state.accounts.clone();
    let settings = state.settings.clone();
    tokio::task::spawn_blocking(move || {
        let account = accounts.create_offline(&username)?;
        let current_settings = settings.get();
        if current_settings.active_account_id.is_none() {
            let _ = settings.set(SettingsPatch {
                active_account_id: Some(Some(account.id.clone())),
                ..Default::default()
            });
        }
        Ok(account)
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal membuat akun offline: {}", e)))?
}

#[tauri::command]
pub async fn auth_begin_microsoft(
    state: tauri::State<'_, AppState>,
) -> Result<DeviceCodeInfo, LauncherErrorPayload> {
    state.auth.begin_login().await
}

#[tauri::command]
pub async fn auth_complete_microsoft(
    state: tauri::State<'_, AppState>,
    req: DeviceCodeInfo,
    task_id: Option<String>,
) -> Result<Account, LauncherErrorPayload> {
    let (_guard, cancel_flag) = if let Some(tid) = task_id.filter(|s| !s.trim().is_empty()) {
        let flag = crate::commands::launch::register_task(&tid);
        (
            Some(crate::commands::launch::ActiveTaskGuard::new(tid)),
            Some(flag),
        )
    } else {
        (None, None)
    };

    let mut account = state
        .auth
        .complete_login_with_cancel(req, cancel_flag)
        .await?;

    let settings = state.settings.clone();
    let skins_dir = state.paths.root.join("skins");
    tokio::task::spawn_blocking(move || {
        let current_settings = settings.get();
        if current_settings.active_account_id.is_none() {
            let _ = settings.set(SettingsPatch {
                active_account_id: Some(Some(account.id.clone())),
                ..Default::default()
            });
        }
        enrich_account(&mut account, &skins_dir);
        account
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal memproses data skin akun: {}", e)))
}

#[tauri::command]
pub async fn auth_sign_out(
    state: tauri::State<'_, AppState>,
    account_id: String,
) -> Result<(), LauncherErrorPayload> {
    let resolved_id = state.accounts.get(&account_id).map(|a| a.id);
    let canonical_id = resolved_id.as_deref().unwrap_or(&account_id);
    let _ = state.auth.sign_out(canonical_id).await;

    let accounts = state.accounts.clone();
    let settings = state.settings.clone();
    let skins_dir = state.paths.root.join("skins");
    tokio::task::spawn_blocking(move || {
        accounts.remove(&account_id)?;

        let mut ids_to_clean = vec![account_id.clone()];
        if let Some(ref rid) = resolved_id {
            if rid != &account_id {
                ids_to_clean.push(rid.clone());
            }
        }

        for target_id in &ids_to_clean {
            remove_cached_skin_file(&skins_dir, target_id, ".png");
            remove_cached_skin_file(&skins_dir, target_id, "_cape.png");
        }

        let current_settings = settings.get();
        if current_settings
            .active_account_id
            .as_deref()
            .is_some_and(|active| ids_to_clean.iter().any(|id| id == active))
        {
            let _ = settings.set(SettingsPatch {
                active_account_id: Some(None),
                ..Default::default()
            });
        }

        Ok(())
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal keluar dari akun: {}", e)))?
}

#[derive(Debug, Clone)]
pub(crate) struct CachedSkinSnapshot {
    pub prev_skin_url: Option<String>,
    pub prev_cape_url: Option<String>,
    pub prev_skin_bytes: Option<Vec<u8>>,
    pub prev_cape_bytes: Option<Vec<u8>>,
}

fn capture_cached_skin_snapshot(
    skins_dir: &std::path::Path,
    account_id: &str,
    prev_skin_url: Option<String>,
    prev_cape_url: Option<String>,
) -> CachedSkinSnapshot {
    CachedSkinSnapshot {
        prev_skin_url,
        prev_cape_url,
        prev_skin_bytes: read_cached_skin_file(skins_dir, account_id, ".png"),
        prev_cape_bytes: read_cached_skin_file(skins_dir, account_id, "_cape.png"),
    }
}

pub(crate) fn reconcile_synced_account_cache(
    updated: &mut Account,
    skins_dir: &std::path::Path,
    snapshot: Option<&CachedSkinSnapshot>,
) {
    if updated.skin_url.is_none() {
        remove_cached_skin_file(skins_dir, &updated.id, ".png");
    } else if let Some(snap) = snapshot {
        if snap.prev_skin_url != updated.skin_url {
            if let Some(ref prev_bytes) = snap.prev_skin_bytes {
                if read_cached_skin_file(skins_dir, &updated.id, ".png").as_deref()
                    == Some(prev_bytes.as_slice())
                {
                    remove_cached_skin_file(skins_dir, &updated.id, ".png");
                }
            }
        }
    }

    if updated.cape_url.is_none() {
        remove_cached_skin_file(skins_dir, &updated.id, "_cape.png");
    } else if let Some(snap) = snapshot {
        if snap.prev_cape_url != updated.cape_url {
            if let Some(ref prev_bytes) = snap.prev_cape_bytes {
                if read_cached_skin_file(skins_dir, &updated.id, "_cape.png").as_deref()
                    == Some(prev_bytes.as_slice())
                {
                    remove_cached_skin_file(skins_dir, &updated.id, "_cape.png");
                }
            }
        }
    }

    enrich_account(updated, skins_dir);
}

#[tauri::command]
pub async fn accounts_sync_minecraft(
    state: tauri::State<'_, AppState>,
    req: SyncMinecraftProfileRequest,
) -> Result<Account, LauncherErrorPayload> {
    let skins_dir = state.paths.root.join("skins");
    let existing = state.accounts.get(&req.account_id);
    let prev_snapshot = if let Some(acc) = existing {
        let skins_dir_snap = skins_dir.clone();
        tokio::task::spawn_blocking(move || {
            capture_cached_skin_snapshot(&skins_dir_snap, &acc.id, acc.skin_url, acc.cape_url)
        })
        .await
        .ok()
    } else {
        None
    };

    let mut updated = state.auth.sync_profile(&req.account_id).await?;
    tokio::task::spawn_blocking(move || {
        reconcile_synced_account_cache(&mut updated, &skins_dir, prev_snapshot.as_ref());
        updated
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal memproses data skin akun: {}", e)))
}

pub(crate) fn set_custom_cape_with_store(
    accounts: &launcher_storage::AccountsStore,
    skins_dir: &std::path::Path,
    account_id: &str,
    custom_data: &str,
) -> Result<Account, LauncherErrorPayload> {
    launcher_security::validate_instance_id(account_id)?;
    let existing = accounts
        .get(account_id)
        .ok_or_else(|| LauncherErrorPayload::not_found("Akun tidak ditemukan."))?;
    launcher_security::validate_instance_id(&existing.id)?;
    let cape_path =
        launcher_security::safe_subpath(skins_dir, &format!("{}_cape.png", existing.id))?;

    let bytes = if custom_data.starts_with("data:image/") {
        custom_data
            .split_once(',')
            .and_then(|(_, b64)| decode_base64(b64))
    } else {
        decode_base64(custom_data)
    }
    .ok_or_else(|| LauncherErrorPayload::invalid_input("Format data jubah kustom tidak valid."))?;

    validate_png_bytes(&bytes)?;
    write_skin_file_safe(skins_dir, &cape_path, &bytes)?;

    let encoded_url = format!("data:image/png;base64,{}", encode_base64(&bytes));
    let mut acc = accounts.update_account_with(&existing.id, move |acc| {
        acc.cape_url = Some(encoded_url);
        acc.active_cape_id = Some("custom".to_string());
        for c in &mut acc.capes {
            c.state = "INACTIVE".to_string();
        }
        Ok(())
    })?;
    enrich_account(&mut acc, skins_dir);
    Ok(acc)
}

#[tauri::command]
pub async fn accounts_set_active_cape(
    state: tauri::State<'_, AppState>,
    req: SetActiveCapeRequest,
) -> Result<Account, LauncherErrorPayload> {
    let skins_dir = state.paths.root.join("skins");
    if let Some(custom_data) = req.custom_cape_data.filter(|s| !s.trim().is_empty()) {
        let accounts = state.accounts.clone();
        let account_id = req.account_id;
        return tokio::task::spawn_blocking(move || {
            set_custom_cape_with_store(&accounts, &skins_dir, &account_id, &custom_data)
        })
        .await
        .map_err(|e| {
            LauncherErrorPayload::internal(format!("Gagal memproses jubah kustom: {}", e))
        })?;
    }

    let requested_cape = req
        .cape_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if requested_cape.is_none() {
        if let Some(existing) = state.accounts.get(&req.account_id) {
            if existing.account_type == AccountType::Offline {
                let accounts = state.accounts.clone();
                let existing_id = existing.id.clone();
                return tokio::task::spawn_blocking(move || {
                    let mut acc = accounts.update_cape(&existing_id, None, None)?;
                    remove_cached_skin_file(&skins_dir, &acc.id, "_cape.png");
                    enrich_account(&mut acc, &skins_dir);
                    Ok(acc)
                })
                .await
                .map_err(|e| {
                    LauncherErrorPayload::internal(format!(
                        "Gagal memproses data jubah akun: {}",
                        e
                    ))
                })?;
            }
        }
    }

    let mut updated = state
        .auth
        .set_active_cape(&req.account_id, requested_cape)
        .await?;
    tokio::task::spawn_blocking(move || {
        if updated.active_cape_id.is_none() || updated.cape_url.is_none() {
            remove_cached_skin_file(&skins_dir, &updated.id, "_cape.png");
        }
        enrich_account(&mut updated, &skins_dir);
        updated
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal memproses data jubah akun: {}", e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_base64_roundtrip_accounts() {
        let sample = b"MinecraftLauncherSkinCapeDataTest12345!@#$%^&*()_+";
        let encoded = encode_base64(sample);
        let decoded = decode_base64(&encoded).expect("valid base64");
        assert_eq!(sample.as_slice(), decoded.as_slice());
    }

    #[test]
    fn test_n01a_skin_and_cape_traversal_do_not_write_before_validation() {
        let temp_root = std::env::temp_dir().join(format!("mc-n01a-{}", uuid::Uuid::new_v4()));
        let paths = launcher_platform::DataPaths::new(&temp_root);
        let accounts = launcher_storage::AccountsStore::new(paths.clone());
        let skins_dir = paths.root.join("skins");

        let dummy_b64 = encode_base64(b"PNGDATA");
        let skin_res = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: "../escaped-skin".to_string(),
                skin_data: format!("data:image/png;base64,{}", dummy_b64),
                skin_variant: None,
                cape_data: None,
            },
        );
        assert!(skin_res.is_err());
        assert!(
            !paths.root.join("escaped-skin.png").exists(),
            "N-01a: escaped-skin.png was written outside skins/ before validating account_id!"
        );

        let cape_res = set_custom_cape_with_store(
            &accounts,
            &skins_dir,
            "../escaped-cape",
            &format!("data:image/png;base64,{}", dummy_b64),
        );
        assert!(cape_res.is_err());
        assert!(
            !paths.root.join("escaped-cape_cape.png").exists(),
            "N-01a: escaped-cape_cape.png was written outside skins/ before validating account!"
        );

        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn test_ps02_accounts_rejects_local_path_skin_and_non_png() {
        let temp_root = std::env::temp_dir().join(format!("mc-ps02-{}", uuid::Uuid::new_v4()));
        let paths = launcher_platform::DataPaths::new(&temp_root);
        let accounts = launcher_storage::AccountsStore::new(paths.clone());
        let skins_dir = paths.root.join("skins");
        let acc = accounts.create_offline("SkinTester").unwrap();

        let secret_file = temp_root.join("local-secret.png");
        std::fs::create_dir_all(&temp_root).unwrap();
        std::fs::write(&secret_file, b"\x89PNG\r\n\x1a\nFAKEPNG").unwrap();
        let raw_path_res = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: acc.id.clone(),
                skin_data: secret_file.to_string_lossy().to_string(),
                skin_variant: None,
                cape_data: None,
            },
        );
        assert!(raw_path_res.is_err(), "Raw local path must be rejected");

        let non_png_res = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: acc.id.clone(),
                skin_data: format!("data:image/png;base64,{}", encode_base64(b"NOT_A_PNG")),
                skin_variant: None,
                cape_data: None,
            },
        );
        assert!(non_png_res.is_err(), "Non-PNG bytes must be rejected");

        let valid_png_res = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: acc.id,
                skin_data: format!(
                    "data:image/png;base64,{}",
                    encode_base64(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR")
                ),
                skin_variant: Some("slim".to_string()),
                cape_data: None,
            },
        );
        assert!(valid_png_res.is_ok(), "Valid PNG data URI should succeed");

        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn test_enrich_account_does_not_resurrect_cleared_skin_or_cape() {
        let temp_root = std::env::temp_dir().join(format!("mc-enrich-{}", uuid::Uuid::new_v4()));
        let paths = launcher_platform::DataPaths::new(&temp_root);
        let accounts = launcher_storage::AccountsStore::new(paths.clone());
        let skins_dir = paths.root.join("skins");
        std::fs::create_dir_all(&skins_dir).unwrap();

        let mut acc = accounts.create_offline("NoSkinUser").unwrap();
        std::fs::write(
            skins_dir.join(format!("{}.png", acc.id)),
            b"\x89PNG\r\n\x1a\nFAKE",
        )
        .unwrap();
        std::fs::write(
            skins_dir.join(format!("{}_cape.png", acc.id)),
            b"\x89PNG\r\n\x1a\nCAPE",
        )
        .unwrap();

        enrich_account(&mut acc, &skins_dir);
        assert_eq!(acc.skin_url, None);
        assert_eq!(acc.cape_url, None);

        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn test_update_skin_with_store_cape_keep_clear_and_url_shadowing() {
        let temp_root = std::env::temp_dir().join(format!("mc-cape-{}", uuid::Uuid::new_v4()));
        let paths = launcher_platform::DataPaths::new(&temp_root);
        let accounts = launcher_storage::AccountsStore::new(paths.clone());
        let skins_dir = paths.root.join("skins");
        let acc = accounts.create_offline("CapeTester").unwrap();

        let valid_png = format!(
            "data:image/png;base64,{}",
            encode_base64(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR")
        );

        let with_custom_cape = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: acc.id.clone(),
                skin_data: valid_png.clone(),
                skin_variant: Some("classic".to_string()),
                cape_data: Some(valid_png.clone()),
            },
        )
        .unwrap();
        assert!(with_custom_cape.cape_url.is_some());
        assert!(skins_dir.join(format!("{}_cape.png", acc.id)).exists());

        let kept_cape = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: acc.id.clone(),
                skin_data: valid_png.clone(),
                skin_variant: Some("slim".to_string()),
                cape_data: None,
            },
        )
        .unwrap();
        assert!(kept_cape.cape_url.is_some());

        let url_cape = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: acc.id.clone(),
                skin_data: valid_png.clone(),
                skin_variant: None,
                cape_data: Some("http://textures.minecraft.net/texture/cape123".to_string()),
            },
        )
        .unwrap();
        assert_eq!(
            url_cape.cape_url.as_deref(),
            Some("https://textures.minecraft.net/texture/cape123")
        );
        assert!(
            !skins_dir.join(format!("{}_cape.png", acc.id)).exists(),
            "stale local cape PNG must be removed when switching to remote URL"
        );

        let cleared_cape = update_skin_with_store(
            &accounts,
            &skins_dir,
            UpdateAccountSkinRequest {
                account_id: acc.id.clone(),
                skin_data: valid_png,
                skin_variant: None,
                cape_data: Some(String::new()),
            },
        )
        .unwrap();
        assert_eq!(cleared_cape.cape_url, None);
        assert_eq!(cleared_cape.active_cape_id, None);
        assert_eq!(accounts.get(&acc.id).unwrap().cape_url, None);

        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn test_reconcile_synced_account_cache_removes_stale_skin_and_cape_pngs() {
        let temp_root = std::env::temp_dir().join(format!("mc-sync-{}", uuid::Uuid::new_v4()));
        let paths = launcher_platform::DataPaths::new(&temp_root);
        let skins_dir = paths.root.join("skins");
        std::fs::create_dir_all(&skins_dir).unwrap();

        let account_id = "acc-sync-1";
        let old_preset_png = b"\x89PNG\r\n\x1a\nOLD_PRESET_SKIN".to_vec();
        let old_custom_cape = b"\x89PNG\r\n\x1a\nOLD_CUSTOM_CAPE".to_vec();
        std::fs::write(skins_dir.join(format!("{account_id}.png")), &old_preset_png).unwrap();
        std::fs::write(
            skins_dir.join(format!("{account_id}_cape.png")),
            &old_custom_cape,
        )
        .unwrap();

        let snapshot = capture_cached_skin_snapshot(
            &skins_dir,
            account_id,
            Some("data:image/png;base64,OLD".to_string()),
            Some("data:image/png;base64,OLD_CAPE".to_string()),
        );

        let mut synced = Account {
            id: account_id.to_string(),
            username: "Tester".to_string(),
            uuid: "5627dd98-e6be-3c21-b8a8-e92344183641".to_string(),
            account_type: AccountType::Microsoft,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            tokens: None,
            xuid: None,
            skin_url: Some("https://textures.minecraft.net/texture/new-mojang-skin".to_string()),
            skin_variant: Some("classic".to_string()),
            cape_url: Some("https://textures.minecraft.net/texture/new-mojang-cape".to_string()),
            active_cape_id: Some("cape-1".to_string()),
            capes: Vec::new(),
        };

        reconcile_synced_account_cache(&mut synced, &skins_dir, Some(&snapshot));

        assert!(
            !skins_dir.join(format!("{account_id}.png")).exists(),
            "stale preset/custom skin PNG must be removed if not refreshed during sync"
        );
        assert!(
            !skins_dir.join(format!("{account_id}_cape.png")).exists(),
            "stale custom cape PNG must be removed if not refreshed during sync"
        );
        assert_eq!(
            synced.skin_url.as_deref(),
            Some("https://textures.minecraft.net/texture/new-mojang-skin")
        );
        assert_eq!(
            synced.cape_url.as_deref(),
            Some("https://textures.minecraft.net/texture/new-mojang-cape")
        );

        let _ = std::fs::remove_dir_all(&temp_root);
    }
}
