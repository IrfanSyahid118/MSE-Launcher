use chrono::Utc;
use launcher_types::LauncherErrorPayload;
use serde::{de::DeserializeOwned, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

fn atomic_parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Menulis data serializable ke berkas secara atomik.
/// Menulis ke file sementara dengan ekstensi unik di folder yang sama, lalu me-rename secara atomik.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), LauncherErrorPayload> {
    let parent = atomic_parent_dir(path);
    fs::create_dir_all(parent).map_err(|e| {
        LauncherErrorPayload::internal(format!("Gagal membuat folder {:?}: {}", parent, e))
    })?;

    let serialized = serde_json::to_string_pretty(value).map_err(|e| {
        LauncherErrorPayload::internal(format!("Gagal serialisasi JSON untuk {:?}: {}", path, e))
    })?;

    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let mut stem_end = stem.len().min(200);
    while stem_end > 0 && !stem.is_char_boundary(stem_end) {
        stem_end -= 1;
    }
    let temp_name = format!(
        "{}.tmp-{}",
        &stem[..stem_end],
        uuid::Uuid::new_v4().simple()
    );
    let temp_path = parent.join(temp_name);

    {
        use std::io::Write;
        if let Ok(meta) = fs::symlink_metadata(path) {
            if meta.file_type().is_symlink() {
                return Err(LauncherErrorPayload::invalid_input(
                    "Target berkas penulisan atomik tidak boleh berupa symlink.",
                ));
            }
        }
        let mut file = launcher_security::safe_create_new_file(&temp_path, false)?;

        let write_res = (|| -> std::io::Result<()> {
            file.write_all(serialized.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(e) = write_res {
            let _ = fs::remove_file(&temp_path);
            return Err(LauncherErrorPayload::internal(format!(
                "Gagal menulis dan sync file sementara: {}",
                e
            )));
        }
    }

    if let Err(e) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(LauncherErrorPayload::internal(format!(
            "Gagal rename atomik {:?} ke {:?}: {}",
            temp_path, path, e
        )));
    }

    Ok(())
}

/// Mengarantina berkas yang korup/tidak valid dengan me-rename menjadi `*.corrupt-<timestamp>-<nonce>`.
pub fn quarantine_corrupt_file(path: &Path) -> Result<Option<PathBuf>, LauncherErrorPayload> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(LauncherErrorPayload::file_system(format!(
                "Gagal memeriksa berkas {:?} sebelum karantina: {}",
                path, e
            )));
        }
    }

    let timestamp = Utc::now().format("%Y%m%dT%H%M%S%9fZ").to_string();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let mut name_end = file_name.len().min(180);
    while name_end > 0 && !file_name.is_char_boundary(name_end) {
        name_end -= 1;
    }
    let corrupt_name = format!(
        "{}.corrupt-{}-{}",
        &file_name[..name_end],
        timestamp,
        &nonce[..8]
    );
    let corrupt_path = path.with_file_name(corrupt_name);

    fs::rename(path, &corrupt_path).map_err(|e| {
        LauncherErrorPayload::file_system(format!(
            "Gagal mengkarantina berkas korup {:?} ke {:?}: {}",
            path, corrupt_path, e
        ))
    })?;
    tracing::warn!(
        "Berkas korup {:?} telah dikarantina ke {:?}",
        path,
        corrupt_path
    );
    Ok(Some(corrupt_path))
}

/// Membaca file JSON.
/// Jika file tidak ada -> Ok(None).
/// Jika file rusak/gagal parse -> karantina file ke `*.corrupt-*` lalu kembalikan Ok(None);
/// jika pembacaan atau karantina gagal -> kembalikan Err agar pemanggil menolak silent overwrite.
pub fn read_json_file<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, LauncherErrorPayload> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(LauncherErrorPayload::internal(format!(
                "Gagal memeriksa berkas {:?}: {}",
                path, e
            )))
        }
    };
    if meta.file_type().is_symlink() {
        return Err(LauncherErrorPayload::invalid_input(format!(
            "Operasi ditolak: {:?} adalah symlink.",
            path
        )));
    }

    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            return Err(LauncherErrorPayload::internal(format!(
                "Gagal membaca berkas {:?}: {}",
                path, e
            )))
        }
    };

    match serde_json::from_slice::<T>(&bytes) {
        Ok(val) => Ok(Some(val)),
        Err(e) => {
            tracing::warn!(
                "Gagal parsing JSON pada {:?}: {}. Mengarantina berkas.",
                path,
                e
            );
            quarantine_corrupt_file(path)?;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[derive(Serialize, serde::Deserialize, PartialEq, Eq, Debug)]
    struct DummyData {
        name: String,
        count: u32,
    }

    #[test]
    fn test_write_json_atomic_and_quarantine_bug16() {
        let temp = tempdir().unwrap();
        let file_path = temp.path().join("config.json");

        let data = DummyData {
            name: "test".to_string(),
            count: 42,
        };

        write_json_atomic(&file_path, &data).expect("write atomic failed");
        assert!(file_path.exists());

        let read_back: Option<DummyData> = read_json_file(&file_path).expect("read failed");
        assert_eq!(read_back, Some(data));

        fs::write(&file_path, b"INVALID JSON {[[{").unwrap();
        let read_corrupt: Option<DummyData> =
            read_json_file(&file_path).expect("quarantine failed");
        assert_eq!(read_corrupt, None);
        assert!(
            !file_path.exists(),
            "Corrupt file should have been renamed/quarantined"
        );

        let entries = fs::read_dir(temp.path()).unwrap();
        let corrupt_found = entries.flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("config.json.corrupt-")
        });
        assert!(
            corrupt_found,
            "Quarantined file must exist with .corrupt- prefix"
        );
    }

    #[test]
    fn test_atomic_parent_dir_handles_bare_relative_filename() {
        assert_eq!(atomic_parent_dir(Path::new("config.json")), Path::new("."));
        assert_eq!(
            atomic_parent_dir(Path::new("dir/config.json")),
            Path::new("dir")
        );
    }

    #[test]
    fn test_read_json_file_quarantines_invalid_utf8_bytes() {
        let temp = tempdir().unwrap();
        let file_path = temp.path().join("broken_utf8.json");
        fs::write(&file_path, [0xFFu8, 0xFE, 0x00, 0x80]).unwrap();

        let res: Option<DummyData> = read_json_file(&file_path).expect("quarantine should succeed");
        assert_eq!(res, None);
        assert!(!file_path.exists());
        let quarantined = fs::read_dir(temp.path())
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".corrupt-"));
        assert!(quarantined);
    }
}
