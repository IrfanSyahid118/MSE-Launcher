use crate::state::AppState;
use launcher_types::{JavaInstallation, LauncherErrorPayload};

#[tauri::command]
pub async fn java_detect(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<JavaInstallation>, LauncherErrorPayload> {
    let java = state.java.clone();
    tokio::task::spawn_blocking(move || java.detect())
        .await
        .map_err(|e| LauncherErrorPayload::internal(format!("Task deteksi Java gagal: {e}")))
}

#[tauri::command]
pub async fn java_validate(
    state: tauri::State<'_, AppState>,
    path: String,
) -> Result<JavaInstallation, LauncherErrorPayload> {
    let java = state.java.clone();
    tokio::task::spawn_blocking(move || java.validate(&path))
        .await
        .map_err(|e| LauncherErrorPayload::internal(format!("Task validasi Java gagal: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::super::task_error_payload;
    use launcher_types::{ErrorCode, LauncherErrorPayload};

    #[test]
    fn test_n19_java_task_error_code_screaming_snake_case() {
        let err = LauncherErrorPayload::new(ErrorCode::JavaMissing, "no java");
        let payload = task_error_payload("t1", &err);
        assert_eq!(payload["error"]["code"], "JAVA_MISSING");
    }
}
