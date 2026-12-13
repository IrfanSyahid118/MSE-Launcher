use crate::state::AppState;
use launcher_types::{IntegrationsStatus, LauncherErrorPayload};
use tauri::State;

#[tauri::command]
pub async fn integrations_status(
    state: State<'_, AppState>,
) -> Result<IntegrationsStatus, LauncherErrorPayload> {
    let content = state.content.clone();
    tokio::task::spawn_blocking(move || Ok(content.integrations_status()))
        .await
        .map_err(|e| {
            LauncherErrorPayload::internal(format!("Gagal membaca status integrasi: {e}"))
        })?
}
