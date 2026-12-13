use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::RwLock;

use launcher_download::{DownloadManager, DownloadProgress};
use launcher_java::JavaService;
use launcher_loader::LoaderService;
use launcher_platform::{DataPaths, SecretStore};
use launcher_storage::{AccountsStore, InstancesStore, SettingsStore};
use launcher_types::{
    AccountType, Instance, InstanceJavaMode, JavaInstallation, JvmPreset, LauncherErrorPayload,
    Settings,
};
use launcher_version::VersionService;

use crate::args::{create_argfile, expand_arguments_json, get_preset_jvm_args, should_use_argfile};
use crate::classpath::assemble_classpath;
use crate::natives::extract_natives;
use crate::process::{spawn_game_process, LogLine, RunningGame};

#[cfg(windows)]
const CLASSPATH_SEPARATOR: &str = ";";
#[cfg(not(windows))]
const CLASSPATH_SEPARATOR: &str = ":";

const LAUNCH_PROGRESS_TOTAL: u32 = 1000;
const LAUNCH_STAGE_COUNT: u32 = 5;

#[derive(Debug, Clone)]
pub struct LaunchProgress {
    pub stage: String,
    pub detail: Option<String>,
    pub completed: u32,
    pub total: u32,
    pub stage_index: u32,
    pub stage_count: u32,
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

fn format_bytes_pair(done: u64, total: u64) -> String {
    if total > 0 {
        format!("{} / {}", format_bytes(done), format_bytes(total))
    } else {
        format_bytes(done)
    }
}

fn make_stage_progress(
    stage: impl Into<String>,
    detail: Option<String>,
    completed: u32,
    stage_index: u32,
) -> LaunchProgress {
    LaunchProgress {
        stage: stage.into(),
        detail,
        completed: completed.min(LAUNCH_PROGRESS_TOTAL),
        total: LAUNCH_PROGRESS_TOTAL,
        stage_index,
        stage_count: LAUNCH_STAGE_COUNT,
    }
}

fn scaled_download_progress(
    label: &str,
    detail_prefix: &str,
    base: u32,
    span: u32,
    stage_index: u32,
    p: &DownloadProgress,
) -> LaunchProgress {
    let fraction = if p.total_bytes > 0 {
        (p.completed_bytes as f64 / p.total_bytes as f64).clamp(0.0, 1.0)
    } else if p.total_files > 0 {
        (p.completed_files as f64 / p.total_files as f64).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let completed = base.saturating_add((fraction * span as f64).round() as u32);
    let stage = if p.total_files > 0 {
        format!(
            "{} ({}/{} · {})",
            label,
            p.completed_files,
            p.total_files,
            format_bytes_pair(p.completed_bytes, p.total_bytes)
        )
    } else {
        label.to_string()
    };
    let detail = Some(format!(
        "{}{} ({}/{} · {})",
        detail_prefix,
        p.current_file,
        p.completed_files,
        p.total_files,
        format_bytes_pair(p.completed_bytes, p.total_bytes)
    ));
    make_stage_progress(stage, detail, completed, stage_index)
}

#[derive(Clone)]
enum LaunchSlot {
    Launching(u64),
    Running { token: u64, game: Arc<RunningGame> },
}

impl LaunchSlot {
    fn token(&self) -> u64 {
        match self {
            Self::Launching(token) | Self::Running { token, .. } => *token,
        }
    }
}

struct LaunchSlotGuard {
    running: Arc<RwLock<HashMap<String, LaunchSlot>>>,
    instance_id: String,
    launch_token: u64,
    armed: bool,
}

impl LaunchSlotGuard {
    fn new(
        running: Arc<RwLock<HashMap<String, LaunchSlot>>>,
        instance_id: String,
        launch_token: u64,
    ) -> Self {
        Self {
            running,
            instance_id,
            launch_token,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for LaunchSlotGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let id = self.instance_id.clone();
        let token = self.launch_token;
        if let Ok(mut guard) = self.running.try_write() {
            if matches!(guard.get(&id), Some(LaunchSlot::Launching(cur)) if *cur == token) {
                guard.remove(&id);
            }
        } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let map = Arc::clone(&self.running);
            handle.spawn(async move {
                let mut guard = map.write().await;
                if matches!(guard.get(&id), Some(LaunchSlot::Launching(cur)) if *cur == token) {
                    guard.remove(&id);
                }
            });
        }
    }
}

#[derive(Clone)]
pub struct LaunchService {
    paths: DataPaths,
    versions: VersionService,
    loaders: LoaderService,
    downloader: DownloadManager,
    java: JavaService,
    settings: SettingsStore,
    instances: InstancesStore,
    accounts: AccountsStore,
    secrets: SecretStore,
    auth: launcher_auth::MicrosoftAuthService,
    running: Arc<RwLock<HashMap<String, LaunchSlot>>>,
    next_launch_token: Arc<AtomicU64>,
}

impl LaunchService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        paths: DataPaths,
        versions: VersionService,
        loaders: LoaderService,
        downloader: DownloadManager,
        java: JavaService,
        settings: SettingsStore,
        instances: InstancesStore,
        accounts: AccountsStore,
        secrets: SecretStore,
    ) -> Self {
        let auth = launcher_auth::MicrosoftAuthService::new(
            paths.clone(),
            accounts.clone(),
            secrets.clone(),
        );
        Self {
            paths,
            versions,
            loaders,
            downloader,
            java,
            settings,
            instances,
            accounts,
            secrets,
            auth,
            running: Arc::new(RwLock::new(HashMap::new())),
            next_launch_token: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn with_auth_service(mut self, auth: launcher_auth::MicrosoftAuthService) -> Self {
        self.auth = auth;
        self
    }

    pub async fn is_running(&self, instance_id: &str) -> bool {
        self.running.read().await.contains_key(instance_id)
    }

    pub async fn has_running_instances(&self) -> bool {
        !self.running.read().await.is_empty()
    }

    pub async fn kill(&self, instance_id: &str) -> Result<(), LauncherErrorPayload> {
        let slot = self.running.read().await.get(instance_id).cloned();
        match slot {
            Some(LaunchSlot::Running { token, game }) => {
                game.kill().await?;
                let mut guard = self.running.write().await;
                if matches!(guard.get(instance_id), Some(slot) if slot.token() == token) {
                    guard.remove(instance_id);
                }
                Ok(())
            }
            Some(LaunchSlot::Launching(_)) => Err(LauncherErrorPayload::invalid_input(format!(
                "Instance '{}' sedang dalam proses peluncuran.",
                instance_id
            ))),
            None => Err(LauncherErrorPayload::not_found(format!(
                "Instance '{}' tidak sedang berjalan.",
                instance_id
            ))),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn launch<F1, F2, F3>(
        &self,
        instance_id: &str,
        version_id: &str,
        server_address: Option<&str>,
        on_log: F1,
        on_exit: F2,
        on_progress: F3,
        cancelled: Arc<AtomicBool>,
    ) -> Result<u32, LauncherErrorPayload>
    where
        F1: Fn(Vec<LogLine>) + Send + Sync + 'static,
        F2: Fn(Option<i32>) + Send + Sync + 'static,
        F3: Fn(String, u32, u32) + Send + Sync + 'static,
    {
        let on_progress = Arc::new(on_progress);
        self.launch_with_progress(
            instance_id,
            version_id,
            server_address,
            on_log,
            on_exit,
            move |p: LaunchProgress| {
                on_progress(p.stage, p.completed, p.total);
            },
            cancelled,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn launch_with_progress<F1, F2, F3>(
        &self,
        instance_id: &str,
        version_id: &str,
        server_address: Option<&str>,
        on_log: F1,
        on_exit: F2,
        on_progress: F3,
        cancelled: Arc<AtomicBool>,
    ) -> Result<u32, LauncherErrorPayload>
    where
        F1: Fn(Vec<LogLine>) + Send + Sync + 'static,
        F2: Fn(Option<i32>) + Send + Sync + 'static,
        F3: Fn(LaunchProgress) + Send + Sync + 'static,
    {
        launcher_security::validate_instance_id(instance_id)?;
        launcher_security::validate_safe_single_component(version_id)?;

        let launch_token = self.next_launch_token.fetch_add(1, Ordering::Relaxed);
        {
            let mut slots = self.running.write().await;
            if slots.contains_key(instance_id) {
                return Err(LauncherErrorPayload::invalid_input(
                    "Game untuk instance ini sudah berjalan.",
                ));
            }
            slots.insert(instance_id.to_string(), LaunchSlot::Launching(launch_token));
        }

        let mut slot_guard = LaunchSlotGuard::new(
            Arc::clone(&self.running),
            instance_id.to_string(),
            launch_token,
        );
        let progress_cb = Arc::new(on_progress);
        let res = self
            .launch_inner(
                instance_id,
                version_id,
                server_address,
                on_log,
                on_exit,
                progress_cb,
                cancelled,
                launch_token,
                &mut slot_guard,
            )
            .await;

        if res.is_err() {
            slot_guard.disarm();
            let mut slots = self.running.write().await;
            if matches!(slots.get(instance_id), Some(LaunchSlot::Launching(cur)) if *cur == launch_token)
            {
                slots.remove(instance_id);
            }
        }

        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn launch_inner<F1, F2, F3>(
        &self,
        instance_id: &str,
        version_id: &str,
        server_address: Option<&str>,
        on_log: F1,
        on_exit: F2,
        on_progress: Arc<F3>,
        cancelled: Arc<AtomicBool>,
        launch_token: u64,
        slot_guard: &mut LaunchSlotGuard,
    ) -> Result<u32, LauncherErrorPayload>
    where
        F1: Fn(Vec<LogLine>) + Send + Sync + 'static,
        F2: Fn(Option<i32>) + Send + Sync + 'static,
        F3: Fn(LaunchProgress) + Send + Sync + 'static,
    {
        let instance = self.instances.get(instance_id)?;
        let settings = self.settings.get();

        let active_account_id = settings.active_account_id.as_deref().ok_or_else(|| {
            LauncherErrorPayload::invalid_input("Pilih atau buat akun sebelum bermain.")
        })?;

        let mut account = self
            .accounts
            .get(active_account_id)
            .ok_or_else(|| LauncherErrorPayload::not_found("Akun aktif tidak ditemukan."))?;

        if account.account_type == AccountType::Microsoft {
            if account.tokens.is_none() {
                let secret_key = format!("tokens:{}", account.id);
                if let Some(mut secret_data) = self.secrets.get(&secret_key).await {
                    let parsed =
                        serde_json::from_str::<launcher_types::AccountTokens>(&secret_data);
                    zeroize::Zeroize::zeroize(&mut secret_data);
                    let tokens = parsed.map_err(|_| {
                        LauncherErrorPayload::auth_failed(
                            "Token sesi akun Microsoft korup atau tidak valid. Silakan masuk kembali.",
                        )
                    })?;
                    account.tokens = Some(tokens);
                } else {
                    return Err(LauncherErrorPayload::auth_failed(
                        "Token sesi akun Microsoft tidak ditemukan. Silakan masuk kembali.",
                    ));
                }
            }

            let needs_refresh = if let Some(ref exp_str) = account.expires_at {
                if let Ok(exp) = chrono::DateTime::parse_from_rfc3339(exp_str) {
                    exp.with_timezone(&chrono::Utc)
                        <= chrono::Utc::now() + chrono::Duration::minutes(5)
                } else {
                    true
                }
            } else {
                true
            };

            if needs_refresh {
                match self.auth.refresh_session(&account).await {
                    Ok(refreshed) => account = refreshed,
                    Err(err) if err.code == launcher_types::ErrorCode::Network => {
                        tracing::warn!(
                            "Tidak ada koneksi internet saat menyegarkan sesi Microsoft ({}); melanjutkan peluncuran offline dengan sesi tersimpan.",
                            err.message
                        );
                    }
                    Err(err) => return Err(err),
                }
            }
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(LauncherErrorPayload::new(
                launcher_types::ErrorCode::Cancelled,
                "Peluncuran dibatalkan oleh pengguna.",
            ));
        }

        on_progress(make_stage_progress(
            "Memeriksa kelengkapan versi Minecraft...",
            Some(format!(
                "Memeriksa {} (MC {})",
                instance.name, instance.minecraft_version
            )),
            20,
            0,
        ));

        let loader_java_path = if matches!(
            instance.loader.loader_type,
            launcher_types::LoaderType::Forge | launcher_types::LoaderType::Neoforge
        ) && !self.loaders.has_cached_profile(
            instance.loader.loader_type,
            &instance.minecraft_version,
            instance.loader.version.as_deref(),
        ) {
            let parent_detail = self
                .versions
                .get_version_detail(&instance.minecraft_version)
                .await?;
            let req_major = parent_detail
                .java_version
                .as_ref()
                .map(|j| j.major_version)
                .unwrap_or(8);
            let req_comp = parent_detail
                .java_version
                .as_ref()
                .and_then(|j| j.component.as_deref());
            let resolved = self
                .resolve_java_for_launch(
                    &instance,
                    &settings,
                    req_major,
                    req_comp,
                    (25, 50, 0),
                    &on_progress,
                    Arc::clone(&cancelled),
                )
                .await?;
            Some(std::path::PathBuf::from(resolved.path))
        } else {
            None
        };

        if instance.loader.loader_type != launcher_types::LoaderType::Vanilla {
            on_progress(make_stage_progress(
                "Menyiapkan profil loader...",
                Some(format!(
                    "Memasang / memverifikasi loader {:?} {}",
                    instance.loader.loader_type,
                    instance.loader.version.as_deref().unwrap_or("terbaru")
                )),
                80,
                0,
            ));
        }

        let detail = self
            .loaders
            .ensure_profile_with_java(
                instance.loader.loader_type,
                &instance.minecraft_version,
                instance.loader.version.as_deref(),
                loader_java_path.as_deref(),
            )
            .await?;

        if cancelled.load(Ordering::Relaxed) {
            return Err(LauncherErrorPayload::new(
                launcher_types::ErrorCode::Cancelled,
                "Peluncuran dibatalkan oleh pengguna.",
            ));
        }

        let version_tasks = self.versions.build_version_download_tasks(&detail)?;
        let total_version_tasks = version_tasks.len();
        on_progress(make_stage_progress(
            format!(
                "Mengunduh library & file game ({} berkas)...",
                total_version_tasks
            ),
            Some(format!(
                "Memeriksa {} berkas library dan client JAR...",
                total_version_tasks
            )),
            150,
            1,
        ));
        let on_prog_libs = Arc::clone(&on_progress);
        self.downloader
            .download_all(
                version_tasks,
                move |p| {
                    on_prog_libs(scaled_download_progress(
                        "Mengunduh library & file game",
                        "lib/",
                        150,
                        300,
                        1,
                        &p,
                    ));
                },
                Arc::clone(&cancelled),
            )
            .await?;

        if cancelled.load(Ordering::Relaxed) {
            return Err(LauncherErrorPayload::new(
                launcher_types::ErrorCode::Cancelled,
                "Peluncuran dibatalkan.",
            ));
        }

        on_progress(make_stage_progress(
            "Memeriksa aset game...",
            Some("Mengambil indeks aset Minecraft...".to_string()),
            450,
            2,
        ));
        let asset_tasks = self.versions.fetch_asset_tasks(&detail).await?;
        let total_asset_tasks = asset_tasks.len();
        if total_asset_tasks > 0 {
            on_progress(make_stage_progress(
                format!("Memeriksa aset game ({} berkas)...", total_asset_tasks),
                Some(format!(
                    "Memverifikasi {} berkas aset suara & tekstur...",
                    total_asset_tasks
                )),
                460,
                2,
            ));
        }
        let on_prog_assets = Arc::clone(&on_progress);
        self.downloader
            .download_all(
                asset_tasks,
                move |p| {
                    on_prog_assets(scaled_download_progress(
                        "Mengunduh aset game",
                        "assets/",
                        460,
                        290,
                        2,
                        &p,
                    ));
                },
                Arc::clone(&cancelled),
            )
            .await?;

        if cancelled.load(Ordering::Relaxed) {
            return Err(LauncherErrorPayload::new(
                launcher_types::ErrorCode::Cancelled,
                "Peluncuran dibatalkan.",
            ));
        }

        on_progress(make_stage_progress(
            "Menyiapkan library native...",
            Some("Mengekstrak library native platform ke folder instance...".to_string()),
            760,
            3,
        ));
        let instance_dir = launcher_security::safe_subpath(&self.paths.instances_dir, instance_id)?;
        launcher_security::ensure_descendants_no_symlink(&self.paths.instances_dir, &instance_dir)?;

        let natives_dir = {
            let paths = self.paths.clone();
            let detail_for_natives = detail.clone();
            let inst_dir_for_natives = instance_dir.clone();
            tokio::task::spawn_blocking(move || {
                if let Ok(entries) = std::fs::read_dir(&inst_dir_for_natives) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                            if name == "natives" || name.starts_with("natives-") {
                                let _ = launcher_security::safe_remove_dir_all_within(
                                    &inst_dir_for_natives,
                                    &p,
                                );
                            } else if name.starts_with("args-") && name.ends_with(".txt") {
                                let _ = launcher_security::safe_remove_file_within(
                                    &inst_dir_for_natives,
                                    &p,
                                );
                            }
                        }
                    }
                }
                extract_natives(&detail_for_natives, &paths, &inst_dir_for_natives)
            })
            .await
            .map_err(|e| {
                LauncherErrorPayload::internal(format!(
                    "Task ekstraksi library native gagal: {}",
                    e
                ))
            })??
        };
        let mut natives_guard = NativesDirGuard::new(instance_dir.clone(), natives_dir.clone());

        let required_major = detail
            .java_version
            .as_ref()
            .map(|j| j.major_version)
            .unwrap_or(8);
        let java_component = detail
            .java_version
            .as_ref()
            .and_then(|j| j.component.as_deref());

        let java_inst = self
            .resolve_java_for_launch(
                &instance,
                &settings,
                required_major,
                java_component,
                (780, 160, 3),
                &on_progress,
                Arc::clone(&cancelled),
            )
            .await?;

        if cancelled.load(Ordering::Relaxed) {
            return Err(LauncherErrorPayload::new(
                launcher_types::ErrorCode::Cancelled,
                "Peluncuran dibatalkan oleh pengguna.",
            ));
        }

        let classpath = assemble_classpath(&detail, &self.paths);
        let mut cp_parts = Vec::with_capacity(classpath.len());
        for p in &classpath {
            let s = p.to_str().ok_or_else(|| {
                LauncherErrorPayload::invalid_input(
                    "Path classpath mengandung karakter bukan UTF-8.",
                )
            })?;
            cp_parts.push(s);
        }
        let classpath_str = cp_parts.join(CLASSPATH_SEPARATOR);

        let game_dir = launcher_security::safe_subpath(&instance_dir, "minecraft")?;
        launcher_security::ensure_dir_within(&instance_dir, &game_dir, false)?;

        on_progress(make_stage_progress(
            "Menyiapkan aset skin & konfigurasi...",
            Some("Memeriksa skin dan membangun argumen peluncuran...".to_string()),
            950,
            4,
        ));
        self.prepare_skin_artifacts(&instance, &account, &game_dir, &cancelled)
            .await?;

        let game_assets_dir = self
            .versions
            .prepare_game_assets(&detail, &game_dir)
            .await?;

        let mut vars = HashMap::new();
        vars.insert("auth_player_name", account.username.as_str());
        vars.insert("version_name", version_id);
        vars.insert("version_type", "release");
        let game_dir_str = game_dir.to_str().ok_or_else(|| {
            LauncherErrorPayload::invalid_input(
                "Path direktori game mengandung karakter bukan UTF-8.",
            )
        })?;
        vars.insert("game_directory", game_dir_str);
        let assets_root_str = self.paths.assets_dir.to_str().ok_or_else(|| {
            LauncherErrorPayload::invalid_input(
                "Path direktori aset mengandung karakter bukan UTF-8.",
            )
        })?;
        let game_assets_str = game_assets_dir.to_str().ok_or_else(|| {
            LauncherErrorPayload::invalid_input("Path game assets mengandung karakter bukan UTF-8.")
        })?;
        vars.insert("assets_root", assets_root_str);
        vars.insert("game_assets", game_assets_str);
        let assets_index_str = detail
            .assets
            .clone()
            .or_else(|| detail.asset_index.as_ref().map(|i| i.id.clone()))
            .unwrap_or_else(|| "legacy".to_string());
        vars.insert("assets_index_name", assets_index_str.as_str());
        vars.insert("auth_uuid", account.uuid.as_str());
        let token = account
            .tokens
            .as_ref()
            .map(|t| t.access_token.as_str())
            .unwrap_or("0");
        vars.insert("auth_access_token", token);
        let has_token =
            account.account_type == AccountType::Microsoft && !token.is_empty() && token != "0";
        let mut auth_session = format!("{}:{}", token, account.uuid);
        vars.insert("auth_session", auth_session.as_str());
        let is_legacy_args = detail.arguments.is_none();
        let user_type = if account.account_type == AccountType::Microsoft {
            if is_legacy_args {
                "mojang"
            } else {
                "msa"
            }
        } else {
            "legacy"
        };
        vars.insert("user_type", user_type);
        vars.insert("user_properties", "{}");
        vars.insert("launcher_name", "MSE Launcher");
        vars.insert("launcher_version", env!("CARGO_PKG_VERSION"));
        vars.insert("classpath", classpath_str.as_str());
        vars.insert("classpath_separator", CLASSPATH_SEPARATOR);
        let lib_dir_str = self.paths.libraries_dir.to_str().ok_or_else(|| {
            LauncherErrorPayload::invalid_input("Path libraries mengandung karakter bukan UTF-8.")
        })?;
        vars.insert("library_directory", lib_dir_str);
        let natives_dir_str = natives_dir.to_str().ok_or_else(|| {
            LauncherErrorPayload::invalid_input("Path natives mengandung karakter bukan UTF-8.")
        })?;
        vars.insert("natives_directory", natives_dir_str);
        vars.insert("resolution_width", "854");
        vars.insert("resolution_height", "480");
        let client_id_str = if account.account_type == AccountType::Microsoft {
            "c36a9fb6-4f2a-41ff-90bd-ae7cc92031eb"
        } else {
            ""
        };
        vars.insert("clientid", client_id_str);
        let xuid_str = account.xuid.as_deref().unwrap_or("");
        vars.insert("auth_xuid", xuid_str);

        let mut final_args = Vec::new();

        // Clamp min_mb <= max_mb so the JVM does not abort on incompatible heap sizes.
        let (min_mb, max_mb) = compute_memory_bounds(&instance, &settings);
        final_args.push(format!("-Xms{}m", min_mb));
        final_args.push(format!("-Xmx{}m", max_mb));

        final_args.extend(collect_jvm_args(&instance, &settings));

        let mut game_args = Vec::new();

        let current_os = if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "macos") {
            "osx"
        } else {
            "linux"
        };

        let current_arch = if cfg!(target_arch = "x86_64") {
            "x64"
        } else if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x86"
        };

        if let Some(ref args_obj) = detail.arguments {
            if let Some(jvm_val) = args_obj.get("jvm") {
                let expanded_jvm = expand_arguments_json(jvm_val, &vars, current_os, current_arch);
                final_args.extend(expanded_jvm);
            }
            if let Some(game_val) = args_obj.get("game") {
                game_args = expand_arguments_json(game_val, &vars, current_os, current_arch);
            }
        } else if let Some(ref legacy_args) = detail.minecraft_arguments {
            let parts: Vec<&str> = legacy_args.split_whitespace().collect();
            for p in parts {
                game_args.push(crate::args::replace_variables(p, &vars));
            }
        }

        if !final_args
            .iter()
            .any(|a| a.starts_with("-Djava.library.path="))
        {
            final_args.push(format!("-Djava.library.path={}", natives_dir_str));
        }

        if !final_args
            .iter()
            .any(|a| a == "-cp" || a == "-classpath" || a == "--class-path")
        {
            final_args.push("-cp".to_string());
            final_args.push(classpath_str.clone());
        }

        let main_class = detail
            .main_class
            .unwrap_or_else(|| "net.minecraft.client.main.Main".to_string());
        final_args.push(main_class);

        final_args.extend(game_args);

        if let Some(server) = server_address {
            let base_mc_version = detail
                .inherits_from
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&detail.id);
            final_args.extend(build_quick_connect_args(base_mc_version, server));
        }

        let validated_java = launcher_security::validate_java_executable_path(
            std::path::Path::new(&java_inst.path),
        )?;

        let total_chars: usize = final_args.iter().map(|a| a.len()).sum();
        let (exec_args, created_argfile) =
            if should_use_argfile(java_inst.major_version, total_chars, has_token) {
                let argfile_path = create_argfile(&final_args, &instance_dir)?;
                let argfile_str = argfile_path.to_str().ok_or_else(|| {
                    LauncherErrorPayload::invalid_input(
                        "Path argfile mengandung karakter bukan UTF-8.",
                    )
                })?;
                for arg in &mut final_args {
                    zeroize::Zeroize::zeroize(arg);
                }
                (vec![format!("@{}", argfile_str)], Some(argfile_path))
            } else {
                (final_args, None)
            };
        zeroize::Zeroize::zeroize(&mut auth_session);
        if let Some(ref mut tok) = account.tokens {
            zeroize::Zeroize::zeroize(&mut tok.access_token);
            zeroize::Zeroize::zeroize(&mut tok.refresh_token);
        }

        on_progress(make_stage_progress(
            "Meluncurkan proses Minecraft...",
            Some(format!(
                "Menjalankan JVM Java {}...",
                java_inst.major_version
            )),
            990,
            4,
        ));

        let running_map = Arc::clone(&self.running);
        let inst_id_clone = instance_id.to_string();
        let inst_dir_exit = instance_dir.clone();
        let natives_dir_exit = natives_dir.clone();
        let process_exited = Arc::new(AtomicBool::new(false));
        let exited_flag = Arc::clone(&process_exited);
        let argfile_slot = Arc::new(std::sync::Mutex::new(created_argfile.clone()));
        let argfile_on_log = Arc::clone(&argfile_slot);
        let inst_dir_on_log = instance_dir.clone();
        let argfile_on_exit = Arc::clone(&argfile_slot);
        let on_exit_cb = Arc::new(on_exit);

        let wrapped_log = move |lines: Vec<LogLine>| {
            if let Ok(mut slot) = argfile_on_log.lock() {
                if let Some(argfile) = slot.take() {
                    let _ = launcher_security::safe_remove_file_within(&inst_dir_on_log, &argfile);
                }
            }
            on_log(lines);
        };

        let wrapped_exit = move |code: Option<i32>| {
            exited_flag.store(true, Ordering::Release);
            if let Ok(mut slot) = argfile_on_exit.lock() {
                if let Some(argfile) = slot.take() {
                    let _ = launcher_security::safe_remove_file_within(&inst_dir_exit, &argfile);
                }
            }
            let map = Arc::clone(&running_map);
            let id = inst_id_clone.clone();
            let cb = Arc::clone(&on_exit_cb);
            let inst_dir_cleanup = inst_dir_exit.clone();
            let natives_dir_cleanup = natives_dir_exit.clone();
            tokio::spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = launcher_security::safe_remove_dir_all_within(
                        &inst_dir_cleanup,
                        &natives_dir_cleanup,
                    );
                })
                .await;
                // Remove running slot before notifying callers so an immediate relaunch sees the slot free.
                {
                    let mut guard = map.write().await;
                    if matches!(guard.get(&id), Some(slot) if slot.token() == launch_token) {
                        guard.remove(&id);
                    }
                }
                cb(code);
            });
        };

        let running_game = match spawn_game_process(
            &validated_java,
            &exec_args,
            &game_dir,
            wrapped_log,
            wrapped_exit,
        )
        .await
        {
            Ok(rg) => {
                natives_guard.disarm();
                rg
            }
            Err(e) => {
                if let Ok(mut slot) = argfile_slot.lock() {
                    if let Some(argfile) = slot.take() {
                        let _ = launcher_security::safe_remove_file_within(&instance_dir, &argfile);
                    }
                }
                return Err(e);
            }
        };

        // Fallback cleanup if JVM stays silent longer than startup so tokens do not linger on disk.
        if created_argfile.is_some() {
            let inst_dir_bg = instance_dir.clone();
            let argfile_bg = Arc::clone(&argfile_slot);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                if let Ok(mut slot) = argfile_bg.lock() {
                    if let Some(argfile) = slot.take() {
                        let _ = launcher_security::safe_remove_file_within(&inst_dir_bg, &argfile);
                    }
                }
            });
        }

        let pid = running_game.pid;
        slot_guard.disarm();
        {
            let mut guard = self.running.write().await;
            if process_exited.load(Ordering::Acquire) {
                if matches!(guard.get(instance_id), Some(slot) if slot.token() == launch_token) {
                    guard.remove(instance_id);
                }
            } else {
                guard.insert(
                    instance_id.to_string(),
                    LaunchSlot::Running {
                        token: launch_token,
                        game: Arc::new(running_game),
                    },
                );
            }
        }

        let played_at = chrono::Utc::now().to_rfc3339();
        if let Err(e) = self.instances.update_with(instance_id, move |inst| {
            inst.last_played_at = Some(played_at);
            Ok(())
        }) {
            tracing::warn!(
                "Gagal menyimpan last_played_at instance {}: {:?}",
                instance_id,
                e
            );
        }

        launcher_platform::trim_working_set();

        Ok(pid)
    }

    #[doc(hidden)]
    pub async fn prepare_skin_artifacts(
        &self,
        instance: &Instance,
        account: &launcher_types::Account,
        game_dir: &std::path::Path,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<(), LauncherErrorPayload> {
        if account.account_type != launcher_types::AccountType::Offline {
            return Ok(());
        }

        let this = self.clone();
        let account_owned = account.clone();
        let game_dir_owned = game_dir.to_path_buf();
        let loader_type = instance.loader.loader_type;
        let (has_custom_skin, has_csl_mod) = tokio::task::spawn_blocking(move || {
            let skins_dir = this.paths.root.join("skins");
            let cached_skin_exists = launcher_security::validate_instance_id(&account_owned.id)
                .is_ok()
                && launcher_security::safe_subpath(
                    &skins_dir,
                    &format!("{}.png", account_owned.id),
                )
                .map(|p| p.exists())
                .unwrap_or(false);
            let has_custom_skin = account_owned.skin_url.is_some() || cached_skin_exists;

            let has_csl_mod = loader_type != launcher_types::LoaderType::Vanilla
                && std::fs::read_dir(game_dir_owned.join("mods"))
                    .map(|entries| {
                        entries.flatten().any(|e| {
                            let name = e.file_name().to_string_lossy().to_lowercase();
                            name.contains("customskinloader") && name.ends_with(".jar")
                        })
                    })
                    .unwrap_or(false);

            (has_custom_skin, has_csl_mod)
        })
        .await
        .map_err(|e| {
            LauncherErrorPayload::internal(format!("Gagal menyiapkan resource pack skin: {}", e))
        })?;

        if has_custom_skin || has_csl_mod {
            self.prepare_custom_skin_loader(account, game_dir, cancelled)
                .await?;
        }

        Ok(())
    }

    async fn prepare_custom_skin_loader(
        &self,
        account: &launcher_types::Account,
        game_dir: &std::path::Path,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<(), LauncherErrorPayload> {
        let is_slim = account
            .skin_variant
            .as_deref()
            .map(|v| v.eq_ignore_ascii_case("slim"))
            .unwrap_or(false);
        let model_str = if is_slim { "slim" } else { "default" };

        launcher_security::validate_instance_id(&account.id)?;
        let username_ok = launcher_security::validate_single_filename(&account.username).is_ok();

        let csl_dir = game_dir.join("CustomSkinLoader");
        let local_skins_dir = csl_dir.join("LocalSkin").join("skins");
        let local_capes_dir = csl_dir.join("LocalSkin").join("capes");
        let user_skin_path = if username_ok {
            Some(launcher_security::safe_subpath(
                &local_skins_dir,
                &format!("{}.png", account.username),
            )?)
        } else {
            None
        };
        let user_skin_lower_path = if username_ok {
            Some(launcher_security::safe_subpath(
                &local_skins_dir,
                &format!("{}.png", account.username.to_lowercase()),
            )?)
        } else {
            None
        };
        let target_cape = if username_ok {
            Some(launcher_security::safe_subpath(
                &local_capes_dir,
                &format!("{}.png", account.username),
            )?)
        } else {
            None
        };
        let target_cape_lower = if username_ok {
            Some(launcher_security::safe_subpath(
                &local_capes_dir,
                &format!("{}.png", account.username.to_lowercase()),
            )?)
        } else {
            None
        };

        let skins_dir = self.paths.root.join("skins");
        let cached_skin =
            launcher_security::safe_subpath(&skins_dir, &format!("{}.png", account.id))?;
        let cached_cape =
            launcher_security::safe_subpath(&skins_dir, &format!("{}_cape.png", account.id))?;

        let game_dir_owned = game_dir.to_path_buf();
        let account_skin = account.skin_url.clone();
        let account_cape = account.cape_url.clone();

        let (need_skin_download, need_cape_download) = {
            let local_skins_dir = local_skins_dir.clone();
            let local_capes_dir = local_capes_dir.clone();
            let user_skin_path = user_skin_path.clone();
            let user_skin_lower_path = user_skin_lower_path.clone();
            let cached_skin = cached_skin.clone();
            let skins_dir = skins_dir.clone();
            let game_dir_owned = game_dir_owned.clone();
            let account_skin = account_skin.clone();
            tokio::task::spawn_blocking(
                move || -> Result<(Option<String>, bool), LauncherErrorPayload> {
                    launcher_security::ensure_dir_within(&game_dir_owned, &local_skins_dir, false)?;
                    launcher_security::ensure_dir_within(&game_dir_owned, &local_capes_dir, false)?;

                    let copy_skin_targets = |src: &std::path::Path| {
                        if let Some(ref p) = user_skin_path {
                            let _ = std::fs::copy(src, p);
                        }
                        if let Some(ref p) = user_skin_lower_path {
                            let _ = std::fs::copy(src, p);
                        }
                        let _ = std::fs::copy(src, local_skins_dir.join("default.png"));
                    };
                    let write_skin_targets = |bytes: &[u8]| {
                        if let Some(ref p) = user_skin_path {
                            let _ = std::fs::write(p, bytes);
                        }
                        if let Some(ref p) = user_skin_lower_path {
                            let _ = std::fs::write(p, bytes);
                        }
                        let _ = std::fs::write(local_skins_dir.join("default.png"), bytes);
                    };

                    let mut download_skin_url = None;
                    let cached_skin_ok = cached_skin.exists()
                        && launcher_security::ensure_descendants_no_symlink(
                            &skins_dir,
                            &cached_skin,
                        )
                        .is_ok();
                    if let Some(ref skin_source) = account_skin {
                        if skin_source.starts_with("data:image/") {
                            if let Some((_, b64)) = skin_source.split_once(',') {
                                if let Some(bytes) = launcher_security::decode_base64(b64) {
                                    if is_valid_csl_png_bytes(&bytes) {
                                        write_skin_targets(&bytes);
                                    }
                                }
                            }
                        } else if skin_source.starts_with("https://")
                            || skin_source.starts_with("http://")
                        {
                            if cached_skin_ok {
                                copy_skin_targets(&cached_skin);
                            } else {
                                download_skin_url = Some(if skin_source.starts_with("http://") {
                                    skin_source.replacen("http://", "https://", 1)
                                } else {
                                    skin_source.clone()
                                });
                            }
                        } else if cached_skin_ok {
                            copy_skin_targets(&cached_skin);
                        }
                    } else if cached_skin_ok {
                        copy_skin_targets(&cached_skin);
                    } else {
                        let default_bytes = launcher_archive::get_default_skin_bytes(is_slim);
                        write_skin_targets(&default_bytes);
                    }

                    Ok((download_skin_url, false))
                },
            )
            .await
            .map_err(|e| {
                LauncherErrorPayload::internal(format!(
                    "Gagal menyiapkan skin CustomSkinLoader: {}",
                    e
                ))
            })??
        };
        let _ = need_cape_download;

        if let Some(https_url) = need_skin_download {
            let dl_dest = user_skin_path
                .clone()
                .unwrap_or_else(|| local_skins_dir.join("default.png"));
            let task = launcher_download::DownloadTask {
                url: https_url,
                destination: dl_dest.clone(),
                expected_sha1: None,
                expected_sha256: None,
                expected_size: None,
            };
            if let Err(err) = self
                .downloader
                .download_all(vec![task], |_| {}, Arc::clone(cancelled))
                .await
            {
                if err.code == launcher_types::ErrorCode::Cancelled {
                    return Err(err);
                }
            }
            let user_skin_path_chk = dl_dest;
            let user_skin_lower_chk = user_skin_lower_path.clone();
            let local_skins_dir_chk = local_skins_dir.clone();
            let cached_skin_chk = cached_skin.clone();
            let skins_dir_chk = skins_dir.clone();
            let root_dir_chk = self.paths.root.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if user_skin_path_chk.exists() {
                    if is_valid_csl_png_file(&user_skin_path_chk) {
                        if let Ok(png_bytes) = std::fs::read(&user_skin_path_chk) {
                            let src_canon = dunce::canonicalize(&user_skin_path_chk).ok();
                            if launcher_security::ensure_dir_within(
                                &root_dir_chk,
                                &skins_dir_chk,
                                true,
                            )
                            .is_ok()
                                && launcher_security::ensure_descendants_no_symlink(
                                    &skins_dir_chk,
                                    &cached_skin_chk,
                                )
                                .is_ok()
                            {
                                write_csl_alias_if_distinct(
                                    &src_canon,
                                    &cached_skin_chk,
                                    &png_bytes,
                                );
                            }
                            if let Some(ref p) = user_skin_lower_chk {
                                write_csl_alias_if_distinct(&src_canon, p, &png_bytes);
                            }
                            write_csl_alias_if_distinct(
                                &src_canon,
                                &local_skins_dir_chk.join("default.png"),
                                &png_bytes,
                            );
                        }
                    } else {
                        let _ = std::fs::remove_file(&user_skin_path_chk);
                    }
                }
            })
            .await;
        }

        let cape_download_url = {
            let local_capes_dir = local_capes_dir.clone();
            let target_cape = target_cape.clone();
            let target_cape_lower = target_cape_lower.clone();
            let cached_cape = cached_cape.clone();
            let skins_dir = skins_dir.clone();
            let csl_dir = csl_dir.clone();
            let model_str = model_str.to_string();
            let account_cape = account_cape.clone();
            tokio::task::spawn_blocking(move || {
                let write_cape_targets = |bytes: &[u8]| {
                    if let Some(ref p) = target_cape {
                        let _ = std::fs::write(p, bytes);
                    }
                    if let Some(ref p) = target_cape_lower {
                        let _ = std::fs::write(p, bytes);
                    }
                    let _ = std::fs::write(local_capes_dir.join("default.png"), bytes);
                };
                let copy_cape_targets = |src: &std::path::Path| {
                    if let Some(ref p) = target_cape {
                        let _ = std::fs::copy(src, p);
                    }
                    if let Some(ref p) = target_cape_lower {
                        let _ = std::fs::copy(src, p);
                    }
                    let _ = std::fs::copy(src, local_capes_dir.join("default.png"));
                };
                let clear_cape_targets = || {
                    if let Some(ref p) = target_cape {
                        let _ = std::fs::remove_file(p);
                    }
                    if let Some(ref p) = target_cape_lower {
                        let _ = std::fs::remove_file(p);
                    }
                    let _ = std::fs::remove_file(local_capes_dir.join("default.png"));
                };
                let cached_cape_ok = cached_cape.exists()
                    && launcher_security::ensure_descendants_no_symlink(&skins_dir, &cached_cape)
                        .is_ok();
                let mut download_cape_url = None;

                if let Some(ref cape_source) = account_cape {
                    if cape_source.starts_with("data:image/") {
                        if let Some((_, b64)) = cape_source.split_once(',') {
                            if let Some(bytes) = launcher_security::decode_base64(b64) {
                                if is_valid_csl_png_bytes(&bytes) {
                                    write_cape_targets(&bytes);
                                }
                            }
                        }
                    } else if cached_cape_ok {
                        copy_cape_targets(&cached_cape);
                    } else if cape_source.starts_with("https://")
                        || cape_source.starts_with("http://")
                    {
                        download_cape_url = Some(if cape_source.starts_with("http://") {
                            cape_source.replacen("http://", "https://", 1)
                        } else {
                            cape_source.clone()
                        });
                    }
                } else if cached_cape_ok {
                    copy_cape_targets(&cached_cape);
                } else {
                    clear_cape_targets();
                }

                // Preserve user CustomSkinLoader.json customizations, while keeping our LocalSkin arm model synced.
                let config_file = csl_dir.join("CustomSkinLoader.json");
                if config_file.exists() {
                    if let Ok(raw) = std::fs::read_to_string(&config_file) {
                        if let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(&raw) {
                            let mut updated = false;
                            if let Some(loadlist) =
                                doc.get_mut("loadlist").and_then(|v| v.as_array_mut())
                            {
                                for entry in loadlist.iter_mut() {
                                    let is_local_skin = entry.get("name").and_then(|n| n.as_str())
                                        == Some("LocalSkin");
                                    if is_local_skin
                                        && entry.get("model").and_then(|m| m.as_str())
                                            != Some(model_str.as_str())
                                    {
                                        if let Some(obj) = entry.as_object_mut() {
                                            obj.insert(
                                                "model".to_string(),
                                                serde_json::Value::String(model_str.clone()),
                                            );
                                            updated = true;
                                        }
                                    }
                                }
                            }
                            if updated {
                                if let Ok(serialized) = serde_json::to_string_pretty(&doc) {
                                    let _ = std::fs::write(&config_file, serialized);
                                }
                            }
                        }
                    }
                } else {
                    let default_config = serde_json::json!({
                        "version": "14.15",
                        "loadlist": [
                            {
                                "name": "LocalSkin",
                                "type": "Legacy",
                                "checkPNG": false,
                                "skin": "LocalSkin/skins/{USERNAME}.png",
                                "model": model_str,
                                "cape": "LocalSkin/capes/{USERNAME}.png"
                            },
                            {
                                "name": "Mojang",
                                "type": "Mojang"
                            },
                            {
                                "name": "LittleSkin",
                                "type": "Custom",
                                "root": "https://littleskin.cn/csl/"
                            },
                            {
                                "name": "ElyBy",
                                "type": "Custom",
                                "root": "https://skin.ely.by/csl/"
                            }
                        ]
                    });
                    let _ = std::fs::write(
                        &config_file,
                        serde_json::to_string_pretty(&default_config).unwrap_or_default(),
                    );
                }

                download_cape_url
            })
            .await
            .map_err(|e| {
                LauncherErrorPayload::internal(format!(
                    "Gagal menyiapkan konfigurasi CustomSkinLoader: {}",
                    e
                ))
            })?
        };

        if let Some(https_url) = cape_download_url {
            let cape_dest = target_cape
                .clone()
                .unwrap_or_else(|| local_capes_dir.join("default.png"));
            let task = launcher_download::DownloadTask {
                url: https_url,
                destination: cape_dest.clone(),
                expected_sha1: None,
                expected_sha256: None,
                expected_size: None,
            };
            if let Err(err) = self
                .downloader
                .download_all(vec![task], |_| {}, Arc::clone(cancelled))
                .await
            {
                if err.code == launcher_types::ErrorCode::Cancelled {
                    return Err(err);
                }
            }
            let target_cape_chk = cape_dest;
            let target_cape_lower_chk = target_cape_lower.clone();
            let local_capes_dir_chk = local_capes_dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if target_cape_chk.exists() {
                    if is_valid_csl_png_file(&target_cape_chk) {
                        if let Ok(png_bytes) = std::fs::read(&target_cape_chk) {
                            let src_canon = dunce::canonicalize(&target_cape_chk).ok();
                            if let Some(ref p) = target_cape_lower_chk {
                                write_csl_alias_if_distinct(&src_canon, p, &png_bytes);
                            }
                            write_csl_alias_if_distinct(
                                &src_canon,
                                &local_capes_dir_chk.join("default.png"),
                                &png_bytes,
                            );
                        }
                    } else {
                        let _ = std::fs::remove_file(&target_cape_chk);
                    }
                }
            })
            .await;
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_java_for_launch<F>(
        &self,
        instance: &Instance,
        settings: &Settings,
        required_major: u32,
        java_component: Option<&str>,
        progress_range: (u32, u32, u32),
        on_progress: &Arc<F>,
        cancelled: Arc<AtomicBool>,
    ) -> Result<JavaInstallation, LauncherErrorPayload>
    where
        F: Fn(LaunchProgress) + Send + Sync + 'static,
    {
        if instance.java.mode == InstanceJavaMode::Custom {
            let custom_path = instance
                .java
                .path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LauncherErrorPayload::invalid_input(
                        "Path Java kustom instance belum ditentukan.",
                    )
                })?;
            let custom_path_owned = custom_path.to_string();
            let java_svc = self.java.clone();
            return tokio::task::spawn_blocking(move || java_svc.validate(&custom_path_owned))
                .await
                .map_err(|e| {
                    LauncherErrorPayload::internal(format!("Validasi Java gagal: {}", e))
                })?;
        }

        if let Some(global_custom) = settings
            .java
            .custom_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let global_path_owned = global_custom.to_string();
            let java_svc = self.java.clone();
            return tokio::task::spawn_blocking(move || java_svc.validate(&global_path_owned))
                .await
                .map_err(|e| {
                    LauncherErrorPayload::internal(format!("Validasi Java gagal: {}", e))
                })?;
        }

        if settings.java.prefer_managed {
            if cancelled.load(Ordering::Relaxed) {
                return Err(LauncherErrorPayload::new(
                    launcher_types::ErrorCode::Cancelled,
                    "Peluncuran dibatalkan.",
                ));
            }

            let (base, span, stage_idx) = progress_range;
            let on_prog_java = Arc::clone(on_progress);
            let started_download = Arc::new(AtomicBool::new(false));
            let started_flag = Arc::clone(&started_download);
            let ensure_res = self
                .java
                .ensure(
                    required_major,
                    java_component,
                    &self.downloader,
                    move |p| {
                        if !started_flag.swap(true, Ordering::Relaxed) {
                            on_prog_java(make_stage_progress(
                                format!(
                                    "Mengunduh runtime Java {} resmi Mojang...",
                                    required_major
                                ),
                                Some(format!(
                                    "Mengambil manifes Java {} dari Mojang...",
                                    required_major
                                )),
                                base,
                                stage_idx,
                            ));
                        }
                        on_prog_java(scaled_download_progress(
                            &format!("Mengunduh runtime Java {}", required_major),
                            "runtime/",
                            base,
                            span,
                            stage_idx,
                            &p,
                        ));
                    },
                    cancelled,
                )
                .await;
            match ensure_res {
                Ok(inst) => return Ok(inst),
                Err(err) if err.code == launcher_types::ErrorCode::Network => {
                    tracing::warn!(
                        "Gagal memeriksa/mengunduh Java managed saat offline ({}); mencoba deteksi Java lokal.",
                        err.message
                    );
                }
                Err(err) => return Err(err),
            }
        }

        let java_svc = self.java.clone();
        let java_installations = tokio::task::spawn_blocking(move || java_svc.detect())
            .await
            .map_err(|e| LauncherErrorPayload::internal(format!("Deteksi Java gagal: {}", e)))?;
        if let Some(matching) = java_installations
            .iter()
            .find(|j| !j.managed && j.major_version == required_major)
            .or_else(|| {
                java_installations
                    .iter()
                    .find(|j| j.major_version == required_major)
            })
            .cloned()
        {
            return Ok(matching);
        }

        Err(LauncherErrorPayload::not_found(format!(
            "Java {} tidak ditemukan dan pengunduhan Java terkelola dinonaktifkan.",
            required_major
        )))
    }
}

pub(crate) fn compute_memory_bounds(instance: &Instance, settings: &Settings) -> (u32, u32) {
    let (raw_min, raw_max) = if instance.memory.override_global {
        (
            instance
                .memory
                .min_mb
                .unwrap_or(settings.memory.default_min_mb),
            instance
                .memory
                .max_mb
                .unwrap_or(settings.memory.default_max_mb),
        )
    } else {
        (
            settings.memory.default_min_mb,
            settings.memory.default_max_mb,
        )
    };

    crate::args::clamp_heap_memory(raw_min, raw_max)
}

pub(crate) fn collect_jvm_args(instance: &Instance, settings: &Settings) -> Vec<String> {
    let mut args = match instance.jvm_args.preset {
        JvmPreset::Default => {
            get_preset_jvm_args(settings.java.jvm_preset, &settings.java.custom_jvm_args)
        }
        JvmPreset::Custom => Vec::new(),
        override_preset => get_preset_jvm_args(override_preset, ""),
    };

    for item in &instance.jvm_args.extra {
        args.extend(get_preset_jvm_args(JvmPreset::Custom, item));
    }

    args
}

fn is_valid_csl_png_file(path: &std::path::Path) -> bool {
    const MAX_TEXTURE_BYTES: u64 = 2 * 1024 * 1024;
    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() < PNG_MAGIC.len() as u64 || meta.len() > MAX_TEXTURE_BYTES {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 8];
    std::io::Read::read_exact(&mut f, &mut magic).is_ok() && magic == PNG_MAGIC
}

fn is_valid_csl_png_bytes(bytes: &[u8]) -> bool {
    const MAX_TEXTURE_BYTES: usize = 2 * 1024 * 1024;
    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.len() <= MAX_TEXTURE_BYTES && bytes.starts_with(&PNG_MAGIC)
}

fn supports_quick_play(mc_version: &str) -> bool {
    let trimmed = mc_version.trim();
    if trimmed.is_empty() {
        return false;
    }

    // Snapshot YYwWWx format; quickPlayMultiplayer was added in 23w14a (1.20).
    if let Some((year_str, rest)) = trimmed.split_once('w') {
        if year_str.len() == 2 && year_str.chars().all(|c| c.is_ascii_digit()) {
            let week_digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let (Ok(year), Ok(week)) = (year_str.parse::<u32>(), week_digits.parse::<u32>()) {
                return year > 23 || (year == 23 && week >= 14);
            }
        }
    }

    let core = trimmed.split(['-', '_', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|p| p.parse::<u32>().ok());
    let minor = parts.next().and_then(|p| p.parse::<u32>().ok());
    match (major, minor) {
        (Some(maj), _) if maj > 1 => true,
        (Some(1), Some(min)) => min >= 20,
        _ => false,
    }
}

fn split_legacy_server_address(server: &str) -> (&str, Option<&str>) {
    if let Some(after_open) = server.strip_prefix('[') {
        if let Some((host, rest)) = after_open.split_once(']') {
            if let Some(port) = rest.strip_prefix(':') {
                if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
                    return (host, Some(port));
                }
            }
            return (host, None);
        }
    }

    if let Some((host, port)) = server.rsplit_once(':') {
        // Do not split unbracketed IPv6 addresses on ':' as host:port.
        if !host.contains(':') && !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            return (host, Some(port));
        }
    }

    (server, None)
}

pub fn build_quick_connect_args(mc_version: &str, server_address: &str) -> Vec<String> {
    let trimmed = server_address.trim();
    if trimmed.is_empty()
        || trimmed.len() > 255
        || trimmed.starts_with('-')
        || trimmed.starts_with('@')
        || trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\0')
    {
        return Vec::new();
    }

    if supports_quick_play(mc_version) {
        return vec!["--quickPlayMultiplayer".to_string(), trimmed.to_string()];
    }

    match split_legacy_server_address(trimmed) {
        (host, Some(port)) => vec![
            "--server".to_string(),
            host.to_string(),
            "--port".to_string(),
            port.to_string(),
        ],
        (host, None) => vec!["--server".to_string(), host.to_string()],
    }
}

fn write_csl_alias_if_distinct(
    src_canon: &Option<std::path::PathBuf>,
    dst: &std::path::Path,
    bytes: &[u8],
) {
    if let (Some(src), Ok(dst_c)) = (src_canon.as_ref(), dunce::canonicalize(dst)) {
        if &dst_c == src {
            return;
        }
    }
    let _ = std::fs::write(dst, bytes);
}

struct NativesDirGuard {
    target: Option<(std::path::PathBuf, std::path::PathBuf)>,
}

impl NativesDirGuard {
    fn new(instance_dir: std::path::PathBuf, natives_dir: std::path::PathBuf) -> Self {
        Self {
            target: Some((instance_dir, natives_dir)),
        }
    }

    fn disarm(&mut self) {
        self.target = None;
    }
}

impl Drop for NativesDirGuard {
    fn drop(&mut self) {
        if let Some((instance_dir, natives_dir)) = self.target.take() {
            let _ = launcher_security::safe_remove_dir_all_within(&instance_dir, &natives_dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scaled_download_progress_formats_bytes_and_detail() {
        let p = DownloadProgress {
            completed_files: 5,
            total_files: 10,
            completed_bytes: 5 * 1024 * 1024,
            total_bytes: 10 * 1024 * 1024,
            current_file: "lwjgl-3.3.3.jar".to_string(),
        };
        let progress =
            scaled_download_progress("Mengunduh library & file game", "lib/", 150, 300, 1, &p);
        assert_eq!(progress.completed, 300);
        assert_eq!(progress.total, 1000);
        assert_eq!(progress.stage_index, 1);
        assert_eq!(progress.stage_count, 5);
        assert!(progress.stage.contains("5/10"));
        assert!(progress.stage.contains("5.0 MB / 10.0 MB"));
        assert_eq!(
            progress.detail.as_deref(),
            Some("lib/lwjgl-3.3.3.jar (5/10 · 5.0 MB / 10.0 MB)")
        );
    }
}
