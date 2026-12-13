use chrono::Utc;
use md5::{Digest, Md5};
use std::sync::{Arc, RwLock};
use uuid::Uuid;

use crate::fs_atomic::{read_json_file, write_json_atomic};
use launcher_platform::DataPaths;
use launcher_types::{Account, AccountType, AccountsFile, LauncherErrorPayload};

/// Menghitung UUID offline Minecraft standar Java Edition.
/// Format: MD5("OfflinePlayer:" + username) dengan versi 3 (0x30) dan varian RFC 4122 (0x80).
pub fn offline_uuid(username: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(b"OfflinePlayer:");
    hasher.update(username.as_bytes());
    let mut hash = hasher.finalize();

    if let Some(b) = hash.get_mut(6) {
        *b = (*b & 0x0f) | 0x30;
    }
    if let Some(b) = hash.get_mut(8) {
        *b = (*b & 0x3f) | 0x80;
    }

    Uuid::from_bytes(hash.into()).to_string()
}

#[derive(Clone)]
pub struct AccountsStore {
    paths: DataPaths,
    cache: Arc<RwLock<AccountsFile>>,
    unrecovered_load_error: Arc<RwLock<Option<String>>>,
}

impl AccountsStore {
    pub fn new(paths: DataPaths) -> Self {
        let (initial, load_err) = Self::load_from_disk(&paths);
        Self {
            paths,
            cache: Arc::new(RwLock::new(initial)),
            unrecovered_load_error: Arc::new(RwLock::new(load_err)),
        }
    }

    fn load_from_disk(paths: &DataPaths) -> (AccountsFile, Option<String>) {
        match read_json_file::<AccountsFile>(&paths.accounts_file) {
            Ok(Some(a)) => (a, None),
            Ok(None) => {
                let default_file = AccountsFile::default();
                if let Err(e) = write_json_atomic(&paths.accounts_file, &default_file) {
                    tracing::warn!(
                        "Gagal menulis accounts.json default ke {:?}: {}",
                        paths.accounts_file,
                        e.message
                    );
                }
                (default_file, None)
            }
            Err(e) => {
                tracing::error!(
                    "Gagal membaca berkas akun {:?}; memakai state default di memori tanpa menimpa disk: {:?}",
                    paths.accounts_file,
                    e
                );
                (AccountsFile::default(), Some(e.message))
            }
        }
    }

    fn ensure_writable(&self) -> Result<(), LauncherErrorPayload> {
        if let Some(reason) = self
            .unrecovered_load_error
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if std::fs::symlink_metadata(&self.paths.accounts_file).is_ok() {
                return Err(LauncherErrorPayload::file_system(format!(
                    "Menolak menimpa accounts.json yang gagal dimuat: {}",
                    reason
                )));
            }
        }
        Ok(())
    }

    fn persist_next(
        &self,
        cache_guard: &mut AccountsFile,
        next: AccountsFile,
    ) -> Result<(), LauncherErrorPayload> {
        self.ensure_writable()?;
        write_json_atomic(&self.paths.accounts_file, &next)?;
        *self
            .unrecovered_load_error
            .write()
            .unwrap_or_else(|e| e.into_inner()) = None;
        *cache_guard = next;
        Ok(())
    }

    pub fn list(&self) -> Vec<Account> {
        self.cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .accounts
            .clone()
    }

    pub fn get(&self, id: &str) -> Option<Account> {
        self.cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .accounts
            .iter()
            .find(|a| a.id == id || a.uuid == id)
            .cloned()
    }

    pub fn create_offline(&self, raw_username: &str) -> Result<Account, LauncherErrorPayload> {
        let username = raw_username.trim();
        if username.is_empty() {
            return Err(LauncherErrorPayload::invalid_input(
                "Username tidak boleh kosong.",
            ));
        }

        if username.len() > 24 {
            return Err(LauncherErrorPayload::invalid_input(
                "Username terlalu panjang (maksimal 24 karakter).",
            ));
        }

        if !username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(LauncherErrorPayload::invalid_input(
                "Username hanya boleh mengandung huruf, angka, '_' atau '-'.",
            ));
        }

        let uuid = offline_uuid(username);

        let mut cache_guard = self.cache.write().unwrap_or_else(|e| e.into_inner());

        if let Some(existing) = cache_guard.accounts.iter().find(|a| {
            a.username.eq_ignore_ascii_case(username) && a.account_type == AccountType::Offline
        }) {
            return Ok(existing.clone());
        }

        let new_account = Account {
            id: uuid.clone(),
            username: username.to_string(),
            uuid,
            account_type: AccountType::Offline,
            created_at: Utc::now().to_rfc3339(),
            expires_at: None,
            tokens: None,
            xuid: None,
            skin_url: None,
            skin_variant: None,
            cape_url: None,
            active_cape_id: None,
            capes: Vec::new(),
        };

        let mut next = cache_guard.clone();
        next.accounts.push(new_account.clone());
        self.persist_next(&mut cache_guard, next)?;

        Ok(new_account)
    }

    pub fn save_account(&self, mut account: Account) -> Result<(), LauncherErrorPayload> {
        account.tokens = None;
        let mut cache_guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        let mut next = cache_guard.clone();
        if let Some(existing) = next.accounts.iter_mut().find(|a| a.id == account.id) {
            *existing = account;
        } else {
            next.accounts.push(account);
        }
        self.persist_next(&mut cache_guard, next)
    }

    pub fn update_account_with<F>(
        &self,
        account_id: &str,
        f: F,
    ) -> Result<Account, LauncherErrorPayload>
    where
        F: FnOnce(&mut Account) -> Result<(), LauncherErrorPayload>,
    {
        let mut cache_guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        let mut next = cache_guard.clone();
        let acc = next
            .accounts
            .iter_mut()
            .find(|a| a.id == account_id || a.uuid == account_id)
            .ok_or_else(|| LauncherErrorPayload::not_found("Akun tidak ditemukan."))?;
        f(acc)?;
        acc.tokens = None;
        let updated = acc.clone();
        self.persist_next(&mut cache_guard, next)?;
        Ok(updated)
    }

    pub fn update_skin(
        &self,
        account_id: &str,
        skin_url: Option<String>,
        skin_variant: Option<String>,
        cape_url: Option<String>,
    ) -> Result<Account, LauncherErrorPayload> {
        let mut cache_guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        let mut next = cache_guard.clone();
        let acc = next
            .accounts
            .iter_mut()
            .find(|a| a.id == account_id || a.uuid == account_id)
            .ok_or_else(|| LauncherErrorPayload::not_found("Akun tidak ditemukan."))?;

        if skin_url.is_some() {
            acc.skin_url = skin_url;
        }
        if let Some(ref variant) = skin_variant {
            acc.skin_variant = Some(variant.clone());
        }
        if cape_url.is_some() {
            acc.cape_url = cape_url;
        }

        let updated = acc.clone();
        self.persist_next(&mut cache_guard, next)?;
        Ok(updated)
    }

    pub fn update_cape(
        &self,
        account_id: &str,
        cape_url: Option<String>,
        active_cape_id: Option<String>,
    ) -> Result<Account, LauncherErrorPayload> {
        let mut cache_guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        let mut next = cache_guard.clone();
        let acc = next
            .accounts
            .iter_mut()
            .find(|a| a.id == account_id || a.uuid == account_id)
            .ok_or_else(|| LauncherErrorPayload::not_found("Akun tidak ditemukan."))?;

        acc.cape_url = cape_url;
        acc.active_cape_id = active_cape_id.clone();
        for cape in &mut acc.capes {
            if Some(&cape.id) == active_cape_id.as_ref() {
                cape.state = "ACTIVE".to_string();
            } else {
                cape.state = "INACTIVE".to_string();
            }
        }

        let updated = acc.clone();
        self.persist_next(&mut cache_guard, next)?;
        Ok(updated)
    }

    pub fn remove(&self, id: &str) -> Result<(), LauncherErrorPayload> {
        let mut cache_guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        let mut next = cache_guard.clone();
        next.accounts.retain(|a| a.id != id && a.uuid != id);
        self.persist_next(&mut cache_guard, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_offline_uuid_steve() {
        let uuid = offline_uuid("Steve");
        assert_eq!(uuid, "5627dd98-e6be-3c21-b8a8-e92344183641");
    }

    #[test]
    fn test_offline_uuid_alex() {
        let uuid = offline_uuid("Alex");
        assert_eq!(uuid, "36532b5e-c442-3dbb-a24c-c7e55d0f979a");
    }

    #[test]
    fn test_n16_offline_skin_variant_change_keeps_id_and_uuid_stable() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let store = AccountsStore::new(paths.clone());

        let created = store.create_offline("VariantSyncUser").unwrap();
        let old_id = created.id.clone();
        let original_uuid = created.uuid.clone();

        let skins_dir = paths.root.join("skins");
        std::fs::create_dir_all(&skins_dir).unwrap();
        let old_skin_file = skins_dir.join(format!("{}.png", old_id));
        std::fs::write(&old_skin_file, b"PNG_DATA").unwrap();

        for target_variant in ["slim", "classic"] {
            let updated = store
                .update_skin(
                    &old_id,
                    Some(old_skin_file.to_string_lossy().to_string()),
                    Some(target_variant.to_string()),
                    None,
                )
                .unwrap();

            assert_eq!(
                updated.id, old_id,
                "Account ID must stay stable when offline variant changes"
            );
            assert_eq!(
                updated.uuid, original_uuid,
                "Offline Minecraft UUID must stay stable so world playerdata is not lost"
            );
            assert!(store.get(&old_id).is_some());
            assert!(skins_dir.join(format!("{}.png", updated.id)).exists());
        }
    }

    #[test]
    fn test_update_account_with_clears_tokens_and_persists() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let store = AccountsStore::new(paths);

        let created = store.create_offline("MutateUser").unwrap();
        let updated = store
            .update_account_with(&created.id, |acc| {
                acc.skin_variant = Some("slim".to_string());
                acc.tokens = Some(launcher_types::AccountTokens {
                    access_token: "secret".to_string(),
                    refresh_token: "refresh".to_string(),
                });
                Ok(())
            })
            .unwrap();

        assert_eq!(updated.skin_variant.as_deref(), Some("slim"));
        assert!(updated.tokens.is_none());
        let reloaded = store.get(&created.id).unwrap();
        assert_eq!(reloaded.skin_variant.as_deref(), Some("slim"));
        assert!(reloaded.tokens.is_none());
    }
}
