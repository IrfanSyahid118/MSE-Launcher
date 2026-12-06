use crate::state::AppState;
use launcher_types::{
    InstanceServerEntry, LauncherErrorPayload, ServerPingStatus, ServerResourcePackPolicy,
};
use serde::Deserialize;
use tauri::State;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServersAddRequest {
    pub instance_id: String,
    pub name: String,
    pub ip: String,
    pub resource_pack_policy: Option<ServerResourcePackPolicy>,
    pub hide_from_home: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServersRemoveRequest {
    pub instance_id: String,
    pub ip: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServersEditRequest {
    pub instance_id: String,
    pub old_ip: String,
    pub name: String,
    pub new_ip: String,
    pub resource_pack_policy: Option<ServerResourcePackPolicy>,
    pub hide_from_home: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServersPingRequest {
    pub ip: String,
    pub instance_id: Option<String>,
}

#[tauri::command]
pub async fn servers_list(
    state: State<'_, AppState>,
    instance_id: String,
) -> Result<Vec<InstanceServerEntry>, LauncherErrorPayload> {
    let servers = state.servers.clone();
    tokio::task::spawn_blocking(move || servers.list(&instance_id))
        .await
        .map_err(|e| LauncherErrorPayload::internal(format!("Task daftar server gagal: {e}")))?
}

#[tauri::command]
pub async fn servers_add(
    state: State<'_, AppState>,
    req: ServersAddRequest,
) -> Result<Vec<InstanceServerEntry>, LauncherErrorPayload> {
    let servers = state.servers.clone();
    tokio::task::spawn_blocking(move || {
        let entry = InstanceServerEntry {
            name: req.name,
            ip: req.ip,
            icon: None,
            accept_textures: None,
            resource_pack_policy: req.resource_pack_policy,
            hide_from_home: req.hide_from_home,
        };
        servers.add(&req.instance_id, entry)
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Task tambah server gagal: {e}")))?
}

#[tauri::command]
pub async fn servers_remove(
    state: State<'_, AppState>,
    req: ServersRemoveRequest,
) -> Result<Vec<InstanceServerEntry>, LauncherErrorPayload> {
    let servers = state.servers.clone();
    tokio::task::spawn_blocking(move || servers.remove(&req.instance_id, &req.ip))
        .await
        .map_err(|e| LauncherErrorPayload::internal(format!("Task hapus server gagal: {e}")))?
}

#[tauri::command]
pub async fn servers_edit(
    state: State<'_, AppState>,
    req: ServersEditRequest,
) -> Result<Vec<InstanceServerEntry>, LauncherErrorPayload> {
    let servers = state.servers.clone();
    tokio::task::spawn_blocking(move || {
        let updated = InstanceServerEntry {
            name: req.name,
            ip: req.new_ip,
            icon: None,
            accept_textures: None,
            resource_pack_policy: req.resource_pack_policy,
            hide_from_home: req.hide_from_home,
        };
        servers.edit(&req.instance_id, &req.old_ip, updated)
    })
    .await
    .map_err(|e| LauncherErrorPayload::internal(format!("Task edit server gagal: {e}")))?
}

#[tauri::command]
pub async fn servers_ping(
    state: State<'_, AppState>,
    req: ServersPingRequest,
) -> Result<ServerPingStatus, LauncherErrorPayload> {
    state
        .servers
        .ping(&req.ip, req.instance_id.as_deref())
        .await
}
