use crate::state::AppState;
use launcher_types::{Instance, LauncherErrorPayload};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};
use tauri::Emitter;
use tauri_plugin_opener::OpenerExt;

const DEFAULT_OLDER_THAN_DAYS: u64 = 7;
const PARTIAL_MIN_AGE: Duration = Duration::from_secs(3600);
const MAX_ENTRIES_PER_CATEGORY: usize = 50;
const WEBVIEW_PENDING_MARKER: &str = ".cleaner_webview_pending";
const WEBVIEW_IDENTIFIER: &str = "com.mclauncher.desktop";

/// Waktu proses launcher mulai berjalan. Cache WebView2 yang lebih baru dari
/// ini dibuat oleh sesi yang sedang berjalan, jadi bukan sampah.
static PROCESS_START: OnceLock<SystemTime> = OnceLock::new();

fn process_start() -> SystemTime {
    *PROCESS_START.get_or_init(SystemTime::now)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanerEntry {
    pub label: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanerCategory {
    pub id: String,
    pub risk: String,
    pub bytes: u64,
    pub files: usize,
    pub entries: Vec<CleanerEntry>,
    pub requires_idle: bool,
    pub applies_on_restart: bool,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageItem {
    pub id: String,
    pub bytes: u64,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageOverview {
    pub total_bytes: u64,
    pub total_files: usize,
    pub items: Vec<StorageItem>,
}

#[derive(Debug, Clone)]
struct Target {
    path: PathBuf,
    base: PathBuf,
    label: String,
    files: usize,
    bytes: u64,
}

#[derive(Debug, Clone)]
struct Scanned {
    id: &'static str,
    risk: &'static str,
    targets: Vec<Target>,
    applies_on_restart: bool,
    disabled_reason: Option<String>,
}

fn requires_idle(id: &str) -> bool {
    !matches!(
        id,
        "temp_cache"
            | "partial_downloads"
            | "exports"
            | "launcher_logs"
            | "orphan_skins"
            | "webview_cache"
    )
}

fn measure(path: &Path) -> (usize, u64) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, 0);
    };
    let ft = meta.file_type();
    if ft.is_symlink() {
        return (0, 0);
    }
    if ft.is_file() {
        return (1, meta.len());
    }
    let mut files = 0;
    let mut bytes = 0;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let (f, b) = measure(&entry.path());
            files += f;
            bytes += b;
        }
    }
    (files, bytes)
}

/// Sama seperti [`measure`], tetapi hanya menghitung berkas yang terakhir
/// ditulis sebelum `cutoff`. Dipakai untuk cache WebView2 agar cache yang baru
/// dibuat sesi berjalan tidak ikut dilaporkan sebagai sampah.
fn measure_before(path: &Path, cutoff: SystemTime) -> (usize, u64) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, 0);
    };
    let ft = meta.file_type();
    if ft.is_symlink() {
        return (0, 0);
    }
    if ft.is_file() {
        let is_old = meta.modified().map(|m| m < cutoff).unwrap_or(false);
        return if is_old { (1, meta.len()) } else { (0, 0) };
    }
    let mut files = 0;
    let mut bytes = 0;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let (f, b) = measure_before(&entry.path(), cutoff);
            files += f;
            bytes += b;
        }
    }
    (files, bytes)
}

fn rel_label(base: &Path, path: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn make_target(root: &Path, path: &Path) -> Target {
    let (files, bytes) = measure(path);
    Target {
        path: path.to_path_buf(),
        base: root.to_path_buf(),
        label: rel_label(root, path),
        files,
        bytes,
    }
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_dir() && !m.file_type().is_symlink())
        .unwrap_or(false)
}

fn child_paths(dir: &Path) -> Vec<PathBuf> {
    if !is_real_dir(dir) {
        return Vec::new();
    }
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn children_targets(root: &Path, dir: &Path) -> Vec<Target> {
    child_paths(dir)
        .iter()
        .map(|p| make_target(root, p))
        .collect()
}

fn is_older_than(meta: &Metadata, age: Duration) -> bool {
    meta.modified()
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .map(|d| d >= age)
        .unwrap_or(false)
}

fn instance_dirs(paths: &launcher_platform::DataPaths) -> Vec<PathBuf> {
    child_paths(&paths.instances_dir)
        .into_iter()
        .filter(|p| is_real_dir(p))
        .collect()
}

fn is_partial_name(name: &str) -> bool {
    name.contains(".tmp-")
}

fn collect_partials(
    root: &Path,
    dir: &Path,
    recursive: bool,
    skip_dirs: &[&Path],
    out: &mut Vec<Target>,
) {
    for path in child_paths(dir) {
        if skip_dirs.contains(&path.as_path()) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let ft = meta.file_type();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if recursive {
                collect_partials(root, &path, true, skip_dirs, out);
            }
        } else if ft.is_file() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if is_partial_name(&name) && is_older_than(&meta, PARTIAL_MIN_AGE) {
                out.push(Target {
                    path: path.clone(),
                    base: root.to_path_buf(),
                    label: rel_label(root, &path),
                    files: 1,
                    bytes: meta.len(),
                });
            }
        }
    }
}

fn collect_aged_children(root: &Path, dir: &Path, age: Duration, out: &mut Vec<Target>) {
    for path in child_paths(dir) {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if is_older_than(&meta, age) {
            out.push(make_target(root, &path));
        }
    }
}

pub(crate) fn webview_cache_dirs(webview_root: &Path) -> Vec<PathBuf> {
    vec![
        webview_root.join("Default").join("Cache"),
        webview_root.join("Default").join("Code Cache"),
        webview_root.join("Default").join("GPUCache"),
        webview_root
            .join("Default")
            .join("Service Worker")
            .join("CacheStorage"),
        webview_root.join("GPUPersistentCache"),
        webview_root.join("ShaderCache"),
    ]
}

fn webview_root() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join(WEBVIEW_IDENTIFIER).join("EBWebView"))
}

/// Deletes WebView2 cache folders that are locked while the webview runs.
/// Called at process start, before any webview exists. The pending marker is
/// only removed once every folder is gone, so a locked file (for example from
/// an orphaned WebView2 process) is retried on the next launch.
pub fn apply_pending_webview_cleanup(data_root: &Path) {
    // Catat awal sesi sebelum WebView2 dibuat, agar cache yang ditulis sesi ini
    // tidak dianggap sampah oleh pemindaian berikutnya.
    let _ = process_start();
    let marker = data_root.join(WEBVIEW_PENDING_MARKER);
    if std::fs::symlink_metadata(&marker).is_err() {
        return;
    }
    let mut failed: Vec<(PathBuf, std::io::Error)> = Vec::new();
    if let Some(root) = webview_root() {
        if is_real_dir(&root) {
            for dir in webview_cache_dirs(&root) {
                if !is_real_dir(&dir) {
                    continue;
                }
                if let Err(err) = std::fs::remove_dir_all(&dir) {
                    failed.push((dir, err));
                }
            }
        }
    }
    if failed.is_empty() {
        let _ = std::fs::remove_file(&marker);
        return;
    }
    for (dir, err) in &failed {
        tracing::warn!(
            "Gagal menghapus cache WebView2 saat startup ({}): {}",
            dir.display(),
            err
        );
    }
}

#[derive(Default)]
struct Refs {
    libs: HashSet<String>,
    asset_ids: HashSet<String>,
    components: HashSet<String>,
    has_vanilla_without_component: bool,
}

fn read_json(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn collect_refs(json: &Value, refs: &mut Refs) {
    if let Some(libs) = json.get("libraries").and_then(Value::as_array) {
        for lib in libs {
            if let Some(p) = lib
                .pointer("/downloads/artifact/path")
                .and_then(Value::as_str)
            {
                refs.libs.insert(p.replace('\\', "/"));
            }
            if let Some(classifiers) = lib
                .pointer("/downloads/classifiers")
                .and_then(Value::as_object)
            {
                for c in classifiers.values() {
                    if let Some(p) = c.get("path").and_then(Value::as_str) {
                        refs.libs.insert(p.replace('\\', "/"));
                    }
                }
            }
            if let Some(name) = lib.get("name").and_then(Value::as_str) {
                refs.libs
                    .insert(launcher_version::VersionService::maven_to_path(name));
            }
        }
    }
    if let Some(id) = json.pointer("/assetIndex/id").and_then(Value::as_str) {
        refs.asset_ids.insert(id.to_string());
    }
    if let Some(id) = json.get("assets").and_then(Value::as_str) {
        refs.asset_ids.insert(id.to_string());
    }
    if let Some(c) = json
        .pointer("/javaVersion/component")
        .and_then(Value::as_str)
    {
        refs.components.insert(c.to_string());
    }
}

struct VersionDir {
    name: String,
    dir: PathBuf,
    json: Option<Value>,
}

fn version_is_kept(v: &VersionDir, instances: &[Instance]) -> bool {
    let name_lc = v.name.to_ascii_lowercase();
    let inherits = v
        .json
        .as_ref()
        .and_then(|j| j.get("inheritsFrom"))
        .and_then(Value::as_str)
        .map(str::to_string);
    instances.iter().any(|inst| {
        let mc = inst.minecraft_version.as_str();
        if v.name == mc {
            return true;
        }
        let mc_match = inherits.as_deref() == Some(mc) || v.name.contains(mc);
        if !mc_match {
            return false;
        }
        use launcher_types::LoaderType;
        let type_match = match inst.loader.loader_type {
            LoaderType::Vanilla => false,
            LoaderType::Fabric => name_lc.starts_with("fabric-loader-"),
            LoaderType::Quilt => name_lc.starts_with("quilt-loader-"),
            LoaderType::Neoforge => name_lc.contains("neoforge"),
            LoaderType::Forge => name_lc.contains("forge") && !name_lc.contains("neoforge"),
        };
        if !type_match {
            return false;
        }
        match inst.loader.version.as_deref() {
            Some(ver) if !ver.trim().is_empty() => v.name.contains(ver),
            _ => true,
        }
    })
}

fn scan_orphans(paths: &launcher_platform::DataPaths, instances: &[Instance]) -> Vec<Scanned> {
    let root = &paths.root;
    let make = |id: &'static str, targets: Vec<Target>, reason: Option<String>| Scanned {
        id,
        risk: "review",
        targets,
        applies_on_restart: false,
        disabled_reason: reason,
    };
    let ids = [
        "orphan_versions",
        "orphan_libraries",
        "orphan_assets",
        "orphan_runtimes",
    ];

    let mut versions: Vec<VersionDir> = Vec::new();
    for dir in child_paths(&paths.versions_dir) {
        if !is_real_dir(&dir) {
            continue;
        }
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let json = read_json(&dir.join(format!("{name}.json")));
        versions.push(VersionDir { name, dir, json });
    }

    let mut kept: HashSet<String> = versions
        .iter()
        .filter(|v| version_is_kept(v, instances))
        .map(|v| v.name.clone())
        .collect();
    loop {
        let parents: Vec<String> = versions
            .iter()
            .filter(|v| kept.contains(&v.name))
            .filter_map(|v| {
                v.json
                    .as_ref()
                    .and_then(|j| j.get("inheritsFrom"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .filter(|parent| !kept.contains(parent))
            .collect();
        if parents.is_empty() {
            break;
        }
        kept.extend(parents);
    }

    let unreadable_kept = versions
        .iter()
        .any(|v| kept.contains(&v.name) && v.json.is_none());
    if unreadable_kept {
        let reason =
            "Metadata versi yang dipakai tidak bisa dibaca; analisis dihentikan demi keamanan.";
        return ids
            .iter()
            .map(|id| make(id, Vec::new(), Some(reason.to_string())))
            .collect();
    }

    let mut keep_refs = Refs::default();
    let mut orphan_refs = Refs::default();
    let mut orphan_versions = Vec::new();
    for v in &versions {
        if kept.contains(&v.name) {
            if let Some(j) = &v.json {
                collect_refs(j, &mut keep_refs);
                if j.get("inheritsFrom").is_none() && j.pointer("/javaVersion/component").is_none()
                {
                    keep_refs.has_vanilla_without_component = true;
                }
            }
        } else {
            if let Some(j) = &v.json {
                collect_refs(j, &mut orphan_refs);
            }
            orphan_versions.push(make_target(root, &v.dir));
        }
    }

    // Libraries: only files listed by orphan versions and by no kept version.
    let lib_targets: Vec<Target> = orphan_refs
        .libs
        .difference(&keep_refs.libs)
        .filter_map(|rel| {
            let p = launcher_security::safe_subpath(&paths.libraries_dir, rel).ok()?;
            let meta = std::fs::symlink_metadata(&p).ok()?;
            meta.file_type().is_file().then(|| make_target(root, &p))
        })
        .collect();

    // Assets: orphan indexes plus objects not referenced by any kept index.
    let indexes_dir = paths.assets_dir.join("indexes");
    let objects_dir = paths.assets_dir.join("objects");
    let mut asset_reason = None;
    let mut keep_hashes: HashSet<String> = HashSet::new();
    for id in &keep_refs.asset_ids {
        match read_json(&indexes_dir.join(format!("{id}.json"))) {
            Some(idx) => {
                if let Some(objs) = idx.get("objects").and_then(Value::as_object) {
                    for o in objs.values() {
                        if let Some(h) = o.get("hash").and_then(Value::as_str) {
                            keep_hashes.insert(h.to_string());
                        }
                    }
                }
            }
            None => {
                asset_reason = Some(
                    "Index asset milik versi yang dipakai tidak ditemukan; analisis dihentikan demi keamanan."
                        .to_string(),
                );
            }
        }
    }
    let mut asset_targets = Vec::new();
    if asset_reason.is_none() {
        let mut seen: HashSet<String> = HashSet::new();
        for id in orphan_refs.asset_ids.difference(&keep_refs.asset_ids) {
            let index_path = indexes_dir.join(format!("{id}.json"));
            if let Some(idx) = read_json(&index_path) {
                if let Some(objs) = idx.get("objects").and_then(Value::as_object) {
                    for o in objs.values() {
                        let Some(h) = o.get("hash").and_then(Value::as_str) else {
                            continue;
                        };
                        if h.len() < 2
                            || !h.chars().all(|c| c.is_ascii_hexdigit())
                            || keep_hashes.contains(h)
                            || !seen.insert(h.to_string())
                        {
                            continue;
                        }
                        let obj = objects_dir.join(&h[..2]).join(h);
                        if std::fs::symlink_metadata(&obj)
                            .map(|m| m.file_type().is_file())
                            .unwrap_or(false)
                        {
                            asset_targets.push(make_target(root, &obj));
                        }
                    }
                }
                asset_targets.push(make_target(root, &index_path));
            }
        }
    }

    // Runtimes: components not needed by any kept version or custom Java path.
    let mut runtime_reason = None;
    if keep_refs.components.is_empty() || keep_refs.has_vanilla_without_component {
        runtime_reason = Some(
            "Komponen Java yang dibutuhkan tidak bisa ditentukan; analisis dihentikan demi keamanan."
                .to_string(),
        );
    }
    let mut runtime_targets = Vec::new();
    if runtime_reason.is_none() {
        let custom_paths: Vec<PathBuf> = instances
            .iter()
            .filter_map(|i| i.java.path.as_deref().map(PathBuf::from))
            .collect();
        for platform_dir in child_paths(&paths.runtimes_dir) {
            for comp_dir in child_paths(&platform_dir) {
                if !is_real_dir(&comp_dir) {
                    continue;
                }
                let comp = comp_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let used_by_custom = custom_paths.iter().any(|p| p.starts_with(&comp_dir));
                if !keep_refs.components.contains(&comp) && !used_by_custom {
                    runtime_targets.push(make_target(root, &comp_dir));
                }
            }
        }
    }

    vec![
        make("orphan_versions", orphan_versions, None),
        make("orphan_libraries", lib_targets, None),
        make("orphan_assets", asset_targets, asset_reason),
        make("orphan_runtimes", runtime_targets, runtime_reason),
    ]
}

fn scan_all(
    paths: &launcher_platform::DataPaths,
    instances: &[Instance],
    account_ids: &HashSet<String>,
    older_than_days: u64,
) -> Vec<Scanned> {
    let root = &paths.root;
    let age = Duration::from_secs(older_than_days.saturating_mul(86_400));
    let safe = |id: &'static str, targets: Vec<Target>| Scanned {
        id,
        risk: "safe",
        targets,
        applies_on_restart: false,
        disabled_reason: None,
    };
    let review = |id: &'static str, targets: Vec<Target>| Scanned {
        id,
        risk: "review",
        targets,
        applies_on_restart: false,
        disabled_reason: None,
    };

    let mut out = Vec::new();

    let mut temp_cache = children_targets(root, &root.join("temp"));
    temp_cache.extend(children_targets(root, &paths.cache_dir));
    temp_cache.extend(children_targets(root, &paths.trash_dir));
    out.push(safe("temp_cache", temp_cache));

    let mut partials = Vec::new();
    let temp_dir = root.join("temp");
    let exports_dir = root.join("exports");
    let mc_skin_cache_dir = paths.assets_dir.join("skins");
    let skip_partial_dirs: [&Path; 6] = [
        paths.instances_dir.as_path(),
        temp_dir.as_path(),
        paths.cache_dir.as_path(),
        paths.trash_dir.as_path(),
        exports_dir.as_path(),
        mc_skin_cache_dir.as_path(),
    ];
    for entry in child_paths(root) {
        if skip_partial_dirs.contains(&entry.as_path()) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&entry) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.file_type().is_dir() {
            collect_partials(root, &entry, true, &skip_partial_dirs, &mut partials);
        }
    }
    collect_partials(root, root, false, &skip_partial_dirs, &mut partials);
    for inst in instance_dirs(paths) {
        collect_partials(root, &inst, false, &skip_partial_dirs, &mut partials);
        collect_partials(
            root,
            &inst.join("minecraft"),
            false,
            &skip_partial_dirs,
            &mut partials,
        );
    }
    out.push(safe("partial_downloads", partials));

    out.push(safe(
        "mc_skin_cache",
        children_targets(root, &paths.assets_dir.join("skins")),
    ));

    let mut natives = Vec::new();
    for inst in instance_dirs(paths) {
        for child in child_paths(&inst) {
            let name = child
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if is_real_dir(&child) && (name == "natives" || name.starts_with("natives-")) {
                natives.push(make_target(root, &child));
            }
        }
    }
    out.push(safe("stale_natives", natives));

    let mut webview = Scanned {
        id: "webview_cache",
        risk: "safe",
        targets: Vec::new(),
        applies_on_restart: true,
        disabled_reason: None,
    };
    if let Some(wv) = webview_root() {
        let cutoff = process_start();
        for dir in webview_cache_dirs(&wv) {
            if is_real_dir(&dir) {
                let (files, bytes) = measure_before(&dir, cutoff);
                if files == 0 && bytes == 0 {
                    continue;
                }
                webview.targets.push(Target {
                    path: dir.clone(),
                    base: wv.clone(),
                    label: format!("EBWebView/{}", rel_label(&wv, &dir)),
                    files,
                    bytes,
                });
            }
        }
    }
    out.push(webview);

    out.push(safe(
        "exports",
        children_targets(root, &root.join("exports")),
    ));

    let launcher_logs: Vec<Target> = child_paths(&paths.logs_dir)
        .into_iter()
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().ends_with(".prev.log"))
                .unwrap_or(false)
        })
        .map(|p| make_target(root, &p))
        .collect();
    out.push(safe("launcher_logs", launcher_logs));

    let mut inst_logs = Vec::new();
    let mut crashes = Vec::new();
    let mut loader_cache = Vec::new();
    for inst in instance_dirs(paths) {
        let mc = inst.join("minecraft");
        collect_aged_children(root, &mc.join("logs"), age, &mut inst_logs);
        for child in child_paths(&mc) {
            let name = child
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.starts_with("hs_err_pid") && name.ends_with(".log") {
                if let Ok(meta) = std::fs::symlink_metadata(&child) {
                    if meta.file_type().is_file() && is_older_than(&meta, age) {
                        inst_logs.push(make_target(root, &child));
                    }
                }
            }
        }
        collect_aged_children(root, &mc.join("crash-reports"), age, &mut crashes);
        for sub in ["processedMods", "remappedJars"] {
            let dir = mc.join(".fabric").join(sub);
            if is_real_dir(&dir) {
                loader_cache.push(make_target(root, &dir));
            }
        }
    }
    out.push(review("instance_logs", inst_logs));
    out.push(review("crash_reports", crashes));
    out.push(review("loader_cache", loader_cache));

    let skins_dir = root.join("skins");
    let orphan_skins: Vec<Target> = child_paths(&skins_dir)
        .into_iter()
        .filter(|p| {
            let Ok(meta) = std::fs::symlink_metadata(p) else {
                return false;
            };
            if !meta.file_type().is_file() {
                return false;
            }
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let Some(stem) = name.strip_suffix(".png") else {
                return false;
            };
            let id = stem.strip_suffix("_cape").unwrap_or(stem);
            !id.is_empty() && !id.starts_with('.') && !account_ids.contains(id)
        })
        .map(|p| make_target(root, &p))
        .collect();
    out.push(review("orphan_skins", orphan_skins));

    out.extend(scan_orphans(paths, instances));
    out
}

fn to_category(s: &Scanned) -> CleanerCategory {
    let mut sorted: Vec<&Target> = s.targets.iter().collect();
    sorted.sort_by_key(|t| std::cmp::Reverse(t.bytes));
    CleanerCategory {
        id: s.id.to_string(),
        risk: s.risk.to_string(),
        bytes: s.targets.iter().map(|t| t.bytes).sum(),
        files: s.targets.iter().map(|t| t.files).sum(),
        entries: sorted
            .into_iter()
            .take(MAX_ENTRIES_PER_CATEGORY)
            .map(|t| CleanerEntry {
                label: t.label.clone(),
                bytes: t.bytes,
            })
            .collect(),
        requires_idle: requires_idle(s.id),
        applies_on_restart: s.applies_on_restart,
        disabled_reason: s.disabled_reason.clone(),
    }
}

fn remove_target(t: &Target) -> Result<bool, LauncherErrorPayload> {
    let meta = match std::fs::symlink_metadata(&t.path) {
        Ok(m) => m,
        Err(_) => return Ok(false),
    };
    let ft = meta.file_type();
    if ft.is_symlink() {
        std::fs::remove_dir(&t.path)
            .or_else(|_| std::fs::remove_file(&t.path))
            .map_err(|e| LauncherErrorPayload::file_system(format!("{}: {}", t.label, e)))?;
        Ok(true)
    } else if ft.is_dir() {
        launcher_security::safe_remove_dir_all_within(&t.base, &t.path)?;
        Ok(true)
    } else {
        launcher_security::safe_remove_file_within(&t.base, &t.path)?;
        Ok(true)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct RunSummary {
    removed_files: usize,
    freed_bytes: u64,
    scheduled_files: usize,
    scheduled_bytes: u64,
    warnings: Vec<String>,
}

fn run_cleanup(
    paths: &launcher_platform::DataPaths,
    instances: &[Instance],
    account_ids: &HashSet<String>,
    ids: &[String],
    older_than_days: u64,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<RunSummary, LauncherErrorPayload> {
    let scanned = scan_all(paths, instances, account_ids, older_than_days);
    let known: HashSet<&str> = scanned.iter().map(|s| s.id).collect();
    for id in ids {
        if !known.contains(id.as_str()) {
            return Err(LauncherErrorPayload::invalid_input(format!(
                "Kategori pembersihan tidak dikenal: {id}"
            )));
        }
    }
    let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut summary = RunSummary::default();
    for cat in scanned.iter().filter(|s| selected.contains(s.id)) {
        if cat.disabled_reason.is_some() {
            continue;
        }
        if cat.applies_on_restart {
            let marker = paths.root.join(WEBVIEW_PENDING_MARKER);
            if let Err(e) = launcher_security::ensure_secure_dir(&paths.root, true).and_then(|_| {
                launcher_security::ensure_descendants_no_symlink(&paths.root, &marker)?;
                std::fs::write(&marker, b"1").map_err(|err| {
                    LauncherErrorPayload::file_system(format!(
                        "webview_cache: gagal menjadwalkan ({err})"
                    ))
                })
            }) {
                summary.warnings.push(e.message);
            } else {
                summary.scheduled_files += cat.targets.iter().map(|t| t.files).sum::<usize>();
                summary.scheduled_bytes += cat.targets.iter().map(|t| t.bytes).sum::<u64>();
            }
            continue;
        }
        for t in &cat.targets {
            if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(summary);
            }
            match remove_target(t) {
                Ok(true) => {
                    summary.removed_files += t.files;
                    summary.freed_bytes += t.bytes;
                }
                Ok(false) => {}
                Err(e) => summary.warnings.push(format!("{}: {}", t.label, e.message)),
            }
        }
    }
    Ok(summary)
}

fn storage_overview_for(paths: &launcher_platform::DataPaths) -> StorageOverview {
    let root = &paths.root;
    let named: Vec<(&str, PathBuf)> = vec![
        ("instances", paths.instances_dir.clone()),
        ("assets", paths.assets_dir.clone()),
        ("libraries", paths.libraries_dir.clone()),
        ("runtimes", paths.runtimes_dir.clone()),
        ("versions", paths.versions_dir.clone()),
        ("cache", paths.cache_dir.clone()),
        ("temp", root.join("temp")),
        ("logs", paths.logs_dir.clone()),
        ("skins", root.join("skins")),
        ("exports", root.join("exports")),
    ];
    let mut items: Vec<StorageItem> = named
        .iter()
        .map(|(id, p)| {
            let (files, bytes) = measure(p);
            StorageItem {
                id: (*id).to_string(),
                bytes,
                files,
            }
        })
        .collect();
    let temp_dir = root.join("temp");
    let skins_dir = root.join("skins");
    let exports_dir = root.join("exports");
    let known_root_paths: [&Path; 7] = [
        paths.shared_dir.as_path(),
        paths.instances_dir.as_path(),
        paths.cache_dir.as_path(),
        paths.logs_dir.as_path(),
        temp_dir.as_path(),
        skins_dir.as_path(),
        exports_dir.as_path(),
    ];
    let known_shared_paths: [&Path; 4] = [
        paths.assets_dir.as_path(),
        paths.libraries_dir.as_path(),
        paths.runtimes_dir.as_path(),
        paths.versions_dir.as_path(),
    ];
    let mut other_files = 0usize;
    let mut other_bytes = 0u64;
    for entry in child_paths(root) {
        if !known_root_paths.contains(&entry.as_path()) {
            let (f, b) = measure(&entry);
            other_files += f;
            other_bytes += b;
        }
    }
    for entry in child_paths(&paths.shared_dir) {
        if !known_shared_paths.contains(&entry.as_path()) {
            let (f, b) = measure(&entry);
            other_files += f;
            other_bytes += b;
        }
    }
    items.push(StorageItem {
        id: "other".to_string(),
        bytes: other_bytes,
        files: other_files,
    });
    let mut grand_files: usize = items.iter().map(|i| i.files).sum();
    let mut grand_bytes: u64 = items.iter().map(|i| i.bytes).sum();
    if let Some(wv) = webview_root() {
        let (files, bytes) = measure(&wv);
        grand_files += files;
        grand_bytes += bytes;
        items.push(StorageItem {
            id: "webview".to_string(),
            bytes,
            files,
        });
    }
    StorageOverview {
        total_bytes: grand_bytes,
        total_files: grand_files,
        items,
    }
}

fn account_id_set(accounts: &launcher_storage::AccountsStore) -> HashSet<String> {
    accounts.list().into_iter().map(|a| a.id).collect()
}

#[tauri::command]
pub async fn storage_overview(
    state: tauri::State<'_, AppState>,
) -> Result<StorageOverview, LauncherErrorPayload> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || storage_overview_for(&paths))
        .await
        .map_err(|e| LauncherErrorPayload::internal(format!("Gagal menghitung penyimpanan: {e}")))
}

#[tauri::command]
pub async fn storage_open_data(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), LauncherErrorPayload> {
    let root = state.paths.root.clone();
    tokio::task::spawn_blocking(move || {
        launcher_security::ensure_dir_within(&root, &root, true)?;
        let root_str = root.to_str().ok_or_else(|| {
            LauncherErrorPayload::invalid_input("Path folder data bukan UTF-8 yang valid.")
        })?;
        app.opener()
            .open_path(root_str, None::<&str>)
            .map_err(|e| {
                LauncherErrorPayload::internal(format!("Gagal membuka folder data: {e}"))
            })?;
        Ok(())
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal membuka folder data: {e}")))?
}

#[tauri::command]
pub async fn cleaner_scan(
    state: tauri::State<'_, AppState>,
    older_than_days: Option<u64>,
) -> Result<Vec<CleanerCategory>, LauncherErrorPayload> {
    let paths = state.paths.clone();
    let instances_store = state.instances.clone();
    let accounts_store = state.accounts.clone();
    let days = older_than_days.unwrap_or(DEFAULT_OLDER_THAN_DAYS);
    tokio::task::spawn_blocking(move || {
        let instances = instances_store.list()?;
        let account_ids = account_id_set(&accounts_store);
        Ok(scan_all(&paths, &instances, &account_ids, days)
            .iter()
            .map(to_category)
            .collect())
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Gagal memindai sampah: {e}")))?
}

#[tauri::command]
pub async fn cleaner_run(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    ids: Vec<String>,
    older_than_days: Option<u64>,
) -> Result<serde_json::Value, LauncherErrorPayload> {
    if ids.is_empty() {
        return Err(LauncherErrorPayload::invalid_input(
            "Pilih minimal satu kategori untuk dibersihkan.",
        ));
    }
    if ids.iter().any(|id| requires_idle(id)) && state.launch.has_running_instances().await {
        return Err(LauncherErrorPayload::invalid_input(
            "Tutup game yang sedang berjalan sebelum membersihkan kategori ini.",
        ));
    }
    let task_id = uuid::Uuid::new_v4().to_string();
    let task_id_clone = task_id.clone();
    let paths = state.paths.clone();
    let instances_store = state.instances.clone();
    let accounts_store = state.accounts.clone();
    let days = older_than_days.unwrap_or(DEFAULT_OLDER_THAN_DAYS);
    let cancelled = crate::commands::launch::register_task(&task_id);
    let task_guard = crate::commands::launch::ActiveTaskGuard::new(task_id.clone());

    tokio::spawn(async move {
        let _guard = task_guard;
        let cancel_flag = cancelled.clone();
        let result = tokio::task::spawn_blocking(move || {
            let instances = instances_store.list()?;
            let account_ids = account_id_set(&accounts_store);
            run_cleanup(&paths, &instances, &account_ids, &ids, days, &cancel_flag)
        })
        .await;
        match result {
            Ok(Ok(summary)) => {
                let _ = app.emit(
                    "task:done",
                    json!({
                        "taskId": task_id_clone,
                        "result": {
                            "removedFiles": summary.removed_files,
                            "freedBytes": summary.freed_bytes,
                            "scheduledFiles": summary.scheduled_files,
                            "scheduledBytes": summary.scheduled_bytes,
                            "warnings": summary.warnings,
                        }
                    }),
                );
            }
            Ok(Err(err)) => {
                let _ = app.emit(
                    "task:error",
                    super::task_error_payload(&task_id_clone, &err),
                );
            }
            Err(join_err) => {
                let err = LauncherErrorPayload::file_system(format!(
                    "Pembersihan gagal dijalankan: {join_err}"
                ));
                let _ = app.emit(
                    "task:error",
                    super::task_error_payload(&task_id_clone, &err),
                );
            }
        }
    });

    Ok(json!({ "taskId": task_id }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn temp_paths() -> (PathBuf, launcher_platform::DataPaths) {
        let root = std::env::temp_dir().join(format!("mse-cleaner-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let paths = launcher_platform::DataPaths::new(&root);
        (root, paths)
    }

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn set_old(path: &Path, secs_ago: u64) {
        let t = SystemTime::now() - Duration::from_secs(secs_ago);
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(t).unwrap();
    }

    fn instance(id: &str, mc: &str, ty: launcher_types::LoaderType) -> Instance {
        Instance {
            schema_version: 1,
            id: id.to_string(),
            name: id.to_string(),
            minecraft_version: mc.to_string(),
            loader: launcher_types::LoaderSpec {
                loader_type: ty,
                version: None,
            },
            java: launcher_types::InstanceJavaSettings::default(),
            memory: launcher_types::InstanceMemory::default(),
            jvm_args: launcher_types::InstanceJvmArgs::default(),
            content: Vec::new(),
            created_at: String::new(),
            last_played_at: None,
            icon_url: None,
        }
    }

    fn run(
        paths: &launcher_platform::DataPaths,
        instances: &[Instance],
        accounts: &[&str],
        ids: &[&str],
    ) -> RunSummary {
        let accts: HashSet<String> = accounts.iter().map(|s| s.to_string()).collect();
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        run_cleanup(paths, instances, &accts, &ids, 7, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn test_safe_categories_clean_temp_cache_skins_natives_exports() {
        let (root, paths) = temp_paths();
        write(&root.join("temp").join("a.bin"), &[1; 100]);
        write(
            &paths
                .cache_dir
                .join("modpack-staging")
                .join("x")
                .join("b.jar"),
            &[2; 50],
        );
        write(
            &paths.assets_dir.join("skins").join("ab").join("s1"),
            &[3; 10],
        );
        write(
            &paths
                .instances_dir
                .join("i1")
                .join("natives-123")
                .join("lwjgl.dll"),
            &[4; 20],
        );
        write(
            &paths
                .instances_dir
                .join("i1")
                .join("minecraft")
                .join("saves")
                .join("w")
                .join("level.dat"),
            &[5; 7],
        );
        write(&root.join("exports").join("pack.zip"), &[6; 30]);
        write(&root.join("accounts.json"), b"{}");

        let s = run(
            &paths,
            &[],
            &[],
            &["temp_cache", "mc_skin_cache", "stale_natives", "exports"],
        );
        assert_eq!(s.freed_bytes, 100 + 50 + 10 + 20 + 30);
        assert!(!root.join("temp").join("a.bin").exists());
        assert!(!paths.instances_dir.join("i1").join("natives-123").exists());
        assert!(paths
            .instances_dir
            .join("i1")
            .join("minecraft")
            .join("saves")
            .join("w")
            .join("level.dat")
            .exists());
        assert!(root.join("accounts.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_partial_downloads_respects_age_and_skips_instance_content() {
        let (root, paths) = temp_paths();
        let old = paths.libraries_dir.join("a").join("lib.jar.tmp-abc");
        let fresh = paths.libraries_dir.join("a").join("new.jar.tmp-def");
        let normal = paths.libraries_dir.join("a").join("keep.jar");
        let mod_file = paths
            .instances_dir
            .join("i1")
            .join("minecraft")
            .join("mods")
            .join("weird.tmp-x");
        for p in [&old, &fresh, &normal, &mod_file] {
            write(p, &[9; 10]);
        }
        set_old(&old, 7200);
        set_old(&normal, 7200);
        set_old(&mod_file, 7200);

        let s = run(&paths, &[], &[], &["partial_downloads"]);
        assert_eq!(s.freed_bytes, 10);
        assert!(!old.exists());
        assert!(fresh.exists());
        assert!(normal.exists());
        assert!(mod_file.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_logs_crashes_respect_age_and_never_touch_saves() {
        let (root, paths) = temp_paths();
        let mc = paths.instances_dir.join("i1").join("minecraft");
        let old_log = mc.join("logs").join("old.log");
        let new_log = mc.join("logs").join("latest.log");
        let old_crash = mc.join("crash-reports").join("crash-1.txt");
        let save = mc.join("saves").join("w").join("level.dat");
        for p in [&old_log, &new_log, &old_crash, &save] {
            write(p, &[1; 5]);
        }
        set_old(&old_log, 20 * 86_400);
        set_old(&old_crash, 20 * 86_400);

        run(&paths, &[], &[], &["instance_logs", "crash_reports"]);
        assert!(!old_log.exists());
        assert!(!old_crash.exists());
        assert!(new_log.exists());
        assert!(save.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_orphan_skins_only_for_deleted_accounts() {
        let (root, _paths) = temp_paths();
        write(&root.join("skins").join("acc1.png"), &[1; 4]);
        write(&root.join("skins").join("acc1_cape.png"), &[1; 4]);
        write(&root.join("skins").join("gone.png"), &[1; 4]);
        let paths = launcher_platform::DataPaths::new(&root);
        run(&paths, &[], &["acc1"], &["orphan_skins"]);
        assert!(root.join("skins").join("acc1.png").exists());
        assert!(root.join("skins").join("acc1_cape.png").exists());
        assert!(!root.join("skins").join("gone.png").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn setup_versions(paths: &launcher_platform::DataPaths) {
        let kept = json!({
            "id": "1.21.1",
            "assetIndex": {"id": "17"},
            "javaVersion": {"component": "java-runtime-delta"},
            "libraries": [{"downloads": {"artifact": {"path": "a/b/1.jar"}}}]
        });
        let orphan = json!({
            "id": "1.20",
            "assetIndex": {"id": "5"},
            "javaVersion": {"component": "java-runtime-gamma"},
            "libraries": [
                {"downloads": {"artifact": {"path": "a/b/1.jar"}}},
                {"downloads": {"artifact": {"path": "c/d/2.jar"}}}
            ]
        });
        write(
            &paths.versions_dir.join("1.21.1").join("1.21.1.json"),
            kept.to_string().as_bytes(),
        );
        write(
            &paths.versions_dir.join("1.20").join("1.20.json"),
            orphan.to_string().as_bytes(),
        );
        write(
            &paths.libraries_dir.join("a").join("b").join("1.jar"),
            &[1; 11],
        );
        write(
            &paths.libraries_dir.join("c").join("d").join("2.jar"),
            &[2; 22],
        );
        write(
            &paths.libraries_dir.join("x").join("unlisted.jar"),
            &[3; 33],
        );
        write(
            &paths.assets_dir.join("indexes").join("17.json"),
            json!({"objects": {"k": {"hash": "aa11"}}})
                .to_string()
                .as_bytes(),
        );
        write(
            &paths.assets_dir.join("indexes").join("5.json"),
            json!({"objects": {"y": {"hash": "aa11"}, "z": {"hash": "bb22"}}})
                .to_string()
                .as_bytes(),
        );
        write(
            &paths.assets_dir.join("objects").join("aa").join("aa11"),
            &[4; 44],
        );
        write(
            &paths.assets_dir.join("objects").join("bb").join("bb22"),
            &[5; 55],
        );
        write(
            &paths
                .runtimes_dir
                .join("windows-x64")
                .join("java-runtime-delta")
                .join("bin")
                .join("java.exe"),
            &[6; 66],
        );
        write(
            &paths
                .runtimes_dir
                .join("windows-x64")
                .join("java-runtime-gamma")
                .join("bin")
                .join("java.exe"),
            &[7; 77],
        );
    }

    #[test]
    fn test_orphan_analysis_removes_only_unreferenced_items() {
        let (root, paths) = temp_paths();
        setup_versions(&paths);
        let inst = [instance(
            "i1",
            "1.21.1",
            launcher_types::LoaderType::Vanilla,
        )];

        let s = run(
            &paths,
            &inst,
            &[],
            &[
                "orphan_versions",
                "orphan_libraries",
                "orphan_assets",
                "orphan_runtimes",
            ],
        );
        assert!(paths.versions_dir.join("1.21.1").exists());
        assert!(!paths.versions_dir.join("1.20").exists());
        assert!(paths
            .libraries_dir
            .join("a")
            .join("b")
            .join("1.jar")
            .exists());
        assert!(!paths
            .libraries_dir
            .join("c")
            .join("d")
            .join("2.jar")
            .exists());
        assert!(paths.libraries_dir.join("x").join("unlisted.jar").exists());
        assert!(paths.assets_dir.join("indexes").join("17.json").exists());
        assert!(!paths.assets_dir.join("indexes").join("5.json").exists());
        assert!(paths
            .assets_dir
            .join("objects")
            .join("aa")
            .join("aa11")
            .exists());
        assert!(!paths
            .assets_dir
            .join("objects")
            .join("bb")
            .join("bb22")
            .exists());
        assert!(paths
            .runtimes_dir
            .join("windows-x64")
            .join("java-runtime-delta")
            .exists());
        assert!(!paths
            .runtimes_dir
            .join("windows-x64")
            .join("java-runtime-gamma")
            .exists());
        assert!(s.freed_bytes > 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_orphan_analysis_disabled_when_kept_metadata_unreadable() {
        let (root, paths) = temp_paths();
        setup_versions(&paths);
        write(
            &paths.versions_dir.join("1.21.1").join("1.21.1.json"),
            b"not json",
        );
        let inst = [instance(
            "i1",
            "1.21.1",
            launcher_types::LoaderType::Vanilla,
        )];

        let scanned = scan_all(&paths, &inst, &HashSet::new(), 7);
        for id in [
            "orphan_versions",
            "orphan_libraries",
            "orphan_assets",
            "orphan_runtimes",
        ] {
            let cat = scanned.iter().find(|s| s.id == id).unwrap();
            assert!(cat.disabled_reason.is_some(), "{id} must be disabled");
        }
        run(&paths, &inst, &[], &["orphan_versions"]);
        assert!(paths.versions_dir.join("1.20").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_loader_profiles_of_active_instance_are_kept() {
        let (root, paths) = temp_paths();
        let fabric =
            json!({"id": "fabric-loader-0.20.1-26.2", "inheritsFrom": "26.2", "libraries": []});
        let vanilla = json!({"id": "26.2", "assetIndex": {"id": "32"}, "javaVersion": {"component": "java-runtime-epsilon"}, "libraries": []});
        let other = json!({"id": "neoforge-21.1.268", "inheritsFrom": "1.21.1", "libraries": []});
        write(
            &paths
                .versions_dir
                .join("fabric-loader-0.20.1-26.2")
                .join("fabric-loader-0.20.1-26.2.json"),
            fabric.to_string().as_bytes(),
        );
        write(
            &paths.versions_dir.join("26.2").join("26.2.json"),
            vanilla.to_string().as_bytes(),
        );
        write(
            &paths
                .versions_dir
                .join("neoforge-21.1.268")
                .join("neoforge-21.1.268.json"),
            other.to_string().as_bytes(),
        );
        write(
            &paths.assets_dir.join("indexes").join("32.json"),
            json!({"objects": {}}).to_string().as_bytes(),
        );
        let inst = [instance("i1", "26.2", launcher_types::LoaderType::Fabric)];

        run(&paths, &inst, &[], &["orphan_versions"]);
        assert!(paths
            .versions_dir
            .join("fabric-loader-0.20.1-26.2")
            .exists());
        assert!(paths.versions_dir.join("26.2").exists());
        assert!(!paths.versions_dir.join("neoforge-21.1.268").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_unknown_category_is_rejected_and_nothing_deleted() {
        let (root, paths) = temp_paths();
        write(&root.join("temp").join("a.bin"), &[1; 8]);
        let accts = HashSet::new();
        let ids = vec!["temp_cache".to_string(), "../../etc".to_string()];
        let res = run_cleanup(&paths, &[], &accts, &ids, 7, &AtomicBool::new(false));
        assert!(res.is_err());
        assert!(root.join("temp").join("a.bin").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_webview_cache_dirs_exclude_local_storage() {
        let dirs = webview_cache_dirs(Path::new("EBWebView"));
        assert!(!dirs
            .iter()
            .any(|d| d.to_string_lossy().contains("Local Storage")));
        assert!(dirs.iter().any(|d| d.ends_with("Code Cache")));
    }

    #[test]
    fn test_webview_measure_skips_current_session() {
        let (root, _paths) = temp_paths();
        let dir = root.join("EBWebView").join("Default").join("Cache");
        let old = dir.join("old.bin");
        let fresh = dir.join("fresh.bin");
        write(&old, &[1; 10]);
        write(&fresh, &[2; 20]);
        set_old(&old, 120);
        let cutoff = SystemTime::now() - Duration::from_secs(60);
        let (files, bytes) = measure_before(&dir, cutoff);
        assert_eq!(files, 1);
        assert_eq!(bytes, 10);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_storage_overview_counts_total() {
        let (root, paths) = temp_paths();
        write(&paths.libraries_dir.join("a.jar"), &[1; 100]);
        write(&root.join("settings.json"), &[2; 10]);
        let overview = storage_overview_for(&paths);
        let lib = overview.items.iter().find(|i| i.id == "libraries").unwrap();
        assert_eq!(lib.bytes, 100);
        let other = overview.items.iter().find(|i| i.id == "other").unwrap();
        assert_eq!(other.bytes, 10);
        assert!(overview.total_bytes >= 110);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn test_cleaner_never_follows_junction() {
        let base = std::env::temp_dir().join(format!("mse-cleaner-j-{}", uuid::Uuid::new_v4()));
        let root = base.join("root");
        let outside = base.join("outside-keep");
        let keep = outside.join("precious.txt");
        write(&keep, b"keep");
        let paths = launcher_platform::DataPaths::new(&root);
        std::fs::create_dir_all(root.join("temp")).unwrap();
        let junction = root.join("temp").join("linked");
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                junction.to_str().unwrap(),
                outside.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(status.success());
        run(&paths, &[], &[], &["temp_cache"]);
        let kept = keep.exists();
        let _ = std::fs::remove_dir(&junction);
        let _ = std::fs::remove_dir_all(&base);
        assert!(kept, "cleaner must never delete through an NTFS junction");
    }

    #[test]
    fn test_temp_cache_and_partial_downloads_do_not_double_count() {
        let (root, paths) = temp_paths();
        let temp_partial = root.join("temp").join("dl.tmp-123");
        let export_partial = root.join("exports").join("pack.tmp-789");
        let mc_skin_partial = paths.assets_dir.join("skins").join("ab").join("s.tmp-000");
        let lib_partial = paths.libraries_dir.join("a").join("lib.jar.tmp-456");
        for p in [
            &temp_partial,
            &export_partial,
            &mc_skin_partial,
            &lib_partial,
        ] {
            write(p, &[1; 50]);
            set_old(p, 7200);
        }
        write(&temp_partial, &[1; 100]);
        set_old(&temp_partial, 7200);

        let scanned = scan_all(&paths, &[], &HashSet::new(), 7);
        let temp_cat = scanned.iter().find(|s| s.id == "temp_cache").unwrap();
        let exports_cat = scanned.iter().find(|s| s.id == "exports").unwrap();
        let mc_skin_cat = scanned.iter().find(|s| s.id == "mc_skin_cache").unwrap();
        let partial_cat = scanned
            .iter()
            .find(|s| s.id == "partial_downloads")
            .unwrap();
        assert_eq!(temp_cat.targets.iter().map(|t| t.bytes).sum::<u64>(), 100);
        assert_eq!(exports_cat.targets.iter().map(|t| t.bytes).sum::<u64>(), 50);
        assert_eq!(mc_skin_cat.targets.iter().map(|t| t.bytes).sum::<u64>(), 50);
        assert_eq!(partial_cat.targets.iter().map(|t| t.bytes).sum::<u64>(), 50);

        let summary = run(
            &paths,
            &[],
            &[],
            &[
                "temp_cache",
                "exports",
                "mc_skin_cache",
                "partial_downloads",
            ],
        );
        assert_eq!(summary.removed_files, 4);
        assert_eq!(summary.freed_bytes, 250);
        let _ = std::fs::remove_dir_all(&root);
    }
}
