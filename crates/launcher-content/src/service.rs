use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use launcher_download::{DownloadManager, DownloadTask};
use launcher_net::HttpClient;
use launcher_platform::{DataPaths, SecretStore};
use launcher_security::validate_instance_id;
use launcher_storage::InstancesStore;
use launcher_types::{
    ContentFilter, ContentInstallPlan, ContentProject, ContentProviderId, ContentType,
    ContentUpdateInfo, ContentVersion, ErrorCode, Instance, InstanceContentEntry,
    IntegrationStatus, IntegrationsStatus, LauncherErrorPayload, SavedWorld, SearchQuery,
    SearchResult,
};

use crate::curseforge::{
    get_curseforge_project_icons_batch_with_base, get_curseforge_project_with_base,
    list_curseforge_versions_with_base, search_curseforge_with_base,
    to_content_version as cf_to_version, API_BASE as CF_API_BASE,
};
use crate::modrinth::{
    get_modrinth_project, get_modrinth_project_icons_batch_with_base, list_modrinth_versions,
    resolve_modrinth_versions_by_sha1_with_base, search_modrinth,
    to_content_version as mr_to_version, API_BASE as MR_API_BASE,
};
use crate::plan::build_install_plan_with_bases;

pub fn builtin_curseforge_proxy_url() -> Option<String> {
    option_env!("MCLAUNCHER_DEFAULT_CF_PROXY")
        .filter(|s| !s.trim().is_empty())
        .or(option_env!("CURSEFORGE_PROXY_URL").filter(|s| !s.trim().is_empty()))
        .and_then(normalize_curseforge_proxy_url)
}

fn normalize_curseforge_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    let allowed = match parsed.scheme() {
        "https" => true,
        #[cfg(any(test, debug_assertions))]
        "http" => matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    };
    if !allowed {
        return None;
    }
    let without_trailing_slash = parsed.as_str().trim_end_matches('/');
    if without_trailing_slash.ends_with("/v1") {
        Some(without_trailing_slash.to_string())
    } else {
        Some(format!("{}/v1", without_trailing_slash))
    }
}

#[derive(Clone)]
pub struct ContentService {
    paths: DataPaths,
    http: HttpClient,
    downloader: DownloadManager,
    instances: InstancesStore,
    secrets: SecretStore,
}

impl ContentService {
    pub fn new(paths: DataPaths, downloader: DownloadManager, instances: InstancesStore) -> Self {
        let secrets = SecretStore::new(paths.secrets_file.clone());
        Self::with_secrets(paths, downloader, instances, secrets)
    }

    pub fn with_secrets(
        paths: DataPaths,
        downloader: DownloadManager,
        instances: InstancesStore,
        secrets: SecretStore,
    ) -> Self {
        Self::with_http_client(paths, HttpClient::new(), downloader, instances, secrets)
    }

    pub fn with_http_client(
        paths: DataPaths,
        http: HttpClient,
        downloader: DownloadManager,
        instances: InstancesStore,
        secrets: SecretStore,
    ) -> Self {
        Self {
            paths,
            http,
            downloader,
            instances,
            secrets,
        }
    }

    fn integrations_file(&self) -> PathBuf {
        self.paths.root.join("integrations.json")
    }

    fn read_integration_string(&self, key: &str) -> Option<String> {
        let file = self.integrations_file();
        if !file.exists() {
            return None;
        }
        let contents = fs::read_to_string(&file).ok()?;
        let cfg = serde_json::from_str::<serde_json::Value>(&contents).ok()?;
        cfg.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn stored_curseforge_key(&self) -> Option<String> {
        if let Some(secret) = self
            .secrets
            .get_sync("curseforgeApiKey")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            return Some(secret);
        }

        if let Some(legacy) = self.read_integration_string("curseforgeApiKey") {
            let _ = self.secrets.set_sync("curseforgeApiKey", &legacy);
            let _ = self.remove_legacy_curseforge_key_from_integrations();
            return Some(legacy);
        }

        None
    }

    pub fn get_curseforge_key(&self) -> Option<String> {
        if let Ok(env_key) = std::env::var("CURSEFORGE_API_KEY") {
            let trimmed = env_key.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }

        if let Some(stored) = self.stored_curseforge_key() {
            return Some(stored);
        }

        option_env!("CURSEFORGE_API_KEY")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    }

    fn remove_legacy_curseforge_key_from_integrations(&self) -> Result<(), LauncherErrorPayload> {
        let file = self.integrations_file();
        if !file.exists() {
            return Ok(());
        }
        let Ok(contents) = fs::read_to_string(&file) else {
            return Ok(());
        };
        let Ok(mut current) = serde_json::from_str::<serde_json::Value>(&contents) else {
            return Ok(());
        };
        if let Some(obj) = current.as_object_mut() {
            if obj.remove("curseforgeApiKey").is_some() {
                launcher_storage::write_json_atomic(&file, &current)?;
            }
        }
        Ok(())
    }

    fn explicit_curseforge_proxy_url(&self) -> Option<String> {
        if let Ok(env_proxy) = std::env::var("CURSEFORGE_PROXY_URL") {
            if let Some(url) = normalize_curseforge_proxy_url(&env_proxy) {
                return Some(url);
            }
        }

        if let Some(stored_proxy) = self.read_integration_string("curseforgeProxyUrl") {
            if let Some(url) = normalize_curseforge_proxy_url(&stored_proxy) {
                return Some(url);
            }
        }

        None
    }

    pub fn get_curseforge_proxy_url(&self) -> Option<String> {
        self.explicit_curseforge_proxy_url()
            .or_else(builtin_curseforge_proxy_url)
    }

    fn curseforge_api_base(&self) -> String {
        if let Some(proxy) = self.explicit_curseforge_proxy_url() {
            proxy
        } else if self.get_curseforge_key().is_some() {
            CF_API_BASE.to_string()
        } else if let Some(builtin_proxy) = builtin_curseforge_proxy_url() {
            builtin_proxy
        } else {
            CF_API_BASE.to_string()
        }
    }

    #[cfg(test)]
    pub fn set_curseforge_key(
        &self,
        key: Option<&str>,
    ) -> Result<IntegrationsStatus, LauncherErrorPayload> {
        let trimmed = key.map(|s| s.trim()).filter(|s| !s.is_empty());
        if let Some(val) = trimmed {
            self.secrets.set_sync("curseforgeApiKey", val)?;
        } else {
            self.secrets.delete_sync("curseforgeApiKey")?;
        }
        self.remove_legacy_curseforge_key_from_integrations()?;

        Ok(self.integrations_status())
    }

    pub fn integrations_status(&self) -> IntegrationsStatus {
        let env_key = std::env::var("CURSEFORGE_API_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let stored_key = self.stored_curseforge_key();
        let explicit_proxy = self.explicit_curseforge_proxy_url();
        let builtin_proxy = builtin_curseforge_proxy_url();
        let builtin_key = option_env!("CURSEFORGE_API_KEY")
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (configured, source) = if explicit_proxy.is_some() {
            (true, Some("proxy".to_string()))
        } else if env_key.is_some() {
            (true, Some("env".to_string()))
        } else if stored_key.is_some() {
            (true, Some("settings".to_string()))
        } else if builtin_proxy.is_some() {
            (true, Some("proxy".to_string()))
        } else if builtin_key.is_some() {
            (true, Some("builtin".to_string()))
        } else {
            (false, None)
        };

        let ms_env = std::env::var("MS_CLIENT_ID")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let ms_stored = self.read_integration_string("msClientId");

        let (ms_configured, ms_source) = if ms_env.is_some() {
            (true, Some("env".to_string()))
        } else if ms_stored.is_some() {
            (true, Some("settings".to_string()))
        } else {
            (true, Some("builtin".to_string()))
        };

        IntegrationsStatus {
            curseforge: IntegrationStatus {
                configured,
                source,
                stored: stored_key.is_some(),
            },
            azure: Some(IntegrationStatus {
                configured: ms_configured,
                source: ms_source,
                stored: ms_stored.is_some(),
            }),
        }
    }

    fn curseforge_api_key(&self) -> String {
        self.get_curseforge_key().unwrap_or_default()
    }

    fn safe_filename(name: &str) -> Result<String, LauncherErrorPayload> {
        launcher_security::validate_single_filename(name.trim()).map(|s| s.to_string())
    }

    pub(crate) fn content_folder(
        mc_dir: &Path,
        content_type: ContentType,
        world_id: Option<&str>,
    ) -> Result<PathBuf, LauncherErrorPayload> {
        match content_type {
            ContentType::Mod => Ok(mc_dir.join("mods")),
            ContentType::Resourcepack => Ok(mc_dir.join("resourcepacks")),
            ContentType::Shader => Ok(mc_dir.join("shaderpacks")),
            ContentType::Datapack => {
                let wid = world_id.ok_or_else(|| {
                    LauncherErrorPayload::invalid_input(
                        "Pilih world tujuan sebelum memasang datapack.",
                    )
                })?;
                let clean_wid = launcher_security::validate_single_filename(wid.trim())?;
                let saves_dir = mc_dir.join("saves");
                let world_dir = launcher_security::safe_subpath(&saves_dir, clean_wid)?;
                if world_dir.parent() != Some(saves_dir.as_path()) {
                    return Err(LauncherErrorPayload::invalid_input(
                        "Nama folder world tidak valid.",
                    ));
                }
                Ok(world_dir.join("datapacks"))
            }
            ContentType::World => Ok(mc_dir.join("saves")),
            ContentType::Modpack => Err(LauncherErrorPayload::invalid_input(
                "Modpack dipasang lewat impor modpack, bukan pemasangan berkas tunggal.",
            )),
        }
    }

    pub async fn search(&self, query: SearchQuery) -> Result<SearchResult, LauncherErrorPayload> {
        match query.provider {
            ContentProviderId::Modrinth => search_modrinth(&self.http, &query).await,
            ContentProviderId::Curseforge => {
                let key = self.curseforge_api_key();
                let api_base = self.curseforge_api_base();
                search_curseforge_with_base(&self.http, &api_base, &key, &query).await
            }
        }
    }

    pub async fn project(
        &self,
        provider: ContentProviderId,
        project_id: &str,
    ) -> Result<ContentProject, LauncherErrorPayload> {
        match provider {
            ContentProviderId::Modrinth => get_modrinth_project(&self.http, project_id).await,
            ContentProviderId::Curseforge => {
                let key = self.curseforge_api_key();
                let api_base = self.curseforge_api_base();
                get_curseforge_project_with_base(&self.http, &api_base, &key, project_id).await
            }
        }
    }

    pub async fn resolve_instance_icons(
        &self,
        instance_id: &str,
    ) -> Result<std::collections::HashMap<String, String>, LauncherErrorPayload> {
        let cf_base = self.curseforge_api_base();
        self.resolve_instance_icons_with_bases(instance_id, MR_API_BASE, &cf_base)
            .await
    }

    pub(crate) async fn resolve_instance_icons_with_bases(
        &self,
        instance_id: &str,
        modrinth_base: &str,
        curseforge_base: &str,
    ) -> Result<std::collections::HashMap<String, String>, LauncherErrorPayload> {
        validate_instance_id(instance_id)?;
        let instance = self.instances.get(instance_id)?;
        let mc_dir = launcher_security::safe_subpath(&self.paths.instances_dir, &instance.id)?
            .join("minecraft");

        let mut resolved = std::collections::HashMap::<String, String>::new();
        let entries: Vec<InstanceContentEntry> = instance
            .content
            .into_iter()
            .filter(|e| !matches!(e.content_type, ContentType::Modpack | ContentType::World))
            .collect();
        if entries.is_empty() {
            return Ok(resolved);
        }

        let mut mr_direct_ids = Vec::<String>::new();
        let mut mr_hash_candidates = Vec::<(usize, String)>::new();
        let mut mr_missing_hash_indices = Vec::<usize>::new();
        let mut cf_ids = Vec::<u64>::new();

        for (idx, entry) in entries.iter().enumerate() {
            match entry.provider {
                ContentProviderId::Modrinth => {
                    let pid = entry.project_id.trim();
                    if is_valid_modrinth_project_id(pid) {
                        mr_direct_ids.push(pid.to_string());
                    } else {
                        let sha1 = entry.sha1.trim().to_ascii_lowercase();
                        if sha1.len() == 40 && sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
                            mr_hash_candidates.push((idx, sha1));
                        } else {
                            mr_missing_hash_indices.push(idx);
                        }
                    }
                }
                ContentProviderId::Curseforge => {
                    if let Ok(id) = entry.project_id.trim().parse::<u64>() {
                        if id > 0 {
                            cf_ids.push(id);
                        }
                    }
                }
            }
        }

        if !mr_missing_hash_indices.is_empty() {
            let paths_for_hash: Vec<(usize, PathBuf)> = mr_missing_hash_indices
                .iter()
                .filter_map(|&idx| {
                    resolve_entry_disk_path(&mc_dir, &entries[idx]).map(|p| (idx, p))
                })
                .collect();
            let computed = tokio::task::spawn_blocking(move || {
                paths_for_hash
                    .into_iter()
                    .filter_map(|(idx, p)| compute_file_sha1_hex(&p).map(|h| (idx, h)))
                    .collect::<Vec<(usize, String)>>()
            })
            .await
            .unwrap_or_default();
            mr_hash_candidates.extend(computed);
        }

        let sha1_list: Vec<String> = mr_hash_candidates.iter().map(|(_, h)| h.clone()).collect();
        let sha1_to_project =
            resolve_modrinth_versions_by_sha1_with_base(&self.http, modrinth_base, &sha1_list)
                .await
                .unwrap_or_default();

        let mut entry_mr_project: std::collections::HashMap<usize, String> =
            std::collections::HashMap::new();
        for (idx, sha1) in &mr_hash_candidates {
            if let Some(pid) = sha1_to_project.get(sha1) {
                mr_direct_ids.push(pid.clone());
                entry_mr_project.insert(*idx, pid.clone());
            }
        }
        for (idx, entry) in entries.iter().enumerate() {
            if entry.provider == ContentProviderId::Modrinth
                && is_valid_modrinth_project_id(entry.project_id.trim())
            {
                entry_mr_project.insert(idx, entry.project_id.trim().to_string());
            }
        }

        let mr_icons =
            get_modrinth_project_icons_batch_with_base(&self.http, modrinth_base, &mr_direct_ids)
                .await
                .unwrap_or_default();

        let cf_key = self.curseforge_api_key();
        let cf_icons = get_curseforge_project_icons_batch_with_base(
            &self.http,
            curseforge_base,
            &cf_key,
            &cf_ids,
        )
        .await
        .unwrap_or_default();

        let mut fallback_paths = Vec::<(usize, PathBuf)>::new();
        for (idx, entry) in entries.iter().enumerate() {
            let key = content_entry_icon_key(entry);
            let remote_icon = match entry.provider {
                ContentProviderId::Modrinth => {
                    entry_mr_project.get(&idx).and_then(|pid| mr_icons.get(pid))
                }
                ContentProviderId::Curseforge => cf_icons.get(entry.project_id.trim()),
            };
            if let Some(url) = remote_icon {
                resolved.insert(key, url.clone());
            } else if let Some(path) = resolve_entry_disk_path(&mc_dir, entry) {
                fallback_paths.push((idx, path));
            }
        }

        if !fallback_paths.is_empty() {
            let local_icons = tokio::task::spawn_blocking(move || {
                fallback_paths
                    .into_iter()
                    .filter_map(|(idx, path)| {
                        extract_archive_icon_data_url(&path).map(|u| (idx, u))
                    })
                    .collect::<Vec<(usize, String)>>()
            })
            .await
            .unwrap_or_default();
            for (idx, data_url) in local_icons {
                resolved.insert(content_entry_icon_key(&entries[idx]), data_url);
            }
        }

        Ok(resolved)
    }

    pub async fn versions(
        &self,
        provider: ContentProviderId,
        project_id: &str,
        filter: ContentFilter,
    ) -> Result<Vec<ContentVersion>, LauncherErrorPayload> {
        match provider {
            ContentProviderId::Modrinth => {
                let list = list_modrinth_versions(&self.http, project_id, &filter).await?;
                let mut out = Vec::new();
                for d in list {
                    if let Ok(cv) = mr_to_version(&d) {
                        out.push(cv);
                    }
                }
                Ok(out)
            }
            ContentProviderId::Curseforge => {
                let key = self.curseforge_api_key();
                let api_base = self.curseforge_api_base();
                let list = list_curseforge_versions_with_base(
                    &self.http, &api_base, &key, project_id, &filter,
                )
                .await?;
                Ok(list.iter().map(cf_to_version).collect())
            }
        }
    }

    pub async fn plan(
        &self,
        instance_id: &str,
        provider: ContentProviderId,
        version_id: &str,
    ) -> Result<ContentInstallPlan, LauncherErrorPayload> {
        self.plan_with_world(instance_id, provider, version_id, None)
            .await
    }

    pub async fn plan_with_world(
        &self,
        instance_id: &str,
        provider: ContentProviderId,
        version_id: &str,
        world_id: Option<&str>,
    ) -> Result<ContentInstallPlan, LauncherErrorPayload> {
        let instance = self.instances.get(instance_id)?;
        let cf_key = self.curseforge_api_key();
        let api_base = self.curseforge_api_base();
        let mut plan = build_install_plan_with_bases(
            &self.http,
            &instance,
            provider,
            version_id,
            &cf_key,
            MR_API_BASE,
            &api_base,
        )
        .await?;

        let needs_world = plan.target.content_type == ContentType::Datapack
            || plan
                .dependencies
                .iter()
                .any(|d| d.content_type == ContentType::Datapack);
        if needs_world {
            if let Some(wid) = world_id.map(str::trim).filter(|s| !s.is_empty()) {
                let clean_wid = launcher_security::validate_single_filename(wid)?;
                let mc_dir =
                    launcher_security::safe_subpath(&self.paths.instances_dir, &instance.id)?
                        .join("minecraft");
                let saves_dir = mc_dir.join("saves");
                let world_dir = launcher_security::safe_subpath(&saves_dir, clean_wid)?;
                launcher_security::ensure_descendants_no_symlink(
                    &self.paths.instances_dir,
                    &world_dir,
                )?;
                if !world_dir.is_dir() || !world_dir.join("level.dat").is_file() {
                    return Err(LauncherErrorPayload::not_found(format!(
                        "World tujuan '{}' tidak ditemukan pada instance ini.",
                        clean_wid
                    )));
                }
            } else {
                plan.warnings.push(
                    "Datapack memerlukan pemilihan world tujuan sebelum pemasangan.".to_string(),
                );
            }
        }

        Ok(plan)
    }

    pub async fn install(
        &self,
        instance_id: &str,
        provider: ContentProviderId,
        version_id: &str,
        world_id: Option<&str>,
    ) -> Result<Instance, LauncherErrorPayload> {
        self.install_with_cancel(
            instance_id,
            provider,
            version_id,
            world_id,
            Arc::new(AtomicBool::new(false)),
        )
        .await
    }

    pub async fn install_with_cancel(
        &self,
        instance_id: &str,
        provider: ContentProviderId,
        version_id: &str,
        world_id: Option<&str>,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<Instance, LauncherErrorPayload> {
        check_install_cancelled(&cancel_flag)?;
        let plan = self
            .plan_with_world(instance_id, provider, version_id, world_id)
            .await?;
        self.install_plan_with_cancel(instance_id, plan, world_id, cancel_flag)
            .await
    }

    pub async fn install_plan(
        &self,
        instance_id: &str,
        plan: ContentInstallPlan,
        world_id: Option<&str>,
    ) -> Result<Instance, LauncherErrorPayload> {
        self.install_plan_with_cancel(
            instance_id,
            plan,
            world_id,
            Arc::new(AtomicBool::new(false)),
        )
        .await
    }

    pub async fn install_plan_with_cancel(
        &self,
        instance_id: &str,
        plan: ContentInstallPlan,
        world_id: Option<&str>,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<Instance, LauncherErrorPayload> {
        let instance = self.instances.get(instance_id)?;
        let mc_dir = launcher_security::safe_subpath(&self.paths.instances_dir, instance_id)?
            .join("minecraft");
        launcher_security::ensure_descendants_no_symlink(&self.paths.instances_dir, &mc_dir)?;

        let mut to_install = vec![plan.target];
        to_install.extend(plan.dependencies);

        if let Some(blocked) = to_install
            .iter()
            .find(|entry| entry.version.download_url.is_none())
        {
            return Err(LauncherErrorPayload::distribution_blocked(format!(
                "Berkas '{}' ({}) tidak menyediakan tautan unduhan langsung dari penyedia.",
                blocked.version.file_name, blocked.version.project_id
            )));
        }

        enum RollbackArtifact {
            File {
                parent: PathBuf,
                path: PathBuf,
            },
            Dir {
                parent: PathBuf,
                path: PathBuf,
            },
            RestoreFile {
                parent: PathBuf,
                original: PathBuf,
                backup: PathBuf,
            },
            RestoreDir {
                parent: PathBuf,
                original: PathBuf,
                backup: PathBuf,
            },
        }
        enum DeferredRemoval {
            File { parent: PathBuf, path: PathBuf },
            Dir { parent: PathBuf, path: PathBuf },
        }

        let mut created_artifacts: Vec<RollbackArtifact> = Vec::new();
        let mut deferred_removals: Vec<DeferredRemoval> = Vec::new();

        let mut new_entries: Vec<InstanceContentEntry> = Vec::new();
        let install_res: Result<Instance, LauncherErrorPayload> = async {
            for entry in to_install {
                check_install_cancelled(&cancel_flag)?;
                let v = entry.version;
                let url = v.download_url.ok_or_else(|| {
                    LauncherErrorPayload::distribution_blocked(format!(
                        "Berkas '{}' ({}) tidak menyediakan tautan unduhan langsung dari penyedia.",
                        v.file_name, v.project_id
                    ))
                })?;

                let clean_name = Self::safe_filename(&v.file_name)?;
                let target_dir = Self::content_folder(&mc_dir, entry.content_type, world_id)?;
                launcher_security::ensure_dir_within(&mc_dir, &target_dir, false)?;

                let mut recorded_world_folder = world_id.map(|s| s.to_string());

                if entry.content_type == ContentType::World {
                    struct WorldStagingGuard {
                        root: PathBuf,
                        dir: PathBuf,
                    }
                    impl Drop for WorldStagingGuard {
                        fn drop(&mut self) {
                            let _ = launcher_security::safe_remove_dir_all_within(
                                &self.root, &self.dir,
                            );
                        }
                    }

                    let staging_dir = self
                        .paths
                        .root
                        .join("temp")
                        .join(format!("world-extract-{}", uuid::Uuid::new_v4()));
                    let _staging_guard = WorldStagingGuard {
                        root: self.paths.root.clone(),
                        dir: staging_dir.clone(),
                    };
                    let archive_path = staging_dir.join(&clean_name);
                    let extract_dir = staging_dir.join("extracted");

                    let extract_res: Result<
                        (String, PathBuf, Option<PathBuf>),
                        LauncherErrorPayload,
                    > = async {
                        fs::create_dir_all(&staging_dir).map_err(|e| {
                            LauncherErrorPayload::file_system(format!(
                                "Gagal membuat folder sementara world: {}",
                                e
                            ))
                        })?;

                        self.downloader
                            .download_all(
                                vec![DownloadTask {
                                    url,
                                    destination: archive_path.clone(),
                                    expected_sha1: v.sha1.clone(),
                                    expected_sha256: None,
                                    expected_size: None,
                                }],
                                |_| {},
                                Arc::clone(&cancel_flag),
                            )
                            .await
                            .map_err(|e| map_cancel_err(&cancel_flag, e))?;

                        check_install_cancelled(&cancel_flag)?;
                        let archive_for_extract = archive_path.clone();
                        let extract_dir_for_task = extract_dir.clone();
                        let clean_name_for_task = clean_name.clone();
                        let target_dir_for_task = target_dir.clone();
                        let (folder_name, dest_world, backup_world) =
                            tokio::task::spawn_blocking(move || {
                                launcher_archive::extract_zip(
                                    &archive_for_extract,
                                    &extract_dir_for_task,
                                    &[],
                                )?;

                                let world_root =
                                    find_world_root(&extract_dir_for_task).ok_or_else(|| {
                                        LauncherErrorPayload::invalid_input(
                                            "Arsip world tidak mengandung berkas level.dat yang valid.",
                                        )
                                    })?;

                                let raw_folder_name = if world_root == extract_dir_for_task {
                                    Path::new(&clean_name_for_task)
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .filter(|s| !s.trim().is_empty())
                                        .unwrap_or("world")
                                        .to_string()
                                } else {
                                    world_root
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .ok_or_else(|| {
                                            LauncherErrorPayload::invalid_input(
                                                "Nama folder world dalam arsip tidak valid.",
                                            )
                                        })?
                                        .to_string()
                                };

                                let folder_name = Self::safe_filename(&raw_folder_name)?;
                                let dest_world = launcher_security::safe_subpath(
                                    &target_dir_for_task,
                                    &folder_name,
                                )?;
                                if dest_world.parent() != Some(target_dir_for_task.as_path()) {
                                    return Err(LauncherErrorPayload::invalid_input(
                                        "Folder world tidak valid.",
                                    ));
                                }

                                let backup_world = if fs::symlink_metadata(&dest_world).is_ok() {
                                    let bak_name = format!(
                                        "{}.mse-bak-{}",
                                        folder_name,
                                        uuid::Uuid::new_v4()
                                    );
                                    let bak_path = launcher_security::safe_subpath(
                                        &target_dir_for_task,
                                        &bak_name,
                                    )?;
                                    fs::rename(&dest_world, &bak_path).map_err(|e| {
                                        LauncherErrorPayload::file_system(format!(
                                            "Gagal mencadangkan folder world lama: {}",
                                            e
                                        ))
                                    })?;
                                    Some(bak_path)
                                } else {
                                    None
                                };

                                if let Err(err) =
                                    move_dir_contents_or_rename(&world_root, &dest_world)
                                {
                                    if fs::symlink_metadata(&dest_world).is_ok() {
                                        let _ = launcher_security::safe_remove_dir_all_within(
                                            &target_dir_for_task,
                                            &dest_world,
                                        );
                                    }
                                    if let Some(ref bak) = backup_world {
                                        let _ = fs::rename(bak, &dest_world);
                                    }
                                    return Err(err);
                                }
                                Ok((folder_name, dest_world, backup_world))
                            })
                            .await
                            .map_err(|e| {
                                LauncherErrorPayload::internal(format!(
                                    "Gagal memasang arsip world: {}",
                                    e
                                ))
                            })??;
                        Ok((folder_name, dest_world, backup_world))
                    }
                    .await;

                    let (folder_name, dest_world, backup_world) = extract_res?;
                    if let Some(bak) = backup_world {
                        created_artifacts.push(RollbackArtifact::RestoreDir {
                            parent: target_dir.clone(),
                            original: dest_world,
                            backup: bak.clone(),
                        });
                        deferred_removals.push(DeferredRemoval::Dir {
                            parent: target_dir.clone(),
                            path: bak,
                        });
                    } else {
                        created_artifacts.push(RollbackArtifact::Dir {
                            parent: target_dir.clone(),
                            path: dest_world,
                        });
                    }
                    recorded_world_folder = Some(folder_name);
                } else {
                    let dest_file = launcher_security::safe_subpath(&target_dir, &clean_name)?;
                    launcher_security::ensure_descendants_no_symlink(&target_dir, &dest_file)?;
                    if fs::symlink_metadata(&dest_file).is_ok() {
                        let bak_name = format!("{}.mse-bak-{}", clean_name, uuid::Uuid::new_v4());
                        let bak_path = launcher_security::safe_subpath(&target_dir, &bak_name)?;
                        fs::rename(&dest_file, &bak_path).map_err(|e| {
                            LauncherErrorPayload::file_system(format!(
                                "Gagal mencadangkan berkas lama: {}",
                                e
                            ))
                        })?;
                        created_artifacts.push(RollbackArtifact::RestoreFile {
                            parent: target_dir.clone(),
                            original: dest_file.clone(),
                            backup: bak_path.clone(),
                        });
                        deferred_removals.push(DeferredRemoval::File {
                            parent: target_dir.clone(),
                            path: bak_path,
                        });
                    } else {
                        created_artifacts.push(RollbackArtifact::File {
                            parent: target_dir.clone(),
                            path: dest_file.clone(),
                        });
                    }

                    self.downloader
                        .download_all(
                            vec![DownloadTask {
                                url,
                                destination: dest_file.clone(),
                                expected_sha1: v.sha1.clone(),
                                expected_sha256: None,
                                expected_size: None,
                            }],
                            |_| {},
                            Arc::clone(&cancel_flag),
                        )
                        .await
                        .map_err(|e| map_cancel_err(&cancel_flag, e))?;
                }

                if let Some(old_entry) = instance.content.iter().find(|c| {
                    c.provider == v.provider
                        && c.project_id == v.project_id
                        && (entry.content_type != ContentType::Datapack
                            || c.world_folder == recorded_world_folder)
                }) {
                    if entry.content_type == ContentType::World {
                        if old_entry.world_folder != recorded_world_folder {
                            if let Some(ref old_wf) = old_entry.world_folder {
                                if let Ok(clean_wf) =
                                    launcher_security::validate_single_filename(old_wf.trim())
                                {
                                    if let Ok(old_world_dir) =
                                        launcher_security::safe_subpath(&target_dir, clean_wf)
                                    {
                                        if old_world_dir.parent() == Some(target_dir.as_path()) {
                                            deferred_removals.push(DeferredRemoval::Dir {
                                                parent: target_dir.clone(),
                                                path: old_world_dir,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    } else if old_entry.file_name != clean_name || old_entry.disabled == Some(true)
                    {
                        // Queue stale JAR / .disabled file removal until metadata persistence succeeds.
                        if let Ok(clean_old) =
                            launcher_security::validate_single_filename(old_entry.file_name.trim())
                        {
                            if old_entry.file_name != clean_name {
                                if let Ok(old_file) =
                                    launcher_security::safe_subpath(&target_dir, clean_old)
                                {
                                    deferred_removals.push(DeferredRemoval::File {
                                        parent: target_dir.clone(),
                                        path: old_file,
                                    });
                                }
                            }
                            if let Ok(old_disabled) = launcher_security::safe_subpath(
                                &target_dir,
                                &format!("{clean_old}.disabled"),
                            ) {
                                deferred_removals.push(DeferredRemoval::File {
                                    parent: target_dir.clone(),
                                    path: old_disabled,
                                });
                            }
                        }
                    }
                }

                new_entries.push(InstanceContentEntry {
                    provider: v.provider,
                    project_id: v.project_id,
                    version_id: v.id,
                    content_type: entry.content_type,
                    file_name: clean_name,
                    sha1: v.sha1.unwrap_or_default(),
                    world_folder: recorded_world_folder,
                    disabled: Some(false),
                });
            }

            let committed = self.instances.update_with(instance_id, move |inst| {
                for new_entry in &new_entries {
                    inst.content.retain(|c| {
                        !(c.provider == new_entry.provider
                            && c.project_id == new_entry.project_id
                            && (new_entry.content_type != ContentType::Datapack
                                || c.world_folder == new_entry.world_folder))
                    });
                }
                inst.content.extend(new_entries);
                Ok(())
            })?;
            Ok(committed)
        }
        .await;

        let updated_instance = match install_res {
            Ok(inst) => inst,
            Err(err) => {
                for artifact in created_artifacts.into_iter().rev() {
                    match artifact {
                        RollbackArtifact::File { parent, path } => {
                            let _ = launcher_security::safe_remove_file_within(&parent, &path);
                        }
                        RollbackArtifact::Dir { parent, path } => {
                            let _ = launcher_security::safe_remove_dir_all_within(&parent, &path);
                        }
                        RollbackArtifact::RestoreFile {
                            parent,
                            original,
                            backup,
                        } => {
                            if fs::symlink_metadata(&original).is_ok() {
                                let _ =
                                    launcher_security::safe_remove_file_within(&parent, &original);
                            }
                            let _ = fs::rename(&backup, &original);
                        }
                        RollbackArtifact::RestoreDir {
                            parent,
                            original,
                            backup,
                        } => {
                            if fs::symlink_metadata(&original).is_ok() {
                                let _ = launcher_security::safe_remove_dir_all_within(
                                    &parent, &original,
                                );
                            }
                            let _ = fs::rename(&backup, &original);
                        }
                    }
                }
                return Err(err);
            }
        };

        for removal in deferred_removals {
            match removal {
                DeferredRemoval::File { parent, path } => {
                    let _ = launcher_security::safe_remove_file_within(&parent, &path);
                }
                DeferredRemoval::Dir { parent, path } => {
                    let _ = launcher_security::safe_remove_dir_all_within(&parent, &path);
                }
            }
        }

        Ok(updated_instance)
    }

    pub fn remove(
        &self,
        instance_id: &str,
        provider: ContentProviderId,
        project_id: &str,
    ) -> Result<Instance, LauncherErrorPayload> {
        self.remove_with_world(instance_id, provider, project_id, None)
    }

    pub fn remove_with_world(
        &self,
        instance_id: &str,
        provider: ContentProviderId,
        project_id: &str,
        world_id: Option<&str>,
    ) -> Result<Instance, LauncherErrorPayload> {
        validate_instance_id(instance_id)?;
        let inst_dir = launcher_security::safe_subpath(&self.paths.instances_dir, instance_id)?;
        let mc_dir = inst_dir.join("minecraft");

        let norm_world = world_id.map(str::trim).filter(|s| !s.is_empty());
        let current = self.instances.get(instance_id)?;
        let target_entry = current
            .content
            .iter()
            .find(|c| {
                c.provider == provider
                    && c.project_id == project_id
                    && (norm_world.is_none() || c.world_folder.as_deref() == norm_world)
            })
            .cloned();

        if let Some(ref entry) = target_entry {
            let folder =
                Self::content_folder(&mc_dir, entry.content_type, entry.world_folder.as_deref())?;
            launcher_security::ensure_descendants_no_symlink(&self.paths.instances_dir, &folder)?;

            if entry.content_type == ContentType::World {
                if let Some(ref wf) = entry.world_folder {
                    let clean_wf = launcher_security::validate_single_filename(wf.trim())?;
                    let world_dir = launcher_security::safe_subpath(&folder, clean_wf)?;
                    if world_dir.parent() == Some(folder.as_path())
                        && fs::symlink_metadata(&world_dir).is_ok()
                    {
                        launcher_security::safe_remove_dir_all_within(&folder, &world_dir)?;
                    }
                }
            }

            let clean_file = launcher_security::validate_single_filename(entry.file_name.trim())?;
            let base_file = clean_file.strip_suffix(".disabled").unwrap_or(clean_file);
            let file_normal = launcher_security::safe_subpath(&folder, base_file)?;
            let file_disabled =
                launcher_security::safe_subpath(&folder, &format!("{base_file}.disabled"))?;

            if fs::symlink_metadata(&file_normal).is_ok() {
                launcher_security::safe_remove_file_within(&folder, &file_normal)?;
            }
            if fs::symlink_metadata(&file_disabled).is_ok() {
                launcher_security::safe_remove_file_within(&folder, &file_disabled)?;
            }
        }

        let updated_instance = self.instances.update_with(instance_id, |inst| {
            if let Some(pos) = inst.content.iter().position(|c| {
                c.provider == provider
                    && c.project_id == project_id
                    && (norm_world.is_none() || c.world_folder.as_deref() == norm_world)
            }) {
                inst.content.remove(pos);
            }
            Ok(())
        })?;

        Ok(updated_instance)
    }

    pub fn toggle(
        &self,
        instance_id: &str,
        provider: ContentProviderId,
        project_id: &str,
        enabled: bool,
    ) -> Result<Instance, LauncherErrorPayload> {
        validate_instance_id(instance_id)?;
        let inst_dir = launcher_security::safe_subpath(&self.paths.instances_dir, instance_id)?;
        let mc_dir = inst_dir.join("minecraft");

        let current = self.instances.get(instance_id)?;
        let Some(entry) = current
            .content
            .iter()
            .find(|c| c.provider == provider && c.project_id == project_id)
        else {
            return Ok(current);
        };
        if entry.content_type != ContentType::Mod {
            return Err(LauncherErrorPayload::invalid_input(
                "Hanya mod yang bisa dinonaktifkan.",
            ));
        }

        let clean_file = launcher_security::validate_single_filename(entry.file_name.trim())?;
        let base_file = clean_file.strip_suffix(".disabled").unwrap_or(clean_file);
        let mods_dir = mc_dir.join("mods");
        launcher_security::ensure_descendants_no_symlink(&self.paths.instances_dir, &mods_dir)?;
        let normal_path = launcher_security::safe_subpath(&mods_dir, base_file)?;
        let disabled_path =
            launcher_security::safe_subpath(&mods_dir, &format!("{base_file}.disabled"))?;

        let check_not_symlink = |p: &Path| -> Result<bool, LauncherErrorPayload> {
            match fs::symlink_metadata(p) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(LauncherErrorPayload::invalid_input(
                            "Symlink tidak diizinkan pada berkas mod.",
                        ));
                    }
                    Ok(true)
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(LauncherErrorPayload::file_system(format!(
                    "Gagal memeriksa berkas mod: {}",
                    e
                ))),
            }
        };

        let mut renamed_pair: Option<(PathBuf, PathBuf)> = None;
        if enabled {
            if check_not_symlink(&disabled_path)? {
                let _ = check_not_symlink(&normal_path)?;
                fs::rename(&disabled_path, &normal_path).map_err(|e| {
                    LauncherErrorPayload::file_system(format!("Gagal mengaktifkan mod: {}", e))
                })?;
                renamed_pair = Some((disabled_path, normal_path));
            }
        } else if check_not_symlink(&normal_path)? {
            let _ = check_not_symlink(&disabled_path)?;
            fs::rename(&normal_path, &disabled_path).map_err(|e| {
                LauncherErrorPayload::file_system(format!("Gagal menonaktifkan mod: {}", e))
            })?;
            renamed_pair = Some((normal_path, disabled_path));
        }

        match self.instances.update_with(instance_id, |inst| {
            if let Some(target) = inst
                .content
                .iter_mut()
                .find(|c| c.provider == provider && c.project_id == project_id)
            {
                target.disabled = Some(!enabled);
            }
            Ok(())
        }) {
            Ok(updated) => Ok(updated),
            Err(e) => {
                if let Some((src, dst)) = renamed_pair {
                    let _ = fs::rename(dst, src);
                }
                Err(e)
            }
        }
    }

    pub fn worlds(&self, instance_id: &str) -> Result<Vec<SavedWorld>, LauncherErrorPayload> {
        validate_instance_id(instance_id)?;
        let saves_dir = self
            .paths
            .instances_dir
            .join(instance_id)
            .join("minecraft")
            .join("saves");

        let mut worlds = Vec::new();
        if !saves_dir.exists() {
            return Ok(worlds);
        }
        launcher_security::ensure_descendants_no_symlink(&self.paths.instances_dir, &saves_dir)?;

        let entries = fs::read_dir(&saves_dir).map_err(|e| {
            LauncherErrorPayload::file_system(format!("Gagal membaca saves: {}", e))
        })?;

        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() && !ft.is_symlink() {
                let level_dat = entry.path().join("level.dat");
                if fs::symlink_metadata(&level_dat)
                    .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
                {
                    let folder_name = entry.file_name().to_string_lossy().to_string();
                    worlds.push(SavedWorld {
                        folder: folder_name.clone(),
                        name: folder_name,
                    });
                }
            }
        }

        Ok(worlds)
    }

    pub async fn check_updates(
        &self,
        instance_id: &str,
    ) -> Result<Vec<ContentUpdateInfo>, LauncherErrorPayload> {
        let instance = self.instances.get(instance_id)?;
        let instance_loader = match instance.loader.loader_type {
            launcher_types::LoaderType::Vanilla => None,
            l => Some(format!("{:?}", l).to_lowercase()),
        };

        use futures_util::stream::{self, StreamExt};

        let candidates: Vec<(ContentProviderId, String, String, ContentFilter)> = instance
            .content
            .iter()
            .filter(|entry| {
                let is_trackable = !matches!(
                    entry.content_type,
                    ContentType::Modpack | ContentType::World
                );
                is_trackable
                    && !entry.project_id.trim().is_empty()
                    && !entry.project_id.contains('/')
                    && !entry.project_id.contains('\\')
                    && entry.project_id != entry.version_id
            })
            .map(|entry| {
                let filter = ContentFilter {
                    minecraft_version: Some(instance.minecraft_version.clone()),
                    loader: match entry.content_type {
                        ContentType::Mod => instance_loader.clone(),
                        ContentType::Datapack => Some("datapack".to_string()),
                        ContentType::Resourcepack
                        | ContentType::Shader
                        | ContentType::Modpack
                        | ContentType::World => None,
                    },
                    featured: None,
                };
                (
                    entry.provider,
                    entry.project_id.clone(),
                    entry.version_id.clone(),
                    filter,
                )
            })
            .collect();

        let results: Vec<Option<ContentUpdateInfo>> = stream::iter(candidates)
            .map(
                |(provider, project_id, current_version_id, mut filter)| async move {
                    let mut versions = self
                        .versions(provider, &project_id, filter.clone())
                        .await
                        .ok()?;
                    if versions.is_empty() && filter.loader.as_deref() == Some("quilt") {
                        filter.loader = Some("fabric".to_string());
                        versions = self.versions(provider, &project_id, filter).await.ok()?;
                    }

                    let current_published = versions
                        .iter()
                        .find(|v| v.id == current_version_id)
                        .map(|v| v.published_at.as_str());

                    let downloadable = versions.iter().filter(|v| v.download_url.is_some());
                    let latest = downloadable
                        .clone()
                        .find(|v| v.version_type == "release")
                        .or_else(|| downloadable.clone().find(|v| v.version_type == "beta"))
                        .or_else(|| versions.iter().find(|v| v.download_url.is_some()))?;

                    if latest.id == current_version_id {
                        return None;
                    }
                    if let Some(cur_pub) = current_published {
                        if !latest.published_at.is_empty()
                            && !cur_pub.is_empty()
                            && !is_timestamp_newer(&latest.published_at, cur_pub)
                        {
                            return None;
                        }
                    }

                    Some(ContentUpdateInfo {
                        provider,
                        project_id,
                        current_version_id,
                        latest_version_id: latest.id.clone(),
                        latest_version_number: latest.version_number.clone(),
                        file_name: latest.file_name.clone(),
                    })
                },
            )
            .buffer_unordered(6)
            .collect()
            .await;

        let updates = results.into_iter().flatten().collect();

        Ok(updates)
    }

    pub async fn install_modpack<F>(
        &self,
        provider: ContentProviderId,
        version_id: &str,
        instance_name: Option<&str>,
        on_progress: F,
    ) -> Result<Instance, LauncherErrorPayload>
    where
        F: Fn(&str, u32, u32) + Send + Sync + Clone + 'static,
    {
        self.install_modpack_with_cancel(
            provider,
            version_id,
            instance_name,
            on_progress,
            Arc::new(AtomicBool::new(false)),
        )
        .await
    }

    pub async fn install_modpack_with_cancel<F>(
        &self,
        provider: ContentProviderId,
        version_id: &str,
        instance_name: Option<&str>,
        on_progress: F,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<Instance, LauncherErrorPayload>
    where
        F: Fn(&str, u32, u32) + Send + Sync + Clone + 'static,
    {
        self.install_modpack_with_options(
            provider,
            version_id,
            instance_name,
            crate::modpack::ModpackInstallOptions::default(),
            on_progress,
            cancel_flag,
        )
        .await
    }

    pub async fn install_modpack_with_options<F>(
        &self,
        provider: ContentProviderId,
        version_id: &str,
        instance_name: Option<&str>,
        options: crate::modpack::ModpackInstallOptions,
        on_progress: F,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<Instance, LauncherErrorPayload>
    where
        F: Fn(&str, u32, u32) + Send + Sync + Clone + 'static,
    {
        let cf_key = self.curseforge_api_key();
        let api_base = self.curseforge_api_base();
        crate::modpack::install_modpack_with_cancel_and_options(
            &self.paths,
            &self.http,
            &self.downloader,
            &self.instances,
            provider,
            version_id,
            instance_name,
            &cf_key,
            &api_base,
            options,
            on_progress,
            cancel_flag,
        )
        .await
    }
}

fn is_timestamp_newer(candidate: &str, baseline: &str) -> bool {
    fn normalize_utc(ts: &str) -> Option<(String, String)> {
        let trimmed = ts.trim();
        let core = trimmed
            .strip_suffix('Z')
            .or_else(|| trimmed.strip_suffix("+00:00"))?;
        let (sec, frac) = match core.split_once('.') {
            Some((s, f)) => (s, f),
            None => (core, ""),
        };
        let frac_padded = format!("{:0<9}", &frac[..frac.len().min(9)]);
        Some((sec.to_string(), frac_padded))
    }

    match (normalize_utc(candidate), normalize_utc(baseline)) {
        (Some(c), Some(b)) => c > b,
        _ => candidate > baseline,
    }
}

fn check_install_cancelled(cancel_flag: &AtomicBool) -> Result<(), LauncherErrorPayload> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(LauncherErrorPayload::new(
            ErrorCode::Cancelled,
            "Instalasi dibatalkan oleh pengguna.",
        ));
    }
    Ok(())
}

fn map_cancel_err(cancel_flag: &AtomicBool, err: LauncherErrorPayload) -> LauncherErrorPayload {
    if cancel_flag.load(Ordering::Relaxed) {
        LauncherErrorPayload::new(ErrorCode::Cancelled, "Instalasi dibatalkan oleh pengguna.")
    } else {
        err
    }
}

fn find_world_root(extract_dir: &Path) -> Option<PathBuf> {
    if extract_dir.join("level.dat").is_file() {
        return Some(extract_dir.to_path_buf());
    }

    let entries = fs::read_dir(extract_dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            if name.to_str() == Some("__MACOSX") {
                continue;
            }
            if path.join("level.dat").is_file() {
                return Some(path);
            }
            subdirs.push(path);
        }
    }

    if subdirs.len() == 1 {
        if let Ok(nested) = fs::read_dir(&subdirs[0]) {
            for entry in nested.flatten() {
                let path = entry.path();
                if path.is_dir() && path.join("level.dat").is_file() {
                    return Some(path);
                }
            }
        }
    }

    None
}

fn move_dir_contents_or_rename(src: &Path, dst: &Path) -> Result<(), LauncherErrorPayload> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }

    copy_dir_recursive(src, dst).map_err(|e| {
        LauncherErrorPayload::file_system(format!("Gagal memindahkan folder world: {}", e))
    })
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(dst) {
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Symlink tidak diizinkan pada tujuan salin konten",
            ));
        }
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Symlink tidak diizinkan dalam direktori konten",
            ));
        }
        let name = entry.file_name();
        let name_str = name.to_str().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Nama berkas bukan UTF-8 yang valid",
            )
        })?;
        launcher_security::validate_single_filename(name_str)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.message))?;
        let src_path = entry.path();
        let dst_path = dst.join(name_str);
        if ft.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if ft.is_file() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn content_entry_icon_key(entry: &InstanceContentEntry) -> String {
    let provider = match entry.provider {
        ContentProviderId::Modrinth => "modrinth",
        ContentProviderId::Curseforge => "curseforge",
    };
    format!("{}:{}:{}", provider, entry.project_id, entry.file_name)
}

fn is_valid_modrinth_project_id(pid: &str) -> bool {
    if pid.is_empty() || launcher_security::validate_safe_single_component(pid).is_err() {
        return false;
    }
    let lower = pid.to_ascii_lowercase();
    !pid.contains('.')
        && !lower.ends_with(".jar")
        && !lower.ends_with(".zip")
        && !lower.ends_with(".disabled")
}

fn resolve_entry_disk_path(mc_dir: &Path, entry: &InstanceContentEntry) -> Option<PathBuf> {
    let folder =
        ContentService::content_folder(mc_dir, entry.content_type, entry.world_folder.as_deref())
            .ok()?;
    let clean = launcher_security::validate_single_filename(entry.file_name.trim()).ok()?;
    let mut candidates = vec![clean.to_string()];
    if clean.ends_with(".disabled") {
        candidates.push(clean.trim_end_matches(".disabled").to_string());
    } else {
        candidates.push(format!("{clean}.disabled"));
    }
    for name in candidates {
        let Ok(path) = launcher_security::safe_subpath(&folder, &name) else {
            continue;
        };
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
            return Some(path);
        }
    }
    None
}

fn compute_file_sha1_hex(path: &Path) -> Option<String> {
    use sha1::{Digest, Sha1};
    use std::io::Read;

    let mut file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() > 128 * 1024 * 1024 {
        return None;
    }
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Some(hex::encode(hasher.finalize()))
}

fn extract_archive_icon_data_url(path: &Path) -> Option<String> {
    use std::io::Read;

    const MAX_ICON_BYTES: u64 = 512 * 1024;
    let file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() > 64 * 1024 * 1024 {
        return None;
    }
    let mut archive = zip::ZipArchive::new(file).ok()?;

    let mut candidate_paths = Vec::<String>::new();
    if let Some(text) = read_zip_small_text(&mut archive, "fabric.mod.json") {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
            match json.get("icon") {
                Some(serde_json::Value::String(s)) => candidate_paths.push(s.clone()),
                Some(serde_json::Value::Object(map)) => {
                    let mut pairs: Vec<(u32, &str)> = map
                        .iter()
                        .filter_map(|(k, v)| Some((k.parse::<u32>().unwrap_or(0), v.as_str()?)))
                        .collect();
                    pairs.sort_by_key(|a| std::cmp::Reverse(a.0));
                    for (_, p) in pairs {
                        candidate_paths.push(p.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(text) = read_zip_small_text(&mut archive, "quilt.mod.json") {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(s) = json
                .pointer("/quilt_loader/metadata/icon")
                .and_then(|v| v.as_str())
            {
                candidate_paths.push(s.to_string());
            }
        }
    }
    for toml_name in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        if let Some(text) = read_zip_small_text(&mut archive, toml_name) {
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("logoFile") {
                    if let Some((_, val)) = rest.split_once('=') {
                        let cleaned = val
                            .split('#')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_matches('"')
                            .trim_matches('\'');
                        if !cleaned.is_empty() {
                            candidate_paths.push(cleaned.to_string());
                        }
                    }
                }
            }
        }
    }
    candidate_paths.extend([
        "pack.png".to_string(),
        "icon.png".to_string(),
        "logo.png".to_string(),
    ]);

    for raw_name in candidate_paths {
        let entry_name = raw_name
            .trim()
            .trim_start_matches("./")
            .trim_start_matches('/');
        if entry_name.is_empty() || entry_name.contains("..") {
            continue;
        }
        let Ok(mut zf) = archive.by_name(entry_name) else {
            continue;
        };
        if zf.is_dir() || zf.size() == 0 || zf.size() > MAX_ICON_BYTES {
            continue;
        }
        let mut bytes = Vec::with_capacity(zf.size() as usize);
        if (&mut zf)
            .take(MAX_ICON_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
        {
            continue;
        }
        if bytes.len() > MAX_ICON_BYTES as usize {
            continue;
        }
        let Some(mime) = detect_image_mime(&bytes) else {
            continue;
        };
        return Some(format!(
            "data:{mime};base64,{}",
            launcher_security::encode_base64(&bytes)
        ));
    }
    None
}

fn read_zip_small_text(archive: &mut zip::ZipArchive<fs::File>, name: &str) -> Option<String> {
    use std::io::Read;

    let mut entry = archive.by_name(name).ok()?;
    if entry.is_dir() || entry.size() > 256 * 1024 {
        return None;
    }
    let mut text = String::new();
    (&mut entry)
        .take(256 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;
    use launcher_platform::SecretStore;
    use launcher_types::{CreateInstanceRequest, LoaderSpec, LoaderType};
    use std::io::Write;

    #[test]
    fn test_extract_archive_icon_from_fabric_mod_and_resourcepack() {
        let tmp = tempfile::tempdir().unwrap();
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";

        let mod_path = tmp.path().join("demo.jar");
        {
            let f = fs::File::create(&mod_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("fabric.mod.json", opts).unwrap();
            zw.write_all(br#"{"id":"demo","icon":"assets/demo/icon.png"}"#)
                .unwrap();
            zw.start_file("assets/demo/icon.png", opts).unwrap();
            zw.write_all(png).unwrap();
            zw.finish().unwrap();
        }
        let mod_url = extract_archive_icon_data_url(&mod_path).unwrap();
        assert!(mod_url.starts_with("data:image/png;base64,"));

        let pack_path = tmp.path().join("pack.zip");
        {
            let f = fs::File::create(&pack_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("pack.png", opts).unwrap();
            zw.write_all(png).unwrap();
            zw.finish().unwrap();
        }
        let pack_url = extract_archive_icon_data_url(&pack_path).unwrap();
        assert_eq!(pack_url, mod_url);
    }

    #[tokio::test]
    async fn test_resolve_instance_icons_uses_sha1_fallback_and_batch_projects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("POST /version_files") {
                    r#"{"0123456789abcdef0123456789abcdef01234567":{"project_id":"AbCd1234"}}"#
                } else {
                    r#"[{"id":"AbCd1234","slug":"demo-mod","icon_url":"https://cdn.modrinth.com/data/AbCd1234/icon.png"}]"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                socket.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let instances = InstancesStore::new(paths.clone());
        let downloader = DownloadManager::new(2);
        let secrets = SecretStore::new(paths.secrets_file.clone());
        let service = ContentService::with_http_client(
            paths.clone(),
            HttpClient::new_loopback_test(),
            downloader,
            instances.clone(),
            secrets,
        );

        let mut inst = instances
            .create(CreateInstanceRequest {
                name: "FO Test".to_string(),
                minecraft_version: "1.21.4".to_string(),
                loader: LoaderSpec {
                    loader_type: LoaderType::Fabric,
                    version: Some("0.16.0".to_string()),
                },
            })
            .unwrap();
        inst.content.push(InstanceContentEntry {
            provider: ContentProviderId::Modrinth,
            project_id: "mods/BetterGrassify.jar".to_string(),
            version_id: "mods/BetterGrassify.jar".to_string(),
            content_type: ContentType::Mod,
            file_name: "BetterGrassify.jar".to_string(),
            sha1: "0123456789abcdef0123456789abcdef01234567".to_string(),
            world_folder: None,
            disabled: Some(false),
        });
        let inst_id = inst.id.clone();
        instances.update(inst).unwrap();

        let icons = service
            .resolve_instance_icons_with_bases(&inst_id, &base_url, &base_url)
            .await
            .unwrap();
        server.await.unwrap();

        assert_eq!(
            icons.get("modrinth:mods/BetterGrassify.jar:BetterGrassify.jar"),
            Some(&"https://cdn.modrinth.com/data/AbCd1234/icon.png".to_string())
        );
    }
}
